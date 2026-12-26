//! The text of a profile, `MODE/RULE/MODEL[,KEY=VALUE…]`, against a table written from the
//! description (docs/TECHNICAL.md, "Site rules" and "Cost tuning", and docs/API.md on
//! `Settings::from_profile`, `Tuning::parse`, `Rate::parse` and `Length`), never from what the
//! crate answers: the settings each accepted text means and the text they are written back as,
//! and the error of each refused one.

#![cfg(feature = "jpeg")]

use stego_core::{CostModel, Length, Mode, Settings, SiteRule, StegoError};

const MODES: [(&str, Mode); 4] = [
    ("standard", Mode::Standard),
    ("decoy", Mode::Decoy),
    ("nested", Mode::Nested),
    ("separate", Mode::Separate),
];
const RULES: [(&str, SiteRule); 9] = [
    ("frozen1", SiteRule::Frozen1),
    ("grow1", SiteRule::Grow1),
    ("keep2", SiteRule::Keep2),
    ("full", SiteRule::Full),
    ("hfz6", SiteRule::Hfz6),
    ("hfz8", SiteRule::Hfz8),
    ("hfz10", SiteRule::Hfz10),
    ("shrink1", SiteRule::Shrink1),
    ("ones10", SiteRule::Ones10),
];
const MODELS: [(&str, CostModel); 4] = [
    ("juniward", CostModel::JUniward),
    ("jmipod", CostModel::JMiPod),
    ("jcrfw", CostModel::JCrfw),
    ("uerd", CostModel::Uerd),
];

/// Keys after `standard/frozen1/juniward`, what they are written back as, the rate in
/// thousandths and the length. The rate is
/// 0.05 and the length `auto` where a text names none, and neither is then written back.
const ACCEPTED: [(&str, &str, u16, Length); 34] = [
    ("", "", 50, Length::WhenNeeded),
    // An empty field says nothing.
    (",", "", 50, Length::WhenNeeded),
    (",,,", "", 50, Length::WhenNeeded),
    (",loop=2,", ",loop=2", 50, Length::WhenNeeded),
    // Every key at its lowest and its highest, and at the value that changes nothing.
    (",mul0=0.001", ",mul0=0.001", 50, Length::WhenNeeded),
    (",mul0=1000", ",mul0=1000", 50, Length::WhenNeeded),
    (",mul0=1", "", 50, Length::WhenNeeded),
    (",mul12=0.001", ",mul12=0.001", 50, Length::WhenNeeded),
    (",mul12=1000", ",mul12=1000", 50, Length::WhenNeeded),
    (",mul12=1", "", 50, Length::WhenNeeded),
    (",mul21=0.001", ",mul21=0.001", 50, Length::WhenNeeded),
    (",mul21=1000", ",mul21=1000", 50, Length::WhenNeeded),
    (",mul21=1", "", 50, Length::WhenNeeded),
    (",comp=0", "", 50, Length::WhenNeeded),
    (",comp=0.001", ",comp=0.001", 50, Length::WhenNeeded),
    (",comp=1000", ",comp=1000", 50, Length::WhenNeeded),
    (",loop=0", "", 50, Length::WhenNeeded),
    (",loop=32", ",loop=32", 50, Length::WhenNeeded),
    (",sigma=-12", ",sigma=-12", 50, Length::WhenNeeded),
    (",sigma=-2", ",sigma=-2", 50, Length::WhenNeeded),
    (",sigma=-6", "", 50, Length::WhenNeeded),
    (",rate=0.001", ",rate=0.001", 1, Length::WhenNeeded),
    (",rate=1", ",rate=1", 1000, Length::WhenNeeded),
    (",rate=0.05", "", 50, Length::WhenNeeded),
    (",length=plain", ",length=plain", 50, Length::Plain),
    (",length=strict", ",length=strict", 50, Length::Strict),
    (",length=always", ",length=always", 50, Length::Always),
    (",length=auto", "", 50, Length::WhenNeeded),
    (",length=free", ",length=free", 50, Length::Free),
    // A decimal is written back in its shortest form.
    (",mul0=1.500", ",mul0=1.5", 50, Length::WhenNeeded),
    (",mul0=1.000", "", 50, Length::WhenNeeded),
    (",rate=0.120", ",rate=0.12", 120, Length::WhenNeeded),
    // Any order reads; the tuning comes first and in the order of its keys, then rate, length.
    (
        ",length=free,rate=0.1,sigma=-8,loop=3,comp=2,mul21=5,mul12=4,mul0=3",
        ",mul0=3,mul12=4,mul21=5,comp=2,loop=3,sigma=-8,rate=0.1,length=free",
        100,
        Length::Free,
    ),
    (
        ",rate=0.05,mul12=1,length=auto,loop=1",
        ",loop=1",
        50,
        Length::WhenNeeded,
    ),
];

