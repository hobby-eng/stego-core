//! Progressive scans (T.81 annex G), read and written as libjpeg writes them: the coefficients
//! come in bands and bit by bit, runs of ended blocks are joined, and every Huffman table is made
//! for the symbols its scans hold. A changed photo therefore gets new tables, as the encoder would
//! have made them: with the old ones a code could be missing, or the tables would no longer be the
//! best ones for their scans and show the change. Only a table that codes everything its scans
//! could hold, the same in every photo of its encoder, stays as it is.

use super::bits::{Reader, Writer, category};
use super::edit::Patch;
use super::huffman::{Huffman, Order, Tally};
use super::syntax::{Band, COEFFICIENTS, Frame, Plan, Scan, ZIGZAG};
use super::{AC_CATEGORY_MAX, DC_CATEGORY_MAX, Padding, ZRL, ZRL_RUN, blocks_of, symbol, units};
use crate::{Damage, StegoError};
use std::collections::{BTreeMap, BTreeSet};

/// Longest run of ended blocks one symbol tells (T.81 G.1.2.2).
const MOST_ENDED: u32 = 0x7FFF;
/// Correction bits that libjpeg lets wait for a run of ended blocks: with more it ends the run
/// (its MAX_CORR_BITS of 1,000, less a block's coefficients but one).
const MOST_WAITING: usize = 1000 - COEFFICIENTS + 1;

const CORRUPT: StegoError = StegoError::Damaged(Damage::Corrupt);

/// Reads the part of `block` that the scan's band holds. `ended` counts the blocks still to come
/// that a run of ended blocks covers.
pub(super) fn decode_block(
    reader: &mut Reader<'_>,
    (scan, slot, band): (&Scan, usize, &Band),
    prediction: &mut i32,
    ended: &mut u32,
    block: &mut [i16],
) -> Result<(), StegoError> {
    let selector = scan.selectors.get(slot).ok_or(StegoError::Jpeg)?;
    if band.first == 0 {
        if band.high > 0 {
            if reader.bit()? == 1 {
                block[0] |= 1 << band.low;
            }
            return Ok(());
        }
        let table = scan.dc[selector.dc].as_ref().ok_or(StegoError::Jpeg)?;
        let size = table.decode(reader)?;
        if size > DC_CATEGORY_MAX {
            return Err(CORRUPT);
        }
        *prediction += reader.amplitude(size)?;
        block[0] = i16::try_from(*prediction << band.low).map_err(|_| CORRUPT)?;
        return Ok(());
    }
    let table = scan.ac[selector.ac].as_ref().ok_or(StegoError::Jpeg)?;
    if band.high == 0 {
        first_ac(reader, table, band, ended, block)
    } else {
        refine_ac(reader, table, band, ended, block)
    }
}

/// The blocks a run of ended blocks of category `run` covers, this one included (T.81 G.1.2.2).
fn ended_blocks(reader: &mut Reader<'_>, run: usize) -> Result<u32, StegoError> {
    // `run` is below 15 here.
    Ok((1 << run) + reader.take(run as u8)?)
}

fn first_ac(
    reader: &mut Reader<'_>,
    table: &Huffman,
    band: &Band,
    ended: &mut u32,
    block: &mut [i16],
) -> Result<(), StegoError> {
    if *ended > 0 {
        *ended -= 1;
        return Ok(());
    }
    let mut k = band.first;
    while k <= band.last {
        let rs = table.decode(reader)?;
        let (run, size) = (usize::from(rs >> 4), rs & 15);
        if size == 0 {
            if rs != ZRL {
                *ended = ended_blocks(reader, run)? - 1;
                return Ok(());
            }
            k += ZRL_RUN;
            continue;
        }
        k += run;
        if k > band.last || size + band.low > AC_CATEGORY_MAX {
            return Err(CORRUPT);
        }
        let value = reader.amplitude(size)? << band.low;
        block[ZIGZAG[k]] = i16::try_from(value).map_err(|_| CORRUPT)?;
        k += 1;
    }
    Ok(())
}

