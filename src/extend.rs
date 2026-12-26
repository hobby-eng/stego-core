//! A further photo for a k-of-n set: one in place of a lost photo, or one more under a new number.
//! Nothing in the set changes; the new photo's piece and key share come from any k photos, so the
//! part for a number is always the same and two copies count as one. It is read back with k − 1
//! old photos before it is returned.

use crate::cover::Cover;
use crate::error::SetError;
use crate::hide::{Pair, Run, Written, write_decoy, write_standard};
use crate::keys::Keys;
use crate::mode::{Mode, Settings};
use crate::parts::{NoQuorum, Part, Quorum, quorum};
use crate::plain::Plain;
use crate::progress::{Meter, Monitor, Step, Unmonitored};
use crate::random::Random;
use crate::report::{FileReport, Layer, RecordReport};
use crate::reveal::{Reading, Watching, open_inner, open_one, reading, rules_tried, separate};
use crate::threshold::{Refused, THRESHOLD_MAX};
use crate::{CARRIERS_MAX, Password, StegoError};

/// Which number the new photo takes in its set. Numbers count from 1, as a person sees them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The number after the last one issued, as far as the photos given know. A photo added
    /// elsewhere from an older copy of the set is not known to them: it may carry the same
    /// number, and then holds the very same part.
    Next,
    /// This number: that of a lost photo, to replace it, or one chosen by a person who keeps
    /// count of the photos issued.
    Number(u16),
}

/// What [`extend`] is asked to do.
#[derive(Clone, Copy)]
pub struct Addition<'a> {
    /// The photos of the set that are at hand: at least as many as the set needs, and none of
    /// another set under the same password.
    pub photos: &'a [&'a Cover],
    /// The photo that becomes a member of the set. It is not one of `photos`.
    pub photo: &'a Cover,
    /// The password of the set: the message's own, or the decoy's when the photos were written
    /// with a decoy.
    pub password: &'a Password,
    /// With a decoy: the password of the secret behind it, so that the new photo gets its part
    /// of the secret too. Without it the new photo carries the decoy alone, as a decoy written
    /// by itself does, and the secret stays in the photos that had it. The secret must sit in
    /// photos of the decoy's own set: the password is tried on those and on no other.
    pub behind: Option<&'a Password>,
    /// The number the new photo takes.
    pub place: Place,
}

impl From<NoQuorum> for StegoError {
    fn from(reason: NoQuorum) -> Self {
        Self::Set(match reason {
            NoQuorum::Memory => return Self::Memory,
            NoQuorum::Nothing => SetError::Nothing,
            NoQuorum::Several => SetError::Several,
            NoQuorum::Split => SetError::EveryPhotoNeeded,
            NoQuorum::Incomplete { found, needed } => SetError::Incomplete { found, needed },
            NoQuorum::Conflict => SetError::Conflict,
            NoQuorum::Unsupported => SetError::Unsupported,
        })
    }
}

/// The new photo's place in one set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Membership {
    /// The photo's number in the set, from 1.
    pub number: u16,
    /// Whether a photo with that number was among the photos given. The new photo then holds
    /// the same part as that photo, and the two count as one. Whether a number that was not at
    /// hand had ever been issued is not known here: no record of the photos issued exists
    /// outside the photos, and `issued` is only the highest count they declare.
    pub at_hand: bool,
    /// Photos the set needs.
    pub needed: usize,
    /// Different numbers of the set at hand after this: those of the photos given and the new
    /// one. Any `needed` of them open the message. What was issued elsewhere is not known here.
    pub numbers: usize,
    /// The highest count the photos given declare, or the new photo's number if that is higher:
    /// the count the new photo declares.
    pub issued: u16,
}

/// What [`extend`] did: the new photo's place in its set or sets, and its report. Unlike
/// [`crate::HideReport`] and [`crate::ReadReport`] it does not say whether the job's memory stayed
/// locked; a host that needs that runs the job in [`crate::strict`], which refuses otherwise.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtendReport {
    /// The new photo's place in the set of the password given first.
    pub set: Membership,
    /// Its place in the set of the secret behind the decoy, when that was extended too.
    pub behind: Option<Membership>,
    /// The written photo.
    pub file: FileReport,
}

/// A photo that joined a set, read back and checked.
#[derive(Debug)]
pub struct Extended {
    file: Vec<u8>,
    report: ExtendReport,
}

