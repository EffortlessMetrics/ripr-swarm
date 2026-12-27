//! The job summary's first block: what this pull request changed for the
//! reader (#11217).
//!
//! The summary used to open with ripr's own orientation and policy
//! machinery; the pull-request verdict sat near the bottom. This block says
//! it first, from the same `comments.json` the annotations and the PR
//! comment read, in the PR comment's words. It reads only; an absent or
//! unparsable report prints nothing, so the older sections still tell that
//! story.
//!
//! That report lists Rust seams only. When it says the pull request also
//! changed Python, TypeScript or JavaScript files, the block is not a clean
//! result, and it counts those files' findings from the diff check report
//! the same run wrote (#17884).

use crate::output::markdown::code_span;
use crate::output::pr_summary_comment::is_plain_command;
use crate::output::review_comments::digest::ReviewDigest;
use serde_json::Value;

const MAX_CELL_CHARS: usize = 160;
const MAX_LABEL_CHARS: usize = 600;

/// The block's lines, or none when there is no review-comments report.
/// `check` is the run's diff check report, when it is readable.
pub(super) fn headline_lines(report: &Value, check: Option<&Value>) -> Vec<String> {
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
            code_span(&clean_within(
                &crate::output::review_comments::digest::limitation_label(row),
                MAX_LABEL_CHARS
            ))
        ));
        lines.push(
            "- Next step: inspect the changed behavior and its tests in the diff check report."
                .into(),
        );
    }
    if let Some(row) = digest.changed.first() {
        lines.push(format!(
            "**{} where the tests may not notice a wrong result.**",
            digest.changed_spots()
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
            // #17620: the public `ripr repair` spelling `ripr check` prints.
            let command = crate::output::evidence_record::displayed_repair_start(command);
            lines.push(format!("- Next step: {}", code_span(&command)));
        }
    }
    // Cards with no test to suggest: counted apart, never as weak spots (#20318).
    if let (Some(count), Some(row)) = (digest.no_suggestion_line(), digest.no_suggestion.first()) {
        lines.push(format!("**{count}.**"));
        let (file, line) = crate::output::review_comments::digest::row_location(row);
        let place = code_span(&format!("{}:{line}", clean(&file)));
        match row["owner"].as_str() {
            Some(owner) => lines.push(format!("- First: {place} in {}", code_span(&clean(owner)))),
            None => lines.push(format!("- First: {place}")),
        }
        lines.push("- Next step: review that change and its tests by hand; the reason is in the full report.".into());
    }
    let notes = digest.notes();
    if digest.is_clean() {
        lines.push("No changed-behavior spot with weak test evidence (static and advisory; not a statement that the tests are sufficient).".into());
    }
    lines.extend(notes);
    if digest.preview_unlisted {
        lines.extend(preview_lines(check));
    }
    // Unchanged-code context comes last: it is not about this change (#17806).
    lines.extend(digest.context_note());
    lines
}

/// What the diff check report says about the changed preview-language
/// files, or where to look when the report is not readable here.
fn preview_lines(check: Option<&Value>) -> Vec<String> {
    let listed = check.and_then(|check| check["findings"].as_array());
    let Some(findings) = listed else {
        return vec![
            "- Next step: run `ripr check` on the pull request branch to see their findings."
                .into(),
        ];
    };
    let preview = |finding: &&Value| {
        finding["language"]
            .as_str()
            .is_some_and(|language| language != "rust")
    };
    let class = |finding: &Value| finding["classification"].as_str().unwrap_or("").to_owned();
    let weak: Vec<&Value> = findings
        .iter()
        .filter(preview)
        .filter(|finding| {
            matches!(
                class(finding).as_str(),
                "weakly_exposed" | "reachable_unrevealed" | "no_static_path"
            )
        })
        .collect();
    // Anything else that is not `exposed` is a finding ripr could not judge:
    // counted, never called a weak spot.
    let unjudged = findings
        .iter()
        .filter(preview)
        .filter(|finding| class(finding) != "exposed")
        .count()
        .saturating_sub(weak.len());
    if weak.is_empty() && unjudged == 0 {
        return vec!["- The diff check report (`ripr/pr/check.json`) lists no weak spot in those files. That analysis is a preview and may be incomplete.".into()];
    }
    let mut lines = Vec::new();
    if let Some(first) = weak.first() {
        let noun = if weak.len() == 1 { "spot" } else { "spots" };
        lines.push(format!(
            "**{} changed-behavior {noun} in those files where the tests may not notice a wrong result (preview analysis, advisory).**",
            weak.len()
        ));
        lines.push(format!(
            "- First: {}",
            code_span(&format!(
                "{}:{}",
                text(&first["probe"]["file"]),
                first["probe"]["line"].as_u64().unwrap_or(0)
            ))
        ));
    }
    if unjudged > 0 {
        lines.push(format!(
            "- Changed behaviors in those files that ripr could not judge: {unjudged}."
        ));
    }
    lines.push("- Next step: open `ripr/pr/check.json` in the `ripr-reports` artifact, or run `ripr check` on the pull request branch, for the reason and the test to add.".into());
    lines
}

fn text(value: &Value) -> String {
    clean(value.as_str().unwrap_or("unknown"))
}

/// One line, bounded: the text comes from the analyzed pull request.
fn clean(raw: &str) -> String {
    clean_within(raw, MAX_CELL_CHARS)
}

fn clean_within(raw: &str, limit: usize) -> String {
    raw.chars()
        .take(limit)
        .filter(|ch| !matches!(ch, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}
