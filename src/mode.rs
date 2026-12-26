//! The choices a person makes: the mode, and in the advanced view the cost model, site rule and
//! cost tuning.

use crate::StegoError;
use crate::algorithm::jcrfw::JCrfw;
use crate::algorithm::jmipod::JMiPod;
use crate::algorithm::model::{DctPlane, Permitted};
use crate::algorithm::{juniward, uerd};
use crate::profile::Rate;
use crate::progress::Meter;
use crate::sites::SiteRule;
use crate::tuning::Tuning;

/// How a written photo treats its file: whether it keeps the exact length, and what it takes.
/// Kept, nothing after the image moves: the camera's memory, data of a kind this crate does not
/// know and fields that hold the file's length all stay true, and the file keeps its size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Length {
    /// Only a plain JPEG, holding nothing but its image and a basic header (`NotPlain` for any
    /// other): nothing follows the image, so a new length moves nothing and no chroma moves.
    Plain,
    /// Nothing after the image moves and nothing is kept as found: the photo takes a new length
    /// unless some region or field must keep its place or size (anything after the end marker, a
    /// field that holds the file's or the main image's length, a segment between the last scan
    /// and the end marker, whole bytes of padding after the last block),
    /// and keeps its length if one must, or is refused if it cannot. No field is rewritten but a
    /// true table of restart places. Refused: data or a field kept as found, a stale table of
    /// restart places, an XMP container that describes what the file lacks, a photo of several
    /// scans (`TrailingData`), a record after the image that may check it (`SuspectRecord`). What
    /// the header holds without pointing at anything (an unknown maker note or segment) stays byte
    /// for byte and is taken.
    /// A promise about the layout, not about meaning: it does not show that no field binds the
    /// image.
    Strict,
    /// Every photo keeps its length; data this crate does not follow is kept as found.
    Always,
    /// Where something after the image would otherwise give the change away or stop writing:
    /// what a host's simple mode uses.
    #[default]
    WhenNeeded,
    /// Never: the image takes whatever length the record gives it, and a photo that cannot follow
    /// a new length is refused. For measurements.
    Free,
}

impl Length {
    /// Every setting, from the plainest to the freest.
    pub const ALL: [Self; 5] = [
        Self::Plain,
        Self::Strict,
        Self::Always,
        Self::WhenNeeded,
        Self::Free,
    ];

    /// The name in a profile's text.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Strict => "strict",
            Self::Always => "always",
            Self::WhenNeeded => "auto",
            Self::Free => "free",
        }
    }

    /// What it does, in a line a host can show.
    #[must_use]
    pub const fn describe(self) -> &'static str {
        match self {
            Self::Plain => {
                "the simplest: only plain photos with nothing but the image, all others refused"
            }
            Self::Strict => {
                "the strictest layout: everything around the image stays where it was, the size kept only where something must stay in place; photos with data the program does not follow are refused"
            }
            Self::Always => {
                "every photo keeps its exact size; data the program does not know is kept as it is"
            }
            Self::WhenNeeded => {
                "the exact size is kept where the photo needs it; other photos may change size"
            }
            Self::Free => "the size may change; photos that need it kept are refused",
        }
    }

    /// The setting of a name; `None` for another text.
    #[must_use]
    pub fn named(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|length| length.name() == text)
    }
}

/// How a photo carries its records. Every mode is a candidate of the detectability
/// measurements; the program keeps those that pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// One record, written with ±1 changes chosen by a ternary syndrome-trellis code.
    Standard,
    /// A decoy record with its own password, and the secret hidden in the directions of the
    /// decoy's changes. It is designed so that whoever has only the decoy password cannot tell a
    /// second record exists; the proof is still to be written.
    Decoy,
    /// A decoy record written as a standard one, whose padding of at least a quarter of its body
    /// holds the secret, sealed under its own password. Opening the secret takes the decoy
    /// password first. Whoever has only the decoy password sees random padding either way.
    Nested,
    /// The secret written first, as a record of its own in a part of the photo that its password
    /// chooses; then the decoy, written as a standard record over the rest. Each opens with its
    /// own password. Whoever holds the original photo sees more changes than the decoy needs.
    Separate,
}

impl Mode {
    /// Every mode, in the order a host lists them.
    pub const ALL: [Self; 4] = [Self::Standard, Self::Decoy, Self::Nested, Self::Separate];