/// Reads the correction bit of a coefficient that earlier scans made nonzero.
fn correct(reader: &mut Reader<'_>, value: &mut i16, low: u8) -> Result<(), StegoError> {
    if reader.bit()? == 1 {
        // The bit is still zero in the magnitude, which stays below 1,024.
        *value += value.signum() << low;
    }
    Ok(())
}

fn refine_ac(
    reader: &mut Reader<'_>,
    table: &Huffman,
    band: &Band,
    ended: &mut u32,
    block: &mut [i16],
) -> Result<(), StegoError> {
    let mut k = band.first;
    while *ended == 0 && k <= band.last {
        let rs = table.decode(reader)?;
        let (mut run, size) = (usize::from(rs >> 4), rs & 15);
        let new = match size {
            0 if rs != ZRL => {
                *ended = ended_blocks(reader, run)?;
                break;
            }
            0 => 0,
            // No AC coefficient of an 8-bit photo reaches 1,024.
            1 if band.low >= AC_CATEGORY_MAX => return Err(CORRUPT),
            1 if reader.bit()? == 1 => 1 << band.low,
            1 => -(1 << band.low),
            _ => return Err(CORRUPT),
        };
        // The run counts coefficients that are still zero; the others take their bits on the way.
        while k <= band.last {
            let value = &mut block[ZIGZAG[k]];
            if *value != 0 {
                correct(reader, value, band.low)?;
            } else if run == 0 {
                *value = new;
                break;
            } else {
                run -= 1;
            }
            k += 1;
        }
        if k > band.last && new != 0 {
            return Err(CORRUPT);
        }
        k += 1;
    }
    if *ended > 0 {
        for &index in ZIGZAG.get(k..=band.last).unwrap_or_default() {
            if block[index] != 0 {
                correct(reader, &mut block[index], band.low)?;
            }
        }
        *ended -= 1;
    }
    Ok(())
}

/// Where a scan's symbols and bits go: into the counts its tables are made from, or into the file.
trait Sink {
    /// One symbol of the table that selector `slot` names.
    fn symbol(&mut self, slot: usize, symbol: u8) -> Result<(), StegoError>;
    /// The low `count` bits of `value`.
    fn bits(&mut self, value: u32, count: u8);
    /// The end of a restart interval, with another after it.
    fn next_interval(&mut self);
}

/// Counts symbols by the table definition they are coded with.
struct Counter<'a> {
    tallies: &'a mut BTreeMap<usize, Tally>,
    band: &'a Band,
}

impl Sink for Counter<'_> {
    fn symbol(&mut self, slot: usize, symbol: u8) -> Result<(), StegoError> {
        let table = self.band.table(slot)?;
        self.tallies.entry(table).or_default().add(symbol);
        Ok(())
    }

    fn bits(&mut self, _: u32, _: u8) {}

    fn next_interval(&mut self) {}
}

/// Writes the scan with its tables, each interval padded and followed by what the file has there.
struct Coded<'a> {
    writer: Writer,
    file: &'a [u8],
    tables: &'a BTreeMap<usize, Huffman>,
    band: &'a Band,
    padding: &'a Padding,
    interval: usize,
}

impl Sink for Coded<'_> {
    fn symbol(&mut self, slot: usize, symbol: u8) -> Result<(), StegoError> {
        let table = self.tables.get(&self.band.table(slot)?);
        let (code, length) = table
            .and_then(|table| table.code(symbol))
            .ok_or(StegoError::Coding)?;
        self.writer.put(u32::from(code), length);
        Ok(())
    }

    fn bits(&mut self, value: u32, count: u8) {
        self.writer.put(value, count);
    }

    fn next_interval(&mut self) {
        self.rest();
        self.interval += 1;
        self.writer.restart();
        self.writer.pad_with(self.padding.fill(self.interval));
    }
}

impl Coded<'_> {
    fn rest(&mut self) {
        if let Some(rest) = self.padding.rest(self.file, self.interval) {
            self.writer.as_found(rest);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        self.rest();
        if self.padding.terminal_restart {
            self.writer.restart();
        }
        self.writer.finish()
    }
}

