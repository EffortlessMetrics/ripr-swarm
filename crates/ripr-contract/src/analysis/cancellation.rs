//! Cooperative cancellation for synchronous analysis work.
//!
//! LSP refreshes run on a dedicated analysis thread, so dropping the async
//! future that awaits a refresh cannot stop the analysis closure. This small,
//! dependency-free context lets long-running analysis loops observe that
//! their desired request has been superseded or cancelled and return before
//! publishing a partial result.

use std::cell::RefCell;
use std::fmt;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU8, Ordering},
};
use std::time::{Duration, Instant};

const ACTIVE: u8 = 0;
const SUPERSEDED: u8 = 1;
const CANCELLED: u8 = 2;
const DEADLINE_EXCEEDED: u8 = 3;

/// What the most recent error-path event of the attempt was (#4860, #6721).
const OUTCOME_NONE: u8 = 0;
const OUTCOME_ABORT_OBSERVED: u8 = 1;
const OUTCOME_FAILURE_PROPAGATED: u8 = 2;

/// A clock that a budgeted token reads to measure elapsed time.
pub type AnalysisClock = Arc<dyn Fn() -> Instant + Send + Sync>;

struct AnalysisBudget {
    started: Instant,
    limit: Duration,
    now: AnalysisClock,
}

struct CancellationState {
    reason: AtomicU8,
    /// The latest error-path event: a checkpoint returning the abort to
    /// running work (#4860), or a parallel batch propagating an ordinary
    /// worker failure in preference to a sibling's abort (#6721). A recorded
    /// reason alone does not mean the work stopped because of it: work that
    /// failed or finished before its next checkpoint never saw it.
    outcome: AtomicU8,
    budget: Option<AnalysisBudget>,
    interrupted: Option<Arc<AtomicBool>>,
    native_publication: Option<Arc<AtomicBool>>,
    /// The caller's token for a [`AnalysisCancellationToken::sub_budget`]
    /// token: a reason recorded there stops this token's work too.
    parent: Option<AnalysisCancellationToken>,
    /// Only an MCP attempt opts into a fresh owned Unix process group.
    /// Capturing the token carries this authority to its analysis workers.
    #[cfg(unix)]
    owns_process_groups: bool,
}

/// Shared cancellation state for one analysis attempt. Clones share the same
/// state, and two tokens are equal only when they share it. A checkpoint hands
/// a recorded abort to the running work and marks it observed;
/// [`abort_kind`](Self::abort_kind) and [`current_abort_kind`] read the
/// recorded reason without marking it observed.
#[derive(Clone)]
pub struct AnalysisCancellationToken(Arc<CancellationState>);

impl fmt::Debug for AnalysisCancellationToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AnalysisCancellationToken")
            .field("reason", &self.abort_kind())
            .field("has_budget", &self.0.budget.is_some())
            .finish()
    }
}

impl PartialEq for AnalysisCancellationToken {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for AnalysisCancellationToken {}

/// Why an analysis attempt was stopped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnalysisAbortKind {
    /// A newer request or run replaced this one.
    Superseded,
    /// The attempt was cancelled, explicitly or by an interrupt flag.
    Cancelled,
    /// A deadline passed: the token's budget ran out at a checkpoint, or a
    /// caller such as the LSP refresh timer cancelled it with this kind.
    DeadlineExceeded,
}

/// The error a checkpoint returns once the attempt has been stopped. It
/// displays as `analysis cancelled: <kind>`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AnalysisCancellation {
    /// Why the attempt was stopped.
    pub kind: AnalysisAbortKind,
}

impl fmt::Display for AnalysisCancellation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "analysis cancelled: {:?}", self.kind)
    }
}

impl Default for AnalysisCancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl AnalysisCancellationToken {
    /// A token with no budget and no interrupt flags.
    pub fn new() -> Self {
        Self(Arc::new(CancellationState {
            reason: AtomicU8::new(ACTIVE),
            outcome: AtomicU8::new(OUTCOME_NONE),
            budget: None,
            interrupted: None,
            native_publication: None,
            parent: None,
            #[cfg(unix)]
            owns_process_groups: false,
        }))
    }