impl Extended {
    /// The new photo's bytes.
    #[must_use]
    pub fn file(&self) -> &[u8] {
        &self.file
    }

    /// Takes the new photo's bytes out.
    #[must_use]
    pub fn into_file(self) -> Vec<u8> {
        self.file
    }

    /// What was done.
    #[must_use]
    pub const fn report(&self) -> &ExtendReport {
        &self.report
    }
}

/// One set as the photos given hold it, under one password.
struct Source {
    layer: Layer,
    quorum: Quorum,
}

impl Source {
    /// Opens `photos` with `password`: one set, whole, in one kind of record, or a refusal.
    fn read(
        photos: &[&Cover],
        password: &Password,
        watching: Watching<'_>,
    ) -> Result<Self, StegoError> {
        let mut parts = Vec::new();
        let mut layer = None;
        let mut seen: Vec<&[u8; 32]> = Vec::with_capacity(photos.len());
        for (place, cover) in photos.iter().enumerate() {
            // The same file given twice is read once, as in reading.
            if seen.contains(&cover.sha256()) {
                continue;
            }
            seen.push(cover.sha256());
            let Some(found) = open_one(cover, password, watching.of((place, photos.len())))? else {
                continue;
            };
            if layer.is_some_and(|known| known != found.layer) {
                return Err(SetError::Several.into());
            }
            layer = Some(found.layer);
            let part = Part::parse(&found.plain).ok_or(SetError::Unsupported)?;
            parts.push(part.at(place));
        }
        let quorum = quorum(parts)?;
        let layer = layer.ok_or(SetError::Nothing)?;
        Ok(Self { layer, quorum })
    }

    /// The number, from 0, that `place` gives the new photo, and the count it declares.
    fn number(&self, place: Place) -> Result<(u16, u16), SetError> {
        let issued = self.quorum.issued();
        let index = match place {
            Place::Next => issued,
            Place::Number(number) => number.checked_sub(1).ok_or(SetError::Number)?,
        };
        if usize::from(index) >= THRESHOLD_MAX {
            return Err(match place {
                Place::Next => SetError::Full,
                Place::Number(_) => SetError::Number,
            });
        }
        Ok((index, issued.max(index + 1)))
    }

    /// The part the new photo holds, and its place in this set.
    fn join(&self, place: Place) -> Result<(Plain, Membership), StegoError> {
        let (index, count) = self.number(place)?;
        let part = self
            .quorum
            .part(index, count)
            .map_err(|refused| match refused {
                Refused::Memory => StegoError::Memory,
                Refused::Number => SetError::Number.into(),
                Refused::Inconsistent => SetError::Conflict.into(),
                Refused::Malformed | Refused::TooFew => SetError::Unsupported.into(),
            })?;
        let known = self.quorum.numbers().any(|(number, _)| number == index);
        let membership = Membership {
            number: index + 1,
            at_hand: known,
            needed: self.quorum.needed,
            numbers: self.quorum.numbers().count() + usize::from(!known),
            issued: count,
        };
        Ok((part, membership))
    }

