//! Test-grip evidence per RIPR-SPEC-0005, v1.
//!
//! For each `RepoSeam`, build per-stage evidence (reach / activate /
//! propagate / observe / discriminate) using the existing `RustIndex`
//! facts. This is **not** classification: the output is a per-stage
//! evidence record, not a `SeamGripClass`. The classification PR
//! (`analysis/repo-ripr-classification-v1`) consumes these records.
//!
//! Determinism: `evidence_for_seams` sorts by `seam_id`. Within each
//! evidence record, `related_tests` are deduped and ranked by relation
//! confidence, relation reason, oracle strength, activation overlap,
//! then stable file/name/line tie-breakers.

mod always_failing_pin;
mod boolean_boundary_pin;
mod both_diff_versions;
mod call_budget;
mod claims_payload_pin;
mod error_guard_pin;
mod framework_snapshot;
pub(in crate::analysis) mod local_operand_alias;
mod macro_operand_owner_call;
mod moved_threshold;
mod owner_result_binding;
mod panic_outcome;
mod reach_limit;
mod related_tests;
pub(crate) mod shared_grips;
mod smoke_owner_result;
mod snapshot_owner_binding;
pub(crate) mod summary;
mod whole_value_field_pin;
pub(crate) use snapshot_owner_binding::{BindingReach, local_is_owner_result_before, text_calls};
pub(crate) use summary::retain_test_grip_summary;
pub(in crate::analysis) use value_contradiction::{
    literal_range_call_may_pin, literal_range_operands_vary,
};
mod oracle_summary_reading;
pub(crate) use oracle_summary_reading::plain_strongest_oracle_reading;
use oracle_summary_reading::{BRANCH_WITHHELD_NOTE, STRONGEST_ORACLE_SUMMARY_PREFIX};
mod value_contradiction;
mod whole_body_match;

pub(in crate::analysis) use error_guard_pin::VariantSites;
pub(in crate::analysis) use value_contradiction::fold_integer_payload;
pub(in crate::analysis) use value_contradiction::with_let_bound_values;

use boolean_boundary_pin::BooleanBoundaryPin;
pub(in crate::analysis) use both_diff_versions::{BaselineOwner, test_fails_on_both_diff_versions};
use local_operand_alias::boundary_local_operand_parameter_index;
pub(crate) use moved_threshold::ChangedLineReading;
pub(crate) use value_contradiction::CONTRADICTION_DISCLOSURE;
pub(in crate::analysis) use value_contradiction::exact_separating_assertion;
use value_contradiction::{
    ExactValueVerdict, boolean_assertion_verdict_for_test, contradiction_summary,
    exact_value_assertion_verdict_for_test,
};
pub(in crate::analysis) use value_contradiction::{
    InvisibilityReason, PointerReturnChange, RangeChangeVisibility, ReceiverConstructors,
    ReceiverDiscriminants, ReceiverReadings, ReturnedValueChange, SEPARATION_WIDE_GRID,
    SoleVariantExit, asserted_operand_collapses_change, asserted_operand_separates_change,
    change_is_invisible_at_receiver, change_is_invisible_through_wrapper,
    change_is_invisible_with_module_constants, every_call_zeroes_a_factor_of_the_product,
    every_owner_call_separates, fold_owner_body_at, owner_change_visibility,
    owner_change_visibility_at_receiver, range_change_visibility, reached_tail_pin_operands,
    return_seam_tail_reached_by_call, returned_tuple_tail_reached_by_call, sign_test_notices,
    skipped_branch_change, tuple_branch_reached, versions_agree_at_arguments,
    versions_differ_somewhere,
};

pub(in crate::analysis) use value_contradiction::compared_owner_call_arguments;

pub(in crate::analysis) use value_contradiction::FoldHelpers;
pub(in crate::analysis) use value_contradiction::{
    flagged_change_is_invisible, std_call_change_is_invisible,
};
use whole_value_field_pin::WholeValueFieldPin;

pub(in crate::analysis) use value_contradiction::NeutralStateOperand;

pub(in crate::analysis) use value_contradiction::{
    OperandFiles, asserted_operand_hides_change, rebinds_a_read_name,
};

pub(in crate::analysis) use value_contradiction::{
    UnseenCondition, call_that_separates_the_edit, condition_agrees_at_every_call,
    condition_edit_separates_at,
};

pub(crate) use related_tests::CompactGripContext;
#[cfg(test)]
use related_tests::find_related_tests_ranked;
use related_tests::{
    CompactTest, PoolDirectCalls, assertion_target_tokens, call_text_contains_named_call,
    find_related_tests_ranked_with_oracles, find_related_tests_with_context, relates_to_pool_test,
    required_discriminator_text, sort_related_tests_for_seam, strip_comments_and_strings,
    test_assertion_mentions_any_target_token,
};

pub(in crate::analysis) use value_contradiction::same_wrapped_literal_count;

use super::classify::{
    assertion_observes_collection_argument, assertion_observes_direct_collection_for_probe,
    assertion_pins_pushed_collection_count, call_text_may_call_free_function,
    calls_only_a_module_function, direct_collection_mutation_receiver, free_function_call_text,
    is_ignored, observed_owner_call_rows_on_line, owner_call_text, predicate_line_arms_all_agree,
    predicate_line_bool_guards, qualified_owner_calls_resolve,
    related_tests_reach_owner_indirectly, relation_establishes_reach, test_calls_free_function,
    test_count_pins_pushed_collection, test_counts_pushed_collection_argument,
    whole_signature_parameters,
};
use super::extract::{delimited_contents_at, delimited_range, split_top_level_commas};
use super::facts::{CallFact, FunctionImplContext};
use super::new_test_target::{self, NewTestTargetAdmission};
use super::resource_cost::{duration_percentiles, latency_trace_enabled, trace_latency_phase};
use super::rust_index::{
    self, FunctionSummary, OracleFact, RustIndex, TestSummary, extract_call_facts,
    extract_identifier_tokens,
};
use super::seams::{ExpectedSink, RepoSeam, SeamId, SeamKind};
use crate::analysis::cancellation;
use crate::{
    domain::{
        Confidence, DiscriminatorShape, MissingDiscriminatorFact, OracleKind, OracleStrength,
        StageEvidence, StageState, StaticLimitKind, SymbolId, ValueContext,
    },
    value_origins::LocatedValueFact as ValueFact,
};
// Re-export so callers that import from this module continue to compile.
pub(crate) use crate::domain::{RelationConfidence, RelationReason};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Per-seam test-grip evidence record.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct TestGripEvidence {
    pub(crate) seam_id: SeamId,
    /// Shared records: equal grips across seams are one allocation (#5341).
    pub(crate) related_tests: Vec<Arc<RelatedTestGrip>>,
    pub(crate) reach: StageEvidence,
    /// Producer-owned unresolved-reach category when reach is `opaque` with a
    /// named witness (#5492). The reach summary remains a projection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) unresolved_reach_limit: Option<crate::domain::StaticLimitKind>,
    pub(crate) activate: StageEvidence,
    pub(crate) propagate: StageEvidence,
    pub(crate) observe: StageEvidence,
    pub(crate) discriminate: StageEvidence,
    pub(crate) observed_values: Vec<ValueFact>,
    pub(crate) missing_discriminators: Vec<MissingDiscriminatorFact>,
    /// #7007: how many related tests carry a statically contradicted
    /// exact-value assertion, counted by the producer over the FULL related
    /// set. This is the completeness authority for the contradiction gate:
    /// the evidence record's `related_tests` array is a capped projection
    /// and each entry names only its best oracle, so absence of a disclosure
    /// there cannot establish absence from the evidence set. No serde
    /// default: a stored entry predating this field must miss (the cache
    /// generation bump) rather than deserialize as a silent zero.
    pub(crate) statically_contradicted_related_tests: usize,
    /// Producer-owned Integration or InlineUnit proposal, or the typed
    /// blocker that kept the target `Missing`. Compact evidence leaves this
    /// empty so the compact classified-seam cache does not need a generation
    /// bump.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) new_test_target: Option<NewTestTargetAdmission>,
    /// Every `fn` name spelled in repair-target files this seam may name
    /// (`related_tests` files plus any admitted new-test proposal file),
    /// keyed by the indexed repo-relative path (#19135).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) repair_target_spelled_function_names: BTreeMap<PathBuf, BTreeSet<String>>,
}

impl TestGripEvidence {
    /// Whether the producer names the typed static `limit` (#10703).
    /// Panic and framework uncertainty have a reserved discriminator prefix:
    /// a source identifier mentioned by another stage is not that marker.
    pub(crate) fn names_static_limit(&self, limit: crate::domain::StaticLimitKind) -> bool {
        if self.unresolved_reach_limit == Some(limit) {
            return true;
        }
        if matches!(
            limit,
            crate::domain::StaticLimitKind::RustFrameworkOracleUnresolved
                | crate::domain::StaticLimitKind::RustPanicOutcomeUnresolved
        ) {
            if let Some(kind) = self.discriminate.static_limit_kind {
                return kind == limit;
            }
            return self
                .discriminate
                .summary
                .strip_prefix(limit.as_str())
                .is_some_and(|rest| rest.starts_with(": "));
        }
        [
            &self.reach,
            &self.activate,
            &self.propagate,
            &self.observe,
            &self.discriminate,
        ]
        .iter()
        .any(|stage| {
            stage.static_limit_kind.map_or_else(
                || stage.summary.contains(limit.as_str()),
                |kind| kind == limit,
            )
        })
    }

    /// #11402: whether the changed push is followed only to a local the
    /// test reads back by a count that pins the single push, the
    /// propagation stage's own marker.
    pub(crate) fn follows_push_to_counted_local(&self) -> bool {
        self.propagate.state == StageState::Yes
            && self
                .propagate
                .summary
                .contains(PUSHED_COLLECTION_COUNT_PINNED)
    }
}

const COMPACT_RELATED_TEST_LIMIT: usize = 12;
const EVIDENCE_PROGRESS_CHUNK: usize = 500;
const HELPER_OWNER_CALL_GRAPH_MAX_HOPS: usize = 3;

/// Per-related-test grip facts attached to a `TestGripEvidence`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RelatedTestGrip {
    /// The full evidence pass confirmed this assertion-target relation belongs
    /// to an indexed, non-function owner. Older records lack that authority.
    #[serde(skip)]
    pub(crate) assertion_targets_non_function: Option<bool>,
    pub(crate) test_name: String,
    pub(crate) file: PathBuf,
    pub(crate) line: usize,
    pub(crate) test_target: Option<TestTargetEvidence>,
    pub(crate) oracle_kind: OracleKind,
    pub(crate) oracle_strength: OracleStrength,
    pub(crate) evidence_summary: String,
    pub(crate) relation_reason: RelationReason,
    pub(crate) relation_confidence: RelationConfidence,
}

/// Hashes the identifying fields only; `Eq` still compares every field, so
/// records that differ elsewhere collide and stay distinct.
impl std::hash::Hash for RelatedTestGrip {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.test_name.hash(state);
        self.file.hash(state);
        self.line.hash(state);
        self.evidence_summary.hash(state);
        std::mem::discriminant(&self.relation_reason).hash(state);
    }
}

/// Producer-owned identity for an existing Rust test target.
///
/// This is populated from the Rust index's test function facts. Renderers may
/// display it, but may not reconstruct it from a path, name, or line tuple.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TestTargetEvidence {
    symbol_id: SymbolId,
    file: PathBuf,
    line: usize,
    test_kind: TestKind,
    relation: RelationReason,
    provenance: TestTargetProvenance,
    workspace_identity: String,
    currentness: TestTargetCurrentness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TestTargetCurrentness {
    /// Only indexed, on-disk byte-current targets are emitted as evidence;
    /// stale, missing, or invalid targets are rejected before serialization.
    Current,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TestKind {
    InlineUnit,
    Integration,
    /// An integration test in the entry file of a `[[test]]` target the
    /// package manifest declares outside the test layouts (`[[test]] path =
    /// "spec/pricing.rs"`, #15910). The manifest, not the path, makes the
    /// file a test file, so the repair route may name it as the test to
    /// edit ([`crate::analysis::is_test_surface`]).
    DeclaredIntegration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TestTargetProvenance {
    RustIndexFunction,
    #[cfg(test)]
    FixtureOnly,
}

impl TestTargetEvidence {
    pub(crate) fn from_index(
        symbol_id: SymbolId,
        file: PathBuf,
        line: usize,
        test_kind: TestKind,
        relation: RelationReason,
        workspace_identity: String,
    ) -> Self {
        Self {
            symbol_id,
            file,
            line,
            test_kind,
            relation,
            provenance: TestTargetProvenance::RustIndexFunction,
            workspace_identity,
            currentness: TestTargetCurrentness::Current,
        }
    }

    pub(crate) fn symbol_id(&self) -> &SymbolId {
        &self.symbol_id
    }

    /// Projection accessors for the RepairCard builder (#4663): the card
    /// copies these facts verbatim and never re-derives them.
    pub(crate) fn relation(&self) -> RelationReason {
        self.relation
    }

    pub(crate) fn test_kind(&self) -> TestKind {
        self.test_kind
    }

    pub(crate) fn workspace_identity(&self) -> &str {
        &self.workspace_identity
    }

    pub(crate) fn file(&self) -> &Path {
        &self.file
    }

    pub(crate) fn line(&self) -> usize {
        self.line
    }
}

#[cfg(test)]
impl TestTargetEvidence {
    pub(crate) fn fixture(name: &str, file: &std::path::Path, line: usize) -> Self {
        Self {
            symbol_id: SymbolId(format!("fixture:test:{}:{}:{}", file.display(), line, name)),
            file: file.to_path_buf(),
            line,
            // Integration-vs-inline kind comes from the typed test-file
            // authority, not a local path re-derivation (#3534).
            test_kind: if crate::analysis::rust_index::is_test_file(file) {
                TestKind::Integration
            } else {
                TestKind::InlineUnit
            },
            relation: RelationReason::DirectOwnerCall,
            provenance: TestTargetProvenance::FixtureOnly,
            workspace_identity: "fixture".to_string(),
            currentness: TestTargetCurrentness::Current,
        }
    }

    pub(crate) fn provenance(&self) -> TestTargetProvenance {
        self.provenance
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OracleSemantics {
    pub(crate) observes: String,
    pub(crate) missing: String,
    pub(crate) upgrade_suggestion: Option<String>,
}

/// Build evidence records for a slice of seams. Output is sorted by
/// `seam_id` so two runs over the same input produce identical bytes.
///
/// A cancellation checkpoint can stop this non-fallible helper early, so a
/// caller that runs under a cancellation context must checkpoint immediately
/// after this function returns before using or publishing the vector.
#[cfg(test)]
pub(crate) fn evidence_for_seams(seams: &[RepoSeam], index: &RustIndex) -> Vec<TestGripEvidence> {
    let pass = EvidencePass::new(index);
    let mut out = pass.evidence_for(seams);
    if !pass.finalize_filesystem_currentness() {
        EvidencePass::withdraw_target_bearing_evidence(&mut out);
    }
    out
}

#[cfg(test)]
std::thread_local! {
    /// Seams handed to an evidence pass on this thread (tests only): what a
    /// scoped repair start proves it did not evaluate.
    pub(crate) static EVIDENCE_SEAMS_EVALUATED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    /// Seams whose evidence this thread computed itself (tests only).
    static SEAMS_EVALUATED_ON_THREAD: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// [`evidence_for_seams`] plus the pass's limitations: the one pass-wide
/// `producer_failure` when the pass answered with the fail-closed stand-in
/// because its shared-table warm panicked (#11524), one when a file it read
/// changed before it finished (#20747), else empty. A caller that
/// persists or replays the result must not store it when the list is
/// non-empty: the stand-in is a transient fault of one run, not a property of
/// the inputs the cache key names (#13340). An undescribable failure is `Err`.
/// Reuses a grip context the seam inventory's field admission already built
/// for the same index when given one, instead of paying a second whole-index
/// context build (Wave F2a). The context's memos are keyed and deterministic,
/// so a seam's evidence does not depend on which pass built the context.
/// `None` falls back to building a fresh context.
pub(crate) fn evidence_for_seams_reporting_failure_with_shared_context<'index>(
    seams: &[RepoSeam],
    index: &'index RustIndex,
    shared_context: Option<CompactGripContext<'index>>,
) -> Result<
    (
        Vec<TestGripEvidence>,
        Vec<crate::analysis_outcome::AnalysisLimitation>,
    ),
    String,
> {
    let pass = EvidencePass::with_shared_context(index, shared_context);
    let mut evidence = pass.evidence_for(seams);
    cancellation::checkpoint()?;
    #[cfg(test)]
    if let Some(action) = BEFORE_RECAPTURE.take() {
        action();
    }
    if !pass.finalize_filesystem_currentness() {
        EvidencePass::withdraw_target_bearing_evidence(&mut evidence);
    }
    let limitations = pass.limitations()?;
    Ok((evidence, limitations))
}

/// Whether `evidence` is the fail-closed stand-in of [`EvidencePass::incomplete_evidence`]
/// (#11524): all five stages opaque with the `seam_evidence_incomplete` summary.
/// Code before #13340 could store such a result; a loader treats an entry
/// holding one as a miss, because the stand-in is one run's transient fault.
pub(crate) fn is_incomplete_stand_in(evidence: &TestGripEvidence) -> bool {
    [
        &evidence.reach,
        &evidence.activate,
        &evidence.propagate,
        &evidence.observe,
        &evidence.discriminate,
    ]
    .iter()
    .all(|stage| stage.summary == SEAM_EVIDENCE_INCOMPLETE)
}

/// Whether `evidence` was withdrawn because a file the pass read changed
/// before the pass finished (#4292). Like the stand-in, that describes one
/// run's filesystem timing, not the inputs a cache key names, so a result
/// holding it is never stored or replayed as a later stable run's answer.
pub(crate) fn is_currentness_withdrawn(evidence: &TestGripEvidence) -> bool {
    evidence.reach.summary == FILESYSTEM_CURRENTNESS_WITHDRAWN
}

#[cfg(test)]
std::thread_local! {
    static BEFORE_RECAPTURE: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

/// Test-only: run `action` once in the next complete evidence pass on this
/// thread, after its evidence is built and before its inputs are checked again.
#[cfg(test)]
pub(crate) fn on_next_recapture(action: impl FnOnce() + 'static) {
    BEFORE_RECAPTURE.set(Some(Box::new(action)));
}

/// Test-only: arm the shared-table warm panic of every [`EvidencePass`] built
/// on this thread until the guard drops, and force the warm even for a stage
/// below [`WARM_MIN_SEAMS`]. Lets a test drive a cached entry point, which
/// builds its own pass, through the #11524 failure.
#[cfg(test)]
pub(crate) struct WarmPanicGuard;

#[cfg(test)]
std::thread_local! {
    static THREAD_WARM_PANIC: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl WarmPanicGuard {
    pub(crate) fn arm(point: u8) -> Self {
        THREAD_WARM_PANIC.with(|slot| slot.set(point));
        Self
    }
}

#[cfg(test)]
impl Drop for WarmPanicGuard {
    fn drop(&mut self) {
        THREAD_WARM_PANIC.with(|slot| slot.set(0));
    }
}

/// One test context shared by several [`EvidencePass::evidence_for`]
/// calls, so a caller that evaluates seams in stages builds the test
/// context once. Its caches are keyed memoization, so a seam's evidence
/// does not depend on which seams the pass evaluated before it.
/// Fewest seams in a stage for which the whole-index tables are built up
/// front.
const WARM_MIN_SEAMS: usize = 1_000;

/// Stage summary of a seam answered without evidence because the shared-table
/// warm panicked (#11524).
pub(crate) const SEAM_EVIDENCE_INCOMPLETE: &str = "seam_evidence_incomplete: seam evidence stopped on an internal error; no exposure claim is made";

/// Paths listed in the [`EvidencePass::pass_failure`] sample.
const PASS_FAILURE_SAMPLE_PATHS: usize = 3;

/// Scope of the stand-ins a failed pass answered with; accumulates across
/// stages, so each seam and file is counted once.
#[derive(Default)]
struct IncompleteScope {
    seams: BTreeSet<String>,
    files: BTreeSet<PathBuf>,
}

/// One seam's measured cost in an [`EvidencePass::evidence_for`] call
/// (#9575). Records are observation only: nothing reads them back into
/// evidence, scheduling, memoization, or ordering, so findings are
/// identical whether the trace is collected or not.
#[derive(Clone)]
struct SeamCostRecord {
    seam_id: String,
    duration: Duration,
    worker: Option<usize>,
}

/// Seam identities named in the last-window trace line (#9575).
const LAST_WINDOW_SEAMS: usize = 16;

/// Completion-ordered per-seam costs for one evidence call. Workers push
/// after computing their seam, so push order approximates completion
/// order and the tail of the vector is the straggler window.
#[derive(Default)]
struct SeamCostTrace {
    records: std::sync::Mutex<Vec<SeamCostRecord>>,
}

impl SeamCostTrace {
    fn record(&self, seam_id: &str, duration: Duration, worker: Option<usize>) {
        if let Ok(mut records) = self.records.lock() {
            records.push(SeamCostRecord {
                seam_id: seam_id.to_owned(),
                duration,
                worker,
            });
        }
    }

    fn records(&self) -> Vec<SeamCostRecord> {
        self.records
            .lock()
            .map(|records| records.clone())
            .unwrap_or_default()
    }
}

/// Per-worker seam counts and busy time, busiest first (#9575).
fn worker_occupancy(records: &[SeamCostRecord]) -> Vec<(Option<usize>, usize, Duration)> {
    let mut by_worker: BTreeMap<Option<usize>, (usize, Duration)> = BTreeMap::new();
    for record in records {
        let entry = by_worker.entry(record.worker).or_default();
        entry.0 += 1;
        entry.1 += record.duration;
    }
    let mut rows: Vec<(Option<usize>, usize, Duration)> = by_worker
        .into_iter()
        .map(|(worker, (count, busy))| (worker, count, busy))
        .collect();
    rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    rows
}

/// Keep a seam identity inside one trace status token.
fn trace_token(text: &str, max_chars: usize) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '/' | ':' | '-') {
                ch
            } else {
                '_'
            }
        })
        .take(max_chars)
        .collect()
}

/// Emit the #9575 per-seam cost summary through the existing latency
/// trace owner. One pinned cold run can then read per-seam percentiles,
/// worker occupancy, the last-window seam identities, and the run-memo
/// hit/miss delta without a parallel telemetry system.
fn emit_seam_cost_trace(
    records: &[SeamCostRecord],
    memo_delta: crate::analysis::syntax::run_memo::MemoStats,
    total: Duration,
) {
    let durations: Vec<Duration> = records.iter().map(|record| record.duration).collect();
    if let Some(percentiles) = duration_percentiles(&durations) {
        let slowest = records
            .iter()
            .max_by_key(|record| record.duration)
            .map(|record| trace_token(&record.seam_id, 96))
            .unwrap_or_default();
        trace_latency_phase(
            "evidence_seam_durations",
            &format!(
                "seams_{}_p50_ms_{}_p90_ms_{}_p99_ms_{}_max_ms_{}_mean_ms_{}_slowest_{slowest}",
                percentiles.count,
                percentiles.p50_ms,
                percentiles.p90_ms,
                percentiles.p99_ms,
                percentiles.max_ms,
                percentiles.mean_ms,
            ),
            total,
        );
    }
    let occupancy = worker_occupancy(records);
    let busy_total: Duration = occupancy.iter().map(|row| row.2).sum();
    trace_latency_phase(
        "evidence_worker_occupancy",
        &format!(
            "summary_workers_{}_seams_{}_busy_ms_{}",
            occupancy.len(),
            records.len(),
            busy_total.as_millis(),
        ),
        total,
    );
    for (worker, count, busy) in &occupancy {
        let label = worker.map_or_else(|| "unknown".to_string(), |index| index.to_string());
        trace_latency_phase(
            "evidence_worker_occupancy",
            &format!("worker_{label}_seams_{count}_busy_ms_{}", busy.as_millis()),
            *busy,
        );
    }
    let mut window: Vec<String> = records
        .iter()
        .rev()
        .take(LAST_WINDOW_SEAMS)
        .map(|record| trace_token(&record.seam_id, 96))
        .collect();
    window.reverse();
    trace_latency_phase(
        "evidence_last_window",
        &format!("last_{}_{}", window.len(), window.join(",")),
        Duration::ZERO,
    );
    trace_latency_phase(
        "evidence_run_memo",
        &format!("hits_{}_misses_{}", memo_delta.hits, memo_delta.misses),
        Duration::ZERO,
    );
}

pub(crate) struct EvidencePass<'index> {
    context: Option<CompactGripContext<'index>>,
    /// The whole-index tables are paid once per pass, not per stage.
    shared_tables_warmed: std::sync::Once,
    pass_filesystem: Arc<crate::analysis::facts::EvidencePassFilesystemCurrentness>,
    /// The diff a review reads its changed-line seams against (#20561).
    /// `None` for every head-only pass.
    changed_lines: Option<Arc<ChangedLineReading>>,
    /// #11524: the shared-table warm panicked, so the memos it fills may be
    /// incomplete. Once set, no seam reads them; every seam gets the fail-closed
    /// stand-in instead.
    warm_failed: std::sync::atomic::AtomicBool,
    /// Set once the terminal recapture found a changed input (#20747): the
    /// file that changed, when the recapture could name it.
    changed_input: std::sync::OnceLock<Option<std::path::PathBuf>>,
    /// Seams and files answered with the stand-in. The failure is
    /// pass-wide (the memos are shared), so this is the scope of the pass's
    /// stand-ins, not the file whose input caused the panic.
    incomplete_scope: std::sync::Mutex<IncompleteScope>,
    /// Evidence records this pass has handed out. Review windows compare it
    /// with what their consumer has observed, so the live-payload trace
    /// counts records the producer issued rather than the caller's own
    /// window arithmetic (#4292).
    issued_evidence: std::sync::atomic::AtomicUsize,
    /// Test-only fault injection: 1 panics before any table is built, 2 panics
    /// after the macro-site scan memo is populated and before the rest.
    #[cfg(test)]
    inject_warm_panic: std::sync::atomic::AtomicU8,
}

impl<'index> EvidencePass<'index> {
    #[cfg(test)]
    pub(crate) fn new(index: &'index RustIndex) -> Self {
        Self::with_shared_context(index, None)
    }

    /// An evidence pass over `shared_context` when the caller already built
    /// one for this index (seam inventory's field admission, Wave F2a), else
    /// a fresh context. A shared context is already built, so it is used even
    /// where a fresh `try_new` would have been discarded on cancellation: the
    /// per-seam checkpoints in `evidence_for` then yield the same empty
    /// result a missing context would.
    pub(crate) fn with_shared_context(
        index: &'index RustIndex,
        shared_context: Option<CompactGripContext<'index>>,
    ) -> Self {
        let pass_filesystem =
            Arc::new(crate::analysis::facts::EvidencePassFilesystemCurrentness::new());
        let context_started = Instant::now();
        trace_latency_phase("evidence_context", "start", Duration::ZERO);
        // A shared context was built before this pass existed, so it joins
        // this pass's filesystem capture (#4292) instead of validating
        // targets per admission.
        let context = match shared_context {
            Some(mut shared) => {
                shared.attach_pass_filesystem(Arc::clone(&pass_filesystem));
                Some(shared)
            }
            None => CompactGripContext::try_new_with_pass_filesystem(
                index,
                Arc::clone(&pass_filesystem),
            )
            .ok(),
        };
        trace_latency_phase(
            "evidence_context",
            &format!(
                "tests_{}",
                context.as_ref().map_or(0, |context| context.tests.len())
            ),
            context_started.elapsed(),
        );
        Self {
            context,
            shared_tables_warmed: std::sync::Once::new(),
            pass_filesystem,
            changed_lines: None,
            warm_failed: std::sync::atomic::AtomicBool::new(false),
            changed_input: std::sync::OnceLock::new(),
            incomplete_scope: std::sync::Mutex::new(IncompleteScope::default()),
            issued_evidence: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            inject_warm_panic: std::sync::atomic::AtomicU8::new(
                THREAD_WARM_PANIC.with(|slot| slot.get()),
            ),
        }
    }

    /// Read this pass's changed-line seams against a review's diff (#20561).
    /// The reading is this pass's alone: it is never stored with head-keyed
    /// evidence.
    pub(crate) fn read_changed_lines(&mut self, reading: Arc<ChangedLineReading>) {
        self.changed_lines = Some(reading);
    }

    /// `seam` as this pass's diff reads it, when that differs from the head
    /// source: see [`ChangedLineReading`]. `None` without a diff and for
    /// every seam the diff does not read differently.
    pub(crate) fn seam_read_against_diff(&self, seam: &RepoSeam) -> Option<RepoSeam> {
        let reading = self.changed_lines.as_deref()?;
        let context = self.context.as_ref()?;
        let owner = context.owner_function(seam.file(), seam.display_line());
        reading.boundary_seam(seam, owner, context.index, || {
            find_related_tests_with_context(seam, context)
                .into_iter()
                .map(|(indexed, _reason)| indexed.test)
                .collect()
        })
    }

    /// Whether the shared-table warm panicked, so every seam of this pass was
    /// answered with the fail-closed stand-in (#11524).
    pub(crate) fn warm_failed(&self) -> bool {
        self.warm_failed.load(Ordering::Acquire)
    }

    #[cfg(test)]
    fn warm_forced(&self) -> bool {
        self.inject_warm_panic.load(Ordering::Acquire) != 0
    }

    #[cfg(not(test))]
    fn warm_forced(&self) -> bool {
        false
    }

    /// This pass's limitations: the [`Self::pass_failure`] limitation, the
    /// [`Self::changed_input_limitation`], or none for a healthy pass
    /// (#13340). A pass whose failure cannot be described is an explicit
    /// error, never a dropped limitation, so a walk cannot read as complete
    /// when its evidence pass failed closed.
    pub(crate) fn limitations(
        &self,
    ) -> Result<Vec<crate::analysis_outcome::AnalysisLimitation>, String> {
        self.pass_failure()
            .and_then(|failure| {
                let changed = self.changed_input_limitation()?;
                Ok(failure.into_iter().chain(changed).collect())
            })
            .map_err(|error| {
                format!(
                    "seam evidence pass failure could not be described as a limitation: {error}"
                )
            })
    }

    /// The limitation for a pass whose evidence was withdrawn because a file it
    /// read changed before it finished, or `None` when none did (#20747).
    /// Without it, the withdrawn seams read as a complete inventory with
    /// nothing actionable, and a repo badge turns green.
    fn changed_input_limitation(
        &self,
    ) -> Result<Option<crate::analysis_outcome::AnalysisLimitation>, String> {
        use crate::analysis_outcome::{
            AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
            AnalysisStage, MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
        };
        let Some(path) = self.changed_input.get() else {
            return Ok(None);
        };
        // Consumers end the detail themselves.
        let withdrawn = FILESYSTEM_CURRENTNESS_WITHDRAWN.trim_end_matches('.');
        let named = path.as_ref().map(|path| {
            format!(
                "{withdrawn}; first changed file: {}",
                path.to_string_lossy().replace('\\', "/")
            )
        });
        let detail = named
            .filter(|detail| detail.chars().count() <= MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
            .unwrap_or_else(|| withdrawn.to_owned());
        AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::Retry,
                "Run the command again once no file in the workspace is changing.",
            )?,
        )
        .with_detail(detail)
        .map(Some)
    }

    /// The single pass-wide `producer_failure` limitation for a pass whose
    /// shared-table warm panicked (#11524, #13340), or `None` when it did not.
    ///
    /// The warm is shared by the whole pass, so the failing input is unknown
    /// and every seam the pass answered is affected. The limitation therefore
    /// carries a bounded count of affected seams and files plus a capped path
    /// sample, states the failure is pass-wide, and sets no `path`: a named
    /// file is scope, never the cause. The panic payload is not kept. No
    /// output renders this yet; the stage summaries carry the named limit on
    /// every output meanwhile.
    pub(crate) fn pass_failure(
        &self,
    ) -> Result<Option<crate::analysis_outcome::AnalysisLimitation>, String> {
        use crate::analysis_outcome::{
            AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
            AnalysisStage, MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
        };
        if !self.warm_failed() {
            return Ok(None);
        }
        let scope = self
            .incomplete_scope
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lead = format!(
            "Seam evidence stopped on an internal error ({SEAM_EVIDENCE_INCOMPLETE}); \
             the failure is pass-wide and its causing input is unknown. \
             {} seams in {} files read as opaque stand-ins that make no exposure claim",
            scope.seams.len(),
            scope.files.len()
        );
        let mut detail = lead.clone();
        let mut shown = 0usize;
        for path in scope.files.iter().take(PASS_FAILURE_SAMPLE_PATHS) {
            let portable = path.to_string_lossy().replace('\\', "/");
            let next = format!(
                "{detail}{} {portable}",
                if shown == 0 {
                    "; affected sample:"
                } else {
                    ","
                }
            );
            if next.chars().count() > MAX_ANALYSIS_LIMITATION_DETAIL_CHARS {
                break;
            }
            detail = next;
            shown += 1;
        }
        if scope.files.len() > shown {
            let next = format!(
                "{detail}; {} more files not listed",
                scope.files.len() - shown
            );
            if next.chars().count() <= MAX_ANALYSIS_LIMITATION_DETAIL_CHARS {
                detail = next;
            }
        }
        let limitation = AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::InspectFailure,
                "Report the failure with the diff, then re-run; the affected seams read opaque until it is fixed.",
            )?,
        )
        .with_detail(detail)?;
        Ok(Some(limitation))
    }

    /// The fail-closed answer for a pass whose shared-table warm panicked
    /// (#11524): no memo is read, no related test or discriminator is named,
    /// and every stage is opaque, so the seam classifies `opaque` and is never
    /// a repair candidate. The panic payload is not kept: it can quote
    /// repository text.
    fn incomplete_evidence(&self, seams: &[RepoSeam]) -> Vec<TestGripEvidence> {
        let mut scope = self
            .incomplete_scope
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let stage = || {
            StageEvidence::new(
                StageState::Opaque,
                Confidence::Low,
                SEAM_EVIDENCE_INCOMPLETE,
            )
        };
        let mut out: Vec<TestGripEvidence> = seams
            .iter()
            .map(|seam| {
                scope.files.insert(seam.file().to_path_buf());
                scope.seams.insert(seam.id().as_str().to_owned());
                TestGripEvidence {
                    seam_id: seam.id().clone(),
                    related_tests: Vec::new(),
                    reach: stage(),
                    activate: stage(),
                    propagate: stage(),
                    observe: stage(),
                    discriminate: stage(),
                    observed_values: Vec::new(),
                    missing_discriminators: Vec::new(),
                    statically_contradicted_related_tests: 0,
                    new_test_target: None,
                    repair_target_spelled_function_names: BTreeMap::new(),
                    unresolved_reach_limit: None,
                }
            })
            .collect();
        out.sort_by(|a, b| a.seam_id.as_str().cmp(b.seam_id.as_str()));
        out
    }

    /// The tests `admit(file, header_line)` accepts, as context positions,
    /// for [`Self::seams_kept_by_scope`] (#12940). Empty when the context
    /// could not be built.
    pub(crate) fn related_test_pool(
        &self,
        admit: impl Fn(&Path, usize) -> bool,
    ) -> BTreeSet<usize> {
        let Some(context) = self.context.as_ref() else {
            return BTreeSet::new();
        };
        context
            .tests
            .iter()
            .enumerate()
            .filter(|(_, indexed)| admit(&indexed.test.file, indexed.test.start_line))
            .map(|(position, _)| position)
            .collect()
    }

    /// For each of `ordinals`, whether its seam is kept: `keep` accepts it,
    /// or it relates to a test in `pool`, by a reason `counts_relation`
    /// accepts, under the same relation authority evidence uses. Every seam is kept when the context is missing, so a
    /// failed build never hides a seam here. A cancelled lookup keeps its
    /// seam; the caller's checkpoint then stops the run.
    pub(crate) fn seams_kept_by_scope(
        &self,
        seams: &[RepoSeam],
        ordinals: &[usize],
        keep: impl Fn(&RepoSeam) -> bool + Sync,
        pool: &BTreeSet<usize>,
        counts_relation: fn(RelationReason) -> bool,
    ) -> Vec<bool> {
        let Some(context) = self.context.as_ref() else {
            return vec![true; ordinals.len()];
        };
        let token = cancellation::current_token();
        let overlay = crate::analysis::committed_source::current_overlay();
        let cache_base_answers = crate::analysis::seam_cache::current_cache_base_answer_scope();
        let direct_calls = PoolDirectCalls::default();
        ordinals
            .par_iter()
            .map(|ordinal| {
                let seam = &seams[*ordinal];
                if keep(seam) {
                    return true;
                }
                if pool.is_empty() {
                    return false;
                }
                crate::analysis::seam_cache::with_cache_base_answer_scope(
                    &cache_base_answers,
                    || {
                        cancellation::with_optional_token(token.as_ref(), || {
                            crate::analysis::committed_source::with_overlay(overlay.clone(), || {
                                cancellation::checkpoint().is_err()
                                    || relates_to_pool_test(
                                        seam,
                                        context,
                                        pool,
                                        counts_relation,
                                        &direct_calls,
                                    )
                            })
                        })
                    },
                )
            })
            .collect()
    }

    /// Drop memoized owner/AST detail at a window boundary. Immutable test
    /// indexes and file-bounded scalar/line facts stay reusable.
    pub(crate) fn clear_window_memos(&self) {
        if let Some(context) = &self.context {
            context.clear_window_memos();
        }
    }

    #[cfg(test)]
    pub(crate) fn tracked_path_count(&self) -> usize {
        self.pass_filesystem.tracked_path_count()
    }

    /// Recapture every path admitted during this pass and emit the latency
    /// receipt naming `pass_capture_terminal` granularity (#4292).
    pub(crate) fn finalize_filesystem_currentness(&self) -> bool {
        let Some(context) = self.context.as_ref() else {
            return true;
        };
        let Some(authority) = context.index.workspace_authority.as_ref() else {
            return true;
        };
        let terminal_started = Instant::now();
        let verified = self.pass_filesystem.verify_terminal_generation(authority);
        let ok = verified.is_ok();
        if let Err(path) = verified {
            // A second recapture of the same pass keeps the first answer.
            let _ = self.changed_input.set(path);
        }
        if ok {
            trace_latency_phase(
                "evidence_filesystem_currentness",
                &format!(
                    "granularity=pass_capture_terminal distinct_paths={}",
                    self.pass_filesystem.tracked_path_count()
                ),
                terminal_started.elapsed(),
            );
        } else {
            trace_latency_phase(
                "evidence_filesystem_currentness",
                "stale_generation",
                terminal_started.elapsed(),
            );
        }
        ok
    }

    /// Remove target-bearing repair facts when publication-boundary recapture
    /// fails (#4292).
    ///
    /// Withdrawal must never raise a seam's class: clearing
    /// `missing_discriminators` alone would turn an all-`Yes` seam held at
    /// `WeaklyGripped` by a missing discriminator into `StronglyGripped`. The
    /// stages read from a stale pass are not current either, so every stage
    /// is demoted the same way an unverified property provider demotes them
    /// (reach opaque, the rest unknown) and the seam classifies `Opaque`.
    pub(crate) fn withdraw_target_bearing_evidence(evidence: &mut [TestGripEvidence]) {
        for entry in evidence {
            demote_stages_unverified(
                entry,
                FILESYSTEM_CURRENTNESS_WITHDRAWN.to_owned(),
                FILESYSTEM_CURRENTNESS_WITHDRAWN,
            );
            entry.related_tests = entry
                .related_tests
                .iter()
                .map(|related| {
                    if related.test_target.is_none() {
                        Arc::clone(related)
                    } else {
                        let mut stripped = (**related).clone();
                        stripped.test_target = None;
                        Arc::new(stripped)
                    }
                })
                .collect();
            entry.missing_discriminators.clear();
            entry.new_test_target = None;
        }
    }

    /// Evidence for `seams`, sorted by `seam_id`; empty when the context
    /// could not be built. Carries the same cancellation contract as
    /// [`evidence_for_seams`].
    pub(crate) fn evidence_for(&self, seams: &[RepoSeam]) -> Vec<TestGripEvidence> {
        let evidence = self.evidence_for_traced(seams, latency_trace_enabled());
        self.issued_evidence
            .fetch_add(evidence.len(), std::sync::atomic::Ordering::Relaxed);
        evidence
    }

    /// Evidence records [`Self::evidence_for`] has returned over this pass.
    pub(crate) fn issued_evidence(&self) -> usize {
        self.issued_evidence
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// [`Self::evidence_for`] with explicit per-seam cost collection
    /// (#9575). Collection only observes durations, worker indices, and
    /// memo counters; it never feeds evidence, scheduling, or ordering,
    /// so the returned vector is byte-identical either way.
    fn evidence_for_traced(
        &self,
        seams: &[RepoSeam],
        collect_cost_trace: bool,
    ) -> Vec<TestGripEvidence> {
        let Some(context) = self.context.as_ref() else {
            return Vec::new();
        };
        if seams.is_empty() {
            // An empty stage must not pay the whole-index warm below.
            return Vec::new();
        }
        super::work_counts::record_evidence_seams_evaluated(seams.len());
        #[cfg(test)]
        EVIDENCE_SEAMS_EVALUATED.with(|count| count.set(count.get() + seams.len()));
        let evidence_started = Instant::now();
        let cost_trace = collect_cost_trace.then(|| Arc::new(SeamCostTrace::default()));
        let memo_before = cost_trace
            .as_ref()
            .map(|_| crate::analysis::syntax::run_memo::memo_stats());
        // Seams are independent and the context's memos are keyed, so the
        // pass runs on the rayon pool. Workers inherit this thread's
        // cancellation token and committed-source overlay; a cancelled
        // worker drops its seam, and the caller's checkpoint discards the
        // partial vector exactly as it did for the serial loop.
        let token = cancellation::current_token();
        let overlay = crate::analysis::committed_source::current_overlay();
        let cache_base_answers = crate::analysis::seam_cache::current_cache_base_answer_scope();
        // Capture the listener on this thread. Rayon workers do not inherit
        // the inventory-progress thread-local, so they must hold the Arc.
        let units_listener = super::inventory_progress::current_listener();
        let total_units = u64::try_from(seams.len()).unwrap_or(u64::MAX);
        // Report the honest denominator before the whole-index warm so a
        // tens-of-seconds table build is not another unquantified stall
        // (#8643).
        super::inventory_progress::report_units(0, total_units);
        // #9211: a stage large enough to need the whole-index tables pays
        // for them here, before any seam is queued, instead of the first
        // worker to ask building one in line while its siblings wait. A first
        // review stage of a few dozen seams reads none of them, and the warm
        // costs tens of seconds on a workspace the size of ripr-swarm.
        if seams.len() >= WARM_MIN_SEAMS || self.warm_forced() {
            self.warm_shared_tables(context, token.as_ref(), &overlay);
        }
        if self.warm_failed.load(Ordering::Acquire) {
            return self.incomplete_evidence(seams);
        }
        let processed = AtomicUsize::new(0);
        // Schedule heavyweight seams first (LPT) so a single high-fanout seam
        // does not start near the end of the pass and create a Rayon tail
        // stall (#5363); `out` is still sorted by `seam_id` below.
        let mut ordered_seams: Vec<&RepoSeam> = seams.iter().collect();
        ordered_seams.sort_by(|a, b| {
            estimated_seam_cost(b, context)
                .cmp(&estimated_seam_cost(a, context))
                .then_with(|| a.id().as_str().cmp(b.id().as_str()))
        });
        // Each worker holds a run memo scope for its share of the seams, so a
        // pure per-source product (the shadow check's item-syntax scan of a
        // test body) is computed once per distinct source on that worker, not
        // once per (seam, test, oracle) ask (#13577).
        let evaluate = |seam: &RepoSeam| -> Option<TestGripEvidence> {
            #[cfg(test)]
            SEAMS_EVALUATED_ON_THREAD.with(|count| count.set(count.get() + 1));
            crate::analysis::seam_cache::with_cache_base_answer_scope(&cache_base_answers, || {
                cancellation::with_optional_token(token.as_ref(), || {
                    crate::analysis::committed_source::with_overlay(overlay.clone(), || {
                        cancellation::checkpoint().ok()?;
                        let seam_started = cost_trace.as_ref().map(|_| Instant::now());
                        let related = find_related_tests_with_context(seam, context);
                        cancellation::checkpoint().ok()?;
                        let evidence = evidence_for_seam_with_context(seam, context, related);
                        cancellation::checkpoint().ok()?;
                        if let (Some(trace), Some(started)) = (&cost_trace, seam_started) {
                            trace.record(
                                seam.id().as_str(),
                                started.elapsed(),
                                rayon::current_thread_index(),
                            );
                        }
                        let processed = processed.fetch_add(1, Ordering::Relaxed) + 1;
                        if processed.is_multiple_of(EVIDENCE_PROGRESS_CHUNK)
                            || processed == seams.len()
                        {
                            trace_latency_phase(
                                "evidence_for_seams_progress",
                                &format!("processed_{processed}_of_{}", seams.len()),
                                evidence_started.elapsed(),
                            );
                            if let Some(listener) = units_listener.as_ref() {
                                let completed = u64::try_from(processed).unwrap_or(u64::MAX);
                                listener(completed, total_units);
                            }
                        }
                        Some(evidence)
                    })
                })
            })
        };
        // A small stage skipped the warm above, and its seams are usually
        // alternatives inside one function (the choices of a stub route), so
        // each worker would run the same whole-index scans in line beside the
        // others. The heaviest seam goes first on this thread, where those
        // scans may use the pool, and the rest read its answers (#8629). With
        // one worker there is nothing to share out, and parses are kept per
        // thread, so a second thread would only parse the same files again.
        let mut out: Vec<TestGripEvidence> = Vec::with_capacity(seams.len());
        let mut queued = ordered_seams.as_slice();
        if seams.len() < WARM_MIN_SEAMS
            && rayon::current_num_threads() > 1
            && crate::analysis::classify::nested_parallelism_allowed()
            && let Some((first, rest)) = ordered_seams.split_first()
            && !rest.is_empty()
            && rest
                .iter()
                .all(|seam| seam.owner() == first.owner() && seam.file() == first.file())
        {
            let _scope = crate::analysis::syntax::run_memo::enter();
            out.extend(evaluate(first));
            queued = rest;
        }
        out.par_extend(
            queued
                .par_iter()
                .map_init(crate::analysis::syntax::run_memo::enter, |_scope, seam| {
                    evaluate(seam)
                })
                .flatten(),
        );
        out.sort_by(|a, b| a.seam_id.as_str().cmp(b.seam_id.as_str()));
        if out.is_empty()
            && cancellation::current_token()
                .as_ref()
                .and_then(|token| token.observed_abort())
                .is_some()
        {
            // #5341: a cancelled pass must not leave provisional shared-grip
            // records pinned on the generation-local pool.
            context.clear_window_memos();
        }
        if let (Some(trace), Some(before)) = (&cost_trace, memo_before) {
            let memo_delta = crate::analysis::syntax::run_memo::memo_stats().since(before);
            emit_seam_cost_trace(&trace.records(), memo_delta, evidence_started.elapsed());
        }
        out
    }

    /// Pay the macro-site scan, the unseen-reach names and the type-mention
    /// index once per pass, on the caller, where the scans fan out over the
    /// pool.
    fn warm_shared_tables(
        &self,
        context: &CompactGripContext<'_>,
        token: Option<&cancellation::AnalysisCancellationToken>,
        overlay: &Option<std::sync::Arc<crate::analysis::committed_source::CommittedSourceOverlay>>,
    ) {
        self.shared_tables_warmed.call_once(|| {
            // #11524: a panic here must not unwind the caller or leave a
            // possibly-incomplete memo readable. The payload is dropped from
            // evidence and findings because it can quote repository text; the
            // process panic hook may still report it separately.
            let warmed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                cancellation::with_optional_token(token, || {
                    crate::analysis::committed_source::with_overlay(overlay.clone(), || {
                        // A cancelled pass returns no evidence, so it stops paying
                        // for tables nobody will read.
                        if cancellation::checkpoint().is_err() {
                            return;
                        }
                        #[cfg(test)]
                        if self.inject_warm_panic.load(Ordering::Acquire) == 1 {
                            std::panic::resume_unwind(Box::new(
                                "injected seam warm panic (#11524)",
                            ));
                        }
                        let started = Instant::now();
                        context.prime_pin_syntax_scan();
                        trace_latency_phase("evidence_macro_scan", "primed", started.elapsed());
                        #[cfg(test)]
                        if self.inject_warm_panic.load(Ordering::Acquire) == 2 {
                            std::panic::resume_unwind(Box::new(
                                "injected seam warm panic after scan (#11524)",
                            ));
                        }
                        if cancellation::checkpoint().is_err() {
                            return;
                        }
                        let started = Instant::now();
                        context.unseen_reach_names();
                        trace_latency_phase("evidence_unseen_reach", "built", started.elapsed());
                        if cancellation::checkpoint().is_err() {
                            return;
                        }
                        let started = Instant::now();
                        context.type_mentions();
                        trace_latency_phase("evidence_type_mentions", "built", started.elapsed());
                    });
                });
            }));
            if warmed.is_err() {
                self.warm_failed.store(true, Ordering::Release);
            }
        });
    }
}

/// Build evidence for a single seam.
#[cfg(test)]
pub(crate) fn evidence_for_seam(seam: &RepoSeam, index: &RustIndex) -> TestGripEvidence {
    let context = CompactGripContext::new(index);
    let related = find_related_tests_with_context(seam, &context);
    evidence_for_seam_with_context(seam, &context, related)
}

/// Whether a test that pins another function lends this seam no oracle
/// (#12060 match arms, #12434 predicate boundaries, #12600/#12671 returned
/// values, #7894 fields of a returned record, #20497 error variants). Every kind reads a value
/// another indexed function also produces, so an assertion on that function
/// says nothing about the owner's branch.
///
/// A field counts only when the owner's return value is the record that holds
/// it: a record the owner stores can be read back through another function.
///
/// A predicate boundary, returned value, error variant or returned field refuses only when some related test
/// is tied to the owner by a relation that establishes reach. With no such
/// test every
/// related test is proximity-only, activation stays unknown, and stripping
/// the lent oracle would move the seam from `activation_unknown` to
/// `reachable_unrevealed` (rule 4 of seam classification), claiming tests run
/// a seam nothing is seen calling. Callers pass the complete relation set,
/// never a rank-limited or per-test slice, so every entry point agrees.
fn refuses_other_function_oracle(
    seam: &RepoSeam,
    relations: impl IntoIterator<Item = RelationReason>,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
) -> bool {
    let mut reached = relations
        .into_iter()
        .map(|reason| reason.establishes_reach(owner_fn.is_some()));
    match seam.kind() {
        SeamKind::MatchArm => true,
        SeamKind::PredicateBoundary | SeamKind::ReturnValue | SeamKind::ErrorVariant => {
            reached.any(|reaches| reaches)
        }
        SeamKind::FieldConstruction => {
            reached.any(|reaches| reaches)
                && WholeValueFieldPin::establish(seam, owner_fn, index).is_some()
        }
        _ => false,
    }
}

/// #12060: the related tests as the stage evidence should read them. A match
/// arm names an enum variant other functions also return, so a test related
/// to the owner only by file or module cannot confirm the arm through an
/// assertion that calls a different indexed function with no path to the
/// owner (`assert_eq!(reduce(..), Reduction::Over(..))` for an arm of
/// `consume`). Repo relation also ties such a test by assertion affinity,
/// because the assertion names the arm's variant, so that tie is refused
/// the same way. A predicate boundary in the owner (`wait < 5` in `consume`)
/// is refused alike (#12434). `ripr check` refuses the same assertion per
/// assertion (RIPR-SPEC-0094, #11552); the repo seam must agree.
///
/// Owner reach is a reverse graph walk plus a lazy unbounded closure. Build it
/// once per call and pass the whole related set: ranking must not rebuild it
/// with a one-element slice per related test (#12478).
fn credited_related_tests<'a>(
    context: &CompactGripContext<'_>,
    owner_fn: Option<&FunctionSummary>,
    related: &[(&'a TestSummary, RelationReason)],
    refuse_other_function_oracle: bool,
    seam_kind: SeamKind,
    seam_expression: &str,
    claims_pin: Option<&claims_payload_pin::ClaimsPayloadPin<'_>>,
) -> CreditedViews<'a> {
    let mut unrun_withheld = false;
    let owner_reach = (refuse_other_function_oracle || any_related_without_a_call(related.iter()))
        .then(|| {
            owner_fn.map(|owner| {
                #[cfg(test)]
                CREDITED_OWNER_REACH_BUILDS.with(|count| count.set(count.get() + 1));
                (owner, context.transitive_reach.owner_reach(&owner.name))
            })
        })
        .flatten();
    // The refusals below wait for the seam-level gate; the no-call-path rule
    // (#12256) does not.
    let refusing_reach = owner_reach
        .as_ref()
        .filter(|_| refuse_other_function_oracle);
    // A local the assertion reads is the function that bound it, so its
    // initializer joins the text, the same attribution `ripr check` makes
    // (#12056, #12264).
    let pins_other_function = |owner: &FunctionSummary,
                               test: &TestSummary,
                               oracle: &OracleFact,
                               direct_kind: Option<SeamKind>| {
        refusing_reach.is_some_and(|(_, reach)| {
            context.other_function_pin_decision(owner, test, oracle, direct_kind, || {
                if let Some(kind) = direct_kind.filter(|kind| *kind != SeamKind::FieldConstruction)
                {
                    let family = match kind {
                        SeamKind::PredicateBoundary => crate::domain::ProbeFamily::Predicate,
                        SeamKind::ReturnValue => crate::domain::ProbeFamily::ReturnValue,
                        _ => return false,
                    };
                    return reach.direct_test_asserts_unrelated_constant(
                        owner,
                        test,
                        oracle,
                        || {
                            context.pin_syntax().admits_assertion_family(
                                family,
                                Some(owner),
                                test,
                                oracle,
                                context.index,
                            )
                        },
                    );
                }
                let text = super::classifier::assertion_text_with_local_initializers(
                    context.index,
                    test,
                    &oracle.text,
                    owner,
                );
                reach.assertion_pins_other_function(owner, test, oracle, &text)
                    && (direct_kind != Some(SeamKind::FieldConstruction)
                        || !reach.asserted_value_may_derive_from_owner(test, oracle))
            })
        })
    };
    // #19151: the repo reading of the #18943 rule. A test related only by
    // proximity (or assertion affinity, which for a function owner is a name
    // match, not a call) whose assertion shares nothing but a crate-constant
    // name with the changed return expression does not show it observes the
    // owner's result while another related test reaches the owner by a call.
    // Opaque macros keep the established allowance, as in `ripr check`, and
    // so does a test with a named call path to the owner (it calls the owner
    // or an indexed helper that reaches it, the #18943 review's allowance).
    // An owner the name walk cannot follow (`From::from` run by `.into()`,
    // `Default::default`, a macro body naming it) is left alone: dropping
    // the oracle of a test that does run it would publish a seam with no
    // oracle, where `ripr check` only weakens the same assertion.
    let constant_name_refusal = (seam_kind == SeamKind::ReturnValue
        && refusing_reach.is_some_and(|(owner, reach)| !reach.name_walk_is_blind(owner))
        && !related.iter().any(|(test, reason)| {
            reason.establishes_reach(true) && super::classify::invokes_opaque_macro(&test.body)
        }))
    // The parameter names are the ones `ripr check` reads, so a signature
    // wrapped over several lines exempts them the same way.
    .then(|| owner_fn.map(super::classifier::owner_parameter_names))
    .flatten();
    let mut views: Vec<std::borrow::Cow<'a, TestSummary>> = related
        .iter()
        .map(|(test, reason)| {
            let mut view = std::borrow::Cow::Borrowed(*test);
            let direct = *reason == RelationReason::DirectOwnerCall
                && matches!(
                    seam_kind,
                    SeamKind::PredicateBoundary
                        | SeamKind::ReturnValue
                        | SeamKind::FieldConstruction
                );
            if let Some((owner, _)) = refusing_reach
                && (direct
                    || reason.is_proximity_only()
                    || *reason == RelationReason::AssertionTargetAffinity)
            {
                // One decision per oracle: the text it reads is rebuilt from
                // the whole test body, so ask once and drop by position
                // rather than once to detect and again to retain.
                let pins: Vec<bool> = test
                    .assertions
                    .iter()
                    .map(|oracle| {
                        pins_other_function(owner, test, oracle, direct.then_some(seam_kind))
                    })
                    .collect();
                if pins.contains(&true) {
                    let mut position = 0;
                    view.to_mut().assertions.retain(|_| {
                        position += 1;
                        !pins[position - 1]
                    });
                }
            }
            if let Some(parameters) = &constant_name_refusal
                && (reason.is_proximity_only()
                    || *reason == RelationReason::AssertionTargetAffinity)
                && !super::classify::invokes_opaque_macro(&test.body)
                && !refusing_reach.is_some_and(|(_, reach)| reach.test_calls_owner_reaching(test))
            {
                let keep: Vec<bool> = view
                    .assertions
                    .iter()
                    .map(|oracle| {
                        !super::classify::assertion_shares_only_constant_names(
                            seam_expression,
                            &oracle.text,
                            parameters,
                        )
                    })
                    .collect();
                if keep.contains(&false) {
                    let mut position = 0;
                    view.to_mut().assertions.retain(|_| {
                        position += 1;
                        keep[position - 1]
                    });
                }
            }
            // #12394 item 3: the claims statements `ripr check` credits
            // through the owner pin join the view the stages read.
            if let Some(pin) = claims_pin {
                let admitted = pin.admitted_oracles(&view, context.index, context.pin_syntax());
                if !admitted.is_empty() {
                    view.to_mut().assertions.extend(admitted);
                }
                // #13005: a plain `assert_eq!` whose literal the current
                // owner provably does not return fails at baseline.
                let withheld = pin.literal_withheld(&view, context.index, context.pin_syntax());
                if !withheld.is_empty() {
                    let mut position = 0;
                    view.to_mut().assertions.retain(|_| {
                        position += 1;
                        !withheld.contains(&(position - 1))
                    });
                }
            }
            // #16188: an owner call that only an untrusted inner macro holds
            // is not established by the assertion.
            if let Some(owner) = owner_fn {
                let source = context
                    .index
                    .files()
                    .get(&test.file)
                    .map(|facts| facts.data().source.as_ref());
                if let Some(assertions) = macro_operand_owner_call::demoted_view(
                    &view,
                    &macro_operand_owner_call::OwnerName::of(owner),
                    source,
                ) {
                    view.to_mut().assertions = assertions;
                }
            }
            view
        })
        .collect();
    // #19208: a pin beside a statement that always fails. The check reads the
    // test's own file, and an owner may have tests in hundreds of them, so the
    // files are read together before the views are asked one by one (#8629).
    always_failing_pin::prime(&views, context.index, context.pin_syntax());
    for ((test, reason), view) in related.iter().zip(&mut views) {
        if let Some(assertions) =
            always_failing_pin::demoted_view(view, context.index, context.pin_syntax())
        {
            view.to_mut().assertions = assertions;
        }
        // #12256: a test tied to the owner only by proximity or assertion
        // affinity that provably cannot run it observes nothing of it
        // through an assertion that calls nothing. An assertion that calls
        // a function is left to the other-function refusals above, so a
        // seam with no runner keeps that credit (#12434, #12600).
        if let Some((owner, reach)) = owner_reach.as_ref()
            && related_without_a_call(*reason)
            && !view.assertions.is_empty()
            && reach.test_cannot_run_owner(owner, test)
        {
            let calls: Vec<bool> = view
                .assertions
                .iter()
                .map(|oracle| {
                    reach.text_calls_indexed_function(
                        &super::classifier::assertion_text_with_local_initializers(
                            context.index,
                            test,
                            &oracle.text,
                            owner,
                        ),
                    )
                })
                .collect();
            if calls.contains(&false) {
                unrun_withheld = true;
                let mut position = 0;
                view.to_mut().assertions.retain(|_| {
                    position += 1;
                    calls[position - 1]
                });
            }
        }
    }
    CreditedViews {
        views,
        unrun_withheld,
    }
}

/// [`credited_related_tests`] for `related`, with the claims pin those tests
/// establish.
fn credit_views<'a>(
    seam: &RepoSeam,
    context: &CompactGripContext<'_>,
    owner_fn: Option<&FunctionSummary>,
    related: &[(&'a TestSummary, RelationReason)],
    refuse_other_function_oracle: bool,
) -> CreditedViews<'a> {
    let claims_pin = claims_payload_pin::ClaimsPayloadPin::establish(
        seam,
        owner_fn,
        context.index,
        related.iter().map(|(test, _)| *test),
    );
    credited_related_tests(
        context,
        owner_fn,
        related,
        refuse_other_function_oracle,
        seam.kind(),
        seam.expression(),
        claims_pin.as_ref(),
    )
}

/// [`credited_related_tests`]' answer: the views the stages read, and whether
/// the no-call-path rule (#12256) removed an oracle from any of them.
struct CreditedViews<'a> {
    views: Vec<std::borrow::Cow<'a, TestSummary>>,
    unrun_withheld: bool,
}

/// A relation that ties a test to the seam without any call to its owner.
fn related_without_a_call(reason: RelationReason) -> bool {
    reason.is_proximity_only() || reason == RelationReason::AssertionTargetAffinity
}

fn any_related_without_a_call<'r>(
    mut related: impl Iterator<Item = &'r (&'r TestSummary, RelationReason)>,
) -> bool {
    related.any(|(_, reason)| related_without_a_call(*reason))
}

/// #12256: what the stages say once the no-call-path rule left no oracle. With reach `no` they read as they do for a
/// seam with no related test. Otherwise, with no related test seen running
/// the owner, `observe` and `discriminate` are not established rather than
/// absent: `no` would rank the seam `reachable_unrevealed`, a gap claim
/// about tests nothing shows running it.
fn stages_without_a_call_path(
    reasons: &[(&TestSummary, RelationReason)],
    credited: &[&TestSummary],
    unrun_withheld: bool,
    reach: &StageEvidence,
    [propagate, observe, discriminate]: [&mut StageEvidence; 3],
) {
    if !unrun_withheld
        || reasons
            .iter()
            .any(|(_, reason)| !related_without_a_call(*reason))
        || credited.iter().any(|test| !test.assertions.is_empty())
    {
        return;
    }
    let unrun = reach.state == StageState::No;
    let stage = |state: StageState| {
        StageEvidence::new(
            state,
            Confidence::Medium,
            "No related test is shown to run the owner, so none lends an oracle",
        )
    };
    let state = if unrun {
        StageState::No
    } else {
        StageState::Unknown
    };
    if unrun {
        *propagate = stage(StageState::No);
    }
    *observe = stage(state.clone());
    *discriminate = stage(state);
}

/// Cheap lock-free cost estimate for LPT scheduling before `par_iter()` (#5363).
fn estimated_seam_cost(seam: &RepoSeam, context: &CompactGripContext<'_>) -> (usize, usize) {
    let owner_name = seam.owner().rsplit("::").next().unwrap_or(seam.owner());
    let candidate_tests = context
        .tests_by_call_name
        .get(owner_name)
        .map_or(0, Vec::len)
        + context
            .tests_by_helper_owner_call_name
            .get(owner_name)
            .map_or(0, Vec::len)
        + context
            .tests_by_target_affinity_owner_call_name
            .get(owner_name)
            .map_or(0, Vec::len)
        + crate::analysis::classify::module_stem(seam.file())
            .and_then(|stem| context.tests_by_file_stem.get(&stem))
            .map_or(0, Vec::len);
    let line_span = seam.source_lines().map_or(1, |(start, end)| {
        end.saturating_sub(start).saturating_add(1)
    });
    (candidate_tests, line_span)
}

fn evidence_for_seam_with_context<'a>(
    seam: &RepoSeam,
    context: &CompactGripContext<'_>,
    mut related_with_reason: Vec<(&'a CompactTest<'a>, RelationReason)>,
) -> TestGripEvidence {
    let owner_fn = context.owner_function(seam.file(), seam.display_line());
    let best_oracles =
        sort_related_tests_for_seam(seam, context, owner_fn, &mut related_with_reason);
    let related_indexed: Vec<&CompactTest<'_>> = related_with_reason
        .iter()
        .map(|(indexed, _reason)| *indexed)
        .collect();

    let related: Vec<&TestSummary> = related_indexed.iter().map(|indexed| indexed.test).collect();

    let related_reasons: Vec<(&TestSummary, RelationReason)> = related_with_reason
        .iter()
        .map(|(indexed, reason)| (indexed.test, *reason))
        .collect();
    let reach = reach_evidence(seam, &related_reasons, owner_fn, context);
    let unresolved_reach_limit =
        unresolved_reach_limit_for_owner(reach.state.clone(), owner_fn, context, &reach.summary);
    let (mut activate, observed_values, mut missing_discriminators) =
        activate_evidence(seam, &related_indexed, context, owner_fn);
    weaken_unselected_arm(
        seam,
        &related,
        owner_fn,
        context,
        &mut activate,
        &mut missing_discriminators,
    );
    let before_arm = BeforeArmActivation::snapshot(&activate, &missing_discriminators);
    weaken_seam_in_unselected_arm(
        seam,
        &related,
        owner_fn,
        context,
        &mut activate,
        &mut missing_discriminators,
    );
    weaken_seam_in_unentered_if(
        seam,
        &related,
        owner_fn,
        context,
        &mut activate,
        &mut missing_discriminators,
    );
    let pin_syntax = context.pin_syntax();
    let refuse = refuses_other_function_oracle(
        seam,
        related_reasons.iter().map(|(_, reason)| *reason),
        owner_fn,
        context.index,
    );
    let claims_pin = claims_payload_pin::ClaimsPayloadPin::establish(
        seam,
        owner_fn,
        context.index,
        related_reasons.iter().map(|(test, _)| *test),
    );
    let credited_views = credited_related_tests(
        context,
        owner_fn,
        &related_reasons,
        refuse,
        seam.kind(),
        seam.expression(),
        claims_pin.as_ref(),
    );
    let credited: Vec<&TestSummary> = credited_views.views.iter().map(AsRef::as_ref).collect();
    let mut propagate = propagate_evidence(seam, &credited, owner_fn, context.index, pin_syntax);
    let mut observe = observe_evidence(&credited);
    let mut discriminate = discriminate_evidence(
        seam,
        &credited,
        owner_fn,
        context.index,
        pin_syntax,
        before_arm.pairing_guard_input(&activate, &missing_discriminators),
    );
    stages_without_a_call_path(
        &related_reasons,
        &credited,
        credited_views.unrun_withheld,
        &reach,
        [&mut propagate, &mut observe, &mut discriminate],
    );

    // One admission per test file for this seam: the verdict depends only on
    // the (test file, seam file) pair, and a file's tests share it (#5361).
    let mut validated_targets: HashMap<&Path, bool> = HashMap::new();
    let indexed_non_function_owner = owner_fn.is_none()
        && super::rust_index::find_file_facts(context.index, seam.file())
            .is_some_and(|facts| !facts.used_lexical_fallback);
    let related_tests: Vec<Arc<RelatedTestGrip>> = related_with_reason
        .iter()
        .zip(best_oracles)
        .map(|((indexed, reason), oracle)| {
            context.share_grip(related_test_grip(
                seam,
                indexed.test,
                *reason,
                indexed_non_function_owner,
                context,
                oracle,
                &mut validated_targets,
            ))
        })
        .collect();
    let new_test_target = new_test_target_admission(seam, context);
    // Counted over the full related set, not the rendered record projection:
    // this count is the contradiction gate's completeness authority (#7007).
    let statically_contradicted_related_tests = related
        .iter()
        .filter(|test| test_has_contradicted_assertion(test, owner_fn, context.index))
        .count();

    // For a changed match arm: which related tests run the arm through their
    // one call of the owner (aligned with `related_tests`). Empty when
    // neither reading below can say so, so the start withholds.
    let arm_literal_tests: Vec<bool> = owner_fn
        .filter(|_| seam.kind() == SeamKind::MatchArm)
        .map(|owner| arm_selecting_one_call_tests(seam, owner, &related, context.index))
        .unwrap_or_default();
    if activate.state == StageState::Yes {
        let reaching: Vec<&TestSummary> = related_with_reason
            .iter()
            .filter(|(_, reason)| reason.establishes_reach(owner_fn.is_some()))
            .map(|(indexed, _)| indexed.test)
            .collect();
        missing_discriminators.extend(owner_result_binding::assigned_field_weak_read_fact(
            seam, &reaching, context, owner_fn,
        ));
    }
    let path_established = [&reach, &activate, &propagate]
        .iter()
        .all(|stage| stage.state == StageState::Yes);
    if let Some(fact) = return_value_missing_discriminator(
        seam,
        AlignedRelatedTests {
            grips: &related_tests,
            summaries: &related,
            passes_arm_literal: &arm_literal_tests,
        },
        path_established.then_some(&discriminate),
        statically_contradicted_related_tests,
        owner_fn,
        context.index,
    ) {
        missing_discriminators.push(fact);
    }
    if reach.state == StageState::No
        && missing_discriminators.is_empty()
        && let Some(fact) = uncalled_owner_value_discriminator(seam, owner_fn, context.index)
    {
        missing_discriminators.push(fact);
    }

    let mut evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests,
        reach,
        unresolved_reach_limit,
        activate,
        propagate,
        observe,
        discriminate,
        observed_values,
        missing_discriminators,
        statically_contradicted_related_tests,
        new_test_target,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    // #8600: read over the full related set, the same set the stages read.
    let saturated = call_budget::any_saturated(related.iter().copied());
    call_budget::withhold(&mut evidence, saturated);
    // #10703: the same named limit `check` applies to a `#[should_panic]`
    // test whose panic may be the changed code's.
    let panicking = panic_outcome::deciding_tests(
        related_with_reason
            .iter()
            .filter(|(_, reason)| *reason == RelationReason::DirectOwnerCall)
            .map(|(indexed, _)| {
                (
                    indexed.test.name.as_str(),
                    indexed.test.file.as_path(),
                    indexed.test.start_line,
                )
            }),
        owner_fn,
        seam.display_line(),
        context.index,
    );
    panic_outcome::withhold(seam, &mut evidence, &panicking);
    // #13278: the shared field-snapshot reader sees every direct relation,
    // before a rendered related-test cap can hide a deciding oracle.
    framework_snapshot::withhold(
        seam,
        &mut evidence,
        owner_fn,
        context.index,
        related_with_reason
            .iter()
            .filter(|(_, reason)| *reason == RelationReason::DirectOwnerCall)
            .map(|(indexed, _)| indexed.test),
    );
    withhold_unverified_property_provider(&mut evidence, owner_fn, context);
    populate_repair_target_spelled_function_names(&mut evidence, seam, context.index);
    evidence
}

/// Collect every indexed function and executable-test name spelled in each
/// repair-target file a seam may name for stub or packet routing.
fn populate_repair_target_spelled_function_names(
    evidence: &mut TestGripEvidence,
    seam: &RepoSeam,
    index: &RustIndex,
) {
    let mut files = BTreeSet::<PathBuf>::new();
    files.insert(seam.file().to_path_buf());
    for grip in &evidence.related_tests {
        files.insert(grip.file.clone());
    }
    if let Some(proposal) = evidence
        .new_test_target
        .as_ref()
        .and_then(|admission| admission.proposal.as_ref())
    {
        files.insert(proposal.file.clone());
    }
    if files.is_empty() {
        return;
    }
    for function in index.functions() {
        if files.contains(&function.file) {
            evidence
                .repair_target_spelled_function_names
                .entry(function.file.clone())
                .or_default()
                .insert(function.name.clone());
        }
    }
    for test in index.tests() {
        if files.contains(&test.file) {
            evidence
                .repair_target_spelled_function_names
                .entry(test.file.clone())
                .or_default()
                .insert(test.name.clone());
        }
    }
    evidence
        .repair_target_spelled_function_names
        .retain(|_, names| !names.is_empty());
}

/// The producer-owned `return_value` missing-discriminator fact (#10701): a
/// changed plain return expression is repairable only when a related test
/// calls the owner directly with an edit target, reach, activation and
/// propagation hold, the oracle is weak or absent, and no assertion is
/// statically contradicted. Anything else emits nothing (fail-closed).
const RETURN_VALUE_START_REASON: &str = "no related test asserts the exact changed return value";
const ERROR_VARIANT_START_REASON: &str = "no related test asserts the exact changed error variant";
/// A changed match arm under the same gates, and only when a related test
/// passes the arm's own literal pattern, so the test is known to select the
/// changed arm rather than a sibling one.
/// The packet's match-arm assertion template reads this reason to name the
/// arm only for a started repair (`agent_seam_packets`).
pub(crate) const MATCH_ARM_START_REASON: &str =
    "no related test asserts the exact result of the changed match arm";

const UNCALLED_OWNER_START_REASON: &str =
    "nothing in the workspace calls the changed function, so no test asserts this changed value";

/// Words that end the function without a value wherever they stand in a tail.
/// Matched as whole words, whatever path, macro spelling or block they sit in,
/// so a tail that only names one (a field called `exit`) loses its start
/// rather than an unpinnable tail gaining one.
const NO_VALUE_WORDS: &[&str] = &[
    "panic",
    "todo",
    "unimplemented",
    "unreachable",
    "unreachable_unchecked",
    "panic_any",
    "exit",
    "abort",
];

/// Whether the changed return expression hands back a value a new test can
/// pin. A bare `return`, or a tail that can panic or exit on purpose, may
/// return none, and a tail that builds an `Err` is an error-variant change,
/// which `check` refuses for an uncalled function. An enum's own `Err` variant
/// (`Reply::Err(..)`) is read the same way and withheld too.
fn returns_a_pinnable_value(expression: &str) -> bool {
    let mut words = expression
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .filter(|word| !word.is_empty())
        .peekable();
    if words.peek() == Some(&"return") {
        words.next();
    }
    words.peek().is_some() && words.all(|word| word != "Err" && !NO_VALUE_WORDS.contains(&word))
}

/// Whether a new test can call `owner` by name and read back a value: written
/// at item level, with a declared return value.
fn is_item_level_and_returns_a_value(owner: &FunctionSummary, index: &RustIndex) -> bool {
    super::rust_index::find_file_facts(index, &owner.file).is_some_and(|facts| {
        crate::analysis::syntax::item_level_fn_returns_a_value(
            &facts.source,
            &owner.body,
            owner.start_line,
            &owner.name,
        )
    })
}

/// The value fact for a changed return value of a function nothing in the
/// workspace names (#20755). No test can call such an owner, so the repair is
/// a new test that pins the value, the same start a changed boundary of such
/// an owner already gets. Fail-closed on
/// [`crate::analysis::classify::owner_unreferenced_in_workspace`]: an owner
/// something names (a caller, an alias, a doc) or that carries a non-inert
/// attribute emits nothing, and the caller's reach `No` already excludes a
/// std trait method the language dispatches. A function in a build script or
/// under `bin/` is left out, as `check` leaves it out of its unreferenced
/// reading. Return values only: a match
/// arm or an error variant of such an owner is refused later for its own
/// reasons, so a fact for them would claim a start that never comes.
fn uncalled_owner_value_discriminator(
    seam: &RepoSeam,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
) -> Option<MissingDiscriminatorFact> {
    let owner_fn = owner_fn?;
    let super::seams::RequiredDiscriminator::ReturnValue { description } =
        seam.required_discriminator()
    else {
        return None;
    };
    if seam.kind() != SeamKind::ReturnValue
        || description.trim().is_empty()
        || !returns_a_pinnable_value(seam.expression())
        || crate::analysis::classify::file_is_a_program_entry(seam.file())
        || is_struct_literal_expression(seam.expression())
        || names_non_plain_drop_type(owner_fn, seam.expression(), index)
        // A few-file index cannot rule out a caller elsewhere: its caller's
        // workspace-wide reading must agree.
        || index.uncalled_owner_vouch == Some(false)
        || !crate::analysis::classify::owner_unreferenced_in_workspace(owner_fn, index)
        || !is_item_level_and_returns_a_value(owner_fn, index)
    {
        return None;
    }
    Some(MissingDiscriminatorFact {
        value: description.clone(),
        reason: UNCALLED_OWNER_START_REASON.to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    })
}

impl TestGripEvidence {
    /// Whether this seam carries the fact above: over the index it was read
    /// from, nothing calls the changed function.
    pub(crate) fn owner_is_uncalled_value(&self) -> bool {
        self.missing_discriminators
            .iter()
            .any(|fact| fact.reason == UNCALLED_OWNER_START_REASON)
    }
}

/// The related tests of one seam, aligned by position: each test's grip, its
/// summary, and whether it passes the changed arm's literal as the matched
/// argument (always `false` off a match arm).
struct AlignedRelatedTests<'a> {
    grips: &'a [Arc<RelatedTestGrip>],
    summaries: &'a [&'a TestSummary],
    passes_arm_literal: &'a [bool],
}

fn return_value_missing_discriminator(
    seam: &RepoSeam,
    related: AlignedRelatedTests<'_>,
    discriminate: Option<&StageEvidence>,
    statically_contradicted_related_tests: usize,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
) -> Option<MissingDiscriminatorFact> {
    let AlignedRelatedTests {
        grips: related_tests,
        summaries: related_summaries,
        passes_arm_literal: arm_literal_tests,
    } = related;
    if !matches!(
        seam.kind(),
        SeamKind::ReturnValue | SeamKind::ErrorVariant | SeamKind::MatchArm
    ) || statically_contradicted_related_tests > 0
    {
        return None;
    }
    // `check` withholds the gap when a test reaches the owner as a function
    // value or inside an executor helper; repair must agree.
    let owner_fn = owner_fn?;
    let related_identities: Vec<(&str, &Path, usize)> = related_tests
        .iter()
        .map(|test| (test.test_name.as_str(), test.file.as_path(), test.line))
        .collect();
    if related_tests_reach_owner_indirectly(
        seam.file(),
        seam.display_line(),
        &owner_fn.name,
        &related_identities,
        index,
    ) {
        return None;
    }
    // `discriminate` is `None` unless reach, activation and propagation are
    // established; a statically limited change must not start a repair.
    if !matches!(
        discriminate.map(|stage| &stage.state),
        Some(StageState::Weak | StageState::No)
    ) {
        return None;
    }
    // `check` judges a struct literal per changed field and the seam does not
    // know which changed, so the start is withheld.
    if seam.kind() == SeamKind::ReturnValue && is_struct_literal_expression(seam.expression()) {
        return None;
    }
    let (description, reason) = match seam.required_discriminator() {
        super::seams::RequiredDiscriminator::ReturnValue { description } => {
            (description, RETURN_VALUE_START_REASON)
        }
        super::seams::RequiredDiscriminator::ErrorVariant { variant } => {
            (variant, ERROR_VARIANT_START_REASON)
        }
        super::seams::RequiredDiscriminator::MatchArmTaken { arm }
            if seam.kind() == SeamKind::MatchArm =>
        {
            (arm, MATCH_ARM_START_REASON)
        }
        _ => return None,
    };
    if description.trim().is_empty() {
        return None;
    }
    // A related test that asserts an exact error variant other than the new
    // one is contradicted by the change (or not about it): adding a variant
    // assertion beside it is not the repair, so the start is withheld.
    if reason == ERROR_VARIANT_START_REASON
        && related_summaries.iter().any(|test| {
            test.assertions.iter().any(|oracle| {
                oracle.kind == OracleKind::ExactErrorVariant
                    && !mentions_path(&oracle.text, description.as_str())
            })
        })
    {
        return None;
    }
    // A lone equality between an owner call and an owner-free value
    // (`assert!(f(x) == lit)`, or the terminal Err-return guard twin) already
    // pins the changed value, so repair must not start; syntactic, errs
    // toward withholding.
    if related_summaries
        .iter()
        .any(|test| test_pins_owner_call_by_equality(test, &owner_fn.name, index))
    {
        return None;
    }
    // `#[ignore]` never runs and `#[should_panic]` passes by panicking, so a
    // strengthened one is no repair: such a related owner caller withholds.
    if related_summaries
        .iter()
        .any(|test| is_ignored(test) || is_should_panic(test))
    {
        return None;
    }
    // An assertion cannot fix a test whose failure is swallowed: a non-plain
    // `Drop` type may exit the process while unwinding, so `check` already
    // demotes an exact assertion. An unreadable workspace withholds.
    if names_non_plain_drop_type(owner_fn, seam.expression(), index) {
        return None;
    }
    // A start needs an assertion that observes the owner's result (the call or
    // a local bound from it); `let _ = f(2); assert!(1 > 0);` never reads it.
    if !related_summaries
        .iter()
        .any(|test| test_assertion_observes_owner(test, owner_fn, index))
    {
        return None;
    }
    let direct_call_with_target = if seam.kind() == SeamKind::MatchArm {
        // A match-arm start needs ONE related test that does everything at
        // once: passes the arm's literal in the argument the arm's match
        // reads, calls the owner directly with an edit target under `check`'s
        // own relation rules (no test-local shadow type, #6951), and asserts
        // on the result. Gates satisfied by different tests prove nothing
        // about the arm. (A struct-field change keeps its own producer route
        // in `activate_evidence`.)
        // The admitted assertions are trusted by name, so a workspace that
        // rebinds `assert!`/`assert_eq!`/`assert_ne!` (a `macro_rules!` or a
        // `use .. as assert`) may never evaluate the call: refuse, as the
        // check-side evidence reader does.
        impl_identity_is_unambiguous(owner_fn, index)
            && free_owner_name_is_unique(owner_fn, index)
            && !crate::analysis::classify::macro_names_rebound(
                index,
                &["assert", "assert_eq", "assert_ne"],
            )
            && related_tests
                .iter()
                .zip(related_summaries.iter())
                .zip(arm_literal_tests.iter())
                .any(|((test, summary), passes_literal)| {
                    *passes_literal
                        && test.relation_reason == RelationReason::DirectOwnerCall
                        && test.test_target.is_some()
                        && crate::analysis::classify::owner_call_is_direct(summary, owner_fn, index)
                        && test_assertion_observes_owner(summary, owner_fn, index)
                })
    } else {
        related_tests.iter().any(|test| {
            test.relation_reason == RelationReason::DirectOwnerCall && test.test_target.is_some()
        })
    };
    direct_call_with_target.then(|| MissingDiscriminatorFact {
        value: description.clone(),
        reason: reason.to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    })
}

/// Whether `test` expects a panic, so passing means panicking (any
/// `should_panic` form, with or without an expected message).
fn is_should_panic(test: &TestSummary) -> bool {
    test.attrs.iter().any(|attr| {
        let compact: String = attr.chars().filter(|ch| !ch.is_whitespace()).collect();
        compact.contains("should_panic")
    })
}

#[cfg(test)]
thread_local! {
    /// Owner syntax reads for the masked-value check (#13577).
    static CHAIN_OWNER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Times the masked-source memo was built on this thread (#10701 work pin).
    static MASK_BUILD_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Times credited-view owner reach was built on this thread (#12478).
    static CREDITED_OWNER_REACH_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Times an other-function pin decision was computed rather than read
    /// from the context's memo on this thread (#14011).
    static PIN_DECISIONS_COMPUTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Every indexed source with comments and strings masked, built once per
/// index.
pub(in crate::analysis) fn masked_index_sources(index: &RustIndex) -> &[String] {
    index.call_identity_memos.masked_sources(|| {
        #[cfg(test)]
        MASK_BUILD_COUNT.with(|count| count.set(count.get() + 1));
        index
            .files()
            .iter()
            .map(|(_, facts)| crate::analysis::extract::mask_comments_and_strings(&facts.source))
            .collect()
    })
}

/// Whether the owner's signature or the changed expression may name a type
/// with a non-plain `Drop` impl. Fails closed: `Self` is read as the impl's
/// self type (withheld when not established); a type alias withholds; a
/// `use .. as Name` rename is followed; a workspace struct, enum or union is
/// followed into the types it names; a return type that is one of the owner's
/// generic parameters withholds; a workspace holding a macro or outside-crate
/// item calls no type plain. A name no workspace source declares is a
/// standard-library type, whose `Drop` cannot exit the process.
pub(in crate::analysis) fn names_non_plain_drop_type(
    owner: &FunctionSummary,
    expression: &str,
    index: &RustIndex,
) -> bool {
    let body: &str = &owner.body;
    let signature = body.find('{').map_or(body, |open| &body[..open]);
    if returns_generic_or_opaque_type(owner, signature, index) {
        return true;
    }
    // Masked once per index, read once per type name.
    let masked = masked_index_sources(index);
    let uppercase_words = |text: &str| -> Vec<String> {
        text.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            // A type name outside ASCII (`Ärger`, `Δ`) is a type name too.
            .filter(|word| word.starts_with(|ch: char| ch.is_uppercase() || !ch.is_ascii()))
            .map(str::to_string)
            .collect()
    };
    let mut pending = uppercase_words(&format!("{signature}\n{expression}"));
    let mut seen: BTreeSet<String> = BTreeSet::new();
    while let Some(word) = pending.pop() {
        let word = if word == "Self" {
            match &owner.impl_context {
                FunctionImplContext::Impl { self_type } => self_type.clone(),
                _ => return true,
            }
        } else {
            word
        };
        if !seen.insert(word.clone()) {
            continue;
        }
        let (aliased, next) = index.call_identity_memos.type_word_facts(&word, || {
            let aliased = masked
                .iter()
                .any(|source| source_declares_type_alias_masked(source, &word));
            let mut next = Vec::new();
            for source in masked {
                next.extend(renamed_from(source, &word));
                next.extend(uppercase_words(&type_definition_region(source, &word)));
            }
            (aliased, next)
        });
        if aliased || !crate::analysis::classify::drop_is_plain_in_closed_sources(index, &word) {
            return true;
        }
        pending.extend(next);
    }
    false
}

/// Whether the owner's return type is one the caller (or an implementor)
/// chooses, so the start cannot prove it plain: it names a generic parameter of
/// the function or of the enclosing `impl`/`trait` header, is `Self` inside a
/// generic `impl`, or is opaque (`impl Trait`, `dyn Trait`). Unbalanced generics
/// withhold.
fn returns_generic_or_opaque_type(
    owner: &FunctionSummary,
    signature: &str,
    index: &RustIndex,
) -> bool {
    let word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let Some(fn_at) = signature.find("fn ") else {
        return false;
    };
    let after = &signature[fn_at + 3..];
    let name_end = after.find(|ch: char| !word(ch)).unwrap_or(after.len());
    let rest = after[name_end..].trim_start();
    let mut names: Vec<String> = Vec::new();
    let rest = if rest.starts_with('<') {
        let Some((params, end)) = generic_parameter_names(rest) else {
            return true;
        };
        names.extend(params);
        &rest[end..]
    } else {
        rest
    };
    // The return type starts at the first `->` after the parameter list.
    let Some(open) = rest.find('(') else {
        return false;
    };
    let mut depth = 0usize;
    let mut close = None;
    for (offset, ch) in rest[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(open + offset + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return true;
    };
    let Some(ret) = rest[close..].trim_start().strip_prefix("->") else {
        return false;
    };
    let ret = ret
        .split(|ch: char| !word(ch))
        .take_while(|token| *token != "where")
        .collect::<Vec<_>>();
    let impl_generics = enclosing_header_generics(owner, index);
    let Some(impl_generics) = impl_generics else {
        return true;
    };
    let in_generic_impl = !impl_generics.is_empty();
    names.extend(impl_generics);
    ret.iter().any(|token| {
        names.iter().any(|name| name.as_str() == *token)
            || matches!(*token, "impl" | "dyn")
            || (in_generic_impl && *token == "Self")
    })
}

/// Whether `name` may be a generic parameter in scope at `owner` (#18010): a
/// generic of the function's own signature or of any `impl`/`trait` header
/// before it in its file (over-read). Unreadable generics count as shadowing,
/// so a caller that types a receiver by a bare type name fails closed.
pub(crate) fn generic_parameter_may_shadow(
    owner: &FunctionSummary,
    name: &str,
    index: &RustIndex,
) -> bool {
    let word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let masked = crate::analysis::extract::mask_comments_and_strings(&owner.body);
    let own_fn = format!("fn {}", owner.name);
    if let Some(fn_at) = masked.find(&own_fn) {
        let rest = masked[fn_at + own_fn.len()..].trim_start();
        if rest.starts_with('<') {
            match generic_parameter_names(rest) {
                Some((params, _)) if params.iter().any(|param| param == name) => return true,
                Some(_) => {}
                None => return true,
            }
        }
    } else if masked
        .split(|ch: char| !word(ch))
        .any(|token| token == name)
    {
        // The signature is not readable; any mention of the name withholds.
        return true;
    }
    enclosing_header_generics(owner, index)
        .is_none_or(|names| names.iter().any(|param| param == name))
}

/// The generic parameter names of every `impl`/`trait` header before the owner
/// in its file, or `None` when unreadable (withhold). Over-reads: a preceding
/// header need not enclose the owner.
fn enclosing_header_generics(owner: &FunctionSummary, index: &RustIndex) -> Option<Vec<String>> {
    let Some(facts) = index.files().get(&owner.file) else {
        return Some(Vec::new());
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(&facts.source);
    // Earlier lines plus the owner's line up to its `fn` (same-line header).
    let lines: Vec<&str> = masked.lines().collect();
    let mut before = lines
        .iter()
        .take(owner.start_line.saturating_sub(1))
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(own) = lines.get(owner.start_line.saturating_sub(1)) {
        // Cut at the owner's own `fn <name>`, not an earlier `fn` of the line.
        let own_fn = format!("fn {}", owner.name);
        let upto = own
            .find(&own_fn)
            .or_else(|| own.find("fn "))
            .map_or(*own, |at| &own[..at]);
        before.push('\n');
        before.push_str(upto);
    }
    let part =
        |ch: Option<char>| ch.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    let mut names = Vec::new();
    for keyword in ["impl", "trait"] {
        for (at, word) in before.match_indices(keyword) {
            if part(before[..at].chars().next_back())
                || part(before[at + word.len()..].chars().next())
            {
                continue;
            }
            let header = before[at + keyword.len()..].trim_start();
            if header.starts_with('<') {
                names.extend(generic_parameter_names(header)?.0);
            } else if keyword == "trait" {
                // `trait Name<T>`: skip the name, then read any generics.
                let name_end =
                    header.find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'));
                let rest = name_end.map_or("", |end| header[end..].trim_start());
                if rest.starts_with('<') {
                    names.extend(generic_parameter_names(rest)?.0);
                }
            }
        }
    }
    Some(names)
}

/// The parameter names of the generics list at the start of `text` and the
/// offset past its closing `>`, or `None` when unbalanced. A `->` in a bound
/// does not close it.
fn generic_parameter_names(text: &str) -> Option<(Vec<String>, usize)> {
    generic_parameter_list(text, true)
}

/// Like `generic_parameter_names`, but names only type parameters. A const
/// parameter lives in the value namespace and does not shadow a module.
fn generic_type_parameter_names(text: &str) -> Option<(Vec<String>, usize)> {
    generic_parameter_list(text, false)
}

fn generic_parameter_list(text: &str, include_const: bool) -> Option<(Vec<String>, usize)> {
    let word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let mut depth = 0usize;
    let mut params: Vec<&str> = Vec::new();
    let mut start = 1;
    let mut end = None;
    let mut previous = ' ';
    for (offset, ch) in text.char_indices() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' if previous == '-' => {}
            '>' | ')' | ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    params.push(&text[start..offset]);
                    end = Some(offset + 1);
                    break;
                }
            }
            ',' if depth == 1 => {
                params.push(&text[start..offset]);
                start = offset + 1;
            }
            _ => {}
        }
        previous = ch;
    }
    let end = end?;
    let names = params
        .iter()
        .filter_map(|param| {
            let param = param.trim();
            if !include_const && param.starts_with("const ") {
                return None;
            }
            let param = param.strip_prefix("const ").unwrap_or(param).trim_start();
            let param = param.strip_prefix("r#").unwrap_or(param);
            if param.starts_with('\'') {
                return None;
            }
            param
                .split(|ch: char| !word(ch))
                .next()
                .filter(|name| !name.is_empty())
                .map(str::to_string)
        })
        .collect();
    Some((names, end))
}

/// The names `target` is imported as through `use .. Original as target`.
fn renamed_from(masked: &str, target: &str) -> Vec<String> {
    let part =
        |ch: Option<char>| ch.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    let mut originals = Vec::new();
    for (at, _) in masked.match_indices(target) {
        if part(masked[..at].chars().next_back())
            || part(masked[at + target.len()..].chars().next())
        {
            continue;
        }
        let before = masked[..at].trim_end();
        let Some(before) = before.strip_suffix("as") else {
            continue;
        };
        if part(before.chars().next_back()) {
            continue;
        }
        let before = before.trim_end();
        let start = before
            .char_indices()
            .rev()
            .find(|&(_, ch)| !(ch == '_' || unicode_ident::is_xid_continue(ch)))
            .map_or(0, |(found, ch)| found + ch.len_utf8());
        let mut original = &before[start..];
        if original == "self" {
            // `use Type::{Other, self as Name}`: the original is the segment
            // before the group holding `self`.
            let mut depth = 0usize;
            let mut open = None;
            for (offset, ch) in before[..start].char_indices().rev() {
                match ch {
                    '}' => depth += 1,
                    '{' if depth == 0 => {
                        open = Some(offset);
                        break;
                    }
                    '{' => depth -= 1,
                    _ => {}
                }
            }
            let head = open.map_or("", |open| before[..open].trim_end());
            let head = head.strip_suffix("::").unwrap_or(head);
            let begin = head
                .char_indices()
                .rev()
                .find(|&(_, ch)| !(ch == '_' || unicode_ident::is_xid_continue(ch)))
                .map_or(0, |(found, ch)| found + ch.len_utf8());
            original = &head[begin..];
        }
        if !original.is_empty() {
            originals.push(original.to_string());
        }
    }
    originals
}

/// The text of every `struct`, `enum` or `union` named `name` (name through the
/// closing `}` or `;`), joined. Same-named types in different modules are all
/// read, since the path that picks one is not resolved.
fn type_definition_region(masked: &str, name: &str) -> String {
    let part =
        |ch: Option<char>| ch.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    let mut regions = String::new();
    for keyword in ["struct", "enum", "union"] {
        for (at, word) in masked.match_indices(keyword) {
            let rest = &masked[at + word.len()..];
            if part(masked[..at].chars().next_back()) || !rest.starts_with(char::is_whitespace) {
                continue;
            }
            let rest = rest.trim_start();
            let ident: String = rest
                .chars()
                .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
                .collect();
            if ident != name {
                continue;
            }
            let mut depth = 0usize;
            let mut region_end = rest.len();
            for (offset, ch) in rest.char_indices() {
                match ch {
                    '(' | '{' | '[' => depth += 1,
                    ')' | ']' => depth = depth.saturating_sub(1),
                    '}' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            region_end = offset + 1;
                            break;
                        }
                    }
                    ';' if depth == 0 => {
                        region_end = offset + 1;
                        break;
                    }
                    _ => {}
                }
            }
            regions.push_str(&rest[ident.len()..region_end]);
            regions.push('\n');
        }
    }
    regions
}

/// Token-level read of `type <name>` in comment- and string-masked source.
#[cfg(test)]
fn source_declares_type_alias(source: &str, name: &str) -> bool {
    source_declares_type_alias_masked(
        &crate::analysis::extract::mask_comments_and_strings(source),
        name,
    )
}

/// [`source_declares_type_alias`] over already-masked source text.
fn source_declares_type_alias_masked(masked: &str, name: &str) -> bool {
    let part = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    masked.match_indices("type").any(|(at, word)| {
        let before = masked[..at].chars().next_back();
        let rest = &masked[at + word.len()..];
        if before.is_some_and(part) || !rest.starts_with(char::is_whitespace) {
            return false;
        }
        let rest = rest.trim_start();
        let ident: String = rest.chars().take_while(|ch| part(*ch)).collect();
        ident == name
    })
}

/// Whether an impl owner's self type (and trait, for a trait impl) is declared
/// exactly once in the workspace and never renamed or aliased, so no test can
/// be calling a same-named shadow type instead (#6950 / #6951 / #7067). A free
/// function passes; an owner id whose impl type cannot be read withholds.
fn impl_identity_is_unambiguous(owner: &FunctionSummary, index: &RustIndex) -> bool {
    if matches!(owner.impl_context, FunctionImplContext::Free) {
        return true;
    }
    let Some(self_type) = crate::analysis::classify::impl_self_type_name(&owner.id.0) else {
        return false;
    };
    let mut names: Vec<(String, &[&str])> = vec![(self_type, &["struct", "enum", "union"])];
    if let Some(trait_name) = crate::analysis::classify::owner_trait_name(&owner.id.0) {
        names.push((trait_name, &["trait"]));
    }
    names.iter().all(|(name, keywords)| {
        let mut declarations = 0usize;
        for facts in index.files().values() {
            if !facts.source.contains(name.as_str()) {
                continue;
            }
            let masked = crate::analysis::extract::mask_comments_and_strings(&facts.source);
            if source_declares_type_alias_masked(&masked, name)
                || !renamed_from(&masked, name).is_empty()
            {
                return false;
            }
            declarations += count_item_declarations(&masked, name, keywords);
        }
        declarations == 1
    })
}

/// Whether a free-function owner is the only free function of its name in
/// the workspace. A same-named free function in another module (`b::rate`
/// beside `a::rate`) can be what a bare `rate(..)` call reaches through a
/// file-level import, which the call reader does not resolve, so the start
/// withholds. A method owner passes: its receiver and impl type are checked
/// by [`impl_identity_is_unambiguous`] and the direct-call relation.
fn free_owner_name_is_unique(owner: &FunctionSummary, index: &RustIndex) -> bool {
    !matches!(owner.impl_context, FunctionImplContext::Free)
        || index
            .functions()
            .iter()
            .filter(|function| {
                function.name == owner.name
                    && matches!(function.impl_context, FunctionImplContext::Free)
            })
            .count()
            == 1
}

/// How many `<keyword> <name>` item declarations masked source holds.
fn count_item_declarations(masked: &str, name: &str, keywords: &[&str]) -> usize {
    let part =
        |ch: Option<char>| ch.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    keywords
        .iter()
        .map(|keyword| {
            masked
                .match_indices(keyword)
                .filter(|(at, word)| {
                    let rest = &masked[at + word.len()..];
                    if part(masked[..*at].chars().next_back())
                        || !rest.starts_with(char::is_whitespace)
                    {
                        return false;
                    }
                    let ident: String = rest
                        .trim_start()
                        .chars()
                        .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
                        .collect();
                    ident == *name
                })
                .count()
        })
        .sum()
}

/// Whether `pattern` is one plain literal: a string or char literal with no
/// escape or inner quote, or a decimal integer. Anything else withholds.
fn is_plain_literal_pattern(pattern: &str) -> bool {
    let pattern = pattern.trim();
    let is_string = pattern.len() >= 2
        && pattern.starts_with('"')
        && pattern.ends_with('"')
        && !pattern[1..pattern.len() - 1].contains(['"', '\\']);
    let is_char = pattern.len() >= 3
        && pattern.starts_with('\'')
        && pattern.ends_with('\'')
        && !pattern[1..pattern.len() - 1].contains(['\'', '\\']);
    let is_integer = {
        let digits = pattern.strip_prefix('-').unwrap_or(pattern);
        !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit())
    };
    is_string || is_char || is_integer
}

/// For a changed match arm, the owner parameter index the arm's match reads
/// and the arm's literal, only when the shape makes "a test passes this
/// literal in that argument" mean "the test runs this arm": the owner's whole
/// body is one `match <parameter> { .. }` on a bare parameter, the changed arm
/// is a top-level arm of it whose pattern is one plain literal, and every
/// earlier arm is plain literals only (no guard, binding, wildcard, range or
/// path that could take the input first). Anything else is `None`.
fn arm_scrutinee_argument(seam: &RepoSeam, owner: &FunctionSummary) -> Option<(usize, String)> {
    let target = seam.expression().trim().trim_end_matches("=>").trim();
    if !is_plain_literal_pattern(target) {
        return None;
    }
    let table = whole_body_match::owner_arm_table(owner);
    let table = table.as_ref().as_ref()?;
    let (_, parameters) = arm_owner_signature(owner)?;
    let parameter = parameters
        .iter()
        .position(|name| *name == table.scrutinee())?;
    table
        .arm_runs_first(seam.display_line(), target)
        .then(|| (parameter, target.to_string()))
}

/// Whether two plain literal patterns can match the same input: equal text,
/// or two integers of equal value however written (`01`, `-0`, `0`). An
/// integer too large to read counts as equal, so the caller refuses.
/// The arm table answers this by index; this pairwise form is the reference
/// its tests compare against.
#[cfg(test)]
fn same_literal_value(left: &str, right: &str) -> bool {
    let (left, right) = (left.trim(), right.trim());
    let integer = |text: &str| {
        let digits = text.strip_prefix('-').unwrap_or(text);
        !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit())
    };
    if left == right {
        return true;
    }
    if !(integer(left) && integer(right)) {
        return false;
    }
    match (left.parse::<i128>(), right.parse::<i128>()) {
        (Ok(left), Ok(right)) => left == right,
        _ => true,
    }
}

/// For each related test, whether it runs the changed match arm through its
/// one call of `owner`. Empty when the arm cannot be read, so the start
/// withholds.
///
/// A plain literal arm of the owner's whole-body `match` on a bare parameter
/// is answered by the arm table ([`arm_scrutinee_argument`]): the call must
/// pass that literal in the parameter. That read is linear in the arm count,
/// so a generated lookup of thousands of literal arms stays inside the check
/// budget. Any other arm (a qualified enum variant such as `Tier::Gold =>`,
/// or a literal arm after an arm the table cannot read) is answered by the
/// shared arm reading `check` uses
/// ([`super::classify::repo_seam_arm_direct_selections`]), for a tail
/// `match` on a named parameter whose result is the owner's return value.
/// The call must still be the test's one owner call in a shape
/// [`arm_owner_call_argument`] admits, so the result an assertion reads can
/// only be that call's.
fn arm_selecting_one_call_tests(
    seam: &RepoSeam,
    owner: &FunctionSummary,
    related: &[&TestSummary],
    index: &RustIndex,
) -> Vec<bool> {
    if let Some((parameter, literal)) = arm_scrutinee_argument(seam, owner) {
        return related
            .iter()
            .map(|test| test_runs_arm_in_its_one_owner_call(test, owner, parameter, &literal))
            .collect();
    }
    let Some((scrutinee, selections)) = super::classify::repo_seam_arm_direct_selections(
        seam.file(),
        seam.display_line(),
        owner,
        related,
        index,
    ) else {
        return Vec::new();
    };
    let Some(parameter) = arm_owner_signature(owner)
        .and_then(|(_, parameters)| parameters.iter().position(|name| *name == scrutinee))
    else {
        return Vec::new();
    };
    related
        .iter()
        .zip(selections)
        .map(|(test, selects)| selects && arm_owner_call_argument(test, owner, parameter).is_some())
        .collect()
}

/// Whether `test` runs the changed arm through its one call of `owner`: the
/// call's argument at `parameter` (as the owner's parameter list counts it,
/// without `self`) is the arm's literal written directly in the call. A
/// local, constant or computed argument refuses, since a later `let` or
/// assignment may give the call another value; every other shape refuses
/// too: see [`arm_owner_call_argument`].
fn test_runs_arm_in_its_one_owner_call(
    test: &TestSummary,
    owner: &FunctionSummary,
    parameter: usize,
    literal: &str,
) -> bool {
    arm_owner_call_argument(test, owner, parameter).is_some_and(|argument| argument == literal)
}

/// The argument text at `parameter` of the ONE call of `owner` in `test`, so
/// the result an assertion reads can only be the result of that call. `None`
/// (refuse) when a credited helper also calls the owner, or when the test
/// body is not one of the shapes [`arm_call_argument_in_body`] admits.
fn arm_owner_call_argument(
    test: &TestSummary,
    owner: &FunctionSummary,
    parameter: usize,
) -> Option<String> {
    let name = owner.name.as_str();
    if name.is_empty() || test.calls.iter().filter(|call| call.name == name).count() > 1 {
        return None;
    }
    let (takes_self, _) = arm_owner_signature(owner)?;
    arm_call_argument_in_body(&test.body, name, takes_self, parameter)
}

/// The owner's parameter list read strictly from its first line: whether it
/// takes a `self` receiver, and the other parameters' names in order. `None`
/// (refuse) unless the line holds `fn <name>(..)` with no generic parameters
/// on the function itself (an enclosing `impl<T>` keeps positions), and
/// every parameter is `name: Type` (or `mut name: Type`) whose type is plain
/// words, paths, references and lifetimes: a `<`, bracket, tuple or pattern
/// could hold commas that would shift the parameter positions, and a
/// visibility like `pub(crate)` is skipped by anchoring on the name.
fn arm_owner_signature(owner: &FunctionSummary) -> Option<(bool, Vec<String>)> {
    let signature = owner.body.lines().next()?;
    let part =
        |ch: Option<char>| ch.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    let header = format!("fn {}", owner.name);
    let at = signature
        .match_indices(header.as_str())
        .find(|(at, _)| {
            !part(signature[..*at].chars().next_back())
                && !part(signature[at + header.len()..].chars().next())
        })
        .map(|(at, _)| at + header.len())?;
    let rest = signature[at..].trim_start().strip_prefix('(')?;
    let list = &rest[..rest.find(')')?];
    let mut takes_self = false;
    let mut names = Vec::new();
    for (position, parameter) in list.split(',').enumerate() {
        let parameter = parameter.trim();
        if parameter.is_empty() {
            continue;
        }
        let (name, kind) = match parameter.split_once(':') {
            Some((name, kind)) => (name.trim(), Some(kind.trim())),
            None => (parameter, None),
        };
        let receiver = name.trim_start_matches('&').trim_start();
        let receiver = match receiver.strip_prefix('\'') {
            Some(lifetime) => lifetime
                .trim_start_matches(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
                .trim_start(),
            None => receiver,
        };
        let receiver = receiver.strip_prefix("mut ").unwrap_or(receiver).trim();
        if receiver == "self" {
            if position != 0 || kind.is_some() {
                return None;
            }
            takes_self = true;
            continue;
        }
        let name = name.strip_prefix("mut ").unwrap_or(name).trim();
        let kind = kind?;
        let plain_type = !kind.is_empty()
            && kind
                .chars()
                .all(|ch| ch.is_alphanumeric() || ch.is_whitespace() || "_&':".contains(ch));
        if !plain_type
            || name.is_empty()
            || name.starts_with(|ch: char| ch.is_ascii_digit())
            || !name
                .chars()
                .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
        {
            return None;
        }
        names.push(name.to_string());
    }
    Some((takes_self, names))
}

/// The assertion macros whose condition operands an arm call may sit in, and
/// how many leading arguments are operands (the rest is the failure message,
/// which runs only when the assertion fails).
/// The `debug_assert` forms are left out: they are compiled out of release
/// test builds.
const ARM_CALL_ASSERTIONS: [(&str, usize); 3] = [("assert", 1), ("assert_eq", 2), ("assert_ne", 2)];

/// Words that let a statement end the test early or skip code.
const ARM_EARLY_EXIT_WORDS: [&str; 10] = [
    "return",
    "break",
    "continue",
    "else",
    "loop",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    "exit",
];

/// The pure core of [`arm_owner_call_argument`] over one test body. An
/// allowlist: the owner's name is written exactly once in the body, as a call
/// whose arguments line up with the owner's parameters (a `self` method only
/// as `value.method(..)`, any other owner never so) and are all simple tokens
/// (a literal, a name, a field or path, optionally borrowed). That call is
/// the whole right side of a top-level `let name = ..;`, or sits in the
/// condition operands of a top-level `assert!`-family statement, with only
/// plain operand text around it (no closure, block, branch, short-circuit,
/// `?` or extra argument). No attribute appears in the body, and no other
/// top-level statement can end the test early. Anything else is `None`.
fn arm_call_argument_in_body(
    body: &str,
    name: &str,
    takes_self: bool,
    parameter: usize,
) -> Option<String> {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let part =
        |ch: Option<char>| ch.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    let mut mentions = masked.match_indices(name).filter(|(at, _)| {
        !part(masked[..*at].chars().next_back()) && !part(masked[at + name.len()..].chars().next())
    });
    let (at, _) = mentions.next()?;
    if mentions.next().is_some() || masked[..at].trim_end().ends_with('.') != takes_self {
        return None;
    }
    let after = at + name.len();
    let open = after + (masked[after..].len() - masked[after..].trim_start().len());
    if !masked[open..].starts_with('(') {
        return None;
    }
    let close = matching_close(&masked, open)?;
    let (statements, body_open) = top_level_statements(&masked)?;
    // An outer `#[cfg(..)]` or inner `#![cfg(..)]` (or any attribute) inside
    // the body may compile the call, an assertion or the whole test out.
    if masked[body_open..].contains('#') {
        return None;
    }
    let (start, end) = *statements
        .iter()
        .find(|(start, end)| *start <= at && close < *end)?;
    let others_may_exit = statements
        .iter()
        .filter(|span| span.0 != start)
        .any(|(from, to)| {
            let text = &masked[*from..*to];
            text.contains('?')
                || ARM_EARLY_EXIT_WORDS
                    .iter()
                    .any(|word| mentions_identifier(text, word))
        });
    if others_may_exit || !call_statement_admits(&masked, start, end, at, close) {
        return None;
    }
    let mut arguments = Vec::new();
    let mut from = open + 1;
    while let Some(comma) = find_top_level(&masked, from, close, ",") {
        arguments.push(body.get(from..comma)?.trim());
        from = comma + 1;
    }
    let last = body.get(from..close)?.trim();
    if !last.is_empty() {
        arguments.push(last);
    }
    if !arguments
        .iter()
        .all(|argument| is_simple_call_argument(argument))
    {
        return None;
    }
    arguments
        .get(parameter)
        .map(|argument| argument.to_string())
}

/// The top-level statement spans (split at `;` only) of a masked test body,
/// inside its own braces when it starts with a `fn` header, and the offset
/// the statements start at. `None` when the brackets do not balance.
fn top_level_statements(masked: &str) -> Option<(Vec<(usize, usize)>, usize)> {
    let header = masked.find('{').map_or("", |brace| &masked[..brace]);
    let base = usize::from(mentions_identifier(header, "fn"));
    let body_open = if base == 1 { masked.find('{')? + 1 } else { 0 };
    let mut statements = Vec::new();
    let mut stack: Vec<char> = Vec::new();
    let mut start = body_open;
    let mut cursor = body_open;
    while cursor < masked.len() {
        cursor = skip_literal(masked, cursor);
        let Some(ch) = masked[cursor..].chars().next() else {
            break;
        };
        match ch {
            '(' | '[' | '{' => stack.push(ch),
            ')' | ']' | '}' => {
                let Some(_) = stack.pop() else {
                    // The body's own closing brace.
                    statements.push((start, cursor));
                    return (base == 1).then_some((statements, body_open));
                };
            }
            ';' if stack.is_empty() => {
                statements.push((start, cursor));
                start = cursor + 1;
            }
            _ => {}
        }
        cursor += ch.len_utf8();
    }
    (base == 0 && stack.is_empty()).then(|| {
        statements.push((start, masked.len()));
        (statements, body_open)
    })
}

/// Whether the statement `start..end` holding the owner call `at..=close` is
/// one admitted shape: `let <name>[: <type>] = <operand>` or an assertion
/// macro from [`ARM_CALL_ASSERTIONS`] whose condition operand holds the call,
/// with the operand around the call plain (see [`is_plain_operand_text`]).
fn call_statement_admits(masked: &str, start: usize, end: usize, at: usize, close: usize) -> bool {
    let statement = &masked[start..end];
    let lead = statement.len() - statement.trim_start().len();
    let text = statement.trim();
    let text_start = start + lead;
    let text_end = text_start + text.len();
    let operand = if let Some(rest) = text.strip_prefix("let ") {
        let Some(eq) = rest.find('=') else {
            return false;
        };
        let pattern = &rest[..eq];
        if rest[eq + 1..].starts_with('=')
            || !pattern.chars().all(|ch| {
                crate::analysis::is_name_letter(ch)
                    || ch == '_'
                    || ch == ':'
                    || ch == '&'
                    || ch.is_whitespace()
            })
        {
            return false;
        }
        (text_start + 4 + eq + 1, text_end)
    } else {
        let Some((_, operands)) = ARM_CALL_ASSERTIONS.iter().find(|(name, _)| {
            text.strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('!'))
                .is_some_and(|rest| rest.trim_start().starts_with('('))
        }) else {
            return false;
        };
        let Some(open_rel) = text.find('(') else {
            return false;
        };
        let open = text_start + open_rel;
        if matching_close(masked, open) != Some(text_end - 1) {
            return false;
        }
        // The operand that holds the call must be one of the leading
        // condition operands, never a message argument.
        let mut from = open + 1;
        let mut index = 0usize;
        loop {
            let to = find_top_level(masked, from, text_end - 1, ",").unwrap_or(text_end - 1);
            if from <= at && close < to {
                if index >= *operands {
                    return false;
                }
                break (from, to);
            }
            if to >= text_end - 1 {
                return false;
            }
            from = to + 1;
            index += 1;
        }
    };
    let (from, to) = operand;
    from <= at
        && close < to
        && is_plain_operand_text(&masked[from..at])
        && is_plain_operand_text(&masked[close + 1..to])
}

/// Operand text around the owner call that always evaluates the call: names,
/// literals, paths, field and method access, arithmetic and comparison, but
/// no closure bar, short-circuit `&&`, `?`, block, index, extra argument or
/// early-exit word.
fn is_plain_operand_text(text: &str) -> bool {
    text.chars()
        .all(|ch| ch.is_alphanumeric() || ch.is_whitespace() || "_.<>=!+-*/%()&:\"'".contains(ch))
        && !text.contains("&&")
        && !invokes_macro(text)
        && !["return", "break", "continue", "async", "move", "await"]
            .iter()
            .any(|word| mentions_identifier(text, word))
}

/// Whether `text` invokes a macro (`name!(`, `name![`, `name!{`, with any
/// whitespace around the `!`): a macro
/// around the owner call may drop its argument or never evaluate it.
fn invokes_macro(text: &str) -> bool {
    // Whitespace (or a masked comment) may sit on either side of the `!`:
    // `stringify ! (..)` and `keep /**/ !(..)` are macro calls too.
    text.match_indices('!').any(|(at, _)| {
        text[..at]
            .trim_end()
            .chars()
            .next_back()
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            && text[at + 1..].trim_start().starts_with(['(', '[', '{'])
    })
}

/// A call argument that is one simple token: a plain literal, or a name,
/// field or path (`a`, `a.b`, `a::B`), optionally borrowed (`&`, `&mut`).
/// A closure, generic, block, call or operator is not simple, and its commas
/// could shift the argument count.
fn is_simple_call_argument(argument: &str) -> bool {
    let token = argument.trim().trim_start_matches('&').trim_start();
    let token = token.strip_prefix("mut ").unwrap_or(token).trim();
    is_plain_literal_pattern(token)
        || (token.starts_with(|ch: char| ch.is_alphabetic() || ch == '_')
            && token.chars().all(|ch| {
                crate::analysis::is_name_letter(ch) || ch == '_' || ch == '.' || ch == ':'
            }))
}

/// The offset of the bracket closing the one at `open`, skipping string and
/// char literals.
fn matching_close(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut at = open;
    while at < text.len() {
        at = skip_literal(text, at);
        let ch = text[at..].chars().next()?;
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
        at += ch.len_utf8();
    }
    None
}

/// The first offset in `from..to` where `needle` starts outside any bracket
/// or literal.
fn find_top_level(text: &str, from: usize, to: usize, needle: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut at = from;
    while at < to {
        at = skip_literal(text, at);
        if at >= to {
            return None;
        }
        if depth == 0 && text[at..].starts_with(needle) {
            return Some(at);
        }
        let ch = text[at..].chars().next()?;
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        at += ch.len_utf8();
    }
    None
}

/// Past a string or char literal starting at `at` (with escapes), else `at`.
/// A lifetime-like `'a` is not a char literal and is left in place.
fn skip_literal(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    match bytes.get(at) {
        Some(b'"') => {
            let mut index = at + 1;
            while index < bytes.len() {
                match bytes[index] {
                    b'\\' => index += 2,
                    b'"' => return skip_literal(text, index + 1),
                    _ => index += 1,
                }
            }
            text.len()
        }
        Some(b'\'') => {
            let closing = if bytes.get(at + 1) == Some(&b'\\') {
                bytes
                    .get(at + 3..)
                    .and_then(|tail| tail.iter().position(|b| *b == b'\''))
                    .map(|p| at + 3 + p)
            } else if bytes.get(at + 2) == Some(&b'\'') {
                Some(at + 2)
            } else {
                None
            };
            closing.map_or(at, |close| skip_literal(text, close + 1))
        }
        _ => at,
    }
}

/// Whether `expression` is a struct literal, not a block, `if`, `match` or loop.
fn is_struct_literal_expression(expression: &str) -> bool {
    let trimmed = expression.trim();
    let trimmed = trimmed.strip_prefix("return ").unwrap_or(trimmed).trim();
    let Some(open) = trimmed.find('{') else {
        return false;
    };
    let path = trimmed[..open].trim_end();
    let name = path.rsplit("::").next().unwrap_or(path);
    trimmed.ends_with('}')
        && !path.is_empty()
        && path
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':')
        && name
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_uppercase())
}

/// Whether one of `test`'s assertions pins the value of a call to `owner_name`
/// or of a local derived from it: a lone top-level equality (RIPR-SPEC-0197 /
/// RIPR-SPEC-0154 shapes) or, more broadly, `.eq(`, a negated `!=` or a closed
/// `>=`/`<=` range over such a value. The breadth only withholds a start.
fn test_pins_owner_call_by_equality(
    test: &TestSummary,
    owner_name: &str,
    index: &RustIndex,
) -> bool {
    let source = index
        .files()
        .get(&test.file)
        .map(|facts| facts.source.clone());
    let locals = owner_result_locals(&test.body, owner_name);
    assertions_pin_owner_by_equality(
        test.assertions.iter().map(|oracle| oracle.text.as_str()),
        owner_name,
        &locals,
        source.as_deref(),
    )
}

/// Whether some assertion of `test` mentions a call of `owner_name` or a local
/// bound from one. Syntactic and over-approximate: it only decides whether a
/// start may be offered.
fn test_assertion_observes_owner(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let calls_owner =
        |text: &str| crate::analysis::classify::text_calls_owner(index, owner, test, text);
    let locals = owner_result_locals_with(&test.body, &calls_owner, true);
    test.assertions.iter().any(|oracle| {
        // Comments and string literals (including `assert!` messages) are not
        // observations.
        let masked = crate::analysis::extract::mask_comments_and_strings(&oracle.text);
        // Failure-message arguments run only when the assertion fails, so a
        // result named only there is not observed by the assertion.
        let operands = assertion_condition_operands(&masked);
        calls_owner(operands)
            || locals
                .iter()
                .any(|local| mentions_identifier(operands, local))
    })
}

/// The leading condition operands of a masked `assert!`, `assert_eq!` or
/// `assert_ne!` (see [`ARM_CALL_ASSERTIONS`]), without the failure-message
/// arguments. Any other text, or text that does not parse, is returned whole.
fn assertion_condition_operands(masked: &str) -> &str {
    let text = masked.trim_start();
    for (name, operands) in ARM_CALL_ASSERTIONS {
        let Some(rest) = text.strip_prefix(name) else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('!') else {
            continue;
        };
        let open = text.len() - rest.len() + (rest.len() - rest.trim_start().len());
        if !text[open..].starts_with('(') {
            continue;
        }
        let Some(close) = matching_close(text, open) else {
            return masked;
        };
        let mut end = close;
        let mut from = open + 1;
        for _ in 0..operands {
            match find_top_level(text, from, close, ",") {
                Some(comma) => {
                    end = comma;
                    from = comma + 1;
                }
                None => {
                    end = close;
                    break;
                }
            }
        }
        return &text[open + 1..end];
    }
    masked
}

/// Names bound by a `let` whose initializer calls `owner_name`
/// (`let v = f(2);`, `let (a, b) = f(2);`) or mentions a bound name
/// (`let w = v;`), so a comparison of such a local pins the owner's value as a
/// call does. Reads the masked body. Not followed: a field write, a mutation,
/// a closure, a loop variable or a function parameter.
fn owner_result_locals(body: &str, owner_name: &str) -> Vec<String> {
    owner_result_locals_with(body, &|text| mentions_owner_call(text, owner_name), false)
}

/// [`owner_result_locals`] with the caller's reading of "this initializer
/// calls the owner". With `rebinding_drops` the `let`s are read in order and a
/// later `let` (or bare `let v;`) rebinding a name to a non-owner expression
/// drops it, so a shadowed name grants no observation; the pin reader keeps
/// the additive reading, whose over-approximation only withholds.
/// Scope-blind: an inner-block `let`, `if let` or loop variable is read as a
/// flat rebinding in order.
fn owner_result_locals_with(
    body: &str,
    calls_owner: &dyn Fn(&str) -> bool,
    rebinding_drops: bool,
) -> Vec<String> {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let mut lets: Vec<(Vec<String>, &str)> = Vec::new();
    for statement in masked.split(';') {
        let Some(at) = statement.find("let ") else {
            continue;
        };
        if at > 0
            && statement[..at]
                .chars()
                .next_back()
                .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
        {
            continue;
        }
        let rest = &statement[at + 4..];
        let (pattern, init) = match rest.split_once('=') {
            Some(split) => split,
            None if rebinding_drops => (rest, ""),
            None => continue,
        };
        // The pattern ends at a type annotation's single `:` (not `::`).
        let bytes = pattern.as_bytes();
        let end = (0..bytes.len())
            .find(|&i| {
                bytes[i] == b':'
                    && bytes.get(i + 1) != Some(&b':')
                    && (i == 0 || bytes[i - 1] != b':')
            })
            .unwrap_or(bytes.len());
        let names: Vec<String> = pattern[..end]
            .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            .filter(|word| {
                word.starts_with(|ch: char| ch.is_lowercase() || ch == '_')
                    && *word != "_"
                    && !matches!(*word, "mut" | "ref")
            })
            .map(str::to_string)
            .collect();
        if !names.is_empty() {
            lets.push((names, init));
        }
    }
    let mut locals: Vec<String> = Vec::new();
    if rebinding_drops {
        for (names, init) in &lets {
            if calls_owner(init) || locals.iter().any(|local| mentions_identifier(init, local)) {
                for name in names {
                    if !locals.contains(name) {
                        locals.push(name.clone());
                    }
                }
            } else {
                locals.retain(|local| !names.contains(local));
            }
        }
        return locals;
    }
    loop {
        let before = locals.len();
        for (names, init) in &lets {
            if calls_owner(init) || locals.iter().any(|local| mentions_identifier(init, local)) {
                for name in names {
                    if !locals.contains(name) {
                        locals.push(name.clone());
                    }
                }
            }
        }
        if locals.len() == before {
            return locals;
        }
    }
}

/// Whether `text` spells `path` (`E::Bad`, `Bad`) with no identifier
/// character on either side, so `E::B` is not found in `E::Bad`. A leading
/// `::` is allowed (`crate::E::B`).
fn mentions_path(text: &str, path: &str) -> bool {
    let part =
        |ch: Option<char>| ch.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    !path.is_empty()
        && text.match_indices(path).any(|(at, _)| {
            !part(text[..at].chars().next_back()) && !part(text[at + path.len()..].chars().next())
        })
}

/// Whether `text` calls `name` as a whole identifier: no identifier character
/// before it (a path or method receiver is fine) and `(` or a turbofish after
/// it, so `undbl(` and `dbl_x(` are not calls of `dbl`.
fn mentions_owner_call(text: &str, name: &str) -> bool {
    let part =
        |ch: Option<char>| ch.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    !name.is_empty()
        && text.match_indices(name).any(|(at, _)| {
            let after = text[at + name.len()..].trim_start();
            !part(text[..at].chars().next_back())
                && (after.starts_with('(') || after.starts_with("::<"))
        })
}

/// Whether `operand` mentions `name` as a whole identifier.
fn mentions_identifier(operand: &str, name: &str) -> bool {
    operand.match_indices(name).any(|(at, _)| {
        let before = operand[..at].chars().next_back();
        let after = operand[at + name.len()..].chars().next();
        let part = |ch: Option<char>| {
            ch.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
        };
        !part(before) && !part(after)
    })
}

/// The pure core of [`test_pins_owner_call_by_equality`]. A terminal
/// Err-return guard is a pin only through the prelude `Err`: a file that
/// declares `Err` as a value (`fn Err`, `const Err`, ...) makes the guard an
/// ordinary statement (RIPR-SPEC-0197), read by the same authority the
/// owner-pin credit uses. A file fact that cannot be read withholds: the
/// guard is kept as a pin, so no start is offered on unknown ground.
fn assertions_pin_owner_by_equality<'a>(
    assertions: impl IntoIterator<Item = &'a str>,
    owner_name: &str,
    locals: &[String],
    source: Option<&str>,
) -> bool {
    let call = format!("{owner_name}(");
    // Evaluated only when a guard assertion is seen; an unreadable file
    // (`None`) is not shadowed, so the guard stays a pin and withholds.
    let err_shadowed = || {
        source.is_some_and(|source| {
            crate::analysis::syntax::source_declares_value_name(source, "Err")
        })
    };
    let mentions =
        |text: &str| text.contains(&call) || locals.iter().any(|l| mentions_identifier(text, l));
    assertions.into_iter().any(|text| {
        let guard = crate::analysis::extract::err_return_guard_twin(text).is_some();
        if guard && err_shadowed() {
            return false;
        }
        crate::analysis::classify::equality_condition_operands(text)
            .is_some_and(|operands| operands.iter().any(|operand| mentions(operand)))
            || (!guard && comparison_pins_value(text, &mentions))
    })
}

/// A broader, syntactic read of an assertion that pins a value derived from
/// the owner call without a lone top-level `==`: `x.eq(&6)`, a negated
/// inequality `!(x != 6)`, or a closed range `x >= 6 && x <= 6`. A plain
/// `!=`, `.ne(`, `assert_ne!`, a one-sided bound, a comparison nested in
/// another expression (`f(x) != 0 == true`) or any `||` is a weak check and
/// not a pin. Over-reading these shapes only withholds a repair start.
fn comparison_pins_value(text: &str, mentions: &dyn Fn(&str) -> bool) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    if !mentions(&masked) || masked.contains("||") {
        return false;
    }
    masked.contains(".eq(")
        || (masked.contains("!=")
            && masked.match_indices("!(").any(|(at, _)| {
                // `!(` after an identifier is a macro bang (`assert!(`), not a negation.
                !masked[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            }))
        || (masked.contains(">=") && masked.contains("<=") && masked.contains("&&"))
}

#[cfg(test)]
mod equality_pin_tests;

fn new_test_target_admission(
    seam: &RepoSeam,
    context: &CompactGripContext<'_>,
) -> Option<NewTestTargetAdmission> {
    match seam.kind() {
        SeamKind::PredicateBoundary
        | SeamKind::ErrorVariant
        | SeamKind::ReturnValue
        | SeamKind::FieldConstruction
        | SeamKind::MatchArm => Some(new_test_target::admit_new_test_target(
            seam,
            context.index,
            context.owner_function(seam.file(), seam.display_line()),
            &context.inline_unit_layouts,
        )),
        SeamKind::SideEffect | SeamKind::CallPresence => None,
    }
}

/// Build compact evidence for a single seam. The returned
/// `TestGripEvidence` preserves the stage states used by classification,
/// but intentionally omits related-test detail and observed-value
/// payloads because repo badges only need per-class counts.
pub(crate) fn compact_evidence_for_seam(
    seam: &RepoSeam,
    context: &CompactGripContext<'_>,
) -> TestGripEvidence {
    super::work_counts::record_compact_evidence_seam_evaluated();
    let (ranked, best_oracles) = find_related_tests_ranked_with_oracles(seam, context);
    let related_reasons: Vec<(&TestSummary, RelationReason)> = ranked
        .iter()
        .map(|(indexed, reason)| (indexed.test, *reason))
        .collect();
    let related_indexed: Vec<&CompactTest<'_>> = ranked
        .iter()
        .take(COMPACT_RELATED_TEST_LIMIT)
        .map(|(indexed, _reason)| *indexed)
        .collect();
    let related: Vec<&TestSummary> = related_indexed.iter().map(|indexed| indexed.test).collect();
    let owner_fn = context.owner_function(seam.file(), seam.display_line());

    let reach = reach_evidence(seam, &related_reasons, owner_fn, context);
    let (mut activate, mut missing_discriminators) =
        compact_activate_evidence(seam, &related_indexed, context, owner_fn);
    // The arm reading needs every related test, not the rank-limited slice:
    // one test that may select the arm leaves it unnamed.
    let every_related: Vec<&TestSummary> = ranked.iter().map(|(indexed, _)| indexed.test).collect();
    weaken_unselected_arm(
        seam,
        &every_related,
        owner_fn,
        context,
        &mut activate,
        &mut missing_discriminators,
    );
    let before_arm = BeforeArmActivation::snapshot(&activate, &missing_discriminators);
    weaken_seam_in_unselected_arm(
        seam,
        &every_related,
        owner_fn,
        context,
        &mut activate,
        &mut missing_discriminators,
    );
    weaken_seam_in_unentered_if(
        seam,
        &every_related,
        owner_fn,
        context,
        &mut activate,
        &mut missing_discriminators,
    );
    if activate.state == StageState::Yes {
        // #11870: the weak-read start is asked over every test that runs the
        // owner, not the rank-limited slice.
        let reaching: Vec<&TestSummary> = ranked
            .iter()
            .filter(|(_, reason)| reason.establishes_reach(owner_fn.is_some()))
            .map(|(indexed, _)| indexed.test)
            .collect();
        missing_discriminators.extend(owner_result_binding::assigned_field_weak_read_fact(
            seam, &reaching, context, owner_fn,
        ));
    }
    let pin_syntax = context.pin_syntax();
    let limited_reasons: Vec<(&TestSummary, RelationReason)> = ranked
        .iter()
        .take(COMPACT_RELATED_TEST_LIMIT)
        .map(|(indexed, reason)| (indexed.test, *reason))
        .collect();
    // The gate reads every ranked relation, not the rank-limited slice, so the
    // compact view agrees with the full one (#12434).
    let refuse = refuses_other_function_oracle(
        seam,
        related_reasons.iter().map(|(_, reason)| *reason),
        owner_fn,
        context.index,
    );
    let mut credited_views = credit_views(seam, context, owner_fn, &limited_reasons, refuse);
    // #12256: when the no-call-path rule withheld an oracle, a relation beyond
    // the cap may retain a stronger one than the slice does, or the only one,
    // and the full view reads it. Only those cases pay for crediting every
    // relation; ranking already graded each credited oracle.
    let strongest = |oracles: &[related_tests::BestOracle]| {
        oracles.iter().map(|(_, strength, _)| strength.rank()).max()
    };
    let (slice_oracles, beyond_cap) = best_oracles.split_at(limited_reasons.len());
    if credited_views.unrun_withheld
        && !beyond_cap.is_empty()
        && (strongest(beyond_cap) > strongest(slice_oracles)
            || credited_views
                .views
                .iter()
                .all(|test| test.assertions.is_empty()))
    {
        let every = credit_views(seam, context, owner_fn, &related_reasons, refuse);
        if every.views.iter().any(|test| !test.assertions.is_empty()) {
            credited_views = every;
        }
    }
    let credited: Vec<&TestSummary> = credited_views.views.iter().map(AsRef::as_ref).collect();
    let mut propagate = propagate_evidence(seam, &credited, owner_fn, context.index, pin_syntax);
    let mut observe = observe_evidence(&credited);
    let mut discriminate = discriminate_evidence(
        seam,
        &credited,
        owner_fn,
        context.index,
        pin_syntax,
        before_arm.pairing_guard_input(&activate, &missing_discriminators),
    );
    stages_without_a_call_path(
        &limited_reasons,
        &credited,
        credited_views.unrun_withheld,
        &reach,
        [&mut propagate, &mut observe, &mut discriminate],
    );
    let statically_contradicted_related_tests = related
        .iter()
        .filter(|test| test_has_contradicted_assertion(test, owner_fn, context.index))
        .count();
    let unresolved_reach_limit =
        unresolved_reach_limit_for_owner(reach.state.clone(), owner_fn, context, &reach.summary);

    let mut evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: Vec::new(),
        reach,
        unresolved_reach_limit,
        activate,
        propagate,
        observe,
        discriminate,
        observed_values: Vec::new(),
        missing_discriminators,
        statically_contradicted_related_tests,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    // #8600: read over every ranked related test, before the compact cap.
    let saturated = call_budget::any_saturated(ranked.iter().map(|(indexed, _)| indexed.test));
    call_budget::withhold(&mut evidence, saturated);
    // #10703: the same named limit `check` applies to a `#[should_panic]`
    // test whose panic may be the changed code's.
    let panicking = panic_outcome::deciding_tests(
        ranked
            .iter()
            .filter(|(_, reason)| *reason == RelationReason::DirectOwnerCall)
            .map(|(indexed, _)| {
                (
                    indexed.test.name.as_str(),
                    indexed.test.file.as_path(),
                    indexed.test.start_line,
                )
            }),
        owner_fn,
        seam.display_line(),
        context.index,
    );
    panic_outcome::withhold(seam, &mut evidence, &panicking);
    // #13278: use the full ranked set, not the compact display projection.
    framework_snapshot::withhold(
        seam,
        &mut evidence,
        owner_fn,
        context.index,
        ranked
            .iter()
            .filter(|(_, reason)| *reason == RelationReason::DirectOwnerCall)
            .map(|(indexed, _)| indexed.test),
    );
    withhold_unverified_property_provider(&mut evidence, owner_fn, context);
    populate_repair_target_spelled_function_names(&mut evidence, seam, context.index);
    evidence
}

/// The producer-owned limit kind behind an `opaque` or `weak` reach stage
/// (#5492). The kind is the reach producer's own answer for the owner, taken
/// only when the stage summary carries that witness's summary: an `opaque`
/// reach with another cause (a file outside every module tree, #7426) must not
/// borrow a witness the stage never named. The summary token is the fallback
/// when no producer witness exists.
fn unresolved_reach_limit_for_owner(
    reach_state: StageState,
    owner_fn: Option<&FunctionSummary>,
    context: &CompactGripContext<'_>,
    reach_summary: &str,
) -> Option<StaticLimitKind> {
    match reach_state {
        StageState::Opaque | StageState::Weak => {
            // Every producer summary embeds its own limit-kind token, one of
            // the five `summary_limit_kind` reads. A stage summary with none
            // of them therefore carries no producer witness and has no token
            // fallback either, so the producer is not asked: its trait-dispatch
            // tier builds the whole-index type-mention table, which a `weak`
            // reach with another cause would pay for only to discard.
            let fallback = reach_limit::summary_limit_kind(reach_summary)?;
            owner_fn
                .and_then(|owner| reach_limit::unresolved_reach_evidence(owner, context))
                .filter(|(summary, _kind)| reach_summary.contains(summary.as_str()))
                .map(|(_summary, kind)| kind)
                .or(Some(fallback))
        }
        _ => None,
    }
}

/// Failed property registration is unknown owner reach, not a missing test.
/// Ordinary established owner paths remain authoritative independently of the
/// unsupported property invocation. Both full and compact paths call this.
fn withhold_unverified_property_provider(
    evidence: &mut TestGripEvidence,
    owner: Option<&FunctionSummary>,
    context: &CompactGripContext<'_>,
) {
    if evidence.reach.state == StageState::Yes {
        return;
    }
    let Some(owner) = owner else {
        return;
    };
    // A file no `mod` reaches is an established wiring limit (#7426); a recovered
    // provider cannot make Cargo compile it, so keep its specific repair.
    if context
        .index
        .files()
        .get(&owner.file)
        .is_some_and(|facts| facts.role_provenance.outside_module_tree)
    {
        return;
    }
    let Some(summary) = context
        .property_macros
        .provider_failure_summary(&owner.name, &owner.file)
    else {
        return;
    };
    demote_stages_unverified(
        evidence,
        summary.clone(),
        "Owner execution remains unverified after offline provider verification; inspect the reach limitation for its retained diagnosis and recovery.",
    );
    evidence.related_tests.clear();
    evidence.observed_values.clear();
    evidence.missing_discriminators.clear();
    evidence.new_test_target = None;
}

/// Stage summary for evidence withdrawn because the pass's terminal
/// filesystem recapture no longer matched its admitted paths (#4292).
pub(crate) const FILESYSTEM_CURRENTNESS_WITHDRAWN: &str = "Evidence withdrawn: a file this analysis read changed before the pass finished, so its stages are not current; rerun ripr on a stable tree.";

/// Demote all five stages to unverified: reach opaque with `reach_summary`,
/// the rest unknown. Any opaque stage classifies the seam `Opaque`, so a
/// demotion never raises a seam's class or leaves actionable credit.
fn demote_stages_unverified(
    evidence: &mut TestGripEvidence,
    reach_summary: String,
    downstream_summary: &str,
) {
    evidence.reach = StageEvidence::new(StageState::Opaque, Confidence::Low, reach_summary);
    // The replaced reach names the new limitation, not an earlier witness:
    // a typed reach limit read from the old summary must not survive (#5492).
    evidence.unresolved_reach_limit = None;
    for stage in [
        &mut evidence.activate,
        &mut evidence.propagate,
        &mut evidence.observe,
        &mut evidence.discriminate,
    ] {
        *stage = StageEvidence::new(StageState::Unknown, Confidence::Low, downstream_summary);
    }
}

/// Reach evidence: does a related test call the seam's owner?
///
/// Only relations that tie a test to running the owner count
/// ([`relation_establishes_reach`], the rule diff-mode reach uses). A test
/// related only by sharing the owner's file or module, by asserting a token
/// the seam's expression names, by naming the owner in its own name or an
/// import path, or by calling a fixture-shaped helper may never run the
/// owner: crediting it let an uncalled `as_kb` borrow a sibling test's
/// exact-value oracle and read `reach: yes` (#5335). When every related
/// test is such a relation, the shared diff-mode reach decides: `weak` when
/// something could still run the owner unseen (a doctest or caller names
/// it, a trait impl, a test macro), otherwise `no`. A transitive (bounded
/// or past five hops), macro or trait-dispatch witness from repo reach keeps
/// it `weak` too.
/// Either way the seam can no longer read `strongly_gripped`; the related
/// tests stay listed as suggestions.
fn reach_evidence(
    seam: &RepoSeam,
    related: &[(&TestSummary, RelationReason)],
    owner_fn: Option<&FunctionSummary>,
    context: &CompactGripContext<'_>,
) -> StageEvidence {
    if let Some(summary) = reach_limit::outside_module_tree_summary(seam, context) {
        return StageEvidence::new(StageState::Opaque, Confidence::Low, summary);
    }
    if related.is_empty() {
        return reach_limit::reach_without_related_tests(seam.owner(), owner_fn, context);
    }
    let reaches = related
        .iter()
        .any(|(_, reason)| relation_establishes_reach(*reason, owner_fn.is_some()));
    if !reaches {
        // #20861: a literal built-in or listed test macro is transparent
        // only where the workspace does not rebind it.
        let rebound =
            |name: &str| crate::analysis::classify::macro_names_rebound(context.index, &[name]);
        let shared = crate::analysis::classify::reach_evidence_reading_macros(
            related,
            owner_fn,
            None,
            crate::analysis::classify::ProximityMacros(&rebound, Some(context.index)),
            || {
                owner_fn.is_none_or(|owner| {
                    context
                        .unseen_reach_names()
                        .may_be_entered_unseen(owner, context.index)
                })
            },
        );
        if shared.state != StageState::No {
            return shared;
        }
        let unreached = reach_limit::reach_without_related_tests(seam.owner(), owner_fn, context);
        if unreached.state == StageState::No {
            return shared;
        }
        // An unresolved path from a test toward the owner exists, so these
        // nearby tests may run it after all: weak reach, never full reach.
        return StageEvidence::new(
            StageState::Weak,
            Confidence::Low,
            format!("{} {}", shared.summary, unreached.summary),
        );
    }
    // Name only the tests whose relation establishes reach, in ranked
    // order: a proximity or affinity test ranked ahead of the reaching one
    // must not be named as reaching the owner (#5335 review round 2).
    let names: Vec<&str> = related
        .iter()
        .filter(|(_, reason)| relation_establishes_reach(*reason, owner_fn.is_some()))
        .take(3)
        .map(|(test, _)| test.name.as_str())
        .collect();
    StageEvidence::new(
        StageState::Yes,
        Confidence::Medium,
        format!(
            "Related tests appear to reach `{}`: {}",
            seam.owner(),
            names.join(", ")
        ),
    )
}

/// #21834: whether `test` has assertions and none of them can fail it. Such a
/// test runs the owner, if at all, without checking anything.
fn only_unheard_assertions(test: &TestSummary, context: &CompactGripContext<'_>) -> bool {
    !test.assertions.is_empty()
        && context
            .pin_syntax()
            .unheard_part(test, context.index)
            .assertions
            .len()
            == test.assertions.len()
}

/// #21834: the lines of `test` whose inputs reach the owner in no run, or in
/// one whose failure nobody hears.
fn unheard_lines(test: &TestSummary, context: &CompactGripContext<'_>) -> BTreeSet<usize> {
    context.pin_syntax().unheard_part(test, context.index).lines
}

/// Activation evidence.
///
/// Returns `(stage, observed_values, missing_discriminators)`. The
/// observed values come from the seam's owner-call argument lists
/// across all related tests. The missing-discriminator set is the
/// per-kind required value or shape minus what we observed.
fn activate_evidence(
    seam: &RepoSeam,
    related: &[&CompactTest<'_>],
    context: &CompactGripContext<'_>,
    owner_fn: Option<&FunctionSummary>,
) -> (StageEvidence, Vec<ValueFact>, Vec<MissingDiscriminatorFact>) {
    let index = context.index;
    let owner_name = owner_fn.map(|f| f.name.as_str()).unwrap_or("");
    let mut observed: Vec<ValueFact> = Vec::new();
    // #7007: a related test whose equality assertion statically contradicts
    // the owner's folded behavior fails at baseline and pins the mutant's
    // value, so its call-site values and boundary-coverage arguments
    // describe the inverted repair attempt, not the seam's activation
    // contract. Its activation credit is withheld here the way #6026
    // already withholds its oracle credit; a consistent or not-evaluable
    // test keeps today's credit, so the fold can only withhold.
    let activation_credited: Vec<&CompactTest<'_>> = related
        .iter()
        .copied()
        .filter(|indexed| !test_has_contradicted_assertion(indexed.test, owner_fn, context.index))
        .collect();
    let withheld_activation_tests = related.len() - activation_credited.len();
    let activation_credited: Vec<&CompactTest<'_>> = activation_credited
        .into_iter()
        .filter(|indexed| !only_unheard_assertions(indexed.test, context))
        .collect();
    let observed_argument_selection = owner_fn
        .filter(|owner| !owner.name.is_empty())
        .map(|owner| observed_argument_selection(seam, owner));

    if let (Some(selection), Some(owner_fn)) = (&observed_argument_selection, owner_fn) {
        for indexed in activation_credited.iter() {
            observed.extend(observed_value_facts_for_test(
                seam, indexed, context, owner_fn, selection,
            ));
        }
    }
    sort_value_facts(&mut observed);

    let field_assignment_value_unresolved = observed.is_empty()
        && observed_argument_selection
            .as_ref()
            .zip(owner_fn)
            .is_some_and(|(selection, owner_fn)| {
                related.iter().any(|indexed| {
                    field_assignment_value_unresolved_for_test(
                        seam, indexed, index, owner_fn, selection,
                    )
                })
            });

    // A boundary operand naming a constant (`amount >= DISCOUNT_THRESHOLD`)
    // is compared through the shared named-constant lookup: a visible
    // same-file integer value matches observed values, and a test argument
    // naming the constant itself matches by identity.
    let boundary_constant =
        owner_fn.and_then(|owner_fn| boundary_constant_operand(seam, index, owner_fn));
    let boundary_constant_observed = boundary_constant.as_ref().is_some_and(|constant| {
        constant.lookup.value().is_some_and(|value| {
            observed
                .iter()
                .any(|fact| comparable_value(&fact.value) == comparable_value(value))
        }) || (constant.lookup.is_declared_once()
            && activation_credited
                .iter()
                .any(|indexed| test_passes_boundary_constant(indexed, owner_fn, index, constant)))
    });
    let boundary_equality_observed = boundary_constant_observed
        || owner_fn.is_some_and(|owner_fn| {
            seam.kind() == SeamKind::PredicateBoundary
                && activation_credited.iter().any(|indexed| {
                    boundary_equality_overlap_score(seam, indexed, context, owner_fn) > 0
                })
        });
    // #13037: a comparison guarded by bare bool parameters
    // (`order_cents >= FREE_OVER_CENTS && !express`) is on its boundary only
    // for a call that also holds every guard. Without such a call the
    // boundary is unresolved here, as in `check`, never credited from rows
    // that miss a guard and never an actionable missing value.
    let boundary = owner_fn.and_then(|owner_fn| predicate_boundary_operand(seam, owner_fn));
    // Whether the rows above already stand for the boundary value, so that
    // no missing value is asked for.
    let boundary_row_credited = boundary_equality_observed
        || boundary.as_ref().is_some_and(|boundary| {
            let value = comparable_value(boundary.local_value().unwrap_or(&boundary.token));
            observed
                .iter()
                .any(|fact| comparable_value(&fact.value) == value)
        });
    let boundary_guard_unheld = owner_fn.and_then(|owner_fn| {
        guarded_boundary_unheld(
            seam,
            owner_fn,
            index,
            boundary.as_ref(),
            boundary_constant.as_ref(),
            &activation_credited,
            boundary_row_credited,
        )
    });
    // #21839: a clamp gives its limit on both sides there, so a test at the
    // limit does not check the comparison and none is asked for.
    let boundary_sides_agree = seam.kind() == SeamKind::PredicateBoundary
        && !related.is_empty()
        && owner_fn.is_some_and(|owner_fn| {
            super::classify::sides_agree_at_the_limit(owner_fn.body.as_str(), seam.expression())
        });
    let boundary_equality_observed =
        boundary_equality_observed && boundary_guard_unheld.is_none() && !boundary_sides_agree;
    // A constant whose value ripr cannot see and whose declaration it
    // cannot pin to the owner's file can never be matched by a test, so
    // it routes to the unresolved-operand limitation instead of an
    // actionable "add the missing discriminator" packet.
    let boundary_constant_unresolved = !boundary_equality_observed
        && boundary_constant
            .as_ref()
            .is_some_and(|constant| !constant.lookup.is_declared_once());
    // A local boundary with no input-free value (#4228) is the same
    // dead end: `check` drops its repair ask, so grip must not grade it.
    let boundary_local_unresolved = !boundary_equality_observed
        && boundary
            .as_ref()
            .is_some_and(PredicateBoundaryOperand::local_unresolved);
    let boundary_activation_operands_unresolved = boundary_constant_unresolved
        || boundary_local_unresolved
        || boundary_guard_unheld.is_some()
        || boundary_sides_agree
        || observed_argument_selection
            .as_ref()
            .is_some_and(|selection| {
                matches!(
                    selection,
                    ObservedArgumentSelection::UnresolvedBoundaryOperands
                ) || (selection.requires_projection()
                    && observed.is_empty()
                    && !boundary_equality_observed)
            });
    let mut missing = missing_discriminators_for(
        seam,
        &observed,
        boundary_activation_operands_unresolved,
        boundary_equality_observed,
        boundary_constant.as_ref(),
        boundary.as_ref(),
    );
    attach_drafted_boundary_assertion(
        seam,
        owner_fn,
        boundary.as_ref(),
        &activation_credited,
        &mut missing,
    );
    let direct_value_insensitive_owner_call = !owner_name.is_empty()
        && !requires_concrete_activation_values(seam)
        && owner_fn.is_some_and(|owner_fn| {
            activation_credited
                .iter()
                .any(|indexed| has_direct_owner_call(indexed, owner_fn))
        });
    let target_affinity_tokens =
        (!requires_concrete_activation_values(seam)).then(|| assertion_target_tokens(seam));
    let helper_value_insensitive_owner_call = !owner_name.is_empty()
        && !requires_concrete_activation_values(seam)
        && owner_fn.is_some_and(|owner_fn| {
            let free_owner = owner_fn.impl_context == FunctionImplContext::Free;
            activation_credited.iter().any(|indexed| {
                if free_owner {
                    indexed
                        .free_spelling_helper_owner_call_names
                        .contains(owner_name)
                        || (indexed
                            .free_spelling_target_affinity_owner_call_names
                            .contains(owner_name)
                            && has_owner_call_via_target_affinity(
                                indexed,
                                owner_name,
                                target_affinity_tokens.as_ref(),
                            ))
                } else {
                    has_owner_call_via_one_hop_helper(indexed, owner_name)
                        || has_owner_call_via_target_affinity(
                            indexed,
                            owner_name,
                            target_affinity_tokens.as_ref(),
                        )
                }
            })
        });
    let ambiguous_constructor_field_owner = !owner_name.is_empty()
        && related
            .iter()
            .any(|indexed| has_ambiguous_constructor_field_owner(indexed, seam, owner_name));

    let state = if related.is_empty() {
        StageState::No
    } else if ambiguous_constructor_field_owner
        || boundary_constant_unresolved
        || boundary_local_unresolved
        || boundary_guard_unheld.is_some()
        || boundary_sides_agree
    {
        StageState::Unknown
    } else if !observed.is_empty()
        || direct_value_insensitive_owner_call
        || helper_value_insensitive_owner_call
    {
        StageState::Yes
    } else {
        // Reach exists but no concrete value seen — most often a helper
        // call that hides the activation, or an integration test.
        StageState::Unknown
    };
    let mut static_limit_kind = None;
    let mut stage = StageEvidence::new(
        state,
        if !boundary_constant_unresolved
            && !boundary_local_unresolved
            && boundary_guard_unheld.is_none()
            && !boundary_sides_agree
            && (!observed.is_empty()
                || direct_value_insensitive_owner_call
                || helper_value_insensitive_owner_call)
        {
            Confidence::Medium
        } else {
            Confidence::Low
        },
        if ambiguous_constructor_field_owner {
            format!(
                "constructor_field_owner_ambiguous: exact field observer found, but same-crate caller linkage to owner `{owner_name}` is ambiguous"
            )
        } else if boundary_constant_unresolved && !related.is_empty() {
            let constant = boundary_constant.as_ref().map_or(("", ""), |constant| {
                (constant.name.as_str(), constant.lookup.limitation())
            });
            format!(
                "Boundary constant `{}` has no statically visible value for seam `{}` ({}); ripr cannot tell whether a related test hits the equality boundary, so it does not emit an actionable repair packet",
                constant.0,
                seam.expression()
                    .lines()
                    .next()
                    .unwrap_or(seam.expression()),
                constant.1
            )
        } else if boundary_sides_agree {
            static_limit_kind = Some(BOUNDARY_INPUT_LIMIT);
            format!(
                "{}: `{}` {}, so a test there checks nothing; ripr can't judge one past it yet",
                BOUNDARY_INPUT_LIMIT.as_str(),
                seam.expression()
                    .lines()
                    .next()
                    .unwrap_or(seam.expression()),
                super::classify::SIDES_AGREE_AT_THE_LIMIT
            )
        } else if boundary_local_unresolved && !related.is_empty() {
            static_limit_kind = Some(BOUNDARY_INPUT_LIMIT);
            boundary_activation_operands_unresolved_summary(seam, owner_fn)
        } else if let Some(guards) = boundary_guard_unheld
            .as_ref()
            .filter(|_| !related.is_empty())
        {
            format!(
                "The boundary of seam `{}` decides the result only when {guards}, and no related test call with {guards} passes the boundary value, so ripr cannot tell whether a test reaches it",
                seam.expression()
                    .lines()
                    .next()
                    .unwrap_or(seam.expression())
            )
        } else if !observed.is_empty() {
            format!(
                "Observed {} concrete activation value(s) for seam `{}`",
                observed.len(),
                seam.expression()
                    .lines()
                    .next()
                    .unwrap_or(seam.expression())
            )
        } else if direct_value_insensitive_owner_call {
            format!(
                "Observed direct owner call for value-insensitive seam `{}`",
                seam.expression()
                    .lines()
                    .next()
                    .unwrap_or(seam.expression())
            )
        } else if helper_value_insensitive_owner_call {
            format!(
                "Observed helper owner call for value-insensitive seam `{}`",
                seam.expression()
                    .lines()
                    .next()
                    .unwrap_or(seam.expression())
            )
        } else if field_assignment_value_unresolved {
            format!(
                "Field assignment value is unresolved for seam `{}`; direct field writes only support unconditional source-ordered assignments of literals and same-file literal constants with bounded +/- integer offsets and no intervening mutable borrow",
                seam.expression()
                    .lines()
                    .next()
                    .unwrap_or(seam.expression())
            )
        } else if boundary_activation_operands_unresolved && !related.is_empty() {
            static_limit_kind = Some(BOUNDARY_INPUT_LIMIT);
            boundary_activation_operands_unresolved_summary(seam, owner_fn)
        } else if withheld_activation_tests > 0 {
            // Every credited activation path is empty while at least one
            // related test was withheld, so the stage discloses the
            // withholding instead of reading as if nothing ran (#7007).
            format!(
                "Activation credit withheld from {withheld_activation_tests} related test(s) for seam `{}`: their equality assertion statically contradicts the owner's folded behavior",
                seam.expression()
                    .lines()
                    .next()
                    .unwrap_or(seam.expression())
            )
        } else if requires_concrete_activation_values(seam) {
            format!(
                "No concrete activation values observed for seam `{}`",
                seam.expression()
                    .lines()
                    .next()
                    .unwrap_or(seam.expression())
            )
        } else {
            format!(
                "No direct owner call observed for value-insensitive seam `{}`",
                seam.expression()
                    .lines()
                    .next()
                    .unwrap_or(seam.expression())
            )
        },
    );
    stage.static_limit_kind = static_limit_kind;
    missing.extend(owner_result_binding::missing_field_value_facts(
        seam,
        related,
        context,
        owner_fn,
        &stage.state,
    ));
    (stage, observed, missing)
}

/// #12078: a `match_arm` seam whose related tests all call the owner with
/// inputs that select other arms is not activated by them, whatever their
/// oracle: activation reads weak and the arm's pattern is the missing
/// discriminator, as `ripr check` reads the same arm (RIPR-SPEC-0229). Only
/// an established activation is weakened. Every refusal of the shared
/// reading keeps the stage as it was, except a rebound read macro on the
/// tests' path (#15233): those inputs, read through a macro whose expansion
/// is not read, select other arms, so the stage they produced reads unknown,
/// never the generic `yes` it would otherwise keep.
///
/// #15359: a call to the owner runs the `match`, not every arm of it, so an
/// established activation of an arm also needs one related test whose input
/// the shared reading sees selecting it. Without one (a guarded arm, a
/// scrutinee computed inside the owner, an input the reading cannot
/// resolve) activation is unknown: the arm may run under the tests or not,
/// and their oracle cannot make it strongly gripped. No missing value is
/// named, since nothing shows which input the tests lack.
fn weaken_unselected_arm(
    seam: &RepoSeam,
    related: &[&TestSummary],
    owner_fn: Option<&FunctionSummary>,
    context: &CompactGripContext<'_>,
    activate: &mut StageEvidence,
    missing: &mut Vec<MissingDiscriminatorFact>,
) {
    if seam.kind() != SeamKind::MatchArm || activate.state != StageState::Yes {
        return;
    }
    let Some(owner) = owner_fn else {
        return;
    };
    match super::classify::repo_seam_unselected_arm(
        seam.file(),
        seam.display_line(),
        owner,
        related,
        context.index,
    ) {
        Some(super::classify::UnselectedArm::Named(fact)) => {
            *activate =
                StageEvidence::new(StageState::Weak, Confidence::Medium, fact.reason.clone());
            missing.push(fact);
            return;
        }
        Some(super::classify::UnselectedArm::ReadMacroRebound(summary)) => {
            *activate = StageEvidence::new(StageState::Unknown, Confidence::Low, summary);
            return;
        }
        None => {}
    }
    // The `match` header seam (`match (a, b) {`) runs whenever the owner
    // reaches it; only an arm head (`pattern =>`, the seam's normalized
    // expression) needs a selecting input. A header whose scrutinee holds a
    // closure with its own `match` does not end in `=>`.
    let first_line = seam
        .expression()
        .lines()
        .next()
        .unwrap_or(seam.expression());
    if seam.expression().trim_end().ends_with("=>")
        && !super::classify::repo_seam_arm_selected(
            seam.file(),
            seam.display_line(),
            owner,
            related,
            context.index,
            context.pin_syntax(),
        )
    {
        *activate = StageEvidence::new(
            StageState::Unknown,
            Confidence::Low,
            format!(
                "{ARM_SELECTION_UNREAD_REASON_PREFIX} `{}`: no related test of `{}` is read as passing an input that selects this arm",
                first_line, owner.name
            ),
        );
    }
}

/// #15401: a seam on a line inside a `match` arm (a `return` value, a field,
/// an error variant) runs only when the owner's `match` selects that arm, so
/// it takes the arm's selection reading instead of the owner call's
/// activation from a direct owner call. Established activation holds when every
/// enclosing arm is read as selected by a related test (the arm a test enters
/// stays credited); otherwise it reads unknown, with no missing value named.
/// A `match_arm` seam is the arm itself and reads through
/// [`weaken_unselected_arm`].
fn weaken_seam_in_unselected_arm(
    seam: &RepoSeam,
    related: &[&TestSummary],
    owner_fn: Option<&FunctionSummary>,
    context: &CompactGripContext<'_>,
    activate: &mut StageEvidence,
    missing: &mut Vec<MissingDiscriminatorFact>,
) {
    if seam.kind() == SeamKind::MatchArm || activate.state != StageState::Yes {
        return;
    }
    let Some(owner) = owner_fn else {
        return;
    };
    // Only a related test that names the owner by a direct call carries an
    // input the arm reading can judge. A seam activated through a helper, a
    // wrapper type's same-named method or a decoy has no readable input
    // either way, so its activation is left as it was.
    if !super::classify::repo_seam_owner_named_by_a_test(
        seam.file(),
        seam.display_line(),
        owner,
        related,
        context.index,
    ) {
        return;
    }
    // The seam's own column tells apart arms that share its line (#16945).
    let column = seam
        .span()
        .filter(|span| span.start_line == seam.display_line())
        .map(|span| span.start_column);
    if super::classify::repo_seam_enclosing_arms_selected(
        seam.file(),
        seam.display_line(),
        column,
        owner,
        related,
        context.index,
        context.pin_syntax(),
    ) {
        return;
    }
    // A missing value read from a call that enters another arm is no repair
    // for this seam: the test must first enter its arm.
    missing.clear();
    *activate = StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        format!(
            "{ENCLOSING_ARM_UNREAD_REASON_PREFIX} `{}` of `{}`: no related test input is read as selecting the arm this seam sits in",
            seam.expression()
                .lines()
                .next()
                .unwrap_or(seam.expression()),
            owner.name
        ),
    );
}

/// #18636: the `if` twin of [`weaken_seam_in_unselected_arm`]. A seam on a
/// line inside an `if` block runs only when the owner's condition selects
/// that block, so it takes the block's entry reading instead of the owner
/// call's activation. When every related test that names the owner passes,
/// in every call, a literal that leaves the block unentered
/// ([`super::classify::repo_seam_enclosing_if_unentered`]), activation reads
/// unknown, with no missing value named: a value read from a call that skips
/// the block is no repair for this seam. Any input the reading cannot
/// resolve, or one call that enters the block, keeps the activation as it
/// was. Both the full and compact paths call this after the enclosing-arm
/// reading, so the pairing guard's [`BeforeArmActivation`] snapshot covers
/// both downgrades. A seam after `if <condition> { return ..; }` whose
/// return every input takes reads the same way (#18657).
fn weaken_seam_in_unentered_if(
    seam: &RepoSeam,
    related: &[&TestSummary],
    owner_fn: Option<&FunctionSummary>,
    context: &CompactGripContext<'_>,
    activate: &mut StageEvidence,
    missing: &mut Vec<MissingDiscriminatorFact>,
) {
    if activate.state != StageState::Yes {
        return;
    }
    let Some(owner) = owner_fn else {
        return;
    };
    let Some(unentered) = super::classify::repo_seam_enclosing_if_unentered(
        seam.file(),
        seam.display_line(),
        owner,
        related,
        context.index,
    ) else {
        return;
    };
    missing.clear();
    let observed = unentered
        .inputs
        .iter()
        .map(|input| format!("`{input}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let reason = if unentered.after_early_return {
        format!(
            "{EARLY_RETURN_TAKEN_REASON_PREFIX} `{}` of `{}`: every related test input is read as taking that return; observed `{}` values: {observed}",
            unentered.block, owner.name, unentered.parameter,
        )
    } else {
        format!(
            "{ENCLOSING_IF_UNENTERED_REASON_PREFIX} `{}` of `{}`: no related test input is read as entering it; observed `{}` values: {observed}",
            unentered.block, owner.name, unentered.parameter,
        )
    };
    *activate = StageEvidence::new(StageState::Unknown, Confidence::Low, reason);
}

/// Activation as it stood before the enclosing-arm downgrade, which the
/// same-test boundary pairing guard reads. The full and compact paths share
/// this one rule (#16907).
#[derive(Clone, Copy, Debug)]
pub(crate) struct BeforeArmActivation {
    activated: bool,
    no_missing: bool,
}

impl BeforeArmActivation {
    pub(crate) fn snapshot(activate: &StageEvidence, missing: &[MissingDiscriminatorFact]) -> Self {
        Self {
            activated: activate.state == StageState::Yes,
            no_missing: missing.is_empty(),
        }
    }

    /// The pairing guard's activation input. When the enclosing-arm
    /// downgrade moved activation off `Yes`, the guard reads the snapshot:
    /// an activation-only downgrade must not lift discrimination past it,
    /// and the facts it cleared still count. Otherwise the guard reads the
    /// current state, so a later weak-read fact (compact path) still counts.
    pub(crate) fn pairing_guard_input(
        self,
        activate: &StageEvidence,
        missing: &[MissingDiscriminatorFact],
    ) -> bool {
        if self.activated && activate.state != StageState::Yes {
            self.no_missing
        } else {
            activate.state == StageState::Yes && missing.is_empty()
        }
    }
}

/// Opens the activation reason of a seam inside a `match` arm that no
/// related test input is read as selecting (#15401).
pub(crate) const ENCLOSING_ARM_UNREAD_REASON_PREFIX: &str = "Seam sits inside a match arm";

/// Opens the activation reason of a seam inside an `if` block that every
/// related test's owner call input leaves unentered (#18636).
pub(crate) const ENCLOSING_IF_UNENTERED_REASON_PREFIX: &str = "Seam sits inside an if branch";

/// Opens the activation reason of a seam after an early-returning `if`
/// whose return every related test input takes (#18657).
pub(crate) const EARLY_RETURN_TAKEN_REASON_PREFIX: &str = "Seam follows an early return";

/// Opens the activation reason of a `match_arm` seam whose related tests
/// call the owner with no input read as selecting the arm (#15359).
pub(crate) const ARM_SELECTION_UNREAD_REASON_PREFIX: &str =
    "No related test input is read as selecting arm";

fn requires_concrete_activation_values(seam: &RepoSeam) -> bool {
    seam.kind() == SeamKind::PredicateBoundary && comparison_operands(seam.expression()).is_some()
}

enum ObservedArgumentSelection {
    AllArguments,
    ArgumentOperands(Vec<ObservedArgumentOperand>),
    UnresolvedBoundaryOperands,
}

impl ObservedArgumentSelection {
    fn requires_projection(&self) -> bool {
        matches!(
            self,
            ObservedArgumentSelection::ArgumentOperands(operands)
                if operands
                    .iter()
                    .any(|operand| operand.projection.is_some())
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ObservedArgumentOperand {
    index: usize,
    projection: Option<String>,
}

fn observed_value_facts_for_test(
    seam: &RepoSeam,
    indexed: &CompactTest<'_>,
    context: &CompactGripContext<'_>,
    owner_fn: &FunctionSummary,
    observed_argument_selection: &ObservedArgumentSelection,
) -> Vec<ValueFact> {
    let index = context.index;
    let owner_name = owner_fn.name.as_str();
    let mut observed: Vec<ValueFact> = Vec::new();
    if matches!(
        observed_argument_selection,
        ObservedArgumentSelection::UnresolvedBoundaryOperands
    ) {
        return observed;
    }
    // Per-test resolution facts (let bindings, rstest cases, table
    // rows, same-file consts) are built lazily and then reused across
    // all owner calls in this test. Per `analysis/value-extraction-v2`.
    let value_facts = indexed.value_facts(index);
    let env = super::value_resolution::ValueEnv::new(seam, value_facts);
    let mut expanded_lines: Vec<usize> = Vec::new();
    let unheard = unheard_lines(indexed.test, context);
    for call in indexed.test.body_calls() {
        if unheard.contains(&call.line) {
            continue;
        }
        if expanded_lines.contains(&call.line) {
            continue;
        }
        let is_alias = call.name != owner_name;
        // The alias names a free function. An associated owner resolves its
        // own calls through its type; a free alias of the same name must not
        // lend it arguments (#14508 review).
        if is_alias && owner_fn.impl_context != FunctionImplContext::Free {
            continue;
        }
        if is_alias && !context.is_direct_owner_alias(indexed, owner_name, &owner_fn.file, call) {
            continue;
        }
        let argument_rows = if is_alias {
            // The alias names a free function, so only a free-call spelling
            // reaches it; `Rival::dt(..)` calls an associated function on
            // another type and must not lend its arguments (#14508 review).
            free_function_call_text(&call.text, &call.name)
                .and_then(|text| call_arguments(text, &call.name))
                .map(|args| vec![args])
        } else {
            owner_call_rows_for_seam(call, indexed.test, context, owner_fn)
        };
        let Some(argument_rows) = argument_rows else {
            continue;
        };
        if argument_rows.len() > 1 {
            expanded_lines.push(call.line);
        }
        let arguments = argument_rows
            .into_iter()
            .flat_map(|row| row.into_iter().enumerate());
        for (arg_index, arg) in arguments {
            let argument_operand = match observed_argument_selection {
                ObservedArgumentSelection::ArgumentOperands(operands) => operands
                    .iter()
                    .find(|operand| operand.index == arg_index)
                    .cloned(),
                ObservedArgumentSelection::AllArguments => Some(ObservedArgumentOperand {
                    index: arg_index,
                    projection: None,
                }),
                ObservedArgumentSelection::UnresolvedBoundaryOperands => continue,
            };
            let Some(argument_operand) = argument_operand else {
                continue;
            };
            let arg = projected_argument_expression(&arg, argument_operand.projection.as_deref());
            if suffixed_decimal_integer_value(&arg).is_some()
                && !super::classify::bound_free_owner_calls(
                    index,
                    owner_fn,
                    indexed.test,
                    &call.text,
                    context.pin_syntax(),
                )
            {
                continue;
            }
            let mut emitted = false;
            // Direct literal first (matches pre-v2 behavior).
            for value in scalar_values(&arg) {
                observed.push(ValueFact {
                    file: None,
                    line: call.line,
                    text: call.text.to_string(),
                    value,
                    context: ValueContext::FunctionArgument,
                });
                emitted = true;
            }
            if emitted {
                continue;
            }
            // value-extraction-v2: try to resolve the arg through the
            // priority chain (let / rstest case / table row /
            // same-file const / Some/Ok/Err).
            for (value, context) in env.resolve_at_call(&arg, call.line, &call.name, &call.text) {
                observed.push(ValueFact {
                    file: None,
                    line: call.line,
                    text: call.text.to_string(),
                    value,
                    context,
                });
            }
        }
    }
    // Builder-method values (e.g.,
    // `Quote::new().amount(100).threshold(100)`) - collected
    // separately because they don't fit the per-arg shape. These only
    // count when method names align with seam tokens; the env enforces
    // that filter.
    observed.extend(env.builder_facts(&indexed.test.body));
    for fact in &mut observed {
        fact.file = Some(indexed.test.file.clone());
    }
    observed
}

/// The owner-call argument rows one captured call line contributes to the
/// seam's observed activation values. The line's first owner call keeps its
/// historic reading. When the line calls the owner more than once
/// (`assert_eq!(ok(12), true); assert_eq!(ok(11), false);`), each further
/// call whose result an assertion on that line directly observes adds its
/// row, the pairing the diff-scoped probe path requires before it credits a
/// same-line boundary input (#13373). Without this the seam saw only the
/// first input and named the second as a missing discriminator while
/// `ripr check` read the change exposed (#14487). Fail-closed: a call under
/// an operator, nested in another call's arguments or outside any assertion
/// adds nothing, and a line whose calls do not all resolve to the owner keeps
/// the first-call reading.
fn owner_call_rows_for_seam(
    call: &CallFact,
    test: &TestSummary,
    context: &CompactGripContext<'_>,
    owner_fn: &FunctionSummary,
) -> Option<Vec<Vec<String>>> {
    let owner_name = owner_fn.name.as_str();
    // A renaming import is written as its path (#14558), so a free function's
    // `crate::owner(..)` also names a same-named associated owner's call. It
    // lends that owner nothing (#14508).
    if owner_fn.impl_context != FunctionImplContext::Free
        && calls_only_a_module_function(&call.text, owner_name)
    {
        return None;
    }
    let first =
        owner_call_text(&call.text, owner_fn).and_then(|text| call_arguments(text, owner_name))?;
    let mut rows = vec![first];
    if call.text.matches(owner_name).count() < 2 {
        return Some(rows);
    }
    // #22962: a method's further calls count on the first one's receiver.
    let same_receiver = (owner_fn.impl_context != FunctionImplContext::Free)
        .then(|| super::classify::further_method_call_rows(&call.text, owner_name));
    let same_row = |left: &[String], right: &[String]| {
        left.len() == right.len() && left.iter().zip(right).all(|(l, r)| l.trim() == r.trim())
    };
    if !line_admits_extra_owner_rows(&call.text) {
        return Some(rows);
    }
    // Only plain literal arguments: a field, local or expression argument
    // would be resolved at the line, not at this call's position, and could
    // borrow a value the line assigns between the calls.
    let observed: Vec<Vec<String>> =
        observed_owner_call_rows_on_line(test, call.line, &call.text, owner_fn, context.index)
            .into_iter()
            .filter(|row| !row.is_empty() && row.iter().all(|arg| is_plain_literal_pattern(arg)))
            .filter(|row| !rows.iter().any(|kept| same_row(kept, row)))
            .filter(|row| {
                same_receiver
                    .as_ref()
                    .is_none_or(|calls| calls.iter().any(|call| same_row(call, row)))
            })
            .collect();
    if observed.is_empty()
        || !qualified_owner_calls_resolve(context.index, owner_fn, test, &call.text, call.line)
    {
        return Some(rows);
    }
    for row in observed {
        if !rows.iter().any(|kept| same_row(kept, &row)) {
            rows.push(row);
        }
    }
    Some(rows)
}

/// Whether a captured test line is straight-line code, so every assertion on
/// it runs whenever the line runs. Any branch, loop, closure, early exit or
/// `?` on the line could leave a later assertion unexecuted (`if false {
/// assert_eq!(ok(11), false); }`, `let f = || assert_eq!(ok(11), false);`),
/// so such a line keeps the first-call reading (#14487).
fn line_admits_extra_owner_rows(line: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(line);
    if masked.contains(['|', '?']) || masked.contains("=>") {
        return false;
    }
    !masked
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .any(|word| {
            matches!(
                word,
                "if" | "else"
                    | "match"
                    | "loop"
                    | "while"
                    | "for"
                    | "return"
                    | "break"
                    | "continue"
                    | "async"
                    | "move"
                    | "macro_rules"
            )
        })
}

fn field_assignment_value_unresolved_for_test(
    seam: &RepoSeam,
    indexed: &CompactTest<'_>,
    index: &RustIndex,
    owner_fn: &FunctionSummary,
    selection: &ObservedArgumentSelection,
) -> bool {
    let owner_name = owner_fn.name.as_str();
    let ObservedArgumentSelection::ArgumentOperands(operands) = selection else {
        return false;
    };
    let value_facts = indexed.value_facts(index);
    let env = super::value_resolution::ValueEnv::new(seam, value_facts);
    indexed.test.calls.iter().any(|call| {
        if call.name != owner_name {
            return false;
        }
        let Some(args) =
            owner_call_text(&call.text, owner_fn).and_then(|text| call_arguments(text, owner_name))
        else {
            return false;
        };
        operands.iter().any(|operand| {
            let Some(arg) = args.get(operand.index) else {
                return false;
            };
            let arg = projected_argument_expression(arg, operand.projection.as_deref());
            env.field_assignment_value_unresolved_at_call(&arg, call.line, &call.name, &call.text)
        })
    })
}

fn has_direct_owner_call(indexed: &CompactTest<'_>, owner_fn: &FunctionSummary) -> bool {
    indexed.test.calls.iter().any(|call| {
        call_may_reach_owner(call, owner_fn)
            && call_text_contains_named_call(&call.text, &owner_fn.name)
    })
}

/// Whether a captured call named like the owner can be a call of it. A free
/// owner is reached only through a bare or module-qualified spelling:
/// `ByteSize::kb(100)` and `size.kb()` call something else, so their
/// arguments are not the free `kb`'s activation values (#6713).
fn call_may_reach_owner(call: &CallFact, owner_fn: &FunctionSummary) -> bool {
    call.name == owner_fn.name
        && (owner_fn.impl_context != FunctionImplContext::Free
            || call_text_may_call_free_function(&call.text, &owner_fn.name))
}

fn has_owner_call_via_one_hop_helper(indexed: &CompactTest<'_>, owner_name: &str) -> bool {
    indexed.helper_owner_call_names.contains(owner_name)
}

fn has_owner_call_via_target_affinity(
    indexed: &CompactTest<'_>,
    owner_name: &str,
    target_tokens: Option<&BTreeSet<String>>,
) -> bool {
    indexed
        .target_affinity_owner_call_names
        .contains(owner_name)
        && target_tokens
            .is_some_and(|tokens| test_assertion_mentions_any_target_token(indexed, tokens))
}

fn has_ambiguous_constructor_field_owner(
    indexed: &CompactTest<'_>,
    seam: &RepoSeam,
    owner_name: &str,
) -> bool {
    seam.kind() == SeamKind::FieldConstruction
        && indexed
            .ambiguous_target_affinity_owner_call_names
            .contains(owner_name)
        && indexed
            .test
            .assertions
            .iter()
            .any(|oracle| field_construction_oracle_matches_seam_field(seam, &oracle.text))
}

/// `owner_fn` is the seam's resolved owner.
fn observed_argument_selection(
    seam: &RepoSeam,
    owner_fn: &FunctionSummary,
) -> ObservedArgumentSelection {
    if seam.kind() != SeamKind::PredicateBoundary {
        return ObservedArgumentSelection::AllArguments;
    }
    let Some((left, right)) = comparison_operands(seam.expression()) else {
        return ObservedArgumentSelection::AllArguments;
    };
    let parameters = function_parameters(owner_fn);
    if let Some(left_operand) = boundary_operand_argument(owner_fn, &parameters, &left) {
        return ObservedArgumentSelection::ArgumentOperands(vec![left_operand]);
    }
    if let Some(right_operand) = boundary_operand_argument(owner_fn, &parameters, &right)
        && left_is_boundary_value(owner_fn, &left, seam.display_line())
    {
        return ObservedArgumentSelection::ArgumentOperands(vec![right_operand]);
    }
    ObservedArgumentSelection::UnresolvedBoundaryOperands
}

/// The typed limit the unresolved boundary-input summary names (#14951).
const BOUNDARY_INPUT_LIMIT: crate::domain::StaticLimitKind =
    crate::domain::StaticLimitKind::ActivationBoundaryInputUnresolved;

/// The activate-stage summary for an unresolved boundary input. It leads with
/// the typed `activation_boundary_input_unresolved` token, so the evidence
/// record and [`TestGripEvidence::names_static_limit`] read the kind the
/// producer chose instead of re-deriving it from the sentence (#14951). The
/// sentence keeps the iterator / closure / local-or-computed sub-case, which
/// the evidence record carries as the repair route.
fn boundary_activation_operands_unresolved_summary(
    seam: &RepoSeam,
    owner_fn: Option<&FunctionSummary>,
) -> String {
    let expression = seam
        .expression()
        .lines()
        .next()
        .unwrap_or(seam.expression());
    let limit = BOUNDARY_INPUT_LIMIT.as_str();
    if boundary_activation_operands_are_iterator_derived(seam, owner_fn) {
        format!(
            "{limit}: Boundary activation operand is iterator-derived for seam `{expression}`; add analyzer support for iterator boundary operand resolution before emitting an actionable repair packet"
        )
    } else if boundary_activation_operands_are_closure_derived(seam, owner_fn) {
        format!(
            "{limit}: Boundary activation operand is closure-derived for seam `{expression}`; add analyzer support for closure boundary operand resolution before emitting an actionable repair packet"
        )
    } else {
        format!(
            "{limit}: Boundary activation operands are local or computed for seam `{expression}`; add analyzer support for local/computed boundary operand resolution before emitting an actionable repair packet"
        )
    }
}

/// #14951: whether [`activate_evidence`] names
/// `activation_boundary_input_unresolved` for a predicate seam whose owner no
/// test calls, so `ripr check` can carry the same typed limit on the diff
/// finding the seam withholds.
///
/// With no owner call there is no observed value, no boundary-equality
/// overlap and no held guard, so the activate stage reduces to this order:
/// an undeclared or ambiguous boundary constant names its own limit, an
/// input-free-but-unfoldable local boundary names this one, an unheld bool
/// guard names its own, and otherwise an operand that binds to no owner
/// argument (or binds only through a projection nothing observed) names this
/// one. The caller supplies the premise (no test calls the owner, at least one
/// related test); `boundary_input_limit_agrees_with_the_seam_for_uncalled_owners`
/// pins this against the full producer.
pub(in crate::analysis) fn boundary_input_unresolved_for_uncalled_owner(
    seam: &RepoSeam,
    index: &RustIndex,
    owner_fn: &FunctionSummary,
) -> bool {
    if owner_fn.name.is_empty() || !requires_concrete_activation_values(seam) {
        return false;
    }
    let constant = boundary_constant_operand(seam, index, owner_fn);
    if constant
        .as_ref()
        .is_some_and(|constant| !constant.lookup.is_declared_once())
    {
        return false;
    }
    let boundary = predicate_boundary_operand(seam, owner_fn);
    if boundary
        .as_ref()
        .is_some_and(PredicateBoundaryOperand::local_unresolved)
    {
        return true;
    }
    if guarded_boundary_unheld(
        seam,
        owner_fn,
        index,
        boundary.as_ref(),
        constant.as_ref(),
        &[],
        false,
    )
    .is_some()
    {
        return false;
    }
    let selection = observed_argument_selection(seam, owner_fn);
    matches!(
        selection,
        ObservedArgumentSelection::UnresolvedBoundaryOperands
    ) || selection.requires_projection()
}

fn boundary_activation_operands_are_iterator_derived(
    seam: &RepoSeam,
    owner_fn: Option<&FunctionSummary>,
) -> bool {
    if seam.kind() != SeamKind::PredicateBoundary {
        return false;
    }
    let Some(owner_fn) = owner_fn else {
        return false;
    };
    let Some((left, right)) = comparison_operands(seam.expression()) else {
        return false;
    };
    boundary_operand_is_iterator_derived(owner_fn, &left)
        || boundary_operand_is_iterator_derived(owner_fn, &right)
}

fn boundary_activation_operands_are_closure_derived(
    seam: &RepoSeam,
    owner_fn: Option<&FunctionSummary>,
) -> bool {
    if seam.kind() != SeamKind::PredicateBoundary {
        return false;
    }
    let Some(owner_fn) = owner_fn else {
        return false;
    };
    let Some((left, right)) = comparison_operands(seam.expression()) else {
        return false;
    };
    boundary_operand_is_closure_derived(owner_fn, &left)
        || boundary_operand_is_closure_derived(owner_fn, &right)
}

fn boundary_operand_is_iterator_derived(owner_fn: &FunctionSummary, operand: &str) -> bool {
    let operand = operand.trim();
    if !is_boundary_operand_identifier(operand) {
        return false;
    }
    owner_fn
        .body
        .lines()
        .any(|line| loop_binds_operand_from_iterator(line, operand))
}

fn boundary_operand_is_closure_derived(owner_fn: &FunctionSummary, operand: &str) -> bool {
    let operand_root = boundary_operand_root_identifier(operand);
    // A numeric literal is never a closure parameter; reading the body for
    // one cost a full scan per arm of a long `else if` chain (#15189).
    if operand_root.is_empty() || local_operand_alias::is_numeric_literal(&operand_root) {
        return false;
    }
    local_operand_alias::body_closure_binds_operand_root(&owner_fn.body, &operand_root, |body| {
        body.lines()
            .any(|line| closure_binds_operand_root(line, &operand_root))
    })
}

fn boundary_operand_root_identifier(operand: &str) -> String {
    let operand = operand.trim().trim_start_matches('&').trim();
    operand
        .chars()
        .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
        .collect()
}

fn closure_binds_operand_root(line: &str, operand_root: &str) -> bool {
    let code = strip_comments_and_strings(line);
    let mut rest = code.as_str();
    while let Some(start) = rest.find('|') {
        let after_start = &rest[start + 1..];
        let Some(end) = after_start.find('|') else {
            return false;
        };
        let params = &after_start[..end];
        if closure_params_contain_operand(params, operand_root) {
            return true;
        }
        rest = &after_start[end + 1..];
    }
    false
}

fn closure_params_contain_operand(params: &str, operand_root: &str) -> bool {
    params
        .split(',')
        .filter_map(|param| {
            param
                .trim()
                .trim_start_matches("mut ")
                .split_once(':')
                .map(|(name, _)| name.trim())
                .or_else(|| Some(param.trim().trim_start_matches("mut ").trim()))
        })
        .any(|param| param == operand_root)
}

fn loop_binds_operand_from_iterator(line: &str, operand: &str) -> bool {
    let Some(for_index) = line.find("for ") else {
        return false;
    };
    let rest = &line[for_index + "for ".len()..];
    let Some((binding, source)) = rest.split_once(" in ") else {
        return false;
    };
    boundary_loop_source_is_iterator(source)
        && loop_binding_contains_boundary_operand(binding, operand)
}

fn boundary_loop_source_is_iterator(source: &str) -> bool {
    let source = source.split('{').next().unwrap_or(source);
    source.contains(".iter()")
        || source.contains(".iter_mut()")
        || source.contains(".into_iter()")
        || source.contains(".enumerate()")
        || source.contains(".keys()")
        || source.contains(".values()")
}

fn loop_binding_contains_boundary_operand(binding: &str, operand: &str) -> bool {
    binding
        .split(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
        .any(|token| token == operand)
}

fn is_boundary_operand_identifier(operand: &str) -> bool {
    let mut chars = operand.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first == '_' || first.is_alphabetic())
        && chars.all(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
}

fn boundary_operand_argument(
    owner_fn: &FunctionSummary,
    parameters: &[String],
    operand: &str,
) -> Option<ObservedArgumentOperand> {
    parameters
        .iter()
        .position(|parameter| parameter == operand)
        .map(|index| ObservedArgumentOperand {
            index,
            projection: None,
        })
        .or_else(|| {
            boundary_local_operand_parameter_index(&owner_fn.body, parameters, operand).map(
                |index| ObservedArgumentOperand {
                    index,
                    projection: None,
                },
            )
        })
        .or_else(|| boundary_parameter_field_projection(parameters, operand))
}

fn boundary_parameter_field_projection(
    parameters: &[String],
    operand: &str,
) -> Option<ObservedArgumentOperand> {
    let operand = operand.trim().trim_start_matches('&').trim();
    for (index, parameter) in parameters.iter().enumerate() {
        let Some(rest) = operand.strip_prefix(parameter) else {
            continue;
        };
        let Some(field) = rest.strip_prefix('.') else {
            continue;
        };
        if is_boundary_operand_identifier(field) {
            return Some(ObservedArgumentOperand {
                index,
                projection: Some(field.to_string()),
            });
        }
    }
    None
}

fn projected_argument_expression(arg: &str, projection: Option<&str>) -> String {
    let arg = arg.trim();
    let Some(field) = projection else {
        return arg.to_string();
    };
    if is_boundary_operand_identifier(arg) {
        format!("{arg}.{field}")
    } else if let Some(borrowed) = arg.strip_prefix('&').map(str::trim)
        && is_boundary_operand_identifier(borrowed)
    {
        format!("&{borrowed}.{field}")
    } else {
        arg.to_string()
    }
}

/// The seam's owner function and its argument selection, resolved once
/// per seam so per-test ranking and activation do not re-derive them.
pub(super) struct SeamOwnerActivation<'index> {
    owner_fn: &'index FunctionSummary,
    selection: ObservedArgumentSelection,
}

pub(super) fn seam_owner_activation<'index>(
    seam: &RepoSeam,
    context: &CompactGripContext<'index>,
) -> Option<SeamOwnerActivation<'index>> {
    let owner_fn = context.owner_function(seam.file(), seam.display_line())?;
    if owner_fn.name.is_empty() {
        return None;
    }
    Some(SeamOwnerActivation {
        owner_fn,
        selection: observed_argument_selection(seam, owner_fn),
    })
}

fn activation_overlap_score(
    seam: &RepoSeam,
    context: &CompactGripContext<'_>,
    indexed: &CompactTest<'_>,
    owner: Option<&SeamOwnerActivation<'_>>,
) -> usize {
    let Some(owner) = owner else {
        return 0;
    };
    let owner_fn = owner.owner_fn;

    let mut score = boundary_equality_overlap_score(seam, indexed, context, owner_fn);
    let required_text = required_discriminator_text(seam);
    score += observed_value_facts_for_test(seam, indexed, context, owner_fn, &owner.selection)
        .iter()
        .filter(|fact| observed_value_matches_required_discriminator(&fact.value, required_text))
        .count();
    score
}

fn observed_value_matches_required_discriminator(value: &str, required_text: &str) -> bool {
    let value = value.trim();
    let required_text = required_text.trim();
    !value.is_empty()
        && !required_text.is_empty()
        && (value == required_text
            || value.contains(required_text)
            || required_text.contains(value))
}

fn boundary_equality_overlap_score(
    seam: &RepoSeam,
    indexed: &CompactTest<'_>,
    context: &CompactGripContext<'_>,
    owner_fn: &FunctionSummary,
) -> usize {
    if seam.kind() != SeamKind::PredicateBoundary {
        return 0;
    }
    let Some((left, right)) = comparison_operands(seam.expression()) else {
        return 0;
    };
    let parameters = function_parameters(owner_fn);
    let Some(left_operand) = boundary_operand_argument(owner_fn, &parameters, &left) else {
        return 0;
    };
    let Some(right_operand) = boundary_operand_argument(owner_fn, &parameters, &right) else {
        return 0;
    };

    let mut score = 0;
    let unheard = unheard_lines(indexed.test, context);
    for call in indexed.test.body_calls() {
        if unheard.contains(&call.line) {
            continue;
        }
        let is_alias = call.name != owner_fn.name;
        // The alias names a free function; an associated owner's boundary
        // can only be closed by its own calls (#14508 review).
        if is_alias && owner_fn.impl_context != FunctionImplContext::Free {
            continue;
        }
        if is_alias && !context.is_direct_owner_alias(indexed, &owner_fn.name, &owner_fn.file, call)
        {
            continue;
        }
        // A same-named free function, called bare or through a module path,
        // is not the associated owner; its equal arguments say nothing about
        // the owner's boundary (#20678).
        if !is_alias
            && owner_fn.impl_context != FunctionImplContext::Free
            && super::classify::call_text_only_calls_free_function(&call.text, &owner_fn.name)
        {
            continue;
        }
        let call_name = if is_alias {
            call.name.as_str()
        } else {
            owner_fn.name.as_str()
        };
        let Some(args) = (if is_alias {
            // Same free-call authority as the observed-value loop: a
            // qualified `Rival::dt(..)` is not the aliased free function
            // (#14508 review).
            free_function_call_text(&call.text, call_name)
                .and_then(|text| call_arguments(text, call_name))
        } else {
            owner_call_text(&call.text, owner_fn).and_then(|text| call_arguments(text, call_name))
        }) else {
            continue;
        };
        let Some(left_arg) = args.get(left_operand.index) else {
            continue;
        };
        let Some(right_arg) = args.get(right_operand.index) else {
            continue;
        };
        let left_arg = projected_argument_expression(left_arg, left_operand.projection.as_deref());
        let right_arg =
            projected_argument_expression(right_arg, right_operand.projection.as_deref());
        // Preserve the pre-existing identical-text equality route for
        // ordinary nonfree owners after owner_call_text. This does not grant
        // them the new suffixed-value reader: different text still needs the
        // free-owner authority below, as does every free-owner shortcut.
        let existing_nonfree_equality = owner_fn.impl_context != FunctionImplContext::Free
            && left_arg.trim() == right_arg.trim();
        // Guard the free-owner identical-text shortcut too: two equal typed
        // arguments to a shadowed function are not the owner's boundary.
        if [&left_arg, &right_arg]
            .into_iter()
            .any(|argument| suffixed_decimal_integer_value(argument).is_some())
            && !existing_nonfree_equality
            && !super::classify::bound_free_owner_calls(
                context.index,
                owner_fn,
                indexed.test,
                &call.text,
                context.pin_syntax(),
            )
        {
            continue;
        }
        if arguments_overlap_at_boundary(seam, indexed, context.index, left_arg, right_arg, call) {
            score += 1;
        }
    }
    score
}

fn arguments_overlap_at_boundary(
    seam: &RepoSeam,
    indexed: &CompactTest<'_>,
    index: &RustIndex,
    left_arg: String,
    right_arg: String,
    call: &CallFact,
) -> bool {
    if left_arg.trim() == right_arg.trim() && !left_arg.trim().is_empty() {
        return true;
    }
    let left_values = resolved_argument_values(seam, indexed, index, &left_arg, call);
    let right_values = resolved_argument_values(seam, indexed, index, &right_arg, call);
    left_values.iter().any(|left| {
        let left = comparable_value(left);
        right_values
            .iter()
            .any(|right| left == comparable_value(right))
    })
}

fn resolved_argument_values(
    seam: &RepoSeam,
    indexed: &CompactTest<'_>,
    index: &RustIndex,
    arg: &str,
    call: &CallFact,
) -> Vec<String> {
    let values = scalar_values(arg);
    if !values.is_empty() {
        return values;
    }
    let value_facts = indexed.value_facts(index);
    let env = super::value_resolution::ValueEnv::new(seam, value_facts);
    env.resolve_at_call(arg, call.line, &call.name, &call.text)
        .into_iter()
        .map(|(value, _context)| value)
        .collect()
}

fn compact_activate_evidence(
    seam: &RepoSeam,
    related: &[&CompactTest<'_>],
    context: &CompactGripContext<'_>,
    owner_fn: Option<&FunctionSummary>,
) -> (StageEvidence, Vec<MissingDiscriminatorFact>) {
    if seam.kind() == SeamKind::PredicateBoundary || seam.kind() == SeamKind::FieldConstruction {
        let (stage, _observed, missing) = activate_evidence(seam, related, context, owner_fn);
        return (stage, missing);
    }

    let owner_name = owner_fn.map(|f| f.name.as_str()).unwrap_or("");
    // Same contradiction gate as the full path (#7007 review): a related
    // test whose equality assertion statically contradicts the owner's fold
    // contributes no activation credit here either, so the compact evidence
    // cannot disagree with the full evidence on whose call counts.
    // Same contradiction gate as the full path (#7007 review): a related
    // test whose equality assertion statically contradicts the owner's fold
    // contributes no activation credit here either, so the compact evidence
    // cannot disagree with the full evidence on whose call counts.
    let activation_credited: Vec<&CompactTest<'_>> = related
        .iter()
        .copied()
        .filter(|indexed| !test_has_contradicted_assertion(indexed.test, owner_fn, context.index))
        .filter(|indexed| !only_unheard_assertions(indexed.test, context))
        .collect();
    let target_affinity_tokens =
        (!requires_concrete_activation_values(seam)).then(|| assertion_target_tokens(seam));
    // A free owner is called only by a bare or module-qualified spelling:
    // `ByteSize::kb(100)` activates the associated `kb`, not the free one
    // beside it (#6713). The helper and target-affinity arms read the
    // free-spelling projections for a free owner, so a helper calling only
    // `Type::name(..)` cannot activate the free `name` (#6713 review).
    let free_owner = owner_fn.is_some_and(|owner| owner.impl_context == FunctionImplContext::Free);
    let direct_owner_call = !owner_name.is_empty()
        && activation_credited.iter().any(|indexed| {
            if free_owner {
                (indexed.call_names.contains(owner_name)
                    && test_calls_free_function(indexed.test, owner_name))
                    || indexed
                        .free_spelling_helper_owner_call_names
                        .contains(owner_name)
                    || (indexed
                        .free_spelling_target_affinity_owner_call_names
                        .contains(owner_name)
                        && has_owner_call_via_target_affinity(
                            indexed,
                            owner_name,
                            target_affinity_tokens.as_ref(),
                        ))
            } else {
                indexed.call_names.contains(owner_name)
                    || indexed.helper_owner_call_names.contains(owner_name)
                    || has_owner_call_via_target_affinity(
                        indexed,
                        owner_name,
                        target_affinity_tokens.as_ref(),
                    )
            }
        });
    let ambiguous_constructor_field_owner = !owner_name.is_empty()
        && related
            .iter()
            .any(|indexed| has_ambiguous_constructor_field_owner(indexed, seam, owner_name));
    let state = if related.is_empty() {
        StageState::No
    } else if ambiguous_constructor_field_owner {
        StageState::Unknown
    } else if direct_owner_call {
        StageState::Yes
    } else {
        StageState::Unknown
    };
    let summary = if ambiguous_constructor_field_owner {
        format!(
            "constructor_field_owner_ambiguous: exact field observer found, but same-crate caller linkage to owner `{owner_name}` is ambiguous"
        )
    } else {
        format!(
            "Compact activation evidence for seam `{}` is `{}`",
            seam.expression()
                .lines()
                .next()
                .unwrap_or(seam.expression()),
            state.as_str()
        )
    };
    let stage = StageEvidence::new(
        state.clone(),
        if direct_owner_call && !ambiguous_constructor_field_owner {
            Confidence::Medium
        } else {
            Confidence::Low
        },
        summary,
    );
    (stage, Vec::new())
}

/// The concrete drafted boundary call (agent-efficiency study tweak #4):
/// when the boundary operand's observed values pin ONE equality-boundary
/// input from the related tests' own owner-call rows and the owner's branch
/// value folds there, the fact carries the paste-ready arguments and the
/// folded expected value. `expected: None` keeps the `/* expected */`
/// placeholder while the concrete input side still emits. The draft is a
/// static model of the current behavior; ripr has not run or verified it.
fn attach_drafted_boundary_assertion(
    seam: &RepoSeam,
    owner_fn: Option<&FunctionSummary>,
    boundary: Option<&PredicateBoundaryOperand>,
    activation_credited: &[&CompactTest<'_>],
    missing: &mut [MissingDiscriminatorFact],
) {
    let Some(owner_fn) = owner_fn else {
        return;
    };
    let Some(boundary) = boundary else {
        return;
    };
    let Some(fact) = missing.first_mut() else {
        return;
    };
    let call_rows: Vec<Vec<String>> = activation_credited
        .iter()
        .flat_map(|indexed| {
            indexed
                .test
                .calls
                .iter()
                .filter(|call| call.name == owner_fn.name)
                .filter_map(|call| {
                    owner_call_text(&call.text, owner_fn)
                        .and_then(|text| call_arguments(text, &owner_fn.name))
                })
        })
        .collect();
    let drafted = super::classify::drafted_boundary::drafted_boundary_assertion(
        owner_fn,
        &boundary.tested,
        &boundary.token,
        seam.expression(),
        seam.display_line(),
        &call_rows,
    );
    if let Some(drafted) = drafted {
        fact.drafted_boundary = Some(drafted);
    }
}

fn missing_discriminators_for(
    seam: &RepoSeam,
    observed: &[ValueFact],
    boundary_activation_operands_unresolved: bool,
    boundary_equality_observed: bool,
    boundary_constant: Option<&BoundaryConstantOperand>,
    boundary: Option<&PredicateBoundaryOperand>,
) -> Vec<MissingDiscriminatorFact> {
    match seam.kind() {
        SeamKind::PredicateBoundary => {
            if boundary_activation_operands_unresolved || boundary_equality_observed {
                return Vec::new();
            }
            // Without a value model we cannot prove the boundary value is
            // tested. Every comparison operator (strict or not) flips
            // against its neighbour only at the equality boundary, so
            // surface it unless an observed value names it (#4214).
            let boundary_token = boundary.map_or_else(
                || boundary_rhs_token(seam.expression()),
                |boundary| boundary.token.clone(),
            );
            if boundary_token.is_empty() {
                return Vec::new();
            }
            let any_observed = !observed.is_empty();
            if !any_observed {
                return vec![MissingDiscriminatorFact {
                    value: format!("{boundary_token} (boundary value)"),
                    reason: "no observed activation values for boundary predicate".to_string(),
                    flow_sink: None,
                    shape: DiscriminatorShape::Other,
                    drafted_boundary: None,
                }];
            }
            // We do not yet know the literal value of `boundary_token`,
            // so we can only flag that the equality boundary is not
            // explicitly named in the observed value set.
            //
            // Use whole-value equality rather than `contains` to avoid
            // false matches like `boundary_token = "10"` matching observed
            // value `"100"`. Compare through `comparable_value` so digit
            // separators do not matter (`1_000` names `1000`).
            // A local boundary (`let limit = 100;`) is matched by its
            // input-free value, the same value `check` evaluates (#4228).
            let local_value = boundary.and_then(PredicateBoundaryOperand::local_value);
            let boundary_value = comparable_value(local_value.unwrap_or(&boundary_token));
            let equality_seen = observed
                .iter()
                .any(|v| comparable_value(&v.value) == boundary_value);
            if equality_seen {
                Vec::new()
            } else {
                let reason = match boundary_constant {
                    _ if let Some(value) = local_value => format!(
                        "observed values do not include the equality-boundary case for this predicate ({boundary_token} = {value})"
                    ),
                    Some(constant) if let Some(value) = constant.lookup.value() => format!(
                        "observed values do not include the equality-boundary case for this predicate ({boundary_token} = {value})"
                    ),
                    Some(constant) => format!(
                        "observed values do not include the equality-boundary case for this predicate; ripr cannot see the value of constant {boundary_token} statically ({}), so pass {boundary_token} itself as the boundary input",
                        constant.lookup.limitation()
                    ),
                    None => {
                        "observed values do not include the equality-boundary case for this predicate"
                            .to_string()
                    }
                };
                vec![MissingDiscriminatorFact {
                    value: format!("{boundary_token} (equality boundary)"),
                    reason,
                    flow_sink: None,
                    shape: DiscriminatorShape::Other,
                    drafted_boundary: None,
                }]
            }
        }
        SeamKind::ErrorVariant => Vec::new(),
        SeamKind::ReturnValue
        | SeamKind::FieldConstruction
        | SeamKind::SideEffect
        | SeamKind::MatchArm
        | SeamKind::CallPresence => Vec::new(),
    }
}

/// A predicate-boundary seam's constant operand: the right-hand operand
/// names a constant (per the shared lookup in `value_resolution`) while the
/// left-hand operand is an owner parameter (or a projection of one).
struct BoundaryConstantOperand {
    name: String,
    lookup: super::value_resolution::NamedConstant,
    argument_index: usize,
}

fn boundary_constant_operand(
    seam: &RepoSeam,
    index: &RustIndex,
    owner_fn: &FunctionSummary,
) -> Option<BoundaryConstantOperand> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return None;
    }
    let (left, right) = comparison_operands(seam.expression())?;
    let parameters = function_parameters(owner_fn);
    let (tested, bound) = if boundary_operand_argument(owner_fn, &parameters, &left).is_some() {
        (&left, &right)
    } else {
        (&right, &left)
    };
    let name = super::value_resolution::constant_operand_name(bound)?;
    if boundary_operand_argument(owner_fn, &parameters, bound).is_some() {
        return None;
    }
    let argument = boundary_operand_argument(owner_fn, &parameters, tested)?;
    let lookup = index.files().get(&owner_fn.file).map_or(
        super::value_resolution::NamedConstant::Undeclared,
        |facts| {
            super::value_resolution::owner_scoped_constant(
                &owner_fn.file,
                &facts.source,
                name,
                owner_fn.start_line,
                super::value_resolution::ConstantSpelling::of(name, bound),
            )
        },
    );
    Some(BoundaryConstantOperand {
        name: name.to_string(),
        lookup,
        argument_index: argument.index,
    })
}

/// #13037: for a predicate seam whose source line guards the comparison
/// with bare bool parameters, the guards (`` `express = false` ``) when no
/// related test call sits on the boundary value while holding every guard
/// as a literal; `None` when the line has no such guards or a call holds
/// them. A guard the owner may rebind, or a compared side that is not a
/// plain parameter, counts as unheld: ripr cannot tell which rows reach the
/// boundary.
fn guarded_boundary_unheld(
    seam: &RepoSeam,
    owner_fn: &FunctionSummary,
    index: &RustIndex,
    boundary: Option<&PredicateBoundaryOperand>,
    constant: Option<&BoundaryConstantOperand>,
    tests: &[&CompactTest<'_>],
    boundary_row_credited: bool,
) -> Option<String> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return None;
    }
    let line = seam.display_line();
    let source = index.files().get(&owner_fn.file)?;
    let line_text = source.data().source.lines().nth(line.checked_sub(1)?)?;
    let Some((guards, rebound)) =
        predicate_line_bool_guards(line_text, seam.expression(), owner_fn, line)
    else {
        // #20231: a comparison joined by `||` to bool parameters is on its
        // boundary only for a call that makes every other operand false.
        // Read under the same whole-workspace conditions as `check`, and
        // like it only in place of a boundary row of the related tests: a
        // suite with no such row keeps its missing boundary value,
        // whatever a comment, a string, a helper the rows do not read,
        // production code or another crate's same-named function passes.
        if !boundary_row_credited {
            return None;
        }
        let related_arguments = |at: usize| {
            let spells_plain = |arguments: &[String]| {
                arguments.iter().all(|argument| {
                    argument
                        .chars()
                        .all(|ch| ch.is_alphanumeric() || ch == '_' || ch.is_whitespace())
                })
            };
            let is_literal = |text: &str| {
                let text = text.trim();
                matches!(text, "true" | "false")
                    || (text.starts_with(|ch: char| ch.is_ascii_digit())
                        && text.chars().all(|ch| ch.is_ascii_digit() || ch == '_'))
            };
            tests
                .iter()
                .flat_map(|indexed| indexed.test.calls.iter().map(move |call| (indexed, call)))
                .filter_map(|(indexed, call)| {
                    // The same identity the `&&` reading below asks for.
                    if call.name != owner_fn.name
                        || !super::classify::qualified_owner_calls_resolve(
                            index,
                            owner_fn,
                            indexed.test,
                            &call.text,
                            call.line,
                        )
                    {
                        return None;
                    }
                    let code = crate::analysis::extract::mask_comments_and_strings(&call.text);
                    let arguments =
                        call_arguments(owner_call_text(&code, owner_fn)?, &owner_fn.name)?;
                    if !spells_plain(&arguments) {
                        return arguments.get(at).cloned();
                    }
                    let arguments =
                        with_let_bound_values(indexed.test.body.as_str(), arguments, &is_literal);
                    arguments.get(at).cloned()
                })
                .collect::<Vec<_>>()
        };
        return super::classify::seam_boundary_no_call_decides(
            line_text,
            seam.expression(),
            line,
            owner_fn,
            index,
            &related_arguments,
        );
    };
    let describe = guards
        .iter()
        .map(|(guard, value)| format!("`{guard} = {value}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    // The whole signature, as the guards were read: a rustfmt-wrapped
    // parameter list must still place each argument.
    let parameters = whole_signature_parameters(owner_fn);
    let (Some(boundary), false) = (boundary, rebound) else {
        return Some(describe);
    };
    let position = |name: &str| parameters.iter().position(|parameter| parameter == name);
    let Some(tested_at) = position(&boundary.tested) else {
        return Some(describe);
    };
    let value = boundary
        .local_value()
        .or_else(|| constant.and_then(|constant| constant.lookup.value()))
        .unwrap_or(&boundary.token);
    // A rebound compared parameter, or an earlier branch or return, means a
    // call's boundary argument may never reach this comparison as passed.
    let compared = parameters.get(tested_at).map(String::as_str).unwrap_or("");
    if !super::classify::guarded_boundary_row_reaches(
        owner_fn,
        Some(&source.data().source),
        compared,
        line,
    ) {
        return Some(describe);
    }
    let held = tests.iter().any(|indexed| {
        indexed.test.calls.iter().any(|call| {
            // A qualified call must name this owner, as the activation
            // reader requires (`rival::gate(..)` is another function).
            let Some(expr) = (call.name == owner_fn.name
                && super::classify::qualified_owner_calls_resolve(
                    index,
                    owner_fn,
                    indexed.test,
                    &call.text,
                    call.line,
                ))
            .then(|| owner_call_text(&call.text, owner_fn))
            .flatten()
            .and_then(|text| single_owner_call(text, &owner_fn.name)) else {
                return false;
            };
            call_arguments(expr, &owner_fn.name).is_some_and(|arguments| {
                let guards_hold = guards.iter().all(|(guard, required)| {
                    parameters
                        .iter()
                        .position(|parameter| parameter == guard)
                        .and_then(|at| arguments.get(at))
                        .is_some_and(|argument| {
                            let wanted = if *required { "true" } else { "false" };
                            // A literal, or an immutable local
                            // (`let express = false;`) resolved per
                            // call as `check` resolves its rows.
                            argument.trim() == wanted
                                || stable_local_values(seam, indexed, index, argument.trim(), call)
                                    .iter()
                                    .any(|resolved| resolved == wanted)
                        })
                });
                let on_boundary = arguments.get(tested_at).is_some_and(|argument| {
                    comparable_value(argument) == comparable_value(value)
                                // An immutable local (`let cents = 5000;`)
                                // resolved per call, as the activation reader
                                // resolves it.
                                || stable_local_values(
                                    seam,
                                    indexed,
                                    index,
                                    argument.trim(),
                                    call,
                                )
                                .iter()
                                .any(|resolved| {
                                    comparable_value(resolved) == comparable_value(value)
                                })
                                || constant.is_some_and(|constant| {
                                    super::value_resolution::argument_names_constant(
                                        argument,
                                        &constant.name,
                                    )
                                })
                });
                guards_hold && on_boundary && guarded_call_is_asserted(indexed.test, call, expr)
            })
        })
    });
    if held {
        return None;
    }
    let mut saw_guard_holding = false;
    let mut all_guard_holding_resolved_away = true;
    for indexed in tests {
        let guard_literals = |argument: &str, call: &CallFact| {
            let trimmed = argument.trim();
            let mut literals = Vec::new();
            if matches!(trimmed, "true" | "false") {
                literals.push(trimmed.to_string());
            }
            literals.extend(
                stable_local_values(seam, indexed, index, trimmed, call)
                    .into_iter()
                    .filter(|resolved| resolved == "true" || resolved == "false"),
            );
            literals
        };
        let guard_holds = |argument: &str, required: bool, call: &CallFact| {
            let wanted = if required { "true" } else { "false" };
            guard_literals(argument, call)
                .iter()
                .any(|resolved| resolved == wanted)
        };
        let guard_provably_fails = |argument: &str, required: bool, call: &CallFact| {
            let wanted = if required { "false" } else { "true" };
            guard_literals(argument, call)
                .iter()
                .any(|resolved| resolved == wanted)
        };
        for call in &indexed.test.calls {
            let Some(text) = (call.name == owner_fn.name
                && super::classify::qualified_owner_calls_resolve(
                    index,
                    owner_fn,
                    indexed.test,
                    &call.text,
                    call.line,
                ))
            .then(|| owner_call_text(&call.text, owner_fn))
            .flatten() else {
                continue;
            };
            // The call names this owner, but which arguments it passes is not
            // read (two owner calls share the line). It may sit on the
            // boundary, so the boundary stays unresolved.
            let Some(arguments) = single_owner_call(text, &owner_fn.name)
                .and_then(|expr| call_arguments(expr, &owner_fn.name))
            else {
                all_guard_holding_resolved_away = false;
                break;
            };
            let guards_hold = guards.iter().all(|(guard, required)| {
                parameters
                    .iter()
                    .position(|parameter| parameter == guard)
                    .and_then(|at| arguments.get(at))
                    .is_some_and(|argument| guard_holds(argument, *required, call))
            });
            if !guards_hold {
                let provably_fails = guards.iter().any(|(guard, required)| {
                    parameters
                        .iter()
                        .position(|parameter| parameter == guard)
                        .and_then(|at| arguments.get(at))
                        .is_some_and(|argument| guard_provably_fails(argument, *required, call))
                });
                if !provably_fails {
                    all_guard_holding_resolved_away = false;
                }
                continue;
            }
            saw_guard_holding = true;
            let Some(argument) = arguments.get(tested_at) else {
                all_guard_holding_resolved_away = false;
                break;
            };
            let values: Vec<String> = if super::classify::guarded_boundary_argument_resolved(
                owner_fn,
                compared,
                &boundary.token,
                index,
                argument.trim(),
            ) {
                vec![argument.trim().to_string()]
            } else {
                stable_local_values(seam, indexed, index, argument.trim(), call)
            };
            if values.is_empty()
                || !values.iter().all(|resolved| {
                    super::classify::guarded_boundary_argument_resolved(
                        owner_fn,
                        compared,
                        &boundary.token,
                        index,
                        resolved,
                    ) && !super::classify::guarded_boundary_argument_on_boundary(
                        owner_fn,
                        &boundary.token,
                        value,
                        index,
                        resolved,
                    )
                })
            {
                all_guard_holding_resolved_away = false;
                break;
            }
        }
        if !all_guard_holding_resolved_away {
            break;
        }
    }
    if saw_guard_holding && all_guard_holding_resolved_away {
        let on_boundary_without_guard = tests.iter().any(|indexed| {
            indexed.test.calls.iter().any(|call| {
                let Some(expr) = (call.name == owner_fn.name
                    && super::classify::qualified_owner_calls_resolve(
                        index,
                        owner_fn,
                        indexed.test,
                        &call.text,
                        call.line,
                    ))
                .then(|| owner_call_text(&call.text, owner_fn))
                .flatten()
                .and_then(|text| single_owner_call(text, &owner_fn.name)) else {
                    return false;
                };
                let Some(arguments) = call_arguments(expr, &owner_fn.name) else {
                    return false;
                };
                let guard_literals_for = |argument: &str| {
                    let trimmed = argument.trim();
                    let mut literals = Vec::new();
                    if matches!(trimmed, "true" | "false") {
                        literals.push(trimmed.to_string());
                    }
                    literals.extend(
                        stable_local_values(seam, indexed, index, trimmed, call)
                            .into_iter()
                            .filter(|resolved| resolved == "true" || resolved == "false"),
                    );
                    literals
                };
                let guards_hold = guards.iter().all(|(guard, required)| {
                    let wanted = if *required { "true" } else { "false" };
                    parameters
                        .iter()
                        .position(|parameter| parameter == guard)
                        .and_then(|at| arguments.get(at))
                        .is_some_and(|argument| {
                            guard_literals_for(argument)
                                .iter()
                                .any(|resolved| resolved == wanted)
                        })
                });
                if guards_hold {
                    return false;
                }
                arguments.get(tested_at).is_some_and(|argument| {
                    super::classify::guarded_boundary_argument_on_boundary(
                        owner_fn,
                        &boundary.token,
                        value,
                        index,
                        argument.trim(),
                    ) || stable_local_values(seam, indexed, index, argument.trim(), call)
                        .iter()
                        .any(|resolved| {
                            super::classify::guarded_boundary_argument_on_boundary(
                                owner_fn,
                                &boundary.token,
                                value,
                                index,
                                resolved,
                            )
                        })
                        || constant.is_some_and(|constant| {
                            super::value_resolution::argument_names_constant(
                                argument,
                                &constant.name,
                            )
                        })
                })
            })
        });
        if !on_boundary_without_guard {
            return None;
        }
    }
    Some(describe)
}

/// The one owner call a test line holds, as `name(args)`. A line with two
/// owner calls is declined: its call facts share the line text, so which
/// call a fact's arguments belong to is not known.
fn single_owner_call<'t>(line: &'t str, name: &str) -> Option<&'t str> {
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let mut opens = line.match_indices(name).filter(|(at, _)| {
        line[..*at]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_ident(ch))
            && line[at + name.len()..].starts_with('(')
    });
    let (Some((start, _)), None) = (opens.next(), opens.next()) else {
        return None;
    };
    let open = start + name.len();
    let mut depth = 0i32;
    for (offset, ch) in line[open..].char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&line[start..=open + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the guard-holding boundary call `expr` (on `call`'s line) is
/// itself the one a discriminating assertion observes, as `check` pairs it:
/// the call sits in that assertion's compared operands, or the line is
/// exactly `let r = expr;` with `r` stable and a later assertion's operands
/// name `r`. A separate unasserted call (`let _ = f(5000, false);
/// assert_eq!(f(5000, true), ..)`) reaches the boundary but nothing
/// observes it there.
fn guarded_call_is_asserted(test: &TestSummary, call: &CallFact, expr: &str) -> bool {
    // Only an assertion's compared operands observe a value: a message
    // argument (`assert_eq!(a, b, "{free}")`) observes nothing.
    let observed_operands = || {
        test.assertions
            .iter()
            .filter(|assertion| super::classify::assertion_is_discriminating(assertion))
            .filter_map(|assertion| {
                assertion_operands(&assertion.text).map(|operands| (assertion, operands))
            })
    };
    let inside = observed_operands().any(|(assertion, operands)| {
        let last = assertion.line + assertion.text.lines().count().saturating_sub(1);
        // The call is a whole compared operand (behind at most a path or
        // a receiver), not buried in an expression that may discard its
        // result (`f(..) * 0`, `min(f(..), 0)`).
        (assertion.line..=last).contains(&call.line)
            && operands
                .iter()
                .any(|operand| path_or_receiver_only(unparenthesized(operand), expr))
    });
    if inside {
        return true;
    }
    let body = test.body.as_str();
    let Some(statement) = call
        .line
        .checked_sub(test.start_line)
        .and_then(|offset| body.lines().nth(offset))
        .map(str::trim)
        .and_then(|line| line.strip_suffix(';'))
    else {
        return false;
    };
    let Some((binding, initializer)) = statement
        .strip_prefix("let ")
        .and_then(|rest| rest.split_once('='))
        .map(|(name, initializer)| {
            (
                name.split(':').next().unwrap_or("").trim(),
                initializer.trim(),
            )
        })
    else {
        return false;
    };
    // The whole initializer is this call, behind at most a path or a
    // receiver (`calc.shipping_cost(..)`), never an expression around it.
    if !path_or_receiver_only(initializer, expr) || !binding_is_stable(body, binding) {
        return false;
    }
    // The binding is a whole compared operand (comments and strings
    // masked), never inside an expression that may discard it (`free * 0`).
    observed_operands().any(|(assertion, operands)| {
        assertion.line > call.line
            && operands.iter().any(|operand| {
                unparenthesized(&crate::analysis::language::mask_rust_comments_and_strings(
                    operand,
                )) == binding
            })
    })
}

/// `text` trimmed, without parentheses that wrap all of it (`((free))` is
/// `free`); `(a) + (b)` keeps its parentheses, since they wrap only parts.
fn unparenthesized(text: &str) -> &str {
    let mut text = text.trim();
    while let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let mut depth = 0usize;
        let wraps_all = inner.chars().all(|ch| {
            match ch {
                '(' => depth += 1,
                ')' => match depth.checked_sub(1) {
                    Some(next) => depth = next,
                    None => return false,
                },
                _ => {}
            }
            true
        });
        if !wraps_all || depth != 0 {
            break;
        }
        text = inner.trim();
    }
    text
}

/// Whether `text` is exactly the call `expr`, behind at most a path or a
/// receiver (`calc.shipping_cost(..)`, `crate::shipping_cost(..)`).
fn path_or_receiver_only(text: &str, expr: &str) -> bool {
    text.strip_suffix(expr).is_some_and(|prefix| {
        prefix
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':' || ch == '.')
    })
}

/// The compared operands of an assertion macro: the first two arguments of
/// an equality assertion, the first of `assert!`. Any other macro shape is
/// not read.
fn assertion_operands(text: &str) -> Option<Vec<String>> {
    let open = text.find("!(")?;
    let name = text[..open]
        .rsplit(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .next()?;
    let operands = match name {
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => 2,
        "assert" | "debug_assert" => 1,
        _ => return None,
    };
    let inner = text[open + 2..].trim_end().trim_end_matches(';').trim_end();
    let inner = inner.strip_suffix(')')?;
    let arguments = split_top_level_commas(inner);
    (arguments.len() >= operands).then(|| arguments[..operands].to_vec())
}

fn ident_occurrences<'t>(text: &'t str, name: &'t str) -> impl Iterator<Item = usize> + 't {
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    text.match_indices(name).filter_map(move |(at, _)| {
        let before = text[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_ident(ch));
        let after = text[at + name.len()..]
            .chars()
            .next()
            .is_none_or(|ch| !is_ident(ch));
        (before && after).then_some(at)
    })
}

/// `resolved_argument_values` for the guarded-boundary gate, declined for a
/// local that is not [`binding_is_stable`]: the resolver reads the
/// initializer, and a reassigned or shadowed guard or boundary must never
/// be credited from it.
fn stable_local_values(
    seam: &RepoSeam,
    indexed: &CompactTest<'_>,
    index: &RustIndex,
    argument: &str,
    call: &CallFact,
) -> Vec<String> {
    let identifier = !argument.is_empty()
        && argument
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    if identifier && !binding_is_stable(indexed.test.body.as_str(), argument) {
        return Vec::new();
    }
    resolved_argument_values(seam, indexed, index, argument, call)
}

/// Whether `name` is bound exactly once in `body` (`let name = ..`, never
/// `mut`) and every other mention is a plain read: no second binding site
/// (`let`, `for`, `if let`, `match` arm, closure parameter), no `&mut`
/// borrow, no assignment, no field or format-string use. Text-level and
/// deliberately over-cautious: anything unclear is unstable.
fn binding_is_stable(body: &str, name: &str) -> bool {
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
    {
        return false;
    }
    let mut bindings = 0usize;
    for at in ident_occurrences(body, name) {
        let line_start = body[..at].rfind('\n').map_or(0, |newline| newline + 1);
        let line_end = body[at..]
            .find('\n')
            .map_or(body.len(), |newline| at + newline);
        let line = &body[line_start..line_end];
        let prefix = body[..at].trim_end();
        let rest = body[at + name.len()..].trim_start();
        if prefix.ends_with("let") {
            bindings += 1;
            if !rest.starts_with('=') && !rest.starts_with(':') {
                return false;
            }
            continue;
        }
        let assigns = ["+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>="]
            .iter()
            .any(|op| rest.starts_with(op))
            || (rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>"));
        // A second binding site: the name inside a `let` pattern (across
        // lines, `let (` / `r,` / `) = ..`), a `for` pattern, a match-arm
        // pattern, or a closure's parameters. A read on a `let` line's
        // right-hand side (`let free = f(express);`) is not one.
        let column = at - line_start;
        let in_span = |open: &str, close: &str| {
            line.match_indices(open).any(|(start, _)| {
                let from = start + open.len();
                line[from..]
                    .find(close)
                    .is_some_and(|end| (from..from + end).contains(&column))
            })
        };
        let arm_pattern = line.find("=>").is_some_and(|arrow| column < arrow);
        // A typed name outside its `let` (`fn check(r: u32)`) is a
        // parameter binding.
        let typed = rest.starts_with(':') && !rest.starts_with("::");
        let rebinds = in_let_pattern(body, at)
            || in_span("for ", " in ")
            || arm_pattern
            || typed
            || line.contains('|')
            || line.contains("fn ");
        let odd_prefix = ["mut", "|", ".", "{", "&mut"]
            .iter()
            .any(|marker| prefix.ends_with(marker));
        if assigns || rebinds || odd_prefix {
            return false;
        }
    }
    bindings == 1
}

/// Whether byte `at` of `body` sits in a `let` pattern: after a `let`
/// keyword and before that statement's binding `=`, across lines.
fn in_let_pattern(body: &str, at: usize) -> bool {
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    body.match_indices("let").any(|(start, _)| {
        let keyword = body[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_ident(ch))
            && body[start + 3..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace);
        if !keyword || start >= at {
            return false;
        }
        let from = start + 3;
        let bytes = body.as_bytes();
        let binding_eq = (from..body.len()).find(|&index| {
            bytes[index] == b'='
                && !matches!(bytes.get(index + 1), Some(b'=' | b'>'))
                && !matches!(
                    index.checked_sub(1).and_then(|before| bytes.get(before)),
                    Some(b'=' | b'<' | b'>' | b'!')
                )
        });
        binding_eq.is_none_or(|end| (from..end).contains(&at))
    })
}

/// A direct owner call whose compared argument names the boundary
/// constant itself (`discounted_total(DISCOUNT_THRESHOLD)`), in a test whose
/// own file does not declare a constant of the same name.
fn test_passes_boundary_constant(
    indexed: &CompactTest<'_>,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
    constant: &BoundaryConstantOperand,
) -> bool {
    let Some(owner_fn) = owner_fn else {
        return false;
    };
    let owner_name = owner_fn.name.as_str();
    if super::value_resolution::test_file_may_shadow_constant(
        &owner_fn.file,
        &indexed.test.file,
        index
            .files()
            .get(&indexed.test.file)
            .map(|facts| facts.data().source.as_ref()),
        &constant.name,
    ) {
        return false;
    }
    indexed.test.calls.iter().any(|call| {
        call.name == owner_name
            && owner_call_text(&call.text, owner_fn)
                .and_then(|text| call_arguments(text, owner_name))
                .and_then(|arguments| arguments.get(constant.argument_index).cloned())
                .is_some_and(|argument| {
                    super::value_resolution::argument_names_constant(&argument, &constant.name)
                })
    })
}

/// The boundary side of a predicate seam: the operand that does not bind
/// to an owner parameter, so a reversed literal (`100 < amount`) names
/// `100`, not `amount` (#4228). A local boundary carries what `check`'s
/// evaluator can say about it.
struct PredicateBoundaryOperand {
    token: String,
    /// The compared operand the boundary token is not: the tested input a
    /// drafted boundary call varies (`amount` for `amount >= threshold`).
    tested: String,
    local: super::classify::LocalBoundary,
}

impl PredicateBoundaryOperand {
    fn local_value(&self) -> Option<&str> {
        match &self.local {
            super::classify::LocalBoundary::Exact(value) => Some(value),
            _ => None,
        }
    }

    fn local_unresolved(&self) -> bool {
        matches!(self.local, super::classify::LocalBoundary::Unresolved)
    }
}

fn predicate_boundary_operand(
    seam: &RepoSeam,
    owner_fn: &FunctionSummary,
) -> Option<PredicateBoundaryOperand> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return None;
    }
    let (left, right) = comparison_operands(seam.expression())?;
    let parameters = function_parameters(owner_fn);
    // The reversed shape `observed_argument_selection` observes: a literal
    // or input-free local on the left compared against a parameter on the
    // right.
    let reversed = boundary_operand_argument(owner_fn, &parameters, &left).is_none()
        && left_is_boundary_value(owner_fn, &left, seam.display_line())
        && boundary_operand_argument(owner_fn, &parameters, &right).is_some();
    let (boundary_operand, tested_operand) = if reversed {
        (&left, &right)
    } else {
        (&right, &left)
    };
    let token = boundary_token(boundary_operand);
    if token.is_empty() {
        return None;
    }
    let local = super::classify::local_boundary(owner_fn, &token, seam.display_line());
    Some(PredicateBoundaryOperand {
        token,
        tested: tested_operand.clone(),
        local,
    })
}

/// Whether the left operand of a predicate is a boundary value rather than
/// the tested input: a literal (`100 < amount`, `1.5f64 < amount`) or a
/// local whose initializer folds without test input (`let limit = 100;
/// limit < amount`), the value `check` evaluates per row (#4270). A local
/// that depends on inputs, or that the evaluator cannot fold, is not one.
fn left_is_boundary_value(owner_fn: &FunctionSummary, left: &str, predicate_line: usize) -> bool {
    super::value_resolution::constant_operand_name(left).is_some()
        || numeric_boundary_literal(left).is_some()
        || !scalar_values(left).is_empty()
        || matches!(
            super::classify::local_boundary(
                owner_fn,
                &boundary_identifier_prefix(left),
                predicate_line
            ),
            super::classify::LocalBoundary::Exact(_)
        )
}

/// Best-effort right-hand-side identifier for a boundary predicate.
/// Returns empty if we cannot pick one out heuristically.
fn boundary_rhs_token(expression: &str) -> String {
    for op in [" >= ", " <= ", " == ", " != ", " > ", " < "] {
        if let Some(idx) = expression.find(op) {
            let token = boundary_identifier_prefix(&expression[idx + op.len()..]);
            if !token.is_empty() {
                return token;
            }
        }
    }
    String::new()
}

/// The boundary operand as observed values spell it: a whole integer,
/// decimal, char or string literal (`-100`, `1.5`, `'m'`), else its
/// identifier prefix. Decimals are whole in both owners (#4271); enum
/// paths keep the identifier-prefix spelling because `check` does not
/// read them as whole values either (#4228).
fn boundary_token(operand: &str) -> String {
    if let Some(literal) = numeric_boundary_literal(operand) {
        return literal;
    }
    match scalar_values(operand).into_iter().next() {
        Some(literal) if !literal.contains("::") => literal,
        _ => boundary_identifier_prefix(operand),
    }
}

/// A numeric boundary read by `check`'s own literal reader, so a suffixed
/// literal (`1.5f64`, `100u32`) spells the same value in both owners
/// instead of grip's identifier prefix (`1`, `100u32`).
fn numeric_boundary_literal(operand: &str) -> Option<String> {
    let trimmed = operand.trim();
    trimmed
        .strip_prefix('-')
        .unwrap_or(trimmed)
        .starts_with(|ch: char| ch.is_ascii_digit())
        .then(|| super::classify::literal_operand_value(trimmed))
        .flatten()
}

/// An operand up to its first non-identifier character.
fn boundary_identifier_prefix(operand: &str) -> String {
    operand
        .trim()
        .chars()
        .take_while(|c| crate::analysis::is_name_letter(c) || *c == '_')
        .collect()
}

fn function_parameters(function: &FunctionSummary) -> Vec<String> {
    let signature = function
        .body
        .lines()
        .next()
        .unwrap_or(function.body.as_str());
    let Some(open) = signature.find('(') else {
        return Vec::new();
    };
    let after_open = &signature[open + 1..];
    let Some(close) = after_open.find(')') else {
        return Vec::new();
    };
    split_top_level_commas(&after_open[..close])
        .into_iter()
        .filter_map(|argument| {
            argument
                .split_once(':')
                .map(|(name, _type)| name.trim().to_string())
        })
        .filter(|name| !name.is_empty() && name != "self" && name != "&self" && name != "mut self")
        .collect()
}

fn comparison_operands(expression: &str) -> Option<(String, String)> {
    for operator in [">=", "<=", "==", "!=", ">", "<"] {
        if let Some((left, right)) = expression.split_once(operator) {
            let left = clean_operand(left);
            let right = clean_operand(right);
            if !left.is_empty() && !right.is_empty() {
                return Some((left, right));
            }
        }
    }
    None
}

fn clean_operand(operand: &str) -> String {
    let cleaned = operand
        .trim()
        .trim_start_matches("if ")
        .trim_end_matches('{')
        .trim_end_matches(';')
        .trim();
    cleaned
        .split_once('{')
        .map(|(before, _after)| before.trim())
        .unwrap_or(cleaned)
        .to_string()
}

fn comparable_value(value: &str) -> String {
    value
        .trim()
        .trim_matches('"')
        .chars()
        .filter(|ch| *ch != '_')
        .collect()
}

fn propagate_evidence(
    seam: &RepoSeam,
    related: &[&TestSummary],
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
    pin_syntax: &crate::analysis::classify::OwnerPinSyntax,
) -> StageEvidence {
    if related.is_empty() {
        return StageEvidence::new(
            StageState::No,
            Confidence::Medium,
            "No related tests; cannot infer propagation",
        );
    }
    // A predicate whose one-line arms all hold the same statement changes no
    // value a sink can carry, so an exact assertion on the owner's result
    // cannot notice the condition (#12053; `ripr check` reads the same line
    // as a limit since #10880).
    if seam.kind() == SeamKind::PredicateBoundary
        && predicate_line_arms_all_agree(owner_fn, seam.display_line())
    {
        return StageEvidence::new(
            StageState::Unknown,
            Confidence::Low,
            "The predicate's one-line arms hold the same statement, so no sink value depends on it",
        );
    }
    // Static heuristic: if any related test contains an oracle that
    // matches the expected sink class (e.g., return value -> assert_eq!),
    // call it Yes. Otherwise Unknown.
    let any_oracle = related.iter().any(|t| !t.assertions.is_empty());
    let sink_matched = related
        .iter()
        .any(|t| oracles_match_sink(seam, t, owner_fn, index, pin_syntax));
    let pushed_followed = !sink_matched
        && related
            .iter()
            .any(|t| pushed_collection_argument_followed(seam, t, owner_fn, index, pin_syntax));
    let state = match (any_oracle, sink_matched || pushed_followed) {
        (true, true) => StageState::Yes,
        (true, false) => StageState::Unknown,
        (false, _) => StageState::Unknown,
    };
    let mut summary = format!(
        "Static propagation to `{}` sink is {}",
        seam.expected_sink().as_str(),
        state.as_str()
    );
    // #11402: name, for the repair route, that the value is followed only to
    // a local the test reads back by a count that pins the single push, so
    // an exact check of that local's contents is the one thing missing.
    if state == StageState::Yes
        && pushed_followed
        && related
            .iter()
            .any(|t| pushed_collection_count_pins_push(seam, t, owner_fn, index, pin_syntax))
    {
        summary.push_str("; ");
        summary.push_str(PUSHED_COLLECTION_COUNT_PINNED);
    }
    StageEvidence::new(state, Confidence::Low, summary)
}

/// #11402: the propagation-stage marker for a push followed only to a local
/// the test reads back by a count that pins the single push. Read through
/// [`TestGripEvidence::follows_push_to_counted_local`].
pub(crate) const PUSHED_COLLECTION_COUNT_PINNED: &str =
    "followed to a local the test reads back only by a count that pins the single push";

fn oracles_match_sink(
    seam: &RepoSeam,
    test: &TestSummary,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
    pin_syntax: &crate::analysis::classify::OwnerPinSyntax,
) -> bool {
    test.assertions
        .iter()
        // A statically contradicted assertion propagates nothing: it pins
        // the mutant's value, not the owner's (#6026).
        .filter(|oracle| {
            !matches!(
                exact_value_assertion_verdict_for_test(owner_fn, &oracle.text, test, index),
                ExactValueVerdict::Contradicted { .. }
            )
        })
        .any(|oracle| match seam.expected_sink() {
            ExpectedSink::ReturnValue | ExpectedSink::OutputField => {
                matches!(
                    oracle.kind,
                    OracleKind::ExactValue
                        | OracleKind::WholeObjectEquality
                        | OracleKind::Snapshot
                        | OracleKind::RelationalCheck
                ) || error_guard_pin::admits(seam, oracle, test, owner_fn, index)
                    || smoke_owner_result::smoke_reads_owner_result(
                        seam, oracle, owner_fn, test, index,
                    )
                    || (seam.kind() == SeamKind::ReturnValue
                        && matches!(oracle.kind, OracleKind::ExactErrorVariant)
                        && exact_err_return_matches_error_pin(seam, &oracle.text))
            }
            ExpectedSink::ErrorChannel => matches!(
                oracle.kind,
                OracleKind::ExactErrorVariant | OracleKind::BroadError
            ),
            ExpectedSink::SideEffect => {
                if direct_collection_mutation_receiver(seam.expression()).is_some() {
                    oracle_discriminates_seam_in_test(
                        seam, oracle, test, owner_fn, index, pin_syntax, None,
                    )
                } else {
                    matches!(oracle.kind, OracleKind::MockExpectation)
                }
            }
        })
}

/// #11402: a push into a `&mut` collection parameter whose test passes its
/// own fresh local there and reads it back. The pushed value is followed to
/// that local, so propagation holds; the read is only a count, so it grants
/// no assertion strength and the check stays weak.
fn pushed_collection_argument_followed(
    seam: &RepoSeam,
    test: &TestSummary,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
    pin_syntax: &crate::analysis::classify::OwnerPinSyntax,
) -> bool {
    matches!(seam.kind(), SeamKind::SideEffect | SeamKind::CallPresence)
        && direct_collection_mutation_receiver(seam.expression())
            .zip(owner_fn)
            .is_some_and(|(receiver, owner)| {
                test_counts_pushed_collection_argument(receiver, owner, index, test, pin_syntax)
            })
}

/// #11402: as [`pushed_collection_argument_followed`], and one count read
/// pins the single push.
fn pushed_collection_count_pins_push(
    seam: &RepoSeam,
    test: &TestSummary,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
    pin_syntax: &crate::analysis::classify::OwnerPinSyntax,
) -> bool {
    matches!(seam.kind(), SeamKind::SideEffect | SeamKind::CallPresence)
        && direct_collection_mutation_receiver(seam.expression())
            .zip(owner_fn)
            .is_some_and(|(receiver, owner)| {
                test_count_pins_pushed_collection(receiver, owner, index, test, pin_syntax)
            })
}

fn observe_evidence(related: &[&TestSummary]) -> StageEvidence {
    if related.is_empty() {
        return StageEvidence::new(
            StageState::No,
            Confidence::Medium,
            "No related tests; nothing observes the seam",
        );
    }
    let any_oracle = related.iter().any(|t| !t.assertions.is_empty());
    let any_smoke_only = related.iter().all(|t| {
        !t.assertions.is_empty() && t.assertions.iter().all(|o| o.kind == OracleKind::SmokeOnly)
    });
    let state = if !any_oracle {
        StageState::No
    } else if any_smoke_only {
        StageState::Weak
    } else {
        StageState::Yes
    };
    let summary = format!("Observation evidence is `{}`", state.as_str());
    StageEvidence::new(state, Confidence::Medium, summary)
}

fn discriminate_evidence(
    seam: &RepoSeam,
    related: &[&TestSummary],
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
    pin_syntax: &crate::analysis::classify::OwnerPinSyntax,
    boundary_activated: bool,
) -> StageEvidence {
    if related.is_empty() {
        return StageEvidence::new(
            StageState::No,
            Confidence::Medium,
            "No related tests; oracle cannot discriminate",
        );
    }
    let pins = SeamOraclePins::establish(seam, owner_fn, index);
    let mut best = OracleStrength::None;
    let mut best_matching = OracleStrength::None;
    // The kind match of the best-ranked oracle, kept apart from whether that
    // oracle discriminates. `best_matching` folds in every refusal gate, so
    // reading it as "kind-match" named the wrong gate (#14496 review).
    let mut best_kind_matches: Option<bool> = None;
    let mut best_branch_withheld = false;
    let mut best_owner_value_masked = false;
    let mut contradictions: Vec<String> = Vec::new();
    for test in related {
        for oracle in &test.assertions {
            // The same gates `best_oracle` applies, so this stage and the
            // related-test record cannot disagree about one assertion (#12733,
            // #12757).
            if !collection_assertion_admitted(seam, oracle, test, index, pin_syntax)
                || !error_pin_can_see_return_value(seam, oracle)
                || !success_payload_assertion_can_see_return_arm(seam, oracle)
            {
                continue;
            }
            // A statically contradicted exact-value assertion keeps at most
            // Weak credit: it pins the mutant's value and fails at baseline,
            // so it must not grade the seam's discrimination up (#6026).
            let (strength, contradiction) = effective_oracle_strength(
                owner_fn,
                oracle,
                test,
                pins.boolean.as_ref(),
                index,
                pin_syntax,
            );
            if let Some(contradiction) = contradiction {
                contradictions.push(contradiction);
            }
            // #15071: a masked owner value also keeps at most Weak credit,
            // in both the stage and the per-test record.
            // #14496: a branch-withheld return-value oracle keeps at most Weak
            // credit, exactly as `best_oracle` grades it. Ranking the raw
            // strength here let a Strong oracle that misses the branch set
            // `best`, so the stage answered `Yes` while the record published
            // `Weak` — the disagreement this PR exists to remove.
            let branch_withheld = branch_gate_withholds(seam, oracle, test, owner_fn, index);
            let owner_value_masked = owner_value_is_masked(oracle, test, &pins);
            let graded = if (branch_withheld || owner_value_masked)
                && matches!(strength, OracleStrength::Strong | OracleStrength::Medium)
            {
                OracleStrength::Weak
            } else {
                strength.clone()
            };
            if graded.rank() > best.rank() {
                best = graded;
                best_kind_matches = Some(
                    oracle_kind_matches_seam_kind(seam.kind(), &oracle.kind)
                        || error_guard_pin::admits(seam, oracle, test, owner_fn, index),
                );
                best_branch_withheld = branch_withheld;
                best_owner_value_masked = owner_value_masked;
            }
            // RIPR-SPEC-0106 (Part B): for ErrorVariant seams, oracle_kind_matches_seam
            // is necessary but not sufficient — the oracle must also structurally pin
            // the seam's specific variant. oracle_discriminates_seam checks both.
            if !owner_value_masked
                && oracle_discriminates_seam_in_test(
                    seam,
                    oracle,
                    test,
                    owner_fn,
                    index,
                    pin_syntax,
                    pins.field.as_ref(),
                )
                && strength.rank() > best_matching.rank()
            {
                best_matching = strength;
            }
        }
    }
    let state = if seam.kind() == SeamKind::FieldConstruction {
        match (&best_matching, &best) {
            (OracleStrength::Strong | OracleStrength::Medium, _) => StageState::Yes,
            (OracleStrength::Weak | OracleStrength::Smoke, _) => StageState::Weak,
            (OracleStrength::Unknown, _) => StageState::Unknown,
            (OracleStrength::None, OracleStrength::None) => StageState::No,
            (OracleStrength::None, OracleStrength::Unknown) => StageState::Unknown,
            (OracleStrength::None, _) => StageState::Weak,
        }
    } else {
        match (best_matching != OracleStrength::None, &best) {
            (_, OracleStrength::None) => StageState::No,
            (_, OracleStrength::Unknown) => StageState::Unknown,
            (_, OracleStrength::Weak | OracleStrength::Smoke) => StageState::Weak,
            (true, OracleStrength::Strong | OracleStrength::Medium) => StageState::Yes,
            (false, OracleStrength::Strong | OracleStrength::Medium) => StageState::Weak,
        }
    };
    if state == StageState::Yes
        && boundary_activated
        && seam.kind() == SeamKind::PredicateBoundary
        && comparison_operands(seam.expression()).is_some()
        && let Some(owner) = owner_fn
        && related
            .iter()
            .any(|test| test.body_calls().any(|call| call.name == owner.name))
        && !boundary_oracle_paired(
            seam,
            owner,
            related,
            index,
            pin_syntax,
            pins.boolean.as_ref(),
        )
    {
        return StageEvidence::new(
            StageState::Weak,
            Confidence::Medium,
            super::classify::same_test_pairing_missing_summary(),
        );
    }
    // #14496: name the gate that actually refused. The parenthetical used to
    // print `best_matching != None` as "kind-match", so any refusal that was
    // not a kind mismatch (a branch-reach refusal, a #8121/#12189/#11398
    // refusal) read as one. Report the best-ranked oracle's own kind match,
    // and name the branch refusal as itself.
    let kind_matches = best_kind_matches.unwrap_or(false);
    let mut summary = if best_owner_value_masked {
        format!(
            "{STRONGEST_ORACLE_SUMMARY_PREFIX} `{}` is `{}` ({OWNER_VALUE_MASKED_SEAM_NOTE})",
            seam.kind().as_str(),
            best.as_str()
        )
    } else if best_branch_withheld && kind_matches {
        format!(
            "{STRONGEST_ORACLE_SUMMARY_PREFIX} `{}` is `{}` ({BRANCH_WITHHELD_NOTE})",
            seam.kind().as_str(),
            best.as_str()
        )
    } else {
        format!(
            "{STRONGEST_ORACLE_SUMMARY_PREFIX} `{}` is `{}` (kind-match {})",
            seam.kind().as_str(),
            best.as_str(),
            kind_matches
        )
    };
    if !contradictions.is_empty() {
        summary.push_str("; ");
        summary.push_str(&contradictions.join("; "));
    }
    StageEvidence::new(state, Confidence::Medium, summary)
}

/// Judge each test's oracle against its own activation rows. An exact check
/// at a different input cannot lend its strength to a bare boundary call.
fn boundary_oracle_paired(
    seam: &RepoSeam,
    owner: &FunctionSummary,
    related: &[&TestSummary],
    index: &RustIndex,
    syntax: &super::classify::OwnerPinSyntax,
    boolean_pin: Option<&BooleanBoundaryPin<'_>>,
) -> bool {
    let probe = boolean_boundary_pin::predicate_probe(seam, owner);
    related.iter().any(|test| {
        if test.assertions.is_empty() || test_has_contradicted_assertion(test, Some(owner), index) {
            return false;
        }
        let activation = super::classify::activation_and_boundary_input(
            &probe,
            Some(owner),
            &[test],
            &[],
            None,
            index,
            false,
            None,
        );
        let admitted = |test: &TestSummary, oracle: &OracleFact| {
            oracle_discriminates_seam_in_test(seam, oracle, test, Some(owner), index, syntax, None)
        };
        let pinned = |test: &TestSummary, oracle: &OracleFact| {
            boolean_pin.is_some_and(|pin| pin.admits(test, oracle, index, syntax))
        };
        super::classify::has_same_test_boundary_oracle_pairing(
            &probe,
            Some(owner),
            &[test],
            &activation.activation,
            &admitted,
            &pinned,
            &|test, oracle| syntax.helper_loan(test, oracle, index),
            None,
            index,
        )
    })
}

/// Owner-relative oracle strength and any static-contradiction disclosure.
/// An equality contradicted by the owner's literal fold loses credit. A
/// separately admitted boolean boundary pin gains credit only when its exact
/// call is statically consistent and paired with this assertion. Other
/// consistent or not-evaluable assertions keep their extracted strength.
fn effective_oracle_strength(
    owner_fn: Option<&FunctionSummary>,
    oracle: &OracleFact,
    test: &TestSummary,
    boolean_pin: Option<&BooleanBoundaryPin<'_>>,
    index: &RustIndex,
    pin_syntax: &crate::analysis::classify::OwnerPinSyntax,
) -> (OracleStrength, Option<String>) {
    // #15183: a trusted assertion name rebound at this assertion (a test-local
    // `macro_rules! assert_eq`) may compare nothing, so its extracted strength
    // is not evidence. Read it as unknown, never above what was extracted, and
    // before any rule below could grade it up.
    if pin_syntax
        .rebound_assertion_macro_refusal(test, oracle, index)
        .is_some()
    {
        let withheld = if oracle.strength.rank() < OracleStrength::Unknown.rank() {
            oracle.strength.clone()
        } else {
            OracleStrength::Unknown
        };
        return (withheld, None);
    }
    match assertion_verdict_for_test(owner_fn, &oracle.text, test, index) {
        ExactValueVerdict::Contradicted {
            expected,
            evaluated,
        } => (
            OracleStrength::Weak,
            Some(contradiction_summary(&expected, &evaluated)),
        ),
        _ if boolean_pin.is_some_and(|pin| pin.admits(test, oracle, index, pin_syntax)) => {
            (OracleStrength::Strong, None)
        }
        _ => (oracle.strength.clone(), None),
    }
}

/// The equality fold's verdict, extended by #8610's admitted direct boolean
/// shape. Each entry point stays fail-closed, and the boolean fold is only
/// consulted where the equality reading was not evaluable, so the extension
/// can withhold credit or state a contradiction the equality fold could not
/// see — it never upgrades an oracle the equality fold already graded.
fn assertion_verdict_for_test(
    owner: Option<&FunctionSummary>,
    oracle_text: &str,
    test: &TestSummary,
    index: &RustIndex,
) -> ExactValueVerdict {
    let Some(owner) = owner else {
        return ExactValueVerdict::NotEvaluable;
    };
    match exact_value_assertion_verdict_for_test(Some(owner), oracle_text, test, index) {
        ExactValueVerdict::NotEvaluable => {
            boolean_assertion_verdict_for_test(owner, oracle_text, test, index)
        }
        verdict => verdict,
    }
}

/// Whether any of `test`'s assertions statically contradicts the owner's
/// folded behavior (#6026). Such a test fails at baseline and its call-site
/// values pin the mutant's value, so its activation credit is withheld beside
/// its oracle credit (#7007). A supported direct boolean assertion counts the
/// same way: `assert!(owner(18)); assert!(!owner(18));` fails on its second
/// line, so the consistent first line must not lend the failing test's
/// promotion to the seam (#8610 review). Fail-closed toward prior credit:
/// without a resolved owner nothing is contradicted.
///
/// This is the one whole-test contradiction rule for every surface that
/// credits the test: the repo-seam activation authority reads it in
/// [`activate_evidence`], and the diff-mode classifier reads it for the same
/// purpose (#10980), so identical evidence reaches one verdict on both.
pub(in crate::analysis) fn test_has_contradicted_assertion(
    test: &TestSummary,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
) -> bool {
    let Some(owner_fn) = owner_fn else {
        return false;
    };
    test.assertions.iter().any(|oracle| {
        matches!(
            assertion_verdict_for_test(Some(owner_fn), &oracle.text, test, index),
            ExactValueVerdict::Contradicted { .. }
        )
    })
}

/// Returns true when `oracle` is a discriminating match for `seam`.
///
/// For most non-ErrorVariant seams this is identical to
/// `oracle_kind_matches_seam` (the existing kind-category check).
/// A `PredicateBoundary` seam also accepts an exact pin of the one error its
/// guard returns ([`error_guard_pin`], #20645).
/// `FieldConstruction` additionally requires the oracle to name the exact
/// constructed field through a member access or record field/pattern. A strong
/// assertion on a sibling field is not evidence for this field seam.
///
/// For `ErrorVariant` seams (RIPR-SPEC-0106, Part B) the oracle must also
/// structurally pin the seam's specific variant:
/// - The oracle kind must be `ExactErrorVariant`.
/// - The oracle text must contain the seam's exact variant identity
///   (from `RequiredDiscriminator::ErrorVariant { variant }`).
/// - If the seam variant cannot be parsed from the discriminator, or the
///   oracle text does not contain it, the oracle is NOT credited (fail-closed).
///
/// This is the over-credit guard: a test that pins `MyError::Negative` does
/// NOT discriminate a `MyError::TooLarge` seam.
fn oracle_discriminates_seam_in_test(
    seam: &RepoSeam,
    oracle: &OracleFact,
    test: &TestSummary,
    owner: Option<&FunctionSummary>,
    index: &RustIndex,
    pin_syntax: &crate::analysis::classify::OwnerPinSyntax,
    whole_value_field_pin: Option<&WholeValueFieldPin<'_>>,
) -> bool {
    if !collection_assertion_admitted(seam, oracle, test, index, pin_syntax) {
        return false;
    }
    // #8121: a snapshot admitted by kind for a return-value seam must also
    // observe the owner's own result, not an unrelated value in the test.
    if seam.kind() == SeamKind::ReturnValue
        && matches!(oracle.kind, OracleKind::Snapshot)
        && let Some(owner) = owner
        && !snapshot_owner_binding::snapshot_observes_owner_result(&owner.name, oracle, test)
    {
        return false;
    }
    // #12189: a file-backed insta assertion whose committed `.snap` file is
    // certainly missing fails on its first run, so it notices nothing. An
    // inline snapshot, or a shape whose file name is not certain, keeps its
    // grade.
    if matches!(oracle.kind, OracleKind::Snapshot)
        && crate::analysis::rust_snapshot_files::file_backed_snapshot_missing(index, test, oracle)
    {
        return false;
    }
    // #11398: a field write is checked only by an exact read of the written
    // field that the diff probe's own rule confirms. The seam's field name
    // alone (any binding, any sibling) is never a discriminator.
    if let Some(path) = written_field(seam) {
        return owner.is_some_and(|owner| {
            oracle_kind_matches_seam_kind(seam.kind(), &oracle.kind)
                && !test_may_skip_read(test)
                && crate::analysis::classify::assigned_field_read_confirms(
                    owner, path, test, oracle, index,
                )
        });
    }
    // #14496: a return-value seam inside one branch of the owner is credited
    // only by an oracle whose call statically reaches that branch. An exact pin
    // of the owner's result from a call that takes the other branch observes a
    // different value, so it is not strong grip for this seam. `None` (a shape
    // the fold cannot read) keeps today's credit.
    if branch_gate_withholds(seam, oracle, test, owner, index) {
        return false;
    }
    if seam.kind() == SeamKind::FieldConstruction
        && let Some(pin) = whole_value_field_pin
    {
        if pin.admits(test, oracle, index, pin_syntax) {
            return true;
        }
        // #7894: the field token path below reads names, not values, so a
        // whole-value pin the current owner fails keeps no credit there.
        if pin.contradicts(test, oracle, index, pin_syntax) {
            return false;
        }
    }
    if let Some(receiver) = direct_collection_mutation_receiver(seam.expression()) {
        let Some(owner) = owner else { return false };
        if !collection_state_write_oracle_kind(&oracle.kind) {
            return false;
        }
        let count_reads = seam.kind() == SeamKind::CallPresence;
        let direct_read =
            assertion_observes_direct_collection_for_probe(&oracle.text, receiver, count_reads)
                && super::classify::direct_collection_call_reaches_read(
                    test, oracle, receiver, owner, index, pin_syntax,
                );
        return direct_read
            || assertion_observes_collection_argument(
                receiver,
                owner,
                index,
                test,
                oracle,
                pin_syntax,
                Some(&crate::analysis::classify::VectorPushComparison::inventory(
                    seam.display_line(),
                    count_reads,
                )),
            )
            || (count_reads
                && assertion_pins_pushed_collection_count(
                    receiver, owner, index, test, oracle, pin_syntax,
                ));
    }
    oracle_discriminates_seam(seam, oracle)
        || error_guard_pin::admits(seam, oracle, test, owner, index)
}

/// #14496: whether the branch gate withholds credit for this oracle. Shared by
/// the discriminate stage and the per-test record so they cannot disagree
/// about one assertion.
fn branch_gate_withholds(
    seam: &RepoSeam,
    oracle: &OracleFact,
    test: &TestSummary,
    owner: Option<&FunctionSummary>,
    index: &RustIndex,
) -> bool {
    seam.kind() == SeamKind::ReturnValue
        && owner.is_some_and(|owner| {
            value_contradiction::seam_branch_reached_by_call(
                owner,
                seam.expression(),
                seam.display_line(),
                &oracle.text,
                test,
            )
            .or_else(|| {
                tuple_branch_reached(
                    owner,
                    seam.expression(),
                    seam.display_line(),
                    test,
                    index,
                    false,
                    crate::analysis::classify::UnreadItems::Refuse,
                )
            })
            // #20682: the same call spelled through the package's own library
            // path (`pkg::owner(..)`), under the authority `check` uses.
            .or_else(|| {
                value_contradiction::seam_branch_reached_by_qualified_call(
                    owner,
                    seam.expression(),
                    seam.display_line(),
                    &oracle.text,
                    test,
                    || {
                        crate::analysis::classify::own_crate_qualified_owner_path(
                            index, test, owner,
                        )
                    },
                )
            }) == Some(false)
        })
}

fn collection_assertion_admitted(
    seam: &RepoSeam,
    oracle: &OracleFact,
    test: &TestSummary,
    index: &RustIndex,
    pin_syntax: &crate::analysis::classify::OwnerPinSyntax,
) -> bool {
    !matches!(seam.kind(), SeamKind::SideEffect | SeamKind::CallPresence)
        || direct_collection_mutation_receiver(seam.expression()).is_none()
        || pin_syntax.admits_effect_assertion(test, oracle, index)
}

/// #12722: an exact error-variant pin reads the owner's `Err` arm, so on a
/// returned-value seam it is published as an oracle only when it names the
/// exact `Err(..)` that seam constructs (#11111). Otherwise a test such as
/// `assert_eq!(f(2).unwrap_err(), E::Even)` showed `strong` on the same
/// owner's `Ok(n)` seam while the seam itself graded weak, because the
/// assertion cannot see the value `Ok(n)` returns. Mirrors the rule
/// `oracle_discriminates_seam` already applies to the grade.
fn error_pin_can_see_return_value(seam: &RepoSeam, oracle: &OracleFact) -> bool {
    seam.kind() != SeamKind::ReturnValue
        || !matches!(oracle.kind, OracleKind::ExactErrorVariant)
        || exact_err_return_matches_error_pin(seam, &oracle.text)
}

/// #12757: the mirror of the error-pin rule above. A returned-value or
/// error-variant seam whose changed expression constructs the failure arm (`Err(..)` or `None`) is
/// changed only by a call that takes that exit. An exact assertion that
/// unwraps or compares the success payload (`f(1).unwrap()`, `Ok(..)`,
/// `Some(..)`, `assert_ok_eq!`) passes only when the call took the success
/// exit, so it cannot notice the failure arm changing and must not be
/// published as an oracle on it. A pin that names the failure arm itself
/// (`Err(..)`, `None`, `unwrap_err`) keeps its grade.
fn success_payload_assertion_can_see_return_arm(seam: &RepoSeam, oracle: &OracleFact) -> bool {
    !matches!(seam.kind(), SeamKind::ReturnValue | SeamKind::ErrorVariant)
        || !matches!(
            oracle.kind,
            OracleKind::ExactValue | OracleKind::WholeObjectEquality
        )
        || !constructs_failure_arm(seam.expression())
        || !pins_success_payload_only(&oracle.text)
}

/// Whether `expression` is exactly the failure arm a `Result` / `Option`
/// return constructs: `Err(..)` or `None`, optionally spelled `return ..;`.
fn constructs_failure_arm(expression: &str) -> bool {
    let trimmed = expression.trim().trim_end_matches(';').trim();
    let trimmed = trimmed.strip_prefix("return ").unwrap_or(trimmed).trim();
    trimmed == "None"
        || trimmed
            .strip_prefix("Err")
            .is_some_and(|rest| rest.trim_start().starts_with('('))
}

/// Whether the assertion text reads the success payload and never the
/// failure arm. The text is masked first, so a string or comment cannot supply
/// a token; any failure-arm spelling, or an adapter that turns the failure
/// into a value (`unwrap_or`, `ok()`, `map_err`), refuses (fail closed:
/// the assertion keeps its existing grade).
fn pins_success_payload_only(text: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let mentions = |token: &str| masked.contains(token);
    let reads_failure_arm = [
        "Err(",
        "Err (",
        "unwrap_err",
        "expect_err",
        "is_err",
        "map_err",
    ]
    .iter()
    .any(|token| mentions(token))
        || masked
            .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            .any(|word| {
                matches!(
                    word,
                    "None" | "unwrap_or" | "unwrap_or_else" | "unwrap_or_default" | "ok" | "err"
                )
            });
    if reads_failure_arm {
        return false;
    }
    mentions(".unwrap()")
        || mentions(".expect(")
        || mentions("Ok(")
        || mentions("Some(")
        || mentions("assert_ok_eq!")
        || mentions("assert_some_eq!")
}

/// An exact error-variant assertion published at no strength is the one
/// `error_pin_can_see_return_value` withholds: it pins the owner's `Err` arm,
/// not the value the returned-value seam produces (#12722, #12734). No other
/// producer path yields that pair.
pub(crate) fn pins_other_arm(kind: &OracleKind, strength: &OracleStrength) -> bool {
    matches!(kind, OracleKind::ExactErrorVariant) && matches!(strength, OracleStrength::None)
}

/// Whether a related-test row may be named as an example for the reader to follow.
pub(crate) fn related_test_is_example_to_follow(test: &RelatedTestGrip) -> bool {
    !pins_other_arm(&test.oracle_kind, &test.oracle_strength)
}

pub(crate) fn first_related_test_to_follow<'a, I>(tests: I) -> Option<&'a RelatedTestGrip>
where
    I: IntoIterator<Item = &'a RelatedTestGrip>,
{
    tests
        .into_iter()
        .find(|test| related_test_is_example_to_follow(test))
}

/// Preferred pick when a surface names one related test for the reader to follow:
/// direct owner call first, then the first ranked followable test (#12825).
pub(crate) fn related_test_to_follow(evidence: &TestGripEvidence) -> Option<&RelatedTestGrip> {
    evidence
        .related_tests
        .iter()
        .find(|test| {
            test.relation_reason == RelationReason::DirectOwnerCall
                && related_test_is_example_to_follow(test)
        })
        .or_else(|| {
            evidence
                .related_tests
                .iter()
                .find(|test| related_test_is_example_to_follow(test))
        })
        .map(std::sync::Arc::as_ref)
}

/// #15071: the existing boolean-tail pin selects both repo seams. Branch
/// predicates in other return shapes retain their own oracle admission.
/// Note the seam discriminate summary carries when the strongest oracle's
/// owner value is masked (#15071); guidance recognises the state by it.
pub(crate) const OWNER_VALUE_MASKED_SEAM_NOTE: &str =
    "the assertion discards or masks the owner's returned value";

/// The seam, owner and index stay fixed while a stage reads all related
/// tests. A boolean tail bypasses the chain walk. Otherwise ask lazily,
/// once even when the owner is ineligible (#13577). The value flow still
/// depends on the individual assertion and its test.
struct SeamOraclePins<'a> {
    seam: &'a RepoSeam,
    owner: Option<&'a FunctionSummary>,
    index: &'a RustIndex,
    boolean: Option<BooleanBoundaryPin<'a>>,
    field: Option<WholeValueFieldPin<'a>>,
    masking_owner: std::cell::OnceCell<Option<&'a FunctionSummary>>,
}

impl<'a> SeamOraclePins<'a> {
    fn establish(
        seam: &'a RepoSeam,
        owner: Option<&'a FunctionSummary>,
        index: &'a RustIndex,
    ) -> Self {
        Self {
            seam,
            owner,
            index,
            boolean: BooleanBoundaryPin::establish(seam, owner, index),
            field: WholeValueFieldPin::establish(seam, owner, index),
            masking_owner: std::cell::OnceCell::new(),
        }
    }

    fn masking_owner(&self) -> Option<&'a FunctionSummary> {
        *self.masking_owner.get_or_init(|| {
            self.owner.filter(|owner| {
                self.boolean.is_some() || pure_if_chain_condition(self.seam, owner, self.index)
            })
        })
    }
}

fn owner_value_is_masked(
    oracle: &OracleFact,
    test: &TestSummary,
    pins: &SeamOraclePins<'_>,
) -> bool {
    let Some(owner) = pins.masking_owner() else {
        return false;
    };
    let index = pins.index;
    crate::analysis::classify::owner_field_value_flow(
        test,
        oracle,
        &owner.name,
        None,
        Some(index),
        &|name| {
            index.files().get(&test.file).is_some_and(|facts| {
                crate::analysis::classify::helper_ignores_its_argument(
                    facts.data().source.as_ref(),
                    name,
                )
            })
        },
    ) == crate::analysis::classify::OwnerValueFlow::Masked
}

/// #17066: `seam` is a predicate of `owner`, a `bool` function whose whole
/// body is one `if` / `else if` / `else` chain, every branch a statement-free
/// block, and no call, method call, macro, assignment or `let` anywhere in
/// the chain (`if qty > 10 { true } else { false }`,
/// `if qty > 10 { qty % 2 == 0 } else { false }`). The changed condition then
/// only selects which side-effect-free branch value is returned, so the
/// returned value is the one place a test can observe it, as for the
/// unconditional boolean tail the boundary pin reads.
///
/// Read from the owner's own syntax only; any statement, call, macro or `let`,
/// a missing `else`, a `mut` anywhere in the parameter list (`&mut self`,
/// `x: &mut T`: a channel besides the returned value), a seam that is not one
/// of the chain's conditions, or, outside the changed condition, any
/// expression that may panic ([`panic_free_chain_expr`]) answers `false`, and
/// the seam keeps its existing oracle admission. The gate only lets the
/// masked reading lower credit; it never raises it.
fn pure_if_chain_condition(seam: &RepoSeam, owner: &FunctionSummary, index: &RustIndex) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    if seam.kind() != SeamKind::PredicateBoundary
        || owner.file != seam.file()
        || owner.id.0.replace('\\', "/") != seam.owner()
    {
        return false;
    }
    #[cfg(test)]
    CHAIN_OWNER_READS.with(|count| count.set(count.get() + 1));
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(&owner.body) else {
        return false;
    };
    let tree = parse.tree();
    let mut items = tree.syntax().descendants().filter_map(ast::Fn::cast);
    let (Some(item), None) = (items.next(), items.next()) else {
        return false;
    };
    if item
        .name()
        .is_none_or(|name| name.text() != owner.name.as_str())
        || item
            .ret_type()
            .and_then(|returned| returned.ty())
            .is_none_or(|ty| ty.syntax().text() != "bool")
    {
        return false;
    }
    let Some(params) = item.param_list() else {
        return false;
    };
    // Any `mut` in the parameter list (`&mut self`, `x: &mut T`, even a
    // by-value `mut` binding) refuses: the gate stays on the plain shape.
    if params
        .syntax()
        .descendants_with_tokens()
        .any(|token| token.kind() == ra_ap_syntax::SyntaxKind::MUT_KW)
    {
        return false;
    }
    let Some(body) = item.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    if body.statements().next().is_some() {
        return false;
    }
    let Some(ast::Expr::IfExpr(mut branch)) = body.tail_expr() else {
        return false;
    };
    let effectful = branch.syntax().descendants().any(|node| {
        ast::CallExpr::can_cast(node.kind())
            || ast::MethodCallExpr::can_cast(node.kind())
            || ast::MacroExpr::can_cast(node.kind())
            || ast::MacroCall::can_cast(node.kind())
            || ast::AwaitExpr::can_cast(node.kind())
            || ast::BinExpr::cast(node).is_some_and(|binary| {
                matches!(binary.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
            })
    });
    if effectful {
        return false;
    }
    // #17711 review: a `let` binds a name inside the chain, and that binding
    // can shadow a parameter or a module `const` the panic walk reads by
    // name (`if let Some(LIMIT) = WRAP { LIMIT / 2 > 1 }`, a nested block's
    // `{ let LIMIT = Loud; LIMIT == 1 }`). A block-local item (`const`,
    // `static`, `use`, `fn`, ...) shadows the same way (#17757 review). The
    // walk resolves no bindings, so a chain that holds any of them is refused.
    if branch.syntax().descendants().any(|node| {
        ast::LetExpr::can_cast(node.kind())
            || ast::LetStmt::can_cast(node.kind())
            || ast::Item::can_cast(node.kind())
    }) {
        return false;
    }
    let value_block = |block: Option<ast::BlockExpr>| {
        block
            .and_then(|block| block.stmt_list())
            .is_some_and(|list| list.statements().next().is_none() && list.tail_expr().is_some())
    };
    let chain = branch.clone();
    let mut conditions = Vec::new();
    loop {
        if !value_block(branch.then_branch()) {
            return false;
        }
        conditions.extend(branch.condition());
        match branch.else_branch() {
            Some(ast::ElseBranch::IfExpr(next)) => branch = next,
            Some(ast::ElseBranch::Block(block)) if value_block(Some(block.clone())) => break,
            _ => return false,
        }
    }
    // The seam is one of the chain's conditions, named by its exact text.
    let spelled = |text: &str| text.split_whitespace().collect::<String>();
    let wanted = spelled(seam.expression());
    let mut changed = conditions
        .iter()
        .filter(|condition| spelled(&condition.syntax().text().to_string()) == wanted);
    let (Some(changed), None) = (changed.next(), changed.next()) else {
        return false;
    };
    // #17276: an operator on a user type can be overloaded and panic, so an
    // operand must be one the owner's syntax types as primitive.
    let primitive_params = params
        .params()
        .filter_map(|param| {
            let ast::Pat::IdentPat(pattern) = param.pat()? else {
                return None;
            };
            (pattern.pat().is_none()
                && pattern.ref_token().is_none()
                && param.ty().is_some_and(|ty| primitive_type(&ty)))
            .then(|| pattern.name().map(|name| name.text().to_string()))
            .flatten()
        })
        .collect::<Vec<_>>();
    // #17711: a file `const` / `static` of a primitive type is as typed as
    // such a parameter, unless a parameter of the same name shadows it.
    let param_names = params
        .syntax()
        .descendants()
        .filter_map(ast::Name::cast)
        .map(|name| name.text().to_string())
        .collect::<Vec<_>>();
    let mut primitive_params = primitive_params;
    if let Some(facts) = index.files().get(&owner.file) {
        primitive_params.extend(
            primitive_file_constants(facts.data().source.as_ref(), &item)
                .into_iter()
                .filter(|name| !param_names.contains(name)),
        );
    }
    // #17066 review: a branch value or later condition that can panic
    // (`T[i]`, `100 / (q - 10)`, `q - 11`) is a second channel: the mutant
    // that selects it turns a masked test red. Outside the changed
    // condition, which runs the same in both versions, only expressions
    // that cannot panic on primitive operands are admitted.
    chain
        .syntax()
        .descendants()
        .filter_map(ast::Expr::cast)
        .filter(|expr| {
            !expr
                .syntax()
                .ancestors()
                .any(|ancestor| &ancestor == changed.syntax())
        })
        .all(|expr| panic_free_chain_expr(&expr, &primitive_params))
}

/// #17711: the names the module that holds `owner` (an item parsed from the
/// owner's own text) declares exactly once, as one of its own items, as a
/// non-`mut` `const` or `static` of a [`primitive_type`]. Items of a nested
/// `mod`, an `impl` or a function body are out of the owner's scope and do
/// not count.
///
/// Fail-closed, giving no name: a file that does not parse cleanly; an owner
/// that is not found exactly once or sits inside a function; a module with
/// an item-position macro call (`k!();`, `include!(..)`), or with an item
/// carrying an attribute that could emit items (an attribute macro or a
/// derive other than the standard ones), since those items are not in the
/// syntax; a glob `use` other than `use super::*;` in an inline module. A
/// name a named `use` binds is dropped.
fn primitive_file_constants(source: &str, owner: &ra_ap_syntax::ast::Fn) -> Vec<String> {
    use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasAttrs, ast::HasName};
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(source) else {
        return Vec::new();
    };
    let tree = parse.tree();
    let owner_text = owner.syntax().text().to_string();
    let owner_text = owner_text.as_str();
    let mut found = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|item| {
            // The owner's stored text starts at its `fn` keyword.
            let range = item.syntax().text_range();
            let start = item
                .fn_token()
                .map_or(range.start(), |token| token.text_range().start());
            source
                .get(usize::from(start)..usize::from(range.end()))
                .is_some_and(|text| text == owner_text)
        });
    let (Some(found), None) = (found.next(), found.next()) else {
        return Vec::new();
    };
    // The module container: the file, or the item list of the inline `mod`
    // that holds the owner (directly, or through the `impl` it is a method of).
    let mut container: Option<SyntaxNode> = None;
    for ancestor in found.syntax().ancestors().skip(1) {
        if ast::SourceFile::can_cast(ancestor.kind())
            || (ast::ItemList::can_cast(ancestor.kind())
                && ancestor
                    .parent()
                    .is_some_and(|parent| ast::Module::can_cast(parent.kind())))
        {
            container = Some(ancestor);
            break;
        }
        if ast::Fn::can_cast(ancestor.kind()) || ast::BlockExpr::can_cast(ancestor.kind()) {
            return Vec::new();
        }
    }
    let Some(container) = container else {
        return Vec::new();
    };
    let items = container
        .children()
        .filter_map(ast::Item::cast)
        .collect::<Vec<_>>();
    const PLAIN_ATTRIBUTES: [&str; 14] = [
        "doc",
        "allow",
        "warn",
        "deny",
        "forbid",
        "expect",
        "cfg",
        "inline",
        "must_use",
        "repr",
        "non_exhaustive",
        "test",
        "deprecated",
        "derive",
    ];
    const STANDARD_DERIVES: [&str; 9] = [
        "Debug",
        "Clone",
        "Copy",
        "PartialEq",
        "Eq",
        "PartialOrd",
        "Ord",
        "Hash",
        "Default",
    ];
    let expands = |item: &ast::Item| {
        matches!(item, ast::Item::MacroCall(_))
            || item.attrs().any(|attr| {
                // `#[cfg(test)]` names `cfg`: the text up to its arguments.
                let text = attr.syntax().text().to_string();
                let path = text
                    .trim_start_matches("#!")
                    .trim_start_matches('#')
                    .trim_start()
                    .trim_start_matches('[')
                    .split(['(', ']', '='])
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if !PLAIN_ATTRIBUTES.contains(&path.as_str()) {
                    return true;
                }
                path == "derive"
                    && attr
                        .syntax()
                        .descendants()
                        .find_map(ast::TokenTree::cast)
                        .is_none_or(|arguments| {
                            arguments
                                .syntax()
                                .text()
                                .to_string()
                                .trim_matches(|ch| ch == '(' || ch == ')')
                                .split(',')
                                .map(str::trim)
                                .filter(|name| !name.is_empty())
                                .any(|name| !STANDARD_DERIVES.contains(&name))
                        })
            })
    };
    if items.iter().any(expands) {
        return Vec::new();
    }
    let uses = tree
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .collect::<Vec<_>>();
    if uses.iter().any(|leaf| {
        leaf.star_token().is_some() && !crate::analysis::classify::same_file_super_glob(leaf)
    }) {
        return Vec::new();
    }
    let imported = |name: &str| {
        uses.iter().any(|leaf| {
            leaf.use_tree_list().is_none()
                && match leaf.rename() {
                    Some(rename) => rename.name().is_some_and(|bound| bound.text() == name),
                    None => leaf
                        .path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|bound| bound.text() == name),
                }
        })
    };
    let declared = items
        .iter()
        .filter_map(|item| match item {
            ast::Item::Const(constant) => constant.name().map(|name| {
                (
                    name.text().to_string(),
                    constant.ty().is_some_and(|ty| primitive_type(&ty)),
                )
            }),
            ast::Item::Static(global) => global.name().map(|name| {
                (
                    name.text().to_string(),
                    global.mut_token().is_none()
                        && global.ty().is_some_and(|ty| primitive_type(&ty)),
                )
            }),
            _ => None,
        })
        .collect::<Vec<_>>();
    declared
        .iter()
        .filter(|(name, primitive)| {
            *primitive
                && declared.iter().filter(|(other, _)| other == name).count() == 1
                && !imported(name)
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// Whether `ty` is a primitive scalar or string slice (`u32`, `bool`,
/// `&str`), or a shared reference to one: a type whose operators cannot be
/// user-overloaded.
fn primitive_type(ty: &ra_ap_syntax::ast::Type) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    const PRIMITIVES: [&str; 17] = [
        "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32",
        "i64", "i128", "isize", "f32", "f64",
    ];
    match ty {
        ast::Type::PathType(path) => {
            PRIMITIVES.contains(&path.syntax().text().to_string().as_str())
        }
        ast::Type::RefType(reference) => {
            reference.mut_token().is_none() && reference.ty().is_some_and(|ty| primitive_type(&ty))
        }
        ast::Type::ParenType(inner) => inner.ty().is_some_and(|ty| primitive_type(&ty)),
        _ => false,
    }
}

/// Whether `expr` has a primitive type the owner's syntax establishes: a
/// literal, a cast, a parameter in `primitive_params`, or `!`, `%` / `/` by a
/// positive literal, or a parenthesis over one.
fn primitive_operand(expr: Option<ra_ap_syntax::ast::Expr>, primitive_params: &[String]) -> bool {
    use ra_ap_syntax::ast::{self, ArithOp, BinaryOp, HasGenericArgs};
    match expr {
        Some(ast::Expr::Literal(_) | ast::Expr::CastExpr(_)) => true,
        Some(ast::Expr::ParenExpr(inner)) => primitive_operand(inner.expr(), primitive_params),
        Some(ast::Expr::PathExpr(path)) => path
            .path()
            .filter(|path| path.qualifier().is_none())
            .and_then(|path| path.segment())
            .filter(|segment| segment.generic_arg_list().is_none())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| {
                let name = name.text().to_string();
                primitive_params.contains(&name)
            }),
        Some(ast::Expr::PrefixExpr(prefix)) => {
            prefix.op_kind() == Some(ast::UnaryOp::Not)
                && primitive_operand(prefix.expr(), primitive_params)
        }
        Some(ast::Expr::BinExpr(binary)) => match binary.op_kind() {
            Some(BinaryOp::CmpOp(_) | BinaryOp::LogicOp(_)) => true,
            Some(BinaryOp::ArithOp(ArithOp::Rem | ArithOp::Div)) => {
                primitive_operand(binary.lhs(), primitive_params)
                    && matches!(binary.rhs(), Some(ast::Expr::Literal(literal)) if positive_decimal(&literal))
            }
            _ => false,
        },
        _ => false,
    }
}

/// Whether `expr`, one node of a [`pure_if_chain_condition`] chain outside its
/// changed condition, is a shape that cannot panic on primitive operands:
/// a literal, path, field, cast, parenthesis, block or `if`, `&&` / `||`,
/// and, over [`primitive_operand`]s only (#17276: a user `PartialEq`,
/// `PartialOrd`, `Not` or `Rem` can panic), a comparison, `!`, or `%` / `/`
/// by a positive decimal literal. Indexing, other arithmetic (overflow,
/// underflow, division by a computed value), unary minus and deref refuse.
fn panic_free_chain_expr(expr: &ra_ap_syntax::ast::Expr, primitive_params: &[String]) -> bool {
    use ra_ap_syntax::ast::{self, ArithOp, BinaryOp};
    match expr {
        ast::Expr::Literal(_)
        | ast::Expr::PathExpr(_)
        | ast::Expr::ParenExpr(_)
        | ast::Expr::FieldExpr(_)
        | ast::Expr::CastExpr(_)
        | ast::Expr::BlockExpr(_)
        | ast::Expr::IfExpr(_) => true,
        ast::Expr::PrefixExpr(_) => primitive_operand(Some(expr.clone()), primitive_params),
        ast::Expr::BinExpr(binary) => match binary.op_kind() {
            Some(BinaryOp::LogicOp(_)) => true,
            Some(BinaryOp::CmpOp(_)) => {
                primitive_operand(binary.lhs(), primitive_params)
                    && primitive_operand(binary.rhs(), primitive_params)
            }
            Some(BinaryOp::ArithOp(ArithOp::Rem | ArithOp::Div)) => {
                primitive_operand(Some(expr.clone()), primitive_params)
            }
            _ => false,
        },
        _ => false,
    }
}

/// A decimal integer literal greater than zero (`2`, `1_000u32`).
fn positive_decimal(literal: &ra_ap_syntax::ast::Literal) -> bool {
    use ra_ap_syntax::AstNode;
    let text = literal.syntax().text().to_string();
    let digits: String = text
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '_')
        .filter(|ch| *ch != '_')
        .collect();
    let rest = text.trim_start_matches(|ch: char| ch.is_ascii_digit() || ch == '_');
    (rest.is_empty() || rest.starts_with(['u', 'i']))
        && digits.parse::<u128>().is_ok_and(|value| value > 0)
}

fn oracle_discriminates_seam(seam: &RepoSeam, oracle: &super::facts::OracleFact) -> bool {
    // #11111: a return-value seam whose changed expression constructs an exact
    // `Err(Type::Variant)` is the same behavior the error-variant seam over
    // that span grades, so an exact error-variant pin naming that variant
    // discriminates it too (equalizes the two seams; only ever lowers repair
    // actionability). Any other oracle kind keeps the ordinary kind rule.
    if seam.kind() == SeamKind::ReturnValue && matches!(oracle.kind, OracleKind::ExactErrorVariant)
    {
        return exact_err_return_matches_error_pin(seam, &oracle.text);
    }
    if !success_payload_assertion_can_see_return_arm(seam, oracle) {
        return false;
    }
    if !oracle_kind_matches_seam(seam, &oracle.kind) {
        return false;
    }
    if seam.kind() == SeamKind::FieldConstruction {
        // #8120/#8121: snapshot syntax and a matching field spelling do not
        // bind expected bytes or that field's receiver to the owner's result.
        // Preserve the existing expect-test equality operand admission; other
        // snapshot field observations remain unconfirmed until a producer
        // establishes that binding, even when configured strength is higher.
        if matches!(oracle.kind, OracleKind::Snapshot)
            && !crate::analysis::classify::is_inline_expect_snapshot(oracle)
        {
            return false;
        }
        return field_construction_oracle_matches_seam_field(seam, &oracle.text);
    }
    if matches!(oracle.kind, OracleKind::GuardedResultMatch) {
        // #3731 review: a guarded Result match discriminates only when its
        // exact pin names the seam's changed variant — the same rule as the
        // reveal-side confirmation gate. A sibling-variant or type-only pin
        // never discriminates. The fact's Ok-arm observation decision rides
        // along for success-payload return-value seams (RIPR-SPEC-0175).
        return guarded_result_oracle_matches_seam_variant(
            seam,
            &oracle.text,
            oracle.ok_value_observed,
        );
    }
    if seam.kind() != SeamKind::ErrorVariant {
        return true;
    }
    // ErrorVariant seam: require variant-level structural match.
    error_variant_oracle_matches_seam_variant(seam, &oracle.text)
}

fn collection_state_write_oracle_kind(kind: &OracleKind) -> bool {
    matches!(
        kind,
        OracleKind::ExactValue
            | OracleKind::WholeObjectEquality
            | OracleKind::Snapshot
            | OracleKind::RelationalCheck
    )
}

/// The scrutinee callee embedded in a synthesized guarded-Result-match
/// oracle text (`match <path>(..) { .. }`), when the scrutinee is a BARE
/// single-segment path (#3731 review F20: repo discrimination aligns with
/// the diff-path bare-only rule). A qualified scrutinee
/// (`other_crate::parse`) shares its terminal segment with any same-named
/// owner, so reducing the path to that segment would bind a different
/// entity by token coincidence — qualified scrutinees do not discriminate,
/// and `None` fails closed. `None` also when the text does not embed a
/// recognizable plain-path scrutinee (#3731 review round 4).
fn guarded_oracle_scrutinee_callee(oracle_text: &str) -> Option<&str> {
    let rest = oracle_text.strip_prefix("match ")?;
    let open = rest.find("(..)")?;
    let path = rest[..open].trim();
    let plain = !path.is_empty()
        && path.chars().all(|character| {
            crate::analysis::is_name_letter(character) || character == '_' || character == ':'
        })
        && path.split("::").all(|segment| !segment.is_empty());
    if !plain {
        return None;
    }
    if path.contains("::") {
        return None;
    }
    Some(path)
}

/// The variant pin carried by a synthesized guarded-Result-match oracle
/// text (`... Err(..) => Some(ParseError::InvalidData { .. }) }`): the
/// slice after the `Err(..) =>` template marker — cut before the
/// catch-all template tail when the routing form appended one — reduced
/// to qualified variant paths. Empty when the pin names no variant (a
/// type-only pin), so exact-variant seams fail closed.
fn guarded_oracle_variant_pins(oracle_text: &str) -> Vec<String> {
    use super::classify::enum_variant_values;

    const MARKER: &str = "Err(..) => ";
    let Some(start) = oracle_text.find(MARKER).map(|at| at + MARKER.len()) else {
        return Vec::new();
    };
    let rest = &oracle_text[start..];
    let pin = match rest.find(", _ => ..") {
        Some(end) => &rest[..end],
        None => rest.strip_suffix(" }").unwrap_or(rest),
    };
    enum_variant_values(pin)
}

/// Variant comparison for a `GuardedResultMatch` oracle against an
/// ErrorVariant or ReturnValue seam (#3731 review).
///
/// Callee identity gates everything (#3731 review round 4, F20): the
/// synthesized text embeds the scrutinee path after `match `, and a
/// guarded match over a DIFFERENT callee observes someone else's result no
/// matter which variant it pins. The scrutinee must be BARE and exactly
/// equal to the seam's owner terminal name — a qualified scrutinee whose
/// terminal segment matches (`other_crate::parse` over an owner named
/// `parse`) is the token-coincidence family and never discriminates, the
/// same bare-only rule the reveal side applies; an unrecognizable or
/// qualified scrutinee fails closed.
///
/// - An `ErrorVariant` seam compares the pin against the producer-owned
///   exact variant identity. A payload-shaped identity (constructor or
///   string payloads) fails closed: the synthesized pin masks string
///   contents, so payload equality is not provable.
/// - A `ReturnValue` seam compares pins only when its changed expression
///   constructs an exact `Err(Type::Variant)` (the repo-mode analog of
///   the reveal-side `error_construction_variant` gate); without one, the
///   seam's changed value is the SUCCESS payload and the oracle must
///   report an observing Ok arm (RIPR-SPEC-0175): the routing form (no Ok
///   arm) and a payload-ignoring `Ok(_) => ..` arm never observe a changed
///   Ok value, so they do not discriminate (fail closed, under-credit).
///   The error-side comparisons (an `ErrorVariant` seam, and a
///   `ReturnValue` seam on an exact Err construction) are unchanged — the
///   Err guard is the discriminator there.
fn guarded_result_oracle_matches_seam_variant(
    seam: &RepoSeam,
    oracle_text: &str,
    ok_value_observed: Option<bool>,
) -> bool {
    use super::classify::{changed_error_variant, enum_variant_values, exact_error_variant};
    use crate::analysis::seams::RequiredDiscriminator;

    let Some(owner_terminal) = seam.owner().rsplit("::").next() else {
        return false;
    };
    if guarded_oracle_scrutinee_callee(oracle_text) != Some(owner_terminal) {
        return false;
    }
    let pins = guarded_oracle_variant_pins(oracle_text);
    if pins.is_empty() {
        return false;
    }
    match seam.kind() {
        SeamKind::ErrorVariant => {
            let RequiredDiscriminator::ErrorVariant { variant } = seam.required_discriminator()
            else {
                return false;
            };
            let Some(seam_variant) = exact_error_variant(variant) else {
                let candidate = variant.trim();
                let values = enum_variant_values(candidate);
                if values.len() == 1 && values[0] == candidate {
                    return pins.iter().any(|pin| pin == candidate);
                }
                return false;
            };
            pins.iter().any(|pin| pin == &seam_variant)
                && tuple_variant_payload_oracle_matches_seam(seam, oracle_text)
        }
        // The shared identity owner (#6695): an `ok_or(Type::Variant)?`
        // seam compares pins the same way an `Err(Type::Variant)` one does.
        // The owner error-type gate (#6915) is deliberately not applied
        // here: pins are typed to the owner's error, so a From-converted
        // variant can only fail to match, while a `None` would fall through
        // to the Ok-payload arm below and could credit the error line.
        _ => match changed_error_variant(seam.expression()) {
            Some(seam_variant) => {
                pins.iter().any(|pin| pin == &seam_variant)
                    && tuple_variant_payload_oracle_matches_seam(seam, oracle_text)
            }
            // The seam's changed value is the SUCCESS payload: the oracle
            // must report an observing Ok arm (RIPR-SPEC-0175) — `None`
            // (not a guarded fact) and `Some(false)` both fail closed.
            None => ok_value_observed == Some(true),
        },
    }
}

/// The `self` field a field-write seam (`self.count += 1`) requires a test to
/// check (#11398). `None` for every other seam, including a constructed field.
/// A write seam's field is graded only by the exact-read rule, never by the
/// by-name match that a constructed field uses.
fn written_field(seam: &RepoSeam) -> Option<&str> {
    use crate::analysis::seams::RequiredDiscriminator;

    if seam.kind() != SeamKind::FieldConstruction
        || crate::analysis::classify::field_assignment_target(seam.expression()).is_none()
    {
        return None;
    }
    match seam.required_discriminator() {
        RequiredDiscriminator::FieldValue { field } => Some(field.as_str()),
        _ => None,
    }
}

/// Whether `test` never reads after the owner call in a default run: an
/// `#[ignore]`d test does not run, and a `#[should_panic]` test passes by
/// panicking before its read.
fn test_may_skip_read(test: &TestSummary) -> bool {
    is_ignored(test) || is_should_panic(test)
}

fn field_construction_oracle_matches_seam_field(seam: &RepoSeam, oracle_text: &str) -> bool {
    use crate::analysis::seams::RequiredDiscriminator;

    if written_field(seam).is_some() {
        return false;
    }

    let RequiredDiscriminator::FieldValue { field } = seam.required_discriminator() else {
        return false;
    };
    let Some(field_name) = record_field_name(field) else {
        return false;
    };
    let oracle = strip_comments_and_strings(oracle_text);
    code_contains_member_field(&oracle, field_name)
        || code_contains_record_field(&oracle, field_name)
}

fn record_field_name(field_expression: &str) -> Option<&str> {
    let candidate = field_expression
        .split_once(':')
        .map_or(field_expression, |(field, _value)| field)
        .trim();
    let candidate = candidate.strip_prefix("r#").unwrap_or(candidate);
    (!candidate.is_empty()
        && candidate
            .chars()
            .all(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
        && candidate
            .chars()
            .next()
            .is_some_and(|ch| ch == '_' || ch.is_alphabetic()))
    .then_some(candidate)
}

fn code_contains_member_field(code: &str, field: &str) -> bool {
    let pattern = format!(".{field}");
    code.match_indices(&pattern).any(|(start, _)| {
        let after = code[start + pattern.len()..].chars().next();
        after.is_none_or(|ch| ch != '_' && !crate::analysis::is_name_letter(ch))
    })
}

fn code_contains_record_field(code: &str, field: &str) -> bool {
    code.match_indices(field).any(|(start, _)| {
        let before = code[..start].chars().next_back();
        if before.is_some_and(|ch| ch == '_' || crate::analysis::is_name_letter(ch)) {
            return false;
        }
        let after = code[start + field.len()..].trim_start();
        after.starts_with(':')
    })
}

/// Returns true when the oracle text structurally pins the same error variant
/// as the seam requires.
///
/// The seam variant is extracted from `RequiredDiscriminator::ErrorVariant { variant }`.
/// The producer normally stores the bare exact variant identity (such as
/// `"MyError::TooLarge"`). Constructor and string-payload expressions that do
/// not contain an enum variant retain their source text and use the dedicated
/// payload matcher instead. The assertion variant is extracted from the oracle
/// text using the same `exact_error_variant` + `enum_variant_values` parsers.
///
/// Fail-closed: exact-variant seams return `false` when either identity cannot
/// be parsed or the identities differ. Payload-shaped seams may use the
/// dedicated exact payload matcher; arbitrary opaque text never establishes a
/// discriminator by itself.
fn error_variant_oracle_matches_seam_variant(seam: &RepoSeam, oracle_text: &str) -> bool {
    use super::classify::{enum_variant_values, exact_error_variant};
    use crate::analysis::seams::RequiredDiscriminator;

    // Extract the seam's required variant from the producer-owned identity.
    let seam_variant = match seam.required_discriminator() {
        RequiredDiscriminator::ErrorVariant { variant } => {
            if let Some(value) = exact_error_variant(variant) {
                value
            } else {
                let candidate = variant.trim();
                let values = enum_variant_values(candidate);
                if values.len() == 1 && values[0] == candidate {
                    candidate.to_string()
                } else {
                    return error_constructor_payload_oracle_matches_seam(variant, oracle_text)
                        || error_string_payload_oracle_matches_seam(variant, oracle_text);
                }
            }
        }
        _ => return false,
    };

    // Credit only when the oracle names the seam's exact variant.
    if !oracle_names_error_variant(oracle_text, &seam_variant) {
        return false;
    }
    // Tuple-variant payload guard (#3244 review): when the seam expression
    // constructs the variant with string-literal payloads, the oracle must
    // construct the same path with the same literals. Naming the variant
    // while observing a different payload is identity coincidence, not
    // discrimination — the token-coincidence over-credit family. Seams whose
    // payloads carry no string literals stay identity-creditable: there is
    // nothing statically observable to compare.
    tuple_variant_payload_oracle_matches_seam(seam, oracle_text)
}

/// True when the oracle assertion text names `seam_variant` as the error
/// variant it pins.
fn oracle_names_error_variant(oracle_text: &str, seam_variant: &str) -> bool {
    use super::classify::{enum_variant_values, exact_error_variant};

    // Extract the variant(s) named in the oracle assertion text.
    // For `assert_eq!(err, MyError::Negative)` there is no `Err(` in the text,
    // so we use `enum_variant_values` directly on the full oracle text.
    let oracle_variants = if oracle_text.contains("Err(") {
        // Classic inline form: `assert_matches!(result, Err(MyError::Negative))`
        match exact_error_variant(oracle_text) {
            Some(v) => vec![v],
            None => return false,
        }
    } else {
        // Unwrap_err-bound form: `assert_eq!(err, MyError::Negative)`
        enum_variant_values(oracle_text)
    };
    oracle_variants.iter().any(|v| v == seam_variant)
}

/// A `ReturnValue` seam whose changed expression constructs an exact
/// `Err(Type::Variant)` is discriminated by an exact error-variant pin that
/// names that same variant, with the same string-payload guard the
/// error-variant seam applies. Fail-closed: an expression that is not a plain
/// `Err(..)` construction (`.ok_or(..)?`, a success payload) or a pin naming
/// another variant never discriminates.
fn exact_err_return_matches_error_pin(seam: &RepoSeam, oracle_text: &str) -> bool {
    use super::classify::exact_error_variant;

    let Some(seam_variant) = exact_error_variant(seam.expression()) else {
        return false;
    };
    oracle_names_error_variant(oracle_text, &seam_variant)
        && tuple_variant_payload_oracle_matches_seam(seam, oracle_text)
}

/// Payload-level complement to the variant-identity route above. The
/// discriminator was already reduced to the bare variant identity, so the
/// seam's own expression is the payload source; the oracle must construct
/// the same constructor path with the same string literals.
fn tuple_variant_payload_oracle_matches_seam(seam: &RepoSeam, oracle_text: &str) -> bool {
    error_variant_payload_matches(seam.expression(), oracle_text)
}

fn error_variant_payload_matches(construction: &str, oracle_text: &str) -> bool {
    use super::classify::error_constructor_payloads;

    let seam_payloads = error_constructor_payloads(construction);
    if !seam_payloads
        .iter()
        .any(|payload| !payload.string_literals.is_empty())
    {
        return true;
    }
    let oracle_payloads = error_constructor_payloads(oracle_text);
    seam_payloads.iter().any(|seam_payload| {
        !seam_payload.string_literals.is_empty()
            && oracle_payloads.iter().any(|oracle| {
                oracle.path == seam_payload.path
                    && oracle.string_literals == seam_payload.string_literals
            })
    })
}

fn error_constructor_payload_oracle_matches_seam(seam_text: &str, oracle_text: &str) -> bool {
    use super::classify::error_constructor_payloads;

    let seam_payloads = error_constructor_payloads(seam_text);
    let oracle_payloads = error_constructor_payloads(oracle_text);
    seam_payloads
        .iter()
        .filter(|seam| !seam.string_literals.is_empty())
        .any(|seam| {
            oracle_payloads.iter().any(|oracle| {
                oracle.path == seam.path && oracle.string_literals == seam.string_literals
            })
        })
}

fn error_string_payload_oracle_matches_seam(seam_text: &str, oracle_text: &str) -> bool {
    use super::classify::error_result_payload_literal_sets;

    let seam_payloads = error_result_payload_literal_sets(seam_text);
    if seam_payloads.is_empty() {
        return false;
    }
    let oracle_payloads = oracle_string_payload_literal_sets(oracle_text);
    seam_payloads.iter().any(|seam| {
        oracle_payloads
            .iter()
            .any(|oracle| payload_literals_match(seam, oracle))
    })
}

fn oracle_string_payload_literal_sets(oracle_text: &str) -> Vec<Vec<String>> {
    use super::classify::{error_result_payload_literal_sets, rust_string_literals};
    use super::extract::equality_assertion_arguments;

    let result_payloads = error_result_payload_literal_sets(oracle_text);
    if !result_payloads.is_empty() {
        return result_payloads;
    }
    let Some(args) = equality_assertion_arguments(oracle_text) else {
        return Vec::new();
    };
    args.into_iter()
        .take(2)
        .filter_map(|arg| {
            let literals = rust_string_literals(&arg);
            (!literals.is_empty()).then_some(literals)
        })
        .collect()
}

fn payload_literals_match(seam_literals: &[String], oracle_literals: &[String]) -> bool {
    seam_literals
        .iter()
        .filter(|literal| payload_literal_has_fixed_text(literal))
        .any(|seam_literal| {
            oracle_literals
                .iter()
                .filter(|literal| payload_literal_has_fixed_text(literal))
                .any(|oracle_literal| format_literal_matches(seam_literal, oracle_literal))
        })
}

fn format_literal_matches(pattern: &str, observed: &str) -> bool {
    if pattern == observed {
        return true;
    }
    let fragments = format_literal_fixed_fragments(pattern);
    if !fragments.removed_placeholder {
        return false;
    }
    let meaningful = fragments
        .values
        .iter()
        .filter(|fragment| substantial_literal_fragment(fragment))
        .collect::<Vec<_>>();
    if meaningful.is_empty() {
        return false;
    }
    let mut search_from = 0usize;
    let last_index = meaningful.len().saturating_sub(1);
    for (index, fragment) in meaningful.iter().enumerate() {
        let fragment = fragment.as_str();
        let Some(relative) = observed[search_from..].find(fragment) else {
            return false;
        };
        let absolute = search_from + relative;
        if index == 0 && !fragments.starts_with_placeholder && absolute != 0 {
            return false;
        }
        let fragment_end = absolute + fragment.len();
        if index == last_index && !fragments.ends_with_placeholder && fragment_end != observed.len()
        {
            return false;
        }
        search_from = fragment_end;
    }
    true
}

fn payload_literal_has_fixed_text(literal: &str) -> bool {
    format_literal_fixed_fragments(literal)
        .values
        .iter()
        .any(|fragment| fragment.chars().any(|ch| ch.is_alphanumeric()))
}

struct FormatLiteralFragments {
    values: Vec<String>,
    removed_placeholder: bool,
    starts_with_placeholder: bool,
    ends_with_placeholder: bool,
}

fn format_literal_fixed_fragments(pattern: &str) -> FormatLiteralFragments {
    let mut fragments = Vec::new();
    let mut current = String::new();
    let mut removed_placeholder = false;
    let mut saw_content = false;
    let mut starts_with_placeholder = false;
    let mut ends_with_placeholder = false;
    let mut chars = pattern.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                if matches!(chars.peek(), Some('{')) {
                    let _ = chars.next();
                    current.push('{');
                    saw_content = true;
                    ends_with_placeholder = false;
                    continue;
                }
                if !current.is_empty() {
                    fragments.push(std::mem::take(&mut current));
                }
                if !saw_content {
                    starts_with_placeholder = true;
                }
                saw_content = true;
                removed_placeholder = true;
                ends_with_placeholder = true;
                for inner in chars.by_ref() {
                    if inner == '}' {
                        break;
                    }
                }
            }
            '}' => {
                if matches!(chars.peek(), Some('}')) {
                    let _ = chars.next();
                    current.push('}');
                    saw_content = true;
                    ends_with_placeholder = false;
                }
            }
            _ => {
                current.push(ch);
                saw_content = true;
                ends_with_placeholder = false;
            }
        }
    }
    if !current.is_empty() {
        fragments.push(current);
    }
    FormatLiteralFragments {
        values: fragments,
        removed_placeholder,
        starts_with_placeholder,
        ends_with_placeholder,
    }
}

fn substantial_literal_fragment(fragment: &str) -> bool {
    fragment.chars().filter(|ch| ch.is_alphanumeric()).count() >= 8
}

/// Returns true when `oracle_kind` is an acceptable discriminator for `seam_kind`.
///
/// This is the single source of truth for the kind-matching rule used by both
/// the grader (via `oracle_kind_matches_seam`) and the exemplar selector in
/// `output::agent_seam_packets::nearest_strong_test_to_imitate`.
/// Do not duplicate this rule — call this function instead.
pub(crate) fn oracle_kind_matches_seam_kind(seam_kind: SeamKind, oracle_kind: &OracleKind) -> bool {
    match seam_kind {
        SeamKind::PredicateBoundary | SeamKind::MatchArm | SeamKind::FieldConstruction => matches!(
            oracle_kind,
            OracleKind::ExactValue
                | OracleKind::WholeObjectEquality
                | OracleKind::Snapshot
                | OracleKind::RelationalCheck
        ),
        // #3731 review: a guarded Result match observes the owner's
        // returned `Result` — the sink a return-value seam changes through.
        // Kind matching admits it; `oracle_discriminates_seam` applies the
        // exact-variant comparison where the seam carries one.
        SeamKind::ReturnValue => matches!(
            oracle_kind,
            OracleKind::ExactValue
                | OracleKind::WholeObjectEquality
                | OracleKind::Snapshot
                | OracleKind::RelationalCheck
                | OracleKind::GuardedResultMatch
        ),
        // #3731 review: a guarded match's Err-arm pin is an error
        // discriminator; the exact-variant comparison happens in
        // `oracle_discriminates_seam` (a sibling-variant or type-only pin
        // never discriminates).
        SeamKind::ErrorVariant => matches!(
            oracle_kind,
            OracleKind::ExactErrorVariant | OracleKind::GuardedResultMatch
        ),
        SeamKind::SideEffect | SeamKind::CallPresence => {
            matches!(oracle_kind, OracleKind::MockExpectation)
        }
    }
}

fn oracle_kind_matches_seam(seam: &RepoSeam, oracle: &OracleKind) -> bool {
    oracle_kind_matches_seam_kind(seam.kind(), oracle)
}

pub(crate) fn oracle_semantics_for(
    kind: &OracleKind,
    strength: &OracleStrength,
    seam_kind: SeamKind,
) -> OracleSemantics {
    let semantics = oracle_semantics_by_kind(kind, strength, seam_kind);
    // #3731 review (coderabbit): an upgrade suggestion contradicts the
    // strength it accompanies — a STRONG oracle already discriminates, so
    // suggesting an upgrade would tell the reader the evidence is weaker
    // than the field just stated. Medium-or-below keeps the suggestion.
    if matches!(strength, OracleStrength::Strong) {
        return OracleSemantics {
            upgrade_suggestion: None,
            ..semantics
        };
    }
    semantics
}

/// The returned-struct wording of a field seam's upgrade suggestion.
const FIELD_CONSTRUCTION_UPGRADE: &str =
    "assert the specific output field that carries the changed behavior";

/// [`oracle_semantics_for`] for one seam (#11726). A field write in a method
/// (`self.count += 1`) has no returned struct, so its upgrade suggestion names
/// where the written field is read instead, through the same
/// `field_write_read` the hover and the agent packet use.
pub(crate) fn oracle_semantics_for_seam(
    kind: &OracleKind,
    strength: &OracleStrength,
    seam: &RepoSeam,
) -> OracleSemantics {
    let mut semantics = oracle_semantics_for(kind, strength, seam.kind());
    if semantics.upgrade_suggestion.as_deref() == Some(FIELD_CONSTRUCTION_UPGRADE)
        && let Some(read) = crate::analysis::field_write_read(seam)
    {
        semantics.upgrade_suggestion = Some(field_write_upgrade(read).to_string());
    }
    semantics
}

fn field_write_upgrade(read: crate::analysis::FieldWriteRead) -> &'static str {
    match read {
        crate::analysis::FieldWriteRead::Receiver => {
            "assert the changed field on the value the method was called on"
        }
        crate::analysis::FieldWriteRead::CallResult => {
            "assert the changed field on the value the method call returns"
        }
        crate::analysis::FieldWriteRead::Unspecified => {
            "assert the changed field after the call that writes it"
        }
    }
}

fn oracle_semantics_by_kind(
    kind: &OracleKind,
    strength: &OracleStrength,
    seam_kind: SeamKind,
) -> OracleSemantics {
    if pins_other_arm(kind, strength) {
        return OracleSemantics {
            observes: "an exact error variant, on a different arm than this seam's returned value"
                .to_string(),
            missing: "an observable discriminator for this seam".to_string(),
            upgrade_suggestion: Some(upgrade_suggestion_for_seam(seam_kind).to_string()),
        };
    }
    if matches!(strength, OracleStrength::None) {
        return OracleSemantics {
            observes: "no recognized test oracle".to_string(),
            missing: "an observable discriminator for this seam".to_string(),
            upgrade_suggestion: Some(upgrade_suggestion_for_seam(seam_kind).to_string()),
        };
    }

    match kind {
        OracleKind::ExactValue => OracleSemantics {
            observes: "the exact value or value pattern asserted by the test".to_string(),
            missing: "no obvious value-shape discriminator gap under static scope".to_string(),
            upgrade_suggestion: None,
        },
        OracleKind::ExactErrorVariant => OracleSemantics {
            observes: "the exact error variant".to_string(),
            missing: "error payload details if the changed behavior depends on payload".to_string(),
            upgrade_suggestion: Some(
                "assert the payload inside the matched error variant when payload behavior changed"
                    .to_string(),
            ),
        },
        OracleKind::WholeObjectEquality => OracleSemantics {
            observes: "whole output object equality".to_string(),
            missing:
                "field-specific intent only if the whole-object assertion is too broad to review"
                    .to_string(),
            upgrade_suggestion: None,
        },
        OracleKind::Snapshot => OracleSemantics {
            observes: "a snapshot of rendered or debug output".to_string(),
            missing: "a small explicit discriminator if the snapshot is too broad to review"
                .to_string(),
            upgrade_suggestion: Some(
                "add an exact assertion for the changed field or value when the snapshot is broad"
                    .to_string(),
            ),
        },
        OracleKind::RelationalCheck => OracleSemantics {
            observes: "a partial relationship or broad predicate about the result".to_string(),
            missing: "the exact changed value or boundary discriminator".to_string(),
            upgrade_suggestion: Some(upgrade_suggestion_for_seam(seam_kind).to_string()),
        },
        OracleKind::BroadError => OracleSemantics {
            observes: "some error occurred".to_string(),
            missing:
                "the exact error variant or payload that would discriminate the changed behavior"
                    .to_string(),
            upgrade_suggestion: Some(upgrade_suggestion_for_seam(seam_kind).to_string()),
        },
        OracleKind::SmokeOnly => OracleSemantics {
            observes: "the call completed or returned a broad ok/some/none shape".to_string(),
            missing: "the output value, error variant, field, effect, or call discriminator"
                .to_string(),
            upgrade_suggestion: Some(upgrade_suggestion_for_seam(seam_kind).to_string()),
        },
        OracleKind::MockExpectation => OracleSemantics {
            observes: "an expected call, event, state write, or persistence effect".to_string(),
            missing:
                "effect payload, count, order, or state details if those discriminate the behavior"
                    .to_string(),
            upgrade_suggestion: None,
        },
        OracleKind::GuardedResultMatch => OracleSemantics {
            observes: "the callee's returned Result through a guarded Ok/Err match".to_string(),
            missing:
                "an exact error-variant pin in the Err guard when only the error type is pinned"
                    .to_string(),
            upgrade_suggestion: Some(
                "pin the exact error variant inside the Err guard with matches! or assert_matches!"
                    .to_string(),
            ),
        },
        OracleKind::Unknown => OracleSemantics {
            observes: "no recognized concrete oracle shape".to_string(),
            missing: "a discriminator assertion for the seam's observable behavior".to_string(),
            upgrade_suggestion: Some(upgrade_suggestion_for_seam(seam_kind).to_string()),
        },
    }
}

fn upgrade_suggestion_for_seam(seam_kind: SeamKind) -> &'static str {
    match seam_kind {
        SeamKind::PredicateBoundary => {
            "add an exact returned-value assertion at the missing boundary value"
        }
        SeamKind::ErrorVariant => "assert the exact error variant with matches! or assert_matches!",
        SeamKind::ReturnValue => "add an exact returned-value assertion for the changed output",
        SeamKind::FieldConstruction => FIELD_CONSTRUCTION_UPGRADE,
        SeamKind::SideEffect => {
            "assert the event, state write, persistence effect, or mock expectation payload"
        }
        SeamKind::MatchArm => "assert the exact enum or value produced by the changed match arm",
        SeamKind::CallPresence => "assert the expected call happened with the relevant arguments",
    }
}

fn related_test_grip<'a>(
    seam: &RepoSeam,
    test: &'a TestSummary,
    reason: RelationReason,
    indexed_non_function_owner: bool,
    context: &CompactGripContext<'_>,
    (kind, strength, contradiction): related_tests::BestOracle,
    validated_targets: &mut HashMap<&'a Path, bool>,
) -> RelatedTestGrip {
    let summary = if let Some(contradiction) = contradiction {
        contradiction
    } else if pins_other_arm(&kind, &strength) {
        "exact error-variant assertion on a different arm than this seam's returned value"
            .to_string()
    } else if matches!(strength, OracleStrength::None) {
        "no oracle in test body".to_string()
    } else {
        match kind {
            OracleKind::ExactValue => "exact value assertion".to_string(),
            OracleKind::ExactErrorVariant => "exact error-variant assertion".to_string(),
            OracleKind::WholeObjectEquality => "whole-object equality".to_string(),
            OracleKind::Snapshot => "snapshot oracle".to_string(),
            OracleKind::RelationalCheck => "relational check".to_string(),
            OracleKind::BroadError => "is_err / broad-error assertion".to_string(),
            OracleKind::SmokeOnly => "smoke-only assertion".to_string(),
            OracleKind::MockExpectation => "mock expectation".to_string(),
            OracleKind::GuardedResultMatch => "guarded Result match".to_string(),
            OracleKind::Unknown => "no recognised oracle".to_string(),
        }
    };
    let confidence = reason.confidence();
    RelatedTestGrip {
        assertion_targets_non_function: (reason == RelationReason::AssertionTargetAffinity)
            .then_some(indexed_non_function_owner),
        test_name: test.name.clone(),
        file: test.file.clone(),
        line: test.start_line,
        test_target: test_target_evidence_memo(context, seam, test, reason, validated_targets),
        oracle_kind: kind,
        oracle_strength: strength,
        evidence_summary: summary,
        relation_reason: reason,
        relation_confidence: confidence,
    }
}

#[cfg(test)]
fn test_target_evidence(
    context: &CompactGripContext<'_>,
    seam: &RepoSeam,
    test: &TestSummary,
    relation: RelationReason,
) -> Option<TestTargetEvidence> {
    test_target_evidence_memo(context, seam, test, relation, &mut HashMap::new())
}

/// [`test_target_evidence`] with the caller's per-seam verdicts for
/// `(test file, seam file)` admissions, so the filesystem fingerprint of a
/// shared test file is read once per seam, not once per test.
fn test_target_evidence_memo<'a>(
    context: &CompactGripContext<'_>,
    seam: &RepoSeam,
    test: &'a TestSummary,
    relation: RelationReason,
    validated_targets: &mut HashMap<&'a Path, bool>,
) -> Option<TestTargetEvidence> {
    let index = context.index;
    let function = context.unique_evidence_function(&test.file, &test.name, test.start_line)?;
    let authority = index.workspace_authority.as_ref()?;
    let valid = match validated_targets.get(test.file.as_path()) {
        Some(valid) => *valid,
        None => {
            let valid = context
                .indexed_source_digest(&test.file)
                .is_some_and(|digest| {
                    authority.validates_target_digest_with_pass(
                        &test.file,
                        seam.file(),
                        &digest,
                        context.pass_filesystem_currentness(),
                    )
                });
            validated_targets.insert(test.file.as_path(), valid);
            valid
        }
    };
    if !valid {
        return None;
    }
    Some(TestTargetEvidence::from_index(
        function.id.clone(),
        function.file.clone(),
        function.start_line,
        if function.file == seam.file() || context.is_default_unit_test_file(&function.file) {
            TestKind::InlineUnit
        } else if crate::analysis::workspace::is_declared_cargo_test_surface_in(
            &index.member_crates,
            &function.file,
        ) {
            TestKind::DeclaredIntegration
        } else {
            TestKind::Integration
        },
        relation,
        authority.workspace_identity.clone(),
    ))
}

/// The strongest oracle a related test may still claim for `seam`, with the
/// static-contradiction disclosure when that oracle is a statically
/// contradicted equality assertion (#6026): such an oracle keeps Weak
/// strength and names the contradiction in the receipt instead of crediting
/// the mutant's asserted value as observed.
fn best_oracle(
    test: &TestSummary,
    pins: &SeamOraclePins<'_>,
    pin_syntax: &crate::analysis::classify::OwnerPinSyntax,
) -> (OracleKind, OracleStrength, Option<String>) {
    let (seam, owner_fn, index) = (pins.seam, pins.owner, pins.index);
    let mut best_kind = OracleKind::Unknown;
    let mut best_strength = OracleStrength::None;
    let mut best_contradiction = None;
    let mut best_matching_kind = OracleKind::Unknown;
    let mut best_matching_strength = OracleStrength::None;
    let mut best_matching_contradiction = None;
    let mut skipped_error_pin = false;
    for oracle in &test.assertions {
        if !collection_assertion_admitted(seam, oracle, test, index, pin_syntax) {
            continue;
        }
        if !error_pin_can_see_return_value(seam, oracle) {
            skipped_error_pin = true;
            continue;
        }
        if !success_payload_assertion_can_see_return_arm(seam, oracle) {
            continue;
        }
        let (strength, contradiction) = effective_oracle_strength(
            owner_fn,
            oracle,
            test,
            pins.boolean.as_ref(),
            index,
            pin_syntax,
        );
        // #12836: the classify stage grades a strong or medium oracle weak when
        // it does not pin this error-variant seam's own variant (`kind-match
        // false`). An exact pin on a sibling variant gets the same grade here,
        // so the record and the stage cannot disagree about one assertion.
        // Only the exact pin and a guarded `Result` match (#12897), which
        // `oracle_discriminates_seam_in_test` reads by the same variant rule:
        // a broad `is_err()` keeps the strength the operator configured for it
        // (`oracles.broad_error_strength`).
        let strength = if seam.kind() == SeamKind::ErrorVariant
            && matches!(
                oracle.kind,
                OracleKind::ExactErrorVariant | OracleKind::GuardedResultMatch
            )
            && matches!(strength, OracleStrength::Strong | OracleStrength::Medium)
            && !oracle_discriminates_seam_in_test(
                seam, oracle, test, owner_fn, index, pin_syntax, None,
            ) {
            OracleStrength::Weak
        } else {
            strength
        };
        // #14496 / #15071: the per-test record and discriminate stage must
        // agree when the call misses this branch or masks the owner value.
        let strength = if matches!(strength, OracleStrength::Strong | OracleStrength::Medium)
            && (branch_gate_withholds(seam, oracle, test, owner_fn, index)
                || owner_value_is_masked(oracle, test, pins))
        {
            OracleStrength::Weak
        } else {
            strength
        };
        if strength.rank() > best_strength.rank() {
            best_strength = strength.clone();
            best_kind = oracle.kind.clone();
            best_contradiction = contradiction.clone();
        } else if strength.rank() == best_strength.rank()
            && oracle_kind_matches_seam(seam, &oracle.kind)
        {
            best_kind = oracle.kind.clone();
            best_contradiction = contradiction.clone();
        }
        if seam.kind() == SeamKind::FieldConstruction
            && oracle_discriminates_seam_in_test(
                seam,
                oracle,
                test,
                owner_fn,
                index,
                pin_syntax,
                pins.field.as_ref(),
            )
            && strength.rank() > best_matching_strength.rank()
        {
            best_matching_strength = strength;
            best_matching_kind = oracle.kind.clone();
            best_matching_contradiction = contradiction;
        }
    }
    if seam.kind() == SeamKind::FieldConstruction && best_matching_strength != OracleStrength::None
    {
        (
            best_matching_kind,
            best_matching_strength,
            best_matching_contradiction,
        )
    } else if skipped_error_pin && matches!(best_strength, OracleStrength::None) {
        // #12734: the test does assert an exact error variant, on an arm this
        // returned-value seam does not return. Publish that, not "no oracle".
        (OracleKind::ExactErrorVariant, OracleStrength::None, None)
    } else {
        (best_kind, best_strength, best_contradiction)
    }
}

// Look up the callee and its delimiters in code only. The shared comma
// splitter keeps the original arguments for value resolution (#21770).
fn call_arguments(text: &str, callee: &str) -> Option<Vec<String>> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let start = named_call_open_paren_index(&masked, callee)?;
    let inside = delimited_range(&masked, start)?;
    Some(split_top_level_commas(&text[inside]))
}

fn named_call_open_paren_index(text: &str, callee: &str) -> Option<usize> {
    named_call_span(text, callee).map(|(_, open)| open)
}

/// The byte offsets of the callee's name and of its call's `(` for the first
/// call of `callee` in `text`. A turbofish call (`callee::<u8>(..)`) is the
/// same call (#15277), so value and visibility gates read it like the plain
/// spelling instead of leaving it not evaluable.
fn named_call_span(text: &str, callee: &str) -> Option<(usize, usize)> {
    text.match_indices(callee).find_map(|(start, _)| {
        let before = text[..start].chars().next_back();
        if before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_') {
            return None;
        }
        let after_name = start + callee.len();
        let open = after_name + crate::analysis::extract::turbofish_len(&text[after_name..]);
        text[open..].starts_with('(').then_some((start, open))
    })
}

/// Extract literal scalar values from a single call argument.
///
/// Identifiers are intentionally rejected: a value-fact reflects a
/// concrete activation seen at the call site. A bare identifier (e.g.,
/// `amount`, `t`) means the test gets the value through a helper, so
/// the activation is opaque and should not be counted as observed.
fn scalar_values(arg: &str) -> Vec<String> {
    let trimmed = arg.trim().trim_end_matches([',', ';']);
    if trimmed.is_empty() {
        return Vec::new();
    }
    // String / char literal.
    if trimmed.starts_with('"') || trimmed.starts_with('\'') {
        return vec![trimmed.to_string()];
    }
    if let Some(value) = suffixed_decimal_integer_value(trimmed) {
        return vec![value];
    }
    // Numeric literal (optionally negative, decimal, with `_` separators).
    let numeric_body = trimmed.strip_prefix('-').unwrap_or(trimmed);
    if !numeric_body.is_empty()
        && numeric_body
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
        && numeric_body
            .chars()
            .all(|c| c.is_ascii_digit() || c == '_' || c == '.')
    {
        return vec![trimmed.to_string()];
    }
    // Path-shaped enum-variant literal, e.g. `Color::Red` or
    // `AuthError::RevokedToken`. Must contain `::` and otherwise be
    // identifier-shaped.
    if trimmed.contains("::")
        && trimmed
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == ':')
    {
        return vec![trimmed.to_string()];
    }
    Vec::new()
}

/// Preserve the explicit type in source while comparing its numeric value
/// through the same reader as a diff boundary. That reader scans expressions,
/// so first establish one whole decimal integer token, optionally negated.
/// Casts, methods, ranges, exponents and computed expressions do not qualify.
fn suffixed_decimal_integer_value(text: &str) -> Option<String> {
    let suffixes: &[&str] = if text.starts_with('-') {
        &["i8", "i16", "i32", "i64", "i128", "isize"]
    } else {
        &[
            "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
        ]
    };
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let digits = suffixes
        .iter()
        .find_map(|suffix| unsigned.strip_suffix(*suffix))?;
    if !digits.starts_with(|ch: char| ch.is_ascii_digit())
        || !digits
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'_')
    {
        return None;
    }
    numeric_boundary_literal(text)
}

fn sort_value_facts(values: &mut Vec<ValueFact>) {
    values.sort_by(|a, b| {
        a.line
            .cmp(&b.line)
            .then(a.value.cmp(&b.value))
            .then(a.text.cmp(&b.text))
            .then(a.file.cmp(&b.file))
    });
    // File is part of a value's identity (#8389), as in the activation sorter:
    // only exact same-file duplicates collapse, so one test file's fact never
    // hides another file's at the same line.
    values.dedup_by(|a, b| {
        a.file == b.file && a.line == b.line && a.value == b.value && a.text == b.text
    });
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
pub(crate) use tests::panic_marker::panic_marker_test_entries;
