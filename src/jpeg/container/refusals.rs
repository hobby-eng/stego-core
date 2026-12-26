//! The scans that refuse a photo before or after its parse: a content credential, a video, or a
//! second picture of the scene (a JPEG more than half its size each way, turned or not; a HEIF,
//! AVIF or JPEG XL image; an unblurred original named in XMP). Every scan is linear in the bytes
//! it reads.

use super::{APP1, APP11, EOI, EXIF, SOS, preview};
use crate::{Format, StegoError};

/// Google's namespace of a second image in XMP (Lens Blur's unblurred original).
const IMAGE_NS: &[u8] = b"=\"http://ns.google.com/photos/1.0/image/\"";

/// What an ISO media box in `data` holds: a video (`Video`: an `ftyp` box of a video brand, or a
/// QuickTime `moov` box with its `mvhd`) or a picture (`SecondPicture`: HEIF, AVIF, JPEG XL).
pub(super) fn media_box(data: &[u8]) -> Option<StegoError> {
    let size = |at: usize| {
        at.checked_sub(4)
            .and_then(|from| data.get(from..at))
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    for (at, window) in data.windows(4).enumerate() {
        if window == b"ftyp"
            && size(at).is_some_and(|n| (8..=4096).contains(&n))
            && let Some(brand) = data.get(at + 4..at + 8)
            && brand
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b' ')
        {
            return Some(if Format::of_picture_brand(brand).is_some() {
                StegoError::SecondPicture
            } else {
                StegoError::Video
            });
        }
        if window == b"moov"
            && size(at).is_some_and(|n| n >= 16)
            && data.get(at + 8..at + 12) == Some(b"mvhd")
        {
            return Some(StegoError::Video);
        }
    }
    None
}

/// Whether `data` holds a JPEG larger than half the main image (`width`, `height`, the half
/// rounded up) each way, either way round: a second picture of the scene, turned or not, rather
/// than a preview or a gain map. Each JPEG's segments are walked to its frame header, fill bytes
/// skipped; a header whose length does not fit its components is chance bytes, not a picture. A
/// walk that comes to a place an earlier walk passed would go on as that one did and stops.
pub(super) fn holds_picture(
    data: &[u8],
    (width, height): (usize, usize),
) -> Result<bool, StegoError> {
    let mut passed: Vec<u64> = Vec::new();
    passed
        .try_reserve_exact(data.len().div_ceil(64))
        .map_err(|_| StegoError::Memory)?;
    passed.resize(data.len().div_ceil(64), 0);
    // Whether `at` (inside `data`) is passed for the first time.
    let mut first = |at: usize| {
        let (word, bit) = (at / 64, 1_u64 << (at % 64));
        let new = passed[word] & bit == 0;
        passed[word] |= bit;
        new
    };
    let mut start = 0;
    while let Some(found) = data[start..]
        .windows(3)
        .position(|w| w == [0xFF, 0xD8, 0xFF])
    {
        let soi = start + found;
        start = soi + 1;
        let mut at = soi + 2;
        'walk: loop {
            // Zero bytes before a marker are passed over, as every walk of a header does; each
            // place is passed once, so that the search stays linear.
            while data.get(at) == Some(&0) {
                if !first(at) {
                    break 'walk;
                }
                at += 1;
            }
            if data.get(at) != Some(&0xFF) || !first(at) {
                break;
            }
            while data.get(at + 1) == Some(&0xFF) {
                at += 1;
                if !first(at) {
                    break 'walk;
                }
            }
            let Some(&marker) = data.get(at + 1) else {
                break;
            };
            let field = |offset: usize| {
                data.get(at + offset..at + offset + 2)
                    .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
            };
            if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                let precision = data.get(at + 4).copied().unwrap_or(0);
                let components = data.get(at + 9).copied().map_or(0, usize::from);
                let framed = components >= 1
                    && field(2) == Some(8 + 3 * components)
                    && (2..=16).contains(&precision);
                if let (true, Some(high), Some(wide)) = (framed, field(5), field(7)) {
                    let (long, short) = (wide.max(high), wide.min(high));
                    if long > width.max(height).div_ceil(2) && short > width.min(height).div_ceil(2)
                    {
                        return Ok(true);
                    }
                }
                break;
            }
            match field(2) {
                Some(length) if length >= 2 && marker != SOS && marker != EOI => at += 2 + length,
                _ => break,
            }
        }
    }
    Ok(false)
}

