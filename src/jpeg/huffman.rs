//! Canonical Huffman tables of a JPEG file (T.81 annex C), for reading and for writing, and the
//! best table for a count of symbols, as libjpeg makes it (T.81 K.2).

use super::bits::Reader;
use crate::{Damage, StegoError};

const LENGTHS: usize = 16;

/// One table: the count of codes of each length and the symbols in code order.
#[derive(Clone, Debug)]
pub(crate) struct Huffman {
    counts: [u8; LENGTHS],
    symbols: Vec<u8>,
    /// The code and its length for each symbol, or length 0 for a symbol the table lacks.
    codes: Vec<(u16, u8)>,
}

impl Huffman {
    /// Reads a table from a DHT body after its class byte; returns it and the bytes used.
    pub(crate) fn read(bytes: &[u8]) -> Result<(Self, usize), StegoError> {
        if bytes.len() < LENGTHS {
            return Err(StegoError::Jpeg);
        }
        let mut counts = [0; LENGTHS];
        counts.copy_from_slice(&bytes[..LENGTHS]);
        let count = counts.iter().map(|v| usize::from(*v)).sum::<usize>();
        if count == 0 || count > 256 || bytes.len() < LENGTHS + count {
            return Err(StegoError::Jpeg);
        }
        let mut available = 1_i32;
        for n in counts {
            available = available * 2 - i32::from(n);
            if available < 0 {
                return Err(StegoError::Jpeg);
            }
        }
        // A complete tree would assign the all-ones code that T.81 reserves for padding.
        if available == 0 {
            return Err(StegoError::Jpeg);
        }
        let symbols = bytes[LENGTHS..LENGTHS + count].to_vec();
        let mut codes = vec![(0_u16, 0_u8); 256];
        let mut code = 0_u16;
        let mut next = symbols.iter();
        for (length, &n) in (1_u8..).zip(&counts) {
            for _ in 0..n {
                let symbol = *next.next().ok_or(StegoError::Jpeg)?;
                // A symbol listed twice would decode one way and encode another.
                if codes[usize::from(symbol)].1 != 0 {
                    return Err(StegoError::Jpeg);
                }
                codes[usize::from(symbol)] = (code, length);
                code += 1;
            }
            code <<= 1;
        }
        Ok((
            Self {
                counts,
                symbols,
                codes,
            },
            LENGTHS + count,
        ))
    }

    /// Decodes one symbol; a code the table lacks is a damaged image.
    pub(crate) fn decode(&self, bits: &mut Reader<'_>) -> Result<u8, StegoError> {
        let mut code = 0_usize;
        let mut first = 0;
        let mut base = 0;
        for count in self.counts {
            code = code * 2 + usize::from(bits.bit()?);
            let count = usize::from(count);
            if code >= first && code < first + count {
                return Ok(self.symbols[base + code - first]);
            }
            base += count;
            first = (first + count) * 2;
        }
        Err(StegoError::Damaged(Damage::Corrupt))
    }

    /// The code and its length for `symbol`; `None` when the table has no code for it.
    pub(crate) fn code(&self, symbol: u8) -> Option<(u16, u8)> {
        let found = self.codes[usize::from(symbol)];
        (found.1 != 0).then_some(found)
    }

    /// Whether the table has a code for `symbol`.
    pub(crate) fn has(&self, symbol: u8) -> bool {
        self.codes[usize::from(symbol)].1 != 0
    }
}

/// The code symbols have at most, before they are limited to 16 bits: one more than there are.
const SYMBOLS: usize = 257;

/// How an encoder settles which of equally frequent symbols gets the shorter code. All else is the
/// same in both: the two rarest are joined, the later symbol first (T.81 K.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Order {
    /// libjpeg: symbols in the order of their value, a joined pair in the place of its first.
    Libjpeg,
    /// Photoshop, as read from the tables of its progressive photos: symbols by size, then by run,
    /// a joined pair in the place of its second.
    Photoshop,
}

impl Order {
    pub(crate) const ALL: [Self; 2] = [Self::Libjpeg, Self::Photoshop];

    /// The place of `symbol`, and the symbol at a place: the two are each other's inverse.
    const fn place(self, symbol: u8) -> u8 {
        match self {
            Self::Libjpeg => symbol,
            Self::Photoshop => symbol.rotate_left(4),
        }
    }
}

/// How often each symbol is coded, and the reserved one that keeps the all-ones code free.
pub(crate) struct Tally([u64; SYMBOLS]);

impl Default for Tally {
    fn default() -> Self {
        let mut counts = [0; SYMBOLS];
        counts[SYMBOLS - 1] = 1;
        Self(counts)
    }
}

impl Tally {
    pub(crate) const fn add(&mut self, symbol: u8) {
        self.0[symbol as usize] += 1;
    }

