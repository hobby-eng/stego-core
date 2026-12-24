//! What a photo holds besides its main image, and how it stays right when the scan changes: known
//! extra images, previews and trailers are kept byte for byte and every field that points at moved
//! data is rewritten; anything else is kept as found, the photo then written with its length kept.
//! A content credential, a video or a second large picture of the scene is refused. Details:
//! docs/TECHNICAL.md, "Data after the image".

mod placement;
mod preview;
mod refusals;
mod restarts;
mod trailer;

use super::edit::{Patch, apply, moved};
use super::syntax::{Plan, past_zeros};
use crate::{RawReason, StegoError};
use placement::Placement;
use preview::Preview;
use refusals::{declares_picture, holds_picture, media_box, signed};
use restarts::RestartTable;
use std::ops::Range;
pub(crate) use trailer::Trailer;

const EXIF: &[u8] = b"Exif\0\0";
const MPF: &[u8] = b"MPF\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const CONTAINER_NS: &str = "http://ns.google.com/photos/1.0/container/item/";
const CAMERA_NS: &str = "http://ns.google.com/photos/1.0/camera/";
const MAX_IMAGES: usize = 32;
const MAX_TAGS: usize = 64;
const MP_ENTRY: usize = 16;
const NUMBER_IMAGES: u16 = 0xb001;
const ENTRIES: u16 = 0xb002;
/// Rounds to settle a decimal length whose own width moves what it counts.
const RELOCATION_STEPS: usize = 16;
const APP1: u8 = 0xE1;
const APP2: u8 = 0xE2;
const APP11: u8 = 0xEB;
const SOS: u8 = 0xDA;
const DQT: u8 = 0xDB;
const APP4: u8 = 0xE4;
const APP10: u8 = 0xEA;
const EOI: u8 = 0xD9;
const COM: u8 = 0xFE;

/// What follows the last image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tail {
    None,
    /// Zeros some cameras leave after the image; kept as they are.
    Zeros,
    /// The rest of the last sector of a camera that writes whole sectors.
    SectorRest,
    Trailer(Trailer),
    /// Data this crate does not follow, kept as found.
    AsFound,
}

/// A segment of the header: its marker, where its length field starts, its length and body.
struct Segment {
    marker: u8,
    at: usize,
    length: usize,
    body: Range<usize>,
}

/// Every segment of the header up to the end of the image, each scan's coded data skipped.
fn segments(bytes: &[u8], plan: &Plan) -> Result<Vec<Segment>, StegoError> {
    let mut out = Vec::new();
    let mut at = 2;
    while at < plan.end {
        at = past_zeros(bytes, at);
        if bytes.get(at) != Some(&0xFF) {
            return Err(StegoError::Jpeg);
        }
        while bytes.get(at) == Some(&0xFF) {
            at += 1;
        }
        let marker = *bytes.get(at).ok_or(StegoError::Jpeg)?;
        at += 1;
        if marker == EOI {
            break;
        }
        let length = usize::from(number16(bytes, at, false)?);
        let body = at + 2..at + length;
        if length < 2 || body.end > plan.end {
            return Err(StegoError::Jpeg);
        }
        let next = if marker == SOS {
            plan.scans
                .iter()
                .find(|scan| scan.entropy.start == body.end)
                .ok_or(StegoError::Jpeg)?
                .entropy
                .end
        } else {
            body.end
        };
        out.push(Segment {
            marker,
            at,
            length,
            body,
        });
        at = next;
    }
    Ok(out)
}

/// Apple's table of restart places, if the header has one. Of two tables neither is known to be
/// the one a reader takes, so the form is not known.
fn restart_table(bytes: &[u8], plan: &Plan, segments: &[Segment]) -> Option<RestartTable> {
    let scans: Vec<Range<usize>> = plan.scans.iter().map(|scan| scan.entropy.clone()).collect();
    let mut table = None;
    for segment in segments
        .iter()
        .filter(|s| s.marker == APP10 && bytes[s.body.clone()].starts_with(restarts::TAG))
    {
        table = Some(match table {
            Some(_) => RestartTable::Unknown,
            None => RestartTable::read(bytes, segment.body.clone(), &scans),
        });
    }
    table
}

/// Whether an application segment or a comment holds the file's length as a 32-bit number, as
/// Qualcomm's debug metadata does on some Xiaomi phones: a new length would leave it stale, so the
/// file keeps its length. A chance match only costs that.
fn holds_length(bytes: &[u8], segments: &[Segment]) -> bool {
    let Ok(length) = u32::try_from(bytes.len()) else {
        return false;
    };
    let (little, big) = (length.to_le_bytes(), length.to_be_bytes());
    segments
        .iter()
        .filter(|s| (0xE0..=0xEF).contains(&s.marker) || s.marker == COM)
        .any(|s| {
            bytes[s.body.clone()]
                .windows(4)
                .any(|w| w == little || w == big)
        })
}

