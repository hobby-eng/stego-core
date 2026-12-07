//! Writing without shift (`Settings::length`) and the notices of a written photo: a record that
//! keeps the file's length reads back in every mode and layout, and the report tells the person
//! what to do in each handling.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/photos.rs"]
mod photos;

use jpeg_encoder::SamplingFactor;
use photos::{TestRandom, password, photo, styled};
use stego_core::{
    Content, Cover, Handling, Length, Mode, Notice, Reading, Secret, Settings, hide, reveal,
};

/// Hides a message in `cover` under `settings` (with a decoy in a mode that has one), reads it
/// back, and returns the new photo with its report's notices and chroma changes.
fn written(cover: &Cover, settings: &Settings) -> (Cover, Vec<Notice>, usize) {
    let (key, other) = (
        password("length test password"),
        password("length decoy password"),
    );
    let secret = Content::text("a short secret").unwrap();
    let decoy = Content::text(&"shopping list: milk, bread, eggs. ".repeat(20)).unwrap();
    // Every mode but the standard one has a decoy, which opens with its own password alone.
    let with_decoy = settings.mode != Mode::Standard;
    let result = hide(
        &[cover],
        settings,
        Secret {
            content: &secret,
            password: &key,
        },
        with_decoy.then_some(Secret {
            content: &decoy,
            password: &other,
        }),
        &mut TestRandom(7),
    )
    .unwrap();
    let new = Cover::new(result.files()[0].clone()).unwrap();
    let (password, expected) = if with_decoy {
        (&other, &decoy)
    } else {
        (&key, &secret)
    };
    let found = match reveal(&[&new], password).unwrap() {
        Reading::Complete(found) => Some(found.content().bytes().to_vec()),
        _ => None,
    };
    assert_eq!(
        found.as_deref(),
        Some(expected.bytes()),
        "the record reads back"
    );
    let file = &result.report().files[0];
    (new, file.notices.clone(), file.chroma_changes)
}

#[test]
fn a_record_that_keeps_the_length_reads_back_in_every_mode_and_layout() {
    let layouts = [
        photo(800, 600, 3),
        styled(800, 600, 4, SamplingFactor::F_2_2, 0),
        styled(800, 600, 5, SamplingFactor::F_2_2, 3),
    ];
    for cover in &layouts {
        for mode in [Mode::Standard, Mode::Decoy, Mode::Nested, Mode::Separate] {
            let settings = Settings {
                mode,
                length: Length::Always,
                ..Settings::default()
            };
            let (new, notices, _) = written(cover, &settings);
            assert_eq!(new.bytes().len(), cover.bytes().len(), "{mode:?}");
            assert_eq!(notices, [Notice::KeepOriginalPrivate, Notice::SameLength]);
            assert_eq!(notices, cover.notices(&settings));
        }
    }
}

#[test]
fn the_default_lets_an_ordinary_photo_take_a_new_length_and_says_so() {
    let cover = photo(320, 240, 6);
    let settings = Settings::default();
    let (new, notices, moved) = written(&cover, &settings);
    assert_ne!(new.bytes().len(), cover.bytes().len());
    assert_eq!(moved, 0, "no chroma moves without a kept length");
    assert_eq!(notices, [Notice::KeepOriginalPrivate, Notice::NewLength]);
    assert_eq!(notices, cover.notices(&settings));
    let shown = |handling: Handling| -> Vec<Notice> {
        notices
            .iter()
            .copied()
            .filter(|&n| handling.shows(n))
            .collect()
    };
    assert_eq!(shown(Handling::Simple), [Notice::KeepOriginalPrivate]);
    assert_eq!(shown(Handling::Advanced), notices);
}
