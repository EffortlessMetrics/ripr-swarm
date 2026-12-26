//! Local check-sample admission for the DX scoreboard.
//!
//! A successful speed sample must mean the intended analysis completed for
//! the intended subject. `ripr`'s `analysis_outcome` types and the
//! review-comments validator already own that contract, but they are
//! `pub(crate)` inside the product crate. Promoting them just so xtask can
//! call them would widen the public API; a general schema-validator crate
//! would exceed #7259. This module therefore applies a bounded local
//! predicate against the published check-JSON envelope and the fields the
//! producer already documents.
//!
//! Analysis completeness and presentation completeness stay separate: a
//! findings-array rendering cap does not by itself make the analysis
//! incomplete, but a trust scan that needs omitted findings cannot appear
//! clean.
//!
//! Root identity is compared in producer encoding: the expected checkout
//! unifies `\\` to `/`, folds Windows verbatim prefixes on Windows, and
//! encodes each `%` as `%25`, then matches the normalized producer root.
//! Decoding `%25` on
//! both sides would reject a checkout whose name contains literal `%25`
//! (producer `%2525`). That is a local compare, not a copy of ripr's
//! private `stable_path_text`. Head is checked only when the producer
//! emits `head.commit`; a missing head is unknown, not a mismatch.

use serde_json::Value;

/// Current `ripr check --format json` envelope version.
pub(crate) const CHECK_SCHEMA_VERSION: &str = "0.2";
/// Versioned analysis-outcome DTO carried inside the envelope.
pub(crate) const OUTCOME_SCHEMA_VERSION: &str = "0.1";
pub(crate) const PRODUCER_TOOL: &str = "ripr";
/// Copied from the producer claim-boundary constant so a random object
/// with the right keys is not admitted. Keep in lockstep with
/// `crates/ripr-contract/src/analysis_outcome.rs`.
pub(crate) const OUTCOME_CLAIM_BOUNDARY: &str = "Static analysis outcome only; no correctness, test-adequacy, runtime-execution, or merge-readiness claim.";
/// `run_limitations[].run_status` when the findings array is a prefix.
pub(crate) const FINDINGS_BOUND_STATUS: &str = "limited_findings_bound";

const COMPLETE_KINDS: [&str; 5] = [
    "no_scope",
    "no_changed_lines",
    "no_behavioral_candidates",
    "complete_no_findings",
    "complete_with_findings",
];
const INCOMPLETE_KINDS: [&str; 3] = [
    "partial_with_limitations",
    "unsupported_input",
    "analysis_failed",
];
/// The only typed outcome limitations a complete kind may carry
/// (`validate_outcome` in `crates/ripr-contract/src/analysis_outcome.rs`).
const COMPLETE_KIND_ALLOWED_LIMITATIONS: [&str; 5] = [
    "eol_only_churn",
    "verification_only_change",
    "requested_scope_excluded",
    "evidence_only_change",
    "deleted_source_files",
];

/// Identity the measured child was asked to analyze.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckSubject {
    pub(crate) root: String,
    pub(crate) mode: String,
    pub(crate) base: String,
    /// Checkout HEAD when known. Absent means the field is unknown, not
    /// that any head is acceptable.
    pub(crate) head: Option<String>,
    /// Static limit the pinned diff is expected to stop at. When set, the
    /// intended analysis is the typed partial outcome carrying it, not a
    /// complete one (a corpus row over a workspace-walk cap, #12052).
    pub(crate) expected_partial: Option<String>,
}

/// Whether a captured check child may enter the successful complete-work
/// population.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CheckAdmission {
    Complete {
        findings: u64,
        rendering_truncated: bool,
        kind: String,
    },
    /// The row declared an expected partial outcome and this document is it:
    /// the typed partial analysis, stopped by the declared limit. It is
    /// admitted as a speed sample but is not a complete analysis, so trust
    /// scans never read it as a clean population (#12052).
    ExpectedPartial {
        findings: u64,
        rendering_truncated: bool,
        reason: String,
    },
    Rejected {
        reason: String,
    },
}

impl CheckAdmission {
    /// A complete analysis: the only admission a contradiction scan may read.
    pub(crate) fn is_complete(&self) -> bool {
        matches!(self, Self::Complete { .. })
    }

    /// May enter the speed population: complete, or the partial outcome the
    /// row declared.
    pub(crate) fn is_admitted(&self) -> bool {
        matches!(self, Self::Complete { .. } | Self::ExpectedPartial { .. })
    }

    pub(crate) fn reason(&self) -> &str {
        match self {
            Self::Complete { kind, .. } => kind,
            Self::ExpectedPartial { reason, .. } | Self::Rejected { reason } => reason,
        }
    }

    pub(crate) fn findings(&self) -> Option<u64> {
        match self {
            Self::Complete { findings, .. } | Self::ExpectedPartial { findings, .. } => {
                Some(*findings)
            }
            Self::Rejected { .. } => None,
        }
    }

    pub(crate) fn rendering_truncated(&self) -> bool {
        matches!(
            self,
            Self::Complete {
                rendering_truncated: true,
                ..
            } | Self::ExpectedPartial {
                rendering_truncated: true,
                ..
            }
        )
    }
}

/// The typed outcome limitation that makes an analysis partial for a declared
/// expectation. A static limit (`typescript_workspace_discovery_truncated`)
/// maps to the limitation that causes it, and a finding carrying the static
/// limit alone does not show it is why the analysis is partial. A typed
/// limitation kind (`language_scope_unsupported`) names itself: the pinned
/// diff is partial because of that limitation, with no static-limit finding.
pub(crate) fn typed_cause_of_static_limit(limit: &str) -> Option<&'static str> {
    match limit {
        "typescript_workspace_discovery_truncated" => Some("diff_scope_oversized"),
        "language_scope_unsupported" => Some("language_scope_unsupported"),
        _ => None,
    }
}

/// Admit a captured check child. Validation is intentionally outside the
/// measured interval: callers pass already-captured stdout.
pub(crate) fn admit_check_sample(
    timed_out: bool,
    exited_zero: bool,
    stdout: &str,
    subject: &CheckSubject,
) -> CheckAdmission {
    if timed_out {
        return CheckAdmission::Rejected {
            reason: "harness deadline reached".to_string(),
        };
    }
    if !exited_zero {
        return CheckAdmission::Rejected {
            reason: "child did not exit zero".to_string(),
        };
    }
    let value = match serde_json::from_str::<Value>(stdout) {
        Ok(value) => value,
        Err(_) => {
            return CheckAdmission::Rejected {
                reason: "stdout is not JSON".to_string(),
            };
        }
    };
    admit_check_document(&value, subject)
}

/// The pre-#7259 predicate: any exit-zero child whose stdout parses as JSON,
/// including `{}` and `null`. Kept so tests can prove the new gate rejects
/// documents the old one would accept.
#[cfg(test)]
pub(crate) fn permissive_json_exit_zero(timed_out: bool, exited_zero: bool, stdout: &str) -> bool {
    !timed_out && exited_zero && serde_json::from_str::<Value>(stdout).is_ok()
}

