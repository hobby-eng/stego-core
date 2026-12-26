//! Hiding: the message is split over the photos, each photo gets its record, and the new files
//! are returned only after all of them were opened again and the set gave every message back under
//! its password with the same SHA-256.

mod decoy;
mod nested;
pub(crate) mod plan;
mod separate;
mod standard;

pub(crate) use decoy::{Pair, decoy_body, write_decoy};
#[cfg(feature = "research")]
pub(crate) use nested::outer_body;
pub(crate) use nested::write_nested;
pub(crate) use nested::{largest_inner_part, largest_outer_part, slot_of};
pub(crate) use plan::{Kept, Run};
pub(crate) use separate::{region_sites, write_separate};
pub(crate) use standard::write_standard;

use crate::coding::HIDDEN_CAP;
use crate::content::Content;
use crate::cover::{Cover, most_bits};
use crate::keys::Keys;
use crate::mode::{Mode, Settings};
use crate::parts::{CARRIERS_MAX, spread};
use crate::plain::Watch;
use crate::progress::{Meter, Monitor, Step, Unmonitored};
use crate::random::Random;
use crate::record::{body_for, record_bits, record_bytes};
use crate::report::{Digest, FileReport, HideReport, Layer, RecordReport, parameters};
use crate::reveal::{Reading, Watching, reading, reading_behind};
use crate::sites::{SiteRule, Sites};
use crate::{Password, StegoError};

/// A message and the password that will open it.
#[derive(Clone, Copy, Debug)]
pub struct Secret<'a> {
    /// The text or file.
    pub content: &'a Content,
    /// Its password.
    pub password: &'a Password,
}

/// The new photos, in the order of the covers, with the report of the job.
#[derive(Debug)]
pub struct HideResult {
    files: Vec<Vec<u8>>,
    report: HideReport,
}

impl HideResult {
    /// The new file of each cover, in the order given. Save each byte for byte.
    #[must_use]
    pub fn files(&self) -> &[Vec<u8>] {
        &self.files
    }

    /// The technical report.
    #[must_use]
    pub const fn report(&self) -> &HideReport {
        &self.report
    }
}

/// What one photo's write produced, before its report.
pub(crate) struct Written {
    pub(crate) bytes: Vec<u8>,
    pub(crate) sites: usize,
    pub(crate) nonzero_ac: usize,
    pub(crate) changes: usize,
    pub(crate) free: Option<usize>,
    pub(crate) coded_bits: usize,
    pub(crate) secret: RecordReport,
    pub(crate) decoy: Option<RecordReport>,
    /// What the coders did, for a measurement; empty when hiding.
    #[cfg_attr(
        not(feature = "research"),
        allow(dead_code, reason = "read only by the measurements (feature research)")
    )]
    pub(crate) kept: Vec<Kept>,
}

/// The photos chosen for writing: between 1 and [`CARRIERS_MAX`], each a different file. The
/// room ([`crate::fit`]) and the writing apply the same check, so the room never counts a photo
/// that writing would refuse.
pub(crate) fn check_carriers(covers: &[&Cover], settings: &Settings) -> Result<(), StegoError> {
    if covers.is_empty() || covers.len() > CARRIERS_MAX {
        return Err(StegoError::Carriers);
    }
    let mut seen: Vec<&[u8; 32]> = covers.iter().map(|c| c.sha256()).collect();
    seen.sort_unstable();
    if seen.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(StegoError::DuplicatePhoto);
    }
    covers
        .iter()
        .try_for_each(|cover| cover.writable_with(settings))
}

