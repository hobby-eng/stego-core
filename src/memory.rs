//! About how much memory a job takes: what the code holds at its peaks, and what the allocator
//! keeps besides, as measured in docs/TECHNICAL.md (Memory).

use crate::WorkFactor;
use crate::mode::{CostModel, Mode, Settings};
use crate::sites::SiteRule;

/// What a browser module may plan to use: a 32-bit address space holds 4 GiB, and a failed
/// allocation there aborts the module.
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(dead_code, reason = "a browser module plans within its address space")
)]
pub(crate) const BROWSER_MEMORY: u64 = 3 << 30;
/// A decoded coefficient.
const COEFFICIENT_BYTES: u64 = 2;
/// Coefficients per byte of the map of ZRLs some encoders write before a block's end: two bits a
/// block of 64.
const COEFFICIENTS_PER_ZRL_BYTE: u64 = 256;
/// Copies of its file a photo holds: its own, and about two that the re-encoding at admission
/// leaves with the allocator.
const PHOTO_FILES: u64 = 3;
/// The job's small lists and its threads' stacks.
const BASE: u64 = 16 << 20;
/// Each trellis thread besides the first: one block's decisions and its stack.
const WORKER_BYTES: u64 = 1 << 20;
/// The stored cost vectors of the segments in flight: at most 2 bytes per site, reached when they
/// are the whole layer: the only segment of a short record, or as many threads as segments.
const SEGMENTS_PER_SITE: u64 = 2;
/// A writer's bytes per site at its peak, the end of the trellis: the site list, the lane's places
/// and values, one price and the open moves, the trellis's own bytes but the stored cost vectors,
/// and the new values.
const WRITE_PER_SITE: u64 = 30;
/// A second price, when the tuning prices a site's two moves apart or balancing runs.
const APART_PER_SITE: u64 = 8;
/// Balancing rounds besides: the prices of the best round and the sites' frequencies.
const BALANCE_PER_SITE: u64 = 13;
/// A cost model's bytes per site while it prices, with the site list, the order and the rule's
/// directions around it.
const JUNIWARD_PER_SITE: u64 = 27;
const JMIPOD_PER_SITE: u64 = 40;
/// What stays per site while the changed luminance is copied: the site list, the lane and the new
/// values; the site list alone while the new file is coded.
const AFTER_PER_SITE: u64 = 16;
const SITE_LIST_PER_SITE: u64 = 4;
/// Bytes per luminance coefficient that the separate mode's second record adds: the first
/// record's changed copy, and a mark of the secret's sites.
const SECOND_RECORD_BYTES: u64 = 3;
/// Copies of the new file the check holds: as written, being decoded, and the two its re-encoding
/// leaves.
const CHECK_FILES: u64 = 4;
/// A reader's bytes per site of the largest rule it tries: two bits of each value, two 16-bit
/// prefixes, the record read out, and what the allocator keeps of smaller rules' lists.
const READ_PER_SITE: u64 = 6;
/// Allocators differ: one part in twenty more.
const SLACK: u64 = 20;

/// What a job's memory follows in a photo.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sizes {
    /// The file's bytes.
    pub(crate) file: u64,
    /// Coefficients of every component.
    pub(crate) coefficients: u64,
    /// Coefficients of the luminance.
    pub(crate) luma: u64,
    /// AC positions of the full luminance blocks: the most sites a rule can have.
    pub(crate) positions: u64,
}

/// A job's memory: the most it takes, and the part its photo keeps through a set's whole job.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Memory {
    pub(crate) total: u64,
    pub(crate) photo: u64,
}

/// The rules a check reads through, in the readers' order, up to its record: the record's rule
/// alone (the first rule), the rules that keep zeros (whose largest has every non-zero AC
/// coefficient), or one over every AC position (a record in a later layer, or under a rule that
/// moves zeros, which come after `full`).
#[derive(Clone, Copy)]
enum Through {
    Own,
    NonZero,
    Every,
}

