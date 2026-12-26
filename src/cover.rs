//! A photo admitted for hiding or reading, with the facts the advanced view shows.

use crate::StegoError;
use crate::algorithm::model::DctPlane;
use crate::coding::{HIDDEN_CAP, HIDDEN_MARGIN};
use crate::content::CONTENT_HEADER;
use crate::hide::{decoy_body, largest_inner_part, largest_outer_part, slot_of};
use crate::jpeg::{COEFFICIENTS, Jpeg, Tail, Trailer};
use crate::keys::KEY_BYTES;
use crate::mode::{Mode, Settings};
use crate::parts::PART_HEADER;
use crate::record::{LENGTH_BYTES, largest_body_bits, record_bits};
use crate::sites::{Moves, Sites, check_table};
use sha2::{Digest, Sha256};
use std::borrow::Cow;

/// Most record bits per site that may move that writing takes: above it a record is refused
/// before any work. The trellis may still fail below it on a photo that carries less.
pub(crate) const MAX_BITS_PER_SITE: f64 = 0.5;
/// Record bits per site that may move that the room of a photo promises. On a 12-megapixel phone
/// photo under `frozen1` the trellis, with the record split in half between its two layers, placed
/// 0.31 bits per such site and failed from 0.35 with segments of 128 bits; a quarter keeps a
/// margin.
pub(crate) const ROOM_BITS_PER_SITE: f64 = 0.25;

/// Most record bits `sites` sites carry at [`MAX_BITS_PER_SITE`].
pub(crate) fn most_bits(sites: usize) -> usize {
    (sites as f64 * MAX_BITS_PER_SITE) as usize
}

/// The record bits `movable` sites promise in a photo's room, at [`ROOM_BITS_PER_SITE`].
pub(crate) fn room_bits(movable: usize) -> usize {
    (movable as f64 * ROOM_BITS_PER_SITE) as usize
}

/// Fewest movable sites whose room holds `bits` record bits.
pub(crate) fn sites_for_room(bits: usize) -> usize {
    (bits as f64 / ROOM_BITS_PER_SITE).ceil() as usize
}

/// Bits a hidden record may expect behind a decoy record of `decoy_bits` bits in a photo of which
/// `two_way` sites may move either way: a share of the decoy's bits, and no more than those sites,
/// since only a change that could go both ways says something by its direction; less the solver's
/// margin, within the solver's cap. The room of a photo and of a set both take it from here. An
/// expectation: how many such sites the decoy changes is known only once it is written.
pub(crate) fn hidden_bits(decoy_bits: usize, two_way: usize) -> usize {
    ((decoy_bits as f64 * HIDDEN_SHARE) as usize)
        .min(two_way)
        .saturating_sub(HIDDEN_MARGIN)
        .min(HIDDEN_CAP)
}
/// The share of a decoy's bits the hidden record can expect to use: binary STC changes about
/// one site in nine bits at low rates, and about half of the changed sites can move both ways. In a
/// photo of mostly ones far fewer can, and the share promises too much: how it falls with the
/// two-way sites is still to be measured on photos.
pub(crate) const HIDDEN_SHARE: f64 = 0.05;
const CONTEXT_LABEL: &[u8] = b"stego-core 1 photo";
/// The luminance table of T.81 table K.1 (natural order), the base of the quality estimate.
const STANDARD_LUMA: [u16; COEFFICIENTS] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

