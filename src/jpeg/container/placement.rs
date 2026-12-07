//! Where a camera puts the first block after the main image, and what it writes before it: Canon,
//! Nikon, Panasonic and Leica align the block to 512 bytes, Sony to 4096 from its quantization
//! tables, OM System and Olympus to 128 or 64. After a rewritten scan the block goes where the
//! camera would put it and the gap is filled as the camera fills it. A layout that the rule does
//! not give back exactly is kept as found, and one it cannot give for every length, or that a
//! camera not measured made, is written with its length kept.

use crate::StegoError;
use std::ops::Range;

/// What a camera counts its alignment from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
    /// The start of the file.
    File,
    /// The first quantization table segment (Sony).
    Tables,
}

/// Where in an alignment the block starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Offset {
    Fixed(usize),
    /// Fixed for each file, whatever it is in the original (Nikon's older models).
    OfTheFile,
}

/// A camera's rule: the block starts at the smallest position at least `min_gap` after the end
/// of the main image that is `offset` modulo `align`, counted from `anchor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pattern {
    align: usize,
    anchor: Anchor,
    offset: Offset,
    min_gap: usize,
}

const fn pattern(align: usize, anchor: Anchor, offset: Offset, min_gap: usize) -> Pattern {
    Pattern {
        align,
        anchor,
        offset,
        min_gap,
    }
}

/// The rule of one file: its pattern with the anchor and offset made positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rule {
    align: usize,
    origin: usize,
    offset: usize,
    min_gap: usize,
}

impl Rule {
    /// Where the block goes after a main image that ends at `end`.
    fn place(self, end: usize) -> Option<usize> {
        let earliest = end.checked_add(self.min_gap)?.checked_sub(self.origin)?;
        let start = earliest - earliest % self.align + self.offset;
        let start = if start >= earliest {
            start
        } else {
            start.checked_add(self.align)?
        };
        start.checked_add(self.origin)
    }
}

/// A maker, optionally one of its models, its rule and its fill.
type Known = (&'static [u8], Option<&'static [u8]>, Pattern, Fill);

/// Rules and fills measured on the public originals: every file of the maker, or of the model
/// where one is named, follows them.
const KNOWN: &[Known] = &[
    (b"Canon", None, SECTOR, OLD_BUFFER),
    (
        b"NIKON CORPORATION",
        None,
        pattern(SECTOR_BYTES, Anchor::File, Offset::OfTheFile, 0),
        ZEROS,
    ),
    (
        b"SONY",
        None,
        pattern(4096, Anchor::Tables, Offset::Fixed(0), 0),
        ZEROS,
    ),
    (b"Panasonic", Some(b"DC-G9"), SECTOR, OLD_BUFFER),
    (b"Panasonic", Some(b"DC-G9M2"), SECTOR, CLEARED),
    (b"Panasonic", Some(b"DC-S5"), SECTOR, OLD_BUFFER),
    (b"Panasonic", Some(b"DC-S5M2"), SECTOR, CLEARED),
    (b"Panasonic", Some(b"DC-S9"), SECTOR, CLEARED),
    (b"LEICA CAMERA AG", Some(b"LEICA SL2"), SECTOR, OLD_BUFFER),
    (
        b"LEICA CAMERA AG",
        Some(b"LEICA Q2"),
        pattern(SECTOR_BYTES, Anchor::File, Offset::Fixed(160), 160),
        OLD_BUFFER,
    ),
    (
        b"LEICA CAMERA AG",
        Some(b"LEICA Q3"),
        pattern(SECTOR_BYTES, Anchor::File, Offset::Fixed(256), 0),
        CLEARED,
    ),
    (
        b"LEICA CAMERA AG",
        Some(b"LEICA SL3"),
        pattern(SECTOR_BYTES, Anchor::File, Offset::Fixed(256), 0),
        CLEARED,
    ),
    (
        b"OM Digital Solutions",
        Some(b"OM-1"),
        pattern(128, Anchor::File, Offset::Fixed(0), 0),
        ZEROS_TO_64,
    ),
    (
        b"OM Digital Solutions",
        Some(b"OM-3"),
        pattern(128, Anchor::File, Offset::Fixed(0), 0),
        ZEROS_TO_64,
    ),
    (
        b"OM Digital Solutions",
        Some(b"OM-5"),
        pattern(64, Anchor::File, Offset::Fixed(0), 0),
        OLD_BUFFER,
    ),
    (
        b"OLYMPUS CORPORATION",
        Some(b"E-M1MarkIII"),
        pattern(64, Anchor::File, Offset::Fixed(0), 0),
        OLD_BUFFER,
    ),
];
/// The next 512-byte sector of the file.
const SECTOR: Pattern = pattern(SECTOR_BYTES, Anchor::File, Offset::Fixed(0), 0);
/// Newer Panasonic and Leica firmware: one-bytes to 8 bytes, zeros to the next 256 bytes.
const CLEARED: Fill = Fill {
    ones: true,
    clear: Clear::To(256),
};
/// OM System: zeros to the next 64 bytes.
const ZEROS_TO_64: Fill = Fill {
    ones: false,
    clear: Clear::To(64),
};
/// Nikon and Sony: zeros to the block.
const ZEROS: Fill = Fill {
    ones: false,
    clear: Clear::All,
};
/// A camera not measured that pads with one-bytes and clears the rest of the gap.
const ONES_THEN_ZEROS: Fill = Fill {
    ones: true,
    clear: Clear::All,
};
/// Older firmware leaves whatever its buffer held.
const OLD_BUFFER: Fill = Fill {
    ones: false,
    clear: Clear::None,
};

