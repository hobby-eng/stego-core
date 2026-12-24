//! JPEG at the level of quantized coefficients: a sequential photo is re-encoded with the file's own
//! tables, so changed coefficients are written without touching any other byte, a progressive one
//! with tables made again for its scans ([`progressive`]). A file is admitted only when
//! its unchanged coefficients encode back to its exact bytes; otherwise a rewrite would show.

mod bits;
mod container;
mod edit;
mod huffman;
mod kept;
mod length;
pub(crate) use length::UNCODABLE;
mod progressive;
mod syntax;

use crate::StegoError;
use crate::memory::Sizes;
use bits::{Fill, MARKER, RESTART_CYCLE, RST0, Reader, Writer, category};
use container::Container;
pub(crate) use container::{Tail, Trailer};
use edit::Patch;
use huffman::Huffman;
use std::ops::Range;
pub(crate) use syntax::{COEFFICIENTS, Frame, ZIGZAG, past_zeros};
use syntax::{Plan, Scan};

/// Fewest coded bits a block of a sequential scan can take: one Huffman code for DC and one for AC.
const MIN_BLOCK_BITS: u128 = 2;
/// Fewest coded bits a block of a progressive DC scan can take: a code, or the bit refined. An AC
/// scan has no such floor: one symbol ends up to 32,767 blocks.
const MIN_DC_BITS: u128 = 1;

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

/// A parsed JPEG with its coefficients.
pub(crate) struct Jpeg {
    bytes: Vec<u8>,
    plan: Plan,
    /// What the file holds besides the main image, and the fields that point at it.
    container: Container,
    /// Per component, the MCU-padded block grid, natural order inside each block.
    planes: Vec<Vec<i16>>,
    /// Per scan, how its intervals are padded.
    padding: Vec<Padding>,
    /// How a progressive photo's Huffman tables are made; none for a sequential one.
    making: Option<progressive::Making>,
}

/// How a scan's intervals are padded: each interval's bits as the file has them (most encoders
/// pad every interval alike; some phones' hardware pads each as it comes, DEVIATIONS.md J13, and a
/// Panasonic TS7 leaves mixed bits, J15), and what follows an interval's padding, kept byte for
/// byte ([`Rest`]). With them, the ZRL symbols some encoders
/// write right before a block's end (DEVIATIONS.md J14), which a reader skips and a writer puts
/// back: per component, two bits a block (0 to 3 ZRLs), four blocks to a byte, empty for a
/// component without any.
#[derive(Clone)]
struct Padding {
    fills: Vec<Fill>,
    /// In the order of their intervals.
    rests: Vec<Rest>,
    /// Whether a restart marker follows the last interval, as some cameras (Samsung's) write.
    terminal_restart: bool,
    zrls: Vec<Vec<u8>>,
}

/// Bytes between an interval's padding and the marker after it, which no decoder reads: whole
/// bytes of padding (a Kodak LS743, DEVIATIONS.md J12; a Galaxy S24 after every eighth interval)
/// or, after a scan's last interval, anything at all (old Samsung phones leave the log of their
/// autofocus and white balance there, J16). They may tell something of the image or its length, so
/// they are kept as found and the file keeps its length.
#[derive(Clone)]
struct Rest {
    interval: usize,
    /// Their place in the file.
    place: Range<usize>,
    /// Whether they are more than padding.
    data: bool,
}