pub(crate) fn admit_check_document(value: &Value, subject: &CheckSubject) -> CheckAdmission {
    if value.is_null() {
        return rejected("stdout JSON is null");
    }
    let Some(object) = value.as_object() else {
        return rejected("stdout JSON is not an object");
    };
    match object.get("schema_version").and_then(Value::as_str) {
        Some(CHECK_SCHEMA_VERSION) => {}
        Some(other) => return rejected(&format!("unsupported schema_version `{other}`")),
        None => return rejected("missing schema_version"),
    }
    match object.get("tool").and_then(Value::as_str) {
        Some(PRODUCER_TOOL) => {}
        Some(other) => return rejected(&format!("producer tool must be ripr, got `{other}`")),
        None => return rejected("missing producer tool"),
    }
    for (field, expected) in [
        ("mode", subject.mode.as_str()),
        ("root", subject.root.as_str()),
        ("base", subject.base.as_str()),
    ] {
        match object.get(field).and_then(Value::as_str) {
            Some(actual) if field_matches(field, actual, expected) => {}
            Some(actual) => {
                return rejected(&format!(
                    "producer {field} `{actual}` does not match expected `{expected}`"
                ));
            }
            None => return rejected(&format!("missing string field {field}")),
        }
    }
    if let Some(expected_head) = subject.head.as_deref()
        && let Some(actual) = object
            .get("head")
            .and_then(Value::as_object)
            .and_then(|head| head.get("commit"))
            .and_then(Value::as_str)
        && actual != expected_head
    {
        return rejected(&format!(
            "producer head `{actual}` does not match expected `{expected_head}`"
        ));
    }
    if !object.get("summary").is_some_and(Value::is_object) {
        return rejected("missing summary object");
    }
    if !object.get("findings").is_some_and(Value::is_array) {
        return rejected("missing findings array");
    }
    let Some(envelope) = object.get("analysis_outcome") else {
        return rejected("missing analysis_outcome");
    };
    if envelope.is_null() {
        return rejected("analysis_outcome is null");
    }
    let Some(envelope) = envelope.as_object() else {
        return rejected("analysis_outcome is not an object");
    };
    let Some(analysis_complete) = envelope.get("analysis_complete").and_then(Value::as_bool) else {
        return rejected("analysis_complete is missing or not boolean");
    };
    let Some(outcome) = envelope.get("outcome").and_then(Value::as_object) else {
        return rejected("analysis_outcome.outcome is missing");
    };
    match outcome.get("schema_version").and_then(Value::as_str) {
        Some(OUTCOME_SCHEMA_VERSION) => {}
        Some(other) => {
            return rejected(&format!(
                "unsupported analysis outcome schema_version `{other}`"
            ));
        }
        None => return rejected("missing analysis outcome schema_version"),
    }
    match outcome.get("claim_boundary").and_then(Value::as_str) {
        Some(OUTCOME_CLAIM_BOUNDARY) => {}
        Some(_) => return rejected("analysis outcome claim_boundary does not match the contract"),
        None => return rejected("missing analysis outcome claim_boundary"),
    }
    let Some(kind) = outcome.get("kind").and_then(Value::as_str) else {
        return rejected("missing analysis outcome kind");
    };
    let kind_complete = COMPLETE_KINDS.contains(&kind);
    let kind_known = kind_complete || INCOMPLETE_KINDS.contains(&kind);
    if !kind_known {
        return rejected(&format!("unknown analysis outcome kind `{kind}`"));
    }
    if analysis_complete != kind_complete {
        return rejected("analysis_complete does not match typed outcome kind");
    }
    if kind_complete && let Some(reason) = complete_kind_has_incomplete_limitation(outcome) {
        return rejected(reason);
    }
    if let Some(actual) = outcome
        .get("identity")
        .and_then(Value::as_object)
        .and_then(|identity| identity.get("base_revision"))
        .and_then(Value::as_str)
        && actual != subject.base
    {
        return rejected(&format!(
            "typed outcome base_revision `{actual}` does not match expected `{}`",
            subject.base
        ));
    }
    if let Some(limit) = subject.expected_partial.as_deref() {
        return admit_expected_partial(value, outcome, kind, limit);
    }
    if !analysis_complete {
        return rejected(&format!("analysis is not complete (`{kind}`)"));
    }
    let counts = match require_outcome_counts(outcome) {
        Ok(counts) => counts,
        Err(reason) => return rejected(reason),
    };
    let findings = finding_count(object, outcome);
    if let Some(reason) = complete_kind_counts_contradict(kind, counts, findings) {
        return rejected(reason);
    }
    let truncated = findings_rendering_truncated(value);
    if let Some(reason) = declared_finding_counts_disagree(object, outcome, truncated) {
        return rejected(reason);
    }
    CheckAdmission::Complete {
        findings: findings.unwrap_or(0),
        rendering_truncated: truncated,
        kind: kind.to_string(),
    }
}

