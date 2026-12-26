//! Bytes that claim to be a photo: the inspection of the file, the memory its header asks for,
//! opening it, and every call on what opens that needs no password: its details, whether it can be
//! written, the reason to expect a RAW file, and the notices and the room under each length setting. Nothing panics, a photo that opens keeps the bytes it was given,
//! the inspection agrees on its size, and settings that refuse a photo give it no notices, while
//! settings that take it name the original's care first.
#![no_main]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a fuzz target answers by stopping the run: its unwraps and assertions are its checks"
)]

use libfuzzer_sys::fuzz_target;
use stego_core::{Content, Cover, Length, Notice, Settings, fit, inspect, memory_estimate};

const LENGTHS: [Length; 5] = [
    Length::Plain,
    Length::Strict,
    Length::Always,
    Length::WhenNeeded,
    Length::Free,
];

fuzz_target!(|bytes: &[u8]| {
    let inspection = inspect(bytes);
    assert_eq!(inspection.file_bytes, bytes.len());
    let estimate = memory_estimate(bytes);
    let Ok(cover) = Cover::new(bytes.to_vec()) else {
        return;
    };
    assert!(
        estimate.is_ok(),
        "a photo that opens has a header to estimate from"
    );
    assert_eq!(cover.bytes(), bytes);
    assert_eq!(cover.info().file_bytes, bytes.len());
    let _ = (cover.writable(), cover.raw_reason());
    let content = Content::text("fuzz").unwrap();
    for length in LENGTHS {
        let settings = Settings {
            length,
            ..Settings::default()
        };
        let notices = cover.notices(&settings);
        let room = fit(&[&cover], &settings, &content, None);
        if notices.is_empty() {
            assert!(room.is_err(), "{length:?}: taken without notices");
        } else {
            assert_eq!(notices[0], Notice::KeepOriginalPrivate, "{length:?}");
        }
        let _ = cover.capacity(&settings);
    }
});