/// Refused texts, by the rule each breaks.
const REFUSED: [(&str, StegoError); 53] = [
    // The form: three names between slashes.
    ("", StegoError::Profile),
    ("standard", StegoError::Profile),
    ("standard/frozen1", StegoError::Profile),
    ("standard/frozen1/", StegoError::Profile),
    ("/frozen1/juniward", StegoError::Profile),
    ("standard//juniward", StegoError::Profile),
    ("standard/frozen1/juniward/", StegoError::Profile),
    ("standard/frozen1/juniward/loop=2", StegoError::Profile),
    ("standard,frozen1,juniward", StegoError::Profile),
    // The names, letter for letter.
    ("Standard/frozen1/juniward", StegoError::Profile),
    ("standard/Frozen1/juniward", StegoError::Profile),
    ("standard/frozen1/J-UNIWARD", StegoError::Profile),
    (" standard/frozen1/juniward", StegoError::Profile),
    ("standard/frozen1/juniward ", StegoError::Profile),
    ("standard/hfz7/juniward", StegoError::Profile),
    ("standard/frozen1/mipod", StegoError::Profile),
    // The length's names, one of them, once.
    ("standard/frozen1/juniward,length", StegoError::Profile),
    ("standard/frozen1/juniward,length=", StegoError::Profile),
    ("standard/frozen1/juniward,length=Free", StegoError::Profile),
    (
        "standard/frozen1/juniward,length=free,length=free",
        StegoError::Profile,
    ),
    // The rate: a decimal from 0.001 to 1 with at most three digits after the point, once.
    ("standard/frozen1/juniward,rate", StegoError::Rate),
    ("standard/frozen1/juniward,rate=", StegoError::Rate),
    ("standard/frozen1/juniward,rate=0", StegoError::Rate),
    ("standard/frozen1/juniward,rate=0.000", StegoError::Rate),
    ("standard/frozen1/juniward,rate=0.0009", StegoError::Rate),
    ("standard/frozen1/juniward,rate=1.001", StegoError::Rate),
    ("standard/frozen1/juniward,rate=-0.1", StegoError::Rate),
    ("standard/frozen1/juniward,rate=5e-2", StegoError::Rate),
    ("standard/frozen1/juniward,rate=0,05", StegoError::Rate),
    (
        "standard/frozen1/juniward,rate=0.1,rate=0.1",
        StegoError::Rate,
    ),
    // The tuning: known keys, once, in their ranges.
    ("standard/frozen1/juniward,mul0", StegoError::Tuning),
    ("standard/frozen1/juniward,mul0=", StegoError::Tuning),
    ("standard/frozen1/juniward,mul0=0", StegoError::Tuning),
    (
        "standard/frozen1/juniward,mul0=1000.001",
        StegoError::Tuning,
    ),
    ("standard/frozen1/juniward,mul0=1.0001", StegoError::Tuning),
    ("standard/frozen1/juniward,mul12=0", StegoError::Tuning),
    (
        "standard/frozen1/juniward,mul12=1000.001",
        StegoError::Tuning,
    ),
    ("standard/frozen1/juniward,mul21=0", StegoError::Tuning),
    (
        "standard/frozen1/juniward,mul21=1000.001",
        StegoError::Tuning,
    ),
    ("standard/frozen1/juniward,comp=-1", StegoError::Tuning),
    (
        "standard/frozen1/juniward,comp=1000.001",
        StegoError::Tuning,
    ),
    ("standard/frozen1/juniward,loop=33", StegoError::Tuning),
    ("standard/frozen1/juniward,loop=1.5", StegoError::Tuning),
    ("standard/frozen1/juniward,sigma=-13", StegoError::Tuning),
    ("standard/frozen1/juniward,sigma=-1", StegoError::Tuning),
    ("standard/frozen1/juniward,MUL0=2", StegoError::Tuning),
    ("standard/frozen1/juniward, mul0=2", StegoError::Tuning),
    ("standard/frozen1/juniward,=2", StegoError::Tuning),
    (
        "standard/frozen1/juniward,mul0=2,mul0=2",
        StegoError::Tuning,
    ),
    // A job's own fields are no part of a method.
    ("standard/frozen1/juniward,needed=2", StegoError::Tuning),
    ("standard/frozen1/juniward,workers=2", StegoError::Tuning),
    // σ is J-UNIWARD's, whatever the mode.
    ("separate/frozen1/uerd,sigma=-8", StegoError::Tuning),
    ("decoy/grow1/jmipod,sigma=-2", StegoError::Tuning),
];

