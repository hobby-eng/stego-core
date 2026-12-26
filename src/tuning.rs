//! Cost tuning that the detectability measurements compare. Multipliers make the moves that
//! create or remove a zero, or cross between one and two, dearer or cheaper; the block price makes
//! a magnitude class that a block holds little of dear to leave; rounds hold the count of every
//! magnitude class at every frequency; σ replaces J-UNIWARD's published constant. Tuning changes
//! which coefficients the coder picks, never what a reader needs: a record reads the same with any.

use crate::StegoError;
use crate::algorithm::model::{BLOCK, Costs};
use crate::algorithm::stc::{change_probabilities, solve_lambda_near};
use crate::coding::{Coder, flip_cost};
use crate::progress::Meter;
use std::fmt;

/// Factors are kept in thousandths, so that settings compare exactly and are never NaN.
const UNIT: u32 = 1000;
/// The largest factor: a thousand times dearer is as good as forbidden.
const FACTOR_MAX: u32 = 1000 * UNIT;
/// Balancing: the floor of an expected flow in a ratio of flows, the power of that ratio taken per
/// round, the largest factor of one round, and the net move, in square roots of the count, that is
/// left alone as count noise.
const MIN_FLOW: f64 = 0.5;
const STEP_POWER: f64 = 0.25;
const MAX_STEP: f64 = 1.25;
const DEADBAND: f64 = 0.5;
/// Magnitude classes the balancing holds: |q| = 0 to 5 one by one, and 6 and more together.
pub(crate) const CLASSES: usize = 7;
/// Balancing estimates flows on about this many evenly spaced sites.
const BALANCE_SAMPLE: usize = 250_000;
/// J-UNIWARD's published σ is 2^-6.
const PUBLISHED_SIGMA: i8 = -6;
/// Relative precision of each round's multiplier.
const LAMBDA_TOLERANCE: f64 = 1e-4;

/// Cost tuning of one hiding job; [`Tuning::default`] changes nothing. Parsed from and shown as
/// the measurements' text form, such as `mul0=4,loop=8` (see [`Tuning::parse`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tuning {
    mul0: u32,
    mul12: u32,
    mul21: u32,
    comp: u32,
    rounds: u8,
    sigma: Option<i8>,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            mul0: UNIT,
            mul12: UNIT,
            mul21: UNIT,
            comp: 0,
            rounds: 0,
            sigma: None,
        }
    }
}

/// One key of the tuning's text form, for a host that builds a control for it: what it does, and
/// as text the lowest and highest value it takes and the one that changes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TuningKey {
    /// The key, such as `loop`.
    pub key: &'static str,
    /// What it does, in one sentence.
    pub description: &'static str,
    /// The lowest value it takes.
    pub lowest: &'static str,
    /// The highest value it takes.
    pub highest: &'static str,
    /// The value that changes nothing.
    pub neutral: &'static str,
}

impl Tuning {
    /// The most balancing rounds.
    pub const MAX_ROUNDS: u8 = 32;
    /// The lowest and highest exponent `E` of σ = 2^E.
    pub const SIGMA_EXPONENTS: (i8, i8) = (-12, -2);
    /// Every key [`Tuning::parse`] reads, in the order of its text form.
    pub const KEYS: [TuningKey; 6] = [
        TuningKey {
            key: "mul0",
            description: "How many times dearer a move that makes or removes a zero is.",
            lowest: "0.001",
            highest: "1000",
            neutral: "1",
        },
        TuningKey {
            key: "mul12",
            description: "How many times dearer a move from one to two is.",
            lowest: "0.001",
            highest: "1000",
            neutral: "1",
        },
        TuningKey {
            key: "mul21",
            description: "How many times dearer a move from two to one is.",
            lowest: "0.001",
            highest: "1000",
            neutral: "1",
        },
        TuningKey {
            key: "comp",
            description: "K: a move out of magnitude class 0, 1 or 2 in a block that holds n of that class costs 1 + K / max(1, n) times more.",
            lowest: "0",
            highest: "1000",
            neutral: "0",
        },
        TuningKey {
            key: "loop",
            description: "Balancing rounds that keep the count of every magnitude class at every frequency.",
            lowest: "0",
            highest: "32",
            neutral: "0",
        },
        TuningKey {
            key: "sigma",
            description: "E of J-UNIWARD's constant σ = 2^E; J-UNIWARD only, but for the published -6.",
            lowest: "-12",
            highest: "-2",
            neutral: "-6",
        },
    ];

