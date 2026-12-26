//! Previews that the EXIF block points at by offset: a TIFF directory's JPEG (Leica's IFD2), Sony's
//! `0x2001` preview and the Olympus and OM System preview fields (layouts as ExifTool documents
//! them). When the scan changes length, a preview stored after the image moves, and its offset is
//! rewritten. A known vendor layout that this crate cannot follow is refused; unknown MakerNotes
//! are kept as they are.

use super::super::edit::{Patch, moved};
use super::super::syntax::Plan;
use super::{number16, number32};
use crate::StegoError;
use std::collections::BTreeSet;
use std::ops::Range;

const EXIF_IFD: u16 = 0x8769;
const MAKER_NOTE: u16 = 0x927c;
const CAMERA_SETTINGS: u16 = 0x2020;
const PREVIEW_VALID: u16 = 0x0100;
const PREVIEW_START: u16 = 0x0101;
const PREVIEW_LENGTH: u16 = 0x0102;
const MAKE: u16 = 0x010f;
const MODEL: u16 = 0x0110;
const IFD_ENTRY_BYTES: usize = 12;
const SONY_HEADER: &[u8] = b"SONY DSC \0\0\0";
const OM_HEADER: &[u8] = b"OM SYSTEM\0\0\0";
const OLYMPUS_HEADER: &[u8] = b"OLYMPUS\0";
const LEGACY_HEADER: &[u8] = b"OLYMP\0";

/// One TIFF directory entry.
struct Field {
    kind: u16,
    count: usize,
    value: usize,
    /// Where the value field sits in the directory's data.
    value_at: usize,
}

impl Field {
    /// Whether the value lies outside the EXIF segment: an inline value never does.
    fn external(&self, base: usize, segment_end: usize) -> Result<bool, StegoError> {
        // TIFF 6.0 field widths; values of at most four bytes are inline.
        let width = match self.kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => return Err(StegoError::TrailingData),
        };
        let length = self.count.checked_mul(width).ok_or(StegoError::Metadata)?;
        Ok(length > 4
            && base
                .checked_add(self.value)
                .and_then(|start| start.checked_add(length))
                .is_none_or(|end| end > segment_end))
    }

    fn offset(&self) -> Result<usize, StegoError> {
        if !matches!(self.kind, 4 | 13) || self.count != 1 {
            return Err(StegoError::Metadata);
        }
        Ok(self.value)
    }

    fn long(&self) -> Result<usize, StegoError> {
        if self.kind != 4 {
            return Err(StegoError::Metadata);
        }
        self.offset()
    }
}

/// A TIFF directory, bounded by its data.
struct Directory<'a> {
    data: &'a [u8],
    start: usize,
    count: usize,
    little: bool,
}

impl<'a> Directory<'a> {
    fn new(data: &'a [u8], start: usize, little: bool) -> Result<Self, StegoError> {
        let count = usize::from(number16(data, start, little)?);
        let end = start
            .checked_add(2 + count * IFD_ENTRY_BYTES + 4)
            .ok_or(StegoError::Metadata)?;
        if end > data.len() {
            return Err(StegoError::Metadata);
        }
        Ok(Self {
            data,
            start,
            count,
            little,
        })
    }

    /// Sony's MakerNote may have the other byte order than its EXIF block; that order is tried
    /// only when the inherited one cannot fit.
    fn sony(data: &'a [u8], little: bool) -> Result<Self, StegoError> {
        if let Ok(directory) = Self::new(data, 12, little) {
            return Ok(directory);
        }
        let directory = Self::new(data, 12, !little)?;
        if directory.count == 0 || directory.next()? != 0 {
            return Err(StegoError::Metadata);
        }
        let mut tags = BTreeSet::new();
        for index in 0..directory.count {
            let (tag, field) = directory.entry(index)?;
            if !matches!(field.kind, 1..=13) || !tags.insert(tag) {
                return Err(StegoError::Metadata);
            }
        }
        Ok(directory)
    }

