//! The segment and scan plan of a sequential or progressive JPEG file.

use super::huffman::Huffman;
use crate::StegoError;
use std::ops::Range;

/// Side of a DCT block.
pub(crate) const SIDE: usize = 8;
/// Coefficients of a DCT block.
pub(crate) const COEFFICIENTS: usize = SIDE * SIDE;
/// Natural-order index of each zigzag position (ITU T.81 figure A.6).
pub(crate) const ZIGZAG: [usize; COEFFICIENTS] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
/// Table slots of each kind (T.81 B.2.4).
pub(crate) const TABLES: usize = 4;
// The longest scan script met has 16.
const MAX_SCANS: usize = 32;
/// Bounds the parsed header before allocation, repeated DRI and DHT segments included.
pub(crate) const MAX_SEGMENTS: usize = 65_536;
/// The highest bit position a scan may stop at (T.81 table B.3).
const MAX_LOW: u8 = 13;
const SOF0: u8 = 0xC0;
const SOF2: u8 = 0xC2;
const DHT: u8 = 0xC4;
const DQT: u8 = 0xDB;
const DRI: u8 = 0xDD;
const SOS: u8 = 0xDA;
const EOI: u8 = 0xD9;
const APP0: u8 = 0xE0;
const APP15: u8 = 0xEF;
const COM: u8 = 0xFE;

/// One colour component of the frame.
#[derive(Clone, Debug)]
pub(crate) struct Component {
    pub id: u8,
    pub h: usize,
    pub v: usize,
    pub quant: usize,
    /// Blocks per row that hold image samples.
    pub columns: usize,
    /// Block rows that hold image samples.
    pub rows: usize,
    /// Blocks per row of the MCU-padded grid, where coefficients are stored.
    pub stride: usize,
    /// Block rows of the MCU-padded grid.
    pub padded_rows: usize,
}

/// The frame header.
#[derive(Clone, Debug)]
pub(crate) struct Frame {
    pub width: usize,
    pub height: usize,
    pub components: Vec<Component>,
    pub mcu_columns: usize,
    pub mcu_rows: usize,
    /// The header's bytes, for the cover context.
    pub header: Range<usize>,
}

impl Frame {
    fn read(data: &[u8], header: Range<usize>) -> Result<Self, StegoError> {
        if data.len() < 6 || data[0] != 8 {
            return Err(StegoError::JpegProfile);
        }
        let height = usize::from(u16::from_be_bytes([data[1], data[2]]));
        let width = usize::from(u16::from_be_bytes([data[3], data[4]]));
        let count = usize::from(data[5]);
        if width == 0 || height == 0 || !matches!(count, 1 | 3) || data.len() != 6 + count * 3 {
            return Err(StegoError::JpegProfile);
        }
        let mut components: Vec<Component> = Vec::with_capacity(count);
        for triple in data[6..].as_chunks::<3>().0 {
            let h = usize::from(triple[1] >> 4);
            let v = usize::from(triple[1] & 15);
            let quant = usize::from(triple[2]);
            if !(1..=4).contains(&h)
                || !(1..=4).contains(&v)
                || quant >= TABLES
                || components.iter().any(|c| c.id == triple[0])
            {
                return Err(StegoError::Jpeg);
            }
            components.push(Component {
                id: triple[0],
                h,
                v,
                quant,
                columns: 0,
                rows: 0,
                stride: 0,
                padded_rows: 0,
            });
        }
        let mh = components
            .iter()
            .map(|c| c.h)
            .max()
            .ok_or(StegoError::Jpeg)?;
        let mv = components
            .iter()
            .map(|c| c.v)
            .max()
            .ok_or(StegoError::Jpeg)?;
        // The luminance carries the record, so it must have the full sampling. The limit of ten
        // blocks is T.81's for one interleaved scan (B.2.3); it is asked of the whole frame here,
        // of components coded in scans of their own too.
        if components[0].h != mh
            || components[0].v != mv
            || components.iter().map(|c| c.h * c.v).sum::<usize>() > 10
        {
            return Err(StegoError::JpegProfile);
        }
        let mcu_columns = width.div_ceil(SIDE * mh);
        let mcu_rows = height.div_ceil(SIDE * mv);
        for c in &mut components {
            c.columns = (width * c.h).div_ceil(SIDE * mh);
            c.rows = (height * c.v).div_ceil(SIDE * mv);
            c.stride = mcu_columns * c.h;
            c.padded_rows = mcu_rows * c.v;
        }
        Ok(Self {
            width,
            height,
            components,
            mcu_columns,
            mcu_rows,
            header,
        })
    }

