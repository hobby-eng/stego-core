//! Entry points for the detectability measurements (feature `research`): the same writing and
//! reading as [`crate::hide`] and [`crate::reveal`], with keys from a number and random bytes from
//! a seeded stream, so that every file can be made again. Whoever turns it on can open any such
//! record from its seed (CORE-55); the program that hides secrets builds the library without it,
//! and the checks build it both ways.

use crate::StegoError;
use crate::algorithm::model::BLOCK;
use crate::algorithm::stc::solve_lambda_by;
use crate::coding::{Coder, HIDDEN_CAP};
use crate::content::{CONTENT_HEADER, Content};
use crate::cover::Cover;
use crate::hide::{Kept, Run, largest_outer_part, outer_body, slot_of, write_one};
use crate::keys::{Keys, WorkFactor};
use crate::mode::{Mode, Settings};
use crate::parts::{PART_HEADER, spread};
use crate::progress::{Meter, Unmonitored};
use crate::random::Random;
use crate::record::{LENGTH_BYTES, bodies, largest_body_bits, largest_body_bytes, record_bits};
use crate::report::Layer;
use crate::reveal::{Reading, Watching, open_inner, open_keys, read};
use crate::sites::{SiteRule, Sites};
use crate::threshold::check_needed;
use crate::tuning::{CLASSES, class_of, coded_pair, mode_counts, move_probabilities, shift_score};
use chacha20::ChaCha20;
use chacha20::cipher::{KeyIvInit, StreamCipher};
use sha2::{Digest as _, Sha256};

mod code_loss;

pub use code_loss::{CodeBench, CodeTrial, WHOLE_LAYER};

/// The name of every synthetic file: one byte.
const NAME: &str = "m";
/// Bytes a part adds to its file's data: the part header, the content header and the name.
const OVERHEAD: usize = PART_HEADER + CONTENT_HEADER + NAME.len();
/// Labels of the two messages' keys and contents.
const SECRET: &[u8] = b"secret";
const DECOY: &[u8] = b"decoy";
/// Times a hidden record behind a decoy steps down one size class when the decoy's changes
/// cannot carry it.
const HIDDEN_TRIES: usize = 8;
/// Magnitude boundaries a report counts moves across: |0|-|1| to |4|-|5| one by one, the rest
/// together.
pub const BOUNDS: usize = CLASSES - 1;

/// A seeded ChaCha20 stream: reproducible random bytes for measurements only.
pub struct Seeded(ChaCha20);

impl Seeded {
    /// The stream of `seed` under `label`.
    #[must_use]
    pub fn new(seed: u64, label: &[u8]) -> Self {
        let key = Sha256::new()
            .chain_update(b"stego-core 1 measurement stream")
            .chain_update(label)
            .chain_update(seed.to_le_bytes())
            .finalize();
        Self(ChaCha20::new(&key, &[0; 12].into()))
    }
}

impl Random for Seeded {
    fn fill(&mut self, bytes: &mut [u8]) -> Result<(), StegoError> {
        bytes.fill(0);
        self.0.apply_keystream(bytes);
        Ok(())
    }
}

/// The version of the rules by which a [`Plan`] gets its records' sizes. Results of different
/// versions are not mixed. Version 1, which no result names, gave the decoy of the separate mode
/// what the secret's rounded share left, and could lose a size class to a decimal's binary form.
pub const PROTOCOL: u32 = 2;

/// One measured write.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    /// Mode, rule, cost model and tuning; `workers` as for hiding. A plan is for one photo, so
    /// `needed` is none, and any number there fails with [`StegoError::Threshold`].
    pub settings: Settings,
    /// The coded size: bits per non-zero AC coefficient of the photo. The decoy, or the only
    /// message, takes the smallest size class at or above it (in the separate mode the two records
    /// share it), so the coded rate is never below the plan's. A product that exceeds a whole
    /// number of bits only by the rounding of an `f64` is that number: 0.07 of 19,200 coefficients
    /// is 1,344 bits.
    pub rate: f64,
    /// In a mode with two messages, the secret's share of the bits. In the separate mode it is a
    /// share of the whole, and each record takes the smallest size class at or above its own part
    /// of the plan's bits, counted before any rounding. In the
    /// decoy and nested modes it is a share of the decoy's record, and the secret takes the
    /// largest class at or below it that the decoy can carry. 0 writes one message: in the decoy
    /// and nested modes the decoy alone, with the keys and framing it has beside a secret.
    pub share: f64,
    /// The seed of the keys, the contents and every random byte.
    pub seed: u64,
}

