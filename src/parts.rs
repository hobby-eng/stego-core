//! A message spread over several photos: either split, so every photo is needed, or as Reed–Solomon
//! shards with Shamir key shares, so any `needed` photos suffice. Photos may be read in any order.

use crate::content::Content;
use crate::plain::Plain;
use crate::random::Random;
use crate::{StegoError, threshold};

const SET_BYTES: usize = 16;
/// Bytes of a part's header: set, scheme, number and count.
pub(crate) const PART_HEADER: usize = SET_BYTES + 1 + 2 + 2;
/// Most photos in one set.
pub const CARRIERS_MAX: usize = 256;
const SPLIT: u8 = 1;
const THRESHOLD: u8 = 2;

/// One part as read from a photo.
pub(crate) struct Part {
    set: [u8; SET_BYTES],
    scheme: u8,
    index: u16,
    count: u16,
    payload: Plain,
    /// The photo it was read from, by its place among the photos given.
    source: usize,
}

/// The parts of `content` for photos with room `weights`: slices in proportion to the room when
/// `needed` is `None`, so that every photo carries the same rate; otherwise a k-of-n set.
pub(crate) fn spread(
    content: &Content,
    weights: &[usize],
    needed: Option<u8>,
    random: &mut dyn Random,
) -> Result<Vec<Plain>, StegoError> {
    let count = u16::try_from(weights.len())
        .ok()
        .filter(|&n| n > 0 && usize::from(n) <= CARRIERS_MAX)
        .ok_or(StegoError::Carriers)?;
    let mut set = [0; SET_BYTES];
    random.fill(&mut set)?;
    let encoded = content.encoded()?;
    let (scheme, payloads) = match needed {
        Some(needed) => (
            THRESHOLD,
            threshold::split(&encoded, needed, weights.len(), &set, random)?,
        ),
        None => (SPLIT, slices(&encoded, weights)?),
    };
    (0_u16..)
        .zip(payloads)
        .map(|(index, payload)| part(&set, scheme, (index, count), &payload))
        .collect()
}

/// A part as a record holds it: the set, the scheme, the part's number and the count, then its
/// payload.
fn part(
    set: &[u8; SET_BYTES],
    scheme: u8,
    (index, count): (u16, u16),
    payload: &[u8],
) -> Result<Plain, StegoError> {
    let (index, count) = (index.to_be_bytes(), count.to_be_bytes());
    Plain::gathered(&[set, &[scheme], &index, &count, payload])
}

fn slices(encoded: &[u8], weights: &[usize]) -> Result<Vec<Plain>, StegoError> {
    let mut start = 0;
    slice_lengths(encoded.len(), weights)
        .map(|length| {
            let slice = Plain::gathered(&[&encoded[start..start + length]]);
            start += length;
            slice
        })
        .collect()
}

/// The slice lengths of a message of `length` bytes over photos of `weights`: in proportion to
/// the weights, the last photo taking what is left. Writing cuts by them, and the room counts by
/// them.
pub(crate) fn slice_lengths(length: usize, weights: &[usize]) -> impl Iterator<Item = usize> {
    let total: u128 = weights.iter().map(|&w| w as u128).sum::<u128>().max(1);
    let mut start = 0;
    let mut cumulative: u128 = 0;
    let last = weights.len().saturating_sub(1);
    weights.iter().enumerate().map(move |(index, &weight)| {
        cumulative += weight as u128;
        let end = if index == last {
            length
        } else {
            (length as u128 * cumulative / total) as usize
        };
        let slice = end - start;
        start = end;
        slice
    })
}

