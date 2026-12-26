//! The measurements' entry points (feature `research`): every mode writes a real file at the
//! planned rate that reads back with the real reader, and the statistics agree with the file.

#![cfg(feature = "research")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/photos.rs"]
mod photos;

use photos::{photo, photo_bytes};
use stego_core::research::{CodeBench, Plan, WHOLE_LAYER, read_back, selection_channel, write};
use stego_core::{
    Content, CostModel, Cover, Length, Mode, Settings, SiteRule, StegoError, Tuning, fit,
};

fn plan(mode: Mode, rule: SiteRule, rate: f64, share: f64) -> Plan {
    Plan {
        settings: Settings {
            mode,
            site_rule: rule,
            tuning: Tuning::parse("loop=2").unwrap(),
            ..Settings::default()
        },
        rate,
        share,
        seed: 11,
    }
}

#[test]
fn every_mode_writes_a_file_that_reads_back_at_no_less_than_its_rate() {
    let cover = photo(480, 352, 21);
    for (mode, share) in [
        (Mode::Standard, 0.0),
        (Mode::Decoy, 0.0),
        (Mode::Decoy, 0.1),
        (Mode::Nested, 0.0),
        (Mode::Nested, 0.25),
        (Mode::Separate, 0.0),
        (Mode::Separate, 0.25),
    ] {
        let plan = plan(mode, SiteRule::Grow1, 0.1, share);
        let measured = write(&cover, &plan).unwrap();
        assert!(measured.read_back, "{mode:?} {share}");
        let new = Cover::new(measured.file.clone()).unwrap();
        let reads = |secret, decoy| read_back(&new, &plan, secret, decoy).unwrap();
        let (secret, decoy) = (measured.secret_bytes, measured.decoy_bytes);
        assert!(reads(secret, decoy), "{mode:?} {share}");
        // A size of 0, or a message of the two left out, is never read back.
        assert!(!reads(0, None) && !reads(secret, Some(0)), "{mode:?}");
        if share > 0.0 {
            assert!(!reads(secret, None) && !reads(0, decoy), "{mode:?}");
        }
        let bits: usize = measured.records.iter().map(|r| r.bits).sum();
        assert!(
            bits as f64 >= 0.1 * measured.nonzero_ac as f64 * 0.99,
            "{mode:?}"
        );
        // The change list is the difference of the files, and the records counted the same.
        let counted: usize = measured.records.iter().map(|r| r.changes).sum();
        assert_eq!(measured.changes.len(), counted, "{mode:?}");
        assert_eq!(new.info().width, cover.info().width);
    }
}

#[test]
fn the_standard_mode_reads_its_one_message_whatever_the_share() {
    let cover = photo(480, 352, 21);
    let plan = plan(Mode::Standard, SiteRule::Grow1, 0.1, 0.25);
    let measured = write(&cover, &plan).unwrap();
    assert!(measured.read_back);
    assert_eq!(measured.decoy_bytes, None);
    let new = Cover::new(measured.file).unwrap();
    assert_eq!(
        read_back(&new, &plan, measured.secret_bytes, None),
        Ok(true)
    );
}

/// A plan is for one photo, which no threshold can be asked of, as hiding in one photo refuses it.
#[test]
fn a_plan_with_a_threshold_is_refused() {
    let cover = photo(480, 352, 21);
    let with = |mode, needed| {
        let mut plan = plan(mode, SiteRule::Grow1, 0.1, 0.0);
        plan.settings.needed = needed;
        plan
    };
    for (needed, error) in [
        (None, None),
        (Some(1), Some(StegoError::Threshold)),
        (Some(2), Some(StegoError::Threshold)),
    ] {
        let plan = with(Mode::Standard, needed);
        assert_eq!(write(&cover, &plan).err(), error);
        assert_eq!(CodeBench::new(&cover, &plan).err(), error);
        assert_eq!(selection_channel(&cover, &plan.settings, 0.1).err(), error);
        let text = Content::text("x").unwrap();
        assert_eq!(fit(&[&cover], &plan.settings, &text, None).err(), error);
    }
    // A mode the bench has no code for is named first.
    assert_eq!(
        CodeBench::new(&cover, &with(Mode::Nested, Some(2))).err(),
        Some(StegoError::Profile)
    );
}

