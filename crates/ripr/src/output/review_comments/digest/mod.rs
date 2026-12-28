//! Aggregate review digest presentation for PR summaries and CI headlines.
mod classification;
mod unread_files;

pub(crate) use crate::output::cap_omitted_scope::cap_may_hide_changed_lines;
pub(crate) use classification::{
    PREVIEW_NOT_PROJECTED, PREVIEW_UNLISTED_NOTE, bounded_report, changed_limitations,
    exact_changed_line, gap_ledger_report, has_unplaced_limitation, limitation_label,
    limitation_message, outside_changed_lines, preview_files_unlisted, row_behavior, row_location,
    unlisted_count,
};

pub(crate) use unread_files::note as unread_files_note;

use classification::{anchored_gap_card, limitation_placement, offers_no_test, rows};
use serde_json::Value;

/// What the report says about whether its analysis finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Completeness {
    /// The producer recorded a finished analysis.
    Complete,
    /// The producer recorded an analysis that did not finish.
    Incomplete,
    /// A readable report with no analysis outcome: `ripr review-comments`
    /// run without `--check-output` records none (#20520).
    NotRecorded,
    /// The report's card list is not readable.
    Unreadable,
}

pub(crate) struct ReviewDigest<'a> {
    /// Changed-line cards that name a gap in the tests.
    pub(crate) changed: Vec<&'a Value>,
    /// Changed-line cards with no test to suggest (a static limitation).
    /// They are not places where the tests may miss a wrong result, so
    /// they are counted apart from `changed` (#20318).
    pub(crate) no_suggestion: Vec<&'a Value>,
    pub(crate) context: usize,
    pub(crate) unverified: u64,
    pub(crate) limited: Vec<&'a Value>,
    pub(crate) bounded: bool,
    /// Findings the item limit left out of the whole report, and whether
    /// that count is a minimum (#20325).
    cap_omitted: Option<(u64, bool)>,
    pub(crate) complete: bool,
    pub(crate) completeness: Completeness,
    /// Which changed files an otherwise finished analysis did not read.
    unread_files: Option<String>,
    /// The report came from `review-comments --gap-ledger`.
    gap_ledger: bool,
    /// The pull request changed preview-language files this report does not
    /// list, so empty lists are not a clean result for them (#17884).
    pub(crate) preview_unlisted: bool,
}

/// One group of changed-line cards with no test to suggest.
pub(crate) struct NoSuggestion<'a> {
    /// How many, as the start of a sentence.
    pub(crate) count: String,
    pub(crate) first: &'a Value,
    needs_first_test: bool,
}

impl NoSuggestion<'_> {
    /// What to do about the first one, as a sentence without its capital.
    /// `code` quotes the function name for the output it goes to.
    pub(crate) fn next_step(&self, code: impl Fn(&str) -> String) -> String {
        if !self.needs_first_test {
            return "review the change and its tests by hand; the reason is in the full report."
                .to_string();
        }
        let owner = self.first["owner"]
            .as_str()
            .and_then(|owner| owner.rsplit("::").next())
            .map(str::trim)
            .filter(|owner| !owner.is_empty());
        let target = owner.map_or_else(|| "that line".to_string(), code);
        format!("add a test that runs {target}, or check by hand that one already does.")
    }
}