impl Part {
    /// Reads a part's header; `None` for a record that holds none, or for pages a strict job
    /// refuses, which the strict call answers with.
    pub(crate) fn parse(plain: &[u8]) -> Option<Self> {
        let header = plain.get(..PART_HEADER)?;
        let set: [u8; SET_BYTES] = header[..SET_BYTES].try_into().ok()?;
        let scheme = header[SET_BYTES];
        let index = u16::from_be_bytes([header[SET_BYTES + 1], header[SET_BYTES + 2]]);
        let count = u16::from_be_bytes([header[SET_BYTES + 3], header[SET_BYTES + 4]]);
        // A count no writer of the scheme gives is not a part of this version.
        let most = match scheme {
            SPLIT => CARRIERS_MAX,
            THRESHOLD => threshold::THRESHOLD_MAX,
            _ => return None,
        };
        if index >= count || usize::from(count) > most {
            return None;
        }
        Some(Self {
            set,
            scheme,
            index,
            count,
            payload: Plain::read_from(&[&plain[PART_HEADER..]]).ok()?,
            source: 0,
        })
    }

    /// The part as read from photo `source`, by its place among the photos given.
    pub(crate) const fn at(mut self, source: usize) -> Self {
        self.source = source;
        self
    }

    pub(crate) const fn index(&self) -> u16 {
        self.index
    }

    /// What makes parts one set: the set, the scheme and, for a split, how many parts it has.
    /// A k-of-n set leaves out how many photos were issued, so photos added to it later join it.
    const fn identity(&self) -> ([u8; SET_BYTES], u8, u16) {
        let count = if self.scheme == THRESHOLD {
            0
        } else {
            self.count
        };
        (self.set, self.scheme, count)
    }

    pub(crate) const fn count(&self) -> u16 {
        self.count
    }
}

/// What the parts of one set give.
pub(crate) enum Assembly {
    /// Enough parts were there.
    Complete(Content),
    /// Parts are missing: `found` of the `needed`.
    Incomplete { found: usize, needed: usize },
    /// Two parts claim the same number with different contents, or the parts of a k-of-n set
    /// do not agree with each other: the photos, by their places among those given, that the
    /// parts show to disagree, where they tell.
    Conflict(Vec<usize>),
    /// The parts opened under the password but are not in a form this version writes.
    Unsupported,
    /// The system gave no memory for joining them.
    Memory,
}

/// What the parts found in the photos give: the outcome of one set and what else was there.
pub(crate) struct Assembled {
    /// The outcome of the set chosen.
    pub outcome: Assembly,
    /// The photos whose parts belong to that set, by the places given to [`Part::at`].
    pub sources: Vec<usize>,
    /// How many other sets the parts belonged to.
    pub others: usize,
}

/// Joins the parts by set and returns one set's outcome (`None` without parts). Sets are judged
/// separately, so a broken set never hides a good one; the biggest complete set wins.
pub(crate) fn assemble(parts: Vec<Part>) -> Option<Assembled> {
    let mut sets = sets(parts);
    sets.sort_by_key(|set| {
        let first_photo = set.iter().map(|p| p.source).min();
        (std::cmp::Reverse(distinct(set)), first_photo)
    });
    let others = sets.len().saturating_sub(1);
    pick(sets.into_iter().map(|set| {
        let sources = set.iter().map(|p| p.source).collect();
        Assembled {
            outcome: join(set),
            sources,
            others,
        }
    }))
}

/// The first complete set, joined in turn; without one, the first set refused memory, which may
/// have been the whole one; else the first set.
fn pick(sets: impl Iterator<Item = Assembled>) -> Option<Assembled> {
    let mut answer: Option<Assembled> = None;
    for assembled in sets {
        if matches!(assembled.outcome, Assembly::Complete(_)) {
            return Some(assembled);
        }
        let memory = |outcome: &Assembly| matches!(outcome, Assembly::Memory);
        if answer
            .as_ref()
            .is_none_or(|kept| memory(&assembled.outcome) && !memory(&kept.outcome))
        {
            answer = Some(assembled);
        }
    }
    answer
}

