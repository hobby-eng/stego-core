//! Writing without shift, its last step: chroma coefficients, which no record reads, move by one
//! until the scans code to their old length. Byte stuffing makes any bit shift change the bytes
//! after it unpredictably, so each move is counted exactly, over its window and from a table of
//! what the rest of its interval codes to. No coefficient becomes or stops being zero, and no sign
//! changes. Details: docs/TECHNICAL.md, "Writing without shift".

use std::ops::Range;

use super::bits::Writer;
use super::syntax::{COEFFICIENTS, Frame, Scan, ZIGZAG};
use super::{Jpeg, blocks_of, encode_block, scan_bytes, tables, units};
use crate::StegoError;
use crate::progress::{self, Monitor};

/// Coding units in one window.
const WINDOW: usize = 64;
/// Moves tried in one window.
const TRIES: usize = 64;
/// The most chroma coefficients one photo may have moved.
const MOST_MOVES: usize = 256;
/// Windows looked through for a move that closes the difference at once; the best one seen is
/// then taken.
const LOOK: usize = 32;
/// Bits a window's count runs past its end, so that the bits then waiting are none of its own.
const SETTLE: u64 = 8;
/// A count of the rest not known.
const UNKNOWN: usize = usize::MAX;

/// One chroma move: (chroma plane, position, new value).
type Move = (usize, usize, i16);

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
    /// length. Fails with [`StegoError::LengthNotKept`] when chroma moves cannot close the
    /// difference: a greyscale photo, or a difference beyond [`MOST_MOVES`] moves.
    pub(crate) fn encode_kept(
        &self,
        luma: &[i16],
        monitor: &dyn Monitor,
    ) -> Result<Vec<u8>, StegoError> {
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
            self.close((luma, &mut chroma), difference, monitor)?;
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
        for (scan, &padding) in self.plan.scans.iter().zip(&self.padding) {
            sum += scan_bytes(&self.plan.frame, scan, &planes, padding)?;
        }
        Ok(sum)
    }

    /// Moves chroma until the scans are `difference` bytes shorter than coded now.
    fn close(
        &self,
        (luma, chroma): (&[i16], &mut [Vec<i16>]),
        mut difference: i64,
        monitor: &dyn Monitor,
    ) -> Result<(), StegoError> {
        let mut intervals = self.intervals()?;
        let mut order: Vec<(usize, usize)> = Vec::new();
        for (index, interval) in intervals.iter_mut().enumerate() {
            self.measure(interval, (luma, chroma), monitor)?;
            order
                .try_reserve(interval.windows.len())
                .map_err(|_| StegoError::Memory)?;
            order.extend((0..interval.windows.len()).map(|window| (index, window)));
        }
        spread(&mut order, self.bytes.len());
        let (mut moves, mut since, mut cursor) = (0, 0, 0);
        let mut best: Option<(i64, usize, Move)> = None;
        while difference != 0 && moves < MOST_MOVES && !order.is_empty() {
            if since >= order.len() && best.is_none() {
                break;
            }
            progress::check(monitor)?;
            let (index, window) = order[cursor];
            cursor = (cursor + 1) % order.len();
            since += 1;
            if let Some((remaining, chosen)) =
                self.best_in(&intervals[index], window, luma, chroma, difference)?
                && best.is_none_or(|(left, ..)| remaining.abs() < left.abs())
            {
                best = Some((remaining, index, chosen));
            }
            let ready = best.is_some_and(|(left, ..)| left == 0)
                || since % LOOK == 0
                || since >= order.len();
            if let Some((remaining, index, (plane, position, value))) = best.take_if(|_| ready) {
                chroma[plane][position] = value;
                moves += 1;
                difference = remaining;
                since = 0;
                self.measure(&mut intervals[index], (luma, chroma), monitor)?;
            }
        }
        if difference == 0 {
            Ok(())
        } else {
            Err(StegoError::LengthNotKept)
        }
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
        monitor: &dyn Monitor,
    ) -> Result<(), StegoError> {
        progress::check(monitor)?;
        let (frame, scan) = (&self.plan.frame, &self.plan.scans[interval.scan]);
        let (padding, planes) = (self.padding[interval.scan], planes(luma, chroma));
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
            code_unit(frame, scan, &planes, unit, &mut writer, &mut predictions)?;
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
        for (window, &reach) in interval.windows.iter_mut().zip(&reach) {
            window.reach = reach;
            window.rest = [UNKNOWN; 8];
        }
        if reach.iter().all(|&r| r == end) {
            return Ok(());
        }
        // A pass begun with `shift` filler bits leaves `shift` more bits waiting everywhere.
        for shift in 0..8 {
            progress::check(monitor)?;
            let mut writer = Writer::counter().padding(padding);
            writer.put(0, shift);
            predictions.fill(0);
            let mut marks: Vec<(usize, usize, u8)> = Vec::new();
            let mut next = 0;
            for unit in interval.units.clone() {
                code_unit(frame, scan, &planes, unit, &mut writer, &mut predictions)?;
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
            code_unit(frame, scan, &planes, unit, &mut writer, &mut predictions)?;
        }
        if window.reach == interval.units.end {
            return Ok(Some(writer.counted()));
        }
        let rest = window.rest[usize::from(writer.waiting())];
        Ok((rest != UNKNOWN).then(|| writer.written() + rest))
    }

    /// The move of window `window` that brings `difference` nearest zero, with what is left of
    /// it; `None` when none brings it nearer.
    fn best_in(
        &self,
        interval: &Interval,
        window: usize,
        luma: &[i16],
        chroma: &mut [Vec<i16>],
        difference: i64,
    ) -> Result<Option<(i64, Move)>, StegoError> {
        let window = &interval.windows[window];
        let Some(before) = self.count(interval, window, (luma, chroma))? else {
            return Ok(None);
        };
        let scan = &self.plan.scans[interval.scan];
        let mut best: Option<(i64, Move)> = None;
        for candidate in moves_in(&self.plan.frame, scan, window.units.clone(), chroma) {
            let (plane, position, value) = candidate;
            let old = chroma[plane][position];
            chroma[plane][position] = value;
            let after = self.count(interval, window, (luma, chroma));
            chroma[plane][position] = old;
            // A value the tables cannot code is no candidate.
            let Ok(Some(after)) = after else {
                continue;
            };
            let remaining = difference + after as i64 - before as i64;
            if remaining.abs() < best.map_or(difference.abs(), |(left, _)| left.abs()) {
                best = Some((remaining, candidate));
                if remaining == 0 {
                    break;
                }
            }
        }
        Ok(best)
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
    frame: &Frame,
    scan: &Scan,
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
        encode_block(writer, dc, ac, &mut predictions[slot], source)?;
    }
    Ok(())
}

