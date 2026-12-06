//! The coded bits of a block's AC coefficients under a Huffman table, and how many a ±1 change of
//! one coefficient adds or takes away: what a writer needs to keep a scan's byte length.

use super::bits::category;
use super::huffman::Huffman;
use super::syntax::{COEFFICIENTS, ZIGZAG};

const ZRL: u8 = 0xF0;
const EOB: u8 = 0x00;
const ZRL_RUN: usize = 16;
/// A change the table cannot code, in a list of bit changes.
pub(crate) const UNCODABLE: i16 = i16::MAX;

/// The bits of `block`'s AC coefficients (natural order) under `ac`: every symbol's code and
/// amplitude bits. `None` when the table lacks a symbol the block needs.
pub(crate) fn ac_bits(block: &[i16], ac: &Huffman) -> Option<u32> {
    let mut bits = 0_u32;
    let mut run = 0_usize;
    for &index in &ZIGZAG[1..] {
        let value = i32::from(block[index]);
        if value == 0 {
            run += 1;
            continue;
        }
        while run >= ZRL_RUN {
            bits += u32::from(ac.code(ZRL)?.1);
            run -= ZRL_RUN;
        }
        let size = category(value);
        // `run` is below 16 here, so the pair fits one byte (T.81 F.1.2.2.1).
        bits += u32::from(ac.code(((run as u8) << 4) | size)?.1) + u32::from(size);
        run = 0;
    }
    if run > 0 {
        bits += u32::from(ac.code(EOB)?.1);
    }
    Some(bits)
}

/// How many bits `block`'s AC coefficients gain (or lose, below zero) when the coefficient at
/// natural index `index` moves by `step`, given their bits `before`; `None` when the moved value
/// does not fit 16 bits or the table cannot code the block after the move.
pub(crate) fn change_bits(
    block: &mut [i16; COEFFICIENTS],
    index: usize,
    step: i16,
    before: u32,
    ac: &Huffman,
) -> Option<i32> {
    let old = block[index];
    block[index] = old.checked_add(step)?;
    let after = ac_bits(block, ac);
    block[index] = old;
    i32::try_from(i64::from(after?) - i64::from(before)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jpeg::syntax::Plan;
    use chacha20::ChaCha20Rng;
    use chacha20::rand_core::{Rng, SeedableRng};

    /// The luminance AC table of a real baseline photo the encoder wrote (T.81 table K.5).
    fn luma_ac() -> Huffman {
        let pixels: Vec<u8> = (0..32 * 32).map(|i: u32| (i * 7 % 251) as u8).collect();
        let mut photo = Vec::new();
        jpeg_encoder::Encoder::new(&mut photo, 90)
            .encode(&pixels, 32, 32, jpeg_encoder::ColorType::Luma)
            .unwrap();
        let plan = Plan::read(&photo).unwrap();
        let scan = &plan.scans[0];
        scan.ac[scan.selectors[0].ac].clone().unwrap()
    }

    /// The same count by another path: the symbols from the positions of the non-zero values.
    fn bits_by_symbols(block: &[i16], ac: &Huffman) -> Option<u32> {
        let zigzag: Vec<i32> = ZIGZAG[1..].iter().map(|&i| i32::from(block[i])).collect();
        let places: Vec<usize> = (0..zigzag.len()).filter(|&k| zigzag[k] != 0).collect();
        let mut bits = 0;
        let mut previous = None;
        for &k in &places {
            let gap = previous.map_or(k, |p| k - p - 1);
            bits += (gap / 16) as u32 * u32::from(ac.code(ZRL)?.1);
            let size = category(zigzag[k]);
            bits += u32::from(ac.code((((gap % 16) as u8) << 4) | size)?.1) + u32::from(size);
            previous = Some(k);
        }
        if places.last().is_none_or(|&k| k != zigzag.len() - 1) {
            bits += u32::from(ac.code(EOB)?.1);
        }
        Some(bits)
    }

    /// A block like a photo's: values falling with frequency, many zeros, some long runs.
    fn block(random: &mut ChaCha20Rng) -> [i16; COEFFICIENTS] {
        let mut out = [0_i16; COEFFICIENTS];
        let reach = 1 + random.next_u32() as usize % 63;
        for (k, &index) in ZIGZAG.iter().enumerate().skip(1).take(reach) {
            if random.next_u32().is_multiple_of(3) {
                let scale = 1 + 64 / (k as u32 + 1);
                // Ones are the commonest value, as in photos.
                let magnitude = if random.next_u32().is_multiple_of(2) {
                    1
                } else {
                    1 + random.next_u32() % (scale * 4)
                };
                out[index] = if random.next_u32().is_multiple_of(2) {
                    magnitude as i16
                } else {
                    -(magnitude as i16)
                };
            }
        }
        out
    }

    #[test]
    fn the_bit_count_agrees_with_a_count_from_the_symbols() {
        let ac = luma_ac();
        let mut random = ChaCha20Rng::seed_from_u64(7);
        for _ in 0..20_000 {
            let block = block(&mut random);
            assert_eq!(ac_bits(&block, &ac), bits_by_symbols(&block, &ac));
        }
        assert_eq!(
            ac_bits(&[0; COEFFICIENTS], &ac),
            Some(u32::from(ac.code(EOB).unwrap().1))
        );
    }

    #[test]
    fn a_change_is_the_difference_of_the_two_counts() {
        let ac = luma_ac();
        let mut random = ChaCha20Rng::seed_from_u64(11);
        let mut kinds = [0_usize; 3];
        for _ in 0..5_000 {
            let mut block = block(&mut random);
            let before = ac_bits(&block, &ac).unwrap();
            let nonzero: Vec<usize> = ZIGZAG[1..]
                .iter()
                .copied()
                .filter(|&i| block[i] != 0)
                .collect();
            let index = if !nonzero.is_empty() && random.next_u32().is_multiple_of(2) {
                nonzero[random.next_u32() as usize % nonzero.len()]
            } else {
                ZIGZAG[1 + random.next_u32() as usize % 63]
            };
            for step in [1, -1] {
                let mut moved = block;
                moved[index] += step;
                let expected = bits_by_symbols(&moved, &ac).map(|b| b as i32 - before as i32);
                assert_eq!(change_bits(&mut block, index, step, before, &ac), expected);
                // Made, removed or kept a zero: the three kinds are all met.
                let kind = match (block[index], moved[index]) {
                    (0, _) => 0,
                    (_, 0) => 1,
                    _ => 2,
                };
                kinds[kind] += 1;
            }
        }
        assert!(kinds.iter().all(|&n| n > 500), "{kinds:?}");
    }
}
