//! What a long job tells its host as it goes, and the host's way to stop it: a job calls the
//! host's [`Monitor`] at checkpoints from whichever of its threads does the work, and returns
//! [`crate::StegoError::Stopped`] at the first checkpoint after the host asks.

use std::sync::{Mutex, PoisonError};

/// A step of a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Stretching a password (Argon2id). It runs to its end; a stop takes effect after it.
    Stretch,
    /// Pricing every site of a photo with the cost model, in sites.
    Price,
    /// The trellis placing the records into a photo, in trellis columns, both passes counted.
    Code,
    /// Coding the changed photo into its new file. Where the photo keeps its length, the fix of
    /// that length counts its work in coded units, its whole not known (0), and stops at a
    /// request; a plain coding runs to its end.
    Save,
    /// Reading the new files back with each password, in rules tried; opening each new file
    /// first runs to its end.
    Check,
    /// Reading a photo, in rules tried: every layer's rules of that photo.
    Read,
}

/// Where a job is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    /// The step.
    pub step: Step,
    /// The photo the step works on, from 0.
    pub photo: usize,
    /// The photos of the job.
    pub photos: usize,
    /// The step's work done so far, in its own units.
    pub done: u64,
    /// The step's whole work; 0 when it cannot be counted, as for a password's stretch.
    pub whole: u64,
}

/// A host's view of a long job. A job calls it from its own threads, so it must be shareable
/// between threads; a host that shows progress in another thread keeps the latest [`Progress`]
/// and a stop request in atomics or a channel. A browser module runs on one thread and may keep
/// its script's callback in a thread-local. Progress shows where a reading found its record, its
/// layer and rule, as the report does; a host shows it and keeps it out of logs.
pub trait Monitor: Sync {
    /// Where the job is now. Calls for one run of a step arrive one at a time, its `done` never
    /// falling; the next run, such as the next photo's, starts again from 0.
    fn progress(&self, at: Progress);

    /// Whether the host asked the job to stop. A stopped job keeps nothing: no file is returned,
    /// and its secrets are wiped as on any error. A stop asked after the job's last checkpoint
    /// comes too late: the job returns its result.
    fn stopped(&self) -> bool;
}

/// A monitor that is told nothing and never stops a job, for the entry points without one.
pub(crate) struct Unmonitored;

impl Monitor for Unmonitored {
    fn progress(&self, _: Progress) {}

    fn stopped(&self) -> bool {
        false
    }
}

/// The host asked the job to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stopped;

/// Fails when the host asked to stop, telling it nothing: for work before a job's first step. A
/// strict job that was refused a page stops too, its answer settled.
pub(crate) fn check(monitor: &dyn Monitor) -> Result<(), Stopped> {
    if crate::strict::refused_yet() || monitor.stopped() {
        Err(Stopped)
    } else {
        Ok(())
    }
}

impl From<Stopped> for crate::StegoError {
    fn from(_: Stopped) -> Self {
        Self::Stopped
    }
}

impl From<Stopped> for crate::algorithm::stc::StcError {
    fn from(_: Stopped) -> Self {
        Self::Stopped
    }
}

impl From<Stopped> for crate::algorithm::model::CostError {
    fn from(_: Stopped) -> Self {
        Self::Stopped
    }
}

/// One step of a job as its host sees it: counts the step's work, shared by the step's threads,
/// and passes on the host's request to stop. The count is reported under its lock, so that the
/// host sees it grow in order.
pub(crate) struct Meter<'a> {
    monitor: &'a dyn Monitor,
    step: Step,
    photo: usize,
    photos: usize,
    whole: u64,
    done: Mutex<u64>,
    /// Outside any job: it neither stops nor follows a strict job's refusal.
    idle: bool,
}

impl<'a> Meter<'a> {
    /// Starts `step` of photo `photo` of `photos`, whose work is `whole` units, and tells the host.
    pub(crate) fn start(
        monitor: &'a dyn Monitor,
        step: Step,
        (photo, photos): (usize, usize),
        whole: u64,
    ) -> Result<Self, Stopped> {
        let meter = Self {
            monitor,
            step,
            photo,
            photos,
            whole,
            done: Mutex::new(0),
            idle: false,
        };
        meter.add(0)?;
        Ok(meter)
    }

    /// A meter for work outside a host's job: it tells nobody and never stops.
    pub(crate) const fn idle() -> Meter<'static> {
        Meter {
            monitor: &Unmonitored,
            step: Step::Code,
            photo: 0,
            photos: 1,
            whole: 0,
            done: Mutex::new(0),
            idle: true,
        }
    }

    /// `work` more units of the step are done; fails when the host asked to stop.
    pub(crate) fn add(&self, work: u64) -> Result<(), Stopped> {
        {
            // A host's panic in an earlier report leaves the count as it was.
            let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
            *done = done.saturating_add(work);
            self.monitor.progress(Progress {
                step: self.step,
                photo: self.photo,
                photos: self.photos,
                done: if self.whole == 0 {
                    *done
                } else {
                    (*done).min(self.whole)
                },
                whole: self.whole,
            });
        }
        self.check()
    }

    /// Fails when the host asked to stop; tells it nothing.
    pub(crate) fn check(&self) -> Result<(), Stopped> {
        if self.idle {
            return Ok(());
        }
        check(self.monitor)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test code")]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Keeps every report and stops the job at the `stop_at`-th check.
    pub(crate) struct Recorder {
        pub(crate) seen: Mutex<Vec<Progress>>,
        pub(crate) stop_at: Option<usize>,
        checks: AtomicU64,
    }

    impl Recorder {
        pub(crate) fn new(stop_at: Option<usize>) -> Self {
            Self {
                seen: Mutex::new(Vec::new()),
                stop_at,
                checks: AtomicU64::new(0),
            }
        }
    }

    impl Monitor for Recorder {
        fn progress(&self, at: Progress) {
            if let Ok(mut seen) = self.seen.lock() {
                seen.push(at);
            }
        }

        fn stopped(&self) -> bool {
            let check = self.checks.fetch_add(1, Ordering::Relaxed) as usize;
            self.stop_at.is_some_and(|at| check >= at)
        }
    }

    #[test]
    fn a_meter_counts_its_work_within_the_whole_and_passes_the_stop_on() {
        let recorder = Recorder::new(Some(3));
        let meter = Meter::start(&recorder, Step::Code, (1, 2), 10).unwrap();
        assert!(meter.add(4).is_ok());
        assert!(meter.add(9).is_ok());
        assert_eq!(meter.add(1), Err(Stopped));
        let seen = recorder.seen.lock().unwrap();
        let done: Vec<u64> = seen.iter().map(|p| p.done).collect();
        assert_eq!(done, [0, 4, 10, 10]);
        assert!(
            seen.iter()
                .all(|p| (p.step, p.photo, p.photos, p.whole) == (Step::Code, 1, 2, 10))
        );
        assert!(Meter::idle().add(u64::MAX).is_ok());
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(
        clippy::disallowed_methods,
        reason = "a meter shared by threads, as trellis segments share it"
    )]
    fn reports_from_several_threads_arrive_in_order() {
        let recorder = Recorder::new(None);
        let meter = Meter::start(&recorder, Step::Code, (0, 1), 4000).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..1000 {
                        meter.add(1).unwrap();
                    }
                });
            }
        });
        let seen = recorder.seen.lock().unwrap();
        assert!(seen.windows(2).all(|w| w[0].done <= w[1].done));
        assert_eq!(seen.last().unwrap().done, 4000);
    }
}
