//! What a record holds: a text or a file with its name, as exact bytes.

use crate::StegoError;
use crate::plain::{Plain, same};
use crate::protect::Secret;
use sha2::{Digest, Sha256};
use std::fmt;
use zeroize::Zeroize;

/// Longest file name, in UTF-8 bytes.
pub const FILE_NAME_MAX: usize = 255;
/// Bytes of the encoded form before the data: the kind and the name length.
pub(crate) const CONTENT_HEADER: usize = 2;

const KIND_TEXT: u8 = 1;
const KIND_FILE: u8 = 2;

/// Whether a record holds a text or a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// UTF-8 text typed or pasted by the person.
    Text,
    /// A file's bytes and its name without any folder.
    File,
}

/// A message to hide or a message read back. The bytes are exact: nothing is normalized.
pub struct Content {
    kind: Kind,
    /// A file's name can say as much as its contents: it lies in protected pages too.
    name: Secret,
    data: Secret,
}

impl Content {
    /// A text message.
    ///
    /// # Errors
    ///
    /// [`StegoError::MessageEmpty`] for an empty text, [`StegoError::Memory`] where the system
    /// gives no pages for it, in a [`crate::strict`] call [`StegoError::NotGuaranteed`].
    pub fn text(text: &str) -> Result<Self, StegoError> {
        Self::new(Kind::Text, "", text.as_bytes(), false)
    }

    /// A file's bytes with its name. `name` is the bare file name, without any folder, that
    /// every system can save as it is: no `/ \ : * ? " < > |`, no control or format character
    /// (an invisible mark, or a right-to-left override that would hide the real extension), no
    /// Windows device name (`CON`, `NUL`, `COM1` …, with any extension), and no dot or space at
    /// its end.
    ///
    /// # Errors
    ///
    /// As [`Content::file_from`]. `bytes` is wiped whatever the outcome, so a retry reads the
    /// file again.
    pub fn file(name: &str, mut bytes: Vec<u8>) -> Result<Self, StegoError> {
        let made = Self::file_from(name, &bytes);
        // The caller's buffer is wiped once its bytes sit in the locked owner.
        bytes.zeroize();
        made
    }

    /// A file's bytes, copied from the host's own memory, such as a `protect::Secret` it read
    /// the file into, which stays as it is; `name` as for [`Content::file`].
    ///
    /// # Errors
    ///
    /// [`StegoError::FileName`] for an unusable name, [`StegoError::MessageEmpty`] for no bytes,
    /// [`StegoError::Memory`] where the system gives no pages for them, in a [`crate::strict`]
    /// call [`StegoError::NotGuaranteed`].
    pub fn file_from(name: &str, bytes: &[u8]) -> Result<Self, StegoError> {
        if usable_name(name) {
            Self::new(Kind::File, name, bytes, false)
        } else {
            Err(StegoError::FileName)
        }
    }

    /// The host's bytes are refused with [`StegoError::Memory`] where the system gives no pages,
    /// rather than ending its process; bytes read from a photo already in memory, which bounds
    /// their size, take their pages as a `Vec` does. A strict job refuses pages it does not
    /// protect before a byte goes in.
    fn new(kind: Kind, name: &str, bytes: &[u8], from_photo: bool) -> Result<Self, StegoError> {
        if bytes.is_empty() {
            return Err(StegoError::MessageEmpty);
        }
        let pages = |size| {
            if from_photo {
                crate::strict::with_capacity_for_reading(size)
            } else {
                crate::strict::with_capacity(size)
            }
        };
        let mut data = pages(bytes.len())?;
        data.push(bytes)?;
        let mut held = pages(name.len())?;
        held.push(name.as_bytes())?;
        Ok(Self {
            kind,
            name: held,
            data,
        })
    }

    /// Text or file.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// The file name; empty for a text.
    #[must_use]
    pub fn name(&self) -> &str {
        self.name.as_str().unwrap_or_default()
    }