/// Cameras whose block is not placed by any such rule: Panasonic's GH6 puts a block of its own,
/// 0 to 384 bytes long, before its preview.
const UNPREDICTABLE: &[(&[u8], &[u8])] = &[(b"Panasonic", b"DC-GH6")];

/// The largest alignment from the file's start, and from the tables, that a camera not in the
/// table is assumed to use.
const MAX_FILE_ALIGN: usize = SECTOR_BYTES;
const MAX_TABLES_ALIGN: usize = 4096;
/// Fewest equal bytes that show a buffer of one value.
const MIN_CONSTANT: usize = 16;
/// A memory card's sector: a camera that writes whole sectors pads its files to a multiple.
const SECTOR_BYTES: usize = 512;
/// Below this, positions are taken as not aligned at all.
const MIN_ALIGN: usize = 16;

/// What fills the gap before the block: optionally one-bytes to an 8-byte boundary after the
/// image, then zeros to a boundary (`clear`), then whatever the camera's memory held there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fill {
    ones: bool,
    clear: Clear,
}

/// How far a camera clears after the image with zeros; never past the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clear {
    /// Not at all.
    None,
    /// To the next multiple of the size, at or after the padded end.
    To(usize),
    /// All the way.
    All,
}

impl Clear {
    fn until(self, at: usize) -> usize {
        match self {
            Self::None => at,
            Self::To(size) => at.next_multiple_of(size),
            Self::All => usize::MAX,
        }
    }
}

/// The largest power of two up to `max` that `value` is a multiple of.
fn alignment(value: usize, max: usize) -> usize {
    1_usize
        .checked_shl(value.trailing_zeros())
        .map_or(max, |a| a.min(max))
}

/// Whether the camera (maker, model) is measured to leave bytes of its memory after the image:
/// its fill does not clear the whole gap, or its layout is not predictable.
pub(crate) fn leaves_memory((make, name): (Option<&[u8]>, Option<&[u8]>)) -> bool {
    let maker = |m: &[u8]| make.is_some_and(|x| x.eq_ignore_ascii_case(m));
    let model = |n: &[u8]| name.is_some_and(|x| x.eq_ignore_ascii_case(n));
    UNPREDICTABLE.iter().any(|(m, n)| maker(m) && model(n))
        || KNOWN
            .iter()
            .filter(|(m, n, _, _)| maker(m) && n.is_none_or(model))
            .max_by_key(|(_, n, _, _)| n.is_some())
            .is_some_and(|(_, _, _, fill)| !matches!(fill.clear, Clear::All))
}

