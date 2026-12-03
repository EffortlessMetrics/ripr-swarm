//! Availability-qualified input facts a deadline refusal may retain (#10796).
//!
//! When `ripr check` exhausts its wall-clock budget, the typed
//! `analysis_timeout` refusal must not invent input context: every retained
//! fact has to come from a producer that actually completed and published it
//! before the deadline. Cancellation is cooperative and the budget owner
//! waits a short cancel grace, so a producer can finish inside that window
//! and publish after the deadline; the budget owner therefore stamps the
//! deadline at registration, and a publish at or after the stamp is recorded
//! in a post-deadline mask the renderer reads as `published_after_deadline`
//! instead of `available`. This module is the narrow publication channel
//! between those producers (the diff loader and the scoped intake) and the
//! refusal renderer. It adds no discovery of its own: producers publish facts
//! they already hold, and a run with no registered capture slot (the LSP
//! refresh, library callers, tests) is a no-op.
//!
//! The capture slot is registered on the analysis thread by the check budget
//! owner, mirroring the cancellation-token thread boundary
//! ([`crate::analysis::cancellation`]): the loader and the intake run on that
//! thread, so a thread-local capture — not a process global — keeps sibling
//! runs in one process from publishing into each other's refusal.

use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Which input source the run analyzed; the requested source mode the CLI
/// selected, echoed back without confusing it with the analysis effort mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputSource {
    /// `<base>...HEAD` committed-history diff.
    Committed,
    /// Working-tree diff against the merge base.
    WorkingTree,
    /// A caller-supplied `--diff` file (or stdin), where `base` is ignored.
    SuppliedDiff,
    /// An immutable Git candidate subject (exact-tree semantics).
    GitCandidate,
}

impl InputSource {
    /// Stable wire label for the refusal `input_context`.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Committed => "committed",
            Self::WorkingTree => "working-tree",
            Self::SuppliedDiff => "supplied-diff",
            Self::GitCandidate => "git-candidate",
        }
    }
}

/// Input facts one producer completed and published before any deadline.
/// Every field is `None` until its own producer finished it, so the refusal
/// renderer can mark each fact available or name why it is not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PublishedInputFacts {
    /// The input source the published facts belong to.
    pub(crate) source: Option<InputSource>,
    /// The base the loaded diff actually used (`LoadedDiff::effective_base`).
    pub(crate) effective_base: Option<String>,
    /// The commit id the loader resolved for the base, when it kept one.
    pub(crate) resolved_base_commit: Option<String>,
    /// The merge-base origin the working-tree diff started from.
    pub(crate) merge_base_origin: Option<String>,
    /// Changed file sections the scoped intake admitted for analysis, after
    /// the `--path`/`--exclude` scope and the ripr-artifact partition — the
    /// adapter-facing file list, never the raw Git path list.
    pub(crate) scoped_changed_file_count: Option<usize>,
    /// File sections the scope filter excluded (`out_of_scope` count).
    pub(crate) out_of_scope_file_count: Option<usize>,
}

impl PublishedInputFacts {
    /// Prefer each newly published value while retaining fields not republished.
    fn over(self, previous: Self) -> Self {
        Self {
            source: self.source.or(previous.source),
            effective_base: self.effective_base.or(previous.effective_base),
            resolved_base_commit: self.resolved_base_commit.or(previous.resolved_base_commit),
            merge_base_origin: self.merge_base_origin.or(previous.merge_base_origin),
            scoped_changed_file_count: self
                .scoped_changed_file_count
                .or(previous.scoped_changed_file_count),
            out_of_scope_file_count: self
                .out_of_scope_file_count
                .or(previous.out_of_scope_file_count),
        }
    }
}

/// Facts captured for a deadline refusal, with the post-deadline mask. The
/// budget owner stamps the deadline when the run starts; a producer that
/// publishes at or after that stamp (a worker finishing inside the cancel
/// grace) has its fields recorded in `post_deadline`, a presence mask parallel
/// to `facts`, so the renderer can say `published_after_deadline` instead of
/// claiming the fact was available before the deadline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CapturedInputFacts {
    /// The merged facts, first-writer-wins across producers.
    pub(crate) facts: PublishedInputFacts,
    /// Presence mask of which `facts` fields arrived at or after the deadline.
    pub(crate) post_deadline: PublishedInputFacts,
    /// The diff-load stage (source label and revision facts) completed and
    /// published before the deadline. Distinct from [`Self::intake_published`]
    /// so an interrupted intake reads `not_published_before_deadline` instead
    /// of the false `not_computed_for_source` (#10796 review).
    pub(crate) loader_published: bool,
    /// The scoped-intake stage (file counts) completed and published before
    /// the deadline.
    pub(crate) intake_published: bool,
}