#[test]
fn a_decoy_changes_the_same_coefficients_with_a_secret_behind_it_or_without() {
    // A measurement compares these two files to check that the secret leaves no trace of its own:
    // the program writes the decoy alike in both, so only the free changes' directions may differ.
    let cover = photo(480, 352, 26);
    let alone = write(&cover, &plan(Mode::Decoy, SiteRule::Grow1, 0.1, 0.0)).unwrap();
    let behind = write(&cover, &plan(Mode::Decoy, SiteRule::Grow1, 0.1, 0.1)).unwrap();
    assert!(alone.read_back && behind.read_back);
    assert_eq!(
        (alone.secret_bytes, alone.decoy_bytes),
        (0, behind.decoy_bytes)
    );
    assert!(behind.secret_bytes > 0);
    let sites = |m: &stego_core::research::Measurement| {
        m.changes
            .iter()
            .map(|&(r, c, p, _)| (r, c, p))
            .collect::<Vec<_>>()
    };
    assert_eq!(sites(&alone), sites(&behind));
    assert_ne!(
        alone.changes, behind.changes,
        "the secret sets no direction"
    );
}

#[test]
fn the_same_plan_makes_the_same_file() {
    let cover = photo(320, 240, 22);
    let plan = plan(Mode::Standard, SiteRule::Shrink1, 0.05, 0.0);
    assert_eq!(
        write(&cover, &plan).unwrap().file,
        write(&cover, &plan).unwrap().file
    );
    let other = Plan { seed: 12, ..plan };
    assert_ne!(
        write(&cover, &plan).unwrap().file,
        write(&cover, &other).unwrap().file
    );
}

#[test]
fn the_selection_channel_covers_the_full_blocks_and_expects_the_record_s_changes() {
    let cover = photo(320, 240, 23);
    let settings = Settings {
        site_rule: SiteRule::Full,
        ..Settings::default()
    };
    let beta = selection_channel(&cover, &settings, 0.05).unwrap();
    assert_eq!(beta.len(), (320 / 8) * (240 / 8) * 64);
    assert!(beta.iter().all(|&p| (0.0..=1.0).contains(&p)));
    let expected: f64 = beta.iter().map(|&p| f64::from(p)).sum();
    let measured = write(
        &cover,
        &Plan {
            settings,
            rate: 0.05,
            share: 0.0,
            seed: 3,
        },
    )
    .unwrap();
    let simulated = measured.records[0].expected_changes;
    assert!(
        (expected - simulated).abs() < 0.2 * simulated,
        "{expected} vs {simulated}"
    );
}

#[test]
fn the_separate_mode_keeps_each_block_s_share_of_ones_over_both_records() {
    use stego_core::research::coefficients;
    let cover = photo(640, 480, 24);
    let before = coefficients(&cover);
    for rule in [SiteRule::Shrink1, SiteRule::Ones10] {
        let measured = write(&cover, &plan(Mode::Separate, rule, 0.05, 0.2)).unwrap();
        assert!(measured.read_back, "{rule:?}");
        let after = coefficients(&Cover::new(measured.file.clone()).unwrap());
        for (block, (old, new)) in before.chunks(64).zip(after.chunks(64)).enumerate() {
            let ones = old[1..].iter().filter(|q| q.abs() == 1).count();
            let moved = (1..64)
                .filter(|&i| old[i].abs() == 1 && new[i] != old[i])
                .count();
            let to_zero = (1..64)
                .filter(|&i| old[i].abs() == 1 && new[i] == 0)
                .count();
            assert!(
                new[1..]
                    .iter()
                    .zip(&old[1..])
                    .all(|(n, o)| *o != 0 || *n == 0),
                "{rule:?} {block}"
            );
            match rule {
                SiteRule::Shrink1 => assert!(to_zero <= 1, "{block}: {to_zero}"),
                _ => assert!(moved <= ones / 10, "{block}: {moved} of {ones}"),
            }
        }
    }
}