#[test]
fn every_mode_rule_and_model_goes_together_but_the_decoy_mode_takes_grow1_alone() {
    let mut read = 0;
    for (mode_name, mode) in MODES {
        for (rule_name, rule) in RULES {
            for (model_name, model) in MODELS {
                let text = format!("{mode_name}/{rule_name}/{model_name}");
                let settings = Settings::from_profile(&text);
                if mode == Mode::Decoy && rule != SiteRule::Grow1 {
                    assert_eq!(settings.err(), Some(StegoError::Profile), "{text}");
                    continue;
                }
                let settings = settings.unwrap();
                assert_eq!(
                    (settings.mode, settings.site_rule, settings.cost_model),
                    (mode, rule, model)
                );
                assert_eq!((settings.needed, settings.workers), (None, 1), "{text}");
                assert_eq!(settings.profile(), text);
                read += 1;
            }
        }
    }
    // Three modes under nine rules and one under one, each with four models.
    assert_eq!(read, (3 * 9 + 1) * 4);
}

#[test]
fn each_accepted_text_means_its_row_and_is_written_back_in_one_form() {
    for (keys, written, rate, length) in ACCEPTED {
        let text = format!("standard/frozen1/juniward{keys}");
        let settings = Settings::from_profile(&text).unwrap();
        assert_eq!(settings.rate.thousandths(), rate, "{text}");
        assert_eq!(settings.length, length, "{text}");
        let expected = format!("standard/frozen1/juniward{written}");
        assert_eq!(settings.profile(), expected, "{text}");
        assert_eq!(Settings::from_profile(&expected).unwrap(), settings);
        // A text that comes back without keys is the default choice itself.
        assert_eq!(
            settings == Settings::default(),
            written.is_empty(),
            "{text}"
        );
    }
    // The published σ changes nothing, so every model takes it.
    for (model, _) in MODELS {
        let text = format!("nested/full/{model},sigma=-6");
        let plain = format!("nested/full/{model}");
        assert_eq!(Settings::from_profile(&text).unwrap().profile(), plain);
    }
}

#[test]
fn each_refused_text_gives_the_error_of_the_rule_it_breaks() {
    for (text, error) in REFUSED {
        assert_eq!(Settings::from_profile(text).err(), Some(error), "{text:?}");
    }
}