/// A row that declares an expected partial outcome passes only when the
/// analysis is the typed `partial_with_limitations` outcome and every
/// limitation is of the declared kind (the single-cause rule). The declared
/// value is either a typed limitation kind such as `language_scope_unsupported`,
/// or a static limit, which also needs the typed limitation that causes it and
/// a finding that names the limit. A complete result means the pinned diff no
/// longer reproduces the partial; another limitation or kind is a different
/// failure. Counts get the same consistency checks as a complete document. The
/// result is `ExpectedPartial`, never `Complete` (#12052).
fn admit_expected_partial(
    envelope: &Value,
    outcome: &serde_json::Map<String, Value>,
    kind: &str,
    limit: &str,
) -> CheckAdmission {
    if kind != "partial_with_limitations" {
        return rejected(&format!(
            "expected a partial outcome stopped at `{limit}`, got `{kind}`"
        ));
    }
    let Some(object) = envelope.as_object() else {
        return rejected("stdout JSON is not an object");
    };
    let Some(cause) = typed_cause_of_static_limit(limit) else {
        return rejected(&format!(
            "no typed cause is known for static limit `{limit}`"
        ));
    };
    let limitation_kinds: Vec<Option<&str>> = outcome
        .get("limitations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|limitation| limitation.get("kind").and_then(Value::as_str))
        .collect();
    if !limitation_kinds.contains(&Some(cause)) {
        return rejected(&format!(
            "partial outcome carries no `{cause}` limitation for static limit `{limit}`"
        ));
    }
    // The row pins one partial outcome. Any further limitation (unreadable
    // files, skipped tests, unsupported scope) means the run did less work
    // than the pinned outcome, so it is not a speed measurement (#12052).
    if let Some(extra) = limitation_kinds.iter().find(|kind| **kind != Some(cause)) {
        return rejected(&format!(
            "partial outcome carries a limitation beyond `{cause}` ({}); the row expects only `{limit}`",
            extra.unwrap_or("unnamed")
        ));
    }
    // A typed limitation kind is its own cause; only a static limit also
    // needs a finding that carries it.
    let names_limit = limit == cause
        || object
            .get("findings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|finding| finding.get("static_limit_kind").and_then(Value::as_str) == Some(limit));
    if !names_limit {
        return rejected(&format!(
            "partial outcome carries no finding with static limit `{limit}`"
        ));
    }
    if let Err(reason) = require_outcome_counts(outcome) {
        return rejected(reason);
    }
    let findings = finding_count(object, outcome);
    let truncated = findings_rendering_truncated(envelope);
    if let Some(reason) = declared_finding_counts_disagree(object, outcome, truncated) {
        return rejected(reason);
    }
    CheckAdmission::ExpectedPartial {
        findings: findings.unwrap_or(0),
        rendering_truncated: truncated,
        reason: format!("expected partial outcome stopped at `{limit}` (not a complete analysis)"),
    }
}

/// Scan contradictions only over a fully inspectable findings population.
/// A missing array, a declared rendering prefix, or a row missing the
/// producer fields R2/R3 read cannot contribute a clean zero (#7277).
pub(crate) fn scan_check_contradictions(check: &Value) -> Result<(usize, Vec<String>), String> {
    if findings_rendering_truncated(check) {
        return Err(
            "findings array is a rendering prefix; trust cannot inspect omitted findings"
                .to_string(),
        );
    }
    let Some(findings) = check.get("findings").and_then(Value::as_array) else {
        return Err("check document is missing a findings array".to_string());
    };
    let mut count = 0;
    let mut examples = Vec::new();
    for finding in findings {
        let row = typed_finding_row(finding)?;
        let rule = if row.classification == "no_static_path" && row.related > 0 {
            Some(format!(
                "R2 {} no_static_path with {} related tests",
                row.id, row.related
            ))
        } else if row.related == 0 && row.related_tests_were_found {
            Some(format!(
                "R3 {} says related tests were found but lists 0",
                row.id
            ))
        } else {
            None
        };
        if let Some(rule) = rule {
            count += 1;
            if examples.len() < 3 {
                examples.push(rule);
            }
        }
    }
    Ok((count, examples))
}

/// Producer fields R2/R3 actually read. Missing `id` / `classification` /
/// `related_tests_total` defaults used to score a clean zero; `evidence`
/// is required only when R3 can apply (`related_tests_total == 0`).
fn typed_finding_row(finding: &Value) -> Result<TypedFindingRow<'_>, String> {
    let Some(object) = finding.as_object() else {
        return Err("findings row is not an object".to_string());
    };
    let Some(id) = object.get("id").and_then(Value::as_str) else {
        return Err("findings row is missing a string id".to_string());
    };
    let Some(classification) = object.get("classification").and_then(Value::as_str) else {
        return Err("findings row is missing a string classification".to_string());
    };
    let Some(related) = object.get("related_tests_total").and_then(Value::as_u64) else {
        return Err("findings row is missing a numeric related_tests_total".to_string());
    };
    let related_tests_were_found = if related == 0 {
        let Some(Value::Array(items)) = object.get("evidence") else {
            return Err("findings row is missing an evidence array required for R3".to_string());
        };
        items
            .iter()
            .filter_map(Value::as_str)
            .any(|line| line.starts_with("Related tests were found"))
    } else {
        false
    };
    Ok(TypedFindingRow {
        id,
        classification,
        related,
        related_tests_were_found,
    })
}

struct TypedFindingRow<'a> {
    id: &'a str,
    classification: &'a str,
    related: u64,
    related_tests_were_found: bool,
}

pub(crate) fn findings_rendering_truncated(check: &Value) -> bool {
    check["run_limitations"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|limitation| {
            limitation["run_status"].as_str() == Some(FINDINGS_BOUND_STATUS)
                || limitation["category"].as_str() == Some(FINDINGS_BOUND_STATUS)
        })
}

fn field_matches(field: &str, actual: &str, expected: &str) -> bool {
    if field == "root" {
        encode_expected_root(expected) == plain_root_text(actual)
    } else {
        actual == expected
    }
}

fn unify_root_separators(value: &str) -> String {
    value.replace('\\', "/")
}

/// Reduce a root to the plain form the producer writes: `/` separators and
/// no Windows verbatim prefix. The harness root comes from
/// `fs::canonicalize`, which yields `\\?\H:\...` / `\\?\UNC\server\...`
/// on Windows, while the producer reports the plain drive / UNC forms;
/// without this reduction every Windows warm sample is rejected.
fn plain_root_text(value: &str) -> String {
    let unified = unify_root_separators(value);
    if !cfg!(windows) {
        return unified;
    }
    if let Some(rest) = unified.strip_prefix("//?/") {
        let bytes = rest.as_bytes();
        if bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':') {
            return rest.to_string();
        }
        if rest
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("UNC/"))
            && let Some(tail) = rest.get(4..).filter(|tail| !tail.is_empty())
        {
            return format!("//{tail}");
        }
    }
    unified
}

/// Encode a checkout root the way the producer writes it: plain `/`
/// separators and `%` → `%25`. Applied only to the expected harness root.
/// Not a copy of private `stable_path_text` (no invalid-byte codec).
fn encode_expected_root(value: &str) -> String {
    plain_root_text(value).replace('%', "%25")
}

/// Complete kinds may disclose only `eol_only_churn`,
/// `verification_only_change`, `requested_scope_excluded`,
/// `evidence_only_change` and `deleted_source_files`. A missing, non-array,
/// or kind-less `limitations` value is not an empty allowlist (#7276).
fn complete_kind_has_incomplete_limitation(
    outcome: &serde_json::Map<String, Value>,
) -> Option<&'static str> {
    let Some(Value::Array(items)) = outcome.get("limitations") else {
        return Some("complete analysis requires a typed limitations array");
    };
    for limitation in items {
        match limitation.get("kind").and_then(Value::as_str) {
            Some(kind) if COMPLETE_KIND_ALLOWED_LIMITATIONS.contains(&kind) => {}
            Some(_) => {
                return Some("complete analysis cannot carry incomplete-analysis limitations");
            }
            None => {
                return Some("complete analysis limitations must each have a string kind");
            }
        }
    }
    None
}

fn finding_count(
    envelope: &serde_json::Map<String, Value>,
    outcome: &serde_json::Map<String, Value>,
) -> Option<u64> {
    outcome_finding_count(outcome)
        .or_else(|| summary_finding_count(envelope))
        .or_else(|| {
            envelope
                .get("findings")
                .and_then(Value::as_array)
                .map(|findings| findings.len() as u64)
        })
}

fn outcome_finding_count(outcome: &serde_json::Map<String, Value>) -> Option<u64> {
    outcome
        .get("counts")
        .and_then(Value::as_object)
        .and_then(|counts| counts.get("finding_count"))
        .and_then(Value::as_u64)
}

fn summary_finding_count(envelope: &serde_json::Map<String, Value>) -> Option<u64> {
    envelope
        .get("summary")
        .and_then(Value::as_object)
        .and_then(|summary| summary.get("findings"))
        .and_then(Value::as_u64)
}

const OUTCOME_COUNT_FIELDS: [&str; 5] = [
    "changed_file_count",
    "changed_line_count",
    "candidate_line_count",
    "probe_count",
    "finding_count",
];

fn require_outcome_counts(
    outcome: &serde_json::Map<String, Value>,
) -> Result<&serde_json::Map<String, Value>, &'static str> {
    let Some(counts) = outcome.get("counts").and_then(Value::as_object) else {
        return Err("missing analysis outcome counts object");
    };
    if OUTCOME_COUNT_FIELDS
        .iter()
        .any(|field| counts.get(*field).and_then(Value::as_u64).is_none())
    {
        return Err("analysis outcome counts are missing or not unsigned integers");
    }
    Ok(counts)
}

