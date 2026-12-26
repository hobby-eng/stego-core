//! Building and writing whole files for the container tests: a segment put into a photo, where
//! its main image ends, and a written copy read back.

#![allow(dead_code, reason = "each test crate uses some of the helpers")]

use crate::photos::{TestRandom, password, photo_bytes};
use stego_core::{Content, Cover, Reading, Secret, Settings, hide, reveal};

pub const EOI: [u8; 2] = [0xFF, 0xD9];

/// Writes a message that changes the scan's length, reads it back and returns the new file.
pub fn written(bytes: Vec<u8>) -> Vec<u8> {
    written_with(bytes, 300)
}

/// [`written`] with a message of `length` characters.
pub fn written_with(bytes: Vec<u8>, length: usize) -> Vec<u8> {
    written_under(bytes, length, &Settings::default())
}

/// [`written`] under the free length, which follows a camera's measured rule to a new length.
pub fn written_free(bytes: Vec<u8>, length: usize) -> Vec<u8> {
    let free = Settings {
        length: stego_core::Length::Free,
        ..Settings::default()
    };
    written_under(bytes, length, &free)
}

/// [`written_with`] under `settings`.
pub fn written_under(bytes: Vec<u8>, length: usize, settings: &Settings) -> Vec<u8> {
    let cover = Cover::new(bytes).unwrap();
    let key = password("container test password");
    let content = Content::text(&"c".repeat(length)).unwrap();
    let result = hide(
        &[&cover],
        settings,
        Secret {
            content: &content,
            password: &key,
        },
        None,
        &mut TestRandom(31),
    )
    .unwrap();
    let new = result.files()[0].clone();
    let reread = Cover::new(new.clone()).unwrap();
    let found = match reveal(&[&reread], &key).unwrap() {
        Reading::Complete(found) => Some(found.content().as_text().unwrap().to_owned()),
        _ => None,
    };
    assert_eq!(found, Some("c".repeat(length)), "the record reads back");
    new
}

/// One past the main image's end marker: the first FF D9 after the last scan header.
pub fn primary_end(bytes: &[u8]) -> usize {
    let sos = bytes.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    sos + bytes[sos..].windows(2).position(|w| w == EOI).unwrap() + 2
}

/// `bytes` with `segment` (marker and body) inserted right after SOI.
pub fn with_segment(bytes: &[u8], marker: u8, body: &[u8]) -> Vec<u8> {
    let mut out = bytes[..2].to_vec();
    out.extend([0xFF, marker]);
    out.extend(u16::try_from(body.len() + 2).unwrap().to_be_bytes());
    out.extend(body);
    out.extend(&bytes[2..]);
    out
}

/// Offsets of the restart markers in the main scan's coded data, as Apple's table holds them.
pub fn restart_places(bytes: &[u8]) -> Vec<u32> {
    let sos = bytes.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    let start = sos + 2 + usize::from(u16::from_be_bytes([bytes[sos + 2], bytes[sos + 3]]));
    let coded = &bytes[start..primary_end(bytes) - 2];
    coded
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0] == 0xFF && (0xD0..=0xD7).contains(&w[1]))
        .map(|(at, _)| u32::try_from(at).unwrap())
        .collect()
}

/// An APP10 body of Apple's form: signature, big-endian count, little-endian offsets, two zeros.
pub fn restart_table(places: &[u32]) -> Vec<u8> {
    let mut body = b"AROT\0\0".to_vec();
    body.extend(u32::try_from(places.len()).unwrap().to_be_bytes());
    for place in places {
        body.extend(place.to_le_bytes());
    }
    body.extend([0, 0]);
    body
}

/// Where the first table starts, and its entries.
pub fn table_in(bytes: &[u8]) -> (usize, Vec<u32>) {
    let at = bytes.windows(4).position(|w| w == b"AROT").unwrap();
    let count = u32::from_be_bytes(bytes[at + 6..at + 10].try_into().unwrap()) as usize;
    let entries = (0..count)
        .map(|i| u32::from_le_bytes(bytes[at + 10 + 4 * i..at + 14 + 4 * i].try_into().unwrap()))
        .collect();
    (at, entries)
}