    /// Reads comma-separated `KEY=VALUE` pairs; an empty text is the default, and an empty field
    /// says nothing. Keys:
    /// - `mul0`, `mul12`, `mul21`: how many times dearer a move that creates or removes a zero,
    ///   that takes a one to two, or a two to one, is; a decimal above 0 and up to 1000, with at
    ///   most three digits after the point;
    /// - `comp=K`: a move out of magnitude class c (0, 1 or 2) in a block that holds n of that
    ///   class costs `1 + K / max(1, n)` times more; K from 0 to 1000;
    /// - `loop=R`: R balancing rounds, from 0 to [`Tuning::MAX_ROUNDS`];
    /// - `sigma=E`: J-UNIWARD's constant 2^E, E from -12 to -2; J-UNIWARD only, except -6, the
    ///   published constant, which changes nothing and so any model takes.
    ///
    /// Fails with [`StegoError::Tuning`] for an unknown key, a repeated key or a value out of
    /// range.
    pub fn parse(spec: &str) -> Result<Self, StegoError> {
        let mut tuning = Self::default();
        let mut seen: Vec<&str> = Vec::new();
        for pair in spec.split(',').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').ok_or(StegoError::Tuning)?;
            if seen.contains(&key) {
                return Err(StegoError::Tuning);
            }
            seen.push(key);
            match key {
                "mul0" => tuning.mul0 = factor(value, false)?,
                "mul12" => tuning.mul12 = factor(value, false)?,
                "mul21" => tuning.mul21 = factor(value, false)?,
                "comp" => tuning.comp = factor(value, true)?,
                "loop" => {
                    tuning.rounds = value.parse().map_err(|_| StegoError::Tuning)?;
                    if tuning.rounds > Self::MAX_ROUNDS {
                        return Err(StegoError::Tuning);
                    }
                }
                "sigma" => {
                    let exponent: i8 = value.parse().map_err(|_| StegoError::Tuning)?;
                    let (low, high) = Self::SIGMA_EXPONENTS;
                    if !(low..=high).contains(&exponent) {
                        return Err(StegoError::Tuning);
                    }
                    // The published constant changes nothing, for any model.
                    tuning.sigma = (exponent != PUBLISHED_SIGMA).then_some(exponent);
                }
                _ => return Err(StegoError::Tuning),
            }
        }
        Ok(tuning)
    }

    /// J-UNIWARD's stabilizing constant, when it replaces the published one.
    pub(crate) fn sigma(&self) -> Option<f64> {
        self.sigma.map(|exponent| 2_f64.powi(i32::from(exponent)))
    }

    /// The number of balancing rounds.
    pub(crate) fn rounds(&self) -> usize {
        usize::from(self.rounds)
    }

    /// Whether the move multipliers price a site's two moves apart, which keeps a second price.
    pub(crate) fn prices_apart(&self) -> bool {
        self.mul0 != UNIT || self.mul12 != UNIT || self.mul21 != UNIT
    }

    /// Multiplies each directional cost (lane order) by its move's factor and its block price.
    /// `values` are the cover's values in lane order, `positions` their places in `luma`.
    pub(crate) fn adjust(
        &self,
        costs: &mut Costs,
        values: &[i32],
        positions: &[u32],
        luma: &[i16],
    ) {
        if self.mul0 == UNIT && self.mul12 == UNIT && self.mul21 == UNIT && self.comp == 0 {
            return;
        }
        let counts = (self.comp > 0).then(|| class_counts(luma));
        let comp = f64::from(self.comp) / f64::from(UNIT);
        let block = |q: i32, position: u32| {
            counts.as_ref().map_or(1.0, |counts| {
                let class = q.unsigned_abs() as usize;
                counts[position as usize / BLOCK]
                    .get(class)
                    .map_or(1.0, |&n| 1.0 + comp / f64::from(n.max(1)))
            })
        };
        let sites = values.iter().zip(positions).enumerate();
        if !self.prices_apart() {
            // The block price alone weighs both moves alike: one price stays one.
            for (j, (&q, &position)) in sites {
                costs.scale(j, block(q, position));
            }
            return;
        }
        let (plus, minus) = costs.prices_mut();
        for (j, (&q, &position)) in sites {
            let block = block(q, position);
            plus[j] *= self.transition(q, q + 1) * block;
            minus[j] *= self.transition(q, q - 1) * block;
        }
    }

    /// The factor of the move `q -> v`.
    fn transition(&self, q: i32, v: i32) -> f64 {
        let factor = match (q.unsigned_abs(), v.unsigned_abs()) {
            (0, _) | (_, 0) => self.mul0,
            (1, 2) => self.mul12,
            (2, 1) => self.mul21,
            _ => UNIT,
        };
        f64::from(factor) / f64::from(UNIT)
    }
}