/// What one record's coder did.
#[derive(Clone, Debug)]
pub struct RecordStats {
    /// `ternary` or `binary`.
    pub coder: &'static str,
    /// The record's bits.
    pub bits: usize,
    /// Bits in the second-bit layer and in the parities; the binary coder's are `[0, bits]`.
    pub layer_bits: [usize; 2],
    /// Sites in the record's lane.
    pub sites: usize,
    /// Sites that may move one way only.
    pub one_way: usize,
    /// Sites that may not move.
    pub wet: usize,
    /// Coefficients the record changed.
    pub changes: usize,
    /// Changes with a free direction (binary coder).
    pub free: Option<usize>,
    /// Sum of the model's costs of the changes, before tuning; a site the model prices as
    /// impossible counts at the cap of 10^12.
    pub distortion: f64,
    /// The multiplier the expected changes are taken at.
    pub lambda: f64,
    /// The changes the optimal simulator expects at that multiplier and the coder's prices, after
    /// tuning, balancing and steering: an expectation, no bound. A code may make fewer changes,
    /// each at a higher price.
    pub expected_changes: f64,
    /// Those changes at the model's costs, the prices `distortion` sums. The simulator is optimal
    /// at the coder's prices, so where tuning, balancing or steering made these differ from the
    /// model's, this number bounds no code's `distortion`.
    pub expected_distortion: f64,
    /// Balancing: the expected shift before each round and after the last.
    pub balance: Vec<f64>,
    /// The balancing round whose costs were kept, 0 for the costs before balancing.
    pub kept_round: usize,
}

/// One measured file.
#[derive(Debug)]
pub struct Measurement {
    /// The new photo, as hiding would return it.
    pub file: Vec<u8>,
    /// The site rule the mode used.
    pub rule: SiteRule,
    /// Sites of the rule in the photo.
    pub sites: usize,
    /// Non-zero AC coefficients of the photo's full blocks.
    pub nonzero_ac: usize,
    /// Full blocks of the luminance: rows, columns.
    pub full_blocks: (usize, usize),
    /// Whether the new file came out at the exact length of the photo, asked for or not.
    pub length_kept: bool,
    /// Chroma AC coefficients moved by one to keep it: a number only, in no list of `changes`.
    pub chroma_changes: usize,
    /// Bytes of the secret's synthetic file; 0 when the file holds a decoy alone.
    pub secret_bytes: usize,
    /// Bytes of the decoy's synthetic file, when the plan has one.
    pub decoy_bytes: Option<usize>,
    /// Each record's coder, in writing order.
    pub records: Vec<RecordStats>,
    /// Every luminance coefficient the records changed: block row, block column, natural-order
    /// position, change. What keeping the length moved in the chroma is not listed
    /// (`chroma_changes`).
    pub changes: Vec<(usize, usize, u8, i8)>,
    /// Expected changes per full block, row by row, over every record.
    pub expected_per_block: Vec<f32>,
    /// Moves up and down across each magnitude boundary, and the sum over frequencies of
    /// |up − down|.
    pub flows: [[u64; 3]; BOUNDS],
    /// Change of the count of each magnitude class, |q| = 0 to 5 and 6 and more.
    pub delta: [i64; CLASSES],
    /// The shift of the (frequency, class) counts of the rule's sites, as balancing measures it.
    pub shift: f64,
    /// Whether every message read back from the new file with the real reader.
    pub read_back: bool,
}

