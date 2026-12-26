//! The coded bits of a block's AC coefficients under a Huffman table, and how many a ±1 change of
//! one coefficient adds or takes away: what a writer needs to keep a scan's byte length.

use super::bits::category;
use super::huffman::Huffman;
use super::syntax::{COEFFICIENTS, ZIGZAG};
use super::{AC_CATEGORY_MAX, EOB, ZRL, ZRL_RUN, symbol};

/// A change the table cannot code, in a list of bit changes.
pub(crate) const UNCODABLE: i16 = i16::MAX;

/// Hands `emit` the symbols of `block`'s AC coefficients (natural order) in the order they are
/// coded, each with the value whose amplitude bits follow it, 0 for a symbol without any. Before
/// the end symbol come the `zrls` ZRL symbols that the photo's encoder wrote there (J14), as many
/// as leave a zero for the end symbol. `None` when `emit` gives it or a value is too large for a
/// symbol.
pub(super) fn ac_symbols(
    block: &[i16],
    zrls: u8,
    mut emit: impl FnMut(u8, i32) -> Option<()>,
) -> Option<()> {
    let mut run = 0_usize;
    for &index in &ZIGZAG[1..] {
        let value = i32::from(block[index]);
        if value == 0 {
            run += 1;
            continue;
        }
        while run >= ZRL_RUN {
            emit(ZRL, 0)?;
            run -= ZRL_RUN;
        }
        let size = category(value);
        if size > AC_CATEGORY_MAX {
            return None;
        }
        emit(symbol(run, size), value)?;
        run = 0;
    }
    if run > 0 {
        for _ in 0..usize::from(zrls).min((run - 1) / ZRL_RUN) {
            emit(ZRL, 0)?;
        }
        emit(EOB, 0)?;
    }
    Some(())
}

/// The bits of `block`'s AC coefficients under `ac`, with up to `zrls` ZRL symbols before its end
/// ([`ac_symbols`]): every symbol's code and amplitude bits. `None` when the table lacks a symbol
/// the block needs.
pub(crate) fn ac_bits(block: &[i16], zrls: u8, ac: &Huffman) -> Option<u32> {
    let mut bits = 0_u32;
    ac_symbols(block, zrls, |symbol, _| {
        // The low half of a symbol is the number of amplitude bits after it.
        bits += u32::from(ac.code(symbol)?.1) + u32::from(symbol & 15);
        Some(())
    })?;
    Some(bits)
}

/// How many bits `block`'s AC coefficients gain (or lose, below zero) when the coefficient at
/// natural index `index` moves by `step`, given their bits `before` as [`ac_bits`] counts them
/// with the same `zrls`; `None` when the moved value does not fit 16 bits or the table cannot code
/// the block after the move.
pub(crate) fn change_bits(
    block: &mut [i16; COEFFICIENTS],
    (index, step): (usize, i16),
    before: u32,
    zrls: u8,
    ac: &Huffman,
) -> Option<i32> {
    let old = block[index];
    block[index] = old.checked_add(step)?;
    let after = ac_bits(block, zrls, ac);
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

    /// The same count by another path: the symbols from the positions of the non-zero values. The
    /// block has no ZRL symbols before its end.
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
            assert_eq!(ac_bits(&block, 0, &ac), bits_by_symbols(&block, &ac));
        }
        assert_eq!(
            ac_bits(&[0; COEFFICIENTS], 0, &ac),
            Some(u32::from(ac.code(EOB).unwrap().1))
        );
    }

    /// Some encoders write ZRL symbols before a block's end; the photo's block keeps them, as far
    /// as a zero is left for the end symbol, so they belong to the count as they do to the code.
    #[test]
    fn zrl_symbols_before_the_end_are_counted_as_they_are_coded() {
        let ac = luma_ac();
        let zrl = u32::from(ac.code(ZRL).unwrap().1);
        // The zeros after the last value, and the most ZRL symbols they can hold.
        for (zeros, room) in [
            (0, 0),
            (1, 0),
            (15, 0),
            (16, 0),
            (17, 1),
            (32, 1),
            (33, 2),
            (48, 2),
            (49, 3),
            (62, 3),
        ] {
            let mut block = [0_i16; COEFFICIENTS];
            block[ZIGZAG[COEFFICIENTS - 1 - zeros]] = -3;
            let none = bits_by_symbols(&block, &ac).unwrap();
            for zrls in 0..=3_u8 {
                let bits = ac_bits(&block, zrls, &ac).unwrap();
                let expected = none + u32::from(zrls).min(room) * zrl;
                assert_eq!(bits, expected, "{zeros} zeros, {zrls} symbols");
                // The coder itself, after a DC difference of 0.
                let mut writer = super::super::bits::Writer::counter();
                let mut prediction = 0;
                super::super::encode_block(&mut writer, (&ac, &ac), &mut prediction, &block, zrls)
                    .unwrap();
                let dc = u64::from(ac.code(0).unwrap().1);
                assert_eq!(writer.bits(), dc + u64::from(bits));
            }
        }
        // A change that takes the last value to zero, or puts a new one, moves the end: position 47
        // leaves 16 zeros, which hold no ZRL symbol, and position 46 leaves room for one.
        let mut block = [0_i16; COEFFICIENTS];
        (block[ZIGZAG[46]], block[ZIGZAG[47]]) = (1, 1);
        let before = ac_bits(&block, 1, &ac).unwrap();
        let change = change_bits(&mut block, (ZIGZAG[47], -1), before, 1, &ac).unwrap();
        // The symbol of the value and its amplitude bit go; a ZRL symbol comes.
        let one = i32::from(ac.code(0x01).unwrap().1) + 1;
        assert_eq!(change, zrl as i32 - one);
        assert_eq!(
            change_bits(&mut block, (ZIGZAG[47], -1), before, 0, &ac).unwrap(),
            -one
        );
    }

    #[test]
    fn a_change_is_the_difference_of_the_two_counts() {
        let ac = luma_ac();
        let mut random = ChaCha20Rng::seed_from_u64(11);
        let mut kinds = [0_usize; 3];
        for _ in 0..5_000 {
            let mut block = block(&mut random);
            let before = ac_bits(&block, 0, &ac).unwrap();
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
                assert_eq!(
                    change_bits(&mut block, (index, step), before, 0, &ac),
                    expected
                );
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
