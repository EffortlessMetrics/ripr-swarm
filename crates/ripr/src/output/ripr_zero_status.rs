use super::baseline_delta::stale_baseline_entry_bucket_title;
use super::first_pr::{ProofPathLabels, REPAIR_AFTER_PHASE_LABEL, REPAIR_AFTER_PHASE_STEP};
use super::gap_decision_ledger::{self, GapRecord};
use super::gate::{
    GATE_DECISION_KNOWN_STATUSES, GATE_STATUS_CONFIG_ERROR, blocked_producer_warnings,
    disclosed_excluded_languages, discloses_blocked_producer_outcome,
    discloses_bounded_analysis_document, discloses_limited_findings_bound,
    discloses_limited_partial_scope, discloses_malformed_excluded_languages,
    incomplete_analysis_outcome_kind,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const SCHEMA_VERSION: &str = "0.1";
const REPORT_KIND: &str = "ripr_zero_status";
const LIMITS_NOTE: &str = "Read-only advisory RIPR Zero status over existing static RIPR artifacts; gate-decision remains the pass/fail authority.";
const RIPR_ZERO_LIMITS_NOTE: &str = "RIPR 0 means no visible unresolved behavioral test-grip gaps under configured scope and policy; it is not a coverage or runtime adequacy claim.";
pub(crate) const DEFAULT_RIPR_ZERO_STATUS_OUT: &str = "target/ripr/reports/ripr-zero-status.json";
pub(crate) const DEFAULT_RIPR_ZERO_STATUS_MD_OUT: &str = "target/ripr/reports/ripr-zero-status.md";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RiprZeroStatusInput {
    pub(crate) root: String,
    pub(crate) generated_at: String,
    pub(crate) baseline_path: Option<String>,
    pub(crate) delta_path: String,
    pub(crate) gap_ledger_path: Option<String>,
    pub(crate) gate_path: Option<String>,
    pub(crate) pr_guidance_path: Option<String>,
    pub(crate) recommendation_calibration_path: Option<String>,
    pub(crate) baseline_json: Option<Result<String, String>>,
    pub(crate) delta_json: Result<String, String>,
    pub(crate) gap_ledger_json: Option<Result<String, String>>,
    pub(crate) gate_json: Option<Result<String, String>>,
    pub(crate) pr_guidance_json: Option<Result<String, String>>,
    pub(crate) recommendation_calibration_json: Option<Result<String, String>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RiprZeroStatusReport {
    root: String,
    generated_at: String,
    status: String,
    inputs: RiprZeroInputs,
    ripr_zero: RiprZeroSummary,
    baseline: BaselineSummary,
    debt_delta: DebtDeltaSummary,
    trend: TrendSummary,
    top_debt_areas: Vec<TopDebtArea>,
    repair_routes: Vec<RepairRoute>,
    warnings: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RiprZeroInputs {
    baseline: Option<String>,
    baseline_debt_delta: String,
    gap_decision_ledger: Option<String>,
    gate_decision: Option<String>,
    pr_guidance: Option<String>,
    recommendation_calibration: Option<String>,
    previous_status: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RiprZeroSummary {
    state: String,
    target_source: String,
    visible_unresolved: usize,
    new_policy_eligible: usize,
    blocking_candidates: usize,
    acknowledged: usize,
    suppressed: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BaselineSummary {
    path: Option<String>,
    entries: usize,
    still_present: usize,
    resolved: usize,
    age_days: Option<i64>,
    metadata: MetadataCounts,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct MetadataCounts {
    current: usize,
    stale: usize,
    missing_metadata: usize,
    unknown: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct DebtDeltaSummary {
    still_present: usize,
    resolved: usize,
    new: usize,
    new_policy_eligible: usize,
    acknowledged: usize,
    suppressed: usize,
    stale: usize,
    invalid: usize,
    missing_input: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TrendSummary {
    source: String,
    window: Option<String>,
    visible_unresolved_delta: Option<i64>,
    resolved_delta: Option<i64>,
    new_policy_eligible_delta: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TopDebtArea {
    rank: usize,
    area: String,
    visible_unresolved: usize,
    new_policy_eligible: usize,
    stale_baseline_entries: usize,
    top_static_class: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RepairRoute {
    rank: usize,
    source: String,
    gap_id: Option<String>,
    canonical_gap_id: Option<String>,
    seam_id: Option<String>,
    path: Option<String>,
    line: Option<u64>,
    static_class: Option<String>,
    missing_discriminator: Option<String>,
    suggested_test: Option<String>,
    related_test: Option<String>,
    verify_command: Option<String>,
    /// The repair transaction's start (#3906), carried from the delta item's
    /// `evidence_record.canonical_item.repair_command`. That record names it
    /// only past the fail-closed repair-packet flip; zero status never builds
    /// one from a seam id.
    repair_command: Option<String>,
    /// The carried repair start, or `None`. Never a synthesized `agent start`.
    agent_command: Option<String>,
    static_limitations: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct DeltaParse {
    status: ParseStatus,
    baseline_path: Option<String>,
    baseline_entries: usize,
    counts: DebtDeltaSummary,
    items: Vec<DeltaItem>,
    warnings: Vec<String>,
    partial_denominator: bool,
    counts_items_mismatch: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct GapLedgerParse {
    status: ParseStatus,
    supplied: bool,
    ripr_zero_targets: usize,
    repair_routes: Vec<RepairRoute>,
    warnings: Vec<String>,
    partial_denominator: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ParseStatus {
    #[default]
    Loaded,
    Missing,
    Invalid,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DeltaItem {
    bucket: String,
    identity: Identity,
    path: Option<String>,
    line: Option<u64>,
    static_class: Option<String>,
    missing_discriminator: Option<String>,
    suggested_test: SuggestedTest,
    repair: Repair,
    evidence_record: Option<EvidenceRecordRepairContext>,
    review: Option<ReviewMetadata>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct EvidenceRecordRepairContext {
    seam_id: Option<String>,
    path: Option<String>,
    line: Option<u64>,
    static_class: Option<String>,
    missing_discriminator: Option<String>,
    suggested_test: Option<String>,
    related_test: Option<String>,
    verify_command: Option<String>,
    repair_command: Option<String>,
    static_limitations: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Identity {
    seam_id: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct SuggestedTest {
    recommended_test: Option<String>,
    assertion_shape: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Repair {
    verify_command: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct ReviewMetadata {
    invalid: bool,
    owner: Option<String>,
    reason: Option<String>,
    created_at: Option<String>,
    review_after: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct GateParse {
    blocking_candidates: usize,
    failed: bool,
    warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct BaselineParse {
    entries: usize,
    metadata: MetadataCounts,
    created_at: Option<String>,
    warnings: Vec<String>,
    supplied: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct AreaAccumulator {
    visible_unresolved: usize,
    new_policy_eligible: usize,
    stale_baseline_entries: usize,
    class_counts: BTreeMap<String, usize>,
}

pub(crate) fn build_ripr_zero_status_report(input: RiprZeroStatusInput) -> RiprZeroStatusReport {
    let delta = parse_delta(&input.delta_path, input.delta_json);
    let gap_ledger = parse_gap_ledger(input.gap_ledger_path.as_deref(), input.gap_ledger_json);
    let gate = parse_gate(input.gate_path.as_deref(), input.gate_json);
    let baseline = parse_baseline(
        input.baseline_path.as_deref(),
        input.baseline_json,
        &delta,
        &input.generated_at,
    );
    let mut warnings = Vec::new();
    warnings.extend(delta.warnings.clone());
    warnings.extend(gap_ledger.warnings.clone());
    warnings.extend(gate.warnings.clone());
    warnings.extend(baseline.warnings.clone());
    warnings.extend(optional_input_warnings(
        "pr_guidance",
        input.pr_guidance_path.as_deref(),
        input.pr_guidance_json,
    ));
    warnings.extend(optional_input_warnings(
        "recommendation_calibration",
        input.recommendation_calibration_path.as_deref(),
        input.recommendation_calibration_json,
    ));
    warnings.push(
        "Trend evidence is not available; previous status or ledger input was not supplied."
            .to_string(),
    );

    // A partial or contradictory denominator makes the report incomplete,
    // even when every input parsed (#5251 Z2/Z3/Z4).
    let partial_denominator = delta.partial_denominator || gap_ledger.partial_denominator;
    let status = if delta.status == ParseStatus::Loaded
        && !partial_denominator
        && !delta.counts_items_mismatch
        && !gate.failed
    {
        "advisory"
    } else {
        "incomplete"
    }
    .to_string();
    let delta_visible_unresolved =
        delta.counts.still_present + delta.counts.new_policy_eligible + delta.counts.acknowledged;
    // A partial-denominator ledger (blocked, partial-scope, findings-bounded,
    // or incomplete-outcome producer run) is disclosed but never selected as
    // the target denominator: its zero would erase visible delta debt. The
    // delta keeps the debt signal while the report stays incomplete (#6095
    // review).
    let target_from_gap_ledger = gap_ledger.supplied
        && gap_ledger.status == ParseStatus::Loaded
        && !gap_ledger.partial_denominator;
    let visible_unresolved = if target_from_gap_ledger {
        gap_ledger.ripr_zero_targets
    } else {
        delta_visible_unresolved
    };
    let target_source = if target_from_gap_ledger {
        "gap_decision_ledger"
    } else {
        "baseline_debt_delta"
    };
    // Contradictory inputs can never yield a verdict, and a partial
    // denominator or a failed gate evaluation can never yield bare achieved
    // — but visible debt keeps its not_yet signal, disclosed by the parse
    // warnings (#5251 Z2/Z3/Z4/Z5).
    let all_clear = visible_unresolved == 0
        && delta.counts.stale == 0
        && delta.counts.invalid == 0
        && delta.counts.missing_input == 0;
    let state = if delta.status != ParseStatus::Loaded
        || delta.counts_items_mismatch
        || (all_clear && partial_denominator)
        || (all_clear && gate.failed)
    {
        "unknown"
    } else if all_clear {
        "achieved"
    } else {
        "not_yet"
    }
    .to_string();
    let ripr_zero = RiprZeroSummary {
        state,
        target_source: target_source.to_string(),
        visible_unresolved,
        new_policy_eligible: delta.counts.new_policy_eligible,
        blocking_candidates: gate.blocking_candidates,
        acknowledged: delta.counts.acknowledged,
        suppressed: delta.counts.suppressed,
    };
    let baseline_summary = BaselineSummary {
        path: baseline_path_for_summary(
            input.baseline_path.as_deref(),
            delta.baseline_path.as_deref(),
        ),
        entries: baseline.entries,
        still_present: delta.counts.still_present,
        resolved: delta.counts.resolved,
        age_days: baseline
            .created_at
            .as_deref()
            .and_then(|created_at| age_days(created_at, &input.generated_at)),
        metadata: baseline.metadata,
    };
    RiprZeroStatusReport {
        root: input.root,
        generated_at: input.generated_at,
        status,
        inputs: RiprZeroInputs {
            baseline: input.baseline_path,
            baseline_debt_delta: input.delta_path,
            gap_decision_ledger: input.gap_ledger_path,
            gate_decision: input.gate_path,
            pr_guidance: input.pr_guidance_path,
            recommendation_calibration: input.recommendation_calibration_path,
            previous_status: None,
        },
        ripr_zero,
        baseline: baseline_summary,
        debt_delta: delta.counts,
        trend: TrendSummary {
            source: "not_available".to_string(),
            window: None,
            visible_unresolved_delta: None,
            resolved_delta: None,
            new_policy_eligible_delta: None,
        },
        top_debt_areas: top_debt_areas(&delta.items),
        repair_routes: if target_from_gap_ledger && !gap_ledger.repair_routes.is_empty() {
            gap_ledger.repair_routes
        } else {
            repair_routes(&delta.items)
        },
        warnings,
    }
}

/// Advisory warnings the report also carries in its JSON/Markdown bodies; the
/// CLI echoes them to stderr (#9856) so a run that routed from missing inputs
/// is visible in terminals and `2>&1` CI logs.
pub(crate) fn ripr_zero_status_warnings(report: &RiprZeroStatusReport) -> &[String] {
    &report.warnings
}

pub(crate) fn render_ripr_zero_status_json(
    report: &RiprZeroStatusReport,
) -> Result<String, String> {
    serde_json::to_string_pretty(&json!({
        "schema_version": SCHEMA_VERSION,
        "tool": "ripr",
        "kind": REPORT_KIND,
        "status": report.status,
        "root": report.root,
        "generated_at": report.generated_at,
        "inputs": inputs_json(&report.inputs),
        "ripr_zero": ripr_zero_json(&report.ripr_zero),
        "baseline": baseline_json(&report.baseline),
        "debt_delta": debt_delta_json(&report.debt_delta),
        "trend": trend_json(&report.trend),
        "top_debt_areas": report.top_debt_areas.iter().map(top_debt_area_json).collect::<Vec<_>>(),
        "repair_routes": report.repair_routes.iter().map(repair_route_json).collect::<Vec<_>>(),
        "warnings": report.warnings,
        "limits_note": LIMITS_NOTE,
    }))
    .map_err(|err| format!("failed to render RIPR Zero status JSON: {err}; this is a ripr bug, report it with the command you ran"))
}

pub(crate) fn render_ripr_zero_status_markdown(report: &RiprZeroStatusReport) -> String {
    let mut out = String::new();
    out.push_str("# RIPR Zero Status\n\n");
    out.push_str(&format!("Status: {}\n", report.status));
    out.push_str(&format!("RIPR 0: {}\n\n", report.ripr_zero.state));
    out.push_str(&format!(
        "Target source: `{}`\n\n",
        report.ripr_zero.target_source
    ));
    out.push_str("| Measure | Count |\n");
    out.push_str("| --- | ---: |\n");
    out.push_str(&format!(
        "| Visible unresolved gaps | {} |\n",
        report.ripr_zero.visible_unresolved
    ));
    out.push_str(&format!(
        "| Existing baseline gaps still present | {} |\n",
        report.baseline.still_present
    ));
    out.push_str(&format!(
        "| Baseline gaps resolved | {} |\n",
        report.baseline.resolved
    ));
    out.push_str(&format!(
        "| New policy-eligible gaps | {} |\n",
        report.debt_delta.new_policy_eligible
    ));
    out.push_str(&format!(
        "| Acknowledged gaps | {} |\n",
        report.debt_delta.acknowledged
    ));
    out.push_str(&format!(
        "| Suppressed gaps | {} |\n",
        report.debt_delta.suppressed
    ));
    out.push_str(&format!(
        "| Past-due review entries | {} |\n",
        report.baseline.metadata.stale
    ));
    out.push_str(&format!(
        "| {} | {} |\n",
        stale_baseline_entry_bucket_title(),
        report.debt_delta.stale
    ));
    out.push_str(&format!(
        "| Missing metadata entries | {} |\n",
        report.baseline.metadata.missing_metadata
    ));

    if let Some(route) = report.repair_routes.first() {
        out.push_str("\nTop repair route:\n");
        out.push_str(&format!("- {}\n", route_headline(route)));
        if let Some(missing) = route.missing_discriminator.as_deref() {
            out.push_str(&format!("  Missing: {missing}\n"));
        }
        if let Some(suggested) = route.suggested_test.as_deref() {
            out.push_str(&format!("  Suggested test: {suggested}\n"));
        }
        // #3906: a carried repair start leads; its after phase runs verify,
        // so the verify command is the manual alternative. Without one it
        // runs after the test edit.
        if let Some(repair) = route.repair_command.as_deref() {
            out.push_str(&format!("  Repair start: {repair}\n"));
            out.push_str(&format!(
                "  {REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}\n"
            ));
        }
        if let Some(verify) = route.verify_command.as_deref() {
            let labels = ProofPathLabels::for_repair_start(route.repair_command.is_some());
            out.push_str(&format!("  {}: {verify}\n", labels.verify));
        }
        if let Some(limit) = route.static_limitations.first() {
            out.push_str(&format!("  Static limit: {limit}\n"));
        }
    }

    if !report.top_debt_areas.is_empty() {
        out.push_str("\nTop debt areas:\n");
        for area in report.top_debt_areas.iter().take(5) {
            out.push_str(&format!(
                "- {}: visible_unresolved={}, new_policy_eligible={}, stale={}\n",
                area.area,
                area.visible_unresolved,
                area.new_policy_eligible,
                area.stale_baseline_entries
            ));
        }
    }

    if !report.warnings.is_empty() {
        out.push_str("\nWarnings:\n");
        for warning in &report.warnings {
            out.push_str(&format!("- {warning}\n"));
        }
    }

    out.push_str("\nLimits:\n");
    out.push_str(RIPR_ZERO_LIMITS_NOTE);
    out.push('\n');
    out.push_str(LIMITS_NOTE);
    out.push('\n');
    out
}

fn parse_delta(path: &str, text: Result<String, String>) -> DeltaParse {
    let text = match text {
        Ok(text) => text,
        Err(error) => {
            return DeltaParse {
                status: ParseStatus::Missing,
                warnings: vec![format!(
                    "required baseline debt delta input {path} is invalid: {error}"
                )],
                ..DeltaParse::default()
            };
        }
    };
    let value = match serde_json::from_str::<Value>(&text) {
        Ok(value) => value,
        Err(error) => {
            return DeltaParse {
                status: ParseStatus::Invalid,
                warnings: vec![format!(
                    "required baseline debt delta input {path} is invalid: {error}"
                )],
                ..DeltaParse::default()
            };
        }
    };
    if value.get("schema_version").and_then(Value::as_str) != Some(SCHEMA_VERSION) {
        return DeltaParse {
            status: ParseStatus::Invalid,
            warnings: vec![format!(
                "required baseline debt delta input {path} has unsupported schema_version; expected {SCHEMA_VERSION}"
            )],
            ..DeltaParse::default()
        };
    }
    if value.get("kind").and_then(Value::as_str) != Some("baseline_debt_delta") {
        return DeltaParse {
            status: ParseStatus::Invalid,
            warnings: vec![format!(
                "required baseline debt delta input {path} has unsupported kind; expected baseline_debt_delta"
            )],
            ..DeltaParse::default()
        };
    }
    // Fail closed on content-free input (#5251 Z1): a delta document without
    // a delta section, or with a partial one, is not evidence of zero debt.
    // Real `ripr baseline diff` output always carries all eight counts.
    let Some(delta_section) = value.get("delta").and_then(Value::as_object) else {
        return DeltaParse {
            status: ParseStatus::Invalid,
            warnings: vec![format!(
                "required baseline debt delta input {path} has no delta section; an empty input is not evidence of zero debt"
            )],
            ..DeltaParse::default()
        };
    };
    let mut missing_counts = Vec::new();
    for key in [
        "still_present",
        "resolved",
        "new_policy_eligible",
        "acknowledged",
        "suppressed",
        "stale_baseline_entry",
        "invalid_baseline_entry",
        "missing_current_input",
    ] {
        if delta_section.get(key).is_none() {
            missing_counts.push(key);
        }
    }
    if !missing_counts.is_empty() {
        return DeltaParse {
            status: ParseStatus::Invalid,
            warnings: vec![format!(
                "required baseline debt delta input {path} has a partial delta section (missing counts: {}); partial counts are not evidence of zero debt",
                missing_counts.join(", ")
            )],
            ..DeltaParse::default()
        };
    }
    // Present-but-malformed counts fail closed too (#6095 review): a null,
    // string, or negative count must never read as zero debt.
    let mut malformed_counts = Vec::new();
    for key in [
        "still_present",
        "resolved",
        "new_policy_eligible",
        "acknowledged",
        "suppressed",
        "stale_baseline_entry",
        "invalid_baseline_entry",
        "missing_current_input",
    ] {
        if validated_count(delta_section, key).is_none() {
            malformed_counts.push(key);
        }
    }
    if !malformed_counts.is_empty() {
        return DeltaParse {
            status: ParseStatus::Invalid,
            warnings: vec![format!(
                "required baseline debt delta input {path} has malformed counts ({}); counts must be valid nonnegative integers, and malformed counts are not evidence of zero debt",
                malformed_counts.join(", ")
            )],
            ..DeltaParse::default()
        };
    }
    // Present-but-malformed run-state disclosures fail closed (#6770
    // review): a corrupt qualifier must never read as a complete
    // denominator. Absence (or explicit null) is fine — complete runs
    // carry no envelope — but a present envelope must hold the shape the
    // shared predicates read. A future producer adding shapes extends both
    // the predicates and this gate together.
    let mut malformed_disclosures = Vec::new();
    if let Some(outcome) = value.get("analysis_outcome")
        && !outcome.is_null()
        && !outcome.is_object()
    {
        malformed_disclosures.push("analysis_outcome");
    }
    if let Some(scope) = value.get("analysis_scope")
        && !scope.is_null()
        && !scope.is_object()
    {
        malformed_disclosures.push("analysis_scope");
    }
    if let Some(limitations) = value.get("run_limitations")
        && !limitations.is_null()
        && !limitations.is_array()
    {
        malformed_disclosures.push("run_limitations");
    }
    if let Some(status) = value.get("current_gate_status")
        && !status.is_null()
        && status.as_str().is_none_or(|text| {
            text.trim().is_empty() || !GATE_DECISION_KNOWN_STATUSES.contains(&text)
        })
    {
        malformed_disclosures.push("current_gate_status");
    }
    // Predicate-consumed members validate too (#6770 review): a well-typed
    // envelope with corrupt members ({"analysis_complete": "false"}) would
    // otherwise dodge the disclosure predicates and read as a complete
    // denominator. Only members the shared predicates consume are gated;
    // diagnostic-only positions (the outcome kind) keep their safe defaults.
    if let Some(outcome) = value.get("analysis_outcome")
        && let Some(complete) = outcome.get("analysis_complete")
        && !complete.is_null()
        && !complete.is_boolean()
    {
        malformed_disclosures.push("analysis_outcome.analysis_complete");
    }
    if let Some(outcome) = value.get("analysis_outcome")
        && let Some(document_complete) = outcome.get("document_complete")
        && !document_complete.is_null()
        && !document_complete.is_boolean()
    {
        malformed_disclosures.push("analysis_outcome.document_complete");
    }
    if let Some(scope) = value.get("analysis_scope")
        && let Some(run_status) = scope.get("run_status")
        && !run_status.is_null()
        && run_status
            .as_str()
            .is_none_or(|text| text.trim().is_empty())
    {
        malformed_disclosures.push("analysis_scope.run_status");
    }
    if discloses_malformed_excluded_languages(&value) {
        malformed_disclosures.push("analysis_scope.excluded_languages");
    }
    if let Some(counts) = value.pointer("/analysis_scope/diff_review_file_counts")
        && !diff_review_counts_match_exclusions(counts, &disclosed_excluded_languages(&value))
    {
        malformed_disclosures.push("analysis_scope.diff_review_file_counts");
    }
    if let Some(limitations) = value.get("run_limitations").and_then(Value::as_array)
        && limitations.iter().any(|entry| {
            if entry.is_null() {
                return false;
            }
            let Some(entry) = entry.as_object() else {
                return true;
            };
            // Blank discriminators are corrupt, not undisclosed: the
            // predicates match exact vocabulary tokens, so a blank member
            // would dodge disclosure and read as a complete denominator.
            // Real entries always name non-blank run_status and category
            // (output/json bounded-run contract), so an entry without a
            // usable discriminator is likewise malformed.
            let usable = |member: Option<&Value>| {
                member
                    .is_some_and(|value| value.as_str().is_some_and(|text| !text.trim().is_empty()))
            };
            let run_status = entry.get("run_status");
            let category = entry.get("category");
            run_status.is_some_and(|value| !value.is_null() && !usable(Some(value)))
                || category.is_some_and(|value| !value.is_null() && !usable(Some(value)))
                || (!usable(run_status) && !usable(category))
        })
    {
        malformed_disclosures.push("run_limitations[]");
    }
    if !malformed_disclosures.is_empty() {
        return DeltaParse {
            status: ParseStatus::Invalid,
            warnings: vec![format!(
                "required baseline debt delta input {path} has malformed run-state disclosures ({}); a corrupt disclosure qualifier is not evidence of zero debt",
                malformed_disclosures.join(", ")
            )],
            ..DeltaParse::default()
        };
    }
    // Every count above validated as a real usize, so these reads are exact.
    let still_present = usize_path(&value, &["delta", "still_present"]);
    let resolved = usize_path(&value, &["delta", "resolved"]);
    let new_policy_eligible = usize_path(&value, &["delta", "new_policy_eligible"]);
    let acknowledged = usize_path(&value, &["delta", "acknowledged"]);
    let suppressed = usize_path(&value, &["delta", "suppressed"]);
    let stale = usize_path(&value, &["delta", "stale_baseline_entry"]);
    let invalid = usize_path(&value, &["delta", "invalid_baseline_entry"]);
    let missing_input = usize_path(&value, &["delta", "missing_current_input"]);
    // Aggregates must not overflow: a wrapped sum would fabricate zero
    // visible debt and `achieved` (or panic in checked builds), so
    // overflowing counts fail closed as Invalid (#6095 review).
    let new_sum = new_policy_eligible
        .checked_add(acknowledged)
        .and_then(|sum| sum.checked_add(suppressed));
    let visible_sum = still_present
        .checked_add(new_policy_eligible)
        .and_then(|sum| sum.checked_add(acknowledged));
    if new_sum.is_none() || visible_sum.is_none() {
        return DeltaParse {
            status: ParseStatus::Invalid,
            warnings: vec![format!(
                "required baseline debt delta input {path} has counts whose aggregates overflow; overflowing counts are not evidence of zero debt"
            )],
            ..DeltaParse::default()
        };
    }
    let counts = DebtDeltaSummary {
        still_present,
        resolved,
        // Validated non-overflowing above; parse_delta is the only
        // constructor of nonzero counts, so downstream sums are safe.
        new: new_sum.unwrap_or(0),
        new_policy_eligible,
        acknowledged,
        suppressed,
        stale,
        invalid,
        missing_input,
    };
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .map(delta_item_from_value)
                .collect::<Vec<DeltaItem>>()
        })
        .unwrap_or_default();
    // A partial-scope, findings-bounded, or otherwise incomplete producer
    // denominator is disclosed, never silently counted (#5251 Z2). The
    // predicates are the shared gate fail-closed vocabulary.
    let mut warnings = warnings_from_value(&value);
    let mut partial_denominator = false;
    if discloses_limited_partial_scope(&value) {
        partial_denominator = true;
        warnings.push(format!(
            "required baseline debt delta input {path} discloses a limited_partial_scope producer run; a partial denominator can never yield achieved"
        ));
    }
    if discloses_limited_findings_bound(&value) || discloses_bounded_analysis_document(&value) {
        partial_denominator = true;
        warnings.push(format!(
            "required baseline debt delta input {path} discloses a findings-bounded producer run; a bounded denominator can never yield achieved"
        ));
    }
    // The document bound is disclosed above; only the producer's explicit
    // analysis flag supports an incomplete-analysis warning (#9010).
    if value
        .pointer("/analysis_outcome/analysis_complete")
        .and_then(Value::as_bool)
        == Some(false)
    {
        partial_denominator = true;
        warnings.push(format!(
            "required baseline debt delta input {path} discloses an incomplete analysis outcome ({}); an incomplete denominator can never yield achieved",
            incomplete_analysis_outcome_kind(&value)
        ));
    }
    // Changed source in a language without an analyzer (for example
    // preview Go, #6591) sits outside the evaluated denominator. Zero
    // findings over the remaining scope is not an all-language zero, so the
    // exclusion keeps the report incomplete and blocks bare achieved while
    // visible debt in the analyzed languages keeps its not_yet signal.
    let excluded_languages = disclosed_excluded_languages(&value);
    if !excluded_languages.is_empty() {
        partial_denominator = true;
        warnings.push(format!(
            "required baseline debt delta input {path} discloses changed source excluded from analysis ({}); an excluded changed scope can never yield achieved",
            excluded_languages.join(", ")
        ));
    }
    // A failed current evaluation has no decisions (#6257 review): the delta
    // propagates the gate status verbatim, and a config_error current is
    // never a denominator, mirroring the gate-reader Z5 arm. Without this,
    // a delta-only invocation would read the empty counts as all-clear.
    if string_field(value.get("current_gate_status")).as_deref() == Some(GATE_STATUS_CONFIG_ERROR) {
        partial_denominator = true;
        warnings.push(format!(
            "required baseline debt delta input {path} reports current gate status config_error; a failed evaluation can never yield achieved"
        ));
    }
    // Counts and items must reconcile (#5251 Z3): the check below
    // requires exact bucket cardinalities, since the producer aggregates
    // counts from the emitted items.
    let clear_counts_zero = counts.still_present == 0
        && counts.new_policy_eligible == 0
        && counts.acknowledged == 0
        && counts.stale == 0
        && counts.invalid == 0
        && counts.missing_input == 0;
    // The producer aggregates every bucket count from the emitted items, so
    // in a faithful document each bucket cardinality equals its count
    // exactly. Any deviation is a self-contradictory document, which cannot
    // yield a verdict (#5251 Z3, #6095 review). Buckets outside the
    // producer's eight carry no count to contradict, so they block
    // `achieved` only when the counts would otherwise clear it: against
    // visible debt the document is already `not_yet`. Historical `resolved`
    // and accepted `suppressed` counts never mask them.
    let mut bucket_items: BTreeMap<&str, usize> = BTreeMap::new();
    let mut unknown_bucket_items = 0usize;
    for item in &items {
        match item.bucket.as_str() {
            "still_present"
            | "resolved"
            | "new_policy_eligible"
            | "acknowledged"
            | "suppressed"
            | "stale_baseline_entry"
            | "invalid_baseline_entry"
            | "missing_current_input" => {
                *bucket_items.entry(item.bucket.as_str()).or_insert(0) += 1;
            }
            _ => {
                unknown_bucket_items += 1;
            }
        }
    }
    let bucket_counts = [
        ("still_present", counts.still_present),
        ("resolved", counts.resolved),
        ("new_policy_eligible", counts.new_policy_eligible),
        ("acknowledged", counts.acknowledged),
        ("suppressed", counts.suppressed),
        ("stale_baseline_entry", counts.stale),
        ("invalid_baseline_entry", counts.invalid),
        ("missing_current_input", counts.missing_input),
    ];
    let mut counts_items_mismatch = false;
    for (bucket, count) in bucket_counts {
        let carried = bucket_items.get(bucket).copied().unwrap_or(0);
        if carried != count {
            counts_items_mismatch = true;
            warnings.push(format!(
                "required baseline debt delta input {path} bucket {bucket} reports count {count} but carries {carried} item(s); contradictory items and counts cannot yield a verdict"
            ));
        }
    }
    if unknown_bucket_items > 0 && clear_counts_zero {
        counts_items_mismatch = true;
        warnings.push(format!(
            "required baseline debt delta input {path} carries {unknown_bucket_items} item(s) outside the producer buckets against zero counts; contradictory items and counts cannot yield a verdict"
        ));
    }
    DeltaParse {
        status: ParseStatus::Loaded,
        baseline_path: string_path(&value, &["baseline", "path"])
            .or_else(|| string_path(&value, &["inputs", "baseline"])),
        baseline_entries: usize_path(&value, &["baseline", "entries"]),
        counts,
        items,
        warnings,
        partial_denominator,
        counts_items_mismatch,
    }
}

fn parse_gap_ledger(path: Option<&str>, text: Option<Result<String, String>>) -> GapLedgerParse {
    let Some((path, text)) = path.zip(text) else {
        return GapLedgerParse::default();
    };
    let text = match text {
        Ok(text) => text,
        Err(error) => {
            return GapLedgerParse {
                status: ParseStatus::Missing,
                supplied: true,
                warnings: vec![format!(
                    "optional gap decision ledger input {path} is invalid: {error}"
                )],
                ..GapLedgerParse::default()
            };
        }
    };
    let records = match gap_decision_ledger::parse_gap_records_json(&text) {
        Ok(records) => records,
        Err(error) => {
            return GapLedgerParse {
                status: ParseStatus::Invalid,
                supplied: true,
                warnings: vec![format!(
                    "optional gap decision ledger input {path} is invalid: {error}"
                )],
                ..GapLedgerParse::default()
            };
        }
    };
    let ripr_zero_targets = records
        .iter()
        .filter(|record| gap_decision_ledger::projection_eligible(record, "ripr_zero_count"))
        .count();
    let repair_routes = gap_repair_routes(&records);
    // A partial-scope ledger is disclosed, never silently counted (#5251
    // Z4): its targets are a partial denominator, like the gate input rule.
    let mut warnings = Vec::new();
    let mut partial_denominator = false;
    if let Ok(ledger_value) = serde_json::from_str::<Value>(&text) {
        if discloses_limited_partial_scope(&ledger_value) {
            partial_denominator = true;
            warnings.push(format!(
                "optional gap decision ledger input {path} discloses a limited_partial_scope producer run; a partial denominator can never yield achieved"
            ));
        }
        if discloses_limited_findings_bound(&ledger_value)
            || discloses_bounded_analysis_document(&ledger_value)
        {
            partial_denominator = true;
            warnings.push(format!(
                "optional gap decision ledger input {path} discloses a findings-bounded producer run; a bounded denominator can never yield achieved"
            ));
        }
        if ledger_value
            .pointer("/analysis_outcome/analysis_complete")
            .and_then(Value::as_bool)
            == Some(false)
        {
            partial_denominator = true;
            warnings.push(format!(
                "optional gap decision ledger input {path} discloses an incomplete analysis outcome ({}); an incomplete denominator can never yield achieved",
                incomplete_analysis_outcome_kind(&ledger_value)
            ));
        }
        if discloses_blocked_producer_outcome(&ledger_value) {
            partial_denominator = true;
            warnings.push(format!(
                "optional gap decision ledger input {path} discloses a blocked producer run; a blocked denominator can never yield achieved"
            ));
            for producer_warning in blocked_producer_warnings(&ledger_value) {
                warnings.push(format!(
                    "optional gap decision ledger input {path} producer warning: {producer_warning}"
                ));
            }
        }
    }
    GapLedgerParse {
        status: ParseStatus::Loaded,
        supplied: true,
        ripr_zero_targets,
        repair_routes,
        warnings,
        partial_denominator,
    }
}

fn parse_gate(path: Option<&str>, text: Option<Result<String, String>>) -> GateParse {
    let Some((path, text)) = path.zip(text) else {
        return GateParse {
            warnings: vec![
                "gate decision input not supplied; blocking candidates are reported as 0."
                    .to_string(),
            ],
            ..GateParse::default()
        };
    };
    let text = match text {
        Ok(text) => text,
        Err(error) => {
            return GateParse {
                warnings: vec![format!(
                    "optional gate decision input {path} is invalid: {error}"
                )],
                ..GateParse::default()
            };
        }
    };
    let value = match serde_json::from_str::<Value>(&text) {
        Ok(value) => value,
        Err(error) => {
            return GateParse {
                warnings: vec![format!(
                    "optional gate decision input {path} is invalid: {error}"
                )],
                ..GateParse::default()
            };
        }
    };
    // A failed gate evaluation is surfaced, never silently zeroed (#5251
    // Z5): its blocking count is meaningless because evaluation did not
    // complete, so it is forced to 0 and the failure feeds the verdict.
    let mut gate_warnings = warnings_from_value(&value);
    let failed = string_field(value.get("status")).as_deref() == Some(GATE_STATUS_CONFIG_ERROR);
    if failed {
        let config_error_count = value
            .get("config_errors")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        gate_warnings.push(format!(
            "optional gate decision input {path} reports status config_error ({config_error_count} config errors); evaluation did not complete, so blocking candidates are reported as 0"
        ));
    }
    GateParse {
        blocking_candidates: if failed {
            0
        } else {
            usize_path(&value, &["summary", "blocking"])
        },
        failed,
        warnings: gate_warnings,
    }
}

fn parse_baseline(
    path: Option<&str>,
    text: Option<Result<String, String>>,
    delta: &DeltaParse,
    generated_at: &str,
) -> BaselineParse {
    let Some((path, text)) = path.zip(text) else {
        return metadata_from_delta(delta, generated_at);
    };
    let text = match text {
        Ok(text) => text,
        Err(error) => {
            let mut parse = metadata_from_delta(delta, generated_at);
            parse.warnings.push(format!(
                "optional baseline input {path} is invalid: {error}"
            ));
            return parse;
        }
    };
    let value = match serde_json::from_str::<Value>(&text) {
        Ok(value) => value,
        Err(error) => {
            let mut parse = metadata_from_delta(delta, generated_at);
            parse.warnings.push(format!(
                "optional baseline input {path} is invalid: {error}"
            ));
            return parse;
        }
    };
    let Some(entries) = value.get("entries").and_then(Value::as_array) else {
        let mut parse = metadata_from_delta(delta, generated_at);
        parse.warnings.push(format!(
            "optional baseline input {path} is missing entries array"
        ));
        return parse;
    };
    let unique_entries = unique_baseline_entry_values(entries);
    let mut metadata = MetadataCounts::default();
    let mut unknown_review_after = Vec::new();
    for entry in &unique_entries {
        let review = review_metadata_from_value(entry.get("review"));
        let state = classify_review(review.clone(), generated_at);
        count_metadata(&mut metadata, state);
        if state == MetadataState::Unknown
            && let Some(review_after) = review
                .as_ref()
                .and_then(|review| review.review_after.as_deref())
        {
            unknown_review_after.push((
                baseline_entry_identity_label(entry),
                review_after.to_string(),
            ));
        }
    }
    warn_for_metadata(metadata.clone(), &mut Vec::new());
    let mut warnings = warnings_from_value(&value);
    warnings.extend(metadata_warnings_excluding_unknown(&metadata));
    warnings.extend(unknown_review_after_warnings(&unknown_review_after));
    let unnamed_unknown = metadata.unknown.saturating_sub(unknown_review_after.len());
    if unnamed_unknown > 0 {
        warnings.push(format!(
            "{unnamed_unknown} baseline entries have unparseable or incomparable review metadata"
        ));
    }
    BaselineParse {
        entries: unique_entries.len(),
        metadata,
        created_at: string_field(value.get("created_at")),
        warnings,
        supplied: true,
    }
}

fn metadata_from_delta(delta: &DeltaParse, generated_at: &str) -> BaselineParse {
    let mut metadata = MetadataCounts::default();
    let mut baseline_items = 0usize;
    for item in &delta.items {
        if is_baseline_derived_bucket(&item.bucket) {
            baseline_items += 1;
            count_metadata(
                &mut metadata,
                classify_review(item.review.clone(), generated_at),
            );
        }
    }
    let entries = if delta.baseline_entries == 0 {
        baseline_items
    } else {
        delta.baseline_entries
    };
    if entries > baseline_items {
        metadata.missing_metadata += entries - baseline_items;
    }
    let mut warnings = vec![
        "baseline input not supplied; metadata health is derived from baseline debt delta items."
            .to_string(),
    ];
    warnings.extend(metadata_warnings(&metadata));
    BaselineParse {
        entries,
        metadata,
        created_at: None,
        warnings,
        supplied: false,
    }
}

fn optional_input_warnings(
    label: &str,
    path: Option<&str>,
    text: Option<Result<String, String>>,
) -> Vec<String> {
    match (path, text) {
        (Some(path), Some(Ok(text))) => match serde_json::from_str::<Value>(&text) {
            Ok(_) => Vec::new(),
            Err(error) => vec![format!("optional {label} input {path} is invalid: {error}")],
        },
        (Some(path), Some(Err(error))) => {
            vec![format!("optional {label} input {path} is invalid: {error}")]
        }
        _ => vec![format!("optional {label} input not supplied.")],
    }
}

fn delta_item_from_value(value: &Value) -> DeltaItem {
    DeltaItem {
        bucket: string_field(value.get("bucket")).unwrap_or_else(|| "unknown".to_string()),
        identity: Identity {
            seam_id: string_path(value, &["identity", "seam_id"]),
        },
        path: string_field(value.get("path")),
        line: value.get("line").and_then(Value::as_u64),
        static_class: string_field(value.get("static_class")),
        missing_discriminator: string_field(value.get("missing_discriminator")),
        suggested_test: SuggestedTest {
            recommended_test: string_path(value, &["suggested_test", "recommended_test"]),
            assertion_shape: string_path(value, &["suggested_test", "assertion_shape"]),
        },
        repair: Repair {
            verify_command: string_path(value, &["repair", "verify_command"]),
        },
        evidence_record: evidence_record_repair_context_from_value(value.get("evidence_record")),
        review: review_metadata_from_value(value.get("review")),
    }
}

fn evidence_record_repair_context_from_value(
    value: Option<&Value>,
) -> Option<EvidenceRecordRepairContext> {
    let value = value?;
    if !value.is_object() {
        return None;
    }
    let recommendation = value.get("recommendation");
    Some(EvidenceRecordRepairContext {
        seam_id: string_field(value.get("seam_id")),
        path: string_path(value, &["location", "file"]),
        line: path_value(value, &["location", "line"]).and_then(Value::as_u64),
        static_class: string_field(value.get("grip_class")),
        missing_discriminator: first_string_array_object_field(
            value.get("missing_discriminators"),
            "value",
        ),
        suggested_test: recommendation
            .and_then(|recommendation| string_path(recommendation, &["assertion_shape", "example"]))
            .or_else(|| {
                recommendation.and_then(|recommendation| {
                    test_label_from_value(recommendation.get("recommended_test"))
                })
            }),
        related_test: recommendation
            .and_then(|recommendation| {
                test_label_from_value(recommendation.get("nearest_test_to_imitate"))
            })
            .or_else(|| {
                recommendation.and_then(|recommendation| {
                    test_label_from_value(recommendation.get("recommended_test"))
                })
            }),
        verify_command: recommendation
            .and_then(|recommendation| string_field(recommendation.get("verify_command"))),
        repair_command: path_value(value, &["canonical_item", "repair_command"])
            .and_then(Value::as_str)
            .filter(|command| !command.trim().is_empty())
            .map(ToOwned::to_owned),
        static_limitations: static_limitations_from_evidence_record(value),
    })
}

fn first_string_array_object_field(value: Option<&Value>, field: &str) -> Option<String> {
    value
        .and_then(Value::as_array)
        .and_then(|items| items.iter().find_map(|item| string_field(item.get(field))))
}

fn test_label_from_value(value: Option<&Value>) -> Option<String> {
    let value = value?;
    let name = string_field(value.get("name"));
    let file = string_field(value.get("file"));
    match (file, name) {
        (Some(file), Some(name)) => Some(format!("{file}::{name}")),
        (Some(file), None) => Some(file),
        (None, Some(name)) => Some(name),
        (None, None) => None,
    }
}

fn static_limitations_from_evidence_record(value: &Value) -> Vec<String> {
    value
        .get("static_limitations")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(static_limitation_label)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

fn static_limitation_label(value: &Value) -> Option<String> {
    let reason = string_field(value.get("reason"))?;
    let stage = string_field(value.get("stage"));
    let state = string_field(value.get("state"));
    match (stage, state) {
        (Some(stage), Some(state)) => Some(format!("{stage}/{state}: {reason}")),
        (Some(stage), None) => Some(format!("{stage}: {reason}")),
        (None, Some(state)) => Some(format!("{state}: {reason}")),
        (None, None) => Some(reason),
    }
}

fn review_metadata_from_value(value: Option<&Value>) -> Option<ReviewMetadata> {
    let value = value?;
    if !value.is_object() {
        return Some(ReviewMetadata {
            invalid: true,
            ..ReviewMetadata::default()
        });
    }
    Some(ReviewMetadata {
        invalid: false,
        owner: string_field(value.get("owner")),
        reason: string_field(value.get("reason")),
        created_at: string_field(value.get("created_at")),
        review_after: string_field(value.get("review_after")),
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MetadataState {
    Current,
    Stale,
    Missing,
    Unknown,
}

fn classify_review(review: Option<ReviewMetadata>, generated_at: &str) -> MetadataState {
    let Some(review) = review else {
        return MetadataState::Missing;
    };
    if review.invalid {
        return MetadataState::Unknown;
    }
    let Some(review_after) = review.review_after.as_deref() else {
        return MetadataState::Missing;
    };
    if review.owner.is_none() || review.reason.is_none() || review.created_at.is_none() {
        return MetadataState::Missing;
    }
    match deadline_health(review_after, generated_at) {
        DeadlineHealth::Stale => MetadataState::Stale,
        DeadlineHealth::Current => MetadataState::Current,
        DeadlineHealth::Incomparable => MetadataState::Unknown,
    }
}

fn count_metadata(counts: &mut MetadataCounts, state: MetadataState) {
    match state {
        MetadataState::Current => counts.current += 1,
        MetadataState::Stale => counts.stale += 1,
        MetadataState::Missing => counts.missing_metadata += 1,
        MetadataState::Unknown => counts.unknown += 1,
    }
}

fn metadata_warnings(metadata: &MetadataCounts) -> Vec<String> {
    let mut warnings = Vec::new();
    warn_for_metadata(metadata.clone(), &mut warnings);
    warnings
}

fn metadata_warnings_excluding_unknown(metadata: &MetadataCounts) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut partial = metadata.clone();
    partial.unknown = 0;
    warn_for_metadata(partial, &mut warnings);
    warnings
}

fn warn_for_metadata(metadata: MetadataCounts, warnings: &mut Vec<String>) {
    if metadata.missing_metadata > 0 {
        warnings.push(format!(
            "{} baseline entries are missing review metadata; set owner and review_after (YYYY-MM-DD) under each entry's `review` object in the baseline file (docs/BASELINE_LEDGER_WORKFLOW.md#review-metadata)",
            metadata.missing_metadata
        ));
    }
    if metadata.stale > 0 {
        warnings.push(format!(
            "{} baseline entries have past-due review metadata (review_after before this report)",
            metadata.stale
        ));
    }
    if metadata.unknown > 0 {
        warnings.push(format!(
            "{} baseline entries have unparseable or incomparable review metadata",
            metadata.unknown
        ));
    }
}

fn unknown_review_after_warnings(entries: &[(String, String)]) -> Vec<String> {
    if entries.is_empty() {
        return Vec::new();
    }
    let format_hint =
        "set review.review_after to YYYY-MM-DD or unix_ms:<milliseconds> under each entry's `review` object";
    if entries.len() == 1 {
        let (identity, value) = &entries[0];
        return vec![format!(
            "baseline entry {identity} has review.review_after `{value}` that is not a comparable \
             deadline; {format_hint}"
        )];
    }
    let examples = entries
        .iter()
        .take(3)
        .map(|(identity, value)| format!("{identity} (`{value}`)"))
        .collect::<Vec<_>>()
        .join(", ");
    vec![format!(
        "{} baseline entries have review.review_after values that are not comparable deadlines \
         ({}); {format_hint}",
        entries.len(),
        examples
    )]
}

fn unique_baseline_entry_values(entries: &[Value]) -> Vec<&Value> {
    let mut seen = BTreeSet::new();
    let mut unique = Vec::new();
    for entry in entries {
        let key = baseline_entry_identity_label(entry);
        if key == "unknown" {
            unique.push(entry);
            continue;
        }
        if seen.insert(key) {
            unique.push(entry);
        }
    }
    unique
}

fn baseline_entry_identity_label(entry: &Value) -> String {
    let identity = entry.get("identity").or(Some(entry));
    identity
        .and_then(|value| {
            value
                .get("canonical_gap_id")
                .or_else(|| value.get("seam_id"))
                .or_else(|| value.get("source_id"))
                .or_else(|| value.get("id"))
                .or_else(|| value.get("dedupe_key"))
                .or_else(|| value.get("fallback"))
                .and_then(Value::as_str)
        })
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "unknown".to_string())
}

fn top_debt_areas(items: &[DeltaItem]) -> Vec<TopDebtArea> {
    let mut areas: BTreeMap<String, AreaAccumulator> = BTreeMap::new();
    for item in items {
        if !is_visible_area_bucket(&item.bucket) {
            continue;
        }
        let area = item.path.clone().unwrap_or_else(|| "unknown".to_string());
        let entry = areas.entry(area).or_default();
        if is_visible_unresolved_bucket(&item.bucket) {
            entry.visible_unresolved += 1;
        }
        if item.bucket == "new_policy_eligible" {
            entry.new_policy_eligible += 1;
        }
        if item.bucket == "stale_baseline_entry" {
            entry.stale_baseline_entries += 1;
        }
        if let Some(class) = item.static_class.as_ref() {
            *entry.class_counts.entry(class.clone()).or_insert(0) += 1;
        }
    }
    let mut rows = areas.into_iter().collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        right
            .1
            .visible_unresolved
            .cmp(&left.1.visible_unresolved)
            .then_with(|| right.1.new_policy_eligible.cmp(&left.1.new_policy_eligible))
            .then_with(|| left.0.cmp(&right.0))
    });
    rows.into_iter()
        .take(5)
        .enumerate()
        .map(|(index, (area, counts))| TopDebtArea {
            rank: index + 1,
            area,
            visible_unresolved: counts.visible_unresolved,
            new_policy_eligible: counts.new_policy_eligible,
            stale_baseline_entries: counts.stale_baseline_entries,
            top_static_class: top_static_class(&counts.class_counts),
        })
        .collect()
}

fn gap_repair_routes(records: &[GapRecord]) -> Vec<RepairRoute> {
    records
        .iter()
        .filter(|record| {
            gap_decision_ledger::projection_eligible(record, "ripr_zero_count")
                && record.repairability == "repairable"
                && record.repair_route.is_some()
        })
        .take(5)
        .enumerate()
        .map(|(index, record)| {
            let route = record.repair_route.as_ref();
            let anchor = record.anchor.as_ref();
            let seam_id = if record.canonical_gap_id.is_empty() {
                (!record.gap_id.is_empty()).then(|| record.gap_id.clone())
            } else {
                Some(record.canonical_gap_id.clone())
            };
            RepairRoute {
                rank: index + 1,
                source: "gap_decision_ledger".to_string(),
                gap_id: (!record.gap_id.is_empty()).then(|| record.gap_id.clone()),
                canonical_gap_id: (!record.canonical_gap_id.is_empty())
                    .then(|| record.canonical_gap_id.clone()),
                seam_id,
                path: anchor
                    .and_then(|anchor| anchor.file.clone())
                    .or_else(|| route.and_then(|route| route.target_file.clone())),
                line: anchor.and_then(|anchor| anchor.line),
                static_class: (!record.evidence_class.is_empty())
                    .then(|| record.evidence_class.clone()),
                missing_discriminator: (!record.kind.is_empty()).then(|| record.kind.clone()),
                suggested_test: route.and_then(|route| route.assertion_shape.clone()),
                related_test: route.and_then(|route| route.related_test.clone()),
                verify_command: record.verification_commands.first().cloned(),
                // Gap records carry no repair start (#3906), and this route's
                // `seam_id` is a gap identity, so no agent command is named.
                repair_command: None,
                agent_command: None,
                static_limitations: Vec::new(),
            }
        })
        .collect()
}

fn repair_routes(items: &[DeltaItem]) -> Vec<RepairRoute> {
    let mut candidates = items
        .iter()
        .filter(|item| repair_route_priority(&item.bucket).is_some())
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        repair_route_priority(&left.bucket)
            .cmp(&repair_route_priority(&right.bucket))
            .then_with(|| left.path.cmp(&right.path))
            .then_with(|| left.line.cmp(&right.line))
    });
    candidates
        .into_iter()
        .take(5)
        .enumerate()
        .map(|(index, item)| {
            let evidence = item.evidence_record.as_ref();
            let seam_id = item
                .identity
                .seam_id
                .clone()
                .or_else(|| evidence.and_then(|record| record.seam_id.clone()));
            RepairRoute {
                rank: index + 1,
                source: "baseline_debt_delta".to_string(),
                gap_id: None,
                canonical_gap_id: None,
                seam_id,
                path: evidence
                    .and_then(|record| record.path.clone())
                    .or_else(|| item.path.clone()),
                line: evidence.and_then(|record| record.line).or(item.line),
                static_class: evidence
                    .and_then(|record| record.static_class.clone())
                    .or_else(|| item.static_class.clone()),
                missing_discriminator: evidence
                    .and_then(|record| record.missing_discriminator.clone())
                    .or_else(|| item.missing_discriminator.clone()),
                suggested_test: evidence
                    .and_then(|record| record.suggested_test.clone())
                    .or_else(|| {
                        item.suggested_test
                            .assertion_shape
                            .clone()
                            .or_else(|| item.suggested_test.recommended_test.clone())
                    }),
                related_test: evidence
                    .and_then(|record| record.related_test.clone())
                    .or_else(|| item.suggested_test.recommended_test.clone()),
                verify_command: evidence
                    .and_then(|record| record.verify_command.clone())
                    .or_else(|| item.repair.verify_command.clone()),
                repair_command: evidence.and_then(|record| record.repair_command.clone()),
                agent_command: evidence.and_then(|record| record.repair_command.clone()),
                static_limitations: evidence
                    .map(|record| record.static_limitations.clone())
                    .unwrap_or_default(),
            }
        })
        .collect()
}

fn is_baseline_derived_bucket(bucket: &str) -> bool {
    matches!(
        bucket,
        "still_present"
            | "resolved"
            | "stale_baseline_entry"
            | "invalid_baseline_entry"
            | "missing_current_input"
    )
}

fn is_visible_area_bucket(bucket: &str) -> bool {
    matches!(
        bucket,
        "still_present" | "new_policy_eligible" | "acknowledged" | "stale_baseline_entry"
    )
}

fn is_visible_unresolved_bucket(bucket: &str) -> bool {
    matches!(
        bucket,
        "still_present" | "new_policy_eligible" | "acknowledged"
    )
}

fn repair_route_priority(bucket: &str) -> Option<u8> {
    match bucket {
        "new_policy_eligible" => Some(0),
        "still_present" => Some(1),
        "acknowledged" => Some(2),
        "stale_baseline_entry" => Some(3),
        _ => None,
    }
}

fn top_static_class(counts: &BTreeMap<String, usize>) -> Option<String> {
    counts
        .iter()
        .max_by(|left, right| left.1.cmp(right.1).then_with(|| right.0.cmp(left.0)))
        .map(|(class, _count)| class.clone())
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ReviewInstant {
    UnixMs(i128),
    IsoDay(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DeadlineHealth {
    Current,
    Stale,
    Incomparable,
}

fn deadline_health(review_after: &str, generated_at: &str) -> DeadlineHealth {
    match compare_review_deadline(review_after, generated_at) {
        Some(true) => DeadlineHealth::Stale,
        Some(false) => DeadlineHealth::Current,
        None => DeadlineHealth::Incomparable,
    }
}

/// `Some(true)` when `review_after` is strictly before `generated_at`.
/// `None` when the two values cannot be compared.
fn compare_review_deadline(review_after: &str, generated_at: &str) -> Option<bool> {
    let deadline = parse_review_instant(review_after)?;
    let now = parse_review_instant(generated_at)?;
    match (&deadline, &now) {
        (ReviewInstant::UnixMs(deadline), ReviewInstant::UnixMs(now)) => Some(deadline < now),
        _ => Some(iso_day_of(&deadline)? < iso_day_of(&now)?),
    }
}

fn iso_day_of(instant: &ReviewInstant) -> Option<String> {
    match instant {
        ReviewInstant::IsoDay(day) => Some(day.clone()),
        ReviewInstant::UnixMs(ms) => unix_ms_to_iso_day(*ms),
    }
}

fn unix_ms_to_iso_day(ms: i128) -> Option<String> {
    const MILLIS_PER_DAY: i128 = 86_400_000;
    let days = i64::try_from(ms.div_euclid(MILLIS_PER_DAY)).ok()?;
    format_civil_day(days_to_civil_date(days)?)
}

/// Converts days since 1970-01-01 UTC to a civil `(year, month, day)` using the
/// Howard Hinnant algorithm. Returns `None` when the day is outside the
/// Gregorian years this classifier will format (`1..=9999`).
fn days_to_civil_date(days_since_epoch: i64) -> Option<(i64, i64, i64)> {
    if !(MIN_UNIX_DAY..=MAX_UNIX_DAY).contains(&days_since_epoch) {
        return None;
    }
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    Some((y, m, d))
}

fn civil_date_to_days(year: i64, month: i64, day: i64) -> Option<i64> {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era
        .checked_mul(146_097)?
        .checked_add(doe)?
        .checked_sub(719_468)?;
    if (MIN_UNIX_DAY..=MAX_UNIX_DAY).contains(&days) {
        Some(days)
    } else {
        None
    }
}

const MIN_CIVIL_YEAR: i64 = 1;
const MAX_CIVIL_YEAR: i64 = 9999;
/// Unix days for `0001-01-01` and `9999-12-31` UTC, the range `days_to_civil_date`
/// will format without overflowing Hinnant intermediates.
const MIN_UNIX_DAY: i64 = -719_162;
const MAX_UNIX_DAY: i64 = 2_932_896;

fn format_civil_day(parts: (i64, i64, i64)) -> Option<String> {
    let (year, month, day) = parts;
    if !(MIN_CIVIL_YEAR..=MAX_CIVIL_YEAR).contains(&year) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn parse_review_instant(value: &str) -> Option<ReviewInstant> {
    if let Some(ms) = unix_ms(value) {
        return Some(ReviewInstant::UnixMs(ms));
    }
    parse_utc_calendar_day(value).map(ReviewInstant::IsoDay)
}

fn parse_utc_calendar_day(value: &str) -> Option<String> {
    match value.as_bytes().get(10) {
        None => format_civil_day(parse_gregorian_date(value)?),
        Some(b'T' | b't') => parse_rfc3339_utc_day(value),
        _ => None,
    }
}

fn parse_gregorian_date(value: &str) -> Option<(i64, i64, i64)> {
    if value.len() != 10 {
        return None;
    }
    let bytes = value.as_bytes();
    if bytes.get(4).copied() != Some(b'-') || bytes.get(7).copied() != Some(b'-') {
        return None;
    }
    if !bytes.get(..4)?.iter().all(u8::is_ascii_digit)
        || !bytes.get(5..7)?.iter().all(u8::is_ascii_digit)
        || !bytes.get(8..10)?.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let year = value.get(..4)?.parse::<i64>().ok()?;
    let month = value.get(5..7)?.parse::<i64>().ok()?;
    let day = value.get(8..10)?.parse::<i64>().ok()?;
    if !(MIN_CIVIL_YEAR..=MAX_CIVIL_YEAR).contains(&year)
        || !(1..=12).contains(&month)
        || day < 1
        || day > i64::from(days_in_month(year, month)?)
    {
        return None;
    }
    Some((year, month, day))
}

fn days_in_month(year: i64, month: i64) -> Option<u8> {
    Some(match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_gregorian_leap(year) {
                29
            } else {
                28
            }
        }
        _ => return None,
    })
}

fn is_gregorian_leap(year: i64) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

fn parse_rfc3339_utc_day(value: &str) -> Option<String> {
    let date = value.get(..10)?;
    let (year, month, day) = parse_gregorian_date(date)?;
    if !matches!(value.as_bytes().get(10).copied(), Some(b'T' | b't')) {
        return None;
    }
    let time = value.get(11..)?;
    let hour = parse_two_digits(time.get(..2)?)?;
    if time.as_bytes().get(2).copied() != Some(b':') {
        return None;
    }
    let minute = parse_two_digits(time.get(3..5)?)?;
    if time.as_bytes().get(5).copied() != Some(b':') {
        return None;
    }
    let second = parse_two_digits(time.get(6..8)?)?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let offset_seconds = parse_rfc3339_offset(skip_rfc3339_fraction(time.get(8..)?)?)?;
    let local_days = civil_date_to_days(year, month, day)?;
    let local_seconds = local_days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3_600)?
        .checked_add(i64::from(minute) * 60)?
        .checked_add(i64::from(second.min(59)))?;
    let utc_seconds = local_seconds.checked_sub(offset_seconds)?;
    // RFC 3339 §5.7 leap seconds are 23:59:60 UTC, including offset forms such
    // as 15:59:60-08:00. Civil-day conversion keeps that instant on the UTC day.
    if second == 60 {
        const UTC_LEAP_SECOND_TOD: i64 = 23 * 3_600 + 59 * 60 + 59;
        if utc_seconds.rem_euclid(86_400) != UTC_LEAP_SECOND_TOD {
            return None;
        }
    }
    let utc_days = utc_seconds.div_euclid(86_400);
    format_civil_day(days_to_civil_date(utc_days)?)
}

fn skip_rfc3339_fraction(value: &str) -> Option<&str> {
    let Some(rest) = value.strip_prefix('.') else {
        return Some(value);
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    rest.get(digits..)
}

fn parse_rfc3339_offset(value: &str) -> Option<i64> {
    match value.as_bytes().first().copied() {
        Some(b'Z' | b'z') if value.len() == 1 => Some(0),
        Some(sign @ (b'+' | b'-')) => {
            if value.len() != 6 || value.as_bytes().get(3).copied() != Some(b':') {
                return None;
            }
            let hours = i64::from(parse_two_digits(value.get(1..3)?)?);
            let minutes = i64::from(parse_two_digits(value.get(4..6)?)?);
            if hours > 23 || minutes > 59 {
                return None;
            }
            let magnitude = hours.checked_mul(3_600)?.checked_add(minutes * 60)?;
            if sign == b'-' {
                Some(-magnitude)
            } else {
                Some(magnitude)
            }
        }
        _ => None,
    }
}

fn parse_two_digits(value: &str) -> Option<u8> {
    if value.len() != 2 || !value.as_bytes().iter().all(u8::is_ascii_digit) {
        return None;
    }
    value.parse().ok()
}

fn age_days(created_at: &str, generated_at: &str) -> Option<i64> {
    match (unix_ms(created_at), unix_ms(generated_at)) {
        (Some(created_at), Some(generated_at)) => {
            let millis_per_day = 86_400_000i128;
            let days = (generated_at - created_at) / millis_per_day;
            i64::try_from(days).ok()
        }
        _ => None,
    }
}

fn unix_ms(value: &str) -> Option<i128> {
    value.strip_prefix("unix_ms:")?.parse().ok()
}

fn baseline_path_for_summary(input_path: Option<&str>, delta_path: Option<&str>) -> Option<String> {
    input_path
        .map(ToOwned::to_owned)
        .or_else(|| delta_path.map(ToOwned::to_owned))
}

fn inputs_json(inputs: &RiprZeroInputs) -> Value {
    json!({
        "baseline": inputs.baseline,
        "baseline_debt_delta": inputs.baseline_debt_delta,
        "gap_decision_ledger": inputs.gap_decision_ledger,
        "gate_decision": inputs.gate_decision,
        "pr_guidance": inputs.pr_guidance,
        "recommendation_calibration": inputs.recommendation_calibration,
        "previous_status": inputs.previous_status,
    })
}

fn ripr_zero_json(summary: &RiprZeroSummary) -> Value {
    json!({
        "state": summary.state,
        "target_source": summary.target_source,
        "visible_unresolved": summary.visible_unresolved,
        "new_policy_eligible": summary.new_policy_eligible,
        "blocking_candidates": summary.blocking_candidates,
        "acknowledged": summary.acknowledged,
        "suppressed": summary.suppressed,
        "limits_note": RIPR_ZERO_LIMITS_NOTE,
    })
}

fn baseline_json(summary: &BaselineSummary) -> Value {
    json!({
        "path": summary.path,
        "entries": summary.entries,
        "still_present": summary.still_present,
        "resolved": summary.resolved,
        "age_days": summary.age_days,
        "metadata": {
            "current": summary.metadata.current,
            "stale": summary.metadata.stale,
            "missing_metadata": summary.metadata.missing_metadata,
            "unknown": summary.metadata.unknown,
        }
    })
}

fn debt_delta_json(summary: &DebtDeltaSummary) -> Value {
    json!({
        "still_present": summary.still_present,
        "resolved": summary.resolved,
        "new": summary.new,
        "new_policy_eligible": summary.new_policy_eligible,
        "acknowledged": summary.acknowledged,
        "suppressed": summary.suppressed,
        "stale": summary.stale,
        "invalid": summary.invalid,
        "missing_input": summary.missing_input,
    })
}

fn trend_json(summary: &TrendSummary) -> Value {
    json!({
        "source": summary.source,
        "window": summary.window,
        "visible_unresolved_delta": summary.visible_unresolved_delta,
        "resolved_delta": summary.resolved_delta,
        "new_policy_eligible_delta": summary.new_policy_eligible_delta,
    })
}

fn top_debt_area_json(area: &TopDebtArea) -> Value {
    json!({
        "rank": area.rank,
        "area": area.area,
        "visible_unresolved": area.visible_unresolved,
        "new_policy_eligible": area.new_policy_eligible,
        "stale_baseline_entries": area.stale_baseline_entries,
        "top_static_class": area.top_static_class,
    })
}

fn repair_route_json(route: &RepairRoute) -> Value {
    let mut value = json!({
        "rank": route.rank,
        "source": route.source,
        "gap_id": route.gap_id,
        "canonical_gap_id": route.canonical_gap_id,
        "seam_id": route.seam_id,
        "path": route.path,
        "line": route.line,
        "static_class": route.static_class,
        "missing_discriminator": route.missing_discriminator,
        "suggested_test": route.suggested_test,
        "related_test": route.related_test,
        "verify_command": route.verify_command,
        "agent_command": route.agent_command,
        "static_limitations": route.static_limitations,
    });
    if let Some(repair_command) = route.repair_command.as_ref()
        && let Some(fields) = value.as_object_mut()
    {
        fields.insert(
            "repair_command".to_string(),
            Value::String(repair_command.clone()),
        );
    }
    value
}

fn route_headline(route: &RepairRoute) -> String {
    match (
        route.path.as_deref(),
        route.line,
        route.static_class.as_deref(),
    ) {
        (Some(path), Some(line), Some(class)) => format!("{path}:{line} {class}"),
        (Some(path), Some(line), None) => format!("{path}:{line}"),
        (Some(path), None, Some(class)) => format!("{path} {class}"),
        (Some(path), None, None) => path.to_string(),
        _ => route
            .seam_id
            .clone()
            .unwrap_or_else(|| "unknown route".to_string()),
    }
}

fn warnings_from_value(value: &Value) -> Vec<String> {
    value
        .get("warnings")
        .and_then(Value::as_array)
        .map(|warnings| warnings.iter().filter_map(string_value).collect())
        .unwrap_or_default()
}

fn usize_path(value: &Value, path: &[&str]) -> usize {
    path_value(value, path)
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(0)
}

// New guidance emits the breakdown only when it observed unsupported files.
// Old guidance may disclose exclusions without a breakdown.
fn diff_review_counts_match_exclusions(counts: &Value, exclusions: &[String]) -> bool {
    let Some(rows) = counts.as_object() else {
        return false;
    };
    let mut unsupported = BTreeSet::new();
    for (language, row) in rows {
        let (Some(reviewed), Some(excluded)) = (
            row["reviewed_changed_production_files"].as_u64(),
            row["unsupported_changed_files"].as_u64(),
        ) else {
            return false;
        };
        if language.trim().is_empty() || (reviewed == 0 && excluded == 0) {
            return false;
        }
        if excluded > 0 {
            unsupported.insert(language.as_str());
        }
    }
    !unsupported.is_empty() && unsupported == exclusions.iter().map(String::as_str).collect()
}

/// A delta count that must be a valid nonnegative integer: `None` when the
/// key is missing or present-but-malformed (null, string, float, negative,
/// or overflowing). Used where a silent zero would fabricate zero debt.
fn validated_count(delta_section: &serde_json::Map<String, Value>, key: &str) -> Option<usize> {
    delta_section
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
}

fn string_path(value: &Value, path: &[&str]) -> Option<String> {
    path_value(value, path).and_then(string_value)
}

fn path_value<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cursor = value;
    for segment in path {
        cursor = cursor.get(*segment)?;
    }
    Some(cursor)
}

fn string_field(value: Option<&Value>) -> Option<String> {
    value.and_then(string_value)
}

fn string_value(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .map(ToOwned::to_owned)
}

pub(crate) use crate::output::path::display_path;

#[cfg(test)]
mod tests;
