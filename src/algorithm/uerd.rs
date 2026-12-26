//! UERD costs (Guo, Ni, Su, Chen, Shi, TIFS 2015) for ±1 changes: the quantization step over the
//! block's energy plus a quarter of its eight neighbours', the edge blocks repeated. The cost is
//! infinite where that sum is zero: the block and all eight neighbours without energy. A flat block
//! beside one with energy has a finite cost.
//! Matches conseal on four public photos.

use crate::algorithm::juniward::check_positions;
use crate::algorithm::model::{BLOCK, CostError, CostModel, Costs, DctPlane, Permitted};
use crate::algorithm::stc::STOP_CHECK;
use crate::progress::{Meter, Stopped};

/// The UERD cost model. Stateless; costs do not depend on the payload.
#[derive(Clone, Copy, Debug, Default)]
pub struct Uerd;

impl CostModel for Uerd {
    fn costs(
        &self,
        plane: &DctPlane,
        positions: &[u32],
        permitted: &[Permitted],
        _payload_bits: f64,
    ) -> Result<Costs, CostError> {
        check_positions(plane, positions, permitted)?;
        Costs::shared(distortions(plane, positions), permitted.to_vec())
            .ok_or(CostError::Permission)
    }
}

/// UERD cost of a unit change at each position (positions already validated).
pub fn distortions(plane: &DctPlane, positions: &[u32]) -> Vec<f64> {
    // An idle meter never stops.
    distortions_by(plane, positions, &Meter::idle()).unwrap_or_default()
}

/// [`distortions`], counting the positions priced on `meter`; fails when the host asks it to stop.
pub(crate) fn distortions_by(
    plane: &DctPlane,
    positions: &[u32],
    meter: &Meter<'_>,
) -> Result<Vec<f64>, Stopped> {
    let size = (plane.blocks_wide, plane.blocks_high);
    let q: [f64; BLOCK] = plane.quant.map(f64::from);
    let energy: Vec<f64> = plane
        .coefficients
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .map(|block| energy(block, &q))
        .collect();
    let dc_step = (q[1] + q[8]) / 2.0;
    let cost = |p: u32| {
        let p = p as usize;
        let (block, mode) = (p / BLOCK, p % BLOCK);
        let step = if mode == 0 { dc_step } else { q[mode] };
        let d = complexity(&energy, size, block);
        if d > 0.0 { step / d } else { f64::INFINITY }
    };
    let mut out = Vec::with_capacity(positions.len());
    for part in positions.chunks(STOP_CHECK) {
        out.extend(part.iter().map(|&p| cost(p)));
        meter.add(part.len() as u64)?;
    }
    Ok(out)
}

/// A block's energy: its AC coefficients' magnitudes times their quantization steps `q`.
pub(crate) fn energy(block: &[i16; BLOCK], q: &[f64; BLOCK]) -> f64 {
    block
        .iter()
        .zip(q)
        .skip(1)
        .map(|(&c, &step)| f64::from(c).abs() * step)
        .sum()
}

/// Block `b`'s complexity in a plane of `wide` × `high` blocks whose energies are `energy`: its
/// own energy plus a quarter of its eight neighbours', the edge blocks repeated.
pub(crate) fn complexity(energy: &[f64], (wide, high): (usize, usize), b: usize) -> f64 {
    let (by, bx) = (b / wide, b % wide);
    let mut neighbours = 0.0;
    for dy in -1_isize..=1 {
        for dx in -1_isize..=1 {
            if dy == 0 && dx == 0 {
                continue;
            }
            let y = (by as isize + dy).clamp(0, high as isize - 1) as usize;
            let x = (bx as isize + dx).clamp(0, wide as isize - 1) as usize;
            neighbours += energy[y * wide + x];
        }
    }
    energy[b] + 0.25 * neighbours
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(wide: usize, high: usize, fill: impl Fn(usize) -> i16) -> DctPlane<'static> {
        DctPlane {
            blocks_wide: wide,
            blocks_high: high,
            coefficients: (0..wide * high * BLOCK).map(fill).collect(),
            quant: std::array::from_fn(|m| (1 + m % 7) as u16),
        }
    }

    #[test]
    fn interior_block_uses_its_energy_and_a_quarter_of_eight_neighbours() {
        // Every AC coefficient is 1, so every block's energy is the sum of the AC steps.
        let p = plane(3, 3, |i| i16::from(i % BLOCK != 0));
        let energy: f64 = (1..BLOCK).map(|m| f64::from(p.quant[m])).sum();
        let centre = 4 * BLOCK + 9; // block (1, 1), mode (1, 1)
        let cost = distortions(&p, &[centre as u32])[0];
        let expected = f64::from(p.quant[9]) / (energy + 0.25 * 8.0 * energy);
        assert!(
            (cost - expected).abs() <= 1e-15 * expected,
            "{cost} vs {expected}"
        );
    }

    #[test]
    fn a_flat_block_costs_infinity_only_where_no_neighbour_has_energy() {
        // One coefficient of 2 in the corner block of 4 × 1 blocks: the next block has it as a
        // neighbour once (rows repeat, so three times with the repeated ones), the last two do not.
        let p = plane(4, 1, |i| if i == 1 { 2 } else { 0 });
        let of_block = |b: usize| distortions(&p, &[(b * BLOCK + 9) as u32])[0];
        let energy = 2.0 * f64::from(p.quant[1]);
        let beside = f64::from(p.quant[9]) / (0.25 * 3.0 * energy);
        assert!((of_block(1) - beside).abs() <= 1e-15 * beside);
        assert!(of_block(2).is_infinite() && of_block(3).is_infinite());
    }

    #[test]
    fn a_flat_neighbourhood_is_wet_and_the_dc_step_is_the_mean_of_two() {
        let flat = plane(2, 2, |_| 0);
        assert!(distortions(&flat, &[5])[0].is_infinite());
        let p = plane(1, 1, |i| i16::from(i == 1));
        let energy = f64::from(p.quant[1]);
        let dc = distortions(&p, &[0])[0];
        let expected =
            (f64::from(p.quant[1]) + f64::from(p.quant[8])) / 2.0 / (energy + 0.25 * 8.0 * energy);
        assert!((dc - expected).abs() <= 1e-15 * expected);
    }
}
