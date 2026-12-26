//! Blocks after the image that the EXIF block points at: Sony's preview behind its prefix and its
//! hidden block, and OM System's focus block. Each goes where the camera would put it after a new
//! scan, with every offset that names it.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/blocks.rs"]
mod blocks;
#[path = "support/files.rs"]
mod files;
#[path = "support/photos.rs"]
mod photos;

use blocks::{
    HIDDEN, TIFF, om_photo, sony_note, sony_photo, sony_preview, sony_with_hidden,
    sony_with_preview, tables,
};
use files::{exif_with_maker, mpf_body, mpf_entries, primary_end, with_segment, written_free};
use photos::photo_bytes;
use stego_core::{AfterImage, Cover, Length, Settings, StegoError};

/// One little-endian 32-bit value of `bytes` at `at`.
fn long(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

#[test]
fn sony_s_hidden_block_moves_with_its_pointer_and_keeps_its_place_from_the_tables() {
    // MakerNote: Sony's header, one entry 0x2044 (two longs: the block's start counted from the
    // EXIF block, and its length), then the two longs.
    let sony = |hidden: usize| {
        move |maker_at: usize| {
            let mut note = b"SONY DSC \0\0\0".to_vec();
            note.extend(1_u16.to_le_bytes());
            note.extend(0x2044_u16.to_le_bytes());
            note.extend(4_u16.to_le_bytes());
            note.extend(2_u32.to_le_bytes());
            note.extend(((maker_at + 12 + 2 + 12 + 4) as u32).to_le_bytes());
            note.extend(0_u32.to_le_bytes());
            note.extend((hidden as u32).to_le_bytes());
            note.extend(100_u32.to_le_bytes());
            note
        }
    };
    // A comment after the tables puts the image's end just past or just before a 4096 boundary,
    // so that a shorter or longer scan moves the block by 4096.
    let main = photo_bytes(320, 240, 49, 0);
    let with_comment = |bytes: &[u8], length: usize| {
        let at = tables(bytes);
        let after = at + 2 + usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        let mut out = bytes[..after].to_vec();
        out.extend([0xFF, 0xFE]);
        out.extend(u16::try_from(length + 2).unwrap().to_be_bytes());
        out.extend(std::iter::repeat_n(b' ', length));
        out.extend(&bytes[after..]);
        out
    };
    let tiff = 12;
    let mut moved = 0;
    for gap in [1, 4095] {
        // The EXIF block's length does not depend on the values in it: place the block, then fill.
        let draft = with_segment(&main, 0xE1, &exif_with_maker("SONY", "ILCE-7M5", sony(0)));
        let (end, dqt) = (draft.len() + 4, tables(&draft));
        let comment = (dqt + (end - dqt).next_multiple_of(4096) - end + 4096 - gap) % 4096;
        let main = with_comment(&main, comment);
        let draft = with_segment(&main, 0xE1, &exif_with_maker("SONY", "ILCE-7M5", sony(0)));
        let (end, dqt) = (draft.len(), tables(&draft));
        let block = dqt + (end - dqt).next_multiple_of(4096);
        assert_eq!(block - end, gap);
        let exif = exif_with_maker("SONY", "ILCE-7M5", sony(block - tiff));
        let mut bytes = with_segment(&main, 0xE1, &exif);
        bytes.resize(block, 0);
        let hidden: Vec<u8> = (0..100).map(|i| (i * 7 + 3) as u8).collect();
        bytes.extend(&hidden);
        assert_eq!(Cover::new(bytes.clone()).unwrap().info().extra_images, 1);
        for length in [300, 700, 1100] {
            let new = written_free(bytes.clone(), length);
            let end = primary_end(&new);
            // The pair sits right after the MakerNote's directory, which does not move.
            let pair = new
                .windows(12)
                .position(|w| w == b"SONY DSC \0\0\0")
                .unwrap()
                + 12
                + 2
                + 12
                + 4;
            let start = tiff + long(&new, pair);
            moved += usize::from(start != block);
            assert_eq!(
                start,
                tables(&new) + (end - tables(&new)).next_multiple_of(4096)
            );
            assert!(new[end..start].iter().all(|&b| b == 0), "zeros before it");
            assert_eq!(&new[start..], &hidden[..], "the block is kept");
        }
    }
    assert!(moved > 0, "some write moved the block");
}

#[test]
fn om_system_s_focus_block_keeps_both_its_offsets_right() {
    // A shorter or longer scan moves the block. Zeros clear the gap to 64 bytes and then show the
    // camera's memory: a gap of one byte shows none, and nothing is written into the photo.
    let mut moved = 0;
    for gap in [1, 80, 127] {
        let (bytes, block, focus) = om_photo(gap);
        if gap == 1 {
            let cover = Cover::new(bytes).unwrap();
            assert_eq!(cover.writable(), Err(StegoError::Layout));
            // Room only for a record that keeps the length.
            let free = Settings {
                length: Length::Free,
                ..Settings::default()
            };
            assert_eq!(cover.capacity(&free).max_bytes, 0);
            assert!(cover.capacity(&Settings::default()).max_bytes > 0);
            assert!(cover.info().camera_memory);
            continue;
        }
        // Two offsets name the one block.
        assert_eq!(Cover::new(bytes.clone()).unwrap().info().extra_images, 1);
        for length in [300, 700, 1100] {
            let new = written_free(bytes.clone(), length);
            let end = primary_end(&new);
            let maker = new
                .windows(16)
                .position(|w| w == b"OM SYSTEM\0\0\0II\x04\0")
                .unwrap();
            let focus_ifd = maker + 16 + 2 + 12 + 4;
            let from_maker = maker + long(&new, focus_ifd + 2 + 12 + 8);
            let alias = focus_ifd + 2 + 4 * 12 + 4 + 768;
            let from_exif = 12 + long(&new, alias);
            moved += usize::from(from_maker != block);
            assert_eq!(from_maker, from_exif, "both offsets name one place");
            assert_eq!(from_maker, end.next_multiple_of(128), "the next 128 bytes");
            assert!(
                new[end..from_maker].iter().all(|&b| b == 0),
                "a gap of zeros"
            );
            assert_eq!(
                &new[from_maker..from_maker + 200],
                &focus[..],
                "the block is kept"
            );
            assert!(new[from_maker + 200..].iter().all(|&b| b == 0));
        }
    }
    assert!(moved > 0, "some write moved the block");
}

/// The place of the note's value of tag `0x2001` in a photo that [`sony_note`] made.
fn preview_value(bytes: &[u8]) -> usize {
    let note = bytes.windows(12).position(|w| w == b"SONY DSC \0\0\0");
    note.unwrap() + 12 + 2 + 8
}

/// Writes `bytes` at several lengths and hands each new file to `check` with the place its first
/// block should have; some of them must have moved it.
fn at_new_lengths(bytes: &[u8], block: usize, check: impl Fn(&[u8], usize)) {
    let mut moved = 0;
    for length in [300, 700, 1100] {
        let new = written_free(bytes.to_vec(), length);
        let (end, origin) = (primary_end(&new), tables(&new));
        let place = origin + (end - origin).next_multiple_of(4096);
        assert!(new[end..place].iter().all(|&b| b == 0), "zeros before it");
        moved += usize::from(place != block);
        check(&new, place);
    }
    assert!(moved > 0, "some write moved the block");
}

/// The camera aligns the block with its prefix, which moves whole with the preview.
#[test]
fn sony_s_preview_moves_with_the_prefix_before_it() {
    for gap in [1, 4095] {
        let (bytes, block) = sony_with_preview(gap);
        let cover = Cover::new(bytes.clone()).unwrap();
        assert_eq!(cover.info().after_image, AfterImage::Nothing);
        assert_eq!(cover.info().extra_images, 1);
        at_new_lengths(&bytes, bytes.len() - block.len(), |new, place| {
            assert_eq!(TIFF + long(new, preview_value(new)), place);
            assert_eq!(&new[place..], &block[..], "prefix and preview are kept");
        });
        // A prefix that does not describe the preview is not followed.
        let mut wrong = bytes;
        let at = wrong.len() - block.len();
        wrong[at + 4] ^= 1;
        let info = Cover::new(wrong).unwrap().info();
        assert_eq!(info.after_image, AfterImage::AsFound);
    }
}

#[test]
fn sony_s_hidden_block_and_the_preview_after_it_move_together() {
    for gap in [1, 4095] {
        let (bytes, blocks) = sony_with_hidden(gap);
        let info = Cover::new(bytes.clone()).unwrap().info();
        assert_eq!(
            (info.after_image, info.extra_images),
            (AfterImage::Nothing, 2)
        );
        at_new_lengths(&bytes, bytes.len() - blocks.len(), |new, place| {
            let preview = preview_value(new);
            // The hidden block's pair follows the two entries.
            let pair = preview + 4 + 12 + 4;
            assert_eq!(TIFF + long(new, pair), place);
            assert_eq!(TIFF + long(new, preview), place + HIDDEN);
            assert_eq!(&new[place..], &blocks[..]);
        });
    }
}

/// The MPF index names the JPEG, the MakerNote the prefix before it: one object, two offsets.
#[test]
fn a_preview_that_the_mpf_index_names_too_is_one_object_with_both_offsets_right() {
    let jpeg = photo_bytes(64, 48, 42, 0);
    let block = sony_preview(&jpeg, (64, 48));
    let prefix = block.len() - jpeg.len();
    for gap in [1, 4095] {
        let header = |main: &[u8], at: usize| {
            let note = sony_note((at.saturating_sub(TIFF), block.len()), None);
            let exif = exif_with_maker("SONY", "ILCE-7M5", note);
            let mpf = mpf_body(0, &[(0, 0)]).len();
            let end = main.len() + 4 + exif.len() + 4 + mpf;
            // The MPF segment follows the EXIF block; its offsets count from its TIFF header.
            let base = 2 + 4 + exif.len() + 4 + 4;
            let offset = (at + prefix).saturating_sub(base);
            let body = mpf_body(end as u32, &[(offset as u32, jpeg.len() as u32)]);
            with_segment(&with_segment(main, 0xE2, &body), 0xE1, &exif)
        };
        let bytes = sony_photo(gap, header, &block);
        let info = Cover::new(bytes.clone()).unwrap().info();
        assert_eq!(
            (info.after_image, info.extra_images),
            (AfterImage::Nothing, 1)
        );
        at_new_lengths(&bytes, bytes.len() - block.len(), |new, place| {
            assert_eq!(TIFF + long(new, preview_value(new)), place);
            let (base, entries) = mpf_entries(new);
            assert_eq!(entries[0].0 as usize, primary_end(new));
            let (size, offset) = entries[1];
            assert_eq!(base + offset as usize, place + prefix);
            assert_eq!(size as usize, jpeg.len());
            assert_eq!(&new[place..], &block[..]);
        });
    }
}
