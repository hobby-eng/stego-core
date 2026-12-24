//! Progressive photos: read, written with tables made again for their scans, and refused where a
//! length must be kept. The fixtures are jpegtran's (libjpeg-turbo 2.1.5) from
//! `data/three-scans.jpg`, so libjpeg wrote every byte that must come back.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/files.rs"]
mod files;
#[path = "support/photos.rs"]
mod photos;

use files::{EOI, with_extra, written_under, written_with};
use stego_core::{
    Coding, Content, Cover, Damage, Length, Settings, SiteRule, StegoError, fit, inspect,
};

const PLAIN: &[u8] = include_bytes!("data/progressive.jpg");
/// Twelve scans, the luminance refined three times, a restart marker every three rows.
const RESTARTS: &[u8] = include_bytes!("data/progressive-restarts.jpg");
const SEQUENTIAL: &[u8] = include_bytes!("data/three-scans.jpg");

/// Every segment's marker and body, in order.
fn segments(bytes: &[u8]) -> Vec<(u8, &[u8])> {
    let (mut out, mut at) = (Vec::new(), 2);
    while bytes[at..at + 2] != EOI {
        let length = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        out.push((bytes[at + 1], &bytes[at + 4..at + 2 + length]));
        at += 2 + length;
        while out.last().unwrap().0 == 0xDA
            && !(bytes[at] == 0xFF && !matches!(bytes[at + 1], 0 | 0xD0..=0xD7))
        {
            at += 1;
        }
    }
    out
}

#[test]
fn a_progressive_photo_is_written_with_the_same_scans_and_new_tables() {
    for (bytes, scans) in [(PLAIN, 10), (RESTARTS, 12)] {
        let info = Cover::new(bytes.to_vec()).unwrap().info();
        assert_eq!((info.scans, info.components), (scans, 3));
        let new = written_with(bytes.to_vec(), 4);
        let (old, new) = (segments(bytes), segments(&new));
        assert_eq!(old.len(), new.len());
        for (old, new) in old.iter().zip(&new) {
            assert_eq!(old.0, new.0);
            assert!(old.0 == 0xC4 || old.1 == new.1, "only tables change");
        }
        assert!(old != new, "a table follows its scan");
    }
}

/// The same photo coded in one way and the other has the same coefficients, so the same room.
#[test]
fn a_progressive_photo_has_the_room_of_a_sequential_one() {
    let room = |bytes: &[u8]| {
        let cover = Cover::new(bytes.to_vec()).unwrap();
        SiteRule::ALL.map(|site_rule| {
            let settings = Settings {
                site_rule,
                ..Settings::default()
            };
            (cover.info().nonzero_ac, cover.capacity(&settings).sites)
        })
    };
    assert_eq!(room(PLAIN), room(SEQUENTIAL));
    assert_eq!(room(RESTARTS), room(SEQUENTIAL));
}

/// Rules that make and remove nonzero coefficients change the runs of zeros and of ended blocks.
#[test]
fn every_site_rule_writes_and_reads_back() {
    for site_rule in SiteRule::ALL {
        let settings = Settings {
            site_rule,
            ..Settings::default()
        };
        for bytes in [PLAIN, RESTARTS] {
            assert_ne!(written_under(bytes.to_vec(), 2, &settings), bytes);
        }
    }
}

#[test]
fn a_length_that_must_be_kept_is_refused() {
    let content = Content::text("c").unwrap();
    let refusal = |bytes: Vec<u8>, length: Length| {
        let cover = Cover::new(bytes).unwrap();
        let settings = Settings {
            length,
            ..Settings::default()
        };
        assert!(cover.notices(&settings).is_empty());
        assert_eq!(cover.capacity(&settings).sites, 0);
        fit(&[&cover], &settings, &content, None).err()
    };
    let kept = Some(StegoError::LengthNotKept);
    assert_eq!(refusal(PLAIN.to_vec(), Length::Always), kept);
    // Headers between the scans would move.
    let moved = Some(StegoError::TrailingData);
    assert_eq!(refusal(PLAIN.to_vec(), Length::Strict), moved);
    // Data that is not followed keeps the length under the default setting.
    let followed = [PLAIN, b"data of a kind not known"].concat();
    assert_eq!(refusal(followed, Length::WhenNeeded), kept);
}

/// A progressive extra image is followed as a sequential one is.
#[test]
fn a_progressive_extra_image_is_kept_and_followed() {
    let bytes = with_extra(&photos::photo_bytes(640, 480, 41, 0), PLAIN);
    let cover = Cover::new(bytes.clone()).unwrap();
    assert_eq!(cover.info().extra_images, 1);
    assert_eq!(cover.writable(), Ok(()));
    assert!(written_with(bytes, 100).ends_with(PLAIN));
}

#[test]
fn a_broken_progression_is_refused() {
    let heads: Vec<usize> = (0..PLAIN.len() - 1)
        .filter(|&i| PLAIN[i..i + 2] == [0xFF, 0xDA])
        .map(|i| i + 2 + usize::from(PLAIN[i + 3]))
        .collect();
    assert_eq!(heads.len(), 10);
    let with = |scan: usize, change: [u8; 3]| {
        let mut bytes = PLAIN.to_vec();
        bytes[heads[scan] - 3..heads[scan]].copy_from_slice(&change);
        Cover::new(bytes).err()
    };
    let jpeg = Some(StegoError::Jpeg);
    // DC with AC, a band turned round or past the block, bits that skip or repeat a step.
    assert_eq!(with(0, [0, 5, 0x01]), jpeg);
    assert_eq!(with(1, [5, 1, 0x02]), jpeg);
    assert_eq!(with(1, [1, 64, 0x02]), jpeg);
    assert_eq!(with(5, [1, 63, 0x20]), jpeg);
    assert_eq!(with(5, [1, 63, 0x02]), jpeg);
    assert_eq!(with(1, [1, 5, 0x0E]), jpeg);
    // Without its last scan the photo lacks bits a change could need.
    let marker = PLAIN.windows(2).rposition(|w| w == [0xFF, 0xDA]).unwrap();
    let short = [&PLAIN[..marker], &EOI].concat();
    assert_eq!(Cover::new(short).err(), Some(StegoError::JpegProfile));
    // Cut inside a scan, or claiming more blocks than its scans hold.
    let cut = Cover::new(PLAIN[..PLAIN.len() / 2].to_vec()).err();
    assert_eq!(cut, Some(StegoError::Damaged(Damage::CutShort)));
    let frame = PLAIN.windows(2).position(|w| w == [0xFF, 0xC2]).unwrap();
    let mut large = PLAIN.to_vec();
    large[frame + 5..frame + 9].copy_from_slice(&[0xFF; 4]);
    let refused = Cover::new(large).err();
    assert_eq!(refused, Some(StegoError::Damaged(Damage::CutShort)));
}

#[test]
fn the_inspection_names_a_progressive_photo() {
    assert_eq!(inspect(PLAIN).coding, Coding::Progressive);
}
