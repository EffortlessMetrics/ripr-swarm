//! One long-lived thread for every LSP analysis refresh.
//!
//! Refreshes used to run through `tokio::task::spawn_blocking`, which hands
//! each one to whichever blocking-pool thread is free. glibc gives each
//! thread its own malloc arena and keeps freed pages in it, so after a few
//! refreshes landed on different threads the server held one analysis peak
//! per arena: on ripr-swarm's 15-commit diff RSS grew from ~590 MB after the
//! first refresh to ~1.15 GB after the second, while a single-arena run stayed
//! at ~635 MB. Running every refresh on one thread keeps it in one arena.
//!
//! Refreshes are already serialized by the scheduler's execution gate, so a
//! single thread costs no concurrency. A job that panics fails only its own
//! caller, as with `spawn_blocking`: the thread catches the unwind and goes on
//! to the jobs queued behind it. If the thread is ever gone, the next job
//! starts a fresh one.

use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

type Job = Box<dyn FnOnce() + Send + 'static>;

#[cfg(test)]
pub(super) type RecordedThread = (std::thread::ThreadId, Option<String>);

/// How long a server that is about to exit waits for a cancelled analysis to
/// stop. Cancellation reaches a running Git child within one poll interval, so
/// this is only spent when the analysis is between checkpoints.
const EXIT_WAIT: Duration = Duration::from_secs(1);

/// Jobs that were accepted and have neither finished nor been dropped.
#[derive(Default)]
struct UnfinishedJobs {
    count: Mutex<usize>,
    changed: Condvar,
}

/// Counts one job until it is dropped, which also covers a job that panics or
/// never runs.
struct UnfinishedJob(Arc<UnfinishedJobs>);

impl UnfinishedJob {
    fn start(jobs: &Arc<UnfinishedJobs>) -> Self {
        *lock_ignoring_poison(&jobs.count) += 1;
        Self(Arc::clone(jobs))
    }
}

impl Drop for UnfinishedJob {
    fn drop(&mut self) {
        *lock_ignoring_poison(&self.0.count) -= 1;
        self.0.changed.notify_all();
    }
}

pub(super) struct AnalysisThread {
    sender: Mutex<Option<mpsc::Sender<Job>>>,
    unfinished: Arc<UnfinishedJobs>,
    /// Identity and name of the thread that ran each job, so backend tests
    /// can prove refreshes reach this one thread rather than the blocking
    /// pool (#6632).
    #[cfg(test)]
    job_threads: Arc<Mutex<Vec<RecordedThread>>>,
}

impl Default for AnalysisThread {
    fn default() -> Self {
        Self {
            sender: Mutex::new(None),
            unfinished: Arc::default(),
            #[cfg(test)]
            job_threads: Arc::default(),
        }
    }
}

impl AnalysisThread {
    /// Runs `job` on the analysis thread and waits for its result without
    /// blocking the async runtime.
    pub(super) async fn run<T, F>(&self, job: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let (result_sender, result) = tokio::sync::oneshot::channel();
        #[cfg(test)]
        let job_threads = Arc::clone(&self.job_threads);
        let unfinished = UnfinishedJob::start(&self.unfinished);
        self.submit(Box::new(move || {
            let _unfinished = unfinished;
            #[cfg(test)]
            {
                let current = std::thread::current();
                lock_ignoring_poison(&job_threads)
                    .push((current.id(), current.name().map(str::to_owned)));
            }
            // The receiver is gone only when the refresh was dropped; there
            // is nobody left to tell.
            let _ = result_sender.send(job());
        }))?;
        result.await.map_err(|stopped| {
            format!(
                "the analysis job ended without a result ({stopped}; it panicked or was \
                 dropped before running); save again to retry, and report it if it repeats"
            )
        })
    }

    /// Waits, for at most [`EXIT_WAIT`], until no job is queued or running.
    ///
    /// The process must not end while a cancelled job still owns a Git child:
    /// the job is what stops the child, and nothing else would (#20780). Call
    /// this after the session end has cancelled the refreshes. It blocks the
    /// calling thread only until the last job is gone.
    pub(super) fn finish_cancelled_jobs(&self) {
        self.wait_until_idle(EXIT_WAIT);
    }

    /// True when every accepted job is gone before `limit` runs out.
    fn wait_until_idle(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let mut count = lock_ignoring_poison(&self.unfinished.count);
        while *count > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            count = match self.unfinished.changed.wait_timeout(count, left) {
                Ok((count, _)) => count,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
        true
    }

    /// Threads recorded for every job that has started, in order.
    #[cfg(test)]
    pub(super) fn job_threads_for_test(&self) -> Vec<RecordedThread> {
        lock_ignoring_poison(&self.job_threads).clone()
    }

    fn submit(&self, job: Job) -> Result<(), String> {
        let mut sender = lock_ignoring_poison(&self.sender);
        let job = match sender.as_ref() {
            Some(live) => match live.send(job) {
                Ok(()) => return Ok(()),
                // The previous thread is gone: start another.
                Err(mpsc::SendError(job)) => job,
            },
            None => job,
        };
        let (fresh, jobs) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("ripr-lsp-analysis".to_owned())
            .spawn(move || {
                while let Ok(job) = jobs.recv() {
                    // A panicking job drops its result sender while unwinding,
                    // so its own caller still sees the failure; the jobs queued
                    // behind it keep running on this thread and arena.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                }
            })
            .map_err(|err| {
                format!(
                    "could not start the ripr analysis thread ({err}); \
                     free system threads or memory, then save again to retry"
                )
            })?;
        fresh.send(job).map_err(|unsent| {
            format!(
                "the new ripr analysis thread exited before taking work ({unsent}); \
                 save again to retry"
            )
        })?;
        *sender = Some(fresh);
        Ok(())
    }
}

fn lock_ignoring_poison<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[cfg(test)]
mod tests;
