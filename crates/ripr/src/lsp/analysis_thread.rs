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

use std::sync::Mutex;
use std::sync::mpsc;

type Job = Box<dyn FnOnce() + Send + 'static>;

#[cfg(test)]
pub(super) type RecordedThread = (std::thread::ThreadId, Option<String>);

pub(super) struct AnalysisThread {
    sender: Mutex<Option<mpsc::Sender<Job>>>,
    /// Identity and name of the thread that ran each job, so backend tests
    /// can prove refreshes reach this one thread rather than the blocking
    /// pool (#6632).
    #[cfg(test)]
    job_threads: std::sync::Arc<Mutex<Vec<RecordedThread>>>,
}

impl Default for AnalysisThread {
    fn default() -> Self {
        Self {
            sender: Mutex::new(None),
            #[cfg(test)]
            job_threads: std::sync::Arc::default(),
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
        let job_threads = std::sync::Arc::clone(&self.job_threads);
        self.submit(Box::new(move || {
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
