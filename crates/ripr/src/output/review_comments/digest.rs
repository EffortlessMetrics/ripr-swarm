//! Distinguish findings on changed lines from repository context in PR summaries.
use serde_json::Value;

pub(crate) fn outside_changed_lines(row: &Value) -> bool {
    row["summary_reason"] == super::SUMMARY_REASON_NO_SAFE_PLACEMENT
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

fn limitation_on_changed_line(row: &Value) -> Option<bool> {
    let placed = row["on_changed_line"].as_bool()?;
    if placed
        && (row["file"].as_str().is_none_or(str::is_empty)
            || row["line"].as_u64().unwrap_or(0) == 0)
    {
        return None;
    }
    Some(placed)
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

pub(crate) struct ReviewDigest<'a> {
    pub(crate) changed: Vec<&'a Value>,
    pub(crate) context: usize,
    pub(crate) unverified: u64,
    pub(crate) limited: Vec<&'a Value>,
    pub(crate) bounded: bool,
    pub(crate) complete: bool,
    /// The pull request changed preview-language files this report does not
    /// list, so empty lists are not a clean result for them (#17884).
    pub(crate) preview_unlisted: bool,
}

impl<'a> ReviewDigest<'a> {
    pub(crate) fn read(report: &'a Value) -> Self {
        let mut changed = Vec::new();
        let mut context = 0;
        let mut unverified = unlisted_count(report);
        for bucket in ["comments", "summary_only"] {
            let listed = rows(report, bucket);
            for row in listed {
                if outside_changed_lines(row) {
                    context += 1;
                } else if exact_changed_line(row) {
                    changed.push(row);
                } else {
                    unverified = unverified.saturating_add(1);
                }
            }
        }
        for row in rows(report, "suppressed")
            .iter()
            .filter(|row| row["reason"] == "static_limitation")
        {
            match limitation_on_changed_line(row) {
                Some(true) => {}
                Some(false) => context += 1,
                _ => unverified = unverified.saturating_add(1),
            }
        }
        Self {
            changed,
            context,
            unverified,
            limited: changed_limitations(report).collect(),
            bounded: bounded_report(report),
            complete: report["analysis_outcome"]["analysis_complete"] == true
                && report["comments"].is_array(),
            preview_unlisted: preview_files_unlisted(report),
        }
    }

    /// The analysis finished, whole, with no row and no caveat about the
    /// changed lines this report covers. Repository context (seams in
    /// unchanged code near the change) does not count: the reader is
    /// reviewing this pull request's changes (#17806).
    fn nothing_listed(&self) -> bool {
        self.complete
            && !self.bounded
            && self.changed.is_empty()
            && self.limited.is_empty()
            && self.unverified == 0
    }

    pub(crate) fn is_clean(&self) -> bool {
        self.nothing_listed() && !self.preview_unlisted
    }

    /// No row to show, yet not clean: the only caveat is the changed
    /// preview-language files the report leaves out.
    pub(crate) fn only_preview_unlisted(&self) -> bool {
        self.nothing_listed() && self.preview_unlisted
    }

    pub(crate) fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if self.unverified > 0 {
            notes.push(format!(
                "{} item(s) lack verified changed-line placement. Inspect the full report.",
                self.unverified
            ));
        }
        if self.bounded {
            notes.push("RIPR stopped before listing every finding for this change (an item limit or time budget), so this list may be incomplete. See the full report.".into());
        }
        if self.preview_unlisted {
            notes.push(PREVIEW_UNLISTED_NOTE.into());
        }
        if !self.complete {
            notes.push("The analysis did not complete or its report is unreadable for this revision, so this is not a clean result.".into());
        }
        notes
    }

    /// One plain line for repository context. Callers print it after the
    /// changed-line findings: it is not about the changed lines (#17806).
    pub(crate) fn context_note(&self) -> Option<String> {
        match self.context {
            0 => None,
            1 => Some("RIPR also noted 1 spot in unchanged code near this change; it is in the full report.".into()),
            n => Some(format!("RIPR also noted {n} spots in unchanged code near this change; they are in the full report.")),
        }
    }
}