/// The run of ended blocks an AC scan has not told yet, and the correction bits that follow it.
#[derive(Default)]
struct Waiting {
    ended: u32,
    bits: Vec<u8>,
}

impl Waiting {
    /// Tells the run, if there is one, and its correction bits.
    fn tell(&mut self, sink: &mut impl Sink) -> Result<(), StegoError> {
        if self.ended == 0 {
            return Ok(());
        }
        // The run is below 2^15, so its category is below 15.
        let size = self.ended.ilog2() as u8;
        sink.symbol(0, size << 4)?;
        sink.bits(self.ended & ((1 << size) - 1), size);
        self.ended = 0;
        put_bits(sink, &mut self.bits);
        Ok(())
    }
}

fn put_bits(sink: &mut impl Sink, bits: &mut Vec<u8>) {
    for bit in bits.drain(..) {
        sink.bits(u32::from(bit), 1);
    }
}

/// Codes every unit of `scan` from `planes` into `sink`.
fn code(
    (frame, scan, band): (&Frame, &Scan, &Band),
    planes: &[&[i16]],
    sink: &mut impl Sink,
) -> Result<(), StegoError> {
    let mut predictions = vec![0_i32; scan.selectors.len()];
    let mut waiting = Waiting::default();
    let mut blocks = Vec::new();
    for unit in 0..units(frame, scan) {
        if scan.restart != 0 && unit != 0 && unit % scan.restart == 0 {
            waiting.tell(sink)?;
            sink.next_interval();
            predictions.fill(0);
        }
        blocks_of(frame, scan, unit, &mut blocks);
        for &(slot, block) in &blocks {
            let start = block * COEFFICIENTS;
            let source = planes[scan.selectors[slot].component]
                .get(start..start + COEFFICIENTS)
                .ok_or(StegoError::Coding)?;
            match (band.first, band.high) {
                (0, 0) => code_dc(source[0], (slot, band), &mut predictions[slot], sink)?,
                (0, _) => sink.bits((i32::from(source[0]) >> band.low).cast_unsigned() & 1, 1),
                (_, 0) => code_first_ac(source, band, &mut waiting, sink)?,
                _ => code_refined_ac(source, band, &mut waiting, sink)?,
            }
        }
    }
    waiting.tell(sink)
}

/// The bits of `value`, already shifted, in category `size`.
fn amplitude(sink: &mut impl Sink, value: i32, size: u8) {
    let bits = if value < 0 { value - 1 } else { value };
    sink.bits(bits.cast_unsigned() & ((1 << size) - 1), size);
}

fn code_dc(
    value: i16,
    (slot, band): (usize, &Band),
    prediction: &mut i32,
    sink: &mut impl Sink,
) -> Result<(), StegoError> {
    let value = i32::from(value) >> band.low;
    let difference = value - *prediction;
    *prediction = value;
    let size = category(difference);
    if size > DC_CATEGORY_MAX {
        return Err(StegoError::Coding);
    }
    sink.symbol(slot, size)?;
    amplitude(sink, difference, size);
    Ok(())
}

/// `value` without its `low` lowest bits, rounded towards zero (T.81 G.1.2.1).
fn shifted(value: i16, low: u8) -> i32 {
    i32::from(value) / (1 << low)
}

fn code_first_ac(
    block: &[i16],
    band: &Band,
    waiting: &mut Waiting,
    sink: &mut impl Sink,
) -> Result<(), StegoError> {
    let mut run = 0;
    for &index in &ZIGZAG[band.first..=band.last] {
        let value = shifted(block[index], band.low);
        if value == 0 {
            run += 1;
            continue;
        }
        waiting.tell(sink)?;
        while run >= ZRL_RUN {
            sink.symbol(0, ZRL)?;
            run -= ZRL_RUN;
        }
        let size = category(value);
        if size > AC_CATEGORY_MAX {
            return Err(StegoError::Coding);
        }
        sink.symbol(0, symbol(run, size))?;
        amplitude(sink, value, size);
        run = 0;
    }
    if run > 0 {
        waiting.ended += 1;
        if waiting.ended == MOST_ENDED {
            waiting.tell(sink)?;
        }
    }
    Ok(())
}