/// The sizes of one plan: the secret's and the decoy's file data, and the record bits a decoy-mode
/// decoy is padded to.
struct Sizes {
    secret: usize,
    decoy: Option<usize>,
    decoy_bits: Option<usize>,
}

/// Writes one file for `plan` and reads it back; a photo the program would not write into is
/// refused the same way, and so is a threshold no single photo can have
/// ([`StegoError::Threshold`]).
pub fn write(cover: &Cover, plan: &Plan) -> Result<Measurement, StegoError> {
    if !(plan.rate.is_finite() && plan.rate > 0.0 && (0.0..1.0).contains(&plan.share)) {
        return Err(StegoError::Tuning);
    }
    check_needed(plan.settings.needed, 1)?;
    cover.writable_with(&plan.settings)?;
    let rule = plan.settings.rule();
    let sites = Sites::find(cover.jpeg(), cover.jpeg().luma(), rule);
    let mut sizes = sizes(plan, sites.nonzero_ac)?;
    let mut tries = 0;
    loop {
        match write_sized(cover, plan, &sizes) {
            Err(StegoError::HiddenLong)
                if plan.settings.mode == Mode::Decoy && tries < HIDDEN_TRIES =>
            {
                // The free directions are known only after coding: a smaller hidden record.
                sizes.secret = data_for(smaller_body(sizes.secret + OVERHEAD + LENGTH_BYTES)?);
                tries += 1;
            }
            other => {
                let (written, kept) = other?;
                return measure(cover, plan, &sites, &sizes, written, kept);
            }
        }
    }
}

/// The file data that fills a body of `body` bytes.
const fn data_for(body: usize) -> usize {
    body.saturating_sub(LENGTH_BYTES + OVERHEAD)
}

/// The smallest body whose record has at least `bits` bits.
fn body_at_least(bits: usize) -> Result<usize, StegoError> {
    bodies()
        .find(|&b| record_bits(b) >= bits)
        .ok_or(StegoError::MessageLong)
}

/// The smallest whole number of bits at or above `planned`, the product of a plan's rate, a
/// photo's coefficients and a share. What the few roundings of such a product can add, under four
/// parts in 2^52, does not count.
fn whole_bits(planned: f64) -> usize {
    let below = planned.floor();
    if planned - below <= planned * (4.0 * f64::EPSILON) {
        below as usize
    } else {
        planned.ceil() as usize
    }
}

/// The largest body below the one that holds `bytes` of body.
fn smaller_body(bytes: usize) -> Result<usize, StegoError> {
    bodies()
        .take_while(|&b| b < bytes)
        .last()
        .ok_or(StegoError::HiddenLong)
}

fn sizes(plan: &Plan, nonzero_ac: usize) -> Result<Sizes, StegoError> {
    let planned = plan.rate * nonzero_ac as f64;
    let target = whole_bits(planned);
    let mut out = Sizes {
        secret: 0,
        decoy: None,
        decoy_bits: None,
    };
    let two = plan.share > 0.0;
    match plan.settings.mode {
        // A lone message of the separate mode is a standard record.
        Mode::Standard => out.secret = data_for(body_at_least(target)?),
        Mode::Separate if !two => out.secret = data_for(body_at_least(target)?),
        Mode::Decoy => {
            let body = body_at_least(target)?;
            // The decoy is padded to the plan's rate, not to the settings'.
            out.decoy_bits = Some(record_bits(body));
            let decoy = data_for(body);
            out.decoy = Some(decoy);
            if two {
                let hidden = ((record_bits(body) as f64 * plan.share) as usize).min(HIDDEN_CAP);
                let hidden_body = largest_body_bits(hidden).ok_or(StegoError::HiddenLong)?;
                out.secret = data_for(hidden_body);
            }
        }
        Mode::Nested => {
            let body = body_at_least(target)?;
            // The largest decoy part this body takes: a quarter stays free.
            let part = largest_outer_part(record_bits(body));
            if outer_body(part)? != body {
                return Err(StegoError::MessageLong);
            }
            let decoy = part.checked_sub(OVERHEAD).ok_or(StegoError::MessageLong)?;
            out.decoy = Some(decoy);
            if two {
                // The secret's share of the decoy's bits, within the padding.
                let slot = slot_of(part);
                let share = (record_bits(body) as f64 * plan.share) as usize;
                let inner = largest_body_bits(share)
                    .zip(largest_body_bytes(slot))
                    .map(|(by_share, by_slot)| by_share.min(by_slot))
                    .ok_or(StegoError::HiddenLong)?;
                out.secret = data_for(inner);
            }
        }
        Mode::Separate => {
            // Both parts come from the same planned bits, each rounded up on its own.
            let part = |share: f64| body_at_least(whole_bits(planned * share)).map(data_for);
            out.secret = part(plan.share)?;
            out.decoy = Some(part(1.0 - plan.share)?);
        }
    }
    Ok(out)
}

