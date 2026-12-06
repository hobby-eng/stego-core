//! Baseline JPEG at the level of quantized coefficients, re-encoded with the file's own tables, so
//! changed coefficients are written without touching any other byte. A file is admitted only when
//! its unchanged coefficients encode back to its exact bytes; otherwise a rewrite would show.

mod bits;
mod container;
mod edit;
mod huffman;
mod kept;
mod length;
pub(crate) use length::UNCODABLE;
mod syntax;

use crate::StegoError;
use crate::memory::Sizes;
use bits::{Reader, Writer, category};
use container::Container;
pub(crate) use container::{Tail, Trailer};
use edit::Patch;
use huffman::Huffman;
pub(crate) use syntax::{COEFFICIENTS, Frame, ZIGZAG};
use syntax::{Plan, Scan};

/// Fewest coded bits a block can take: one Huffman code for DC and one for AC.
const MIN_BLOCK_BITS: u128 = 2;

/// Coefficients of a component's MCU-padded plane, counted in 64 bits on every target.
fn plane_length(c: &syntax::Component) -> u64 {
    c.stride as u64 * c.padded_rows as u64 * COEFFICIENTS as u64
}

/// What a job's memory follows in a photo of this frame and file size.
fn sizes(frame: &Frame, file_bytes: usize) -> Sizes {
    let (wide, high) = frame.full_blocks();
    Sizes {
        file: file_bytes as u64,
        coefficients: frame.components.iter().map(plane_length).sum(),
        luma: frame.components.first().map_or(0, plane_length),
        positions: wide as u64 * high as u64 * (COEFFICIENTS as u64 - 1),
    }
}

/// [`sizes`] of a file not yet admitted: the header is read, nothing is decoded.
pub(crate) fn sizes_of_file(bytes: &[u8]) -> Result<Sizes, StegoError> {
    Ok(sizes(&Plan::read(bytes)?.frame, bytes.len()))
}

/// Largest category of a DC difference in 8-bit baseline JPEG (T.81 F.1.2.1).
const DC_CATEGORY_MAX: u8 = 11;
/// Largest category of an AC coefficient in 8-bit baseline JPEG.
const AC_CATEGORY_MAX: u8 = 10;
/// Run length that a ZRL symbol stands for.
const ZRL_RUN: usize = 16;
const ZRL: u8 = 0xF0;
const EOB: u8 = 0x00;

/// A parsed baseline JPEG with its coefficients.
pub(crate) struct Jpeg {
    bytes: Vec<u8>,
    plan: Plan,
    /// What the file holds besides the main image, and the fields that point at it.
    container: Container,
    /// Per component, the MCU-padded block grid, natural order inside each block.
    planes: Vec<Vec<i16>>,
    /// Per scan, the bit its intervals are padded with.
    padding: Vec<u32>,
}

