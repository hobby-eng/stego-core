//! The strict mode: a job run as secret-protection-core's strict work, on a stack of its own in
//! protected pages, in which every page a secret goes in must be protected as the mode requires,
//! or the job is refused before the first secret byte is written there. That crate refuses its own
//! buffers; this module adds what it does not see: the passwords and messages a host gives, the
//! threads a job starts, and each job's own answer. Every page for a secret the crate makes comes
//! from here.

use crate::StegoError;
use crate::protect::{Guarantee, Nfkd, Secret, StackError, StrictError, WorkArea};
use std::cell::Cell;

thread_local! {
    /// Whether the job running on this thread is strict.
    #[cfg_attr(
        target_os = "android",
        allow(
            clippy::missing_const_for_thread_local,
            reason = "on Android std expands this const initializer into its lazy form, which \
                      Clippy takes for a missing const"
        )
    )]
    static STRICT: Cell<bool> = const { Cell::new(false) };
    /// The first guarantee a strict job found missing where secret-protection-core does not look:
    /// in what the host gave, on a thread the job started, or on a page a test refuses. Its answer,
    /// whatever the job made of it, as that crate's own refusals are.
    #[cfg_attr(
        target_os = "android",
        allow(
            clippy::missing_const_for_thread_local,
            reason = "on Android std expands this const initializer into its lazy form, which \
                      Clippy takes for a missing const"
        )
    )]
    static REFUSED: Cell<Option<Guarantee>> = const { Cell::new(None) };
}

/// What the strict mode requires of a page a secret goes in. Apple's systems keep no single page
/// out of a dump; there the process's own limits on dumps must, which [`strict`] checks.
const GUARANTEES: &[Guarantee] = if cfg!(target_vendor = "apple") {
    &[Guarantee::Locked, Guarantee::OutOfChildren]
} else {
    &[
        Guarantee::Locked,
        Guarantee::OutOfDumps,
        Guarantee::OutOfChildren,
    ]
};

/// Bytes of the stack a strict job runs on, and each thread it starts: several times the deepest
/// frames of a job.
pub(crate) const STACK_BYTES: usize = 1 << 20;

/// Runs `work` in the strict mode: on a stack of its own in locked pages kept out of child
/// processes and dumps, wiped after, where every buffer this crate makes for a secret, and every
/// password and message a job is given, must be protected so too, or the call answers
/// [`StegoError::NotGuaranteed`] before a secret byte goes in. On Apple's systems, which keep no
/// single page out of a dump, the process must write none (both core limits 0); the BSDs' stacks
/// lack protections; WebAssembly gives no such stack. Each job answers a refusal it met. More in
/// docs/TECHNICAL.md.
///
/// # Errors
///
/// What `work` returns, or [`StegoError::NotGuaranteed`] once a page or the stack lacked a
/// protection, [`StegoError::StrictUnavailable`] without a protected stack, or
/// [`StegoError::Memory`] where the system gave no stack.
pub fn strict<R: Send>(
    work: impl FnOnce() -> Result<R, StegoError> + Send,
) -> Result<R, StegoError> {
    // A strict call inside another already runs on its stack, and answers as one job does.
    if required() {
        return job(work);
    }
    #[cfg(target_vendor = "apple")]
    if !crate::protect::core_dumps_off() {
        return Err(StegoError::NotGuaranteed(Guarantee::OutOfDumps));
    }
    let run = || {
        let _scope = Scope::enter();
        answer(work())
    };
    settled(crate::protect::strict(GUARANTEES, STACK_BYTES, run))
}

/// The answer of strict work that gives a job's answer.
fn settled<R>(done: Result<Result<R, StegoError>, StrictError>) -> Result<R, StegoError> {
    match done {
        Ok(done) => done,
        Err(StrictError::NotGuaranteed(guarantee)) => Err(StegoError::NotGuaranteed(guarantee)),
        Err(StrictError::Stack(StackError::Unsupported)) => Err(StegoError::StrictUnavailable),
        Err(_) => Err(StegoError::Memory),
    }
}

/// Runs `work` for a thread a strict job starts, as strict work of its own with what the job
/// requires (`required`, read on the job's thread), and gives back its result, or its panic,
/// which the caller passes on once every thread's refusal is noted, with the first refusal it
/// met. No result where a page was refused there, or where the system gives no protected stack:
/// the job's own thread then does the work, refused only for a page.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn helper<R: Send>(
    required: &[Guarantee],
    work: impl FnOnce() -> R + Send,
) -> (Option<std::thread::Result<R>>, Option<Guarantee>) {
    let ran = std::sync::atomic::AtomicBool::new(false);
    let run = || {
        ran.store(true, std::sync::atomic::Ordering::Relaxed);
        let _scope = Scope::enter();
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
        (done, REFUSED.with(Cell::get))
    };
    match crate::protect::strict(required, STACK_BYTES, run) {
        Ok((done, refusal)) => (Some(done), refusal),
        Err(StrictError::NotGuaranteed(guarantee))
            if ran.load(std::sync::atomic::Ordering::Relaxed) =>
        {
            (None, Some(guarantee))
        }
        Err(_) => (None, None),
    }
}