impl fmt::Display for Tuning {
    /// The text form [`Tuning::parse`] reads, with only what differs from the default.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Vec::new();
        for (key, value, default) in [
            ("mul0", self.mul0, UNIT),
            ("mul12", self.mul12, UNIT),
            ("mul21", self.mul21, UNIT),
            ("comp", self.comp, 0),
        ] {
            if value != default {
                parts.push(format!("{key}={}", decimal(value)));
            }
        }
        if self.rounds > 0 {
            parts.push(format!("loop={}", self.rounds));
        }
        if let Some(exponent) = self.sigma {
            parts.push(format!("sigma={exponent}"));
        }
        f.write_str(&parts.join(","))
    }
}

/// A decimal with at most three digits after the point, in thousandths, above 0 (or 0 when
/// `zero_ok`) and at most [`FACTOR_MAX`].
pub(crate) fn factor(text: &str, zero_ok: bool) -> Result<u32, StegoError> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits = |s: &str| !s.is_empty() && s.len() <= 7 && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || fraction.len() > 3 || !(fraction.is_empty() || digits(fraction)) {
        return Err(StegoError::Tuning);
    }
    let whole: u32 = whole.parse().map_err(|_| StegoError::Tuning)?;
    let mut thousandths: u32 = 0;
    for (i, b) in fraction.bytes().enumerate() {
        thousandths += u32::from(b - b'0') * [100, 10, 1][i];
    }
    let value = whole
        .checked_mul(UNIT)
        .and_then(|w| w.checked_add(thousandths))
        .ok_or(StegoError::Tuning)?;
    if value > FACTOR_MAX || (value == 0 && !zero_ok) {
        return Err(StegoError::Tuning);
    }
    Ok(value)
}

/// Thousandths as the shortest decimal.
pub(crate) fn decimal(value: u32) -> String {
    let (whole, rest) = (value / UNIT, value % UNIT);
    if rest == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{rest:03}")
            .trim_end_matches('0')
            .to_owned()
    }
}

/// Counts of AC coefficients with |q| = 0, 1 and 2 in every block, by block number.
fn class_counts(luma: &[i16]) -> Vec<[u32; 3]> {
    luma.as_chunks::<BLOCK>()
        .0
        .iter()
        .map(|block| {
            let mut counts = [0_u32; 3];
            for &q in &block[1..] {
                if let Some(c) = counts.get_mut(usize::from(q.unsigned_abs())) {
                    *c += 1;
                }
            }
            counts
        })
        .collect()
}

/// The balancing class of a magnitude.
pub(crate) fn class_of(q: i32) -> usize {
    (q.unsigned_abs() as usize).min(CLASSES - 1)
}

/// The classes a move `q -> v` joins: none within one class, else the boundary crossed (between
/// classes b and b + 1) and whether the move goes up.
fn class_move(q: i32, v: i32) -> Option<(usize, bool)> {
    let (from, to) = (class_of(q), class_of(v));
    (from != to).then(|| (from.min(to), to > from))
}

/// Sites of every (DCT mode, class) cell; `modes` are the natural-order frequencies.
pub(crate) fn mode_counts(values: &[i32], modes: &[u8]) -> [[f64; CLASSES]; BLOCK] {
    let mut counts = [[0.0; CLASSES]; BLOCK];
    for (&q, &mode) in values.iter().zip(modes) {
        counts[usize::from(mode)][class_of(q)] += 1.0;
    }
    counts
}

/// The mean over the (mode, class) cells that the cover occupies or a record changes of
/// shift² / (count + 1): about 1 for a shift as large as count noise, 0 when every count holds.
pub(crate) fn shift_score(
    shift: &[[f64; CLASSES]; BLOCK],
    counts: &[[f64; CLASSES]; BLOCK],
) -> f64 {
    let (mut sum, mut cells) = (0.0, 0_usize);
    for (row, n_row) in shift.iter().zip(counts) {
        for (&d, &n) in row.iter().zip(n_row) {
            if n > 0.0 || d != 0.0 {
                sum += d * d / (n + 1.0);
                cells += 1;
            }
        }
    }
    if cells > 0 { sum / cells as f64 } else { 0.0 }
}