fn count_field(counts: &serde_json::Map<String, Value>, name: &str) -> u64 {
    counts.get(name).and_then(Value::as_u64).unwrap_or(0)
}

/// Local copy of the producer `validate_outcome` per-kind count
/// invariants. Missing or contradictory counts cannot improve a
/// complete-work baseline.
fn complete_kind_counts_contradict(
    kind: &str,
    counts: &serde_json::Map<String, Value>,
    declared_findings: Option<u64>,
) -> Option<&'static str> {
    let finding = declared_findings.unwrap_or_else(|| count_field(counts, "finding_count"));
    let changed_file = count_field(counts, "changed_file_count");
    let changed_line = count_field(counts, "changed_line_count");
    let candidate = count_field(counts, "candidate_line_count");
    let probe = count_field(counts, "probe_count");
    match kind {
        "no_scope" => {
            if finding != 0
                || changed_file != 0
                || changed_line != 0
                || candidate != 0
                || probe != 0
            {
                Some("no_scope requires every count to be zero")
            } else {
                None
            }
        }
        "no_changed_lines" => {
            if finding != 0 || changed_line != 0 || candidate != 0 || probe != 0 {
                Some(
                    "no_changed_lines requires zero changed-line, candidate, probe, and finding counts",
                )
            } else {
                None
            }
        }
        "no_behavioral_candidates" => {
            if changed_line == 0 || candidate != 0 || probe != 0 || finding != 0 {
                Some(
                    "no_behavioral_candidates requires changed lines and zero candidate, probe, and finding counts",
                )
            } else {
                None
            }
        }
        "complete_no_findings" => {
            if finding != 0 {
                Some("complete_no_findings requires finding_count = 0")
            } else if candidate == 0 && probe == 0 {
                Some("complete_no_findings requires a behavioral candidate or probe subject")
            } else {
                None
            }
        }
        "complete_with_findings" => {
            if finding == 0 {
                Some("complete_with_findings requires a findings count")
            } else {
                None
            }
        }
        _ => None,
    }
}

fn declared_finding_counts_disagree(
    envelope: &serde_json::Map<String, Value>,
    outcome: &serde_json::Map<String, Value>,
    truncated: bool,
) -> Option<&'static str> {
    let outcome_count = outcome_finding_count(outcome);
    let summary_count = summary_finding_count(envelope);
    if outcome_count.is_some() && summary_count.is_some() && outcome_count != summary_count {
        return Some("declared finding counts disagree");
    }
    if truncated {
        return None;
    }
    let rows = envelope
        .get("findings")
        .and_then(Value::as_array)
        .map(|findings| findings.len() as u64);
    let declared = outcome_count.or(summary_count);
    if declared.is_some() && rows.is_some() && declared != rows {
        Some("findings count does not match the findings array")
    } else {
        None
    }
}

