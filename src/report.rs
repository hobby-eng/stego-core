//! The technical record of a hiding or reading job, for the advanced view.

#[cfg(feature = "jpeg")]
use crate::cover::PhotoInfo;
use crate::keys::KDF_LANES;
#[cfg(feature = "jpeg")]
use crate::mode::Settings;
#[cfg(feature = "jpeg")]
use crate::notice::Notice;
#[cfg(feature = "jpeg")]
use crate::sites::SiteRule;

/// The fixed parameters every record uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parameters {
    /// Password stretching.
    pub kdf: &'static str,
    /// Argon2id lanes.
    pub kdf_lanes: u32,
    /// Record cipher.
    pub cipher: &'static str,
    /// Constraint height of the syndrome-trellis codes.
    pub stc_height: usize,
    /// Message bits per trellis segment.
    pub stc_segment_bits: usize,
}

/// The parameters of this version.
#[must_use]
pub const fn parameters() -> Parameters {
    Parameters {
        kdf: "Argon2id v1.3; memory and passes from each password's PIM and memory level",
        kdf_lanes: KDF_LANES,
        cipher: "XChaCha20-Poly1305",
        stc_height: crate::algorithm::stc::HEIGHT,
        stc_segment_bits: crate::algorithm::stc::SEGMENT_BITS,
    }
}

/// Which layer of a photo a record sits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// The ternary record of the standard mode.
    Standard,
    /// The decoy of the decoy mode.
    Decoy,
    /// The secret behind a decoy.
    Hidden,
    /// The secret inside the padding of a nested decoy, which is a standard record.
    Inner,
    /// The secret of the separate mode, in its own part of the photo.
    Separate,
}

impl Layer {
    /// The layer's name for the advanced view.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Standard => "standard (ternary STC)",
            Self::Decoy => "binary STC (decoy mode)",
            Self::Hidden => "behind the decoy (wet paper on change directions)",
            Self::Inner => "inside the decoy's padding (nested mode)",
            Self::Separate => "ternary STC in its own part of the photo (separate mode)",
        }
    }

    /// The byte that separates the layers' keys and binds a record to its layer.
    pub(crate) const fn id(self) -> u8 {
        match self {
            Self::Standard => 1,
            Self::Decoy => 2,
            Self::Hidden => 3,
            Self::Inner => 4,
            Self::Separate => 5,
        }
    }
}

#[cfg(feature = "jpeg")]
/// One photo's record as written or read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordReport {
    /// The layer.
    pub layer: Layer,
    /// The site rule the layer used.
    pub site_rule: SiteRule,
    /// Bytes of the padded body.
    pub body_bytes: usize,
    /// Bits the coder placed: nonce, body and tag.
    pub record_bits: usize,
    /// This photo's part number, from 0.
    pub part: u16,
    /// Parts in the set as this photo declares them: their number when it was written. A photo
    /// added later declares more, and the older ones keep their number.
    pub parts: u16,
    /// Bytes this photo carries after the part's header, not of the message alone: its share of
    /// the message's encoded form (kind, name length, name and data), or in a k-of-n set its piece
    /// of the ciphertext with the key share before it.
    pub part_bytes: usize,
    /// Argon2id memory of the record's password, in KiB.
    pub kdf_memory_kib: u32,
    /// Argon2id passes of the record's password.
    pub kdf_passes: u32,
}