/// What balancing did: the expected shift score before each round and after the last, and the
/// round whose costs were kept (0 for the costs it was given).
#[cfg_attr(
    not(feature = "research"),
    allow(dead_code, reason = "read only by the measurements (feature research)")
)]
pub(crate) struct Balanced {
    pub(crate) scores: Vec<f64>,
    pub(crate) kept: usize,
}

/// Rescales directional `costs` (lane order) for `rounds` rounds so that the expected count of
/// every (frequency, magnitude class) cell holds, keeping the round of lowest expected shift, so
/// the pass never makes it worse. The binary coder picks only sites: a class that would shrink
/// gets dearer to leave; the ternary coder picks the direction too: at a class boundary the one
/// that moves more gets dearer. Moves are expected from evenly spaced lane sites, a random sample.
pub(crate) fn balance(
    costs: &mut Costs,
    values: &[i32],
    modes: &[u8],
    coder: Coder,
    (bits, rounds): (f64, usize),
    meter: &Meter<'_>,
) -> Result<Balanced, StegoError> {
    let n = values.len();
    let sample: Vec<usize> = (0..n).step_by((n / BALANCE_SAMPLE).max(1)).collect();
    let scale = n as f64 / sample.len().max(1) as f64;
    let counts = mode_counts(values, modes);
    let mut lambda = f64::NAN;
    let mut scores = Vec::with_capacity(rounds + 1);
    let mut best = (f64::INFINITY, 0, costs.clone());
    for round in 0..=rounds {
        meter.check()?;
        let seen = coded_costs(costs, coder, sample.iter().copied());
        // Costs move a little per round, so the multiplier is searched near the last one.
        lambda = solve_lambda_near(&seen, bits / scale, lambda, LAMBDA_TOLERANCE)
            .map_err(|_| StegoError::Coding)?;
        let mut flow = [[[0.0_f64; 2]; CLASSES - 1]; BLOCK];
        let mut shift = [[0.0_f64; CLASSES]; BLOCK];
        for (k, &j) in sample.iter().enumerate() {
            let (q, mode) = (values[j], usize::from(modes[j]));
            let probabilities = move_probabilities(costs.get(j), seen.get(k), coder, lambda);
            for (p, v) in probabilities.into_iter().zip([q + 1, q - 1]) {
                if let Some((b, up)) = class_move(q, v) {
                    flow[mode][b][usize::from(up)] += p * scale;
                    shift[mode][class_of(q)] -= p * scale;
                    shift[mode][class_of(v)] += p * scale;
                }
            }
        }
        let now = shift_score(&shift, &counts);
        scores.push(now);
        if now < best.0 {
            // Into the older copy's room: never a third copy.
            (best.0, best.1) = (now, round);
            best.2.clone_from(costs);
        }
        if round == rounds {
            break;
        }
        let (class, tilt) = round_factors(coder, &flow, &counts);
        if coder == Coder::Binary {
            // A binary round tilts no direction (each tilt stays 1): one price stays one.
            for j in 0..n {
                costs.scale(j, class[usize::from(modes[j])][class_of(values[j])]);
            }
            continue;
        }
        let (plus, minus) = costs.prices_mut();
        for j in 0..n {
            let (q, mode) = (values[j], usize::from(modes[j]));
            let leave = class[mode][class_of(q)];
            for (cost, v) in [(&mut plus[j], q + 1), (&mut minus[j], q - 1)] {
                let turn = class_move(q, v).map_or(1.0, |(b, up)| tilt[mode][b][usize::from(up)]);
                *cost *= leave * turn;
            }
        }
    }
    let (_, kept, kept_costs) = best;
    *costs = kept_costs;
    Ok(Balanced { scores, kept })
}

/// The costs the coder sees at a site of prices `(plus, minus)`: those for ternary, a parity flip
/// for binary.
pub(crate) fn coded_pair(coder: Coder, (plus, minus): (f64, f64)) -> (f64, f64) {
    match coder {
        Coder::Ternary => (plus, minus),
        Coder::Binary => (flip_cost(plus, minus), f64::INFINITY),
    }
}