/// Whether a segment of any kind (application data, a comment, a table) lies between the last
/// scan and the end marker: inside what a camera or editor wrote as the image (DEVIATIONS.md H17).
fn after_last_scan(segments: &[Segment]) -> bool {
    segments
        .iter()
        .rposition(|s| s.marker == SOS)
        .is_some_and(|last| last + 1 < segments.len())
}

/// An image after the main one that the parser cannot read (progressive, 12-bit, damaged) is
/// data the crate does not follow, kept as found; it is not the main image's fault.
fn embedded(error: StegoError) -> StegoError {
    match error {
        StegoError::Memory => error,
        _ => StegoError::Metadata,
    }
}

/// Whether some region or field of the file must keep its place or size: anything after the main
/// image's end marker, a field that holds the file's length (`primary`: an XMP container's length
/// of the main image), or a segment between the last scan and the end marker. The strict setting
/// keeps the length then, and takes a new one otherwise.
fn fixed(bytes: &[u8], plan: &Plan, segments: &[Segment], primary: bool) -> bool {
    plan.end < bytes.len() || holds_length(bytes, segments) || after_last_scan(segments) || primary
}

/// The photo's extra data and the fields that point at it.
pub(crate) struct Container {
    mpf: Option<Mpf>,
    previews: Vec<Preview>,
    primary_length: Vec<PrimaryLength>,
    /// Where an aligning camera puts the first block after the main image.
    placement: Option<Placement>,
    /// Whether a new length of the main image keeps the layout after it as the camera writes it.
    writable: bool,
    /// Whether the camera leaves bytes of its memory in the file, pieces of earlier photos.
    memory: bool,
    tail: Tail,
    /// Apple's table of where the main scan's restart intervals start.
    restarts: Option<RestartTable>,
    /// Whether data or a field this crate does not follow is kept as found.
    as_found: bool,
    /// Whether XMP describes gain maps the file no longer has (DEVIATIONS.md H20).
    map_gone: bool,
    /// Images besides the main one that the MPF index of a photo kept as found declares.
    found_images: usize,
    /// Whether some region or field must keep its place or size ([`fixed`]).
    fixed: bool,
    /// Whether a segment lies between the last scan and the end marker ([`after_last_scan`]).
    after_scans: bool,
    /// Whether a block follows the image at a place an aligning camera chose, or one that does
    /// not show whether it did: `auto` keeps the length then (DEVIATIONS.md C1 to C8).
    aligned: bool,
    /// Whether the camera's own image authentication is on (DEVIATIONS.md H18): the photo opens
    /// and reads, and every setting refuses to write into it (`Signed`).
    authenticated: bool,
    /// Why the camera's records say it saved a RAW file with the photo.
    raw: Option<RawReason>,
}

/// An image of an MPF index: where its size and offset fields are, and its bytes.
struct Image {
    size_at: usize,
    offset_at: usize,
    range: Range<usize>,
    /// The first entry's size that some cameras leave stale; kept as it was.
    stale_size: bool,
}

struct Mpf {
    /// The position MPF offsets count from: the index's byte-order mark.
    base: usize,
    little: bool,
    images: Vec<Image>,
}

/// The decimal `Item:Length` of the primary image in an XMP container, and its segment.
struct PrimaryLength {
    text: Range<usize>,
    segment_length_at: usize,
    segment_length: usize,
}

/// An Ultra HDR (`GContainer`) directory as read from XMP.
#[derive(Default)]
struct Items {
    primary_length: Vec<PrimaryLength>,
    primary_seen: bool,
    primary_padding: usize,
    /// Each gain map's length and padding, in file order.
    auxiliary: Vec<(usize, usize)>,
    motion_video: bool,
}

impl Container {
    /// Reads every segment of the header up to the end of the image, then the data after it. A
    /// file with data or a field this crate does not follow is kept as found; one with a content
    /// credential, a video or a second large picture of the same moment is refused.
    pub(crate) fn read(bytes: &[u8], plan: &Plan) -> Result<Self, StegoError> {
        let segments = segments(bytes, plan)?;
        if segments
            .iter()
            .any(|s| signed(s.marker, &bytes[s.body.clone()]))
        {
            return Err(StegoError::Signed);
        }
        if segments
            .iter()
            .any(|s| s.marker == APP1 && declares_picture(&bytes[s.body.clone()]))
        {
            return Err(StegoError::SecondPicture);
        }
        // A camera's own image authentication stops writing only: a photo written before this
        // check existed still opens and reads.
        let authenticated = segments
            .iter()
            .any(|s| refusals::authenticated(bytes, s.marker, &bytes[s.body.clone()]));
        let container = match Self::known(bytes, plan, &segments) {
            Err(why @ (StegoError::Metadata | StegoError::TrailingData)) => {
                Self::kept_as_found(bytes, plan, &segments, why)
            }
            other => other,
        };
        container.map(|found| Self {
            authenticated,
            ..found
        })
    }

