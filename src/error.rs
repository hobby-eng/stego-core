//! Every refusal of the crate, with one stable code and one message each (CORE-23).

use crate::algorithm::model::CostError;
use crate::algorithm::stc::StcError;
use crate::extend::SetError;
use std::fmt;

/// Why an operation was refused. A wrong password is not an error: reading returns `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StegoError {
    /// The bytes are not a JPEG file this crate can parse.
    Jpeg,
    /// A JPEG feature that is valid but not supported yet, such as progressive coding.
    JpegProfile,
    /// The photo holds data after its image, or a reference to such data, in a form the crate
    /// does not know; it is refused rather than dropped or guessed at.
    TrailingData,
    /// A reference in the photo's metadata (an extra image's place or size, a preview's offset)
    /// contradicts the file, so it could not be kept right after a change.
    Metadata,
    /// The photo carries a video of the same moment (a motion photo): its frames show the scene
    /// unchanged next to the changed photo.
    Video,
    /// The photo carries a content credential (C2PA or another JUMBF box) that binds its image
    /// data; any change would show as tampering.
    Signed,
    /// The camera leaves bytes of its memory in the file (before its next block, in the rest of
    /// its last sector, between blocks, or after the image as OnePlus does): an earlier photo's,
    /// or too few to tell. After a change of the image's length they could not be what the camera
    /// would have left. Such a photo opens and reads; only writing into it is refused.
    Layout,
    /// Re-encoding the unchanged photo does not give back its bytes, so a change would show.
    NotReproducible,
    /// The photo has more sites than one record can address (over 4 billion).
    ImageLarge,
    /// The photo has too few usable coefficients for any record.
    ImageSmall,
    /// The password is shorter than the minimum after normalization.
    PasswordShort,
    /// The password is longer than the maximum.
    PasswordLong,
    /// The password holds a control character.
    PasswordCharacter,
    /// The original and the decoy use the same password.
    PasswordsEqual,
    /// A file name is empty, too long or holds a path separator or control character.
    FileName,
    /// The message is empty.
    MessageEmpty,
    /// The message does not fit into this photo with the chosen mode.
    MessageLong,
    /// The secret behind the decoy does not fit: into the decoy's changes in the decoy mode, into
    /// its padding in the nested mode.
    HiddenLong,
    /// The mode needs a decoy and none was given, or the mode takes none and one was given.
    DecoyChoice,
    /// No photo, or more than [`crate::CARRIERS_MAX`] photos, were given.
    Carriers,
    /// The same photo (the same SHA-256) was chosen twice for writing. Two records in copies of
    /// one photo would show their changes when the copies are compared.
    DuplicatePhoto,
    /// The threshold is below 2, above the number of photos, or the set has more than 16 photos.
    Threshold,
    /// The host's random source failed.
    Random,
    /// A key derivation or cipher call failed.
    Crypto,
    /// The system refused the memory a photo, a message or the password stretch needs, or a
    /// photo is beyond what the crate can hold: 2^32 luminance coefficients or more, about 4
    /// gigapixels. In the WebAssembly build, also a photo whose [`crate::memory_estimate`] passes
    /// 3 GiB (about 50 megapixels), or a set whose job would not fit.
    Memory,
    /// The PIM is above [`crate::WorkFactor::MAX_PIM`].
    Pim,
    /// The memory level is above [`crate::WorkFactor::MAX_MEMORY_LEVEL`].
    MemoryLevel,
    /// A cost model refused its input.
    Costs(CostError),
    /// The syndrome coder could not place the message.
    Coding,
    /// The site rule moves runs of zeros, and the photo's luminance Huffman table lacks a code
    /// that such a move may need.
    HuffmanTable,
    /// A cost tuning value is outside its range, or it does not apply to the chosen cost model.
    Tuning,
    /// A profile text is not `MODE/RULE/MODEL[,KEY=VALUE…]` with a known mode, rule and model, or
    /// names a rule its mode does not write under.
    Profile,
    /// A planned rate is outside 0.001 to 1 bit per non-zero AC coefficient, or given twice.
    Rate,
    /// The written photo did not read back with every password and hash.
    Verification,
    /// The host asked the job to stop; nothing was kept.
    Stopped,
    /// The photos given are not one set that a further photo can join.
    Set(SetError),
    /// A [`crate::protect::Secret`] has no room for the bytes pushed; nothing was written.
    SecretFull {
        /// Its capacity in bytes.
        capacity: usize,
    },
    /// The system did not lock the memory a secret was to go in, which the host required. No job
    /// of this crate returns it: it comes from the host's own calls of [`crate::protect`], such
    /// as `Secret::locked`, passed on with `?`.
    NotLocked,
    /// The pages for a secret lack this protection: a [`crate::strict`] call requires it of every
    /// page a secret goes in, and of the passwords and messages its jobs are given; the host's
    /// own calls such as `Secret::require` give it too.
    NotGuaranteed(crate::protect::Guarantee),
    /// The system gives no protected stack for a [`crate::strict`] call: Windows and WebAssembly.
    /// A system whose stacks lack a protection, as the BSDs', answers `NotGuaranteed`.
    StrictUnavailable,
}

