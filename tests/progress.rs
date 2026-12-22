//! A host's view of a long job: hiding, reading and adding a photo report their steps and stop
//! when the host asks, keeping nothing, and a watched job writes the same bytes as one without a
//! monitor, on one thread or several.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/photos.rs"]
mod photos;

use photos::{TestRandom, password, photo};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use stego_core::{
    Addition, Content, CostModel, Cover, Mode, Monitor, Password, Place, Progress, Reading, Secret,
    Settings, StegoError, Step, extend, extend_monitored, hide, hide_monitored, parameters,
    reveal_behind_monitored, reveal_monitored,
};

/// Keeps every report with the number of checks made before it, and asks the job to stop from
/// its `stop_at`-th check on.
struct Host {
    seen: Mutex<Vec<(Progress, usize)>>,
    checks: AtomicUsize,
    stop_at: usize,
}

impl Host {
    fn new(stop_at: usize) -> Self {
        Self {
            seen: Mutex::new(Vec::new()),
            checks: AtomicUsize::new(0),
            stop_at,
        }
    }

    fn reports(&self) -> Vec<Progress> {
        self.seen.lock().unwrap().iter().map(|&(p, _)| p).collect()
    }

    /// The steps reported, each run of one step once.
    fn steps(&self) -> Vec<Step> {
        let mut steps: Vec<Step> = self.reports().iter().map(|p| p.step).collect();
        steps.dedup();
        steps
    }

    /// The check each step's run starts with, and the one before each saving: a stop there must
    /// be seen.
    fn stop_points(&self) -> Vec<usize> {
        let seen = self.seen.lock().unwrap();
        let mut points = Vec::new();
        for (i, &(progress, checks)) in seen.iter().enumerate() {
            let starts = i == 0 || seen[i - 1].0.step != progress.step;
            if starts {
                points.push(checks);
                if progress.step == Step::Save && checks > 0 {
                    points.push(checks - 1);
                }
            }
        }
        points.sort_unstable();
        points.dedup();
        points
    }

    fn checks(&self) -> usize {
        self.checks.load(Ordering::Relaxed)
    }
}

impl Monitor for Host {
    fn progress(&self, at: Progress) {
        let checks = self.checks();
        self.seen.lock().unwrap().push((at, checks));
    }

    fn stopped(&self) -> bool {
        self.checks.fetch_add(1, Ordering::Relaxed) >= self.stop_at
    }
}

fn keys() -> (Password, Password) {
    (
        password("progress test password"),
        password("another test password"),
    )
}

/// The photo a mode is tried on: a secret behind a decoy needs a larger one.
fn cover_for(mode: Mode) -> Cover {
    if mode == Mode::Decoy {
        photo(800, 600, 3)
    } else {
        photo(320, 240, 5)
    }
}

/// One job under `settings` on `cover`, watched by `host` or by nobody.
fn job(
    cover: &Cover,
    settings: &Settings,
    (one, two): (&Password, &Password),
    host: Option<&Host>,
) -> Result<Vec<Vec<u8>>, StegoError> {
    hide_text("behind", cover, settings, (one, two), host)
}

/// [`job`] with `text` as its secret.
fn hide_text(
    text: &str,
    cover: &Cover,
    settings: &Settings,
    (one, two): (&Password, &Password),
    host: Option<&Host>,
) -> Result<Vec<Vec<u8>>, StegoError> {
    let (secret_text, decoy_text) = (
        Content::text(text).unwrap(),
        Content::text(&"shopping list: milk, bread, eggs. ".repeat(20)).unwrap(),
    );
    let secret = Secret {
        content: &secret_text,
        password: one,
    };
    let decoy = (settings.mode != Mode::Standard).then_some(Secret {
        content: &decoy_text,
        password: two,
    });
    let mut random = TestRandom(11);
    let result = match host {
        Some(host) => hide_monitored(&[cover], settings, secret, decoy, &mut random, host)?,
        None => hide(&[cover], settings, secret, decoy, &mut random)?,
    };
    Ok(result.files().to_vec())
}

