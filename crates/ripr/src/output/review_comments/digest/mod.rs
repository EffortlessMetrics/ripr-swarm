//! Aggregate review digest presentation for PR summaries and CI headlines.
mod classification;

pub(crate) use classification::{
    PREVIEW_NOT_PROJECTED, PREVIEW_UNLISTED_NOTE, bounded_report, changed_limitations,
    exact_changed_line, has_unplaced_limitation, limitation_label, outside_changed_lines,
    preview_files_unlisted, unlisted_count,
};

use classification::limitation_on_changed_line;
use serde_json::Value;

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
            let listed = report[bucket]
                .as_array()
                .map_or(&[] as &[Value], Vec::as_slice);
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
        for row in report["suppressed"]
            .as_array()
            .map_or(&[] as &[Value], Vec::as_slice)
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
