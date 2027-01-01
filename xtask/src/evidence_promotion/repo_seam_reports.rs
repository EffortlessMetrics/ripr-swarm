//! Staleness guard for the repo-seam honesty reports (#12144).
//!
//! A repo-seam case judges a committed `ripr check --format repo-exposure-json`
//! capture. Nothing tied that capture to the analyzer: a capture taken with a
//! binary from before a fix still read as honest (#12132), and a later
//! regression of the subject could not turn the case red because the stored
//! file is what was judged. Every case with an `expected_repo_seam_grip`
//! assertion now names the Cargo subject the capture came from
//! (`report_subject`). The gate regenerates that subject with the current
//! binary and fails when the judged fields differ from the committed capture.
//!
//! Judged fields are the ones the corpus assertions and the honesty argument
//! rest on: the set of seams, each seam's `grip_class` and stage states, and
//! each related test's `oracle_strength` and `relation_reason`, and each
//! static limitation's stage, state and category (#13278). Producer
//! version, cache schema, timestamps and the absolute root are expected to
//! differ between captures and are not judged here; the cache schema is
//! checked separately against `CACHE_SCHEMA_VERSION` by `report_cache_schema`
//! (#12293).

use super::{
    EVIDENCE_PROMOTION_HONESTY_CORPUS, capture_output_with_timeout, normalize_path,
    read_evidence_promotion_corpus, ripr_debug_binary, run,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

mod restack;

const REGENERATION_TIMEOUT: Duration = Duration::from_mins(2);
const REGENERATION_ARGS: [&str; 5] = [
    "--mode",
    "draft",
    "--format",
    "repo-exposure-json",
    "--root",
];

/// Assertion types that judge a repo-exposure report's seams. A case using any
/// of them reads a stored capture, so each must be regenerable (#12188).
const REPO_SEAM_ASSERTIONS: [&str; 3] = [
    "expected_repo_seam_grip",
    "expected_repo_seam_related_test",
    "expected_repo_seam_limitation",
];

/// A seam's identity within one report: file, line, column, kind and its
/// rank among the seams at that position, shortest expression first. The
/// `seam_id` hash is deliberately not the key, so a change to how ids are
/// derived does not read as a different seam set. The rank tells apart
/// seams that share a position: a one-line `a > 0 && b < 3` condition and
/// its first comparison `a > 0` both start at the same column (#16996). A
/// position with one seam has rank 0, so an edited expression there still
/// reads as a changed expression, not as a different seam.
type SeamKey = (String, u64, u64, String, usize);

#[derive(Debug, PartialEq, Eq)]
struct JudgedSeam {
    /// The owning function; a seam that moved to another owner at the same
    /// position is a different seam.
    owner: String,
    /// The mutated expression text at the seam.
    expression: String,
    grip_class: String,
    stages: Vec<(String, String)>,
    /// The per-stage `evidence_record.evidence_path` rows (stage, state,
    /// confidence, summary). Read from the record, not the flat `evidence`
    /// map: the two disagree on `discriminate` for weakly gripped seams
    /// because the flat map is a projection (#14555).
    evidence_path: Vec<EvidencePathRow>,
    related_tests: Vec<RelatedTest>,
    static_limitations: Vec<StaticLimitation>,
}

/// A related test as judged: name, file, line, oracle strength, relation
/// reason. File and line are kept so a test that moved is a difference.
type RelatedTest = (String, String, u64, String, String);

/// A named limitation as judged: stage, original state and category.
type StaticLimitation = (String, String, String);

/// One `evidence_path` stage as judged: stage, state, confidence, summary.
type EvidencePathRow = (String, String, String, String);

fn string_field(value: &Value, field: &str) -> String {
    value
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn judged_seams(
    report: &Value,
    judge_evidence_path: bool,
) -> Result<BTreeMap<SeamKey, JudgedSeam>, String> {
    let Some(seams) = report.get("seams").and_then(Value::as_array) else {
        return Err("report has no `seams` array".to_string());
    };
    let position = |seam: &Value| {
        (
            string_field(seam, "file"),
            seam.get("line").and_then(Value::as_u64).unwrap_or(0),
            seam.get("column").and_then(Value::as_u64).unwrap_or(0),
            string_field(seam, "kind"),
        )
    };
    let extent = |seam: &Value| {
        let text = string_field(seam, "expression");
        (text.chars().filter(|ch| !ch.is_whitespace()).count(), text)
    };
    let mut judged = BTreeMap::new();
    for seam in seams {
        let (file, line, column, kind) = position(seam);
        let own = extent(seam);
        let rank = seams
            .iter()
            .filter(|other| position(other) == (file.clone(), line, column, kind.clone()))
            .filter(|other| extent(other) < own)
            .count();
        let key = (file, line, column, kind, rank);
        let mut stages: Vec<(String, String)> = seam
            .get("evidence")
            .and_then(Value::as_object)
            .map(|stages| {
                stages
                    .iter()
                    .map(|(stage, state)| (stage.clone(), state.as_str().unwrap_or("").to_string()))
                    .collect()
            })
            .unwrap_or_default();
        stages.sort();
        let mut related_tests: Vec<RelatedTest> = seam
            .get("related_tests")
            .and_then(Value::as_array)
            .map(|tests| {
                tests
                    .iter()
                    .map(|test| {
                        (
                            string_field(test, "name"),
                            string_field(test, "file"),
                            test.get("line").and_then(Value::as_u64).unwrap_or(0),
                            string_field(test, "oracle_strength"),
                            string_field(test, "relation_reason"),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        related_tests.sort();
        let mut static_limitations = limitation_rows(seam)?.unwrap_or_default();
        static_limitations.sort();
        let evidence_path = if judge_evidence_path {
            evidence_path_rows(seam)?.unwrap_or_default()
        } else {
            // A pinned capture is tolerated whole: its rows are not read, so a
            // shape the current analyzer would reject cannot red a capture the
            // pin exists to keep (#14555).
            Vec::new()
        };
        let entry = JudgedSeam {
            owner: string_field(seam, "owner"),
            expression: string_field(seam, "expression"),
            grip_class: string_field(seam, "grip_class"),
            stages,
            evidence_path,
            related_tests,
            static_limitations,
        };
        if judged.insert(key.clone(), entry).is_some() {
            return Err(format!(
                "two seams share file `{}` line {} column {} kind `{}` expression `{}`",
                key.0, key.1, key.2, key.3, own.1
            ));
        }
    }
    Ok(judged)
}

/// Judged-field differences between a committed capture and a regeneration of
/// its subject. Empty means the capture still says what the analyzer says.
/// `current_generation` decides whether the per-stage `evidence_path` summaries
/// are judged: that comparison is only meaningful where the capture was taken
/// at the analyzer's current cache generation, so an intentionally pinned older
/// capture stays tolerated (#14555). The decision is taken here rather than by
/// the caller, so a test that supplies a capture at a generation gets the real
/// switch and not a flag it had to remember to set.
pub(super) fn compare_reports(
    case_label: &str,
    committed: &Value,
    regenerated: &Value,
    current_generation: &str,
) -> Vec<String> {
    let judge_evidence_path =
        match super::report_cache_schema::judges_evidence_path(committed, current_generation) {
            Ok(judge) => judge,
            Err(error) => return vec![format!("{case_label}: committed report: {error}")],
        };
    compare_judged_seams(case_label, committed, regenerated, judge_evidence_path)
}

fn compare_judged_seams(
    case_label: &str,
    committed: &Value,
    regenerated: &Value,
    judge_evidence_path: bool,
) -> Vec<String> {
    let (committed, regenerated) = match (
        judged_seams(committed, judge_evidence_path),
        judged_seams(regenerated, judge_evidence_path),
    ) {
        (Ok(committed), Ok(regenerated)) => (committed, regenerated),
        (Err(error), _) => return vec![format!("{case_label}: committed report: {error}")],
        (_, Err(error)) => return vec![format!("{case_label}: regenerated report: {error}")],
    };
    let mut violations = Vec::new();
    for (key, stored) in &committed {
        let location = format!("{}:{} ({} `{}`)", key.0, key.1, key.3, stored.expression);
        let Some(fresh) = regenerated.get(key) else {
            violations.push(format!(
                "{case_label}: committed report has a seam at {location} that the current analyzer no longer produces"
            ));
            continue;
        };
        if stored.owner != fresh.owner {
            violations.push(format!(
                "{case_label}: seam at {location} is committed with owner `{}` but the current analyzer reports `{}`",
                stored.owner, fresh.owner
            ));
        }
        if stored.expression != fresh.expression {
            violations.push(format!(
                "{case_label}: seam at {location} is committed with expression `{}` but the current analyzer reports `{}`",
                stored.expression, fresh.expression
            ));
        }
        if stored.grip_class != fresh.grip_class {
            violations.push(format!(
                "{case_label}: seam at {location} is committed as grip_class `{}` but the current analyzer reports `{}`",
                stored.grip_class, fresh.grip_class
            ));
        }
        if stored.stages != fresh.stages {
            violations.push(format!(
                "{case_label}: seam at {location} committed stage states {:?} differ from the current analyzer's {:?}",
                stored.stages, fresh.stages
            ));
        }
        if judge_evidence_path && stored.evidence_path != fresh.evidence_path {
            violations.push(format!(
                "{case_label}: seam at {location} committed evidence_path (stage, state, confidence, summary) {:?} differ from the current analyzer's {:?}",
                stored.evidence_path, fresh.evidence_path
            ));
        }
        if stored.related_tests != fresh.related_tests {
            violations.push(format!(
                "{case_label}: seam at {location} committed related tests (name, file, line, oracle_strength, relation_reason) {:?} differ from the current analyzer's {:?}",
                stored.related_tests, fresh.related_tests
            ));
        }
        if stored.static_limitations != fresh.static_limitations {
            violations.push(format!(
                "{case_label}: seam at {location} committed static limitations \
                 (stage, state, category) {:?} differ from the current analyzer's {:?}",
                stored.static_limitations, fresh.static_limitations
            ));
        }
    }
    for (key, fresh) in &regenerated {
        if !committed.contains_key(key) {
            violations.push(format!(
                "{case_label}: the current analyzer reports a seam at {}:{} ({} `{}`) that the committed report does not carry",
                key.0, key.1, key.3, fresh.expression
            ));
        }
    }
    violations
}

/// The cases that must be regenerable: every case that pins a repo seam, by
/// grip, related test or named limitation. A
/// case without `report_subject` would be judged from a stored file nothing
/// can refresh, which is the gap this guard closes, so it fails rather than
/// being skipped.
pub(super) fn repo_seam_cases(
    cases: &[Value],
    violations: &mut Vec<String>,
) -> Vec<(String, String, String)> {
    let mut regenerable = Vec::new();
    for case in cases {
        let id = case
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("<missing-id>");
        let pins_repo_seam = case
            .get("assertions")
            .and_then(Value::as_array)
            .is_some_and(|assertions| {
                assertions.iter().any(|assertion| {
                    matches!(
                        assertion.get("type").and_then(Value::as_str),
                        Some(kind) if REPO_SEAM_ASSERTIONS.contains(&kind)
                    )
                })
            });
        if !pins_repo_seam {
            continue;
        }
        let report = case.get("source_report").and_then(Value::as_str);
        let subject = case.get("report_subject").and_then(Value::as_str);
        match (report, subject) {
            (Some(report), Some(subject)) if !subject.trim().is_empty() => {
                regenerable.push((id.to_string(), report.to_string(), subject.to_string()));
            }
            _ => violations.push(format!(
                "evidence promotion case `{id}`: a case with `expected_repo_seam_grip`, `expected_repo_seam_related_test` or `expected_repo_seam_limitation` needs `source_report` and `report_subject` (the Cargo subject the report was captured from), so the report can be regenerated and checked for staleness (#12144)"
            )),
        }
    }
    regenerable
}

/// The seams a grip or related-test selector judges: every seam of `owner`
/// whose expression contains `expression`, except a seam that encloses
/// another selected seam at the same file, line, column and kind. A one-line
/// `a > 0 && b < 3` condition and its first comparison `a > 0` share that
/// position (#16996); the selector `a > 0` names the comparison, and the
/// enclosing condition is its own seam with its own grip. Seams of another
/// kind or position that contain the text (the returned value `a > 0`, a
/// struct literal around a field) stay selected as before.
pub(super) fn seams_selected_by<'a>(
    seams: &'a [Value],
    owner: &str,
    expression: &str,
) -> Vec<&'a Value> {
    let position = |seam: &Value| {
        (
            string_field(seam, "file"),
            seam.get("line").and_then(Value::as_u64),
            seam.get("column").and_then(Value::as_u64),
            string_field(seam, "kind"),
        )
    };
    let contained: Vec<&Value> = seams
        .iter()
        .filter(|seam| {
            seam.get("owner").and_then(Value::as_str) == Some(owner)
                && seam
                    .get("expression")
                    .and_then(Value::as_str)
                    .is_some_and(|text| text.contains(expression))
        })
        .collect();
    contained
        .iter()
        .copied()
        .filter(|seam| {
            let text = string_field(seam, "expression");
            !contained.iter().any(|other| {
                let other_text = string_field(other, "expression");
                position(other) == position(seam)
                    && other_text.len() < text.len()
                    && text.contains(other_text.as_str())
            })
        })
        .collect()
}

/// Judge a typed limitation independently of the seam's unchanged grip class.
/// A missing selector or malformed evidence is never a successful absence.
/// Match the whole expression so a field cannot also select its enclosing return.
pub(super) fn expected_limitation_violations(
    case_label: &str,
    report: &Value,
    owner: &str,
    expression: &str,
    category: &str,
    present: bool,
) -> Vec<String> {
    let Some(seams) = report.get("seams").and_then(Value::as_array) else {
        return vec![format!(
            "{case_label}: `expected_repo_seam_limitation` requires a `seams` array"
        )];
    };
    let expression = normalized_seam_expression(expression);
    if expression.is_empty() {
        return vec![format!(
            "{case_label}: `expected_repo_seam_limitation` requires a nonempty expression \
             after trimming whitespace and one optional comma"
        )];
    }
    let matched: Vec<&Value> = seams
        .iter()
        .filter(|seam| {
            seam.get("owner").and_then(Value::as_str) == Some(owner)
                && seam
                    .get("expression")
                    .and_then(Value::as_str)
                    .is_some_and(|text| normalized_seam_expression(text) == expression)
        })
        .collect();
    if matched.len() != 1 {
        return vec![format!(
            "{case_label}: `expected_repo_seam_limitation` requires exactly one seam with \
             owner `{owner}` and expression equal to `{expression}`, matched {}",
            matched.len()
        )];
    }
    let mut violations = Vec::new();
    for seam in matched {
        let seam_label = string_field(seam, "seam_id");
        let limits = match limitation_rows(seam) {
            Ok(Some(limits)) => limits,
            Ok(None) => {
                violations.push(format!(
                    "{case_label}: seam `{seam_label}` must carry a static_limitations array"
                ));
                continue;
            }
            Err(error) => {
                violations.push(format!("{case_label}: {error}"));
                continue;
            }
        };
        let count = limits
            .iter()
            .filter(|(_, _, actual)| actual == category)
            .count();
        let expected = usize::from(present);
        if count != expected {
            violations.push(format!(
                "{case_label}: seam `{seam_label}` has {count} limitation rows for \
                 `{category}`, but the corpus pins {expected}"
            ));
        }
    }
    violations
}

fn normalized_seam_expression(expression: &str) -> &str {
    let expression = expression.trim();
    expression
        .strip_suffix(',')
        .unwrap_or(expression)
        .trim_end()
}

/// Older trimmed captures may omit the evidence record. An explicit malformed
/// record is different from absence and cannot establish a fresh comparison.
fn limitation_rows(seam: &Value) -> Result<Option<Vec<StaticLimitation>>, String> {
    let Some(raw) = seam.pointer("/evidence_record/static_limitations") else {
        return Ok(None);
    };
    let seam_label = string_field(seam, "seam_id");
    let limits = raw
        .as_array()
        .ok_or_else(|| format!("seam `{seam_label}` has a malformed static_limitations array"))?;
    let mut rows = Vec::new();
    for (index, limit) in limits.iter().enumerate() {
        let text = |field: &str| {
            limit
                .get(field)
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
                .map(str::to_string)
                .ok_or_else(|| {
                    format!(
                        "seam `{seam_label}` static limitation {index} has no nonempty `{field}`"
                    )
                })
        };
        rows.push((text("stage")?, text("state")?, text("category")?));
    }
    Ok(Some(rows))
}

/// The per-stage `evidence_record.evidence_path` rows. Absence is tolerated:
/// trimmed captures and the unit-test helper carry no record, so erroring
/// there would judge an absence as staleness. A record whose `evidence_path`
/// is present but not an object cannot establish a fresh comparison and is a
/// violation - reading it as an array would yield empty on both sides and pass
/// silently, which is the fail-open class this guard exists to close (#14555).
/// A stage entry that is not an object, or whose `state`/`confidence`/`summary`
/// is present but not a string, fails for the same reason one level down: it
/// would read as empty on both sides and compare equal.
fn evidence_path_rows(seam: &Value) -> Result<Option<Vec<EvidencePathRow>>, String> {
    let Some(raw) = seam.pointer("/evidence_record/evidence_path") else {
        return Ok(None);
    };
    let seam_label = string_field(seam, "seam_id");
    let stages = raw.as_object().ok_or_else(|| {
        format!("seam `{seam_label}` has a malformed evidence_record.evidence_path object")
    })?;
    let mut rows = Vec::new();
    for (stage, entry) in stages {
        if !entry.is_object() {
            return Err(format!(
                "seam `{seam_label}` has a malformed evidence_path entry for stage `{stage}`"
            ));
        }
        let text = |field: &str| -> Result<String, String> {
            match entry.get(field) {
                None => Ok(String::new()),
                Some(Value::String(state)) => Ok(state.clone()),
                Some(_) => Err(format!(
                    "seam `{seam_label}` has a non-string evidence_path `{field}` for stage `{stage}`, so it cannot be compared"
                )),
            }
        };
        rows.push((
            stage.clone(),
            text("state")?,
            text("confidence")?,
            text("summary")?,
        ));
    }
    rows.sort();
    Ok(Some(rows))
}

/// The producer's `raw_json_placeholder_v1` canonicalization: the digest is the
/// sha256 of the file bytes with the stored `content_sha256` replaced by this
/// placeholder.
const CONTENT_DIGEST_CANONICALIZATION: &str = "raw_json_placeholder_v1";
const CONTENT_DIGEST_PLACEHOLDER: &str =
    "sha256:0000000000000000000000000000000000000000000000000000000000000000";

/// Why one committed report's `artifact.content_sha256` cannot be trusted, or
/// `None` when it verifies or the file makes no digest claim. A canonicalization
/// this check does not know is a problem, not a pass: the digest is unknown.
pub(super) fn report_digest_problem(label: &str, text: &str) -> Option<String> {
    let Ok(report) = serde_json::from_str::<Value>(text) else {
        return Some(format!(
            "{label}: not JSON, so its digest cannot be checked"
        ));
    };
    let artifact = report.get("artifact")?;
    let stored = artifact.get("content_sha256").and_then(Value::as_str)?;
    match artifact.get("canonicalization").and_then(Value::as_str) {
        Some(CONTENT_DIGEST_CANONICALIZATION) => {}
        other => {
            return Some(format!(
                "{label}: canonicalization {other:?} is not `{CONTENT_DIGEST_CANONICALIZATION}`, so its `content_sha256` is unknown (not verified)"
            ));
        }
    }
    let placeholder = text.replace(stored, CONTENT_DIGEST_PLACEHOLDER);
    let actual = format!("sha256:{:x}", Sha256::digest(placeholder.as_bytes()));
    (actual != stored).then(|| {
        format!(
            "{label}: `content_sha256` is {stored} but its bytes hash to {actual}; the file was edited after it was generated. Recapture it with `ripr check --mode draft --format repo-exposure-json` instead of editing it by hand"
        )
    })
}

/// A full `ripr check --format repo-exposure-json` capture, as opposed to a
/// trimmed projection: it carries the producer's `artifact` block or the
/// `source_subject.corpus` identity. Either marker alone makes the file a
/// capture, so deleting just one of them still leaves the other to be judged.
fn is_full_capture(report: &Value) -> bool {
    report.get("artifact").is_some() || report.pointer("/source_subject/corpus").is_some()
}

/// Whether a full capture carries its producer `artifact.content_sha256`.
fn carries_digest(report: &Value) -> bool {
    report
        .pointer("/artifact/content_sha256")
        .and_then(Value::as_str)
        .is_some_and(|digest| !digest.is_empty())
}

/// The reports the corpus names as intentionally unstamped, as
/// `report path -> reason`. An entry without a report or a non-empty reason,
/// or a duplicate, is itself a violation.
fn read_digest_exemptions(
    corpus: &Value,
    violations: &mut Vec<String>,
) -> BTreeMap<String, String> {
    let mut exemptions = BTreeMap::new();
    let Some(entries) = corpus
        .get("report_digest_exemptions")
        .and_then(Value::as_array)
    else {
        return exemptions;
    };
    for entry in entries {
        let text = |field: &str| {
            entry
                .get(field)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
        };
        let (report, reason) = (text("report"), text("reason"));
        if report.is_empty() || reason.is_empty() {
            violations.push(format!(
                "report_digest_exemptions entry `{report}`: needs `report` and a non-empty `reason` saying why this capture carries no `content_sha256` (#12745)"
            ));
            continue;
        }
        if exemptions
            .insert(report.to_string(), reason.to_string())
            .is_some()
        {
            violations.push(format!(
                "report_digest_exemptions: `{report}` is listed twice (#12745)"
            ));
        }
    }
    exemptions
}

/// Fail closed on a full capture with no `artifact.content_sha256`, unless the
/// corpus lists it in `report_digest_exemptions`. An exemption is judged too:
/// it must name a capture that really is unstamped, so deleting the digest
/// cannot hide behind an exemption written for another reason and an exemption
/// cannot outlive the need for it (#12745).
fn stamp_problems(
    reports: &[(String, Value)],
    exemptions: &BTreeMap<String, String>,
    violations: &mut Vec<String>,
) {
    let mut used = Vec::new();
    for (label, report) in reports {
        if !is_full_capture(report) {
            continue;
        }
        let exempt = exemptions.contains_key(label);
        if exempt {
            used.push(label.as_str());
        }
        match (carries_digest(report), exempt) {
            (false, false) => violations.push(format!(
                "{label}: a committed capture carries no `artifact.content_sha256`, so edits to it cannot be detected. Recapture it with `ripr check --mode draft --format repo-exposure-json`, or list it in `report_digest_exemptions` with a reason (#12745)"
            )),
            (true, true) => violations.push(format!(
                "report_digest_exemptions: `{label}` carries a `content_sha256`; remove the exemption (#12745)"
            )),
            _ => {}
        }
    }
    for report in exemptions.keys() {
        if !used.contains(&report.as_str()) {
            violations.push(format!(
                "report_digest_exemptions: `{report}` names no committed capture; remove the exemption (#12745)"
            ));
        }
    }
}

/// The reports the corpus requires to stay stamped, whatever markers the file
/// still carries. Content alone cannot tell a stamped capture that lost both
/// `artifact` and `source_subject.corpus` from a trimmed projection, so the
/// ones that carry a digest today are listed (#12816). An entry that names no
/// committed report, or a report without a digest, is a violation.
fn required_digest_problems(
    corpus: &Value,
    reports: &[(String, Value)],
    violations: &mut Vec<String>,
) {
    let Some(entries) = corpus
        .get("report_digest_required")
        .and_then(Value::as_array)
    else {
        violations.push(
            "report_digest_required: the corpus must carry this key as an array of report paths; without it the stamped captures are unguarded (#12816)"
                .to_string(),
        );
        return;
    };
    let mut listed = Vec::new();
    for entry in entries {
        let Some(path) = entry
            .as_str()
            .map(str::trim)
            .filter(|path| !path.is_empty())
        else {
            violations.push(
                "report_digest_required: every entry must be a non-empty report path (#12816)"
                    .to_string(),
            );
            continue;
        };
        match reports.iter().find(|(label, _)| label == path) {
            None => violations.push(format!(
                "report_digest_required: `{path}` names no committed report; remove the entry (#12816)"
            )),
            Some((_, report)) if !carries_digest(report) => violations.push(format!(
                "{path}: the corpus requires this capture to carry `artifact.content_sha256`, but it has none (the field or its `artifact` block was removed). Recapture it with `ripr check --mode draft --format repo-exposure-json` (#12816)"
            )),
            Some(_) => {}
        }
        listed.push(path);
    }
    // The list is a rule, not a snapshot: a stamped capture added later must
    // join it, or deleting its markers would pass unnoticed.
    for (label, report) in reports {
        if carries_digest(report) && !listed.contains(&label.as_str()) {
            violations.push(format!(
                "{label}: this capture carries `artifact.content_sha256` but is not in `report_digest_required`; add it so a later edit cannot strip its markers (#12816)"
            ));
        }
    }
}

/// The file-name family `.gitattributes` declares `linguist-generated`, so
/// candidate admission does not count its lines (#12739, #12859).
fn is_declared_generated_capture(label: &str) -> bool {
    let name = label.rsplit('/').next().unwrap_or(label);
    name.ends_with(".json")
        && (name.starts_with("rust-inherent-") || name.starts_with("rust-repo-exposure-"))
}

/// The admission exemption is a file name, so the gate must make the name
/// true: a report in the declared family either is the `source_report` of a
/// case that regenerates it from a Cargo subject, or is a full capture the
/// corpus pins at an older generation in `report_cache_schema_pins` (a visible,
/// reasoned `corpus.json` edit). Anything else could be hand-written text
/// that borrowed the name to skip the size cap.
fn declared_family_problems(
    reports: &[(String, Value)],
    regenerable: &[String],
    pinned: &[String],
    violations: &mut Vec<String>,
) {
    for (label, report) in reports {
        if !is_declared_generated_capture(label) {
            continue;
        }
        let regenerated = regenerable.iter().any(|path| path == label);
        let held = pinned.iter().any(|path| path == label) && is_full_capture(report);
        if !regenerated && !held {
            violations.push(format!(
                "{label}: this name is declared generated in `.gitattributes`, so admission does not count its lines, but no corpus case regenerates it (`source_report` with `report_subject`) and it is not a pinned full capture. Add a case that reads it, or rename the file (#12859)"
            ));
        }
    }
}

/// Verify the self-digest of every committed report in the corpus (#12602).
/// The regeneration guard above judges seams only and ignores the producer
/// stamps, so a hand edit of a stamp left the digest stale with every gate green.
pub(super) fn check_report_digests(violations: &mut Vec<String>) -> Result<(), String> {
    let reports = Path::new(EVIDENCE_PROMOTION_HONESTY_CORPUS)
        .parent()
        .map_or_else(|| PathBuf::from("reports"), |dir| dir.join("reports"));
    let mut files: Vec<PathBuf> = Vec::new();
    match std::fs::read_dir(&reports) {
        Ok(entries) => {
            for entry in entries {
                let path = entry
                    .map_err(|error| format!("failed to list {}: {error}", reports.display()))?
                    .path();
                if path.extension().is_some_and(|ext| ext == "json") {
                    files.push(path);
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("failed to list {}: {error}", reports.display())),
    }
    files.sort();
    let mut parsed = Vec::new();
    for path in files {
        let label = normalize_path(&path);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("failed to read {label}: {error}"))?;
        violations.extend(report_digest_problem(&label, &text));
        if let Ok(report) = serde_json::from_str::<Value>(&text) {
            parsed.push((label, report));
        }
    }
    let corpus = read_evidence_promotion_corpus(Path::new(EVIDENCE_PROMOTION_HONESTY_CORPUS))?;
    let exemptions = read_digest_exemptions(&corpus, violations);
    stamp_problems(&parsed, &exemptions, violations);
    required_digest_problems(&corpus, &parsed, violations);
    super::digest_delta::check(&corpus, violations)?;
    let mut ignored = Vec::new();
    let regenerable: Vec<String> = corpus
        .get("cases")
        .and_then(Value::as_array)
        .map(|cases| repo_seam_cases(cases, &mut ignored))
        .unwrap_or_default()
        .into_iter()
        .map(|(_, report, _)| report)
        .collect();
    let pinned: Vec<String> = corpus
        .get("report_cache_schema_pins")
        .and_then(Value::as_array)
        .map(|pins| {
            pins.iter()
                .filter_map(|pin| pin.get("report").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    declared_family_problems(&parsed, &regenerable, &pinned, violations);
    Ok(())
}

fn regenerate(subject: &Path, binary: &Path) -> Result<Value, String> {
    serde_json::from_str(&regenerate_text(subject, binary, &[])?)
        .map_err(|error| format!("ripr check stdout was not JSON: {error}"))
}

/// The raw `repo-exposure-json` bytes `ripr check` prints for `subject`.
fn regenerate_text(subject: &Path, binary: &Path, envs: &[(&str, &str)]) -> Result<String, String> {
    let mut args = vec!["check".to_string()];
    for arg in REGENERATION_ARGS {
        args.push(arg.to_string());
    }
    args.push(normalize_path(subject));
    let output = capture_output_with_timeout(
        &binary.to_string_lossy(),
        &args,
        envs,
        REGENERATION_TIMEOUT,
        "check-evidence-promotion-honesty repo-seam report regeneration",
    )?;
    if output.timed_out {
        return Err(format!(
            "ripr check timed out after {}s",
            REGENERATION_TIMEOUT.as_secs()
        ));
    }
    if !output.status.is_some_and(|status| status.success()) {
        return Err(format!(
            "ripr check exited non-zero: {}",
            output.stderr.trim()
        ));
    }
    Ok(output.stdout)
}

/// Rewrite a fresh capture's absolute `artifact.repository.root` to the
/// repo-relative `portable_root` and re-seal its `content_sha256`, so the same
/// subject captured on any host yields the same committable root (#16118,
/// #16148). The producer's own digest must verify first: only the root and the
/// digest that covers it change, and only in a capture ripr just produced.
fn portable_capture(label: &str, text: &str, portable_root: &str) -> Result<String, String> {
    if let Some(problem) = report_digest_problem(label, text) {
        return Err(problem);
    }
    let report: Value = serde_json::from_str(text)
        .map_err(|error| format!("{label}: capture is not JSON: {error}"))?;
    // A capture that saw an enclosing checkout records that checkout's head
    // and worktree state, which differ per checkout and commit. Re-sealing it
    // would hide the leak, so refuse it (#17169).
    for pointer in ["/artifact/repository/head", "/artifact/analysis/worktree"] {
        let value = report.pointer(pointer).and_then(Value::as_str);
        if value != Some("unavailable") {
            return Err(format!(
                "{label}: capture records {pointer} = {value:?}; the subject was read inside a Git checkout, so its identity is not portable"
            ));
        }
    }
    let stored = report
        .pointer("/artifact/content_sha256")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{label}: capture carries no artifact.content_sha256 to re-seal"))?;
    let root = report
        .pointer("/artifact/repository/root")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{label}: capture carries no artifact.repository.root"))?;
    let quoted_root = serde_json::to_string(root).map_err(|error| error.to_string())?;
    let quoted_portable =
        serde_json::to_string(portable_root).map_err(|error| error.to_string())?;
    let field = format!("\"root\":{quoted_root}");
    // One exact occurrence, so no other field that happens to hold the same
    // path is rewritten.
    if text.matches(&field).count() != 1 {
        return Err(format!(
            "{label}: expected exactly one `{field}` in the capture; refusing to rewrite it"
        ));
    }
    let rewritten = text.replacen(&field, &format!("\"root\":{quoted_portable}"), 1);
    let placeholder = rewritten.replacen(stored, CONTENT_DIGEST_PLACEHOLDER, 1);
    let digest = format!("sha256:{:x}", Sha256::digest(placeholder.as_bytes()));
    let sealed = placeholder.replacen(CONTENT_DIGEST_PLACEHOLDER, &digest, 1);
    match report_digest_problem(label, &sealed) {
        Some(problem) => Err(problem),
        None => Ok(sealed),
    }
}

const USAGE: &str =
    "usage: honesty-report-recapture <case-id> | --restack [--pins-from <corpus.json>] [--write]";

/// A case id recaptures one reviewed report immediately. A restack previews
/// the pin union and generation refresh unless explicitly asked to write.
pub(crate) fn recapture_report(args: &[String]) -> Result<(), String> {
    if let [mode, rest @ ..] = args
        && mode == "--restack"
    {
        return restack::run(rest);
    }
    let [case_id] = args else {
        return Err(USAGE.into());
    };
    let corpus = read_evidence_promotion_corpus(Path::new(EVIDENCE_PROMOTION_HONESTY_CORPUS))?;
    let cases = corpus
        .get("cases")
        .and_then(Value::as_array)
        .ok_or("the honesty corpus has no cases")?;
    let mut violations = Vec::new();
    let (_, report_path, subject_path) = repo_seam_cases(cases, &mut violations)
        .into_iter()
        .find(|(id, _, _)| id == case_id)
        .ok_or_else(|| {
            format!("`{case_id}` is not a repo-seam case with source_report and report_subject")
        })?;
    if let Some(refusal) = pinned_refusal(&corpus, &report_path) {
        return Err(refusal);
    }
    require_cargo_subject(&subject_path)?;
    let binary = build_producer()?;
    let (portable, _) = capture(&report_path, Path::new(&subject_path), &binary)?;
    std::fs::write(&report_path, portable)
        .map_err(|error| format!("failed to write {report_path}: {error}"))?;
    println!("recaptured {report_path} from {subject_path}");
    Ok(())
}

fn require_cargo_subject(subject_path: &str) -> Result<(), String> {
    if !Path::new(subject_path).join("Cargo.toml").is_file() {
        return Err(format!(
            "report_subject `{subject_path}` is not a Cargo subject (no Cargo.toml)"
        ));
    }
    Ok(())
}

// One build per invocation. Use Cargo's actual executable, including under
// build.target or a relocated target directory, never a leftover debug binary.
fn build_producer() -> Result<PathBuf, String> {
    let bytes = crate::run::run_output_bytes(
        "cargo",
        &[
            "build",
            "--locked",
            "-p",
            "ripr",
            "--bin",
            "ripr",
            "--message-format=json-render-diagnostics",
        ],
    )?;
    let records = crate::native_libtest::cargo_json_messages(&bytes)?;
    let mut bins = records
        .iter()
        .filter(|r| {
            r["reason"] == "compiler-artifact"
                && r["target"]["name"] == "ripr"
                && r["target"]["kind"][0] == "bin"
        })
        .filter_map(|r| r["executable"].as_str().map(Path::new));
    match (bins.next(), bins.next()) {
        (Some(path), None) if path.is_absolute() && path.is_file() => Ok(path.to_owned()),
        _ => Err("cargo build did not identify one ripr executable".into()),
    }
}

/// Use an isolated copy even when temp lives inside this checkout's target/.
/// Stop Git discovery at the scratch directory so no checkout state leaks
/// into the capture. portable_capture independently refuses a visible HEAD.
fn capture(
    report_path: &str,
    subject: &Path,
    binary: &Path,
) -> Result<(String, SubjectFiles), String> {
    let scratch = std::env::temp_dir().join(format!(
        "ripr-honesty-recapture-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let copy = scratch.join("subject");
    let ceiling = scratch.to_string_lossy().into_owned();
    let captured = subject_files(subject, Some(&copy)).and_then(|files| {
        let text = regenerate_text(
            &copy,
            binary,
            &[("GIT_CEILING_DIRECTORIES", ceiling.as_str())],
        )?;
        let report = super::parse_json_rejecting_duplicate_keys(&text)?;
        let root = report
            .pointer("/artifact/repository/root")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{report_path}: missing capture root"))?;
        if std::fs::canonicalize(root).map_err(|e| format!("{root}: {e}"))?
            != copy.canonicalize().map_err(|e| e.to_string())?
        {
            return Err(format!(
                "{report_path}: producer analyzed the wrong root {root}"
            ));
        }
        Ok((
            portable_capture(report_path, &text, &normalize_path(subject))?,
            files,
        ))
    });
    let _ = std::fs::remove_dir_all(&scratch);
    captured
}

/// A capture held at an older generation by `report_cache_schema_pins` is not
/// recaptured: a current-generation report would contradict its pin and fail
/// the honesty gate. The maintainer removes the pin first.
fn pinned_refusal(corpus: &Value, report_path: &str) -> Option<String> {
    let pins = super::report_cache_schema::read_pins(corpus, &mut Vec::new());
    pins.get(report_path).map(|(version, _)| {
        format!(
            "{report_path} is pinned at cache schema `{version}` in report_cache_schema_pins; remove that pin before recapturing it, or the honesty gate refuses the new capture (#12293)"
        )
    })
}

type SubjectFiles = BTreeMap<PathBuf, [u8; 32]>;

/// Hash the actual copied inputs, or recheck the same inventory at source
/// before a batch write. In both passes skip only build output.
fn subject_files(from: &Path, to: Option<&Path>) -> Result<SubjectFiles, String> {
    let mut files = SubjectFiles::new();
    if let Some(to) = to {
        std::fs::create_dir_all(to).map_err(|error| format!("{}: {error}", to.display()))?;
    }
    let entries =
        std::fs::read_dir(from).map_err(|error| format!("{}: {error}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let target = to.map(|dir| dir.join(entry.file_name()));
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_dir() {
            if entry.file_name() != "target" {
                files.extend(subject_files(&entry.path(), target.as_deref())?);
            }
        } else if kind.is_file() {
            let source = entry.path();
            if let Some(target) = &target {
                std::fs::copy(&source, target)
                    .map_err(|error| format!("{}: {error}", source.display()))?;
            }
            let input = target.as_ref().unwrap_or(&source);
            let bytes = std::fs::read(input).map_err(|e| format!("{}: {e}", input.display()))?;
            files.insert(source, Sha256::digest(bytes).into());
        } else {
            return Err(format!(
                "{}: a subject may hold only files and directories",
                entry.path().display()
            ));
        }
    }
    Ok(files)
}

/// Regenerate each repo-seam report from its subject with the current binary
/// and compare the judged fields. Violations name the case, the seam and both
/// values, and the rerun command.
pub(super) fn check_regenerated_reports(violations: &mut Vec<String>) -> Result<(), String> {
    let corpus = read_evidence_promotion_corpus(Path::new(EVIDENCE_PROMOTION_HONESTY_CORPUS))?;
    let Some(cases) = corpus.get("cases").and_then(Value::as_array) else {
        return Ok(());
    };
    let regenerable = repo_seam_cases(cases, violations);
    if regenerable.is_empty() {
        return Ok(());
    }
    run("cargo", &["build", "-p", "ripr", "--quiet"]).map_err(|error| {
        format!("failed to build ripr to regenerate repo-seam reports: {error}")
    })?;
    let binary = ripr_debug_binary();
    // Resolve the analyzer's cache generation once. A capture recorded at this
    // generation has its `evidence_path` summaries judged; a capture a pin holds
    // at an older generation stays tolerated, which leaves the pin's "judged
    // seams are unchanged" reason unexercised until the corpus is recaptured
    // (#14555). The exemption cannot widen to an unpinned capture: a capture
    // older than the current generation that no pin holds is a violation in
    // `check_report_cache_schemas`, which runs in the same pass.
    let current_generation = super::report_cache_schema::current_generation()?;
    for (id, report_path, subject_path) in regenerable {
        let case_label = format!("evidence promotion case `{id}`");
        let subject = Path::new(&subject_path);
        if !subject.join("Cargo.toml").is_file() {
            violations.push(format!(
                "{case_label}: report_subject `{subject_path}` is not a Cargo subject (no Cargo.toml)"
            ));
            continue;
        }
        let committed_text = std::fs::read_to_string(&report_path)
            .map_err(|error| format!("{case_label}: failed to read {report_path}: {error}"))?;
        let committed: Value = serde_json::from_str(&committed_text)
            .map_err(|error| format!("{case_label}: {report_path} is not JSON: {error}"))?;
        match regenerate(subject, &binary) {
            Ok(regenerated) => {
                let found =
                    compare_reports(&case_label, &committed, &regenerated, &current_generation);
                if !found.is_empty() {
                    violations.extend(found);
                    violations.push(format!(
                        "{case_label}: the committed report is stale or the analyzer regressed. Reproduce with `cargo run -p ripr -- check --root {subject_path} --mode draft --format repo-exposure-json`; if the new output is the intended behavior, recapture {report_path} with `cargo xtask honesty-report-recapture {id}`, otherwise fix the analyzer (never edit the report by hand)"
                    ));
                }
            }
            Err(error) => violations.push(format!(
                "{case_label}: could not regenerate {subject_path}: {error}"
            )),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The generation the test captures record themselves at. The switch under
    /// test is the real `judges_evidence_path`, so a capture at this generation
    /// is judged and one at an older generation is tolerated.
    const CURRENT_GENERATION: &str = "1.999";

    fn at_generation(report: &mut Value, version: &str) {
        report["source_subject"] = json!({"corpus": {"cache_schema_version": version}});
    }

    fn report(grip: &str, propagate: &str, strength: &str) -> Value {
        json!({
            "source_subject": {"corpus": {"cache_schema_version": CURRENT_GENERATION}},
            "seams": [{
                "seam_id": "a1",
                "file": "src/lib.rs", "line": 5, "column": 8, "kind": "predicate_boundary",
                "grip_class": grip,
                "evidence": {"reach": "yes", "activate": "yes", "propagate": propagate,
                             "observe": "yes", "discriminate": "yes"},
                "owner": "src/lib.rs::check",
                "expression": "a > b",
                "related_tests": [
                    {"name": "pins_it", "file": "tests/t.rs", "line": 12,
                     "oracle_strength": strength,
                     "relation_reason": "direct_owner_call"}
                ]
            }]
        })
    }

    fn with_field_limit(report: &mut Value, present: bool) {
        report["seams"][0]["evidence_record"] = json!({
            "static_limitations": if present {
                json!([{
                    "stage": "discriminate", "state": "weak",
                    "category": "rust_framework_oracle_unresolved"
                }])
            } else {
                json!([])
            }
        });
    }

    fn field_limit_violations(report: &Value, present: bool) -> Vec<String> {
        expected_limitation_violations(
            "field",
            report,
            "src/lib.rs::check",
            "a > b",
            "rust_framework_oracle_unresolved",
            present,
        )
    }

    #[test]
    fn named_limitation_assertions_distinguish_identical_class_and_stages() {
        let mut ordinary = report("weakly_gripped", "yes", "medium");
        with_field_limit(&mut ordinary, false);
        let mut marked = ordinary.clone();
        with_field_limit(&mut marked, true);
        assert_eq!(
            ordinary["seams"][0]["grip_class"],
            marked["seams"][0]["grip_class"]
        );
        assert_eq!(
            ordinary["seams"][0]["evidence"],
            marked["seams"][0]["evidence"]
        );
        assert!(field_limit_violations(&ordinary, false).is_empty());
        assert!(field_limit_violations(&marked, true).is_empty());
        assert_eq!(field_limit_violations(&ordinary, true).len(), 1);
        assert_eq!(field_limit_violations(&marked, false).len(), 1);
        let stale = compare_reports("field", &marked, &ordinary, CURRENT_GENERATION);
        assert_eq!(stale.len(), 1, "{stale:?}");
        assert!(stale[0].contains("static limitations"), "{stale:?}");
        // Re-blessing the missing marker satisfies freshness but cannot
        // satisfy the independent corpus assertion that requires it.
        assert!(compare_reports("field", &ordinary, &ordinary, CURRENT_GENERATION).is_empty());
        assert!(!field_limit_violations(&ordinary, true).is_empty());
    }

    #[test]
    fn named_limitation_assertions_reject_missing_malformed_and_duplicate_rows() {
        let mut marked = report("weakly_gripped", "yes", "medium");
        with_field_limit(&mut marked, true);
        for bad in [json!({}), json!({"seams": []})] {
            assert!(!field_limit_violations(&bad, false).is_empty());
        }
        let mut wrong_owner = marked.clone();
        wrong_owner["seams"][0]["owner"] = json!("other");
        assert!(!field_limit_violations(&wrong_owner, true).is_empty());
        let ambiguous = json!({"seams": [marked["seams"][0], marked["seams"][0]]});
        assert!(!field_limit_violations(&ambiguous, true).is_empty());
        let mut malformed = marked.clone();
        malformed["seams"][0]["evidence_record"]["static_limitations"] = json!({});
        assert!(!field_limit_violations(&malformed, false).is_empty());
        malformed["seams"][0]["evidence_record"]["static_limitations"] = json!([{}]);
        assert!(!field_limit_violations(&malformed, false).is_empty());
        let row = marked["seams"][0]["evidence_record"]["static_limitations"][0].clone();
        marked["seams"][0]["evidence_record"]["static_limitations"] = json!([row, row]);
        assert!(!field_limit_violations(&marked, true).is_empty());
    }

    #[test]
    fn named_limitation_assertions_select_fields_apart_from_enclosing_returns() {
        let owner = "src/lib.rs::make_record";
        let field = "items: items.iter().count()";
        let returned = "Record {\n    items: items.iter().count(),\n}";
        let category = "rust_framework_oracle_unresolved";
        let report = json!({
            "seams": [
                {
                    "seam_id": "returned", "owner": owner, "kind": "return_value",
                    "expression": returned,
                    "evidence_record": {"static_limitations": []}
                },
                {
                    "seam_id": "field", "owner": owner, "kind": "field_construction",
                    "expression": field,
                    "evidence_record": {"static_limitations": [{
                        "stage": "discriminate", "state": "weak", "category": category
                    }]}
                }
            ]
        });
        let judge = |expression: &str, present| {
            expected_limitation_violations(
                "nested field",
                &report,
                owner,
                expression,
                category,
                present,
            )
        };
        for selector in [field.to_string(), format!("  {field},  ")] {
            let violations = judge(&selector, true);
            assert!(violations.is_empty(), "{violations:?}");
            assert_eq!(judge(&selector, false).len(), 1);
        }
        assert!(judge(returned, false).is_empty());
        assert_eq!(judge(returned, true).len(), 1);
        assert!(!judge(&format!("{field},,"), true).is_empty());
        let mut with_comma = report.clone();
        with_comma["seams"][1]["expression"] = json!(format!("  {field},  "));
        let violations = expected_limitation_violations(
            "field with comma",
            &with_comma,
            owner,
            field,
            category,
            true,
        );
        assert!(violations.is_empty(), "{violations:?}");
        let return_only = json!({"seams": [report["seams"][0]]});
        let missing = expected_limitation_violations(
            "missing field",
            &return_only,
            owner,
            field,
            category,
            false,
        );
        assert!(!missing.is_empty());
        let empty_expression = json!({"seams": [{
            "seam_id": "empty", "owner": owner, "expression": "",
            "evidence_record": {"static_limitations": []}
        }]});
        for selector in ["", " ", ",", " , "] {
            let malformed = expected_limitation_violations(
                "empty expression",
                &empty_expression,
                owner,
                selector,
                category,
                false,
            );
            assert!(!malformed.is_empty());
        }
    }

    #[test]
    fn named_limitation_cases_require_explicit_presence_and_a_live_subject() -> Result<(), String> {
        let mut assertion = json!({
            "type": "expected_repo_seam_limitation",
            "owner": "src/lib.rs::check", "expression": "a > b",
            "category": "rust_framework_oracle_unresolved"
        });
        if super::super::evidence_promotion_parse_assertion("field", 0, &assertion).is_ok() {
            return Err("missing `present` must be rejected".to_string());
        }
        assertion["present"] = json!("true");
        if super::super::evidence_promotion_parse_assertion("field", 0, &assertion).is_ok() {
            return Err("non-boolean `present` must be rejected".to_string());
        }
        assertion["present"] = json!(true);
        super::super::evidence_promotion_parse_assertion("field", 0, &assertion)?;
        let mut case = json!({"id": "field", "assertions": [assertion]});
        let mut missing = Vec::new();
        assert!(repo_seam_cases(&[case.clone()], &mut missing).is_empty());
        assert_eq!(missing.len(), 1);
        case["source_report"] = json!("reports/field.json");
        case["report_subject"] = json!("subjects/field");
        let mut valid = Vec::new();
        assert_eq!(repo_seam_cases(&[case], &mut valid).len(), 1);
        assert!(valid.is_empty());
        Ok(())
    }

    /// A report whose `content_sha256` is computed the producer's way.
    fn sealed_report(extra_stamp: &str) -> String {
        let template = format!(
            "{{\n  \"artifact\": {{\"canonicalization\": \"raw_json_placeholder_v1\", \"content_sha256\": \"{CONTENT_DIGEST_PLACEHOLDER}\"}},\n  \"stamp\": \"{extra_stamp}\"\n}}\n"
        );
        let digest = format!("sha256:{:x}", Sha256::digest(template.as_bytes()));
        template.replace(CONTENT_DIGEST_PLACEHOLDER, &digest)
    }

    #[test]
    fn a_sealed_report_verifies_and_a_hand_edit_of_a_stamp_does_not() {
        let sealed = sealed_report("1.138");
        assert_eq!(report_digest_problem("r.json", &sealed), None);
        // The #12368 failure: a producer stamp changed, the digest left alone.
        let edited = sealed.replace("1.138", "1.139");
        let problem = report_digest_problem("r.json", &edited);
        assert!(
            problem
                .as_deref()
                .is_some_and(|text| text.contains("edited after it was generated")),
            "{problem:?}"
        );
        // Restoring the stamp restores the pass.
        assert_eq!(
            report_digest_problem("r.json", &edited.replace("1.139", "1.138")),
            None
        );
    }

    #[test]
    fn an_unknown_canonicalization_or_non_json_report_is_not_a_pass() {
        let other =
            r#"{"artifact": {"canonicalization": "other_v2", "content_sha256": "sha256:ab"}}"#;
        let problem = report_digest_problem("r.json", other);
        assert!(
            problem
                .as_deref()
                .is_some_and(|text| text.contains("unknown")),
            "{problem:?}"
        );
        assert!(report_digest_problem("r.json", "not json").is_some());
        // No digest claim, no problem: such a file asserts nothing to verify.
        assert_eq!(report_digest_problem("r.json", r#"{"seams": []}"#), None);
        assert_eq!(
            report_digest_problem("r.json", r#"{"artifact": {"generated_at": "unix_ms:1"}}"#),
            None
        );
    }

    fn capture(stamped: bool) -> Value {
        if stamped {
            json!({"artifact": {"content_sha256": "sha256:ab"}, "source_subject": {"corpus": {}}})
        } else {
            json!({"artifact": {"generated_at": "unix_ms:1"}, "source_subject": {"corpus": {}}})
        }
    }

    fn stamp_violations(reports: &[(&str, Value)], exempt: &[&str]) -> Vec<String> {
        let reports: Vec<(String, Value)> = reports
            .iter()
            .map(|(label, report)| ((*label).to_string(), report.clone()))
            .collect();
        let exemptions: BTreeMap<String, String> = exempt
            .iter()
            .map(|label| ((*label).to_string(), "pre-stamp capture".to_string()))
            .collect();
        let mut violations = Vec::new();
        stamp_problems(&reports, &exemptions, &mut violations);
        violations
    }

    #[test]
    fn deleting_the_digest_from_a_capture_fails_unless_it_is_exempt() {
        // The #12745 evasion: the field is removed, the file still reads as a capture.
        let deleted = stamp_violations(&[("a.json", capture(false))], &[]);
        assert!(
            deleted.len() == 1
                && deleted[0].contains("a.json")
                && deleted[0].contains("content_sha256"),
            "{deleted:?}"
        );
        // Removing the `artifact` block too leaves the corpus identity to judge.
        let no_artifact = json!({"source_subject": {"corpus": {}}});
        assert_eq!(stamp_violations(&[("b.json", no_artifact)], &[]).len(), 1);
        // A stamped capture, an exempt unstamped one and a trimmed projection pass.
        assert!(stamp_violations(&[("c.json", capture(true))], &[]).is_empty());
        assert!(stamp_violations(&[("d.json", capture(false))], &["d.json"]).is_empty());
        let projection = json!({"scope": {}, "seams": []});
        assert!(stamp_violations(&[("e.json", projection)], &[]).is_empty());
    }

    #[test]
    fn a_required_capture_cannot_lose_every_marker() {
        let corpus = json!({"report_digest_required": ["a.json", "gone.json", ""]});
        let stripped = json!({"scope": {}, "seams": []});
        let reports = vec![("a.json".to_string(), stripped)];
        let mut violations = Vec::new();
        required_digest_problems(&corpus, &reports, &mut violations);
        assert_eq!(violations.len(), 3, "{violations:?}");
        // A missing key or a non-array value disables nothing silently.
        for bad in [json!({}), json!({"report_digest_required": {}})] {
            let mut missing = Vec::new();
            required_digest_problems(&bad, &[], &mut missing);
            assert_eq!(missing.len(), 1, "{missing:?}");
        }
        // A stamped capture left off the list is a violation.
        let unlisted = vec![("new.json".to_string(), capture(true))];
        let mut off_list = Vec::new();
        required_digest_problems(
            &json!({"report_digest_required": []}),
            &unlisted,
            &mut off_list,
        );
        assert!(
            off_list.len() == 1 && off_list[0].contains("not in `report_digest_required`"),
            "{off_list:?}"
        );
        // The same report with its digest passes.
        let stamped = vec![("a.json".to_string(), capture(true))];
        let mut clean = Vec::new();
        required_digest_problems(
            &json!({"report_digest_required": ["a.json"]}),
            &stamped,
            &mut clean,
        );
        assert!(clean.is_empty(), "{clean:?}");
    }

    #[test]
    fn a_declared_family_name_needs_a_regenerating_case_or_a_pinned_capture() {
        let hand_written = json!({"scope": {}, "seams": []});
        let name = "fixtures/x/reports/rust-inherent-pad.json";
        let run = |report: &Value, regenerable: &[&str], pinned: &[&str]| {
            let mut violations = Vec::new();
            declared_family_problems(
                &[(name.to_string(), report.clone())],
                &regenerable
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect::<Vec<_>>(),
                &pinned.iter().map(|s| (*s).to_string()).collect::<Vec<_>>(),
                &mut violations,
            );
            violations
        };
        // An unreferenced marker-less file borrowing the name fails.
        let failed = run(&hand_written, &[], &[]);
        assert!(
            failed.len() == 1 && failed[0].contains("#12859"),
            "{failed:?}"
        );
        // A pin does not launder a file that is not a full capture.
        assert_eq!(run(&hand_written, &[], &[name]).len(), 1);
        // A regenerating case, or a pinned full capture, satisfies it.
        assert!(run(&hand_written, &[name], &[]).is_empty());
        assert!(run(&capture(true), &[], &[name]).is_empty());
        // A name outside the family is not this rule's business.
        let mut other = Vec::new();
        declared_family_problems(
            &[("a/reports/rust-matches-x.json".to_string(), hand_written)],
            &[],
            &[],
            &mut other,
        );
        assert!(other.is_empty());
    }

    #[test]
    fn a_stale_exemption_fails() {
        let stamped = stamp_violations(&[("a.json", capture(true))], &["a.json"]);
        assert!(
            stamped
                .iter()
                .any(|text| text.contains("remove the exemption")),
            "{stamped:?}"
        );
        let missing = stamp_violations(&[], &["gone.json"]);
        assert!(
            missing
                .iter()
                .any(|text| text.contains("names no committed capture")),
            "{missing:?}"
        );
    }

    #[test]
    fn a_malformed_exemption_entry_is_a_violation() {
        let corpus = json!({"report_digest_exemptions": [
            {"report": "a.json", "reason": "  "},
            {"report": "b.json", "reason": "why"},
            {"report": "b.json", "reason": "again"},
        ]});
        let mut violations = Vec::new();
        let read = read_digest_exemptions(&corpus, &mut violations);
        assert_eq!(read.len(), 1);
        assert_eq!(violations.len(), 2, "{violations:?}");
    }

    #[test]
    fn an_unchanged_capture_has_no_differences() {
        let committed = report("strongly_gripped", "yes", "strong");
        let mut regenerated = committed.clone();
        // Fields outside the judged set are free to move between captures.
        regenerated["seams"][0]["seam_id"] = json!("b2");
        regenerated["artifact"] = json!({"generated_at": "unix_ms:2"});
        assert!(compare_reports("case", &committed, &regenerated, CURRENT_GENERATION).is_empty());
    }

    #[test]
    fn a_changed_grip_class_stage_or_related_oracle_is_a_difference() {
        let committed = report("strongly_gripped", "yes", "strong");
        for (fresh, needle) in [
            (report("weakly_gripped", "yes", "strong"), "grip_class"),
            (
                report("strongly_gripped", "unknown", "strong"),
                "stage states",
            ),
            // The #12060 shape: the seam class holds while the published
            // oracle of a related test changes.
            (report("strongly_gripped", "yes", "none"), "related tests"),
        ] {
            let found = compare_reports("case", &committed, &fresh, CURRENT_GENERATION);
            assert_eq!(found.len(), 1, "{needle}: {found:?}");
            assert!(found[0].contains(needle), "{needle}: {found:?}");
        }
    }

    #[test]
    fn a_changed_owner_expression_or_test_location_is_a_difference() {
        let committed = report("strongly_gripped", "yes", "strong");
        type Edit = fn(&mut Value);
        let edits: [(&str, Edit); 4] = [
            ("owner", |r| {
                r["seams"][0]["owner"] = json!("src/lib.rs::other")
            }),
            ("expression", |r| {
                r["seams"][0]["expression"] = json!("a >= b")
            }),
            ("related tests", |r| {
                r["seams"][0]["related_tests"][0]["line"] = json!(99)
            }),
            ("related tests", |r| {
                r["seams"][0]["related_tests"][0]["file"] = json!("tests/moved.rs")
            }),
        ];
        for (needle, edit) in edits {
            let mut fresh = committed.clone();
            edit(&mut fresh);
            let found = compare_reports("case", &committed, &fresh, CURRENT_GENERATION);
            assert_eq!(found.len(), 1, "{needle}: {found:?}");
            assert!(found[0].contains(needle), "{needle}: {found:?}");
        }
    }

    #[test]
    fn a_seam_present_on_only_one_side_is_a_difference() {
        let committed = report("strongly_gripped", "yes", "strong");
        let mut empty = committed.clone();
        empty["seams"] = json!([]);
        let gone = compare_reports("case", &committed, &empty, CURRENT_GENERATION);
        assert_eq!(gone.len(), 1, "{gone:?}");
        assert!(gone[0].contains("no longer produces"), "{gone:?}");
        let added = compare_reports("case", &empty, &committed, CURRENT_GENERATION);
        assert_eq!(added.len(), 1, "{added:?}");
        assert!(added[0].contains("does not carry"), "{added:?}");
    }

    #[test]
    fn a_report_without_seams_is_an_error_not_a_pass() {
        let committed = report("strongly_gripped", "yes", "strong");
        let found = compare_reports(
            "case",
            &committed,
            &json!({"findings": []}),
            CURRENT_GENERATION,
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("no `seams` array"), "{found:?}");
    }

    /// The #14555 shape: the flat `evidence` map is a projection, so a weakly
    /// gripped seam reads `discriminate: weak` there while the record says
    /// `yes`. Both sides keep that divergence; only the record's summary moves.
    fn with_evidence_path(report: &mut Value, summary: &str) {
        report["seams"][0]["evidence"]["discriminate"] = json!("weak");
        report["seams"][0]["evidence_record"] = json!({
            "evidence_path": {
                "discriminate": {
                    "state": "yes",
                    "confidence": "medium",
                    "summary": summary
                }
            }
        });
    }

    #[test]
    fn a_changed_evidence_path_summary_is_a_difference_when_judged() {
        let mut committed = report("weakly_gripped", "yes", "strong");
        at_generation(&mut committed, CURRENT_GENERATION);
        with_evidence_path(
            &mut committed,
            "Strongest oracle for seam kind `predicate_boundary` is `strong` (kind-match true)",
        );
        let mut fresh = committed.clone();
        with_evidence_path(
            &mut fresh,
            "Strongest oracle for seam kind `predicate_boundary` is `weak` (kind-match false)",
        );
        let found = compare_reports("case", &committed, &fresh, CURRENT_GENERATION);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("evidence_path"), "{found:?}");
        assert!(found[0].contains("discriminate"), "{found:?}");
        // The flat map is identical on both sides, so a comparison that read it
        // instead of the record would find nothing to report.
        assert_eq!(
            committed["seams"][0]["evidence"], fresh["seams"][0]["evidence"],
            "the flat map must not be what moved"
        );
    }

    #[test]
    fn a_changed_evidence_path_summary_is_tolerated_for_a_pinned_capture() {
        let mut committed = report("weakly_gripped", "yes", "strong");
        at_generation(&mut committed, "1.176");
        with_evidence_path(&mut committed, "committed summary");
        let mut fresh = committed.clone();
        with_evidence_path(&mut fresh, "regenerated summary");
        assert!(
            compare_reports("case", &committed, &fresh, CURRENT_GENERATION).is_empty(),
            "a capture held at an older generation must stay tolerated"
        );
    }

    #[test]
    fn a_malformed_evidence_path_is_a_violation_not_a_pass() {
        let mut committed = report("strongly_gripped", "yes", "strong");
        at_generation(&mut committed, CURRENT_GENERATION);
        let mut fresh = committed.clone();
        fresh["seams"][0]["evidence_record"] = json!({
            "evidence_path": [{"stage": "discriminate", "summary": "an array, not an object"}]
        });
        let found = compare_reports("case", &committed, &fresh, CURRENT_GENERATION);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("malformed evidence_record.evidence_path"),
            "{found:?}"
        );
    }

    #[test]
    fn a_non_string_evidence_path_field_is_a_violation_not_a_pass() {
        let mut committed = report("strongly_gripped", "yes", "strong");
        at_generation(&mut committed, CURRENT_GENERATION);
        let mut fresh = committed.clone();
        fresh["seams"][0]["evidence_record"] = json!({
            "evidence_path": {
                "discriminate": {
                    "state": "yes",
                    "confidence": "medium",
                    "summary": {"nested": "an object, not a string"}
                }
            }
        });
        let found = compare_reports("case", &committed, &fresh, CURRENT_GENERATION);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("non-string evidence_path `summary`"),
            "{found:?}"
        );
    }

    #[test]
    fn a_pinned_capture_with_a_malformed_evidence_path_stays_tolerated() {
        let mut committed = report("strongly_gripped", "yes", "strong");
        at_generation(&mut committed, "1.176");
        let mut fresh = committed.clone();
        fresh["seams"][0]["evidence_record"] = json!({
            "evidence_path": [{"stage": "discriminate", "summary": "an array, not an object"}]
        });
        assert!(
            compare_reports("case", &committed, &fresh, CURRENT_GENERATION).is_empty(),
            "a pin tolerates the capture whole, including a shape the current analyzer rejects"
        );
    }

    #[test]
    fn an_absent_evidence_path_is_tolerated() {
        let mut committed = report("strongly_gripped", "yes", "strong");
        at_generation(&mut committed, CURRENT_GENERATION);
        let mut fresh = committed.clone();
        fresh["seams"][0]["evidence_record"] = json!({"static_limitations": []});
        assert!(
            compare_reports("case", &committed, &fresh, CURRENT_GENERATION).is_empty(),
            "absence is not staleness"
        );
    }

    /// The switch reads the analyzer's own constant, so a capture recorded at
    /// the generation in this tree is judged and one recorded at any other is
    /// not. This is the oracle the caller lacked: forcing the comparison off
    /// reds `a_changed_evidence_path_summary_is_a_difference_when_judged`.
    #[test]
    fn the_generation_switch_follows_the_analyzers_constant() -> Result<(), String> {
        let source = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/ripr/src/analysis/seam_cache.rs"
        ))
        .map_err(|error| format!("the analyzer source is in this tree: {error}"))?;
        let current = super::super::report_cache_schema::current_cache_schema_version(&source)?;
        let mut at_current = report("strongly_gripped", "yes", "strong");
        at_generation(&mut at_current, &current);
        assert!(super::super::report_cache_schema::judges_evidence_path(
            &at_current,
            &current
        )?);
        let mut pinned = at_current.clone();
        at_generation(&mut pinned, "1.0");
        assert!(!super::super::report_cache_schema::judges_evidence_path(
            &pinned, &current
        )?);
        Ok(())
    }

    #[test]
    fn regenerable_records_require_corpus_provenance() {
        let fresh = report("strongly_gripped", "yes", "strong");
        let mut committed = fresh.clone();
        for version in ["1.176", CURRENT_GENERATION] {
            at_generation(&mut committed, version);
            assert!(compare_reports("case", &committed, &fresh, CURRENT_GENERATION).is_empty());
        }
        committed["source_subject"] = json!({});
        let found = compare_reports("case", &committed, &fresh, CURRENT_GENERATION);
        assert_eq!(
            found,
            [
                "case: committed report: regenerable capture requires `source_subject.corpus.cache_schema_version` to check currentness"
            ]
        );
    }

    #[test]
    fn a_repo_seam_case_must_name_a_regenerable_subject() {
        let pinned = |extra: Value| {
            let mut case = json!({
                "id": "c",
                "source_report": "fixtures/x/report.json",
                "assertions": [{"type": "expected_repo_seam_grip"}]
            });
            if let (Some(case), Some(extra)) = (case.as_object_mut(), extra.as_object()) {
                case.extend(extra.clone());
            }
            case
        };
        let mut violations = Vec::new();
        let found = repo_seam_cases(&[pinned(json!({}))], &mut violations);
        assert!(found.is_empty());
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].contains("report_subject"), "{violations:?}");

        let mut violations = Vec::new();
        let found = repo_seam_cases(
            &[pinned(json!({"report_subject": "fixtures/x/subject"}))],
            &mut violations,
        );
        assert!(violations.is_empty(), "{violations:?}");
        assert_eq!(found.len(), 1);

        // A related-test-only case reads the same stored capture, so it needs a
        // subject too (#12188).
        let related_only = json!({
            "id": "r",
            "source_report": "fixtures/x/report.json",
            "assertions": [{"type": "expected_repo_seam_related_test"}]
        });
        let mut violations = Vec::new();
        assert!(repo_seam_cases(&[related_only], &mut violations).is_empty());
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(
            violations[0].contains("expected_repo_seam_related_test"),
            "{violations:?}"
        );

        // A case that pins no repo seam is not subject to the rule.
        let other = json!({"id": "o", "assertions": [{"type": "must_not_promote"}]});
        let mut violations = Vec::new();
        assert!(repo_seam_cases(&[other], &mut violations).is_empty());
        assert!(violations.is_empty(), "{violations:?}");
    }

    fn seam_at(column: u64, kind: &str, expression: &str) -> Value {
        json!({
            "seam_id": format!("{column}-{expression}"),
            "file": "src/lib.rs", "line": 4, "column": column, "kind": kind,
            "owner": "src/lib.rs::ship", "expression": expression,
            "grip_class": "weakly_gripped", "evidence": {"reach": "yes"}
        })
    }

    fn selected(seams: &[Value], expression: &str) -> Vec<String> {
        seams_selected_by(seams, "src/lib.rs::ship", expression)
            .into_iter()
            .map(|seam| string_field(seam, "expression"))
            .collect()
    }

    /// #16996: a one-line compound condition and its first comparison share
    /// one position; the comparison's selector names the comparison only.
    #[test]
    fn selector_skips_a_same_position_seam_enclosing_the_selected_one() {
        let seams = [
            seam_at(8, "predicate_boundary", "cents >= LIMIT"),
            seam_at(8, "predicate_boundary", "cents >= LIMIT && !express"),
            seam_at(5, "return_value", "return cents >= LIMIT && !express"),
        ];
        assert_eq!(
            selected(&seams, "cents >= LIMIT"),
            ["cents >= LIMIT", "return cents >= LIMIT && !express"],
            "the enclosing same-position predicate is its own seam; another kind still matches"
        );
        assert_eq!(
            selected(&seams, "&& !express"),
            [
                "cents >= LIMIT && !express",
                "return cents >= LIMIT && !express"
            ],
            "a selector only the enclosing seam holds still selects it"
        );
    }

    /// Two seams sharing a position must not collide in the staleness key
    /// (#16996): the expression tells them apart, and a dropped enclosing
    /// seam reads as a changed seam set.
    #[test]
    fn same_position_seams_are_judged_separately() -> Result<(), String> {
        let mut committed = report("weakly_gripped", "yes", "strong");
        let mut outer = committed["seams"][0].clone();
        outer["expression"] = json!("a > b && c");
        if let Some(seams) = committed["seams"].as_array_mut() {
            seams.push(outer);
        }
        let judged = judged_seams(&committed, true)?;
        if judged.len() != 2 {
            return Err(format!("expected two judged seams, got {}", judged.len()));
        }
        let regenerated = report("weakly_gripped", "yes", "strong");
        let violations = compare_reports("case", &committed, &regenerated, CURRENT_GENERATION);
        if !violations
            .iter()
            .any(|violation| violation.contains("a > b && c"))
        {
            return Err(format!(
                "a dropped same-position seam must be named, got {violations:?}"
            ));
        }
        Ok(())
    }

    /// A capture sealed the way the producer seals it, with `root` spelled as
    /// the given host would spell it.
    fn host_capture(root: &str) -> String {
        let text = format!(
            "{{\n  \"artifact\": {{\"canonicalization\":\"{CONTENT_DIGEST_CANONICALIZATION}\",\"analysis\":{{\"worktree\":\"unavailable\"}},\"content_sha256\":\"{CONTENT_DIGEST_PLACEHOLDER}\",\"repository\":{{\"head\":\"unavailable\",\"root\":{}}}}},\n  \"seams\": []\n}}\n",
            serde_json::Value::String(root.to_string())
        );
        let digest = format!("sha256:{:x}", Sha256::digest(text.as_bytes()));
        text.replacen(CONTENT_DIGEST_PLACEHOLDER, &digest, 1)
    }

    /// #16118/#16148: the same subject captured on a POSIX and a Windows host
    /// becomes byte-identical and still verifies once its root is portable.
    #[test]
    fn a_recaptured_root_is_host_independent_and_still_sealed() -> Result<(), String> {
        let subject = "fixtures/evidence-promotion-honesty-corpus/repo-exposure-subjects/x";
        let posix = host_capture("/tmp/ripr-honesty-recapture-1/subject");
        // Joined at run time so the source holds no machine path.
        let windows = host_capture(&["D:", "scratch", "subject"].join("\\"));
        assert_ne!(posix, windows, "fixture premise: the raw captures differ");
        assert_eq!(report_digest_problem("posix", &posix), None);
        assert_eq!(report_digest_problem("windows", &windows), None);
        let from_posix = portable_capture("posix", &posix, subject)?;
        let from_windows = portable_capture("windows", &windows, subject)?;
        assert_eq!(from_posix, from_windows);
        assert_eq!(report_digest_problem("portable", &from_posix), None);
        let report: Value = serde_json::from_str(&from_posix).map_err(|e| e.to_string())?;
        assert_eq!(report["artifact"]["repository"]["root"], subject);
        Ok(())
    }

    #[test]
    fn a_hand_edited_or_ambiguous_capture_is_not_resealed() {
        let subject = "fixtures/x";
        // A capture edited after the producer sealed it stays refused.
        let edited = host_capture("/tmp/a").replace("\"seams\": []", "\"seams\": [1]");
        let refusal = portable_capture("edited", &edited, subject).err();
        assert!(
            refusal
                .as_deref()
                .is_some_and(|refusal| refusal.contains("edited after it was generated")),
            "{refusal:?}"
        );
        // A second field holding the root makes the rewrite ambiguous.
        let doubled = host_capture("/tmp/a").replace(
            "\"seams\": []",
            "\"seams\": [], \"other\": {\"root\":\"/tmp/a\"}",
        );
        let text = doubled.clone();
        let report: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let stored = report["artifact"]["content_sha256"].as_str().unwrap_or("");
        let placeholder = text.replacen(stored, CONTENT_DIGEST_PLACEHOLDER, 1);
        let resealed = placeholder.replacen(
            CONTENT_DIGEST_PLACEHOLDER,
            &format!("sha256:{:x}", Sha256::digest(placeholder.as_bytes())),
            1,
        );
        assert_eq!(report_digest_problem("doubled", &resealed), None);
        let refusal = portable_capture("doubled", &resealed, subject).err();
        assert!(
            refusal
                .as_deref()
                .is_some_and(|refusal| refusal.contains("exactly one")),
            "{refusal:?}"
        );
    }

    /// #17169: a capture that read an enclosing checkout carries its head and
    /// worktree state, which change per checkout and commit; it must not be
    /// re-sealed as portable.
    #[test]
    fn a_capture_that_saw_a_checkout_head_is_not_resealed() {
        for (field, leaked) in [
            ("\"head\":\"unavailable\"", "\"head\":\"03d9eee9\""),
            ("\"worktree\":\"unavailable\"", "\"worktree\":\"dirty\""),
        ] {
            let text = host_capture("/tmp/a").replacen(field, leaked, 1);
            let report: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let stored = report["artifact"]["content_sha256"].as_str().unwrap_or("");
            let placeholder = text.replacen(stored, CONTENT_DIGEST_PLACEHOLDER, 1);
            let sealed = placeholder.replacen(
                CONTENT_DIGEST_PLACEHOLDER,
                &format!("sha256:{:x}", Sha256::digest(placeholder.as_bytes())),
                1,
            );
            assert_eq!(report_digest_problem("leaked", &sealed), None, "{leaked}");
            let refusal = portable_capture("leaked", &sealed, "fixtures/x").err();
            assert!(
                refusal
                    .as_deref()
                    .is_some_and(|refusal| refusal.contains("not portable")),
                "{leaked}: {refusal:?}"
            );
        }
    }

    /// A pinned capture is refused before anything is built or written, so
    /// the pin and the committed report stay consistent; an unpinned one
    /// passes this check.
    #[test]
    fn a_pinned_capture_is_not_recaptured() -> Result<(), String> {
        let corpus_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../fixtures/evidence-promotion-honesty-corpus/corpus.json"
        );
        let corpus = read_evidence_promotion_corpus(Path::new(corpus_path))?;
        let pinned = "fixtures/evidence-promotion-honesty-corpus/reports/rust-repo-exposure-identical-inline-arms.json";
        let refusal = pinned_refusal(&corpus, pinned);
        assert!(
            refusal
                .as_deref()
                .is_some_and(|refusal| refusal.contains("remove that pin")),
            "{refusal:?}"
        );
        assert_eq!(
            pinned_refusal(
                &corpus,
                "fixtures/evidence-promotion-honesty-corpus/reports/rust-repo-owner-value-masked.json"
            ),
            None
        );
        let synthetic = json!({"report_cache_schema_pins": [
            {"report": "r.json", "cache_schema_version": "1.1", "reason": "held"}
        ]});
        assert!(pinned_refusal(&synthetic, "r.json").is_some());
        assert_eq!(pinned_refusal(&synthetic, "other.json"), None);
        Ok(())
    }
}