/// Facts about a photo for the advanced view.
#[derive(Clone, Debug, PartialEq)]
pub struct PhotoInfo {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// Colour components: 1 for grayscale, 3 for colour.
    pub components: usize,
    /// Chroma subsampling, such as `4:2:0`.
    pub subsampling: &'static str,
    /// The IJG quality the luminance table corresponds to, when it is a scaled standard table.
    pub quality: Option<u8>,
    /// Number of scans.
    pub scans: usize,
    /// Restart interval of the first scan that codes the luminance, in that scan's MCUs, 0 for
    /// none. Another scan of the photo may have another interval.
    pub restart_interval: usize,
    /// Non-zero AC luminance coefficients of the full blocks.
    pub nonzero_ac: usize,
    /// File size in bytes.
    pub file_bytes: usize,
    /// Images and data blocks the file holds besides the main one, kept byte for byte when it is
    /// written: MPF previews and gain maps, previews and blocks the EXIF block points at (OM
    /// System's focus block, Sony's hidden block), each counted once however many fields point at
    /// it. In a photo kept as found ([`AfterImage::AsFound`]) nothing was followed: the number is
    /// what its MPF index declares, true or not.
    pub extra_images: usize,
    /// What the file holds after its last image, kept byte for byte when it is written.
    pub after_image: AfterImage,
    /// The camera leaves bytes of its memory in its files: pieces of the photos it took before,
    /// at their own places. The photo it takes next holds pieces of this one in the same way,
    /// so whoever has the original or the photos taken just before or after can tell a written
    /// file was changed; a host says so before writing.
    pub camera_memory: bool,
}

/// What a photo holds after its last image: kinds followed, or data kept as found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterImage {
    /// Nothing.
    Nothing,
    /// Zeros, as some cameras leave.
    Zeros,
    /// The rest of the last 512-byte sector of a camera that writes whole sectors, after its
    /// aligned preview: the camera's memory. The default setting keeps the length; under
    /// `Length::Free` the photo takes a new one only when the rest is blank.
    SectorRest,
    /// Samsung's SEF records: of capture details, or with a record of a kind not known, which may
    /// check the image ([`crate::Notice::SuspectRecord`]).
    SamsungRecords,
    /// Photo Mechanic's soft edits: crop, rotation, rating.
    PhotoMechanic,
    /// The Pixel camera's debug records.
    PixelDebug,
    /// Huawei's camera trace.
    HuaweiTrace,
    /// The rest of a OnePlus camera's output buffer.
    OnePlusBuffer,
    /// Data this version does not follow, or follows only with fields that do not match the file:
    /// kept byte for byte, so that the photo is written only with its length kept.
    AsFound,
}

/// How much a photo holds in one mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capacity {
    /// The mode it was computed for.
    pub mode: Mode,
    /// Coefficients the record may change under the rule; a site that never changes carries
    /// nothing.
    pub sites: usize,
    /// Largest message the room promises, in bytes of text: placed with a margin below where the
    /// trellis stops; writing may take somewhat more.
    pub max_bytes: usize,
    /// Largest message at the settings' planned rate, in bytes of text.
    pub recommended_bytes: usize,
    /// In the decoy and nested modes, the expected room for the secret behind or inside a decoy
    /// of the recommended size; [`crate::fit`] gives it for an actual decoy. In the decoy mode it
    /// is an estimate, too high in a photo of mostly ones, and the room is known only after
    /// writing; it is none where no site may move either way.
    pub hidden_bytes: Option<usize>,
    /// About how much memory hiding in this photo alone under these settings, or reading it with
    /// any password, takes at the default work factor and with the settings' threads, in bytes;
    /// add the memory of a higher work factor. A host warns when the device has less free memory.
    pub memory_bytes: u64,
    /// The part of `memory_bytes` this photo keeps through the whole job of a set: its file and
    /// coefficients, and the new file and its coefficients, which the check that reads a set back
    /// decodes all at once. A set needs about the sum of its photos' `photo_bytes` and the largest
    /// `memory_bytes - photo_bytes` among them.
    pub photo_bytes: u64,
}

/// Roughly how much memory hiding in or reading this photo could take under any settings, from its
/// header alone, so that a host can warn before decoding it: every AC position counted as a site,
/// with balancing rounds, in the separate mode, on one thread, with a password at the default
/// [`crate::WorkFactor`] (128 MiB). A higher memory level and further threads add theirs.
/// [`Capacity::memory_bytes`] gives the figure of the settings chosen. Fails with [`StegoError::Jpeg`] or [`StegoError::JpegProfile`] when the header
/// is unreadable.
pub fn memory_estimate(bytes: &[u8]) -> Result<u64, StegoError> {
    Ok(crate::memory::bound(crate::jpeg::sizes_of_file(bytes)?))
}

/// An admitted JPEG photo.
pub struct Cover {
    jpeg: Jpeg,
    context: [u8; KEY_BYTES],
    sha256: [u8; 32],
}

