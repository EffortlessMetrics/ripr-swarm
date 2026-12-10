//! The job summary's first block: what this pull request changed for the
//! reader (#11217).
//!
//! The summary used to open with ripr's own orientation and policy
//! machinery; the pull-request verdict sat near the bottom. This block says
//! it first, from the same `comments.json` the annotations and the PR
//! comment read, in the PR comment's words. It reads only; an absent or
//! unparsable report prints nothing, so the older sections still tell that
//! story.

use crate::output::markdown::code_span;
use crate::output::pr_summary_comment::is_plain_command;
use crate::output::review_comments::digest::ReviewDigest;
use serde_json::Value;

const MAX_CELL_CHARS: usize = 160;

/// The block's lines, or none when there is no review-comments report.
pub(super) fn headline_lines(report: &Value) -> Vec<String> {
    if !report.is_object() {
        return Vec::new();
    }
    let digest = ReviewDigest::read(report);
    let mut lines = vec!["### What RIPR found in this pull request".to_string()];
    if let Some(row) = digest.limited.first() {
        lines.push(format!(
            "**Changed-line findings requiring manual review: {}.**",
            digest.limited.len()
        ));
        lines.push(format!(
            "- {}: {}",
            code_span(&format!("{}:{}", text(&row["file"]), row["line"])),
            code_span(&clean(
                &crate::output::review_comments::digest::limitation_label(row)
            ))
        ));
        lines.push(
            "- Next step: inspect the changed behavior and its tests in the diff check report."
                .into(),
        );
    }
    let count = digest.changed.len();
    if let Some(row) = digest.changed.first() {
        let noun = if count == 1 { "spot" } else { "spots" };
        lines.push(format!(
            "**{count} changed-behavior {noun} where the tests may not notice a wrong result.**"
        ));
        let (file, line) = crate::output::review_comments::digest::row_location(row);
        let place = format!("{}:{line}", clean(&file));
        match row["owner"].as_str() {
            Some(owner) => lines.push(format!(
                "- First: {} in {}",
                code_span(&place),
                code_span(&clean(owner))
            )),
            // A gap-ledger card names no owner; its missing check below
            // says what changed (#17926).
            None if crate::output::review_comments::digest::gap_ledger_report(report) => {
                lines.push(format!("- First: {}", code_span(&place)));
            }
            None => lines.push(format!(
                "- First: {} in {}",
                code_span(&place),
                code_span("unknown")
            )),
        }
        if let Some(missing) = row["missing_discriminator"].as_str() {
            lines.push(format!("- Missing check: {}", code_span(&clean(missing))));
        }
        // Shown whole or not at all: a cut command would run something else.
        if let Some(command) = row["llm_guidance"]["repair_command"]
            .as_str()
            .filter(|command| command.starts_with("ripr agent repair "))
            .filter(|command| is_plain_command(command))
        {
            lines.push(format!("- Next step: {}", code_span(command)));
        }
    }
    let notes = digest.notes();
    if digest.is_clean() {
        lines.push("No changed-behavior spot with weak test evidence (static and advisory; not a statement that the tests are sufficient).".into());
    }
    lines.extend(notes);
    lines
}

fn text(value: &Value) -> String {
    clean(value.as_str().unwrap_or("unknown"))
}

/// One line, bounded: the text comes from the analyzed pull request.
fn clean(raw: &str) -> String {
    raw.chars()
        .take(MAX_CELL_CHARS)
        .filter(|ch| !matches!(ch, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}