    /// The counts and symbols of the table that codes this tally in the fewest bits, as they
    /// stand in a DHT segment, equal counts settled by `order`, so that the photo's own table
    /// comes back.
    pub(crate) fn best_table(&self, order: Order) -> Result<Vec<u8>, StegoError> {
        let mut counts = self.0;
        for symbol in 0..=u8::MAX {
            counts[usize::from(order.place(symbol))] = self.0[usize::from(symbol)];
        }
        let mut sizes = [0_usize; SYMBOLS];
        let mut next = [None; SYMBOLS];
        let rarest = |counts: &[u64; SYMBOLS], but: Option<usize>| {
            (0..SYMBOLS)
                .rev()
                .filter(|&i| counts[i] > 0 && Some(i) != but)
                .min_by_key(|&i| counts[i])
        };
        while let Some(first) = rarest(&counts, None) {
            let Some(second) = rarest(&counts, Some(first)) else {
                break;
            };
            let (first, second) = match order {
                Order::Libjpeg => (first, second),
                Order::Photoshop => (second, first),
            };
            counts[first] += counts[second];
            counts[second] = 0;
            // Every symbol under the two joined trees gets one bit more; the chains are joined.
            let mut at = first;
            loop {
                sizes[at] += 1;
                match next[at] {
                    Some(after) => at = after,
                    None => break,
                }
            }
            next[at] = Some(second);
            let mut at = Some(second);
            while let Some(symbol) = at {
                sizes[symbol] += 1;
                at = next[symbol];
            }
        }
        let mut lengths = [0_usize; SYMBOLS];
        for &size in sizes.iter().filter(|&&size| size > 0) {
            lengths[size] += 1;
        }
        // Codes longer than 16 bits move up in pairs: one takes the place of their prefix, the
        // other goes beside a shorter code (T.81 figure K.3).
        for long in (LENGTHS + 1..SYMBOLS).rev() {
            while lengths[long] > 0 {
                let short = (1..long - 1)
                    .rev()
                    .find(|&length| lengths[length] > 0)
                    .ok_or(StegoError::Coding)?;
                lengths[long] -= 2;
                lengths[long - 1] += 1;
                lengths[short + 1] += 2;
                lengths[short] -= 1;
            }
        }
        // The reserved symbol has the longest code.
        let longest = (1..=LENGTHS)
            .rev()
            .find(|&length| lengths[length] > 0)
            .ok_or(StegoError::Coding)?;
        lengths[longest] -= 1;
        let mut body = Vec::with_capacity(LENGTHS + SYMBOLS);
        for &count in &lengths[1..=LENGTHS] {
            body.push(u8::try_from(count).map_err(|_| StegoError::Coding)?);
        }
        let mut symbols: Vec<u8> = (0..=u8::MAX)
            .filter(|&place| sizes[usize::from(place)] > 0)
            .collect();
        symbols.sort_by_key(|&place| sizes[usize::from(place)]);
        body.extend(symbols.into_iter().map(|place| order.place(place)));
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The luminance DC table of T.81 table K.3.
    const K3: [u8; 28] = [
        0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11,
    ];

    #[test]
    fn codes_follow_table_k3() {
        let (table, used) = Huffman::read(&K3).unwrap();
        assert_eq!(used, 28);
        // T.81 table K.3: category 0 is 00, category 5 is 110, category 11 is 111111110.
        assert_eq!(table.code(0), Some((0b00, 2)));
        assert_eq!(table.code(5), Some((0b110, 3)));
        assert_eq!(table.code(11), Some((0b1_1111_1110, 9)));
        assert_eq!(table.code(12), None);
    }

    /// The table of a band of chroma in a photo Photoshop saved (`Order::Photoshop`), and the two
    /// orders apart where many symbols are equally rare.
    #[test]
    fn the_best_table_settles_equal_counts_in_the_encoder_s_order() {
        let tally = |counts: &[(u8, usize)]| {
            let mut tally = Tally::default();
            for &(symbol, count) in counts {
                (0..count).for_each(|_| tally.add(symbol));
            }
            tally
        };
        let real = tally(&[
            (0, 1),
            (0x21, 3),
            (0x80, 1),
            (0xC0, 1),
            (0xD0, 1),
            (0xE0, 2),
        ]);
        let mut own = vec![0, 1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        own.extend([0x21, 0, 0x80, 0xC0, 0xD0, 0xE0]);
        assert_eq!(real.best_table(Order::Photoshop).unwrap(), own);
        assert_ne!(real.best_table(Order::Libjpeg).unwrap(), own);
        // One symbol gets the code 0: the all-ones code stays free.
        let one = tally(&[(7, 9)]).best_table(Order::Libjpeg).unwrap();
        assert_eq!((one[0], &one[16..]), (1, &[7][..]));
        // Counts that grow like Fibonacci's numbers want codes beyond 16 bits; they are cut to 16.
        let (mut a, mut b) = (1, 1);
        let steep: Vec<(u8, usize)> = (0..24)
            .map(|symbol| {
                (a, b) = (b, a + b);
                (symbol, a)
            })
            .collect();
        for order in Order::ALL {
            let body = tally(&steep).best_table(order).unwrap();
            let (table, used) = Huffman::read(&body).unwrap();
            assert_eq!(used, body.len());
            assert!((0..24).all(|symbol| table.has(symbol)));
            assert!(body[15] > 0, "some code takes all 16 bits");
        }
    }

    #[test]
    fn a_complete_tree_and_a_repeated_symbol_are_refused() {
        let complete = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2];
        assert!(Huffman::read(&complete).is_err());
        let repeated = [0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1];
        assert!(Huffman::read(&repeated).is_err());
    }
}