    fn entry(&self, index: usize) -> Result<(u16, Field), StegoError> {
        let at = self.start + 2 + index * IFD_ENTRY_BYTES;
        Ok((
            number16(self.data, at, self.little)?,
            Field {
                kind: number16(self.data, at + 2, self.little)?,
                count: number32(self.data, at + 4, self.little)? as usize,
                value: number32(self.data, at + 8, self.little)? as usize,
                value_at: at + 8,
            },
        ))
    }

    /// The entry with tag `wanted`; two of them are refused.
    fn field(&self, wanted: u16) -> Result<Option<Field>, StegoError> {
        let mut found = None;
        for index in 0..self.count {
            let (tag, field) = self.entry(index)?;
            if tag == wanted && found.replace(field).is_some() {
                return Err(StegoError::Metadata);
            }
        }
        Ok(found)
    }

    fn next(&self) -> Result<usize, StegoError> {
        Ok(number32(
            self.data,
            self.start + 2 + self.count * IFD_ENTRY_BYTES,
            self.little,
        )? as usize)
    }

    /// The MakerNote of a vendor whose previews this crate follows. Some phones repeat opaque
    /// MakerNotes; only a recognized layout counts, and two of those are refused.
    fn maker(&self) -> Result<Option<Field>, StegoError> {
        let mut found = None;
        for index in 0..self.count {
            let (tag, field) = self.entry(index)?;
            if tag != MAKER_NOTE {
                continue;
            }
            if field.kind != 7 {
                return Err(StegoError::Metadata);
            }
            if field.count <= 4 {
                continue;
            }
            let end = field
                .value
                .checked_add(field.count)
                .ok_or(StegoError::Metadata)?;
            let data = self
                .data
                .get(field.value..end)
                .ok_or(StegoError::Metadata)?;
            if [SONY_HEADER, OM_HEADER, OLYMPUS_HEADER, LEGACY_HEADER]
                .iter()
                .any(|header| data.starts_with(header))
                && found.replace(field).is_some()
            {
                return Err(StegoError::Metadata);
            }
        }
        Ok(found)
    }
}

fn little_endian(data: &[u8], at: usize) -> Result<bool, StegoError> {
    match data.get(at..at + 2) {
        Some(b"II") => Ok(true),
        Some(b"MM") => Ok(false),
        _ => Err(StegoError::Metadata),
    }
}

/// The EXIF block's first directory and its byte order.
fn first_directory(tiff: &[u8]) -> Result<Directory<'_>, StegoError> {
    let little = little_endian(tiff, 0)?;
    if number16(tiff, 2, little)? != 42 {
        return Err(StegoError::Metadata);
    }
    Directory::new(tiff, number32(tiff, 4, little)? as usize, little)
}

/// The camera's maker and model as the EXIF block names them, without trailing spaces or zeros.
pub(crate) fn camera(tiff: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let read = |tag| ascii(tiff, tag).ok().flatten();
    (read(MAKE), read(MODEL))
}

/// An ASCII field of the first directory.
fn ascii(tiff: &[u8], tag: u16) -> Result<Option<Vec<u8>>, StegoError> {
    let ifd = first_directory(tiff)?;
    let Some(make) = ifd.field(tag)? else {
        return Ok(None);
    };
    if make.kind != 2 || !(1..=64).contains(&make.count) {
        return Ok(None);
    }
    let start = if make.count > 4 {
        make.value
    } else {
        make.value_at
    };
    let end = start.checked_add(make.count).ok_or(StegoError::Metadata)?;
    let text = tiff.get(start..end).ok_or(StegoError::Metadata)?;
    let length = text.iter().position(|b| *b == 0).unwrap_or(text.len());
    Ok(Some(text[..length].trim_ascii_end().to_vec()))
}

