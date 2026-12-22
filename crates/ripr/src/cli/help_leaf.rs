//! Leaf-scoped help for subcommand families that document every leaf in one
//! shared body (`reports`, `policy`, `baseline`, `pr-comments`,
//! `assistant-loop`; #14314).
//!
//! The scoping is derived once from the existing `suggest::option_section`
//! mapping, the same one `known_flags` uses to keep typo suggestions inside one
//! leaf: a leaf's help is the family's lead sentence swapped for the leaf's
//! catalog summary, the family `Usage:` lines that name this leaf, the leaf's
//! own `… options:` section, its catalog example, and a pointer to the family
//! help. Both `ripr <family> <leaf> --help` and the `flags` of the leaf's
//! `help --json` row read this one projection, so the human and machine
//! surfaces cannot disagree about which flags the leaf owns.

use crate::cli::help::{catalog_example, catalog_summary, help_text_for};
use crate::cli::suggest::{is_usage_continuation, option_section, usage_line_belongs_to_command};

/// Families whose leaves get scoped help. `gate` also has per-subcommand
/// option sections, but `gate check` documents most of its flags as "As for
/// gate evaluate", so its human page stays shared. The JSON catalog scopes
/// those references with the same option-section mapping as flag suggestions.
const LEAF_SCOPED_FAMILIES: &[&str] = &[
    "assistant-loop",
    "baseline",
    "policy",
    "pr-comments",
    "reports",
];

/// The scoped help for one leaf path (`reports kani`), or `None` when the path
/// is outside `LEAF_SCOPED_FAMILIES`, has no `option_section`, or the body no
/// longer carries the leaf's usage line or section.
pub(super) fn leaf_help(path: &str) -> Option<String> {
    let (family, _) = path.split_once(' ')?;
    if !LEAF_SCOPED_FAMILIES.contains(&family) {
        return None;
    }
    let section = option_section(path)?;
    let body = help_text_for(path)?;
    let lead = catalog_summary(path).or_else(|| body.lines().next())?;
    let usage = usage_lines(body, path);
    let options = section_block(body, section);
    if usage.is_empty() || options.is_empty() {
        return None;
    }
    let mut help = String::new();
    help.push_str(lead);
    help.push_str("\n\nUsage:\n");
    for line in usage {
        help.push_str("  ");
        help.push_str(&line);
        help.push('\n');
    }
    help.push('\n');
    for line in options {
        help.push_str(line);
        help.push('\n');
    }
    for note in leaf_notes(body, path) {
        help.push('\n');
        help.push_str(note);
        help.push('\n');
    }
    if let Some(example) = catalog_example(path)
        && !example.is_empty()
    {
        help.push_str("\nExamples:\n  ");
        help.push_str(example);
        help.push('\n');
    }
    help.push_str(&format!(
        "\nRun `ripr help {family}` for every {family} subcommand.\n"
    ));
    Some(help)
}

/// The family `Usage:` lines that start with `ripr <leaf path>`, trimmed, with
/// their wrapped continuation lines re-indented under the leaf page's
/// two-space `Usage:` block. A family writes them either as a `Usage:` header
/// followed by indented `ripr …` lines or as one `Usage: ripr …` line per
/// leaf; a long form wraps onto indented lines that open with `[`, `(`, `<`,
/// `|` or a flag (#17342).
fn usage_lines(body: &str, path: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut in_usage_block = false;
    // The column the owned form started at in the family body, so its
    // continuation lines keep their alignment under the leaf's `  ripr`.
    let mut owned_form_column: Option<usize> = None;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("Usage:") {
            in_usage_block = true;
            let form = rest.trim();
            owned_form_column = None;
            if usage_line_belongs_to_command(form, path) {
                owned_form_column = Some(line.len() - form.len());
                lines.push(form.to_string());
            }
            continue;
        }
        if in_usage_block && trimmed.starts_with("ripr ") {
            owned_form_column = None;
            if usage_line_belongs_to_command(trimmed, path) {
                owned_form_column = Some(line.len() - trimmed.len());
                lines.push(trimmed.to_string());
            }
            continue;
        }
        if in_usage_block && is_usage_continuation(line) {
            if let Some(column) = owned_form_column {
                let indent = line.len() - trimmed.len();
                let shifted = indent.saturating_sub(column);
                lines.push(format!("{}{trimmed}", " ".repeat(shifted)));
            }
            continue;
        }
        in_usage_block = false;
    }
    lines
}

/// Opening words of the family-body prose paragraphs that describe each leaf:
/// its contract, exit status, environment, and side effects. The scoped page
/// keeps them so it drops sibling detail, not this leaf's own rules. A
/// genuinely shared caveat paragraph is listed for each leaf it covers.
fn leaf_note_openings(path: &str) -> &'static [&'static str] {
    const BASELINE_OUTPUT: &str = "Output discipline:";
    const POLICY_LIMITS: &str = "These policy commands do not run analysis";
    match path {
        "reports index" => &["The report-packet index"],
        "reports ci-packet" => &["The CI packet runs"],
        "reports ci-summary" => &["The CI summary prints"],
        "reports gap-ledger" => &["The gap decision ledger"],
        "reports kani" => &["The binding JSON requires", "The Kani report imports"],
        "reports ts-limitations" => &["The TypeScript limitation leaderboard"],
        "reports ts-false-actionable" => &["The TypeScript false-actionable audit report"],
        "policy readiness" => &["The policy readiness report", POLICY_LIMITS],
        "policy operations" => &["The policy operations report", POLICY_LIMITS],
        "policy history" => &["The policy history report", POLICY_LIMITS],
        "policy promote" => &["The policy promotion packet", POLICY_LIMITS],
        "policy preview-promote" => &["The preview promotion packet", POLICY_LIMITS],
        "policy waiver-aging" => &["The waiver-aging report", POLICY_LIMITS],
        "policy suppression-health" => &["The suppression-health report", POLICY_LIMITS],
        "baseline create" => &["The baseline create command", BASELINE_OUTPUT],
        "baseline diff" => &["The baseline diff command", BASELINE_OUTPUT],
        "baseline update" => &["The baseline update command", BASELINE_OUTPUT],
        "pr-comments plan" => &["The PR comments plan"],
        "pr-comments existing" => &["`existing` keeps only marked comments"],
        "pr-comments requests" => &["`requests` writes one JSON payload"],
        "pr-comments summary" => &["`summary` renders"],
        "assistant-loop proof" => &["The assistant-loop proof report"],
        "assistant-loop health" => &["The assistant-loop health report"],
        _ => &[],
    }
}

/// The family-body paragraphs named by `leaf_note_openings`, in order. A
/// paragraph is a run of non-blank lines; an opening that no longer matches
/// a paragraph is skipped here and caught by the unit tests.
fn leaf_notes<'a>(body: &'a str, path: &str) -> Vec<&'a str> {
    leaf_note_openings(path)
        .iter()
        .filter_map(|opening| {
            body.split("\n\n")
                .map(|paragraph| paragraph.trim_matches('\n'))
                .find(|paragraph| paragraph.starts_with(opening))
        })
        .collect()
}

/// The options section headed exactly `section`, from the heading through the
/// last line before the next blank line.
fn section_block<'a>(body: &'a str, section: &str) -> Vec<&'a str> {
    body.lines()
        .skip_while(|line| *line != section)
        .take_while(|line| !line.trim().is_empty())
        .collect()
}

#[cfg(test)]
mod tests;