impl Cover {
    /// Parses `bytes` and checks that the photo codes again to its own bytes; whether a message
    /// can be written into it is [`Cover::writable`]. Fails for a photo this crate cannot use, or
    /// with [`StegoError::Memory`] when there is no memory to decode it or, in the WebAssembly
    /// build, for the most demanding job on it. A system that promises memory it may not have
    /// (Linux's overcommit) can instead end the process on a crafted file whose header claims an
    /// image of gigabytes ([`memory_estimate`] reads that size first): a host opens files from
    /// others in a worker with a memory limit.
    pub fn new(bytes: Vec<u8>) -> Result<Self, StegoError> {
        #[cfg(target_arch = "wasm32")]
        if crate::memory::bound(crate::jpeg::sizes_of_file(&bytes)?) > crate::memory::BROWSER_MEMORY
        {
            return Err(StegoError::Memory);
        }
        Self::admit(bytes)
    }

    /// [`Cover::new`] without the browser's limit, for the new files of a job whose photos
    /// passed it: a new file's length differs a little from its photo's.
    pub(crate) fn admit(bytes: Vec<u8>) -> Result<Self, StegoError> {
        let jpeg = Jpeg::read(bytes)?;
        let context = context(&jpeg)?;
        let sha256 = Sha256::digest(jpeg.bytes()).into();
        Ok(Self {
            jpeg,
            context,
            sha256,
        })
    }