/// Whether the camera's own image authentication is on in the MakerNote of the EXIF block `tiff`
/// of `file`, by ExifTool's tag descriptions (DEVIATIONS.md H18): Nikon's ImageAuthentication
/// (`0x0020`) set to 1, or Canon's original decision data, whose offset (`0x0083`, counted from
/// the file's start) leads to the block's own start: four 0xFF bytes and a small version number.
/// Any change of the image breaks that check; an edited copy's stale offset, which leads
/// elsewhere, is no such check.
pub(crate) fn authenticated(file: &[u8], tiff: &[u8]) -> Result<bool, StegoError> {
    const CANON_DECISION_DATA: u16 = 0x0083;
    const NIKON_AUTHENTICATION: u16 = 0x0020;
    const NIKON_HEADER: &[u8] = b"Nikon\0";
    let (Some(make), _) = camera(tiff) else {
        return Ok(false);
    };
    let ifd = first_directory(tiff)?;
    let Some(exif) = ifd.field(EXIF_IFD)? else {
        return Ok(false);
    };
    let exif = Directory::new(tiff, exif.offset()?, ifd.little)?;
    let Some(note) = exif.field(MAKER_NOTE)?.filter(|note| note.kind == 7) else {
        return Ok(false);
    };
    let end = note
        .value
        .checked_add(note.count)
        .ok_or(StegoError::Metadata)?;
    let data = tiff.get(note.value..end).ok_or(StegoError::Metadata)?;
    if make.eq_ignore_ascii_case(b"Canon") {
        let tags = Directory::new(tiff, note.value, ifd.little)?;
        let Some(field) = tags.field(CANON_DECISION_DATA)?.filter(|f| f.kind == 4) else {
            return Ok(false);
        };
        let at = field.value;
        let start = file.get(at..at.saturating_add(8));
        return Ok(at != 0
            && start.is_some_and(|s| {
                s[..4] == [0xFF; 4]
                    && (1..=15).contains(&u32::from_le_bytes([s[4], s[5], s[6], s[7]]))
            }));
    }
    let nikon = make
        .get(..5)
        .is_some_and(|m| m.eq_ignore_ascii_case(b"NIKON"));
    if nikon && data.starts_with(NIKON_HEADER) {
        // Nikon's own TIFF header follows its 10-byte header, offsets counted from it.
        let inner = data.get(10..).ok_or(StegoError::Metadata)?;
        let little = little_endian(inner, 0)?;
        let tags = Directory::new(inner, number32(inner, 4, little)? as usize, little)?;
        let Some(field) = tags.field(NIKON_AUTHENTICATION)? else {
            return Ok(false);
        };
        return Ok(field.kind == 1 && field.count >= 1 && inner.get(field.value_at) == Some(&1));
    }
    Ok(false)
}

/// Whether the EXIF block holds a JUMBF box (tag `0xcd41`), the TIFF home of a content
/// credential, in any directory it reaches.
///
/// The walk goes on past a directory or pointer it cannot read, a pointer met twice, or a tag
/// written twice, so that a malformed branch hides no credential in another; it stops after
/// 32 directories.
pub(crate) fn has_jumbf(tiff: &[u8]) -> Result<bool, StegoError> {
    const MAX_DIRECTORIES: usize = 32;
    const SUB_IFDS: u16 = 0x014a;
    const JUMBF: u16 = 0xcd41;
    // A pointer met before, or past the limit, is not walked again.
    let enqueue = |pending: &mut [usize], count: &mut usize, next: usize| {
        if next != 0 && *count < pending.len() && !pending[..*count].contains(&next) {
            pending[*count] = next;
            *count += 1;
        }
    };
    let little = little_endian(tiff, 0)?;
    let mut pending = [0_usize; MAX_DIRECTORIES];
    pending[0] = number32(tiff, 4, little)? as usize;
    let mut count = 1;
    let mut index = 0;
    while index < count {
        let start = pending[index];
        index += 1;
        let Ok(directory) = Directory::new(tiff, start, little) else {
            continue;
        };
        // A tag written twice is there all the same.
        if !matches!(directory.field(JUMBF), Ok(None)) {
            return Ok(true);
        }
        enqueue(&mut pending, &mut count, directory.next().unwrap_or(0));
        for tag in [EXIF_IFD, 0x8825, 0xa005] {
            if let Ok(Some(field)) = directory.field(tag)
                && let Ok(next) = field.offset()
            {
                enqueue(&mut pending, &mut count, next);
            }
        }
        if let Ok(Some(field)) = directory.field(SUB_IFDS)
            && matches!(field.kind, 4 | 13)
        {
            for i in 0..field.count.min(MAX_DIRECTORIES) {
                let next = if field.count == 1 {
                    Some(field.value)
                } else {
                    field
                        .value
                        .checked_add(4 * i)
                        .and_then(|at| number32(tiff, at, little).ok())
                        .map(|n| n as usize)
                };
                enqueue(&mut pending, &mut count, next.unwrap_or(0));
            }
        }
    }
    Ok(false)
}

