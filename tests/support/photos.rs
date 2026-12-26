//! Synthetic photos and a deterministic random source, shared by the integration tests.

#![allow(dead_code, reason = "each test crate uses some of the helpers")]

use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use stego_core::{Cover, Password, Random, StegoError};

/// A deterministic source for tests only (SplitMix64).
pub struct TestRandom(pub u64);

impl Random for TestRandom {
    fn fill(&mut self, bytes: &mut [u8]) -> Result<(), StegoError> {
        for chunk in bytes.chunks_mut(8) {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            chunk.copy_from_slice(&z.to_le_bytes()[..chunk.len()]);
        }
        Ok(())
    }
}

/// A textured colour photo: gradients plus noise, so that most blocks have AC coefficients.
pub fn photo(width: u16, height: u16, seed: u64) -> Cover {
    styled(width, height, seed, SamplingFactor::F_1_1, 0)
}

/// [`photo`] with chroma subsampling and restart markers.
pub fn styled(width: u16, height: u16, seed: u64, sampling: SamplingFactor, restart: u16) -> Cover {
    Cover::new(encoded(width, height, seed, |encoder| {
        encoder.set_sampling_factor(sampling);
        if restart > 0 {
            encoder.set_restart_interval(restart);
        }
    }))
    .unwrap()
}

/// The bytes of a textured 4:4:4 photo, with restart markers every `restart` MCUs (0 for none).
pub fn photo_bytes(width: u16, height: u16, seed: u64, restart: u16) -> Vec<u8> {
    encoded(width, height, seed, |encoder| {
        encoder.set_sampling_factor(SamplingFactor::F_1_1);
        if restart > 0 {
            encoder.set_restart_interval(restart);
        }
    })
}

/// [`photo`] with Huffman tables made for its own symbols, which often lack some codes.
pub fn optimized(width: u16, height: u16, seed: u64) -> Cover {
    Cover::new(encoded(width, height, seed, |encoder| {
        encoder.set_optimized_huffman_tables(true);
    }))
    .unwrap()
}

fn encoded(
    width: u16,
    height: u16,
    seed: u64,
    setup: impl FnOnce(&mut Encoder<&mut Vec<u8>>),
) -> Vec<u8> {
    let mut noise = TestRandom(seed);
    let mut pixels = vec![0_u8; usize::from(width) * usize::from(height) * 3];
    noise.fill(&mut pixels).unwrap();
    for (i, pixel) in pixels.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = (i % usize::from(width)) as u32;
        let y = (i / usize::from(width)) as u32;
        let base = ((x * 3 + y * 2) % 200) as u8;
        for channel in pixel.iter_mut() {
            *channel = base.saturating_add(*channel / 3);
        }
    }
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, 90);
    setup(&mut encoder);
    encoder
        .encode(&pixels, width, height, ColorType::Rgb)
        .unwrap();
    bytes
}

pub fn password(text: &str) -> Password {
    Password::new(text).unwrap()
}

/// [`photo`] whose left half is one flat grey, where some cost models price every change as
/// impossible.
pub fn half_flat(width: u16, height: u16, seed: u64) -> Cover {
    Cover::new(half_flat_bytes(width, height, seed, 0)).unwrap()
}

/// The bytes of [`half_flat`], with restart markers every `restart` MCUs (0 for none).
pub fn half_flat_bytes(width: u16, height: u16, seed: u64, restart: u16) -> Vec<u8> {
    let mut noise = TestRandom(seed);
    let mut pixels = vec![0_u8; usize::from(width) * usize::from(height) * 3];
    noise.fill(&mut pixels).unwrap();
    for (i, pixel) in pixels.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = i % usize::from(width);
        let y = i / usize::from(width);
        let base = ((x * 3 + y * 2) % 200) as u8;
        for channel in pixel.iter_mut() {
            *channel = if x < usize::from(width) / 2 {
                128
            } else {
                base.saturating_add(*channel / 3)
            };
        }
    }
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, 90);
    if restart > 0 {
        encoder.set_restart_interval(restart);
    }
    encoder
        .encode(&pixels, width, height, ColorType::Rgb)
        .unwrap();
    bytes
}
