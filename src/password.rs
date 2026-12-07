//! Record passwords: NFKD-normalized UTF-8 in a wiped owner (CORE-24).

use crate::StegoError;
use crate::keys::WorkFactor;
use crate::protect::{Nfkd, Secret};
use std::fmt;

/// Fewest normalized bytes a password may have. Every guess costs one Argon2id run, but a short
/// password is still found by trying common ones.
pub const PASSWORD_MIN: usize = 12;
/// Most normalized bytes a password may have.
pub const PASSWORD_MAX: usize = 1024;

/// A password after Unicode NFKD. Spaces and case stay significant; nothing is trimmed.
pub struct Password {
    bytes: Secret,
    work: WorkFactor,
}

impl Password {
    /// Normalizes `text` (NFKD). Fails for a control character, for a length outside
    /// [`PASSWORD_MIN`]..=[`PASSWORD_MAX`] bytes, with [`StegoError::Memory`] where the system
    /// gives no pages for it, and in a [`crate::strict`] call with [`StegoError::NotGuaranteed`].
    pub fn new(text: &str) -> Result<Self, StegoError> {
        // The characters the checks look at pass the stack too, which is cleared after.
        crate::protect::with_cleared_stack(|| Self::normalized(text))
    }

    fn normalized(text: &str) -> Result<Self, StegoError> {
        if text.len() > PASSWORD_MAX * 4 {
            return Err(StegoError::PasswordLong);
        }
        if text
            .chars()
            .any(|c| c.is_control() || c == '\u{2028}' || c == '\u{2029}')
        {
            return Err(StegoError::PasswordCharacter);
        }
        // Counted first, then written straight into protected pages, the combining marks put in
        // order in pages of their own, each pass with the stack cleared after it.
        let nfkd = Nfkd::of(text);
        if nfkd.bytes() < PASSWORD_MIN {
            return Err(StegoError::PasswordShort);
        }
        if nfkd.bytes() > PASSWORD_MAX {
            return Err(StegoError::PasswordLong);
        }
        Ok(Self {
            bytes: crate::strict::nfkd(nfkd)?,
            work: WorkFactor::default(),
        })
    }

    /// The first guarantee of the strict mode that its pages lack.
    pub(crate) fn lacking(&self) -> Option<crate::protect::Guarantee> {
        crate::strict::lacking_in(&self.bytes)
    }

    /// Whether both passwords have the same normalized bytes.
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        crate::plain::same(self.bytes(), other.bytes())
    }

    /// Whether its pages are locked.
    pub(crate) fn is_locked(&self) -> bool {
        self.bytes.is_locked()
    }

    /// The same password with another PIM and memory level; reading needs the same ones.
    #[must_use]
    pub const fn with_work(mut self, work: WorkFactor) -> Self {
        self.work = work;
        self
    }

    /// The PIM and memory level.
    #[must_use]
    pub const fn work(&self) -> WorkFactor {
        self.work
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.bytes.as_bytes()
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(redacted)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composed_and_decomposed_spellings_are_the_same_password() {
        let composed = Password::new("caf\u{e9} password 1").unwrap();
        let decomposed = Password::new("cafe\u{301} password 1").unwrap();
        assert!(composed.same_as(&decomposed));
    }

    /// The bytes of the Unicode standard's own decompositions: U+00E9 is e and U+0301, the
    /// ligature U+FB01 is f and i, and U+2460, the circled one, is 1.
    #[test]
    fn a_password_is_the_bytes_of_its_compatibility_decomposition() {
        let password = Password::new("caf\u{e9} \u{fb01}nance \u{2460}").unwrap();
        assert_eq!(password.bytes(), b"cafe\xCC\x81 finance 1");
        // Twelve bytes are counted after the decomposition, not before it.
        assert_eq!(
            Password::new("\u{fb01}\u{fb01}\u{fb01}\u{fb01}\u{fb01}").unwrap_err(),
            StegoError::PasswordShort
        );
        assert!(Password::new("\u{fb01}\u{fb01}\u{fb01}\u{fb01}\u{fb01}\u{fb01}").is_ok());
        // Marks out of order take the order of their classes: U+0316, class 220, before U+0301,
        // class 230; a starter, U+00E9 decomposed, ends a run. Pinned, so that no later crate
        // changes the bytes a password is stretched from.
        let marks = Password::new("a\u{301}\u{316} e\u{301}\u{316}\u{e9}\u{316}").unwrap();
        assert_eq!(
            marks.bytes(),
            b"a\xCC\x96\xCC\x81 e\xCC\x96\xCC\x81e\xCC\x96\xCC\x81"
        );
    }

    #[test]
    fn short_and_control_passwords_are_refused() {
        assert_eq!(
            Password::new("short").unwrap_err(),
            StegoError::PasswordShort
        );
        assert_eq!(
            Password::new("twelve bytes\n!").unwrap_err(),
            StegoError::PasswordCharacter
        );
    }

    /// A password's bytes are what the normalizer's iterator gives, so that no password changes
    /// with the crate that writes them: for every character, and for runs of combining characters
    /// of many classes between starters, ligatures and syllables.
    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "the normalization itself, outside any job"
    )]
    fn the_decomposition_is_the_normalizers_nfkd() {
        use unicode_normalization::UnicodeNormalization;
        let ours = |text: &str| Nfkd::of(text).write().unwrap().as_str().unwrap().to_owned();
        for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
            let text = c.to_string();
            assert_eq!(ours(&text), text.nfkd().collect::<String>(), "{c:?}");
        }
        // Starters, marks of classes 1 to 240, characters that decompose into marks, a
        // ligature of 18 characters and a Hangul syllable.
        let pool = [
            'a',
            'e',
            '\u{301}',
            '\u{316}',
            '\u{334}',
            '\u{5b0}',
            '\u{e38}',
            '\u{345}',
            '\u{344}',
            '\u{1e0b}',
            '\u{fdfa}',
            '\u{ac00}',
            '\u{fb01}',
            '\u{1d15e}',
            '\u{f73}',
            '\u{35c}',
        ];
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..20_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let length = (state % 24) as usize;
            let text: String = (0..length)
                .map(|i| pool[((state >> (i % 16 * 4)) as usize + i) % pool.len()])
                .collect();
            assert_eq!(ours(&text), text.nfkd().collect::<String>(), "{text:?}");
        }
    }

    #[test]
    fn debug_never_shows_the_password() {
        let password = Password::new("a secret password").unwrap();
        assert_eq!(format!("{password:?}"), "Password(redacted)");
    }
}