    /// A file whose data and fields this crate does not all follow: everything but the scans
    /// and Apple's table of restart places is kept byte for byte, so that it is written only with
    /// its length kept. A video or a second large picture in what is kept is refused, as a
    /// near-duplicate of the scene. Data after the image that was not followed (`why`) may be a
    /// camera's memory.
    fn kept_as_found(
        bytes: &[u8],
        plan: &Plan,
        segments: &[Segment],
        why: StegoError,
    ) -> Result<Self, StegoError> {
        let after = &bytes[plan.end..];
        if let Some(error) = media_box(after) {
            return Err(error);
        }
        if holds_picture(after, (plan.frame.width, plan.frame.height))? {
            return Err(StegoError::SecondPicture);
        }
        let tail = if after.is_empty() {
            Tail::None
        } else if after.iter().all(|&b| b == 0) {
            Tail::Zeros
        } else {
            Tail::AsFound
        };
        let body = |marker: u8, name: &[u8]| {
            segments
                .iter()
                .find(|s| s.marker == marker && bytes[s.body.clone()].starts_with(name))
                .map(|s| s.body.start + name.len()..s.body.end)
        };
        let camera = body(APP1, EXIF).map_or((None, None), |b| preview::camera(&bytes[b]));
        let camera = (camera.0.as_deref(), camera.1.as_deref());
        let found_images = body(APP2, MPF)
            .and_then(|b| Mpf::declared(&bytes[b]))
            .map_or(0, |n| n.saturating_sub(1));
        Ok(Self {
            mpf: None,
            previews: Vec::new(),
            primary_length: Vec::new(),
            placement: None,
            writable: false,
            // Data not followed after the image, or kept data of a camera known to leave memory.
            memory: tail == Tail::AsFound
                && (why == StegoError::TrailingData || placement::leaves_memory(camera)),
            tail,
            restarts: restart_table(bytes, plan, segments),
            as_found: true,
            map_gone: false,
            found_images,
            fixed: fixed(bytes, plan, segments, false),
            after_scans: after_last_scan(segments),
            aligned: false,
            authenticated: false,
            raw: None,
        })
    }

