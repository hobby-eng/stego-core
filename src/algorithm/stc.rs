//! Syndrome-trellis codes (Filler, Judas, Fridrich, TIFS 2011). The binary coder hides bits in the
//! parities of cover elements at minimum cost. The ternary coder makes ±1 changes by embedding
//! first into the second bit and then into the last one (Algorithm 1 of the paper); the other order
//! fails on mostly wet covers.

use crate::algorithm::model::Costs;
use crate::progress::{Meter, Stopped};

/// Constraint height of the trellis.
pub const HEIGHT: usize = 10;
/// Message bits per trellis segment in the current product format.
pub const SEGMENT_BITS: usize = 1024;

/// The two numbers of a trellis code that a writer and its reader must share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Code {
    /// Constraint height of the trellis, from 1 to 16.
    pub height: usize,
    /// Message bits per trellis segment, at least 1.
    pub segment: usize,
}

impl Code {
    /// The product's code, the only one its reader knows.
    pub(crate) const PRODUCT: Self = Self::of_segment(SEGMENT_BITS);

    /// The product's height with segments of `segment` bits.
    const fn of_segment(segment: usize) -> Self {
        Self {
            height: HEIGHT,
            segment,
        }
    }
}

/// Relative sizes of the first layer tried in turn when a layer cannot be embedded.
const SPLITS: [f64; 7] = [1.0, 1.02, 0.98, 1.05, 0.95, 1.1, 0.9];

/// Why the coder could not embed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StcError {
    /// More message bits than the cover can carry.
    Capacity,
    /// No assignment of the changeable elements produces the message (too many wet elements).
    Infeasible,
    /// Inputs have mismatched lengths, a zero segment, or invalid costs.
    Input,
    /// The host asked the job to stop.
    Stopped,
}

impl std::fmt::Display for StcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Capacity => "the message has more bits than the elements can carry",
            Self::Infeasible => "too few elements may change to carry the message",
            Self::Input => "the coder's inputs do not fit each other or are out of range",
            Self::Stopped => "the job was stopped",
        })
    }
}

impl std::error::Error for StcError {}

/// Deterministic matrix columns of a height from 1 to 32, for research runs (a height outside it
/// is taken as the nearest). The product derives them from the record key.
pub fn columns(count: usize, height: usize, seed: u64) -> Vec<u32> {
    (0..count)
        .map(|index| column(seed, height, index))
        .collect()
}

/// Column `index` of [`columns`], computed on its own so that the coder holds no list of them.
pub(crate) fn column(seed: u64, height: usize, index: usize) -> u32 {
    // SplitMix64 after `index + 1` steps of its counter.
    let step = 0x9e37_79b9_7f4a_7c15_u64;
    let mut z = (seed ^ step).wrapping_add((index as u64).wrapping_add(1).wrapping_mul(step));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    let height = height.clamp(1, 32) as u32;
    let mask = u32::MAX >> (32 - height);
    ((z as u32) & mask) | 1 | (1 << (height - 1))
}

/// One past the last column of message bit `k` when `n` columns carry `m` bits.
fn bit_end(k: usize, n: usize, m: usize) -> usize {
    ((k as u128 + 1) * n as u128 / m as u128) as usize
}

/// Embeds `message` into the parities `cover` (0 or 1 each) at minimum total `costs`.
///
/// `f64::INFINITY` marks an element that must keep its parity; negative costs are allowed.
/// Returns the stego parities. Fails with [`StcError::Input`] for costs of another length than
/// `cover`, fewer columns than cover elements, a NaN cost, a zero segment or a height outside 1
/// to 16, [`StcError::Capacity`] when the message has more bits than the cover elements, and
/// [`StcError::Infeasible`] when the elements that must keep their parity leave no way to carry
/// it.
pub fn binary_embed(
    cover: &[u8],
    costs: &[f64],
    message: &[u8],
    columns: &[u32],
    height: usize,
    segment: usize,
) -> Result<Vec<u8>, StcError> {
    binary_embed_with(cover, costs, message, columns, height, segment, 1)
}

/// [`binary_embed`] with the segments solved on up to `workers` threads, a number the host
/// chooses (1 runs everything in the calling thread). The output does not depend on it. Fails
/// as [`binary_embed`] does.
pub fn binary_embed_with(
    cover: &[u8],
    costs: &[f64],
    message: &[u8],
    columns: &[u32],
    height: usize,
    segment: usize,
    workers: usize,
) -> Result<Vec<u8>, StcError> {
    if cover.len() != costs.len() || columns.len() < cover.len() || costs.iter().any(|c| c.is_nan())
    {
        return Err(StcError::Input);
    }
    binary_embed_by(
        cover,
        &|i| costs[i],
        message,
        &|i| columns[i],
        (height, segment, workers),
        &Meter::idle(),
    )
}

/// [`binary_embed_with`] with each element's cost and column computed when the trellis needs
/// them, so that neither is held as a list, and the trellis's columns counted on `meter`, both
/// passes. `cost` must never be NaN.
pub(crate) fn binary_embed_by(
    cover: &[u8],
    cost: &(dyn Fn(usize) -> f64 + Sync),
    message: &[u8],
    column: &(dyn Fn(usize) -> u32 + Sync),
    (height, segment, workers): (usize, usize, usize),
    meter: &Meter<'_>,
) -> Result<Vec<u8>, StcError> {
    let (n, m) = (cover.len(), message.len());
    if !(1..=16).contains(&height) || segment == 0 {
        return Err(StcError::Input);
    }
    if m > n {
        return Err(StcError::Capacity);
    }
    // Each segment is a trellis of its own: the bits it carries and the columns they own.
    let mut jobs = Vec::new();
    let mut first = 0;
    for bits in message.chunks(segment) {
        let start = if first == 0 {
            0
        } else {
            bit_end(first - 1, n, m)
        };
        let ends: Vec<usize> = (first..first + bits.len())
            .map(|k| bit_end(k, n, m) - start)
            .collect();
        let span = start..start + ends.last().copied().unwrap_or(0);
        jobs.push((span, bits, ends));
        first += bits.len();
    }
    let solve = |(span, bits, ends): &(std::ops::Range<usize>, &[u8], Vec<usize>)| {
        let start = span.start;
        viterbi(
            &cover[span.clone()],
            &|j| cost(start + j),
            (bits, ends),
            &|j| column(start + j),
            height,
            meter,
        )
    };
    let chosen = run_segments(&jobs, &solve, workers)?;
    let mut stego = cover.to_vec();
    for ((span, _, _), part) in jobs.iter().zip(chosen) {
        stego[span.clone()].copy_from_slice(&part);
    }
    Ok(stego)
}