/// A preview the EXIF block points at: where its offset field is and what it counts from.
pub(crate) struct Preview {
    /// The position the stored offset counts from.
    base: usize,
    /// Where the four-byte offset sits in the file.
    field: usize,
    little: bool,
    /// The position the offset names: the preview, or Sony's prefix before it.
    block_start: usize,
    /// A Sony preview that is the same bytes as an MPF image, named through its APP1.
    pub(crate) mpf_alias: bool,
    /// Whether `range` is one whole JPEG; OM System's focus block is not.
    pub(crate) jpeg: bool,
    /// The JPEG, or the whole block of a camera's own data.
    pub(crate) range: Range<usize>,
}

impl Preview {
    /// Every preview the EXIF block of `bytes[tiff_base..segment_end]` points at.
    pub(crate) fn read(
        bytes: &[u8],
        tiff_base: usize,
        segment_end: usize,
    ) -> Result<Vec<Self>, StegoError> {
        let tiff = bytes
            .get(tiff_base..segment_end)
            .ok_or(StegoError::Metadata)?;
        let ifd = first_directory(tiff)?;
        let mut previews = Self::tiff_previews(bytes, tiff_base, &ifd)?;
        previews.extend(Self::maker_previews(bytes, tiff_base, segment_end, &ifd)?);
        Ok(previews)
    }

    /// JPEG previews of the directories after the first (Leica's IFD2), bounded and free of
    /// cycles.
    fn tiff_previews(
        bytes: &[u8],
        tiff_base: usize,
        first: &Directory<'_>,
    ) -> Result<Vec<Self>, StegoError> {
        let mut visited = BTreeSet::from([first.start]);
        let mut next = first.next()?;
        let mut previews = Vec::new();
        let mut remaining = first.data.len();
        while next != 0 {
            if !visited.insert(next) {
                return Err(StegoError::Metadata);
            }
            let directory = Directory::new(first.data, next, first.little)?;
            remaining = remaining
                .checked_sub(6 + directory.count * IFD_ENTRY_BYTES)
                .ok_or(StegoError::Metadata)?;
            if let Some(compression) = directory.field(0x0103)? {
                let value = if first.little {
                    compression.value & 0xffff
                } else {
                    compression.value >> 16
                };
                // Compression 7: JPEG, by strip or by the old interchange pair.
                if compression.kind == 3 && compression.count == 1 && value == 7 {
                    for tags in [[0x0111, 0x0117], [0x0201, 0x0202]] {
                        match (directory.field(tags[0])?, directory.field(tags[1])?) {
                            (None, None) => {}
                            (Some(start), Some(length)) => {
                                let absolute = tiff_base
                                    .checked_add(start.long()?)
                                    .ok_or(StegoError::Metadata)?;
                                previews.push(Self::new(
                                    bytes,
                                    tiff_base,
                                    tiff_base + start.value_at,
                                    first.little,
                                    absolute,
                                    length.long()?,
                                )?);
                            }
                            _ => return Err(StegoError::Metadata),
                        }
                    }
                }
            }
            next = directory.next()?;
        }
        Ok(previews)
    }

