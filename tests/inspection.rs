//! What `inspect` and the photo's facts say of a file: the marker segments with their places, the
//! coding, what follows the image, and the restart interval.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/files.rs"]
mod files;
#[path = "support/photos.rs"]
mod photos;

use files::written_with;
use photos::photo_bytes;
use stego_core::{Coding, Content, Cover, Settings, fit, inspect};

const SOF2: [u8; 13] = [0xFF, 0xC2, 0, 11, 8, 0, 1, 0, 1, 1, 1, 0x11, 0];

/// A file of `count` segments, the start and the end marker counted: empty comments, a
/// progressive frame header as the last one before the end, and `tail` after it.
fn of_segments(count: usize, tail: &[u8]) -> Vec<u8> {
    let mut file = vec![0xFF, 0xD8];
    for _ in 0..count - 3 {
        file.extend([0xFF, 0xFE, 0, 2]);
    }
    file.extend(SOF2);
    file.extend([0xFF, 0xD9]);
    file.extend(tail);
    file
}

#[test]
fn a_cut_list_of_segments_hides_neither_the_coding_nor_what_follows() {
    for (count, cut) in [(4095, false), (4096, false), (4097, true), (20_000, true)] {
        let report = inspect(&of_segments(count, &[1, 2, 3]));
        assert_eq!(report.segments.len(), count.min(4096), "{count}");
        assert_eq!(report.truncated, cut, "{count}");
        assert_eq!(report.coding, Coding::Progressive, "{count}");
        assert_eq!(report.trailing_bytes, 3, "{count}");
        assert!(report.complete, "{count}");
        assert_eq!(inspect(&of_segments(count, &[])).trailing_bytes, 0);
    }
}

#[test]
fn a_walk_that_does_not_reach_the_end_says_so() {
    // Without the end marker, cut inside a segment, and more segments than the core reads.
    let whole = of_segments(100, &[]);
    let long = of_segments(70_000, &[1, 2, 3]);
    for file in [&whole[..whole.len() - 2], &whole[..200], &long[..], b"text"] {
        let report = inspect(file);
        assert!(!report.complete);
        assert_eq!(report.trailing_bytes, 0);
    }
    assert!(inspect(&long).truncated);
}

#[test]
fn a_segment_s_place_is_its_marker_s_and_fill_belongs_to_none() {
    for filler in [
        &[][..],
        &[0xFF],
        &[0xFF; 5],
        &[0],
        &[0; 10],
        &[0, 0, 0, 0xFF, 0xFF],
    ] {
        // Before a comment, before the frame header, and between a scan's data and the end.
        let mut file = vec![0xFF, 0xD8];
        file.extend(filler);
        file.extend([0xFF, 0xFE, 0, 4, b'h', b'i']);
        file.extend(filler);
        file.extend(SOF2);
        file.extend([0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 0, 0, 0x12, 0xFF, 0, 0x34]);
        let coded = file.len();
        let ones: Vec<u8> = filler.iter().copied().filter(|&b| b == 0xFF).collect();
        file.extend(&ones);
        file.extend([0xFF, 0xD9]);
        let report = inspect(&file);
        let markers: Vec<u8> = report.segments.iter().map(|s| s.marker).collect();
        assert_eq!(markers, [0xD8, 0xFE, 0xC2, 0xDA, 0xD9], "{filler:?}");
        let mut sum = 0;
        for segment in &report.segments {
            assert_eq!(
                file[segment.offset..segment.offset + 2],
                [0xFF, segment.marker],
                "{filler:?}"
            );
            sum += segment.bytes;
        }
        assert_eq!(sum, file.len() - 2 * filler.len() - ones.len());
        assert_eq!(report.segments[1].bytes, 6);
        let scan = &report.segments[3];
        assert_eq!(scan.offset + scan.bytes, coded, "{filler:?}");
    }
}

/// `file` with a restart interval defined right before its scan number `index`.
fn with_interval(file: &[u8], index: usize, interval: u16) -> Vec<u8> {
    let scans: Vec<usize> = (0..file.len() - 1)
        .filter(|&at| file[at..at + 2] == [0xFF, 0xDA])
        .collect();
    let (before, after) = file.split_at(scans[index]);
    let [high, low] = interval.to_be_bytes();
    [before, &[0xFF, 0xDD, 0, 4, high, low], after].concat()
}

/// The interval shown is the first scan's with luminance, whatever the others have. An interval
/// longer than a scan puts no marker into it.
#[test]
fn the_restart_interval_shown_is_the_one_of_the_luminance_scan() {
    let three = include_bytes!("data/three-scans.jpg");
    let shown = |file: &[u8]| Cover::new(file.to_vec()).unwrap().info().restart_interval;
    assert_eq!(shown(three), 0);
    let later = with_interval(three, 1, 60_000);
    assert_eq!(shown(&later), 0, "the first scan has none");
    let both = with_interval(&with_interval(three, 1, 50_000), 0, 60_000);
    assert_eq!(shown(&both), 60_000);
    // Such a photo is written with every interval where it was.
    let new = written_with(both.clone(), 4);
    assert_eq!(shown(&new), 60_000);
    assert_eq!(shown(&photo_bytes(320, 240, 46, 10)), 10);
}

/// A flat photo of one block: built as any other, with no coefficient to change.
#[test]
fn a_usable_file_may_have_no_room() {
    let mut flat = Vec::new();
    jpeg_encoder::Encoder::new(&mut flat, 90)
        .encode(&[128; 8 * 8 * 3], 8, 8, jpeg_encoder::ColorType::Rgb)
        .unwrap();
    let settings = Settings::default();
    let word = Content::text("x").unwrap();
    for (file, holds) in [(flat, false), (photo_bytes(320, 240, 3, 0), true)] {
        assert_eq!(inspect(&file).usable, Ok(()));
        let cover = Cover::new(file).unwrap();
        // What writing would tell of it does not depend on the room either.
        assert!(!cover.notices(&settings).is_empty());
        assert_eq!(cover.capacity(&settings).max_bytes > 0, holds);
        let room = fit(&[&cover], &settings, &word, None).unwrap();
        assert_eq!(room.secret.possible(), holds);
    }
}
