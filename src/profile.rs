//! A whole choice of method as one line of text, the profiles the detectability measurements
//! test, and the planned rate α.

use crate::StegoError;
use crate::mode::{CostModel, Length, Mode, Settings};
use crate::sites::SiteRule;
use crate::tuning::{Tuning, decimal, factor};
use std::fmt;

/// The planned rate α: record bits per non-zero AC coefficient, kept in thousandths so that
/// settings compare exactly; from 0.001 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rate(u16);

impl Rate {
    /// What the room recommends, 0.05: provisional, until the detectability measurements name
    /// the largest rate that trained detectors cannot tell from clean photos.
    pub const RECOMMENDED: Self = Self(50);
    /// The lowest rate, 0.001.
    pub const MIN: Self = Self(1);
    /// The highest rate, 1.
    pub const MAX: Self = Self(1000);

    /// A rate of `thousandths` / 1000; fails with [`StegoError::Rate`] outside 1 to 1000.
    pub const fn from_thousandths(thousandths: u16) -> Result<Self, StegoError> {
        if thousandths >= Self::MIN.0 && thousandths <= Self::MAX.0 {
            Ok(Self(thousandths))
        } else {
            Err(StegoError::Rate)
        }
    }

    /// A rate from its decimal text, such as `0.05`, with at most three digits after the point.
    /// Fails with [`StegoError::Rate`] for text that is no such number or a rate outside
    /// [`Rate::MIN`]..=[`Rate::MAX`].
    pub fn parse(text: &str) -> Result<Self, StegoError> {
        let value = factor(text, false).map_err(|_| StegoError::Rate)?;
        Self::from_thousandths(u16::try_from(value).map_err(|_| StegoError::Rate)?)
    }

    /// The rate in thousandths.
    #[must_use]
    pub const fn thousandths(self) -> u16 {
        self.0
    }

    /// The rate in bits per non-zero AC coefficient.
    #[must_use]
    pub const fn bits(self) -> f64 {
        self.0 as f64 / 1000.0
    }

    /// The whole record bits that `nonzero_ac` coefficients carry at this rate, counted in whole
    /// numbers: a product that a decimal fraction rounds just below a size class would lose it.
    pub(crate) const fn record_bits(self, nonzero_ac: usize) -> usize {
        // A rate is at most 1, so the result is at most `nonzero_ac`.
        (nonzero_ac as u128 * self.0 as u128 / 1000) as usize
    }
}

impl Default for Rate {
    fn default() -> Self {
        Self::RECOMMENDED
    }
}

impl fmt::Display for Rate {
    /// The decimal text [`Rate::parse`] reads, such as `0.05`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&decimal(u32::from(self.0)))
    }
}

impl Settings {
    /// The profiles the detectability measurements test, in [`Settings::profile`]'s text and the
    /// default first: every site rule under J-UNIWARD, every cost model, the tunings screened,
    /// and every mode. A host offers them in its menu; any other choice is a profile too.
    pub const PROFILES: [&'static str; 37] = [
        "standard/frozen1/juniward",
        "standard/grow1/juniward",
        "standard/keep2/juniward",
        "standard/ones10/juniward",
        "standard/shrink1/juniward",
        "standard/full/juniward",
        "standard/hfz6/juniward",
        "standard/hfz8/juniward",
        "standard/hfz10/juniward",
        "standard/frozen1/jmipod",
        "standard/frozen1/jcrfw",
        "standard/frozen1/uerd",
        "standard/frozen1/juniward,loop=8",
        "standard/frozen1/juniward,comp=2",
        "standard/frozen1/juniward,sigma=-8",
        "standard/frozen1/juniward,sigma=-4",
        "standard/grow1/juniward,loop=8",
        "standard/grow1/juniward,comp=2",
        "standard/grow1/juniward,loop=8,sigma=-8",
        "standard/grow1/juniward,loop=8,sigma=-4",
        "standard/keep2/juniward,loop=8",
        "standard/shrink1/juniward,loop=8",
        "standard/full/juniward,loop=8",
        "standard/full/juniward,mul0=4",
        "standard/full/juniward,sigma=-8",
        "standard/full/juniward,sigma=-4",
        "standard/hfz6/juniward,loop=8",
        "standard/hfz6/juniward,mul0=4",
        "standard/hfz8/juniward,loop=8",
        "standard/hfz8/juniward,mul0=4",
        "standard/hfz10/juniward,loop=8",
        "standard/hfz10/juniward,mul0=4",
        "decoy/grow1/juniward",
        "decoy/grow1/juniward,loop=8",
        "decoy/grow1/juniward,mul12=1.5,loop=8",
        "nested/frozen1/juniward",
        "separate/frozen1/juniward",
    ];