    /// One owned monotonic clock and origin; no ambient test clock or worker
    /// preemption. A budget is observed only at cooperative checkpoints.
    pub fn with_budget(started: Instant, limit: Duration, now: AnalysisClock) -> Self {
        Self(Arc::new(CancellationState {
            reason: AtomicU8::new(ACTIVE),
            outcome: AtomicU8::new(OUTCOME_NONE),
            interrupted: None,
            native_publication: None,
            parent: None,
            #[cfg(unix)]
            owns_process_groups: false,
            budget: Some(AnalysisBudget {
                started,
                limit,
                now,
            }),
        }))
    }

    /// A token that reads the CLI's interrupt flag at each checkpoint and hands
    /// stdout publication to native interruption through `native_publication`.
    #[cfg(unix)]
    pub fn with_interrupt_flags(
        interrupted: Arc<AtomicBool>,
        native_publication: Arc<AtomicBool>,
    ) -> Self {
        Self(Arc::new(CancellationState {
            reason: AtomicU8::new(ACTIVE),
            outcome: AtomicU8::new(OUTCOME_NONE),
            budget: None,
            interrupted: Some(interrupted),
            native_publication: Some(native_publication),
            parent: None,
            #[cfg(unix)]
            owns_process_groups: false,
        }))
    }

    /// A server token that reads `interrupted` at each checkpoint and puts the
    /// subprocesses its analysis spawns into fresh Unix process groups.
    #[cfg(unix)]
    pub fn with_server_interrupt(interrupted: Arc<AtomicBool>) -> Self {
        Self(Arc::new(CancellationState {
            reason: AtomicU8::new(ACTIVE),
            outcome: AtomicU8::new(OUTCOME_NONE),
            budget: None,
            interrupted: Some(interrupted),
            // MCP publishes a typed attempt on the same session; it never
            // hands publication to the standalone CLI's native escape.
            native_publication: None,
            parent: None,
            owns_process_groups: true,
        }))
    }

    /// Give a budgeted CLI worker the caller's SIGINT flags without sharing
    /// its abort state. A worker deadline must not turn the caller's later
    /// refusal publication into another cancellation error.
    pub fn for_check_budget_worker(&self) -> Self {
        Self(Arc::new(CancellationState {
            reason: AtomicU8::new(ACTIVE),
            outcome: AtomicU8::new(OUTCOME_NONE),
            budget: None,
            interrupted: self.0.interrupted.clone(),
            native_publication: self.0.native_publication.clone(),
            parent: None,
            #[cfg(unix)]
            owns_process_groups: self.0.owns_process_groups,
        }))
    }

    /// A token for an optional sub-phase that must stop `reserve` before this
    /// token's budget runs out, so the caller still has time to publish what
    /// the earlier phases found (#12940). `None` when this token has no
    /// budget: without a deadline there is nothing to stop early for.
    ///
    /// The sub-budget reads this token's clock. The interrupt flags are
    /// shared, and an abort recorded on this token stops the sub-phase at its
    /// next checkpoint with the same reason. The sub-budget's own deadline is
    /// recorded only on the sub-budget token: the caller decides from
    /// [`Self::observed_abort`] on each token whether the sub-phase merely
    /// ran out of its share or the whole attempt stopped.
    pub fn sub_budget(&self, reserve: Duration) -> Option<Self> {
        let budget = self.0.budget.as_ref()?;
        // One clock sample both measures what is left and starts the child, so
        // a pause between two reads cannot move its deadline later.
        let now = (budget.now)();
        let left = budget
            .limit
            .saturating_sub(now.saturating_duration_since(budget.started))
            .saturating_sub(reserve);
        Some(Self(Arc::new(CancellationState {
            reason: AtomicU8::new(ACTIVE),
            outcome: AtomicU8::new(OUTCOME_NONE),
            budget: Some(AnalysisBudget {
                started: now,
                limit: left,
                now: Arc::clone(&budget.now),
            }),
            interrupted: self.0.interrupted.clone(),
            native_publication: self.0.native_publication.clone(),
            parent: Some(self.clone()),
            #[cfg(unix)]
            owns_process_groups: self.0.owns_process_groups,
        })))
    }

