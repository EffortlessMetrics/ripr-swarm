use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

use super::baseline_whole_check::{CheckAbsence, WholeCheckFacts, check_absence};
use crate::app::causal_projection::{CausalDeltaArtifact, insert_canonical_delta_fields};
use crate::output::gate::{GATE_DECISION_KNOWN_STATUSES, GATE_STATUS_CONFIG_ERROR};

const SCHEMA_VERSION: &str = "0.1";
pub(crate) const BASELINE_SCHEMA_VERSION: &str = SCHEMA_VERSION;
const REPORT_KIND: &str = "baseline_debt_delta";
const STATUS: &str = "advisory";
/// Identity authority recorded on a delta item whose current candidate matched
/// a reviewed baseline entry only through the legacy `path:line:static_class`
/// fallback (issue #1964, slice of #1934). Canonical matches never carry this
/// marker: the compatibility match must be impossible to mistake for a
/// canonical identity match.
pub(crate) const BASELINE_MATCH_KIND_LEGACY_PATH_LINE_CLASS: &str = "legacy_path_line_class";
const LIMITS_NOTE: &str = "Advisory baseline debt movement over static RIPR gate evidence; pass/fail remains owned by ripr gate evaluate.";
pub(crate) const DEFAULT_BASELINE_DELTA_OUT: &str = "target/ripr/reports/baseline-debt-delta.json";
pub(crate) const DEFAULT_BASELINE_DELTA_MD_OUT: &str = "target/ripr/reports/baseline-debt-delta.md";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BaselineDeltaInput {
    pub(crate) root: String,
    pub(crate) baseline_path: String,
    pub(crate) current_gate_decision_path: String,
    pub(crate) baseline_json: Result<String, String>,
    pub(crate) current_gate_decision_json: Result<String, String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BaselineDeltaReport {
    root: String,
    inputs: BaselineDeltaInputs,
    baseline: BaselineSummary,
    delta: DeltaCounts,
    items: Vec<DeltaItem>,
    warnings: Vec<String>,
    causal_projection: Option<CausalDeltaArtifact>,
    /// The current side's run-state disclosure, propagated verbatim (#6257).
    /// `None` for complete runs, which carry no limitation envelope.
    run_limitations: Option<Value>,
    analysis_outcome: Option<Value>,
    analysis_scope: Option<Value>,
    /// The current gate decision's `status`, propagated verbatim (#6257
    /// review): a failed evaluation (`config_error`) has no decisions, so
    /// without this the delta presents an empty denominator as complete.
    current_gate_status: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BaselineDeltaInputs {
    baseline: String,
    current_gate_decision: String,
    pr_guidance: Option<String>,
    agent_receipt: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BaselineSummary {
    path: String,
    schema_version: Option<String>,
    entries: usize,
    valid: usize,
    stale: usize,
    invalid: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct DeltaCounts {
    still_present: usize,
    resolved: usize,
    new_policy_eligible: usize,
    acknowledged: usize,
    suppressed: usize,
    stale_baseline_entry: usize,
    invalid_baseline_entry: usize,
    missing_current_input: usize,
    legacy_fallback_match: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DeltaItem {
    bucket: Bucket,
    identity: Identity,
    path: Option<String>,
    line: Option<u64>,
    static_class: Option<String>,
    decision: Option<String>,
    reason: String,
    missing_discriminator: Option<String>,
    suggested_test: SuggestedTest,
    repair: Repair,
    review: Option<ReviewMetadata>,
    /// `Some(legacy_path_line_class)` when the current candidate matched the
    /// reviewed baseline entry only through the legacy fallback (issue #1964).
    /// `None` on every canonical match, so canonical items render exactly as
    /// before the disclosure existed.
    baseline_match_kind: Option<String>,
    /// True exactly when `baseline_match_kind` is the legacy fallback: the
    /// match is a reviewable compatibility event, never silent.
    stale_baseline_warning: bool,
    /// The legacy `path:line:static_class` identity that joined the match.
    matched_legacy_identity: Option<String>,
    /// The current candidate's canonical gap id when it carries one, retained
    /// so `ripr baseline update --migrate-legacy-identities` can replace the
    /// reviewed legacy identity deterministically.
    canonical_replacement_candidate: Option<String>,
    /// The two sides' producing-build identity when a baseline entry went
    /// unmatched across an analyzer-version boundary (issue #7421). `None`
    /// on every same-build item, so canonical renders stay byte-identical.
    analyzer_version_discontinuity: Option<AnalyzerVersionDiscontinuity>,
    /// `Some(reason)` when the baseline entry was absent from current
    /// evidence but its path was outside the current decision's disclosed
    /// analysis scope (issue #9301 F2): the entry is `not_evaluated`, never
    /// `resolved`. `None` on every in-scope item, so those render unchanged.
    not_evaluated: Option<String>,
    /// #14898: `Some("owner_mutants_skip")` when the entry is absent because
    /// the current side withheld its owner by an owner opt-out: the entry is
    /// `suppressed`, never `resolved`. `None` on every other item.
    withheld_by: Option<&'static str>,
}

/// The baseline and current sides' producing analyzer builds for one
/// identity-discontinuity item (issue #7421). `baseline`/`current` are
/// `None` when that side predates `subject.analyzer_version` recording
/// (issue #5474): exactly one recorded side already proves the builds
/// differed.
#[derive(Clone, Debug, Eq, PartialEq)]
struct AnalyzerVersionDiscontinuity {
    baseline: Option<String>,
    current: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct ReviewMetadata {
    reviewed: Option<bool>,
    owner: Option<String>,
    reason: Option<String>,
    created_at: Option<String>,
    review_after: Option<String>,
    source: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct SuggestedTest {
    recommended_test: Option<String>,
    assertion_shape: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Repair {
    action: String,
    verify_command: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Bucket {
    StillPresent,
    Resolved,
    NewPolicyEligible,
    Acknowledged,
    Suppressed,
    StaleBaselineEntry,
    InvalidBaselineEntry,
    MissingCurrentInput,
}

impl Bucket {
    fn as_str(self) -> &'static str {
        match self {
            Self::StillPresent => "still_present",
            Self::Resolved => "resolved",
            Self::NewPolicyEligible => "new_policy_eligible",
            Self::Acknowledged => "acknowledged",
            Self::Suppressed => "suppressed",
            Self::StaleBaselineEntry => "stale_baseline_entry",
            Self::InvalidBaselineEntry => "invalid_baseline_entry",
            Self::MissingCurrentInput => "missing_current_input",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::StillPresent => "Still present",
            Self::Resolved => "Resolved",
            Self::NewPolicyEligible => "New policy-eligible",
            Self::Acknowledged => "Acknowledged",
            Self::Suppressed => "Suppressed",
            Self::StaleBaselineEntry => "Baseline entries not confirmed",
            Self::InvalidBaselineEntry => "Invalid baseline entry",
            Self::MissingCurrentInput => "Missing current input",
        }
    }

    fn order(self) -> u8 {
        match self {
            Self::StillPresent => 0,
            Self::Resolved => 1,
            Self::NewPolicyEligible => 2,
            Self::Acknowledged => 3,
            Self::Suppressed => 4,
            Self::StaleBaselineEntry => 5,
            Self::InvalidBaselineEntry => 6,
            Self::MissingCurrentInput => 7,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Identity {
    canonical_gap_id: Option<String>,
    seam_id: Option<String>,
    source_id: Option<String>,
    id: Option<String>,
    dedupe_key: Option<String>,
    fallback: Option<String>,
    matched_by: Option<String>,
}

impl Identity {
    fn has_stable_value(&self) -> bool {
        self.canonical_gap_id.is_some()
            || self.seam_id.is_some()
            || self.source_id.is_some()
            || self.id.is_some()
            || self.dedupe_key.is_some()
            || self.fallback.is_some()
    }

    fn sort_key(&self) -> String {
        match self
            .canonical_gap_id
            .as_deref()
            .or(self.seam_id.as_deref())
            .or(self.source_id.as_deref())
            .or(self.id.as_deref())
            .or(self.dedupe_key.as_deref())
            .or(self.fallback.as_deref())
        {
            Some(value) => value.to_string(),
            None => String::new(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BaselineRecord {
    identity: Identity,
    path: Option<String>,
    line: Option<u64>,
    static_class: Option<String>,
    decision: Option<String>,
    evidence: Evidence,
    review: Option<ReviewMetadata>,
    /// Repository/root identity preserved when the baseline entry was created
    /// (issue #1964). `None` on entries written before root preservation: those
    /// stay comparable under the documented compatibility window.
    root: Option<String>,
    /// #14898: the changed owner `baseline create` recorded from the gate
    /// decision's `repair_route.changed_owner`. `None` on entries written
    /// before it was recorded.
    changed_owner: Option<String>,
    /// Which evidence the entry was recorded from (#21852).
    source: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CurrentDecision {
    identity: Identity,
    /// The id `ripr check` prints for the same gap. An entry written by
    /// `ripr baseline create --from-check` names the gap by it (#20363).
    check_gap_id: Option<String>,
    moved_from_gap_id: Option<String>,
    /// The row records a seam the tests already catch, so it is not a gap an
    /// entry can still name (#20367).
    already_observed: bool,
    open_ledger_gap: bool,
    path: Option<String>,
    line: Option<u64>,
    static_class: Option<String>,
    decision: String,
    severity: Option<String>,
    gate_reason: Option<String>,
    evidence: Evidence,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Evidence {
    missing_discriminator: Option<String>,
    assertion_shape: Option<String>,
    recommended_test: Option<String>,
    suppressed: bool,
    configured_off: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct BaselineParse {
    schema_version: Option<String>,
    /// Producing-build identity recorded by `baseline create` from the source
    /// gate decision's `subject.analyzer_version` (issue #7421). `None` on
    /// baselines written before build identity was persisted; those cannot
    /// prove same-build continuity and fail safe toward stale disclosure.
    subject_analyzer_version: Option<String>,
    entries: Vec<BaselineRecord>,
    invalid_items: Vec<DeltaItem>,
    warnings: Vec<String>,
    unavailable: bool,
    raw_entries: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct CurrentParse {
    decisions: Vec<CurrentDecision>,
    warnings: Vec<String>,
    unavailable: bool,
    /// Top-level `root` of the current gate-decision report, used to refuse
    /// cross-repository fallback joins (issue #1964).
    root: Option<String>,
    /// The current side's `run_limitations[]`, propagated so a delta derived
    /// from a bounded run never presents as complete (#6257, mirroring the
    /// #5203 gap-ledger propagation). The zero-status guard reads the same
    /// position on the delta it reads on check output.
    run_limitations: Option<Value>,
    /// The current side's typed `analysis_outcome` envelope, propagated for
    /// the same reason: an incomplete producer outcome is an incomplete
    /// denominator, and the delta must not launder it (#6257).
    analysis_outcome: Option<Value>,
    /// The current side's `analysis_scope`, propagated for the same reason: a
    /// `limited_partial_scope` check run discloses its run state here, not in
    /// `run_limitations[]`, so dropping it would drop the disclosure (#6257).
    analysis_scope: Option<Value>,
    /// The current gate decision's `status` verbatim (#6257 review). The
    /// current side is gate-decision shaped, and the gate refuses limited
    /// inputs as `config_error` with empty decisions rather than carrying
    /// a limitation envelope, so the status is the production-live
    /// disclosure that a delta is built from a failed evaluation.
    current_gate_status: Option<String>,
    /// The current gate decision's producing-build identity
    /// (`subject.analyzer_version`, issue #5474). Joined against the
    /// baseline's recorded build so identity loss across an analyzer
    /// upgrade is disclosed, never read as resolved (issue #7421).
    subject_analyzer_version: Option<String>,
    /// Set when the current side is a whole-repository check (#21852).
    whole_check: Option<WholeCheckFacts>,
}

#[derive(Clone, Debug)]
struct CurrentIndexes {
    canonical_gap_id: BTreeMap<String, Vec<usize>>,
    seam_id: BTreeMap<String, Vec<usize>>,
    source_id: BTreeMap<String, Vec<usize>>,
    id: BTreeMap<String, Vec<usize>>,
    dedupe_key: BTreeMap<String, Vec<usize>>,
    fallback: BTreeMap<String, Vec<usize>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum MatchResult {
    Match { index: usize, matched_by: String },
    Ambiguous { matched_by: String, count: usize },
    None,
}

/// The subject the workspace canonical delta must describe (#18061): the
/// PR guidance producer subject the current gate decision recorded, else the
/// checkout's `HEAD` with no base claim.
fn baseline_causal_subject(
    root: &std::path::Path,
    current_gate_decision_json: Result<&String, &String>,
) -> Option<crate::app::causal_projection::CausalDeltaSubject> {
    let recorded = current_gate_decision_json
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| {
            let producer = value
                .get("subject")?
                .get("inputs")?
                .get("pr_guidance")?
                .get("producer_subject")?;
            let base = producer.get("base_sha")?.as_str()?.trim();
            let head = producer.get("head_sha")?.as_str()?.trim();
            (!base.is_empty() && !head.is_empty()).then(|| {
                crate::app::causal_projection::CausalDeltaSubject::new(
                    head.to_string(),
                    Some(base.to_string()),
                )
            })
        });
    recorded.or_else(|| crate::app::causal_projection::CausalDeltaSubject::checkout_head(root))
}

pub(crate) fn build_baseline_delta_report(input: BaselineDeltaInput) -> BaselineDeltaReport {
    let root = std::path::Path::new(&input.root);
    let causal_subject = baseline_causal_subject(root, input.current_gate_decision_json.as_ref());
    let baseline = parse_baseline_records(&input.baseline_path, input.baseline_json);
    let current = parse_current_decisions(
        &input.current_gate_decision_path,
        input.current_gate_decision_json,
    );
    let mut warnings = baseline.warnings.clone();
    warnings.extend(current.warnings.clone());
    let causal_projection = match CausalDeltaArtifact::load(root, causal_subject.as_ref()) {
        Ok(load) => {
            let (projection, ignored) = load.into_parts();
            warnings.extend(ignored);
            projection
        }
        Err(error) => {
            warnings.push(format!(
                "causal comparison artifact is unavailable; causal fields omitted: {error}"
            ));
            None
        }
    };
    let absence_scope = PreparedAnalysisScope::new(current.analysis_scope.as_ref());
    let mut items = baseline.invalid_items.clone();
    let mut matched_current = BTreeSet::new();

    if baseline.unavailable || current.unavailable {
        push_missing_input_items(&baseline, &current, &mut items);
    } else {
        let indexes = build_current_indexes(&current.decisions);
        let entries_per_gap = entries_per_canonical_gap(
            baseline
                .entries
                .iter()
                .map(|record| record.identity.canonical_gap_id.as_deref()),
        );
        for baseline_record in &baseline.entries {
            let matched = match baseline_record
                .identity
                .canonical_gap_id
                .as_deref()
                .and_then(|id| {
                    covered_shared_gap(
                        id,
                        baseline_record
                            .identity
                            .seam_id
                            .as_deref()
                            .and_then(|seam| indexes.seam_id.get(seam).map(Vec::as_slice)),
                        &indexes.canonical_gap_id,
                        &entries_per_gap,
                        &matched_current,
                    )
                }) {
                Some(index) => MatchResult::Match {
                    index,
                    matched_by: shared_gap_selector(
                        &baseline_record.identity,
                        &current.decisions[index].identity,
                    )
                    .to_string(),
                },
                None => match_current_decision(&baseline_record.identity, &indexes),
            };
            match matched {
                MatchResult::Match { index, matched_by } if matched_current.contains(&index) => {
                    let item = stale_item(
                        baseline_record,
                        format!(
                            "Baseline identity also matched a current decision already joined by another baseline entry using {matched_by}."
                        ),
                    );
                    // Every legacy-flagged item has a matching warning (issue
                    // #1964, review): warning consumers must see the same
                    // compatibility events the counter reports.
                    if matched_by == "fallback" {
                        warnings.push(format!(
                            "baseline entry {} also matched an already joined current decision by fallback path/line/static_class; treated as stale, not historical",
                            baseline_record.identity.sort_key()
                        ));
                        items.push(with_legacy_disclosure(
                            item,
                            baseline_record.identity.fallback.clone(),
                            current.decisions[index].identity.canonical_gap_id.clone(),
                        ));
                    } else {
                        items.push(item);
                    }
                }
                MatchResult::Match { index, matched_by } => {
                    let current_decision = &current.decisions[index];
                    // CANONICAL DIVERGENCE (issue #1964): both sides carry a
                    // canonical gap id and they differ, so the fallback join
                    // is stale evidence, not a historical match. The baseline
                    // entry goes stale and the current decision stays
                    // unmatched, so the genuinely new canonical gap surfaces
                    // as new policy-eligible instead of looking historical.
                    if matched_by == "fallback"
                        && let Some(divergence) =
                            canonical_divergence(baseline_record, current_decision)
                    {
                        warnings.push(format!(
                            "baseline entry {} matched current evidence by fallback path/line/static_class but canonical identity diverged ({divergence}); treated as stale, not historical",
                            baseline_record.identity.sort_key()
                        ));
                        items.push(with_legacy_disclosure(
                            stale_item(
                                baseline_record,
                                format!(
                                    "Reviewed baseline identity matched current evidence only by legacy fallback, but the canonical gap id diverged ({divergence}); refresh the baseline identity instead of treating the current gap as historical."
                                ),
                            ),
                            baseline_record.identity.fallback.clone(),
                            current_decision.identity.canonical_gap_id.clone(),
                        ));
                    } else if matched_by != "canonical_gap_id"
                        && let Some(divergence) =
                            canonical_divergence(baseline_record, current_decision)
                    {
                        // The seam id is minted from a byte offset, so an
                        // edited predicate can keep it (#20364).
                        warnings.push(format!(
                            "baseline entry {} matched current evidence by {matched_by} but canonical identity diverged ({divergence}); treated as stale, not historical",
                            baseline_record.identity.sort_key()
                        ));
                        items.push(stale_item(
                            baseline_record,
                            format!(
                                "Reviewed baseline identity matched current evidence by {matched_by}, but the canonical gap id diverged ({divergence}); refresh the baseline identity instead of treating the current gap as historical."
                            ),
                        ));
                    } else if matched_by == "fallback"
                        && let Some(roots) =
                            foreign_root_join(baseline_record, current.root.as_deref())
                    {
                        // FOREIGN ROOT (issue #1964): the reviewed entry was
                        // recorded for another repository. Consuming the
                        // current decision here would launder foreign history
                        // into this repo's delta, so both sides stay visible.
                        warnings.push(format!(
                            "baseline entry {} matched current evidence by fallback path/line/static_class but belongs to another repository root ({roots}); treated as stale, not historical",
                            baseline_record.identity.sort_key()
                        ));
                        items.push(with_legacy_disclosure(
                            stale_item(
                                baseline_record,
                                format!(
                                    "Reviewed baseline identity matched current evidence only by legacy fallback, but it belongs to another repository root ({roots}); the current gap is evaluated on this repository's own history."
                                ),
                            ),
                            baseline_record.identity.fallback.clone(),
                            current_decision.identity.canonical_gap_id.clone(),
                        ));
                    } else {
                        matched_current.insert(index);
                        if matched_by == "fallback" {
                            warnings.push(format!(
                                "baseline entry {} matched current evidence by fallback path/line/static_class",
                                baseline_record.identity.sort_key()
                            ));
                        }
                        items.push(matched_item(baseline_record, current_decision, matched_by));
                    }
                }
                MatchResult::Ambiguous { matched_by, count } => {
                    let item = stale_item(
                        baseline_record,
                        format!(
                            "Baseline identity matched {count} current decisions by {matched_by}; refresh or narrow the baseline identity."
                        ),
                    );
                    // An ambiguous fallback join names no single replacement
                    // candidate, but the legacy identity stays retained and
                    // visible (issue #1964). The stale warning replaces the
                    // generic preserved notice so one join emits one warning.
                    if matched_by == "fallback" {
                        warnings.push(format!(
                            "baseline entry {} matched {count} current decisions by fallback path/line/static_class; treated as stale, not historical",
                            baseline_record.identity.sort_key()
                        ));
                    }
                    items.push(if matched_by == "fallback" {
                        with_legacy_disclosure(
                            item,
                            baseline_record.identity.fallback.clone(),
                            None,
                        )
                    } else {
                        item
                    });
                }
                MatchResult::None => {
                    // #21195: a failed gate run judged nothing, and that is
                    // the reason whatever build made either side and whatever
                    // recorded the entry.
                    if current.current_gate_status.as_deref() == Some(GATE_STATUS_CONFIG_ERROR) {
                        warnings.push(format!(
                            "baseline entry {} is absent from current evidence but not evaluated: {FAILED_GATE_RUN_REASON}",
                            baseline_record.identity.sort_key()
                        ));
                        items.push(not_evaluated_item(
                            baseline_record,
                            FAILED_GATE_RUN_REASON.to_string(),
                        ));
                        continue;
                    }
                    // #21852: an entry recorded from a whole-repository check
                    // is judged by one, and by nothing else.
                    match check_absence(
                        current.whole_check.as_ref(),
                        baseline_record.source.as_deref(),
                        baseline_record.identity.canonical_gap_id.as_deref(),
                        baseline_record.path.as_deref(),
                        (
                            baseline.subject_analyzer_version.as_deref(),
                            current.subject_analyzer_version.as_deref(),
                        ),
                    ) {
                        Some(CheckAbsence::Resolved(reason)) => {
                            let mut item = resolved_item(baseline_record);
                            item.reason = reason;
                            items.push(item);
                            continue;
                        }
                        Some(CheckAbsence::NotEvaluated(reason)) => {
                            warnings.push(format!(
                                "baseline entry {} is absent from current evidence but not evaluated: {reason}",
                                baseline_record.identity.sort_key()
                            ));
                            items.push(not_evaluated_item(baseline_record, reason));
                            continue;
                        }
                        None => {}
                    }
                    // #14898: an entry whose owner the current side withheld
                    // by an owner opt-out is absent because it was opted
                    // out, not because a test now catches it.
                    if let Some(absence) = owner_opt_out_absence(
                        &absence_scope,
                        &AbsentBaselineEntry::of_record(baseline_record),
                    ) {
                        warnings.push(format!(
                            "baseline entry {} is absent from current evidence because {}",
                            baseline_record.identity.sort_key(),
                            absence.reason(),
                        ));
                        items.push(match absence {
                            OwnerOptOutAbsence::Withheld(reason) => {
                                withheld_item(baseline_record, reason)
                            }
                            OwnerOptOutAbsence::Ambiguous(reason) => {
                                not_evaluated_item(baseline_record, reason)
                            }
                        });
                        continue;
                    }
                    // IDENTITY DISCONTINUITY (issue #7421): an unmatched
                    // baseline entry across an analyzer-build boundary is
                    // disclosed as stale, never silently resolved. The join
                    // cannot distinguish "debt fixed" from "identity scheme
                    // changed across analyzer builds" (#7250 is exactly such
                    // a boundary), so the entry keeps the stale-bucket
                    // semantics of the existing fallback-divergence refusal
                    // and carries both sides' builds.
                    //
                    // A baseline that records no build (every `--from-check`
                    // baseline) cannot show that anything changed, so an
                    // entry outside the disclosed scope is reported as that.
                    // A decision that discloses no scope says nothing about the
                    // file, so the missing build stays the reason (#7421).
                    let unevaluated = absence_not_evaluated_reason(
                        &absence_scope,
                        baseline_record.path.as_deref(),
                        baseline_record.changed_owner.as_deref(),
                    );
                    let discontinuity = analyzer_version_discontinuity(
                        baseline.subject_analyzer_version.as_deref(),
                        current.subject_analyzer_version.as_deref(),
                    )
                    .filter(|versions| {
                        versions.baseline.is_some()
                            || unevaluated.is_none()
                            || current.analysis_scope.is_none()
                    });
                    match discontinuity {
                        Some(discontinuity) => {
                            warnings.push(format!(
                                "baseline entry {} is absent from current evidence but {} (baseline `{}` -> current `{}`); treated as stale identity discontinuity, not resolved debt",
                                baseline_record.identity.sort_key(),
                                build_comparison_clause(
                                    discontinuity.baseline.as_deref(),
                                    discontinuity.current.as_deref(),
                                ),
                                disclosed_version(discontinuity.baseline.as_deref()),
                                disclosed_version(discontinuity.current.as_deref()),
                            ));
                            items.push(identity_discontinuity_item(baseline_record, discontinuity));
                        }
                        None => match unevaluated {
                            // ISSUE #9301 F2: absence outside the analyzed
                            // scope is not evidence of resolution.
                            Some(reason) => {
                                warnings.push(format!(
                                    "baseline entry {} is absent from current evidence but not evaluated: {reason}",
                                    baseline_record.identity.sort_key()
                                ));
                                items.push(not_evaluated_item(baseline_record, reason));
                            }
                            None => items.push(resolved_item(baseline_record)),
                        },
                    }
                }
            }
        }

        for (index, current_decision) in current.decisions.iter().enumerate() {
            if !matched_current.contains(&index) {
                items.push(unmatched_current_item(current_decision));
            }
        }
    }

    items.sort_by(|left, right| {
        left.bucket
            .order()
            .cmp(&right.bucket.order())
            .then_with(|| left.path.cmp(&right.path))
            .then_with(|| left.line.cmp(&right.line))
            .then_with(|| left.identity.sort_key().cmp(&right.identity.sort_key()))
    });

    drop(absence_scope);
    collapse_baseline_entry_warnings(&mut warnings);
    let delta = count_items(&items);
    BaselineDeltaReport {
        root: input.root,
        inputs: BaselineDeltaInputs {
            baseline: input.baseline_path.clone(),
            current_gate_decision: input.current_gate_decision_path,
            pr_guidance: None,
            agent_receipt: None,
        },
        baseline: BaselineSummary {
            path: input.baseline_path,
            schema_version: baseline.schema_version,
            entries: baseline.raw_entries,
            valid: baseline.entries.len(),
            stale: delta.stale_baseline_entry,
            invalid: delta.invalid_baseline_entry,
        },
        delta,
        items,
        warnings,
        causal_projection,
        run_limitations: current.run_limitations,
        analysis_outcome: current.analysis_outcome,
        analysis_scope: current.analysis_scope,
        current_gate_status: current.current_gate_status,
    }
}

pub(crate) fn render_baseline_delta_json(report: &BaselineDeltaReport) -> Result<String, String> {
    let mut output = json!({
        "schema_version": SCHEMA_VERSION,
        "tool": "ripr",
        "kind": REPORT_KIND,
        "status": STATUS,
        "root": report.root,
        "inputs": inputs_json(&report.inputs),
        "baseline": baseline_summary_json(&report.baseline),
        "delta": delta_json(&report.delta),
        "items": report
            .items
            .iter()
            .map(|item| item_json(item, report.causal_projection.as_ref()))
            .collect::<Vec<_>>(),
        "warnings": report.warnings,
        "limits_note": LIMITS_NOTE,
    });
    // #6257: additive run-state disclosure, present only when the current
    // side carried it. The limitation positions are the shared vocabulary
    // the zero-status partial-denominator guard (#5251/#6095) reads; the
    // gate status is the production-live disclosure, since gate decisions
    // carry no limitation envelope of their own.
    if let Some(object) = output.as_object_mut() {
        if let Some(outcome) = report.analysis_outcome.as_ref() {
            object.insert("analysis_outcome".to_string(), outcome.clone());
        }
        if let Some(scope) = report.analysis_scope.as_ref() {
            object.insert("analysis_scope".to_string(), scope.clone());
        }
        if let Some(limitations) = report.run_limitations.as_ref() {
            object.insert("run_limitations".to_string(), limitations.clone());
        }
        if let Some(status) = report.current_gate_status.as_ref() {
            object.insert(
                "current_gate_status".to_string(),
                Value::String(status.clone()),
            );
        }
    }
    if let Some(projection) = report.causal_projection.as_ref()
        && let Some(object) = output.as_object_mut()
    {
        projection.insert_comparison_fields(object);
    }
    serde_json::to_string_pretty(&output)
        .map_err(|err| format!("failed to render baseline debt delta JSON: {err}; this is a ripr bug, report it with the command you ran"))
}

pub(crate) fn render_baseline_delta_markdown(report: &BaselineDeltaReport) -> String {
    let mut out = String::new();
    out.push_str("# RIPR Baseline Debt Delta\n\n");
    out.push_str("Status: advisory\n");
    out.push_str(&format!("Baseline: {}\n", report.baseline.path));
    // #6257: the human surface discloses the propagated run state too, so a
    // delta from a limited current run never reads as complete. Absent for
    // complete runs, which carry no limitation envelope.
    if let Some(outcome) = &report.analysis_outcome {
        let complete = outcome
            .get("analysis_complete")
            .and_then(Value::as_bool)
            .map_or_else(|| "not_available".to_string(), |value| value.to_string());
        let kind = outcome
            .pointer("/outcome/kind")
            .and_then(Value::as_str)
            .unwrap_or("not_available");
        out.push_str(&format!(
            "Analysis complete: `{complete}`; analysis outcome: `{kind}`\n"
        ));
        // #9010: a budget-bounded check document says so beside the verdict.
        if outcome.get("document_complete").and_then(Value::as_bool) == Some(false) {
            out.push_str(
                "Document complete: `false` (findings array bounded by the byte budget)\n",
            );
        }
    }
    if let Some(scope) = report
        .analysis_scope
        .as_ref()
        .and_then(|scope| scope.get("run_status"))
        .and_then(Value::as_str)
    {
        out.push_str(&format!(
            "Current run scope (propagated from the current run): `{scope}`\n"
        ));
    }
    // #10166: a gate decision admitted on in-tree inputs only says so beside
    // the scope it resolved entries under; the JSON already carries the field.
    if let Some(scope) = report.analysis_scope.as_ref()
        && scope
            .get("workspace_inputs_compared")
            .and_then(Value::as_str)
            == Some("in_tree_only")
        && let Some(note) = scope.get("workspace_inputs_note").and_then(Value::as_str)
    {
        out.push_str(&format!(
            "Workspace inputs compared (propagated from the current run): `in_tree_only`. {}\n",
            note.replace(['\n', '\r'], " ")
        ));
    }
    if let Some(limitations) = report.run_limitations.as_ref().and_then(Value::as_array) {
        let states = limitations
            .iter()
            .filter_map(|entry| {
                entry
                    .get("run_status")
                    .and_then(Value::as_str)
                    .or_else(|| entry.get("category").and_then(Value::as_str))
            })
            .collect::<Vec<_>>();
        if !states.is_empty() {
            out.push_str(&format!(
                "Run limitations (propagated from the current run): `{}`\n",
                states.join(", ")
            ));
        }
    }
    // The human surface names a failed current evaluation; successful
    // evaluations stay undisclosed (failure-only, unlike the JSON echo).
    if report.current_gate_status.as_deref() == Some(GATE_STATUS_CONFIG_ERROR) {
        out.push_str(
            "Current gate status: `config_error` (evaluation did not complete; counts are not a denominator)\n",
        );
    }
    out.push('\n');
    out.push_str("| Bucket | Count |\n");
    out.push_str("| --- | ---: |\n");
    for bucket in bucket_order() {
        out.push_str(&format!(
            "| {} | {} |\n",
            bucket.title(),
            count_for_bucket(&report.delta, bucket)
        ));
    }

    let new_items = report
        .items
        .iter()
        .filter(|item| item.bucket == Bucket::NewPolicyEligible)
        .take(10)
        .collect::<Vec<_>>();
    if !new_items.is_empty() {
        out.push_str("\nTop new policy-eligible gaps:\n");
        for item in new_items {
            out.push_str(&format!("- {}\n", item_headline(item)));
            if let Some(missing) = item.missing_discriminator.as_deref() {
                out.push_str(&format!("  Missing: {missing}\n"));
            }
            out.push_str("  Action: add a focused test or acknowledge visibly.\n");
        }
    }

    let resolved_items = report
        .items
        .iter()
        .filter(|item| item.bucket == Bucket::Resolved)
        .take(10)
        .collect::<Vec<_>>();
    if !resolved_items.is_empty() {
        out.push_str("\nResolved baseline entries:\n");
        for item in resolved_items {
            out.push_str(&format!("- {}\n", item_headline(item)));
        }
    }

    // Human-visible legacy disclosure (issue #1964): every fallback-only
    // match names the retained legacy identity and the canonical replacement
    // candidate, so the compatibility event cannot stay silent in Markdown.
    // Unlike the capped top-new/resolved lists, this section is exhaustive:
    // the contract promises every fallback-only match is visible in human
    // output, and the JSON items carry the same set for machine consumers.
    let legacy_items = report
        .items
        .iter()
        .filter(|item| item.stale_baseline_warning)
        .collect::<Vec<_>>();
    if !legacy_items.is_empty() {
        out.push_str(&format!(
            "\nLegacy fallback matches ({} total):\n",
            report.delta.legacy_fallback_match
        ));
        for item in legacy_items {
            out.push_str(&format!("- {}\n", item_headline(item)));
            if let Some(legacy) = item.matched_legacy_identity.as_deref() {
                out.push_str(&format!("  Legacy identity: {legacy}\n"));
            }
            match item.canonical_replacement_candidate.as_deref() {
                Some(replacement) => out.push_str(&format!(
                    "  Canonical replacement candidate: {replacement}\n  Action: review, then run `ripr baseline update --migrate-legacy-identities` or refresh the entry.\n"
                )),
                // `--migrate-legacy-identities` keeps an entry without a
                // replacement as it is, so do not name that command here.
                None => out.push_str(
                    "  Canonical replacement candidate: none\n  Action: `--migrate-legacy-identities` cannot replace this entry. Review the gaps on this line, then edit the entry or re-create the baseline with `ripr baseline create --from <current gate-decision> --force`, which resets every entry's owner, reason and review date.\n",
                ),
            }
        }
    }

    // Human-visible identity-discontinuity disclosure (issue #7421): every
    // analyzer-version-crossing unmatched entry names both sides' builds, so
    // an upgrade cannot silently read identity loss as resolved improvement.
    // Exhaustive, like the legacy-fallback section: the JSON items carry the
    // same set for machine consumers.
    let discontinuity_items = report
        .items
        .iter()
        .filter(|item| item.analyzer_version_discontinuity.is_some())
        .collect::<Vec<_>>();
    if !discontinuity_items.is_empty() {
        out.push_str(&format!(
            "\nAnalyzer-version identity discontinuities ({} total):\n",
            discontinuity_items.len()
        ));
        for item in discontinuity_items {
            out.push_str(&format!("- {}\n", item_headline(item)));
            if let Some(discontinuity) = item.analyzer_version_discontinuity.as_ref() {
                out.push_str(&format!(
                    "  Baseline build: {}\n",
                    disclosed_version(discontinuity.baseline.as_deref())
                ));
                out.push_str(&format!(
                    "  Current build: {}\n",
                    disclosed_version(discontinuity.current.as_deref())
                ));
            }
            out.push_str(
                "  Action: re-create the baseline with the current build (`ripr baseline create --from <current gate-decision> --force`) or verify the gap is genuinely fixed before treating it as resolved.\n",
            );
        }
    }

    // Owner opt-out disclosure (#14898): entries absent because the current
    // side withheld their owner. Exhaustive, like the not-evaluated list.
    let withheld_items = report
        .items
        .iter()
        .filter(|item| item.withheld_by.is_some())
        .collect::<Vec<_>>();
    if !withheld_items.is_empty() {
        out.push_str(&format!(
            "\nWithheld by owner opt-out ({OWNER_MUTANTS_SKIP}, {} total):\n",
            withheld_items.len()
        ));
        for item in withheld_items {
            out.push_str(&format!("- {}\n", item_headline(item)));
        }
        out.push_str(
            "  Not resolved: the owner carries `#[mutants::skip]`, so the current analysis withholds its seams.\n",
        );
    }

    // Not-evaluated disclosure (issue #9301): entries absent from current
    // evidence whose file the current analysis did not cover. Exhaustive.
    let not_evaluated_items = report
        .items
        .iter()
        .filter(|item| item.not_evaluated.is_some())
        .collect::<Vec<_>>();
    if !not_evaluated_items.is_empty() {
        out.push_str(&format!(
            "\nNot evaluated by the current analysis ({} total):\n",
            not_evaluated_items.len()
        ));
        for item in not_evaluated_items {
            out.push_str(&format!("- {}\n", item_headline(item)));
            if let Some(reason) = item.not_evaluated.as_deref() {
                out.push_str(&format!("  Reason: {reason}\n"));
            }
            out.push_str(
                "  Action: check the entry by hand, or run an analysis that covers it, before treating it as fixed; it is neither resolved nor removable.\n",
            );
        }
    }

    if !report.warnings.is_empty() {
        out.push_str("\nWarnings:\n");
        for warning in &report.warnings {
            out.push_str(&format!("- {warning}\n"));
        }
    }

    out.push_str("\nLimits: ");
    out.push_str(LIMITS_NOTE);
    out.push('\n');
    out
}

pub(crate) fn baseline_delta_item_count(report: &BaselineDeltaReport) -> usize {
    report.items.len()
}

/// Advisory warnings the report also carries in its JSON/Markdown bodies; the
/// CLI echoes them to stderr (#9856) so a run that routed from missing inputs
/// is visible in terminals and `2>&1` CI logs.
pub(crate) fn baseline_delta_warnings(report: &BaselineDeltaReport) -> &[String] {
    &report.warnings
}

fn parse_baseline_records(path: &str, json_text: Result<String, String>) -> BaselineParse {
    let value = match parse_required_json_input(path, "baseline", json_text) {
        Ok(value) => value,
        Err(warning) => {
            return BaselineParse {
                unavailable: true,
                warnings: vec![warning],
                ..BaselineParse::default()
            };
        }
    };
    let schema_version = string_field(value.get("schema_version"));
    if schema_version.as_deref() != Some(SCHEMA_VERSION) {
        let warning = unsupported_baseline_schema_version_warning(path, schema_version.as_deref());
        return BaselineParse {
            schema_version,
            unavailable: true,
            warnings: vec![warning],
            ..BaselineParse::default()
        };
    }

    let records = value
        .get("entries")
        .and_then(Value::as_array)
        .or_else(|| value.get("decisions").and_then(Value::as_array));
    let Some(records) = records else {
        return BaselineParse {
            schema_version,
            unavailable: true,
            warnings: vec![format!(
                "required baseline input {path} is missing entries or decisions array"
            )],
            ..BaselineParse::default()
        };
    };

    let mut parse_warnings = Vec::new();
    if let Some(kind_value) = value.get("kind") {
        match kind_value.as_str() {
            Some(kind) if kind == crate::output::baseline::BASELINE_LEDGER_KIND => {}
            Some(kind) => {
                return BaselineParse {
                    schema_version,
                    unavailable: true,
                    warnings: vec![unsupported_baseline_kind_warning(path, kind)],
                    ..BaselineParse::default()
                };
            }
            None => {
                return BaselineParse {
                    schema_version,
                    unavailable: true,
                    warnings: vec![unsupported_baseline_kind_warning(
                        path,
                        &kind_display(kind_value),
                    )],
                    ..BaselineParse::default()
                };
            }
        }
    }

    let mut entries = Vec::new();
    let mut invalid_items = Vec::new();
    for record in records {
        match baseline_record_from_value(record) {
            Some(entry) => entries.push(entry),
            None => invalid_items.push(invalid_baseline_item(record)),
        }
    }
    entries = dedupe_baseline_records(path, entries, &mut parse_warnings);

    BaselineParse {
        schema_version,
        subject_analyzer_version: string_field(value.pointer("/subject/analyzer_version")),
        entries,
        invalid_items,
        warnings: parse_warnings,
        unavailable: false,
        raw_entries: records.len(),
    }
}

fn parse_current_decisions(path: &str, json_text: Result<String, String>) -> CurrentParse {
    let value = match parse_required_json_input(path, "current gate-decision", json_text) {
        Ok(value) => value,
        Err(warning) => {
            return CurrentParse {
                unavailable: true,
                warnings: vec![warning],
                ..CurrentParse::default()
            };
        }
    };
    if value.get("schema_version").and_then(Value::as_str) != Some(SCHEMA_VERSION) {
        return CurrentParse {
            unavailable: true,
            warnings: vec![format!(
                "required current gate-decision input {path} has unsupported schema_version; expected {SCHEMA_VERSION}"
            )],
            ..CurrentParse::default()
        };
    }
    let Some(decisions) = value.get("decisions").and_then(Value::as_array) else {
        return CurrentParse {
            unavailable: true,
            warnings: vec![format!(
                "required current gate-decision input {path} is missing decisions array"
            )],
            ..CurrentParse::default()
        };
    };

    // Dropping an unidentifiable decision would turn an incomplete current
    // denominator into apparent resolution of reviewed baseline debt.
    let Some(decisions) = decisions
        .iter()
        .map(current_decision_from_value)
        .collect::<Option<Vec<_>>>()
    else {
        return CurrentParse {
            unavailable: true,
            warnings: vec![format!(
                "required current gate-decision input {path} contains a decision without stable identity"
            )],
            ..CurrentParse::default()
        };
    };

    CurrentParse {
        decisions,
        warnings: Vec::new(),
        unavailable: false,
        root: string_field(value.get("root")),
        // #6257: propagate the producer's run-state disclosure verbatim, so a
        // delta built from a limited current side stays visibly limited. Only
        // presence propagates: complete runs carry none of these positions.
        run_limitations: value.get("run_limitations").cloned(),
        analysis_outcome: value.get("analysis_outcome").cloned(),
        analysis_scope: value.get("analysis_scope").cloned(),
        // #6257 review: a present-but-malformed gate status is rejected,
        // never silently discarded: without the propagated status, a failed
        // evaluation's empty decisions read as a complete denominator.
        // Absent (or explicit null) stays accepted for older inputs. This
        // deliberately bypasses string_field's blank-to-None mapping: a
        // disclosure carrier fails closed where an identity hint stays lenient.
        // A non-blank status outside the schema-closed set is likewise
        // rejected: only config_error withholds achieved downstream, so an
        // out-of-contract status would otherwise read as completed.
        current_gate_status: match value.get("status") {
            None => None,
            Some(status) if status.is_null() => None,
            Some(Value::String(text))
                if !text.trim().is_empty()
                    && GATE_DECISION_KNOWN_STATUSES.contains(&text.as_str()) =>
            {
                Some(text.clone())
            }
            Some(Value::String(text)) if !text.trim().is_empty() => {
                return CurrentParse {
                    unavailable: true,
                    warnings: vec![format!(
                        "required current gate-decision input {path} has unknown status `{text}`; status must be one of {}",
                        GATE_DECISION_KNOWN_STATUSES.join(", ")
                    )],
                    ..CurrentParse::default()
                };
            }
            Some(_) => {
                return CurrentParse {
                    unavailable: true,
                    warnings: vec![format!(
                        "required current gate-decision input {path} has malformed status; status must be a non-blank string"
                    )],
                    ..CurrentParse::default()
                };
            }
        },
        subject_analyzer_version: string_field(value.pointer("/subject/analyzer_version")),
        whole_check: WholeCheckFacts::of_current(&value),
    }
}

fn parse_required_json_input(
    path: &str,
    input_name: &str,
    json_text: Result<String, String>,
) -> Result<Value, String> {
    let text = json_text.map_err(|error| invalid_required_json_input(path, input_name, &error))?;
    serde_json::from_str::<Value>(&text)
        .map_err(|error| invalid_required_json_input(path, input_name, &error.to_string()))
}

/// A reviewed baseline carries human review state, so regenerating it would
/// discard that; point at recovering the file instead. Every other required
/// input is a machine-written artifact that can be regenerated.
fn invalid_required_json_input(path: &str, input_name: &str, error: &str) -> String {
    if input_name.starts_with("baseline") {
        format!(
            "required {input_name} input {path} is invalid: {error}; recover the reviewed baseline from version control or edit the JSON to repair it, then rerun"
        )
    } else {
        format!(
            "required {input_name} input {path} is invalid: {error}; regenerate the input with the command that wrote it, then rerun"
        )
    }
}

fn baseline_record_from_value(value: &Value) -> Option<BaselineRecord> {
    let identity_value = match value.get("identity") {
        Some(identity) => identity,
        None => value,
    };
    let path =
        string_field(value.get("path")).or_else(|| string_field(value.pointer("/placement/path")));
    let line = value
        .get("line")
        .and_then(Value::as_u64)
        .or_else(|| value.pointer("/placement/line").and_then(Value::as_u64));
    let static_class = string_field(value.get("static_class"));
    let identity = Identity {
        canonical_gap_id: canonical_gap_id_from_value(value),
        seam_id: string_field(identity_value.get("seam_id"))
            .or_else(|| string_field(value.get("seam_id"))),
        source_id: string_field(identity_value.get("source_id"))
            .or_else(|| string_field(value.get("source_id"))),
        id: string_field(identity_value.get("id")).or_else(|| string_field(value.get("id"))),
        dedupe_key: string_field(identity_value.get("dedupe_key"))
            .or_else(|| string_field(value.get("dedupe_key"))),
        fallback: string_field(identity_value.get("fallback")).or_else(|| {
            crate::output::baseline::fallback_identity(
                path.as_deref(),
                line,
                static_class.as_deref(),
            )
        }),
        matched_by: None,
    };
    if !identity.has_stable_value() {
        return None;
    }

    Some(BaselineRecord {
        identity,
        path,
        line,
        static_class,
        decision: string_field(value.get("decision")),
        evidence: evidence_from_value(value),
        review: review_metadata_from_value(value.get("review")),
        root: string_field(value.get("root")),
        changed_owner: string_field(value.get("changed_owner")),
        source: string_field(value.get("source")),
    })
}

fn current_decision_from_value(value: &Value) -> Option<CurrentDecision> {
    let path = string_field(value.pointer("/placement/path"));
    let line = value.pointer("/placement/line").and_then(Value::as_u64);
    let static_class = string_field(value.get("static_class"));
    let identity = Identity {
        canonical_gap_id: canonical_gap_id_from_value(value),
        seam_id: string_field(value.get("seam_id")),
        source_id: string_field(value.get("source_id")),
        id: string_field(value.get("id")),
        dedupe_key: string_field(value.get("dedupe_key")),
        fallback: super::baseline_whole_check::current_fallback_identity(
            value,
            path.as_deref(),
            line,
            static_class.as_deref(),
        ),
        matched_by: None,
    };
    if !identity.has_stable_value() {
        return None;
    }

    Some(CurrentDecision {
        identity,
        check_gap_id: check_gap_id_from_value(value),
        moved_from_gap_id: string_field(value.get("moved_from_gap_id")),
        already_observed: is_already_observed(value),
        open_ledger_gap: is_open_ledger_gap(value),
        path,
        line,
        static_class,
        decision: match string_field(value.get("decision")) {
            Some(decision) => decision,
            None => "unknown".to_string(),
        },
        severity: string_field(value.get("severity")),
        gate_reason: string_field(value.get("gate_reason")),
        evidence: evidence_from_value(value),
    })
}

fn evidence_from_value(value: &Value) -> Evidence {
    Evidence {
        missing_discriminator: string_field(value.pointer("/evidence/missing_discriminator")),
        assertion_shape: string_field(value.pointer("/evidence/assertion_shape")),
        recommended_test: string_field(value.pointer("/evidence/recommended_test")),
        suppressed: value
            .pointer("/evidence/suppressed")
            .and_then(Value::as_bool)
            .is_some_and(|value| value),
        configured_off: value
            .pointer("/evidence/configured_off")
            .and_then(Value::as_bool)
            .is_some_and(|value| value),
    }
}

fn build_current_indexes(decisions: &[CurrentDecision]) -> CurrentIndexes {
    let mut indexes = CurrentIndexes {
        canonical_gap_id: BTreeMap::new(),
        seam_id: BTreeMap::new(),
        source_id: BTreeMap::new(),
        id: BTreeMap::new(),
        dedupe_key: BTreeMap::new(),
        fallback: BTreeMap::new(),
    };
    for (index, decision) in decisions.iter().enumerate() {
        if decision.already_observed {
            continue;
        }
        push_index(
            &mut indexes.canonical_gap_id,
            decision.identity.canonical_gap_id.as_ref(),
            index,
        );
        if decision.check_gap_id != decision.identity.canonical_gap_id {
            push_index(
                &mut indexes.canonical_gap_id,
                decision.check_gap_id.as_ref(),
                index,
            );
        }
        push_index(
            &mut indexes.canonical_gap_id,
            decision.moved_from_gap_id.as_ref(),
            index,
        );
        push_index(
            &mut indexes.seam_id,
            decision.identity.seam_id.as_ref(),
            index,
        );
        push_index(
            &mut indexes.source_id,
            decision.identity.source_id.as_ref(),
            index,
        );
        push_index(&mut indexes.id, decision.identity.id.as_ref(), index);
        push_index(
            &mut indexes.dedupe_key,
            decision.identity.dedupe_key.as_ref(),
            index,
        );
        push_index(
            &mut indexes.fallback,
            decision.identity.fallback.as_ref(),
            index,
        );
    }
    indexes
}

fn push_index(index: &mut BTreeMap<String, Vec<usize>>, key: Option<&String>, value: usize) {
    if let Some(key) = key {
        index.entry(key.clone()).or_default().push(value);
    }
}

fn match_current_decision(identity: &Identity, indexes: &CurrentIndexes) -> MatchResult {
    let mut first_ambiguity = None;
    for (method, key, index) in [
        (
            "canonical_gap_id",
            identity.canonical_gap_id.as_ref(),
            &indexes.canonical_gap_id,
        ),
        ("seam_id", identity.seam_id.as_ref(), &indexes.seam_id),
        ("source_id", identity.source_id.as_ref(), &indexes.source_id),
        ("id", identity.id.as_ref(), &indexes.id),
        (
            "dedupe_key",
            identity.dedupe_key.as_ref(),
            &indexes.dedupe_key,
        ),
        ("fallback", identity.fallback.as_ref(), &indexes.fallback),
    ] {
        if let Some(key) = key
            && let Some(matches) = index.get(key)
        {
            if matches.len() == 1 {
                return MatchResult::Match {
                    index: matches[0],
                    matched_by: method.to_string(),
                };
            }
            if first_ambiguity.is_none() {
                first_ambiguity = Some(MatchResult::Ambiguous {
                    matched_by: method.to_string(),
                    count: matches.len(),
                });
            }
        }
    }
    first_ambiguity.unwrap_or(MatchResult::None)
}

/// How many baseline entries carry each canonical gap id.
pub(super) fn entries_per_canonical_gap<'a>(
    ids: impl Iterator<Item = Option<&'a str>>,
) -> BTreeMap<&'a str, usize> {
    let mut counts = BTreeMap::new();
    for id in ids.flatten() {
        *counts.entry(id).or_insert(0) += 1;
    }
    counts
}

/// The current decision a baseline entry covers when several gaps share its
/// canonical id and the baseline has an entry for each of them, as the gate
/// reads it (#20365). A shared id is otherwise ambiguous and needs a seam id.
/// The entry's own seam is preferred, then the first one no entry took.
pub(super) fn covered_shared_gap(
    canonical_gap_id: &str,
    seam: Option<&[usize]>,
    current: &BTreeMap<String, Vec<usize>>,
    entries_per_gap: &BTreeMap<&str, usize>,
    taken: &BTreeSet<usize>,
) -> Option<usize> {
    let sharing = current.get(canonical_gap_id)?;
    let entries = entries_per_gap.get(canonical_gap_id).copied()?;
    if sharing.len() < 2 || sharing.len() > entries {
        return None;
    }
    let free = |index: &&usize| !taken.contains(index);
    seam.unwrap_or_default()
        .iter()
        .filter(|index| sharing.contains(index))
        .find(free)
        .or_else(|| sharing.iter().find(free))
        .copied()
}

/// The selector that settled a shared canonical id: the seam id when it names
/// the same gap on both sides, otherwise the canonical id with its entry count.
fn shared_gap_selector(baseline: &Identity, current: &Identity) -> &'static str {
    if baseline.seam_id.is_some()
        && baseline.seam_id == current.seam_id
        && baseline.canonical_gap_id == current.canonical_gap_id
    {
        "seam_id"
    } else {
        "canonical_gap_id"
    }
}

/// The `old-canonical -> new-canonical` pair when another selector joins two
/// different canonical identities (issues #1964, #20364). `None` unless both sides carry a
/// canonical gap id and they differ.
fn canonical_divergence(baseline: &BaselineRecord, current: &CurrentDecision) -> Option<String> {
    canonical_identity_divergence(
        baseline.identity.canonical_gap_id.as_deref(),
        current.identity.canonical_gap_id.as_deref(),
    )
}

/// The single owner of the divergence rule for non-canonical joins, shared by
/// the delta and by the gate's baseline comparison so they cannot disagree
/// (issue #1964).
pub(super) fn canonical_identity_divergence(
    baseline: Option<&str>,
    current: Option<&str>,
) -> Option<String> {
    match (baseline, current) {
        (Some(old), Some(new)) if old != new => Some(format!("{old} -> {new}")),
        _ => None,
    }
}

/// The `baseline-root -> current-root` pair when a fallback join crosses
/// repository boundaries (issue #1964). `None` when either side omits root
/// (pre-root-preservation baselines stay comparable under the compatibility
/// window) or when both roots agree.
fn foreign_root_join(baseline: &BaselineRecord, current_root: Option<&str>) -> Option<String> {
    match (baseline.root.as_deref(), current_root) {
        (Some(baseline_root), Some(current_root)) => {
            let normalized_baseline = normalize_root_for_comparison(baseline_root);
            let normalized_current = normalize_root_for_comparison(current_root);
            if normalized_baseline != normalized_current {
                Some(format!("{baseline_root} -> {current_root}"))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The two sides' producing-build pair when the baseline and the current
/// gate decision provably come from different analyzer builds (issue #7421).
/// Both sides recording the same build is continuity, and both sides
/// recording no build (pre-#5474 artifacts on both ends, the old-vs-old
/// control) carries no discontinuity evidence, so the legacy `resolved`
/// behavior holds. Exactly one recorded side already proves the builds
/// differed: the unrecorded side predates `subject.analyzer_version`
/// persistence, so absence fails safe toward stale disclosure.
fn analyzer_version_discontinuity(
    baseline: Option<&str>,
    current: Option<&str>,
) -> Option<AnalyzerVersionDiscontinuity> {
    match (baseline, current) {
        (Some(baseline), Some(current)) if baseline == current => None,
        (None, None) => None,
        (baseline, current) => Some(AnalyzerVersionDiscontinuity {
            baseline: baseline.map(ToOwned::to_owned),
            current: current.map(ToOwned::to_owned),
        }),
    }
}

/// What the two recorded builds establish. A side that records none does not
/// show that the build changed (#20363).
pub(super) fn build_comparison_clause(
    baseline: Option<&str>,
    current: Option<&str>,
) -> &'static str {
    if baseline.is_some() && current.is_some() {
        "the producing analyzer build changed"
    } else {
        "the producing analyzer builds cannot be compared"
    }
}

fn disclosed_version(version: Option<&str>) -> String {
    version.map_or_else(|| "none recorded".to_string(), ToOwned::to_owned)
}

/// The stale item for one identity-discontinuity entry (issue #7421): the
/// reason names both sides' builds and the refresh route, and the typed
/// disclosure carries the two versions for machine consumers.
fn identity_discontinuity_item(
    baseline: &BaselineRecord,
    discontinuity: AnalyzerVersionDiscontinuity,
) -> DeltaItem {
    let mut item = stale_item(
        baseline,
        format!(
            "Reviewed baseline identity is absent from current gate-decision evidence, but {} (baseline `{}` -> current `{}`); the identity may have been invalidated by the upgrade rather than the debt resolved. Re-create the baseline with the current build (`ripr baseline create --from <current gate-decision> --force`) or verify the gap is genuinely fixed before treating it as resolved.",
            build_comparison_clause(
                discontinuity.baseline.as_deref(),
                discontinuity.current.as_deref(),
            ),
            disclosed_version(discontinuity.baseline.as_deref()),
            disclosed_version(discontinuity.current.as_deref()),
        ),
    );
    item.analyzer_version_discontinuity = Some(discontinuity);
    item
}

/// Normalize repository-root spellings before comparison (issue #1964,
/// review): separators unify, a single leading `./` folds away, and trailing
/// slashes drop, so `.`, `./`, and `.\\` compare equal. Spellings that name
/// the same checkout in genuinely different forms (relative vs absolute) stay
/// distinct: the refusal fails safe toward stale visibility, and the pair is
/// always quoted in the warning so the operator can see why.
pub(crate) fn normalize_root_for_comparison(root: &str) -> String {
    let mut normalized = root.replace('\\', "/");
    while normalized.ends_with('/') && normalized.len() > 1 {
        normalized.pop();
    }
    normalized
        .strip_prefix("./")
        .unwrap_or(&normalized)
        .to_string()
}

/// Attach the legacy-fallback disclosure quartet to a delta item built from a
/// fallback-only join (issue #1964): the match kind, the never-silent warning
/// flag, the retained legacy identity, and the retained canonical replacement
/// candidate (if the current candidate carries one).
fn with_legacy_disclosure(
    mut item: DeltaItem,
    matched_legacy_identity: Option<String>,
    canonical_replacement_candidate: Option<String>,
) -> DeltaItem {
    item.baseline_match_kind = Some(BASELINE_MATCH_KIND_LEGACY_PATH_LINE_CLASS.to_string());
    item.stale_baseline_warning = true;
    item.matched_legacy_identity = matched_legacy_identity;
    item.canonical_replacement_candidate = canonical_replacement_candidate;
    item
}

fn push_missing_input_items(
    baseline: &BaselineParse,
    current: &CurrentParse,
    items: &mut Vec<DeltaItem>,
) {
    if !baseline.unavailable && !baseline.entries.is_empty() {
        for record in &baseline.entries {
            items.push(missing_current_input_item(record));
        }
    } else if items.is_empty() || current.unavailable {
        items.push(DeltaItem {
            bucket: Bucket::MissingCurrentInput,
            identity: Identity::default(),
            path: None,
            line: None,
            static_class: None,
            decision: None,
            reason:
                "Required baseline or current gate-decision input is unavailable; rerun or repair the missing artifact."
                    .to_string(),
            missing_discriminator: None,
            suggested_test: SuggestedTest::default(),
            repair: repair("provide_required_input"),
            review: None,
            baseline_match_kind: None,
            stale_baseline_warning: false,
            matched_legacy_identity: None,
            canonical_replacement_candidate: None,
            analyzer_version_discontinuity: None,
            not_evaluated: None,
            withheld_by: None,
        });
    }
}

fn matched_item(
    baseline: &BaselineRecord,
    current: &CurrentDecision,
    matched_by: String,
) -> DeltaItem {
    let bucket = current_matched_bucket(current);
    let mut identity = current.identity.clone();
    identity.matched_by = Some(matched_by.clone());
    let item = DeltaItem {
        bucket,
        identity,
        path: current.path.clone().or_else(|| baseline.path.clone()),
        line: current.line.or(baseline.line),
        static_class: current
            .static_class
            .clone()
            .or_else(|| baseline.static_class.clone()),
        decision: Some(current.decision.clone()),
        reason: matched_reason(bucket, current),
        missing_discriminator: current
            .evidence
            .missing_discriminator
            .clone()
            .or_else(|| baseline.evidence.missing_discriminator.clone()),
        suggested_test: suggested_test(&current.evidence, &baseline.evidence),
        repair: repair_for_bucket(bucket),
        review: baseline.review.clone(),
        baseline_match_kind: None,
        stale_baseline_warning: false,
        matched_legacy_identity: None,
        canonical_replacement_candidate: None,
        analyzer_version_discontinuity: None,
        not_evaluated: None,
        withheld_by: None,
    };
    // Every fallback-only join is a reviewable compatibility event (issue
    // #1964): the match kind, the warning flag, the retained legacy identity,
    // and the retained canonical replacement candidate travel on the item.
    if matched_by == "fallback" {
        with_legacy_disclosure(
            item,
            baseline.identity.fallback.clone(),
            current.identity.canonical_gap_id.clone(),
        )
    } else {
        item
    }
}

fn current_matched_bucket(current: &CurrentDecision) -> Bucket {
    // #21191: the ledger still lists the reviewed gap as open.
    if current.open_ledger_gap {
        Bucket::StillPresent
    } else if is_suppressed(current) {
        Bucket::Suppressed
    } else if current.decision == "acknowledged" {
        Bucket::Acknowledged
    } else {
        Bucket::StillPresent
    }
}

fn unmatched_current_item(current: &CurrentDecision) -> DeltaItem {
    let bucket = unmatched_current_bucket(current);
    DeltaItem {
        bucket,
        identity: current.identity.clone(),
        path: current.path.clone(),
        line: current.line,
        static_class: current.static_class.clone(),
        decision: Some(current.decision.clone()),
        reason: unmatched_current_reason(bucket, current),
        missing_discriminator: current.evidence.missing_discriminator.clone(),
        suggested_test: suggested_test(&current.evidence, &Evidence::default()),
        repair: repair_for_bucket(bucket),
        review: None,
        baseline_match_kind: None,
        stale_baseline_warning: false,
        matched_legacy_identity: None,
        canonical_replacement_candidate: None,
        analyzer_version_discontinuity: None,
        not_evaluated: None,
        withheld_by: None,
    }
}

fn unmatched_current_bucket(current: &CurrentDecision) -> Bucket {
    if is_suppressed(current) {
        Bucket::Suppressed
    } else if current.decision == "acknowledged" {
        Bucket::Acknowledged
    } else {
        Bucket::NewPolicyEligible
    }
}

fn resolved_item(baseline: &BaselineRecord) -> DeltaItem {
    DeltaItem {
        bucket: Bucket::Resolved,
        identity: baseline.identity.clone(),
        path: baseline.path.clone(),
        line: baseline.line,
        static_class: baseline.static_class.clone(),
        decision: baseline.decision.clone(),
        reason: "Reviewed baseline identity is absent from current gate-decision evidence."
            .to_string(),
        missing_discriminator: baseline.evidence.missing_discriminator.clone(),
        suggested_test: suggested_test(&baseline.evidence, &Evidence::default()),
        repair: repair("remove_resolved_from_baseline_when_reviewed"),
        review: baseline.review.clone(),
        baseline_match_kind: None,
        stale_baseline_warning: false,
        matched_legacy_identity: None,
        canonical_replacement_candidate: None,
        analyzer_version_discontinuity: None,
        not_evaluated: None,
        withheld_by: None,
    }
}

fn stale_item(baseline: &BaselineRecord, reason: String) -> DeltaItem {
    DeltaItem {
        bucket: Bucket::StaleBaselineEntry,
        identity: baseline.identity.clone(),
        path: baseline.path.clone(),
        line: baseline.line,
        static_class: baseline.static_class.clone(),
        decision: baseline.decision.clone(),
        reason,
        missing_discriminator: baseline.evidence.missing_discriminator.clone(),
        suggested_test: suggested_test(&baseline.evidence, &Evidence::default()),
        repair: repair("inspect_or_refresh_baseline_entry"),
        review: baseline.review.clone(),
        baseline_match_kind: None,
        stale_baseline_warning: false,
        matched_legacy_identity: None,
        canonical_replacement_candidate: None,
        analyzer_version_discontinuity: None,
        not_evaluated: None,
        withheld_by: None,
    }
}

/// Prepare a gate scope once per artifact, retaining the binding between the
/// raw disclosure and its validated membership for every absent baseline row.
pub(super) struct PreparedAnalysisScope<'a> {
    scope: Option<&'a Value>,
    analyzed_files: Option<BTreeSet<&'a str>>,
    /// #14898: `analysis_scope.owner_opt_outs`, read once. `None` when the
    /// scope discloses none; `Some(Err(()))` when the disclosure does not
    /// name every withheld seam and at least one owner.
    owner_opt_outs: Option<Result<crate::output::outcome::SnapshotOwnerOptOuts, ()>>,
}

impl<'a> PreparedAnalysisScope<'a> {
    pub(super) fn new(scope: Option<&'a Value>) -> Self {
        let analyzed_files = scope
            .filter(|scope| {
                scope.get("scope").and_then(Value::as_str) == Some("rust_workspace_complete")
            })
            .and_then(|scope| scope.get("corpus"))
            .and_then(crate::output::gap_source_subject::analyzed_production_files);
        let owner_opt_outs = scope
            .and_then(|scope| scope.get("owner_opt_outs"))
            .map(scope_owner_opt_outs);
        Self {
            scope,
            analyzed_files,
            owner_opt_outs,
        }
    }
}

/// Read an `owner_opt_outs` disclosure through `ripr outcome`'s reader, so
/// both hold one contract; `Err` when it is malformed.
fn scope_owner_opt_outs(
    disclosure: &Value,
) -> Result<crate::output::outcome::SnapshotOwnerOptOuts, ()> {
    crate::output::outcome::owner_opt_out_disclosure(disclosure).ok_or(())
}

/// The identity of a baseline entry absent from current evidence, as the
/// owner opt-out check reads it (#14898).
pub(super) struct AbsentBaselineEntry<'a> {
    pub(super) path: Option<&'a str>,
    pub(super) seam_id: Option<&'a str>,
    pub(super) changed_owner: Option<&'a str>,
}

impl<'a> AbsentBaselineEntry<'a> {
    fn of_record(record: &'a BaselineRecord) -> Self {
        Self {
            path: record.path.as_deref(),
            seam_id: record.identity.seam_id.as_deref(),
            changed_owner: record.changed_owner.as_deref(),
        }
    }
}

/// Why an absent baseline entry is not resolved: the current side withheld
/// its owner by an owner opt-out (#14898).
pub(super) enum OwnerOptOutAbsence {
    /// The entry's seam id, or its unsuffixed owner, is withheld.
    Withheld(String),
    /// A withheld owner may be this entry's, but identity is not
    /// established (a line-suffixed same-named owner, a legacy entry with no
    /// recorded owner, or a malformed disclosure). Not evaluated.
    Ambiguous(String),
}

impl OwnerOptOutAbsence {
    pub(super) fn reason(&self) -> &str {
        match self {
            Self::Withheld(reason) | Self::Ambiguous(reason) => reason,
        }
    }
}

/// Whether a baseline entry absent from current evidence is absent because
/// the current side withheld its owner by an owner opt-out (#14898). Shared
/// by the delta and `baseline update --remove-resolved`, so neither reads a
/// `#[mutants::skip]` added after the baseline as resolved debt.
///
/// A seam id hashes its byte offset, so inserting the attribute line gives
/// the owner's seams new ids; the owner is matched too, by the rule `ripr
/// outcome` uses. A same-named owner (`cfg` twins) carries a `#<n>` suffix
/// (`#L<line>` before #18075) that adding or removing a twin renumbers, so a
/// base-only or suffixed match names no single owner: that entry is disclosed
/// as ambiguous rather than read as the opted-out owner's (a sibling's genuine
/// change stays visible as not evaluated, never resolved and never silently
/// opted out).
pub(super) fn owner_opt_out_absence(
    analysis_scope: &PreparedAnalysisScope<'_>,
    entry: &AbsentBaselineEntry<'_>,
) -> Option<OwnerOptOutAbsence> {
    let opt_outs = match analysis_scope.owner_opt_outs.as_ref()? {
        Ok(opt_outs) => opt_outs,
        Err(()) => {
            return Some(OwnerOptOutAbsence::Ambiguous(
                "the current analysis_scope.owner_opt_outs does not name every withheld seam in `seam_ids` and its owners in `owners`, so a withheld entry cannot be told from a resolved one; regenerate the repo-exposure report, gap ledger and gate decision with a current build".to_string(),
            ));
        }
    };
    if let Some(seam_id) = entry.seam_id.filter(|id| opt_outs.seam_ids.contains(*id)) {
        return Some(OwnerOptOutAbsence::Withheld(format!(
            "the current analysis withholds its seam `{seam_id}` by an owner opt-out (owner_mutants_skip)"
        )));
    }
    let base = |owner: &'_ str| -> String {
        comparable_owner(crate::output::outcome::duplicate_owner_base(owner).unwrap_or(owner))
    };
    match entry.changed_owner {
        Some(owner) => {
            let suffixed = crate::output::outcome::duplicate_owner_base(owner).is_some();
            if !suffixed
                && opt_outs
                    .owners
                    .iter()
                    .any(|withheld| comparable_owner(withheld) == comparable_owner(owner))
            {
                return Some(OwnerOptOutAbsence::Withheld(format!(
                    "the current analysis withholds its owner `{owner}` by an owner opt-out (owner_mutants_skip)"
                )));
            }
            let owner_base = base(owner);
            opt_outs
                .owners
                .iter()
                .find(|withheld| base(withheld) == owner_base)
                .map(|withheld| {
                    OwnerOptOutAbsence::Ambiguous(format!(
                        "the current analysis withholds `{withheld}` by an owner opt-out (owner_mutants_skip), a same-named owner of this entry's `{owner}`; line-suffixed owner keys move when the attribute line is inserted, so it is not established which owner opted out"
                    ))
                })
        }
        None => {
            let Some(path) = entry.path else {
                return opt_outs.owners.iter().next().map(|withheld| {
                    OwnerOptOutAbsence::Ambiguous(format!(
                        "the current analysis withholds `{withheld}` by an owner opt-out (owner_mutants_skip), and the entry records neither a changed_owner nor a path to tell whether it is that owner's; re-create the baseline with a current build"
                    ))
                });
            };
            let path = comparable_path(path);
            opt_outs
                .owners
                .iter()
                .find(|withheld| {
                    withheld
                        .split_once("::")
                        .is_some_and(|(file, _)| comparable_path(file) == path)
                })
                .map(|withheld| {
                    OwnerOptOutAbsence::Ambiguous(format!(
                        "the current analysis withholds `{withheld}` in this entry's file by an owner opt-out (owner_mutants_skip), and the entry records no changed_owner to tell whether it is that owner's; re-create the baseline with a current build"
                    ))
                })
        }
    }
}

/// An owner key `file::item` with its file half in [`comparable_path`]'s
/// spelling, so `./src\\g.rs::f` compares equal to `src/g.rs::f`.
fn comparable_owner(owner: &str) -> String {
    match owner.split_once("::") {
        Some((file, item)) => format!("{}::{item}", comparable_path(file)),
        None => comparable_path(owner),
    }
}

/// A repo-relative path in one spelling: `\\` read as `/` and leading `./`
/// segments dropped, so a legacy entry's path compares with an owner key.
fn comparable_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut rest = path.as_str();
    while let Some(stripped) = rest.strip_prefix("./") {
        rest = stripped;
    }
    rest.to_string()
}

/// Why no absent entry can be judged against a `config_error` decision (#21195).
const FAILED_GATE_RUN_REASON: &str = "the current gate run did not complete (status `config_error`), so it evaluated no gaps; fix the configuration error that run reported, rerun `ripr gate evaluate` (or `ripr gate check`), then compare with the new decision";

/// Whether a baseline entry absent from current evidence may be read as
/// resolved (issue #9301 F2). Returns `Some(reason)` when it may not.
///
/// A gate decision built from a diff-scoped review-comments document lists
/// only gaps in the analyzed files, so absence elsewhere says nothing about
/// the gap. Resolution needs the entry's file inside the disclosed
/// `analysis_scope`; a missing, malformed, incomplete, or unrecognized
/// disclosure fails closed. `baseline update --remove-resolved` shares this
/// predicate so delta and update cannot disagree.
pub(super) fn absence_not_evaluated_reason(
    analysis_scope: &PreparedAnalysisScope<'_>,
    entry_path: Option<&str>,
    entry_owner: Option<&str>,
) -> Option<String> {
    absence_reason(
        analysis_scope,
        entry_path,
        PolicyOmissions::RefuseIn(entry_owner),
        None,
    )
}

/// [`absence_not_evaluated_reason`] for a posted inline comment whose gap the
/// review guidance no longer lists (#17596). Returns `Some(reason)` when the
/// comment may not be called no longer reported.
///
/// It differs in one place. A baseline entry can be any seam, so a policy
/// omission in its own function leaves its absence unexplained. A posted comment was an
/// actionable gap on a changed line, and the moment its test is added the
/// seam is judged, found not actionable, and counted in `omitted_by_policy`;
/// refusing on that count would refuse every fixed gap. So the count must be
/// disclosed but may be above zero, provided none of those omissions is one
/// ripr could not judge (`static_limited_omitted_seams`, #14082) in the
/// function the comment sits in. That count covers the whole diff scope, so
/// when it is above zero `comment_line` must be inside a function the producer
/// lists in `fully_judged_changed_functions` (#20321); a scope without that
/// list cannot say which seam was unjudged and keeps the comment. Every other
/// condition is shared.
pub(super) fn reported_gap_absence_not_evaluated_reason(
    analysis_scope: &PreparedAnalysisScope<'_>,
    comment_path: &str,
    comment_line: u64,
) -> Option<String> {
    absence_reason(
        analysis_scope,
        Some(comment_path),
        PolicyOmissions::AllowJudged,
        Some(comment_line),
    )
}

/// Whether the scope lists `path:line` inside a changed function in which
/// ripr judged every seam (#20321). A missing or malformed list says no.
fn in_fully_judged_function(scope: &Value, path: Option<&str>, line: Option<u64>) -> bool {
    let (Some(path), Some(line), Some(functions)) = (
        path.map(normalize_scope_path),
        line.filter(|line| *line > 0),
        scope
            .get("fully_judged_changed_functions")
            .and_then(Value::as_array),
    ) else {
        return false;
    };
    functions.iter().any(|function| {
        let bound = |key: &str| function.get(key).and_then(Value::as_u64);
        function
            .get("file")
            .and_then(Value::as_str)
            .is_some_and(|file| normalize_scope_path(file) == path)
            && bound("start_line").is_some_and(|start| 0 < start && start <= line)
            && bound("end_line").is_some_and(|end| line <= end)
    })
}

/// How [`absence_reason`] reads `analysis_scope.omitted_by_policy`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PolicyOmissions<'a> {
    /// A policy omission leaves absence unexplained, unless the scope says
    /// which functions hold the omitted seams and this owner is none of them
    /// (#21190).
    RefuseIn(Option<&'a str>),
    /// Omissions ripr judged (configured off, not a gap) are allowed; ones it
    /// could not judge are allowed only when they sit outside the comment's
    /// own function.
    AllowJudged,
}

/// Why `omitted` policy-omitted seams leave this entry's absence unexplained
/// (#21190); `None` when all of them are in other functions.
///
/// `unresolved_omitted_seams_by_owner` counts them per owner function. A seam
/// id moves with its byte offset, so the function is compared, not the id. A
/// `#<n>` suffix tells same-named functions apart and is renumbered when one
/// is added, so it is ignored. An entry that records no function is compared
/// by file. A disclosure that is missing, malformed, or does not add up to
/// `omitted` establishes nothing.
///
/// The code of an entry may also have moved, with nothing fixed. So an entry
/// stays when one of the functions has its function's name in another place,
/// or is one of `unresolved_omitted_new_owners`, which the base may not have.
fn policy_omission_reason(
    scope: &Value,
    omitted: u64,
    entry_path: Option<&str>,
    entry_owner: Option<&str>,
) -> Option<String> {
    let Some(disclosure) = scope.get("unresolved_omitted_seams_by_owner") else {
        return Some(
            "the current analysis dropped seams (`omitted_by_policy` > 0) and does not say which functions they are in, so absence is not evidence of resolution"
                .to_string(),
        );
    };
    let owners = disclosure.as_object().and_then(|owners| {
        let mut total = 0u64;
        for (owner, seams) in owners {
            let seams = seams.as_u64().filter(|seams| *seams > 0)?;
            owner.split_once("::")?;
            total = total.checked_add(seams)?;
        }
        (total == omitted).then_some(owners)
    });
    let new_owners = scope
        .get("unresolved_omitted_new_owners")
        .and_then(Value::as_array)
        .and_then(|new| new.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
        .filter(|new| {
            owners.is_some_and(|owners| new.iter().all(|name| owners.contains_key(*name)))
        });
    let (Some(owners), Some(new_owners)) = (owners, new_owners) else {
        return Some(
            "the current gate decision's analysis scope has a malformed `unresolved_omitted_seams_by_owner` or `unresolved_omitted_new_owners`, or one that does not add up to `omitted_by_policy`, so coverage is not established"
                .to_string(),
        );
    };
    let base = |owner: &str| {
        comparable_owner(crate::output::outcome::duplicate_owner_base(owner).unwrap_or(owner))
    };
    let path = entry_path.map(comparable_path);
    let entry_owner = entry_owner.filter(|owner| owner.contains("::")).map(base);
    let own = owners.iter().find(|(owner, _)| match &entry_owner {
        Some(entry_owner) => base(owner) == *entry_owner,
        None => path.as_deref().is_none_or(|path| {
            base(owner)
                .split_once("::")
                .is_some_and(|(file, _)| file == path)
        }),
    });
    if let Some((owner, seams)) = own {
        return Some(format!(
            "the current analysis left out {seams} seam(s) in `{owner}` that it could not judge or that are configured off, and this entry may be one of them, so absence is not evidence of resolution"
        ));
    }
    let name = |owner: &str| base(owner).rsplit("::").next().map(str::to_string);
    let (owner, seams) = owners.iter().find(|(owner, _)| {
        new_owners.contains(&owner.as_str())
            || entry_owner
                .as_deref()
                .is_some_and(|entry_owner| name(entry_owner) == name(owner))
    })?;
    Some(format!(
        "the change adds or moves `{owner}`, where the current analysis left out {seams} seam(s) that it could not judge or that are configured off, and this entry's code may have moved there, so absence is not evidence of resolution"
    ))
}

fn absence_reason(
    analysis_scope: &PreparedAnalysisScope<'_>,
    entry_path: Option<&str>,
    policy_omissions: PolicyOmissions<'_>,
    comment_line: Option<u64>,
) -> Option<String> {
    let Some(scope) = analysis_scope.scope.filter(|scope| scope.is_object()) else {
        return Some(
            "the current gate decision discloses no analysis_scope, so it is not established that this entry's file was analyzed; regenerate the gate decision with a current build"
                .to_string(),
        );
    };
    let kind = scope
        .get("scope")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if kind == "rust_workspace_complete" {
        return workspace_scope_not_evaluated_reason(
            scope,
            analysis_scope.analyzed_files.as_ref(),
            entry_path,
        );
    }
    if kind == "gap_ledger_artifact" {
        let refused = scope
            .get("coverage_refused")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>())
            .filter(|items| !items.is_empty())
            .map(|items| {
                format!(
                    " (the ledger's workspace coverage was refused at gate time; differing: {})",
                    items.join(", ")
                )
            })
            .unwrap_or_default();
        return Some(format!(
            "a gap-ledger gate decision lists only the ledger's own anchor files, not the files analyzed, so absence is not evidence of resolution{refused} (regenerate the ledger from a complete `ripr check --format repo-exposure-json` run with `reports gap-ledger --repo-exposure` so it discloses workspace coverage, #9599)"
        ));
    }
    if kind != "diff_scoped_changed_files" {
        return Some(format!(
            "the current gate decision's analysis scope `{kind}` is not recognized, so file coverage is not established"
        ));
    }
    // `unevaluated_seams` and `budget_stopped_seams` (#12940) are emitted
    // only when above zero, so absent means zero; present must be a
    // nonnegative integer.
    for key in ["unevaluated_seams", "budget_stopped_seams"] {
        match scope.get(key) {
            None => {}
            Some(value) => match value.as_u64() {
                Some(0) => {}
                Some(_) => {
                    return Some(format!(
                        "the current analysis did not evaluate every seam in its scope (`{key}` > 0), so absence is not evidence of resolution"
                    ));
                }
                None => {
                    return Some(format!(
                        "the current gate decision's analysis scope has a malformed `{key}`, so coverage is not established"
                    ));
                }
            },
        }
    }
    // These two are always emitted by a current producer (0 when nothing was
    // dropped); a missing key means the document predates the disclosure, so
    // dropped seams cannot be ruled out.
    // #18050: the strongly gripped part of `omitted_by_policy` (optional,
    // present only when nonzero) was evaluated and found a discriminating
    // test, so it is not a dropped seam. A malformed value, or one above the
    // policy count, establishes nothing and leaves the whole count standing.
    let strongly_gripped_omitted = match scope.get("strongly_gripped_omitted_seams") {
        None => 0,
        Some(value) => match value.as_u64() {
            Some(count) => count,
            None => {
                return Some(
                    "the current gate decision's analysis scope has a malformed `strongly_gripped_omitted_seams`, so coverage is not established"
                        .to_string(),
                );
            }
        },
    };
    for key in ["cap_omitted_seams", "omitted_by_policy"] {
        let not_dropped = if key == "omitted_by_policy" {
            strongly_gripped_omitted
        } else {
            0
        };
        match scope.get(key).map(Value::as_u64) {
            Some(Some(count)) if count == not_dropped => {}
            Some(Some(count)) if count < not_dropped => {
                return Some(format!(
                    "the current gate decision's analysis scope reports more `strongly_gripped_omitted_seams` than `{key}`, so coverage is not established"
                ));
            }
            Some(Some(count)) if key == "omitted_by_policy" => {
                let PolicyOmissions::RefuseIn(owner) = policy_omissions else {
                    continue;
                };
                if let Some(reason) =
                    policy_omission_reason(scope, count - not_dropped, entry_path, owner)
                {
                    return Some(reason);
                }
            }
            Some(Some(_)) => {
                return Some(format!(
                    "the current analysis dropped seams (`{key}` > 0), so absence is not evidence of resolution"
                ));
            }
            Some(None) => {
                return Some(format!(
                    "the current gate decision's analysis scope has a malformed `{key}`, so coverage is not established"
                ));
            }
            None => {
                return Some(format!(
                    "the current gate decision's analysis scope does not disclose `{key}` (produced by an older build), so dropped seams cannot be ruled out; regenerate it"
                ));
            }
        }
    }
    // Emitted only when above zero (#14082), so absent means none.
    if policy_omissions == PolicyOmissions::AllowJudged {
        match scope.get("static_limited_omitted_seams").map(Value::as_u64) {
            None | Some(Some(0)) => {}
            Some(Some(_)) if in_fully_judged_function(scope, entry_path, comment_line) => {}
            Some(_) => {
                return Some(
                    "the current analysis withheld seams it could not judge (`static_limited_omitted_seams`) and does not list this line in a fully judged changed function, so absence is not evidence of resolution"
                        .to_string(),
                );
            }
        }
    }
    let Some(path) = entry_path
        .map(normalize_scope_path)
        .filter(|p| !p.is_empty())
    else {
        return Some(
            "the baseline entry has no path to join against the analyzed scope".to_string(),
        );
    };
    // Coverage is the set of production files the seam analysis evaluated.
    // `changed_files` also lists non-Rust and test files the Rust-seam
    // analysis never read, so it is not a coverage claim.
    if scope.get("changed_files").is_some_and(|v| !v.is_array()) {
        return Some(
            "the current gate decision's analysis scope has a malformed `changed_files`, so coverage is not established"
                .to_string(),
        );
    }
    let Some(production) = scope
        .get("changed_production_files")
        .and_then(Value::as_array)
    else {
        return Some(
            "the current gate decision's analysis scope has no usable `changed_production_files`, so coverage is not established"
                .to_string(),
        );
    };
    let mut covered = false;
    for item in production {
        let Some(file) = item.as_str() else {
            return Some(
                "the current gate decision's analysis scope has a non-string entry in `changed_production_files`, so coverage is not established"
                    .to_string(),
            );
        };
        if normalize_scope_path(file) == path {
            covered = true;
        }
    }
    let declined_hit = match scope.get("parser_declined_files") {
        None => false,
        Some(Value::Array(items)) => items.iter().any(|item| {
            item.as_str()
                .is_none_or(|f| normalize_scope_path(f) == path)
        }),
        Some(_) => {
            return Some(
                "the current gate decision's analysis scope has a malformed `parser_declined_files`, so coverage is not established"
                    .to_string(),
            );
        }
    };
    if declined_hit {
        return Some(format!(
            "`{path}` was not parsed (nesting budget, parse error or non-UTF-8; lexical fallback extracts no seams), so absence is not evidence of resolution"
        ));
    }
    let absent_hit = match scope.get("absent_changed_files") {
        None => false,
        Some(Value::Array(items)) => items.iter().any(|item| {
            item.as_str()
                .is_none_or(|f| normalize_scope_path(f) == path)
        }),
        Some(_) => {
            return Some(
                "the current gate decision's analysis scope has a malformed `absent_changed_files`, so coverage is not established"
                    .to_string(),
            );
        }
    };
    if absent_hit {
        return Some(format!(
            "`{path}` is absent from the working tree the current analysis read, so it was not evaluated"
        ));
    }
    if covered {
        None
    } else {
        // #20367: a PR that only adds tests changes no production file, so
        // its own decision can never cover the entry. Repo-wide evidence can,
        // for Rust.
        let route = if matches!(policy_omissions, PolicyOmissions::RefuseIn(_))
            && path.ends_with(".rs")
        {
            "; to evaluate it, follow \"After a test-only change\" in docs/BASELINE_LEDGER_WORKFLOW.md"
        } else {
            ""
        };
        Some(format!(
            "`{path}` is outside the files the current analysis covered (scope `{kind}`){route}"
        ))
    }
}

/// Coverage by a producer-disclosed complete whole-Rust-workspace run (#9599,
/// the gap-ledger path). The disclosure is independent of which records
/// survive, and `gate evaluate` only emits it while the ledger still holds
/// exactly the record set it was made for. Any non-Rust path (Python,
/// TypeScript, Markdown, ...) was never read by that analysis.
fn workspace_scope_not_evaluated_reason(
    scope: &Value,
    analyzed_files: Option<&BTreeSet<&str>>,
    entry_path: Option<&str>,
) -> Option<String> {
    let well_formed = scope.get("run_status").and_then(Value::as_str) == Some("complete")
        && scope.get("basis").and_then(Value::as_str) == Some("repo_exposure_complete_run")
        && scope.pointer("/corpus/scope").and_then(Value::as_str) == Some("rust_workspace")
        && scope.pointer("/corpus/unavailable").is_none()
        && scope
            .pointer("/corpus/files_content_hash")
            .and_then(Value::as_str)
            .is_some_and(crate::output::gap_source_subject::is_corpus_hash_shape)
        && scope
            .pointer("/corpus/cache_schema_version")
            .is_some_and(Value::is_string)
        && analyzed_files.is_some()
        && scope
            .get("corpus")
            .and_then(crate::output::gap_source_subject::analysis_inputs)
            .is_some()
        && scope.get("records_total").is_some_and(Value::is_u64)
        && scope
            .get("records_digest")
            .and_then(Value::as_str)
            .is_some_and(|digest| {
                digest.strip_prefix("sha256:").is_some_and(|hex| {
                    hex.len() == 64
                        && hex
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                })
            });
    if !well_formed {
        return Some(
            "the current gate decision's workspace coverage disclosure is malformed or incomplete, so file coverage is not established"
                .to_string(),
        );
    }
    let Some(raw) = entry_path.filter(|p| !p.is_empty()) else {
        return Some(
            "the baseline entry has no path to join against the analyzed scope".to_string(),
        );
    };
    if let Some(why) = crate::output::gap_source_subject::rust_workspace_path_gap(raw) {
        return Some(format!(
            "`{raw}` is not established as a file the complete workspace run analyzed: {why}"
        ));
    }
    if analyzed_files.is_some_and(|files| files.contains(raw)) {
        return None;
    }
    Some(format!(
        "`{raw}` is not established as a file the complete workspace run analyzed: the producer did not disclose this path as analyzed production source"
    ))
}

fn normalize_scope_path(path: &str) -> String {
    let unified = path.trim().replace('\\', "/");
    unified.trim_start_matches("./").to_string()
}

fn not_evaluated_item(baseline: &BaselineRecord, reason: String) -> DeltaItem {
    let mut item = stale_item(
        baseline,
        format!(
            "Reviewed baseline identity is absent from current gate-decision evidence but was not evaluated: {reason}. It is neither resolved nor removable; run a full-scope analysis covering the entry before treating it as fixed."
        ),
    );
    item.not_evaluated = Some(reason);
    item
}

/// #14898: a baseline entry absent because the current side withheld its
/// owner by an owner opt-out. Suppressed, never resolved.
fn withheld_item(baseline: &BaselineRecord, reason: String) -> DeltaItem {
    let mut item = stale_item(
        baseline,
        format!(
            "Reviewed baseline identity is absent from current gate-decision evidence because {reason}. It is withheld, not resolved; remove the attribute to analyze it again."
        ),
    );
    item.bucket = Bucket::Suppressed;
    item.repair = repair_for_bucket(Bucket::Suppressed);
    item.withheld_by = Some(OWNER_MUTANTS_SKIP);
    item
}

/// The owner opt-out reason vocabulary (`OwnerOptOutReason::MutantsSkip`).
const OWNER_MUTANTS_SKIP: &str = "owner_mutants_skip";

fn missing_current_input_item(baseline: &BaselineRecord) -> DeltaItem {
    DeltaItem {
        bucket: Bucket::MissingCurrentInput,
        identity: baseline.identity.clone(),
        path: baseline.path.clone(),
        line: baseline.line,
        static_class: baseline.static_class.clone(),
        decision: baseline.decision.clone(),
        reason: "Required current gate-decision evidence is unavailable; baseline movement cannot be classified.".to_string(),
        missing_discriminator: baseline.evidence.missing_discriminator.clone(),
        suggested_test: suggested_test(&baseline.evidence, &Evidence::default()),
        repair: repair("provide_current_gate_decision"),
        review: baseline.review.clone(),
        baseline_match_kind: None,
        stale_baseline_warning: false,
        matched_legacy_identity: None,
        canonical_replacement_candidate: None,
        analyzer_version_discontinuity: None,
        not_evaluated: None,
        withheld_by: None,
    }
}

fn invalid_baseline_item(value: &Value) -> DeltaItem {
    DeltaItem {
        bucket: Bucket::InvalidBaselineEntry,
        identity: Identity::default(),
        path: string_field(value.get("path"))
            .or_else(|| string_field(value.pointer("/placement/path"))),
        line: value
            .get("line")
            .and_then(Value::as_u64)
            .or_else(|| value.pointer("/placement/line").and_then(Value::as_u64)),
        static_class: string_field(value.get("static_class")),
        decision: string_field(value.get("decision")),
        reason:
            "Baseline entry is missing canonical_gap_id, seam_id, source_id, id, dedupe_key, and fallback identity."
                .to_string(),
        missing_discriminator: string_field(value.pointer("/evidence/missing_discriminator")),
        suggested_test: SuggestedTest {
            recommended_test: string_field(value.pointer("/evidence/recommended_test")),
            assertion_shape: string_field(value.pointer("/evidence/assertion_shape")),
        },
        repair: repair("repair_or_remove_baseline_entry"),
        review: review_metadata_from_value(value.get("review")),
        baseline_match_kind: None,
        stale_baseline_warning: false,
        matched_legacy_identity: None,
        canonical_replacement_candidate: None,
        analyzer_version_discontinuity: None,
        not_evaluated: None,
        withheld_by: None,
    }
}

fn is_suppressed(current: &CurrentDecision) -> bool {
    current.decision == "suppressed"
        || current.decision == "not_applicable"
        || current.severity.as_deref() == Some("off")
        || current.evidence.suppressed
        || current.evidence.configured_off
}

fn matched_reason(bucket: Bucket, current: &CurrentDecision) -> String {
    match bucket {
        Bucket::StillPresent => {
            "Reviewed baseline identity is still present in current gate-decision evidence."
                .to_string()
        }
        Bucket::Acknowledged => current
            .gate_reason
            .clone()
            .unwrap_or_else(|| "Current decision is acknowledged and remains visible.".to_string()),
        Bucket::Suppressed => current
            .gate_reason
            .clone()
            .unwrap_or_else(|| "Current decision is suppressed or configured off.".to_string()),
        _ => "Current decision matched reviewed baseline evidence.".to_string(),
    }
}

fn unmatched_current_reason(bucket: Bucket, current: &CurrentDecision) -> String {
    match bucket {
        Bucket::NewPolicyEligible => {
            "Current policy-eligible gap is not present in the reviewed baseline.".to_string()
        }
        Bucket::Acknowledged => current
            .gate_reason
            .clone()
            .unwrap_or_else(|| "Current decision is acknowledged and remains visible.".to_string()),
        Bucket::Suppressed => current
            .gate_reason
            .clone()
            .unwrap_or_else(|| "Current decision is suppressed or configured off.".to_string()),
        _ => "Current decision is not present in the reviewed baseline.".to_string(),
    }
}

fn suggested_test(primary: &Evidence, fallback: &Evidence) -> SuggestedTest {
    SuggestedTest {
        recommended_test: primary
            .recommended_test
            .clone()
            .or_else(|| fallback.recommended_test.clone()),
        assertion_shape: primary
            .assertion_shape
            .clone()
            .or_else(|| fallback.assertion_shape.clone()),
    }
}

fn repair_for_bucket(bucket: Bucket) -> Repair {
    match bucket {
        Bucket::StillPresent => repair("keep_visible_or_burn_down"),
        Bucket::Resolved => repair("remove_resolved_from_baseline_when_reviewed"),
        Bucket::NewPolicyEligible => Repair {
            action: "add_focused_test_or_acknowledge".to_string(),
            verify_command: Some("ripr agent verify --root . --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json".to_string()),
        },
        Bucket::Acknowledged => repair("review_acknowledgement"),
        Bucket::Suppressed => repair("review_suppression_or_config"),
        Bucket::StaleBaselineEntry => repair("inspect_or_refresh_baseline_entry"),
        Bucket::InvalidBaselineEntry => repair("repair_or_remove_baseline_entry"),
        Bucket::MissingCurrentInput => repair("provide_current_gate_decision"),
    }
}

fn repair(action: &str) -> Repair {
    Repair {
        action: action.to_string(),
        verify_command: None,
    }
}

fn count_items(items: &[DeltaItem]) -> DeltaCounts {
    let mut counts = DeltaCounts::default();
    for item in items {
        match item.bucket {
            Bucket::StillPresent => counts.still_present += 1,
            Bucket::Resolved => counts.resolved += 1,
            Bucket::NewPolicyEligible => counts.new_policy_eligible += 1,
            Bucket::Acknowledged => counts.acknowledged += 1,
            Bucket::Suppressed => counts.suppressed += 1,
            Bucket::StaleBaselineEntry => counts.stale_baseline_entry += 1,
            Bucket::InvalidBaselineEntry => counts.invalid_baseline_entry += 1,
            Bucket::MissingCurrentInput => counts.missing_current_input += 1,
        }
        if item.stale_baseline_warning {
            counts.legacy_fallback_match += 1;
        }
    }
    counts
}

fn inputs_json(inputs: &BaselineDeltaInputs) -> Value {
    json!({
        "baseline": inputs.baseline,
        "current_gate_decision": inputs.current_gate_decision,
        "pr_guidance": inputs.pr_guidance,
        "agent_receipt": inputs.agent_receipt,
    })
}

fn baseline_summary_json(summary: &BaselineSummary) -> Value {
    json!({
        "path": summary.path,
        "schema_version": summary.schema_version,
        "entries": summary.entries,
        "valid": summary.valid,
        "stale": summary.stale,
        "invalid": summary.invalid,
    })
}

fn delta_json(delta: &DeltaCounts) -> Value {
    json!({
        "still_present": delta.still_present,
        "resolved": delta.resolved,
        "new_policy_eligible": delta.new_policy_eligible,
        "acknowledged": delta.acknowledged,
        "suppressed": delta.suppressed,
        "stale_baseline_entry": delta.stale_baseline_entry,
        "invalid_baseline_entry": delta.invalid_baseline_entry,
        "missing_current_input": delta.missing_current_input,
        "legacy_fallback_match": delta.legacy_fallback_match,
    })
}

fn item_json(item: &DeltaItem, causal_projection: Option<&CausalDeltaArtifact>) -> Value {
    let mut output = json!({
        "bucket": item.bucket.as_str(),
        "identity": {
            "canonical_gap_id": item.identity.canonical_gap_id,
            "seam_id": item.identity.seam_id,
            "source_id": item.identity.source_id,
            "id": item.identity.id,
            "dedupe_key": item.identity.dedupe_key,
            "fallback": item.identity.fallback,
            "matched_by": item.identity.matched_by,
        },
        "path": item.path,
        "line": item.line,
        "static_class": item.static_class,
        "decision": item.decision,
        "reason": item.reason,
        "missing_discriminator": item.missing_discriminator,
        "suggested_test": {
            "recommended_test": item.suggested_test.recommended_test,
            "assertion_shape": item.suggested_test.assertion_shape,
        },
        "repair": {
            "action": item.repair.action,
            "verify_command": item.repair.verify_command,
        },
        "review": review_metadata_json(&item.review),
    });
    if let Some(projection) = causal_projection
        && let Some(delta) = projection.delta_for(item.identity.canonical_gap_id.as_deref())
        && let Some(object) = output.as_object_mut()
    {
        insert_canonical_delta_fields(object, delta);
    }
    // Additive (issue #1964): present only on legacy fallback-only joins, so
    // canonical-match and baseline-new items render byte-identical to before
    // the disclosure existed. Mirrors the gate-decision `baseline_match_kind`
    // vocabulary (RIPR-SPEC-0014 § Baseline Comparison).
    if item.stale_baseline_warning
        && let Some(object) = output.as_object_mut()
    {
        object.insert(
            "baseline_match_kind".to_string(),
            Value::String(
                item.baseline_match_kind
                    .clone()
                    .unwrap_or_else(|| BASELINE_MATCH_KIND_LEGACY_PATH_LINE_CLASS.to_string()),
            ),
        );
        object.insert("stale_baseline_warning".to_string(), Value::Bool(true));
        object.insert(
            "matched_legacy_identity".to_string(),
            item.matched_legacy_identity
                .clone()
                .map_or(Value::Null, Value::String),
        );
        object.insert(
            "canonical_replacement_candidate".to_string(),
            item.canonical_replacement_candidate
                .clone()
                .map_or(Value::Null, Value::String),
        );
    }
    // Additive (issue #7421): present only on analyzer-version identity
    // discontinuity items, so same-build items render byte-identical to
    // before the disclosure existed. A `null` side records that side's build
    // predates subject.analyzer_version persistence.
    if let Some(discontinuity) = item.analyzer_version_discontinuity.as_ref()
        && let Some(object) = output.as_object_mut()
    {
        object.insert(
            "analyzer_version_discontinuity".to_string(),
            json!({
                "baseline_analyzer_version": discontinuity.baseline,
                "current_analyzer_version": discontinuity.current,
            }),
        );
    }
    // Additive (issue #9301 F2): present only on baseline entries whose
    // absence was outside the analyzed scope, so in-scope items render
    // byte-identical to before. The bucket stays `stale_baseline_entry` so
    // every consumer that withholds on stale entries keeps withholding.
    if let Some(reason) = item.not_evaluated.as_ref()
        && let Some(object) = output.as_object_mut()
    {
        object.insert("evaluation".to_string(), json!("not_evaluated"));
        object.insert("not_evaluated_reason".to_string(), json!(reason));
    }
    // Additive (#14898): present only on entries withheld by an owner
    // opt-out, so every other item renders byte-identical to before.
    if let Some(reason) = item.withheld_by
        && let Some(object) = output.as_object_mut()
    {
        object.insert("withheld_by".to_string(), json!(reason));
    }
    output
}

fn review_metadata_from_value(value: Option<&Value>) -> Option<ReviewMetadata> {
    let value = value?;
    if !value.is_object() {
        return None;
    }
    Some(ReviewMetadata {
        reviewed: value.get("reviewed").and_then(Value::as_bool),
        owner: string_field(value.get("owner")),
        reason: string_field(value.get("reason")),
        created_at: string_field(value.get("created_at")),
        review_after: string_field(value.get("review_after")),
        source: string_field(value.get("source")),
    })
}

fn review_metadata_json(review: &Option<ReviewMetadata>) -> Value {
    match review {
        Some(review) => json!({
            "reviewed": review.reviewed,
            "owner": review.owner,
            "reason": review.reason,
            "created_at": review.created_at,
            "review_after": review.review_after,
            "source": review.source,
        }),
        None => Value::Null,
    }
}

fn bucket_order() -> [Bucket; 8] {
    [
        Bucket::StillPresent,
        Bucket::Resolved,
        Bucket::NewPolicyEligible,
        Bucket::Acknowledged,
        Bucket::Suppressed,
        Bucket::StaleBaselineEntry,
        Bucket::InvalidBaselineEntry,
        Bucket::MissingCurrentInput,
    ]
}

fn count_for_bucket(delta: &DeltaCounts, bucket: Bucket) -> usize {
    match bucket {
        Bucket::StillPresent => delta.still_present,
        Bucket::Resolved => delta.resolved,
        Bucket::NewPolicyEligible => delta.new_policy_eligible,
        Bucket::Acknowledged => delta.acknowledged,
        Bucket::Suppressed => delta.suppressed,
        Bucket::StaleBaselineEntry => delta.stale_baseline_entry,
        Bucket::InvalidBaselineEntry => delta.invalid_baseline_entry,
        Bucket::MissingCurrentInput => delta.missing_current_input,
    }
}

fn item_headline(item: &DeltaItem) -> String {
    match (
        item.path.as_deref(),
        item.line,
        item.static_class.as_deref(),
    ) {
        (Some(path), Some(line), Some(class)) => format!("{path}:{line} {class}"),
        (Some(path), Some(line), None) => format!("{path}:{line}"),
        (Some(path), None, Some(class)) => format!("{path} {class}"),
        (Some(path), None, None) => path.to_string(),
        _ => item.identity.sort_key(),
    }
}

/// Whether a current gate decision is a gap ledger's record of a seam that is
/// already observed. The whole-workspace ledger lists every seam, so a closed
/// gap leaves this row behind instead of disappearing (#20367). It joins no
/// baseline entry; the analysis scope then decides whether the entry's absence
/// counts as resolved.
pub(super) fn is_already_observed(value: &Value) -> bool {
    string_field(value.get("gap_state")).as_deref()
        == Some(crate::domain::EvidenceState::AlreadyObserved.as_str())
}

/// Whether a current gate decision is a gap ledger's record of a gap that is
/// still open. The gate does not judge a whole-workspace ledger's records
/// (`repo_scoped_not_pr_local`), so each reads `not_applicable`; that says
/// nothing about the gap, which is neither suppressed nor closed (#21191).
pub(super) fn is_open_ledger_gap(value: &Value) -> bool {
    use crate::domain::EvidenceState;
    let state = string_field(value.get("gap_state"));
    let evidence = evidence_from_value(value);
    string_field(value.get("decision")).as_deref() == Some("not_applicable")
        && string_field(value.get("source")).as_deref() == Some("gap_decision_ledger")
        && [
            EvidenceState::Actionable,
            EvidenceState::StaticLimitation,
            EvidenceState::Unknown,
        ]
        .iter()
        .any(|open| state.as_deref() == Some(open.as_str()))
        && string_field(value.get("severity")).as_deref() != Some("off")
        && !evidence.suppressed
        && !evidence.configured_off
}

/// The current side's `check_gap_id` (#20363).
pub(super) fn check_gap_id_from_value(value: &Value) -> Option<String> {
    string_field(value.get("check_gap_id"))
}

pub(super) fn canonical_gap_id_from_value(value: &Value) -> Option<String> {
    string_field(value.get("canonical_gap_id"))
        .or_else(|| string_field(value.pointer("/identity/canonical_gap_id")))
        .or_else(|| string_field(value.pointer("/evidence_record/canonical_gap_id")))
}

fn string_field(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(ToOwned::to_owned)
}

pub(crate) use crate::output::path::display_path;

pub(crate) fn stale_baseline_entry_bucket_title() -> &'static str {
    Bucket::StaleBaselineEntry.title()
}

/// Recovery text appended to gate baseline refusals when the defect names a
/// fixable ledger-shape problem (#20370).
pub(crate) fn gate_baseline_document_recover_hint(defect: &str) -> Option<&'static str> {
    if defect.contains("unsupported schema_version") {
        Some(
            "upgrade ripr to a release that supports this schema, or re-create the baseline with \
             `ripr baseline create --from <gate-decision.json>` on the current ripr",
        )
    } else if defect.contains("field `kind`") || defect.contains("`kind:") {
        Some(
            "pass a gate baseline ledger (`kind: gate_baseline` with an `entries` array) from \
             `ripr baseline create`, or edit `kind` to `gate_baseline`",
        )
    } else {
        None
    }
}

fn unsupported_baseline_schema_version_warning(path: &str, found: Option<&str>) -> String {
    let found = found.unwrap_or("<missing>");
    format!(
        "required baseline input {path} has unsupported schema_version `{found}`; expected \
         `{SCHEMA_VERSION}`; upgrade ripr to a release that supports this schema, or re-create the \
         baseline with `ripr baseline create --from <gate-decision.json>` on the current ripr"
    )
}

fn unsupported_baseline_kind_warning(path: &str, kind: &str) -> String {
    let expected = crate::output::baseline::BASELINE_LEDGER_KIND;
    format!(
        "required baseline input {path} has unsupported kind `{kind}`; expected \
         `{expected}`; pass a gate baseline ledger from `ripr baseline create`, or edit `kind` to \
         `{expected}`"
    )
}

/// The ledger entries without those that repeat an earlier one in full, by the
/// rule of [`dedupe_baseline_records`], so that a report which counts entries
/// counts the ones the delta compares.
pub(super) fn unique_baseline_entries(entries: &[Value]) -> Vec<&Value> {
    let mut kept_by_key = BTreeMap::<String, Vec<BaselineRecord>>::new();
    entries
        .iter()
        .filter(|value| {
            let Some(record) = baseline_record_from_value(value) else {
                return true;
            };
            let kept = kept_by_key.entry(record.identity.sort_key()).or_default();
            let repeats = kept.contains(&record);
            if !repeats {
                kept.push(record);
            }
            !repeats
        })
        .collect()
}

/// Drop an entry that repeats an earlier one in full, and say so. Entries that
/// share only an identity stay: each covers a gap of its own (#20365).
fn dedupe_baseline_records(
    path: &str,
    entries: Vec<BaselineRecord>,
    warnings: &mut Vec<String>,
) -> Vec<BaselineRecord> {
    let mut deduped: Vec<BaselineRecord> = Vec::new();
    let mut kept_by_key = BTreeMap::<String, Vec<usize>>::new();
    let mut duplicate_keys = BTreeMap::<String, usize>::new();
    for entry in entries {
        let key = entry.identity.sort_key();
        let kept = kept_by_key.entry(key.clone()).or_default();
        if kept.iter().any(|at| deduped.get(*at) == Some(&entry)) {
            *duplicate_keys.entry(key).or_insert(0) += 1;
            continue;
        }
        kept.push(deduped.len());
        deduped.push(entry);
    }
    if duplicate_keys.is_empty() {
        return deduped;
    }
    let duplicate_rows: usize = duplicate_keys.values().sum();
    let examples = duplicate_keys
        .keys()
        .take(3)
        .map(|key| format!("`{key}`"))
        .collect::<Vec<_>>()
        .join(", ");
    warnings.push(format!(
        "required baseline input {path} carries {duplicate_rows} duplicate entr{} for {} {}; only the first of each is used for matching",
        if duplicate_rows == 1 { "y" } else { "ies" },
        if duplicate_keys.len() == 1 { "identity" } else { "identities" },
        examples,
    ));
    deduped
}

fn collapse_baseline_entry_warnings(warnings: &mut Vec<String>) {
    collapse_analyzer_discontinuity_warnings(warnings);
    collapse_warnings_matching(
        warnings,
        "is absent from current evidence but not evaluated:",
        "are absent from current evidence but not evaluated in the current analysis scope",
    );
    collapse_warnings_matching(
        warnings,
        "matched current evidence by fallback path/line/static_class but canonical identity diverged",
        "matched current evidence by fallback path/line/static_class but canonical identity diverged (treated as stale, not historical)",
    );
    collapse_warnings_matching(
        warnings,
        "current decisions by fallback path/line/static_class; treated as stale",
        "matched multiple current decisions by fallback path/line/static_class and are treated as stale, not historical",
    );
    collapse_fallback_notice_warnings(warnings);
}

fn collapse_analyzer_discontinuity_warnings(warnings: &mut Vec<String>) {
    let needle = "treated as stale identity discontinuity, not resolved debt";
    let (matched, rest): (Vec<_>, Vec<_>) = warnings
        .drain(..)
        .partition(|warning| warning.contains(needle));
    warnings.extend(rest);
    if matched.is_empty() {
        return;
    }
    if matched.len() == 1 {
        warnings.push(matched.into_iter().next().unwrap_or_default());
        return;
    }
    let first = matched.first().map(String::as_str).unwrap_or_default();
    let example = baseline_entry_identity_from_warning(first)
        .unwrap_or_else(|| "see the delta items for identities".to_string());
    let build_clause = analyzer_discontinuity_clause(first).unwrap_or_else(|| {
        "the producing analyzer build changed (see the delta items for baseline and current builds)"
            .to_string()
    });
    warnings.push(format!(
        "{} baseline entries are absent from current evidence but {build_clause}; treated as stale identity discontinuity, not resolved debt; first: {example}",
        matched.len()
    ));
}

fn analyzer_discontinuity_clause(warning: &str) -> Option<String> {
    let after_but = warning.split("but ").nth(1)?;
    let clause = after_but
        .split("; treated as stale identity discontinuity")
        .next()?;
    let clause = clause.trim();
    if clause.is_empty() {
        None
    } else {
        Some(clause.to_string())
    }
}

fn collapse_fallback_notice_warnings(warnings: &mut Vec<String>) {
    let (matched, rest): (Vec<_>, Vec<_>) = warnings.drain(..).partition(|warning| {
        warning.contains("matched current evidence by fallback path/line/static_class")
            && !warning.contains(" but ")
            && !warning.contains("current decisions by")
    });
    warnings.extend(rest);
    if matched.is_empty() {
        return;
    }
    if matched.len() == 1 {
        warnings.push(matched.into_iter().next().unwrap_or_default());
        return;
    }
    let first = matched.first().map(String::as_str).unwrap_or_default();
    let example = baseline_entry_identity_from_warning(first)
        .unwrap_or_else(|| "see the delta items for identities".to_string());
    warnings.push(format!(
        "{} baseline entries matched current evidence by fallback path/line/static_class; first: {example}",
        matched.len()
    ));
}

fn kind_display(value: &Value) -> String {
    value.to_string()
}

fn collapse_warnings_matching(warnings: &mut Vec<String>, needle: &str, summary: &str) {
    let (matched, rest): (Vec<_>, Vec<_>) = warnings
        .drain(..)
        .partition(|warning| warning.contains(needle));
    warnings.extend(rest);
    if matched.is_empty() {
        return;
    }
    if matched.len() == 1 {
        warnings.push(matched.into_iter().next().unwrap_or_default());
        return;
    }
    let first = matched.first().map(String::as_str).unwrap_or_default();
    let example = baseline_entry_identity_from_warning(first)
        .unwrap_or_else(|| "see the delta items for identities".to_string());
    warnings.push(format!(
        "{} baseline entries {summary}; first: {example}",
        matched.len()
    ));
}

fn baseline_entry_identity_from_warning(warning: &str) -> Option<String> {
    let rest = warning.strip_prefix("baseline entry ")?;
    let identity = rest.split_whitespace().next()?;
    Some(identity.to_string())
}

#[cfg(test)]
mod tests;