    /// The photo's file bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.jpeg.bytes()
    }

    /// SHA-256 of the file: the same file added twice has the same one.
    #[must_use]
    pub const fn sha256(&self) -> &[u8; 32] {
        &self.sha256
    }

    /// Facts for the advanced view.
    #[must_use]
    pub fn info(&self) -> PhotoInfo {
        let frame = self.jpeg.frame();
        let sites = Sites::find(&self.jpeg, self.jpeg.luma(), crate::SiteRule::Grow1);
        PhotoInfo {
            width: frame.width,
            height: frame.height,
            components: frame.components.len(),
            subsampling: frame.subsampling(),
            quality: self.jpeg.quant(0).ok().and_then(|table| quality(&table)),
            scans: self.jpeg.scan_count(),
            restart_interval: self.jpeg.restart_interval(),
            nonzero_ac: sites.nonzero_ac,
            file_bytes: self.jpeg.bytes().len(),
            extra_images: self.jpeg.extra_images(),
            camera_memory: self.jpeg.camera_memory(),
            after_image: match self.jpeg.tail() {
                Tail::None => AfterImage::Nothing,
                Tail::Zeros => AfterImage::Zeros,
                Tail::SectorRest => AfterImage::SectorRest,
                Tail::Trailer(Trailer::Samsung | Trailer::SamsungSuspect) => {
                    AfterImage::SamsungRecords
                }
                Tail::Trailer(Trailer::PhotoMechanic) => AfterImage::PhotoMechanic,
                Tail::Trailer(Trailer::PixelDebug) => AfterImage::PixelDebug,
                Tail::Trailer(Trailer::HuaweiTrace) => AfterImage::HuaweiTrace,
                Tail::Trailer(Trailer::OnePlusBuffer) => AfterImage::OnePlusBuffer,
                Tail::AsFound => AfterImage::AsFound,
            },
        }
    }

    /// Whether the default setting writes this photo with its exact length: its camera's memory or
    /// layout after the image cannot follow a new length, data or a field this crate does not
    /// follow is kept as found, a record after the image may check it, or a block follows the
    /// image where an aligning camera put it (blank memory and a measured rule alike, until the
    /// measurements say otherwise) or where it does not show whether one did.
    pub(crate) fn needs_kept_length(&self) -> bool {
        self.jpeg.writable() == Err(StegoError::Layout) || self.jpeg.aligned()
    }

    /// Whether a record of a new length can be written into this photo as far as its file goes:
    /// fails with [`StegoError::Signed`] when the camera's own image authentication is on, with
    /// [`StegoError::Video`] when XMP declares a video behind a fault or in a photo kept as found
    /// (no setting writes either), with [`StegoError::Layout`] when the camera's layout after the image
    /// cannot follow a new length, data or a field this crate does not follow is kept as found, a
    /// record after the image may check it, or whole bytes of padding follow the last block (such
    /// a photo is written with its length kept, [`crate::Length`]), and with
    /// [`StegoError::Metadata`] when Apple's table of restart places has a form not known. A stale
    /// table of the known form does not stop writing: it is kept as found. Reading never needs it.
    pub fn writable(&self) -> Result<(), StegoError> {
        self.jpeg.writable()
    }

    /// Why the camera's own records say it saved a RAW file with this photo, whatever the
    /// settings allow; the same reason comes as [`crate::Notice::RawFile`] with a photo they
    /// write. None says only that no such record was recognized: a RAW file may exist anyway.
    #[must_use]
    pub fn raw_reason(&self) -> Option<crate::RawReason> {
        self.jpeg.raw_reason()
    }

    /// Whether Apple's table of restart places, if the photo has one, describes its scan: a new
    /// file written from a true one is checked for it, since reading alone takes an untrue one.
    pub(crate) const fn restarts_true(&self) -> bool {
        self.jpeg.restarts_true()
    }

    /// Whether the photo has Apple's table of restart places.
    pub(crate) const fn restart_table(&self) -> bool {
        self.jpeg.restart_table()
    }

    /// Whether Apple's table of restart places is of the known form but misses the markers.
    pub(crate) const fn restarts_stale(&self) -> bool {
        self.jpeg.restarts_stale()
    }

    /// Whether the camera leaves bytes of its memory in its files ([`PhotoInfo::camera_memory`]).
    pub(crate) const fn camera_memory(&self) -> bool {
        self.jpeg.camera_memory()
    }

    /// Whether data or a field this crate does not follow is kept as found.
    pub(crate) fn as_found(&self) -> bool {
        self.jpeg.as_found()
    }

    /// Whether the file holds nothing but its image and a basic header.
    pub(crate) fn plain(&self) -> bool {
        self.jpeg.plain()
    }

    /// Whether some region or field must keep its place or size: anything after the main image,
    /// a field that holds the file's or the main image's length, a segment between the last scan
    /// and the end marker, or whole bytes of padding after the last block. The strict setting
    /// keeps the length then, and takes a new one otherwise.
    pub(crate) fn must_keep_place(&self) -> bool {
        self.jpeg.must_keep_place()
    }

    /// Whether a record after the image may check it: kept at its place with the length, with a
    /// notice of its own, and refused by the strict setting (DEVIATIONS.md T3).
    pub(crate) fn suspect_record(&self) -> bool {
        self.jpeg.suspect_record()
    }

    /// Chroma coefficients that differ in `new`, this photo written.
    pub(crate) fn chroma_changes(&self, new: &Self) -> usize {
        (1..self.jpeg.frame().components.len())
            .map(|index| {
                let (old, new) = (self.jpeg.plane(index), new.jpeg.plane(index));
                old.iter().zip(new).filter(|(a, b)| a != b).count()
            })
            .sum()
    }

    /// Whether writing under `settings` takes this photo: its layout ([`Cover::layout_with`]), a
    /// tuning the cost model has a use for, and a Huffman table that codes the moves of the rule
    /// the mode uses. The room, the notices and every writer ask this one check, so none of them
    /// promises what another refuses.
    pub(crate) fn writable_with(&self, settings: &Settings) -> Result<(), StegoError> {
        self.layout_with(settings)?;
        settings.check_tuning()?;
        check_table(&self.jpeg, settings.rule())
    }

    /// [`Cover::writable`] under `settings`, whatever their mode and rule: a layout after the
    /// image that a new length cannot keep does not stop a record that keeps the length. The
    /// plainest setting takes only a plain file (`NotPlain`); the strict one refuses data kept as
    /// found, a stale table of restart places, an XMP container that describes what the file lacks,
    /// and a photo of several scans, whose headers between the scans would move (`TrailingData`),
    /// and a record that may check the image (`SuspectRecord`); a greyscale or progressive photo
    /// cannot keep its length (`LengthNotKept`). The camera's own image authentication and a video
    /// that XMP declares are named under every setting.
    pub(crate) fn layout_with(&self, settings: &Settings) -> Result<(), StegoError> {
        if let Err(error @ (StegoError::Signed | StegoError::Video)) = self.writable() {
            return Err(error);
        }
        if settings.length == crate::Length::Plain && !self.plain() {
            return Err(StegoError::NotPlain);
        }
        let new_only = !self.jpeg.keeps_length();
        let strict = settings.length == crate::Length::Strict;
        let unfollowed = strict
            && (self.as_found()
                || self.restarts_stale()
                || self.jpeg.stale_items()
                || self.jpeg.several_scans());
        let suspect = strict && self.suspect_record();
        match self.writable() {
            Ok(()) | Err(StegoError::Layout) if suspect => Err(StegoError::SuspectRecord),
            Ok(()) | Err(StegoError::Layout) if unfollowed => Err(StegoError::TrailingData),
            Ok(()) | Err(StegoError::Layout) if new_only && settings.keeps_length(self) => {
                Err(StegoError::LengthNotKept)
            }
            Err(StegoError::Layout) if settings.keeps_length(self) => Ok(()),
            other => other,
        }
    }

    /// The file with `luma` in place of its luminance, keeping its exact length where `settings`
    /// ask for it ([`Settings::keeps_length`]); that fix reports its work to `meter` and draws
    /// its order from `random`.
    pub(crate) fn encode_record(
        &self,
        luma: &[i16],
        (settings, meter): (&Settings, &crate::progress::Meter<'_>),
        random: &mut dyn crate::Random,
    ) -> Result<Vec<u8>, StegoError> {
        if settings.keeps_length(self) {
            self.jpeg.encode_kept(luma, meter, random)
        } else {
            self.jpeg.encode(luma)
        }
    }

    /// The room for a message under `settings`: none when writing would refuse the photo under
    /// them: a site rule that moves zeros its Huffman table cannot code, a layout `settings`
    /// cannot write, a σ under a model other than J-UNIWARD, the camera's own image
    /// authentication, or Apple's table of restart places of a form not known
    /// ([`Cover::writable`]). [`crate::fit`] gives the reason as its error. A stale table of the
    /// known form, which does not describe the photo, leaves the room as it is, except under
    /// [`crate::Length::Strict`], which refuses such a photo ([`StegoError::TrailingData`]) and
    /// so finds no room in it.
    #[must_use]
    pub fn capacity(&self, settings: &Settings) -> Capacity {
        let rule = settings.rule();
        let sites = Sites::find(&self.jpeg, self.jpeg.luma(), rule);
        let moves = if self.writable_with(settings).is_ok() {
            sites
                .moves(&self.jpeg, self.jpeg.luma(), rule)
                .unwrap_or_default()
        } else {
            Moves::default()
        };
        let max_bits = room_bits(moves.movable);
        let recommended = settings.rate.record_bits(sites.nonzero_ac).min(max_bits);
        // A nested message fills at most three quarters of its body.
        let room = |bits: usize| match settings.mode {
            Mode::Nested => text_of(largest_outer_part(bits)),
            Mode::Standard | Mode::Decoy | Mode::Separate => text_bytes(bits),
        };
        let hidden_bytes = match settings.mode {
            // Behind a decoy padded to the recommended size.
            Mode::Decoy => {
                Some(text_bytes(decoy_body(0, recommended).map_or(0, |body| {
                    hidden_bits(record_bits(body), moves.two_way)
                })))
            }
            // The padding of a nested decoy of the recommended size.
            Mode::Nested => Some(text_of(largest_inner_part(slot_of(largest_outer_part(
                recommended,
            ))))),
            Mode::Standard | Mode::Separate => None,
        };
        let memory = self.job_memory(&sites, settings);
        Capacity {
            mode: settings.mode,
            sites: moves.movable,
            max_bytes: room(max_bits),
            recommended_bytes: room(recommended),
            hidden_bytes,
            memory_bytes: memory.total,
            photo_bytes: memory.photo,
        }
    }

    /// The memory of a job on this photo under `settings`, as [`Cover::capacity`] gives it.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        allow(
            dead_code,
            reason = "a browser module checks a set's memory before a job"
        )
    )]
    pub(crate) fn memory(&self, settings: &Settings) -> crate::memory::Memory {
        let sites = Sites::find(&self.jpeg, self.jpeg.luma(), settings.rule());
        self.job_memory(&sites, settings)
    }

    /// A writer's lists cover every site of the rule, movable or not.
    fn job_memory(&self, sites: &Sites, settings: &Settings) -> crate::memory::Memory {
        crate::memory::job(
            self.jpeg.sizes(),
            sites.positions.len() as u64,
            sites.nonzero_ac as u64,
            settings,
        )
    }

    pub(crate) const fn jpeg(&self) -> &Jpeg {
        &self.jpeg
    }

    pub(crate) const fn context(&self) -> &[u8; KEY_BYTES] {
        &self.context
    }

    /// `luma`, this photo's luminance or one with a record in it, as the cost models read it: in
    /// place, with the photo's frame and tables.
    pub(crate) fn plane_of<'a>(&self, luma: &'a [i16]) -> Result<DctPlane<'a>, StegoError> {
        let c = &self.jpeg.frame().components[0];
        if luma.len() != self.jpeg.luma().len() {
            return Err(StegoError::Coding);
        }
        Ok(DctPlane {
            blocks_wide: c.stride,
            blocks_high: c.padded_rows,
            coefficients: Cow::Borrowed(luma),
            quant: self.jpeg.quant(0)?,
        })
    }
}

