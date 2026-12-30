//! `ripr check --format missed-txt` (#13626): one sorted plain-text line per
//! actionable static gap, the shape a `cargo mutants` `missed.txt` reader
//! expects, in `ripr`'s static vocabulary.
//!
//! The selection mirrors the `github` renderer so no second classifier
//! exists: a finding is listed only when it is candidate-actionable
//! (`Finding::is_candidate_actionable`), is not suppressed by an explicit
//! `--suppression-policy`, is not withheld because its changed owner carries
//! `#[mutants::skip]` (#13819), is not severity-`off` for its file, and its class
//! is not `exposed`. The class is the shared owner's wording verbatim; this
//! module claims no runtime mutation outcome.
//!
//! Line shape:
//!
//! ```text
//! path:line:col: <classification> <probe family>: <expression> -> <missing discriminator>
//! ```
//!
//! A leading `# ` line is a comment, not a gap. Comments disclose every state
//! the `github` renderer treats as not clean, through the same shared helpers
//! (`unanalyzed_state_notes`, `complete_outcome_limitation_message`): an
//! incomplete or refused analysis outcome, advisory limitations on a complete
//! one (not the requested-scope note for files the operator left out with
//! `--path`/`--exclude` or a configured pattern, #13894), uncommitted/untracked/ignored working-tree sources, no analysis scope,
//! a complete run that examined no changed source (`nothing_analyzed_message`,
//! #17736), and preview-language files not analyzed. Zero bytes therefore means the run
//! was fully analyzed, scoped, limitation-free and had no listed gap; paths and
//! expressions are only whitespace-collapsed and control-escaped, so a field
//! can itself begin with `# ` and a reader must treat such lines as comments.

use crate::app::CheckOutput;
use crate::config::RiprConfig;
use crate::domain::{ExposureClass, Finding, MISSING_DISCRIMINATOR_VALUE_PREFIX};
use crate::output::github::LIST_EVERY_FINDING;
use crate::output::path::repository_display_path;

/// Render the gap lines for a computed check.
pub(crate) fn render_with_config(output: &CheckOutput, config: &RiprConfig) -> String {
    let suppressed_ids: std::collections::BTreeSet<&str> = output
        .suppression
        .iter()
        .flat_map(|outcome| {
            outcome
                .suppressed
                .iter()
                .map(|entry| entry.finding_id.as_str())
        })
        .collect();
    // #13819: a finding whose changed owner carries `#[mutants::skip]` is
    // withheld the same way and counted under its own reason, as in `github`.
    let withheld_ids: std::collections::BTreeSet<&str> = output
        .owner_opt_outs
        .iter()
        .map(|opt_out| opt_out.finding_id.as_str())
        .collect();
    let mut rows: Vec<GapRow> = output
        .findings
        .iter()
        .filter(|finding| !suppressed_ids.contains(finding.id.as_str()))
        .filter(|finding| !withheld_ids.contains(finding.id.as_str()))
        .filter(|finding| finding.class != ExposureClass::Exposed)
        .filter(|finding| finding.is_candidate_actionable())
        .filter(|finding| {
            config
                .severity_for_file(&finding.probe.location.file)
                .for_exposure(&finding.class)
                .github_annotation_level()
                .is_some()
        })
        .map(|finding| GapRow::new(output, finding))
        .collect();
    rows.sort();
    let mut out = String::new();
    // The not-clean states are owned by the `github` renderer's shared
    // helpers; this module only re-spells them as comment lines.
    match output.analysis_outcome.as_ref() {
        Some(outcome) if !outcome.kind.is_complete() => {
            out.push_str(&format!(
                "# ripr: analysis outcome {}; listed gaps cover only the analyzed scope, and the absence of lines is not a clean result{}\n",
                outcome.kind.as_str(),
                limitation_suffix(outcome)
            ));
        }
        Some(outcome) if outcome.has_advisory_limitations() => {
            out.push_str(&comment_line(
                &crate::output::github::complete_outcome_limitation_message(outcome),
            ));
        }
        _ => {}
    }
    let state_notes = crate::output::github::unanalyzed_state_notes(output);
    // #17736: a complete run that analyzed nothing (an empty diff, no changes,
    // a docs-only diff) is not clean; say so like the `github` warning does.
    let complete = output
        .analysis_outcome
        .as_ref()
        .is_none_or(|outcome| outcome.kind.is_complete());
    if complete
        && state_notes.is_empty()
        && let Some(message) = crate::output::github::nothing_analyzed_message(output)
    {
        out.push_str(&comment_line(&format!("nothing analyzed: {message}")));
    }
    for note in state_notes {
        out.push_str(&comment_line(&format!("{}: {}", note.title, note.message)));
    }
    if let Some(line) = omitted_findings_comment(output, &suppressed_ids, &withheld_ids) {
        out.push_str(&line);
    }
    for row in rows {
        out.push_str(&row.line());
        out.push('\n');
    }
    out
}

