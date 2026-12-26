//! Reading: a password tries every layer, site rule and record size of every photo given.
//!
//! Nothing in a photo says which layer or size holds a record, so the reader tries them all;
//! only the right password, layer, rule and size pass the record's tag.

use crate::coding::{
    BinaryReader, HIDDEN_CAP, TernaryReader, hidden_syndrome, low_bits, syndrome_bits,
};
use crate::content::Content;
use crate::cover::{Cover, most_bits};
use crate::hide::region_sites;
use crate::keys::{Keys, LayerKeys, WorkFactor};
use crate::parts::{Assembled, Assembly, CARRIERS_MAX, Part, assemble};
use crate::plain::{Plain, Watch};
use crate::progress::{Meter, Monitor, Step, Stopped, Unmonitored};
use crate::record::{associated, bodies, from_bits, open, open_padded, record_bits, record_bytes};
use crate::report::{Digest, Layer, ReadReport, RecordReport, parameters};
use crate::sites::{SiteRule, Sites};
use crate::{Password, StegoError};

/// What a password opened in the photos. If they hold several sets under that password, the biggest
/// whole one is answered for; [`ReadReport::other_sets`] counts the rest, so a host can read them
/// separately.
#[derive(Debug)]
pub enum Reading {
    /// No photo opened. A photo without any record gives the same answer.
    Nothing,
    /// Parts opened but others are missing: add the other photos of the set.
    Incomplete {
        /// Different parts found: a photo and its copy, or two photos made for one number, count
        /// once.
        found: usize,
        /// Different parts that give the message: every part of a message cut over its photos, k
        /// of a k-of-n set, however many photos that set has.
        needed: usize,
    },
    /// The whole message.
    Complete(Revealed),
    /// Two photos carry different parts under one number, or the parts do not agree: photos of
    /// two different sets were mixed, or one was altered.
    Conflict {
        /// The photos, by their places among those given, whose parts disagree with the rest:
        /// those that carry two different parts under one number, or the parts of a k-of-n set
        /// that its spare photos show wrong, two spare photos for each. Empty where the parts do
        /// not tell which, as with no spare photo.
        photos: Vec<usize>,
    },
    /// The password opened a record, so it is right, but what the record holds is not in a form
    /// this version reads, as a record of another version of the program would be. The tag
    /// says the record is whole, not who wrote it.
    Unsupported,
}

/// A message that opened, with its technical report.
#[derive(Debug)]
pub struct Revealed {
    content: Content,
    // Boxed so that a reading that found nothing is not as large as one that holds the report.
    report: Box<ReadReport>,
}

impl Revealed {
    /// The text or file.
    #[must_use]
    pub const fn content(&self) -> &Content {
        &self.content
    }

    /// Takes the content out.
    #[must_use]
    pub fn into_content(self) -> Content {
        self.content
    }

    /// The technical report.
    #[must_use]
    pub const fn report(&self) -> &ReadReport {
        &self.report
    }
}

/// Opens what `password` protects in `covers`, in any order. Fails with [`StegoError::Carriers`]
/// for no photos or too many, [`StegoError::Memory`] when the system refuses the memory of the
/// stretch or the message, or in the WebAssembly build when the job would pass 3 GiB, and
/// [`StegoError::Crypto`] when key derivation fails. In a [`crate::strict`] job also with
/// [`StegoError::NotGuaranteed`], when a page a secret goes in, those of `password` included,
/// lacks a protection. What reading finds, or does not, is a [`Reading`], never an error.
pub fn reveal(covers: &[&Cover], password: &Password) -> Result<Reading, StegoError> {
    reveal_monitored(covers, password, &Unmonitored)
}

/// [`reveal`], telling `monitor` where it is and stopping with [`StegoError::Stopped`] when the
/// host asks; fails otherwise as [`reveal`] does.
pub fn reveal_monitored(
    covers: &[&Cover],
    password: &Password,
    monitor: &dyn Monitor,
) -> Result<Reading, StegoError> {
    // Keys, hash states and plaintext pass through the stack, which is overwritten after the job.
    crate::strict::job(|| {
        crate::protect::with_cleared_stack(|| {
            reading(covers, password, Watching::new(monitor, Step::Read))
        })
    })
}

