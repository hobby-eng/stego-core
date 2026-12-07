//! The strict mode under this system's own limits, in a test process of its own. Linux only: it
//! reads the lock limit from /proc.
#![cfg(feature = "jpeg")]
#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/photos.rs"]
mod photos;

use photos::{TestRandom, photo};
use stego_core::protect::Guarantee;
use stego_core::{Content, Password, Reading, Secret, Settings, StegoError, hide, reveal, strict};

/// The process's limit on locked memory in bytes, from the kernel's list of its limits: the hard
/// one, to which secret-protection-core raises the soft one before its first lock, or none where
/// that crate tells none (`CAP_IPC_LOCK` in the first user namespace, which it checks).
fn locked_limit() -> u64 {
    if stego_core::protect::lockable_bytes().is_none() {
        return u64::MAX;
    }
    let limits = std::fs::read_to_string("/proc/self/limits").unwrap();
    let line = limits
        .lines()
        .find(|line| line.starts_with("Max locked memory"))
        .unwrap();
    line.split_whitespace()
        .nth(4)
        .unwrap()
        .parse()
        .unwrap_or(u64::MAX)
}

/// The stack of a strict job, which the system must lock first (`STACK_BYTES` in src/strict.rs).
const STACK: u64 = 1 << 20;

/// A password and a message made in strict calls, then a job. Below the stack's own size, as
/// under the 64 KiB of many containers, nothing strict runs; just above it the stack may leave no
/// room for their pages. Below the stretch's memory, as under the usual 8 MiB, the job is
/// refused for want of locked pages rather than run with less. Where the limit takes the stretch,
/// the stack and the secrets with room to spare, it writes what an ordinary job writes and reads
/// it back; just above the stretch either may happen.
#[test]
fn a_strict_job_runs_only_in_protected_memory() {
    let limit = locked_limit();
    let refused = StegoError::NotGuaranteed(Guarantee::Locked);
    let key = strict(|| Password::new("a public test password"));
    let message = strict(|| Content::text("abandon ability able"));
    if limit < STACK {
        assert_eq!((key.unwrap_err(), message.unwrap_err()), (refused, refused));
        return;
    }
    if limit < 2 * STACK {
        assert!(key.is_ok() || key.as_ref().err() == Some(&refused));
        assert!(message.as_ref().is_ok() || message.as_ref().err() == Some(&refused));
        return;
    }
    let (key, message) = (key.unwrap(), message.unwrap());
    let cover = photo(256, 256, 1);
    let given = Secret {
        content: &message,
        password: &key,
    };
    let settings = Settings::default();
    let written = strict(|| hide(&[&cover], &settings, given, None, &mut TestRandom(1)));
    let stretch = u64::from(key.work().memory_kib()) * 1024;
    if limit < stretch {
        assert_eq!(written.unwrap_err(), refused);
        return;
    }
    if limit < stretch + 4 * STACK {
        assert!(matches!(
            written,
            Ok(_) | Err(StegoError::NotGuaranteed(Guarantee::Locked))
        ));
        return;
    }
    let ordinary = hide(&[&cover], &settings, given, None, &mut TestRandom(1)).unwrap();
    let files = written.unwrap().files().to_vec();
    assert_eq!(files, ordinary.files());
    let back = stego_core::Cover::new(files[0].clone()).unwrap();
    let Reading::Complete(found) = strict(|| reveal(&[&back], &key)).unwrap() else {
        panic!("the strict job did not read its own photo")
    };
    assert!(found.content().as_text() == Some("abandon ability able"));
}