/// A synthetic file of `bytes` bytes from the plan's seed.
fn content(seed: u64, label: &[u8], bytes: usize) -> Result<Content, StegoError> {
    let mut data = vec![0; bytes];
    Seeded::new(seed, label).fill(&mut data)?;
    Content::file(NAME, data)
}

fn write_sized(
    cover: &Cover,
    plan: &Plan,
    sizes: &Sizes,
) -> Result<(crate::hide::Written, Vec<Kept>), StegoError> {
    // Each message is framed from a stream of its own, and the writer's stream starts unused, as the
    // program's generator knows nothing of a secret behind a decoy. In the decoy mode the decoy then
    // seals alike with a secret or without one and changes the same luminance sites.
    let mut random = Seeded::new(plan.seed, b"random");
    // One photo takes the whole message whatever its weight.
    let weights = [1];
    let mut secret_random = Seeded::new(plan.seed, b"random secret");
    let secret_parts = if sizes.secret > 0 {
        Some(spread(
            &content(plan.seed, SECRET, sizes.secret)?,
            &weights,
            None,
            &mut secret_random,
        )?)
    } else {
        None
    };
    let mut decoy_random = Seeded::new(plan.seed, b"random decoy");
    let decoy_parts = sizes
        .decoy
        .map(|bytes| {
            spread(
                &content(plan.seed, DECOY, bytes)?,
                &weights,
                None,
                &mut decoy_random,
            )
        })
        .transpose()?;
    let (secret_keys, decoy_keys) = (
        Keys::from_seed(plan.seed, SECRET),
        Keys::from_seed(plan.seed, DECOY),
    );
    let run = Run {
        decoy_bits: sizes.decoy_bits,
        measure: true,
        ..Run::of(&plan.settings, &Unmonitored)
    };
    let decoy = decoy_parts
        .as_ref()
        .map(|parts| (&decoy_keys, parts[0].as_slice()));
    let mut written = match (&secret_parts, decoy) {
        (Some(parts), decoy) => write_one(
            cover,
            &run,
            (&secret_keys, parts[0].as_slice()),
            decoy,
            &mut random,
        )?,
        // A decoy alone, with its own keys and framing, as the program writes the decoy and nested
        // modes without a secret.
        (None, Some(lone)) => write_one(cover, &run, lone, None, &mut random)?,
        (None, None) => return Err(StegoError::Coding),
    };
    let kept = std::mem::take(&mut written.kept);
    Ok((written, kept))
}

