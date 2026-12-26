//! Writing without shift: the coder is steered toward changes that keep the luminance scan's coded
//! length, so that nothing after the image has to move (camera memory, unknown data, fields that
//! hold the file's length). The rest is closed exactly afterwards.

use crate::StegoError;
use crate::algorithm::model::Costs;
use crate::algorithm::stc::{STOP_CHECK, change_probabilities, solve_lambda_by};
use crate::jpeg::UNCODABLE;
use crate::progress::Meter;

/// Bound on the exponent |κ·Δb + Δb²|, so that every price stays finite.
const EXPONENT_CAP: f64 = 30.0;
/// The multiplier κ is sought between -RANGE and RANGE per bit.
const RANGE: f64 = 4.0;
/// Halvings of that range: about 1e-5 per bit.
const STEPS: usize = 20;

/// The price of a change's square bit count: changes that keep their block's coded length are
/// preferred, so the length the record ends with scatters little (measured: ±11 bytes on a
/// 12-megapixel photo against ±130 without it).
const SPREAD: f64 = 1.0;

/// How many times dearer a change that adds `bits` coded bits becomes under `kappa`.
fn factor(kappa: f64, bits: i16) -> f64 {
    if bits == UNCODABLE {
        1.0
    } else {
        let bits = f64::from(bits);
        (kappa * bits + SPREAD * bits * bits)
            .clamp(-EXPONENT_CAP, EXPONENT_CAP)
            .exp()
    }
}

/// The expected change in coded bits when the coder works with multipliers `kappa` and `lambda`.
fn expected(
    costs: &Costs,
    bits: &[[i16; 2]],
    (kappa, lambda): (f64, f64),
    meter: &Meter<'_>,
) -> Result<f64, StegoError> {
    let mut sum = 0.0;
    for (i, &[up, down]) in bits.iter().enumerate() {
        if i % STOP_CHECK == 0 {
            meter.check()?;
        }
        let (plus, minus) = costs.get(i);
        let [p_up, p_down] = change_probabilities(
            lambda,
            plus * factor(kappa, up),
            minus * factor(kappa, down),
        );
        if up != UNCODABLE {
            sum += p_up * f64::from(up);
        }
        if down != UNCODABLE {
            sum += p_down * f64::from(down);
        }
    }
    Ok(sum)
}

/// The coder's multiplier for `message_bits` when the prices carry `kappa`.
fn lambda(
    costs: &Costs,
    bits: &[[i16; 2]],
    (kappa, message_bits): (f64, usize),
    (workers, meter): (usize, &Meter<'_>),
) -> Result<f64, StegoError> {
    let cost = |i: usize| {
        let (plus, minus) = costs.get(i);
        let [up, down] = bits[i];
        (plus * factor(kappa, up), minus * factor(kappa, down))
    };
    Ok(solve_lambda_by(
        costs.len(),
        &cost,
        message_bits as f64,
        (workers, meter),
    )?)
}

/// The κ at which the expected change in coded bits crosses zero for a fixed λ. It falls as κ
/// grows: lengthening gets dearer and shortening cheaper. Where it crosses nowhere between
/// -[`RANGE`] and [`RANGE`], the answer is the end nearer to zero, and what is left is closed
/// after coding.
fn root(
    costs: &Costs,
    bits: &[[i16; 2]],
    lambda: f64,
    meter: &Meter<'_>,
) -> Result<f64, StegoError> {
    let (mut low, mut high) = (-RANGE, RANGE);
    if expected(costs, bits, (low, lambda), meter)? <= 0.0 {
        return Ok(low);
    }
    if expected(costs, bits, (high, lambda), meter)? >= 0.0 {
        return Ok(high);
    }
    for _ in 0..STEPS {
        let middle = f64::midpoint(low, high);
        if expected(costs, bits, (middle, lambda), meter)? > 0.0 {
            low = middle;
        } else {
            high = middle;
        }
    }
    Ok(f64::midpoint(low, high))
}

/// Steers `costs` (lane order; `bits` the coded bits each change adds) so that a record of
/// `message_bits` is expected to keep the coded length: each price times e^(κ·Δb + Δb²)
/// ([`factor`]), κ found with the coder's own λ, which is then found again under κ, and κ once
/// more. Returns κ.
pub(crate) fn steer(
    costs: &mut Costs,
    bits: &[[i16; 2]],
    message_bits: usize,
    (workers, meter): (usize, &Meter<'_>),
) -> Result<f64, StegoError> {
    if bits.len() != costs.len() {
        return Err(StegoError::Coding);
    }
    let first = lambda(costs, bits, (0.0, message_bits), (workers, meter))?;
    let kappa = root(costs, bits, first, meter)?;
    let second = lambda(costs, bits, (kappa, message_bits), (workers, meter))?;
    let kappa = root(costs, bits, second, meter)?;
    let (plus, minus) = costs.prices_mut();
    for ((plus, minus), &[up, down]) in plus.iter_mut().zip(minus.iter_mut()).zip(bits) {
        *plus *= factor(kappa, up);
        *minus *= factor(kappa, down);
    }
    Ok(kappa)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    /// Prices of `count` sites where lengthening is cheaper than shortening, and the coded bits
    /// each change adds: a record left alone lengthens the code.
    fn biased(count: usize) -> (Costs, Vec<[i16; 2]>) {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let (mut plus, mut minus, mut bits) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..count {
            let price = 1.0 + (next() % 1_000) as f64 / 100.0;
            plus.push(price);
            minus.push(price * 1.5);
            bits.push([(next() % 4) as i16, -((next() % 3) as i16)]);
        }
        (Costs::new(plus, minus).unwrap(), bits)
    }

    /// The change in coded bits the coder is expected to make under `costs` as they are.
    fn drift(costs: &Costs, bits: &[[i16; 2]], message: usize) -> f64 {
        let meter = Meter::idle();
        let cost = |i: usize| costs.get(i);
        let lambda = solve_lambda_by(costs.len(), &cost, message as f64, (1, &meter)).unwrap();
        bits.iter()
            .enumerate()
            .map(|(i, &[up, down])| {
                let (plus, minus) = costs.get(i);
                let [p_up, p_down] = change_probabilities(lambda, plus, minus);
                p_up * f64::from(up) + p_down * f64::from(down)
            })
            .sum()
    }

    #[test]
    fn steering_makes_lengthening_dearer_and_brings_the_expected_change_near_zero() {
        let (mut costs, bits) = biased(20_000);
        let message = 2_000;
        let before = drift(&costs, &bits, message);
        assert!(
            before > 100.0,
            "the record left alone lengthens the code: {before}"
        );
        let kappa = steer(&mut costs, &bits, message, (1, &Meter::idle())).unwrap();
        assert!(kappa > 0.0, "lengthening is made dearer: {kappa}");
        let after = drift(&costs, &bits, message);
        assert!(after.abs() < before / 20.0, "{before} bits became {after}");
    }

    #[test]
    fn a_change_the_tables_cannot_code_keeps_its_price() {
        assert!((factor(3.0, UNCODABLE) - 1.0).abs() < f64::EPSILON);
        assert!(factor(1.0, 2) > factor(1.0, 1) && factor(1.0, 1) > factor(1.0, 0));
        assert!(factor(EXPONENT_CAP, i16::MAX - 1).is_finite());
    }
}
