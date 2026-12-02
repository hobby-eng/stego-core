//! The three coding layers: the ternary record, the binary decoy, and the record hidden in the
//! directions of the decoy's changes.

use crate::StegoError;
use crate::algorithm::model::{Costs, Permitted};
use crate::algorithm::stc::{
    HEIGHT, SEGMENT_BITS, STOP_CHECK, Ternary, binary_embed_by, column, column_prefix_by, lsb,
    prefix_extract, second_bit, ternary_embed_split_by,
};
use crate::algorithm::wetpaper;
use crate::progress::{Meter, Stopped};
use crate::random::{Random, next_u64};
use crate::sites::Sites;

/// Free sites the hidden record leaves to coins beyond its bits, so that its system of
/// equations has a solution except with probability below 2^-64.
pub(crate) const HIDDEN_MARGIN: usize = 64;
/// Largest hidden record, in bits: the wet-paper solve grows with the cube of its size (about
/// 3.4 s at 8,192 bits on a laptop core, minutes at 32,768).
pub(crate) const HIDDEN_CAP: usize = 8_192;

/// Which syndrome code a record uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Coder {
    /// The coder picks each change and its direction (standard, nested and separate records).
    Ternary,
    /// The coder picks only which sites change; a direction is free (the decoy mode).
    Binary,
}

/// One layer's sites in its keyed order, with their values.
pub(crate) struct Lane {
    pub positions: Vec<u32>,
    pub values: Vec<i32>,
}

impl Lane {
    /// The sites of `order` with their values: two gathers over the whole photo in keyed order,
    /// which ask `meter` every so many sites whether to stop.
    pub(crate) fn new(
        sites: &Sites,
        luma: &[i16],
        order: &[u32],
        meter: &Meter<'_>,
    ) -> Result<Self, Stopped> {
        let mut positions = Vec::with_capacity(order.len());
        for part in order.chunks(STOP_CHECK) {
            meter.check()?;
            positions.extend(part.iter().map(|&i| sites.positions[i as usize]));
        }
        let mut values = Vec::with_capacity(positions.len());
        for part in positions.chunks(STOP_CHECK) {
            meter.check()?;
            values.extend(part.iter().map(|&p| i32::from(luma[p as usize])));
        }
        Ok(Self { positions, values })
    }

    /// Writes `stego` (in lane order) into `luma`; returns the number of changed coefficients.
    pub(crate) fn apply(&self, stego: &[i32], luma: &mut [i16]) -> Result<usize, StegoError> {
        let mut changes = 0;
        for ((&position, &before), &after) in self.positions.iter().zip(&self.values).zip(stego) {
            if before != after {
                luma[position as usize] = i16::try_from(after).map_err(|_| StegoError::Coding)?;
                changes += 1;
            }
        }
        Ok(changes)
    }
}

/// Directional costs in lane order: the model's cost where the rule allows the move, infinite
/// where it does not. A gather in keyed order over the whole photo, which asks `meter` every so
/// many sites whether to stop.
pub(crate) fn directional(
    base: &[f64],
    directions: &[(bool, bool)],
    order: &[u32],
    meter: &Meter<'_>,
) -> Result<Costs, StegoError> {
    let (mut price, mut open) = (
        Vec::with_capacity(order.len()),
        Vec::with_capacity(order.len()),
    );
    for part in order.chunks(STOP_CHECK) {
        meter.check()?;
        for &i in part {
            price.push(base[i as usize]);
            open.push(match directions[i as usize] {
                (false, false) => Permitted::None,
                (true, false) => Permitted::Plus,
                (false, true) => Permitted::Minus,
                (true, true) => Permitted::Both,
            });
        }
    }
    Costs::shared(price, open).ok_or(StegoError::Coding)
}