/// The statistics of a written file, and whether it reads back.
fn measure(
    cover: &Cover,
    plan: &Plan,
    sites: &Sites,
    sizes: &Sizes,
    written: crate::hide::Written,
    kept: Vec<Kept>,
) -> Result<Measurement, StegoError> {
    let new = crate::hide::open_new(written.bytes.clone(), cover)?;
    let read_back = reads_back(&new, plan, sizes)?;
    let frame = cover.jpeg().frame();
    let (wide, high) = frame.full_blocks();
    let stride = frame.components[0].stride;
    let (before, after) = (cover.jpeg().luma(), new.jpeg().luma());
    let mut expected_per_block = vec![0_f32; wide * high];
    let records = kept
        .iter()
        .map(|k| record_stats(k, after, stride, wide, &mut expected_per_block))
        .collect::<Result<Vec<_>, _>>()?;
    let mut changes = Vec::new();
    for (index, (&b, &a)) in before.iter().zip(after).enumerate() {
        if a != b {
            let block = index / BLOCK;
            let delta =
                i8::try_from(i32::from(a) - i32::from(b)).map_err(|_| StegoError::Coding)?;
            // `index % BLOCK` is below 64.
            changes.push((block / stride, block % stride, (index % BLOCK) as u8, delta));
        }
    }
    let (flows, delta, shift) = flows(sites, before, after);
    Ok(Measurement {
        file: written.bytes,
        rule: plan.settings.rule(),
        sites: sites.positions.len(),
        nonzero_ac: sites.nonzero_ac,
        full_blocks: (high, wide),
        length_kept: new.bytes().len() == cover.bytes().len(),
        chroma_changes: cover.chroma_changes(&new),
        secret_bytes: sizes.secret,
        decoy_bytes: sizes.decoy,
        records,
        changes,
        expected_per_block,
        flows,
        delta,
        shift,
        read_back,
    })
}

/// One record's statistics; adds its expected changes to `per_block`.
fn record_stats(
    kept: &Kept,
    after: &[i16],
    stride: usize,
    wide: usize,
    per_block: &mut [f32],
) -> Result<RecordStats, StegoError> {
    let prepared = &kept.prepared;
    let costs = &prepared.costs;
    // What the coder sees, computed when asked rather than held as a second list of prices.
    let seen = |j: usize| coded_pair(kept.coder, costs.get(j));
    let lambda = match kept.lambda {
        Some(lambda) => lambda,
        None => solve_lambda_by(costs.len(), &seen, kept.bits as f64, (1, &Meter::idle()))
            .map_err(|_| StegoError::Coding)?,
    };
    let base = prepared.base.as_deref().unwrap_or_default();
    let (mut changes, mut distortion, mut one_way, mut wet) = (0, 0.0, 0, 0);
    let (mut expected_changes, mut expected_distortion) = (0.0, 0.0);
    for (j, (&position, &before)) in prepared
        .lane
        .positions
        .iter()
        .zip(&prepared.lane.values)
        .enumerate()
    {
        let position = position as usize;
        let (plus, minus) = costs.get(j);
        let (up, down) = (plus.is_finite(), minus.is_finite());
        one_way += usize::from(up != down);
        wet += usize::from(!up && !down);
        let model = base.get(j).copied().unwrap_or(0.0);
        if i32::from(after[position]) != before {
            changes += 1;
            distortion += model;
        }
        let [p_up, p_down] = move_probabilities((plus, minus), seen(j), kept.coder, lambda);
        let p = p_up + p_down;
        expected_changes += p;
        // A site that cannot move has no chance and may have no finite price: 0 · ∞ is no term.
        if p > 0.0 {
            expected_distortion += p * model;
        }
        let block = position / BLOCK;
        if let Some(cell) = per_block.get_mut((block / stride) * wide + block % stride) {
            *cell += p as f32;
        }
    }
    let balanced = prepared.balanced.as_ref();
    Ok(RecordStats {
        coder: match kept.coder {
            Coder::Ternary => "ternary",
            Coder::Binary => "binary",
        },
        bits: kept.bits,
        layer_bits: kept.layer_bits,
        sites: prepared.lane.positions.len(),
        one_way,
        wet,
        changes,
        free: kept.free,
        distortion,
        lambda,
        expected_changes,
        expected_distortion,
        balance: balanced.map(|b| b.scores.clone()).unwrap_or_default(),
        kept_round: balanced.map_or(0, |b| b.kept),
    })
}

