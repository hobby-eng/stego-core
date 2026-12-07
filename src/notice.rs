//! What a host tells the person about a photo it writes into, and how much of it each mode shows.

use crate::{Cover, Settings};

/// How much a host asks of the person. In the simple mode the core decides everything (the
/// default [`Settings`]) and the host shows only what the person must do; in the advanced mode
/// the person chooses the settings and the host shows every notice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Handling {
    /// Default settings; only the notices that ask something of the person.
    #[default]
    Simple,
    /// The person's settings; every notice.
    Advanced,
}

impl Handling {
    /// Whether a host in this mode shows `notice`.
    #[must_use]
    pub const fn shows(self, notice: Notice) -> bool {
        matches!(self, Self::Advanced) || notice.essential()
    }
}

/// Something about a written photo that a host tells the person, the same before writing
/// ([`Cover::notices`]) and after ([`crate::FileReport::notices`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// The original shows that the written photo was changed: delete it, or keep it where no one
    /// else sees it. Every written photo carries this notice.
    KeepOriginalPrivate,
    /// The camera leaves, or may leave, pieces of each photo in the next ones: the photos it took
    /// just before and just after this one may show the change too, and need the same care.
    KeepNeighboursPrivate,
    /// The file keeps its exact length, so nothing after the image moves; chroma coefficients
    /// move by one where the record alone would not keep it ([`crate::FileReport::chroma_changes`]).
    SameLength,
    /// The file's length changes: what follows the image moves, and every field that points at
    /// it is written again.
    NewLength,
    /// Apple's table of restart places is written again from the new scan.
    RestartPlaces,
    /// Apple's table of restart places did not describe the photo, as an editor leaves it, and is
    /// kept as it was.
    StaleRestartPlaces,
    /// Data this version does not follow, or fields that do not match the file, are kept byte
    /// for byte, their meaning unchecked: a camera's own signature or other data bound to the
    /// image would show the change. A host asks the person to send a photo of the same camera,
    /// taken only for that, and to name the camera, so that a later version can follow it.
    KeptAsFound,
    /// A camera record after the image, of a kind not known to hold plain values (a Samsung SEF
    /// record), is kept at its place with the length: it may check the image, and whoever checks
    /// it would see the change. A host shows it in either mode.
    SuspectRecord,
}

impl Notice {
    /// Whether it asks something of the person, so that the simple mode shows it too.
    #[must_use]
    pub const fn essential(self) -> bool {
        matches!(
            self,
            Self::KeepOriginalPrivate
                | Self::KeepNeighboursPrivate
                | Self::KeptAsFound
                | Self::SuspectRecord
        )
    }
}

impl Cover {
    /// What writing into this photo under `settings` will tell the person: the notices its
    /// report will carry, except that a length free to change may stay the same. None for a photo
    /// that `settings` refuse: its error is what the person sees.
    #[must_use]
    pub fn notices(&self, settings: &Settings) -> Vec<Notice> {
        if self.writable_with(settings).is_err() {
            return Vec::new();
        }
        list(self, settings.keeps_length(self))
    }
}

/// The notices of `original` written as `new`.
pub(crate) fn written(original: &Cover, new: &Cover) -> Vec<Notice> {
    list(original, new.bytes().len() == original.bytes().len())
}

fn list(original: &Cover, same_length: bool) -> Vec<Notice> {
    let mut out = vec![Notice::KeepOriginalPrivate];
    if original.camera_memory() {
        out.push(Notice::KeepNeighboursPrivate);
    }
    out.push(if same_length {
        Notice::SameLength
    } else {
        Notice::NewLength
    });
    if original.restart_table() && original.restarts_true() {
        out.push(Notice::RestartPlaces);
    }
    if original.restarts_stale() {
        out.push(Notice::StaleRestartPlaces);
    }
    if original.as_found() {
        out.push(Notice::KeptAsFound);
    }
    if original.suspect_record() {
        out.push(Notice::SuspectRecord);
    }
    out
}