/// The parts by set, each set in the order of its parts' numbers.
fn sets(mut parts: Vec<Part>) -> Vec<Vec<Part>> {
    parts.sort_by_key(|p| (p.identity(), p.index, p.source));
    let mut sets: Vec<Vec<Part>> = Vec::new();
    for part in parts {
        match sets.last_mut() {
            Some(set) if set[0].identity() == part.identity() => set.push(part),
            _ => sets.push(vec![part]),
        }
    }
    sets
}

/// Parts of `set`, which is sorted by number, with the same part read twice counted once.
fn distinct(set: &[Part]) -> usize {
    set.chunk_by(|a, b| a.index == b.index).count()
}

/// Why the parts of one set do not give its message; a conflict names the photos, by their
/// places among those given, that the parts show to disagree.
enum Flawed {
    Incomplete { found: usize, needed: usize },
    Conflict(Vec<usize>),
    Unsupported,
    Memory,
}

impl From<Flawed> for Assembly {
    fn from(flawed: Flawed) -> Self {
        match flawed {
            Flawed::Incomplete { found, needed } => Self::Incomplete { found, needed },
            Flawed::Conflict(photos) => Self::Conflict(photos),
            Flawed::Unsupported => Self::Unsupported,
            Flawed::Memory => Self::Memory,
        }
    }
}

/// The parts of one set after its checks: one part per number, in the order of the numbers, and
/// how many the set needs.
struct Checked {
    parts: Vec<Part>,
    needed: usize,
    /// The largest count any part declares, the copies of one part included: two honest
    /// copies of a part may declare different counts, one written before the set grew.
    issued: u16,
    /// The photos every part was read from, the copies of one part included.
    members: Vec<usize>,
    /// The number of every part read and the photo it was read from, the copies included.
    copies: Vec<(u16, usize)>,
}

impl Checked {
    fn payloads(&self) -> Vec<(usize, &[u8])> {
        self.parts
            .iter()
            .map(|p| (usize::from(p.index), p.payload.as_slice()))
            .collect()
    }
}

/// The photos, by their places among those given, that carry a part of one of these numbers, of
/// the parts read (`copies`: each part's number and photo).
fn photos_of(copies: &[(u16, usize)], numbers: &[usize]) -> Vec<usize> {
    let mut photos: Vec<usize> = copies
        .iter()
        .filter(|(index, _)| numbers.contains(&usize::from(*index)))
        .map(|&(_, source)| source)
        .collect();
    photos.sort_unstable();
    photos
}

/// Checks the parts of one set, sorted by number, before anything is made of them.
fn check(mut set: Vec<Part>) -> Result<Checked, Flawed> {
    // What every copy says is taken before the copies are dropped, so that the answer does not
    // depend on the order the photos were given in.
    let members: Vec<usize> = set.iter().map(|p| p.source).collect();
    let copies: Vec<(u16, usize)> = set.iter().map(|p| (p.index, p.source)).collect();
    let issued = set.iter().map(|p| p.count).max().unwrap_or(0);
    let fewest = set.iter().map(|p| p.count).min().unwrap_or(0);
    // The same part read twice (the same photo under two names) counts once; two different
    // parts under one number are a conflict, never a silent choice, and every photo that carries
    // a part of that number is named.
    let mut conflicting = Vec::new();
    set.dedup_by(|a, b| {
        let same_place = a.index == b.index;
        if same_place && a.payload != b.payload {
            conflicting.push(usize::from(a.index));
        }
        same_place
    });
    let first = set.first().ok_or(Flawed::Unsupported)?;
    if !conflicting.is_empty() {
        return Err(Flawed::Conflict(photos_of(&copies, &conflicting)));
    }
    if first.scheme != THRESHOLD {
        let needed = usize::from(first.count);
        return Ok(Checked {
            parts: set,
            needed,
            issued,
            members,
            copies,
        });
    }
    // What a k-of-n set needs is in its payloads, which are checked before they are believed.
    let payloads: Vec<(usize, &[u8])> = set
        .iter()
        .map(|p| (usize::from(p.index), p.payload.as_slice()))
        .collect();
    let needed = match threshold::form(&payloads) {
        threshold::Form::Agreed { needed } => needed,
        threshold::Form::Inconsistent => return Err(Flawed::Conflict(Vec::new())),
        threshold::Form::Malformed => return Err(Flawed::Unsupported),
    };
    // No writer issues fewer photos than the set needs.
    if usize::from(fewest) < needed {
        return Err(Flawed::Unsupported);
    }
    Ok(Checked {
        parts: set,
        needed,
        issued,
        members,
        copies,
    })
}

