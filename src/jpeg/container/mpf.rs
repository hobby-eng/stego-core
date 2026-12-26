//! The MPF index of a file (CIPA DC-007): the images it names, and its size and offset fields, which
//! are written again when the images move.

use super::{MAX_IMAGES, number16, number32};
use crate::StegoError;
use crate::jpeg::edit::{Patch, moved};
use std::ops::Range;

const MAX_TAGS: usize = 64;
const MP_ENTRY: usize = 16;
const NUMBER_IMAGES: u16 = 0xb001;
const ENTRIES: u16 = 0xb002;

/// An image of an MPF index: where its size and offset fields are, and its bytes.
pub(super) struct Image {
    pub(super) size_at: usize,
    pub(super) offset_at: usize,
    pub(super) range: Range<usize>,
    /// The first entry's size that some cameras leave stale; kept as it was.
    pub(super) stale_size: bool,
}

pub(super) struct Mpf {
    /// The position MPF offsets count from: the index's byte-order mark.
    pub(super) base: usize,
    pub(super) little: bool,
    pub(super) images: Vec<Image>,
}

impl Mpf {
    /// The number of images the MPF index `data` declares, the rest of it unchecked.
    pub(super) fn declared(data: &[u8]) -> Option<usize> {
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
    pub(super) fn read(
        bytes: &[u8],
        base: usize,
        end: usize,
        primary_end: usize,
    ) -> Result<Self, StegoError> {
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
    pub(super) fn relocate(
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
