//! Wall-clock budget for `ripr check` analysis (#5369).
//!
//! `ripr pilot` has always bounded its analysis and written a disclosed
//! partial summary. `check` had no equivalent: one hard owner could run for
//! fifteen minutes with only heartbeat lines on stderr. The budget runs the
//! analysis on a worker thread and, when the deadline passes, cancels the
//! cooperative token and refuses with the typed `analysis_timeout` identity.
//! The refusal carries no findings and is never a clean pass.
//!
//! Cancellation is cooperative, so a worker stuck between checkpoints keeps
//! running until the process exits; the thread boundary, not the token, is
//! what makes the bound hard.

use crate::analysis::cancellation::{
    AnalysisAbortKind, AnalysisCancellationToken, current_token, with_token,
};
use crate::core_error::CoreError;
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

/// Default `ripr check` wall-clock budget in seconds. The slowest measured
/// run that finished (a 22-file diff on rust-lang/rust, #5369) took 273 s.
pub(super) const DEFAULT_CHECK_TIMEOUT_SECS: u64 = 600;

/// How long a cancelled worker gets to reach a checkpoint and close its
/// progress run before the refusal is reported.
const CANCEL_GRACE: Duration = Duration::from_secs(2);

/// Stack for the analysis worker thread.
const ANALYSIS_STACK_BYTES: usize = 16 * 1024 * 1024;

/// Handles of the analysis workers this process started, kept until it exits.
///
/// Dropping a `JoinHandle` detaches its thread. The worker exits right after
/// it sends its result, just as the caller returns, and glibc's
/// `pthread_detach` can then read the descriptor of a thread whose stack is
/// already unmapped: a rare SIGSEGV after a finished analysis (#17818).
/// Joining is safe but waits for the worker's thread-local destructors, and
/// for ever on a worker stuck past its deadline. Keeping the handle does
/// neither. A `ripr check` process starts at most two of these workers.
static ANALYSIS_WORKERS: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

fn keep_worker_handle(worker: JoinHandle<()>) {
    ANALYSIS_WORKERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(worker);
}

pub(super) fn default_check_timeout() -> Option<Duration> {
    Some(Duration::from_secs(DEFAULT_CHECK_TIMEOUT_SECS))
}

/// Shared scope note for `--timeout` help, stderr disclosure, and timeout refusals (#12508).
const CHECK_ANALYSIS_BUDGET_GIT_SCOPE: &str = "Pre-analysis git work and post-analysis rendering \
are outside the analysis-worker budget; git-backed diff loading inside the worker counts against \
this budget, and each git invocation is bounded separately by RIPR_GIT_TIMEOUT.";

/// The refusal diagnostic, also printed on stderr.
fn timeout_detail(budget: Duration) -> String {
    format!(
        "analysis_timeout: ripr check exceeded its {}s wall-clock budget (analysis worker) and was stopped. \
         No findings were produced, so this is not a clean result. \
         Repair route: raise or disable the budget (0 disables it) with --timeout SECS or \
         RIPR_CHECK_TIMEOUT=<seconds>, or narrow the diff, then re-run. \
         {CHECK_ANALYSIS_BUDGET_GIT_SCOPE}",
        budget.as_secs()
    )
}

/// Stderr disclosure when the user explicitly sets `--timeout` (#12508).
pub(super) fn explicit_check_timeout_disclosure(
    budget: Option<Duration>,
    repo_seam_inventory: bool,
) -> Option<String> {
    if repo_seam_inventory {
        return None;
    }
    Some(match budget {
        Some(budget) => format!(
            "ripr: check analysis budget {}s covers the analysis worker (including git-backed diff loading inside it). {CHECK_ANALYSIS_BUDGET_GIT_SCOPE}",
            budget.as_secs()
        ),
        None => {
            format!("ripr: check analysis budget disabled (0). {CHECK_ANALYSIS_BUDGET_GIT_SCOPE}")
        }
    })
}