/// The encoded message of a checked set.
fn message(set: &Checked) -> Result<Plain, Flawed> {
    let Some(first) = set.parts.first() else {
        return Err(Flawed::Unsupported);
    };
    if set.parts.len() < set.needed {
        return Err(Flawed::Incomplete {
            found: set.parts.len(),
            needed: set.needed,
        });
    }
    if first.scheme != THRESHOLD {
        let payloads: Vec<&[u8]> = set.parts.iter().map(|part| &*part.payload).collect();
        return Plain::gathered(&payloads).map_err(|_| Flawed::Memory);
    }
    match threshold::join(&set.payloads(), &first.set) {
        threshold::Joined::Message(encoded) => Ok(encoded),
        threshold::Joined::Malformed => Err(Flawed::Unsupported),
        threshold::Joined::Memory => Err(Flawed::Memory),
        // Enough authenticated parts that do not open together: report it, never "nothing", with
        // the photos whose parts the spare ones show wrong.
        threshold::Joined::Inconsistent { wrong } => {
            Err(Flawed::Conflict(photos_of(&set.copies, &wrong)))
        }
        threshold::Joined::Unreadable => Err(Flawed::Conflict(Vec::new())),
    }
}

/// The outcome of the parts of one set, sorted by number.
fn join(set: Vec<Part>) -> Assembly {
    let encoded = match check(set).and_then(|checked| message(&checked)) {
        Ok(encoded) => encoded,
        Err(flawed) => return flawed.into(),
    };
    // The parts were whole and opened, so a message that does not decode is in a form this
    // version does not read.
    Content::decode(&encoded).map_or(Assembly::Unsupported, Assembly::Complete)
}

/// Why the photos given are not one k-of-n set that a further photo can join.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoQuorum {
    /// No part was read.
    Nothing,
    /// Parts of more than one set were read.
    Several,
    /// The set needs every photo: it has no spare pieces to make another from.
    Split,
    /// Fewer parts than the set needs.
    Incomplete { found: usize, needed: usize },
    /// The parts do not agree.
    Conflict,
    /// The parts are not in a form this version writes.
    Unsupported,
    /// The system gave no memory for joining them.
    Memory,
}

/// The parts of one k-of-n set that opened: what a further photo of the set is made from.
pub(crate) struct Quorum {
    set: [u8; SET_BYTES],
    parts: Vec<Part>,
    issued: u16,
    members: Vec<usize>,
    /// Photos the set needs.
    pub needed: usize,
    /// The message the set opens to.
    pub content: Content,
}

impl Quorum {
    /// The largest count any photo at hand declares, whichever order they were given in. A
    /// number below it may never have been issued: a set can be given a number by name, past
    /// others that stay free.
    pub(crate) const fn issued(&self) -> u16 {
        self.issued
    }

    /// The photos that hold a part of this set, by their places among the photos given: every
    /// copy of a part, since two copies of one part may differ in what else they carry.
    pub(crate) fn members(&self) -> &[usize] {
        &self.members
    }

    /// Each part's number and the photo it was read from, in the order of the numbers.
    pub(crate) fn numbers(&self) -> impl Iterator<Item = (u16, usize)> {
        self.parts.iter().map(|p| (p.index, p.source))
    }

