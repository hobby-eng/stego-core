//! Every refusal of the crate, with one stable code and one message each (CORE-23).

use crate::algorithm::model::CostError;
use crate::algorithm::stc::StcError;

use std::fmt;

/// Why an operation was refused. A wrong password is not an error: reading finds nothing
/// (`Reading::Nothing`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StegoError {
    /// The bytes are not a JPEG file this crate can parse.
    Jpeg,
    /// The photo's coded image is damaged: it ends before its last block, holds a code no block
    /// can have, or has bytes other than padding before a marker inside it. Other programs may
    /// still show it, filling in or skipping what is wrong; writing is refused, since it could not
    /// be written back as it is.
    Damaged(Damage),
    /// A JPEG feature that is valid but not supported yet, such as arithmetic coding, more than
    /// ten blocks of all channels in one coding unit, or a progressive photo whose scans leave out
    /// some bits.
    JpegProfile,
    /// The photo holds data after its image, or a field, that the crate does not follow. Opening
    /// keeps such a photo as found (`AfterImage::AsFound`); the strict setting
    /// (`Length::Strict`) refuses to write into it with this error, and into a photo
    /// with a stale table of restart places, with an XMP container that describes what the file
    /// lacks, or of several scans, whose headers would move.
    TrailingData,
    /// A reference in the photo's metadata (an extra image's place or size, a preview's offset)
    /// contradicts the file, or could not be written again after a change. Opening keeps such a
    /// photo as found; writing returns this when a field it follows cannot be kept right.
    Metadata,
    /// The photo carries a video of the same moment (a motion photo, or a video found in data this
    /// crate does not follow): its frames are near-duplicates of the scene, which help a detector.
    Video,
    /// The photo carries another picture of the same moment: a JPEG more than half its size each
    /// way (an MPF image, a preview, or in data kept as found), a HEIF, AVIF or JPEG XL image, or
    /// an unblurred original in XMP: a near-duplicate of the scene, which helps a detector.
    SecondPicture,
    /// The photo carries a content credential (C2PA or another JUMBF box) that binds its image
    /// data, or the camera's own image authentication turned on in its MakerNote (Canon's
    /// original decision data, Nikon's image authentication): any change would show as tampering.
    Signed,
    /// The photo carries a vendor record of a kind not known to hold plain values (a Samsung SEF
    /// record), which may be a digest of the image. The strict setting refuses it with this error;
    /// `auto` and `always` keep it at its place, the length kept, with
    /// `Notice::SuspectRecord`.
    SuspectRecord,
    /// What follows the image cannot follow a new length of it: a camera's memory (an earlier
    /// photo's bytes before its next block, in the rest of its last sector, between blocks, or
    /// after the image as OnePlus does), data kept as found, a field that holds the file's
    /// length, or a record after the image that may check it. Such a photo is written with its
    /// length kept; under `Length::Free` it is refused.
    Layout,
    /// The photo holds more than its image and a basic header (extra images, previews, vendor
    /// data, Apple's table of restart places), which the plainest setting does not take.
    NotPlain,
    /// The record could not be written at the file's exact length: the photo has no chroma to
    /// make up the difference, the chroma moves could not close it, or the photo is progressive,
    /// whose Huffman tables change size with its scans.
    LengthNotKept,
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
    /// A file name is not one every system saves as it is: empty, longer than 255 bytes, with a
    /// folder separator or another character Windows reserves (`: * ? " < > |`), a control or
    /// format character, a dot or space at its end, or a Windows device name (`CON`, `COM1` …).
    FileName,
    /// The message is empty.
    MessageEmpty,
    /// The message does not fit into this photo with the chosen mode.
    MessageLong,
    /// The secret behind the decoy does not fit: into the decoy's changes in the decoy mode, into
    /// its padding in the nested mode.
    HiddenLong,
    /// A second message was given in the standard mode, which takes one. The modes with a decoy
    /// (decoy, nested, separate) take one message or two; a lone one is written in the mode's form,
    /// which in the separate mode is the standard record over the whole photo.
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
    /// gigapixels. In the WebAssembly build, also a photo whose `memory_estimate` passes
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
    /// A profile text is not `MODE/RULE/MODEL[,KEY=VALUE…]` with a known mode, rule and model, names
    /// no known length or two, or names a rule its mode does not write under.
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
    /// The system gives no protected stack for a [`crate::strict`] call: WebAssembly. A system
    /// whose stacks lack a protection, as the BSDs', answers `NotGuaranteed`.
    StrictUnavailable,
}

