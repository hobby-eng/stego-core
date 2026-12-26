//! Whether a secret and a decoy fit a set of photos, by the same placement rules as writing:
//! slices in proportion to each photo's room, or the whole message in every photo of a k-of-n
//! set, and the room behind a decoy.

use crate::content::{CONTENT_HEADER, Content};
use crate::cover::{Cover, hidden_bits, room_bits, sites_for_room};
use crate::hide::{decoy_body, largest_inner_part, largest_outer_part, region_sites, slot_of};
use crate::mode::{Mode, Settings};
use crate::parts::{PART_HEADER, slice_lengths};
use crate::record::{LENGTH_BYTES, bodies, body_for, largest_body_bits, record_bits};
use crate::sites::{SiteRule, Sites};
use crate::{StegoError, threshold};

/// The room for one message, in bytes of its text or file. The name of a file takes room too,
/// so the room is given for the message as it is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    /// The message's own size.
    pub needed: usize,
    /// The largest message of this kind and name at the settings' planned rate. For a secret
    /// behind a decoy in the decoy mode an estimate, as [`Room::maximum`] is.
    pub recommended: usize,
    /// The largest message the room promises, by size: placed with a margin below where the
    /// trellis stops, and in a set by a bound on each photo's slice that holds for every shorter
    /// message too. Writing may take somewhat more: the trellis may place it, and a longer
    /// message may happen to split so that each photo's own slice still fits.
    ///
    /// For a secret behind a decoy in the decoy mode it is an estimate and no promise: how much
    /// the decoy's changes carry depends on where they fall, and in a photo of mostly ones it can
    /// be far too high, so that writing answers [`StegoError::HiddenLong`].
    pub maximum: usize,
    /// The photo, by its index among those given, whose room ends the recommended size first:
    /// the one to replace with a larger photo when the message does not fit.
    pub limiting: Option<usize>,
}

impl Room {
    /// Whether the message fits at the settings' planned rate.
    #[must_use]
    pub const fn fits(&self) -> bool {
        self.needed <= self.recommended
    }

    /// Whether the message fits the largest the room promises.
    #[must_use]
    pub const fn possible(&self) -> bool {
        self.needed <= self.maximum
    }

    /// Bytes left at the settings' planned rate; negative when the message is that much too large.
    #[must_use]
    pub fn spare(&self) -> i64 {
        i64::try_from(self.recommended).unwrap_or(i64::MAX)
            - i64::try_from(self.needed).unwrap_or(i64::MAX)
    }
}

/// The rooms of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fit {
    /// The secret's room.
    pub secret: Room,
    /// The decoy's room, in the decoy mode.
    pub decoy: Option<Room>,
    /// Photos of the set that may be lost with the message still readable: n − k for any k of
    /// n, none when every photo is needed.
    pub may_lose: usize,
}

/// One photo's limits in bits of a record at the two rates.
struct Limits {
    /// The photo's sites under the rule, among which a separate secret's part is keyed.
    sites: usize,
    /// The sites a record may change: the weight by which a message is split over photos.
    movable: usize,
    /// Those of them that may move either way, which a secret behind a decoy needs.
    two_way: usize,
    recommended: usize,
    maximum: usize,
}

