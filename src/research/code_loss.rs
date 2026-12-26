//! What the trellis code itself costs: one record's message coded again, on the same sites at the
//! same prices, by codes of other heights and segments, each against the optimal simulator. It
//! only computes: no file is written, and hiding and reading know the product's code alone.

use super::{DECOY, Plan, SECRET, sizes, write_sized};
use crate::StegoError;
use crate::algorithm::stc::{
    Code, Ternary, binary_embed_by, binary_extract, column, columns, lsb, second_bit,
    solve_lambda_by, ternary_embed_split_by,
};
use crate::coding::{BinaryReader, Coder, TernaryReader, flip_cost, low_bits};
use crate::cover::Cover;
use crate::hide::Kept;
use crate::keys::Keys;
use crate::mode::Mode;
use crate::progress::Meter;
use crate::report::Layer;
use crate::sites::Sites;
use crate::threshold::check_needed;
use crate::tuning::{coded_pair, move_probabilities};

/// The segment length that makes each layer one trellis, never cut.
pub const WHOLE_LAYER: usize = usize::MAX;

/// One record as the program wrote it, ready to be coded again by other codes.
pub struct CodeBench {
    kept: Kept,
    nonzero_ac: usize,
    /// The record's bits, as the product's reader takes them from the written file.
    message: Vec<u8>,
    seed: u64,
    /// The lane's values in the written file.
    written: Vec<i32>,
    lambda: f64,
    expected_changes: f64,
    expected_distortion: f64,
}

/// What one code did with the record.
#[derive(Clone, Copy, Debug)]
pub struct CodeTrial {
    /// Coefficients it changed.
    pub changes: usize,
    /// Sum of the prices the coder saw over its changes, tuning included.
    pub distortion: f64,
    /// Whether the message reads back under the same code.
    pub read_back: bool,
    /// Whether it changed exactly what the written file changed, as the product's code must: the
    /// same values, or in the decoy mode, whose directions are coins, the same sites.
    pub as_written: bool,
}

impl CodeBench {
    /// Writes the one record of `plan` into `cover` as the program does and keeps its sites,
    /// prices and message. Only a lone record of the standard or the decoy mode: another mode or a
    /// share above 0 fails with [`StegoError::Profile`]; otherwise fails as
    /// [`write`](fn@super::write) does.
    pub fn new(cover: &Cover, plan: &Plan) -> Result<Self, StegoError> {
        let (label, layer) = match plan.settings.mode {
            Mode::Standard => (SECRET, Layer::Standard),
            Mode::Decoy => (DECOY, Layer::Decoy),
            Mode::Nested | Mode::Separate => return Err(StegoError::Profile),
        };
        if plan.share != 0.0 {
            return Err(StegoError::Profile);
        }
        if !(plan.rate.is_finite() && plan.rate > 0.0) {
            return Err(StegoError::Tuning);
        }
        check_needed(plan.settings.needed, 1)?;
        cover.writable_with(&plan.settings)?;
        let rule = plan.settings.rule();
        let nonzero_ac = Sites::find(cover.jpeg(), cover.jpeg().luma(), rule).nonzero_ac;
        let (file, mut records) = write_sized(cover, plan, &sizes(plan, nonzero_ac)?)?;
        let kept = records.pop().ok_or(StegoError::Coding)?;
        let new = crate::hide::open_new(file.bytes, cover)?;
        let luma = new.jpeg().luma();
        let written: Vec<i32> = kept
            .prepared
            .lane
            .positions
            .iter()
            .map(|&p| i32::from(luma[p as usize]))
            .collect();
        let seed = Keys::from_seed(plan.seed, label)
            .layer(layer, rule.id())?
            .coder;
        let bits: Vec<u8> = written.iter().map(|&v| low_bits(v)).collect();
        let idle = Meter::idle();
        let message = match kept.coder {
            Coder::Ternary => TernaryReader::new(&bits, seed, &idle)?.read(kept.bits),
            Coder::Binary => BinaryReader::new(&bits, seed, &idle)?.read(kept.bits),
        };
        let costs = &kept.prepared.costs;
        let seen = |j: usize| coded_pair(kept.coder, costs.get(j));
        let lambda = solve_lambda_by(costs.len(), &seen, kept.bits as f64, (1, &idle))
            .map_err(|_| StegoError::Coding)?;
        let (mut expected_changes, mut expected_distortion) = (0.0, 0.0);
        for j in 0..costs.len() {
            let [up, down] = move_probabilities(costs.get(j), seen(j), kept.coder, lambda);
            for (p, price) in priced_moves(kept.coder, [up, down], costs.get(j)) {
                // A move that is not allowed has no chance and no finite price: 0 · ∞ is no term.
                if p > 0.0 {
                    expected_changes += p;
                    expected_distortion += p * price;
                }
            }
        }
        Ok(Self {
            nonzero_ac,
            message,
            seed,
            written,
            lambda,
            expected_changes,
            expected_distortion,
            kept,
        })
    }