/// Puts `items` in an order spread over them: a fixed permutation from `seed`, so that the same
/// photo and record give one file.
fn spread<T>(items: &mut [T], seed: usize) {
    // Fisher–Yates with a xorshift generator: spread, not secret.
    let mut state = (seed as u64) | 1;
    for i in (1..items.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        items.swap(i, (state % (i as u64 + 1)) as usize);
    }
}

/// Up to [`TRIES`] chroma moves in `units` of `scan`. In each block two AC coefficients: the
/// highest-frequency non-zero one, and the highest-frequency one of magnitude two or more, which
/// can also shorten the code; each one step away from zero and, when that keeps it non-zero, one
/// step toward it.
fn moves_in(frame: &Frame, scan: &Scan, units: Range<usize>, chroma: &[Vec<i16>]) -> Vec<Move> {
    let mut out = Vec::new();
    let mut blocks = Vec::new();
    for unit in units {
        blocks_of(frame, scan, unit, &mut blocks);
        for &(slot, block) in &blocks {
            let component = scan.selectors[slot].component;
            let Some(plane) = component.checked_sub(1).and_then(|c| chroma.get(c)) else {
                continue;
            };
            let start = block * COEFFICIENTS;
            let highest = |least: i16| {
                ZIGZAG[1..].iter().rev().find_map(|&k| {
                    let value = *plane.get(start + k)?;
                    (value.abs() >= least).then_some((start + k, value))
                })
            };
            let (last, large) = (highest(1), highest(2));
            for (position, value) in [last, large.filter(|&found| Some(found) != last)]
                .into_iter()
                .flatten()
            {
                let away = value.signum();
                out.push((component - 1, position, value + away));
                if value.abs() >= 2 {
                    out.push((component - 1, position, value - away));
                }
            }
            if out.len() >= TRIES {
                out.truncate(TRIES);
                return out;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cover;
    use crate::progress::Unmonitored;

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

    /// The luminance with every 300th non-zero AC coefficient one step further from zero: a few
    /// dozen bytes longer, about as a steered record leaves a large photo.
    fn longer(jpeg: &Jpeg) -> Vec<i16> {
        let mut luma = jpeg.luma().to_vec();
        let mut seen = 0;
        for (i, value) in luma.iter_mut().enumerate() {
            if i % COEFFICIENTS != 0 && *value != 0 {
                seen += 1;
                if seen % 300 == 0 {
                    *value += value.signum();
                }
            }
        }
        luma
    }

    #[test]
    fn a_changed_scan_keeps_its_length_and_its_keys_salt() {
        for restart in [0, 4] {
            let bytes = photo(restart);
            let jpeg = Jpeg::read(bytes.clone()).unwrap();
            let luma = longer(&jpeg);
            let longer = jpeg.encode(&luma).unwrap().len() as i64 - bytes.len() as i64;
            assert!((1..=40).contains(&longer), "restart {restart}: {longer}");
            let kept = jpeg.encode_kept(&luma, &Unmonitored).unwrap();
            assert_eq!(kept.len(), bytes.len(), "restart {restart}");
            let again = Jpeg::read(kept.clone()).unwrap();
            assert_eq!(again.luma(), &luma[..]);
            assert!((1..3).any(|i| again.plane(i) != jpeg.plane(i)));
            let (before, after) = (Cover::new(bytes).unwrap(), Cover::new(kept).unwrap());
            assert_eq!(before.context(), after.context());
        }
    }

    /// A host that has asked every job to stop.
    struct Stopping;

    impl Monitor for Stopping {
        fn progress(&self, _: crate::Progress) {}

        fn stopped(&self) -> bool {
            true
        }
    }

    #[test]
    fn the_fitting_stops_when_the_host_asks() {
        let jpeg = Jpeg::read(photo(0)).unwrap();
        let luma = longer(&jpeg);
        assert_eq!(
            jpeg.encode_kept(&luma, &Stopping).err(),
            Some(StegoError::Stopped)
        );
    }

    #[test]
    fn every_window_s_count_is_the_count_of_a_whole_pass() {
        let jpeg = Jpeg::read(photo(0)).unwrap();
        let chroma: Vec<Vec<i16>> = jpeg.planes[1..].to_vec();
        let whole = jpeg.scans_bytes(jpeg.luma(), &chroma).unwrap();
        let mut intervals = jpeg.intervals().unwrap();
        assert_eq!(intervals.len(), 1);
        for interval in &mut intervals {
            jpeg.measure(interval, (jpeg.luma(), &chroma), &Unmonitored)
                .unwrap();
            assert!(interval.windows.len() > 1);
            for window in &interval.windows {
                let counted = jpeg.count(interval, window, (jpeg.luma(), &chroma));
                assert_eq!(counted.unwrap(), Some(whole));
            }
        }
    }
}