impl Jpeg {
    /// Parses and decodes `bytes` and checks that they re-encode exactly.
    pub(crate) fn read(bytes: Vec<u8>) -> Result<Self, StegoError> {
        let plan = Plan::read(&bytes)?;
        let container = Container::read(&bytes, &plan)?;
        // Every block takes at least two bits of coded data (a DC code and an end or an AC code), so
        // a header that claims more blocks than its scans can hold is refused before any plane is
        // allocated: a few bytes cannot ask for gigabytes.
        let coded_bits: u128 = plan.scans.iter().map(|s| s.entropy.len() as u128 * 8).sum();
        let blocks: u128 = plan
            .scans
            .iter()
            .map(|s| units(&plan.frame, s) as u128 * blocks_per_unit(&plan.frame, s) as u128)
            .sum();
        if blocks * MIN_BLOCK_BITS > coded_bits {
            return Err(StegoError::Jpeg);
        }
        // A photo is decoded at any size the system gives memory for, and a refusal is an error,
        // never an abort. Sites are 32-bit places in the luminance, so it holds fewer than 2^32
        // coefficients (about 4 gigapixels); a browser module refuses far earlier (`Cover::new`).
        let mut planes: Vec<Vec<i16>> = Vec::with_capacity(plan.frame.components.len());
        for (index, c) in plan.frame.components.iter().enumerate() {
            let length = usize::try_from(plane_length(c))
                .ok()
                .filter(|&n| index > 0 || u32::try_from(n).is_ok())
                .ok_or(StegoError::Memory)?;
            let mut plane = Vec::new();
            plane
                .try_reserve_exact(length)
                .map_err(|_| StegoError::Memory)?;
            plane.resize(length, 0);
            planes.push(plane);
        }
        let mut padding = Vec::with_capacity(plan.scans.len());
        for scan in &plan.scans {
            padding.push(decode_scan(&bytes, &plan.frame, scan, &mut planes)?);
        }
        let jpeg = Self {
            bytes,
            plan,
            container,
            planes,
            padding,
        };
        // Coded again unchanged, the photo must give back its own bytes. Coded again, it may need a
        // code its table lacks (`Coding`) or take another length, which a layout that must not move
        // refuses (`Layout`); for the unchanged photo both mean it cannot be reproduced.
        let unchanged = |error| match error {
            StegoError::Coding | StegoError::Layout => StegoError::NotReproducible,
            other => other,
        };
        let patches = jpeg.scan_patches(&jpeg.planes[0]).map_err(unchanged)?;
        // The scans come back first, so that a table that points into them is not blamed instead.
        if patches
            .iter()
            .any(|p| jpeg.bytes[p.range.clone()] != p.bytes[..])
        {
            return Err(StegoError::NotReproducible);
        }
        let again = jpeg
            .container
            .write(&jpeg.bytes, jpeg.plan.end, patches)
            .map_err(unchanged)?;
        if again != jpeg.bytes {
            return Err(StegoError::NotReproducible);
        }
        Ok(jpeg)
    }

    /// What a job's memory follows in this photo.
    pub(crate) fn sizes(&self) -> Sizes {
        sizes(&self.plan.frame, self.bytes.len())
    }

    pub(crate) const fn frame(&self) -> &Frame {
        &self.plan.frame
    }

    /// The luminance coefficients: MCU-padded grid of `stride × padded_rows` blocks.
    pub(crate) fn luma(&self) -> &[i16] {
        &self.planes[0]
    }

    /// Coefficients of component `index`.
    pub(crate) fn plane(&self, index: usize) -> &[i16] {
        &self.planes[index]
    }

    /// Quantization table of component `index`, natural order.
    pub(crate) fn quant(&self, index: usize) -> Result<[u16; COEFFICIENTS], StegoError> {
        self.plan.quant_of(index)
    }

    /// The original file.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Restart interval of the scan that holds the luminance, in MCUs (0 for none).
    pub(crate) fn restart_interval(&self) -> usize {
        self.luma_scan().map_or(0, |scan| scan.restart)
    }

    /// Number of scans.
    pub(crate) fn scan_count(&self) -> usize {
        self.plan.scans.len()
    }

    fn luma_scan(&self) -> Option<&Scan> {
        self.plan
            .scans
            .iter()
            .find(|scan| scan.selectors.iter().any(|s| s.component == 0))
    }

    /// The luminance AC Huffman table.
    fn luma_ac(&self) -> Option<&Huffman> {
        let scan = self.luma_scan()?;
        scan.selectors
            .iter()
            .find(|s| s.component == 0)
            .and_then(|s| scan.ac[s.ac].as_ref())
    }

    /// For each luminance position (natural order within its block), how many coded bits its
    /// block gains by a change of +1 and of -1 under the photo's own table, from `luma`;
    /// [`length::UNCODABLE`] where the table cannot code the move. A long pass, checked for a stop.
    pub(crate) fn site_bits(
        &self,
        luma: &[i16],
        positions: &[u32],
        meter: &crate::progress::Meter<'_>,
    ) -> Result<Vec<[i16; 2]>, StegoError> {
        let table = self.luma_ac().ok_or(StegoError::Coding)?;
        let mut out = Vec::new();
        out.try_reserve_exact(positions.len())
            .map_err(|_| StegoError::Memory)?;
        let mut block = [0_i16; COEFFICIENTS];
        // The bits of the last block read: positions come in any order, so only one is kept.
        let mut last: Option<(usize, Option<u32>)> = None;
        for (j, &position) in positions.iter().enumerate() {
            if j % crate::algorithm::stc::STOP_CHECK == 0 {
                meter.check()?;
            }
            let position = position as usize;
            let start = position - position % COEFFICIENTS;
            block.copy_from_slice(
                luma.get(start..start + COEFFICIENTS)
                    .ok_or(StegoError::Coding)?,
            );
            let before = match last {
                Some((at, bits)) if at == start => bits,
                _ => {
                    let bits = length::ac_bits(&block, table);
                    last = Some((start, bits));
                    bits
                }
            };
            let index = position % COEFFICIENTS;
            out.push([1, -1].map(|step| {
                before
                    .and_then(|before| length::change_bits(&mut block, index, step, before, table))
                    .and_then(|bits| i16::try_from(bits).ok())
                    .unwrap_or(length::UNCODABLE)
            }));
        }
        Ok(out)
    }