/// The ternary layer: half the bits in the second-bit layer, the rest in the parities, so that
/// the reader knows the split from the record size alone.
pub(crate) fn write_ternary(
    lane: &Lane,
    costs: &Costs,
    message: &[u8],
    seed: u64,
    (workers, meter): (usize, &Meter<'_>),
) -> Result<Ternary, StegoError> {
    ternary_embed_split_by(
        &lane.values,
        costs,
        message,
        (seed, SEGMENT_BITS, message.len() / 2),
        (workers, meter),
    )
    .map_err(StegoError::from)
}

/// The two bits of a value that the readers use: its parity, and its second bit above it.
pub(crate) fn low_bits(value: i32) -> u8 {
    lsb(value) | (second_bit(value) << 1)
}

/// Reads the ternary layer for any record size after one pass over the sites: the column
/// prefixes of the second-bit layer and of the parities.
pub(crate) struct TernaryReader {
    seconds: Vec<u16>,
    parities: Vec<u16>,
}

impl TernaryReader {
    /// `bits` holds each site's [`low_bits`] in lane order; fails when the host asks `meter` to
    /// stop.
    pub(crate) fn new(bits: &[u8], seed: u64, meter: &Meter<'_>) -> Result<Self, Stopped> {
        let n = bits.len();
        Ok(Self {
            seconds: column_prefix_by(
                n,
                &|i| bits[i] >> 1,
                &|i| column(seed ^ 2, HEIGHT, i),
                (HEIGHT, meter),
            )?,
            parities: column_prefix_by(
                n,
                &|i| bits[i] & 1,
                &|i| column(seed ^ 1, HEIGHT, i),
                (HEIGHT, meter),
            )?,
        })
    }

    /// The `bits` bits of a record: half in the second-bit layer, the rest in the parities.
    pub(crate) fn read(&self, bits: usize) -> Vec<u8> {
        let mut message = prefix_extract(&self.seconds, bits / 2, HEIGHT, SEGMENT_BITS);
        message.extend(prefix_extract(
            &self.parities,
            bits - bits / 2,
            HEIGHT,
            SEGMENT_BITS,
        ));
        message
    }
}

/// The binary decoy before the directions of its two-way changes are chosen.
pub(crate) struct BinaryWrite {
    pub stego: Vec<i32>,
    /// Lane indexes of changed sites that may move either way.
    pub free: Vec<usize>,
}

/// The parity cost of flipping a site: the mean of its open directions.
pub(crate) fn flip_cost(plus: f64, minus: f64) -> f64 {
    match (plus.is_finite(), minus.is_finite()) {
        (true, true) => 0.5 * (plus + minus),
        (true, false) => plus,
        (false, true) => minus,
        (false, false) => f64::INFINITY,
    }
}

pub(crate) fn write_binary(
    lane: &Lane,
    costs: &Costs,
    message: &[u8],
    seed: u64,
    (workers, meter): (usize, &Meter<'_>),
) -> Result<BinaryWrite, StegoError> {
    let parities: Vec<u8> = lane.values.iter().map(|&v| lsb(v)).collect();
    let n = parities.len();
    if costs.len() != n {
        return Err(StegoError::Coding);
    }
    // A flip's cost is never NaN: `flip_cost` takes only finite prices or gives infinity.
    let chosen = binary_embed_by(
        &parities,
        &|j| {
            let (plus, minus) = costs.get(j);
            flip_cost(plus, minus)
        },
        message,
        &|j| column(seed, HEIGHT, j),
        (HEIGHT, SEGMENT_BITS, workers),
        meter,
    )?;
    let mut stego = lane.values.clone();
    let mut free = Vec::new();
    for j in 0..n {
        if chosen[j] == parities[j] {
            continue;
        }
        let (plus, minus) = costs.get(j);
        match (plus.is_finite(), minus.is_finite()) {
            (true, true) => free.push(j),
            (true, false) => stego[j] += 1,
            (false, true) => stego[j] -= 1,
            (false, false) => return Err(StegoError::Coding),
        }
    }
    Ok(BinaryWrite { stego, free })
}

/// Reads the binary layer for any record size after one pass over the sites.
pub(crate) struct BinaryReader {
    parities: Vec<u16>,
}

impl BinaryReader {
    /// `bits` holds each site's [`low_bits`] in lane order; fails when the host asks `meter` to
    /// stop.
    pub(crate) fn new(bits: &[u8], seed: u64, meter: &Meter<'_>) -> Result<Self, Stopped> {
        Ok(Self {
            parities: column_prefix_by(
                bits.len(),
                &|i| bits[i] & 1,
                &|i| column(seed, HEIGHT, i),
                (HEIGHT, meter),
            )?,
        })
    }

    pub(crate) fn read(&self, bits: usize) -> Vec<u8> {
        prefix_extract(&self.parities, bits, HEIGHT, SEGMENT_BITS)
    }
}

/// Gives every free change a coin-chosen direction: the decoy mode without a secret behind it.
pub(crate) fn write_coins(
    write: &mut BinaryWrite,
    random: &mut dyn Random,
) -> Result<(), StegoError> {
    for &j in &write.free {
        let up = next_u64(random)? & 1 == 1;
        write.stego[j] += if up { 1 } else { -1 };
    }
    Ok(())
}

/// Chooses the direction of every free change: the hidden record's bits through the wet-paper
/// code, and coins from the host's random source for the rest. Coins and the solver's free
/// variables come from the random source, never from a password, so that the decoy password
/// cannot recompute them.
pub(crate) fn write_hidden(
    lane: &Lane,
    write: &mut BinaryWrite,
    (message, key): (&[u8], u64),
    random: &mut dyn Random,
    meter: &Meter<'_>,
) -> Result<(), StegoError> {
    let bits = message.len();
    if bits > HIDDEN_CAP || bits + HIDDEN_MARGIN > write.free.len() {
        return Err(StegoError::HiddenLong);
    }
    let (solved, coined) = write.free.split_at(bits + HIDDEN_MARGIN);
    for &j in coined {
        let up = next_u64(random)? & 1 == 1;
        write.stego[j] += if up { 1 } else { -1 };
    }
    let mut is_solved = vec![false; write.stego.len()];
    for &j in solved {
        is_solved[j] = true;
    }
    let rest = wetpaper::syndrome_by(
        (0..write.stego.len()).filter(|&j| !is_solved[j]).map(|j| {
            (
                lane.positions[j] as u64,
                wetpaper::magnitude_bit(write.stego[j]),
            )
        }),
        key,
        bits,
        meter,
    )?;
    let target: Vec<u64> = wetpaper::pack(message)
        .iter()
        .zip(&rest)
        .map(|(a, b)| a ^ b)
        .collect();
    let positions: Vec<u64> = solved.iter().map(|&j| lane.positions[j] as u64).collect();
    let mut coins = Vec::with_capacity(solved.len());
    for _ in 0..solved.len() {
        coins.push(next_u64(random)?);
    }
    let mut supply = coins.into_iter();
    let x = wetpaper::solve(&positions, key, bits, &target, &mut || {
        supply.next().unwrap_or(0)
    })
    .ok_or(StegoError::HiddenLong)?;
    for (&j, bit) in solved.iter().zip(x) {
        let up = wetpaper::magnitude_bit(lane.values[j] + 1) == bit;
        write.stego[j] += if up { 1 } else { -1 };
    }
    Ok(())
}

/// The hidden layer's syndrome of `bits` bits over every site, in any order; a shorter record's
/// syndrome is a prefix of a longer one's.
pub(crate) fn hidden_syndrome(
    sites: &Sites,
    luma: &[i16],
    (key, bits): (u64, usize),
    meter: &Meter<'_>,
) -> Result<Vec<u64>, Stopped> {
    wetpaper::syndrome_by(
        sites.positions.iter().map(|&p| {
            (
                u64::from(p),
                wetpaper::magnitude_bit(i32::from(luma[p as usize])),
            )
        }),
        key,
        bits,
        meter,
    )
}

/// The first `bits` bits of a syndrome, one per byte.
pub(crate) fn syndrome_bits(words: &[u64], bits: usize) -> Vec<u8> {
    (0..bits)
        .map(|i| ((words[i / 64] >> (i % 64)) & 1) as u8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_readers_two_bits_are_the_values_parity_and_second_bit() {
        // Negative values too, over every magnitude a baseline coefficient can take.
        for value in -2048..=2048 {
            let bits = low_bits(value);
            assert_eq!(bits & 1, lsb(value), "{value}");
            assert_eq!(bits >> 1, second_bit(value), "{value}");
        }
    }
}