/// [`reveal_monitored`] as the step `watching` names.
pub(crate) fn reading(
    covers: &[&Cover],
    password: &Password,
    watching: Watching<'_>,
) -> Result<Reading, StegoError> {
    crate::strict::check_given([password.lacking()])?;
    read(
        covers,
        password.work(),
        password.is_locked(),
        |cover, photo| open_one(cover, password, watching.of(photo)),
    )
}

/// Opens the secret of the nested mode: what `inner` protects inside the decoys that `outer`
/// opens in `covers`. Fails as [`reveal`] does, for either password.
pub fn reveal_behind(
    covers: &[&Cover],
    outer: &Password,
    inner: &Password,
) -> Result<Reading, StegoError> {
    reveal_behind_monitored(covers, outer, inner, &Unmonitored)
}

/// [`reveal_behind`], telling `monitor` where it is and stopping with [`StegoError::Stopped`]
/// when the host asks; fails otherwise as [`reveal`] does.
pub fn reveal_behind_monitored(
    covers: &[&Cover],
    outer: &Password,
    inner: &Password,
    monitor: &dyn Monitor,
) -> Result<Reading, StegoError> {
    crate::strict::job(|| {
        crate::protect::with_cleared_stack(|| {
            reading_behind(covers, (outer, inner), Watching::new(monitor, Step::Read))
        })
    })
}

/// [`reveal_behind_monitored`] as the step `watching` names.
pub(crate) fn reading_behind(
    covers: &[&Cover],
    (outer, inner): (&Password, &Password),
    watching: Watching<'_>,
) -> Result<Reading, StegoError> {
    crate::strict::check_given([outer.lacking(), inner.lacking()])?;
    // In a browser module, the decoy's stretch too; reading counts the secret's.
    #[cfg(target_arch = "wasm32")]
    check_memory(covers, outer.work())?;
    read(
        covers,
        inner.work(),
        outer.is_locked() && inner.is_locked(),
        |cover, photo| {
            let watching = watching.of(photo);
            watching.stretch()?;
            let outer_keys = Keys::derive(outer, cover.context())?;
            // The secret's stretch only for a photo whose decoy opened.
            open_inner(
                cover,
                &outer_keys,
                || {
                    watching.stretch()?;
                    Keys::derive(inner, cover.context())
                },
                watching,
            )
        },
    )
}

/// A reading's host and step, and the photo read, from 0, of how many.
#[derive(Clone, Copy)]
pub(crate) struct Watching<'a> {
    monitor: &'a dyn Monitor,
    step: Step,
    photo: (usize, usize),
}

impl<'a> Watching<'a> {
    /// A reading that tells nobody and is never stopped.
    #[cfg(feature = "research")]
    pub(crate) const NONE: Watching<'static> = Watching {
        monitor: &Unmonitored,
        step: Step::Read,
        photo: (0, 1),
    };

    pub(crate) const fn new(monitor: &'a dyn Monitor, step: Step) -> Self {
        Self {
            monitor,
            step,
            photo: (0, 1),
        }
    }

    /// The same reading of photo `photo`.
    pub(crate) const fn of(self, photo: (usize, usize)) -> Self {
        Self { photo, ..self }
    }

    /// Tells the host that a password is stretched for this photo; fails when it asked to stop.
    pub(crate) fn stretch(self) -> Result<(), Stopped> {
        Meter::start(self.monitor, Step::Stretch, self.photo, 0).map(drop)
    }

    /// The same reading as the step `step`.
    pub(crate) const fn step(self, step: Step) -> Self {
        Self { step, ..self }
    }

    /// The meter of this photo's reading, `whole` rules to try.
    pub(crate) fn rules(self, whole: usize) -> Result<Meter<'a>, Stopped> {
        Meter::start(self.monitor, self.step, self.photo, whole as u64)
    }
}

/// Refuses before any work a set too large for a browser module, with a stretch of `work`: the
/// module cannot recover from a failed allocation.
#[cfg(target_arch = "wasm32")]
fn check_memory(covers: &[&Cover], work: WorkFactor) -> Result<(), StegoError> {
    let parts = covers
        .iter()
        .map(|c| crate::memory::reading(c.jpeg().sizes()));
    if crate::memory::fits_browser(parts, [work]) {
        Ok(())
    } else {
        Err(StegoError::Memory)
    }
}