    /// Whether the luminance AC table can code `value` after a run of `run` zeros.
    pub(crate) fn luma_codes(&self, run: usize, value: i32) -> bool {
        let size = category(value);
        self.luma_ac()
            .is_some_and(|table| size <= AC_CATEGORY_MAX && table.has(symbol(run % ZRL_RUN, size)))
    }

    /// Whether the luminance AC table codes every symbol a block can need: each run of 0 to 15
    /// zeros before each size, the end of a block and a run of sixteen zeros. The standard tables
    /// of T.81 Annex K do; a table a writer made for one photo often does not.
    pub(crate) fn luma_table_complete(&self) -> bool {
        self.luma_ac().is_some_and(|table| {
            table.has(EOB)
                && table.has(ZRL)
                && (0..ZRL_RUN)
                    .all(|run| (1..=AC_CATEGORY_MAX).all(|size| table.has(symbol(run, size))))
        })
    }

    /// The file with `luma` in place of the luminance coefficients. Every other byte is kept;
    /// only the fields that point at data the new scans moved are rewritten.
    pub(crate) fn encode(&self, luma: &[i16]) -> Result<Vec<u8>, StegoError> {
        let patches = self.scan_patches(luma)?;
        self.container.write(&self.bytes, self.plan.end, patches)
    }

    /// The file with every component's coefficients from `planes` (in frame order).
    fn encode_planes(&self, planes: &[&[i16]]) -> Result<Vec<u8>, StegoError> {
        let patches = self.patches_of(planes)?;
        self.container.write(&self.bytes, self.plan.end, patches)
    }

    /// Every scan coded again with `luma` in place of the luminance coefficients.
    fn scan_patches(&self, luma: &[i16]) -> Result<Vec<Patch>, StegoError> {
        if luma.len() != self.planes[0].len() {
            return Err(StegoError::Coding);
        }
        let mut planes: Vec<&[i16]> = self.planes.iter().map(Vec::as_slice).collect();
        planes[0] = luma;
        self.patches_of(&planes)
    }

    /// Every scan coded again from `planes`, each the size of the photo's own.
    fn patches_of(&self, planes: &[&[i16]]) -> Result<Vec<Patch>, StegoError> {
        if planes.len() != self.planes.len()
            || planes
                .iter()
                .zip(&self.planes)
                .any(|(new, own)| new.len() != own.len())
        {
            return Err(StegoError::Coding);
        }
        let mut patches = Vec::with_capacity(self.plan.scans.len());
        for (scan, &padding) in self.plan.scans.iter().zip(&self.padding) {
            patches.push(Patch {
                range: scan.entropy.clone(),
                bytes: encode_scan(&self.plan.frame, scan, planes, padding)?,
            });
        }
        Ok(patches)
    }

    /// What the file holds after its images.
    pub(crate) const fn tail(&self) -> Tail {
        self.container.tail()
    }

    /// Images and blocks the file holds besides the main one.
    pub(crate) fn extra_images(&self) -> usize {
        self.container.extra_images()
    }

    /// Whether Apple's table of restart places, if the photo has one, describes its scan.
    pub(crate) const fn restarts_true(&self) -> bool {
        self.container.restarts_true()
    }

    /// Whether the photo has Apple's table of restart places.
    pub(crate) const fn restart_table(&self) -> bool {
        self.container.restart_table()
    }

    /// Whether Apple's table of restart places is of the known form but misses the markers.
    pub(crate) const fn restarts_stale(&self) -> bool {
        self.container.restarts_stale()
    }