    /// Luminance blocks that lie wholly inside the image, per row and per column.
    pub(crate) const fn full_blocks(&self) -> (usize, usize) {
        (self.width / SIDE, self.height / SIDE)
    }

    /// Chroma subsampling in J:a:b notation for the report, such as `4:2:0`.
    pub(crate) fn subsampling(&self) -> &'static str {
        let [luma, cb, cr] = self.components.as_slice() else {
            return "grayscale";
        };
        // A name of the notation fits only chroma planes alike, each a whole part of the luminance.
        if (cb.h, cb.v) != (cr.h, cr.v)
            || !luma.h.is_multiple_of(cb.h)
            || !luma.v.is_multiple_of(cb.v)
        {
            return "other";
        }
        match (luma.h / cb.h, luma.v / cb.v) {
            (1, 1) => "4:4:4",
            (2, 1) => "4:2:2",
            (2, 2) => "4:2:0",
            (1, 2) => "4:4:0",
            (4, 1) => "4:1:1",
            _ => "other",
        }
    }
}

/// One component of a scan with its table slots.
#[derive(Clone, Debug)]
pub(crate) struct Selector {
    pub component: usize,
    pub dc: usize,
    pub ac: usize,
}

/// The part of the coefficients a progressive scan codes (T.81 G.1.1.1).
pub(crate) struct Band {
    /// The first and the last coefficient, in zigzag order.
    pub first: usize,
    pub last: usize,
    /// The bit position earlier scans reached, or 0 when this scan is the first of its band.
    pub high: u8,
    /// The bit position this scan reaches.
    pub low: u8,
    /// Per selector, which definition its table comes from; none for a scan that only refines DC.
    tables: Vec<Option<usize>>,
}

impl Band {
    /// Every AC coefficient, from bit `high` to `low`.
    #[cfg(test)]
    pub(crate) const fn whole(high: u8, low: u8) -> Self {
        Self {
            first: 1,
            last: COEFFICIENTS - 1,
            high,
            low,
            tables: Vec::new(),
        }
    }

    /// The definition ([`Plan::definitions`]) of the table selector `slot` codes with.
    pub(crate) fn table(&self, slot: usize) -> Result<usize, StegoError> {
        self.tables
            .get(slot)
            .copied()
            .flatten()
            .ok_or(StegoError::Coding)
    }

    /// Whether the scan codes with the table of `definition`.
    pub(crate) fn uses(&self, definition: usize) -> bool {
        self.tables.contains(&Some(definition))
    }
}

/// Where a DHT segment defines one Huffman table.
pub(crate) struct Definition {
    /// The segment's body.
    pub segment: Range<usize>,
    /// The table's counts and symbols, after its class byte.
    pub place: Range<usize>,
}

/// A scan: its components, tables and entropy-coded bytes.
pub(crate) struct Scan {
    pub entropy: Range<usize>,
    pub selectors: Vec<Selector>,
    /// MCUs per restart interval; 0 when there are no restart markers.
    pub restart: usize,
    pub dc: [Option<Huffman>; TABLES],
    pub ac: [Option<Huffman>; TABLES],
    /// What a progressive scan codes; none for a sequential one.
    pub band: Option<Band>,
}

/// The parsed file: frame, quantization tables, scans and the end of the image.
pub(crate) struct Plan {
    pub frame: Frame,
    /// Whether the scans are progressive (SOF2).
    pub progressive: bool,
    pub scans: Vec<Scan>,
    /// Every Huffman table, in the file's order.
    pub definitions: Vec<Definition>,
    /// Quantization tables in natural order, by slot.
    pub quant: [Option<[u16; COEFFICIENTS]>; TABLES],
    /// One past the end-of-image marker.
    pub end: usize,
}

impl Plan {
    /// The quantization table of `component`.
    pub(crate) fn quant_of(&self, component: usize) -> Result<[u16; COEFFICIENTS], StegoError> {
        let slot = self
            .frame
            .components
            .get(component)
            .ok_or(StegoError::Jpeg)?
            .quant;
        self.quant[slot].ok_or(StegoError::Jpeg)
    }