/// Records on this thread a refusal a helper thread met.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn note_refusal(refusal: Option<Guarantee>) {
    if let Some(guarantee) = refusal {
        refused(guarantee);
    }
}

/// Whether the job running on this thread is strict.
pub(crate) fn required() -> bool {
    STRICT.with(Cell::get)
}

/// Whether the strict job running on this thread was refused a page: its answer is settled, so
/// its next checkpoint stops it.
pub(crate) fn refused_yet() -> bool {
    REFUSED.with(Cell::get).is_some() || crate::protect::strict_refused().is_some()
}

/// Runs one job of the crate's interface. In a strict call it answers a refusal it met itself,
/// whatever it made of it, and is not stopped by one an earlier job met; the call answers both.
/// So it is strict work of its own inside the call's, which secret-protection-core runs in place.
/// In a host's own strict work of that crate the job answers a refusal its threads met as well,
/// and leaves nothing behind on the host's thread.
pub(crate) fn job<R: Send>(
    work: impl FnOnce() -> Result<R, StegoError> + Send,
) -> Result<R, StegoError> {
    /// Gives the enclosing call of this crate back its refusal, with the job's added, when a
    /// panic unwinds too; outside one, what was there before.
    struct Keep(Option<Guarantee>, bool);
    impl Drop for Keep {
        fn drop(&mut self) {
            REFUSED.with(|refused| {
                refused.set(if self.1 {
                    self.0.or(refused.get())
                } else {
                    self.0
                });
            });
        }
    }
    if !strict_work() {
        return work();
    }
    let _keep = Keep(REFUSED.with(|refused| refused.replace(None)), required());
    settled(crate::protect::strict(&[], STACK_BYTES, || answer(work())))
}

/// A refusal is the job's answer: a reading that found no record where a page was refused might
/// have found one, so its answer would mislead.
fn answer<R>(done: Result<R, StegoError>) -> Result<R, StegoError> {
    match REFUSED.with(Cell::get) {
        Some(guarantee) => Err(StegoError::NotGuaranteed(guarantee)),
        None => done,
    }
}

/// Strict for as long as it lives, on this thread, with no refusal yet; it gives back what was
/// there before.
struct Scope(bool, Option<Guarantee>);

impl Scope {
    fn enter() -> Self {
        Self(
            STRICT.with(|strict| strict.replace(true)),
            REFUSED.with(|refused| refused.replace(None)),
        )
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        STRICT.with(|strict| strict.set(self.0));
        REFUSED.with(|refused| refused.set(self.1));
    }
}

/// Records the refusal of a page that lacks `guarantee`, the first one being the job's answer.
fn refused(guarantee: Guarantee) -> StegoError {
    REFUSED.with(|refused| {
        if refused.get().is_none() {
            refused.set(Some(guarantee));
        }
    });
    StegoError::NotGuaranteed(guarantee)
}

/// The first guarantee of the strict mode that pages with these properties lack.
pub(crate) fn lacking(
    locked: bool,
    out_of_dumps: bool,
    out_of_children: bool,
) -> Option<Guarantee> {
    GUARANTEES
        .iter()
        .copied()
        .find(|guarantee| match guarantee {
            Guarantee::Locked => !locked,
            Guarantee::OutOfDumps => !out_of_dumps,
            Guarantee::OutOfChildren => !out_of_children,
            // One a later version adds is not in the list.
            _ => true,
        })
}

/// The first guarantee of the strict mode that the pages of `secret` lack.
pub(crate) fn lacking_in(secret: &Secret) -> Option<Guarantee> {
    lacking(
        secret.is_locked(),
        secret.is_out_of_dumps(),
        secret.is_out_of_children(),
    )
}

/// `length` zero bytes in new pages for a secret; [`StegoError::Memory`] where the system gives
/// none, in a strict job [`StegoError::NotGuaranteed`] for pages it does not protect.
#[allow(
    clippy::disallowed_methods,
    reason = "the place that makes pages for secrets, each admitted"
)]
pub(crate) fn zeroed(length: usize) -> Result<Secret, StegoError> {
    admitted()?;
    Ok(Secret::try_zeroed(length)?)
}

