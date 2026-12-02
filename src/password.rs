//! Record passwords: NFKD-normalized UTF-8 in a wiped owner (CORE-24).

use crate::StegoError;
use crate::keys::WorkFactor;
use crate::protect::Secret;
use std::fmt;
use unicode_normalization::char::{canonical_combining_class, decompose_compatible};
use zeroize::Zeroizing;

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
        // The normalizer keeps the characters it composes on the stack, which is cleared after.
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
        // Counted first, then decomposed and put in order on the stack, as the normalizer's own
        // iterator would keep the characters it is still ordering in the allocator's memory.
        let mut length = 0;
        for c in text.chars() {
            decompose_compatible(c, |d| length += d.len_utf8());
        }
        if length < PASSWORD_MIN {
            return Err(StegoError::PasswordShort);
        }
        if length > PASSWORD_MAX {
            return Err(StegoError::PasswordLong);
        }
        let mut chars = Zeroizing::new(['\0'; PASSWORD_MAX]);
        let count = decomposed(text, &mut chars[..]);
        let mut locked = crate::strict::with_capacity(length)?;
        crate::plain::note(locked.is_locked());
        let mut buffer = Zeroizing::new([0; 4]);
        for c in &chars[..count] {
            locked.push(c.encode_utf8(&mut *buffer).as_bytes())?;
        }
        Ok(Self {
            bytes: locked,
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

/// The NFKD of `text` in `out`, whose length it returns: each character's compatibility
/// decomposition, then Unicode's canonical ordering, by which a run of combining characters
/// takes the order of their classes, the text's order kept within a class. `out` holds every
/// character: the caller counted them.
fn decomposed(text: &str, out: &mut [char]) -> usize {
    let mut count = 0;
    for c in text.chars() {
        decompose_compatible(c, |d| {
            out[count] = d;
            count += 1;
        });
    }
    let chars = &mut out[..count];
    for i in 1..chars.len() {
        let c = chars[i];
        let class = canonical_combining_class(c);
        let mut place = i;
        // A starter, class 0, ends the run; it never moves, nor does anything move past it.
        while place > 0 && class != 0 && canonical_combining_class(chars[place - 1]) > class {
            chars[place] = chars[place - 1];
            place -= 1;
        }
        chars[place] = c;
    }
    count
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

    /// The decomposition gives what the normalizer's iterator gives: for every character, and
    /// for runs of combining characters of many classes between starters, ligatures and syllables.
    #[test]
    fn the_decomposition_is_the_normalizers_nfkd() {
        use unicode_normalization::UnicodeNormalization;
        let ours = |text: &str| {
            let mut out = vec!['\0'; text.chars().count() * 18];
            let count = decomposed(text, &mut out);
            out[..count].iter().collect::<String>()
        };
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
