//! Writing without shift, its last step: chroma coefficients, which no record reads, move by one
//! until the scans code to their old length. Byte stuffing makes any bit shift change the bytes
//! after it unpredictably, so each move is counted exactly, over its window and from a table of
//! what the rest of its interval codes to. The cheapest moves by UERD's price go first, flat
//! blocks never; no coefficient becomes or stops being zero. Details: docs/TECHNICAL.md.

use std::collections::HashSet;
use std::ops::Range;

use chacha20::ChaCha20;
use chacha20::cipher::{KeyIvInit, StreamCipher};

use super::bits::Writer;
use super::length::{ac_bits, change_bits};
use super::syntax::{COEFFICIENTS, Frame, Scan};
use super::{Jpeg, Padding, blocks_of, encode_block, scan_bytes, tables, units};
use crate::StegoError;
use crate::algorithm::uerd;
use crate::progress::Meter;
use crate::random::Random;

/// Coding units in one window.
const WINDOW: usize = 64;
/// Moves tried in one window.
const TRIES: usize = 64;
/// Moves a window offers when sets of them are sought.
const WIDE_TRIES: usize = 96;
/// Sets of moves tried in one window, the cheapest first.
const SETS: usize = 64;
/// The most chroma coefficients one photo may have moved: one in this many of its non-zero chroma
/// AC coefficients, so that a small photo gets no step in its histogram of magnitudes 1 and 2,
/// and never fewer than [`FEWEST_MOVES`].
const MOVE_SHARE: usize = 100;
const FEWEST_MOVES: usize = 16;
/// Measurements again after moves, in codings of every interval, before the fix gives up: without
/// restart markers each move measures the whole scan again.
const MOST_REMEASURES: usize = 16;
/// Searches for sets of moves, each over every window, before the fix gives up: the single moves
/// between them are bounded by the difference, which each one shrinks.
const MOST_WIDE_SEARCHES: usize = 32;
/// Windows looked through for a move that closes the difference at once; the best one seen is
/// then taken.
const LOOK: usize = 32;
/// Bits a window's count runs past its end, so that the bits then waiting are none of its own.
const SETTLE: u64 = 8;
/// A count of the rest not known.
const UNKNOWN: usize = usize::MAX;
/// Non-zero AC coefficients a block needs for a move: fewer make a flat block, where a change
/// shows most.
const FEWEST_NONZERO: usize = 2;

/// One chroma move: (chroma plane, position, new value).
type Move = (usize, usize, i16);

/// A move offered in a window: its price, the move and the bits it adds to its block's code (or
/// takes away, below zero), counted with the photo's own Huffman table.
type Offer = (f64, Move, i32);

/// What each chroma move costs, after UERD: the coefficient's quantization step over its block's
/// complexity, the block's energy plus a quarter of its neighbours'.
struct Prices {
    planes: Vec<Priced>,
}

/// One chroma plane's quantization steps, its blocks each way and each block's energy.
struct Priced {
    q: [f64; COEFFICIENTS],
    size: (usize, usize),
    energy: Vec<f64>,
}

impl Prices {
    /// Keeps the energy right after the coefficient at `position` of `plane` went from `old` to
    /// `new`.
    fn moved(&mut self, plane: usize, position: usize, (old, new): (i16, i16)) {
        if let Some(priced) = self.planes.get_mut(plane)
            && let Some(energy) = priced.energy.get_mut(position / COEFFICIENTS)
        {
            let step = priced.q[position % COEFFICIENTS];
            *energy += step * (f64::from(new.unsigned_abs()) - f64::from(old.unsigned_abs()));
        }
    }
}

/// A restart interval of a scan that codes chroma, cut into windows.
struct Interval {
    scan: usize,
    units: Range<usize>,
    windows: Vec<Window>,
}

/// A stretch of an interval where moves are tried.
struct Window {
    units: Range<usize>,
    /// One past the last unit its count codes: [`SETTLE`] bits past its end, or the interval's end.
    reach: usize,
    /// The writer and the DC predictions at its start.
    start: Writer,
    predictions: Vec<i32>,
    /// The interval's bytes after `reach` for each number of bits then waiting.
    rest: [usize; 8],
}

impl Jpeg {
    /// The file with `luma` in place of the luminance coefficients and the photo's exact byte
    /// length. The fix's work goes to `meter`, in coded units; the order it tries windows in is
    /// drawn from `random`. Fails with [`StegoError::LengthNotKept`] when chroma moves cannot
    /// close the difference: a greyscale or progressive photo, or a difference beyond the moves
    /// [`most_moves`] allows or [`MOST_REMEASURES`] measurements.
    pub(crate) fn encode_kept(
        &self,
        luma: &[i16],
        meter: &Meter<'_>,
        random: &mut dyn Random,
    ) -> Result<Vec<u8>, StegoError> {
        if !self.keeps_length() {
            return Err(StegoError::LengthNotKept);
        }
        let mut chroma: Vec<Vec<i16>> = Vec::new();
        for plane in &self.planes[1..] {
            let mut copy = Vec::new();
            copy.try_reserve_exact(plane.len())
                .map_err(|_| StegoError::Memory)?;
            copy.extend_from_slice(plane);
            chroma.push(copy);
        }
        // Counted without the container, which refuses a new length for some cameras.
        let target: usize = self.plan.scans.iter().map(|s| s.entropy.len()).sum();
        let difference = self.scans_bytes(luma, &chroma)? as i64 - target as i64;
        if difference != 0 {
            self.close((luma, &mut chroma), difference, (meter, random))?;
        }
        let bytes = self.encode_with(luma, &chroma)?;
        if bytes.len() == self.bytes.len() {
            Ok(bytes)
        } else {
            Err(StegoError::LengthNotKept)
        }
    }

    /// The file from `luma` and the chroma planes `chroma`.
    fn encode_with(&self, luma: &[i16], chroma: &[Vec<i16>]) -> Result<Vec<u8>, StegoError> {
        self.encode_planes(&planes(luma, chroma))
    }

    /// The bytes of every scan coded from `luma` and `chroma`.
    fn scans_bytes(&self, luma: &[i16], chroma: &[Vec<i16>]) -> Result<usize, StegoError> {
        let planes = planes(luma, chroma);
        let mut sum = 0;
        for (scan, padding) in self.plan.scans.iter().zip(&self.padding) {
            sum += scan_bytes(&self.bytes, (&self.plan.frame, scan), &planes, padding)?;
        }
        Ok(sum)
    }

