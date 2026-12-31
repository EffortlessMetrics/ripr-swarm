//! Classify review-comment report rows by changed-line placement and limitation evidence.
use super::super::SUMMARY_REASON_NO_SAFE_PLACEMENT;
use serde_json::Value;

pub(crate) fn outside_changed_lines(row: &Value) -> bool {
    row["summary_reason"] == SUMMARY_REASON_NO_SAFE_PLACEMENT
        || (displaced_placement(row) && !placed_inside_seam(row))
}

fn displaced_placement(row: &Value) -> bool {
    matches!(
        row.pointer("/placement/mode").and_then(Value::as_str),
        Some("owner_function_changed_line" | "same_file_changed_line")
    )
}

/// A displaced card whose changed line is a later line of the seam's own
/// multi-line expression: the seam did change, although it starts earlier.
fn placed_inside_seam(row: &Value) -> bool {
    let number = |pointer| row.pointer(pointer).and_then(Value::as_u64);
    let text = |pointer| row.pointer(pointer).and_then(Value::as_str);
    match (
        number("/placement/line").and_then(|line| usize::try_from(line).ok()),
        number("/seam/line").and_then(|line| usize::try_from(line).ok()),
        text("/seam/expression"),
    ) {
        (Some(placed), Some(start), Some(expression)) => {
            text("/placement/path") == text("/seam/file")
                && crate::app::agent_brief::seam_span_contains(start, expression, placed)
        }
        _ => false,
    }
}

pub(crate) fn exact_changed_line(row: &Value) -> bool {
    (row.pointer("/placement/mode").and_then(Value::as_str) == Some("exact_seam_line")
        || (displaced_placement(row) && placed_inside_seam(row)))
        && row
            .pointer("/placement/line")
            .and_then(Value::as_u64)
            .is_some_and(|n| n > 0)
        && row
            .pointer("/placement/path")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
}

/// A card with no test to suggest: a present `gap_state` other than
/// `actionable` (a static limitation). The annotations print the same card
/// as a notice, not a warning, and the publish plan never posts it inline.
/// A card with no `gap_state` keeps its reading as a gap (#20318).
pub(super) fn offers_no_test(row: &Value) -> bool {
    row.get("gap_state")
        .and_then(Value::as_str)
        .is_some_and(|state| state != "actionable")
}

/// A report rendered by `review-comments --gap-ledger`. Its cards come from
/// a gap ledger, not seams: each is anchored at its record's line with
/// `gap_record_anchor`, and first-pr already reads them as the pull
/// request's changed-line cards. The generated workflow renders one from the
/// pull request's own `check --base` ledger when the diff changed only
/// preview-language files (#17926).
pub(crate) fn gap_ledger_report(report: &Value) -> bool {
    report
        .pointer("/analysis_scope/scope")
        .and_then(Value::as_str)
        == Some("gap_ledger_artifact")
}

pub(super) fn anchored_gap_card(row: &Value) -> bool {
    row.pointer("/placement/mode").and_then(Value::as_str) == Some("gap_record_anchor")
        && row
            .pointer("/placement/line")
            .and_then(Value::as_u64)
            .is_some_and(|n| n > 0)
        && row
            .pointer("/placement/path")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
}

/// `file:line` of a changed-line row: the seam for a seam card, the
/// placement for a gap-ledger card, which carries no seam.
pub(crate) fn row_location(row: &Value) -> (String, u64) {
    let (file, line) = if row.get("seam").is_some_and(Value::is_object) {
        (&row["seam"]["file"], &row["seam"]["line"])
    } else {
        (&row["placement"]["path"], &row["placement"]["line"])
    };
    (
        file.as_str().unwrap_or("unknown").to_owned(),
        line.as_u64().unwrap_or(0),
    )
}