    /// The layout of a file whose every field and every byte after the image this crate follows.
    fn known(bytes: &[u8], plan: &Plan, segments: &[Segment]) -> Result<Self, StegoError> {
        let mut mpf = None;
        let mut previews = Vec::new();
        let mut items = Items::default();
        let mut camera = (None, None);
        let mut tables = None;
        let mut qualcomm = false;
        // With nothing after the image, no field can point at data that moves: an EXIF or XMP
        // block this crate cannot follow is then kept as it is.
        let tail_free = plan.end == bytes.len();
        for segment in segments {
            let (marker, at, length) = (segment.marker, segment.at, segment.length);
            let body = segment.body.clone();
            let data = &bytes[body.clone()];
            match marker {
                APP2 if data.starts_with(MPF) => {
                    if mpf.is_some() {
                        return Err(StegoError::Metadata);
                    }
                    mpf = Some(Mpf::read(
                        bytes,
                        body.start + MPF.len(),
                        body.end,
                        plan.end,
                    )?);
                }
                APP1 if data.starts_with(EXIF) => {
                    let tiff = &data[EXIF.len()..];
                    if camera.0.is_none() {
                        camera = preview::camera(tiff);
                    }
                    match Preview::read(bytes, body.start + EXIF.len(), body.end) {
                        Ok(found) => previews.extend(found),
                        Err(_) if tail_free => {}
                        Err(error) => return Err(error),
                    }
                    if previews.len() > MAX_IMAGES {
                        return Err(StegoError::Metadata);
                    }
                    // A preview that starts inside the image would move with the scan.
                    if previews
                        .iter()
                        .any(|p| p.range.end > body.end && p.block_start() < plan.end)
                    {
                        return Err(StegoError::Metadata);
                    }
                }
                APP1 if data.starts_with(XMP) => {
                    let read = read_xmp(
                        bytes,
                        body.start + XMP.len()..body.end,
                        (at, length),
                        plan.end,
                        &mut items,
                    );
                    if let Err(error) = read
                        && !tail_free
                    {
                        return Err(error);
                    }
                }
                // OnePlus's Qualcomm camera debug records, which come with its buffer's rest.
                APP4 if data.starts_with(b"Qualcomm Camera Debug") => qualcomm = true,
                // Sony counts its alignment from here.
                DQT if tables.is_none() => tables = Some(at - 2),
                _ => {}
            }
        }
        if items.motion_video {
            return Err(StegoError::Video);
        }
        let images = mpf.as_ref().map_or_else(
            || std::iter::once(0..plan.end).collect(),
            |m| m.images.iter().map(|i| i.range.clone()).collect(),
        );
        let ranges = physical_ranges(bytes, images, &previews)?;
        // A preview or an extra image larger than half the photo is a near-duplicate of the scene.
        let size = (plan.frame.width, plan.frame.height);
        for range in ranges.iter().filter(|r| r.start >= plan.end) {
            if holds_picture(&bytes[range.clone()], size)? {
                return Err(StegoError::SecondPicture);
            }
        }
        let map_gone = tail_free && ranges.len() == 1 && items.forget_maps();
        let end = items.end(&ranges, bytes.len())?;
        let camera = (camera.0.as_deref(), camera.1.as_deref());
        let rest = placement::last_sector_rest(bytes.len(), end);
        let placement = match ranges.get(1) {
            Some(block) => {
                Placement::read(bytes, (plan.end, block.start), tables, camera, rest.clone())?
            }
            None => None,
        };
        // An XMP container counts its padding; a gap that changes would contradict it.
        if placement.is_some() && (items.primary_padding != 0 || !items.auxiliary.is_empty()) {
            return Err(StegoError::Metadata);
        }
        // A block whose place does not show the camera's rule keeps the length (DEVIATIONS.md C4,
        // C8): right at the image's end for a maker that aligns on its measured models, or after
        // a gap of zeros too short to be alignment that no XMP padding counts.
        let ambiguous = placement.is_none()
            && ranges
                .get(1)
                .is_some_and(|block| match block.start - plan.end {
                    0 => placement::aligns(camera.0),
                    gap => gap != items.primary_padding,
                });
        let mut raw = None;
        let tail = if end == bytes.len() {
            Tail::None
        } else if placement.as_ref().is_some_and(Placement::sectors) && !rest.is_empty() {
            Tail::SectorRest
        } else if bytes[end..].iter().all(|&b| b == 0) {
            Tail::Zeros
        } else {
            let found = trailer::read(bytes, end, camera, qualcomm)?;
            raw = found.raw;
            Tail::Trailer(found.kind)
        };
        // A record of a kind not known may hold anything, as older Galaxy phones put a Motion
        // Photo's video in one: its bytes are searched for a video and a second picture.
        if tail == Tail::Trailer(Trailer::SamsungSuspect) {
            if let Some(error) = media_box(&bytes[end..]) {
                return Err(error);
            }
            if holds_picture(&bytes[end..], size)? {
                return Err(StegoError::SecondPicture);
            }
        }
        let gaps_blank = gaps_blank(bytes, &ranges);
        // OnePlus's buffer rest is its memory too, and moves with every new length. A suspect
        // record, which may check the image, stays at its place.
        let oneplus = tail == Tail::Trailer(Trailer::OnePlusBuffer);
        let writable = placement.as_ref().is_none_or(Placement::writable)
            && !ambiguous
            && gaps_blank
            && !oneplus
            && tail != Tail::Trailer(Trailer::SamsungSuspect)
            && !holds_length(bytes, segments);
        let aligned = placement.is_some() || ambiguous;
        let memory = placement
            .as_ref()
            .is_some_and(|p| !p.clears_all() || !p.rest_blank())
            || oneplus
            || !gaps_blank;
        let fixed = fixed(bytes, plan, segments, !items.primary_length.is_empty());
        Ok(Self {
            mpf,
            previews,
            primary_length: items.primary_length,
            placement,
            writable,
            memory,
            tail,
            restarts: restart_table(bytes, plan, segments),
            as_found: false,
            map_gone,
            found_images: 0,
            fixed,
            after_scans: after_last_scan(segments),
            aligned,
            authenticated: false,
            raw,
        })
    }

    /// The data after the last image.
    pub(crate) const fn tail(&self) -> Tail {
        self.tail
    }

    /// Whether a rewritten scan keeps the file as the camera writes it: `Signed` when the camera's
    /// own image authentication is on, `Metadata` when Apple's table of restart places has a form
    /// not known, `Layout` when the layout after the image cannot follow a new length or is kept
    /// as found.
    pub(crate) const fn writable(&self) -> Result<(), StegoError> {
        if self.authenticated {
            Err(StegoError::Signed)
        } else if matches!(self.restarts, Some(RestartTable::Unknown)) {
            Err(StegoError::Metadata)
        } else if self.writable {
            Ok(())
        } else {
            Err(StegoError::Layout)
        }
    }

    /// Whether data or a field this crate does not follow is kept as found.
    pub(crate) const fn as_found(&self) -> bool {
        self.as_found
    }

    /// Whether XMP describes gain maps the file no longer has: kept as it is, and refused by the
    /// strict setting (DEVIATIONS.md H20).
    pub(crate) const fn map_gone(&self) -> bool {
        self.map_gone
    }

    /// Whether the file holds nothing but its image and a basic header: no extra image, preview,
    /// XMP container item, aligned block, table of restart places or data after the image, and
    /// no field that stops a new length.
    pub(crate) fn plain(&self) -> bool {
        self.mpf.is_none()
            && self.previews.is_empty()
            && self.primary_length.is_empty()
            && self.placement.is_none()
            && self.restarts.is_none()
            && !self.as_found
            && !self.map_gone
            && self.tail == Tail::None
            && self.writable
            && !self.after_scans
    }