/// Which producer stage a publication belongs to. The renderer uses this to
/// name why a fact is unavailable: only a stage that actually completed may
/// turn a missing fact into `not_computed_for_source`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputFactsStage {
    /// The diff loader (or the candidate-identity producer): source label and
    /// revision facts.
    DiffLoad,
    /// The scoped intake: adapter-facing file counts.
    ScopedIntake,
}

/// Shared slot the check run registers and the refusal renderer reads. `None`
/// means no producer completed before the deadline — the early-timeout case.
pub(crate) type InputFactsSlot = Arc<Mutex<Option<CapturedInputFacts>>>;

thread_local! {
    static CAPTURE: std::cell::RefCell<Option<(InputFactsSlot, Option<Instant>)>> = const { std::cell::RefCell::new(None) };
}

/// Register `slot` as this thread's publication target for `work`, restoring
/// the previous registration afterwards. `deadline` is the budget owner's
/// stamp of when the run's wall-clock budget expires: publishes at or after
/// it are recorded in the slot's post-deadline mask rather than as
/// before-deadline facts. Without a registration every `publish_*` call is a
/// no-op, so producers stay free on non-CLI surfaces.
pub(crate) fn with_input_facts_capture<T>(
    slot: InputFactsSlot,
    deadline: Option<Instant>,
    work: impl FnOnce() -> T,
) -> T {
    CAPTURE.with(|capture| {
        let previous = capture.replace(Some((slot, deadline)));
        let result = work();
        capture.replace(previous);
        result
    })
}

/// Merge `facts` into the registered slot. Lock poisoning keeps the poisoned
/// value in place (the run is already failing); publishing never panics. A
/// publish at or after the registered deadline (a producer finishing inside
/// the cancel grace) lands in the slot but is masked post-deadline, and the
/// stage's published flag stays unset: only a before-deadline completion may
/// turn a missing fact into `not_computed_for_source`.
fn publish(facts: PublishedInputFacts, stage: InputFactsStage) {
    CAPTURE.with(|capture| {
        let Some((slot, deadline)) = capture.borrow().as_ref().cloned() else {
            return;
        };
        let post_deadline = deadline.is_some_and(|stamp| Instant::now() >= stamp);
        let Ok(mut published) = slot.lock() else {
            return;
        };
        let merged = published.take().unwrap_or_default();
        // New values take precedence; stage flags and the deadline mask are
        // monotone across publications. Keep the value and mask merge identical.
        let mask = if post_deadline {
            facts.clone()
        } else {
            PublishedInputFacts::default()
        };
        let published_before_deadline = !post_deadline;
        *published = Some(CapturedInputFacts {
            facts: facts.over(merged.facts),
            post_deadline: mask.over(merged.post_deadline),
            loader_published: merged.loader_published
                || (published_before_deadline && matches!(stage, InputFactsStage::DiffLoad)),
            intake_published: merged.intake_published
                || (published_before_deadline && matches!(stage, InputFactsStage::ScopedIntake)),
        });
    });
}

/// Publish the requested input source alone — the immutable Git candidate
/// path, whose exact-tree identity is assembled without a [`LoadedDiff`].
/// The candidate-identity producer is the load stage: once it completes, an
/// absent revision fact is genuinely not computed for this source.
pub(crate) fn publish_input_source(source: InputSource) {
    publish(
        PublishedInputFacts {
            source: Some(source),
            ..PublishedInputFacts::default()
        },
        InputFactsStage::DiffLoad,
    );
}

/// Publish the source and revision facts a completed diff load holds. Called
/// by the pipeline at each loader call site, only after the load returned.
pub(crate) fn publish_loaded_diff(source: InputSource, loaded: &crate::analysis::diff::LoadedDiff) {
    publish(
        PublishedInputFacts {
            source: Some(source),
            effective_base: loaded.effective_base.clone(),
            resolved_base_commit: loaded.resolved_base_commit.clone(),
            merge_base_origin: loaded.merge_base_origin.clone(),
            ..PublishedInputFacts::default()
        },
        InputFactsStage::DiffLoad,
    );
}

/// Publish the scoped intake counts the parse and partition produced. These
/// are adapter-facing scoped files; the raw Git path count is a different
/// quantity and is deliberately not published here.
pub(crate) fn publish_scoped_intake(
    scoped_changed_file_count: usize,
    out_of_scope_file_count: usize,
) {
    publish(
        PublishedInputFacts {
            scoped_changed_file_count: Some(scoped_changed_file_count),
            out_of_scope_file_count: Some(out_of_scope_file_count),
            ..PublishedInputFacts::default()
        },
        InputFactsStage::ScopedIntake,
    );
}

/// Read the facts published so far without blocking. The refusal path calls
/// this only after the run already failed; no producer runs at this point.
pub(crate) fn published(slot: &InputFactsSlot) -> Option<CapturedInputFacts> {
    slot.lock().ok().and_then(|published| published.clone())
}

#[cfg(test)]
mod tests;