    /// The method as one line of text, `MODE/RULE/MODEL[,KEY=VALUE…]`: the tuning's keys
    /// ([`Tuning::parse`]), `rate=` ([`Rate::parse`]) and `length=` ([`Length::named`]), each only
    /// when it differs from the default. `needed` and `workers` belong to a job, not to its
    /// method, and are left out.
    #[must_use]
    pub fn profile(&self) -> String {
        // The rule the mode writes under: the decoy mode's is always grow1.
        let mut text = format!(
            "{}/{}/{}",
            self.mode.short_name(),
            self.rule().name(),
            self.cost_model.short_name()
        );
        let tuning = self.tuning.to_string();
        if !tuning.is_empty() {
            text.push(',');
            text.push_str(&tuning);
        }
        if self.rate != Rate::RECOMMENDED {
            text.push_str(",rate=");
            text.push_str(&self.rate.to_string());
        }
        if self.length != Length::WhenNeeded {
            text.push_str(",length=");
            text.push_str(self.length.name());
        }
        text
    }

    /// Settings from [`Settings::profile`]'s text, with `needed` and `workers` at their defaults.
    /// An empty field between two commas or after the last one says nothing and is left out.
    /// Fails with [`StegoError::Profile`] for another form, an unknown mode, rule, model or length,
    /// a length given twice, or a rule its mode does not write under (the decoy mode writes under
    /// `grow1`), with [`StegoError::Rate`] for a rate out of range or given twice, and with
    /// [`StegoError::Tuning`] for any other key, a tuning out of range or given twice, or σ under a
    /// model other than J-UNIWARD.
    pub fn from_profile(text: &str) -> Result<Self, StegoError> {
        let (names, keys) = text.split_once(',').unwrap_or((text, ""));
        let mut parts = names.split('/');
        let (Some(mode), Some(rule), Some(model), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(StegoError::Profile);
        };
        let (mut rate, mut length, mut tuning) = (None, None, Vec::new());
        for pair in keys.split(',') {
            match pair.split_once('=') {
                Some(("rate", _)) if rate.is_some() => return Err(StegoError::Rate),
                Some(("rate", value)) => rate = Some(Rate::parse(value)?),
                Some(("length", _)) if length.is_some() => return Err(StegoError::Profile),
                Some(("length", value)) => {
                    length = Some(Length::named(value).ok_or(StegoError::Profile)?);
                }
                None if pair == "rate" => return Err(StegoError::Rate),
                None if pair == "length" => return Err(StegoError::Profile),
                _ => tuning.push(pair),
            }
        }
        let settings = Self {
            mode: Mode::named(mode).ok_or(StegoError::Profile)?,
            site_rule: SiteRule::named(rule).ok_or(StegoError::Profile)?,
            cost_model: CostModel::named(model).ok_or(StegoError::Profile)?,
            tuning: Tuning::parse(&tuning.join(","))?,
            rate: rate.unwrap_or_default(),
            length: length.unwrap_or_default(),
            ..Self::default()
        };
        settings.check_tuning()?;
        // The decoy mode writes under grow1 alone; another rule would name what it does not do.
        if settings.rule() != settings.site_rule {
            return Err(StegoError::Profile);
        }
        Ok(settings)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn an_empty_field_of_a_profile_says_nothing_and_is_not_written_back() {
        for (text, written) in [
            (
                "standard/frozen1/juniward,,loop=2,",
                "standard/frozen1/juniward,loop=2",
            ),
            ("standard/frozen1/juniward,", "standard/frozen1/juniward"),
            ("standard/frozen1/juniward", "standard/frozen1/juniward"),
        ] {
            let settings = Settings::from_profile(text).unwrap();
            assert_eq!(settings.profile(), written);
            assert_eq!(Settings::from_profile(written).unwrap(), settings);
        }
        for (wrong, error) in [
            ("standard/frozen1/juniward,,other=2,", StegoError::Tuning),
            (
                "standard/frozen1/juniward,loop=2,,loop=2",
                StegoError::Tuning,
            ),
            (
                "standard/frozen1/juniward,rate=0.1,,rate=0.1",
                StegoError::Rate,
            ),
        ] {
            assert_eq!(Settings::from_profile(wrong).err(), Some(error), "{wrong}");
        }
    }

    #[test]
    fn the_length_setting_reads_and_writes_back_and_a_wrong_one_is_refused() {
        for length in Length::ALL {
            let settings = Settings {
                length,
                ..Settings::default()
            };
            let text = settings.profile();
            assert_eq!(text.contains(",length="), length != Length::WhenNeeded);
            assert_eq!(Settings::from_profile(&text).unwrap().length, length);
        }
        for wrong in [
            "standard/frozen1/juniward,length=needed",
            "standard/frozen1/juniward,length=",
            "standard/frozen1/juniward,length=auto,length=free",
        ] {
            assert_eq!(
                Settings::from_profile(wrong).err(),
                Some(StegoError::Profile)
            );
        }
    }

    #[test]
    fn every_profile_reads_and_writes_back_the_same_text() {
        assert_eq!(Settings::PROFILES[0], Settings::default().profile());
        for text in Settings::PROFILES {
            let settings = Settings::from_profile(text).unwrap();
            assert_eq!(settings.profile(), text);
        }
        let mut sorted = Settings::PROFILES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(
            sorted.len(),
            Settings::PROFILES.len(),
            "a profile is listed twice"
        );
        // Every rule, model and mode is among them.
        let all: Vec<Settings> = Settings::PROFILES
            .iter()
            .map(|t| Settings::from_profile(t).unwrap())
            .collect();
        assert!(
            SiteRule::ALL
                .iter()
                .all(|r| all.iter().any(|s| s.site_rule == *r))
        );
        assert!(
            CostModel::ALL
                .iter()
                .all(|m| all.iter().any(|s| s.cost_model == *m))
        );
        assert!(Mode::ALL.iter().all(|m| all.iter().any(|s| s.mode == *m)));
    }

    #[test]
    fn a_rate_and_tuning_go_with_the_method_and_a_job_keeps_its_own_fields() {
        let text = "separate/ones10/jmipod,mul0=2,loop=4,rate=0.02";
        let settings = Settings::from_profile(text).unwrap();
        assert_eq!(settings.rate, Rate::parse("0.02").unwrap());
        assert_eq!(settings.rate.thousandths(), 20);
        assert_eq!(settings.profile(), text);
        let job = Settings {
            needed: Some(2),
            workers: 4,
            ..settings
        };
        assert_eq!(job.profile(), text);
        // The default rate is left out; any order of keys reads, the text comes out in one.
        let shuffled = "standard/full/juniward,loop=2,rate=0.05,mul0=3";
        assert_eq!(
            Settings::from_profile(shuffled).unwrap().profile(),
            "standard/full/juniward,mul0=3,loop=2"
        );
    }

    #[test]
    fn a_wrong_profile_is_refused_with_its_reason() {
        for (text, error) in [
            ("", StegoError::Profile),
            ("standard/frozen1", StegoError::Profile),
            ("standard/frozen1/juniward/more", StegoError::Profile),
            ("plain/frozen1/juniward", StegoError::Profile),
            ("standard/frozen2/juniward", StegoError::Profile),
            ("standard/frozen1/mipod", StegoError::Profile),
            ("standard/frozen1/juniward,rate=0", StegoError::Rate),
            ("standard/frozen1/juniward,rate=1.001", StegoError::Rate),
            ("standard/frozen1/juniward,rate=0.0005", StegoError::Rate),
            (
                "standard/frozen1/juniward,rate=0.1,rate=0.2",
                StegoError::Rate,
            ),
            ("standard/frozen1/juniward,loop=99", StegoError::Tuning),
            ("standard/frozen1/juniward,colour=2", StegoError::Tuning),
            ("standard/frozen1/jmipod,sigma=-8", StegoError::Tuning),
            ("standard/frozen1/juniward,rate", StegoError::Rate),
            ("decoy/frozen1/juniward", StegoError::Profile),
        ] {
            assert_eq!(Settings::from_profile(text).err(), Some(error), "{text}");
        }
        // The published σ changes nothing, so any model takes it.
        assert!(Settings::from_profile("standard/frozen1/uerd,sigma=-6").is_ok());
        // The decoy mode's text names the rule it writes under, whatever the settings hold.
        let decoy = Settings {
            mode: Mode::Decoy,
            ..Settings::default()
        };
        assert_eq!(decoy.profile(), "decoy/grow1/juniward");
    }

    #[test]
    fn rates_read_and_show_as_decimals() {
        for (text, thousandths, shown) in [
            ("0.05", 50, "0.05"),
            ("0.125", 125, "0.125"),
            ("1", 1000, "1"),
            ("0.001", 1, "0.001"),
            ("0.20", 200, "0.2"),
        ] {
            let rate = Rate::parse(text).unwrap();
            assert_eq!(
                (rate.thousandths(), rate.to_string().as_str()),
                (thousandths, shown)
            );
        }
        assert_eq!(Rate::RECOMMENDED.bits(), 0.05);
        assert_eq!(Rate::from_thousandths(0), Err(StegoError::Rate));
        assert_eq!(Rate::from_thousandths(1001), Err(StegoError::Rate));
        for text in ["", ".", "-0.1", "0.1.2", "1e-2", " 0.1"] {
            assert_eq!(Rate::parse(text), Err(StegoError::Rate), "{text:?}");
        }
    }
}