    /// Previews named in a Sony, Olympus or OM System MakerNote.
    fn maker_previews(
        bytes: &[u8],
        tiff_base: usize,
        segment_end: usize,
        ifd: &Directory<'_>,
    ) -> Result<Vec<Self>, StegoError> {
        let (tiff, little) = (ifd.data, ifd.little);
        let Some(exif) = ifd.field(EXIF_IFD)? else {
            return Ok(Vec::new());
        };
        let exif = Directory::new(tiff, exif.offset()?, little)?;
        let Some(maker) = exif.maker()? else {
            return Ok(Vec::new());
        };
        let end = maker
            .value
            .checked_add(maker.count)
            .ok_or(StegoError::Metadata)?;
        let data = tiff.get(maker.value..end).ok_or(StegoError::Metadata)?;
        let maker_base = tiff_base + maker.value;
        if data.starts_with(SONY_HEADER) {
            let mut previews = Self::sony(bytes, data, little, tiff_base, maker_base, segment_end)?;
            previews.extend(Self::sony_hidden(
                bytes,
                data,
                little,
                tiff_base,
                segment_end,
            )?);
            return Ok(previews);
        }
        let header = if data.starts_with(OM_HEADER) {
            16
        } else if data.starts_with(OLYMPUS_HEADER) {
            12
        } else if data.starts_with(LEGACY_HEADER) {
            8
        } else {
            return Ok(Vec::new());
        };
        let little = if header == 8 {
            little
        } else {
            little_endian(data, header - 4)?
        };
        let ifd = Directory::new(data, header, little)?;
        // The legacy header counts from the EXIF block, the modern ones from the MakerNote.
        let base = if header == 8 { tiff_base } else { maker_base };
        // ZoomedPreview and other image data under another base are not followed.
        for tag in [0x0f04, 0x0088] {
            if let Some(field) = ifd.field(tag)?
                && field.long()? != 0
            {
                return Err(StegoError::TrailingData);
            }
        }
        for tag in [0x0081, 0x0100, 0x0280] {
            if let Some(field) = ifd.field(tag)?
                && field.external(base, segment_end)?
            {
                return Err(StegoError::TrailingData);
            }
        }
        let mut previews = Vec::new();
        if let Some(reference) =
            Self::triplet(bytes, &ifd, [0x1035, 0x1036, 0x1037], base, maker_base)?
        {
            previews.push(reference);
        }
        if header == 16 {
            previews.extend(Self::focus_block(bytes, data, &ifd, tiff_base, maker_base)?);
        }
        if let Some(settings) = ifd.field(CAMERA_SETTINGS)? {
            // The legacy layout keeps CameraSettings inline, which is not followed.
            if header == 8 {
                return Err(StegoError::TrailingData);
            }
            let settings = Directory::new(data, settings.offset()?, little)?;
            if let Some(reference) = Self::triplet(
                bytes,
                &settings,
                [PREVIEW_VALID, PREVIEW_START, PREVIEW_LENGTH],
                base,
                maker_base,
            )? {
                previews.push(reference);
            }
        }
        Ok(previews)
    }

    /// OM System's focus block after the images (FocusInfo `0x2050`, ExifTool `Olympus.pm`): a
    /// start counted from the MakerNote (`0x0331`), a length (`0x0332`) and a validity flag
    /// (`0x0333`), and a second copy of the start, counted from the EXIF block, right after the
    /// 768 bytes of `0x0330`. Both starts are rewritten when the block moves.
    fn focus_block(
        bytes: &[u8],
        data: &[u8],
        ifd: &Directory<'_>,
        tiff_base: usize,
        maker_base: usize,
    ) -> Result<Vec<Self>, StegoError> {
        if !data.starts_with(b"OM SYSTEM\0\0\0II\x04\0") {
            return Ok(Vec::new());
        }
        let Some(focus) = ifd.field(0x2050)? else {
            return Ok(Vec::new());
        };
        let focus = Directory::new(data, focus.offset()?, true)?;
        let (start, length, valid) = match (
            focus.field(0x0331)?,
            focus.field(0x0332)?,
            focus.field(0x0333)?,
        ) {
            (None, None, None) => return Ok(Vec::new()),
            (Some(start), Some(length), Some(valid)) => (start, length.long()?, valid),
            _ => return Err(StegoError::Metadata),
        };
        let anchor = focus.field(0x0330)?.ok_or(StegoError::Metadata)?;
        if anchor.kind != 7 || anchor.count != 768 {
            return Err(StegoError::Metadata);
        }
        if valid.kind != 3 || valid.count != 1 || valid.value & 0xffff != 1 || length == 0 {
            return Err(StegoError::Metadata);
        }
        let block = maker_base
            .checked_add(start.long()?)
            .ok_or(StegoError::Metadata)?;
        let end = block
            .checked_add(length)
            .filter(|end| *end <= bytes.len())
            .ok_or(StegoError::Metadata)?;
        let alias = anchor
            .value
            .checked_add(anchor.count)
            .ok_or(StegoError::Metadata)?;
        if alias.checked_add(12).is_none_or(|end| end > data.len())
            || tiff_base.checked_add(number32(data, alias, true)? as usize) != Some(block)
            || number32(data, alias + 4, true)? as usize != length
            || number32(data, alias + 8, true)? != 1
        {
            return Err(StegoError::Metadata);
        }
        let reference = |base, field| Self {
            base,
            field,
            little: true,
            block_start: block,
            mpf_alias: false,
            jpeg: false,
            range: block..end,
        };
        Ok(vec![
            reference(maker_base, maker_base + start.value_at),
            reference(tiff_base, maker_base + alias),
        ])
    }