    /// Whether some region or field must keep its place or size: anything after the main image,
    /// a field that holds the file's or the main image's length, or a segment between the last
    /// scan and the end marker.
    pub(crate) const fn must_keep_place(&self) -> bool {
        self.fixed
    }

    /// Whether a record after the image may check it: Samsung's SEF trailer with a record of a
    /// kind not known to hold scalars (DEVIATIONS.md T3).
    pub(crate) fn suspect_record(&self) -> bool {
        self.tail == Tail::Trailer(Trailer::SamsungSuspect)
    }

    /// Why the camera's records say it saved a RAW file with the photo: Samsung's SEF record of
    /// the capture mode. Data kept as found is not read for it.
    pub(crate) const fn raw_reason(&self) -> Option<RawReason> {
        self.raw
    }

    /// Whether a block follows the image where an aligning camera put it, or where it does not
    /// show whether one did (DEVIATIONS.md C1 to C8).
    pub(crate) const fn aligned(&self) -> bool {
        self.aligned
    }

    /// Whether the camera leaves bytes of its memory in the file.
    pub(crate) const fn camera_memory(&self) -> bool {
        self.memory
    }

    /// Whether Apple's table of restart places, if the photo has one, describes its scan.
    pub(crate) const fn restarts_true(&self) -> bool {
        matches!(self.restarts, None | Some(RestartTable::True(_)))
    }

    /// Whether the photo has Apple's table of restart places.
    pub(crate) const fn restart_table(&self) -> bool {
        self.restarts.is_some()
    }

    /// Whether Apple's table of restart places is of the known form but misses the markers.
    pub(crate) const fn restarts_stale(&self) -> bool {
        matches!(self.restarts, Some(RestartTable::Stale))
    }

    /// Images and blocks besides the main one: MPF entries and what the EXIF block points at; for
    /// a photo kept as found, what its MPF index declares.
    pub(crate) fn extra_images(&self) -> usize {
        self.mpf.as_ref().map_or(0, |m| m.images.len() - 1)
            + self.previews.len()
            + self.found_images
    }

    /// The file with the `patches` of its scans applied, every field that points at moved data
    /// rewritten and Apple's table of restart places written again. `primary_end` is one past the
    /// main image's end marker.
    pub(crate) fn write(
        &self,
        bytes: &[u8],
        primary_end: usize,
        mut patches: Vec<Patch>,
    ) -> Result<Vec<u8>, StegoError> {
        // XMP lengths are decimal: a new width moves everything after it, so they settle first.
        let scans = patches.len();
        let mut stable = false;
        for _ in 0..RELOCATION_STEPS {
            let new_primary = moved(primary_end, &patches)?;
            let mut replacements = Vec::new();
            for primary in &self.primary_length {
                replacements.extend(primary.replacements(new_primary)?);
            }
            let unchanged = patches.len() - scans == replacements.len()
                && patches[scans..]
                    .iter()
                    .zip(&replacements)
                    .all(|(a, b)| a.bytes == b.bytes);
            patches.truncate(scans);
            patches.extend(replacements);
            if unchanged {
                stable = true;
                break;
            }
        }
        if !stable {
            return Err(StegoError::Metadata);
        }
        // Taken before a gap is inserted right after the main image, which it does not belong to.
        let new_primary = moved(primary_end, &patches)?;
        // A new length moves what follows the image; an image of the same length keeps all of it
        // (the unchanged photo's own check), however its camera lays the file out.
        let changed = new_primary != primary_end;
        if changed && !self.writable {
            return Err(StegoError::Layout);
        }
        // An aligning camera's block goes where the camera would put it; the gap is refilled.
        if let Some(placement) = self.placement.as_ref().filter(|_| changed) {
            let (end, block) = placement.span();
            let origin = moved(placement.origin(), &patches)?;
            let (_, gap) = placement.gap(new_primary, origin)?;
            patches.push(Patch {
                range: end..block,
                bytes: gap,
            });
        }
        let mut fields = Vec::new();
        if let Some(mpf) = &self.mpf {
            mpf.relocate(bytes, &patches, new_primary, &mut fields)?;
        }
        patches.extend(fields);
        for preview in &self.previews {
            preview.relocate(bytes, &mut patches)?;
        }
        if let Some(table) = &self.restarts {
            let entries = table.rewrite(bytes, &patches[..scans])?;
            patches.extend(entries);
        }
        apply(bytes, patches)
    }
}

impl PrimaryLength {
    /// The new decimal text and, when its width changes, the new segment length.
    fn replacements(&self, value: usize) -> Result<Vec<Patch>, StegoError> {
        let text = value.to_string().into_bytes();
        let length = self
            .segment_length
            .checked_sub(self.text.len())
            .and_then(|n| n.checked_add(text.len()))
            .and_then(|n| u16::try_from(n).ok())
            .ok_or(StegoError::Metadata)?;
        let mut replacements = vec![Patch {
            range: self.text.clone(),
            bytes: text,
        }];
        if usize::from(length) != self.segment_length {
            replacements.push(Patch {
                range: self.segment_length_at..self.segment_length_at + 2,
                bytes: length.to_be_bytes().to_vec(),
            });
        }
        Ok(replacements)
    }
}