    /// Whether a rewritten scan keeps the file as the camera writes it (`Layout`, `Metadata`).
    pub(crate) fn writable(&self) -> Result<(), StegoError> {
        self.container.writable()
    }

    /// Whether the camera leaves bytes of its memory in the file.
    pub(crate) const fn camera_memory(&self) -> bool {
        self.container.camera_memory()
    }

    /// Whether data or a field this crate does not follow is kept as found.
    pub(crate) const fn as_found(&self) -> bool {
        self.container.as_found()
    }

    /// Whether the file holds nothing but its image and a basic header.
    pub(crate) fn plain(&self) -> bool {
        self.container.plain()
    }
}

const fn symbol(run: usize, size: u8) -> u8 {
    // `run` is below 16 here, so the pair fits one byte (T.81 F.1.2.2.1).
    ((run as u8) << 4) | size
}

/// Number of coding units of a scan: MCUs when interleaved, blocks otherwise.
fn units(frame: &Frame, scan: &Scan) -> usize {
    match scan.selectors.as_slice() {
        [single] => {
            let c = &frame.components[single.component];
            c.columns * c.rows
        }
        _ => frame.mcu_columns * frame.mcu_rows,
    }
}

/// Blocks in one coding unit of `scan`.
fn blocks_per_unit(frame: &Frame, scan: &Scan) -> usize {
    match scan.selectors.as_slice() {
        [_] => 1,
        many => many
            .iter()
            .map(|s| frame.components[s.component].h * frame.components[s.component].v)
            .sum(),
    }
}

/// The (selector slot, block index) pairs of coding unit `unit`, in coding order.
fn blocks_of(frame: &Frame, scan: &Scan, unit: usize, out: &mut Vec<(usize, usize)>) {
    out.clear();
    if let [single] = scan.selectors.as_slice() {
        let c = &frame.components[single.component];
        out.push((0, (unit / c.columns) * c.stride + unit % c.columns));
        return;
    }
    let (my, mx) = (unit / frame.mcu_columns, unit % frame.mcu_columns);
    for (slot, s) in scan.selectors.iter().enumerate() {
        let c = &frame.components[s.component];
        for v in 0..c.v {
            for h in 0..c.h {
                out.push((slot, (my * c.v + v) * c.stride + mx * c.h + h));
            }
        }
    }
}

/// The tables of selector `slot`.
fn tables(scan: &Scan, slot: usize) -> Result<(&Huffman, &Huffman), StegoError> {
    let s = scan.selectors.get(slot).ok_or(StegoError::Jpeg)?;
    let dc = scan.dc[s.dc].as_ref().ok_or(StegoError::Jpeg)?;
    let ac = scan.ac[s.ac].as_ref().ok_or(StegoError::Jpeg)?;
    Ok((dc, ac))
}

fn decode_scan(
    bytes: &[u8],
    frame: &Frame,
    scan: &Scan,
    planes: &mut [Vec<i16>],
) -> Result<u32, StegoError> {
    let mut parts = bits::intervals(&bytes[scan.entropy.clone()])?;
    let total = units(frame, scan);
    let per = if scan.restart == 0 {
        total
    } else {
        scan.restart
    };
    // A marker after the last interval is kept only when that interval is whole and nothing
    // follows the marker; `intervals` has checked its number.
    if scan.terminal_restart
        && (scan.restart == 0
            || !total.is_multiple_of(per)
            || parts.pop().is_none_or(|last| !last.is_empty()))
    {
        return Err(StegoError::Jpeg);
    }
    if parts.len() != total.div_ceil(per) {
        return Err(StegoError::Jpeg);
    }
    let mut blocks = Vec::new();
    let mut unit = 0;
    let mut padding = None;
    for part in &parts {
        let mut reader = Reader::new(part);
        let mut predictions = vec![0_i32; scan.selectors.len()];
        for _ in 0..per.min(total - unit) {
            blocks_of(frame, scan, unit, &mut blocks);
            for &(slot, block) in &blocks {
                let component = scan.selectors[slot].component;
                let (dc, ac) = tables(scan, slot)?;
                let start = block * COEFFICIENTS;
                let target = planes[component]
                    .get_mut(start..start + COEFFICIENTS)
                    .ok_or(StegoError::Jpeg)?;
                decode_block(&mut reader, dc, ac, &mut predictions[slot], target)?;
            }
            unit += 1;
        }
        // Every interval of a scan must be padded alike, or it could not be written again.
        if let Some(bit) = reader.finish()?
            && *padding.get_or_insert(bit) != bit
        {
            return Err(StegoError::NotReproducible);
        }
    }
    Ok(padding.unwrap_or(1))
}