/// An empty buffer for up to `capacity` bytes of a secret, refused as by [`zeroed`].
#[allow(
    clippy::disallowed_methods,
    reason = "the place that makes pages for secrets, each admitted"
)]
pub(crate) fn with_capacity(capacity: usize) -> Result<Secret, StegoError> {
    admitted()?;
    Ok(Secret::try_with_capacity(capacity)?)
}

/// [`zeroed`] for bytes read from a photo already in memory, which bounds their size: like a
/// `Vec`, it ends the process where the system gives no pages. In strict work it asks as
/// [`zeroed`] does, so that a refusal comes back as an error, never as the unwind by which
/// secret-protection-core refuses an infallible constructor, which a host built to abort on a
/// panic would not survive.
#[allow(
    clippy::disallowed_methods,
    reason = "the place that makes pages for secrets, each admitted"
)]
pub(crate) fn zeroed_for_reading(length: usize) -> Result<Secret, StegoError> {
    if strict_work() {
        return out_of_memory_ends(zeroed(length), length);
    }
    admitted()?;
    Ok(Secret::zeroed(length))
}

/// [`with_capacity`] for bytes read from a photo already in memory, as [`zeroed_for_reading`].
#[allow(
    clippy::disallowed_methods,
    reason = "the place that makes pages for secrets, each admitted"
)]
pub(crate) fn with_capacity_for_reading(capacity: usize) -> Result<Secret, StegoError> {
    if strict_work() {
        return out_of_memory_ends(with_capacity(capacity), capacity);
    }
    admitted()?;
    Ok(Secret::with_capacity(capacity))
}

/// Whether this thread runs strict work that requires a protection, this crate's or a host's own
/// through secret-protection-core.
fn strict_work() -> bool {
    required() || !crate::protect::strict_required().is_empty()
}

/// Pages for bytes read from a photo, where the system gave none: the process ends, as a vector's
/// allocation ends it, rather than a reading taking the shortage for a record that does not open.
fn out_of_memory_ends(
    pages: Result<Secret, StegoError>,
    bytes: usize,
) -> Result<Secret, StegoError> {
    match pages {
        Err(StegoError::Memory) => std::alloc::handle_alloc_error(
            std::alloc::Layout::array::<u8>(bytes)
                .unwrap_or_else(|_| std::alloc::Layout::new::<u8>()),
        ),
        other => other,
    }
}

/// A work area of `bytes` bytes for a password's stretch, refused as by [`zeroed`].
#[allow(
    clippy::disallowed_methods,
    reason = "the place that makes pages for secrets, each admitted"
)]
pub(crate) fn work_area(bytes: usize) -> Result<WorkArea, StegoError> {
    admitted()?;
    WorkArea::new(bytes).ok_or_else(|| match crate::protect::strict_refused() {
        Some(guarantee) => StegoError::NotGuaranteed(guarantee),
        None => StegoError::Memory,
    })
}

/// A password's NFKD in new pages, refused as by [`zeroed`].
#[allow(
    clippy::disallowed_methods,
    reason = "the place that makes pages for secrets, each admitted"
)]
pub(crate) fn nfkd(text: Nfkd<'_>) -> Result<Secret, StegoError> {
    admitted()?;
    Ok(text.write()?)
}

/// Whether new pages may be made: secret-protection-core's strict work refuses those it cannot
/// protect itself; in a test whose pages are simulated, the one named is refused here.
#[cfg_attr(
    not(test),
    allow(
        clippy::unnecessary_wraps,
        clippy::missing_const_for_fn,
        reason = "a test's refusal"
    )
)]
fn admitted() -> Result<(), StegoError> {
    #[cfg(test)]
    if required()
        && let Some(false) = tests::simulated()
    {
        return Err(refused(Guarantee::Locked));
    }
    Ok(())
}

/// Refuses, in a strict job, a password or a message the host made in pages that lack a guarantee:
/// made outside a strict call, nothing was required of them.
pub(crate) fn check_given(
    lacking: impl IntoIterator<Item = Option<Guarantee>>,
) -> Result<(), StegoError> {
    if !required() {
        return Ok(());
    }
    // A simulated page stands for each one given, up to the first refused.
    #[cfg(test)]
    let lacking = lacking.into_iter().map(|missing| {
        tests::GIVEN.with(|given| given.set(given.get() + 1));
        match tests::simulated() {
            Some(admit) => (!admit).then_some(Guarantee::Locked),
            None => missing,
        }
    });
    match lacking.into_iter().flatten().next() {
        Some(guarantee) => Err(refused(guarantee)),
        None => Ok(()),
    }
}

