//! What a photo holds besides its main image, and how it stays right when the scan changes: known
//! extra images, previews and trailers are kept byte for byte and every field that points at moved
//! data is rewritten; anything else is kept as found, the photo then written with its length kept.
//! A content credential, a video or a second large picture of the scene is refused. Details:
//! docs/TECHNICAL.md, "Data after the image".

mod mpf;
mod placement;
mod preview;
mod refusals;
mod restarts;
mod trailer;
mod xmp;

use super::edit::{Patch, apply, moved};
use super::syntax::{Plan, past_zeros};
use crate::{RawReason, StegoError};
use mpf::Mpf;
use placement::Placement;
use preview::Preview;
use refusals::{declares_picture, holds_picture, media_box, signed};
use restarts::RestartTable;
use std::ops::Range;
pub(crate) use trailer::Trailer;
use xmp::{Items, Packet, PrimaryLength};

const EXIF: &[u8] = b"Exif\0\0";
const MPF: &[u8] = b"MPF\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

const MAX_IMAGES: usize = 32;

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

/// An image after the main one that the parser cannot read (arithmetic coding, 12-bit, damaged) is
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
    /// Whether an XMP container describes what the file does not have: extra data with nothing
    /// after the image, or another length of the main image (DEVIATIONS.md H20).
    stale_items: bool,
    /// Whether XMP has container items at all, whatever they say.
    items: bool,
    /// Whether XMP declares a video behind a fault, or in a photo kept as found
    /// (DEVIATIONS.md H7, H22): the photo opens and reads, and every setting refuses to write into
    /// it (`Video`).
    late_video: bool,
    /// Whether the main image's end marker ends the file.
    image_only: bool,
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

/// The XMP packet that `segment` holds.
const fn packet(segment: &Segment) -> Packet {
    Packet {
        range: segment.body.start + XMP.len()..segment.body.end,
        segment_length_at: segment.at,
        segment_length: segment.length,
    }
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
        // No fault stops the search for a video here: such a photo still opens and reads, as it
        // did before, and nothing is written into it (DEVIATIONS.md H7, H22).
        let mut items = Items::default();
        for segment in segments {
            if segment.marker == APP1 && bytes[segment.body.clone()].starts_with(XMP) {
                items.read(bytes, &packet(segment), plan.end, true)?;
            }
        }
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
            stale_items: false,
            items: false,
            late_video: items.motion_video || items.late_video,
            image_only: after.is_empty(),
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
        // With nothing after the image, no field can point at data that moves: an EXIF block or
        // XMP packet, or a part of one, that this crate cannot follow is then kept as it is.
        let tail_free = plan.end == bytes.len();
        for segment in segments {
            let (marker, at) = (segment.marker, segment.at);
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
                        .any(|p| p.range.end > body.end && p.block().start < plan.end)
                    {
                        return Err(StegoError::Metadata);
                    }
                }
                APP1 if data.starts_with(XMP) => {
                    items.read(bytes, &packet(segment), plan.end, tail_free)?;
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
        let stale_items = tail_free && items.forget_absent();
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
            stale_items,
            items: items.any,
            late_video: items.late_video,
            image_only: tail_free,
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
    /// own image authentication is on, `Video` when XMP declares a video behind a fault or in
    /// a photo kept as found, `Metadata` when Apple's table of restart places has a form not known, `Layout` when
    /// the layout after the image cannot follow a new length or is kept as found. The unchanged
    /// photo's own check when it is opened asks none of it ([`Self::write`]).
    pub(crate) const fn writable(&self) -> Result<(), StegoError> {
        if self.authenticated {
            Err(StegoError::Signed)
        } else if self.late_video {
            Err(StegoError::Video)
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

    /// Whether an XMP container describes what the file does not have: kept as it is, and refused
    /// by the strict setting (DEVIATIONS.md H20).
    pub(crate) const fn stale_items(&self) -> bool {
        self.stale_items
    }

    /// Whether the file holds nothing but its image and a basic header: no extra image, preview,
    /// XMP container item, aligned block, table of restart places or data after the image, and
    /// no field that stops a new length.
    pub(crate) fn plain(&self) -> bool {
        self.mpf.is_none()
            && self.previews.is_empty()
            && !self.items
            && self.placement.is_none()
            && self.restarts.is_none()
            && !self.as_found
            && self.image_only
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

    /// Images and blocks besides the main one: the MPF images and what the EXIF block points at,
    /// each counted once however many fields name it; for a photo kept as found, the number its MPF
    /// index declares.
    pub(crate) fn extra_images(&self) -> usize {
        let mut known: Vec<Range<usize>> = Vec::with_capacity(self.previews.len());
        for block in self.previews.iter().map(Preview::block) {
            if !known.contains(&block) {
                known.push(block);
            }
        }
        // An MPF image may be the whole of such a block or the JPEG inside it.
        let indexed = self.mpf.as_ref().map_or(0, |mpf| {
            mpf.images[1..]
                .iter()
                .filter(|image| {
                    !known.contains(&image.range)
                        && self.previews.iter().all(|p| p.range != image.range)
                })
                .count()
        });
        known.len() + indexed + self.found_images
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
            let replacements = xmp::follow(&self.primary_length, new_primary)?;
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
        ranges.push(reference.block());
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
        // A block that is not one image (OM System's focus block, a Sony preview behind its
        // prefix) has its own checks.
        if previews
            .iter()
            .any(|p| p.block() == pair[1] && (!p.jpeg || p.block() != p.range))
        {
            continue;
        }
        let auxiliary = Plan::read(&bytes[pair[1].clone()]).map_err(embedded)?;
        if auxiliary.end != pair[1].len() {
            return Err(StegoError::Metadata);
        }
    }
    // Nothing else may lie in the prefix of a preview (Sony's).
    for reference in previews {
        let prefix = reference.block().start..reference.range.start;
        if previews
            .iter()
            .any(|p| p.range.start < prefix.end && prefix.start < p.range.end && !prefix.is_empty())
        {
            return Err(StegoError::Metadata);
        }
    }
    Ok(ranges)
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
            stale_items: false,
            items: false,
            late_video: false,
            image_only: false,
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
