//! Classify review-comment report rows by changed-line placement and limitation evidence.
use super::super::SUMMARY_REASON_NO_SAFE_PLACEMENT;
use serde_json::Value;

pub(crate) fn outside_changed_lines(row: &Value) -> bool {
    row["summary_reason"] == SUMMARY_REASON_NO_SAFE_PLACEMENT
        || matches!(
            row.pointer("/placement/mode").and_then(Value::as_str),
            Some("owner_function_changed_line" | "same_file_changed_line")
        )
}

pub(crate) fn exact_changed_line(row: &Value) -> bool {
    row.pointer("/placement/mode").and_then(Value::as_str) == Some("exact_seam_line")
        && row
            .pointer("/placement/line")
            .and_then(Value::as_u64)
            .is_some_and(|n| n > 0)
        && row
            .pointer("/placement/path")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
}

pub(crate) fn changed_limitations(report: &Value) -> impl Iterator<Item = &Value> {
    rows(report, "suppressed").iter().filter(|row| {
        row["reason"] == "static_limitation" && limitation_on_changed_line(row) == Some(true)
    })
}

pub(crate) fn limitation_label(row: &Value) -> String {
    if let (Some(owner), Some(class)) = (row["owner"].as_str(), row["class"].as_str()) {
        let exposure = crate::output::gap_vocabulary::present_exposure_class(class);
        format!("{exposure} in {owner}")
    } else {
        row["message"]
            .as_str()
            .unwrap_or("Static evidence is limited")
            .to_owned()
    }
}

pub(crate) fn has_unplaced_limitation(report: &Value) -> bool {
    rows(report, "suppressed").iter().any(|row| {
        row["reason"] == "static_limitation" && limitation_on_changed_line(row).is_none()
    })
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

/// A cap that dropped seams hides something from a pull-request reader only
/// when a dropped seam can sit on a changed line (#17806). The producer says
/// so explicitly; a document without that statement keeps the conservative
/// reading that any cap omission may.
fn cap_may_hide_changed_lines(scope: &Value) -> bool {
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

fn rows<'a>(report: &'a Value, key: &str) -> &'a [Value] {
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
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_anchor_requires_positive_line_and_nonempty_path() {
        assert!(!exact_changed_line(&json!({
            "placement": { "mode": "exact_seam_line", "path": "a.rs", "line": 0 }
        })));
        assert!(!exact_changed_line(&json!({
            "placement": { "mode": "exact_seam_line", "path": "  ", "line": 3 }
        })));
        assert!(exact_changed_line(&json!({
            "placement": { "mode": "exact_seam_line", "path": "src/lib.rs", "line": 4 }
        })));
    }

    #[test]
    fn outside_changed_lines_includes_unsafe_and_nearby_modes() {
        assert!(outside_changed_lines(&json!({
            "summary_reason": SUMMARY_REASON_NO_SAFE_PLACEMENT
        })));
        assert!(outside_changed_lines(&json!({
            "placement": { "mode": "same_file_changed_line" }
        })));
        assert!(!outside_changed_lines(&json!({
            "placement": { "mode": "exact_seam_line", "path": "a.rs", "line": 1 }
        })));
    }

    #[test]
    fn limitation_on_changed_line_rejects_placed_without_anchor() {
        let report = json!({
            "suppressed": [{
                "reason": "static_limitation",
                "on_changed_line": true,
                "file": "",
                "line": 0
            }]
        });
        assert!(has_unplaced_limitation(&report));
        assert_eq!(changed_limitations(&report).count(), 0);
    }

    #[test]
    fn bounded_report_respects_cap_may_include_changed_lines_flag() {
        let conservative = json!({ "analysis_scope": { "cap_omitted_seams": 2 } });
        assert!(bounded_report(&conservative));
        let explicit = json!({
            "analysis_scope": {
                "cap_omitted_seams": 2,
                "cap_omitted_seams_may_include_changed_lines": false
            }
        });
        assert!(!bounded_report(&explicit));
    }
}