/// Opens one record per photo with `open_cover`, given the photo and its number of how many, and
/// puts the parts together. `work` is the password work the report names, `locked` whether every
/// password lay in locked pages.
pub(crate) fn read(
    covers: &[&Cover],
    work: WorkFactor,
    locked: bool,
    mut open_cover: impl FnMut(&Cover, (usize, usize)) -> Result<Option<Found>, StegoError>,
) -> Result<Reading, StegoError> {
    if covers.is_empty() || covers.len() > CARRIERS_MAX {
        return Err(StegoError::Carriers);
    }
    #[cfg(target_arch = "wasm32")]
    check_memory(covers, work)?;
    let watch = Watch::start();
    let mut parts = Vec::new();
    let mut files = Vec::new();
    // Records that opened without a part this version knows: the tag says they are whole, so
    // they are reported as a form this version does not read, never passed over as if nothing
    // had opened.
    let mut unknown = 0;
    let mut seen: Vec<&[u8; 32]> = Vec::with_capacity(covers.len());
    for (index, cover) in covers.iter().enumerate() {
        // The same file given twice (from two folders, say) is read once.
        if seen.contains(&cover.sha256()) {
            continue;
        }
        seen.push(cover.sha256());
        let Some(found) = open_cover(cover, (index, covers.len()))? else {
            continue;
        };
        let Some(part) = Part::parse(&found.plain) else {
            unknown += 1;
            continue;
        };
        files.push((
            index,
            cover.info(),
            RecordReport {
                layer: found.layer,
                site_rule: found.rule,
                body_bytes: found.body,
                record_bits: record_bits(found.body),
                part: part.index(),
                parts: part.count(),
                part_bytes: found.plain.len() - crate::parts::PART_HEADER,
                kdf_memory_kib: work.memory_kib(),
                kdf_passes: work.passes(),
            },
        ));
        parts.push(part.at(index));
    }
    let Some(Assembled {
        outcome,
        sources,
        others,
    }) = assemble(parts)
    else {
        return Ok(if unknown > 0 {
            Reading::Unsupported
        } else {
            Reading::Nothing
        });
    };
    Ok(match outcome {
        Assembly::Incomplete { found, needed } => Reading::Incomplete { found, needed },
        Assembly::Conflict(photos) => Reading::Conflict { photos },
        Assembly::Unsupported => Reading::Unsupported,
        Assembly::Memory => return Err(StegoError::Memory),
        Assembly::Complete(content) => {
            files.retain(|(index, ..)| sources.contains(index));
            let report = ReadReport {
                files,
                other_sets: others + unknown,
                content_bytes: content.bytes().len(),
                sha256: Digest::new(content.sha256()),
                parameters: parameters(),
                locking: watch.locking(locked),
            };
            Reading::Complete(Revealed {
                content,
                report: Box::new(report),
            })
        }
    })
}

/// A record that opened in one photo.
pub(crate) struct Found {
    pub plain: Plain,
    pub layer: Layer,
    pub rule: SiteRule,
    pub body: usize,
}

/// Tries every layer of one photo.
pub(crate) fn open_one(
    cover: &Cover,
    password: &Password,
    watching: Watching<'_>,
) -> Result<Option<Found>, StegoError> {
    watching.stretch()?;
    open_keys(cover, &Keys::derive(password, cover.context())?, watching)
}

/// Tries every layer of one photo with a password's `keys`: the standard and separate layers'
/// rules, the decoy's and the hidden record's.
pub(crate) fn open_keys(
    cover: &Cover,
    keys: &Keys,
    watching: Watching<'_>,
) -> Result<Option<Found>, StegoError> {
    let meter = watching.rules(2 * rules(cover).count() + 2)?;
    if let Some((found, _)) = standard(cover, keys, &meter)? {
        return Ok(Some(found));
    }
    if let Some(found) = decoy(cover, keys, &meter)? {
        return Ok(Some(found));
    }
    if let Some(found) = hidden(cover, keys, &meter)? {
        return Ok(Some(found));
    }
    separate(cover, keys, &meter)
}

/// Opens the decoy that `outer_keys` protect in one photo as a standard record, and the record
/// that the keys `inner` gives protect at the start of its padding.
pub(crate) fn open_inner(
    cover: &Cover,
    outer_keys: &Keys,
    inner: impl FnOnce() -> Result<Keys, StegoError>,
    watching: Watching<'_>,
) -> Result<Option<Found>, StegoError> {
    let meter = watching.rules(rules(cover).count())?;
    let Some((decoy, padding)) = standard(cover, outer_keys, &meter)? else {
        return Ok(None);
    };
    let keys = inner()?;
    let lane_keys = keys.layer(Layer::Inner, decoy.rule.id())?;
    for body in bodies().take_while(|&body| record_bytes(body) <= padding.len()) {
        let aad = associated(cover.context(), Layer::Inner.id(), decoy.rule.id(), body);
        if let Some(plain) = open(&padding[..record_bytes(body)], lane_keys.cipher(), &aad) {
            return Ok(Some(Found {
                plain,
                layer: Layer::Inner,
                rule: decoy.rule,
                body,
            }));
        }
    }
    Ok(None)
}