/// What the settings change.
#[derive(Clone, Copy)]
struct Work {
    /// A writer's bytes per site.
    per_site: u64,
    /// A second record written into the first one's copy of the luminance.
    second_record: bool,
    through: Through,
    /// Trellis threads besides the first.
    more_workers: u64,
}

/// The most any settings on one thread ask.
const WORST: Work = Work {
    per_site: WRITE_PER_SITE + SEGMENTS_PER_SITE + APART_PER_SITE + BALANCE_PER_SITE,
    second_record: true,
    through: Through::Every,
    more_workers: 0,
};

fn work(settings: &Settings) -> Work {
    let (apart, rounds) = (settings.tuning.prices_apart(), settings.tuning.rounds() > 0);
    let writer = WRITE_PER_SITE
        + SEGMENTS_PER_SITE
        + if apart || rounds { APART_PER_SITE } else { 0 }
        + if rounds { BALANCE_PER_SITE } else { 0 };
    let model = match settings.cost_model {
        CostModel::JUniward | CostModel::Uerd => JUNIWARD_PER_SITE,
        CostModel::JMiPod | CostModel::JCrfw => JMIPOD_PER_SITE,
    };
    let rule = settings.rule();
    let through = if matches!(settings.mode, Mode::Decoy | Mode::Separate) || rule.changes_runs() {
        Through::Every
    } else if rule == SiteRule::ALL[0] {
        Through::Own
    } else {
        Through::NonZero
    };
    Work {
        per_site: writer.max(model),
        second_record: settings.mode == Mode::Separate,
        through,
        // A browser module runs the trellis on one thread whatever the settings say.
        more_workers: if cfg!(target_arch = "wasm32") {
            0
        } else {
            settings.workers.saturating_sub(1) as u64
        },
    }
}

/// What a photo's file, coefficients and map of ZRLs hold.
fn photo(sizes: Sizes) -> u64 {
    PHOTO_FILES * sizes.file + decoded(sizes)
}

/// What one decoding of a photo of `sizes` holds: its coefficients and its map of ZRLs.
const fn decoded(sizes: Sizes) -> u64 {
    COEFFICIENT_BYTES * sizes.coefficients + sizes.coefficients.div_ceil(COEFFICIENTS_PER_ZRL_BYTE)
}

/// The memory of reading any of `sizes`'s photos: a password that opens nothing tries every rule.
fn read(sizes: Sizes) -> u64 {
    let stretch = u64::from(WorkFactor::default().memory_kib()) * 1024;
    stretch.max(READ_PER_SITE * sizes.positions)
}

const fn slack(bytes: u64) -> u64 {
    bytes.saturating_add(bytes / SLACK)
}

/// `sites` are the rule's, `nonzero_ac` the photo's non-zero AC coefficients: the most sites of
/// a rule that keeps zeros, which a check under such a rule may read through.
fn estimate(sizes: Sizes, sites: u64, nonzero_ac: u64, work: Work) -> Memory {
    let stretch = u64::from(WorkFactor::default().memory_kib()) * 1024;
    let changed = COEFFICIENT_BYTES * sizes.luma;
    let second = if work.second_record {
        SECOND_RECORD_BYTES * sizes.luma
    } else {
        0
    };
    let after = changed + (AFTER_PER_SITE * sites).max(SITE_LIST_PER_SITE * sites + 2 * sizes.file);
    let write = (work.per_site * sites).max(after) + second;
    let check = CHECK_FILES * sizes.file + decoded(sizes);
    let tried = match work.through {
        Through::Own => sites,
        Through::NonZero => sites.max(nonzero_ac),
        Through::Every => sizes.positions,
    };
    let reading = stretch.max(READ_PER_SITE * tried);
    let threads = work.more_workers.saturating_mul(WORKER_BYTES);
    Memory {
        // Saturated: a host may name any number of threads.
        total: slack(
            (BASE + photo(sizes))
                .saturating_add(threads)
                .saturating_add(write.max(check + reading).max(read(sizes))),
        ),
        photo: slack(photo(sizes) + check),
    }
}

/// The memory of hiding in a photo of `sizes` whose rule has `sites` sites under `settings`, or of
/// reading it with any password.
pub(crate) fn job(sizes: Sizes, sites: u64, nonzero_ac: u64, settings: &Settings) -> Memory {
    estimate(sizes, sites, nonzero_ac, work(settings))
}