    /// The part of photo `index` of this set, declared as one of `count` photos: its header and
    /// the payload the set's own parts give for that number.
    pub(crate) fn part(&self, index: u16, count: u16) -> Result<Plain, threshold::Refused> {
        let payloads: Vec<(usize, &[u8])> = self
            .parts
            .iter()
            .map(|p| (usize::from(p.index), p.payload.as_slice()))
            .collect();
        let payload = threshold::issue(&payloads, usize::from(index))?;
        part(&self.set, THRESHOLD, (index, count), &payload).map_err(|_| threshold::Refused::Memory)
    }
}

/// The one k-of-n set among `parts`, opened: every check a reading makes, and the further
/// demand that nothing else was read, since a set is changed only when it is certain which.
pub(crate) fn quorum(parts: Vec<Part>) -> Result<Quorum, NoQuorum> {
    let mut sets = sets(parts);
    let set = sets.pop().ok_or(NoQuorum::Nothing)?;
    if !sets.is_empty() {
        return Err(NoQuorum::Several);
    }
    if set.first().is_none_or(|p| p.scheme != THRESHOLD) {
        return Err(NoQuorum::Split);
    }
    let flaw = |flawed| match flawed {
        Flawed::Incomplete { found, needed } => NoQuorum::Incomplete { found, needed },
        Flawed::Conflict(_) => NoQuorum::Conflict,
        Flawed::Unsupported => NoQuorum::Unsupported,
        Flawed::Memory => NoQuorum::Memory,
    };
    let checked = check(set).map_err(flaw)?;
    let encoded = message(&checked).map_err(flaw)?;
    let content = Content::decode(&encoded).ok_or(NoQuorum::Unsupported)?;
    let identity = checked.parts.first().map_or([0; SET_BYTES], |p| p.set);
    Ok(Quorum {
        set: identity,
        needed: checked.needed,
        issued: checked.issued,
        members: checked.members,
        parts: checked.parts,
        content,
    })
}

#[cfg(test)]
mod tests {
    /// Bytes of every length up to `most` from a SplitMix64 stream, `count` of them.
    fn noise(count: usize, most: usize) -> Vec<Vec<u8>> {
        let mut state = 0x1234_5678_9abc_def0_u64;
        let mut next = move || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        (0..count)
            .map(|_| {
                let length = (next() % (most as u64 + 1)) as usize;
                (0..length).map(|_| next() as u8).collect()
            })
            .collect()
    }

    #[test]
    fn any_bytes_parse_without_a_fault() {
        for bytes in noise(20_000, 200) {
            let _ = Part::parse(&bytes);
        }
    }

    use super::*;
    use crate::record::tests::Counter;

    /// The outcome alone, for the tests that give one set.
    fn outcome(parts: Vec<Part>) -> Option<Assembly> {
        assemble(parts).map(|assembled| assembled.outcome)
    }

    #[test]
    fn a_set_refused_memory_is_the_answer_unless_another_set_is_complete() {
        let set = |outcome| Assembled {
            outcome,
            sources: Vec::new(),
            others: 1,
        };
        let short = || Assembly::Incomplete {
            found: 1,
            needed: 2,
        };
        let picked = |sets: Vec<Assembled>| pick(sets.into_iter()).map(|a| a.outcome);
        assert!(matches!(
            picked(vec![set(short()), set(Assembly::Memory)]),
            Some(Assembly::Memory)
        ));
        assert!(matches!(
            picked(vec![
                set(Assembly::Memory),
                set(Assembly::Conflict(Vec::new()))
            ]),
            Some(Assembly::Memory)
        ));
        assert!(matches!(
            picked(vec![set(short()), set(Assembly::Conflict(Vec::new()))]),
            Some(Assembly::Incomplete { .. })
        ));
        let whole = Assembly::Complete(Content::text("whole").unwrap());
        assert!(matches!(
            picked(vec![set(Assembly::Memory), set(whole)]),
            Some(Assembly::Complete(_))
        ));
        assert!(picked(Vec::new()).is_none());
    }