impl<'a> ReviewDigest<'a> {
    pub(crate) fn read(report: &'a Value) -> Self {
        let mut changed = Vec::new();
        let mut no_suggestion = Vec::new();
        let mut context = 0;
        let mut unverified = unlisted_count(report);
        let gap_cards = gap_ledger_report(report);
        for bucket in ["comments", "summary_only"] {
            let listed = rows(report, bucket);
            for row in listed {
                if outside_changed_lines(row) {
                    context += 1;
                } else if exact_changed_line(row) || (gap_cards && anchored_gap_card(row)) {
                    if offers_no_test(row) {
                        no_suggestion.push(row);
                    } else {
                        changed.push(row);
                    }
                } else {
                    unverified = unverified.saturating_add(1);
                }
            }
        }
        for row in rows(report, "suppressed") {
            match limitation_placement(gap_cards, row) {
                None | Some(Some(true)) => {}
                Some(Some(false)) => context += 1,
                Some(None) => unverified = unverified.saturating_add(1),
            }
        }
        let completeness = if !report["comments"].is_array() {
            Completeness::Unreadable
        } else {
            match report["analysis_outcome"]["analysis_complete"].as_bool() {
                Some(true) => Completeness::Complete,
                Some(false) => Completeness::Incomplete,
                None if report.get("analysis_outcome").is_none() => Completeness::NotRecorded,
                None => Completeness::Unreadable,
            }
        };
        Self {
            changed,
            no_suggestion,
            context,
            unverified,
            cap_omitted: classification::cap_omitted_findings(report),
            limited: changed_limitations(report).collect(),
            bounded: bounded_report(report),
            complete: completeness == Completeness::Complete,
            completeness,
            unread_files: unread_files::note(report),
            gap_ledger: gap_cards,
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
            && self.no_suggestion.is_empty()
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
        if let Some((count, minimum)) = self.cap_omitted {
            // The report cannot show these, so do not send the reader there.
            notes.push(format!(
                "RIPR reached its item limit: {}{count} more {} for this change {} neither here nor in the full report, so this list may be incomplete. Fix the listed spots and rerun to see more.",
                if minimum { "at least " } else { "" },
                if count == 1 { "finding" } else { "findings" },
                if count == 1 { "is" } else { "are" },
            ));
        } else if self.bounded {
            notes.push("RIPR stopped before listing every finding for this change (an item limit or time budget), so this list may be incomplete. See the full report.".into());
        }
        if self.preview_unlisted {
            notes.push(PREVIEW_UNLISTED_NOTE.into());
        }
        match self.completeness {
            Completeness::Complete => {}
            Completeness::Incomplete => notes.push(self.unread_files.clone().unwrap_or_else(|| {
                "The analysis did not complete for this revision, so this is not a clean result."
                    .into()
            })),
            Completeness::NotRecorded => {
                let mut note = "This report does not record whether the analysis completed for this revision, so this is not a clean result.".to_string();
                // A gap-ledger report takes its outcome from the ledger, not
                // from `--check-output`.
                if !self.gap_ledger {
                    note.push_str(" To record it, pass the `ripr check --format json` report to `ripr review-comments` with `--check-output`.");
                }
                notes.push(note);
            }
            Completeness::Unreadable => notes.push("The analysis report is unreadable for this revision, so this is not a clean result.".into()),
        }
        notes
    }

    /// The changed-line cards with no test to suggest, in the groups the
    /// reader acts on differently: first the lines no test was found to
    /// reach, where a first test is the next step, then the rest. Empty
    /// groups are left out. No group calls them weak spots (#20318).
    pub(crate) fn no_suggestion_groups(&self) -> Vec<NoSuggestion<'a>> {
        let (unreached, other): (Vec<&Value>, Vec<&Value>) = self
            .no_suggestion
            .iter()
            .copied()
            .partition(|row| row["grip_class"] == "ungripped");
        let spots = |count: usize| match count {
            1 => "1 changed-behavior spot".to_string(),
            n => format!("{n} changed-behavior spots"),
        };
        let mut groups = Vec::new();
        if let Some(first) = unreached.first() {
            groups.push(NoSuggestion {
                count: format!("RIPR found no test that reaches {}", spots(unreached.len())),
                first,
                needs_first_test: true,
            });
        }
        if let Some(first) = other.first() {
            groups.push(NoSuggestion {
                count: format!("RIPR has no test to suggest for {}", spots(other.len())),
                first,
                needs_first_test: false,
            });
        }
        groups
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

    /// The count of listed weak spots. When the report stopped early it is
    /// what the report lists, not the total (#20325).
    pub(crate) fn changed_spots(&self) -> String {
        let count = self.changed.len();
        format!(
            "{}{count} changed-behavior {}",
            if self.bounded { "At least " } else { "" },
            if count == 1 { "spot" } else { "spots" }
        )
    }
}
