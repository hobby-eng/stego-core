//! The library on wasm32-unknown-unknown, the browser build, which `run.mjs` runs in Node: the
//! known answers of the startup self-test, a message written into a photo and read back with its
//! secrets in the allocator's memory, the browser's memory limit on a photo and on a set too large
//! for it, and the strict mode's refusal, as a browser gives no protected stack.

use jpeg_encoder::{ColorType, Encoder};
use std::sync::atomic::{AtomicBool, Ordering};
use stego_core::{
    Addition, CARRIERS_MAX, Content, Cover, Monitor, Password, Place, Progress, Random, Reading,
    Secret, Settings, StegoError, Step, extend_monitored, hide, reveal, startup_self_test, strict,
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
    textured(320, 240, 5)
}

/// A textured colour photo of `width` × `height` pixels, its noise from `seed`.
fn textured(width: u16, height: u16, seed: u64) -> Option<Vec<u8>> {
    let (columns, rows) = (usize::from(width), usize::from(height));
    let mut noise = Counting(seed);
    let mut pixels = vec![0_u8; columns * rows * 3];
    noise.fill(&mut pixels).ok()?;
    for (i, pixel) in pixels.chunks_mut(3).enumerate() {
        let (x, y) = (i % columns, i / columns);
        let base = ((x * 3 + y * 2) % 200) as u8;
        for channel in pixel.iter_mut() {
            *channel = base.saturating_add(*channel / 3);
        }
    }
    let mut bytes = Vec::new();
    Encoder::new(&mut bytes, 90)
        .encode(&pixels, width, height, ColorType::Rgb)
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

/// Whether the job read the set, and, when `stop` is set, a stop at the first chance.
struct Watch {
    stop: bool,
    read: AtomicBool,
}

impl Monitor for Watch {
    fn progress(&self, at: Progress) {
        self.read.fetch_or(at.step == Step::Read, Ordering::Relaxed);
    }

    fn stopped(&self) -> bool {
        self.stop
    }
}

/// Three checks of the memory a growing set may take. The set's two photos are given with a large
/// photo of no set many times over, which counts each time and is decoded once. From some count
/// on, reading the set is refused before it begins. One photo fewer is read, and refused before
/// the new photo is written, whose job holds the new file and its coefficients besides. Three
/// fewer than the first refusal have the room, and the set grows.
#[expect(
    unsafe_code,
    reason = "Node finds the export by its name, which `no_mangle` keeps"
)]
#[unsafe(no_mangle)]
pub extern "C" fn growth_limit() -> u32 {
    growth_checks().unwrap_or(0)
}

fn growth_checks() -> Option<u32> {
    let cover = |width, height, seed| Cover::new(textured(width, height, seed)?).ok();
    let key = Password::new("a browser build's set password").ok()?;
    let content = Content::text("a set that grows").ok()?;
    let secret = Secret {
        content: &content,
        password: &key,
    };
    let settings = Settings {
        needed: Some(2),
        ..Settings::default()
    };
    let (first, second) = (cover(320, 240, 11)?, cover(320, 240, 12)?);
    let written = hide(
        &[&first, &second],
        &settings,
        secret,
        None,
        &mut Counting(13),
    )
    .ok()?;
    let members: Vec<Cover> = written
        .files()
        .iter()
        .map(|file| Cover::new(file.clone()).ok())
        .collect::<Option<_>>()?;
    let (other, new) = (cover(1600, 1152, 14)?, cover(1600, 1152, 15)?);
    // The job with `count` photos given in all: its error, and whether it read the set.
    let grow = |count: usize, stop: bool| {
        let given: Vec<&Cover> = members
            .iter()
            .chain(std::iter::repeat(&other))
            .take(count)
            .collect();
        let addition = Addition {
            photos: &given,
            photo: &new,
            password: &key,
            behind: None,
            place: Place::Next,
        };
        let watch = Watch {
            stop,
            read: AtomicBool::new(false),
        };
        let job = extend_monitored(&addition, &settings, &mut Counting(16), &watch);
        (job.err(), watch.read.load(Ordering::Relaxed))
    };
    // A job that passes the first check stops at once.
    let limit =
        (3..=CARRIERS_MAX).find(|&count| grow(count, true).0 == Some(StegoError::Memory))?;
    let refused = [
        grow(limit, false) == (Some(StegoError::Memory), false),
        grow(limit - 1, false) == (Some(StegoError::Memory), true),
        grow(limit - 3, false).0.is_none(),
    ];
    u32::try_from(refused.into_iter().filter(|&passed| passed).count()).ok()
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