    /// `parts` as read from the photos at `places`.
    fn read_at(parts: &[Plain], places: std::ops::Range<usize>) -> Vec<Part> {
        parts
            .iter()
            .zip(places)
            .map(|(part, place)| Part::parse(part).unwrap().at(place))
            .collect()
    }

    #[test]
    fn a_whole_set_is_read_next_to_a_conflicting_one() {
        let good = Content::text("the good set").unwrap();
        let whole = spread(&good, &[1, 1], None, &mut Counter(8)).unwrap();
        let another = Content::text("another set").unwrap();
        let other = spread(&another, &[1, 1, 1], None, &mut Counter(9)).unwrap();
        let mut forged = other[1].to_vec();
        if let Some(last) = forged.last_mut() {
            *last ^= 1;
        }
        // Photos 0 to 2: a set with two different parts under one number. Photos 3 and 4: a
        // whole set.
        let mut parts = vec![
            Part::parse(&other[0]).unwrap().at(0),
            Part::parse(&other[1]).unwrap().at(1),
            Part::parse(&forged).unwrap().at(2),
        ];
        parts.extend(read_at(&whole, 3..5));
        let Some(Assembled {
            outcome: Assembly::Complete(back),
            sources,
            others,
        }) = assemble(parts)
        else {
            panic!("the whole set was not read");
        };
        assert!(back.same_as(&good));
        assert_eq!((sources, others), (vec![3, 4], 1));
    }

    #[test]
    fn of_two_whole_sets_the_larger_is_read_and_the_other_counted() {
        let small = Content::text("two photos").unwrap();
        let large = Content::text("three photos").unwrap();
        let two = spread(&small, &[1, 1], None, &mut Counter(10)).unwrap();
        let three = spread(&large, &[1, 1, 1], Some(2), &mut Counter(11)).unwrap();
        let mut parts = read_at(&two, 0..2);
        parts.extend(read_at(&three, 2..5));
        let Some(Assembled {
            outcome: Assembly::Complete(back),
            sources,
            others,
        }) = assemble(parts)
        else {
            panic!("no set was read");
        };
        assert!(back.same_as(&large));
        assert_eq!((sources, others), (vec![2, 3, 4], 1));
        // Of two sets of the same size, the one whose first photo was given first.
        let again = spread(&large, &[1, 1], None, &mut Counter(12)).unwrap();
        let mut parts = read_at(&again, 0..2);
        parts.extend(read_at(&two, 2..4));
        let Some(Assembled {
            outcome: Assembly::Complete(back),
            sources,
            ..
        }) = assemble(parts)
        else {
            panic!("no set was read");
        };
        assert!(back.same_as(&large));
        assert_eq!(sources, [0, 1]);
    }

    #[test]
    fn parts_this_version_does_not_write_are_unsupported() {
        let content = Content::text("abandon ability able").unwrap();
        // A k-of-n part moved under another photo's number: its share no longer carries it.
        let parts = spread(&content, &[1, 1, 1], Some(2), &mut Counter(13)).unwrap();
        let mut moved = parts[1].to_vec();
        moved[SET_BYTES + 1..SET_BYTES + 3].copy_from_slice(&2_u16.to_be_bytes());
        let read = vec![
            Part::parse(&parts[0]).unwrap(),
            Part::parse(&moved).unwrap(),
        ];
        assert!(matches!(outcome(read), Some(Assembly::Unsupported)));
        // A whole set whose message is of a kind this version does not know.
        let mut unknown = spread(&content, &[1], None, &mut Counter(14)).unwrap()[0].to_vec();
        unknown[PART_HEADER] = 0xff;
        let read = vec![Part::parse(&unknown).unwrap()];
        assert!(matches!(outcome(read), Some(Assembly::Unsupported)));
    }