/// A big-endian MPF APP2 body for a main image of `primary` bytes and extra images at the given
/// offsets (from the MPF base) and sizes.
pub fn mpf_body(primary: u32, extras: &[(u32, u32)]) -> Vec<u8> {
    let count = 1 + extras.len() as u32;
    let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
    tiff.extend(2_u16.to_be_bytes());
    // Number of images: LONG 1.
    tiff.extend(0xb001_u16.to_be_bytes());
    tiff.extend(4_u16.to_be_bytes());
    tiff.extend(1_u32.to_be_bytes());
    tiff.extend(count.to_be_bytes());
    // The entries: UNDEFINED, 16 bytes each, right after this directory.
    let entries_at = 8 + 2 + 2 * 12 + 4;
    tiff.extend(0xb002_u16.to_be_bytes());
    tiff.extend(7_u16.to_be_bytes());
    tiff.extend((16 * count).to_be_bytes());
    tiff.extend((entries_at as u32).to_be_bytes());
    tiff.extend(0_u32.to_be_bytes());
    let mut entry = |attribute: u32, size: u32, offset: u32| {
        tiff.extend(attribute.to_be_bytes());
        tiff.extend(size.to_be_bytes());
        tiff.extend(offset.to_be_bytes());
        tiff.extend([0, 0, 0, 0]);
    };
    entry(0x2003_0000, primary, 0);
    for &(offset, size) in extras {
        entry(0x0001_0002, size, offset);
    }
    let mut body = b"MPF\0".to_vec();
    body.extend(tiff);
    body
}

/// The (size, offset) pairs of the MPF index in `bytes`, built by [`mpf_body`].
pub fn mpf_entries(bytes: &[u8]) -> (usize, Vec<(u32, u32)>) {
    let base = bytes.windows(4).position(|w| w == b"MPF\0").unwrap() + 4;
    let count = u32::from_be_bytes(bytes[base + 18..base + 22].try_into().unwrap()) as usize;
    let entries = base + 8 + 2 + 2 * 12 + 4;
    let pairs = (0..count)
        .map(|i| {
            let at = entries + 16 * i;
            let size = u32::from_be_bytes(bytes[at + 4..at + 8].try_into().unwrap());
            let offset = u32::from_be_bytes(bytes[at + 8..at + 12].try_into().unwrap());
            (size, offset)
        })
        .collect();
    (base, pairs)
}

/// `main` with an MPF index naming `extra`, which follows it.
pub fn with_extra(main: &[u8], extra: &[u8]) -> Vec<u8> {
    // The segment's own size is fixed, so the offsets can be computed before inserting it.
    let segment = 4 + mpf_body(0, &[(0, 0)]).len();
    let primary = (main.len() + segment) as u32;
    let base = 2 + 4 + 4;
    let body = mpf_body(primary, &[(primary - base as u32, extra.len() as u32)]);
    let mut bytes = with_segment(main, 0xE2, &body);
    bytes.extend(extra);
    bytes
}

/// An EXIF block naming the camera's maker and model, and nothing else.
pub fn exif_body(make: &str, model: &str) -> Vec<u8> {
    let mut tiff = b"II\x2a\0\x08\0\0\0".to_vec();
    tiff.extend(2_u16.to_le_bytes());
    let data = 8 + 2 + 2 * 12 + 4;
    let (make, model) = (format!("{make}\0"), format!("{model}\0"));
    for (tag, text, at) in [
        (0x010f_u16, &make, data),
        (0x0110, &model, data + make.len()),
    ] {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(2_u16.to_le_bytes());
        tiff.extend((text.len() as u32).to_le_bytes());
        tiff.extend((at as u32).to_le_bytes());
    }
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(make.as_bytes());
    tiff.extend(model.as_bytes());
    let mut body = b"Exif\0\0".to_vec();
    body.extend(tiff);
    body
}

/// A Samsung SEF trailer of one record.
pub fn sef_trailer(kind: u32, name: &[u8], value: &[u8]) -> Vec<u8> {
    let mut sef = Vec::new();
    sef.extend(kind.to_le_bytes());
    sef.extend((name.len() as u32).to_le_bytes());
    sef.extend(name);
    sef.extend(value);
    let size = sef.len() as u32;
    let directory = sef.len();
    sef.extend(b"SEFH");
    sef.extend(106_u32.to_le_bytes());
    sef.extend(1_u32.to_le_bytes());
    sef.extend(kind.to_le_bytes());
    sef.extend((directory as u32).to_le_bytes());
    sef.extend(size.to_le_bytes());
    sef.extend(24_u32.to_le_bytes());
    sef.extend(b"SEFT");
    sef
}