    /// Reads the new photo together with `needed − 1` of the photos given, none of them the
    /// number the new one took: they cannot open without it.
    fn verify(
        &self,
        new: &Cover,
        photos: &[&Cover],
        membership: &Membership,
        (password, check): (&Password, Watching<'_>),
    ) -> Result<(), StegoError> {
        let mut read: Vec<&Cover> = vec![new];
        let others = self
            .quorum
            .numbers()
            .filter(|&(number, _)| number + 1 != membership.number)
            .filter_map(|(_, place)| photos.get(place).copied())
            .take(self.quorum.needed.saturating_sub(1));
        read.extend(others);
        match reading(&read, password, check)? {
            Reading::Complete(found)
                if read.len() == self.quorum.needed
                    && found.report().files.len() == self.quorum.needed
                    && found.content().same_as(&self.quorum.content) =>
            {
                Ok(())
            }
            _ => Err(StegoError::Verification),
        }
    }
}

/// The settings the new photo is written under: the caller's, in the mode of the records the set's
/// photos hold at `layer` and with no threshold, which the set brings along. The room, the memory
/// and the writing all take these, never the caller's mode.
const fn effective(layer: Layer, settings: &Settings) -> Settings {
    Settings {
        mode: if matches!(layer, Layer::Standard) {
            Mode::Standard
        } else {
            Mode::Decoy
        },
        needed: None,
        ..*settings
    }
}

/// Refuses with [`StegoError::Memory`] a set that a browser module cannot hold with the new
/// photo, whose own part of the job is `added`, and the largest stretch of the passwords given: a
/// failed allocation there ends the module.
#[cfg(target_arch = "wasm32")]
fn check_memory(addition: &Addition<'_>, added: crate::memory::Memory) -> Result<(), StegoError> {
    let passwords = [Some(addition.password), addition.behind];
    let works = passwords.into_iter().flatten().map(Password::work);
    let photos = addition.photos.iter().map(|cover| cover.jpeg().sizes());
    if crate::memory::fits_browser(crate::memory::extension(photos, added), works) {
        Ok(())
    } else {
        Err(StegoError::Memory)
    }
}

/// Gives a k-of-n set a further photo. `settings` supplies the cost model, site rule, threads and
/// the rate a decoy is padded to; mode and threshold come from the set, whatever `settings` name.
/// Fails when the photos are wrong or are not one set that can grow, when the new photo cannot be
/// written or has no room, or when it doesn't read back with the others.
pub fn extend(
    addition: &Addition<'_>,
    settings: &Settings,
    random: &mut dyn Random,
) -> Result<Extended, StegoError> {
    extend_monitored(addition, settings, random, &Unmonitored)
}

/// [`extend`], telling `monitor` where it is and stopping with [`StegoError::Stopped`] when the
/// host asks: then no file is returned.
pub fn extend_monitored(
    addition: &Addition<'_>,
    settings: &Settings,
    random: &mut dyn Random,
    monitor: &dyn Monitor,
) -> Result<Extended, StegoError> {
    // Keys, hash states and plaintext pass through the stack, which is overwritten after the job.
    crate::strict::job(|| {
        crate::protect::with_cleared_stack(|| extending(addition, settings, random, monitor))
    })
}

fn extending(
    addition: &Addition<'_>,
    settings: &Settings,
    random: &mut dyn Random,
    monitor: &dyn Monitor,
) -> Result<Extended, StegoError> {
    crate::strict::check_given([
        addition.password.lacking(),
        addition.behind.and_then(Password::lacking),
    ])?;
    let read = Watching::new(monitor, Step::Read);
    let (photos, photo) = (addition.photos, addition.photo);
    if photos.is_empty() || photos.len() > CARRIERS_MAX {
        return Err(StegoError::Carriers);
    }
    if photos.iter().any(|given| given.sha256() == photo.sha256()) {
        return Err(StegoError::DuplicatePhoto);
    }
    // What the set's own mode does not change, before the set is read.
    photo.layout_with(settings)?;
    settings.check_tuning()?;
    #[cfg(target_arch = "wasm32")]
    check_memory(addition, crate::memory::reading(photo.jpeg().sizes()))?;
    let front = Source::read(photos, addition.password, read)?;
    // A secret is behind this decoy only if it sits in photos of this very set, so the second
    // password is tried on the set's own photos and on no other: every copy of every part,
    // since of two copies of one decoy part only one may carry the secret's.
    let members: Vec<&Cover> = front
        .quorum
        .members()
        .iter()
        .filter_map(|&place| photos.get(place).copied())
        .collect();
    let behind = match (front.layer, addition.behind) {
        // A secret behind a decoy grows only with its decoy, the decoy's password first.
        (Layer::Hidden, _) => return Err(SetError::DecoyPassword.into()),
        // The nested and separate modes' decoys are standard records and grow as such; their
        // secrets do not grow yet. (A reading by one password never ends in the inner layer.)
        (Layer::Inner | Layer::Separate, _) => {
            return Err(SetError::SecretCannotGrow.into());
        }
        // A standard set may be a nested or separate set's decoy: say so when the second password
        // opens its secret, which cannot grow yet.
        (Layer::Standard, Some(password)) => {
            return Err(
                if secret_beside(&members, (addition.password, password), read)? {
                    SetError::SecretCannotGrow
                } else {
                    SetError::NothingBehind
                }
                .into(),
            );
        }
        (Layer::Standard | Layer::Decoy, None) => None,
        (Layer::Decoy, Some(password)) => {
            let source = match Source::read(&members, password, read) {
                Err(StegoError::Set(SetError::Nothing)) => {
                    return Err(SetError::NothingBehind.into());
                }
                other => other?,
            };
            if source.layer != Layer::Hidden {
                return Err(SetError::NothingBehind.into());
            }
            Some((password, source))
        }
    };
    // The kind of the set's records is known now, and with it the rule and the memory of writing.
    let settings = effective(front.layer, settings);
    photo.writable_with(&settings)?;
    #[cfg(target_arch = "wasm32")]
    check_memory(addition, photo.memory(&settings))?;
    let (front_part, front_place) = front.join(addition.place)?;
    let behind_part = behind
        .as_ref()
        .map(|(_, source)| source.join(addition.place))
        .transpose()?;
    let written = write(
        addition,
        &settings,
        &front_part,
        &behind_part,
        random,
        monitor,
    )?;
    let new = crate::hide::open_new(written.bytes.clone(), photo)?;
    front.verify(
        &new,
        photos,
        &front_place,
        (addition.password, read.step(Step::Check)),
    )?;
    if let (Some((password, source)), Some((_, place))) = (&behind, &behind_part) {
        source.verify(&new, &members, place, (password, read.step(Step::Check)))?;
    }
    let report = describe(
        addition,
        (&written, &new),
        (front_place, behind_part.map(|(_, place)| place)),
    );
    Ok(Extended {
        file: written.bytes,
        report,
    })
}

/// Whether `inner` opens, in one of the set's `members`, the secret of the separate mode or the
/// secret inside a nested decoy that `outer` opens.
fn secret_beside(
    members: &[&Cover],
    (outer, inner): (&Password, &Password),
    watching: Watching<'_>,
) -> Result<bool, StegoError> {
    for (place, cover) in members.iter().enumerate() {
        let watching = watching.of((place, members.len()));
        // Each password is stretched once per photo.
        watching.stretch()?;
        let inner_keys = Keys::derive(inner, cover.context())?;
        if separate(cover, &inner_keys, &watching.rules(rules_tried(cover))?)?.is_some() {
            return Ok(true);
        }
        watching.stretch()?;
        let outer_keys = Keys::derive(outer, cover.context())?;
        if open_inner(cover, &outer_keys, move || Ok(inner_keys), watching)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Writes the new photo under the [`effective`] settings: the set's part in the kind of record
/// the set uses, and the secret's part behind it when one was asked for.
fn write(
    addition: &Addition<'_>,
    settings: &Settings,
    part: &[u8],
    behind: &Option<(Plain, Membership)>,
    random: &mut dyn Random,
    monitor: &dyn Monitor,
) -> Result<Written, StegoError> {
    let photo = addition.photo;
    Meter::start(monitor, Step::Stretch, (0, 1), 0)?;
    let keys = Keys::derive(addition.password, photo.context())?;
    let run = Run::of(settings, monitor);
    if settings.mode == Mode::Standard {
        return write_standard(photo, &keys, &run, part, random);
    }
    let secret_keys = addition
        .behind
        .filter(|_| behind.is_some())
        .map(|password| {
            Meter::start(monitor, Step::Stretch, (0, 1), 0)?;
            Keys::derive(password, photo.context())
        })
        .transpose()?;
    let pair = Pair {
        decoy_keys: &keys,
        decoy_part: part,
        behind: secret_keys
            .as_ref()
            .zip(behind.as_ref().map(|(part, _)| part.as_slice())),
    };
    write_decoy(photo, &run, &pair, random)
}

/// The report of the written photo.
fn describe(
    addition: &Addition<'_>,
    (written, new): (&Written, &Cover),
    (set, behind): (Membership, Option<Membership>),
) -> ExtendReport {
    let record = |record: RecordReport, place: &Membership, password: &Password| RecordReport {
        part: place.number - 1,
        parts: place.issued,
        kdf_memory_kib: password.work().memory_kib(),
        kdf_passes: password.work().passes(),
        ..record
    };
    // With a secret behind it, the writer reports the secret's record first and the decoy's
    // second; alone, the set's record is the only one.
    let (secret, decoy) = match (behind.as_ref().zip(addition.behind), written.decoy) {
        (Some((place, password)), Some(decoy)) => (
            record(written.secret, place, password),
            Some(record(decoy, &set, addition.password)),
        ),
        _ => (record(written.secret, &set, addition.password), None),
    };
    ExtendReport {
        set,
        behind,
        file: FileReport {
            photo: new.info(),
            sites: written.sites,
            changes: written.changes,
            chroma_changes: addition.photo.chroma_changes(new),
            notices: crate::notice::written(addition.photo, new),
            free_changes: written.free,
            bits_per_nonzero_ac: crate::hide::bits_per_nonzero_ac(
                written.coded_bits,
                written.nonzero_ac,
            ),
            secret,
            decoy,
        },
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use crate::memory::{BROWSER_MEMORY, Memory, Sizes, extension, job, need, reading};
    use crate::{CostModel, SiteRule, Tuning, WorkFactor};

    /// A photo of whole MCUs at 4:4:4 or 4:2:0, a file of `file` bytes.
    const fn sizes(width: u64, height: u64, full_chroma: bool, file: u64) -> Sizes {
        let luma = width * height;
        Sizes {
            file,
            coefficients: if full_chroma { luma * 3 } else { luma * 3 / 2 },
            luma,
            positions: luma / 64 * 63,
        }
    }

    /// The new photo's own part of the job under `settings`, `nonzero_ac` of its coefficients
    /// being sites of a rule that keeps zeros.
    fn written(sizes: Sizes, nonzero_ac: u64, settings: &Settings) -> Memory {
        let sites = if settings.rule().changes_runs() {
            sizes.positions
        } else {
            nonzero_ac
        };
        job(sizes, sites, nonzero_ac, settings)
    }

    /// What the four jobs take in bytes: while the set is read, by the caller's mode, and by the
    /// mode of the set's records. The figures were computed apart from this code, from the
    /// formulas of docs/TECHNICAL.md (Memory).
    #[test]
    fn a_set_s_growth_is_measured_by_the_mode_of_its_records() {
        let sized = |width, height| sizes(width, height, false, width * height / 4);
        let new = sized(8000, 6000);
        let full = SiteRule::Full;
        let default = Settings::default();
        let separate = Settings {
            mode: Mode::Separate,
            site_rule: full,
            tuning: Tuning::parse("loop=1").unwrap(),
            ..default
        };
        let colour = (
            vec![sizes(4000, 3000, true, 2_000_000); 2],
            sizes(8000, 6000, true, 10_000_000),
        );
        let rows = [
            (
                colour,
                separate,
                Layer::Standard,
                [813_877_013, 3_296_864_513, 3_145_664_513],
            ),
            (
                (vec![sized(6000, 4000); 27], new),
                default,
                Layer::Decoy,
                [3_060_073_101, 3_113_130_914, 3_261_968_413],
            ),
            (
                (vec![sized(8000, 5344); 15], new),
                default,
                Layer::Decoy,
                [3_033_571_764, 3_202_921_276, 3_235_467_076],
            ),
            (
                (vec![sized(8000, 5344); 14], new),
                Settings {
                    site_rule: full,
                    ..default
                },
                Layer::Decoy,
                [2_864_972_739, 4_154_897_739, 3_066_868_051],
            ),
        ];
        let work = WorkFactor::default();
        for (((photos, new), named, layer, expected), fits) in
            rows.into_iter().zip([true, false, false, true])
        {
            let total = |added| need(extension(photos.iter().copied(), added), [work]);
            let own = effective(layer, &named);
            let found = [
                total(reading(new)),
                total(written(new, 4_800_000, &named)),
                total(written(new, 4_800_000, &own)),
            ];
            assert_eq!(found, expected);
            assert_eq!(found[2] <= BROWSER_MEMORY, fits);
            // Every photo of these sets can be opened alone, and every set can be read.
            assert!(found[0] <= BROWSER_MEMORY);
        }
    }

    #[test]
    fn the_caller_s_mode_and_threshold_change_nothing_in_a_set_s_growth() {
        for layer in [Layer::Standard, Layer::Decoy] {
            let settings = |mode, needed| {
                let named = Settings {
                    mode,
                    needed,
                    site_rule: SiteRule::Full,
                    cost_model: CostModel::Uerd,
                    ..Settings::default()
                };
                effective(layer, &named)
            };
            let expected = settings(Mode::Standard, None);
            for mode in [Mode::Decoy, Mode::Nested, Mode::Separate] {
                assert_eq!(settings(mode, Some(3)), expected);
            }
            assert_eq!(expected.needed, None);
            assert_eq!(expected.cost_model, CostModel::Uerd);
            // The caller's rule counts where the set's mode has a choice of rule.
            let rule = match layer {
                Layer::Decoy => SiteRule::Grow1,
                _ => SiteRule::Full,
            };
            assert_eq!(expected.rule(), rule);
        }
    }
}