/// How much room `secret` and `decoy` have in `covers` under `settings`, by the sizes of their
/// records: a conservative bound, not a promise that the coder places them, which only writing
/// shows. The room of a secret behind a decoy in the decoy mode is an estimate, which may be too
/// high ([`Room::maximum`]). Fails for the same requests writing would refuse: no photos or too many, a duplicate photo, a photo that `settings`
/// cannot write ([`crate::Length`]: `Layout`, `LengthNotKept`, `TrailingData` under `strict`,
/// `NotPlain` under `plain`) or whose Apple table of restart places has a form not known
/// (`Metadata`), a record that may check the image under `strict` (`SuspectRecord`), the camera's
/// own image authentication (`Signed`), a video that XMP declares in a photo that still opens
/// (`Video`), a site rule whose moves a photo's Huffman table cannot code, a tuning the cost model has no use for, a decoy that doesn't match the mode, or an
/// impossible threshold.
pub fn fit(
    covers: &[&Cover],
    settings: &Settings,
    secret: &Content,
    decoy: Option<&Content>,
) -> Result<Fit, StegoError> {
    crate::hide::check_carriers(covers, settings)?;
    threshold::check_needed(settings.needed, covers.len())?;
    let limits: Vec<Limits> = covers
        .iter()
        .map(|cover| {
            let (jpeg, luma) = (cover.jpeg(), cover.jpeg().luma());
            let sites = Sites::find(jpeg, luma, settings.rule());
            let moves = sites.moves(jpeg, luma, settings.rule())?;
            let maximum = room_bits(moves.movable);
            Ok(Limits {
                sites: sites.positions.len(),
                movable: moves.movable,
                two_way: moves.two_way,
                recommended: settings.rate.record_bits(sites.nonzero_ac).min(maximum),
                maximum,
            })
        })
        .collect::<Result<_, StegoError>>()?;
    let weights: Vec<usize> = limits.iter().map(|l| l.movable).collect();
    // `cap(i, bits)` gives the largest part, in plain bytes of its record, that photo `i` takes
    // for this message when the photo's record bits at a rate are `bits`.
    let room = |content: &Content, cap: &dyn Fn(usize, usize) -> usize| {
        let fixed = CONTENT_HEADER + content.name().len();
        let caps_at = |rate: fn(&Limits) -> usize| -> Vec<usize> {
            limits
                .iter()
                .enumerate()
                .map(|(i, l)| cap(i, rate(l)))
                .collect()
        };
        let recommended_caps = caps_at(|l| l.recommended);
        let recommended = largest_encoded(&recommended_caps, &weights, settings.needed);
        Room {
            needed: content.bytes().len(),
            recommended: recommended.saturating_sub(fixed),
            maximum: largest_encoded(&caps_at(|l| l.maximum), &weights, settings.needed)
                .saturating_sub(fixed),
            limiting: limiting(&recommended_caps, &weights, settings.needed, recommended),
        }
    };
    let may_lose = settings.needed.map_or(0, |k| covers.len() - usize::from(k));
    let rule = settings.rule();
    let whole = |_: usize, bits: usize| largest_plain(bits);
    let nested_outer = |_: usize, bits: usize| largest_outer_part(bits);
    let (rooms, decoy_room) = match (settings.mode, decoy) {
        (Mode::Standard | Mode::Decoy | Mode::Separate, None) => (room(secret, &whole), None),
        // The secret fits the free directions of each photo's decoy as writing pads it.
        (Mode::Decoy, Some(decoy)) => {
            let hidden: Vec<usize> = part_lengths(decoy, &weights, settings.needed)
                .into_iter()
                .zip(&limits)
                .map(|(part, l)| {
                    decoy_body(part, l.recommended).map_or(0, |body| {
                        largest_plain(hidden_bits(record_bits(body), l.two_way))
                    })
                })
                .collect();
            let behind = |i: usize, _: usize| hidden[i];
            (room(secret, &behind), Some(room(decoy, &whole)))
        }
        (Mode::Nested, None) => (room(secret, &nested_outer), None),
        // The secret fits the padding that each photo's part of this decoy leaves.
        (Mode::Nested, Some(decoy)) => {
            let slots: Vec<usize> = part_lengths(decoy, &weights, settings.needed)
                .into_iter()
                .map(slot_of)
                .collect();
            let inner = |i: usize, _: usize| largest_inner_part(slots[i]);
            (room(secret, &inner), Some(room(decoy, &nested_outer)))
        }
        // Each record leaves the other its bits and, for the secret, its part of the photo.
        (Mode::Separate, Some(decoy)) => {
            let bits_of = |content: &Content| -> Vec<usize> {
                part_lengths(content, &weights, settings.needed)
                    .into_iter()
                    .map(|p| body_for(p).map_or(usize::MAX, record_bits))
                    .collect()
            };
            let (secret_bits, decoy_bits) = (bits_of(secret), bits_of(decoy));
            let secret_cap = |i: usize, bits: usize| {
                separate_secret_plain(
                    bits,
                    decoy_bits[i],
                    (limits[i].sites, limits[i].movable),
                    rule,
                )
            };
            let decoy_cap = |i: usize, bits: usize| {
                let left = limits[i]
                    .sites
                    .saturating_sub(region_sites(secret_bits[i], rule));
                let left = expected_movable(left, (limits[i].sites, limits[i].movable));
                let most = room_bits(left);
                largest_plain(bits.saturating_sub(secret_bits[i]).min(most))
            };
            (room(secret, &secret_cap), Some(room(decoy, &decoy_cap)))
        }
        (Mode::Standard, Some(_)) => return Err(StegoError::DecoyChoice),
    };
    Ok(Fit {
        secret: rooms,
        decoy: decoy_room,
        may_lose,
    })
}