/// Text bytes that fit into a record of at most `bits` bits.
fn text_bytes(bits: usize) -> usize {
    largest_body_bits(bits).map_or(0, |body| text_of(body - LENGTH_BYTES))
}

/// Text bytes of a part of `part` bytes: what is left after its header and the content's.
const fn text_of(part: usize) -> usize {
    part.saturating_sub(PART_HEADER + CONTENT_HEADER)
}

/// The salt of every key: a hash of what no rule ever changes (the frame, the tables, the
/// luminance DC, the chroma DC and the sign of every chroma AC coefficient), so that the original
/// and the changed photo give the same one. Writing without shift moves chroma AC magnitudes only.
fn context(jpeg: &Jpeg) -> Result<[u8; KEY_BYTES], StegoError> {
    let frame = jpeg.frame();
    let mut hash = Sha256::new();
    hash.update(CONTEXT_LABEL);
    hash.update(&jpeg.bytes()[frame.header.clone()]);
    for index in 0..frame.components.len() {
        for value in jpeg.quant(index)? {
            hash.update(value.to_le_bytes());
        }
    }
    for block in jpeg.luma().as_chunks::<COEFFICIENTS>().0 {
        hash.update(block[0].to_le_bytes());
    }
    for index in 1..frame.components.len() {
        for block in jpeg.plane(index).as_chunks::<COEFFICIENTS>().0 {
            hash.update(block[0].to_le_bytes());
            for value in &block[1..] {
                hash.update(value.signum().to_le_bytes());
            }
        }
    }
    Ok(hash.finalize().into())
}

/// The IJG quality whose scaled table K.1 matches `table` exactly, if any.
fn quality(table: &[u16; COEFFICIENTS]) -> Option<u8> {
    (1..=100_u8).rev().find(|&q| {
        let scale = if q < 50 {
            5000 / u32::from(q)
        } else {
            200 - 2 * u32::from(q)
        };
        table.iter().zip(&STANDARD_LUMA).all(|(&have, &base)| {
            let scaled = ((u32::from(base) * scale + 50) / 100).clamp(1, 255);
            u32::from(have) == scaled
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standard_table_at_quality_50_and_75_is_recognized() {
        assert_eq!(quality(&STANDARD_LUMA), Some(50));
        // libjpeg at quality 75 halves table K.1 with rounding: 16 -> 8, 11 -> 6, 10 -> 5.
        let q75: Vec<u16> = STANDARD_LUMA
            .iter()
            .map(|&v| ((u32::from(v) * 50 + 50) / 100).max(1) as u16)
            .collect();
        assert_eq!(quality(&q75.try_into().unwrap()), Some(75));
        assert_eq!(quality(&[3; COEFFICIENTS]), None);
    }
}