/// Run `work` under `budget`. `None` runs it inline with no thread.
///
/// `input_facts`, when given, is the capture slot a deadline refusal reads:
/// the run's deadline is stamped here, when the budget starts, and the worker
/// publishes into the slot with that stamp, so a producer finishing inside
/// the cancel grace is recorded post-deadline instead of as available
/// context (#10796 review).
///
/// `on_timeout` runs once when the budget fires and the worker has not
/// finished, before the refusal is returned, so the caller can close any
/// progress output the abandoned worker still holds.
pub(super) fn run_with_budget<T, F>(
    budget: Option<Duration>,
    input_facts: Option<&crate::analysis::InputFactsSlot>,
    on_timeout: impl FnOnce(),
    work: F,
) -> Result<T, CoreError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CoreError> + Send + 'static,
{
    let Some(budget) = budget else {
        return work();
    };
    // The deadline stamp is taken when the budget starts — the same instant
    // `rx.recv_timeout(budget)` measures against — never from wall-clock
    // observation inside a producer.
    let deadline = std::time::Instant::now() + budget;
    // The standalone caller owns first-SIGINT flags, but a budget expiry
    // must cancel only this worker. Copy the flags into a separate token so
    // exporter waits can settle before the caller renders status 130.
    let token = current_token().map_or_else(AnalysisCancellationToken::new, |caller| {
        caller.for_check_budget_worker()
    });
    let worker_token = token.clone();
    let worker_slot = input_facts.map(std::sync::Arc::clone);
    // #14700: the worker shares the caller's disclosure run, so a limitation
    // family it prints is not printed again by the caller, or vice versa.
    let disclosure_run = crate::analysis::IndexDisclosureRun::current();
    // #16632: and the caller's answers about the cache directory, so the
    // worker does not ask Git again for a directory the caller asked about.
    let cache_base_answers = crate::analysis::seam_cache::current_cache_base_answer_scope();
    let one_run_reads = crate::analysis::committed_source::current_one_run_read_scope();
    let (tx, rx) = mpsc::channel();
    #[cfg(test)]
    let rx = ObservedReceiver(rx);
    // The worker replaces the main thread's analysis stack, so it gets at
    // least the main thread's usual 8 MiB; the 2 MiB default would let a
    // deeply nested source abort the process instead of refusing.
    let spawned = std::thread::Builder::new()
        .name("ripr-check-analysis".to_string())
        .stack_size(ANALYSIS_STACK_BYTES)
        .spawn(move || {
            // `with_input_facts_capture` restores the previous registration
            // only on normal return; that is safe here because this worker
            // thread terminates as soon as `work` returns — a panic unwinds
            // out of the closure and the thread-local dies with the thread —
            // and the inline `None`-budget path above exits before any
            // sibling run can reuse this thread.
            let run_work = move || match worker_slot {
                Some(slot) => {
                    crate::analysis::with_input_facts_capture(slot, Some(deadline), move || {
                        with_token(&worker_token, work)
                    })
                }
                None => with_token(&worker_token, work),
            };
            let run_work = move || {
                crate::analysis::seam_cache::with_cache_base_answer_scope(
                    &cache_base_answers,
                    || {
                        crate::analysis::committed_source::with_one_run_read_scope(
                            &one_run_reads,
                            run_work,
                        )
                    },
                )
            };
            let result = match disclosure_run {
                Some(run) => run.scope(run_work),
                None => run_work(),
            };
            let _ignored = tx.send(result);
        });
    match spawned {
        Ok(worker) => keep_worker_handle(worker),
        Err(error) => {
            return Err(CoreError::message(format!(
                "start check analysis thread failed: {error}"
            )));
        }
    }
    match rx.recv_timeout(budget) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            token.cancel(AnalysisAbortKind::DeadlineExceeded);
            let finished = rx.recv_timeout(CANCEL_GRACE).is_ok();
            if !finished {
                on_timeout();
            }
            Err(CoreError::analysis_timeout(timeout_detail(budget)))
        }
        // The worker dropped its sender without sending: it panicked (the
        // panic hook already printed the message on stderr). No result exists,
        // so this is a typed refusal, never a clean or partial result.
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(CoreError::analysis_worker_stopped(
            worker_stopped_detail("ripr check", "narrow the diff or base range"),
        )),
    }
}

