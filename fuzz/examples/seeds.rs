//! Writes the first inputs of the `cover` target, small photos of the kinds the container follows
//! (plain, with restart markers, greyscale, an extra image after the main one, a Samsung trailer,
//! zeros after the image) and the test photo of three scans; and of the `reading` target, a photo
//! written under the seeded keys of each mode, behind the byte that names the mode. It stops where
//! a mode writes nothing or its photo does not read back: a run without that mode's seed would never
//! open one of its records.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a helper that writes the first inputs: it stops at a fault"
)]

use jpeg_encoder::{ColorType, Encoder};
use stego_core::research::{Plan, read_back, write};
use stego_core::{Cover, Mode, Settings};

/// A textured `width` × `height` photo, in colour or grey, with restart markers every `restart`
/// MCUs (0 for none).
fn photo(width: u16, height: u16, colour: bool, restart: u16) -> Vec<u8> {
    let channels = if colour { 3 } else { 1 };
    let pixels: Vec<u8> = (0..usize::from(width) * usize::from(height) * channels)
        .map(|i| ((i * 37) % 251) as u8)
        .collect();
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, 85);
    if restart > 0 {
        encoder.set_restart_interval(restart);
    }
    let kind = if colour {
        ColorType::Rgb
    } else {
        ColorType::Luma
    };
    encoder.encode(&pixels, width, height, kind).unwrap();
    out
}

/// A Samsung SEF trailer of one record of capture time.
fn samsung() -> Vec<u8> {
    let (kind, name, value) = (0x0a01_0000_u32, b"Image_UTC_Data", b"1660424921000");
    let mut sef = kind.to_le_bytes().to_vec();
    sef.extend((name.len() as u32).to_le_bytes());
    sef.extend(name);
    sef.extend(value);
    let size = sef.len() as u32;
    let directory = sef.len() as u32;
    sef.extend(b"SEFH");
    sef.extend(106_u32.to_le_bytes());
    sef.extend(1_u32.to_le_bytes());
    sef.extend(kind.to_le_bytes());
    sef.extend(directory.to_le_bytes());
    sef.extend(size.to_le_bytes());
    sef.extend(24_u32.to_le_bytes());
    sef.extend(b"SEFT");
    sef
}

/// The reading target's plan for a leading byte: as `fuzz_targets/reading.rs` makes it.
fn plan(choice: u8) -> Plan {
    // Each mode at a rate and share its writer takes on a 320 × 240 photo.
    let (mode, rate, share) = match choice % 4 {
        0 => (Mode::Standard, 0.05, 0.0),
        1 => (Mode::Decoy, 0.4, 0.05),
        2 => (Mode::Nested, 0.2, 0.1),
        _ => (Mode::Separate, 0.05, 0.05),
    };
    Plan {
        settings: Settings {
            mode,
            workers: 1,
            ..Settings::default()
        },
        rate,
        share,
        seed: u64::from(choice),
    }
}

fn main() {
    let root = std::env::args()
        .nth(1)
        .expect("the corpus folder, which gets `cover/` and `reading/`");
    // A fresh checkout has no corpus folder: the folder is not kept in Git.
    let (cover, reading) = (format!("{root}/cover"), format!("{root}/reading"));
    std::fs::create_dir_all(&cover).unwrap();
    std::fs::create_dir_all(&reading).unwrap();
    let plain = photo(64, 48, true, 0);
    let mut seeds = vec![
        plain.clone(),
        photo(64, 48, true, 2),
        photo(48, 32, false, 0),
        include_bytes!("../../tests/data/three-scans.jpg").to_vec(),
        include_bytes!("../../tests/data/progressive.jpg").to_vec(),
        include_bytes!("../../tests/data/progressive-restarts.jpg").to_vec(),
    ];
    let mut trailer = plain.clone();
    trailer.extend(samsung());
    seeds.push(trailer);
    let mut zeros = plain.clone();
    zeros.extend([0; 300]);
    seeds.push(zeros);
    let mut extra = plain;
    extra.extend(photo(16, 16, true, 0));
    seeds.push(extra);
    for (number, seed) in seeds.iter().enumerate() {
        std::fs::write(format!("{cover}/seed-{number}.jpg"), seed).unwrap();
    }
    // The reading target takes a leading byte for its mode and seed, then the photo: a photo
    // written under the seeded keys of each mode, so that the reader opens a record.
    let large = Cover::new(photo(320, 240, true, 0)).unwrap();
    for choice in 0..4 {
        let plan = plan(choice);
        let written = write(&large, &plan).expect("each mode writes on this photo at its rate");
        let new = Cover::new(written.file.clone()).unwrap();
        let read = read_back(&new, &plan, written.secret_bytes, written.decoy_bytes);
        assert_eq!(read, Ok(true), "mode {:?}", plan.settings.mode);
        let mut seed = vec![choice];
        seed.extend(&written.file);
        std::fs::write(format!("{reading}/written-{choice}.jpg"), seed).unwrap();
    }
}