/// The rules a photo's records can be under. A rule that moves zeros needs a Huffman table that
/// codes every run and size, and writing keeps the photo's tables, so a photo without one holds
/// no record of such a rule.
fn rules(cover: &Cover) -> impl Iterator<Item = SiteRule> {
    let complete = cover.jpeg().luma_table_complete();
    SiteRule::ALL
        .into_iter()
        .filter(move |rule| complete || !rule.changes_runs())
}

/// How many rules a layer of `cover` is read under.
pub(crate) fn rules_tried(cover: &Cover) -> usize {
    rules(cover).count()
}

/// Bodies whose records fit `sites` at the writers' limit, which covers whatever they write.
fn feasible(sites: usize) -> impl Iterator<Item = usize> {
    let limit = most_bits(sites);
    bodies().take_while(move |&body| record_bits(body) <= limit)
}

/// The number of sites of `rule` and their values in the keyed order of `lane_keys`, the order
/// of a writer's lane, as the two bits of each that a reader uses ([`low_bits`]). The bits
/// themselves are shuffled, and the site list goes first: a reader needs nothing else.
fn keyed_bits(
    cover: &Cover,
    rule: SiteRule,
    lane_keys: &LayerKeys,
    meter: &Meter<'_>,
) -> Result<(usize, Vec<u8>), StegoError> {
    let luma = cover.jpeg().luma();
    let sites = Sites::find(cover.jpeg(), luma, rule);
    let mut bits: Vec<u8> = sites
        .positions
        .iter()
        .map(|&p| low_bits(i32::from(luma[p as usize])))
        .collect();
    drop(sites);
    lane_keys.shuffle(&mut bits, meter)?;
    Ok((bits.len(), bits))
}

/// A standard record with the padding after its message; each rule tried counts on `meter`.
fn standard(
    cover: &Cover,
    keys: &Keys,
    meter: &Meter<'_>,
) -> Result<Option<(Found, Plain)>, StegoError> {
    for rule in rules(cover) {
        let lane_keys = keys.layer(Layer::Standard, rule.id())?;
        let (n, lane) = keyed_bits(cover, rule, &lane_keys, meter)?;
        let reader = TernaryReader::new(&lane, lane_keys.coder, meter)?;
        drop(lane);
        for body in feasible(n) {
            meter.check()?;
            let bits = reader.read(record_bits(body));
            let aad = associated(cover.context(), Layer::Standard.id(), rule.id(), body);
            if let Some((plain, padding)) = open_padded(&from_bits(&bits), lane_keys.cipher(), &aad)
            {
                let found = Found {
                    plain,
                    layer: Layer::Standard,
                    rule,
                    body,
                };
                return Ok(Some((found, padding)));
            }
        }
        meter.add(1)?;
    }
    Ok(None)
}

/// The secret of the separate mode: for each size, a ternary record over the first sites of the
/// keyed order, as many as that size takes; each rule tried counts on `meter`.
pub(crate) fn separate(
    cover: &Cover,
    keys: &Keys,
    meter: &Meter<'_>,
) -> Result<Option<Found>, StegoError> {
    for rule in rules(cover) {
        let lane_keys = keys.layer(Layer::Separate, rule.id())?;
        let (n, lane) = keyed_bits(cover, rule, &lane_keys, meter)?;
        for body in bodies() {
            let bits = record_bits(body);
            let count = region_sites(bits, rule);
            if count > n {
                break;
            }
            let read = TernaryReader::new(&lane[..count], lane_keys.coder, meter)?.read(bits);
            let aad = associated(cover.context(), Layer::Separate.id(), rule.id(), body);
            if let Some(plain) = open(&from_bits(&read), lane_keys.cipher(), &aad) {
                return Ok(Some(Found {
                    plain,
                    layer: Layer::Separate,
                    rule,
                    body,
                }));
            }
        }
        meter.add(1)?;
    }
    Ok(None)
}