#[test]
fn no_selection_map_is_given_for_a_tuning_the_model_has_no_use_for() {
    let cover = photo(480, 352, 5);
    let map = |cost_model| {
        let settings = Settings {
            cost_model,
            tuning: Tuning::parse("sigma=-4").unwrap(),
            ..Settings::default()
        };
        selection_channel(&cover, &settings, 0.05).err()
    };
    assert_eq!(map(CostModel::JUniward), None);
    assert_eq!(map(CostModel::JMiPod), Some(StegoError::Tuning));
}

/// Unknown data after the image keeps the plainest and the strict setting from writing.
#[test]
fn no_selection_map_is_given_for_a_photo_the_writer_refuses() {
    let bytes = [&photo_bytes(480, 352, 5, 0)[..], b"unknown data"].concat();
    let cover = Cover::new(bytes).unwrap();
    for (length, error) in [
        (Length::Plain, Some(StegoError::NotPlain)),
        (Length::Strict, Some(StegoError::TrailingData)),
        (Length::Always, None),
    ] {
        let mut plan = plan(Mode::Standard, SiteRule::Grow1, 0.05, 0.0);
        plan.settings.length = length;
        assert_eq!(write(&cover, &plan).err(), error, "{}", length.name());
        let map = selection_channel(&cover, &plan.settings, 0.05).err();
        assert_eq!(map, error, "{}", length.name());
    }
}

#[test]
fn no_selection_map_is_given_for_a_rate_the_writer_refuses() {
    let cover = photo(320, 240, 25);
    // Under frozen1 only coefficients of magnitude 2 and more move: half a bit per non-zero
    // coefficient is past what they carry.
    assert_eq!(
        selection_channel(&cover, &Settings::default(), 0.5).err(),
        Some(StegoError::MessageLong)
    );
}

#[test]
fn a_record_coded_again_by_the_product_s_code_is_the_written_one_and_by_another_is_not() {
    let cover = photo(480, 352, 27);
    for mode in [Mode::Standard, Mode::Decoy] {
        let mut plan = plan(mode, SiteRule::Grow1, 0.1, 0.0);
        plan.settings.tuning = Tuning::default();
        let bench = CodeBench::new(&cover, &plan).unwrap();
        let (changes, bound) = bench.expected();
        let product = bench.run(10, 1024, 1).unwrap();
        assert!(product.read_back && product.as_written, "{mode:?}");
        // The writer's own report of the same record: without tuning the coder's prices are the
        // model's, so every figure agrees.
        let record = write(&cover, &plan).unwrap().records.remove(0);
        assert_eq!(product.changes, record.changes, "{mode:?}");
        for (ours, reported) in [
            (product.distortion, record.distortion),
            (bench.lambda(), record.lambda),
            (changes, record.expected_changes),
            (bound, record.expected_distortion),
        ] {
            assert!(
                (ours / reported - 1.0).abs() < 1e-9,
                "{mode:?} {ours} {reported}"
            );
        }
        // Each layer is longer than one segment, so a code that cuts it elsewhere writes another
        // file, which its own reader reads.
        assert!(bench.bits() > 2 * 1024, "{mode:?}");
        for (height, segment) in [(10, 128), (10, WHOLE_LAYER), (11, 1024)] {
            let other = bench.run(height, segment, 1).unwrap();
            assert!(
                other.read_back && !other.as_written,
                "{mode:?} {height}/{segment}"
            );
            let loss = other.distortion / bound - 1.0;
            assert!(
                (0.0..0.35).contains(&loss),
                "{mode:?} {height}/{segment}: {loss}"
            );
        }
    }
}

#[test]
fn a_record_is_coded_again_only_alone_and_by_a_code_in_range() {
    let cover = photo(480, 352, 28);
    for (mode, share) in [
        (Mode::Nested, 0.0),
        (Mode::Separate, 0.0),
        (Mode::Decoy, 0.1),
    ] {
        let refused = CodeBench::new(&cover, &plan(mode, SiteRule::Grow1, 0.1, share));
        assert!(matches!(refused, Err(StegoError::Profile)), "{mode:?}");
    }
    let bench = CodeBench::new(&cover, &plan(Mode::Standard, SiteRule::Grow1, 0.1, 0.0)).unwrap();
    for (height, segment) in [(0, 1024), (17, 1024), (10, 0)] {
        assert!(matches!(
            bench.run(height, segment, 1),
            Err(StegoError::Tuning)
        ));
    }
}