    /// Reads the segments of `data` up to the end-of-image marker.
    pub(crate) fn read(data: &[u8]) -> Result<Self, StegoError> {
        if !data.starts_with(&[0xFF, 0xD8]) {
            return Err(StegoError::Jpeg);
        }
        let mut frame: Option<Frame> = None;
        let mut scans = Vec::new();
        let mut progress: Option<Progress> = None;
        let mut tables = Tables::default();
        let mut quant: [Option<[u16; COEFFICIENTS]>; TABLES] = [None; TABLES];
        let mut seen = Vec::new();
        let mut restart = 0;
        let mut at = 2;
        for _ in 0..MAX_SEGMENTS {
            at = past_zeros(data, at);
            if data.get(at) != Some(&0xFF) {
                return Err(StegoError::Jpeg);
            }
            while data.get(at) == Some(&0xFF) {
                at += 1;
            }
            let marker = *data.get(at).ok_or(StegoError::Jpeg)?;
            at += 1;
            if marker == EOI {
                let frame = frame.ok_or(StegoError::Jpeg)?;
                match &progress {
                    // Coefficients no scan completes could not take a change.
                    Some(progress) if !progress.complete() => {
                        return Err(StegoError::JpegProfile);
                    }
                    None if seen.len() != frame.components.len() => return Err(StegoError::Jpeg),
                    _ => {}
                }
                return Ok(Self {
                    frame,
                    progressive: progress.is_some(),
                    scans,
                    definitions: tables.definitions,
                    quant,
                    end: at,
                });
            }
            let length = usize::from(read16(data, at)?);
            if length < 2 || at + length > data.len() {
                return Err(StegoError::Jpeg);
            }
            let body = &data[at + 2..at + length];
            let after = at + length;
            match marker {
                SOF0..=SOF2 => {
                    if frame.is_some() {
                        return Err(StegoError::Jpeg);
                    }
                    let read = Frame::read(body, at + 2..after)?;
                    if marker == SOF2 {
                        progress = Some(Progress::new(read.components.len()));
                    }
                    frame = Some(read);
                }
                DHT => tables.read(data, at + 2..after)?,
                DQT => read_quant(body, &mut quant)?,
                DRI => {
                    if body.len() != 2 {
                        return Err(StegoError::Jpeg);
                    }
                    restart = usize::from(u16::from_be_bytes([body[0], body[1]]));
                }
                SOS => {
                    let f = frame.as_ref().ok_or(StegoError::Jpeg)?;
                    if scans.len() >= MAX_SCANS {
                        return Err(StegoError::JpegProfile);
                    }
                    let selectors = read_selectors(body, f)?;
                    let band = match &mut progress {
                        Some(progress) => Some(progress.band(body, &selectors, &tables)?),
                        None => {
                            sequential(body, &selectors, &mut seen)?;
                            None
                        }
                    };
                    // A progressive scan needs only the table of its band, checked with it.
                    if selectors.iter().any(|s| {
                        quant[f.components[s.component].quant].is_none()
                            || band.is_none()
                                && (tables.dc[s.dc].is_none() || tables.ac[s.ac].is_none())
                    }) {
                        return Err(StegoError::Jpeg);
                    }
                    let entropy_end = entropy_end(data, after)?;
                    scans.push(Scan {
                        entropy: after..entropy_end,
                        selectors,
                        restart,
                        dc: tables.dc.clone(),
                        ac: tables.ac.clone(),
                        band,
                    });
                    at = entropy_end;
                    continue;
                }
                APP0..=APP15 | COM => {}
                _ => return Err(StegoError::JpegProfile),
            }
            at = after;
        }
        Err(StegoError::JpegProfile)
    }
}

fn read16(data: &[u8], at: usize) -> Result<u16, StegoError> {
    let two = data.get(at..at + 2).ok_or(StegoError::Jpeg)?;
    Ok(u16::from_be_bytes([two[0], two[1]]))
}

/// The Huffman tables in force, by slot, and where each came from.
#[derive(Default)]
struct Tables {
    dc: [Option<Huffman>; TABLES],
    ac: [Option<Huffman>; TABLES],
    dc_from: [Option<usize>; TABLES],
    ac_from: [Option<usize>; TABLES],
    definitions: Vec<Definition>,
}