fn decoy(cover: &Cover, keys: &Keys, meter: &Meter<'_>) -> Result<Option<Found>, StegoError> {
    let rule = SiteRule::Grow1;
    let lane_keys = keys.layer(Layer::Decoy, rule.id())?;
    let (n, lane) = keyed_bits(cover, rule, &lane_keys, meter)?;
    let reader = BinaryReader::new(&lane, lane_keys.coder, meter)?;
    drop(lane);
    for body in feasible(n) {
        meter.check()?;
        let bits = reader.read(record_bits(body));
        let aad = associated(cover.context(), Layer::Decoy.id(), rule.id(), body);
        if let Some(plain) = open(&from_bits(&bits), lane_keys.cipher(), &aad) {
            return Ok(Some(Found {
                plain,
                layer: Layer::Decoy,
                rule,
                body,
            }));
        }
    }
    meter.add(1)?;
    Ok(None)
}

fn hidden(cover: &Cover, keys: &Keys, meter: &Meter<'_>) -> Result<Option<Found>, StegoError> {
    let luma = cover.jpeg().luma();
    let rule = SiteRule::Grow1;
    let sites = Sites::find(cover.jpeg(), luma, rule);
    let lane_keys = keys.layer(Layer::Hidden, rule.id())?;
    let candidates: Vec<usize> = feasible(sites.positions.len())
        .take_while(|&body| record_bits(body) <= HIDDEN_CAP)
        .collect();
    let Some(&largest) = candidates.last() else {
        meter.add(1)?;
        return Ok(None);
    };
    // One syndrome of the largest size serves every smaller one as its prefix.
    let words = hidden_syndrome(
        &sites.positions,
        luma,
        (lane_keys.coder, record_bits(largest)),
        meter,
    )?;
    for body in candidates {
        let bits = syndrome_bits(&words, record_bits(body));
        let aad = associated(cover.context(), Layer::Hidden.id(), rule.id(), body);
        if let Some(plain) = open(&from_bits(&bits), lane_keys.cipher(), &aad) {
            return Ok(Some(Found {
                plain,
                layer: Layer::Hidden,
                rule,
                body,
            }));
        }
    }
    meter.add(1)?;
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::tests::Counter;

    #[test]
    fn a_record_of_another_version_is_unsupported_and_never_nothing() {
        let cover = Cover::new(crate::self_test::sample_photo()).unwrap();
        let password = Password::new("public-test-password").unwrap();
        // A part header with a scheme this version does not know, then some body: the tag opens,
        // so the password is right, and the record is another version's.
        let mut plain = vec![7; 16];
        plain.extend([9, 0, 0, 0, 1]);
        plain.extend(b"from another version");
        let file = crate::hide::write_plain(&cover, &password, &plain, &mut Counter(21)).unwrap();
        let written = Cover::new(file).unwrap();
        assert!(matches!(
            reveal(&[&written], &password),
            Ok(Reading::Unsupported)
        ));
        // A wrong password learns nothing, not even that a record is there.
        let other = Password::new("another public password").unwrap();
        assert!(matches!(reveal(&[&written], &other), Ok(Reading::Nothing)));
    }

    /// A reading stopped right after its password's stretch, a step that leaves the root key on
    /// the stack, leaves nothing of it there below its caller. Without the clearing it stays,
    /// which shows that the search finds it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_reading_stopped_after_the_stretch_leaves_no_key_on_the_stack() {
        use crate::plain::tests::{AfterStretch, SEARCHED, stack_holds};
        // A password of this test alone: no other test leaves its key on a reused stack.
        let password = Password::new("the reading's stack test password").unwrap();
        let cover = Cover::new(crate::self_test::sample_photo()).unwrap();
        let root = Keys::derive(&password, cover.context()).unwrap();
        crate::protect::clear_stack_bytes(SEARCHED);
        let stopped = reveal_monitored(&[&cover], &password, &AfterStretch::default());
        assert_eq!(stopped.err(), Some(StegoError::Stopped));
        assert!(!stack_holds(&[root.root_bytes()]));
        let monitor = AfterStretch::default();
        let uncleared = reading(&[&cover], &password, Watching::new(&monitor, Step::Read));
        assert_eq!(uncleared.err(), Some(StegoError::Stopped));
        assert!(stack_holds(&[root.root_bytes()]));
    }
}