/// Moves across each magnitude boundary, the change of each class's count, and the shift of
/// the (frequency, class) counts over the rule's sites.
fn flows(
    sites: &Sites,
    before: &[i16],
    after: &[i16],
) -> ([[u64; 3]; BOUNDS], [i64; CLASSES], f64) {
    let mut per_mode = [[[0_u64; 2]; BOUNDS]; BLOCK];
    let mut delta = [0_i64; CLASSES];
    let mut shift = [[0.0_f64; CLASSES]; BLOCK];
    let values: Vec<i32> = sites
        .positions
        .iter()
        .map(|&p| i32::from(before[p as usize]))
        .collect();
    // A frequency is below 64.
    let modes: Vec<u8> = sites
        .positions
        .iter()
        .map(|&p| (p as usize % BLOCK) as u8)
        .collect();
    for (&position, (&q, &mode)) in sites.positions.iter().zip(values.iter().zip(&modes)) {
        let mode = usize::from(mode);
        let v = i32::from(after[position as usize]);
        if q == v {
            continue;
        }
        let (a, b) = (q.unsigned_abs() as usize, v.unsigned_abs() as usize);
        per_mode[mode][a.min(b).min(BOUNDS - 1)][usize::from(b > a)] += 1;
        for (value, sign) in [(q, -1_i32), (v, 1)] {
            delta[class_of(value)] += i64::from(sign);
            shift[mode][class_of(value)] += f64::from(sign);
        }
    }
    let mut out = [[0_u64; 3]; BOUNDS];
    for (b, row) in out.iter_mut().enumerate() {
        let up: u64 = per_mode.iter().map(|f| f[b][1]).sum();
        let down: u64 = per_mode.iter().map(|f| f[b][0]).sum();
        let imbalance: u64 = per_mode.iter().map(|f| f[b][1].abs_diff(f[b][0])).sum();
        *row = [up, down, imbalance];
    }
    (
        out,
        delta,
        shift_score(&shift, &mode_counts(&values, &modes)),
    )
}

/// Whether every message of the plan opens from the new file with the real reader, keys from
/// the seed.
fn reads_back(new: &Cover, plan: &Plan, sizes: &Sizes) -> Result<bool, StegoError> {
    read_back(new, plan, sizes.secret, sizes.decoy)
}

/// Whether the synthetic messages of `plan`, of `secret_bytes` and `decoy_bytes` as a
/// [`Measurement`] reports them, open from `stego` with the real reader: the check of a file
/// saved earlier. `Ok(false)` when they do not, and, before any reading, when the sizes leave out
/// a message the plan writes: none is named, a size is 0, or, with a share above 0, the secret or,
/// in a mode of two messages, the decoy is missing. So a message left unchecked never counts as
/// read. The standard mode has one message whatever the share. Fails only as the reader does: with
/// [`StegoError::Memory`] where the system gives no pages for a message, or
/// [`StegoError::Crypto`] when deriving a key fails.
pub fn read_back(
    stego: &Cover,
    plan: &Plan,
    secret_bytes: usize,
    decoy_bytes: Option<usize>,
) -> Result<bool, StegoError> {
    let two = plan.share > 0.0 && plan.settings.mode != Mode::Standard;
    if (secret_bytes == 0 && (plan.share > 0.0 || decoy_bytes.is_none()))
        || decoy_bytes == Some(0)
        || (two && decoy_bytes.is_none())
    {
        return Ok(false);
    }
    let covers = [stego];
    let opened = |reading: Reading, label: &[u8], bytes: usize| -> Result<bool, StegoError> {
        let expected = content(plan.seed, label, bytes)?;
        Ok(
            matches!(reading, Reading::Complete(found) if found.content().bytes() == expected.bytes()),
        )
    };
    let work = WorkFactor::default();
    let decoy_keys = Keys::from_seed(plan.seed, DECOY);
    let mut all = true;
    if secret_bytes > 0 {
        let secret = if plan.settings.mode == Mode::Nested && decoy_bytes.is_some() {
            read(&covers, work, false, |cover, _| {
                open_inner(
                    cover,
                    &decoy_keys,
                    || Ok(Keys::from_seed(plan.seed, SECRET)),
                    Watching::NONE,
                )
            })?
        } else {
            let keys = Keys::from_seed(plan.seed, SECRET);
            read(&covers, work, false, |cover, _| {
                open_keys(cover, &keys, Watching::NONE)
            })?
        };
        all &= opened(secret, SECRET, secret_bytes)?;
    }
    if let Some(bytes) = decoy_bytes {
        let decoy = read(&covers, work, false, |cover, _| {
            open_keys(cover, &decoy_keys, Watching::NONE)
        })?;
        all &= opened(decoy, DECOY, bytes)?;
    }
    Ok(all)
}