/// Hides `secret` (and in a mode with a decoy, `decoy`) in `covers`. A mode with a decoy also
/// takes a lone message, written in its form, so that such a file looks like one with a secret
/// behind it; the standard mode takes one message and refuses a second
/// ([`StegoError::DecoyChoice`]). Before it returns, every new file is opened again and the set
/// read with each password. In a k-of-n set reading passes over a photo whose part does not open
/// when the others are enough, so that shows the message whole, not every photo's own part. Fails
/// for a wrong request, a message that doesn't fit, or new files that don't give the messages back
/// exactly ([`StegoError::Verification`]).
pub fn hide(
    covers: &[&Cover],
    settings: &Settings,
    secret: Secret<'_>,
    decoy: Option<Secret<'_>>,
    random: &mut dyn Random,
) -> Result<HideResult, StegoError> {
    hide_monitored(covers, settings, secret, decoy, random, &Unmonitored)
}

/// [`hide`], telling `monitor` where it is and stopping with [`StegoError::Stopped`] when the
/// host asks: then no file is returned.
pub fn hide_monitored(
    covers: &[&Cover],
    settings: &Settings,
    secret: Secret<'_>,
    decoy: Option<Secret<'_>>,
    random: &mut dyn Random,
    monitor: &dyn Monitor,
) -> Result<HideResult, StegoError> {
    // Keys, hash states and plaintext pass through the stack, which is overwritten after the job.
    crate::strict::job(|| {
        crate::protect::with_cleared_stack(|| {
            hiding(covers, settings, (secret, decoy), random, monitor)
        })
    })
}

fn hiding(
    covers: &[&Cover],
    settings: &Settings,
    (secret, decoy): (Secret<'_>, Option<Secret<'_>>),
    random: &mut dyn Random,
    monitor: &dyn Monitor,
) -> Result<HideResult, StegoError> {
    crate::strict::check_given(
        [Some(secret), decoy]
            .into_iter()
            .flatten()
            .flat_map(|given| [given.content.lacking(), given.password.lacking()]),
    )?;
    check_carriers(covers, settings)?;
    if decoy.is_some() && !settings.mode.has_decoy() {
        return Err(StegoError::DecoyChoice);
    }
    if decoy.is_some_and(|d| d.password.same_as(secret.password)) {
        return Err(StegoError::PasswordsEqual);
    }
    crate::threshold::check_needed(settings.needed, covers.len())?;
    // A browser module cannot recover from a failed allocation: a set too large for it, with the
    // largest stretch of its passwords, is refused before any work.
    #[cfg(target_arch = "wasm32")]
    {
        let given = [Some(secret), decoy].into_iter().flatten();
        let works = given.map(|given| given.password.work());
        if !crate::memory::fits_browser(covers.iter().map(|c| c.memory(settings)), works) {
            return Err(StegoError::Memory);
        }
    }
    let watch = Watch::start();
    // Each photo takes a part in proportion to the sites its record may change, so that every
    // photo carries the same rate; the reader needs no weights.
    let measured: Vec<(usize, usize)> = covers
        .iter()
        .map(|c| {
            crate::progress::check(monitor)?;
            weight(c, settings.rule())
        })
        .collect::<Result<_, _>>()?;
    let weights: Vec<usize> = measured.iter().map(|&(weight, _)| weight).collect();
    check_sizes(
        settings,
        (secret.content, decoy.map(|d| d.content)),
        &measured,
    )?;
    let secret_parts = spread(secret.content, &weights, settings.needed, random)?;
    let decoy_parts = decoy
        .map(|d| spread(d.content, &weights, settings.needed, random))
        .transpose()?;
    let mut written = Vec::with_capacity(covers.len());
    for (index, cover) in covers.iter().enumerate() {
        let run = Run {
            photo: (index, covers.len()),
            ..Run::of(settings, monitor)
        };
        run.meter(Step::Stretch, 0)?;
        let keys = Keys::derive(secret.password, cover.context())?;
        let decoy_keys = decoy
            .map(|d| {
                run.meter(Step::Stretch, 0)?;
                Keys::derive(d.password, cover.context())
            })
            .transpose()?;
        let decoy_part = decoy_keys
            .as_ref()
            .zip(decoy_parts.as_ref())
            .map(|(k, parts)| (k, parts[index].as_slice()));
        written.push(write_one(
            cover,
            &run,
            (&keys, &secret_parts[index]),
            decoy_part,
            random,
        )?);
    }
    // Written: the read-back makes copies of its own.
    drop(secret_parts);
    drop(decoy_parts);
    finish(
        (covers, written),
        settings,
        (secret, decoy),
        (&watch, monitor),
    )
}