    /// The mode's name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Decoy => "With decoy",
            Self::Nested => "Decoy with a secret inside",
            Self::Separate => "Decoy and a separate secret",
        }
    }

    /// The mode's short name, as the measurements name it.
    #[must_use]
    pub const fn short_name(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Decoy => "decoy",
            Self::Nested => "nested",
            Self::Separate => "separate",
        }
    }

    /// The mode of a short name, as [`Mode::short_name`] gives it.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.short_name() == name)
    }

    /// One sentence for the simple view.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::Standard => "The most room for the secret; one password opens it.",
            Self::Decoy => {
                "A decoy message with its own password; the secret hides behind it and is much smaller."
            }
            Self::Nested => {
                "A decoy message with its own password; the secret, up to about two thirds of the decoy's size and none behind a short decoy, opens after the decoy."
            }
            Self::Separate => {
                "A decoy message and a secret of any size, each with its own password; the original photo would show the extra changes."
            }
        }
    }

    /// The technical description for the advanced view.
    #[must_use]
    pub const fn technical(self) -> &'static str {
        match self {
            Self::Standard => {
                "Ternary syndrome-trellis code (h = 10, 1,024-bit segments) over the sites of the chosen rule, two layers: second bit then parity."
            }
            Self::Decoy => {
                "Binary syndrome-trellis code over the non-zero AC coefficients carries the decoy; the ±1 direction of each two-way change carries the secret through a keyed wet-paper code on the second bit of |q|."
            }
            Self::Nested => {
                "The decoy is a standard ternary record whose body keeps at least a quarter as padding; the secret's own sealed record fills the start of that padding, random bytes the rest."
            }
            Self::Separate => {
                "The secret is a ternary record over the first sites of its password's keyed order, as many as its size needs: 20 per bit under a rule over non-zero coefficients, 80 under a rule over every AC position; the decoy is a standard ternary record over every site with those left unchanged."
            }
        }
    }

    /// Whether the mode writes a second message, and so takes a decoy.
    pub(crate) const fn has_decoy(self) -> bool {
        !matches!(self, Self::Standard)
    }
}

/// The source of the costs that decide which coefficients change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CostModel {
    /// Holub, Fridrich and Denemark, EURASIP JIS 2014: wavelet residuals of the decoded image.
    JUniward,
    /// Cogranne, Giboulot and Bas, IEEE TIFS 2021: a statistical model of the coefficients.
    JMiPod,
    /// Pan et al., Signal Processing 2024: J-MiPOD with correlations between neighbouring blocks.
    JCrfw,
    /// Guo et al., IEEE TIFS 2015: uniform embedding revisited; the fastest.
    Uerd,
}

impl CostModel {
    /// Every model, in the order a host lists them.
    pub const ALL: [Self; 4] = [Self::JUniward, Self::JMiPod, Self::JCrfw, Self::Uerd];