impl Items {
    /// Forgets the gain maps of a file that has none left, and says whether XMP described any. An
    /// editor that drops them can leave their lengths there; with nothing after the image they
    /// point at nothing, and no new length of the image makes them any falser (DEVIATIONS.md H20).
    fn forget_maps(&mut self) -> bool {
        let described = !self.auxiliary.is_empty();
        if described {
            self.auxiliary.clear();
            self.primary_padding = 0;
        }
        described
    }

    /// One past the last image and its padding, checking each declared gain map against the
    /// images found.
    fn end(&self, ranges: &[Range<usize>], file_length: usize) -> Result<usize, StegoError> {
        if self.auxiliary.is_empty() {
            if self.primary_padding != 0 && ranges.len() != 1 {
                return Err(StegoError::Metadata);
            }
            return ranges
                .last()
                .ok_or(StegoError::Metadata)?
                .end
                .checked_add(self.primary_padding)
                .filter(|n| *n <= file_length)
                .ok_or(StegoError::Metadata);
        }
        if self.auxiliary.len() != ranges.len() - 1 {
            return Err(StegoError::Metadata);
        }
        let mut end = ranges[0]
            .end
            .checked_add(self.primary_padding)
            .ok_or(StegoError::Metadata)?;
        for ((length, padding), range) in self.auxiliary.iter().zip(&ranges[1..]) {
            if range.start != end || range.len() != *length {
                return Err(StegoError::Metadata);
            }
            end = range
                .end
                .checked_add(*padding)
                .ok_or(StegoError::Metadata)?;
        }
        if end > file_length {
            return Err(StegoError::Metadata);
        }
        Ok(end)
    }
}

/// Whether the gaps between the blocks after the main image are blank: they move with the blocks,
/// and only blank ones may.
fn gaps_blank(bytes: &[u8], ranges: &[Range<usize>]) -> bool {
    ranges.get(1..).unwrap_or_default().windows(2).all(|pair| {
        let gap = &bytes[pair[0].end..pair[1].start];
        gap.is_empty() || placement::blank([gap, &[]], 1).is_some()
    })
}

/// The images' physical ranges, outermost first: MPF images may not overlap, and a preview
/// may sit inside one (Sony's) or stand alone. Each is checked to be one whole JPEG.
fn physical_ranges(
    bytes: &[u8],
    mut ranges: Vec<Range<usize>>,
    previews: &[Preview],
) -> Result<Vec<Range<usize>>, StegoError> {
    ranges.sort_unstable_by_key(|range| range.start);
    if ranges.windows(2).any(|pair| pair[1].start < pair[0].end) {
        return Err(StegoError::Metadata);
    }
    let indexed = ranges.len();
    for reference in previews {
        // Sony's virtual preview must be exactly one of the MPF images.
        if reference.mpf_alias && !ranges[1..indexed].contains(&reference.range) {
            return Err(StegoError::Metadata);
        }
        if reference.jpeg {
            let image = Plan::read(&bytes[reference.range.clone()]).map_err(embedded)?;
            if image.end != reference.range.len() {
                return Err(StegoError::Metadata);
            }
        }
        ranges.push(reference.range.clone());
    }
    ranges.sort_unstable_by_key(|range| (range.start, std::cmp::Reverse(range.end)));
    let mut covered_end = 0;
    ranges.retain(|range| {
        if range.end <= covered_end {
            return false;
        }
        covered_end = range.end;
        true
    });
    for pair in ranges.windows(2) {
        // MPF allows gaps between images, never an overlap.
        if pair[1].start < pair[0].end {
            return Err(StegoError::Metadata);
        }
        // A data block that is not an image (OM System's focus block) has its own checks.
        if previews.iter().any(|p| !p.jpeg && p.range == pair[1]) {
            continue;
        }
        let auxiliary = Plan::read(&bytes[pair[1].clone()]).map_err(embedded)?;
        if auxiliary.end != pair[1].len() {
            return Err(StegoError::Metadata);
        }
    }
    // A preview's named start (Sony's prefix) may not lie in another image.
    for reference in previews {
        if ranges
            .iter()
            .any(|range| range.end <= reference.range.start && reference.block_start() < range.end)
        {
            return Err(StegoError::Metadata);
        }
    }
    Ok(ranges)
}