/// Whether an APP1 segment declares a second picture of the scene in XMP: Google Camera's Lens
/// Blur keeps the unblurred original as `GImage:Data`, often in extended XMP. Another prefix bound
/// to Google's image namespace counts too; the first few such bindings are looked at.
pub(super) fn declares_picture(data: &[u8]) -> bool {
    const BINDINGS: usize = 4;
    const LONGEST_PREFIX: usize = 64;
    let names = |prefix: &[u8]| {
        [&b":Data"[..], b":Mime"].iter().any(|name| {
            data.windows(prefix.len() + name.len())
                .any(|w| w.starts_with(prefix) && w.ends_with(name))
        })
    };
    if names(b"GImage") {
        return true;
    }
    let mut from = 0;
    for _ in 0..BINDINGS {
        let Some(found) = data[from..]
            .windows(IMAGE_NS.len())
            .position(|w| w == IMAGE_NS)
        else {
            break;
        };
        let at = from + found;
        from = at + 1;
        // `xmlns:PREFIX="…"`: the prefix runs back from the `=` to the colon after `xmlns`.
        let near = at.saturating_sub(LONGEST_PREFIX + 5);
        let before = &data[near..at];
        if let Some(colon) = before.iter().rposition(|&b| b == b':')
            && before[..colon].ends_with(b"xmlns")
            && colon + 1 < before.len()
            && names(&before[colon + 1..])
        {
            return true;
        }
    }
    false
}

/// Whether a segment carries a content credential: JPEG XT boxes (JUMBF), the home of a C2PA
/// manifest, in APP11 or pointed at from the EXIF block.
pub(super) fn signed(marker: u8, data: &[u8]) -> bool {
    match marker {
        APP11 => data.starts_with(b"JP"),
        // A malformed directory elsewhere is not a credential.
        APP1 if data.starts_with(EXIF) => preview::has_jumbf(&data[EXIF.len()..]).unwrap_or(false),
        _ => false,
    }
}