/// Every count of one step's run grows to its whole, never past it, and never falls.
fn counts_grow_to_their_whole(reports: &[Progress], step: Step) {
    let runs: Vec<&Progress> = reports.iter().filter(|p| p.step == step).collect();
    let starts: Vec<usize> = (0..runs.len()).filter(|&i| runs[i].done == 0).collect();
    assert!(!starts.is_empty(), "{step:?}");
    for (k, &start) in starts.iter().enumerate() {
        let end = starts.get(k + 1).map_or(runs.len(), |&next| next) - 1;
        assert_eq!(runs[end].done, runs[start].whole, "{step:?}");
        assert!(runs[start..=end].windows(2).all(|w| w[0].done <= w[1].done));
    }
}

#[test]
fn a_watched_job_writes_the_same_bytes_and_reports_its_steps_in_order() {
    let (one, two) = keys();
    for mode in Mode::ALL {
        let (cover, settings) = (
            cover_for(mode),
            Settings {
                mode,
                ..Settings::default()
            },
        );
        let host = Host::new(usize::MAX);
        let watched = job(&cover, &settings, (&one, &two), Some(&host)).unwrap();
        let unwatched = job(&cover, &settings, (&one, &two), None).unwrap();
        assert_eq!(watched, unwatched, "{mode:?}");
        let steps = host.steps();
        assert_eq!(steps[0], Step::Stretch, "{mode:?}");
        assert!(steps.ends_with(&[Step::Check]), "{mode:?} {steps:?}");
        let save = steps.iter().position(|&s| s == Step::Save).unwrap();
        assert!(steps[..save].contains(&Step::Price) && steps[..save].contains(&Step::Code));
        let reports = host.reports();
        assert!(reports.iter().all(|p| (p.photo, p.photos) == (0, 1)));
        counts_grow_to_their_whole(&reports, Step::Price);
        counts_grow_to_their_whole(&reports, Step::Code);
    }
}

#[test]
fn every_cost_model_prices_to_its_whole() {
    let (one, two) = keys();
    let cover = photo(320, 240, 8);
    for cost_model in [CostModel::JMiPod, CostModel::JCrfw, CostModel::Uerd] {
        let settings = Settings {
            cost_model,
            ..Settings::default()
        };
        let host = Host::new(usize::MAX);
        job(&cover, &settings, (&one, &two), Some(&host)).unwrap();
        counts_grow_to_their_whole(&host.reports(), Step::Price);
    }
}

#[test]
fn a_job_on_several_threads_writes_the_same_bytes_and_counts_in_order() {
    let (one, two) = keys();
    let cover = photo(320, 240, 9);
    let one_thread = Settings::default();
    let threads = Settings {
        workers: 4,
        ..one_thread
    };
    // Each thread solves whole trellis segments, so the message alone gives every layer, half of
    // the record, a segment for each.
    let text = "public test text ".repeat(64);
    assert!(text.len() * 8 / 2 > (threads.workers - 1) * parameters().stc_segment_bits);
    let host = Host::new(usize::MAX);
    let watched = hide_text(&text, &cover, &threads, (&one, &two), Some(&host)).unwrap();
    assert_eq!(
        watched,
        hide_text(&text, &cover, &one_thread, (&one, &two), None).unwrap()
    );
    counts_grow_to_their_whole(&host.reports(), Step::Code);
}

#[test]
fn a_stop_at_the_start_of_every_step_returns_stopped_and_no_file() {
    let (one, two) = keys();
    for mode in Mode::ALL {
        let (cover, settings) = (
            cover_for(mode),
            Settings {
                mode,
                ..Settings::default()
            },
        );
        let full = Host::new(usize::MAX);
        job(&cover, &settings, (&one, &two), Some(&full)).unwrap();
        let last = full.checks() - 1;
        let mut points = full.stop_points();
        points.push(last);
        for stop_at in points {
            let host = Host::new(stop_at);
            assert_eq!(
                job(&cover, &settings, (&one, &two), Some(&host)),
                Err(StegoError::Stopped),
                "{mode:?} at check {stop_at} of {last}"
            );
        }
    }
}