impl Padding {
    /// The bytes of `file` after the padding of the interval `index`, none for most.
    fn rest<'a>(&self, file: &'a [u8], index: usize) -> Option<&'a [u8]> {
        let found = self
            .rests
            .binary_search_by_key(&index, |rest| rest.interval);
        file.get(self.rests.get(found.ok()?)?.place.clone())
    }

    /// The padding of the scan's interval `index`.
    fn fill(&self, index: usize) -> Fill {
        self.fills.get(index).copied().unwrap_or(Fill::ONES)
    }

    /// The ZRLs the encoder wrote before the end of `component`'s `block`, none for most.
    fn zrls(&self, component: usize, block: usize) -> u8 {
        self.zrls
            .get(component)
            .and_then(|map| map.get(block / 4))
            .map_or(0, |byte| (byte >> (2 * (block % 4))) & 3)
    }

    /// Notes `count` ZRLs (at most 3, as a block holds) before the end of `component`'s `block`,
    /// its map made for `blocks` blocks the first time.
    fn note_zrls(
        &mut self,
        (component, block): (usize, usize),
        count: u8,
        blocks: usize,
    ) -> Result<(), StegoError> {
        if self.zrls.len() <= component {
            self.zrls.resize_with(component + 1, Vec::new);
        }
        let map = &mut self.zrls[component];
        if map.is_empty() {
            map.try_reserve_exact(blocks.div_ceil(4))
                .map_err(|_| StegoError::Memory)?;
            map.resize(blocks.div_ceil(4), 0);
        }
        let byte = map.get_mut(block / 4).ok_or(StegoError::Jpeg)?;
        *byte |= count.min(3) << (2 * (block % 4));
        Ok(())
    }
}