    /// Time left in the budget, or `None` when the token has no budget.
    pub fn remaining_budget(&self) -> Option<Duration> {
        self.0.budget.as_ref().map(|budget| {
            budget
                .limit
                .saturating_sub((budget.now)().saturating_duration_since(budget.started))
        })
    }

    /// Returns the recorded abort reason, if any, without marking it observed.
    /// Pure query: classifying an ordinary source failure must not advance
    /// the clock and replace it with a later deadline failure.
    pub fn abort_kind(&self) -> Option<AnalysisAbortKind> {
        match self.0.reason.load(Ordering::Acquire) {
            SUPERSEDED => Some(AnalysisAbortKind::Superseded),
            CANCELLED => Some(AnalysisAbortKind::Cancelled),
            DEADLINE_EXCEEDED => Some(AnalysisAbortKind::DeadlineExceeded),
            _ => None,
        }
    }

    /// Records `kind` as the abort reason. Only the first call wins; returns
    /// `false` when a reason was already recorded.
    pub fn cancel(&self, kind: AnalysisAbortKind) -> bool {
        let value = match kind {
            AnalysisAbortKind::Superseded => SUPERSEDED,
            AnalysisAbortKind::Cancelled => CANCELLED,
            AnalysisAbortKind::DeadlineExceeded => DEADLINE_EXCEEDED,
        };
        self.0
            .reason
            .compare_exchange(ACTIVE, value, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Returns the recorded abort, if any, to the running work. With no reason
    /// recorded yet, it sets `Cancelled` when the interrupt flag is up,
    /// otherwise `DeadlineExceeded` when the budget is spent; an earlier
    /// recorded reason is kept. On an abort it records that the work observed
    /// it.
    pub fn checkpoint(&self) -> Result<(), AnalysisCancellation> {
        if self
            .0
            .interrupted
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
        {
            self.cancel(AnalysisAbortKind::Cancelled);
        }
        if let Some(kind) = self.0.parent.as_ref().and_then(Self::abort_kind) {
            self.cancel(kind);
        }
        if self.abort_kind().is_none() && self.remaining_budget().is_some_and(|left| left.is_zero())
        {
            self.cancel(AnalysisAbortKind::DeadlineExceeded);
        }
        // Re-read the winner after CAS, including a concurrent earlier reason.
        match self.abort_kind() {
            None => Ok(()),
            Some(kind) => {
                self.0
                    .outcome
                    .store(OUTCOME_ABORT_OBSERVED, Ordering::Release);
                Err(AnalysisCancellation { kind })
            }
        }
    }

    /// The typed outcome of an attempt that ended in an error (#4860): the
    /// recorded abort, but only once a checkpoint handed it to the work.
    /// Consumers decide cancellation here instead of parsing the error's
    /// rendered text, so a wrapped cancellation stays a cancellation and an
    /// ordinary failure that merely reads like one stays a failure. A few
    /// best-effort walks swallow a checkpoint error and stop early; that still
    /// counts as observed, so a later failure in the same attempt is named by
    /// the abort that truncated it. A parallel batch that propagates an
    /// ordinary worker failure over a sibling's abort records that it did
    /// (#6721), so the attempt is that failure until a later checkpoint hands
    /// the abort to work again. Pure: it never expires a budget.
    pub fn observed_abort(&self) -> Option<AnalysisAbortKind> {
        if self.0.outcome.load(Ordering::Acquire) == OUTCOME_ABORT_OBSERVED {
            self.abort_kind()
        } else {
            None
        }
    }

    /// Record that the error now propagating is an ordinary failure chosen
    /// over an abort a sibling worker observed (#6721).
    fn record_propagated_failure(&self) {
        self.0
            .outcome
            .store(OUTCOME_FAILURE_PROPAGATED, Ordering::Release);
    }
}

/// One parallel worker's error, typed at the worker so the batch never has to
/// read a rendered message to tell an abort from an ordinary failure (#6721).
#[derive(Debug, Eq, PartialEq)]
pub enum WorkerError {
    /// The worker stopped at a checkpoint.
    Aborted(AnalysisCancellation),
    /// The worker failed for an ordinary reason, with its message.
    Failed(String),
}

impl WorkerError {
    /// The error's existing wording, for the String-typed caller.
    pub fn into_message(self) -> String {
        match self {
            Self::Aborted(cancellation) => cancellation.to_string(),
            Self::Failed(message) => message,
        }
    }
}

impl fmt::Display for WorkerError {
    /// The same wording [`WorkerError::into_message`] returns.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Aborted(cancellation) => cancellation.fmt(formatter),
            Self::Failed(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for WorkerError {}

impl From<AnalysisCancellation> for WorkerError {
    fn from(cancellation: AnalysisCancellation) -> Self {
        Self::Aborted(cancellation)
    }
}

/// The error a parallel batch propagates, or `None` when every worker
/// succeeded. The first ordinary failure in input order wins over any abort,
/// so a real source failure is never hidden by whichever sibling happened to
/// reach a checkpoint after the abort; it is recorded on `token` so the
/// attempt is classified as that failure. With no ordinary failure, the first
/// abort in input order is returned with its existing wording.
pub fn select_batch_error<'a>(
    token: Option<&AnalysisCancellationToken>,
    errors: impl IntoIterator<Item = &'a WorkerError>,
) -> Option<String> {
    let mut first_abort = None;
    for error in errors {
        match error {
            WorkerError::Failed(message) => {
                if let Some(token) = token {
                    token.record_propagated_failure();
                }
                return Some(message.clone());
            }
            WorkerError::Aborted(cancellation) => {
                first_abort.get_or_insert(*cancellation);
            }
        }
    }
    first_abort.map(|cancellation| cancellation.to_string())
}

thread_local! {
    static CURRENT_TOKEN: RefCell<Option<AnalysisCancellationToken>> = const { RefCell::new(None) };
}

struct ContextGuard(Option<AnalysisCancellationToken>);

impl Drop for ContextGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        CURRENT_TOKEN.with(|slot| {
            *slot.borrow_mut() = previous;
        });
    }
}

/// Runs `work` with `token` installed as the current thread's token, restoring
/// the previous one afterwards.
pub fn with_token<T>(token: &AnalysisCancellationToken, work: impl FnOnce() -> T) -> T {
    with_optional_token(Some(token), work)
}

/// Capture the owning request before dispatching work to a different thread.
pub fn current_token() -> Option<AnalysisCancellationToken> {
    CURRENT_TOKEN.with(|slot| slot.borrow().clone())
}

/// Whether the current captured attempt owns Unix child process groups.
/// Ordinary CLI, library and LSP tokens preserve caller process configuration.
#[cfg(unix)]
pub fn owns_process_groups() -> bool {
    CURRENT_TOKEN.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|token| token.0.owns_process_groups)
    })
}

