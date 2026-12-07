//! The library on wasm32-unknown-unknown, the browser build, which `run.mjs` runs in Node: the
//! known answers of the startup self-test, a message written into a photo and read back with its
//! secrets in the allocator's memory, the browser's memory limit on a photo too large for it, and
//! the strict mode's refusal, as a browser gives no protected stack.

use jpeg_encoder::{ColorType, Encoder};
use stego_core::{
    Content, Cover, Password, Random, Reading, Secret, Settings, StegoError, hide, reveal,
    startup_self_test, strict,
};

/// A deterministic source for these checks only (SplitMix64); a host gives its system's.
struct Counting(u64);

impl Random for Counting {
    fn fill(&mut self, bytes: &mut [u8]) -> Result<(), StegoError> {
        for chunk in bytes.chunks_mut(8) {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            let word = z.to_le_bytes();
            for (byte, value) in chunk.iter_mut().zip(word) {
                *byte = value;
            }
        }
        Ok(())
    }
}

/// A textured 320 × 240 colour photo, as a camera's would have AC coefficients in most blocks.
fn photo() -> Option<Vec<u8>> {
    let mut noise = Counting(5);
    let mut pixels = vec![0_u8; 320 * 240 * 3];
    noise.fill(&mut pixels).ok()?;
    for (i, pixel) in pixels.chunks_mut(3).enumerate() {
        let (x, y) = (i % 320, i / 320);
        let base = ((x * 3 + y * 2) % 200) as u8;
        for channel in pixel.iter_mut() {
            *channel = base.saturating_add(*channel / 3);
        }
    }
    let mut bytes = Vec::new();
    Encoder::new(&mut bytes, 90)
        .encode(&pixels, 320, 240, ColorType::Rgb)
        .ok()?;
    Some(bytes)
}

/// How many known answers the startup self-test ran, when every one held; else 0.
#[expect(
    unsafe_code,
    reason = "Node finds the export by its name, which `no_mangle` keeps"
)]
#[unsafe(no_mangle)]
pub extern "C" fn known_answers() -> u32 {
    let report = startup_self_test();
    match report.passed() {
        true => u32::try_from(report.checks().len()).unwrap_or(0),
        false => 0,
    }
}

/// Four checks of a message in one photo: the photo opens, the message is written into it, the
/// written photo gives it back with the password, and another password finds nothing.
#[expect(
    unsafe_code,
    reason = "Node finds the export by its name, which `no_mangle` keeps"
)]
#[unsafe(no_mangle)]
pub extern "C" fn round_trip() -> u32 {
    let Some(bytes) = photo() else {
        return 0;
    };
    let Ok(cover) = Cover::new(bytes) else {
        return 0;
    };
    let mut passed = 1;
    let (Ok(content), Ok(key), Ok(other)) = (
        Content::text("written in the browser build"),
        Password::new("wasm check password"),
        Password::new("another check password"),
    ) else {
        return passed;
    };
    let secret = Secret {
        content: &content,
        password: &key,
    };
    let Ok(result) = hide(
        &[&cover],
        &Settings::default(),
        secret,
        None,
        &mut Counting(9),
    ) else {
        return passed;
    };
    let Some(file) = result.files().first() else {
        return passed;
    };
    passed += 1;
    let Ok(written) = Cover::new(file.clone()) else {
        return passed;
    };
    if let Ok(Reading::Complete(found)) = reveal(&[&written], &key)
        && found.content().as_text() == Some("written in the browser build")
    {
        passed += 1;
    }
    if matches!(reveal(&[&written], &other), Ok(Reading::Nothing)) {
        passed += 1;
    }
    passed
}

/// One check: a photo whose frame says 10,000 × 10,000 pixels is refused before it is decoded,
/// as the browser's memory could not hold the most demanding job on it.
#[expect(
    unsafe_code,
    reason = "Node finds the export by its name, which `no_mangle` keeps"
)]
#[unsafe(no_mangle)]
pub extern "C" fn memory_limit() -> u32 {
    let Some(mut bytes) = photo() else {
        return 0;
    };
    let Some(frame) = bytes.windows(2).position(|w| w == [0xFF, 0xC0]) else {
        return 0;
    };
    // The frame header: marker, length, precision, then height and width.
    let size = 10_000_u16.to_be_bytes();
    for at in [frame + 5, frame + 7] {
        for (offset, byte) in size.iter().enumerate() {
            let Some(slot) = bytes.get_mut(at + offset) else {
                return 0;
            };
            *slot = *byte;
        }
    }
    u32::from(matches!(Cover::new(bytes), Err(StegoError::Memory)))
}

/// One check: the strict mode is refused, as the browser gives no protected stack.
#[expect(
    unsafe_code,
    reason = "Node finds the export by its name, which `no_mangle` keeps"
)]
#[unsafe(no_mangle)]
pub extern "C" fn strict_mode() -> u32 {
    u32::from(matches!(
        strict(|| Ok(1_u32)),
        Err(StegoError::StrictUnavailable)
    ))
}
