//! Photos with blocks after the image that the EXIF block points at, as Sony's and OM System's
//! cameras lay them out.

#![allow(dead_code, reason = "each test crate uses some of the helpers")]

use crate::files::{exif_with_maker, with_segment};
use crate::photos::photo_bytes;

/// The first quantization table segment of the main image.
pub fn tables(bytes: &[u8]) -> usize {
    let mut at = 2;
    while bytes[at + 1] != 0xDB {
        at += 2 + usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
    }
    at
}

/// Where the EXIF block's TIFF header starts in a photo whose first segment it is.
pub const TIFF: usize = 12;

/// Sony's MakerNote with a preview (`0x2001`: its start and size, prefix included) and, when
/// given, a hidden block (`0x2044`: a start and a size), all counted from the EXIF block.
pub fn sony_note(
    preview: (usize, usize),
    hidden: Option<(usize, usize)>,
) -> impl Fn(usize) -> Vec<u8> {
    move |maker_at| {
        let count = 1 + usize::from(hidden.is_some());
        let pair_at = maker_at + 12 + 2 + 12 * count + 4;
        let mut note = b"SONY DSC \0\0\0".to_vec();
        note.extend((count as u16).to_le_bytes());
        let mut entry = |tag: u16, kind: u16, count: usize, value: usize| {
            note.extend(tag.to_le_bytes());
            note.extend(kind.to_le_bytes());
            note.extend((count as u32).to_le_bytes());
            note.extend((value as u32).to_le_bytes());
        };
        entry(0x2001, 7, preview.1, preview.0);
        if hidden.is_some() {
            entry(0x2044, 4, 2, pair_at);
        }
        note.extend(0_u32.to_le_bytes());
        for long in hidden.iter().flat_map(|&(at, size)| [at, size]) {
            note.extend((long as u32).to_le_bytes());
        }
        note
    }
}

/// Sony's preview block: 32 bytes with the size of the JPEG and its width and height, twice, then
/// the JPEG.
pub fn sony_preview(jpeg: &[u8], (width, height): (u32, u32)) -> Vec<u8> {
    let mut block = Vec::new();
    for long in [jpeg.len() as u32, width, height, 0, 0, width, height, 0] {
        block.extend(long.to_le_bytes());
    }
    block.extend(jpeg);
    block
}

/// `main` with a comment after its tables that makes it `length` bytes longer.
pub fn longer(main: &[u8], length: usize) -> Vec<u8> {
    let at = tables(main);
    let after = at + 2 + usize::from(u16::from_be_bytes([main[at + 2], main[at + 3]]));
    let mut out = main[..after].to_vec();
    out.extend([0xFF, 0xFE]);
    out.extend(u16::try_from(length - 2).unwrap().to_be_bytes());
    out.extend(std::iter::repeat_n(b' ', length - 4));
    out.extend(&main[after..]);
    out
}

/// A Sony photo with `blocks` after its image, the first at the place the camera gives it, `gap`
/// bytes past the image; `header` puts the segments for a first block at a position into the
/// photo, always the same number of bytes.
pub fn sony_photo(gap: usize, header: impl Fn(&[u8], usize) -> Vec<u8>, blocks: &[u8]) -> Vec<u8> {
    let main = photo_bytes(320, 240, 49, 0);
    let draft = header(&main, 0);
    let from_tables = draft.len() - tables(&draft);
    let main = longer(&main, 4 + (2 * 4096 - 4 - gap - from_tables % 4096) % 4096);
    let end = header(&main, 0).len();
    let block = end + gap;
    let mut bytes = header(&main, block);
    assert_eq!((bytes.len(), (block - tables(&bytes)) % 4096), (end, 0));
    bytes.resize(block, 0);
    bytes.extend(blocks);
    bytes
}

/// A Sony photo whose preview lies `gap` bytes past its image: the photo and the preview's block,
/// prefix and JPEG.
pub fn sony_with_preview(gap: usize) -> (Vec<u8>, Vec<u8>) {
    let block = sony_preview(&photo_bytes(64, 48, 42, 0), (64, 48));
    let header = |main: &[u8], at: usize| {
        let note = sony_note((at.saturating_sub(TIFF), block.len()), None);
        with_segment(main, 0xE1, &exif_with_maker("SONY", "ILCE-7M5", note))
    };
    (sony_photo(gap, header, &block), block)
}