impl Tables {
    /// Reads the DHT segment whose body is `segment`.
    fn read(&mut self, file: &[u8], segment: Range<usize>) -> Result<(), StegoError> {
        let mut at = segment.start;
        while at < segment.end {
            let class = file[at];
            let kind = class >> 4;
            let index = usize::from(class & 15);
            if kind > 1 || index >= TABLES {
                return Err(StegoError::Jpeg);
            }
            let (table, used) = Huffman::read(&file[at + 1..segment.end])?;
            let from = Some(self.definitions.len());
            if kind == 0 {
                self.dc[index] = Some(table);
                self.dc_from[index] = from;
            } else {
                self.ac[index] = Some(table);
                self.ac_from[index] = from;
            }
            let end = at + 1 + used;
            self.definitions.push(Definition {
                segment: segment.clone(),
                place: at + 1..end,
            });
            at = end;
        }
        Ok(())
    }
}

/// How far the scans of a progressive photo have come: per component and coefficient, the lowest
/// bit position coded, none before the first scan of it.
struct Progress(Vec<[Option<u8>; COEFFICIENTS]>);

impl Progress {
    fn new(components: usize) -> Self {
        Self(vec![[None; COEFFICIENTS]; components])
    }

    /// Whether every coefficient of every component came down to its last bit.
    fn complete(&self) -> bool {
        self.0.iter().flatten().all(|low| *low == Some(0))
    }

    /// The band of the scan header `data`, which must go on where the scans before it stopped
    /// (T.81 G.1.1.1.1).
    fn band(
        &mut self,
        data: &[u8],
        selectors: &[Selector],
        tables: &Tables,
    ) -> Result<Band, StegoError> {
        let [.., first, last, position] = *data else {
            return Err(StegoError::Jpeg);
        };
        let (first, last) = (usize::from(first), usize::from(last));
        let (high, low) = (position >> 4, position & 15);
        let fits = if first == 0 {
            last == 0
        } else {
            first <= last && last < COEFFICIENTS && selectors.len() == 1
        };
        if !fits || low > MAX_LOW || (high != 0 && high != low + 1) {
            return Err(StegoError::Jpeg);
        }
        let before = (high != 0).then_some(high);
        for s in selectors {
            let coded = &mut self.0[s.component];
            if (first > 0 && coded[0].is_none())
                || coded[first..=last].iter().any(|low| *low != before)
            {
                return Err(StegoError::Jpeg);
            }
            coded[first..=last].fill(Some(low));
        }
        let table = |s: &Selector| match (first, high) {
            (0, 0) => tables.dc_from[s.dc].map(Some).ok_or(StegoError::Jpeg),
            (0, _) => Ok(None),
            _ => tables.ac_from[s.ac].map(Some).ok_or(StegoError::Jpeg),
        };
        Ok(Band {
            first,
            last,
            high,
            low,
            tables: selectors.iter().map(table).collect::<Result<_, _>>()?,
        })
    }
}

fn read_quant(
    mut data: &[u8],
    tables: &mut [Option<[u16; COEFFICIENTS]>; TABLES],
) -> Result<(), StegoError> {
    while let Some(&class) = data.first() {
        let precision = class >> 4;
        let index = usize::from(class & 15);
        if precision != 0 || index >= TABLES || data.len() < 1 + COEFFICIENTS {
            return Err(StegoError::JpegProfile);
        }
        let mut table = [0; COEFFICIENTS];
        for i in 0..COEFFICIENTS {
            if data[i + 1] == 0 {
                return Err(StegoError::Jpeg);
            }
            table[ZIGZAG[i]] = u16::from(data[i + 1]);
        }
        // A redefined table would make the coefficients of earlier scans mean something else.
        if tables[index].is_some_and(|old| old != table) {
            return Err(StegoError::JpegProfile);
        }
        tables[index] = Some(table);
        data = &data[1 + COEFFICIENTS..];
    }
    Ok(())
}

fn read_selectors(data: &[u8], frame: &Frame) -> Result<Vec<Selector>, StegoError> {
    let count = usize::from(*data.first().ok_or(StegoError::Jpeg)?);
    if count == 0 || count > frame.components.len() || data.len() != 1 + count * 2 + 3 {
        return Err(StegoError::Jpeg);
    }
    let mut selectors: Vec<Selector> = Vec::with_capacity(count);
    for pair in data[1..1 + count * 2].as_chunks::<2>().0 {
        let component = frame
            .components
            .iter()
            .position(|c| c.id == pair[0])
            .ok_or(StegoError::Jpeg)?;
        let dc = usize::from(pair[1] >> 4);
        let ac = usize::from(pair[1] & 15);
        if dc >= TABLES || ac >= TABLES || selectors.iter().any(|s| s.component == component) {
            return Err(StegoError::Jpeg);
        }
        selectors.push(Selector { component, dc, ac });
    }
    Ok(selectors)
}