    #[test]
    fn the_highest_count_is_taken_from_every_copy_in_any_order() {
        let content = Content::text("abandon ability able").unwrap();
        let parts = spread(&content, &[1, 1, 1], Some(2), &mut Counter(17)).unwrap();
        // Photo 0 as first written, declaring three photos, and a copy made after the set grew,
        // declaring six: the same part, read from two photos.
        let mut later = parts[0].to_vec();
        later[SET_BYTES + 3..SET_BYTES + 5].copy_from_slice(&6_u16.to_be_bytes());
        for order in [[0, 1, 2], [1, 0, 2], [2, 1, 0]] {
            let read: Vec<Part> = order
                .iter()
                .map(|&which| match which {
                    0 => Part::parse(&parts[0]).unwrap().at(0),
                    1 => Part::parse(&later).unwrap().at(1),
                    _ => Part::parse(&parts[1]).unwrap().at(2),
                })
                .collect();
            let Ok(set) = quorum(read) else {
                panic!("{order:?} is no quorum");
            };
            assert_eq!(set.issued(), 6, "{order:?}");
            assert_eq!(set.numbers().count(), 2);
            let mut members = set.members().to_vec();
            members.sort_unstable();
            assert_eq!(members, [0, 1, 2]);
        }
    }

    #[test]
    fn counts_no_writer_gives_are_not_parts_of_this_version() {
        let content = Content::text("abandon ability able").unwrap();
        let with_count = |part: &[u8], count: u16| {
            let mut part = part.to_vec();
            part[SET_BYTES + 3..SET_BYTES + 5].copy_from_slice(&count.to_be_bytes());
            part
        };
        // A k-of-n set has at most 16 photos, a split at most 256.
        let parts = spread(&content, &[1, 1, 1], Some(2), &mut Counter(15)).unwrap();
        assert!(Part::parse(&with_count(&parts[0], 16)).is_some());
        assert!(Part::parse(&with_count(&parts[0], 17)).is_none());
        let split = spread(&content, &[1, 1], None, &mut Counter(16)).unwrap();
        assert!(Part::parse(&with_count(&split[0], 256)).is_some());
        assert!(Part::parse(&with_count(&split[0], 257)).is_none());
        // A set that needs two photos was never issued as one photo.
        let lone = Part::parse(&with_count(&parts[0], 1)).unwrap();
        assert!(matches!(outcome(vec![lone]), Some(Assembly::Unsupported)));
    }

    #[test]
    fn slices_follow_the_weights_and_join_in_any_order() {
        let content = Content::text(&"x".repeat(1000)).unwrap();
        let parts = spread(&content, &[1, 3], None, &mut Counter(1)).unwrap();
        // 1002 encoded bytes: a quarter and three quarters.
        assert_eq!(parts[0].len() - PART_HEADER, 250);
        assert_eq!(parts[1].len() - PART_HEADER, 752);
        let read: Vec<Part> = parts
            .iter()
            .rev()
            .map(|p| Part::parse(p).unwrap())
            .collect();
        let Some(Assembly::Complete(back)) = outcome(read) else {
            panic!("the set did not join");
        };
        assert!(back.same_as(&content));
    }

    #[test]
    fn a_missing_slice_is_reported_not_guessed() {
        let content = Content::text("abandon ability able").unwrap();
        let parts = spread(&content, &[1, 1, 1], None, &mut Counter(2)).unwrap();
        let read = vec![
            Part::parse(&parts[2]).unwrap(),
            Part::parse(&parts[0]).unwrap(),
        ];
        assert!(matches!(
            outcome(read),
            Some(Assembly::Incomplete {
                found: 2,
                needed: 3
            })
        ));
    }