impl Mpf {
    /// The number of images the MPF index `data` declares, the rest of it unchecked.
    fn declared(data: &[u8]) -> Option<usize> {
        let little = match data.get(..2)? {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        let ifd = number32(data, 4, little).ok()? as usize;
        let count = usize::from(number16(data, ifd, little).ok()?).min(MAX_TAGS);
        (0..count).find_map(|i| {
            let at = ifd + 2 + i * 12;
            (number16(data, at, little).ok()? == NUMBER_IMAGES)
                .then(|| number32(data, at + 8, little).ok())
                .flatten()
                .map(|n| (n as usize).min(MAX_IMAGES))
        })
    }

    /// The MPF index at `bytes[base..end]` (CIPA DC-007): offsets count from `base`, the first
    /// image is the main one and ends at `primary_end`; every other image is one whole JPEG.
    fn read(bytes: &[u8], base: usize, end: usize, primary_end: usize) -> Result<Self, StegoError> {
        let data = bytes.get(base..end).ok_or(StegoError::Metadata)?;
        let little = match data.get(..2) {
            Some(b"II") => true,
            Some(b"MM") => false,
            _ => return Err(StegoError::Metadata),
        };
        if number16(data, 2, little)? != 42 {
            return Err(StegoError::Metadata);
        }
        let ifd = number32(data, 4, little)? as usize;
        let count = usize::from(number16(data, ifd, little)?);
        if count > MAX_TAGS {
            return Err(StegoError::Metadata);
        }
        let mut image_count = None;
        let mut entries = None;
        for i in 0..count {
            let at = ifd + 2 + i * 12;
            let tag = number16(data, at, little)?;
            let kind = number16(data, at + 2, little)?;
            let length = number32(data, at + 4, little)? as usize;
            let value = number32(data, at + 8, little)? as usize;
            if tag == NUMBER_IMAGES
                && (kind != 4 || length != 1 || image_count.replace(value).is_some())
            {
                return Err(StegoError::Metadata);
            }
            if tag == ENTRIES && (kind != 7 || entries.replace((length, value)).is_some()) {
                return Err(StegoError::Metadata);
            }
        }
        let count = image_count.ok_or(StegoError::Metadata)?;
        let (length, offset) = entries.ok_or(StegoError::Metadata)?;
        if !(1..=MAX_IMAGES).contains(&count)
            || length != count * MP_ENTRY
            || offset.checked_add(length).is_none_or(|v| v > data.len())
        {
            return Err(StegoError::Metadata);
        }
        let mut images = Vec::with_capacity(count);
        for i in 0..count {
            let at = offset + i * MP_ENTRY;
            let size = number32(data, at + 4, little)? as usize;
            let relative = number32(data, at + 8, little)? as usize;
            let (start, finish) = if i == 0 {
                if relative != 0 {
                    return Err(StegoError::Metadata);
                }
                // The main image ends where its scan says, whatever its stale size field says.
                (0, primary_end)
            } else {
                let start = base.checked_add(relative).ok_or(StegoError::Metadata)?;
                (start, start.checked_add(size).ok_or(StegoError::Metadata)?)
            };
            if (i != 0 && size < 4)
                || finish > bytes.len()
                || bytes.get(start..start + 2) != Some(&[255, 216])
                || bytes.get(finish - 2..finish) != Some(&[255, 217])
            {
                return Err(StegoError::Metadata);
            }
            images.push(Image {
                size_at: base + at + 4,
                offset_at: base + at + 8,
                range: start..finish,
                stale_size: i == 0 && size != primary_end,
            });
        }
        Ok(Self {
            base,
            little,
            images,
        })
    }

    /// The size and offset fields of every image, rewritten where the scans moved them;
    /// `primary_end` is the main image's new end.
    fn relocate(
        &self,
        bytes: &[u8],
        patches: &[Patch],
        primary_end: usize,
        fields: &mut Vec<Patch>,
    ) -> Result<(), StegoError> {
        let base = moved(self.base, patches)?;
        for (i, image) in self.images.iter().enumerate() {
            let start = moved(image.range.start, patches)?;
            let end = if i == 0 {
                primary_end
            } else {
                moved(image.range.end, patches)?
            };
            let size = u32::try_from(end - start).map_err(|_| StegoError::Metadata)?;
            let offset = if i == 0 {
                0
            } else {
                u32::try_from(start.checked_sub(base).ok_or(StegoError::Metadata)?)
                    .map_err(|_| StegoError::Metadata)?
            };
            for (at, value) in [(image.size_at, size), (image.offset_at, offset)] {
                if at == image.size_at && image.stale_size {
                    continue;
                }
                let encoded = if self.little {
                    value.to_le_bytes()
                } else {
                    value.to_be_bytes()
                };
                if bytes[at..at + 4] != encoded {
                    fields.push(Patch {
                        range: at..at + 4,
                        bytes: encoded.to_vec(),
                    });
                }
            }
        }
        Ok(())
    }
}

/// The Ultra HDR directory of one XMP packet: the primary image, gain maps and motion videos.
/// Any other item with a length is refused.
fn read_xmp(
    bytes: &[u8],
    range: Range<usize>,
    segment: (usize, usize),
    primary_end: usize,
    items: &mut Items,
) -> Result<(), StegoError> {
    let packet = std::str::from_utf8(&bytes[range.clone()]).map_err(|_| StegoError::Metadata)?;
    // OM System packets end with one NUL outside the XML.
    let text = packet.strip_suffix('\0').unwrap_or(packet);
    // Every node takes source bytes, so the packet's length bounds the tree; no DTD expands it.
    let nodes_limit = u32::try_from(text.len() + 1).map_err(|_| StegoError::Metadata)?;
    let document = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit,
            ..Default::default()
        },
    )
    .map_err(|_| StegoError::Metadata)?;
    for node in document.descendants().filter(roxmltree::Node::is_element) {
        // Older Pixel files declare their video outside the container, as an attribute or an
        // element of the camera namespace.
        let video = |name| {
            node.attribute((CAMERA_NS, name)) == Some("1")
                || (node.tag_name().namespace() == Some(CAMERA_NS)
                    && node.tag_name().name() == name
                    && node.text().map(str::trim) == Some("1"))
        };
        if video("MicroVideo") || video("MotionPhoto") {
            items.motion_video = true;
        }
        let semantic = node.attribute((CONTAINER_NS, "Semantic"));
        let length = node
            .attributes()
            .find(|a| a.namespace() == Some(CONTAINER_NS) && a.name() == "Length");
        let padding = node
            .attribute((CONTAINER_NS, "Padding"))
            .map(decimal)
            .transpose()?
            .unwrap_or(0);
        let mime = node.attribute((CONTAINER_NS, "Mime"));
        match semantic {
            Some("Primary") => {
                if std::mem::replace(&mut items.primary_seen, true) || mime != Some("image/jpeg") {
                    return Err(StegoError::Metadata);
                }
                items.primary_padding = padding;
                if let Some(length) = length {
                    let value = decimal(length.value())?;
                    let span = length.range_value();
                    if &text[span.clone()] != length.value() || (value != 0 && value != primary_end)
                    {
                        return Err(StegoError::Metadata);
                    }
                    if value != 0 {
                        items.primary_length.push(PrimaryLength {
                            text: range.start + span.start..range.start + span.end,
                            segment_length_at: segment.0,
                            segment_length: segment.1,
                        });
                    }
                }
            }
            Some("MotionPhoto") => items.motion_video = true,
            Some("GainMap") => {
                let value = decimal(length.ok_or(StegoError::Metadata)?.value())?;
                if !items.primary_seen
                    || value == 0
                    || items.auxiliary.len() >= MAX_IMAGES - 1
                    || mime != Some("image/jpeg")
                {
                    return Err(StegoError::Metadata);
                }
                items.auxiliary.push((value, padding));
            }
            _ if length.is_some() || padding != 0 => return Err(StegoError::TrailingData),
            _ => {}
        }
    }
    Ok(())
}

