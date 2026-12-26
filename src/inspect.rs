//! Everything a file shows about itself, for the details window: never refuses a file, and says
//! what it is, whether the core can use it and why not.

mod format;

use crate::jpeg::{MAX_SEGMENTS, past_zeros};
use crate::{Cover, PhotoInfo, StegoError};
pub use format::Format;

/// Largest number of segments listed; a longer list is cut and marked, and the walk goes on for
/// the coding process and the end, as far as the core reads a header ([`MAX_SEGMENTS`]).
const SEGMENTS_MAX: usize = 4096;
/// Longest comment or label text shown.
const TEXT_MAX: usize = 512;

/// The JPEG coding process of a frame header (T.81 table B.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coding {
    /// Baseline sequential DCT, Huffman coding.
    Baseline,
    /// Extended sequential DCT, Huffman coding.
    Extended,
    /// Progressive DCT, Huffman coding.
    Progressive,
    /// Lossless, Huffman coding.
    Lossless,
    /// A hierarchical or arithmetic-coded process.
    Other,
    /// No frame header was found.
    Unknown,
}

impl Coding {
    /// The name the details window shows.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Extended => "extended sequential",
            Self::Progressive => "progressive",
            Self::Lossless => "lossless",
            Self::Other => "hierarchical or arithmetic",
            Self::Unknown => "unknown",
        }
    }
}

/// One marker segment of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    /// Byte offset of the marker: of the last 0xFF before its code. Fill bytes before it (0xFF,
    /// which the standard allows, or the zeros some cameras write) belong to no segment.
    pub offset: usize,
    /// The marker byte after 0xFF.
    pub marker: u8,
    /// The marker's name, such as `APP1` or `DQT`.
    pub name: &'static str,
    /// Bytes of the segment, marker and length included; for a scan, its entropy-coded data too.
    pub bytes: usize,
    /// For APPn, the identifier it starts with (`Exif`, `JFIF`, XMP's namespace, `ICC_PROFILE`,
    /// `MPF`, …); for COM, the comment text.
    pub label: String,
}

/// What a file is and what it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Inspection {
    /// File size in bytes.
    pub file_bytes: usize,
    /// What its first bytes say it is; the core takes JPEG only for now.
    pub format: Format,
    /// The coding process.
    pub coding: Coding,
    /// `Ok` when the core takes the file as it is built under the default settings; otherwise why
    /// not. It says nothing of the room: a flat photo is taken and holds no message, so a host
    /// that offers a photo for writing also asks [`Cover::capacity`] or [`crate::fit`].
    pub usable: Result<(), StegoError>,
    /// The facts of an admitted photo.
    pub photo: Option<PhotoInfo>,
    /// Every segment in file order.
    pub segments: Vec<Segment>,
    /// Bytes after the end-of-image marker: extra images, depth maps, vendor trailers. 0 also when
    /// no end was found, which `complete` tells.
    pub trailing_bytes: usize,
    /// Whether the segment list was cut at its limit; the other facts do not depend on it.
    pub truncated: bool,
    /// Whether the walk through the segments reached the end-of-image marker, so that `coding` and
    /// `trailing_bytes` say all there is: not in a file that is cut short, damaged or no JPEG, nor
    /// past 65,536 segments.
    pub complete: bool,
}

/// Inspects `bytes`. Cheap for any file; the full admission of a usable photo decodes it.
#[must_use]
pub fn inspect(bytes: &[u8]) -> Inspection {
    let format = Format::of(bytes);
    let jpeg = format == Format::Jpeg;
    let walk = if jpeg { walk(bytes) } else { Walk::default() };
    let (usable, photo) = if jpeg {
        match Cover::new(bytes.to_vec()) {
            Ok(cover) => (
                cover.writable_with(&crate::Settings::default()),
                Some(cover.info()),
            ),
            Err(error) => (Err(error), None),
        }
    } else {
        (Err(StegoError::Jpeg), None)
    };
    Inspection {
        file_bytes: bytes.len(),
        format,
        coding: walk.coding.unwrap_or(Coding::Unknown),
        usable,
        photo,
        segments: walk.segments,
        trailing_bytes: walk.end.map_or(0, |end| bytes.len() - end),
        truncated: walk.truncated,
        complete: walk.end.is_some(),
    }
}

/// What the walk through a file's segments found.
#[derive(Default)]
struct Walk {
    /// The first [`SEGMENTS_MAX`] segments.
    segments: Vec<Segment>,
    truncated: bool,
    /// The coding process of the first frame header.
    coding: Option<Coding>,
    /// One past the end-of-image marker.
    end: Option<usize>,
}

impl Walk {
    fn note(&mut self, segment: Segment) {
        self.coding = self.coding.or_else(|| coding_of(segment.marker));
        if self.segments.len() < SEGMENTS_MAX {
            self.segments.push(segment);
        } else {
            self.truncated = true;
        }
    }
}

