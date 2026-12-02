//! Plaintext and key material on their way between a caller's content and the encrypted records,
//! and the ciphertext of a set. Every such run of bytes lies in protected pages, as the content and
//! the keys themselves do.

use crate::StegoError;
use crate::protect::Secret;
use crate::report::Locking;
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Buffers of secrets, and password stretches, that this process got unlocked pages for: beyond
/// the lock limit pages are given all the same, and can reach swap.
static UNLOCKED: AtomicUsize = AtomicUsize::new(0);
static STRETCHES_UNLOCKED: AtomicUsize = AtomicUsize::new(0);

/// Counts a buffer of secrets whose pages were not locked.
pub(crate) fn note(locked: bool) {
    if !locked {
        UNLOCKED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Counts a password stretch whose work area was not locked.
pub(crate) fn note_stretch(locked: bool) {
    if !locked {
        STRETCHES_UNLOCKED.fetch_add(1, Ordering::Relaxed);
    }
}

/// The counts when a job starts, to tell afterwards whether its memory stayed locked.
pub(crate) struct Watch(usize, usize);

impl Watch {
    pub(crate) fn start() -> Self {
        Self(
            UNLOCKED.load(Ordering::Relaxed),
            STRETCHES_UNLOCKED.load(Ordering::Relaxed),
        )
    }

    /// What stayed locked since the start; `owners` says whether the caller's own buffers are.
    pub(crate) fn locking(&self, owners: bool) -> Locking {
        Locking {
            secrets: owners && UNLOCKED.load(Ordering::Relaxed) == self.0,
            stretch: STRETCHES_UNLOCKED.load(Ordering::Relaxed) == self.1,
        }
    }
}

/// Whether `a` and `b` hold the same bytes, looking at every byte whichever differs.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    let differ = a.iter().zip(b).fold(0, |differ, (x, y)| differ | (x ^ y));
    a.len() == b.len() && std::hint::black_box(differ) == 0
}

/// Bytes of plaintext, a key or ciphertext in pages of their own: locked where the system allows,
/// out of core dumps and child processes, wiped when dropped. Its `Debug` text hides them, and two
/// are compared without stopping at the first difference.
pub(crate) struct Plain(Secret);

impl Plain {
    /// `length` zero bytes, to be written in place. Fails with [`StegoError::Memory`] where the
    /// system gives no pages, as for a message too large, rather than ending the host's process,
    /// and in a strict job with [`StegoError::NotGuaranteed`] for pages it does not protect.
    pub(crate) fn zeros(length: usize) -> Result<Self, StegoError> {
        let secret = crate::strict::zeroed(length)?;
        note(secret.is_locked());
        Ok(Self(secret))
    }

    /// The bytes of `pieces`, one after another; fails as [`Plain::zeros`] does.
    pub(crate) fn gathered(pieces: &[&[u8]]) -> Result<Self, StegoError> {
        let mut plain = Self::zeros(pieces.iter().map(|piece| piece.len()).sum())?;
        plain.fill(pieces);
        Ok(plain)
    }

    /// The bytes of `pieces` read from a photo already in memory, which bounds their size: like a
    /// `Vec`, it ends the process where the system gives no pages. A strict job refuses pages it
    /// does not protect, as [`Plain::zeros`] does.
    pub(crate) fn read_from(pieces: &[&[u8]]) -> Result<Self, StegoError> {
        let length = pieces.iter().map(|piece| piece.len()).sum();
        let mut plain = Self(crate::strict::zeroed_for_reading(length)?);
        note(plain.0.is_locked());
        plain.fill(pieces);
        Ok(plain)
    }

    /// Writes `pieces` one after another from the start; their lengths add up to the length.
    fn fill(&mut self, pieces: &[&[u8]]) {
        let mut rest = &mut **self;
        for piece in pieces {
            let (front, after) = rest.split_at_mut(piece.len());
            front.copy_from_slice(piece);
            rest = after;
        }
    }

    /// The bytes.
    pub(crate) fn as_slice(&self) -> &[u8] {
        self
    }

    /// The bytes, to change in place.
    pub(crate) fn as_mut_slice(&mut self) -> &mut [u8] {
        self
    }

    /// Cuts the bytes to `length`, wiping what is cut; a longer `length` changes nothing.
    pub(crate) fn truncate(&mut self, length: usize) {
        self.0.truncate(length);
    }
}

impl Deref for Plain {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl DerefMut for Plain {
    fn deref_mut(&mut self) -> &mut [u8] {
        self.0.as_mut_bytes()
    }
}

impl fmt::Debug for Plain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Plain({} bytes, hidden)", self.len())
    }
}