/// What is wrong with a damaged photo: [`StegoError::Damaged`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Damage {
    /// The coded image ends before its last block, as a file cut short does.
    CutShort,
    /// The coded image holds a code that no block can have.
    Corrupt,
    /// Bytes other than padding follow a restart interval before the last: the blocks before them
    /// were not read as they were written.
    LeftOver,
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
            Self::Damaged(Damage::CutShort) => {
                "the photo is damaged: its image ends early, as in a file cut short"
            }
            Self::Damaged(Damage::Corrupt) => {
                "the photo is damaged: its image holds a code no picture can have"
            }
            Self::Damaged(Damage::LeftOver) => {
                "the photo is damaged: stray bytes stand inside its image"
            }
            Self::JpegProfile => {
                "this kind of JPEG is not supported yet (only Huffman-coded JPEG with 8-bit samples)"
            }
            Self::TrailingData => {
                "the photo carries data or a field the program does not follow, an outdated table of restart places, metadata (XMP) that describes images or lengths the file does not have, or several scans, which the strict setting refuses; choose another photo or a less strict setting"
            }
            Self::Metadata => {
                "the photo's metadata points at data that is not where it says, or has a form the program does not know; choose another photo"
            }
            Self::Video => {
                "the photo carries a video of the same moment, which would show the changes; choose a photo without one"
            }
            Self::SecondPicture => {
                "the photo carries a second large picture of the same moment, which would show the changes; choose a photo without one"
            }
            Self::Signed => {
                "the photo carries a content credential or the camera's own image authentication, which any change would break; choose another photo"
            }
            Self::SuspectRecord => {
                "the photo carries a camera record that may check its image, which the strict setting does not take; choose another photo or a less strict setting"
            }
            Self::Layout => {
                "what follows this photo's image cannot move, and its length may not be kept under these settings; choose another photo or keep the length"
            }
            Self::NotPlain => {
                "the photo carries more than a plain image, which the plain setting does not take; choose a plain photo or a less strict setting"
            }
            Self::LengthNotKept => {
                "this photo cannot be written at its exact length, which these settings or the photo ask for; choose a colour photo, another photo or a freer setting"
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
                "the file name cannot be saved as it is on every system: it is empty or too long, holds a character such as / \\ : * ? \" < > | or an invisible one, ends in a dot or space, or is a device name such as CON; rename the file"
            }
            Self::MessageEmpty => "the message is empty",
            Self::MessageLong => "the message does not fit into this photo in this mode",
            Self::HiddenLong => {
                "the secret does not fit behind this decoy; shorten the secret, or in the nested mode use a longer decoy, or in the decoy mode spread it over more photos (a larger k in a k-of-n set)"
            }
            Self::DecoyChoice => {
                "the standard mode takes one message; choose a mode with a decoy for two"
            }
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

/// Why a set was not given a further photo. Nothing was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetError {
    /// The password opened nothing in the photos given.
    Nothing,
    /// The password opened more than one set, or records of different kinds: only the photos
    /// of one set may be given, since a set is changed only when it is certain which.
    Several,
    /// The message was cut over all its photos (`Settings::needed` was `None`), so there
    /// are no spare pieces to make another photo from. A k-of-n set has them, with k = n too.
    EveryPhotoNeeded,
    /// Fewer photos of the set than it needs.
    Incomplete {
        /// Photos of the set that were given.
        found: usize,
        /// Photos the set needs.
        needed: usize,
    },
    /// The photos of the set do not agree with each other.
    Conflict,
    /// What the password opened is not in a form this version reads.
    Unsupported,
    /// `Place::Next` found no number after the highest count the photos declare: the numbers
    /// of a set end at 16. A number below it may still be free; `Place::Number` names it.
    Full,
    /// The number asked for is not one a set can have.
    Number,
    /// The password opens a secret behind a decoy. A photo is written with the decoy's
    /// password; the secret's goes second.
    DecoyPassword,
    /// The second password opens no secret behind the decoy of these photos.
    NothingBehind,
    /// The password opens the secret of the nested or separate mode, which a further photo
    /// cannot carry yet; that set's decoy can grow with the decoy's password alone.
    SecretCannotGrow,
}

impl fmt::Display for SetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Nothing => "the password opened nothing in these photos",
            Self::Several => {
                "the password opens more than one set in these photos; give the photos of one set only"
            }
            Self::EveryPhotoNeeded => {
                "this message was cut over all its photos with nothing to spare, so no photo can be added or replaced; hide it again"
            }
            Self::Incomplete { found, needed } => {
                return write!(
                    f,
                    "{found} of the {needed} photos this set needs were given; add the others"
                );
            }
            Self::Conflict => "the photos of the set do not agree with each other",
            Self::Unsupported => "the photos hold a set in a form this version does not read",
            Self::Full => {
                "the set's numbers run to 16 and none is left after the last one issued; name a free number if there is one"
            }
            Self::Number => "the photo's number must be from 1 to 16",
            Self::DecoyPassword => {
                "this password opens a secret behind a decoy; give the decoy's password first and this one second"
            }
            Self::NothingBehind => "the second password opens no secret behind these photos",
            Self::SecretCannotGrow => {
                "this password opens a secret that a further photo cannot carry yet; give the decoy's password alone to give the decoy a further photo"
            }
        };
        f.write_str(text)
    }
}

impl std::error::Error for SetError {}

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

#[cfg(test)]
mod tests {
    use super::*;

    /// A host passes the crate's errors on with `?`, across threads and in its own error types.
    #[test]
    fn every_error_can_be_passed_on_from_any_thread() {
        const fn passes<T: std::error::Error + Send + Sync + 'static>() {}
        passes::<StegoError>();
        passes::<SetError>();
        passes::<StcError>();
        passes::<CostError>();
    }
}