    /// Moves chroma until the scans are `difference` bytes shorter than coded now.
    fn close(
        &self,
        (luma, chroma): (&[i16], &mut [Vec<i16>]),
        mut difference: i64,
        (meter, random): (&Meter<'_>, &mut dyn Random),
    ) -> Result<(), StegoError> {
        let mut intervals = self.intervals()?;
        let mut prices = self.prices(chroma)?;
        let mut order: Vec<(usize, usize)> = Vec::new();
        let mut units = 0_usize;
        for (index, interval) in intervals.iter_mut().enumerate() {
            self.measure(interval, (luma, chroma), meter)?;
            units += interval.units.len();
            order
                .try_reserve(interval.windows.len())
                .map_err(|_| StegoError::Memory)?;
            order.extend((0..interval.windows.len()).map(|window| (index, window)));
        }
        shuffle(&mut order, random)?;
        // Units the fix may measure again; past them the difference is not closing.
        let mut budget = MOST_REMEASURES.saturating_mul(units);
        let most = most_moves(chroma);
        // Every position moves once at most, so that no coefficient ends more than 1 from where it
        // was.
        let mut moved: HashSet<(usize, usize)> = HashSet::new();
        let (mut moves, mut since, mut cursor, mut searches) = (0, 0, 0, 0);
        let mut best: Option<(i64, f64, usize, Move)> = None;
        while difference != 0 && moves < most && !order.is_empty() {
            if since >= order.len() && best.is_none() {
                // No single move of any window brings the difference nearer: sets of moves that
                // keep the phase of the bits waiting for their byte, or the fix gives up.
                searches += 1;
                if searches > MOST_WIDE_SEARCHES {
                    break;
                }
                // A set is taken whole, so none larger than the moves left, and with fewer than two
                // left there is none; a stop asked for here is still a stop.
                let room = most - moves;
                if room < 2 {
                    meter.check()?;
                    break;
                }
                let Some((index, remaining, set)) = self.widen(
                    (&intervals, &order),
                    (luma, chroma),
                    (&prices, &moved),
                    (difference, room, meter),
                )?
                else {
                    break;
                };
                for (plane, position, value) in set {
                    prices.moved(plane, position, (chroma[plane][position], value));
                    chroma[plane][position] = value;
                    moved.insert((plane, position));
                    moves += 1;
                }
                difference = remaining;
                since = 0;
                if difference != 0 {
                    budget = budget
                        .checked_sub(intervals[index].units.len())
                        .ok_or(StegoError::LengthNotKept)?;
                    self.measure(&mut intervals[index], (luma, chroma), meter)?;
                }
                continue;
            }
            meter.check()?;
            let (index, window) = order[cursor];
            cursor = (cursor + 1) % order.len();
            since += 1;
            let found = self.best_in(
                (&intervals[index], window),
                (luma, chroma),
                (&prices, &moved),
                (difference, meter),
            )?;
            // Nearest the goal first; of two as near, the cheaper.
            if let Some((remaining, price, chosen)) = found
                && best.is_none_or(|(left, cost, ..)| (remaining.abs(), price) < (left.abs(), cost))
            {
                best = Some((remaining, price, index, chosen));
            }
            let ready = best.is_some_and(|(left, ..)| left == 0)
                || since % LOOK == 0
                || since >= order.len();
            if let Some((remaining, _, index, (plane, position, value))) = best.take_if(|_| ready) {
                prices.moved(plane, position, (chroma[plane][position], value));
                chroma[plane][position] = value;
                moved.insert((plane, position));
                moves += 1;
                difference = remaining;
                since = 0;
                if difference != 0 {
                    budget = budget
                        .checked_sub(intervals[index].units.len())
                        .ok_or(StegoError::LengthNotKept)?;
                    self.measure(&mut intervals[index], (luma, chroma), meter)?;
                }
            }
        }
        debug_assert!(
            moves <= most,
            "{moves} chroma moves past the {most} allowed"
        );
        if difference == 0 {
            Ok(())
        } else {
            Err(StegoError::LengthNotKept)
        }
    }

    /// The prices of moves in `chroma`.
    fn prices(&self, chroma: &[Vec<i16>]) -> Result<Prices, StegoError> {
        let mut planes = Vec::new();
        planes
            .try_reserve_exact(chroma.len())
            .map_err(|_| StegoError::Memory)?;
        for (index, plane) in chroma.iter().enumerate() {
            let c = self
                .plan
                .frame
                .components
                .get(index + 1)
                .ok_or(StegoError::Coding)?;
            let q = self.quant(index + 1)?.map(f64::from);
            let blocks = plane.as_chunks::<COEFFICIENTS>().0;
            if blocks.len() < c.stride * c.padded_rows {
                return Err(StegoError::Coding);
            }
            let mut energy = Vec::new();
            energy
                .try_reserve_exact(blocks.len())
                .map_err(|_| StegoError::Memory)?;
            energy.extend(blocks.iter().map(|block| uerd::energy(block, &q)));
            planes.push(Priced {
                q,
                size: (c.stride, c.padded_rows),
                energy,
            });
        }
        Ok(Prices { planes })
    }

    /// Every restart interval of every scan that codes chroma, cut into windows not yet measured.
    fn intervals(&self) -> Result<Vec<Interval>, StegoError> {
        let frame = &self.plan.frame;
        let mut out: Vec<Interval> = Vec::new();
        for (index, scan) in self.plan.scans.iter().enumerate() {
            if scan.selectors.iter().all(|s| s.component == 0) {
                continue;
            }
            let total = units(frame, scan);
            let per = if scan.restart == 0 {
                total
            } else {
                scan.restart
            };
            for first in (0..total).step_by(per.max(1)) {
                let units = first..(first + per).min(total);
                let mut windows = Vec::new();
                windows
                    .try_reserve(units.len().div_ceil(WINDOW))
                    .map_err(|_| StegoError::Memory)?;
                windows.extend(units.clone().step_by(WINDOW).map(|start| Window {
                    units: start..(start + WINDOW).min(units.end),
                    reach: units.end,
                    start: Writer::counter(),
                    predictions: Vec::new(),
                    rest: [UNKNOWN; 8],
                }));
                out.try_reserve(1).map_err(|_| StegoError::Memory)?;
                out.push(Interval {
                    scan: index,
                    units,
                    windows,
                });
            }
        }
        Ok(out)
    }

    /// Fills each window's start, reach and table of the rest from the planes as they are now:
    /// one pass, and where a window's count ends before the interval does, one more for each
    /// number of bits that may wait there.
    fn measure(
        &self,
        interval: &mut Interval,
        (luma, chroma): (&[i16], &[Vec<i16>]),
        meter: &Meter<'_>,
    ) -> Result<(), StegoError> {
        meter.check()?;
        let pass = interval.units.len() as u64;
        let (frame, scan) = (&self.plan.frame, &self.plan.scans[interval.scan]);
        // The interval's own padding: some phones pad each interval as it comes (J13, J15).
        let index = interval.units.start.checked_div(scan.restart).unwrap_or(0);
        let (padding, planes) = (
            self.padding[interval.scan].fill(index),
            planes(luma, chroma),
        );
        let (first, end) = (interval.units.start, interval.units.end);
        let mut writer = Writer::counter().padding(padding);
        let mut predictions = vec![0_i32; scan.selectors.len()];
        let mut reach = vec![end; interval.windows.len()];
        let mut settling: Vec<(usize, u64)> = Vec::new();
        for unit in interval.units.clone() {
            let index = (unit - first) / WINDOW;
            let window = &mut interval.windows[index];
            if unit == window.units.start {
                window.start = writer.clone();
                window.predictions.clone_from(&predictions);
            }
            let ends = unit + 1 == window.units.end;
            code_unit(
                (frame, scan, &self.padding[interval.scan]),
                &planes,
                unit,
                &mut writer,
                &mut predictions,
            )?;
            let bits = writer.bits();
            settling.retain(|&(w, from)| {
                let settled = bits - from >= SETTLE;
                if settled {
                    reach[w] = unit + 1;
                }
                !settled
            });
            if ends {
                settling.push((index, bits));
            }
        }
        meter.add(pass)?;
        for (window, &reach) in interval.windows.iter_mut().zip(&reach) {
            window.reach = reach;
            window.rest = [UNKNOWN; 8];
        }
        if reach.iter().all(|&r| r == end) {
            return Ok(());
        }
        // A pass begun with `shift` filler bits leaves `shift` more bits waiting everywhere.
        for shift in 0..8 {
            let mut writer = Writer::counter().padding(padding);
            writer.put(0, shift);
            predictions.fill(0);
            let mut marks: Vec<(usize, usize, u8)> = Vec::new();
            let mut next = 0;
            for unit in interval.units.clone() {
                code_unit(
                    (frame, scan, &self.padding[interval.scan]),
                    &planes,
                    unit,
                    &mut writer,
                    &mut predictions,
                )?;
                while next < reach.len() && reach[next] == unit + 1 {
                    if reach[next] < end {
                        marks.push((next, writer.written(), writer.waiting()));
                    }
                    next += 1;
                }
            }
            let total = writer.counted();
            for (window, written, waiting) in marks {
                interval.windows[window].rest[usize::from(waiting)] = total - written;
            }
            meter.add(pass)?;
        }
        Ok(())
    }

    /// The interval's bytes when `window` and what follows it are coded from `chroma`; `None`
    /// when the table of the rest lacks the case.
    fn count(
        &self,
        interval: &Interval,
        window: &Window,
        (luma, chroma): (&[i16], &[Vec<i16>]),
    ) -> Result<Option<usize>, StegoError> {
        let (frame, scan) = (&self.plan.frame, &self.plan.scans[interval.scan]);
        let planes = planes(luma, chroma);
        let (mut writer, mut predictions) = (window.start.clone(), window.predictions.clone());
        for unit in window.units.start..window.reach {
            code_unit(
                (frame, scan, &self.padding[interval.scan]),
                &planes,
                unit,
                &mut writer,
                &mut predictions,
            )?;
        }
        if window.reach == interval.units.end {
            return Ok(Some(writer.counted()));
        }
        let rest = window.rest[usize::from(writer.waiting())];
        Ok((rest != UNKNOWN).then(|| writer.written() + rest))
    }

    /// The move of window `window` that brings `difference` nearest zero, with what is left of
    /// it and its price; `None` when none brings it nearer. Of two as near, the cheaper.
    fn best_in(
        &self,
        (interval, window): (&Interval, usize),
        (luma, chroma): (&[i16], &mut [Vec<i16>]),
        (prices, moved): (&Prices, &HashSet<(usize, usize)>),
        (difference, meter): (i64, &Meter<'_>),
    ) -> Result<Option<(i64, f64, Move)>, StegoError> {
        let window = &interval.windows[window];
        let scan = &self.plan.scans[interval.scan];
        let candidates = moves_in(
            (&self.plan.frame, scan, &self.padding[interval.scan]),
            window.units.clone(),
            chroma,
            (prices, moved),
            TRIES,
        );
        if candidates.is_empty() {
            return Ok(None);
        }
        let Some(before) = self.count(interval, window, (luma, chroma))? else {
            return Ok(None);
        };
        let mut best: Option<(i64, f64, Move)> = None;
        let mut counted = 1;
        for &(price, candidate, _) in &candidates {
            let (plane, position, value) = candidate;
            let old = chroma[plane][position];
            chroma[plane][position] = value;
            let after = self.count(interval, window, (luma, chroma));
            chroma[plane][position] = old;
            counted += 1;
            // A value the tables cannot code is no candidate.
            let Ok(Some(after)) = after else {
                continue;
            };
            let remaining = difference + after as i64 - before as i64;
            if remaining.abs() < best.map_or(difference.abs(), |(left, ..)| left.abs()) {
                best = Some((remaining, price, candidate));
                if remaining == 0 {
                    break;
                }
            }
        }
        meter.add(((window.reach - window.units.start) * counted) as u64)?;
        Ok(best)
    }

    /// The first set of at most `room` moves, through the windows in `order`, that brings
    /// `difference` nearer zero ([`Jpeg::set_in`]), with its interval and what is left; `None`
    /// when no window has one.
    fn widen(
        &self,
        (intervals, order): (&[Interval], &[(usize, usize)]),
        (luma, chroma): (&[i16], &mut [Vec<i16>]),
        (prices, moved): (&Prices, &HashSet<(usize, usize)>),
        (difference, room, meter): (i64, usize, &Meter<'_>),
    ) -> Result<Option<(usize, i64, Vec<Move>)>, StegoError> {
        for &(index, window) in order {
            meter.check()?;
            let found = self.set_in(
                (&intervals[index], window),
                (luma, chroma),
                (prices, moved),
                (difference, room, meter),
            )?;
            if let Some((remaining, set)) = found {
                return Ok(Some((index, remaining, set)));
            }
        }
        Ok(None)
    }

    /// Sets of two to four moves, none larger than `room`, of window `window`, each in a block of its
    /// own, whose bits add up to one byte the way `difference` asks: they keep the phase of the
    /// bits waiting for their byte, which a single move rarely does. Each set is counted by coding
    /// it whole, as a byte 0xFF made or unmade inside it adds or takes away a stuffed one. The set
    /// that brings `difference` nearest zero, the cheaper of two as near, with what is left;
    /// `None` when none brings it nearer.
    fn set_in(
        &self,
        (interval, window): (&Interval, usize),
        (luma, chroma): (&[i16], &mut [Vec<i16>]),
        (prices, moved): (&Prices, &HashSet<(usize, usize)>),
        (difference, room, meter): (i64, usize, &Meter<'_>),
    ) -> Result<Option<(i64, Vec<Move>)>, StegoError> {
        let window = &interval.windows[window];
        let scan = &self.plan.scans[interval.scan];
        let offers = moves_in(
            (&self.plan.frame, scan, &self.padding[interval.scan]),
            window.units.clone(),
            chroma,
            (prices, moved),
            WIDE_TRIES,
        );
        let goal = if difference > 0 { -8 } else { 8 };
        let sets = sets_of(&offers, goal, room);
        if sets.is_empty() {
            return Ok(None);
        }
        let Some(before) = self.count(interval, window, (luma, chroma))? else {
            return Ok(None);
        };
        let mut best: Option<(i64, f64, Vec<Move>)> = None;
        let mut counted = 1;
        for (price, set) in sets {
            let olds: Vec<i16> = set.iter().map(|&(p, at, _)| chroma[p][at]).collect();
            for &(plane, position, value) in &set {
                chroma[plane][position] = value;
            }
            let after = self.count(interval, window, (luma, chroma));
            for (&(plane, position, _), &old) in set.iter().zip(&olds) {
                chroma[plane][position] = old;
            }
            counted += 1;
            let Ok(Some(after)) = after else {
                continue;
            };
            let remaining = difference + after as i64 - before as i64;
            let nearer = remaining.abs() < difference.abs()
                && best
                    .as_ref()
                    .is_none_or(|(left, cost, _)| (remaining.abs(), price) < (left.abs(), *cost));
            if nearer {
                best = Some((remaining, price, set));
                if remaining == 0 {
                    break;
                }
            }
        }
        meter.add(((window.reach - window.units.start) * counted) as u64)?;
        Ok(best.map(|(remaining, _, set)| (remaining, set)))
    }
}

/// The most chroma coefficients the fix may move in a photo of `chroma`: one in [`MOVE_SHARE`] of
/// its non-zero AC coefficients, at least [`FEWEST_MOVES`].
fn most_moves(chroma: &[Vec<i16>]) -> usize {
    let nonzero: usize = chroma
        .iter()
        .flat_map(|plane| plane.as_chunks::<COEFFICIENTS>().0)
        .map(|block| block[1..].iter().filter(|&&v| v != 0).count())
        .sum();
    (nonzero / MOVE_SHARE).max(FEWEST_MOVES)
}

/// Up to [`SETS`] of the cheapest sets of two to four of `offers`, none larger than `room`, each move
/// in a block of its own, whose bits add up to `goal`, with the sum of their prices. Within one
/// block the moves' bits would not add, as one changes the runs of zeros the other is coded with.
fn sets_of(offers: &[Offer], goal: i32, room: usize) -> Vec<(f64, Vec<Move>)> {
    let block = |&(_, (plane, position, _), _): &Offer| (plane, position / COEFFICIENTS);
    let mut sets: Vec<(f64, Vec<Move>)> = Vec::new();
    // Every pair; triples and fours of the cheapest only, which keeps the search small.
    for (size, among) in [(2, offers.len()), (3, 40), (4, 20)] {
        if size > room {
            break;
        }
        let among = &offers[..among.min(offers.len())];
        let mut picked: Vec<usize> = Vec::with_capacity(size);
        choose(among, size, 0, &mut picked, &mut |chosen| {
            let bits: i32 = chosen.iter().map(|&i| among[i].2).sum();
            let apart = chosen.iter().enumerate().all(|(n, &i)| {
                chosen[..n]
                    .iter()
                    .all(|&j| block(&among[i]) != block(&among[j]))
            });
            if bits == goal && apart {
                let price = chosen.iter().map(|&i| among[i].0).sum();
                sets.push((price, chosen.iter().map(|&i| among[i].1).collect()));
            }
        });
    }
    sets.sort_by(|a, b| a.0.total_cmp(&b.0));
    sets.truncate(SETS);
    sets
}

/// Calls `found` with every choice of `size` places of `among`, in rising order from `from`.
fn choose(
    among: &[Offer],
    size: usize,
    from: usize,
    picked: &mut Vec<usize>,
    found: &mut dyn FnMut(&[usize]),
) {
    if picked.len() == size {
        found(picked);
        return;
    }
    for place in from..among.len() {
        picked.push(place);
        choose(among, size, place + 1, picked, found);
        picked.pop();
    }
}

/// The planes of a photo from its luminance and chroma.
fn planes<'a>(luma: &'a [i16], chroma: &'a [Vec<i16>]) -> Vec<&'a [i16]> {
    let mut planes: Vec<&[i16]> = vec![luma];
    planes.extend(chroma.iter().map(Vec::as_slice));
    planes
}

/// Codes one unit of `scan` from `planes` into `writer`.
fn code_unit(
    (frame, scan, padding): (&Frame, &Scan, &Padding),
    planes: &[&[i16]],
    unit: usize,
    writer: &mut Writer,
    predictions: &mut [i32],
) -> Result<(), StegoError> {
    let mut blocks = Vec::new();
    blocks_of(frame, scan, unit, &mut blocks);
    for &(slot, block) in &blocks {
        let component = scan.selectors[slot].component;
        let (dc, ac) = tables(scan, slot)?;
        let start = block * COEFFICIENTS;
        let source = planes[component]
            .get(start..start + COEFFICIENTS)
            .ok_or(StegoError::Coding)?;
        let zrls = padding.zrls(component, block);
        encode_block(writer, (dc, ac), &mut predictions[slot], source, zrls)?;
    }
    Ok(())
}

/// Puts `items` in an order drawn from `random`. No reader needs it, so it comes from the
/// writing's own randomness: someone holding the photo and this code cannot repeat it.
fn shuffle<T>(items: &mut [T], random: &mut dyn Random) -> Result<(), StegoError> {
    let mut seed = [0; 32];
    random.fill(&mut seed)?;
    let mut stream = ChaCha20::new(&seed.into(), &[0; 12].into());
    for i in (1..items.len()).rev() {
        let mut word = [0; 8];
        stream.apply_keystream(&mut word);
        // A bias of at most i / 2^64: none that matters.
        items.swap(i, (u64::from_le_bytes(word) % (i as u64 + 1)) as usize);
    }
    Ok(())
}

/// Up to `tries` chroma moves in `units` of `scan`, a third of each kind and each the cheapest of
/// its kind by `prices`: moves that shorten the code, moves that lengthen it, and moves that keep
/// its bits, which change a byte only where they make or unmake a stuffed one and so close the
/// last bytes. The kind is the move's real change in its block's coded bits under the photo's own
/// table, the Huffman code of the run and size with the amplitude bits: a change of size may
/// lengthen a code by several bits or shorten it. A move takes a non-zero AC coefficient one step
/// and never to zero, at a position not yet `moved`. Flat blocks, with fewer than
/// [`FEWEST_NONZERO`] non-zero AC coefficients, are left alone.
fn moves_in(
    (frame, scan, padding): (&Frame, &Scan, &Padding),
    units: Range<usize>,
    chroma: &[Vec<i16>],
    (prices, moved): (&Prices, &HashSet<(usize, usize)>),
    tries: usize,
) -> Vec<Offer> {
    // Shorter, longer, the same bits.
    let mut kinds: [Vec<Offer>; 3] = Default::default();
    let mut blocks = Vec::new();
    for unit in units {
        blocks_of(frame, scan, unit, &mut blocks);
        for &(slot, block) in &blocks {
            let Some(index) = scan.selectors[slot].component.checked_sub(1) else {
                continue;
            };
            let start = block * COEFFICIENTS;
            let (Some(values), Some(priced), Ok((_, ac))) = (
                chroma
                    .get(index)
                    .and_then(|p| p.get(start..start + COEFFICIENTS)),
                prices.planes.get(index),
                tables(scan, slot),
            ) else {
                continue;
            };
            if values[1..].iter().filter(|&&v| v != 0).count() < FEWEST_NONZERO {
                continue;
            }
            let Ok(mut coded) = <[i16; COEFFICIENTS]>::try_from(values) else {
                continue;
            };
            let zrls = padding.zrls(index + 1, block);
            let Some(before) = ac_bits(&coded, zrls, ac) else {
                continue;
            };
            let complexity = uerd::complexity(&priced.energy, priced.size, block);
            for (k, &value) in values.iter().enumerate().skip(1) {
                if value == 0 || moved.contains(&(index, start + k)) {
                    continue;
                }
                for step in [value.signum(), -value.signum()] {
                    let Some(new) = value.checked_add(step).filter(|&new| new != 0) else {
                        continue;
                    };
                    // A value the table cannot code is no move.
                    let Some(change) = change_bits(&mut coded, (k, step), before, zrls, ac) else {
                        continue;
                    };
                    let kind = match change.cmp(&0) {
                        std::cmp::Ordering::Less => 0,
                        std::cmp::Ordering::Greater => 1,
                        std::cmp::Ordering::Equal => 2,
                    };
                    let price = priced.q[k] / complexity;
                    kinds[kind].push((price, (index, start + k, new), change));
                }
            }
        }
    }
    let cheaper = |a: &Offer, b: &Offer| a.0.total_cmp(&b.0);
    // The kinds with fewest candidates first, so that what one cannot fill goes to the others.
    kinds.sort_by_key(Vec::len);
    let (mut out, mut left) = (Vec::new(), tries);
    for (taken, list) in kinds.iter_mut().enumerate() {
        let count = left / (3 - taken);
        if list.len() > count {
            list.select_nth_unstable_by(count, cheaper);
            list.truncate(count);
        }
        left -= list.len();
        out.append(list);
    }
    out.sort_unstable_by(cheaper);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cover;
    use crate::jpeg::bits::Fill;
    use crate::progress::Step;
    use crate::progress::tests::Recorder;
    use crate::record::tests::Counter;

    /// A textured colour photo, with restart markers every `restart` MCUs (0 for none).
    fn photo(restart: u16) -> Vec<u8> {
        let (width, height) = (256_u16, 192_u16);
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let pixels: Vec<u8> = (0..u32::from(width) * u32::from(height) * 3)
            .map(|i| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                ((i % 600) as u8 / 3).wrapping_add((state % 48) as u8)
            })
            .collect();
        let mut out = Vec::new();
        let mut encoder = jpeg_encoder::Encoder::new(&mut out, 90);
        if restart > 0 {
            encoder.set_restart_interval(restart);
        }
        encoder
            .encode(&pixels, width, height, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        out
    }

    /// The luminance with every `nth` non-zero AC coefficient one step further from zero; every
    /// 300th makes it a few dozen bytes longer, about as a steered record leaves a large photo.
    fn longer(jpeg: &Jpeg, nth: usize) -> Vec<i16> {
        let mut luma = jpeg.luma().to_vec();
        let mut seen = 0;
        for (i, value) in luma.iter_mut().enumerate() {
            if i % COEFFICIENTS != 0 && *value != 0 {
                seen += 1;
                if seen % nth == 0 {
                    *value += value.signum();
                }
            }
        }
        luma
    }

    /// A photo whose encoder writes a ZRL right before the end of `component`'s blocks, and the
    /// notes of it: old Samsung phones did in a few blocks of a photo, a Polaroid iF045 in four of
    /// ten (DEVIATIONS.md J14). Here the blocks keep their first 40 coefficients, as a coarser
    /// encoder leaves them, and every second one gets a ZRL, each without AC three, the most such a
    /// block holds.
    fn with_zrls(component: usize) -> (Vec<u8>, Vec<Vec<u8>>) {
        let bytes = photo(0);
        let jpeg = Jpeg::read(bytes.clone()).unwrap();
        let mut owned = jpeg.planes.clone();
        for block in owned[component].chunks_mut(COEFFICIENTS) {
            for &index in &crate::jpeg::ZIGZAG[40..] {
                block[index] = 0;
            }
        }
        let trailing = |b: &[i16]| {
            let last = (1..COEFFICIENTS)
                .rev()
                .find(|&k| b[crate::jpeg::ZIGZAG[k]] != 0)
                .unwrap_or(0);
            63 - last
        };
        let mut padding = jpeg.padding[0].clone();
        let blocks = owned[component].len() / COEFFICIENTS;
        let mut noted = 0;
        for (block, b) in owned[component].chunks(COEFFICIENTS).enumerate() {
            let count = match trailing(b) {
                63 => 3,
                run if run > 16 && block % 2 == 0 => 1,
                _ => continue,
            };
            padding
                .note_zrls((component, block), count, blocks)
                .unwrap();
            noted += 1;
        }
        assert!(
            noted > blocks / 8,
            "{noted} of {blocks} blocks, past the earlier limit"
        );
        let scan = &jpeg.plan.scans[0];
        let planes: Vec<&[i16]> = owned.iter().map(Vec::as_slice).collect();
        let coded =
            crate::jpeg::encode_scan(&bytes, (&jpeg.plan.frame, scan), &planes, &padding).unwrap();
        let habit = [
            &bytes[..scan.entropy.start],
            &coded,
            &bytes[scan.entropy.end..],
        ]
        .concat();
        assert_ne!(habit, bytes);
        (habit, padding.zrls)
    }

    #[test]
    fn a_zrl_before_a_block_s_end_comes_back_and_takes_either_length() {
        let (habit, zrls) = with_zrls(1);
        let read = Jpeg::read(habit.clone()).unwrap();
        assert_eq!(read.padding[0].zrls, zrls);
        let luma = longer(&read, 300);
        let kept = read
            .encode_kept(&luma, &Meter::idle(), &mut Counter(7))
            .unwrap();
        assert_eq!(kept.len(), habit.len());
        let again = Jpeg::read(kept).unwrap();
        assert_eq!(again.luma(), &luma[..]);
        assert_eq!(again.padding[0].zrls, zrls, "the ZRLs stay where they were");
        let new = read.encode(&luma).unwrap();
        assert_eq!(Jpeg::read(new).unwrap().luma(), &luma[..]);
    }

    /// A value put among a block's last zeros leaves no room for the ZRL its encoder wrote there,
    /// and the price of the move in bits counts it.
    #[test]
    fn the_bits_of_a_move_count_the_zrls_of_its_block() {
        let (habit, _) = with_zrls(0);
        let jpeg = Jpeg::read(habit).unwrap();
        let padding = &jpeg.padding[0];
        let mut luma = jpeg.luma().to_vec();
        let place = crate::jpeg::ZIGZAG[60];
        let noted: Vec<usize> = (0..luma.len() / COEFFICIENTS)
            .filter(|&block| padding.zrls(0, block) != 0)
            .collect();
        assert!(noted.len() > 20, "{} blocks", noted.len());
        let positions: Vec<u32> = noted
            .iter()
            .map(|block| (block * COEFFICIENTS + place) as u32)
            .collect();
        let found = jpeg.site_bits(&luma, &positions, &Meter::idle()).unwrap();
        // What the coder itself writes for the block's AC coefficients.
        let ac = jpeg.luma_ac().unwrap();
        let coded = |block: &[i16], zrls| {
            let mut writer = Writer::counter();
            encode_block(&mut writer, (ac, ac), &mut i32::from(block[0]), block, zrls).unwrap();
            writer.bits() as i64
        };
        for (&number, found) in noted.iter().zip(found) {
            let block = &mut luma[number * COEFFICIENTS..][..COEFFICIENTS];
            let zrls = padding.zrls(0, number);
            let before = coded(block, zrls);
            let moved = [1, -1].map(|value| {
                block[place] = value;
                coded(block, zrls) - before
            });
            block[place] = 0;
            assert_eq!(found.map(i64::from), moved, "block {number}");
        }
    }

    #[test]
    fn intervals_padded_unlike_come_back_and_take_either_length() {
        // A scan whose intervals are padded with one-bits, zero-bits and mixed bits by turns, as
        // some phones' hardware (DEVIATIONS.md J13) and a Panasonic TS7 (J15) write them.
        let bytes = photo(4);
        let jpeg = Jpeg::read(bytes.clone()).unwrap();
        let scan = &jpeg.plan.scans[0];
        let mut padding = jpeg.padding[0].clone();
        for (index, fill) in padding.fills.iter_mut().enumerate() {
            *fill = match index % 3 {
                0 => Fill::bit(0),
                1 => Fill::bit(1),
                _ => Fill::bits(0b100_1101, 7),
            };
        }
        let planes: Vec<&[i16]> = jpeg.planes.iter().map(Vec::as_slice).collect();
        let coded =
            crate::jpeg::encode_scan(&bytes, (&jpeg.plan.frame, scan), &planes, &padding).unwrap();
        let unlike = [
            &bytes[..scan.entropy.start],
            &coded,
            &bytes[scan.entropy.end..],
        ]
        .concat();
        assert_ne!(unlike, bytes);
        let read = Jpeg::read(unlike.clone()).unwrap();
        let kinds: Vec<Option<u8>> = read.padding[0].fills.iter().map(|f| f.uniform()).collect();
        assert!(kinds.contains(&Some(0)) && kinds.contains(&Some(1)) && kinds.contains(&None));
        let luma = longer(&read, 300);
        let kept = read
            .encode_kept(&luma, &Meter::idle(), &mut Counter(7))
            .unwrap();
        assert_eq!(kept.len(), unlike.len());
        assert_eq!(Jpeg::read(kept).unwrap().luma(), &luma[..]);
        let new = read.encode(&luma).unwrap();
        assert_eq!(Jpeg::read(new).unwrap().luma(), &luma[..]);
    }

    #[test]
    fn a_changed_scan_keeps_its_length_and_its_keys_salt() {
        for restart in [0, 4] {
            let bytes = photo(restart);
            let jpeg = Jpeg::read(bytes.clone()).unwrap();
            let luma = longer(&jpeg, 300);
            let longer = jpeg.encode(&luma).unwrap().len() as i64 - bytes.len() as i64;
            assert!((1..=40).contains(&longer), "restart {restart}: {longer}");
            let kept = jpeg
                .encode_kept(&luma, &Meter::idle(), &mut Counter(7))
                .unwrap();
            assert_eq!(kept.len(), bytes.len(), "restart {restart}");
            let again = Jpeg::read(kept.clone()).unwrap();
            assert_eq!(again.luma(), &luma[..]);
            assert!((1..3).any(|i| again.plane(i) != jpeg.plane(i)));
            let (before, after) = (Cover::new(bytes).unwrap(), Cover::new(kept).unwrap());
            assert_eq!(before.context(), after.context());
        }
    }

    #[test]
    fn the_fitting_stops_when_the_host_asks_and_reports_its_work() {
        let jpeg = Jpeg::read(photo(0)).unwrap();
        let luma = longer(&jpeg, 300);
        // The meter's start is the first check; the fitting's first is the second.
        let stopping = Recorder::new(Some(1));
        let meter = Meter::start(&stopping, Step::Save, (0, 1), 0).unwrap();
        let result = jpeg.encode_kept(&luma, &meter, &mut Counter(7));
        assert_eq!(result.err(), Some(StegoError::Stopped));
        let watching = Recorder::new(None);
        let meter = Meter::start(&watching, Step::Save, (0, 1), 0).unwrap();
        jpeg.encode_kept(&luma, &meter, &mut Counter(7)).unwrap();
        let seen = watching.seen.lock().unwrap();
        assert!(seen.len() > 2 && seen.iter().all(|p| p.step == Step::Save));
        assert!(seen.windows(2).all(|w| w[0].done <= w[1].done));
        assert!(
            seen.last().unwrap().done > 9 * units(&jpeg.plan.frame, &jpeg.plan.scans[0]) as u64
        );
    }

    #[test]
    fn the_windows_go_in_an_order_drawn_for_each_writing() {
        let mut first: Vec<usize> = (0..100).collect();
        let mut again = first.clone();
        let mut other = first.clone();
        shuffle(&mut first, &mut Counter(1)).unwrap();
        shuffle(&mut again, &mut Counter(1)).unwrap();
        shuffle(&mut other, &mut Counter(2)).unwrap();
        assert_eq!(first, again);
        assert_ne!(first, other);
        first.sort_unstable();
        assert_eq!(first, (0..100).collect::<Vec<_>>());
    }

    #[test]
    fn moves_are_cheap_ones_of_every_kind_and_spare_flat_blocks() {
        let jpeg = Jpeg::read(photo(0)).unwrap();
        let mut chroma: Vec<Vec<i16>> = jpeg.planes[1..].to_vec();
        // The first block of the first chroma plane made flat: one non-zero AC coefficient.
        chroma[0][1..COEFFICIENTS].fill(0);
        chroma[0][5] = 3;
        let prices = jpeg.prices(&chroma).unwrap();
        let scan = &jpeg.plan.scans[0];
        let coded = (&jpeg.plan.frame, scan, &jpeg.padding[0]);
        let none = HashSet::new();
        let moves = moves_in(coded, 0..WINDOW, &chroma, (&prices, &none), TRIES);
        assert_eq!(moves.len(), TRIES);
        assert!(moves.windows(2).all(|w| w[0].0 <= w[1].0));
        let ac = tables(scan, 1).unwrap().1;
        for &(price, (plane, position, new), change) in &moves {
            let old = chroma[plane][position];
            assert!(position % COEFFICIENTS != 0 && !(plane == 0 && position < COEFFICIENTS));
            assert!(old != 0 && new != 0 && old.signum() == new.signum());
            assert_eq!((new - old).abs(), 1);
            assert!(price.is_finite() && price > 0.0);
            // The bits it adds are those of the block coded again.
            let start = position - position % COEFFICIENTS;
            let mut block: [i16; COEFFICIENTS] = chroma[plane][start..start + COEFFICIENTS]
                .try_into()
                .unwrap();
            let before = ac_bits(&block, 0, ac).unwrap();
            block[position - start] = new;
            let after = ac_bits(&block, 0, ac).unwrap();
            assert_eq!(change, after as i32 - before as i32);
        }
        // A third shorten the code, a third lengthen it and a third keep its bits.
        for kind in [
            std::cmp::Ordering::Less,
            std::cmp::Ordering::Greater,
            std::cmp::Ordering::Equal,
        ] {
            let count = moves.iter().filter(|&&(.., c)| c.cmp(&0) == kind).count();
            assert!(
                (TRIES / 3..=TRIES / 3 + 1).contains(&count),
                "{kind:?}: {count}"
            );
        }
        // A position moved once is offered no more.
        let moved: HashSet<(usize, usize)> =
            moves.iter().map(|&(_, (p, at, _), _)| (p, at)).collect();
        let again = moves_in(coded, 0..WINDOW, &chroma, (&prices, &moved), TRIES);
        assert!(
            again
                .iter()
                .all(|&(_, (p, at, _), _)| !moved.contains(&(p, at)))
        );
    }

    /// Sets of moves add up to the byte asked, each move in a block of its own, the cheapest
    /// first, none larger than the moves left; a photo may move one in a hundred of its non-zero
    /// chroma AC coefficients, or 16 when that is fewer.
    #[test]
    fn sets_add_up_to_one_byte_in_blocks_apart() {
        // Price, block, place in the block and bits.
        let offer = |price: f64, block: usize, place: usize, bits: i32| {
            (price, (0, block * COEFFICIENTS + place, 1), bits)
        };
        let offers = [
            offer(1.0, 0, 1, -3),
            offer(2.0, 0, 2, -5),
            offer(3.0, 1, 1, -5),
            offer(4.0, 2, 1, -4),
            offer(5.0, 3, 1, -4),
            offer(6.0, 4, 1, 2),
            offer(7.0, 5, 1, -2),
        ];
        let sets = sets_of(&offers, -8, 4);
        assert!(!sets.is_empty() && sets.len() <= SETS);
        assert!(sets.windows(2).all(|w| w[0].0 <= w[1].0));
        let bits = |set: &[Move]| -> i32 {
            set.iter()
                .map(|m| offers.iter().find(|o| o.1 == *m).unwrap().2)
                .sum()
        };
        for (_, set) in &sets {
            assert!((2..=4).contains(&set.len()));
            assert_eq!(bits(set), -8);
            let mut blocks: Vec<usize> = set.iter().map(|m| m.1 / COEFFICIENTS).collect();
            blocks.sort_unstable();
            blocks.dedup();
            assert_eq!(blocks.len(), set.len());
        }
        // The cheapest: 1.0 and 3.0, blocks 0 and 1; never 1.0 with 2.0, both in block 0.
        assert_eq!(sets[0].0, 4.0);
        assert!(sets_of(&offers[..2], -8, 4).is_empty());
        // A set is taken whole, so none is larger than the moves the photo has left.
        let sizes = |room| -> Vec<usize> {
            let mut sizes: Vec<usize> = sets_of(&offers, -8, room)
                .iter()
                .map(|(_, set)| set.len())
                .collect();
            sizes.sort_unstable();
            sizes.dedup();
            sizes
        };
        assert_eq!(sizes(4), [2, 3, 4]);
        assert_eq!(sizes(3), [2, 3]);
        assert_eq!(sizes(2), [2]);
        assert!(sizes(1).is_empty());
        let chroma = vec![vec![1_i16; 64 * COEFFICIENTS]];
        assert_eq!(most_moves(&chroma), 64 * 63 / MOVE_SHARE);
        assert_eq!(most_moves(&[vec![0; COEFFICIENTS]]), FEWEST_MOVES);
    }

    /// The chroma moves of a kept length, counted from the planes written, stay within the
    /// photo's most, and a difference past them is given up.
    #[test]
    fn the_chroma_moves_stay_within_the_photo_s_most() {
        let mut moved = 0;
        for restart in [0, 4] {
            let bytes = photo(restart);
            let jpeg = Jpeg::read(bytes.clone()).unwrap();
            let most = most_moves(&jpeg.planes[1..]);
            for nth in [400, 200, 100, 50] {
                let luma = longer(&jpeg, nth);
                match jpeg.encode_kept(&luma, &Meter::idle(), &mut Counter(7)) {
                    Ok(kept) => {
                        assert_eq!(kept.len(), bytes.len(), "restart {restart}, every {nth}th");
                        let again = Jpeg::read(kept).unwrap();
                        assert_eq!(again.luma(), &luma[..]);
                        let changes: usize = (1..3)
                            .map(|i| {
                                let pairs = again.plane(i).iter().zip(jpeg.plane(i));
                                pairs.filter(|(a, b)| a != b).count()
                            })
                            .sum();
                        assert!(
                            changes <= most,
                            "restart {restart}, every {nth}th: {changes}"
                        );
                        moved = moved.max(changes);
                    }
                    Err(error) => assert_eq!(error, StegoError::LengthNotKept),
                }
            }
        }
        assert!(moved > 0, "no case moved chroma");
    }

    /// Where a window's best set has three or four moves, the same window with one move fewer
    /// left gives a smaller set or none: a set is taken whole, so none larger than the moves left.
    #[test]
    fn a_set_is_no_larger_than_the_moves_left() {
        let jpeg = Jpeg::read(photo(0)).unwrap();
        let mut chroma: Vec<Vec<i16>> = jpeg.planes[1..].to_vec();
        let meter = Meter::idle();
        let mut intervals = jpeg.intervals().unwrap();
        for interval in &mut intervals {
            jpeg.measure(interval, (jpeg.luma(), &chroma), &meter)
                .unwrap();
        }
        let prices = jpeg.prices(&chroma).unwrap();
        let moved = HashSet::new();
        let mut set_in = |interval: &Interval, window, difference, room| {
            let found = jpeg.set_in(
                (interval, window),
                (jpeg.luma(), &mut chroma),
                (&prices, &moved),
                (difference, room, &meter),
            );
            found.unwrap().map(|(_, set)| set.len())
        };
        let mut tried = 0;
        for interval in &intervals {
            for window in 0..interval.windows.len() {
                for difference in [-2, -1, 1, 2] {
                    let Some(all @ 3..=4) = set_in(interval, window, difference, usize::MAX) else {
                        continue;
                    };
                    let fewer = set_in(interval, window, difference, all - 1);
                    assert!(
                        fewer.is_none_or(|size| size < all),
                        "window {window}: {fewer:?}"
                    );
                    tried += 1;
                }
            }
        }
        assert!(tried > 0, "no window's best set had three or four moves");
    }

    #[test]
    fn a_difference_that_does_not_close_is_given_up() {
        let jpeg = Jpeg::read(photo(0)).unwrap();
        // Every second non-zero coefficient longer: far more than the moves can make up.
        let luma = longer(&jpeg, 2);
        let result = jpeg.encode_kept(&luma, &Meter::idle(), &mut Counter(7));
        assert_eq!(result.err(), Some(StegoError::LengthNotKept));
    }

    #[test]
    fn every_window_s_count_is_the_count_of_a_whole_pass() {
        let jpeg = Jpeg::read(photo(0)).unwrap();
        let chroma: Vec<Vec<i16>> = jpeg.planes[1..].to_vec();
        let whole = jpeg.scans_bytes(jpeg.luma(), &chroma).unwrap();
        let mut intervals = jpeg.intervals().unwrap();
        assert_eq!(intervals.len(), 1);
        for interval in &mut intervals {
            jpeg.measure(interval, (jpeg.luma(), &chroma), &Meter::idle())
                .unwrap();
            assert!(interval.windows.len() > 1);
            for window in &interval.windows {
                let counted = jpeg.count(interval, window, (jpeg.luma(), &chroma));
                assert_eq!(counted.unwrap(), Some(whole));
            }
        }
    }
}