/// The behavior a changed-line row names: `kind in owner`, or the kind
/// alone for a gap-ledger card, which carries no owner field.
pub(crate) fn row_behavior(row: &Value) -> String {
    let kind = row["kind"].as_str().unwrap_or("unknown");
    match row["owner"]
        .as_str()
        .filter(|owner| !owner.trim().is_empty())
    {
        Some(owner) => format!("{kind} in {owner}"),
        None if row.get("seam").is_some_and(Value::is_object) => format!("{kind} in unknown"),
        None => kind.to_owned(),
    }
}

/// A gap record the gap-ledger route did not render as a card, for a reason
/// that leaves the finding open: no repair card or route, ineligible for a
/// PR comment, or past the cap. A duplicate of a rendered card, a record
/// already suppressed, waived or resolved, and a change the tests are read
/// as already observing (`exposed`, #20330) are not open findings.
fn withheld_gap_record(row: &Value) -> bool {
    row.get("gap_id").is_some_and(Value::is_string)
        && row["gap_state"] != crate::domain::EvidenceState::AlreadyObserved.as_str()
        && row["finding"]["classification"] != "exposed"
        && !matches!(
            row["reason"].as_str(),
            Some("duplicate_dedupe_fingerprint" | "policy_state_not_commentable")
        )
}

/// `None` when a suppressed row is not an open limitation; otherwise
/// `Some(Some(true))` on a changed line, `Some(Some(false))` elsewhere and
/// `Some(None)` unplaced. A gap-ledger report's withheld records are this
/// pull request's findings, placed at their record's anchor (#17926).
pub(super) fn limitation_placement(
    report_is_gap_ledger: bool,
    row: &Value,
) -> Option<Option<bool>> {
    if row["reason"] == "static_limitation" {
        return Some(limitation_on_changed_line(row));
    }
    if report_is_gap_ledger && withheld_gap_record(row) {
        let placed = row["file"]
            .as_str()
            .is_some_and(|file| !file.trim().is_empty())
            && row["line"].as_u64().unwrap_or(0) > 0;
        return Some(placed.then_some(true));
    }
    None
}

pub(crate) fn changed_limitations(report: &Value) -> impl Iterator<Item = &Value> {
    let gap_ledger = gap_ledger_report(report);
    rows(report, "suppressed")
        .iter()
        .filter(move |row| limitation_placement(gap_ledger, row) == Some(Some(true)))
}

/// The sentence an annotation prints for a changed-line limitation: the
/// row's own message, or the label for a withheld gap record, whose
/// message is a ledger token.
pub(crate) fn limitation_message(row: &Value) -> Value {
    if row["reason"] != "static_limitation" && withheld_gap_record(row) {
        Value::String(limitation_label(row))
    } else {
        row["message"].clone()
    }
}

pub(crate) fn limitation_label(row: &Value) -> String {
    if let (Some(owner), Some(class)) = (row["owner"].as_str(), row["class"].as_str()) {
        let exposure = crate::output::gap_vocabulary::present_exposure_class(class);
        format!("{exposure} in {owner}")
    } else if row["reason"] != "static_limitation" && withheld_gap_record(row) {
        if let Some(label) = finding_label(&row["finding"]) {
            return label;
        }
        // The row's message is a ledger token, not a sentence.
        "No repair card for this finding; see the gap ledger".to_owned()
    } else {
        row["message"]
            .as_str()
            .unwrap_or("Static evidence is limited")
            .to_owned()
    }
}

/// The class, changed line and possible miss of a withheld preview finding
/// (#20331). Its parts are bounded by the ledger producer; renderers keep it
/// inside a code span or escape it.
fn finding_label(finding: &Value) -> Option<String> {
    let class = finding["classification"].as_str()?;
    let mut label = crate::output::gap_vocabulary::present_exposure_class(class);
    if let Some(owner) = finding["owner"].as_str() {
        label.push_str(&format!(" in {owner}"));
    }
    if let Some(changed) = finding["changed"].as_str() {
        label.push_str(&format!(": `{changed}`"));
    }
    if let Some(may_miss) = finding["may_miss"].as_str() {
        label.push_str(&format!(" - {may_miss}"));
    }
    Some(label)
}