    #[test]
    fn two_of_three_photos_restore_a_threshold_set() {
        let content = Content::file("seed.txt", b"abandon ability able".to_vec()).unwrap();
        let parts = spread(&content, &[1, 1, 1], Some(2), &mut Counter(4)).unwrap();
        let read = vec![
            Part::parse(&parts[2]).unwrap(),
            Part::parse(&parts[0]).unwrap(),
        ];
        let Some(Assembly::Complete(back)) = outcome(read) else {
            panic!("two of three did not restore");
        };
        assert!(back.same_as(&content));
        let one = vec![Part::parse(&parts[1]).unwrap()];
        assert!(matches!(
            outcome(one),
            Some(Assembly::Incomplete {
                found: 1,
                needed: 2
            })
        ));
    }

    #[test]
    fn a_threshold_part_issued_later_joins_its_set() {
        let content = Content::text("abandon ability able").unwrap();
        let parts = spread(&content, &[1, 1, 1], Some(2), &mut Counter(6)).unwrap();
        // The third photo as if it had been issued after the set grew to five.
        let mut later = parts[2].to_vec();
        later[SET_BYTES + 3..SET_BYTES + 5].copy_from_slice(&5_u16.to_be_bytes());
        let read = vec![
            Part::parse(&parts[0]).unwrap(),
            Part::parse(&later).unwrap(),
        ];
        let Some(Assembly::Complete(back)) = outcome(read) else {
            panic!("a part issued later did not join");
        };
        assert!(back.same_as(&content));
        // A split keeps its count: a slice that says otherwise is another set.
        let split = spread(&content, &[1, 1], None, &mut Counter(7)).unwrap();
        let mut other = split[1].to_vec();
        other[SET_BYTES + 3..SET_BYTES + 5].copy_from_slice(&3_u16.to_be_bytes());
        let read = vec![
            Part::parse(&split[0]).unwrap(),
            Part::parse(&other).unwrap(),
        ];
        assert!(matches!(
            outcome(read),
            Some(Assembly::Incomplete { found: 1, .. })
        ));
    }

    #[test]
    fn two_different_parts_under_one_number_are_a_conflict() {
        let content = Content::text("abandon ability able").unwrap();
        let first = spread(&content, &[1, 1], None, &mut Counter(5)).unwrap();
        let mut forged = first[1].to_vec();
        if let Some(last) = forged.last_mut() {
            *last ^= 1;
        }
        let read = vec![
            Part::parse(&first[0]).unwrap(),
            Part::parse(&first[1]).unwrap(),
            Part::parse(&forged).unwrap(),
        ];
        assert!(matches!(outcome(read), Some(Assembly::Conflict(_))));
    }

    /// A conflict names the photos at fault by their places among those given: both photos of two
    /// parts under one number, and in a k-of-n set with two spare photos the one whose key share
    /// is wrong, given in another order than its number.
    #[test]
    fn a_conflict_names_the_photos_at_fault() {
        let content = Content::text("abandon ability able").unwrap();
        let read = |given: &[Vec<u8>]| {
            let parts = given
                .iter()
                .enumerate()
                .map(|(source, bytes)| Part {
                    source,
                    ..Part::parse(bytes).unwrap()
                })
                .collect();
            outcome(parts)
        };
        let split = spread(&content, &[1, 1], None, &mut Counter(5)).unwrap();
        let mut forged = split[1].to_vec();
        if let Some(last) = forged.last_mut() {
            *last ^= 1;
        }
        let given = [split[0].to_vec(), split[1].to_vec(), forged];
        assert!(matches!(read(&given), Some(Assembly::Conflict(photos)) if photos == [1, 2]));
        let set = spread(&content, &[1; 5], Some(3), &mut Counter(6)).unwrap();
        let mut given: Vec<Vec<u8>> = set.iter().map(|part| part.to_vec()).collect();
        given.swap(0, 4);
        // A byte of the key share's value: after the threshold, the share's length and number.
        given[2][PART_HEADER + 4 + 5] ^= 1;
        assert!(matches!(read(&given), Some(Assembly::Conflict(photos)) if photos == [2]));
    }
}