/// The largest plain record (part header and payload) whose record has at most `bits` bits.
fn largest_plain(bits: usize) -> usize {
    largest_body_bits(bits).map_or(0, |body| body - LENGTH_BYTES)
}

/// The sites a record may change among `count` sites of a keyed part of a photo of `sites` sites,
/// `movable` of which may change: an expectation, since the keyed order spreads the part over the
/// photo. Writing counts the part's own sites before any model runs (under ones10 a bound) and
/// refuses at its own limit.
fn expected_movable(count: usize, (sites, movable): (usize, usize)) -> usize {
    (count as u128 * movable as u128 / sites.max(1) as u128) as usize
}

/// The largest part of a separate secret beside a decoy of `decoy_bits` bits, in a photo at
/// `bits` bits: the two records' bits within `bits`, the secret's part of the photo within its
/// sites, and each record within the movable sites expected in its part.
fn separate_secret_plain(
    bits: usize,
    decoy_bits: usize,
    photo: (usize, usize),
    rule: SiteRule,
) -> usize {
    let decoy_sites = sites_for_room(decoy_bits);
    bodies()
        .take_while(|&body| {
            let own = record_bits(body);
            let part = region_sites(own, rule);
            own.saturating_add(decoy_bits) <= bits
                && part <= photo.0
                && own <= room_bits(expected_movable(part, photo))
                && decoy_sites <= expected_movable(photo.0 - part, photo)
        })
        .last()
        .map_or(0, |body| body - LENGTH_BYTES)
}

/// The length of each photo's part of `content`, as `crate::parts::spread` cuts it.
pub(crate) fn part_lengths(content: &Content, weights: &[usize], needed: Option<u8>) -> Vec<usize> {
    let encoded = content.encoded_len();
    match needed {
        Some(k) => {
            let payload =
                threshold::PAYLOAD_OVERHEAD + threshold::shard_bytes(encoded, usize::from(k));
            vec![PART_HEADER + payload; weights.len()]
        }
        None => slice_lengths(encoded, weights)
            .map(|slice| PART_HEADER + slice)
            .collect(),
    }
}