/// Writes one photo's parts in the job's mode: the secret's, and the decoy's when the mode has
/// one. A mode with a decoy writes a lone part in its own form.
pub(crate) fn write_one(
    cover: &Cover,
    run: &Run<'_>,
    (keys, part): (&Keys, &[u8]),
    decoy: Option<(&Keys, &[u8])>,
    random: &mut dyn Random,
) -> Result<Written, StegoError> {
    match (run.settings.mode, decoy) {
        (Mode::Standard | Mode::Separate, None) => write_standard(cover, keys, run, part, random),
        (Mode::Decoy, Some((decoy_keys, decoy_part))) => {
            let pair = Pair {
                decoy_keys,
                decoy_part,
                behind: Some((keys, part)),
            };
            write_decoy(cover, run, &pair, random)
        }
        // A lone message in the decoy mode's form: its directions are coins.
        (Mode::Decoy, None) => {
            let pair = Pair {
                decoy_keys: keys,
                decoy_part: part,
                behind: None,
            };
            write_decoy(cover, run, &pair, random)
        }
        (Mode::Nested, Some(outer)) => write_nested(cover, run, outer, Some((keys, part)), random),
        // A lone message in the nested form: its padding is random.
        (Mode::Nested, None) => write_nested(cover, run, (keys, part), None, random),
        (Mode::Separate, Some(other)) => write_separate(cover, run, (keys, part), other, random),
        (Mode::Standard, Some(_)) => Err(StegoError::DecoyChoice),
    }
}

/// A new file that does not open fails the check, unless memory ran out.
const fn read_back_error(error: StegoError) -> StegoError {
    match error {
        StegoError::Memory => StegoError::Memory,
        _ => StegoError::Verification,
    }
}

/// Opens `bytes`, `original` written, for its check. Reading alone takes an untrue table of
/// restart places and data it does not follow, so a new file whose original had neither fails
/// the check when it has one: the writing broke what it had to keep right.
pub(crate) fn open_new(bytes: Vec<u8>, original: &Cover) -> Result<Cover, StegoError> {
    let cover = Cover::admit(bytes).map_err(read_back_error)?;
    let table_kept = cover.restarts_true() || !original.restarts_true();
    let layout_kept = original.as_found() || !cover.as_found();
    if table_kept && layout_kept {
        Ok(cover)
    } else {
        Err(StegoError::Verification)
    }
}