/// The memory of only reading a photo of `sizes`.
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(
        dead_code,
        reason = "a browser module checks a set's memory before a job"
    )
)]
pub(crate) fn reading(sizes: Sizes) -> Memory {
    Memory {
        total: slack(BASE + photo(sizes) + read(sizes)),
        photo: slack(photo(sizes)),
    }
}

/// The most a job on a photo of `sizes` can take under any settings on one thread.
pub(crate) fn bound(sizes: Sizes) -> u64 {
    estimate(sizes, sizes.positions, sizes.positions, WORST).total
}

/// What a set's job takes: every photo's part held through the whole job, and the largest rest of
/// one photo's job or of a stretch of its passwords, whose work factors are `works`: they run one
/// after another.
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(
        dead_code,
        reason = "a browser module checks a set's memory before a job"
    )
)]
pub(crate) fn need(
    parts: impl IntoIterator<Item = Memory>,
    works: impl IntoIterator<Item = WorkFactor>,
) -> u64 {
    let stretches = works.into_iter().map(|w| u64::from(w.memory_kib()) * 1024);
    let (mut kept, mut rest) = (0_u64, stretches.max().unwrap_or(0));
    for part in parts {
        kept = kept.saturating_add(part.photo);
        rest = rest.max(part.total.saturating_sub(part.photo));
    }
    kept.saturating_add(rest)
}

/// The parts of the job that gives a set of `photos` one more: the set's photos are only read,
/// and `added` is the new photo's own, held while they are read ([`reading`]) and then written and
/// checked ([`job`]).
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(
        dead_code,
        reason = "a browser module checks a set's memory before a job"
    )
)]
pub(crate) fn extension(
    photos: impl IntoIterator<Item = Sizes>,
    added: Memory,
) -> impl Iterator<Item = Memory> {
    photos.into_iter().map(reading).chain([added])
}

