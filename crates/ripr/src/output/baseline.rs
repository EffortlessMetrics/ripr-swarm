use crate::analysis::language::route;
use crate::output::gate::GATE_STATUS_CONFIG_ERROR;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

pub(super) const SCHEMA_VERSION: &str = "0.1";
pub(crate) const BASELINE_LEDGER_KIND: &str = "gate_baseline";
const BASELINE_KIND: &str = BASELINE_LEDGER_KIND;
const DEFAULT_REVIEW_REASON: &str = "initial adoption baseline";
const LIMITS_NOTE: &str = "Reviewed baseline debt ledger over static RIPR gate evidence; baselines are not suppressions and do not change gate policy by themselves.";
pub(crate) const DEFAULT_BASELINE_OUT: &str = ".ripr/gate-baseline.json";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BaselineCreateReport {
    created_at: String,
    source_report: String,
    mode: String,
    reviewed: bool,
    /// Repository/root identity carried by the source gate-decision report
    /// (issue #1964). Preserved so a baseline entry stays interpretable when
    /// the ledger moves; delta joins across roots are refused as stale.
    root: Option<String>,
    /// Producing-build identity carried by the source gate-decision report's
    /// `subject.analyzer_version` (issue #5474). Persisted so `baseline diff`
    /// can disclose analyzer-version identity discontinuity (issue #7421)
    /// instead of reading identities invalidated across an analyzer upgrade
    /// as resolved debt.
    subject_analyzer_version: Option<String>,
    entries: Vec<BaselineEntry>,
    skipped: BaselineCreateSkipped,
    warnings: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BaselineEntry {
    identity: BaselineIdentity,
    path: Option<String>,
    line: Option<u64>,
    static_class: Option<String>,
    decision: String,
    severity: Option<String>,
    source: Option<String>,
    gate_reason: Option<String>,
    evidence: BaselineEntryEvidence,
    review: BaselineEntryReview,
    /// Copy of the report root on the entry itself, so one entry remains
    /// interpretable if the ledger is ever split or relocated (issue #1964).
    root: Option<String>,
    /// #14898: the changed owner the gate decision names
    /// (`repair_route.changed_owner`, a seam owner such as
    /// `src/lib.rs::ready`). A delta matches it against the current side's
    /// `owner_opt_outs`, since a seam id moves when the opt-out attribute
    /// line is inserted. Rendered only when present.
    changed_owner: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BaselineIdentity {
    canonical_gap_id: Option<String>,
    seam_id: Option<String>,
    source_id: Option<String>,
    id: Option<String>,
    dedupe_key: Option<String>,
    fallback: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BaselineEntryEvidence {
    missing_discriminator: Option<String>,
    assertion_shape: Option<String>,
    recommended_test: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BaselineEntryReview {
    reviewed: bool,
    owner: Option<String>,
    reason: String,
    created_at: Option<String>,
    review_after: Option<String>,
    source: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct BaselineCreateSkipped {
    suppressed: usize,
    not_applicable: usize,
    malformed: usize,
    /// Gate decisions that carried only a `path:line:static_class` fallback
    /// identity. New baselines refuse fallback identity as primary authority
    /// (issue #1964); these decisions are counted here, never written.
    fallback_only: usize,
    other: usize,
}

/// Outcome of screening one gate decision for baseline creation (issue #1964).
enum BaselineEntryOutcome {
    /// Canonical or governed identity: written to the new baseline. Boxed:
    /// the entry is hundreds of bytes and the sibling variants are tiny.
    Entry(Box<BaselineEntry>),
    /// Only a `path:line:static_class` fallback: refused, counted, warned.
    FallbackOnly(String),
    /// No stable identity at all: malformed, counted, warned.
    Malformed,
}

pub(crate) fn baseline_create_report_from_gate_decision_json(
    source_report: &str,
    created_at: &str,
    json_text: &str,
) -> Result<BaselineCreateReport, String> {
    let value = serde_json::from_str::<Value>(json_text)
        .map_err(|err| format!("parse gate-decision JSON failed: {err}; regenerate the input with the command that wrote it, then rerun"))?;
    baseline_create_report_from_gate_decision_value(source_report, created_at, &value)
}

/// Build the baseline from a whole-repository `ripr check --format json`
/// artifact (issue #11206 item 3). The artifact is projected onto the same
/// per-decision shape `ripr gate evaluate` writes and then goes through the one
/// entry builder, so identity, review and skip semantics have a single owner.
///
/// Fail-closed: only a complete outcome over the empty-tree base is accepted
/// (a PR-scoped or incomplete artifact would silently baseline a slice), and
/// only gap classes are baselined; every other finding is counted as skipped,
/// never written.
pub(crate) fn baseline_create_report_from_check_json(
    source_report: &str,
    created_at: &str,
    json_text: &str,
) -> Result<BaselineCreateReport, String> {
    let value = serde_json::from_str::<Value>(json_text)
        .map_err(|err| format!("parse check JSON failed: {err}; run `ripr check --candidate-tree HEAD --format json > check.json` (the candidate tree is compared with the empty tree) and pass that file"))?;
    let decisions = check_findings_as_decisions(&value)?;
    let projected = json!({
        "schema_version": SCHEMA_VERSION,
        "mode": WHOLE_REPO_CHECK_MODE,
        "root": value.get("root").cloned().unwrap_or(Value::Null),
        "subject": {
            "analyzer_version": value
                .pointer("/subject/analyzer_version")
                .cloned()
                .unwrap_or(Value::Null),
        },
        "decisions": decisions,
    });
    let mut report =
        baseline_create_report_from_gate_decision_value(source_report, created_at, &projected)?;
    report.warnings.insert(
        0,
        "baseline built from a whole-repository `ripr check` artifact, not a gate decision; it records existing static gaps only and is unreviewed until a person confirms it"
            .to_string(),
    );
    Ok(report)
}

/// Gap classes a whole-repository baseline records. Unknown and exposed
/// classes are not debt a gate would block on, so they are skipped (counted),
/// never baselined.
pub(super) const WHOLE_REPO_GAP_CLASSES: [&str; 3] =
    ["weakly_exposed", "reachable_unrevealed", "no_static_path"];
const WHOLE_REPO_CHECK_MODE: &str = "whole_repo_check";
/// `source` of every entry recorded from a whole-repository check.
pub(super) const WHOLE_REPO_CHECK_SOURCE: &str = "whole_repo_check";
const EMPTY_TREE_IDS: [&str; 2] = [
    "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
    "6ef19b41225c5369f1c104d45d8d85efa9d058d53bc6434cd0f5d23e5dc71d12",
];

pub(super) fn check_findings_as_decisions(check: &Value) -> Result<Vec<Value>, String> {
    let schema = check
        .get("schema_version")
        .and_then(Value::as_str)
        .ok_or_else(|| "check JSON missing schema_version; run `ripr check --candidate-tree HEAD --format json > check.json` (the candidate tree is compared with the empty tree) and pass that file".to_string())?;
    if check.get("tool").and_then(Value::as_str) != Some("ripr") {
        return Err(format!(
            "input is not a `ripr check` JSON artifact (schema_version `{schema}`); run `ripr check --candidate-tree HEAD --format json > check.json` (the candidate tree is compared with the empty tree) and pass that file"
        ));
    }
    let outcome = check.pointer("/analysis_outcome").ok_or_else(|| {
        "check JSON carries no analysis_outcome, so completeness is not established; run `ripr check --candidate-tree HEAD --format json > check.json` (the candidate tree is compared with the empty tree) and pass that file".to_string()
    })?;
    let kind = outcome.pointer("/outcome/kind").and_then(Value::as_str);
    let complete = outcome.get("analysis_complete").and_then(Value::as_bool) == Some(true);
    if !complete
        || !matches!(
            kind,
            Some("complete_with_findings" | "complete_no_findings")
        )
    {
        return Err(format!(
            "check analysis outcome is `{}` (analysis_complete = {complete}), not a complete whole-repository run; a partial run would baseline only part of the repository; run `ripr check --candidate-tree HEAD --format json > check.json` (the candidate tree is compared with the empty tree) and pass that file",
            kind.unwrap_or("unknown")
        ) + &limitation_recoveries(outcome));
    }
    if let Some(message) = requested_scope_omits_source_files_error(outcome) {
        return Err(message);
    }
    // A findings-budget-bounded document is a prefix, not the whole set (#5203,
    // #9010): the omitted lowest-priority gaps would later read as new debt.
    if crate::output::gate::discloses_limited_findings_bound(check)
        || crate::output::gate::discloses_bounded_analysis_document(check)
    {
        return Err(format!(
            "check artifact discloses a findings-budget-bounded document (a prefix of the findings, not the whole set), so a baseline from it would be incomplete; re-run with `{}=0` for the full set; run `ripr check --candidate-tree HEAD --format json > check.json` (the candidate tree is compared with the empty tree) and pass that file",
            crate::output::json::CHECK_FINDINGS_BYTES_ENV
        ));
    }
    // A partial-scope run is the same incomplete denominator the gate refuses
    // as an input in every position the run state is disclosed.
    if crate::output::gate::discloses_limited_partial_scope(check) {
        return Err(
            "check artifact discloses a partial-scope run (limited_partial_scope), so a baseline from it would cover only part of the repository; run `ripr check --candidate-tree HEAD --format json > check.json` (the candidate tree is compared with the empty tree) and pass that file"
        .to_string());
    }
    let base_tree = outcome
        .pointer("/outcome/identity/git_candidate_subject/base_tree")
        .and_then(Value::as_str);
    if !base_tree.is_some_and(|tree| EMPTY_TREE_IDS.contains(&tree)) {
        return Err(format!(
            "check artifact is not a whole-repository run (candidate base tree is {}); a diff-scoped artifact would baseline only the slice it saw; run `ripr check --candidate-tree HEAD --format json > check.json` (the candidate tree is compared with the empty tree) and pass that file",
            base_tree.map_or_else(|| "absent".to_string(), |tree| format!("`{tree}`"))
        ));
    }
    let findings = check
        .get("findings")
        .and_then(Value::as_array)
        .ok_or_else(|| "check JSON missing findings array; run `ripr check --candidate-tree HEAD --format json > check.json` (the candidate tree is compared with the empty tree) and pass that file".to_string())?;
    Ok(findings.iter().map(check_finding_as_decision).collect())
}

/// The gap id and normalized file of one check finding.
///
/// A `json-terse` document omits the finding-level `canonical_gap_id` and
/// `missing_discriminators` aliases when they equal their owners
/// (`canonical_gap.id`, `activation.missing_discriminators`), so each is
/// read from its alias first and its owner second (#14083 B1). Without the
/// owner read every terse gap fell to fallback identity and was refused.
pub(super) fn check_finding_identity(finding: &Value) -> (Option<String>, Option<String>) {
    (
        string_field(finding.get("canonical_gap_id"))
            .or_else(|| string_field(finding.pointer("/canonical_gap/id"))),
        string_field(finding.pointer("/probe/file")).map(|path| normalize_fallback_path(&path)),
    )
}

/// Limitations the partial-run refusal spells out before it counts the rest.
const MAX_NAMED_LIMITATIONS: usize = 5;
const REQUESTED_SCOPE_EXCLUDED_KIND: &str = "requested_scope_excluded";
/// #13894: CLI `--path`/`--exclude` scope notes are emitted at diff load;
/// configured `generated_file_patterns` and similar use `language_adapter`.
const CLI_REQUESTED_SCOPE_STAGE: &str = "diff_load";
const MAX_NAMED_EXCLUDED_SOURCE_FILES: usize = 5;
const WHOLE_REPO_BASELINE_RECOVERY: &str = "run `ripr check --candidate-tree HEAD --format json > check.json` (the candidate tree is compared with the empty tree) and pass that file";

/// #21853: a complete outcome can carry `requested_scope_excluded` when the
/// operator narrowed `--path`/`--exclude`. Repository-policy exclusions use
/// the same kind at `language_adapter` and must not block a whole-repository
/// baseline. CLI scope notes only name a bounded path sample, so truncation
/// refuses when omitted source files may be hidden.
fn requested_scope_omits_source_files_error(outcome: &Value) -> Option<String> {
    let limitations = outcome
        .pointer("/outcome/limitations")
        .and_then(Value::as_array)?;
    let mut omitted = BTreeSet::new();
    let mut truncated_cli_scope = false;
    let mut missing_cli_scope_detail = false;
    for limitation in limitations {
        if limitation.get("kind").and_then(Value::as_str) != Some(REQUESTED_SCOPE_EXCLUDED_KIND) {
            continue;
        }
        if limitation.get("producer_stage").and_then(Value::as_str)
            != Some(CLI_REQUESTED_SCOPE_STAGE)
        {
            continue;
        }
        let Some(detail) = limitation
            .get("bounded_detail")
            .and_then(Value::as_str)
            .or_else(|| limitation.get("detail").and_then(Value::as_str))
        else {
            missing_cli_scope_detail = true;
            continue;
        };
        if cli_requested_scope_detail_is_truncated(detail) {
            truncated_cli_scope = true;
        }
        for path in paths_from_requested_scope_detail(detail) {
            if route(Path::new(&path)).is_some() {
                omitted.insert(path);
            }
        }
    }
    if missing_cli_scope_detail {
        return Some(format!(
            "check artifact discloses a CLI `requested_scope_excluded` scope note without a bounded_detail path list, so excluded source files cannot be verified; a baseline from it would cover only part of the repository; {WHOLE_REPO_BASELINE_RECOVERY}"
        ));
    }
    if !truncated_cli_scope && omitted.is_empty() {
        return None;
    }
    if truncated_cli_scope && omitted.is_empty() {
        return Some(format!(
            "check artifact discloses a CLI `requested_scope_excluded` scope note that names only a bounded sample of excluded files (`and N more` or `…`), so omitted source files may be hidden; a baseline from it would cover only part of the repository; {WHOLE_REPO_BASELINE_RECOVERY}"
        ));
    }
    let listed = omitted
        .iter()
        .take(MAX_NAMED_EXCLUDED_SOURCE_FILES)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let rest = omitted
        .len()
        .saturating_sub(MAX_NAMED_EXCLUDED_SOURCE_FILES);
    let listed = if rest > 0 {
        format!("{listed} and {rest} more")
    } else {
        listed
    };
    let truncation = if truncated_cli_scope {
        " (the scope note also names only a bounded sample of other excluded files)"
    } else {
        ""
    };
    Some(format!(
        "check artifact discloses `requested_scope_excluded` source file(s) left out of analysis ({listed}){truncation}; a baseline from it would cover only part of the repository; {WHOLE_REPO_BASELINE_RECOVERY}"
    ))
}

/// True when a CLI scope note did not list every excluded path (#21853).
fn cli_requested_scope_detail_is_truncated(detail: &str) -> bool {
    if detail.ends_with('…') {
        return true;
    }
    let Some((_, listed)) = detail.rsplit_once(": ") else {
        return false;
    };
    listed.split(" and ").last().is_some_and(|tail| {
        tail.trim().strip_suffix(" more").is_some_and(|digits| {
            !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit())
        })
    })
}

/// Paths named after the `: ` suffix of a `requested_scope_excluded` detail line.
fn paths_from_requested_scope_detail(detail: &str) -> Vec<String> {
    let Some((_, listed)) = detail.rsplit_once(": ") else {
        return Vec::new();
    };
    let listed = listed.trim_end();
    let mut parts = listed
        .split(", ")
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    if let Some(last) = parts.last_mut()
        && let Some(idx) = last.rfind(" and ")
    {
        let suffix = last[idx.saturating_add(5)..].trim();
        if let Some(digits) = suffix.strip_suffix(" more")
            && !digits.is_empty()
            && digits.chars().all(|ch| ch.is_ascii_digit())
        {
            *last = last[..idx].trim().to_string();
        }
    }
    parts
        .into_iter()
        .filter(|path| !path.is_empty())
        .map(|path| normalize_fallback_path(&path))
        .collect()
}

/// What made the run partial, from the artifact's own limitations (#20368).
/// Each entry quotes the producer's recovery, because the producer command
/// alone repeats the same partial run. Empty when the artifact names none.
fn limitation_recoveries(outcome: &Value) -> String {
    let limitations = outcome
        .pointer("/outcome/limitations")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if limitations.is_empty() {
        return String::new();
    }
    let mut named = limitations
        .iter()
        .take(MAX_NAMED_LIMITATIONS)
        .map(|limitation| {
            let text = |pointer: &str| limitation.pointer(pointer).and_then(Value::as_str);
            let place = text("/path").map_or_else(String::new, |path| format!(" in {path}"));
            format!(
                "`{}`{place}: {}",
                text("/kind").unwrap_or("unknown"),
                text("/recovery/detail").unwrap_or("the artifact records no recovery")
            )
        })
        .collect::<Vec<_>>();
    let rest = limitations.len().saturating_sub(MAX_NAMED_LIMITATIONS);
    if rest > 0 {
        named.push(format!(
            "{rest} more in analysis_outcome.outcome.limitations"
        ));
    }
    format!(
        "; before that rerun, fix what limited this one: {}",
        named.join("; ")
    )
}

fn check_finding_as_decision(finding: &Value) -> Value {
    let class = string_field(finding.get("classification"));
    if !class
        .as_deref()
        .is_some_and(|class| WHOLE_REPO_GAP_CLASSES.contains(&class))
    {
        // Not baselined: the existing builder counts it under `other`.
        return json!({"decision": "not_a_gap_class"});
    }
    let (canonical_gap_id, path) = check_finding_identity(finding);
    let present = |value: Option<&Value>| value.filter(|value| !value.is_null()).cloned();
    let missing_discriminator = present(finding.pointer("/missing_discriminators/0/value"))
        .or_else(|| present(finding.pointer("/activation/missing_discriminators/0/value")))
        .unwrap_or(Value::Null);
    json!({
        "decision": "advisory",
        "canonical_gap_id": canonical_gap_id,
        "static_class": class,
        "severity": finding.get("severity").cloned().unwrap_or(Value::Null),
        "source": WHOLE_REPO_CHECK_SOURCE,
        "placement": {
            "path": path,
            "line": finding.pointer("/probe/line").cloned().unwrap_or(Value::Null),
        },
        "evidence": {
            "missing_discriminator": missing_discriminator,
        },
    })
}

fn baseline_create_report_from_gate_decision_value(
    source_report: &str,
    created_at: &str,
    value: &Value,
) -> Result<BaselineCreateReport, String> {
    let schema_version = value
        .get("schema_version")
        .and_then(Value::as_str)
        .ok_or_else(|| "gate-decision JSON missing schema_version; regenerate the input with the command that wrote it, then rerun".to_string())?;
    if schema_version != SCHEMA_VERSION {
        return Err(format!(
            "unsupported gate-decision schema_version `{schema_version}`; expected `{SCHEMA_VERSION}`; regenerate the input with the command that wrote it, then rerun"
        ));
    }

    // #17767: a gate run that stopped on a configuration error (for example
    // calibrated-gate without --baseline) evaluated no candidates, so its
    // empty decisions list is not "no existing debt". Baselining it would
    // commit an empty, valid-looking ledger; refuse instead.
    if value.get("status").and_then(Value::as_str) == Some(GATE_STATUS_CONFIG_ERROR) {
        return Err(format!(
            "refusing to baseline {source_report}: its gate decision has status `config_error`, so the gate did not complete and evaluated no gaps; fix the configuration error that run reported, rerun `ripr gate evaluate` (or `ripr gate check`), then rerun `ripr baseline create --from` with the new decision"
        ));
    }

    let decisions = value
        .get("decisions")
        .and_then(Value::as_array)
        .ok_or_else(|| "gate-decision JSON missing decisions array; regenerate the input with the command that wrote it, then rerun".to_string())?;
    let mode = string_field(value.get("mode")).unwrap_or_else(|| "unknown".to_string());
    let root = string_field(value.get("root"));
    let subject_analyzer_version = string_field(value.pointer("/subject/analyzer_version"));
    let mut entries = Vec::new();
    let mut skipped = BaselineCreateSkipped::default();
    let mut warnings = Vec::new();
    let mut fallback_refusals = Vec::new();
    // #20346: a decision whose guidance left preview-language files out yields
    // a baseline that does not cover them either; say so at creation time, or
    // `Entries: 0` reads as nothing to record.
    warnings.extend(
        value
            .get("warnings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|warning| crate::output::gate::is_preview_unlisted_warning(warning))
            .map(|warning| {
                format!(
                    "this baseline does not cover files the source gate decision did not \
                     evaluate. The decision warned: {warning} For the baseline, then rerun \
                     `ripr gate evaluate --pr-guidance` over the new guidance and \
                     `ripr baseline create` from that decision; a candidate the gate lists as \
                     suppressed is still not recorded."
                )
            }),
    );
    if subject_analyzer_version.is_none() {
        // Fail-closed disclosure (issue #7421): a baseline without a recorded
        // producing build cannot later distinguish "debt fixed" from
        // "identity scheme changed across analyzer builds", so its absence is
        // loud at creation time instead of silent at diff time.
        let source_kind = if mode == WHOLE_REPO_CHECK_MODE {
            "source check artifact"
        } else {
            "source gate-decision report"
        };
        warnings.push(format!(
            "{source_kind} carries no subject.analyzer_version; the baseline records no producing-build identity, so later diffs cannot disclose analyzer-version identity discontinuity"
        ));
    }

    for decision in decisions {
        match decision.get("decision").and_then(Value::as_str) {
            // #21191: an open gap of a whole-workspace ledger is `not_applicable`
            // to the gate, and is still a gap the baseline has to hold.
            Some("not_applicable") if !super::baseline_delta::is_open_ledger_gap(decision) => {
                skipped.not_applicable += 1;
            }
            Some("advisory" | "acknowledged" | "blocking" | "not_applicable") => {
                match baseline_entry_from_decision(
                    decision,
                    created_at,
                    source_report,
                    root.as_deref(),
                ) {
                    BaselineEntryOutcome::Entry(entry) => entries.push(*entry),
                    // REFUSAL (issue #1964): no new baseline entry is written
                    // with fallback identity as primary authority. The refusal
                    // is counted and loud, never silent.
                    BaselineEntryOutcome::FallbackOnly(fallback) => {
                        skipped.fallback_only += 1;
                        fallback_refusals.push(fallback);
                    }
                    BaselineEntryOutcome::Malformed => {
                        skipped.malformed += 1;
                        warnings.push(
                            "skipped gate decision without a stable identity or fallback"
                                .to_string(),
                        );
                    }
                }
            }
            Some("suppressed") => skipped.suppressed += 1,
            Some(_) | None => skipped.other += 1,
        }
    }

    entries.sort_by(|left, right| {
        entry_sort_key(left)
            .cmp(&entry_sort_key(right))
            .then_with(|| left.path.cmp(&right.path))
            .then_with(|| left.line.cmp(&right.line))
    });
    if !fallback_refusals.is_empty() {
        warnings.push(summarize_fallback_refusals(&fallback_refusals));
    }

    Ok(BaselineCreateReport {
        created_at: created_at.to_string(),
        source_report: source_report.to_string(),
        mode,
        reviewed: false,
        root,
        subject_analyzer_version,
        entries,
        skipped,
        warnings,
    })
}

pub(crate) fn render_baseline_create_json(report: &BaselineCreateReport) -> Result<String, String> {
    serde_json::to_string_pretty(&json!({
        "schema_version": SCHEMA_VERSION,
        "tool": "ripr",
        "kind": BASELINE_KIND,
        "created_at": report.created_at,
        "source_report": report.source_report,
        "mode": report.mode,
        "reviewed": report.reviewed,
        "root": report.root,
        "subject": {
            "analyzer_version": report.subject_analyzer_version,
        },
        "summary": {
            "entries": report.entries.len(),
            "included": report.entries.len(),
            "skipped": skipped_json(&report.skipped),
        },
        "entries": report.entries.iter().map(entry_json).collect::<Vec<_>>(),
        "warnings": report.warnings,
        "limits_note": LIMITS_NOTE,
    }))
    .map_err(|err| format!("failed to render gate baseline JSON: {err}; this is a ripr bug, report it with the command you ran"))
}

pub(crate) fn baseline_entry_count(report: &BaselineCreateReport) -> usize {
    report.entries.len()
}

pub(crate) fn baseline_warnings(report: &BaselineCreateReport) -> &[String] {
    &report.warnings
}

pub(crate) use crate::output::path::display_path;

fn baseline_entry_from_decision(
    value: &Value,
    created_at: &str,
    source_report: &str,
    root: Option<&str>,
) -> BaselineEntryOutcome {
    let path = string_field(value.pointer("/placement/path"));
    let line = value.pointer("/placement/line").and_then(Value::as_u64);
    let static_class = string_field(value.get("static_class"));
    let identity = BaselineIdentity {
        canonical_gap_id: canonical_gap_id_from_value(value),
        seam_id: string_field(value.get("seam_id")),
        source_id: string_field(value.get("source_id")),
        id: string_field(value.get("id")),
        dedupe_key: string_field(value.get("dedupe_key")),
        fallback: fallback_identity(path.as_deref(), line, static_class.as_deref()),
    };
    if !identity.has_stable_value() {
        return BaselineEntryOutcome::Malformed;
    }
    // Canonical identities first, then governed seam identity where permitted
    // (issue #1964). A `path:line:static_class` fallback alone is never
    // primary authority for a new baseline entry.
    if !identity.has_primary_authority() {
        return match identity.fallback {
            Some(fallback) => BaselineEntryOutcome::FallbackOnly(fallback),
            None => BaselineEntryOutcome::Malformed,
        };
    }

    BaselineEntryOutcome::Entry(Box::new(BaselineEntry {
        identity,
        path,
        line,
        static_class,
        decision: string_field(value.get("decision")).unwrap_or_else(|| "unknown".to_string()),
        severity: string_field(value.get("severity")),
        source: string_field(value.get("source")),
        gate_reason: string_field(value.get("gate_reason")),
        evidence: BaselineEntryEvidence {
            missing_discriminator: string_field(value.pointer("/evidence/missing_discriminator")),
            assertion_shape: string_field(value.pointer("/evidence/assertion_shape")),
            recommended_test: string_field(value.pointer("/evidence/recommended_test")),
        },
        review: BaselineEntryReview {
            reviewed: false,
            owner: None,
            reason: DEFAULT_REVIEW_REASON.to_string(),
            created_at: Some(created_at.to_string()),
            review_after: None,
            source: Some(source_report.to_string()),
        },
        root: root.map(ToOwned::to_owned),
        changed_owner: string_field(value.pointer("/repair_route/changed_owner")),
    }))
}

/// Path half of the stored fallback identity: `\` becomes `/` on every host and
/// leading `./` is stripped; case is preserved. Shared by baseline create/
/// delta/update and the gate's legacy-match disclosure.
pub(crate) fn normalize_fallback_path(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_string()
}

/// Stored-string contract for the legacy `path:line:static_class` baseline
/// fallback identity (#9666). This is deliberately NOT
/// [`crate::output::path::path_identity_key`]: that key is host-dependent
/// (`\` is a separator only on Windows; ASCII case folds on Windows/macOS),
/// while a baseline is a committed text artifact that must key identically on
/// every host that reads it. The stored string therefore always rewrites `\`
/// to `/`, strips leading `./`, and never case-folds. Switching to the shared
/// host key would silently change stored identities (a Windows-authored
/// baseline would stop matching on Linux), so any change needs a versioned
/// key with compatibility reads. This is the single owner for create, delta
/// and update.
pub(crate) fn fallback_identity(
    path: Option<&str>,
    line: Option<u64>,
    static_class: Option<&str>,
) -> Option<String> {
    match (path, line, static_class) {
        (Some(path), Some(line), Some(static_class)) => Some(format!(
            "{}:{line}:{static_class}",
            normalize_fallback_path(path)
        )),
        _ => None,
    }
}

impl BaselineIdentity {
    fn has_stable_value(&self) -> bool {
        self.has_primary_authority() || self.fallback.is_some()
    }

    /// Canonical gap id first, then governed seam identity where explicitly
    /// permitted (issue #1964). The legacy `path:line:static_class` fallback
    /// is compatibility evidence only, never primary authority.
    fn has_primary_authority(&self) -> bool {
        self.canonical_gap_id.is_some()
            || self.seam_id.is_some()
            || self.source_id.is_some()
            || self.id.is_some()
            || self.dedupe_key.is_some()
    }
}

fn entry_sort_key(entry: &BaselineEntry) -> String {
    entry
        .identity
        .canonical_gap_id
        .as_deref()
        .or(entry.identity.seam_id.as_deref())
        .or(entry.identity.source_id.as_deref())
        .or(entry.identity.id.as_deref())
        .or(entry.identity.dedupe_key.as_deref())
        .or(entry.identity.fallback.as_deref())
        .unwrap_or("")
        .to_string()
}

fn canonical_gap_id_from_value(value: &Value) -> Option<String> {
    string_field(value.get("canonical_gap_id"))
        .or_else(|| string_field(value.pointer("/identity/canonical_gap_id")))
        .or_else(|| string_field(value.pointer("/evidence_record/canonical_gap_id")))
}

fn entry_json(entry: &BaselineEntry) -> Value {
    let mut value = json!({
        "identity": {
            "canonical_gap_id": entry.identity.canonical_gap_id,
            "seam_id": entry.identity.seam_id,
            "source_id": entry.identity.source_id,
            "id": entry.identity.id,
            "dedupe_key": entry.identity.dedupe_key,
            "fallback": entry.identity.fallback,
        },
        "path": entry.path,
        "line": entry.line,
        "static_class": entry.static_class,
        "root": entry.root,
        "decision": entry.decision,
        "severity": entry.severity,
        "source": entry.source,
        "gate_reason": entry.gate_reason,
        "evidence": {
            "missing_discriminator": entry.evidence.missing_discriminator,
            "assertion_shape": entry.evidence.assertion_shape,
            "recommended_test": entry.evidence.recommended_test,
        },
        "review": {
            "reviewed": entry.review.reviewed,
            "owner": entry.review.owner,
            "reason": entry.review.reason,
            "created_at": entry.review.created_at,
            "review_after": entry.review.review_after,
            "source": entry.review.source,
        }
    });
    if let (Some(owner), Some(object)) = (&entry.changed_owner, value.as_object_mut()) {
        object.insert("changed_owner".to_string(), Value::String(owner.clone()));
    }
    value
}

fn skipped_json(skipped: &BaselineCreateSkipped) -> Value {
    json!({
        "suppressed": skipped.suppressed,
        "not_applicable": skipped.not_applicable,
        "malformed": skipped.malformed,
        "fallback_only": skipped.fallback_only,
        "other": skipped.other,
    })
}

fn summarize_fallback_refusals(fallbacks: &[String]) -> String {
    let action = "supply a canonical_gap_id, seam_id, source_id, id, or dedupe_key instead of \
                  path:line:static_class alone";
    if fallbacks.len() == 1 {
        return format!(
            "refused 1 baseline entry from fallback path/line/static_class identity `{}` alone; \
             {action}",
            fallbacks[0]
        );
    }
    let examples = fallbacks
        .iter()
        .take(3)
        .map(|fallback| format!("`{fallback}`"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "refused {} baseline entries from fallback path/line/static_class identity alone ({}); \
         {action}",
        fallbacks.len(),
        examples
    )
}

fn string_field(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests;