#[cfg(test)]
#[cfg_attr(
    target_os = "android",
    allow(
        clippy::missing_const_for_thread_local,
        reason = "on Android std expands the const initializers of thread-locals into their lazy \
                  form, which Clippy takes for a missing const"
    )
)]
pub(crate) mod tests {
    use super::*;
    #[cfg(all(any(unix, windows), feature = "jpeg"))]
    use crate::record::tests::Counter;
    #[cfg(all(any(unix, windows), feature = "jpeg"))]
    use crate::{Content, Cover, Password, Reading, Settings};

    thread_local! {
        /// Pages taken so far, and the one to refuse, in a job whose pages are simulated.
        static SIMULATION: Cell<Option<(usize, Option<usize>)>> = const { Cell::new(None) };
        /// Whether a password's stretch on this thread is a light one.
        static LIGHT: Cell<bool> = const { Cell::new(false) };
        /// Passwords and messages checked on this thread as a strict job's own.
        pub(crate) static GIVEN: Cell<usize> = const { Cell::new(0) };
    }

    /// Whether a password's stretch on this thread takes 64 KiB and one pass, so that a test can
    /// run a job many times.
    pub(crate) fn light_stretch() -> bool {
        LIGHT.with(Cell::get)
    }

    /// Runs `work` with light stretches: the jobs a test compares are all run so.
    pub(crate) fn light<R>(work: impl FnOnce() -> R) -> R {
        let before = LIGHT.with(|light| light.replace(true));
        let done = work();
        LIGHT.with(|light| light.set(before));
        done
    }

    /// In a simulated job, whether the next page is taken: the refusal of a page that
    /// secret-protection-core would refuse for real, at a place the test chooses. The real
    /// pages are checked all the same, and the job's stack is real, and is locked.
    pub(crate) fn simulated() -> Option<bool> {
        SIMULATION.with(|simulation| {
            let (taken, refuse) = simulation.get()?;
            simulation.set(Some((taken + 1, refuse)));
            Some(refuse != Some(taken))
        })
    }

    /// Simulates the pages of the strict job running on this thread: each is taken, but the one
    /// numbered `refuse` from 0. Gives back how many were asked for. Its stretches are light.
    pub(crate) fn simulate<R>(refuse: Option<usize>, work: impl FnOnce() -> R) -> (R, usize) {
        SIMULATION.with(|simulation| simulation.set(Some((0, refuse))));
        let done = light(work);
        let taken = SIMULATION.with(|simulation| simulation.take().map_or(0, |(taken, _)| taken));
        (done, taken)
    }

    /// Whether this process may lock the stacks of a strict job and of two helper threads, with
    /// room to spare. Below the stack itself, as under the 64 KiB of many containers, a strict
    /// call is refused at its stack: that is checked, and the caller skips the rest. A system
    /// whose stacks lack a protection, as the BSDs', refuses every strict call; Apple's systems
    /// refuse it while a crash could write a core dump, which CI turns off before the tests.
    #[cfg(unix)]
    pub(crate) fn room_to_lock() -> bool {
        #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
        {
            assert!(matches!(
                strict(|| Ok(())),
                Err(StegoError::NotGuaranteed(_))
            ));
            false
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let limit = lock_limit();
            if limit < STACK_BYTES as u64 {
                assert_eq!(
                    strict(|| Ok(())),
                    Err(StegoError::NotGuaranteed(Guarantee::Locked))
                );
            }
            limit >= 4 * STACK_BYTES as u64
        }
        #[cfg(target_vendor = "apple")]
        {
            if !crate::protect::core_dumps_off() {
                assert_eq!(
                    strict(|| Ok(())),
                    Err(StegoError::NotGuaranteed(Guarantee::OutOfDumps))
                );
                return false;
            }
            true
        }
    }