    /// The exact bytes: the UTF-8 text or the file's contents.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.data.as_bytes()
    }

    /// The text of a text message; `None` for a file.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self.kind {
            Kind::Text => std::str::from_utf8(self.data.as_bytes()).ok(),
            Kind::File => None,
        }
    }

    /// SHA-256 of [`Content::bytes`], the value a person compares with `sha256sum` of the file.
    #[must_use]
    pub fn sha256(&self) -> [u8; 32] {
        Sha256::digest(self.data.as_bytes()).into()
    }

    /// Length of the encoded form.
    pub(crate) fn encoded_len(&self) -> usize {
        CONTENT_HEADER + self.name.as_bytes().len() + self.data.as_bytes().len()
    }

    /// The encoded form: kind, name length, name, data.
    pub(crate) fn encode_into(&self, out: &mut [u8]) {
        out[0] = match self.kind {
            Kind::Text => KIND_TEXT,
            Kind::File => KIND_FILE,
        };
        // `usable_name` keeps names within one byte of length.
        out[1] = self.name.as_bytes().len() as u8;
        let name_end = CONTENT_HEADER + self.name.as_bytes().len();
        out[CONTENT_HEADER..name_end].copy_from_slice(self.name.as_bytes());
        out[name_end..name_end + self.data.as_bytes().len()].copy_from_slice(self.data.as_bytes());
    }

    /// The encoded form in a wiped buffer; fails as [`Plain::zeros`] does.
    pub(crate) fn encoded(&self) -> Result<Plain, StegoError> {
        let mut out = Plain::zeros(self.encoded_len())?;
        self.encode_into(&mut out);
        Ok(out)
    }

    /// Reads the encoded form back; `None` when it is not one this crate writes.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let (&kind, rest) = bytes.split_first()?;
        let (&name_len, rest) = rest.split_first()?;
        let name_len = usize::from(name_len);
        let name = std::str::from_utf8(rest.get(..name_len)?).ok()?;
        let data = rest.get(name_len..)?;
        match kind {
            KIND_TEXT if name.is_empty() && std::str::from_utf8(data).is_ok() => {
                Self::new(Kind::Text, "", data, true).ok()
            }
            // A name an earlier version took, or a forged one, comes back made safe rather
            // than losing the message: a host saves it as it is.
            KIND_FILE => {
                let mut safe = [0_u8; SAFE_NAME_BYTES];
                let content = safe_name(name, &mut safe)
                    .and_then(|name| Self::new(Kind::File, name, data, true).ok());
                safe.zeroize();
                content
            }
            _ => None,
        }
    }

    /// Whether both contents are the same kind, name and bytes.
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        let name = same(self.name.as_bytes(), other.name.as_bytes());
        let data = same(self.data.as_bytes(), other.data.as_bytes());
        self.kind == other.kind && name && data
    }

    /// Whether its pages are locked.
    pub(crate) fn is_locked(&self) -> bool {
        self.data.is_locked() && self.name.is_locked()
    }

    /// The first guarantee of the strict mode that its pages lack.
    pub(crate) fn lacking(&self) -> Option<crate::protect::Guarantee> {
        crate::strict::lacking_in(&self.name).or_else(|| crate::strict::lacking_in(&self.data))
    }
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Content({:?}, {} bytes, redacted)",
            self.kind,
            self.data.as_bytes().len()
        )
    }
}

/// Bytes of a name made safe: one more than the longest name, for the mark before a device name.
const SAFE_NAME_BYTES: usize = FILE_NAME_MAX + 1;

/// Whether `name` is a bare file name that every system saves as it is.
fn usable_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= FILE_NAME_MAX
        && !name.chars().any(forbidden)
        && !name.ends_with(['.', ' '])
        && !device(name)
}

/// A character no file name may hold on some system: a folder separator, one Windows reserves,
/// a control character, or a format character (Unicode category Cf) or line separator, which
/// shows nothing and may reverse the text around it.
fn forbidden(c: char) -> bool {
    matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        || c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{600}'..='\u{605}'
                | '\u{61c}'
                | '\u{6dd}'
                | '\u{70f}'
                | '\u{890}'..='\u{891}'
                | '\u{8e2}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{110bd}'
                | '\u{110cd}'
                | '\u{13430}'..='\u{1343f}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0001}'
                | '\u{e0020}'..='\u{e007f}'
        )
}

/// Whether `name` is a Windows device name, which no folder can hold as a file: `CON`, `PRN`,
/// `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM0` to `COM9` and `LPT0` to `LPT9` (with the superscript
/// digits too), with any extension and any case.
fn device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let numbered = |prefix: &str| {
        stem.get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
            && stem.get(3..).is_some_and(|digit| {
                digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit()
                    || matches!(digit, "\u{b9}" | "\u{b2}" | "\u{b3}")
            })
    };
    ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
        || numbered("COM")
        || numbered("LPT")
}