/// Whether the maker is one that aligns the block after the image, measured on some of its models
/// or seen to on others (DEVIATIONS.md C4): for a model not measured, a block right at the image's
/// end does not show that it never aligns. Names are matched by their start, case aside, so that
/// "OLYMPUS IMAGING CORP." and a Coolpix's "NIKON" count too.
pub(crate) fn aligns(make: Option<&[u8]>) -> bool {
    const ALIGNING: [&[u8]; 10] = [
        b"canon",
        b"nikon",
        b"sony",
        b"panasonic",
        b"leica",
        b"om digital",
        b"olympus",
        b"fujifilm",
        b"ricoh",
        b"sigma",
    ];
    make.is_some_and(|x| {
        ALIGNING.iter().any(|m| {
            x.get(..m.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(m))
        })
    })
}

/// What follows `end` in a file of whole sectors when it is less than a sector: the rest of the
/// last one, which such a camera fills from its memory. Empty otherwise.
pub(crate) fn last_sector_rest(length: usize, end: usize) -> Range<usize> {
    if length.is_multiple_of(SECTOR_BYTES) && length - end < SECTOR_BYTES {
        end..length
    } else {
        length..length
    }
}

/// The one value, 0x00 or 0xFF, of every byte of `parts`, when they hold at least `least`.
pub(crate) fn blank(parts: [&[u8]; 2], least: usize) -> Option<u8> {
    let mut all = parts.into_iter().flatten();
    let first = *all.clone().next()?;
    let count = parts[0].len() + parts[1].len();
    (matches!(first, 0x00 | 0xFF) && count >= least && all.all(|&b| b == first)).then_some(first)
}

/// The layout after the main image of an aligning camera.
pub(crate) struct Placement {
    rule: Rule,
    fill: Fill,
    /// The original end of the main image and start of the block.
    end: usize,
    block: usize,
    /// What the camera's memory holds past its own fill, where it is the same at every place
    /// (blank memory); `None` when it shows an earlier photo's bytes or too few to tell. Only
    /// a camera that clears the whole gap needs none.
    memory: Option<u8>,
    /// Whether the rest of a sector camera's last sector, which moves with the blocks, is
    /// absent or blank.
    rest_blank: bool,
    /// Whether the rule is a measured one.
    known: bool,
}