pub(crate) fn has_unplaced_limitation(report: &Value) -> bool {
    let gap_ledger = gap_ledger_report(report);
    rows(report, "suppressed")
        .iter()
        .any(|row| limitation_placement(gap_ledger, row) == Some(None))
}

pub(crate) fn bounded_report(report: &Value) -> bool {
    let scope = &report["analysis_scope"];
    crate::output::gate::discloses_bounded_analysis_document(report)
        || crate::output::gate::discloses_limited_partial_scope(report)
        || ["budget_stopped_seams", "unevaluated_seams"]
            .iter()
            .any(|key| scope.get(*key).is_some_and(|v| v.as_u64() != Some(0)))
        || cap_may_hide_changed_lines(scope)
}

/// How many findings the item limit left out of the report altogether, when
/// one of them may sit on a changed line (#20325). `None` when there is none
/// or the count is unreadable. The flag says the count is a minimum: the
/// analysis also stopped before evaluating every seam.
pub(super) fn cap_omitted_findings(report: &Value) -> Option<(u64, bool)> {
    let scope = &report["analysis_scope"];
    let count = scope["cap_omitted_seams"]
        .as_u64()
        .filter(|count| *count > 0 && cap_may_hide_changed_lines(scope))?;
    let minimum = ["budget_stopped_seams", "unevaluated_seams"]
        .iter()
        .any(|key| {
            scope
                .get(*key)
                .is_some_and(|value| value.as_u64() != Some(0))
        });
    Some((count, minimum))
}

/// A cap that dropped seams hides something from a pull-request reader only
/// when a dropped seam can sit on a changed line (#17806). The producer says
/// so explicitly; a document without that statement keeps the conservative
/// reading that any cap omission may.
pub(crate) fn cap_may_hide_changed_lines(scope: &Value) -> bool {
    scope
        .get("cap_omitted_seams")
        .is_some_and(|v| v.as_u64() != Some(0))
        && scope.get("cap_omitted_seams_may_include_changed_lines") != Some(&Value::Bool(false))
}

pub(crate) fn unlisted_count(report: &Value) -> u64 {
    ["comments", "summary_only", "suppressed"]
        .iter()
        .fold(0_u64, |count, key| {
            let listed = rows(report, key).len() as u64;
            let stated = report["summary"][key].as_u64().unwrap_or(0);
            count.saturating_add(stated.saturating_sub(listed))
        })
}

pub(super) fn limitation_on_changed_line(row: &Value) -> Option<bool> {
    let placed = row["on_changed_line"].as_bool()?;
    if placed
        && (row["file"].as_str().is_none_or(str::is_empty)
            || row["line"].as_u64().unwrap_or(0) == 0)
    {
        return None;
    }
    Some(placed)
}

pub(super) fn rows<'a>(report: &'a Value, key: &str) -> &'a [Value] {
    report[key].as_array().map_or(&[], Vec::as_slice)
}

/// Opens the producer's warning when the pull request changed files in a
/// preview language (Python, TypeScript, JavaScript). The base/head report
/// lists Rust seams only, so its empty lists say nothing about those files
/// (#6832). The producer writes this token and the digest reads it.
pub(crate) const PREVIEW_NOT_PROJECTED: &str = "preview_language_findings_not_projected";

/// True when the report says it left changed preview-language files out.
pub(crate) fn preview_files_unlisted(report: &Value) -> bool {
    rows(report, "warnings").iter().any(|warning| {
        warning["message"]
            .as_str()
            .or_else(|| warning.as_str())
            .is_some_and(|message| message.starts_with(PREVIEW_NOT_PROJECTED))
    })
}

/// Said wherever the digest is shown and preview-language files were left out.
pub(crate) const PREVIEW_UNLISTED_NOTE: &str = "Changed Python, TypeScript or JavaScript files are not covered by this list, so this is not a clean result for them.";

#[cfg(test)]
#[path = "classification_tests.rs"]
mod tests;