/// Solves the segments, on every core where the platform has threads. Each result depends only
/// on its own segment, so the order of work never changes the output.
fn run_segments<J: Sync>(
    jobs: &[J],
    solve: &(dyn Fn(&J) -> Result<Vec<u8>, StcError> + Sync),
    workers: usize,
) -> Result<Vec<Vec<u8>>, StcError> {
    parallel_map(jobs, solve, workers).into_iter().collect()
}

/// `f` of every job, in the jobs' order, on up to `workers` threads the host allows. A thread
/// the system refuses leaves its jobs to the calling thread, so a refusal only slows the work.
/// The jobs see the coder's seed, which comes from a key, and call the monitor: in a strict job
/// each thread works on a protected stack, and where the system gives none, the job's own
/// thread does its jobs.
#[cfg(not(target_arch = "wasm32"))]
#[allow(
    clippy::disallowed_methods,
    reason = "the one place that starts threads, as many as the host allows"
)]
fn parallel_map<J: Sync, R: Send>(
    jobs: &[J],
    f: &(dyn Fn(&J) -> R + Sync),
    workers: usize,
) -> Vec<R> {
    if workers < 2 || jobs.len() < 2 {
        return jobs.iter().map(f).collect();
    }
    let per = jobs.len().div_ceil(workers.min(jobs.len()));
    // What the strict work on this thread requires, this crate's or a host's own, read here for
    // the threads it starts, which secret-protection-core leaves to their starter.
    let required = crate::protect::strict_required();
    let strict = (!required.is_empty()).then_some(required.as_slice());
    std::thread::scope(|scope| {
        let spawned: Vec<_> = jobs
            .chunks(per)
            .map(|chunk| {
                let work = move || chunk.iter().map(f).collect::<Vec<R>>();
                let job = move || {
                    if let Some(required) = strict {
                        return crate::strict::helper(required, work);
                    }
                    // The system may keep a finished thread's stack for the next thread: it is
                    // overwritten first.
                    (Some(Ok(crate::protect::with_cleared_stack(work))), None)
                };
                // A test refuses the threads it names, as a system may.
                #[cfg(test)]
                if tests::refuses_thread() {
                    return (chunk, None);
                }
                (
                    chunk,
                    std::thread::Builder::new().spawn_scoped(scope, job).ok(),
                )
            })
            .collect();
        // Each worker in turn is joined, the refusals it met noted, or its jobs run here where the
        // system gave it no thread or no protected stack, a panic kept; then the first panic in
        // job order, this module's or the host monitor's, is passed on unchanged. A worker refused
        // a page gives back nothing, as strict work does: its answer is settled and its panic, if
        // any, lost to it, and its jobs run here only to the first checkpoint, which stops them.
        let mut failed = false;
        let done: Vec<_> = spawned
            .into_iter()
            .map(|(chunk, handle)| {
                let joined = handle.map(|h| h.join());
                if let Some(Ok((_, refusal))) = &joined {
                    crate::strict::note_refusal(*refusal);
                }
                let results = match joined {
                    Some(Ok((Some(results), _))) => results,
                    Some(Err(panic)) => Err(panic),
                    // After a panic, which is passed on, a refused thread's jobs need not run.
                    Some(Ok((None, _))) | None if failed => Ok(Vec::new()),
                    Some(Ok((None, _))) | None => {
                        let here = || chunk.iter().map(f).collect::<Vec<R>>();
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(here))
                    }
                };
                failed |= results.is_err();
                results
            })
            .collect();
        done.into_iter()
            .flat_map(|results| results.unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
            .collect()
    })
}

/// `f` of every job, one after another: a browser module has no threads.
#[cfg(target_arch = "wasm32")]
fn parallel_map<J: Sync, R: Send>(
    jobs: &[J],
    f: &(dyn Fn(&J) -> R + Sync),
    _workers: usize,
) -> Vec<R> {
    jobs.iter().map(f).collect()
}

/// Elements summed by one worker; fixed, so that the sum is the same on every machine.
const SUM_CHUNK: usize = 1 << 16;