impl Jpeg {
    /// Parses and decodes `bytes` and checks that they re-encode exactly.
    pub(crate) fn read(bytes: Vec<u8>) -> Result<Self, StegoError> {
        let plan = Plan::read(&bytes)?;
        let container = Container::read(&bytes, &plan)?;
        // Every block takes at least two bits of coded data (a DC code and an end or an AC code), so
        // a header that claims more blocks than its scans can hold is refused before any plane is
        // allocated: a few bytes cannot ask for gigabytes. Coded data that short was cut.
        let floor = |scan: &Scan| match &scan.band {
            None => MIN_BLOCK_BITS,
            Some(band) if band.first == 0 => MIN_DC_BITS,
            Some(_) => 0,
        };
        if plan.scans.iter().any(|scan| {
            let blocks =
                units(&plan.frame, scan) as u128 * blocks_per_unit(&plan.frame, scan) as u128;
            blocks * floor(scan) > scan.entropy.len() as u128 * 8
        }) {
            return Err(StegoError::Damaged(crate::Damage::CutShort));
        }
        // A photo is decoded at any size the system gives memory for, and a refusal is an error,
        // never an abort where the system refuses the pages (see `Cover::new`). Sites are 32-bit
        // places in the luminance, so it holds fewer than 2^32 coefficients (about 4 gigapixels);
        // a browser module refuses far earlier (`Cover::new`).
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
        let mut jpeg = Self {
            bytes,
            plan,
            container,
            planes,
            padding,
            making: None,
        };
        // Coded again unchanged, the photo must give back its own bytes. Coded again, it may need a
        // code its table lacks (`Coding`) or take another length, which a layout that must not move
        // refuses (`Layout`); for the unchanged photo both mean it cannot be reproduced.
        let unchanged = |error| match error {
            StegoError::Coding | StegoError::Layout => StegoError::NotReproducible,
            other => other,
        };
        let patches = if jpeg.plan.progressive {
            let planes: Vec<&[i16]> = jpeg.planes.iter().map(Vec::as_slice).collect();
            let (patches, making) =
                progressive::patches(&jpeg.bytes, &jpeg.plan, &planes, &jpeg.padding, None)
                    .map_err(unchanged)?;
            jpeg.making = Some(making);
            patches
        } else {
            jpeg.scan_patches(&jpeg.planes[0]).map_err(unchanged)?
        };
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

    /// Whether `value` after a run of `run` zeros can be coded: by the luminance AC table, or by
    /// any table a progressive photo is given.
    pub(crate) fn luma_codes(&self, run: usize, value: i32) -> bool {
        let size = category(value);
        size <= AC_CATEGORY_MAX
            && (self.plan.progressive
                || self
                    .luma_ac()
                    .is_some_and(|table| table.has(symbol(run % ZRL_RUN, size))))
    }

    /// Whether the luminance AC table codes every symbol a block can need: each run of 0 to 15
    /// zeros before each size, the end of a block and a run of sixteen zeros. The standard tables
    /// of T.81 Annex K do; a table a writer made for one photo often does not. A progressive photo
    /// gets new tables with every change, so nothing it needs is missing.
    pub(crate) fn luma_table_complete(&self) -> bool {
        self.plan.progressive
            || self.luma_ac().is_some_and(|table| {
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
        if self.plan.progressive {
            let making = self.making.as_ref();
            return progressive::patches(&self.bytes, &self.plan, planes, &self.padding, making)
                .map(|(patches, _)| patches);
        }
        let mut patches = Vec::with_capacity(self.plan.scans.len());
        for (scan, padding) in self.plan.scans.iter().zip(&self.padding) {
            patches.push(Patch {
                range: scan.entropy.clone(),
                bytes: encode_scan(&self.bytes, (&self.plan.frame, scan), planes, padding)?,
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
    /// Bytes after an interval's padding keep the length: whether they follow where the last
    /// block ends, or tell of the image's length, is not known.
    pub(crate) fn writable(&self) -> Result<(), StegoError> {
        self.container.writable()?;
        if self.rests().next().is_some() {
            return Err(StegoError::Layout);
        }
        Ok(())
    }

    /// Every scan's bytes after its intervals' padding.
    fn rests(&self) -> impl Iterator<Item = &Rest> {
        self.padding.iter().flat_map(|padding| &padding.rests)
    }

    /// Whether the camera leaves bytes of its memory in the file.
    pub(crate) const fn camera_memory(&self) -> bool {
        self.container.camera_memory()
    }

    /// Whether data or a field this crate does not follow is kept as found, in a scan or outside.
    pub(crate) fn as_found(&self) -> bool {
        self.container.as_found() || self.rests().any(|rest| rest.data)
    }

    /// Whether XMP describes gain maps the file no longer has (DEVIATIONS.md H20).
    pub(crate) const fn map_gone(&self) -> bool {
        self.container.map_gone()
    }

    /// Whether the file holds nothing but its image and a basic header.
    pub(crate) fn plain(&self) -> bool {
        self.container.plain()
    }

    /// Whether some region or field must keep its place or size; bytes after an interval's padding
    /// keep the length as well (see [`Self::writable`]).
    pub(crate) fn must_keep_place(&self) -> bool {
        self.container.must_keep_place() || self.rests().next().is_some()
    }

    /// Whether a record after the image may check it (DEVIATIONS.md T3).
    pub(crate) fn suspect_record(&self) -> bool {
        self.container.suspect_record()
    }

    /// Why the camera's records say it saved a RAW file with the photo.
    pub(crate) const fn raw_reason(&self) -> Option<crate::RawReason> {
        self.container.raw_reason()
    }

    /// Whether a block follows the image at an aligning camera's place, or an ambiguous one.
    pub(crate) const fn aligned(&self) -> bool {
        self.container.aligned()
    }

    /// Whether chroma moves can keep the file's length: a greyscale photo has no chroma, and a
    /// progressive one gets new tables, whose sizes the moves cannot steer.
    pub(crate) const fn keeps_length(&self) -> bool {
        self.planes.len() > 1 && !self.plan.progressive
    }

    /// Whether the image is coded in more than one scan.
    pub(crate) const fn several_scans(&self) -> bool {
        self.plan.scans.len() > 1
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
) -> Result<Padding, StegoError> {
    let coded = &bytes[scan.entropy.clone()];
    let total = units(frame, scan);
    let per = if scan.restart == 0 {
        total
    } else {
        scan.restart
    };
    let parts = bits::intervals(coded, total.div_ceil(per))?;
    if parts.len() != total.div_ceil(per) {
        return Err(StegoError::Jpeg);
    }
    let mut blocks = Vec::new();
    let mut unit = 0;
    // Each interval's padding; one that ends on a byte boundary has none yet.
    let mut padding = Padding {
        fills: Vec::new(),
        rests: Vec::new(),
        terminal_restart: false,
        zrls: Vec::new(),
    };
    padding
        .fills
        .try_reserve_exact(parts.len())
        .map_err(|_| StegoError::Memory)?;
    for (index, part) in parts.iter().enumerate() {
        let last = index + 1 == parts.len();
        let mut reader = Reader::new(&part.data);
        let mut predictions = vec![0_i32; scan.selectors.len()];
        let mut ended = 0;
        for _ in 0..per.min(total - unit) {
            blocks_of(frame, scan, unit, &mut blocks);
            for &(slot, block) in &blocks {
                let component = scan.selectors[slot].component;
                let start = block * COEFFICIENTS;
                let target = planes[component]
                    .get_mut(start..start + COEFFICIENTS)
                    .ok_or(StegoError::Jpeg)?;
                let prediction = &mut predictions[slot];
                let read = match &scan.band {
                    None => tables(scan, slot)
                        .and_then(|(dc, ac)| decode_block(&mut reader, dc, ac, prediction, target)),
                    Some(band) => {
                        let part = (scan, slot, band);
                        progressive::decode_block(&mut reader, part, prediction, &mut ended, target)
                            .map(|()| 0)
                    }
                };
                // An interval before the last that runs out of bits is corrupt, not cut short.
                let extra = read.map_err(|error| match error {
                    StegoError::Damaged(crate::Damage::CutShort) if !last => {
                        StegoError::Damaged(crate::Damage::Corrupt)
                    }
                    other => other,
                })?;
                if extra > 0 {
                    // Most photos have a few such blocks in tens of thousands; a Polaroid iF045
                    // has them in four of ten chroma blocks. The map costs a quarter byte a block.
                    let blocks = planes[component].len() / COEFFICIENTS;
                    padding.note_zrls((component, block), extra, blocks)?;
                }
            }
            unit += 1;
        }
        // Each interval keeps its own padding, so that intervals padded unlike, or with mixed
        // bits, come back.
        let (mut fill, read) = reader.finish()?;
        let start = part.place.start + bits::coded_length(&coded[part.place.clone()], read);
        // A marker right after the last interval, whole (Samsung's phones) or not (DJI's and
        // Insta360's cameras, whose interval of 65535 leaves a partial one in their photos), goes
        // with a new length; anything else before the end of the scan is kept as found.
        let mut end = if last { coded.len() } else { part.place.end };
        let next = [MARKER, RST0 + (index % usize::from(RESTART_CYCLE)) as u8];
        if last && scan.restart != 0 && coded[part.place.end..] == next {
            padding.terminal_restart = true;
            end = part.place.end;
        }
        if start < end {
            let whole =
                bits::whole_padding(&part.data[read..], fill).filter(|_| end == part.place.end);
            // Before a marker in the middle only padding is a habit seen; data there means the
            // blocks before it were not read as they were written.
            if whole.is_none() && !last {
                return Err(StegoError::Damaged(crate::Damage::LeftOver));
            }
            if let Some(bit) = whole.filter(|_| fill == Fill::NONE) {
                fill = Fill::bit(bit);
            }
            padding
                .rests
                .try_reserve(1)
                .map_err(|_| StegoError::Memory)?;
            padding.rests.push(Rest {
                interval: index,
                place: scan.entropy.start + start..scan.entropy.start + end,
                data: whole.is_none(),
            });
        }
        padding.fills.push(fill);
    }
    // An interval without padding bits takes the padding before it, or the first there is.
    let mut previous = padding
        .fills
        .iter()
        .copied()
        .find(|&fill| fill != Fill::NONE)
        .unwrap_or(Fill::ONES);
    for fill in &mut padding.fills {
        if *fill == Fill::NONE {
            *fill = previous;
        } else {
            previous = *fill;
        }
    }
    Ok(padding)
}

fn decode_block(
    reader: &mut Reader<'_>,
    dc: &Huffman,
    ac: &Huffman,
    prediction: &mut i32,
    block: &mut [i16],
) -> Result<u8, StegoError> {
    // A size or a run that no block can have is a damaged image, as is a code the table lacks.
    // Returns the ZRLs written right before the block's end, which some encoders add (J14).
    let corrupt = StegoError::Damaged(crate::Damage::Corrupt);
    let size = dc.decode(reader)?;
    if size > DC_CATEGORY_MAX {
        return Err(corrupt);
    }
    *prediction += reader.amplitude(size)?;
    block[0] = i16::try_from(*prediction).map_err(|_| corrupt)?;
    let (mut k, mut zrls) = (1, 0_u8);
    while k < COEFFICIENTS {
        let rs = ac.decode(reader)?;
        let (run, size) = (usize::from(rs >> 4), rs & 15);
        if size == 0 {
            if rs != ZRL {
                return Ok(zrls);
            }
            k += ZRL_RUN;
            zrls = zrls.saturating_add(1);
            continue;
        }
        zrls = 0;
        k += run;
        if k >= COEFFICIENTS || size > AC_CATEGORY_MAX {
            return Err(corrupt);
        }
        block[ZIGZAG[k]] = i16::try_from(reader.amplitude(size)?).map_err(|_| corrupt)?;
        k += 1;
    }
    // A block that ends at its last coefficient has no end symbol; ZRLs that reach it are not a
    // habit this crate writes back, and the reproduction check refuses the photo.
    Ok(0)
}

fn encode_scan(
    file: &[u8],
    (frame, scan): (&Frame, &Scan),
    planes: &[&[i16]],
    padding: &Padding,
) -> Result<Vec<u8>, StegoError> {
    let size_hint = scan.entropy.len();
    let mut writer = Writer::with_capacity(size_hint + size_hint / 32).padding(padding.fill(0));
    code_scan(file, (frame, scan), planes, &mut writer, padding)?;
    Ok(writer.finish())
}

/// The bytes `scan` codes to from `planes`, stuffing and markers included.
fn scan_bytes(
    file: &[u8],
    (frame, scan): (&Frame, &Scan),
    planes: &[&[i16]],
    padding: &Padding,
) -> Result<usize, StegoError> {
    let mut writer = Writer::counter().padding(padding.fill(0));
    code_scan(file, (frame, scan), planes, &mut writer, padding)?;
    Ok(writer.counted())
}

/// Codes every unit of `scan` from `planes` into `writer`, restart markers included, and
/// each interval padded with its own bits and followed by the bytes `file` has after them.
fn code_scan(
    file: &[u8],
    (frame, scan): (&Frame, &Scan),
    planes: &[&[i16]],
    writer: &mut Writer,
    padding: &Padding,
) -> Result<(), StegoError> {
    let total = units(frame, scan);
    let mut predictions = vec![0_i32; scan.selectors.len()];
    let mut blocks = Vec::new();
    let mut interval = 0;
    for unit in 0..total {
        if scan.restart != 0 && unit != 0 && unit % scan.restart == 0 {
            if let Some(rest) = padding.rest(file, interval) {
                writer.as_found(rest);
            }
            interval += 1;
            writer.restart();
            writer.pad_with(padding.fill(interval));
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
            let zrls = padding.zrls(component, block);
            encode_block(writer, (dc, ac), &mut predictions[slot], source, zrls)?;
        }
    }
    if let Some(rest) = padding.rest(file, interval) {
        writer.as_found(rest);
    }
    if padding.terminal_restart {
        writer.restart();
    }
    Ok(())
}

fn put_symbol(writer: &mut Writer, table: &Huffman, symbol: u8) -> Result<(), StegoError> {
    let (code, length) = table.code(symbol).ok_or(StegoError::Coding)?;
    writer.put(u32::from(code), length);
    Ok(())
}

/// Codes `block` after `prediction`, with `zrls` ZRL symbols before its end where the photo's
/// encoder wrote them (J14), as many as leave a zero for the end symbol.
fn encode_block(
    writer: &mut Writer,
    (dc, ac): (&Huffman, &Huffman),
    prediction: &mut i32,
    block: &[i16],
    zrls: u8,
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
        for _ in 0..usize::from(zrls).min((run - 1) / ZRL_RUN) {
            put_symbol(writer, ac, ZRL)?;
        }
        put_symbol(writer, ac, EOB)?;
    }
    Ok(())
}