/// Install exactly the captured context, including no token. Restoring the
/// previous context prevents cancellation leaking between reused pool jobs.
pub fn with_optional_token<T>(
    token: Option<&AnalysisCancellationToken>,
    work: impl FnOnce() -> T,
) -> T {
    let previous = CURRENT_TOKEN.with(|slot| slot.replace(token.cloned()));
    let _guard = ContextGuard(previous);
    work()
}

/// Whether the current token's interrupt flag is up. `false` with no current
/// token or no flag.
pub fn cli_interrupted() -> bool {
    current_token().is_some_and(|token| {
        token
            .0
            .interrupted
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
    })
}

/// How long a producer's death by SIGINT waits for this process's own
/// cooperative interrupt flag. A terminal Ctrl-C signals the whole process
/// group; the producer can be reaped before this process has run its handler.
const SIGINT_FLAG_GRACE: Duration = Duration::from_secs(1);

/// Whether a producer that just exited was stopped by an interrupt of this
/// CLI run (#12935). Death by SIGINT (or exit 130) under a token that owns an
/// interrupt flag is decided from that flag, not from which process observed
/// the group signal first: the flag is awaited for a bounded grace so an
/// interrupt reads as cancellation, never as an exporter failure. A SIGINT
/// death with no interrupt flag, or whose flag never arrives, stays an
/// ordinary producer failure. MCP/LSP `with_server_interrupt` tokens also
/// carry the flag and get the same bounded wait.
pub fn cli_interrupted_after_exit(status: &std::process::ExitStatus) -> bool {
    cli_interrupted_after_exit_within(status, SIGINT_FLAG_GRACE)
}