    /// A preview named by a validity flag, a start and a length; a flag of 0 names none.
    fn triplet(
        bytes: &[u8],
        directory: &Directory<'_>,
        tags: [u16; 3],
        base: usize,
        directory_base: usize,
    ) -> Result<Option<Self>, StegoError> {
        let Some(valid) = directory.field(tags[0])? else {
            if let Some(start) = directory.field(tags[1])?
                && start.long()? != 0
            {
                return Err(StegoError::TrailingData);
            }
            return Ok(None);
        };
        match valid.long()? {
            0 => return Ok(None),
            1 => {}
            _ => return Err(StegoError::Metadata),
        }
        let start = directory.field(tags[1])?.ok_or(StegoError::Metadata)?;
        let length = directory
            .field(tags[2])?
            .ok_or(StegoError::Metadata)?
            .long()?;
        let absolute = base
            .checked_add(start.long()?)
            .ok_or(StegoError::Metadata)?;
        Self::new(
            bytes,
            base,
            directory_base + start.value_at,
            directory.little,
            absolute,
            length,
        )
        .map(Some)
    }

    /// A preview at `start` of `length` bytes, which must be one whole JPEG.
    fn new(
        bytes: &[u8],
        base: usize,
        field: usize,
        little: bool,
        start: usize,
        length: usize,
    ) -> Result<Self, StegoError> {
        let end = start.checked_add(length).ok_or(StegoError::Metadata)?;
        if length < 4
            || end > bytes.len()
            || bytes.get(start..start + 2) != Some(&[255, 216])
            || bytes.get(end - 2..end) != Some(&[255, 217])
        {
            return Err(StegoError::Metadata);
        }
        Ok(Self {
            base,
            field,
            little,
            block_start: start,
            mpf_alias: false,
            jpeg: true,
            range: start..end,
        })
    }

    /// Sony's hidden data block after the images (`0x2044`, ExifTool's HiddenInfo): two longs,
    /// its start counted from the EXIF block and its length. The start is rewritten when the block
    /// moves.
    fn sony_hidden(
        bytes: &[u8],
        data: &[u8],
        little: bool,
        tiff_base: usize,
        segment_end: usize,
    ) -> Result<Option<Self>, StegoError> {
        let directory = Directory::sony(data, little)?;
        let Some(field) = directory.field(0x2044)? else {
            return Ok(None);
        };
        if field.kind != 4 || field.count != 2 {
            return Err(StegoError::Metadata);
        }
        // The two longs lie in the EXIF segment, never in data that moves.
        let at = tiff_base
            .checked_add(field.value)
            .filter(|at| at.checked_add(8).is_some_and(|end| end <= segment_end))
            .ok_or(StegoError::Metadata)?;
        let offset = number32(bytes, at, directory.little)? as usize;
        let length = number32(bytes, at + 4, directory.little)? as usize;
        // No hidden data.
        if offset == 0 || offset == u32::MAX as usize || length == 0 {
            return Ok(None);
        }
        let block = tiff_base.checked_add(offset).ok_or(StegoError::Metadata)?;
        let end = block
            .checked_add(length)
            .filter(|end| *end <= bytes.len())
            .ok_or(StegoError::Metadata)?;
        Ok(Some(Self {
            base: tiff_base,
            field: at,
            little: directory.little,
            block_start: block,
            mpf_alias: false,
            jpeg: false,
            range: block..end,
        }))
    }