    /// The bytes this process may lock: the hard limit, to which secret-protection-core raises the
    /// soft one before its first lock, or no limit where that crate tells none (`CAP_IPC_LOCK` in
    /// the first user namespace, which it checks).
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(crate) fn lock_limit() -> u64 {
        if crate::protect::lockable_bytes().is_none() {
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

    /// A size past the lock limit that the system can still give, for a test of a real refusal;
    /// none where there is no limit or so large a buffer would not be given at all.
    #[cfg(target_os = "linux")]
    pub(crate) fn past_the_lock_limit() -> Option<usize> {
        let past = lock_limit().checked_add(1 << 20)?;
        let room = crate::protect::available_memory().unwrap_or(0);
        (room_to_lock() && past.saturating_mul(2) <= room).then(|| usize::try_from(past).ok())?
    }

    /// Runs `job` in the strict mode with every page taken, then with the first page refused,
    /// every `step`th and the last; each refusal must be the answer of the job and of the call.
    /// With `stops`, a refused job must ask for no page after the refused one. Gives what the
    /// first run gave.
    #[cfg(unix)]
    fn swept<R: Send>(
        (step, stops): (usize, bool),
        job: impl Fn() -> Result<R, StegoError> + Sync,
    ) -> R {
        let refused = StegoError::NotGuaranteed(Guarantee::Locked);
        let run = |refuse: Option<usize>| {
            strict(|| {
                let (done, pages) = simulate(refuse, &job);
                if let Some(refuse) = refuse {
                    assert_eq!(done.as_ref().err(), Some(&refused), "page {refuse}");
                    assert!(
                        !stops || pages == refuse + 1,
                        "page {refuse}: {pages} asked"
                    );
                }
                done.map(|result| (result, pages))
            })
        };
        let (result, pages) = run(None).unwrap();
        for refuse in (0..pages).step_by(step).chain([pages - 1]) {
            let answer = run(Some(refuse)).map(|_| ());
            assert_eq!(answer, Err(refused), "page {refuse} of {pages}");
        }
        result
    }

    #[test]
    fn only_a_strict_job_refuses_pages() {
        let (outside, _) = simulate(Some(0), || zeroed_for_reading(8).is_ok());
        assert!(outside, "nothing is required outside a strict job");
        let scope = Scope::enter();
        let (inside, taken) = simulate(Some(1), || {
            (
                zeroed_for_reading(8).is_ok(),
                zeroed_for_reading(8).unwrap_err(),
                check_given([None, None]).is_ok(),
            )
        });
        assert_eq!(taken, 4);
        let refused = StegoError::NotGuaranteed(Guarantee::Locked);
        assert_eq!(inside, (true, refused, true));
        assert!(refused_yet());
        let (given, taken) = simulate(Some(1), || check_given([None, None, None]));
        assert_eq!(
            (given, taken),
            (Err(refused), 2),
            "refused at the second, the third not seen"
        );
        drop(scope);
        assert!(!required() && !refused_yet());
    }

    /// A refusal the job turned into another answer, as a reading turns one into "nothing
    /// found", is still the answer of the strict call, and of a strict call inside it; a job
    /// without one keeps its own.
    #[cfg(unix)]
    #[test]
    fn a_refused_page_is_the_answer_of_a_strict_call() {
        if !room_to_lock() {
            return;
        }
        let refused = Err(StegoError::NotGuaranteed(Guarantee::Locked));
        let swallow = || {
            simulate(Some(0), || zeroed_for_reading(8).ok());
            Ok("nothing found")
        };
        assert_eq!(strict(swallow), refused);
        let outer = strict(|| {
            let inner = strict(swallow);
            assert_eq!(inner, refused, "the inner call answers the refusal too");
            Ok(())
        });
        assert_eq!(outer, Err(StegoError::NotGuaranteed(Guarantee::Locked)));
        // A strict call inside another is one job: it answers its own refusals, not an earlier
        // job's, which the enclosing call still answers, after a job's panic too.
        let after = strict(|| {
            simulate(Some(0), || zeroed_for_reading(8).ok());
            assert_eq!(strict(|| Ok(7)), Ok(7));
            let fails = || std::panic::resume_unwind(Box::new("a job that fails"));
            let panicked = std::panic::catch_unwind(|| job::<()>(fails));
            assert!(panicked.is_err());
            Ok("the host's own answer")
        });
        assert_eq!(after, refused);
        assert_eq!(strict(|| Ok(7)), Ok(7));
        assert_eq!(
            strict::<()>(|| Err(StegoError::Jpeg)),
            Err(StegoError::Jpeg)
        );
    }

    /// The job runs on a thread of its own, strict there and not on the caller's; a strict call
    /// inside it runs in place.
    #[cfg(unix)]
    #[test]
    fn a_strict_job_runs_on_its_own_stack() {
        if !room_to_lock() {
            return;
        }
        let caller = std::thread::current().id();
        let (thread, strict_there, nested) = strict(|| {
            let thread = std::thread::current().id();
            let nested = strict(|| Ok(std::thread::current().id()))?;
            Ok((thread, required(), nested))
        })
        .unwrap();
        assert_ne!(thread, caller);
        assert_eq!(nested, thread);
        assert!(strict_there);
        assert!(!required());
    }

    /// A strict job writes the files an ordinary one writes, on one thread or on helper threads
    /// of their own protected stacks, and reads them back; wherever a page is refused in reading
    /// a set of 2 of 3 photos, at every fifth page and the last of writing it (whose check reads
    /// too) and of giving the set a fourth photo, the answer is that refusal, never a file or a
    /// reading that found nothing. Writing is sampled, as it is long even with light stretches.
    #[cfg(all(unix, feature = "jpeg"))]
    #[test]
    fn every_refused_page_refuses_the_job() {
        use crate::{Addition, Place, extend, hide, reveal};
        if !room_to_lock() {
            return;
        }
        let photos: Vec<Cover> = (1..=3).map(|seed| noisy(seed, 256)).collect();
        let covers = [&photos[0], &photos[1], &photos[2]];
        let password = Password::new("a public test password").unwrap();
        let message = Content::text("abandon ability able").unwrap();
        let given = crate::Secret {
            content: &message,
            password: &password,
        };
        let settings = Settings {
            needed: Some(2),
            ..Settings::default()
        };
        let ordinary = light(|| hide(&covers, &settings, given, None, &mut Counter(1))).unwrap();
        let two_threads = Settings {
            workers: 2,
            ..settings
        };
        let long = long_text();
        let long = crate::Secret {
            content: &long,
            password: &password,
        };
        let plain = light(|| hide(&covers, &settings, long, None, &mut Counter(1))).unwrap();
        for file in &plain.report().files {
            assert!(work_for_two(file.secret.record_bits));
        }
        let helped = strict(|| {
            simulate(None, || {
                hide(&covers, &two_threads, long, None, &mut Counter(1))
            })
            .0
        });
        assert_eq!(helped.unwrap().files(), plain.files());
        let files = swept((5, false), || {
            hide(&covers, &settings, given, None, &mut Counter(1))
                .map(|written| written.files().to_vec())
        });
        assert_eq!(files, ordinary.files());
        let written: Vec<Cover> = files.into_iter().map(|f| Cover::new(f).unwrap()).collect();
        let two = [&written[1], &written[2]];
        let Reading::Complete(revealed) = swept((1, true), || reveal(&two, &password)) else {
            panic!("the set of two was not read")
        };
        assert!(revealed.content().same_as(&message));
        // In one call each job answers its own refusal: the next reading finds the message.
        let refused = Err(StegoError::NotGuaranteed(Guarantee::Locked));
        let twice = strict(|| {
            let first = simulate(Some(0), || reveal(&two, &password)).0;
            assert_eq!(first.map(|_| ()), refused);
            let second = simulate(None, || reveal(&two, &password)).0;
            assert!(matches!(second, Ok(Reading::Complete(_))));
            Ok(())
        });
        assert_eq!(twice, refused);
        let fresh = noisy(4, 256);
        let addition = Addition {
            photos: &two,
            photo: &fresh,
            password: &password,
            behind: None,
            place: Place::Next,
        };
        let added = swept((5, false), || {
            extend(&addition, &Settings::default(), &mut Counter(5)).map(|e| e.into_file())
        });
        let fourth = Cover::new(added).unwrap();
        let Reading::Complete(again) =
            light(|| reveal(&[&written[0], &fourth], &password)).unwrap()
        else {
            panic!("the new photo does not join the set")
        };
        assert!(again.content().same_as(&message));
    }

    /// The decoy mode and the nested mode answer a refusal too, in writing and in reading the
    /// secret behind the decoy; the first page, every eighth of writing, every fourth of reading
    /// and the last are refused.
    #[cfg(all(unix, feature = "jpeg"))]
    #[test]
    fn the_modes_with_a_decoy_answer_a_refusal_too() {
        use crate::{hide, reveal, reveal_behind};
        if !room_to_lock() {
            return;
        }
        let cover = noisy(5, 384);
        let (key, decoy_key) = (
            Password::new("a public test password").unwrap(),
            Password::new("another public password").unwrap(),
        );
        let (message, shown) = (
            Content::text("abandon ability able").unwrap(),
            Content::text(&"shopping list: milk, bread, eggs. ".repeat(20)).unwrap(),
        );
        let given = crate::Secret {
            content: &message,
            password: &key,
        };
        let decoy = crate::Secret {
            content: &shown,
            password: &decoy_key,
        };
        for profile in ["decoy/grow1/juniward", "nested/frozen1/juniward"] {
            let settings = Settings::from_profile(profile).unwrap();
            let files = swept((8, false), || {
                hide(&[&cover], &settings, given, Some(decoy), &mut Counter(1))
                    .map(|written| written.files().to_vec())
            });
            let back = Cover::new(files[0].clone()).unwrap();
            let read = swept((4, false), || {
                if profile.starts_with("nested") {
                    reveal_behind(&[&back], &decoy_key, &key)
                } else {
                    reveal(&[&back], &key)
                }
            });
            let Reading::Complete(found) = read else {
                panic!("{profile}: the secret was not read")
            };
            assert!(found.content().same_as(&message), "{profile}");
        }
    }

    /// A meter outside any job, as the cost models' and coders' own entry points use, goes on
    /// after a refusal; a job's checkpoint stops.
    #[test]
    fn only_a_jobs_checkpoint_stops_after_a_refusal() {
        let scope = Scope::enter();
        simulate(Some(0), || zeroed_for_reading(8).ok());
        assert!(crate::progress::Meter::idle().check().is_ok());
        assert!(crate::progress::check(&crate::progress::Unmonitored).is_err());
        drop(scope);
        assert!(crate::progress::check(&crate::progress::Unmonitored).is_ok());
    }

    /// Writing checks the message and the password it is given, and those of a decoy, before
    /// anything else.
    #[cfg(all(unix, feature = "jpeg"))]
    #[test]
    fn writing_checks_what_it_is_given() {
        use crate::hide;
        use std::sync::atomic::{AtomicUsize, Ordering};
        if !room_to_lock() {
            return;
        }
        let cover = noisy(8, 384);
        let (key, decoy_key) = (
            Password::new("a public test password").unwrap(),
            Password::new("another public password").unwrap(),
        );
        let (message, shown) = (
            Content::text("abandon ability able").unwrap(),
            Content::text(&"shopping list: milk, bread, eggs. ".repeat(20)).unwrap(),
        );
        let given = crate::Secret {
            content: &message,
            password: &key,
        };
        let decoy = crate::Secret {
            content: &shown,
            password: &decoy_key,
        };
        let decoys = Settings::from_profile("decoy/grow1/juniward").unwrap();
        for (settings, with, checked) in [(Settings::default(), None, 2), (decoys, Some(decoy), 4)]
        {
            // Refused at its page k, the job has looked at k + 1 given inputs, up to all of
            // them: its first pages are the inputs it is given, every one of them.
            for refuse in 0..=checked {
                let seen = AtomicUsize::new(usize::MAX);
                let refused = strict(|| {
                    let (written, _) = simulate(Some(refuse), || {
                        hide(&[&cover], &settings, given, with, &mut Counter(1))
                    });
                    seen.store(GIVEN.with(Cell::get), Ordering::Relaxed);
                    written.map(|_| ())
                });
                assert_eq!(refused, Err(StegoError::NotGuaranteed(Guarantee::Locked)));
                let count = seen.load(Ordering::Relaxed);
                assert_eq!(
                    count,
                    (refuse + 1).min(checked),
                    "page {refuse} of {checked}"
                );
            }
        }
    }

    /// A strict job checks each password it is given before any work: refused there, it starts
    /// no stretch.
    #[cfg(all(unix, feature = "jpeg"))]
    #[test]
    fn given_passwords_are_checked_before_any_stretch() {
        use crate::progress::{Step, tests::Recorder};
        use crate::{Addition, Place, extend_monitored, reveal_behind_monitored, reveal_monitored};
        if !room_to_lock() {
            return;
        }
        let (cover, fresh) = (noisy(6, 256), noisy(7, 256));
        let photos = [&cover];
        let key = Password::new("a public test password").unwrap();
        let other = Password::new("another public password").unwrap();
        let addition = Addition {
            photos: &photos,
            photo: &fresh,
            password: &key,
            behind: Some(&other),
            place: Place::Next,
        };
        type Job<'a> = &'a (dyn Fn(&Recorder) -> Result<(), StegoError> + Sync);
        let jobs: [(Job<'_>, usize); 3] = [
            (&|seen| reveal_monitored(&photos, &key, seen).map(|_| ()), 1),
            (
                &|seen| reveal_behind_monitored(&photos, &other, &key, seen).map(|_| ()),
                2,
            ),
            (
                &|seen| {
                    extend_monitored(&addition, &Settings::default(), &mut Counter(1), seen)
                        .map(|_| ())
                },
                2,
            ),
        ];
        for (number, (job, given)) in jobs.into_iter().enumerate() {
            for refuse in 0..given {
                let seen = Recorder::new(None);
                let answer = strict(|| simulate(Some(refuse), || job(&seen)).0);
                assert_eq!(answer, Err(StegoError::NotGuaranteed(Guarantee::Locked)));
                let stretched = seen
                    .seen
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|p| p.step == Step::Stretch);
                assert!(!stretched, "job {number}, password {refuse}");
            }
        }
    }

    /// A textured 4:4:4 photo of `side` by `side` pixels: gradients and noise from `seed`.
    #[cfg(all(any(unix, windows), feature = "jpeg"))]
    fn noisy(seed: u64, side: u16) -> Cover {
        let width = usize::from(side);
        let mut state = seed;
        let pixels: Vec<u8> = (0..width * width * 3)
            .map(|i: usize| {
                state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let noise = (state ^ (state >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 59;
                ((i / 3 % width + i / (3 * width)) % 200) as u8 + noise as u8
            })
            .collect();
        let mut bytes = Vec::new();
        let mut encoder = jpeg_encoder::Encoder::new(&mut bytes, 90);
        encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
        encoder
            .encode(&pixels, side, side, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        Cover::new(bytes).unwrap()
    }

    /// A public text long enough to give a second thread work in every photo of a set of two.
    #[cfg(all(any(unix, windows), feature = "jpeg"))]
    fn long_text() -> Content {
        Content::text(&"abandon ability able ".repeat(20)).unwrap()
    }

    /// Whether each layer of a record of `bits` bits, half of them, is more than one trellis
    /// segment: a thread solves whole segments.
    #[cfg(all(any(unix, windows), feature = "jpeg"))]
    const fn work_for_two(bits: usize) -> bool {
        bits / 2 > crate::algorithm::stc::SEGMENT_BITS
    }

    /// Where the system protects the pages, a strict job takes them as they are.
    #[cfg(target_os = "linux")]
    #[test]
    fn protected_pages_are_taken() {
        if !room_to_lock() {
            return;
        }
        let taken = strict(|| zeroed(64).map(|secret| secret.as_bytes().len()));
        assert_eq!(taken, Ok(64));
    }

    /// Pages past the lock limit are refused by secret-protection-core itself, with no test's
    /// simulation: the job that asked for them answers the refusal, a later job in the same call
    /// its own answer, and the call the refusal. It skips where no limit applies, or where so
    /// large a buffer would not be given at all ([`past_the_lock_limit`]).
    #[cfg(target_os = "linux")]
    #[test]
    fn pages_past_the_lock_limit_are_refused_for_real() {
        let Some(past) = past_the_lock_limit() else {
            return;
        };
        let refused = Err(StegoError::NotGuaranteed(Guarantee::Locked));
        let call = strict(|| {
            assert_eq!(job(|| zeroed(past).map(|_| ())), refused);
            assert_eq!(job(|| Ok(7)), Ok(7));
            Ok(())
        });
        assert_eq!(call, refused);
    }

    /// Windows gives a strict job a stack of its own, locked and kept out of error reports, and
    /// protected pages; a refusal there, as of a password made outside, is its answer.
    #[cfg(windows)]
    #[test]
    fn windows_runs_a_strict_job() {
        let caller = std::thread::current().id();
        let (thread, taken) = strict(|| {
            let taken = zeroed(64)?.as_bytes().len();
            Ok((std::thread::current().id(), taken))
        })
        .unwrap();
        assert_ne!(thread, caller);
        assert_eq!(taken, 64);
        let refused = strict(|| check_given([Some(Guarantee::Locked)]));
        assert_eq!(refused, Err(StegoError::NotGuaranteed(Guarantee::Locked)));
    }

    /// A whole strict job on Windows: a message written into a photo, on two threads, and read
    /// back, as an ordinary job writes and reads it.
    #[cfg(all(windows, feature = "jpeg"))]
    #[test]
    fn windows_writes_and_reads_in_a_strict_job() {
        use crate::{hide, reveal};
        let cover = noisy(9, 256);
        let password = Password::new("a public test password").unwrap();
        let message = long_text();
        let given = crate::Secret {
            content: &message,
            password: &password,
        };
        let settings = Settings {
            workers: 2,
            ..Settings::default()
        };
        let write = || hide(&[&cover], &settings, given, None, &mut Counter(1));
        let ordinary = light(write).unwrap();
        assert!(work_for_two(ordinary.report().files[0].secret.record_bits));
        let written = strict(|| light(write)).unwrap();
        assert_eq!(written.files(), ordinary.files());
        let back = Cover::new(written.files()[0].clone()).unwrap();
        let Reading::Complete(found) = strict(|| light(|| reveal(&[&back], &password))).unwrap()
        else {
            panic!("the message was not read back")
        };
        assert!(found.content().same_as(&message));
    }

    #[test]
    fn the_first_lacking_guarantee_is_named() {
        assert_eq!(lacking(true, true, true), None);
        assert_eq!(lacking(false, false, false), Some(Guarantee::Locked));
        assert_eq!(lacking(true, true, false), Some(Guarantee::OutOfChildren));
        let dumps = lacking(true, false, true);
        assert_eq!(
            dumps,
            (!cfg!(target_vendor = "apple")).then_some(Guarantee::OutOfDumps)
        );
    }
}