fn cli_interrupted_after_exit_within(status: &std::process::ExitStatus, grace: Duration) -> bool {
    if cli_interrupted() {
        return true;
    }
    if !exited_by_sigint(status) {
        return false;
    }
    let Some(token) = current_token() else {
        return false;
    };
    let Some(flag) = token.0.interrupted.as_ref() else {
        return false;
    };
    let deadline = Instant::now() + grace;
    while !flag.load(Ordering::SeqCst) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    flag.load(Ordering::SeqCst)
}

#[cfg(unix)]
fn exited_by_sigint(status: &std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    status.signal() == Some(2) || status.code() == Some(130)
}

#[cfg(not(unix))]
fn exited_by_sigint(_status: &std::process::ExitStatus) -> bool {
    false
}

/// Hand standalone stdout publication to native interruption. Ordinary
/// library/budget tokens retain their existing checkpoint semantics.
pub fn begin_cli_publication() -> Result<(), String> {
    if let Some(token) = current_token()
        && let Some(native) = &token.0.native_publication
    {
        // Signal handling stores cancellation before reading native. In the
        // SeqCst order, this store/checkpoint pair cannot miss that signal
        // while its handler also misses the publication handoff.
        native.store(true, Ordering::SeqCst);
        token.checkpoint().map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// [`AnalysisCancellationToken::checkpoint`] on the current thread's token,
/// with the abort rendered as text. `Ok` when no token is installed.
pub fn checkpoint() -> Result<(), String> {
    checkpoint_typed().map_err(|error| error.to_string())
}

/// [`checkpoint`] for callers that carry [`crate::core_error::CoreError`]:
/// the abort stays typed instead of becoming rendered text.
pub fn checkpoint_typed() -> Result<(), AnalysisCancellation> {
    CURRENT_TOKEN.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or(Ok(()), AnalysisCancellationToken::checkpoint)
    })
}

/// The current thread's token's remaining budget, or `None` when there is no
/// token or no budget.
pub fn remaining_budget() -> Option<Duration> {
    CURRENT_TOKEN.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|token| token.remaining_budget())
    })
}

/// Pure query for the active token's recorded abort. Unlike [`checkpoint`],
/// this never expires a budget, writes a deadline reason, or marks the abort
/// observed.
pub fn current_abort_kind() -> Option<AnalysisAbortKind> {
    CURRENT_TOKEN.with(|slot| slot.borrow().as_ref().and_then(|token| token.abort_kind()))
}

/// Rendered-wording assertion for tests only (#4860). Production decides
/// cancellation from [`AnalysisCancellationToken::observed_abort`] or
/// [`crate::core_error::CoreError::is_analysis_cancelled`], never from text.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn is_cancellation_error(error: &str) -> bool {
    error.starts_with("analysis cancelled:")
}

#[cfg(test)]
mod tests;
