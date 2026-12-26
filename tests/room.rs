//! The room of a photo whose coefficients are known: the planned rate counted to the bit, and what
//! a decoy's changes can hold. The expected numbers are worked out by hand from the size classes
//! (bodies of 64, 80, 96, 112, 128, 160 … bytes, a record of 40 bytes more, 27 bytes of a body not
//! the text's) and never taken from the library.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/photos.rs"]
mod photos;

use jpeg_encoder::{ColorType, Encoder};
use photos::{TestRandom, password};
use std::f64::consts::PI;
use stego_core::{Content, Cover, Mode, Rate, Secret, Settings, SiteRule, fit, hide, reveal};

/// Row and column of an AC coefficient in its block, its step in table K.1 of T.81, which is the
/// table of quality 50, and its quantized value.
type Level = (usize, usize, f64, i32);

/// Ten low frequencies and their steps.
const LOW: [(usize, usize, f64); 10] = [
    (0, 1, 11.0),
    (1, 0, 12.0),
    (2, 0, 14.0),
    (1, 1, 12.0),
    (0, 2, 10.0),
    (0, 3, 16.0),
    (1, 2, 14.0),
    (2, 1, 13.0),
    (3, 0, 14.0),
    (2, 2, 16.0),
];

/// A greyscale photo of `wide` × `high` blocks, each with exactly the levels that `of` gives for
/// its number and no other AC coefficient.
fn levelled(wide: usize, high: usize, of: impl Fn(usize) -> Vec<Level>) -> Cover {
    let (width, height) = (wide * 8, high * 8);
    let scale = |k: usize| if k == 0 { 0.5_f64.sqrt() } else { 1.0 };
    let wave = |x: usize, k: usize| ((2 * x + 1) as f64 * k as f64 * PI / 16.0).cos();
    let mut pixels = vec![0_u8; width * height];
    for block in 0..wide * high {
        let levels = of(block);
        for y in 0..8 {
            for x in 0..8 {
                // The inverse transform of T.81 A.3.3 of the levels times their steps.
                let value: f64 = levels
                    .iter()
                    .map(|&(v, u, step, level)| {
                        let amplitude = step * f64::from(level) / 4.0;
                        amplitude * scale(u) * scale(v) * wave(x, u) * wave(y, v)
                    })
                    .sum();
                let at = ((block / wide) * 8 + y) * width + (block % wide) * 8 + x;
                pixels[at] = (128.0 + value).round() as u8;
            }
        }
    }
    let mut bytes = Vec::new();
    let size = |side: usize| u16::try_from(side).unwrap();
    Encoder::new(&mut bytes, 50)
        .encode(&pixels, size(width), size(height), ColorType::Luma)
        .unwrap();
    let cover = Cover::new(bytes).unwrap();
    assert_eq!(cover.info().quality, Some(50));
    let count: usize = (0..wide * high).map(|block| of(block).len()).sum();
    assert_eq!(cover.info().nonzero_ac, count);
    cover
}

/// The settings of `mode` at `thousandths` of a bit per non-zero coefficient.
fn at_rate(mode: Mode, thousandths: u16) -> Settings {
    Settings {
        mode,
        rate: Rate::from_thousandths(thousandths).unwrap(),
        ..Settings::default()
    }
}

/// 12,800 non-zero coefficients at 0.145 carry 1,856 bits: a record of 232 bytes, a body of 192, a
/// text of 165. Counted in fractions the product falls below 1,856 and a whole class is lost.
#[test]
fn a_planned_rate_that_meets_a_size_class_gives_that_class() {
    let of = |blocks| levelled(blocks, 80, |_| vec![(0, 1, 11.0, 5)]);
    let word = Content::text("x").unwrap();
    for (blocks, rate, text) in [
        (160, 145, 165),
        // A coefficient less than the class needs, by a row of blocks and by the rate.
        (159, 145, 133),
        (160, 144, 133),
        (161, 145, 165),
    ] {
        let cover = of(blocks);
        for mode in [Mode::Standard, Mode::Decoy] {
            let settings = at_rate(mode, rate);
            let case = (blocks, rate, mode);
            assert_eq!(
                cover.capacity(&settings).recommended_bytes,
                text,
                "{case:?}"
            );
            let room = fit(&[&cover], &settings, &word, None).unwrap();
            assert_eq!(room.secret.recommended, text, "{case:?}");
        }
    }
}