impl PartialEq for Plain {
    /// Every byte is looked at, whichever differs.
    fn eq(&self, other: &Self) -> bool {
        same(self, other)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::progress::{Monitor, Progress, Step};
    #[cfg(target_os = "linux")]
    use std::sync::atomic::AtomicBool;

    /// How deep below a test's frame [`stack_holds`] searches: four times what a clearing covers.
    #[cfg(target_os = "linux")]
    pub(crate) const SEARCHED: usize = 4 * crate::protect::CLEARED_STACK_BYTES;

    /// Whether the stack below this frame, as deep as [`SEARCHED`], holds one of `needles`; read
    /// through the kernel, as Rust may not read memory that no value was written to.
    #[cfg(target_os = "linux")]
    #[inline(never)]
    #[allow(
        clippy::disallowed_types,
        reason = "a test reads its own stack through /proc/self/mem"
    )]
    pub(crate) fn stack_holds(needles: &[&[u8]]) -> bool {
        use std::os::unix::fs::FileExt as _;
        let frame = 0_u8;
        let end = std::hint::black_box(&raw const frame) as usize;
        let mut below = vec![0_u8; SEARCHED];
        let memory = std::fs::File::open("/proc/self/mem").unwrap();
        memory
            .read_exact_at(&mut below, (end - SEARCHED) as u64)
            .unwrap();
        needles
            .iter()
            .any(|needle| below.windows(needle.len()).any(|bytes| bytes == *needle))
    }

    /// Stops a job at the first progress it reports after its first password's stretch starts: the
    /// next step, or the next password's stretch, right after that password's keys are made.
    #[cfg(target_os = "linux")]
    #[derive(Default)]
    pub(crate) struct AfterStretch {
        stretched: AtomicBool,
        after: AtomicBool,
    }

    #[cfg(target_os = "linux")]
    impl Monitor for AfterStretch {
        fn progress(&self, at: Progress) {
            if self.stretched.load(Ordering::Relaxed) {
                self.after.store(true, Ordering::Relaxed);
            } else if at.step == Step::Stretch {
                self.stretched.store(true, Ordering::Relaxed);
            }
        }

        fn stopped(&self) -> bool {
            self.after.load(Ordering::Relaxed)
        }
    }

    #[test]
    fn pieces_are_gathered_in_their_order_and_hidden_in_debug_text() {
        let plain = Plain::gathered(&[b"ab", b"", b"cde"]).unwrap();
        assert_eq!(&*plain, b"abcde");
        assert_eq!(format!("{plain:?}"), "Plain(5 bytes, hidden)");
        assert!(Plain::gathered(&[]).unwrap().is_empty());
        assert_eq!(&*Plain::read_from(&[b"ab", b"", b"cde"]).unwrap(), b"abcde");
    }

    #[test]
    fn two_are_equal_only_with_the_same_bytes_and_length() {
        let gathered = |pieces: &[&[u8]]| Plain::gathered(pieces).unwrap();
        let plain = gathered(&[b"abc"]);
        assert!(plain == gathered(&[b"a", b"bc"]));
        assert!(plain != gathered(&[b"abd"]) && plain != gathered(&[b"ab"]));
    }

    #[test]
    fn a_size_the_system_cannot_give_is_refused_and_the_process_goes_on() {
        assert_eq!(Plain::zeros(usize::MAX).unwrap_err(), StegoError::Memory);
        assert_eq!(
            Plain::zeros(isize::MAX as usize).unwrap_err(),
            StegoError::Memory
        );
    }

    #[test]
    fn a_job_sees_a_buffer_left_unlocked_while_it_ran() {
        let watch = Watch::start();
        assert!(!watch.locking(false).secrets);
        note(true);
        note_stretch(true);
        assert!(
            watch.locking(true)
                == Locking {
                    secrets: true,
                    stretch: true
                }
        );
        note(false);
        note_stretch(false);
        let locking = watch.locking(true);
        assert!(!locking.secrets && !locking.stretch);
    }

    #[test]
    fn its_bytes_lie_in_pages_kept_out_of_core_dumps() {
        let mut plain = Plain::zeros(64).unwrap();
        plain[63] = 7;
        assert!(plain.0.is_out_of_dumps() || !cfg!(target_os = "linux"));
    }
}