fn rejected(reason: &str) -> CheckAdmission {
    CheckAdmission::Rejected {
        reason: reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn subject() -> CheckSubject {
        CheckSubject {
            root: "/tmp/corpus-a".to_string(),
            mode: "draft".to_string(),
            base: "HEAD~1".to_string(),
            head: Some("abc123".to_string()),
            expected_partial: None,
        }
    }

    fn complete_outcome(kind: &str, finding_count: u64) -> Value {
        let (changed_file, changed_line, candidate, probe) = match kind {
            "no_scope" => (0, 0, 0, 0),
            "no_changed_lines" => (1, 0, 0, 0),
            "no_behavioral_candidates" => (1, 1, 0, 0),
            "complete_no_findings" => (1, 1, 1, 1),
            _ => (1, 1, 0, 0),
        };
        json!({
            "schema_version": OUTCOME_SCHEMA_VERSION,
            "kind": kind,
            "identity": {
                "repository_identity": null,
                "root_identity": null,
                "config_identity": null,
                "base_revision": "HEAD~1",
                "input_identity": null,
                "snapshot_identity": null,
                "git_candidate_subject": null
            },
            "counts": {
                "changed_file_count": changed_file,
                "changed_line_count": changed_line,
                "candidate_line_count": candidate,
                "probe_count": probe,
                "finding_count": finding_count
            },
            "limitations": [],
            "claim_boundary": OUTCOME_CLAIM_BOUNDARY
        })
    }

    fn complete_document(kind: &str, findings: Vec<Value>) -> Value {
        let finding_count = findings.len() as u64;
        json!({
            "schema_version": CHECK_SCHEMA_VERSION,
            "tool": PRODUCER_TOOL,
            "mode": "draft",
            "root": "/tmp/corpus-a",
            "base": "HEAD~1",
            "head": { "source": "commit", "commit": "abc123" },
            "summary": { "findings": finding_count },
            "findings": findings,
            "analysis_outcome": {
                "analysis_complete": true,
                "outcome": complete_outcome(kind, finding_count)
            }
        })
    }

    fn one_finding() -> Value {
        json!({
            "id": "p1",
            "classification": "weakly_exposed",
            "related_tests_total": 1,
            "evidence": []
        })
    }

    fn document_without(mut doc: Value, field: &str) -> Result<Value, String> {
        let object = doc
            .as_object_mut()
            .ok_or_else(|| format!("fixture for removing `{field}` is not an object"))?;
        object.remove(field);
        Ok(doc)
    }

    #[cfg(windows)]
    #[test]
    fn verbatim_harness_root_admits_plain_producer_root() -> Result<(), String> {
        let drive = ["H:", "corpus%25-a"].join(r"\");
        let unc = ["server", "share", "corpus%25-a"].join(r"\");
        for (root, producer) in [
            (format!(r"\\?\{drive}"), drive.replace('\\', "/")),
            (
                format!(r"\\?\UNC\{unc}"),
                format!("//{}", unc.replace('\\', "/")),
            ),
            (
                format!(r"\\?\unc\{unc}"),
                format!("//{}", unc.replace('\\', "/")),
            ),
        ] {
            let mut expected = subject();
            expected.root = root;
            let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
            *doc.get_mut("root").ok_or("fixture root missing")? =
                json!(producer.replace('%', "%25"));
            if !admit_check_sample(false, true, &doc.to_string(), &expected).is_complete() {
                return Err(format!(
                    "plain producer root did not admit against {}",
                    expected.root
                ));
            }
            *doc.get_mut("root").ok_or("fixture root missing")? =
                json!(["H:", "elsewhere"].join("/"));
            if admit_check_sample(false, true, &doc.to_string(), &expected).is_complete() {
                return Err("different producer root admitted".to_string());
            }
        }
        Ok(())
    }

    #[test]
    fn root_normalization_preserves_unrecognized_prefixes() -> Result<(), String> {
        for root in ["//?/device/corpus", "//?/UNC/", "//?/💻/corpus"] {
            if plain_root_text(root) != root {
                return Err(format!("unrecognized root prefix changed: {root}"));
            }
        }
        if !cfg!(windows) {
            let root = "//?/H:/corpus";
            if plain_root_text(root) != root {
                return Err("Windows-looking root changed on a non-Windows host".to_string());
            }
        }
        Ok(())
    }

    #[test]
    fn empty_and_null_json_are_not_complete_work() {
        let subject = subject();
        for stdout in ["{}", "null", "[]", "1", "\"ok\"", ""] {
            assert!(
                permissive_json_exit_zero(false, true, stdout) || stdout.is_empty(),
                "{stdout:?} should show the old predicate's hole when it parses"
            );
            assert!(
                !admit_check_sample(false, true, stdout, &subject).is_complete(),
                "{stdout:?} must not be a successful sample"
            );
        }
        assert!(permissive_json_exit_zero(false, true, "{}"));
        assert!(permissive_json_exit_zero(false, true, "null"));
        assert!(!permissive_json_exit_zero(false, true, ""));
    }

    #[test]
    fn missing_envelope_fields_are_rejected() -> Result<(), String> {
        let subject = subject();
        let doc = document_without(
            complete_document("complete_with_findings", vec![one_finding()]),
            "analysis_outcome",
        )?;
        assert!(!admit_check_document(&doc, &subject).is_complete());
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["summary"] = json!(null);
        assert!(!admit_check_document(&doc, &subject).is_complete());
        let doc = document_without(
            complete_document("complete_with_findings", vec![one_finding()]),
            "findings",
        )?;
        assert!(!admit_check_document(&doc, &subject).is_complete());
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["tool"] = json!("other");
        assert!(!admit_check_document(&doc, &subject).is_complete());
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["schema_version"] = json!("9.9");
        assert!(!admit_check_document(&doc, &subject).is_complete());
        Ok(())
    }

    #[test]
    fn incomplete_and_contradictory_outcomes_are_rejected() -> Result<(), String> {
        let subject = subject();
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["analysis_outcome"]["analysis_complete"] = json!(false);
        doc["analysis_outcome"]["outcome"]["kind"] = json!("partial_with_limitations");
        assert!(!admit_check_document(&doc, &subject).is_complete());
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["analysis_outcome"]["analysis_complete"] = json!(true);
        doc["analysis_outcome"]["outcome"]["kind"] = json!("partial_with_limitations");
        let admission = admit_check_document(&doc, &subject);
        assert!(
            matches!(
                &admission,
                CheckAdmission::Rejected { reason }
                    if reason.contains("does not match typed outcome kind")
            ),
            "expected contradictory completeness reject, got {admission:?}"
        );
        for kind in ["unsupported_input", "analysis_failed"] {
            let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
            doc["analysis_outcome"]["analysis_complete"] = json!(false);
            doc["analysis_outcome"]["outcome"]["kind"] = json!(kind);
            assert!(
                !admit_check_document(&doc, &subject).is_complete(),
                "{kind} must not improve the baseline"
            );
        }
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["analysis_outcome"]["analysis_complete"] = json!("yes");
        assert!(!admit_check_document(&doc, &subject).is_complete());
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["analysis_outcome"]["outcome"]["limitations"] = json!([{
            "kind": "producer_failure",
            "producer_stage": "analysis_pipeline"
        }]);
        assert!(
            !admit_check_document(&doc, &subject).is_complete(),
            "complete kind with producer_failure must not improve the baseline"
        );
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["analysis_outcome"]["outcome"]["limitations"] = json!([{
            "kind": "eol_only_churn",
            "producer_stage": "diff_parse"
        }]);
        assert!(
            admit_check_document(&doc, &subject).is_complete(),
            "eol_only_churn is a complete-analysis disclosure"
        );
        let mut doc = complete_document("complete_no_findings", Vec::new());
        doc["analysis_outcome"]["outcome"]["counts"]["finding_count"] = json!(1);
        assert!(
            !admit_check_document(&doc, &subject).is_complete(),
            "complete_no_findings with finding_count=1 must not improve the baseline"
        );
        let mut doc = complete_document("no_scope", Vec::new());
        doc["analysis_outcome"]["outcome"]["counts"]["changed_file_count"] = json!(1);
        assert!(
            !admit_check_document(&doc, &subject).is_complete(),
            "no_scope with a nonzero count must not improve the baseline"
        );
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["summary"]["findings"] = json!(2);
        assert!(
            !admit_check_document(&doc, &subject).is_complete(),
            "disagreeing declared finding counts must not improve the baseline"
        );
        let empty = complete_document("complete_no_findings", Vec::new());
        assert!(
            admit_check_document(&empty, &subject).is_complete(),
            "valid complete_no_findings must still admit"
        );
        let no_scope = complete_document("no_scope", Vec::new());
        assert!(
            admit_check_document(&no_scope, &subject).is_complete(),
            "valid no_scope must still admit"
        );
        let mut doc = complete_document("no_scope", Vec::new());
        let Some(outcome) = doc["analysis_outcome"]["outcome"].as_object_mut() else {
            return Err("outcome fixture is not an object".to_string());
        };
        outcome.remove("counts");
        assert!(
            !admit_check_document(&doc, &subject).is_complete(),
            "missing counts must not invent a complete no_scope"
        );
        let mut doc = complete_document("no_scope", Vec::new());
        doc["analysis_outcome"]["outcome"]["counts"] = json!(null);
        assert!(
            !admit_check_document(&doc, &subject).is_complete(),
            "null counts must not invent a complete no_scope"
        );
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        let Some(counts) = doc["analysis_outcome"]["outcome"]["counts"].as_object_mut() else {
            return Err("counts fixture is not an object".to_string());
        };
        counts.remove("finding_count");
        assert!(
            !admit_check_document(&doc, &subject).is_complete(),
            "a missing finding_count field must not improve the baseline"
        );
        let mut doc = complete_document("complete_no_findings", Vec::new());
        doc["analysis_outcome"]["outcome"]["counts"]["probe_count"] = json!("1");
        assert!(
            !admit_check_document(&doc, &subject).is_complete(),
            "a non-numeric count field must not improve the baseline"
        );
        Ok(())
    }

    /// Pre-#7276 flatten: a missing or non-array `limitations` value, and
    /// entries without a string `kind`, were treated as "no incomplete
    /// limitations." Kept so restoring that hole fails this discriminator.
    fn permissive_complete_kind_limitation_flatten(
        outcome: &serde_json::Map<String, Value>,
    ) -> bool {
        outcome
            .get("limitations")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|limitation| {
                matches!(
                    limitation.get("kind").and_then(Value::as_str),
                    Some(kind) if !COMPLETE_KIND_ALLOWED_LIMITATIONS.contains(&kind)
                )
            })
    }

    fn outcome_object(doc: &Value) -> Result<&serde_json::Map<String, Value>, String> {
        doc["analysis_outcome"]["outcome"]
            .as_object()
            .ok_or_else(|| "outcome fixture is not an object".to_string())
    }

    fn rejected_reason(doc: &Value, subject: &CheckSubject) -> Result<String, String> {
        match admit_check_document(doc, subject) {
            CheckAdmission::Rejected { reason } => Ok(reason),
            other => Err(format!("expected rejection, got {other:?}")),
        }
    }

    #[test]
    fn omitted_object_and_kindless_limitations_cannot_admit_as_complete() -> Result<(), String> {
        let subject = subject();
        let empty = complete_document("complete_with_findings", vec![one_finding()]);
        assert!(
            admit_check_document(&empty, &subject).is_complete(),
            "empty limitations: [] on an otherwise valid complete kind must still admit"
        );

        let mut omitted = complete_document("complete_with_findings", vec![one_finding()]);
        let Some(outcome) = omitted["analysis_outcome"]["outcome"].as_object_mut() else {
            return Err("outcome fixture is not an object".to_string());
        };
        outcome.remove("limitations");
        assert!(
            !permissive_complete_kind_limitation_flatten(outcome_object(&omitted)?),
            "old flatten treated omitted limitations as an empty allowlist"
        );
        let reason = rejected_reason(&omitted, &subject)?;
        assert!(
            reason.contains("typed limitations array"),
            "omitted limitations must name the missing array, got {reason:?}"
        );

        let mut object = complete_document("complete_with_findings", vec![one_finding()]);
        object["analysis_outcome"]["outcome"]["limitations"] = json!({"kind": "eol_only_churn"});
        assert!(
            !permissive_complete_kind_limitation_flatten(outcome_object(&object)?),
            "old flatten treated an object-valued limitations field as empty"
        );
        let reason = rejected_reason(&object, &subject)?;
        assert!(
            reason.contains("typed limitations array"),
            "object-valued limitations must name the missing array, got {reason:?}"
        );

        let mut kindless = complete_document("complete_with_findings", vec![one_finding()]);
        kindless["analysis_outcome"]["outcome"]["limitations"] = json!([{}]);
        assert!(
            !permissive_complete_kind_limitation_flatten(outcome_object(&kindless)?),
            "old flatten ignored entries without a string kind"
        );
        let reason = rejected_reason(&kindless, &subject)?;
        assert!(
            reason.contains("string kind"),
            "kind-less array entry must name the missing kind, got {reason:?}"
        );

        let mut numeric_kind = complete_document("complete_with_findings", vec![one_finding()]);
        numeric_kind["analysis_outcome"]["outcome"]["limitations"] = json!([{ "kind": 1 }]);
        let reason = rejected_reason(&numeric_kind, &subject)?;
        assert!(
            reason.contains("string kind"),
            "non-string kind must not admit, got {reason:?}"
        );

        let mut mixed = complete_document("complete_with_findings", vec![one_finding()]);
        mixed["analysis_outcome"]["outcome"]["limitations"] = json!([
            { "kind": "eol_only_churn", "producer_stage": "diff_parse" },
            {}
        ]);
        let reason = rejected_reason(&mixed, &subject)?;
        assert!(
            reason.contains("string kind"),
            "a kind-less entry beside eol_only_churn must not admit, got {reason:?}"
        );

        let mut producer_failure = complete_document("complete_with_findings", vec![one_finding()]);
        producer_failure["analysis_outcome"]["outcome"]["limitations"] = json!([{
            "kind": "producer_failure",
            "producer_stage": "analysis_pipeline"
        }]);
        assert!(
            permissive_complete_kind_limitation_flatten(outcome_object(&producer_failure)?),
            "producer_failure was already an incomplete-analysis limitation"
        );
        let reason = rejected_reason(&producer_failure, &subject)?;
        assert!(
            reason.contains("incomplete-analysis limitations"),
            "producer_failure must still use the allowlist reject, got {reason:?}"
        );

        let mut eol = complete_document("complete_with_findings", vec![one_finding()]);
        eol["analysis_outcome"]["outcome"]["limitations"] = json!([{
            "kind": "eol_only_churn",
            "producer_stage": "diff_parse"
        }]);
        assert!(
            admit_check_document(&eol, &subject).is_complete(),
            "eol_only_churn is still a complete-analysis disclosure"
        );
        Ok(())
    }

    #[test]
    fn wrong_subject_is_rejected() {
        let subject = subject();
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["root"] = json!("/tmp/corpus-b");
        assert!(!admit_check_document(&doc, &subject).is_complete());
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["mode"] = json!("ready");
        assert!(!admit_check_document(&doc, &subject).is_complete());
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["base"] = json!("main");
        assert!(!admit_check_document(&doc, &subject).is_complete());
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["head"]["commit"] = json!("fff999");
        assert!(!admit_check_document(&doc, &subject).is_complete());
        let mut windows_subject = subject.clone();
        windows_subject.root = r"tmp\corpus-a".to_string();
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["root"] = json!("tmp/corpus-a");
        assert!(
            admit_check_document(&doc, &windows_subject).is_complete(),
            "Windows checkout spelling must match producer slashes"
        );
        let mut percent_subject = subject.clone();
        percent_subject.root = "/tmp/corpus%a".to_string();
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["root"] = json!("/tmp/corpus%25a");
        assert!(
            admit_check_document(&doc, &percent_subject).is_complete(),
            "producer %25 escape must match a literal % checkout"
        );
        let mut percent25_subject = subject.clone();
        percent25_subject.root = "/tmp/corpus%25a".to_string();
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["root"] = json!("/tmp/corpus%2525a");
        assert!(
            admit_check_document(&doc, &percent25_subject).is_complete(),
            "producer %2525 encoding must match a checkout whose name contains literal %25"
        );
        let mut percent25_wrong_root = percent25_subject.clone();
        percent25_wrong_root.root = "/tmp/corpus%25b".to_string();
        assert!(
            !admit_check_document(&doc, &percent25_wrong_root).is_complete(),
            "a genuinely different %25-bearing root must still reject"
        );
    }

    #[test]
    fn unknown_head_is_preserved() -> Result<(), String> {
        let mut subject = subject();
        subject.head = None;
        let doc = document_without(
            complete_document("complete_with_findings", vec![one_finding()]),
            "head",
        )?;
        assert!(admit_check_document(&doc, &subject).is_complete());
        Ok(())
    }

    #[test]
    fn valid_complete_output_is_admitted() {
        let subject = subject();
        let with_findings = complete_document("complete_with_findings", vec![one_finding()]);
        let admission = admit_check_document(&with_findings, &subject);
        assert!(
            matches!(
                &admission,
                CheckAdmission::Complete {
                    findings: 1,
                    rendering_truncated: false,
                    kind,
                } if kind == "complete_with_findings"
            ),
            "expected complete admission, got {admission:?}"
        );
        let empty = complete_document("complete_no_findings", Vec::new());
        assert!(admit_check_document(&empty, &subject).is_complete());
        let no_behavior = complete_document("no_behavioral_candidates", Vec::new());
        assert!(admit_check_document(&no_behavior, &subject).is_complete());
    }

    #[test]
    fn rendering_truncation_is_not_incomplete_analysis() {
        let subject = subject();
        let mut doc = complete_document("complete_with_findings", vec![one_finding()]);
        doc["run_limitations"] = json!([{
            "category": FINDINGS_BOUND_STATUS,
            "run_status": FINDINGS_BOUND_STATUS,
            "downstream_consumable": false
        }]);
        let admission = admit_check_document(&doc, &subject);
        assert!(
            matches!(
                admission,
                CheckAdmission::Complete {
                    rendering_truncated: true,
                    ..
                }
            ),
            "truncated complete analysis must stay complete: {admission:?}"
        );
        assert!(scan_check_contradictions(&doc).is_err_and(|err| err.contains("rendering prefix")));
    }

    #[test]
    fn missing_findings_cannot_yield_a_clean_zero() {
        assert!(
            scan_check_contradictions(&json!({}))
                .is_err_and(|err| err.contains("missing a findings array"))
        );
        assert!(
            scan_check_contradictions(&json!({"findings": null}))
                .is_err_and(|err| err.contains("missing a findings array"))
        );
        let ok = json!({"findings": [
            {"id": "p1", "classification": "no_static_path", "related_tests_total": 2, "evidence": []}
        ]});
        assert_eq!(
            scan_check_contradictions(&ok).map(|(count, _)| count),
            Ok(1)
        );
    }

    /// Pre-#7277 flatten: missing `id` → `"?"`, missing
    /// `related_tests_total` → `0`, missing/non-array `evidence` → empty.
    /// A count-consistent `{}` row therefore scored a clean zero.
    fn permissive_finding_row_defaults_to_clean_zero(finding: &Value) -> bool {
        let related = finding["related_tests_total"].as_u64().unwrap_or(0);
        let is_r2 = finding["classification"].as_str() == Some("no_static_path") && related > 0;
        let is_r3 = related == 0
            && finding["evidence"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|line| line.starts_with("Related tests were found"));
        !is_r2 && !is_r3
    }

    fn well_typed_finding(
        id: &str,
        classification: &str,
        related: u64,
        evidence: &[&str],
    ) -> Value {
        json!({
            "id": id,
            "classification": classification,
            "related_tests_total": related,
            "evidence": evidence,
        })
    }

    fn scan_count(check: &Value) -> Result<usize, String> {
        scan_check_contradictions(check).map(|(count, _)| count)
    }

    fn scan_err(check: &Value) -> Result<String, String> {
        match scan_check_contradictions(check) {
            Err(reason) => Ok(reason),
            Ok(found) => Err(format!("expected scan Err, got Ok({found:?})")),
        }
    }

    #[test]
    fn malformed_finding_rows_cannot_yield_a_clean_zero() -> Result<(), String> {
        let subject = subject();
        assert_eq!(scan_count(&json!({"findings": []}))?, 0);

        let clean = json!({"findings": [
            well_typed_finding("p1", "weakly_exposed", 1, &[])
        ]});
        assert_eq!(scan_count(&clean)?, 0);

        let zero_related = json!({"findings": [
            well_typed_finding("p1", "weakly_exposed", 0, &[])
        ]});
        assert_eq!(scan_count(&zero_related)?, 0);

        let r2_without_evidence = json!({"findings": [{
            "id": "p1",
            "classification": "no_static_path",
            "related_tests_total": 2
        }]});
        assert_eq!(
            scan_count(&r2_without_evidence)?,
            1,
            "R3 cannot apply when related_tests_total > 0; evidence stays optional"
        );

        let r2 = json!({"findings": [
            well_typed_finding("p1", "no_static_path", 2, &[])
        ]});
        let (count, examples) = scan_check_contradictions(&r2)?;
        assert_eq!(count, 1);
        assert!(
            examples.iter().any(|line| line.starts_with("R2 p1")),
            "{examples:?}"
        );

        let r3 = json!({"findings": [well_typed_finding(
            "p2",
            "static_unknown",
            0,
            &["Related tests were found, but no assertion appears to observe the changed value"],
        )]});
        let (count, examples) = scan_check_contradictions(&r3)?;
        assert_eq!(count, 1);
        assert!(
            examples.iter().any(|line| line.starts_with("R3 p2")),
            "{examples:?}"
        );

        let empty_row = json!({"findings": [{}]});
        assert!(
            permissive_finding_row_defaults_to_clean_zero(&empty_row["findings"][0]),
            "old flatten treated {{}} as a clean zero"
        );
        assert!(
            scan_err(&empty_row)?.contains("string id"),
            "empty row fails first on the missing string id"
        );
        assert!(
            admit_check_document(
                &complete_document("complete_with_findings", vec![json!({})]),
                &subject
            )
            .is_complete(),
            "admission of a count-consistent complete document stays separate from trust scan"
        );

        let missing_id = json!({"findings": [{
            "classification": "weakly_exposed",
            "related_tests_total": 0,
            "evidence": []
        }]});
        assert!(permissive_finding_row_defaults_to_clean_zero(
            &missing_id["findings"][0]
        ));
        assert!(scan_err(&missing_id)?.contains("string id"));

        let numeric_id = json!({"findings": [{
            "id": 1,
            "classification": "weakly_exposed",
            "related_tests_total": 0,
            "evidence": []
        }]});
        assert!(scan_err(&numeric_id)?.contains("string id"));

        let missing_classification = json!({"findings": [{
            "id": "p1",
            "related_tests_total": 0,
            "evidence": []
        }]});
        assert!(permissive_finding_row_defaults_to_clean_zero(
            &missing_classification["findings"][0]
        ));
        assert!(scan_err(&missing_classification)?.contains("string classification"));

        let mistyped_related = json!({"findings": [{
            "id": "p1",
            "classification": "weakly_exposed",
            "related_tests_total": "0",
            "evidence": []
        }]});
        assert!(permissive_finding_row_defaults_to_clean_zero(
            &mistyped_related["findings"][0]
        ));
        assert!(scan_err(&mistyped_related)?.contains("numeric related_tests_total"));

        let missing_evidence = json!({"findings": [{
            "id": "p1",
            "classification": "weakly_exposed",
            "related_tests_total": 0
        }]});
        assert!(permissive_finding_row_defaults_to_clean_zero(
            &missing_evidence["findings"][0]
        ));
        assert!(scan_err(&missing_evidence)?.contains("evidence array"));

        let object_evidence = json!({"findings": [{
            "id": "p1",
            "classification": "weakly_exposed",
            "related_tests_total": 0,
            "evidence": {"reach": "no"}
        }]});
        assert!(permissive_finding_row_defaults_to_clean_zero(
            &object_evidence["findings"][0]
        ));
        assert!(scan_err(&object_evidence)?.contains("evidence array"));

        let mixed = json!({"findings": [
            well_typed_finding("p1", "weakly_exposed", 1, &[]),
            json!({})
        ]});
        assert!(
            scan_err(&mixed)?.contains("string id"),
            "one malformed row fails the whole scan"
        );

        let not_object = json!({"findings": ["not-a-row"]});
        assert!(scan_err(&not_object)?.contains("not an object"));

        assert!(
            scan_check_contradictions(&json!({}))
                .is_err_and(|err| err.contains("missing a findings array"))
        );
        let mut truncated = complete_document("complete_with_findings", vec![one_finding()]);
        truncated["run_limitations"] = json!([{
            "category": FINDINGS_BOUND_STATUS,
            "run_status": FINDINGS_BOUND_STATUS
        }]);
        assert!(
            scan_check_contradictions(&truncated)
                .is_err_and(|err| err.contains("rendering prefix"))
        );
        Ok(())
    }

    const TS_LIMIT: &str = "typescript_workspace_discovery_truncated";

    fn expecting_partial() -> CheckSubject {
        CheckSubject {
            expected_partial: Some(TS_LIMIT.to_string()),
            ..subject()
        }
    }

    /// A partial outcome whose findings carry `limit` as their static limit
    /// and whose typed limitations include the walk-cap cause, the shape the
    /// pinned `typescript-compiler` diff produces.
    fn partial_document(limit: Option<&str>) -> Value {
        let mut finding = json!({
            "id": "p1",
            "classification": "static_unknown",
            "related_tests_total": 0,
            "evidence": []
        });
        if let Some(limit) = limit {
            finding["static_limit_kind"] = json!(limit);
        }
        let mut doc = complete_document("complete_with_findings", vec![finding]);
        doc["analysis_outcome"]["analysis_complete"] = json!(false);
        doc["analysis_outcome"]["outcome"]["kind"] = json!("partial_with_limitations");
        doc["analysis_outcome"]["outcome"]["limitations"] =
            json!([{ "kind": "diff_scope_oversized" }]);
        doc
    }

    #[test]
    fn an_expected_partial_outcome_is_admitted_but_never_complete() {
        let doc = partial_document(Some(TS_LIMIT));
        let admission = admit_check_document(&doc, &expecting_partial());
        assert!(admission.is_admitted(), "{admission:?}");
        assert!(
            !admission.is_complete(),
            "a partial analysis must stay out of the contradiction scan"
        );
        assert_eq!(admission.findings(), Some(1));
        assert!(
            admission.reason().contains(TS_LIMIT),
            "{}",
            admission.reason()
        );
        assert!(admission.reason().contains("not a complete analysis"));
        // The same document is rejected by a row that expects a complete
        // analysis, so the declaration is what admits it.
        assert!(!admit_check_document(&doc, &subject()).is_admitted());
    }

    #[test]
    fn an_expected_partial_row_rejects_everything_else() {
        let subject = expecting_partial();
        let wrong_limit =
            admit_check_document(&partial_document(Some("dynamic_dispatch")), &subject);
        assert!(
            wrong_limit
                .reason()
                .contains("no finding with static limit")
        );
        let no_limit = admit_check_document(&partial_document(None), &subject);
        assert!(no_limit.reason().contains("no finding with static limit"));
        let complete = complete_document("complete_with_findings", vec![one_finding()]);
        let admission = admit_check_document(&complete, &subject);
        assert!(!admission.is_admitted());
        assert!(
            admission.reason().contains("expected a partial outcome"),
            "{admission:?}"
        );
        let failed = {
            let mut doc = partial_document(Some(TS_LIMIT));
            doc["analysis_outcome"]["outcome"]["kind"] = json!("analysis_failed");
            admit_check_document(&doc, &subject)
        };
        assert!(!failed.is_admitted());
        // Identity checks still apply before the expected-partial path.
        let mut other_root = partial_document(Some(TS_LIMIT));
        other_root["root"] = json!("/tmp/elsewhere");
        assert!(!admit_check_document(&other_root, &subject).is_admitted());
    }

    #[test]
    fn the_named_limit_must_be_why_the_analysis_is_partial() {
        let subject = expecting_partial();
        // Another cause of partiality plus a finding that merely carries the
        // static limit is not the declared refusal.
        let mut other_cause = partial_document(Some(TS_LIMIT));
        other_cause["analysis_outcome"]["outcome"]["limitations"] =
            json!([{ "kind": "language_scope_unsupported" }]);
        let admission = admit_check_document(&other_cause, &subject);
        assert!(!admission.is_admitted());
        assert!(
            admission.reason().contains("diff_scope_oversized"),
            "{admission:?}"
        );
        // The declared cause plus a further limitation is a degraded run.
        let mut extra_cause = partial_document(Some(TS_LIMIT));
        extra_cause["analysis_outcome"]["outcome"]["limitations"] = json!([
            { "kind": "diff_scope_oversized" },
            { "kind": "language_scope_unsupported" }
        ]);
        let admission = admit_check_document(&extra_cause, &subject);
        assert!(!admission.is_admitted(), "{admission:?}");
        assert!(
            admission.reason().contains("language_scope_unsupported"),
            "{admission:?}"
        );
        let mut no_limitations = partial_document(Some(TS_LIMIT));
        no_limitations["analysis_outcome"]["outcome"]["limitations"] = json!([]);
        assert!(!admit_check_document(&no_limitations, &subject).is_admitted());
        let unknown = CheckSubject {
            expected_partial: Some("made_up_limit".to_string()),
            ..self::subject()
        };
        let admission = admit_check_document(&partial_document(Some("made_up_limit")), &unknown);
        assert!(
            admission.reason().contains("no typed cause"),
            "{admission:?}"
        );
    }

    /// The pinned `typescript-compiler` diff no longer reaches the walk cap:
    /// it is partial because of typed `language_scope_unsupported`
    /// limitations (skipped generated baseline, unindexed test shapes, a
    /// parse error) and no finding carries a static limit (#12052).
    #[test]
    fn a_typed_limitation_kind_can_be_the_expected_partial() {
        let kind = "language_scope_unsupported";
        let subject = CheckSubject {
            expected_partial: Some(kind.to_string()),
            ..self::subject()
        };
        let mut doc = partial_document(None);
        doc["analysis_outcome"]["outcome"]["limitations"] = json!([
            { "kind": kind },
            { "kind": kind },
            { "kind": kind }
        ]);
        let admission = admit_check_document(&doc, &subject);
        assert!(admission.is_admitted(), "{admission:?}");
        assert!(!admission.is_complete(), "{admission:?}");
        // A different limitation beside it is a degraded run.
        let mut extra = doc.clone();
        extra["analysis_outcome"]["outcome"]["limitations"] =
            json!([{ "kind": kind }, { "kind": "diff_scope_oversized" }]);
        let admission = admit_check_document(&extra, &subject);
        assert!(!admission.is_admitted(), "{admission:?}");
        assert!(
            admission.reason().contains("diff_scope_oversized"),
            "{admission:?}"
        );
        // Only that kind of limitation is missing: not the expected partial.
        let mut other = doc.clone();
        other["analysis_outcome"]["outcome"]["limitations"] =
            json!([{ "kind": "diff_scope_oversized" }]);
        assert!(!admit_check_document(&other, &subject).is_admitted());
        // A complete outcome means the pin no longer reproduces the partial.
        assert!(
            !admit_check_document(
                &complete_document("complete_with_findings", vec![]),
                &subject
            )
            .is_admitted()
        );
    }

    #[test]
    fn the_partial_path_keeps_the_count_consistency_checks() {
        let subject = expecting_partial();
        let mut missing_counts = partial_document(Some(TS_LIMIT));
        missing_counts["analysis_outcome"]["outcome"]
            .as_object_mut()
            .map(|outcome| outcome.remove("counts"));
        assert!(!admit_check_document(&missing_counts, &subject).is_admitted());
        let mut disagree = partial_document(Some(TS_LIMIT));
        disagree["analysis_outcome"]["outcome"]["counts"]["finding_count"] = json!(7);
        let admission = admit_check_document(&disagree, &subject);
        assert!(!admission.is_admitted(), "{admission:?}");
        let mut summary_disagrees = partial_document(Some(TS_LIMIT));
        summary_disagrees["summary"]["findings"] = json!(3);
        assert!(!admit_check_document(&summary_disagrees, &subject).is_admitted());
    }

    #[test]
    fn timeout_and_nonzero_exit_keep_rejection() {
        let subject = subject();
        let stdout = complete_document("complete_with_findings", vec![one_finding()]).to_string();
        assert!(!admit_check_sample(true, true, &stdout, &subject).is_complete());
        assert!(!admit_check_sample(false, false, &stdout, &subject).is_complete());
    }
}