fn code_refined_ac(
    block: &[i16],
    band: &Band,
    waiting: &mut Waiting,
    sink: &mut impl Sink,
) -> Result<(), StegoError> {
    let value = |k: usize| shifted(block[ZIGZAG[k]], band.low);
    // The last coefficient this scan makes nonzero; runs of zeros after it need no symbol.
    let last_new = (band.first..=band.last)
        .rev()
        .find(|&k| value(k).abs() == 1);
    let mut run = 0;
    let mut bits = Vec::new();
    for k in band.first..=band.last {
        let value = value(k);
        if value == 0 {
            run += 1;
            continue;
        }
        while run >= ZRL_RUN && last_new.is_some_and(|last| k <= last) {
            waiting.tell(sink)?;
            sink.symbol(0, ZRL)?;
            run -= ZRL_RUN;
            put_bits(sink, &mut bits);
        }
        if value.abs() > 1 {
            // The lowest bit of the magnitude.
            bits.push((value.unsigned_abs() & 1) as u8);
            continue;
        }
        waiting.tell(sink)?;
        sink.symbol(0, symbol(run, 1))?;
        sink.bits(u32::from(value > 0), 1);
        put_bits(sink, &mut bits);
        run = 0;
    }
    if run > 0 || !bits.is_empty() {
        waiting.ended += 1;
        waiting.bits.append(&mut bits);
        if waiting.ended == MOST_ENDED || waiting.bits.len() > MOST_WAITING {
            waiting.tell(sink)?;
        }
    }
    Ok(())
}

/// Whether `table` codes the whole family of symbols of `band`: every run with every size its bit
/// position allows, those included that a scan of its length or parameters never uses. A table
/// that lacks one of them, though enough for the photo's own scans, is not taken for a fixed one.
fn complete(table: &Huffman, band: &Band) -> bool {
    if band.first == 0 {
        return (0..=DC_CATEGORY_MAX).all(|size| table.has(size));
    }
    let largest = if band.high == 0 { AC_CATEGORY_MAX } else { 1 };
    // Size 0 tells a run of ended blocks, or sixteen zeros after a run of 15.
    (0..ZRL_RUN).all(|run| (0..=largest).all(|size| table.has(symbol(run, size))))
}

/// How a photo's encoder made its tables.
#[derive(Clone)]
pub(super) struct Making {
    order: Order,
    /// The definitions of the tables that stay as they are.
    fixed: BTreeSet<usize>,
}

impl Making {
    /// Reads it from the photo's own tables and the `tallies` of its scans: the first order that
    /// gives every table back, but for the complete ones that are not the best for their scans.
    fn read(
        file: &[u8],
        plan: &Plan,
        tallies: &BTreeMap<usize, Tally>,
    ) -> Result<Self, StegoError> {
        for order in Order::ALL {
            let mut making = Self {
                order,
                fixed: BTreeSet::new(),
            };
            let mut all = true;
            for (&index, tally) in tallies {
                let own = &file[plan.definitions[index].place.clone()];
                if tally.best_table(order)? == own {
                    continue;
                }
                let table = Huffman::read(own)?.0;
                all = bands(plan)
                    .filter(|(_, band)| band.uses(index))
                    .all(|(_, band)| complete(&table, band));
                if !all {
                    break;
                }
                making.fixed.insert(index);
            }
            if all {
                return Ok(making);
            }
        }
        Err(StegoError::NotReproducible)
    }
}

/// The progressive scans of `plan`, each with its band.
fn bands(plan: &Plan) -> impl Iterator<Item = (&Scan, &Band)> {
    plan.scans
        .iter()
        .filter_map(|scan| Some((scan, scan.band.as_ref()?)))
}