/// The luminance coefficients of `cover` as stego-core reads them, in the selection channel's
/// layout: full blocks only, row by row, 64 per block in natural order, so that a measurement can
/// check another reading of a file against this one.
#[must_use]
pub fn coefficients(cover: &Cover) -> Vec<i16> {
    let frame = cover.jpeg().frame();
    let ((wide, high), stride) = (frame.full_blocks(), frame.components[0].stride);
    let luma = cover.jpeg().luma();
    let mut out = Vec::with_capacity(wide * high * BLOCK);
    for row in 0..high {
        let start = row * stride * BLOCK;
        out.extend_from_slice(&luma[start..start + wide * BLOCK]);
    }
    out
}

/// The steganalyst's selection channel: for a photo as observed and a declared `rate`, the
/// probability that the plan's main record changes each coefficient, by the writer's own costs,
/// rule, tuning and balancing, in a fixed order (the analyst knows no key). Full blocks only, row
/// by row, 64 per block in natural order. Fails with [`StegoError::Tuning`] for a rate that is
/// not a positive number and for a tuning the cost model has no use for,
/// [`StegoError::MessageLong`] for a rate the writer would refuse in this
/// photo, and otherwise, a photo the settings do not write into included, as writing the plan's
/// main record does.
pub fn selection_channel(
    cover: &Cover,
    settings: &Settings,
    rate: f64,
) -> Result<Vec<f32>, StegoError> {
    if !(rate.is_finite() && rate > 0.0) {
        return Err(StegoError::Tuning);
    }
    check_needed(settings.needed, 1)?;
    cover.writable_with(settings)?;
    let rule = settings.rule();
    let (jpeg, luma) = (cover.jpeg(), cover.jpeg().luma());
    let sites = Sites::find(jpeg, luma, rule);
    let bits = record_bits(body_at_least(whole_bits(rate * sites.nonzero_ac as f64))?);
    // A rate the writer would refuse has no map either.
    if bits > crate::hide::limit_bits(cover, luma, &sites, rule)? {
        return Err(StegoError::MessageLong);
    }
    let coder = if settings.mode == Mode::Decoy {
        Coder::Binary
    } else {
        Coder::Ternary
    };
    let run = Run::of(settings, &Unmonitored);
    let request = crate::hide::plan::Request {
        cover,
        luma,
        run: &run,
        rule,
        coder,
        bits,
        wet: None,
        opened: None,
        keep_length: settings.keeps_length(cover),
    };
    let order = Keys::from_seed(0, b"selection channel")
        .layer(Layer::Standard, rule.id())?
        .order(sites.positions.len(), &Meter::idle())?;
    let prepared = crate::hide::plan::prepare(&request, &sites, &order, &Meter::idle())?;
    let costs = &prepared.costs;
    let seen = |j: usize| coded_pair(coder, costs.get(j));
    let lambda = solve_lambda_by(costs.len(), &seen, bits as f64, (1, &Meter::idle()))
        .map_err(|_| StegoError::Coding)?;
    let frame = jpeg.frame();
    let ((wide, high), stride) = (frame.full_blocks(), frame.components[0].stride);
    let mut beta = vec![0_f32; wide * high * BLOCK];
    for (j, &position) in prepared.lane.positions.iter().enumerate() {
        let position = position as usize;
        let [up, down] = move_probabilities(costs.get(j), seen(j), coder, lambda);
        let block = position / BLOCK;
        let cell = ((block / stride) * wide + block % stride) * BLOCK + position % BLOCK;
        if let Some(b) = beta.get_mut(cell) {
            *b = (up + down) as f32;
        }
    }
    Ok(beta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seeded_stream_repeats_and_differs_by_seed_and_label() {
        let draw = |seed, label: &[u8]| {
            let mut bytes = [0; 32];
            Seeded::new(seed, label).fill(&mut bytes).unwrap();
            bytes
        };
        assert_eq!(draw(1, b"a"), draw(1, b"a"));
        assert_ne!(draw(1, b"a"), draw(2, b"a"));
        assert_ne!(draw(1, b"a"), draw(1, b"b"));
    }

    /// The bodies of the plan's records in a photo of `nonzero_ac` coefficients.
    fn record_bodies(
        mode: Mode,
        rate: f64,
        share: f64,
        nonzero_ac: usize,
    ) -> (usize, Option<usize>) {
        let plan = Plan {
            settings: Settings {
                mode,
                ..Settings::default()
            },
            rate,
            share,
            seed: 1,
        };
        let sizes = sizes(&plan, nonzero_ac).unwrap();
        // 4 bytes of a body are its length, 21 the part's header, 2 the content's and 1 its name.
        (sizes.secret + 28, sizes.decoy.map(|bytes| bytes + 28))
    }

    /// 53,280 × 0.03125 = 1,665 bits, a half of them 832.5: the smallest record of 832 bits (a body
    /// of 64 bytes) is below it for both messages, and the next, of 960 (80 bytes), is the first at
    /// or above it.
    #[test]
    fn both_records_of_the_separate_mode_reach_their_share() {
        let bodies = |share, nonzero_ac| record_bodies(Mode::Separate, 0.03125, share, nonzero_ac);
        assert_eq!(bodies(0.5, 53_280), (80, Some(80)));
        // 1,664 bits: exactly the smallest record each; 1,696: 848 each.
        assert_eq!(bodies(0.5, 53_248), (64, Some(64)));
        assert_eq!(bodies(0.5, 54_272), (80, Some(80)));
        // 6,656 bits: a quarter is 1,664, a record of 1,856 (192 bytes), the rest 4,992, one of
        // 5,440 (640 bytes).
        assert_eq!(bodies(0.25, 212_992), (192, Some(640)));
    }

    /// 0.07 × 19,200 is 1,344, the record of a body of 128 bytes, though the nearest `f64` to 0.07
    /// lies above it and so does the product. A rate or a photo that asks for more takes the next
    /// class, of 160 bytes.
    #[test]
    fn a_decimal_rate_that_meets_a_size_class_gives_that_class() {
        let body = |rate, nonzero_ac| record_bodies(Mode::Standard, rate, 0.0, nonzero_ac).0;
        let product = |rate: f64| rate * 19_200.0;
        assert!(product(0.07) > 1_344.0);
        assert_eq!(body(0.07, 19_200), 128);
        assert_eq!(body(0.07, 19_201), 160);
        assert_eq!(body(0.070_000_1, 19_200), 160);
        assert_eq!(whole_bits(0.0), 0);
        assert_eq!(whole_bits(0.25), 1);
        assert_eq!(whole_bits(1_344.0), 1_344);
        assert_eq!(whole_bits(1_344.000_001), 1_345);
        assert_eq!(whole_bits(1_343.999_999), 1_344);
    }

    #[test]
    fn a_plan_s_records_never_fall_below_its_rate() {
        let settings = Settings::default();
        for rate in [0.01, 0.05, 0.2] {
            let plan = Plan {
                settings,
                rate,
                share: 0.0,
                seed: 1,
            };
            let sizes = sizes(&plan, 100_000).unwrap();
            let body = bodies().find(|&b| data_for(b) == sizes.secret).unwrap();
            assert!(record_bits(body) as f64 >= rate * 100_000.0);
        }
    }
}
