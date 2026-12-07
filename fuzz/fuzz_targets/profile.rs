//! Any text as a method's profile, as a person types it: reading it never panics, and settings read
//! from it write a profile that reads back as the same settings.
#![no_main]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a fuzz target answers by stopping the run: its unwraps and assertions are its checks"
)]

use libfuzzer_sys::fuzz_target;
use stego_core::Settings;

fuzz_target!(|bytes: &[u8]| {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return;
    };
    let Ok(settings) = Settings::from_profile(text) else {
        return;
    };
    let profile = settings.profile();
    assert_eq!(
        Settings::from_profile(&profile),
        Ok(settings),
        "{text:?} gave {profile:?}"
    );
});