    /// The record's bits.
    #[must_use]
    pub const fn bits(&self) -> usize {
        self.kept.bits
    }

    /// Non-zero AC coefficients of the photo's full blocks.
    #[must_use]
    pub const fn nonzero_ac(&self) -> usize {
        self.nonzero_ac
    }

    /// Sites in the record's lane.
    #[must_use]
    pub fn sites(&self) -> usize {
        self.written.len()
    }

    /// The optimal simulator's multiplier for this many bits at these prices, in 1 per price: a
    /// distortion `d` more buys it `d · λ / ln 2` bits more, to first order.
    #[must_use]
    pub const fn lambda(&self) -> f64 {
        self.lambda
    }

    /// The changes and the distortion the optimal simulator expects; its distortion is the bound of
    /// every code, which may still make fewer changes at a higher price.
    #[must_use]
    pub const fn expected(&self) -> (f64, f64) {
        (self.expected_changes, self.expected_distortion)
    }

    /// Codes the message again with a trellis of `height` (1 to 16) and segments of `segment` bits
    /// ([`WHOLE_LAYER`] for none), on up to `workers` threads. Fails with [`StegoError::Tuning`]
    /// for a height or segment out of range, and as writing does where the code finds no way.
    pub fn run(
        &self,
        height: usize,
        segment: usize,
        workers: usize,
    ) -> Result<CodeTrial, StegoError> {
        if !(1..=16).contains(&height) || segment == 0 {
            return Err(StegoError::Tuning);
        }
        let code = Code { height, segment };
        match self.kept.coder {
            Coder::Ternary => self.ternary(code, workers),
            Coder::Binary => self.binary(code, workers),
        }
    }

    fn ternary(&self, code: Code, workers: usize) -> Result<CodeTrial, StegoError> {
        let prepared = &self.kept.prepared;
        let first = self.message.len() / 2;
        let Ternary {
            stego,
            changes,
            distortion,
            ..
        } = ternary_embed_split_by(
            &prepared.lane.values,
            &prepared.costs,
            &self.message,
            (self.seed, code, first),
            (workers, &Meter::idle()),
        )?;
        let seconds: Vec<u8> = stego.iter().map(|&v| second_bit(v)).collect();
        let parities: Vec<u8> = stego.iter().map(|&v| lsb(v)).collect();
        let mut read = extract(&seconds, first, self.seed ^ 2, code);
        read.extend(extract(
            &parities,
            self.message.len() - first,
            self.seed ^ 1,
            code,
        ));
        Ok(CodeTrial {
            changes,
            distortion,
            read_back: read == self.message,
            as_written: stego == self.written,
        })
    }

    fn binary(&self, code: Code, workers: usize) -> Result<CodeTrial, StegoError> {
        let prepared = &self.kept.prepared;
        let price = |j: usize| {
            let (plus, minus) = prepared.costs.get(j);
            flip_cost(plus, minus)
        };
        let before: Vec<u8> = prepared.lane.values.iter().map(|&v| lsb(v)).collect();
        let after = binary_embed_by(
            &before,
            &price,
            &self.message,
            &|j| column(self.seed, code.height, j),
            (code.height, code.segment, workers),
            &Meter::idle(),
        )?;
        let (mut changes, mut distortion) = (0, 0.0);
        for (j, (a, b)) in after.iter().zip(&before).enumerate() {
            if a != b {
                changes += 1;
                distortion += price(j);
            }
        }
        Ok(CodeTrial {
            changes,
            distortion,
            read_back: extract(&after, self.message.len(), self.seed, code) == self.message,
            as_written: after.iter().zip(&self.written).all(|(&a, &w)| a == lsb(w)),
        })
    }
}

/// The chance of each move with the price the coder saw for it: the binary coder sees one price
/// for a site whichever way the move then goes.
fn priced_moves(coder: Coder, [up, down]: [f64; 2], (plus, minus): (f64, f64)) -> [(f64, f64); 2] {
    match coder {
        Coder::Ternary => [(up, plus), (down, minus)],
        Coder::Binary => [(up + down, flip_cost(plus, minus)), (0.0, 0.0)],
    }
}

/// The layer's `length` bits as a reader of `code` takes them, element by element rather than from
/// the prefixes the product reads by.
fn extract(stego: &[u8], length: usize, seed: u64, code: Code) -> Vec<u8> {
    let columns = columns(stego.len(), code.height, seed);
    binary_extract(stego, length, &columns, code.height, code.segment)
}