/// Run the post-analysis route lookups (`repair` and `agent stub` starts)
/// under `remaining`, what the analysis left of the check budget. `None`
/// (budget disabled) runs `work` with no deadline.
///
/// The lookups classify every spot in the selected finding's file, so a file
/// with thousands of spots in one function could keep `ripr check` running
/// for minutes after an analysis that had finished inside `--timeout`. When
/// the deadline passes, the token `work` runs under is cancelled, the
/// lookup's next checkpoint stops it, and the route is reported as not
/// offered; the findings already produced are unaffected. Cancellation is
/// cooperative, like the analysis budget's.
pub(super) fn run_routes_within<T>(remaining: Option<Duration>, work: impl FnOnce() -> T) -> T {
    let Some(remaining) = remaining else {
        return work();
    };
    // A separate token with the caller's interrupt flags: the deadline must
    // stop only the lookup, never the render that follows it.
    let token = current_token().map_or_else(AnalysisCancellationToken::new, |caller| {
        caller.for_check_budget_worker()
    });
    // Nothing left: stopped before the first checkpoint, not whenever the
    // watchdog thread gets to run.
    if remaining.is_zero() {
        token.cancel(AnalysisAbortKind::DeadlineExceeded);
    }
    let watchdog_token = token.clone();
    let (finished, wait) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        // If the watchdog cannot start, the lookup runs unbounded as before.
        let watchdog = std::thread::Builder::new()
            .name("ripr-check-route-budget".to_string())
            .spawn_scoped(scope, move || {
                if wait.recv_timeout(remaining) == Err(mpsc::RecvTimeoutError::Timeout) {
                    watchdog_token.cancel(AnalysisAbortKind::DeadlineExceeded);
                }
            });
        let result = with_token(&token, work);
        // Wakes the watchdog at once, so the join never waits out the budget.
        // Dropping the handle here instead would detach a thread that is
        // exiting (#17818, see `ANALYSIS_WORKERS`).
        drop(finished);
        if let Ok(watchdog) = watchdog {
            let _ = watchdog.join();
        }
        result
    })
}

/// The refusal diagnostic for an analysis worker that stopped without a
/// result, shared by `check` and `pilot`. `narrow` names the command's own
/// way to reduce scope.
pub(super) fn worker_stopped_detail(command: &str, narrow: &str) -> String {
    format!(
        "analysis_worker_stopped: the {command} analysis worker stopped before producing a \
         result, most likely because it panicked (the panic message is printed above on stderr). \
         No findings were produced, so this is not a clean result. \
         Repair route: re-run; if it repeats, report it with the panic hook output \
         (RUST_BACKTRACE=1 adds a backtrace) and {narrow} to isolate the input."
    )
}

// Production calls the standard receiver directly. This test-only observer
// captures the argument at that method boundary, so there is no production
// forwarding adapter below the trace whose argument could diverge from it.
#[cfg(test)]
struct ObservedReceiver<T>(mpsc::Receiver<T>);

#[cfg(test)]
impl<T> ObservedReceiver<T> {
    fn recv_timeout(&self, timeout: Duration) -> Result<T, mpsc::RecvTimeoutError> {
        WAIT_TRACE.with(|trace| {
            if let Some(waits) = trace.borrow_mut().as_mut() {
                waits.push(timeout);
            }
        });
        self.0.recv_timeout(timeout)
    }
}

#[cfg(test)]
impl<T> std::ops::Deref for ObservedReceiver<T> {
    type Target = mpsc::Receiver<T>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(test)]
thread_local! {
    static WAIT_TRACE: std::cell::RefCell<Option<Vec<Duration>>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(test)]
#[path = "check_budget_tests.rs"]
mod tests;