fn decode_block(
    reader: &mut Reader<'_>,
    dc: &Huffman,
    ac: &Huffman,
    prediction: &mut i32,
    block: &mut [i16],
) -> Result<(), StegoError> {
    let size = dc.decode(reader)?;
    if size > DC_CATEGORY_MAX {
        return Err(StegoError::Jpeg);
    }
    *prediction += reader.amplitude(size)?;
    block[0] = i16::try_from(*prediction).map_err(|_| StegoError::Jpeg)?;
    let mut k = 1;
    while k < COEFFICIENTS {
        let rs = ac.decode(reader)?;
        let (run, size) = (usize::from(rs >> 4), rs & 15);
        if size == 0 {
            if rs != ZRL {
                break;
            }
            k += ZRL_RUN;
            continue;
        }
        k += run;
        if k >= COEFFICIENTS || size > AC_CATEGORY_MAX {
            return Err(StegoError::Jpeg);
        }
        block[ZIGZAG[k]] = i16::try_from(reader.amplitude(size)?).map_err(|_| StegoError::Jpeg)?;
        k += 1;
    }
    Ok(())
}

fn encode_scan(
    frame: &Frame,
    scan: &Scan,
    planes: &[&[i16]],
    padding: u32,
) -> Result<Vec<u8>, StegoError> {
    let size_hint = scan.entropy.len();
    let mut writer = Writer::with_capacity(size_hint + size_hint / 32).padding(padding);
    code_scan(frame, scan, planes, &mut writer)?;
    Ok(writer.finish())
}

/// The bytes `scan` codes to from `planes`, stuffing and markers included.
fn scan_bytes(
    frame: &Frame,
    scan: &Scan,
    planes: &[&[i16]],
    padding: u32,
) -> Result<usize, StegoError> {
    let mut writer = Writer::counter().padding(padding);
    code_scan(frame, scan, planes, &mut writer)?;
    Ok(writer.counted())
}

/// Codes every unit of `scan` from `planes` into `writer`, restart markers included.
fn code_scan(
    frame: &Frame,
    scan: &Scan,
    planes: &[&[i16]],
    writer: &mut Writer,
) -> Result<(), StegoError> {
    let total = units(frame, scan);
    let mut predictions = vec![0_i32; scan.selectors.len()];
    let mut blocks = Vec::new();
    for unit in 0..total {
        if scan.restart != 0 && unit != 0 && unit % scan.restart == 0 {
            writer.restart();
            predictions.fill(0);
        }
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
    }
    if scan.terminal_restart {
        writer.restart();
    }
    Ok(())
}

fn put_symbol(writer: &mut Writer, table: &Huffman, symbol: u8) -> Result<(), StegoError> {
    let (code, length) = table.code(symbol).ok_or(StegoError::Coding)?;
    writer.put(u32::from(code), length);
    Ok(())
}

fn encode_block(
    writer: &mut Writer,
    dc: &Huffman,
    ac: &Huffman,
    prediction: &mut i32,
    block: &[i16],
) -> Result<(), StegoError> {
    let difference = i32::from(block[0]) - *prediction;
    *prediction = i32::from(block[0]);
    let size = category(difference);
    if size > DC_CATEGORY_MAX {
        return Err(StegoError::Coding);
    }
    put_symbol(writer, dc, size)?;
    writer.amplitude(difference, size);
    let mut run = 0;
    for &index in &ZIGZAG[1..] {
        let value = i32::from(block[index]);
        if value == 0 {
            run += 1;
            continue;
        }
        while run >= ZRL_RUN {
            put_symbol(writer, ac, ZRL)?;
            run -= ZRL_RUN;
        }
        let size = category(value);
        if size > AC_CATEGORY_MAX {
            return Err(StegoError::Coding);
        }
        put_symbol(writer, ac, symbol(run, size))?;
        writer.amplitude(value, size);
        run = 0;
    }
    if run > 0 {
        put_symbol(writer, ac, EOB)?;
    }
    Ok(())
}