/// Findings deliberately left out of the list because they are suppressed
/// by an explicit policy, withheld by an owner opt-out, or are not current
/// obligations of this change
/// (base-side or unresolved evidence). Counting them keeps an empty list from
/// reading as "no gaps" when the run did produce findings (github's #4393
/// denominator rule). Exposed and severity-off findings are not counted:
/// they are not gaps of this change.
fn omitted_findings_comment(
    output: &CheckOutput,
    suppressed_ids: &std::collections::BTreeSet<&str>,
    withheld_ids: &std::collections::BTreeSet<&str>,
) -> Option<String> {
    // A policy suppression wins over an owner opt-out, so each finding is
    // counted once (the `github` denominator's order).
    let suppressed = output
        .findings
        .iter()
        .filter(|finding| suppressed_ids.contains(finding.id.as_str()))
        .count();
    let withheld = output
        .findings
        .iter()
        .filter(|finding| !suppressed_ids.contains(finding.id.as_str()))
        .filter(|finding| withheld_ids.contains(finding.id.as_str()))
        .count();
    let not_current = output
        .findings
        .iter()
        .filter(|finding| !suppressed_ids.contains(finding.id.as_str()))
        .filter(|finding| !withheld_ids.contains(finding.id.as_str()))
        .filter(|finding| !finding.is_candidate_actionable())
        .count();
    if suppressed == 0 && withheld == 0 && not_current == 0 {
        return None;
    }
    let mut parts = Vec::new();
    if suppressed > 0 {
        let policy = output
            .suppression
            .as_ref()
            .map(|outcome| outcome.policy_path.as_str())
            .unwrap_or_default();
        parts.push(format!("{suppressed} suppressed by policy {policy}"));
    }
    if withheld > 0 {
        let reason = output
            .owner_opt_outs
            .first()
            .map(|opt_out| opt_out.reason.as_str())
            .unwrap_or_default();
        parts.push(format!(
            "{withheld} withheld by owner opt-out ({reason}: the changed function or an enclosing scope carries #[mutants::skip])"
        ));
    }
    if not_current > 0 {
        parts.push(format!(
            "{not_current} not current in this change (base-side or unresolved evidence)"
        ));
    }
    Some(comment_line(&format!(
        "{} finding(s) not listed: {}. {LIST_EVERY_FINDING}",
        suppressed + withheld + not_current,
        parts.join("; ")
    )))
}

/// `. Limitation: <kind>: <detail> ...` from the github renderer's shared
/// limitation text, or empty when the outcome names no limitation.
fn limitation_suffix(outcome: &crate::analysis_outcome::AnalysisOutcome) -> String {
    let limitations = crate::output::github::incomplete_outcome_limitations(outcome);
    if limitations.is_empty() {
        String::new()
    } else {
        format!(". {}", single_line(&limitations))
    }
}

fn comment_line(text: &str) -> String {
    format!("# ripr: {}\n", single_line(text))
}

/// Render a refusal as one comment line so the stream is never zero bytes
/// (an empty stream would read as "no gaps") yet no refusal can parse as a
/// `path:line:col:` gap.
pub(crate) fn render_refusal(notice: &crate::core_error::RefusalNotice) -> String {
    let text = format!(
        "run refused: run_status={}; repair_route={}; {}",
        notice.identity, notice.repair_route, notice.message
    );
    format!("# ripr {}\n", single_line(&text))
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct GapRow {
    path: String,
    line: usize,
    column: usize,
    class: &'static str,
    family: &'static str,
    expression: String,
    missing: String,
}

impl GapRow {
    fn new(output: &CheckOutput, finding: &Finding) -> Self {
        let missing = finding
            .activation
            .missing_discriminators
            .first()
            .map(|fact| fact.value.as_str())
            .or_else(|| {
                finding.missing.first().map(|text| {
                    text.strip_prefix(MISSING_DISCRIMINATOR_VALUE_PREFIX)
                        .unwrap_or(text)
                })
            })
            .unwrap_or("-");
        Self {
            path: single_line(&repository_display_path(
                &output.root,
                &finding.probe.location.file,
            )),
            line: finding.probe.location.line,
            column: finding.probe.location.column,
            class: finding.class.as_str(),
            family: finding.probe.family.as_str(),
            expression: single_line(
                super::flow_sink_line::wrapped_python_preview(finding)
                    .unwrap_or(&finding.probe.expression),
            ),
            missing: single_line(missing),
        }
    }

    fn line(&self) -> String {
        format!(
            "{}:{}:{}: {} {}: {} -> {}",
            self.path,
            self.line,
            self.column,
            self.class,
            self.family,
            or_dash(&self.expression),
            or_dash(&self.missing)
        )
    }
}

fn or_dash(value: &str) -> &str {
    if value.is_empty() { "-" } else { value }
}

/// Collapse whitespace to single spaces and escape control and bidi
/// characters, so one record is always exactly one terminal-safe line.
fn single_line(value: &str) -> String {
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::output::human::terminal_safe(collapsed)
}

#[cfg(test)]
mod tests;