/// The segments up to the end-of-image marker, or as far as they can be told apart.
fn walk(bytes: &[u8]) -> Walk {
    let mut walk = Walk::default();
    walk.note(Segment {
        offset: 0,
        marker: 0xD8,
        name: "SOI",
        bytes: 2,
        label: String::new(),
    });
    let mut at = 2;
    for _ in 0..MAX_SEGMENTS {
        let Some((segment, end)) = segment_at(bytes, at) else {
            break;
        };
        at = end;
        let last = segment.marker == 0xD9;
        walk.note(segment);
        if last {
            walk.end = Some(at);
            break;
        }
    }
    walk
}

/// The segment that starts at `at` or after fill bytes there, and one past its last byte.
fn segment_at(bytes: &[u8], at: usize) -> Option<(Segment, usize)> {
    let mut offset = past_zeros(bytes, at);
    if bytes.get(offset) != Some(&0xFF) {
        return None;
    }
    while bytes.get(offset + 1) == Some(&0xFF) {
        offset += 1;
    }
    let marker = *bytes.get(offset + 1)?;
    let after = offset + 2;
    let (end, label) = if marker == 0xD9 {
        (after, String::new())
    } else {
        let two = bytes.get(after..after + 2)?;
        let length = usize::from(u16::from_be_bytes([two[0], two[1]])).max(2);
        let body = bytes.get(after + 2..after + length)?;
        let end = after + length;
        let end = if marker == 0xDA {
            entropy_end(bytes, end)
        } else {
            end
        };
        (end, label_of(marker, body))
    };
    let segment = Segment {
        offset,
        marker,
        name: name_of(marker),
        bytes: end - offset,
        label,
    };
    Some((segment, end))
}

/// Where the coded data that starts at `start` ends: at the fill bytes of the next marker or at
/// the marker itself, or at the end of the file.
fn entropy_end(bytes: &[u8], start: usize) -> usize {
    let mut at = start;
    while at + 1 < bytes.len() {
        if bytes[at] == 0xFF && !matches!(bytes[at + 1], 0 | 0xD0..=0xD7 | 0xFF) {
            // A 0xFF of the coded data is always followed by 0x00, so one right before is fill.
            while at > start && bytes[at - 1] == 0xFF {
                at -= 1;
            }
            return at;
        }
        at += 1;
    }
    bytes.len()
}

const fn coding_of(marker: u8) -> Option<Coding> {
    match marker {
        0xC0 => Some(Coding::Baseline),
        0xC1 => Some(Coding::Extended),
        0xC2 => Some(Coding::Progressive),
        0xC3 => Some(Coding::Lossless),
        0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => Some(Coding::Other),
        _ => None,
    }
}

const fn name_of(marker: u8) -> &'static str {
    match marker {
        0xC0 => "SOF0",
        0xC1 => "SOF1",
        0xC2 => "SOF2",
        0xC3 => "SOF3",
        0xC4 => "DHT",
        0xCC => "DAC",
        0xC5..=0xCF => "SOFn",
        0xD9 => "EOI",
        0xDA => "SOS",
        0xDB => "DQT",
        0xDD => "DRI",
        0xE0 => "APP0",
        0xE1 => "APP1",
        0xE2 => "APP2",
        0xE3..=0xEC => "APPn",
        0xED => "APP13",
        0xEE => "APP14",
        0xEF => "APP15",
        0xFE => "COM",
        _ => "other",
    }
}

/// The identifier of an APPn segment, or the text of a comment.
fn label_of(marker: u8, body: &[u8]) -> String {
    let text = |raw: &[u8]| {
        let mut s: String = String::from_utf8_lossy(raw)
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        s.truncate(s.char_indices().nth(TEXT_MAX).map_or(s.len(), |(i, _)| i));
        s
    };
    match marker {
        0xE0..=0xEF => {
            let id_end = body
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(body.len().min(32));
            text(&body[..id_end.min(64)])
        }
        0xFE => text(body),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_non_jpeg_file_is_named_not_refused() {
        let report = inspect(b"\x89PNG\r\n\x1a\n");
        assert_eq!(report.format, Format::Png);
        assert_eq!(report.coding, Coding::Unknown);
        assert_eq!(report.usable, Err(StegoError::Jpeg));
        assert!(report.segments.is_empty());
    }

    #[test]
    fn a_progressive_header_and_labels_are_named() {
        // SOI, APP1 "Exif", COM "hi", SOF2 (8-bit, 1x1, one component), EOI, then a trailer.
        let mut file = vec![0xFF, 0xD8];
        file.extend_from_slice(&[0xFF, 0xE1, 0, 8, b'E', b'x', b'i', b'f', 0, 0]);
        file.extend_from_slice(&[0xFF, 0xFE, 0, 4, b'h', b'i']);
        file.extend_from_slice(&[0xFF, 0xC2, 0, 11, 8, 0, 1, 0, 1, 1, 1, 0x11, 0]);
        file.extend_from_slice(&[0xFF, 0xD9, 1, 2, 3]);
        let report = inspect(&file);
        assert_eq!(report.format, Format::Jpeg);
        assert_eq!(report.coding, Coding::Progressive);
        assert_eq!(report.segments[1].label, "Exif");
        assert_eq!(report.segments[2].label, "hi");
        assert_eq!(report.trailing_bytes, 3);
        assert!(report.usable.is_err());
    }
}