/// Whether a segment of `file` is an EXIF block whose MakerNote has the camera's own image
/// authentication turned on (Canon, Nikon; DEVIATIONS.md H18). A malformed one has none.
pub(super) fn authenticated(file: &[u8], marker: u8, data: &[u8]) -> bool {
    marker == APP1
        && data.starts_with(EXIF)
        && preview::authenticated(file, &data[EXIF.len()..]).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JPEG's start and frame header of `width` × `height`, behind `before` bytes of APP1.
    fn picture((width, height): (u16, u16), before: usize) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        if before > 0 {
            out.extend_from_slice(&[0xFF, 0xE1]);
            out.extend_from_slice(&(before as u16 + 2).to_be_bytes());
            out.resize(out.len() + before, 0);
        }
        out.extend_from_slice(&[0xFF, 0xC0, 0, 17, 8]);
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        out
    }

    #[test]
    fn a_gain_map_of_half_size_rounded_up_is_no_second_picture() {
        let size = (2735, 2051);
        assert!(!holds_picture(&picture((1368, 1026), 4), size).unwrap());
        assert!(holds_picture(&picture((1369, 1027), 4), size).unwrap());
        assert!(!holds_picture(&picture((1369, 1026), 4), size).unwrap());
        // Turned either way: a half-size map still passes, a larger copy does not.
        assert!(!holds_picture(&picture((1026, 1368), 4), size).unwrap());
        assert!(holds_picture(&picture((1027, 1369), 4), size).unwrap());
        assert!(holds_picture(&picture((1800, 2800), 0), (4000, 3000)).unwrap());
        // A gain map one row over the half (Xiaomi 17 Pro Max) is no second picture.
        assert!(!holds_picture(&picture((2048, 1366), 0), (4096, 2730)).unwrap());
    }

    #[test]
    fn chance_bytes_that_look_like_a_frame_header_are_no_picture() {
        // Seen after a vivo phone's image: a length that does not fit 127 components.
        let mut chance = picture((13826, 57088), 0);
        chance[4..6].copy_from_slice(&65382_u16.to_be_bytes());
        chance[11] = 127;
        assert!(!holds_picture(&chance, (4096, 3072)).unwrap());
        let mut fitting = picture((4000, 3000), 0);
        assert!(holds_picture(&fitting, (4096, 3072)).unwrap());
        fitting[6] = 0;
        assert!(
            !holds_picture(&fitting, (4096, 3072)).unwrap(),
            "a precision of zero"
        );
    }

    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "a test on the host's own clock, timing the walk"
    )]
    fn chained_false_starts_take_linear_time() {
        // Every 8 bytes a start whose fake segment leads to the next: a quadratic walk before.
        let unit = [0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x06, 0x00, 0x00];
        let data: Vec<u8> = unit.iter().copied().cycle().take(4 << 20).collect();
        let started = std::time::Instant::now();
        assert!(!holds_picture(&data, (64, 48)).unwrap());
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
        // A picture after the chain is still found.
        let mut found = data;
        found.extend_from_slice(&picture((64, 48), 0));
        assert!(holds_picture(&found, (64, 48)).unwrap());
    }

    #[test]
    fn the_unblurred_original_is_found_under_any_prefix() {
        let google = b"<x xmlns:GImage=\"http://ns.google.com/photos/1.0/image/\" GImage:Mime=\"image/jpeg\"/>";
        assert!(declares_picture(google));
        let other = b"<x xmlns:Im=\"http://ns.google.com/photos/1.0/image/\" Im:Data=\"...\"/>";
        assert!(declares_picture(other));
        let unused = b"<x xmlns:Im=\"http://ns.google.com/photos/1.0/image/\" Other:Data=\"1\"/>";
        assert!(!declares_picture(unused));
        assert!(!declares_picture(b"<x Camera:MotionPhoto=\"1\"/>"));
    }

    #[test]
    fn both_readers_of_a_media_brand_name_the_same_kind() {
        let boxed = |brand: &[u8; 4]| {
            let mut out = vec![0, 0, 0, 24];
            out.extend_from_slice(b"ftyp");
            out.extend_from_slice(brand);
            out.resize(24, 0);
            out
        };
        let heif = [
            b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"hevm", b"hevs", b"mif1",
            b"msf1",
        ];
        let avif = [b"avif", b"avis", b"avio"];
        let pictures = (heif.map(|b| (b, Format::Heif)).into_iter())
            .chain(avif.map(|b| (b, Format::Avif)))
            .chain([(b"jxl ", Format::JpegXl)]);
        for (brand, kind) in pictures {
            assert_eq!(media_box(&boxed(brand)), Some(StegoError::SecondPicture));
            assert_eq!(Format::of(&boxed(brand)), kind, "{brand:?}");
        }
        for (brand, kind) in [
            (b"isom", Format::Mp4),
            (b"mp42", Format::Mp4),
            (b"qt  ", Format::Mov),
            (b"zzzz", Format::Mp4),
        ] {
            assert_eq!(media_box(&boxed(brand)), Some(StegoError::Video));
            assert_eq!(Format::of(&boxed(brand)), kind, "{brand:?}");
        }
        assert_eq!(media_box(b"nothing here"), None);
    }
}