/// Checks the header `data` of a sequential scan, whose components no scan before it may have
/// (`seen`).
fn sequential(
    data: &[u8],
    selectors: &[Selector],
    seen: &mut Vec<usize>,
) -> Result<(), StegoError> {
    for s in selectors {
        if seen.contains(&s.component) {
            return Err(StegoError::Jpeg);
        }
        seen.push(s.component);
    }
    let tail = &data[data.len() - 3..];
    // Sequential DCT: spectral selection 0..63, no successive approximation (T.81 B.2.3). Samsung
    // Gallery's edits say Se = 0, which a sequential decoder ignores, as libjpeg does with a
    // warning: the scan is read as 0..63 and its header kept as found.
    if tail != [0, 63, 0] && tail != [0, 0, 0] {
        return Err(StegoError::JpegProfile);
    }
    Ok(())
}

/// The place after any zero bytes from `at`: every walk of the header passes over them before a
/// marker, as libjpeg does (a Leica M10-P pads its preview's first segment to 512 bytes with
/// them). They stay as found.
pub(crate) fn past_zeros(data: &[u8], mut at: usize) -> usize {
    while data.get(at) == Some(&0) {
        at += 1;
    }
    at
}

/// Where the scan's coded data ends: at the first marker that is no restart. A file that ends
/// before such a marker was cut short.
fn entropy_end(data: &[u8], mut at: usize) -> Result<usize, StegoError> {
    while at < data.len() {
        if data[at] != 0xFF {
            at += 1;
            continue;
        }
        let marker_at = at;
        at += 1;
        while data.get(at) == Some(&0xFF) {
            at += 1;
        }
        match data.get(at) {
            Some(0 | 0xD0..=0xD7) => at += 1,
            Some(_) => return Ok(marker_at),
            None => break,
        }
    }
    Err(StegoError::Damaged(crate::Damage::CutShort))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frame of a 64 × 48 photo whose components have these sampling factors.
    fn frame(factors: &[(u8, u8)]) -> Result<Frame, StegoError> {
        let mut data = vec![8, 0, 48, 0, 64, factors.len() as u8];
        for (id, (h, v)) in (1..).zip(factors) {
            data.extend([id, h << 4 | v, 0]);
        }
        Frame::read(&data, 0..0)
    }

    #[test]
    fn a_subsampling_has_a_name_only_when_the_factors_give_exactly_it() {
        for (factors, name) in [
            (&[(1, 1)][..], "grayscale"),
            (&[(1, 1), (1, 1), (1, 1)], "4:4:4"),
            (&[(2, 1), (2, 1), (2, 1)], "4:4:4"),
            (&[(2, 1), (1, 1), (1, 1)], "4:2:2"),
            (&[(2, 2), (1, 1), (1, 1)], "4:2:0"),
            (&[(2, 2), (1, 2), (1, 2)], "4:2:2"),
            (&[(1, 2), (1, 1), (1, 1)], "4:4:0"),
            (&[(4, 1), (1, 1), (1, 1)], "4:1:1"),
            // Factors with a remainder, chroma planes unlike each other, and a ratio with no name.
            (&[(3, 1), (2, 1), (2, 1)], "other"),
            (&[(2, 2), (1, 1), (2, 1)], "other"),
            (&[(2, 2), (2, 1), (1, 1)], "other"),
            (&[(4, 2), (1, 1), (1, 1)], "other"),
        ] {
            assert_eq!(frame(factors).unwrap().subsampling(), name, "{factors:?}");
        }
    }

    /// T.81 allows three such components in scans of their own; this crate asks the limit of ten
    /// blocks of the whole frame.
    #[test]
    fn a_frame_of_more_than_ten_blocks_is_outside_the_profile() {
        let refused = frame(&[(2, 2), (2, 2), (2, 2)]).err();
        assert_eq!(refused, Some(StegoError::JpegProfile));
        assert!(frame(&[(2, 2), (2, 2), (1, 1)]).is_ok());
    }
}