/// `name` made into one [`usable_name`] takes, in `out`: each forbidden character as `_`, a dot or
/// space at the end as `_`, a device name or an empty one after `_`. `None` only if no such name could be made.
fn safe_name<'a>(name: &str, out: &'a mut [u8; SAFE_NAME_BYTES]) -> Option<&'a str> {
    let mut length = 0;
    let mut put = |bytes: &[u8], length: &mut usize| -> Option<()> {
        out.get_mut(*length..*length + bytes.len())?
            .copy_from_slice(bytes);
        *length += bytes.len();
        Some(())
    };
    if name.is_empty() || device(name) {
        put(b"_", &mut length)?;
    }
    let mut buffer = [0_u8; 4];
    for c in name.chars() {
        let c = if forbidden(c) { '_' } else { c };
        put(c.encode_utf8(&mut buffer).as_bytes(), &mut length)?;
    }
    buffer.zeroize();
    // The mark before a device name may take one byte past the longest name: its last character
    // goes.
    while length > FILE_NAME_MAX {
        length -= 1;
        while length > 0 && out.get(length).is_some_and(|byte| byte & 0xC0 == 0x80) {
            length -= 1;
        }
    }
    while length > 0 && matches!(out.get(length - 1), Some(b'.' | b' ')) {
        out[length - 1] = b'_';
    }
    let safe = std::str::from_utf8(out.get(..length)?).ok()?;
    usable_name(safe).then_some(safe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_must_be_one_every_system_saves_as_it_is() {
        for name in [
            "seed.txt",
            "Сид фразы.txt",
            "CONSOLE.txt",
            "COM10",
            ".hidden",
            "a b",
        ] {
            assert!(Content::file(name, b"x".to_vec()).is_ok(), "{name:?}");
        }
        for name in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "C:evil.exe",
            "a.txt:stream",
            "what?",
            "a*b",
            "CON",
            "con.txt",
            "NUL ",
            "COM1",
            "lpt9.log",
            "COM\u{b9}",
            "CONIN$",
            "conout$.txt",
            "name.",
            "name ",
            "photo\u{202e}gpj.exe",
            "zero\u{200b}width",
            "line\u{2028}break",
            "tab\tname",
        ] {
            assert_eq!(
                Content::file(name, b"x".to_vec()).err(),
                Some(StegoError::FileName),
                "{name:?}"
            );
        }
    }

    #[test]
    fn an_unsafe_name_read_back_is_made_safe() {
        // A record written by an earlier version, or forged, with a name a host could not save.
        let encoded = |name: &str| {
            let mut bytes = vec![KIND_FILE, name.len() as u8];
            bytes.extend(name.as_bytes());
            bytes.extend(b"data");
            bytes
        };
        for (name, safe) in [
            ("C:evil.exe", "C_evil.exe"),
            ("a/b", "a_b"),
            ("CON", "_CON"),
            ("nul.txt", "_nul.txt"),
            ("CONOUT$.txt", "_CONOUT$.txt"),
            ("name.", "name_"),
            ("photo\u{202e}gpj.exe", "photo_gpj.exe"),
            ("", "_"),
            ("..", "._"),
            ("seed.txt", "seed.txt"),
        ] {
            let content = Content::decode(&encoded(name)).unwrap();
            assert_eq!(content.name(), safe, "{name:?}");
            assert_eq!(content.bytes(), b"data");
        }
        let longest = "a".repeat(FILE_NAME_MAX);
        let content = Content::decode(&encoded(&format!("CON.{}", &longest[4..]))).unwrap();
        assert_eq!(content.name().len(), FILE_NAME_MAX);
        assert!(content.name().starts_with("_CON."));
    }

    /// Bytes of every length up to `most` from a SplitMix64 stream, `count` of them.
    fn noise(count: usize, most: usize) -> Vec<Vec<u8>> {
        let mut state = 0x1234_5678_9abc_def0_u64;
        let mut next = move || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        (0..count)
            .map(|_| {
                let length = (next() % (most as u64 + 1)) as usize;
                (0..length).map(|_| next() as u8).collect()
            })
            .collect()
    }

    #[test]
    fn any_bytes_decode_without_a_fault_and_what_decodes_encodes_back() {
        for mut bytes in noise(20_000, 300) {
            // Half of them start as this version's kinds do, so that the names are reached.
            if let Some(kind) = bytes.first_mut() {
                *kind = 1 + *kind % 2;
            }
            if let Some(content) = Content::decode(&bytes) {
                let again = Content::decode(&content.encoded().unwrap()).unwrap();
                assert!(again.same_as(&content));
            }
        }
    }

    #[test]
    fn a_file_survives_encoding_with_its_name() {
        let file = Content::file("seed.txt", b"abandon ability".to_vec()).unwrap();
        let mut out = vec![0; file.encoded_len()];
        file.encode_into(&mut out);
        assert_eq!(&out[..10], b"\x02\x08seed.txt");
        let back = Content::decode(&out).unwrap();
        assert!(back.same_as(&file));
        assert_eq!(back.name(), "seed.txt");
    }

    #[test]
    fn names_with_folders_and_empty_messages_are_refused() {
        assert_eq!(
            Content::file("a/b", vec![1]).unwrap_err(),
            StegoError::FileName
        );
        assert_eq!(
            Content::file("..", vec![1]).unwrap_err(),
            StegoError::FileName
        );
        assert_eq!(Content::text("").unwrap_err(), StegoError::MessageEmpty);
    }

    #[test]
    fn the_hash_is_the_plain_sha256_of_the_bytes() {
        // sha256("abc"), FIPS 180-2 appendix B.1.
        let text = Content::text("abc").unwrap();
        assert_eq!(text.sha256()[..4], [0xba, 0x78, 0x16, 0xbf]);
    }
}