/// `Σ part(i)` over `0..n`, summed per fixed chunk and then chunk by chunk in order: the same
/// number however many cores run it. Each chunk first asks `meter` whether to stop.
fn chunked_sum(
    n: usize,
    part: &(dyn Fn(usize) -> f64 + Sync),
    (workers, meter): (usize, &Meter<'_>),
) -> Result<f64, Stopped> {
    let chunks: Vec<std::ops::Range<usize>> = (0..n.div_ceil(SUM_CHUNK))
        .map(|c| c * SUM_CHUNK..((c + 1) * SUM_CHUNK).min(n))
        .collect();
    let sums: Vec<f64> = parallel_map(
        &chunks,
        &|range: &std::ops::Range<usize>| {
            meter.check()?;
            Ok(range.clone().map(part).sum::<f64>())
        },
        workers,
    )
    .into_iter()
    .collect::<Result<_, Stopped>>()?;
    Ok(sums.iter().sum())
}

/// Elements a long pass works through between two checks for a stop.
pub(crate) const STOP_CHECK: usize = 1 << 20;

/// Columns between two stored cost vectors of the trellis.
const CHECKPOINT: usize = 4096;

/// One column of the trellis: every state's cheapest way in, with or without this column, and
/// which one won when `decisions` is given.
fn step(
    cost: &mut Vec<f64>,
    next: &mut Vec<f64>,
    (x, rho, column): (u8, f64, u32),
    decisions: Option<&mut [u64]>,
) {
    let states = cost.len();
    let column = column as usize & (states - 1);
    // y = 0 keeps the state, y = 1 adds the column; either pays rho when it differs from x.
    let (pay_zero, pay_one) = if x & 1 == 1 { (rho, 0.0) } else { (0.0, rho) };
    let mut decisions = decisions;
    for (index, chunk) in next.chunks_mut(64).enumerate() {
        let mut packed = 0_u64;
        for (offset, slot) in chunk.iter_mut().enumerate() {
            let t = index * 64 + offset;
            let zero = cost[t] + pay_zero;
            let one = cost[t ^ column] + pay_one;
            let take = one < zero;
            *slot = if take { one } else { zero };
            packed |= u64::from(take) << offset;
        }
        if let Some(words) = decisions.as_deref_mut() {
            words[index] = packed;
        }
    }
    std::mem::swap(cost, next);
}

/// The end of message bit `bit`: only the states whose low bit is that bit go on, shifted.
fn shift(cost: &mut Vec<f64>, next: &mut Vec<f64>, bit: u8) {
    let states = cost.len();
    let parity = usize::from(bit & 1);
    for t in 0..states / 2 {
        next[t] = cost[(t << 1) | parity];
    }
    next[states / 2..].fill(f64::INFINITY);
    std::mem::swap(cost, next);
}

/// Minimum-cost parities for one segment; `ends[k]` is one past the last column of bit `k`, and
/// `price` and `column` give each element's cost and column. The forward pass keeps the cost
/// vector every [`CHECKPOINT`] columns; the way back recomputes one block of decisions at a time
/// from its checkpoint, with the same arithmetic, so it finds the same path in about two bytes
/// per column. Both passes count their columns on `meter`.
fn viterbi(
    cover: &[u8],
    price: &dyn Fn(usize) -> f64,
    (bits, ends): (&[u8], &[usize]),
    column: &dyn Fn(usize) -> u32,
    height: usize,
    meter: &Meter<'_>,
) -> Result<Vec<u8>, StcError> {
    let states = 1_usize << height;
    let words = states.div_ceil(64);
    let len = cover.len();
    let mut cost = vec![f64::INFINITY; states];
    cost[0] = 0.0;
    let mut next = vec![f64::INFINITY; states];
    let mut checkpoints: Vec<(Vec<f64>, usize)> = Vec::with_capacity(len.div_ceil(CHECKPOINT));
    let mut bit = 0;
    for (j, &x) in cover.iter().enumerate() {
        if j % CHECKPOINT == 0 {
            checkpoints.push((cost.clone(), bit));
            meter.add(CHECKPOINT.min(len - j) as u64)?;
        }
        step(&mut cost, &mut next, (x, price(j), column(j)), None);
        if bit < ends.len() && j + 1 == ends[bit] {
            shift(&mut cost, &mut next, bits[bit]);
            bit += 1;
        }
    }
    let (mut state, best) =
        cost.iter().enumerate().fold(
            (0, f64::INFINITY),
            |acc, (t, &c)| if c < acc.1 { (t, c) } else { acc },
        );
    if !best.is_finite() {
        return Err(StcError::Infeasible);
    }
    let mut out = vec![0_u8; len];
    let mut decisions = vec![0_u64; CHECKPOINT.min(len) * words];
    let mut back = bits.len();
    for (block, (saved, saved_bit)) in checkpoints.iter().enumerate().rev() {
        let start = block * CHECKPOINT;
        let end = (start + CHECKPOINT).min(len);
        meter.add((end - start) as u64)?;
        let (mut c, mut b) = (saved.clone(), *saved_bit);
        for j in start..end {
            let row = &mut decisions[(j - start) * words..][..words];
            step(
                &mut c,
                &mut next,
                (cover[j], price(j), column(j)),
                Some(row),
            );
            if b < ends.len() && j + 1 == ends[b] {
                shift(&mut c, &mut next, bits[b]);
                b += 1;
            }
        }
        // `decisions` stores whether y = 1 was chosen on the best way into each state.
        for j in (start..end).rev() {
            if back > 0 && j + 1 == ends[back - 1] {
                back -= 1;
                state = (state << 1) | usize::from(bits[back] & 1);
            }
            let took = (decisions[(j - start) * words + state / 64] >> (state % 64)) & 1 == 1;
            out[j] = u8::from(took);
            if took {
                state ^= column(j) as usize & (states - 1);
            }
        }
    }
    Ok(out)
}

/// Reads `length` message bits from stego parities. The reader must use the same `length`,
/// `segment` and number of elements as the writer; with fewer `columns` than elements it reads
/// nothing, and a height outside 1 to 32 is taken as the nearest.
pub fn binary_extract(
    stego: &[u8],
    length: usize,
    columns: &[u32],
    height: usize,
    segment: usize,
) -> Vec<u8> {
    let n = stego.len();
    if columns.len() < n {
        return Vec::new();
    }
    let mask = u32::MAX >> (32 - height.clamp(1, 32) as u32);
    let segment = segment.max(1);
    let mut message = Vec::with_capacity(length.min(n));
    let mut state = 0_usize;
    let mut start = 0;
    for k in 0..length.min(n) {
        if k % segment == 0 {
            state = 0;
        }
        let end = bit_end(k, n, length);
        for j in start..end {
            if stego[j] & 1 == 1 {
                state ^= (columns[j] & mask) as usize;
            }
        }
        message.push((state & 1) as u8);
        state >>= 1;
        start = end;
    }
    message
}

/// XOR prefixes of the columns of the odd elements: `prefix[j]` is the XOR of
/// `columns[i] & mask` over every `i < j` whose `bits[i]` is odd. One pass serves every message
/// length that [`prefix_extract`] then reads.
#[must_use]
pub fn column_prefix(bits: &[u8], columns: &[u32], height: usize) -> Vec<u16> {
    // An idle meter never stops.
    column_prefix_by(
        bits.len().min(columns.len()),
        &|i| bits[i],
        &|i| columns[i],
        (height, &Meter::idle()),
    )
    .unwrap_or_default()
}

/// [`column_prefix`] of `count` elements whose bits and columns are computed when needed, so
/// that the reader holds neither list; fails when the host asks `meter` to stop.
pub(crate) fn column_prefix_by(
    count: usize,
    bit: &dyn Fn(usize) -> u8,
    column: &dyn Fn(usize) -> u32,
    (height, meter): (usize, &Meter<'_>),
) -> Result<Vec<u16>, Stopped> {
    // Heights stop at 16 (the trellis refuses more), which a u16 prefix holds.
    let height = height.clamp(1, 16);
    // Heights stop at 16, so a masked column fits `u16`.
    let mask = ((1_u32 << height) - 1) as u16;
    let mut prefix = Vec::with_capacity(count + 1);
    let mut state = 0_u16;
    prefix.push(state);
    for i in 0..count {
        if i % STOP_CHECK == 0 {
            meter.check()?;
        }
        if bit(i) & 1 == 1 {
            state ^= column(i) as u16 & mask;
        }
        prefix.push(state);
    }
    Ok(prefix)
}

/// [`binary_extract`] from the XOR prefixes of [`column_prefix`]: bit `k` is the XOR, over the
/// `height` bits before it in its segment, of bit `k − k'` of the XOR of bit `k'`'s columns. Costs
/// `O(length · height)` instead of a pass over every element; gives the same bits.
#[must_use]
pub fn prefix_extract(prefix: &[u16], length: usize, height: usize, segment: usize) -> Vec<u8> {
    let height = height.clamp(1, 16);
    let n = prefix.len().saturating_sub(1);
    let segment = segment.max(1);
    let count = length.min(n);
    if count == 0 {
        return Vec::new();
    }
    // The XOR of each bit's columns, its column range found step by step: bit k ends at
    // ⌊(k + 1) n / length⌋ = (k + 1) q + ⌊(k + 1) r / length⌋ with q, r = n / length, n mod length.
    let (quotient, remainder) = (n / length, n % length);
    let mut spans = Vec::with_capacity(count);
    let (mut start, mut extra, mut carried) = (0, 0, 0);
    for k in 0..count {
        carried += remainder;
        if carried >= length {
            carried -= length;
            extra += 1;
        }
        let end = (k + 1) * quotient + extra;
        spans.push(prefix[end] ^ prefix[start]);
        start = end;
    }
    (0..count)
        .map(|k| {
            let reach = (k % segment + 1).min(height);
            let bit = (0..reach).fold(0_u16, |acc, d| acc ^ ((spans[k - d] >> d) & 1));
            // A single bit.
            bit as u8
        })
        .collect()
}

/// Least significant bit of a coefficient value, for negative values too.
pub fn lsb(value: i32) -> u8 {
    value.rem_euclid(2) as u8
}

/// Second bit of a coefficient value: `⌊value / 2⌋ mod 2`.
pub fn second_bit(value: i32) -> u8 {
    value.div_euclid(2).rem_euclid(2) as u8
}

/// Result of a ternary embedding.
#[derive(Clone, Debug)]
pub struct Ternary {
    /// Stego values, one per cover element.
    pub stego: Vec<i32>,
    /// Message bits in the second-bit layer and in the LSB layer. A reader needs both.
    pub layer_bits: [usize; 2],
    /// Number of changed elements.
    pub changes: usize,
    /// Sum of the costs of the actual changes.
    pub distortion: f64,
    /// Lagrange multiplier of the optimal change distribution that set the layer split.
    pub lambda: f64,
}

/// The direction (+1 or −1) that changes the second bit of `x`.
const fn toward(x: i32) -> i32 {
    if x.rem_euclid(2) == 0 { -1 } else { 1 }
}

/// The cost of the change that keeps the second bit of `x` and flips its LSB.
const fn away_cost(x: i32, plus: f64, minus: f64) -> f64 {
    if toward(x) == 1 { minus } else { plus }
}

/// The flip probability of the second bit of `x` at multiplier `lambda`.
fn second_probability(x: i32, (plus, minus): (f64, f64), lambda: f64) -> f64 {
    let [up, down] = change_probabilities(lambda, plus, minus);
    if toward(x) == 1 { up } else { down }
}

/// The cost of flipping the second bit of `x`: `ln((1 − q)/q)`, `q` its flip probability.
fn second_cost(x: i32, (plus, minus): (f64, f64), lambda: f64) -> f64 {
    let (rho_toward, rho_away) = if toward(x) == 1 {
        (plus, minus)
    } else {
        (minus, plus)
    };
    // ln((1 − q)/q) with q = e^{−λρt} / (1 + e^{−λρt} + e^{−λρa}) equals λρt + ln(1 + e^{−λρa}).
    let away = if rho_away.is_finite() {
        (-lambda * rho_away).exp()
    } else {
        0.0
    };
    lambda * rho_toward + away.ln_1p()
}

/// Whether a cost is NaN or negative, which the ternary coder refuses.
fn invalid(costs: &Costs) -> bool {
    costs
        .iter()
        .any(|(plus, minus)| plus.is_nan() || plus < 0.0 || minus.is_nan() || minus < 0.0)
}

/// Embeds `message` (one bit per byte) with ±1 changes of `cover` values at minimum cost.
///
/// `costs.plus(i)` and `costs.minus(i)` are the costs of `cover[i] + 1` and `cover[i] − 1`;
/// `f64::INFINITY` forbids a direction. Columns are generated from `seed`. Fails with
/// [`StcError::Input`] for costs of another length than `cover`, a zero segment or invalid
/// costs, [`StcError::Capacity`] when the message needs more bits than the cover carries, and
/// [`StcError::Infeasible`] when the forbidden directions leave no way to carry it.
pub fn ternary_embed(
    cover: &[i32],
    costs: &Costs,
    message: &[u8],
    seed: u64,
    segment: usize,
) -> Result<Ternary, StcError> {
    if costs.len() != cover.len() || segment == 0 || invalid(costs) {
        return Err(StcError::Input);
    }
    if message.is_empty() {
        return Ok(Ternary {
            stego: cover.to_vec(),
            layer_bits: [0, 0],
            changes: 0,
            distortion: 0.0,
            lambda: 0.0,
        });
    }
    let lambda = solve_lambda(costs, message.len() as f64)?;
    let expected: f64 = cover
        .iter()
        .zip(costs.iter())
        .map(|(&x, cost)| entropy2(second_probability(x, cost, lambda)))
        .sum();
    let mut last = StcError::Infeasible;
    for share in SPLITS {
        let first = ((expected * share).round() as usize).min(message.len());
        match layered(
            cover,
            costs,
            lambda,
            message,
            (first, seed, Code::of_segment(segment)),
            (1, &Meter::idle()),
        ) {
            Ok(result) => return Ok(result),
            Err(StcError::Infeasible) => last = StcError::Infeasible,
            Err(other) => last = other,
        }
    }
    Err(last)
}

/// Ternary embedding with a layer split the reader can compute without the sender: `first`
/// message bits go into the second-bit layer and the rest into the LSB layer. Unlike
/// [`ternary_embed`], it never tries another split, so a split that does not fit is refused.
pub fn ternary_embed_split(
    cover: &[i32],
    costs: &Costs,
    message: &[u8],
    seed: u64,
    segment: usize,
    first: usize,
) -> Result<Ternary, StcError> {
    ternary_embed_split_with(cover, costs, message, seed, (segment, first), 1)
}

/// [`ternary_embed_split`] on up to `workers` threads the host allows; `(segment, first)` as
/// there. The output does not depend on the number of threads. Fails as [`ternary_embed`] does.
pub fn ternary_embed_split_with(
    cover: &[i32],
    costs: &Costs,
    message: &[u8],
    seed: u64,
    (segment, first): (usize, usize),
    workers: usize,
) -> Result<Ternary, StcError> {
    ternary_embed_split_by(
        cover,
        costs,
        message,
        (seed, Code::of_segment(segment), first),
        (workers, &Meter::idle()),
    )
}

/// [`ternary_embed_split_with`] with the trellis's columns counted on `meter`: both layers, both
/// passes, `4 n` in all.
pub(crate) fn ternary_embed_split_by(
    cover: &[i32],
    costs: &Costs,
    message: &[u8],
    (seed, code, first): (u64, Code, usize),
    (workers, meter): (usize, &Meter<'_>),
) -> Result<Ternary, StcError> {
    if costs.len() != cover.len() || code.segment == 0 || first > message.len() || invalid(costs) {
        return Err(StcError::Input);
    }
    let bits = message.len() as f64;
    let lambda = solve_lambda_by(costs.len(), &|i| costs.get(i), bits, (workers, meter))?;
    layered(
        cover,
        costs,
        lambda,
        message,
        (first, seed, code),
        (workers, meter),
    )
}

/// One attempt: `first` bits into the second-bit layer, the rest into the LSB layer. Each
/// layer's costs and columns are computed as the trellis reaches them, never held as lists.
fn layered(
    cover: &[i32],
    costs: &Costs,
    lambda: f64,
    message: &[u8],
    (first, seed, Code { height, segment }): (usize, u64, Code),
    (workers, meter): (usize, &Meter<'_>),
) -> Result<Ternary, StcError> {
    let n = cover.len();
    let seconds: Vec<u8> = cover.iter().map(|&x| second_bit(x)).collect();
    let chosen = binary_embed_by(
        &seconds,
        &|i| second_cost(cover[i], costs.get(i), lambda),
        &message[..first],
        &|i| column(seed ^ 2, height, i),
        (height, segment, workers),
        meter,
    )?;
    // Where the second bit flipped, the value is x + toward and its LSB is fixed.
    let flipped = |i: usize| chosen[i] != seconds[i];
    let parities: Vec<u8> = (0..n)
        .map(|i| lsb(cover[i]) ^ u8::from(flipped(i)))
        .collect();
    let parities_out = binary_embed_by(
        &parities,
        &|i| {
            if flipped(i) {
                f64::INFINITY
            } else {
                let (plus, minus) = costs.get(i);
                away_cost(cover[i], plus, minus)
            }
        },
        &message[first..],
        &|i| column(seed ^ 1, height, i),
        (height, segment, workers),
        meter,
    )?;
    let stego: Vec<i32> = (0..n)
        .map(|i| {
            if chosen[i] != seconds[i] {
                cover[i] + toward(cover[i])
            } else if parities_out[i] != parities[i] {
                cover[i] - toward(cover[i])
            } else {
                cover[i]
            }
        })
        .collect();
    let mut changes = 0;
    let mut distortion = 0.0;
    for (i, (s, c)) in stego.iter().zip(cover).enumerate() {
        match s - c {
            1 => distortion += costs.plus(i),
            -1 => distortion += costs.minus(i),
            _ => continue,
        }
        changes += 1;
    }
    Ok(Ternary {
        stego,
        layer_bits: [first, message.len() - first],
        changes,
        distortion,
        lambda,
    })
}

/// Reads a ternary message given the layer split.
pub fn ternary_extract(
    stego: &[i32],
    layer_bits: [usize; 2],
    seed: u64,
    segment: usize,
) -> Vec<u8> {
    let n = stego.len();
    let seconds: Vec<u8> = stego.iter().map(|&y| second_bit(y)).collect();
    let parities: Vec<u8> = stego.iter().map(|&y| lsb(y)).collect();
    let mut message = binary_extract(
        &seconds,
        layer_bits[0],
        &columns(n, HEIGHT, seed ^ 2),
        HEIGHT,
        segment,
    );
    message.extend(binary_extract(
        &parities,
        layer_bits[1],
        &columns(n, HEIGHT, seed ^ 1),
        HEIGHT,
        segment,
    ));
    message
}

/// Optimal per-direction change probabilities `[P(+1), P(−1)]` at multiplier `lambda`.
pub fn change_probabilities(lambda: f64, plus: f64, minus: f64) -> [f64; 2] {
    let up = if plus.is_finite() {
        (-lambda * plus).exp()
    } else {
        0.0
    };
    let down = if minus.is_finite() {
        (-lambda * minus).exp()
    } else {
        0.0
    };
    let total = 1.0 + up + down;
    [up / total, down / total]
}

/// Ternary entropy in bits of an element with the given direction probabilities.
fn entropy3([up, down]: [f64; 2]) -> f64 {
    let stay = 1.0 - up - down;
    [up, down, stay]
        .iter()
        .filter(|p| **p > 0.0)
        .map(|p| -p * p.log2())
        .sum()
}

/// Binary entropy in bits.
fn entropy2(p: f64) -> f64 {
    if p <= 0.0 || p >= 1.0 {
        0.0
    } else {
        -p * p.log2() - (1.0 - p) * (1.0 - p).log2()
    }
}

/// Finds λ near `guess` to relative precision `tolerance` (a cheaper search for repeated solves
/// over slowly changing costs); falls back to [`solve_lambda`] when `guess` is not usable. Fails
/// with [`StcError::Capacity`] when no λ carries `bits` bits: more than the changeable elements
/// can carry.
pub fn solve_lambda_near(
    costs: &Costs,
    bits: f64,
    guess: f64,
    tolerance: f64,
) -> Result<f64, StcError> {
    if !(guess.is_finite() && guess > 0.0) {
        return solve_lambda(costs, bits);
    }
    let payload = |lambda: f64| -> f64 {
        costs
            .iter()
            .map(|(p, m)| entropy3(change_probabilities(lambda, p, m)))
            .sum()
    };
    let (mut low, mut high) = (guess, guess);
    while payload(low) <= bits {
        low *= 0.5;
        if low < 1e-300 {
            return Err(StcError::Capacity);
        }
    }
    while payload(high) > bits {
        high *= 2.0;
        if high > 1e300 {
            return Err(StcError::Capacity);
        }
    }
    while high - low > high * tolerance {
        let mid = 0.5 * (low + high);
        if payload(mid) > bits {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(high)
}

/// Finds λ so that the optimal change distribution carries `bits` bits. Fails with
/// [`StcError::Capacity`] when no λ carries them: more bits than the changeable elements can
/// carry.
pub fn solve_lambda(costs: &Costs, bits: f64) -> Result<f64, StcError> {
    solve_lambda_with(costs, bits, 1)
}

/// [`solve_lambda`] with the sums on up to `workers` threads; the result does not depend on it.
/// Fails as [`solve_lambda`] does.
pub fn solve_lambda_with(costs: &Costs, bits: f64, workers: usize) -> Result<f64, StcError> {
    solve_lambda_by(
        costs.len(),
        &|i| costs.get(i),
        bits,
        (workers, &Meter::idle()),
    )
}

/// [`solve_lambda_with`] over `n` elements whose costs of `+1` and `-1` `cost` gives when asked,
/// so that no list of them is held; each chunk of a pass over them asks `meter` whether to stop.
pub(crate) fn solve_lambda_by(
    n: usize,
    cost: &(dyn Fn(usize) -> (f64, f64) + Sync),
    bits: f64,
    (workers, meter): (usize, &Meter<'_>),
) -> Result<f64, StcError> {
    let payload = |lambda: f64| -> Result<f64, Stopped> {
        chunked_sum(
            n,
            &|i| {
                let (plus, minus) = cost(i);
                entropy3(change_probabilities(lambda, plus, minus))
            },
            (workers, meter),
        )
    };
    if payload(0.0)? <= bits {
        return Err(StcError::Capacity);
    }
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    while payload(high)? > bits {
        high *= 2.0;
        if high > 1e300 {
            return Err(StcError::Capacity);
        }
    }
    for _ in 0..200 {
        let mid = 0.5 * (low + high);
        if payload(mid)? > bits {
            low = mid;
        } else {
            high = mid;
        }
        // λ only weighs the costs against each other, and the reader never needs it.
        if high - low <= high * 1e-9 {
            break;
        }
    }
    Ok(high)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
mod tests {
    use super::*;
    use crate::algorithm::model::Permitted;

    /// A refusal that a thread of a strict job meets on its own protected stack is the job's
    /// answer, whichever worker panics and in which order; the panic reaches the host as it was.
    #[cfg(unix)]
    #[test]
    fn a_workers_refusal_reaches_the_strict_call() {
        use crate::StegoError;
        use crate::protect::Guarantee;
        use crate::strict::tests::{room_to_lock, simulate};
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        if !room_to_lock() {
            return;
        }
        let refused = Err(StegoError::NotGuaranteed(Guarantee::Locked));
        let jobs = [0_u8; 4];
        let refuse = |_: &u8| simulate(Some(0), || crate::strict::zeroed_for_reading(8).is_ok()).0;
        let answer = crate::strict::strict(|| Ok(parallel_map(&jobs, &refuse, 2)));
        assert_eq!(answer.map(|_| ()), refused);
        // Worker `refusing` was refused a page and worker `failing` panics, the one before the
        // other or both the same: a host that catches the panic gets it as it was, and the
        // refusal from the strict call.
        for (refusing, failing) in [(0_u8, 1_u8), (1, 0), (0, 0)] {
            // Another test's locked stacks may leave the helper none; then its chunk runs on the
            // job's thread, which shows nothing, and the case runs again.
            let helped = AtomicBool::new(false);
            for _ in 0..20 {
                let answer = crate::strict::strict(|| {
                    let main = std::thread::current().id();
                    let either = |job: &u8| {
                        if *job == refusing {
                            helped.store(std::thread::current().id() != main, Relaxed);
                            simulate(Some(0), || crate::strict::zeroed_for_reading(8).is_ok());
                        }
                        if *job == failing {
                            std::panic::resume_unwind(Box::new("a worker that fails"));
                        }
                        true
                    };
                    let caught = std::panic::catch_unwind(|| parallel_map(&[0_u8, 1], &either, 2));
                    let panic = caught.unwrap_err();
                    assert_eq!(panic.downcast_ref::<&str>(), Some(&"a worker that fails"));
                    Ok("the host's own answer")
                });
                if helped.load(Relaxed) {
                    let answer = answer.map(|_| ());
                    assert_eq!(
                        answer, refused,
                        "worker {refusing} refused, worker {failing} failed"
                    );
                    break;
                }
            }
            assert!(helped.load(Relaxed), "no run had a helper thread");
        }
    }

    /// A page that secret-protection-core itself refuses on a thread of a strict job, past the
    /// lock limit and with no test's simulation, is the job's answer. The page is asked for only
    /// off the job's thread, so the chunk that then runs there is not refused: the answer can come
    /// only from the helper.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_workers_real_refusal_is_the_answer() {
        use crate::StegoError;
        use crate::protect::Guarantee;
        use crate::strict::tests::past_the_lock_limit;
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        let Some(past) = past_the_lock_limit() else {
            return;
        };
        let helped = AtomicBool::new(false);
        for _ in 0..20 {
            let answer = crate::strict::strict(|| {
                let main = std::thread::current().id();
                let take = |job: &u8| {
                    if *job == 1 && std::thread::current().id() != main {
                        helped.store(true, Relaxed);
                        return crate::strict::zeroed(past).is_ok();
                    }
                    true
                };
                Ok(parallel_map(&[0_u8, 1], &take, 2))
            });
            // Another test's locked stacks may leave the helper none; then the case runs again.
            if helped.load(Relaxed) {
                assert_eq!(
                    answer.map(|_| ()),
                    Err(StegoError::NotGuaranteed(Guarantee::Locked))
                );
                return;
            }
        }
        panic!("no run had a helper thread");
    }

    #[cfg(not(target_arch = "wasm32"))]
    thread_local! {
        /// The threads the next `parallel_map` on this thread is refused, a bit for each in turn.
        #[cfg_attr(
            target_os = "android",
            allow(
                clippy::missing_const_for_thread_local,
                reason = "on Android std expands this const initializer into its lazy form, which \
                          Clippy takes for a missing const"
            )
        )]
        static REFUSED_THREADS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    /// Whether the system is to refuse the next thread `parallel_map` starts on this thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn refuses_thread() -> bool {
        REFUSED_THREADS.with(|refused| {
            let mask = refused.get();
            refused.set(mask >> 1);
            mask & 1 == 1
        })
    }

    /// The jobs of a thread the system refuses run on the calling thread in their turn: the
    /// first panic in job order reaches the host as it was, and in a strict job a refusal met on
    /// a helper is the answer, whether the chunk before it or after it panics.
    #[cfg(unix)]
    #[test]
    fn a_refused_threads_jobs_run_in_their_turn() {
        use crate::StegoError;
        use crate::protect::Guarantee;
        use crate::strict::tests::{room_to_lock, simulate};
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        REFUSED_THREADS.with(|refused| refused.set(0b101));
        assert_eq!(
            parallel_map(&[0_u8, 1, 2, 3, 4], &|job: &u8| *job, 5),
            [0, 1, 2, 3, 4]
        );
        let caller = std::thread::current().id();
        let here = AtomicBool::new(false);
        let both = |job: &u8| -> bool {
            here.fetch_or(*job == 0 && std::thread::current().id() == caller, Relaxed);
            std::panic::resume_unwind(Box::new(if *job == 0 { "first" } else { "second" }))
        };
        REFUSED_THREADS.with(|refused| refused.set(0b01));
        let caught = std::panic::catch_unwind(|| parallel_map(&[0_u8, 1], &both, 2));
        assert_eq!(caught.unwrap_err().downcast_ref::<&str>(), Some(&"first"));
        assert!(
            here.load(Relaxed),
            "the refused thread's chunk ran on the calling thread"
        );
        if !room_to_lock() {
            return;
        }
        for (refused_thread, refusing, failing) in [(0b01, 1_u8, 0_u8), (0b10, 0, 1)] {
            // Another test's locked stacks may leave the helper none; then its chunk runs on the
            // job's thread, which shows nothing, and the case runs again.
            let helped = AtomicBool::new(false);
            let here = AtomicBool::new(false);
            for _ in 0..20 {
                let answer = crate::strict::strict(|| {
                    let main = std::thread::current().id();
                    REFUSED_THREADS.with(|refused| refused.set(refused_thread));
                    let either = |job: &u8| {
                        if *job == refusing {
                            helped.store(std::thread::current().id() != main, Relaxed);
                            simulate(Some(0), || crate::strict::zeroed_for_reading(8).is_ok());
                        }
                        if *job == failing {
                            here.store(std::thread::current().id() == main, Relaxed);
                            std::panic::resume_unwind(Box::new("a chunk that fails"));
                        }
                        true
                    };
                    let caught = std::panic::catch_unwind(|| parallel_map(&[0_u8, 1], &either, 2));
                    let panic = caught.unwrap_err();
                    assert_eq!(panic.downcast_ref::<&str>(), Some(&"a chunk that fails"));
                    Ok(())
                });
                if helped.load(Relaxed) {
                    assert!(
                        here.load(Relaxed),
                        "thread {refused_thread:02b} refused, ran here"
                    );
                    assert_eq!(
                        answer,
                        Err(StegoError::NotGuaranteed(Guarantee::Locked)),
                        "thread {refused_thread:02b} refused"
                    );
                    break;
                }
            }
            assert!(helped.load(Relaxed), "no run had a helper thread");
        }
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 11
        }
        fn unit(&mut self) -> f64 {
            (self.next() as f64) / ((1_u64 << 53) as f64)
        }
        fn bits(&mut self, count: usize) -> Vec<u8> {
            (0..count).map(|_| (self.next() & 1) as u8).collect()
        }
    }

    #[test]
    fn binary_round_trip_with_uneven_widths_and_segments() {
        let mut rng = Rng(1);
        for (n, m, segment) in [
            (1_000, 300, 128),
            (2_345, 300, 128),
            (6_001, 2_500, SEGMENT_BITS),
            (777, 700, 128),
            (5_000, 300, usize::MAX),
            (300, 300, 7),
        ] {
            let message = rng.bits(m);
            let cover = rng.bits(n);
            let costs: Vec<f64> = (0..n).map(|_| rng.unit() + 0.01).collect();
            let cols = columns(n, HEIGHT, 5);
            let stego = binary_embed(&cover, &costs, &message, &cols, HEIGHT, segment).unwrap();
            assert_eq!(
                binary_extract(&stego, m, &cols, HEIGHT, segment),
                message,
                "{n} {m}"
            );
        }
    }

    #[test]
    fn binary_matches_exhaustive_minimum() {
        let mut rng = Rng(9);
        let height = 3;
        for round in 0..60 {
            let (n, bits) = (10 + round % 3, 3);
            let message = rng.bits(bits);
            let cover = rng.bits(n);
            let costs: Vec<f64> = (0..n)
                .map(|_| {
                    if rng.next().is_multiple_of(5) {
                        f64::INFINITY
                    } else {
                        rng.unit() - 0.2
                    }
                })
                .collect();
            let cols = columns(n, height, rng.next());
            let segment = if round % 2 == 0 { usize::MAX } else { 2 };
            let mut best = f64::INFINITY;
            for pattern in 0_u32..(1 << n) {
                let stego: Vec<u8> = (0..n)
                    .map(|j| cover[j] ^ ((pattern >> j) & 1) as u8)
                    .collect();
                if binary_extract(&stego, bits, &cols, height, segment) == message {
                    let cost: f64 = (0..n)
                        .filter(|j| (pattern >> j) & 1 == 1)
                        .map(|j| costs[j])
                        .sum();
                    best = best.min(cost);
                }
            }
            match binary_embed(&cover, &costs, &message, &cols, height, segment) {
                Ok(stego) => {
                    assert_eq!(
                        binary_extract(&stego, bits, &cols, height, segment),
                        message
                    );
                    let cost: f64 = (0..n)
                        .filter(|&j| stego[j] != cover[j])
                        .map(|j| costs[j])
                        .sum();
                    assert!((cost - best).abs() < 1e-9, "{cost} vs {best}");
                }
                Err(StcError::Infeasible) => assert!(best.is_infinite()),
                Err(other) => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn value_bits_identify_the_change() {
        for x in -9..=9 {
            let bits = |y: i32| (lsb(y), second_bit(y));
            assert_ne!(bits(x - 1), bits(x));
            assert_ne!(bits(x + 1), bits(x));
            assert_ne!(bits(x - 1), bits(x + 1));
            let toward = toward(x);
            assert_ne!(second_bit(x + toward), second_bit(x));
            assert_eq!(second_bit(x - toward), second_bit(x));
        }
    }

    fn case(rng: &mut Rng, n: usize, wet: bool) -> (Vec<i32>, Costs) {
        let cover: Vec<i32> = (0..n).map(|_| (rng.next() % 41) as i32 - 20).collect();
        let mut plus = Vec::with_capacity(n);
        let mut minus = Vec::with_capacity(n);
        for _ in 0..n {
            let base = 0.1 + 10.0 * rng.unit().powi(3);
            let skew = 0.5 + rng.unit();
            let kind = if wet { rng.next() % 10 } else { 9 };
            plus.push(if kind == 0 || kind == 2 {
                f64::INFINITY
            } else {
                base
            });
            minus.push(if kind == 1 || kind == 2 {
                f64::INFINITY
            } else {
                base * skew
            });
        }
        (cover, Costs::new(plus, minus).unwrap())
    }

    /// Expected distortion of the optimal change distribution carrying `bits` bits.
    fn bound(costs: &Costs, bits: usize) -> f64 {
        let lambda = solve_lambda(costs, bits as f64).unwrap();
        costs
            .iter()
            .map(|(p, m)| {
                let [up, down] = change_probabilities(lambda, p, m);
                (if up > 0.0 { up * p } else { 0.0 }) + if down > 0.0 { down * m } else { 0.0 }
            })
            .sum()
    }

    #[test]
    fn a_column_computed_alone_matches_the_running_sequence() {
        for (seed, height) in [(0, 10), (77, 10), (u64::MAX, 16), (0x5eed, 3)] {
            let mut state = seed ^ 0x9e37_79b9_7f4a_7c15;
            for index in 0..5_000 {
                state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                z ^= z >> 31;
                let expected = ((z as u32) & ((1 << height) - 1)) | 1 | (1 << (height - 1));
                assert_eq!(column(seed, height, index), expected, "{seed} {index}");
            }
        }
    }

    #[test]
    fn one_shared_price_codes_exactly_as_two_equal_prices() {
        let mut rng = Rng(11);
        let n = 20_000;
        let cover: Vec<i32> = (0..n).map(|_| (rng.next() % 41) as i32 - 20).collect();
        let price: Vec<f64> = (0..n).map(|_| 0.1 + 10.0 * rng.unit().powi(3)).collect();
        let open: Vec<Permitted> = (0..n)
            .map(|_| match rng.next() % 8 {
                0 => Permitted::None,
                1 => Permitted::Plus,
                2 => Permitted::Minus,
                _ => Permitted::Both,
            })
            .collect();
        let closed = |o: Permitted, side: Permitted| o == Permitted::None || o == side;
        let plus = (0..n)
            .map(|i| {
                if closed(open[i], Permitted::Minus) {
                    f64::INFINITY
                } else {
                    price[i]
                }
            })
            .collect();
        let minus = (0..n)
            .map(|i| {
                if closed(open[i], Permitted::Plus) {
                    f64::INFINITY
                } else {
                    price[i]
                }
            })
            .collect();
        let shared = Costs::shared(price, open).unwrap();
        let pair = Costs::new(plus, minus).unwrap();
        let message = rng.bits(3_000);
        let a = ternary_embed_split_with(&cover, &shared, &message, 9, (128, 1_500), 2).unwrap();
        let b = ternary_embed_split_with(&cover, &pair, &message, 9, (128, 1_500), 1).unwrap();
        assert_eq!(a.stego, b.stego);
        assert_eq!(a.distortion.to_bits(), b.distortion.to_bits());
        assert_eq!(a.lambda.to_bits(), b.lambda.to_bits());
        assert_eq!(a.changes, b.changes);
    }

    #[test]
    fn ternary_round_trip_changes_only_by_one() {
        let mut rng = Rng(42);
        for (n, bits, wet, segment) in [
            (20_000, 300, false, SEGMENT_BITS),
            (20_000, 4_000, true, SEGMENT_BITS),
            (5_000, 4_000, true, usize::MAX),
        ] {
            let (cover, costs) = case(&mut rng, n, wet);
            let message = rng.bits(bits);
            let result = ternary_embed(&cover, &costs, &message, 77, segment).unwrap();
            assert_eq!(
                ternary_extract(&result.stego, result.layer_bits, 77, segment),
                message
            );
            assert!(result.layer_bits.iter().all(|&b| b > 0));
            for (i, (s, c)) in result.stego.iter().zip(&cover).enumerate() {
                match s - c {
                    0 => {}
                    1 => assert!(costs.plus(i).is_finite()),
                    -1 => assert!(costs.minus(i).is_finite()),
                    _ => panic!("change larger than one"),
                }
            }
        }
    }

    #[test]
    fn ternary_stays_close_to_the_bound() {
        let mut rng = Rng(5);
        let (cover, costs) = case(&mut rng, 30_000, false);
        for rate in [0.05, 0.2, 0.5] {
            let bits = (rate * cover.len() as f64) as usize;
            let message = rng.bits(bits);
            let result = ternary_embed(&cover, &costs, &message, 3, usize::MAX).unwrap();
            let loss = result.distortion / bound(&costs, bits);
            // h = 10 loses about 8-15 % on the binary constant profile (TIFS 2011, Fig. 8-9).
            assert!((1.0..1.25).contains(&loss), "rate {rate}: {loss}");
        }
    }

    #[test]
    fn capacity_and_input_errors() {
        let costs = Costs::new(vec![1.0; 10], vec![1.0; 10]).unwrap();
        assert_eq!(
            ternary_embed(&[0; 10], &costs, &[1; 20], 1, 128).unwrap_err(),
            StcError::Capacity
        );
        let bad = Costs::new(vec![f64::NAN; 10], vec![1.0; 10]).unwrap();
        assert_eq!(
            ternary_embed(&[0; 10], &bad, &[1; 2], 1, 128).unwrap_err(),
            StcError::Input
        );
        assert_eq!(
            ternary_embed(&[0; 10], &costs, &[1; 2], 1, 0).unwrap_err(),
            StcError::Input
        );
    }

    #[test]
    fn prefix_reading_gives_the_bits_of_a_full_pass_for_every_length() {
        let mut rng = Rng(0x5eed);
        for (n, height, segment) in [
            (1, 10, 128),
            (97, 10, 128),
            (5000, 10, 128),
            (5000, 10, SEGMENT_BITS),
            (4096, 7, 5),
            (777, 16, 3),
        ] {
            let bits: Vec<u8> = (0..n).map(|_| (rng.next() & 1) as u8).collect();
            let cols = columns(n, height, rng.next());
            let prefix = column_prefix(&bits, &cols, height);
            for length in [0, 1, 2, 3, 63, 128, 129, 300, n / 2, n, n + 5] {
                assert_eq!(
                    prefix_extract(&prefix, length, height, segment),
                    binary_extract(&bits, length, &cols, height, segment),
                    "n {n} height {height} segment {segment} length {length}"
                );
            }
        }
    }
}