/// Whether a set's job ([`need`]) fits a browser module, which cannot recover from a failed
/// allocation. Elsewhere the host compares a job's memory with what the system can give, before
/// it isolates itself (`Capacity::memory_bytes`, `protect::available_memory`): a library cannot
/// tell the photos the host already holds from the memory still free, nor read the room after
/// isolation.
#[cfg(target_arch = "wasm32")]
pub(crate) fn fits_browser(
    parts: impl IntoIterator<Item = Memory>,
    works: impl IntoIterator<Item = WorkFactor>,
) -> bool {
    need(parts, works) <= BROWSER_MEMORY
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use crate::Tuning;

    /// The 150-megapixel phone photo measured in docs/TECHNICAL.md (Memory), 4:2:0.
    const SIZES: Sizes = Sizes {
        file: 22_207_912,
        coefficients: 224_824_320,
        luma: 149_882_880,
        positions: 147_412_440,
    };
    /// Its non-zero AC coefficients are about a fifth of its positions.
    const NONZERO_AC: u64 = 30_000_000;

    #[test]
    fn the_bound_covers_every_setting_and_a_photo_keeps_a_part_of_its_job() {
        for mode in [Mode::Standard, Mode::Decoy, Mode::Nested, Mode::Separate] {
            for cost_model in [
                CostModel::JUniward,
                CostModel::Uerd,
                CostModel::JMiPod,
                CostModel::JCrfw,
            ] {
                for site_rule in [SiteRule::Frozen1, SiteRule::Keep2, SiteRule::Full] {
                    for tuning in ["", "comp=2", "mul0=2", "loop=3"] {
                        let settings = Settings {
                            mode,
                            cost_model,
                            site_rule,
                            tuning: Tuning::parse(tuning).unwrap(),
                            ..Settings::default()
                        };
                        for sites in [0, SIZES.positions / 5, SIZES.positions] {
                            let memory = job(SIZES, sites, NONZERO_AC, &settings);
                            assert!(memory.photo < memory.total);
                            assert!(memory.total <= bound(SIZES), "{mode:?} {tuning}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_default_job_on_the_measured_photo_is_above_its_peaks_and_close_to_them() {
        // Its peaks: 1.38 GB to hide under the default settings, 1.31 GB to read with a password
        // that opens nothing.
        let memory = job(SIZES, 29_692_634, NONZERO_AC, &Settings::default()).total;
        assert!((1_376_000_000..1_650_000_000).contains(&memory), "{memory}");
        let reading = reading(SIZES).total;
        assert!((1_310_000_000..memory).contains(&reading), "{reading}");
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn more_threads_add_to_a_job() {
        let one = Settings::default();
        let many = Settings { workers: 9, ..one };
        let (base, threaded) = (
            job(SIZES, 1_000, NONZERO_AC, &one).total,
            job(SIZES, 1_000, NONZERO_AC, &many).total,
        );
        // Eight more threads, with their slack, give or take the rounding.
        let more = slack(8 * WORKER_BYTES);
        assert!((more..=more + 1).contains(&(threaded - base)));
    }

    #[test]
    fn a_short_record_s_one_segment_counts_on_one_thread_too() {
        // Where writing is the peak, each site more takes the writer's bytes and the stored cost
        // vectors of a segment that may be the whole layer.
        let settings = Settings::default();
        let [fewer, more] =
            [40_000_000, 50_000_000].map(|sites| job(SIZES, sites, NONZERO_AC, &settings).total);
        let expected = slack((WRITE_PER_SITE + SEGMENTS_PER_SITE) * 10_000_000);
        assert!((expected..=expected + 1).contains(&(more - fewer)));
    }

    #[test]
    fn a_check_through_every_rule_adds_to_a_job() {
        let one = Settings::default();
        // A small rule's check under keep2 reads the non-zero rules before it, under full every
        // AC position.
        let keep2 = Settings {
            site_rule: SiteRule::Keep2,
            ..one
        };
        let full = Settings {
            site_rule: SiteRule::Full,
            ..one
        };
        let small = 40_000_000;
        assert!(
            job(SIZES, small, NONZERO_AC, &keep2).total
                < job(SIZES, small, NONZERO_AC, &full).total
        );
    }

    #[test]
    fn a_set_needs_its_parts_and_its_largest_rest() {
        let part = |photo, total| Memory { total, photo };
        let (gib, stretch) = (1_u64 << 30, 128_u64 << 20);
        let work = WorkFactor::default();
        assert_eq!(
            need([part(gib, 2 * gib), part(gib / 2, gib)], [work]),
            5 * gib / 2
        );
        // Kept parts add up, the rests do not: 1 + 1 GiB kept and a 1.5 GiB rest.
        assert_eq!(
            need([part(gib, 2 * gib), part(gib, 5 * gib / 2)], [work]),
            7 * gib / 2
        );
        // The stretch is a rest of its own, run while the photos are held.
        assert_eq!(need([part(gib, gib)], [work]), gib + stretch);
        assert_eq!(need([], [work]), stretch);
        // Of two passwords the one with the larger stretch counts, whichever comes first.
        let larger = WorkFactor::new(0, 1).unwrap();
        for works in [[work, larger], [larger, work]] {
            assert_eq!(
                need([], works),
                u64::from(larger.memory_kib()) * 1024,
                "{larger:?}"
            );
        }
        assert!(larger.memory_kib() > work.memory_kib());
        // A browser module takes a set up to 3 GiB, and not a byte more.
        let photo = BROWSER_MEMORY - stretch;
        assert_eq!(need([part(photo, photo)], [work]), BROWSER_MEMORY);
        assert_eq!(
            need([part(photo + 1, photo + 1)], [work]),
            BROWSER_MEMORY + 1
        );
        // A 37-megapixel photo is taken under any settings; the 150-megapixel one is not.
        let middle = Sizes {
            file: 2_848_064,
            coefficients: 56_034_816,
            luma: 37_356_544,
            positions: 36_772_848,
        };
        assert!(bound(middle) <= BROWSER_MEMORY);
        assert!(bound(SIZES) > BROWSER_MEMORY);
    }
}