/// The decoy is padded to the class the rate gives, the same with a secret behind it or without:
/// the 1,856 bits above, and 130,000 non-zero coefficients at 0.16, which carry 20,800 bits, a
/// record of 2,600 bytes and a body of 2,560.
#[test]
fn a_decoy_is_padded_to_the_class_its_rate_meets() {
    let key = password("a decoy's public password");
    let decoy = Secret {
        content: &Content::text("x").unwrap(),
        password: &key,
    };
    let secret = Secret {
        content: &Content::text("behind").unwrap(),
        password: &password("a secret's public password"),
    };
    let small = levelled(160, 80, |_| vec![(0, 1, 11.0, 5)]);
    let settings = at_rate(Mode::Decoy, 145);
    let alone = hide(&[&small], &settings, decoy, None, &mut TestRandom(1)).unwrap();
    assert_eq!(alone.report().files[0].secret.body_bytes, 192);
    // Every level of magnitude 2 moves either way, so the decoy's changes carry a secret.
    let twos = |_| LOW.iter().map(|&(v, u, step)| (v, u, step, 2)).collect();
    let large = levelled(130, 100, twos);
    let settings = at_rate(Mode::Decoy, 160);
    let write =
        |first, behind| hide(&[&large], &settings, first, behind, &mut TestRandom(1)).unwrap();
    let (alone, beside) = (write(decoy, None), write(secret, Some(decoy)));
    assert_eq!(alone.report().files[0].secret.body_bytes, 2_560);
    let padded = beside.report().files[0].decoy.unwrap();
    assert_eq!(padded.body_bytes, 2_560);
    for written in [alone, beside] {
        let file = Cover::new(written.files()[0].clone()).unwrap();
        let reading = reveal(&[&file], &key);
        assert!(matches!(reading, Ok(stego_core::Reading::Complete(_))));
    }
}

/// Behind a decoy only a change that could go both ways holds a bit, and a one only grows to two
/// there. The share of the decoy's bits alone promised 69 bytes behind a photo of ones.
#[test]
fn a_photo_of_ones_has_no_room_behind_a_decoy() {
    let word = Content::text("x").unwrap();
    // 100 × 100 blocks of ten coefficients, `twos` of them, spread evenly, of magnitude 2.
    let photo = |twos: usize| {
        levelled(100, 100, |block| {
            let two = (block + 1) * twos / 10_000 > block * twos / 10_000;
            let level = |i: usize| if i == 0 && two { 2 } else { 1 };
            let low = LOW.iter().enumerate();
            low.map(|(i, &(v, u, step))| (v, u, step, level(i)))
                .collect()
        })
    };
    let settings = at_rate(Mode::Decoy, 250);
    // The smallest record takes 832 bits, and the solver keeps 64 more: 896 two-way sites hold a
    // text of 37 bytes, 1,024 one of 53, and 1,152 all that the share of this decoy's 24,896 bits
    // gives, 1,244 − 64 = 1,180 bits, a text of 69.
    for (twos, text) in [
        (0, 0),
        (895, 0),
        (896, 37),
        (1_023, 37),
        (1_024, 53),
        (1_152, 69),
        (10_000, 69),
    ] {
        let cover = photo(twos);
        let capacity = cover.capacity(&settings);
        assert_eq!(capacity.sites, 100_000);
        assert_eq!(capacity.hidden_bytes, Some(text), "{twos}");
        // The room of an actual decoy of the recommended size is the same estimate.
        let decoy = Content::text(&"d".repeat(capacity.recommended_bytes)).unwrap();
        let room = fit(&[&cover], &settings, &word, Some(&decoy)).unwrap();
        assert_eq!((room.secret.recommended, room.secret.maximum), (text, text));
    }
}

/// A photo without a single site to change has no room of any kind.
#[test]
fn a_photo_without_sites_has_no_room_in_any_mode() {
    let flat = levelled(20, 20, |_| Vec::new());
    for mode in Mode::ALL {
        let settings = Settings {
            site_rule: SiteRule::Grow1,
            ..at_rate(mode, 1000)
        };
        let capacity = flat.capacity(&settings);
        assert_eq!((capacity.max_bytes, capacity.recommended_bytes), (0, 0));
        assert_eq!(capacity.hidden_bytes.unwrap_or(0), 0);
    }
}