#[test]
fn reading_counts_the_rules_it_tries_and_stops_when_asked() {
    let cover = photo(320, 240, 7);
    let nobody = password("a password that opens nothing");
    let host = Host::new(usize::MAX);
    assert!(matches!(
        reveal_monitored(&[&cover], &nobody, &host).unwrap(),
        Reading::Nothing
    ));
    assert_eq!(host.steps(), [Step::Stretch, Step::Read]);
    let read: Vec<Progress> = host
        .reports()
        .into_iter()
        .filter(|p| p.step == Step::Read)
        .collect();
    // Every rule of the standard and separate layers, the decoy's and the hidden record's.
    assert_eq!(read[0].whole, 2 * 9 + 2);
    assert_eq!(read.last().unwrap().done, read[0].whole);
    let checks = host.checks();
    for stop_at in [0, checks / 2, checks - 1] {
        assert_eq!(
            reveal_monitored(&[&cover], &nobody, &Host::new(stop_at)).err(),
            Some(StegoError::Stopped),
            "at check {stop_at} of {checks}"
        );
    }
}

#[test]
fn reading_behind_a_decoy_stops_when_asked() {
    let (one, two) = keys();
    let settings = Settings {
        mode: Mode::Nested,
        ..Settings::default()
    };
    let cover = cover_for(Mode::Nested);
    let file = job(&cover, &settings, (&one, &two), None)
        .unwrap()
        .remove(0);
    let written = Cover::new(file).unwrap();
    let host = Host::new(usize::MAX);
    assert!(matches!(
        reveal_behind_monitored(&[&written], &two, &one, &host).unwrap(),
        Reading::Complete(_)
    ));
    let checks = host.checks();
    for stop_at in [0, checks / 2, checks - 1] {
        assert_eq!(
            reveal_behind_monitored(&[&written], &two, &one, &Host::new(stop_at)).err(),
            Some(StegoError::Stopped),
            "at check {stop_at} of {checks}"
        );
    }
}

#[test]
fn adding_a_photo_writes_the_same_file_watched_and_stops_when_asked() {
    let key = password("progress test password");
    let covers: Vec<Cover> = [21, 22, 23].map(|seed| photo(320, 240, seed)).into();
    let refs: Vec<&Cover> = covers.iter().collect();
    let content = Content::text("two of three, then four").unwrap();
    let settings = Settings {
        needed: Some(2),
        ..Settings::default()
    };
    let secret = Secret {
        content: &content,
        password: &key,
    };
    let result = hide(&refs, &settings, secret, None, &mut TestRandom(21)).unwrap();
    let set: Vec<Cover> = result
        .files()
        .iter()
        .map(|f| Cover::new(f.clone()).unwrap())
        .collect();
    let photos: Vec<&Cover> = set.iter().collect();
    let fresh = photo(320, 240, 24);
    let addition = Addition {
        photos: &photos,
        photo: &fresh,
        password: &key,
        behind: None,
        place: Place::Next,
    };
    let plain = extend(&addition, &Settings::default(), &mut TestRandom(24)).unwrap();
    let host = Host::new(usize::MAX);
    let watched =
        extend_monitored(&addition, &Settings::default(), &mut TestRandom(24), &host).unwrap();
    assert_eq!(watched.into_file(), plain.into_file());
    let checks = host.checks();
    for stop_at in [0, checks / 2, checks - 1] {
        let stopped = extend_monitored(
            &addition,
            &Settings::default(),
            &mut TestRandom(24),
            &Host::new(stop_at),
        );
        assert_eq!(
            stopped.err(),
            Some(StegoError::Stopped),
            "at check {stop_at} of {checks}"
        );
    }
}