/// Reads the new set back with every password and builds the report.
fn finish(
    (originals, written): (&[&Cover], Vec<Written>),
    settings: &Settings,
    (secret, decoy): (Secret<'_>, Option<Secret<'_>>),
    (watch, monitor): (&Watch, &dyn Monitor),
) -> Result<HideResult, StegoError> {
    let check = Watching::new(monitor, Step::Check);
    // Opening a new file runs to its end; the host may stop the job before each.
    let mut covers = Vec::with_capacity(written.len());
    for (index, w) in written.iter().enumerate() {
        Meter::start(monitor, Step::Check, (index, written.len()), 0)?;
        covers.push(open_new(w.bytes.clone(), originals[index])?);
    }
    let refs: Vec<&Cover> = covers.iter().collect();
    let reads_back = |expected: Secret<'_>, reading: Reading| match reading {
        Reading::Complete(read) => {
            read.content().same_as(expected.content)
                && read.content().sha256() == expected.content.sha256()
        }
        _ => false,
    };
    let secret_reading = match (settings.mode, decoy) {
        // The secret of the nested mode opens only inside its decoy.
        (Mode::Nested, Some(outer)) => {
            reading_behind(&refs, (outer.password, secret.password), check)?
        }
        _ => reading(&refs, secret.password, check)?,
    };
    if !reads_back(secret, secret_reading) {
        return Err(StegoError::Verification);
    }
    if let Some(decoy) = decoy
        && !reads_back(decoy, reading(&refs, decoy.password, check)?)
    {
        return Err(StegoError::Verification);
    }
    let total = u16::try_from(written.len()).map_err(|_| StegoError::Carriers)?;
    let files = written
        .iter()
        .zip(covers.iter().zip(originals))
        .zip(0_u16..)
        .map(|((w, (cover, original)), index)| FileReport {
            photo: cover.info(),
            sites: w.sites,
            changes: w.changes,
            chroma_changes: original.chroma_changes(cover),
            notices: crate::notice::written(original, cover),
            free_changes: w.free,
            bits_per_nonzero_ac: bits_per_nonzero_ac(w.coded_bits, w.nonzero_ac),
            secret: RecordReport {
                part: index,
                parts: total,
                kdf_memory_kib: secret.password.work().memory_kib(),
                kdf_passes: secret.password.work().passes(),
                ..w.secret
            },
            decoy: w.decoy.zip(decoy).map(|(d, owner)| RecordReport {
                part: index,
                parts: total,
                kdf_memory_kib: owner.password.work().memory_kib(),
                kdf_passes: owner.password.work().passes(),
                ..d
            }),
        })
        .collect();
    let report = HideReport {
        settings: *settings,
        files,
        secret_bytes: secret.content.bytes().len(),
        secret_sha256: Digest::new(secret.content.sha256()),
        decoy: decoy.map(|d| (d.content.bytes().len(), Digest::new(d.content.sha256()))),
        parameters: parameters(),
        locking: watch.locking(
            std::iter::once(secret)
                .chain(decoy)
                .all(|owner| owner.content.is_locked() && owner.password.is_locked()),
        ),
    };
    Ok(HideResult {
        files: written.into_iter().map(|w| w.bytes).collect(),
        report,
    })
}

/// Refuses, before a message is copied or a password stretched, what a writer would refuse for its
/// size: each photo's part against the largest record its layer may take in that photo. The
/// writers check this and more, so nothing they accept is refused here. A secret behind a decoy
/// that does not fit is `HiddenLong`, as the writers report it.
fn check_sizes(
    settings: &Settings,
    (secret, decoy): (&Content, Option<&Content>),
    measured: &[(usize, usize)],
) -> Result<(), StegoError> {
    let weights: Vec<usize> = measured.iter().map(|&(weight, _)| weight).collect();
    let parts = |content| crate::fit::part_lengths(content, &weights, settings.needed);
    let (secret_parts, decoy_parts) = (parts(secret), decoy.map(parts));
    let refuse = |ok: bool, error| if ok { Ok(()) } else { Err(error) };
    let bits = |part| body_for(part).map(record_bits);
    for (i, &(weight, sites)) in measured.iter().enumerate() {
        let limit = most_bits(weight);
        let fits = |part| bits(part).is_ok_and(|b| b <= limit);
        let mine = secret_parts[i];
        match (settings.mode, decoy_parts.as_ref().map(|d| d[i])) {
            (Mode::Nested, Some(outer)) => {
                let body = nested::outer_body(outer).map(record_bits);
                refuse(body.is_ok_and(|b| b <= limit), StegoError::MessageLong)?;
                let inner = body_for(mine).map(record_bytes);
                refuse(
                    inner.is_ok_and(|b| b <= slot_of(outer)),
                    StegoError::HiddenLong,
                )?;
            }
            (Mode::Nested, None) => {
                let body = nested::outer_body(mine).map(record_bits);
                refuse(body.is_ok_and(|b| b <= limit), StegoError::MessageLong)?;
            }
            (Mode::Decoy, Some(shown)) => {
                refuse(fits(shown), StegoError::MessageLong)?;
                let hidden = bits(mine).is_ok_and(|b| b <= HIDDEN_CAP);
                refuse(hidden, StegoError::HiddenLong)?;
            }
            // The separate mode: the secret's keyed part of the photo must exist, the decoy
            // takes the rest; how many of the part's sites may move is the writer's to count.
            (_, Some(other)) => {
                let region = bits(mine).is_ok_and(|b| region_sites(b, settings.rule()) <= sites);
                refuse(fits(mine) && region && fits(other), StegoError::MessageLong)?;
            }
            (_, None) => refuse(fits(mine), StegoError::MessageLong)?,
        }
    }
    Ok(())
}