/// [`sony_with_preview`] with the hidden block of 100 bytes before the preview: the photo and both
/// blocks.
pub fn sony_with_hidden(gap: usize) -> (Vec<u8>, Vec<u8>) {
    let block = sony_preview(&photo_bytes(64, 48, 42, 0), (64, 48));
    let hidden: Vec<u8> = (0..HIDDEN).map(|i| (i * 7 + 3) as u8).collect();
    let header = |main: &[u8], at: usize| {
        let at = at.saturating_sub(TIFF);
        let note = sony_note((at + HIDDEN, block.len()), Some((at, HIDDEN)));
        with_segment(main, 0xE1, &exif_with_maker("SONY", "ILCE-7M5", note))
    };
    let blocks = [&hidden[..], &block].concat();
    (sony_photo(gap, header, &blocks), blocks)
}

/// The length of Sony's hidden block here.
pub const HIDDEN: usize = 100;

/// An OM System photo whose focus block lies `gap` bytes past its image, where the next 128 bytes
/// start, with 300 bytes of blank memory after it: the photo, the block's place and the block.
pub fn om_photo(gap: usize) -> (Vec<u8>, usize, Vec<u8>) {
    // MakerNote: OM System's header, FocusInfo (0x2050) with the block's start counted from the
    // MakerNote (0x0331), its length (0x0332), its flag (0x0333) and, after the 768 bytes of
    // 0x0330, a second start counted from the EXIF block, the length and 1.
    let om = |block: usize| {
        move |maker_at: usize| {
            let mut note = b"OM SYSTEM\0\0\0II\x04\0".to_vec();
            let entry = |note: &mut Vec<u8>, tag: u16, kind: u16, count: usize, value: usize| {
                note.extend(tag.to_le_bytes());
                note.extend(kind.to_le_bytes());
                note.extend((count as u32).to_le_bytes());
                note.extend((value as u32).to_le_bytes());
            };
            let focus = 16 + 2 + 12 + 4;
            let anchor = focus + 2 + 4 * 12 + 4;
            note.extend(1_u16.to_le_bytes());
            entry(&mut note, 0x2050, 4, 1, focus);
            note.extend(0_u32.to_le_bytes());
            note.extend(4_u16.to_le_bytes());
            entry(&mut note, 0x0330, 7, 768, anchor);
            entry(&mut note, 0x0331, 4, 1, block.saturating_sub(12 + maker_at));
            entry(&mut note, 0x0332, 4, 1, 200);
            entry(&mut note, 0x0333, 3, 1, 1);
            note.extend(0_u32.to_le_bytes());
            note.resize(anchor + 768, 0);
            note.extend((block.saturating_sub(12) as u32).to_le_bytes());
            note.extend(200_u32.to_le_bytes());
            note.extend(1_u32.to_le_bytes());
            note
        }
    };
    let photo = photo_bytes(320, 240, 50, 0);
    let draft = with_segment(
        &photo,
        0xE1,
        &exif_with_maker("OM Digital Solutions", "OM-1", om(0)),
    );
    let comment = (draft.len() + 4).next_multiple_of(128) + 128 - gap - draft.len() - 4;
    let main = with_segment(&photo, 0xFE, &vec![b' '; comment % 128]);
    let draft = with_segment(
        &main,
        0xE1,
        &exif_with_maker("OM Digital Solutions", "OM-1", om(0)),
    );
    let block = draft.len().next_multiple_of(128);
    assert_eq!(block - draft.len(), gap);
    let exif = exif_with_maker("OM Digital Solutions", "OM-1", om(block));
    let mut bytes = with_segment(&main, 0xE1, &exif);
    bytes.resize(block, 0);
    let focus: Vec<u8> = (0..200).map(|i| (i * 5 + 1) as u8).collect();
    bytes.extend(&focus);
    bytes.extend([0; 300]);
    (bytes, block, focus)
}