#[cfg(feature = "jpeg")]
/// One written photo.
#[derive(Clone, Debug, PartialEq)]
pub struct FileReport {
    /// The written photo.
    pub photo: PhotoInfo,
    /// The rule's sites in the photo, those that never change included; [`crate::Capacity`]
    /// counts only the sites a record may change.
    pub sites: usize,
    /// Luminance AC coefficients the records changed by ±1.
    pub changes: usize,
    /// Chroma AC coefficients moved by one so that the file kept its length, which `changes` does
    /// not count.
    pub chroma_changes: usize,
    /// What the host tells the person about this photo; [`crate::Handling::shows`] picks those
    /// of its mode.
    pub notices: Vec<Notice>,
    /// Changes free to move either way, which carried the hidden record (decoy mode).
    pub free_changes: Option<usize>,
    /// Coded bits per non-zero AC coefficient, the rate steganalysis papers report. A photo
    /// without such a coefficient has no rate, and the number is then the coded bits themselves,
    /// never NaN or an infinity: `photo.nonzero_ac` tells the two apart.
    pub bits_per_nonzero_ac: f64,
    /// The secret's record.
    pub secret: RecordReport,
    /// The decoy's record, in the decoy mode.
    pub decoy: Option<RecordReport>,
}

#[cfg(feature = "jpeg")]
/// The result of a hiding job. A report exists only after every new photo was opened again and
/// the set gave each message back under its password with the same SHA-256.
#[derive(Clone, Debug, PartialEq)]
pub struct HideReport {
    /// What was chosen.
    pub settings: Settings,
    /// Each photo, in the order given.
    pub files: Vec<FileReport>,
    /// Size of the secret in bytes.
    pub secret_bytes: usize,
    /// SHA-256 of the secret, equal to the one read back.
    pub secret_sha256: Digest,
    /// Size and SHA-256 of the decoy, in the decoy mode.
    pub decoy: Option<(usize, Digest)>,
    /// The fixed parameters.
    pub parameters: Parameters,
    /// Whether the job's memory stayed locked.
    pub locking: Locking,
}

/// Whether a job's memory stayed out of swap and of crash dumps, so that a host warns where it
/// did not. Pages are locked only within the system's lock limit (`RLIMIT_MEMLOCK`, 8 MiB by
/// default on Linux, which secret memory counts toward); beyond it they are used unlocked. The
/// counts are the process's while the job ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Locking {
    /// Every buffer that held a password, the message, a part of it, a key, or a set's ciphertext
    /// or shard lay in locked pages, the caller's own included.
    pub secrets: bool,
    /// The password stretch's work area did; at the default 128 MiB it is above the default limit.
    pub stretch: bool,
    /// A crash of the process would have written no core dump, at the job's start and at its end:
    /// on Unix both core limits read 0, and on Linux and Android the process is not dumpable. On
    /// Apple's systems, which keep no single page out of a dump, that is what keeps the secrets
    /// out; elsewhere their pages are left out of dumps anyway, but not the registers or the rest
    /// of the process. Always false on Windows, whose error reports hold the threads' stacks and
    /// registers, and on WebAssembly, whose host decides.
    pub no_core_dumps: bool,
}

#[cfg(feature = "jpeg")]
/// The result of a reading job.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadReport {
    /// For every photo of the set that was read: its index among the photos given, its facts
    /// and record.
    pub files: Vec<(usize, PhotoInfo, RecordReport)>,
    /// What else the password opened among the photos: other sets, whole or not, and records of
    /// another version. Their photos are not in `files`; read them apart to see them.
    pub other_sets: usize,
    /// Size of the message in bytes.
    pub content_bytes: usize,
    /// SHA-256 of the message.
    pub sha256: Digest,
    /// The fixed parameters.
    pub parameters: Parameters,
    /// Whether the job's memory stayed locked.
    pub locking: Locking,
}

/// A message's SHA-256, for the person to compare. Unsalted, so a short message can be guessed
/// from it without the password: a host shows it and never logs or stores it, and `Debug`
/// prints it redacted.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Digest([u8; 32]);

impl Digest {
    pub(crate) const fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The hash.
    #[must_use]
    pub const fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Lower-case hexadecimal, for display.
    #[must_use]
    pub fn hex(&self) -> String {
        hex(&self.0)
    }
}

impl std::fmt::Debug for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Digest(redacted)")
    }
}

/// Lower-case hexadecimal of a hash, for display.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