impl Placement {
    /// The placement of `bytes`, whose main image ends at `end` and whose first block after it
    /// starts at `block`; `tables` is where the first quantization table segment starts. `None`
    /// for a camera that puts the block right after the image without aligning it.
    pub(crate) fn read(
        bytes: &[u8],
        (end, block): (usize, usize),
        tables: Option<usize>,
        camera: (Option<&[u8]>, Option<&[u8]>),
        rest: Range<usize>,
    ) -> Result<Option<Self>, StegoError> {
        let maker = |make: &[u8]| camera.0.is_some_and(|m| m.eq_ignore_ascii_case(make));
        let model = |name: &[u8]| camera.1.is_some_and(|m| m.eq_ignore_ascii_case(name));
        if UNPREDICTABLE
            .iter()
            .any(|(make, name)| maker(make) && model(name))
        {
            return Err(StegoError::TrailingData);
        }
        // A model's own rule comes before its maker's.
        let known = KNOWN
            .iter()
            .filter(|(make, name, _, _)| maker(make) && name.is_none_or(model))
            .max_by_key(|(_, name, _, _)| name.is_some());
        let (pattern, fills) = match known {
            Some(&(_, _, pattern, fill)) => (pattern, vec![fill]),
            None if block == end => return Ok(None),
            None => {
                let from_file = alignment(block, MAX_FILE_ALIGN);
                let from_tables = tables
                    .and_then(|t| block.checked_sub(t))
                    .map_or(0, |b| alignment(b, MAX_TABLES_ALIGN));
                let (align, anchor) = if from_tables > from_file {
                    (from_tables, Anchor::Tables)
                } else {
                    (from_file, Anchor::File)
                };
                // A gap that is not alignment is taken if it holds nothing but zeros; it does not
                // show the camera's rule, so the container keeps the length (DEVIATIONS.md C4).
                if align < MIN_ALIGN {
                    return if bytes[end..block].iter().all(|&b| b == 0) {
                        Ok(None)
                    } else {
                        Err(StegoError::TrailingData)
                    };
                }
                // For a camera not measured, only a fill that gives every byte of any gap counts.
                let fills = vec![ZEROS, ONES_THEN_ZEROS];
                (pattern(align, anchor, Offset::Fixed(0), 0), fills)
            }
        };
        let origin = match pattern.anchor {
            Anchor::File => 0,
            Anchor::Tables => tables.ok_or(StegoError::TrailingData)?,
        };
        let offset = match pattern.offset {
            Offset::Fixed(offset) => offset,
            Offset::OfTheFile => (block - origin) % pattern.align,
        };
        let rule = Rule {
            align: pattern.align,
            origin,
            offset,
            min_gap: pattern.min_gap,
        };
        if rule.place(end) != Some(block) {
            return Err(StegoError::TrailingData);
        }
        let mut placement = Self {
            rule,
            fill: OLD_BUFFER,
            end,
            block,
            memory: None,
            rest_blank: true,
            known: known.is_some(),
        };
        // Only a camera that writes whole sectors shows its memory in the rest of the last one.
        let rest = if placement.sectors() {
            &bytes[rest]
        } else {
            &[]
        };
        placement.rest_blank = rest.is_empty() || blank([rest, &[]], 1).is_some();
        for fill in fills {
            placement.fill = fill;
            let padded = placement.padded(end).min(block);
            let cleared = placement.cleared(end).min(block);
            let own = bytes[end..padded].iter().all(|&b| b == 0xFF)
                && bytes[padded..cleared].iter().all(|&b| b == 0);
            if !own {
                continue;
            }
            if fill.clear == Clear::All {
                return Ok(Some(placement));
            }
            // Past its own fill the gap shows the camera's memory: bytes of an earlier, longer
            // photo, at the same offsets as in that photo. A block that moves could not keep them
            // there, so only memory of one value, as far as the photo shows it, can be written.
            placement.memory = blank([&bytes[cleared..block], rest], MIN_CONSTANT);
            return Ok(Some(placement));
        }
        Err(StegoError::TrailingData)
    }

    /// Where one-bytes end after a main image that ends at `end`.
    fn padded(&self, end: usize) -> usize {
        if self.fill.ones {
            end.next_multiple_of(8)
        } else {
            end
        }
    }

    /// Where one-bytes and zeros end after a main image that ends at `end`.
    fn cleared(&self, end: usize) -> usize {
        let padded = self.padded(end);
        self.fill.clear.until(padded).max(padded)
    }

    /// The block's new start and the gap's bytes when the main image ends at `new_end` and the
    /// rule's origin (Sony's tables) has moved to `origin`.
    pub(crate) fn gap(
        &self,
        new_end: usize,
        origin: usize,
    ) -> Result<(usize, Vec<u8>), StegoError> {
        let rule = Rule {
            origin,
            ..self.rule
        };
        let start = rule.place(new_end).ok_or(StegoError::Metadata)?;
        let mut gap = Vec::new();
        gap.try_reserve_exact(start - new_end)
            .map_err(|_| StegoError::Memory)?;
        let cleared = self.cleared(new_end).min(start);
        gap.resize(self.padded(new_end).min(start) - new_end, 0xFF);
        gap.resize(cleared - new_end, 0);
        if cleared < start {
            gap.resize(start - new_end, self.memory.ok_or(StegoError::Layout)?);
        }
        Ok((start, gap))
    }

    /// Whether every length of the image gets a gap, and a last sector, the camera itself would
    /// write. Only a measured rule is followed to a new length: for a camera not measured, a
    /// rule guessed from one file stays a guess, and the photo keeps its length instead.
    pub(crate) const fn writable(&self) -> bool {
        self.known && self.rest_blank && (self.clears_all() || self.memory.is_some())
    }

    /// Whether the camera clears the whole gap, so that it leaves none of its memory there.
    pub(crate) const fn clears_all(&self) -> bool {
        matches!(self.fill.clear, Clear::All)
    }

    /// Whether the rest of the last sector is absent or blank.
    pub(crate) const fn rest_blank(&self) -> bool {
        self.rest_blank
    }