/// A photo's weight in a set, the sites its record may change under `rule`, and all its sites.
pub(crate) fn weight(cover: &Cover, rule: SiteRule) -> Result<(usize, usize), StegoError> {
    let (jpeg, luma) = (cover.jpeg(), cover.jpeg().luma());
    let sites = Sites::find(jpeg, luma, rule);
    Ok((sites.movable(jpeg, luma, rule)?, sites.positions.len()))
}

/// The most record bits `sites` of `luma` carry under `rule`: the sites the record may change, at
/// the writers' limit ([`crate::cover::MAX_BITS_PER_SITE`]), twice the rate of a photo's room.
pub(crate) fn limit_bits(
    cover: &Cover,
    luma: &[i16],
    sites: &Sites,
    rule: SiteRule,
) -> Result<usize, StegoError> {
    Ok(most_bits(sites.movable(cover.jpeg(), luma, rule)?))
}

/// The coded rate a report gives: `bits` over the photo's non-zero AC coefficients. Without any
/// there is no rate, and the number is the bits themselves ([`FileReport::bits_per_nonzero_ac`]).
pub(crate) fn bits_per_nonzero_ac(bits: usize, nonzero_ac: usize) -> f64 {
    bits as f64 / nonzero_ac.max(1) as f64
}

/// The report of one record before its part number and password work are filled in.
pub(crate) const fn record(
    layer: Layer,
    site_rule: SiteRule,
    body: usize,
    part_bytes: usize,
) -> RecordReport {
    RecordReport {
        layer,
        site_rule,
        body_bytes: body,
        record_bits: record_bits(body),
        part: 0,
        parts: 1,
        part_bytes,
        kdf_memory_kib: 0,
        kdf_passes: 0,
    }
}