/// An EXIF block (little-endian) naming the camera and holding a MakerNote that `maker` builds
/// from its own position in the block.
pub fn exif_with_maker(make: &str, model: &str, maker: impl Fn(usize) -> Vec<u8>) -> Vec<u8> {
    let (make, model) = (format!("{make}\0"), format!("{model}\0"));
    let strings = 8 + 2 + 3 * 12 + 4;
    let exif = (strings + make.len() + model.len()).next_multiple_of(2);
    let maker_at = exif + 2 + 12 + 4;
    let note = maker(maker_at);
    let entry = |tiff: &mut Vec<u8>, tag: u16, kind: u16, count: usize, value: usize| {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(kind.to_le_bytes());
        tiff.extend((count as u32).to_le_bytes());
        tiff.extend((value as u32).to_le_bytes());
    };
    let mut tiff = b"II\x2a\0\x08\0\0\0".to_vec();
    tiff.extend(3_u16.to_le_bytes());
    entry(&mut tiff, 0x010f, 2, make.len(), strings);
    entry(&mut tiff, 0x0110, 2, model.len(), strings + make.len());
    entry(&mut tiff, 0x8769, 4, 1, exif);
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(make.as_bytes());
    tiff.extend(model.as_bytes());
    tiff.resize(exif, 0);
    tiff.extend(1_u16.to_le_bytes());
    entry(&mut tiff, 0x927c, 7, note.len(), maker_at);
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(note);
    let mut body = b"Exif\0\0".to_vec();
    body.extend(tiff);
    body
}

/// One container item: its type, its meaning and its other fields.
pub fn item(mime: &str, semantic: &str, rest: &str) -> String {
    format!(
        "<rdf:li><Container:Item Item:Mime=\"{mime}\" Item:Semantic=\"{semantic}\" {rest}/></rdf:li>"
    )
}

/// The APP1 body of an XMP packet with `items` in its container and `beside` after it.
pub fn packet(items: &str, beside: &str) -> Vec<u8> {
    format!(
        "http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
         xmlns:Container=\"http://ns.google.com/photos/1.0/container/\" \
         xmlns:Item=\"http://ns.google.com/photos/1.0/container/item/\" \
         xmlns:Camera=\"http://ns.google.com/photos/1.0/camera/\"><Container:Directory><rdf:Seq>\
         {items}</rdf:Seq></Container:Directory>{beside}</rdf:Description></rdf:RDF></x:xmpmeta>"
    )
    .into_bytes()
}

/// `main` with an XMP packet of the items that `items` gives for the main image's length, written
/// with `width` digits.
pub fn with_true_length(main: &[u8], width: usize, items: impl Fn(&str) -> String) -> Vec<u8> {
    let body = |end: usize| packet(&items(&format!("{end:0width$}")), "");
    let end = main.len() + 4 + body(0).len();
    let bytes = with_segment(main, 0xE1, &body(end));
    assert_eq!(bytes.len(), end, "the width holds the number");
    bytes
}

/// A photo of the camera `make`, `model` whose preview follows the main image after the bytes that
/// `gap` gives for where the main image ends.
pub fn preview_after(make: &str, model: &str, gap: impl Fn(usize) -> Vec<u8>) -> Vec<u8> {
    let (main, extra) = (photo_bytes(320, 240, 59, 0), photo_bytes(64, 48, 60, 0));
    let exif = exif_body(make, model);
    let mpf = 4 + mpf_body(0, &[(0, 0)]).len();
    let primary = main.len() + 4 + exif.len() + mpf;
    let gap = gap(primary);
    let base = 2 + 4 + exif.len() + 4 + 4;
    let offset = (primary + gap.len() - base) as u32;
    let body = mpf_body(primary as u32, &[(offset, extra.len() as u32)]);
    let photo = with_segment(&with_segment(&main, 0xE2, &body), 0xE1, &exif);
    [photo, gap, extra].concat()
}

/// `main` as a Canon photo with `data` after its image, where the MakerNote's `0x0083` says that
/// the original decision data starts, counted from the file's start.
pub fn canon_decision(main: &[u8], data: &[u8]) -> Vec<u8> {
    let note = |offset: u32| {
        move |_: usize| {
            let mut note = 1_u16.to_le_bytes().to_vec();
            note.extend(0x0083_u16.to_le_bytes());
            note.extend(4_u16.to_le_bytes());
            note.extend(1_u32.to_le_bytes());
            note.extend(offset.to_le_bytes());
            note.extend(0_u32.to_le_bytes());
            note
        }
    };
    let photo = |offset: u32| {
        let exif = exif_with_maker("Canon", "Canon EOS 50D", note(offset));
        with_segment(main, 0xE1, &exif)
    };
    [&photo(photo(0).len() as u32)[..], data].concat()
}