/// A decimal of at most ten digits.
fn decimal(text: &str) -> Result<usize, StegoError> {
    if text.is_empty() || text.len() > 10 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(StegoError::Metadata);
    }
    text.parse().map_err(|_| StegoError::Metadata)
}

fn number16(bytes: &[u8], at: usize, little: bool) -> Result<u16, StegoError> {
    let two = bytes
        .get(at..at.checked_add(2).ok_or(StegoError::Metadata)?)
        .ok_or(StegoError::Metadata)?;
    Ok(if little {
        u16::from_le_bytes([two[0], two[1]])
    } else {
        u16::from_be_bytes([two[0], two[1]])
    })
}

fn number32(bytes: &[u8], at: usize, little: bool) -> Result<u32, StegoError> {
    let four = bytes
        .get(at..at.checked_add(4).ok_or(StegoError::Metadata)?)
        .ok_or(StegoError::Metadata)?;
    let value = [four[0], four[1], four[2], four[3]];
    Ok(if little {
        u32::from_le_bytes(value)
    } else {
        u32::from_be_bytes(value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_that_cannot_be_kept_stops_any_new_length_at_the_write_itself() {
        let container = Container {
            mpf: None,
            previews: Vec::new(),
            primary_length: Vec::new(),
            placement: None,
            writable: false,
            memory: true,
            tail: Tail::Trailer(Trailer::OnePlusBuffer),
            restarts: None,
            as_found: false,
            map_gone: false,
            found_images: 0,
            fixed: true,
            after_scans: false,
            aligned: false,
            authenticated: false,
            raw: None,
        };
        let bytes: Vec<u8> = (0..100).collect();
        let scan = |length: usize| {
            vec![Patch {
                range: 10..20,
                bytes: vec![7; length],
            }]
        };
        assert_eq!(
            container.write(&bytes, 80, scan(5)).err(),
            Some(StegoError::Layout)
        );
        let same = container.write(&bytes, 80, scan(10)).unwrap();
        assert_eq!((same.len(), &same[10..20]), (100, &[7; 10][..]));
    }
}