/// The largest encoded message whose parts fit plain records of at most `caps` bytes.
fn largest_encoded(caps: &[usize], weights: &[usize], needed: Option<u8>) -> usize {
    if needed.is_some() {
        // Every photo of a k-of-n set carries one shard of 1/k of the ciphertext and one key
        // share; the shards are of equal size, so the smallest photo bounds them all.
        let overhead = PART_HEADER + threshold::PAYLOAD_OVERHEAD;
        let shard = caps
            .iter()
            .min()
            .map_or(0, |&cap| cap.saturating_sub(overhead));
        let k = needed.map_or(1, usize::from);
        return (shard * k).saturating_sub(threshold::TAG_BYTES);
    }
    // The bound of each slice grows with the length, so every shorter message fits as well.
    let fits = |length: usize| {
        slice_bounds(length, weights)
            .zip(caps)
            .all(|(slice, &cap)| PART_HEADER + slice <= cap)
    };
    let (mut low, mut high) = (0, caps.iter().sum::<usize>());
    if fits(high) {
        return high;
    }
    // `fits(low)` holds and `fits(high)` does not; the parts grow with the length.
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if fits(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

/// The photo whose room a message one byte longer than `length` overflows first: the smallest
/// room in a k-of-n set, else the first photo whose slice no longer fits.
fn limiting(caps: &[usize], weights: &[usize], needed: Option<u8>, length: usize) -> Option<usize> {
    if needed.is_some() {
        return caps
            .iter()
            .enumerate()
            .min_by_key(|&(_, cap)| *cap)
            .map(|(i, _)| i);
    }
    slice_bounds(length + 1, weights)
        .zip(caps)
        .position(|(slice, &cap)| PART_HEADER + slice > cap)
}

/// For each photo, the most bytes of a message of `length` bytes that `crate::parts::spread`
/// gives it: `ceil(length · weight / total)`. A slice never exceeds it, and unlike the slices
/// themselves it never shrinks when the message grows.
fn slice_bounds(length: usize, weights: &[usize]) -> impl Iterator<Item = usize> + '_ {
    let total: u128 = weights.iter().map(|&w| w as u128).sum();
    let last = weights.len().saturating_sub(1);
    weights.iter().enumerate().map(move |(index, &weight)| {
        if total == 0 {
            // As the slices do: with no weight at all, the last photo takes the whole message.
            if index == last { length } else { 0 }
        } else {
            (length as u128 * weight as u128).div_ceil(total) as usize
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_add_up_and_follow_the_weights() {
        let slices: Vec<usize> = slice_lengths(1002, &[1, 3]).collect();
        assert_eq!(slices, [250, 752]);
    }

    #[test]
    fn a_slice_never_exceeds_its_bound_and_the_bound_never_shrinks() {
        // Weights at which a middle photo's own slice shrinks as the message grows.
        let weights = [6, 1, 13];
        let mut last = vec![0; weights.len()];
        for length in 0..300 {
            let bounds: Vec<usize> = slice_bounds(length, &weights).collect();
            for (slice, bound) in slice_lengths(length, &weights).zip(&bounds) {
                assert!(slice <= *bound, "{length}");
            }
            assert!(bounds.iter().zip(&last).all(|(now, before)| now >= before));
            last = bounds;
        }
    }

    #[test]
    fn the_largest_split_respects_the_smallest_share_of_room() {
        // Two photos of equal weight: each slice must fit its photo, so the smaller photo bounds it.
        // 201 bytes would split 100 + 101 and fit, but the room counts each slice by its bound,
        // which holds for every shorter message too, at the price of at most a byte a photo.
        let caps = [PART_HEADER + 100, PART_HEADER + 1000];
        assert_eq!(largest_encoded(&caps, &[1, 1], None), 200);
        let shard = 100 - threshold::PAYLOAD_OVERHEAD;
        let largest = largest_encoded(&caps, &[1, 1], Some(2));
        assert_eq!(largest, 2 * shard - threshold::TAG_BYTES);
        assert_eq!(threshold::shard_bytes(largest, 2), shard);
    }

    /// The room counts each slice by a bound that holds for every shorter message too, so a longer
    /// one may happen to split better and still fit by size. Worked out by hand: 3,421 encoded
    /// bytes split 311 and 3,110 over weights 1 and 10, whose nested bodies leave 112 and 1,985
    /// bytes. A record of 104 bytes holds a slice of 39, so the room is 39 × 11 bytes less the 2 of
    /// the content's header. The 439 encoded bytes of a text of 437 split 39 and 400.
    #[test]
    fn a_nested_message_past_the_room_may_still_fit_by_size() {
        let weights = [1, 10];
        let slots: Vec<usize> = slice_lengths(3_419 + CONTENT_HEADER, &weights)
            .map(|slice| slot_of(PART_HEADER + slice))
            .collect();
        assert_eq!(slots, [112, 1_985]);
        let caps: Vec<usize> = slots.iter().map(|&s| largest_inner_part(s)).collect();
        let room = largest_encoded(&caps, &weights, None) - CONTENT_HEADER;
        assert_eq!(room, 427);

        let slices: Vec<usize> = slice_lengths(437 + CONTENT_HEADER, &weights).collect();
        assert_eq!(slices, [39, 400]);
        let records: Vec<usize> = slices
            .iter()
            .map(|slice| record_bits(body_for(PART_HEADER + slice).unwrap()) / 8)
            .collect();
        assert_eq!(records, [104, 488]);
        assert!(
            records
                .iter()
                .zip(&slots)
                .all(|(record, slot)| record <= slot)
        );
    }

    #[test]
    fn the_photo_that_ends_the_room_is_named() {
        let caps = [PART_HEADER + 1000, PART_HEADER + 100, PART_HEADER + 1000];
        let weights = [1, 1, 1];
        let largest = largest_encoded(&caps, &weights, None);
        assert_eq!(limiting(&caps, &weights, None, largest), Some(1));
        assert_eq!(limiting(&caps, &weights, Some(2), 0), Some(1));
    }
}
