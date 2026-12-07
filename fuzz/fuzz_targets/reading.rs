//! Any bytes as a written photo behind a byte that names the mode and the seed, read under the
//! measurements' seeded keys: the sites are gathered and the trellis code read whatever the
//! coefficients hold, a record written under those keys (the first inputs `seeds.rs` writes) is
//! opened and its plaintext parsed, and anything else stops at the record's tag, without a panic.
//! The seeded keys spare the password's stretch, which no input reaches.
#![no_main]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a fuzz target answers by stopping the run: its unwraps and assertions are its checks"
)]

use libfuzzer_sys::fuzz_target;
use stego_core::research::{Plan, read_back};
use stego_core::{Cover, Mode, Settings};

fuzz_target!(|bytes: &[u8]| {
    let Some((&choice, photo)) = bytes.split_first() else {
        return;
    };
    let Ok(cover) = Cover::new(photo.to_vec()) else {
        return;
    };
    // Each mode at a rate and share its writer takes on a 320 × 240 photo.
    let (mode, rate, share) = match choice % 4 {
        0 => (Mode::Standard, 0.05, 0.0),
        1 => (Mode::Decoy, 0.4, 0.05),
        2 => (Mode::Nested, 0.2, 0.1),
        _ => (Mode::Separate, 0.05, 0.05),
    };
    let settings = Settings {
        mode,
        workers: 1,
        ..Settings::default()
    };
    let plan = Plan {
        settings,
        rate,
        share,
        seed: u64::from(choice),
    };
    let decoy = (mode != Mode::Standard).then_some(16);
    let _ = read_back(&cover, &plan, 16, decoy);
});