/// Every scan coded again from `planes`, then every DHT segment with the tables made for them, and
/// how the tables were made: as `making` says, or, for a photo's own planes, as they show
/// ([`Making::read`]). A table no scan uses stays as it is.
pub(super) fn patches(
    file: &[u8],
    plan: &Plan,
    planes: &[&[i16]],
    padding: &[Padding],
    making: Option<&Making>,
) -> Result<(Vec<Patch>, Making), StegoError> {
    let mut tallies = BTreeMap::new();
    for (scan, band) in bands(plan) {
        let mut counter = Counter {
            tallies: &mut tallies,
            band,
        };
        code((&plan.frame, scan, band), planes, &mut counter)?;
    }
    let mut bodies = BTreeMap::new();
    let making = match making {
        Some(making) => making.clone(),
        None => Making::read(file, plan, &tallies)?,
    };
    for (index, tally) in tallies {
        let body = if making.fixed.contains(&index) {
            file[plan.definitions[index].place.clone()].to_vec()
        } else {
            tally.best_table(making.order)?
        };
        bodies.insert(index, body);
    }
    Ok((coded_with(file, plan, planes, padding, &bodies)?, making))
}

/// Every scan coded with the tables `bodies` gives, by definition, and the DHT segments that
/// define them.
fn coded_with(
    file: &[u8],
    plan: &Plan,
    planes: &[&[i16]],
    padding: &[Padding],
    bodies: &BTreeMap<usize, Vec<u8>>,
) -> Result<Vec<Patch>, StegoError> {
    let mut tables = BTreeMap::new();
    for (&index, body) in bodies {
        tables.insert(index, Huffman::read(body)?.0);
    }
    let mut out = Vec::with_capacity(plan.scans.len());
    for ((scan, band), padding) in bands(plan).zip(padding) {
        let size_hint = scan.entropy.len();
        let mut coded = Coded {
            writer: Writer::with_capacity(size_hint + size_hint / 32).padding(padding.fill(0)),
            file,
            tables: &tables,
            band,
            padding,
            interval: 0,
        };
        code((&plan.frame, scan, band), planes, &mut coded)?;
        out.push(Patch {
            range: scan.entropy.clone(),
            bytes: coded.finish(),
        });
    }
    let indexed: Vec<_> = plan.definitions.iter().enumerate().collect();
    for segment in indexed.chunk_by(|a, b| a.1.segment == b.1.segment) {
        if !segment.iter().any(|(index, _)| bodies.contains_key(index)) {
            continue;
        }
        let mut bytes = vec![0; 2];
        for (index, definition) in segment {
            bytes.push(file[definition.place.start - 1]);
            match bodies.get(index) {
                Some(body) => bytes.extend_from_slice(body),
                None => bytes.extend_from_slice(&file[definition.place.clone()]),
            }
        }
        let length = u16::try_from(bytes.len()).map_err(|_| StegoError::Coding)?;
        bytes[..2].copy_from_slice(&length.to_be_bytes());
        out.push(Patch {
            range: segment[0].1.segment.start - 2..segment[0].1.segment.end,
            bytes,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::{Jpeg, edit::apply};
    use super::*;

    /// jpegtran's own progressive script, and one of many scans with restart markers, a
    /// luminance of three refinements and tables that several scans of a component follow.
    const PHOTOS: [&[u8]; 2] = [
        include_bytes!("../../tests/data/progressive.jpg"),
        include_bytes!("../../tests/data/progressive-restarts.jpg"),
    ];

    /// `jpeg` coded with other tables: `body` gives each, from its scans' band and its tally.
    fn recoded(jpeg: &Jpeg, body: impl Fn(&Band, &Tally) -> Vec<u8>) -> Vec<u8> {
        let planes: Vec<&[i16]> = jpeg.planes.iter().map(Vec::as_slice).collect();
        let mut bodies = BTreeMap::new();
        for (scan, band) in bands(&jpeg.plan) {
            let mut tallies = BTreeMap::new();
            let mut counter = Counter {
                tallies: &mut tallies,
                band,
            };
            code((&jpeg.plan.frame, scan, band), &planes, &mut counter).unwrap();
            // libjpeg writes a new table for every scan that needs one.
            for (index, tally) in tallies {
                assert!(bodies.insert(index, body(band, &tally)).is_none());
            }
        }
        let (file, plan) = (&jpeg.bytes, &jpeg.plan);
        let patches = coded_with(file, plan, &planes, &jpeg.padding, &bodies).unwrap();
        apply(file, patches).unwrap()
    }

    /// `jpeg`'s luminance with every hundredth coefficient of 2 and more moved by one.
    fn moved(jpeg: &Jpeg) -> Vec<i16> {
        let mut luma = jpeg.luma().to_vec();
        let large = (0..luma.len()).filter(|&i| i % COEFFICIENTS != 0);
        let large: Vec<usize> = large.filter(|&i| luma[i].abs() > 1).collect();
        for &i in large.iter().step_by(100) {
            luma[i] += luma[i].signum();
        }
        luma
    }

    /// A photo whose tables Photoshop's order made comes back, and is written with it again.
    #[test]
    fn photoshop_s_order_is_recognized_and_kept() {
        for bytes in PHOTOS {
            let own = Jpeg::read(bytes.to_vec()).unwrap();
            assert_eq!(own.making.as_ref().unwrap().order, Order::Libjpeg);
            let edited = recoded(&own, |_, tally| tally.best_table(Order::Photoshop).unwrap());
            assert_ne!(edited, bytes);
            let jpeg = Jpeg::read(edited).unwrap();
            assert_eq!(jpeg.making.as_ref().unwrap().order, Order::Photoshop);
            assert_eq!(jpeg.planes, own.planes);
            let luma = moved(&jpeg);
            let again = Jpeg::read(jpeg.encode(&luma).unwrap()).unwrap();
            assert_eq!(again.making.as_ref().unwrap().order, Order::Photoshop);
            assert_eq!(again.luma(), luma);
        }
    }

    /// Tables that code everything a scan could hold stay byte for byte; one that lacks a symbol
    /// and is not the best for its scan is no table this crate could make again.
    #[test]
    fn complete_tables_stay_and_others_are_refused() {
        /// Codes of eight bits for `symbols`, fewer than 255.
        fn flat(symbols: Vec<u8>) -> Vec<u8> {
            let mut body = vec![0; 16];
            body[7] = symbols.len() as u8;
            body.extend(symbols);
            body
        }
        fn all(band: &Band) -> Vec<u8> {
            let sizes = match (band.first, band.high) {
                (0, _) => return (0..=DC_CATEGORY_MAX).collect(),
                (_, 0) => 0..=AC_CATEGORY_MAX,
                _ => 0..=1,
            };
            sizes
                .flat_map(|size| (0..ZRL_RUN).map(move |run| symbol(run, size)))
                .collect()
        }
        for bytes in PHOTOS {
            let own = Jpeg::read(bytes.to_vec()).unwrap();
            let jpeg = Jpeg::read(recoded(&own, |band, _| flat(all(band)))).unwrap();
            let luma = moved(&jpeg);
            let new = jpeg.encode(&luma).unwrap();
            let again = Jpeg::read(new).unwrap();
            assert_eq!(again.luma(), luma);
            let tables = |jpeg: &Jpeg| -> Vec<Vec<u8>> {
                let places = jpeg.plan.definitions.iter();
                places
                    .map(|d| jpeg.bytes[d.place.clone()].to_vec())
                    .collect()
            };
            assert_eq!(tables(&again), tables(&jpeg));
            // Without the longest run of ended blocks, which no scan here needs.
            let lacking = recoded(&own, |band, _| {
                let mut symbols = all(band);
                symbols.retain(|&symbol| band.first == 0 || symbol != 0xE0);
                flat(symbols)
            });
            assert_eq!(Jpeg::read(lacking).err(), Some(StegoError::NotReproducible));
        }
    }

    /// Runs of ended blocks as long as one symbol tells, and as many correction bits as may wait,
    /// come back from their codes.
    #[test]
    fn long_runs_of_ended_blocks_come_back() {
        let band = |high, low| Band::whole(high, low);
        // More empty blocks than one run holds, then a value; and blocks of corrections alone.
        let mut first = vec![0_i16; (MOST_ENDED as usize + 40) * COEFFICIENTS];
        let end = first.len() - 1;
        first[end] = -5;
        let refined: Vec<i16> = (0..60 * COEFFICIENTS)
            .map(|i| [0, 2, 0, -3, 5, 0, -1][i * i % 7])
            .collect();
        for (plane, band) in [(first, band(0, 0)), (refined, band(1, 0))] {
            let mut sink = Kept::default();
            let mut waiting = Waiting::default();
            for block in plane.as_chunks::<COEFFICIENTS>().0 {
                if band.high == 0 {
                    code_first_ac(block, &band, &mut waiting, &mut sink).unwrap();
                } else {
                    code_refined_ac(block, &band, &mut waiting, &mut sink).unwrap();
                }
            }
            waiting.tell(&mut sink).unwrap();
            let table = Huffman::read(&sink.tally.best_table(Order::Libjpeg).unwrap());
            let table = table.unwrap().0;
            let mut writer = Writer::with_capacity(64);
            for &(value, count, symbol) in &sink.items {
                let (value, count) = match symbol {
                    true => {
                        let (code, length) = table.code(value as u8).unwrap();
                        (u32::from(code), length)
                    }
                    false => (value, count),
                };
                writer.put(value, count);
            }
            let coded = writer.finish();
            let clean = &super::super::bits::intervals(&coded, 1).unwrap()[0].data;
            let (mut reader, mut ended) = (Reader::new(clean), 0);
            for (index, block) in plane.as_chunks::<COEFFICIENTS>().0.iter().enumerate() {
                let mut read = [0_i16; COEFFICIENTS];
                if band.high == 0 {
                    first_ac(&mut reader, &table, &band, &mut ended, &mut read).unwrap();
                } else {
                    for (read, value) in read.iter_mut().zip(block) {
                        *read = value / 2 * 2;
                    }
                    read[0] = 0;
                    refine_ac(&mut reader, &table, &band, &mut ended, &mut read).unwrap();
                }
                assert_eq!(read[1..], block[1..], "block {index}");
            }
            assert_eq!(ended, 0);
        }
    }

    /// No AC coefficient reaches 1,024, in whichever scan it first shows.
    #[test]
    fn a_coefficient_beyond_eight_bit_photos_is_corrupt() {
        // Codes 0 and 10 for the symbols 0x01 and 0x0A.
        let mut body = vec![0; 16];
        (body[0], body[1]) = (1, 1);
        body.extend([0x01, 0x0A]);
        let table = Huffman::read(&body).unwrap().0;
        let read = |high: u8, low: u8, bits: u8| {
            let (data, band) = ([bits, 0, 0], Band::whole(high, low));
            let mut block = [0_i16; COEFFICIENTS];
            let (mut reader, mut ended) = (Reader::new(&data), 0);
            if high == 0 {
                first_ac(&mut reader, &table, &band, &mut ended, &mut block)
            } else {
                refine_ac(&mut reader, &table, &band, &mut ended, &mut block)
            }
        };
        assert_eq!(read(11, 10, 0), Err(CORRUPT));
        assert_eq!(read(0, 1, 0b1000_0000), Err(CORRUPT));
        assert_eq!(read(0, 10, 0), Err(CORRUPT));
    }

    /// Symbols and bits in the order a scan gives them, the symbols marked and counted.
    #[derive(Default)]
    struct Kept {
        tally: Tally,
        items: Vec<(u32, u8, bool)>,
    }

    impl Sink for Kept {
        fn symbol(&mut self, _: usize, symbol: u8) -> Result<(), StegoError> {
            self.tally.add(symbol);
            self.items.push((u32::from(symbol), 0, true));
            Ok(())
        }

        fn bits(&mut self, value: u32, count: u8) {
            self.items.push((value, count, false));
        }

        fn next_interval(&mut self) {}
    }
}