    /// The model's usual name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::JUniward => "J-UNIWARD",
            Self::JMiPod => "J-MiPOD",
            Self::JCrfw => "J-CRFW",
            Self::Uerd => "UERD",
        }
    }

    /// The model's short name, as the measurements name it.
    #[must_use]
    pub const fn short_name(self) -> &'static str {
        match self {
            Self::JUniward => "juniward",
            Self::JMiPod => "jmipod",
            Self::JCrfw => "jcrfw",
            Self::Uerd => "uerd",
        }
    }

    /// The model of a short name, as [`CostModel::short_name`] gives it.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|model| model.short_name() == name)
    }

    /// One sentence for the advanced view.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::JUniward => "Changes go where the photo's texture hides them best.",
            Self::JMiPod => "Changes follow a statistical model of the photo's noise.",
            Self::JCrfw => "Like J-MiPOD, also counting how neighbouring blocks move together.",
            Self::Uerd => "Spreads changes by block energy; fast, older and easier to detect.",
        }
    }

    /// The symmetric cost of changing each position; `any` says whether a position may change
    /// at all, and `bits` is the payload the payload-aware models solve for. `sigma` replaces
    /// J-UNIWARD's constant and no other model has one ([`Settings::check_tuning`]). The model
    /// counts the positions it prices on `meter` and stops when the host asks.
    pub(crate) fn costs(
        self,
        plane: &DctPlane,
        positions: &[u32],
        any: &[bool],
        (bits, sigma): (usize, Option<f64>),
        meter: &Meter<'_>,
    ) -> Result<Vec<f64>, StegoError> {
        Ok(match self {
            Self::JUniward => {
                juniward::distortions_by(plane, positions, sigma.unwrap_or(juniward::SIGMA), meter)?
            }
            Self::Uerd => uerd::distortions_by(plane, positions, meter)?,
            Self::JMiPod | Self::JCrfw => {
                // These models need both directions open; the rule closes one afterwards.
                let permitted: Vec<Permitted> = any
                    .iter()
                    .map(|&open| {
                        if open {
                            Permitted::Both
                        } else {
                            Permitted::None
                        }
                    })
                    .collect();
                // Payload bits are far below 2^53, so the conversion is exact.
                let payload = bits as f64;
                let costs = if self == Self::JMiPod {
                    JMiPod.costs_by(plane, positions, &permitted, payload, meter)?
                } else {
                    JCrfw::default().costs_by(plane, positions, &permitted, payload, meter)?
                };
                // These models count only the positions they price; the closed ones are done too.
                meter.add(any.iter().filter(|&&open| !open).count() as u64)?;
                costs.into_plus()
            }
        })
    }
}

/// The full choice for one hiding job. [`Settings::default`] is what the simple view uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The mode.
    pub mode: Mode,
    /// The cost model.
    pub cost_model: CostModel,
    /// The site rule. The decoy mode always uses [`SiteRule::Grow1`]: its hidden record needs
    /// sites that no change can add or remove.
    pub site_rule: SiteRule,
    /// Cost tuning; the default changes nothing. A reader needs none of it.
    pub tuning: Tuning,
    /// The planned rate α: the room [`crate::Cover::capacity`] and [`crate::fit`] recommend, and
    /// the size the decoy mode pads its decoy to. A reader needs none of it.
    pub rate: Rate,
    /// With several photos: `None` splits each message so that every photo is needed;
    /// `Some(k)` makes any `k` photos enough: every photo carries a Reed–Solomon shard of 1/k
    /// of the encrypted message and a Shamir share of its key.
    pub needed: Option<u8>,
    /// Threads the host lets a job use; 1 runs it in the calling thread. In a [`crate::strict`]
    /// job each worker runs on a protected stack, a thread of its own, so up to twice as many
    /// start. The written files do not depend on it. A browser module always uses one.
    pub workers: usize,
    /// Whether a written photo keeps its file's exact length. A reader needs none of it.
    pub length: Length,
}

impl Default for Settings {
    /// J-UNIWARD with `frozen1`: a provisional choice until the detectability measurements
    /// name the best pair; a reader opens every pair either way.
    fn default() -> Self {
        Self {
            mode: Mode::Standard,
            cost_model: CostModel::JUniward,
            site_rule: SiteRule::Frozen1,
            tuning: Tuning::default(),
            rate: Rate::RECOMMENDED,
            needed: None,
            workers: 1,
            length: Length::WhenNeeded,
        }
    }
}

impl Settings {
    /// Whether a record into `cover` keeps the file's exact length under these settings.
    pub(crate) fn keeps_length(&self, cover: &crate::Cover) -> bool {
        match self.length {
            Length::Always => true,
            Length::Plain | Length::Free => false,
            Length::Strict => cover.must_keep_place(),
            Length::WhenNeeded => cover.needs_kept_length(),
        }
    }

    /// Refuses with [`StegoError::Tuning`] a tuning that the cost model has no use for: only
    /// J-UNIWARD has the constant σ replaces. Reading a profile, the room and every writer ask
    /// this before any work.
    pub(crate) fn check_tuning(&self) -> Result<(), StegoError> {
        if self.tuning.sigma().is_some() && self.cost_model != CostModel::JUniward {
            return Err(StegoError::Tuning);
        }
        Ok(())
    }

    /// The rule the mode actually uses.
    pub(crate) const fn rule(&self) -> SiteRule {
        match self.mode {
            Mode::Standard | Mode::Nested | Mode::Separate => self.site_rule,
            Mode::Decoy => SiteRule::Grow1,
        }
    }
}