/// The costs the coder sees on `sites` of the lane.
pub(crate) fn coded_costs(
    costs: &Costs,
    coder: Coder,
    sites: impl Iterator<Item = usize>,
) -> Costs {
    Costs::from_pairs(sites.map(|j| coded_pair(coder, costs.get(j))))
}

/// Expected probabilities of the +1 and −1 move of a site of the lane whose prices are `lane` and
/// whose costs as the coder sees them are `seen`. A binary flip goes either way by a coin where
/// both are open.
pub(crate) fn move_probabilities(
    (plus, minus): (f64, f64),
    seen: (f64, f64),
    coder: Coder,
    lambda: f64,
) -> [f64; 2] {
    match coder {
        Coder::Ternary => change_probabilities(lambda, seen.0, seen.1),
        Coder::Binary => {
            let flip = change_probabilities(lambda, seen.0, f64::INFINITY)[0];
            match (plus.is_finite(), minus.is_finite()) {
                (true, true) => [0.5 * flip, 0.5 * flip],
                (true, false) => [flip, 0.0],
                (false, true) => [0.0, flip],
                (false, false) => [0.0, 0.0],
            }
        }
    }
}

type ClassFactors = [[f64; CLASSES]; BLOCK];
type TiltFactors = [[[f64; 2]; CLASSES - 1]; BLOCK];