    /// Sony's `0x2001`: a 32-byte prefix (length, width and height twice, zeros) before one JPEG,
    /// counted from the EXIF block. Inside an MPF image it may name that image through a
    /// `00 D8` start in its APP1, which is kept as it is.
    fn sony(
        bytes: &[u8],
        data: &[u8],
        little: bool,
        tiff_base: usize,
        maker_base: usize,
        segment_end: usize,
    ) -> Result<Vec<Self>, StegoError> {
        const PREFIX: usize = 32;
        let directory = Directory::sony(data, little)?;
        let little = directory.little;
        let Some(field) = directory.field(0x2001)? else {
            return Ok(Vec::new());
        };
        if field.kind != 7 {
            return Err(StegoError::Metadata);
        }
        if field.count <= 4 || !field.external(tiff_base, segment_end)? {
            return Ok(Vec::new());
        }
        let start = tiff_base
            .checked_add(field.value)
            .ok_or(StegoError::Metadata)?;
        let end = start.checked_add(field.count).ok_or(StegoError::Metadata)?;
        let image_start = start.checked_add(PREFIX).ok_or(StegoError::Metadata)?;
        let length = field
            .count
            .checked_sub(PREFIX)
            .ok_or(StegoError::Metadata)?;
        let prefix = bytes.get(start..image_start).ok_or(StegoError::Metadata)?;
        if number32(prefix, 0, little)? as usize != length
            || prefix[12..20]
                .iter()
                .chain(&prefix[28..32])
                .any(|n| *n != 0)
        {
            return Err(StegoError::TrailingData);
        }
        let mpf_alias = bytes.get(image_start..image_start + 2) == Some(&[0, 216]);
        let physical_start = if mpf_alias {
            let outer = start.checked_sub(130).ok_or(StegoError::Metadata)?;
            if bytes.get(outer..outer + 6) != Some(&[255, 216, 255, 225, 0, 160]) {
                return Err(StegoError::Metadata);
            }
            outer
        } else {
            image_start
        };
        let mut preview = Self::new(
            bytes,
            tiff_base,
            maker_base + field.value_at,
            little,
            physical_start,
            end.checked_sub(physical_start)
                .ok_or(StegoError::Metadata)?,
        )?;
        let image = Plan::read(&bytes[preview.range.clone()]).map_err(super::embedded)?;
        if image.end != preview.range.len()
            || image.frame.width != number32(prefix, 4, little)? as usize
            || image.frame.height != number32(prefix, 8, little)? as usize
            || image.frame.width != number32(prefix, 20, little)? as usize
            || image.frame.height != number32(prefix, 24, little)? as usize
        {
            return Err(StegoError::Metadata);
        }
        preview.block_start = start;
        preview.mpf_alias = mpf_alias;
        Ok(vec![preview])
    }

    /// The whole block that moves with the image: the preview and Sony's prefix before it. The
    /// prefix of a preview named through an MPF image lies inside that image.
    pub(crate) fn block(&self) -> Range<usize> {
        self.block_start.min(self.range.start)..self.range.end
    }

    /// The patch of the offset field, when the preview moves against its base.
    pub(crate) fn relocate(
        &self,
        bytes: &[u8],
        patches: &mut Vec<Patch>,
    ) -> Result<(), StegoError> {
        let start = moved(self.block_start, patches)?;
        let base = moved(self.base, patches)?;
        let value = u32::try_from(start.checked_sub(base).ok_or(StegoError::Metadata)?)
            .map_err(|_| StegoError::Metadata)?;
        let encoded = if self.little {
            value.to_le_bytes()
        } else {
            value.to_be_bytes()
        };
        if bytes[self.field..self.field + 4] != encoded {
            patches.push(Patch {
                range: self.field..self.field + 4,
                bytes: encoded.to_vec(),
            });
        }
        Ok(())
    }
}
