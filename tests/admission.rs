//! What a photo is taken for under given settings: the room, the notices, writing and growing a
//! set refuse the same requests, before any password is stretched.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/photos.rs"]
mod photos;

use photos::{TestRandom, optimized, password, photo};
use std::sync::Mutex;
use stego_core::{
    Addition, Content, CostModel, Cover, Mode, Monitor, Password, Place, Progress, Secret,
    Settings, SiteRule, StegoError, Step, Tuning, extend_monitored, fit, hide, hide_monitored,
};

/// The steps a job reported.
#[derive(Default)]
struct Steps(Mutex<Vec<Step>>);

impl Monitor for Steps {
    fn progress(&self, at: Progress) {
        self.0.lock().unwrap().push(at.step);
    }

    fn stopped(&self) -> bool {
        false
    }
}

impl Steps {
    fn any(&self) -> bool {
        !self.0.lock().unwrap().is_empty()
    }
}

/// The error of hiding one word in `cover`, and whether the job had begun a step.
fn hidden(cover: &Cover, settings: &Settings) -> (Option<StegoError>, bool) {
    let steps = Steps::default();
    let secret = Secret {
        content: &Content::text("x").unwrap(),
        password: &password("admission test password"),
    };
    let job = hide_monitored(&[cover], settings, secret, None, &mut TestRandom(1), &steps);
    (job.err(), steps.any())
}

/// The error of adding `fresh` to the set of `photos`, and the steps the job reported.
fn grown(
    photos: &[Cover],
    fresh: &Cover,
    key: &Password,
    settings: &Settings,
) -> (Option<StegoError>, Vec<Step>) {
    let steps = Steps::default();
    let refs: Vec<&Cover> = photos.iter().collect();
    let addition = Addition {
        photos: &refs,
        photo: fresh,
        password: key,
        behind: None,
        place: Place::Next,
    };
    let job = extend_monitored(&addition, settings, &mut TestRandom(2), &steps);
    (job.err(), steps.0.into_inner().unwrap())
}

/// Two photos, both needed, that hold one word in `mode`.
fn set(mode: Mode, key: &Password) -> Vec<Cover> {
    let covers = [photo(320, 240, 21), photo(320, 240, 22)];
    let refs: Vec<&Cover> = covers.iter().collect();
    let settings = Settings {
        mode,
        needed: Some(2),
        ..Settings::default()
    };
    let secret = Secret {
        content: &Content::text("x").unwrap(),
        password: key,
    };
    let result = hide(&refs, &settings, secret, None, &mut TestRandom(3)).unwrap();
    let files = result.files().iter();
    files.map(|f| Cover::new(f.clone()).unwrap()).collect()
}

/// Settings made by hand that a profile of the same words would refuse.
#[test]
fn a_sigma_under_another_model_is_refused_by_the_room_and_before_any_work() {
    let cover = photo(320, 240, 20);
    let one = Content::text("x").unwrap();
    let of = |cost_model, tuning| Settings {
        cost_model,
        tuning: Tuning::parse(tuning).unwrap(),
        ..Settings::default()
    };
    let refused = Some(StegoError::Tuning);
    for model in [CostModel::Uerd, CostModel::JMiPod, CostModel::JCrfw] {
        let wrong = of(model, "sigma=-8");
        let text = format!("standard/frozen1/{},sigma=-8", model.short_name());
        assert_eq!(Settings::from_profile(&text).err(), refused);
        assert_eq!(fit(&[&cover], &wrong, &one, None).err(), refused);
        assert_eq!(cover.capacity(&wrong).max_bytes, 0);
        assert_eq!(cover.notices(&wrong), []);
        assert_eq!(hidden(&cover, &wrong), (refused, false));
        let key = password("a set's public password");
        let photos = [photo(320, 240, 23)];
        assert_eq!(grown(&photos, &cover, &key, &wrong), (refused, vec![]));
        // The published constant changes nothing, so any model takes it.
        let published = of(model, "sigma=-6");
        assert!(fit(&[&cover], &published, &one, None).is_ok());
        assert!(!cover.notices(&published).is_empty());
    }
    let right = of(CostModel::JUniward, "sigma=-8");
    assert!(fit(&[&cover], &right, &one, None).unwrap().secret.fits());
    assert_eq!(hidden(&cover, &right).0, None);
}

/// The table made for the photo's own symbols lacks codes that a rule moving zeros needs.
#[test]
fn a_table_that_lacks_a_rule_s_codes_ends_the_room_the_notices_and_the_job_alike() {
    let cover = optimized(320, 240, 11);
    let one = Content::text("x").unwrap();
    let under = |site_rule| Settings {
        site_rule,
        ..Settings::default()
    };
    let refused = Some(StegoError::HuffmanTable);
    let full = under(SiteRule::Full);
    assert_eq!(fit(&[&cover], &full, &one, None).err(), refused);
    assert_eq!(cover.capacity(&full).max_bytes, 0);
    assert_eq!(cover.notices(&full), []);
    assert_eq!(hidden(&cover, &full), (refused, false));
    // The same photo under a rule that keeps zeros, and in the mode that never moves them.
    let decoy = Settings {
        mode: Mode::Decoy,
        ..full
    };
    for settings in [under(SiteRule::Frozen1), decoy] {
        assert!(cover.capacity(&settings).max_bytes > 0);
        assert!(!cover.notices(&settings).is_empty());
        assert_eq!(hidden(&cover, &settings).0, None);
    }
    // A progressive photo gets new tables with every change.
    let progressive = Cover::new(include_bytes!("data/progressive.jpg").to_vec()).unwrap();
    assert!(!progressive.notices(&full).is_empty());
    assert!(fit(&[&progressive], &full, &one, None).is_ok());
}

/// The set's own mode decides the rule its new photo is written under, so the photo's table is
/// judged after the set is read, by that mode and never by the caller's.
#[test]
fn a_new_photo_s_table_is_judged_by_the_mode_of_its_set() {
    let key = password("a set's public password");
    let fresh = optimized(320, 240, 24);
    let full = |mode| Settings {
        mode,
        site_rule: SiteRule::Full,
        ..Settings::default()
    };
    let standard = set(Mode::Standard, &key);
    for named in [Mode::Standard, Mode::Decoy] {
        let (error, steps) = grown(&standard, &fresh, &key, &full(named));
        assert_eq!(error, Some(StegoError::HuffmanTable), "{named:?}");
        // The set was read, the new photo's key was not made.
        assert!(
            steps
                .iter()
                .all(|&s| matches!(s, Step::Stretch | Step::Read))
        );
        assert_eq!(steps.last(), Some(&Step::Read), "{named:?}");
    }
    let decoys = set(Mode::Decoy, &key);
    for named in [Mode::Standard, Mode::Decoy] {
        let (error, _) = grown(&decoys, &fresh, &key, &full(named));
        assert_eq!(error, None, "{named:?}");
    }
}