/// The cost factors of one round from the expected moves between neighbouring classes
/// (`flow[mode][boundary][up]`). Binary: per class, leaving it scales by (out / in)^STEP_POWER.
/// Ternary: per boundary, moves up scale by (up / down)^STEP_POWER and moves down by its inverse.
/// A net move within DEADBAND square roots of its count is left alone; one round's factor stays
/// within MAX_STEP.
fn round_factors(
    coder: Coder,
    flow: &TiltFactors,
    counts: &ClassFactors,
) -> (ClassFactors, TiltFactors) {
    let step = |more: f64, less: f64| {
        (more.max(MIN_FLOW) / less.max(MIN_FLOW))
            .powf(STEP_POWER)
            .clamp(1.0 / MAX_STEP, MAX_STEP)
    };
    let mut class = [[1.0; CLASSES]; BLOCK];
    let mut tilt = [[[1.0; 2]; CLASSES - 1]; BLOCK];
    for mode in 0..BLOCK {
        let f = &flow[mode];
        match coder {
            Coder::Binary => {
                for c in 0..CLASSES {
                    // Into class c: up from c - 1 and down from c + 1; out: the reverse.
                    let (mut into, mut out) = (0.0, 0.0);
                    if c > 0 {
                        into += f[c - 1][1];
                        out += f[c - 1][0];
                    }
                    if c + 1 < CLASSES {
                        into += f[c][0];
                        out += f[c][1];
                    }
                    if (into - out).abs() > DEADBAND * (counts[mode][c] + 1.0).sqrt() {
                        class[mode][c] = step(out, into);
                    }
                }
            }
            Coder::Ternary => {
                for b in 0..CLASSES - 1 {
                    let [down, up] = f[b];
                    let n = counts[mode][b].min(counts[mode][b + 1]);
                    if (up - down).abs() > DEADBAND * (n + 1.0).sqrt() {
                        let t = step(up, down);
                        tilt[mode][b] = [1.0 / t, t];
                    }
                }
            }
        }
    }
    (class, tilt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::algorithm::model::Permitted;

    #[test]
    fn the_text_form_reads_back_and_refuses_what_is_out_of_range() {
        let tuning = Tuning::parse("mul0=4,mul12=1.5,comp=2,loop=8,sigma=-8").unwrap();
        assert_eq!(
            tuning.to_string(),
            "mul0=4,mul12=1.5,comp=2,loop=8,sigma=-8"
        );
        assert_eq!(Tuning::parse(&tuning.to_string()).unwrap(), tuning);
        assert_eq!(Tuning::parse("").unwrap(), Tuning::default());
        assert_eq!(Tuning::default().to_string(), "");
        for bad in [
            "mul0=0",
            "mul0=-1",
            "mul0=1.2345",
            "mul0=1001",
            "mul0=nan",
            "loop=33",
            "sigma=-1",
            "sigma=-13",
            "comp=x",
            "split=half",
            "mul0",
            "mul0=2,mul0=3",
            "mul12=.5",
        ] {
            assert_eq!(Tuning::parse(bad), Err(StegoError::Tuning), "{bad}");
        }
        assert_eq!(Tuning::parse("comp=0").unwrap(), Tuning::default());
    }

    #[test]
    fn every_listed_key_takes_its_range_and_its_neutral_value_changes_nothing() {
        let keys: Vec<&str> = Tuning::KEYS.iter().map(|k| k.key).collect();
        assert_eq!(keys, ["mul0", "mul12", "mul21", "comp", "loop", "sigma"]);
        for key in Tuning::KEYS {
            let read = |value: &str| Tuning::parse(&format!("{}={value}", key.key));
            assert!(
                read(key.lowest).is_ok() && read(key.highest).is_ok(),
                "{}",
                key.key
            );
            assert_eq!(read(key.neutral).unwrap(), Tuning::default(), "{}", key.key);
            let beyond = match key.key {
                "mul0" | "mul12" | "mul21" => ["0", "1000.001"],
                "comp" => ["-1", "1000.001"],
                "loop" => ["-1", "33"],
                _ => ["-13", "-1"],
            };
            for value in beyond {
                assert_eq!(read(value), Err(StegoError::Tuning), "{}={value}", key.key);
            }
        }
    }

    #[test]
    fn the_published_sigma_is_j_uniward_s_own_and_changes_nothing() {
        assert_eq!(
            2_f64.powi(i32::from(PUBLISHED_SIGMA)),
            crate::algorithm::juniward::SIGMA
        );
        assert_eq!(Tuning::parse("sigma=-6").unwrap(), Tuning::default());
    }
    #[test]
    fn the_multipliers_price_the_moves_they_name() {
        let tuning = Tuning::parse("mul0=4,mul12=2,mul21=3").unwrap();
        // One price for both moves; the third may only grow.
        let open = [
            Permitted::Both,
            Permitted::Both,
            Permitted::Plus,
            Permitted::Both,
        ];
        let mut costs = Costs::shared(vec![1.0; 4], open.to_vec()).unwrap();
        // A zero, a one, a two and a minus one in four blocks of a plane of zeros.
        let values = [0, 1, 2, -1];
        let positions = [1, BLOCK + 1, 2 * BLOCK + 1, 3 * BLOCK + 1].map(|p| p as u32);
        tuning.adjust(&mut costs, &values, &positions, &[0; 4 * BLOCK]);
        let (plus, minus): (Vec<f64>, Vec<f64>) = costs.iter().unzip();
        assert_eq!(plus, [4.0, 2.0, 1.0, 4.0]);
        assert_eq!(minus, [4.0, 4.0, f64::INFINITY, 2.0]);
    }

    #[test]
    fn the_block_price_makes_a_rare_class_dear_to_leave() {
        let tuning = Tuning::parse("comp=2").unwrap();
        let mut luma = vec![0_i16; BLOCK];
        luma[1] = 1;
        luma[2] = 2;
        luma[3] = 2;
        let mut costs = Costs::new(vec![1.0; 2], vec![1.0; 2]).unwrap();
        tuning.adjust(&mut costs, &[1, 2], &[1, 2], &luma);
        // One one in the block: 1 + 2/1; two twos: 1 + 2/2.
        assert_eq!([costs.plus(0), costs.plus(1)], [3.0, 2.0]);
    }

    #[test]
    fn balancing_never_raises_the_expected_shift() {
        // Many ones that would only grow: the counts of the ones and twos would shift.
        let values: Vec<i32> = (0..20_000)
            .map(|i| if i % 3 == 0 { 2 } else { 1 })
            .collect();
        let modes: Vec<u8> = (0..values.len()).map(|i| (1 + i % 63) as u8).collect();
        let open = values
            .iter()
            .map(|&q| {
                if q == 1 {
                    Permitted::Plus
                } else {
                    Permitted::Both
                }
            })
            .collect();
        let mut costs = Costs::shared(vec![1.0; values.len()], open).unwrap();
        let balanced = balance(
            &mut costs,
            &values,
            &modes,
            Coder::Ternary,
            (2000.0, 4),
            &Meter::idle(),
        )
        .unwrap();
        assert_eq!(balanced.scores.len(), 5);
        assert!(balanced.scores[balanced.kept] <= balanced.scores[0]);
        assert!(costs.iter().all(|(plus, _)| plus.is_finite()));
        // The ones still may not shrink.
        assert!((0..values.len()).all(|j| values[j] != 1 || costs.minus(j).is_infinite()));
    }
}