/// `cover` with `plain` as its record under `password`, written as the standard mode writes it:
/// for tests of what a reader makes of a record this version would not write.
#[cfg(test)]
pub(crate) fn write_plain(
    cover: &Cover,
    password: &Password,
    plain: &[u8],
    random: &mut dyn Random,
) -> Result<Vec<u8>, StegoError> {
    let keys = Keys::derive(password, cover.context())?;
    let settings = Settings::default();
    let run = Run::of(&settings, &Unmonitored);
    write_standard(cover, &keys, &run, plain, random).map(|written| written.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::tests::Counter;

    /// A small photo with restart markers and Apple's table of their places, its first entry
    /// spoiled or not.
    fn with_table(spoiled: bool) -> Vec<u8> {
        let pixels: Vec<u8> = (0..64 * 48 * 3)
            .map(|i: u32| (i * 37 % 251) as u8)
            .collect();
        let mut photo = Vec::new();
        let mut encoder = jpeg_encoder::Encoder::new(&mut photo, 90);
        encoder.set_restart_interval(2);
        encoder
            .encode(&pixels, 64, 48, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        let sos = photo.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
        let start = sos + 2 + usize::from(u16::from_be_bytes([photo[sos + 2], photo[sos + 3]]));
        let places: Vec<u32> = (start..photo.len() - 1)
            .filter(|&at| photo[at] == 0xFF && (0xD0..=0xD7).contains(&photo[at + 1]))
            .map(|at| u32::try_from(at - start).unwrap())
            .collect();
        let mut table = b"AROT\0\0".to_vec();
        table.extend(u32::try_from(places.len()).unwrap().to_be_bytes());
        for (i, place) in places.iter().enumerate() {
            let place = if spoiled && i == 0 { place + 1 } else { *place };
            table.extend(place.to_le_bytes());
        }
        let length = u16::try_from(table.len() + 2).unwrap().to_be_bytes();
        [&photo[..2], &[0xFF, 0xEA], &length[..], &table, &photo[2..]].concat()
    }

    #[test]
    fn a_coded_rate_without_coefficients_is_the_bits_themselves() {
        for (nonzero_ac, rate) in [(0, 832.0), (1, 832.0), (3_328, 0.25)] {
            assert_eq!(
                bits_per_nonzero_ac(832, nonzero_ac).to_bits(),
                f64::to_bits(rate),
                "{nonzero_ac}"
            );
        }
    }

    #[test]
    fn a_new_file_keeps_true_what_its_original_had_true() {
        let (true_table, stale) = (
            Cover::admit(with_table(false)).unwrap(),
            Cover::admit(with_table(true)).unwrap(),
        );
        assert!(open_new(with_table(false), &true_table).is_ok());
        assert_eq!(
            open_new(with_table(true), &true_table).err(),
            Some(StegoError::Verification)
        );
        // A table an editor left stale stays so.
        assert!(open_new(with_table(true), &stale).is_ok());
        // Data after the image that is not followed is kept as found only where it was.
        let mut unknown = with_table(false);
        unknown.extend(b"vendor data of a kind not known");
        let as_found = Cover::admit(unknown.clone()).unwrap();
        assert!(as_found.as_found() && !true_table.as_found());
        assert!(open_new(unknown.clone(), &as_found).is_ok());
        assert_eq!(
            open_new(unknown, &true_table).err(),
            Some(StegoError::Verification)
        );
    }

    /// The job's error and whether it stretched a password before it.
    fn sized(
        covers: &[&Cover],
        settings: &Settings,
        (secret, decoy): (Secret<'_>, Option<Secret<'_>>),
    ) -> (Option<StegoError>, bool) {
        let recorder = crate::progress::tests::Recorder::new(None);
        let job = hide_monitored(covers, settings, secret, decoy, &mut Counter(1), &recorder);
        let seen = recorder.seen.lock().unwrap();
        (job.err(), seen.iter().any(|p| p.step == Step::Stretch))
    }

    /// The longest text whose part, alone in `cover`, fits the photo's largest record.
    fn longest_text(cover: &Cover, settings: &Settings) -> usize {
        let limit = most_bits(weight(cover, settings.rule()).unwrap().0);
        let body = crate::record::largest_body_bits(limit).unwrap();
        let header = Content::text("a").unwrap().encoded_len() - 1;
        body - crate::record::LENGTH_BYTES - crate::parts::PART_HEADER - header
    }

    /// A message a writer would refuse for its size is refused before any password is stretched
    /// or the message copied: one byte past a photo's largest record, a secret past what the
    /// layer behind a decoy holds (`HiddenLong`, as the writers say), and a k-of-n part past its
    /// photo though the photos together have room. One at the limit goes on to the writer; an
    /// impossible threshold is refused first, as `fit` refuses it.
    #[test]
    fn a_message_that_cannot_fit_is_refused_before_the_stretch() {
        let cover = Cover::new(crate::self_test::sample_photo()).unwrap();
        let (password, other) = (
            Password::new("a public test password").unwrap(),
            Password::new("another public password").unwrap(),
        );
        let text = |length: usize| Content::text(&"a".repeat(length)).unwrap();
        let given = |content| Secret {
            content,
            password: &password,
        };
        let standard = Settings::default();
        let most = longest_text(&cover, &standard);
        let (over, at) = (text(most + 1), text(most));
        let refused = (Some(StegoError::MessageLong), false);
        assert_eq!(sized(&[&cover], &standard, (given(&over), None)), refused);
        assert!(sized(&[&cover], &standard, (given(&at), None)).1);
        // Behind a short decoy, in both modes that hold one.
        let (long, shown) = (text(2000), Content::text("a decoy").unwrap());
        let decoy = Secret {
            content: &shown,
            password: &other,
        };
        for profile in ["decoy/grow1/juniward", "nested/frozen1/juniward"] {
            let settings = Settings::from_profile(profile).unwrap();
            let job = sized(&[&cover], &settings, (given(&long), Some(decoy)));
            assert_eq!(job, (Some(StegoError::HiddenLong), false), "{profile}");
        }
        // A separate secret whose keyed part would need more sites than the photo has, though
        // the photo's whole limit, as the standard mode under the same rule shows, takes it.
        let small = text(10);
        assert!(sized(&[&cover], &standard, (given(&small), None)).1);
        let separate = Settings::from_profile("separate/frozen1/juniward").unwrap();
        let job = sized(&[&cover], &separate, (given(&small), Some(decoy)));
        assert_eq!(job, refused);
        // Two of three photos, each part a quarter past its photo, the three together with room.
        let file = |seed| crate::hide::write_plain(&cover, &password, &[7; 40], &mut Counter(seed));
        let (b, c) = (
            Cover::new(file(2).unwrap()).unwrap(),
            Cover::new(file(3).unwrap()).unwrap(),
        );
        let set = Settings {
            needed: Some(2),
            ..Settings::default()
        };
        let parts = text(most * 5 / 2);
        assert_eq!(
            sized(&[&cover, &b, &c], &set, (given(&parts), None)),
            refused
        );
        let impossible = Settings {
            needed: Some(5),
            ..Settings::default()
        };
        let job = sized(&[&cover, &b, &c], &impossible, (given(&parts), None));
        assert_eq!(job, (Some(StegoError::Threshold), false));
    }

    /// As for a reading: a writing with a decoy stopped as its second password's stretch starts,
    /// right after the first password's, leaves nothing of the first one's root key on the stack
    /// below its caller, and without the clearing it stays.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_writing_stopped_after_the_stretch_leaves_no_key_on_the_stack() {
        use crate::plain::tests::{AfterStretch, SEARCHED, stack_holds};
        let (password, other) = (
            Password::new("the writing's stack test password").unwrap(),
            Password::new("the writing's stack test decoy").unwrap(),
        );
        let (content, shown) = (
            Content::text("a secret").unwrap(),
            Content::text("a decoy").unwrap(),
        );
        let secret = Secret {
            content: &content,
            password: &password,
        };
        let decoy = Secret {
            content: &shown,
            password: &other,
        };
        let cover = Cover::new(crate::self_test::sample_photo()).unwrap();
        let root = Keys::derive(&password, cover.context()).unwrap();
        let settings = Settings::from_profile("decoy/grow1/juniward").unwrap();
        crate::protect::clear_stack_bytes(SEARCHED);
        let monitor = AfterStretch::default();
        let job = |secret, decoy, random: &mut Counter| {
            hide_monitored(&[&cover], &settings, secret, decoy, random, &monitor)
        };
        assert_eq!(
            job(secret, Some(decoy), &mut Counter(1)).err(),
            Some(StegoError::Stopped)
        );
        assert!(!stack_holds(&[root.root_bytes()]));
        let monitor = AfterStretch::default();
        let uncleared = hiding(
            &[&cover],
            &settings,
            (secret, Some(decoy)),
            &mut Counter(1),
            &monitor,
        );
        assert_eq!(uncleared.err(), Some(StegoError::Stopped));
        assert!(stack_holds(&[root.root_bytes()]));
    }
}