    /// The original end of the main image and start of the block.
    pub(crate) const fn span(&self) -> (usize, usize) {
        (self.end, self.block)
    }

    /// Where the rule counts from: 0, or the original place of Sony's tables.
    pub(crate) const fn origin(&self) -> usize {
        self.rule.origin
    }

    /// Whether the rule is a measured camera's whole sectors from the file's start.
    pub(crate) const fn sectors(&self) -> bool {
        self.known && self.rule.origin == 0 && self.rule.align == SECTOR_BYTES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(align: usize, offset: usize, min_gap: usize) -> Rule {
        Rule {
            align,
            origin: 0,
            offset,
            min_gap,
        }
    }

    #[test]
    fn the_rule_places_the_block_as_each_camera_does() {
        // Panasonic: the next sector.
        assert_eq!(rule(512, 0, 0).place(6_993_308), Some(6_993_408));
        // Leica Q2: 160 into a sector, at least 160 bytes on.
        assert_eq!(rule(512, 160, 160).place(11_068_566), Some(11_069_088));
        // Leica SL3: 256 into a sector, as soon as it fits.
        assert_eq!(rule(512, 256, 0).place(512 * 7 + 238), Some(512 * 7 + 256));
        assert_eq!(rule(128, 0, 0).place(1024), Some(1024));
        // Sony: 4096 counted from its tables.
        let sony = Rule {
            align: 4096,
            origin: 53_978,
            offset: 0,
            min_gap: 0,
        };
        assert_eq!(sony.place(6_764_647), Some(6_767_322));
    }

    const EMPTY: Range<usize> = 0..0;

    /// A main image of `end` bytes (all 0x11), the gap a Panasonic-like camera writes (ones to 8,
    /// zeros to the sector), a block of 100 bytes and the rest of its sector (`rest`).
    fn sector_file(end: usize, rest: u8) -> Vec<u8> {
        let mut bytes = vec![0x11; end];
        let block = end.next_multiple_of(512);
        let pad = (8 - end % 8) % 8;
        bytes.resize(end + pad, 0xFF);
        bytes.resize(block, 0);
        bytes.extend_from_slice(&[0xAA; 100]);
        bytes.resize((block + 100).next_multiple_of(512), rest);
        bytes
    }

    #[test]
    fn a_cleared_sector_is_written_for_any_length_when_its_memory_is_blank() {
        let camera = (Some(&b"Panasonic"[..]), Some(&b"DC-S9"[..]));
        let bytes = sector_file(1000, 0);
        let placement = Placement::read(&bytes, (1000, 1024), None, camera, 1124..1536)
            .unwrap()
            .unwrap();
        assert!(placement.writable());
        assert_eq!(placement.gap(1000, 0).unwrap().1, &bytes[1000..1024]);
        for new_end in [990, 1003] {
            let (start, gap) = placement.gap(new_end, 0).unwrap();
            assert_eq!(start, 1024);
            assert_eq!(
                gap,
                sector_file(new_end, 0)[new_end..start],
                "end {new_end}"
            );
        }
        // Into the next sector: ones to 8 bytes, zeros to the next 256, then the camera's blank
        // memory, which the rest of the sector shows.
        let (start, gap) = placement.gap(1030, 0).unwrap();
        assert_eq!(start, 1536);
        assert_eq!(gap[..2], [0xFF, 0xFF]);
        assert!(gap[2..].iter().all(|&b| b == 0));
        // Memory of another value, one other byte in it, or none shown at all: some length of
        // the image would need bytes the photo cannot give, so the photo is not written.
        let mut varied = bytes.clone();
        varied[1300] = 0x5C;
        for (bytes, rest) in [
            (sector_file(1000, 0x5C), 1124..1536),
            (varied, 1124..1536),
            (bytes, EMPTY),
        ] {
            let placement = Placement::read(&bytes, (1000, 1024), None, camera, rest)
                .unwrap()
                .unwrap();
            assert!(!placement.writable());
            assert!(placement.gap(1003, 0).is_ok());
            assert_eq!(placement.gap(1030, 0).err(), Some(StegoError::Layout));
        }
    }

    #[test]
    fn om_system_clears_to_64_bytes_and_shows_its_memory_after() {
        let mut bytes = vec![0x22; 266];
        bytes.resize(320, 0);
        bytes.resize(384, 0xFF);
        bytes.extend_from_slice(&[0xD8; 10]);
        let camera = (Some(&b"OM Digital Solutions"[..]), Some(&b"OM-3"[..]));
        let placement = Placement::read(&bytes, (266, 384), None, camera, EMPTY)
            .unwrap()
            .unwrap();
        let (start, gap) = placement.gap(330, 0).unwrap();
        assert_eq!((start, gap), (384, vec![0; 54]));
        let (_, gap) = placement.gap(270, 0).unwrap();
        assert_eq!(gap, [vec![0; 50], vec![0xFF; 64]].concat());
        // The block one byte off the camera's place.
        assert!(Placement::read(&bytes, (266, 383), None, camera, EMPTY).is_err());
        // An earlier photo's bytes past the zeros.
        assert!(placement.writable());
        bytes[350] = 0x5C;
        let placement = Placement::read(&bytes, (266, 384), None, camera, EMPTY)
            .unwrap()
            .unwrap();
        assert!(!placement.writable());
    }

    #[test]
    fn nikon_keeps_each_file_s_place_in_its_sectors_and_sony_counts_from_its_tables() {
        let mut bytes = vec![0x33; 1000];
        bytes.resize(1179, 0);
        bytes.extend_from_slice(&[0xD8; 10]);
        let nikon = (Some(&b"NIKON CORPORATION"[..]), Some(&b"NIKON D7500"[..]));
        let placement = Placement::read(&bytes, (1000, 1179), None, nikon, EMPTY)
            .unwrap()
            .unwrap();
        // 1179 is 155 into its sector; a longer image puts the block 155 into the next.
        let (start, gap) = placement.gap(1300, 0).unwrap();
        assert_eq!((start, gap), (1691, vec![0; 391]));
        assert!(placement.writable());
        // The rest of a whole-sector file moves with the blocks: an earlier photo's bytes there
        // stop writing even where the gap is all zeros.
        let mut sectors = bytes.clone();
        sectors.resize(1536, 0x5A);
        let placement = Placement::read(&sectors, (1000, 1179), None, nikon, 1189..1536)
            .unwrap()
            .unwrap();
        assert!(!placement.writable());
        let sony = (Some(&b"SONY"[..]), Some(&b"ILCE-6600"[..]));
        let mut bytes = vec![0x44; 3000];
        bytes.resize(4096 + 100, 0);
        bytes.extend_from_slice(&[0xD8; 10]);
        let placement = Placement::read(&bytes, (3000, 4196), Some(100), sony, EMPTY)
            .unwrap()
            .unwrap();
        assert_eq!(placement.gap(4200, 100).unwrap().0, 8292);
        // Tables moved by one byte (a longer XMP length before them) move the block with them.
        assert_eq!(placement.gap(4200, 101).unwrap().0, 8293);
    }

    #[test]
    fn an_earlier_photo_in_the_gap_stops_writing_and_blank_memory_goes_on() {
        // Canon: the next sector, an earlier photo's bytes (0x60 to 0x7F) after an image of 0x11.
        let mut bytes = vec![0x11; 900];
        bytes.extend((0..124).map(|i| 0x60 + (i % 32) as u8));
        bytes.extend_from_slice(&[0xD8; 10]);
        let canon = (Some(&b"Canon"[..]), Some(&b"Canon EOS R5"[..]));
        let writable = |bytes: &[u8], span, rest| {
            Placement::read(bytes, span, None, canon, rest)
                .unwrap()
                .unwrap()
                .writable()
        };
        assert!(!writable(&bytes, (900, 1024), EMPTY));
        // Memory of one value (Canon's R1 shows one-bytes) is the same at every length.
        bytes[900..1024].fill(0xFF);
        let placement = Placement::read(&bytes, (900, 1024), None, canon, EMPTY)
            .unwrap()
            .unwrap();
        for (new_end, start) in [(899, 1024), (1100, 1536)] {
            let (at, gap) = placement.gap(new_end, 0).unwrap();
            assert_eq!((at, gap.len()), (start, start - new_end));
            assert!(gap.iter().all(|&b| b == 0xFF));
        }
        // Fewer than 16 zeros tell nothing about the memory; 16 do.
        for (end, taken) in [(1009, false), (1008, true)] {
            let bytes = [vec![0x11; end], vec![0; 1024 - end], vec![0xD8; 10]].concat();
            assert_eq!(writable(&bytes, (end, 1024), EMPTY), taken, "end {end}");
        }
        // An image right against the block shows no memory at all, unless the rest of a
        // whole-sector file shows it; a camera that aligns to 64 bytes shows none there.
        let flush = [vec![0x11; 1024], vec![0xD8; 10]].concat();
        assert!(!writable(&flush, (1024, 1024), EMPTY));
        let sectors = [flush, vec![0; 1024 - 10]].concat();
        assert!(writable(&sectors, (1024, 1024), 1034..2048));
        let om = (Some(&b"OM Digital Solutions"[..]), Some(&b"OM-5"[..]));
        let placement = Placement::read(&sectors, (1024, 1024), None, om, 1034..2048)
            .unwrap()
            .unwrap();
        assert!(!placement.writable());
    }

    #[test]
    fn makers_that_align_on_measured_models_are_known() {
        assert!(aligns(Some(b"Panasonic")));
        assert!(aligns(Some(b"nikon corporation")));
        assert!(aligns(Some(b"OLYMPUS IMAGING CORP.")));
        assert!(aligns(Some(b"NIKON")));
        assert!(aligns(Some(b"FUJIFILM")));
        assert!(!aligns(Some(b"SON")));
        assert!(!aligns(Some(b"Xiaomi")));
        assert!(!aligns(None));
    }

    #[test]
    fn cameras_measured_to_leave_memory_are_named() {
        assert!(leaves_memory((Some(b"Canon"), Some(b"Canon EOS R5"))));
        assert!(leaves_memory((Some(b"Panasonic"), Some(b"DC-GH6"))));
        assert!(leaves_memory((Some(b"PANASONIC"), Some(b"DC-G9"))));
        assert!(!leaves_memory((
            Some(b"NIKON CORPORATION"),
            Some(b"NIKON Z 8")
        )));
        assert!(!leaves_memory((Some(b"SONY"), None)));
        assert!(!leaves_memory((None, None)));
    }

    #[test]
    fn an_unknown_camera_with_data_in_its_gap_is_not_followed() {
        let mut bytes = vec![0x11; 1001];
        bytes.extend_from_slice(&[0x42; 23]);
        bytes.extend_from_slice(&[0xD8; 10]);
        let unknown = (None, None);
        // Aligned or not, a gap that no fill gives byte for byte may hold a block of its own: the
        // photo is kept as found.
        assert_eq!(
            Placement::read(&bytes, (1001, 1024), None, unknown, EMPTY).err(),
            Some(StegoError::TrailingData)
        );
        assert_eq!(
            Placement::read(&bytes, (1001, 1023), None, unknown, EMPTY).err(),
            Some(StegoError::TrailingData)
        );
    }

    #[test]
    fn an_unknown_camera_that_packs_its_blocks_is_left_alone() {
        let bytes = vec![0; 2000];
        let unknown = (None, None);
        assert!(
            Placement::read(&bytes, (1001, 1001), None, unknown, EMPTY)
                .unwrap()
                .is_none()
        );
        // A gap to an odd place is not alignment.
        assert!(
            Placement::read(&bytes, (1001, 1005), None, unknown, EMPTY)
                .unwrap()
                .is_none()
        );
        // A gap to a sector is.
        assert!(
            Placement::read(&bytes, (1001, 1024), None, unknown, EMPTY)
                .unwrap()
                .is_some()
        );
        // A camera known to follow no such rule is refused even where one would fit.
        let gh6 = (Some(&b"Panasonic"[..]), Some(&b"DC-GH6"[..]));
        assert_eq!(
            Placement::read(&bytes, (1001, 1024), None, gh6, EMPTY).err(),
            Some(StegoError::TrailingData)
        );
    }
}
