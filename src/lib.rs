//! StegoCode's core: password-protected records hidden in JPEG photos.
//!
//! The host admits photos with `Cover::new`, hides with `hide` and reads with `reveal`, all of the
//! `jpeg` feature. The library opens no file, network or clock, starts only the threads the host
//! allows (`Settings::workers`; a [`strict`] job runs on a protected stack of its own, and so does
//! each further worker, up to twice as many threads), and returns new files only after they were
//! opened again and gave every message back under its password.
//! [`strict`] runs a job where every page a secret goes in must be protected, or it is refused.
//! The record format is experimental until the detectability tests are done. Each carrier format
//! is a Cargo feature (`jpeg`, on by default); without any, only the format-free core is built.

#![deny(unsafe_code)]
// Without any format nothing in the crate calls the format-free core (records, keys, coders); a
// build without formats only checks that the core never needs one. Each new format joins this list.
#![cfg_attr(
    not(any(feature = "jpeg")),
    allow(dead_code, reason = "no format built in calls the format-free core")
)]

pub mod algorithm;
mod coding;
mod content;
#[cfg(feature = "jpeg")]
mod cover;
mod error;
#[cfg(feature = "jpeg")]
mod extend;
#[cfg(feature = "jpeg")]
mod fit;
#[cfg(feature = "jpeg")]
mod hide;
#[cfg(feature = "jpeg")]
mod inspect;
#[cfg(feature = "jpeg")]
mod jpeg;
#[cfg(test)]
#[cfg(feature = "jpeg")]
mod kept_answers;
mod keys;
#[cfg(feature = "jpeg")]
mod length;
#[cfg(feature = "jpeg")]
mod memory;
#[cfg(feature = "jpeg")]
mod mode;
#[cfg(feature = "jpeg")]
mod notice;
mod parts;
mod password;
mod plain;
#[cfg(feature = "jpeg")]
mod profile;
mod progress;
/// Pages for secrets and the isolation of the process, from the workspace's shared crate
/// `secret-protection-core`: [`protect::Secret`], [`protect::Isolation`], [`protect::Worker`] and the
/// rest.
pub use secret_protection_core as protect;
mod random;
mod record;
mod report;
#[cfg(feature = "research")]
pub mod research;
#[cfg(feature = "jpeg")]
mod reveal;
mod self_test;
#[cfg(feature = "jpeg")]
mod sites;
mod strict;
mod threshold;
#[cfg(feature = "jpeg")]
mod tuning;

pub use content::{Content, FILE_NAME_MAX, Kind};
#[cfg(feature = "jpeg")]
pub use cover::{AfterImage, Capacity, Cover, PhotoInfo, memory_estimate};
pub use error::{Damage, SetError, StegoError};
#[cfg(feature = "jpeg")]
pub use extend::{Addition, ExtendReport, Extended, Membership, Place, extend, extend_monitored};
#[cfg(feature = "jpeg")]
pub use fit::{Fit, Room, fit};
#[cfg(feature = "jpeg")]
pub use hide::{HideResult, Secret, hide, hide_monitored};
#[cfg(feature = "jpeg")]
pub use inspect::{Coding, Format, Inspection, Segment, inspect};
pub use keys::{KDF_LANES, WorkFactor};
#[cfg(feature = "jpeg")]
pub use mode::{CostModel, Length, Mode, Settings};
#[cfg(feature = "jpeg")]
pub use notice::{Handling, Notice, RawReason};
pub use parts::CARRIERS_MAX;
pub use password::{PASSWORD_MAX, PASSWORD_MIN, Password};
#[cfg(feature = "jpeg")]
pub use profile::Rate;
pub use progress::{Monitor, Progress, Step};
pub use random::Random;
pub use report::{Digest, Layer, Locking, Parameters, hex, parameters};
#[cfg(feature = "jpeg")]
pub use report::{FileReport, HideReport, ReadReport, RecordReport};
#[cfg(feature = "jpeg")]
pub use reveal::{
    Reading, Revealed, reveal, reveal_behind, reveal_behind_monitored, reveal_monitored,
};
pub use self_test::{Check, SelfTest, full_self_test, startup_self_test};
#[cfg(feature = "jpeg")]
pub use sites::SiteRule;
pub use strict::strict;
pub use threshold::THRESHOLD_MAX;
#[cfg(feature = "jpeg")]
pub use tuning::{Tuning, TuningKey};