impl From<crate::protect::SecretError> for StegoError {
    fn from(error: crate::protect::SecretError) -> Self {
        match error {
            crate::protect::SecretError::Full { capacity } => Self::SecretFull { capacity },
            crate::protect::SecretError::NotLocked => Self::NotLocked,
            crate::protect::SecretError::NoMemory => Self::Memory,
            crate::protect::SecretError::NotGuaranteed(guarantee) => Self::NotGuaranteed(guarantee),
            // A reason a later version may add: the secret got no memory as asked. The exact pin
            // in Cargo.toml makes every update a choice; this arm is looked at with it.
            _ => Self::Memory,
        }
    }
}

impl fmt::Display for StegoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Jpeg => "the file is not a readable JPEG photo",
            Self::JpegProfile => {
                "this kind of JPEG is not supported yet (only baseline JPEG with 8-bit samples)"
            }
            Self::TrailingData => {
                "the photo carries data after its image in a form the program does not know; choose another photo"
            }
            Self::Metadata => {
                "the photo's metadata points at data that is not where it says; choose another photo"
            }
            Self::Video => {
                "the photo carries a video of the same moment, which would show the changes; choose a photo without one"
            }
            Self::Signed => {
                "the photo carries a content credential that any change would break; choose another photo"
            }
            Self::Layout => {
                "this camera's layout after the image cannot be kept after a change; choose another photo"
            }
            Self::NotReproducible => {
                "this photo was written in a way the program cannot reproduce exactly; choose another photo"
            }
            Self::ImageLarge => "the photo has more coefficients than a record can address",
            Self::ImageSmall => "the photo is too small to hold a message",
            Self::PasswordShort => "the password is too short (at least 12 bytes)",
            Self::PasswordLong => "the password is too long (at most 1,024 bytes)",
            Self::PasswordCharacter => "the password holds a control character",
            Self::PasswordsEqual => "the decoy password must differ from the secret's password",
            Self::FileName => {
                "the file name is empty, too long or holds a path or control character"
            }
            Self::MessageEmpty => "the message is empty",
            Self::MessageLong => "the message does not fit into this photo in this mode",
            Self::HiddenLong => {
                "the secret does not fit behind this decoy; shorten the secret, or in the nested mode use a longer decoy, or in the decoy mode spread it over more photos (a larger k in a k-of-n set)"
            }
            Self::DecoyChoice => "this mode needs a decoy, or takes none",
            Self::Carriers => "choose between 1 and 256 photos",
            Self::DuplicatePhoto => {
                "the same photo was chosen twice; each photo can hold only one part"
            }
            Self::Threshold => {
                "the number of photos needed must be from 2 to the number of photos, with at most 16 photos"
            }
            Self::Random => "the system's random source failed",
            Self::Crypto => "a key derivation or cipher step failed",
            Self::Memory => {
                "the system did not give the memory this photo, message or password needs, or the photo is too large"
            }
            Self::Pim => "the PIM must be from 0 to 1023",
            Self::MemoryLevel => "the memory level must be from 0 to 29",
            Self::Costs(e) => return write!(f, "the cost model refused the photo: {e}"),
            Self::Coding => "the coder could not place the message; try a shorter message",
            Self::HuffmanTable => {
                "this photo's Huffman table cannot code the changes of this site rule; choose another rule or photo"
            }
            Self::Tuning => {
                "a cost tuning value is outside its range or does not apply to this cost model"
            }
            Self::Profile => {
                "the profile does not name a known mode, site rule and cost model, or names a rule its mode does not use"
            }
            Self::Rate => "the rate must be from 0.001 to 1 bit per non-zero coefficient",
            Self::Verification => {
                "the written photo did not read back correctly; nothing was saved"
            }
            Self::Stopped => "the job was stopped; nothing was saved",
            Self::Set(reason) => return write!(f, "{reason}"),
            Self::SecretFull { capacity } => {
                return write!(f, "a secret buffer of {capacity} bytes is full");
            }
            Self::NotLocked => "the system did not lock the memory for a secret",
            Self::NotGuaranteed(guarantee) => {
                return write!(
                    f,
                    "{}",
                    crate::protect::SecretError::NotGuaranteed(*guarantee)
                );
            }
            Self::StrictUnavailable => {
                "this system gives no protected stack, which the strict mode needs"
            }
        };
        f.write_str(text)
    }
}

impl std::error::Error for StegoError {}

impl From<SetError> for StegoError {
    fn from(value: SetError) -> Self {
        Self::Set(value)
    }
}

impl From<CostError> for StegoError {
    fn from(value: CostError) -> Self {
        match value {
            CostError::Stopped => Self::Stopped,
            other => Self::Costs(other),
        }
    }
}

/// The coder refuses a message it cannot place; a stop stays a stop.
impl From<StcError> for StegoError {
    fn from(value: StcError) -> Self {
        match value {
            StcError::Stopped => Self::Stopped,
            StcError::Capacity | StcError::Infeasible | StcError::Input => Self::Coding,
        }
    }
}
