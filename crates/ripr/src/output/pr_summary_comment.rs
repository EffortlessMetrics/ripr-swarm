//! The one pull-request conversation comment of the generated workflow
//! (`ripr pr-comments summary`).
//!
//! The job summary lives on the Actions run page and the annotations on the
//! Files tab; a reviewer reading the conversation saw nothing. This renders a
//! short digest of `ripr review-comments` output and decides whether to
//! create the comment or update the one an earlier run left. Nothing here
//! reads a token or the network.
//!
//! #15718: with a blocking `RIPR_GATE_MODE` the job is not advisory, so the
//! comment states a failing gate verdict first and never says RIPR does not
//! block merging.

use crate::output::ci_summary::gate_verdict::GateVerdict;
use crate::output::review_comments::digest::ReviewDigest;
use crate::output::review_comments_receipt::HeadUnbound;
use serde_json::{Value, json};

/// First line of the comment. Only a comment posted by the workflow's own
/// bot counts as ours, because anyone can type the marker.
pub(crate) const SUMMARY_MARKER: &str = "<!-- ripr:summary -->";
const WORKFLOW_BOT_LOGIN: &str = "github-actions[bot]";
/// Rows shown before the digest points at the full report.
const MAX_ROWS: usize = 5;
const MAX_CELL_CHARS: usize = 160;
const MAX_LABEL_CHARS: usize = 600;

/// The gate facts of this run the comment depends on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct GateState {
    /// `RIPR_GATE_MODE` as the job read it; empty is the advisory default.
    pub(crate) mode: String,
    /// The gate's failing verdict for this run, if any.
    pub(crate) verdict: Option<GateVerdict>,
}

impl GateState {
    /// Whether the job can fail on the gate: the generated workflow sets
    /// `continue-on-error` only for an empty mode and `visible-only`, so any
    /// other value, including one the gate refuses, can block merging. Actions
    /// expressions compare strings ignoring case, so `VISIBLE-ONLY` keeps the
    /// job advisory even though the gate refuses that spelling.
    fn can_block(&self) -> bool {
        !self.mode.is_empty() && !self.mode.eq_ignore_ascii_case("visible-only")
    }
}

/// What the workflow step should do with the comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SummaryRequest {
    pub(crate) method: &'static str,
    /// Endpoint after `repos/OWNER/REPO/`.
    pub(crate) endpoint: String,
    pub(crate) payload: Value,
    pub(crate) message: String,
}

/// The request for this run, or `None` when there is nothing to say and no
/// earlier comment to correct: a clean pull request gets no comment.
pub(crate) fn summary_request(
    guidance: &Value,
    pages: &Value,
    pull_request: &str,
    head_sha: &str,
    run_url: &str,
    gate: &GateState,
) -> Option<SummaryRequest> {
    let digest = ReviewDigest::read(guidance);
    let existing = existing_summary_id(pages);
    // Changed preview-language files alone add no row this comment could
    // show, so they do not start a comment; an existing one is still updated
    // and then carries the digest's note (#17884).
    if (digest.is_clean() || digest.only_preview_unlisted())
        && existing.is_none()
        && gate.verdict.is_none()
    {
        return None;
    }
    // #19107: what the run receipt says about the files the report was read
    // from decides how the footer may name the head commit.
    let head_unbound = HeadUnbound::of_guidance(guidance);
    let body = render_body(&digest, head_sha, run_url, gate, head_unbound);
    Some(match existing {
        Some(id) => SummaryRequest {
            method: "PATCH",
            endpoint: format!("issues/comments/{id}"),
            payload: json!({ "body": body }),
            message: format!("Updated RIPR summary comment {id}."),
        },
        None => SummaryRequest {
            method: "POST",
            endpoint: format!("issues/{pull_request}/comments"),
            payload: json!({ "body": body }),
            message: "Posted the RIPR summary comment.".to_string(),
        },
    })
}

/// A mismatch between the asserted pull-request head and the head the guidance
/// producer resolved. Revision names and abbreviated recorded values are not
/// evidence of a mismatch: the caller may pass an abbreviated SHA, but the
/// producer's resolved value must be full before a prefix comparison means
/// anything. This mirrors `pr-ledger record`'s subject-identity rule.
pub(crate) fn head_identity_mismatch(guidance: &Value, head_sha: &str) -> Option<String> {
    let recorded = guidance
        .pointer("/run_receipt/head_sha")
        .and_then(Value::as_str)
        .filter(|value| is_full_sha(value))
        .or_else(|| guidance.get("head").and_then(Value::as_str))?;
    if !is_comparable_revision(head_sha) || !is_full_sha(recorded) {
        return None;
    }
    if recorded[..head_sha.len()].eq_ignore_ascii_case(head_sha) {
        return None;
    }
    Some(format!(
        "pr identity mismatch: pr-comments summary received --head-sha `{head_sha}`, but the guidance producer subject resolved head `{recorded}`; regenerate review-comments for the pull request head or pass its actual --head-sha, then rerun"
    ))
}

fn is_full_sha(value: &str) -> bool {
    value.len() == 40 && value.chars().all(|c| c.is_ascii_hexdigit())
}

fn is_comparable_revision(value: &str) -> bool {
    !value.is_empty() && value.len() <= 40 && value.chars().all(|c| c.is_ascii_hexdigit())
}

/// Id of the first marked comment the workflow bot posted.
fn existing_summary_id(pages: &Value) -> Option<u64> {
    let pages = pages.as_array()?;
    pages
        .iter()
        .flat_map(|page| page.as_array().map_or(&[][..], Vec::as_slice))
        .find_map(|comment| {
            let user = comment.get("user")?;
            let bot = user.get("login") == Some(&json!(WORKFLOW_BOT_LOGIN))
                && user.get("type") == Some(&json!("Bot"));
            let marked = comment["body"]
                .as_str()
                .is_some_and(|body| body.starts_with(SUMMARY_MARKER));
            if bot && marked {
                comment["id"].as_u64()
            } else {
                None
            }
        })
}

fn render_body(
    digest: &ReviewDigest<'_>,
    head_sha: &str,
    run_url: &str,
    gate: &GateState,
    head_unbound: Option<HeadUnbound>,
) -> String {
    let mut body = format!("{SUMMARY_MARKER}\n### RIPR test-evidence review\n\n");
    if let Some(verdict) = &gate.verdict {
        body.push_str(&verdict.comment_line(code));
        body.push_str("\n\n");
    }
    let rows = &digest.changed;
    let total = rows.len();
    for note in digest.notes() {
        body.push_str(&format!("{note}\n\n"));
    }
    if let Some(row) = digest.limited.first() {
        body.push_str(&format!("Changed-line findings requiring manual review: {}. First: {} — {}. Inspect the changed behavior and its tests in the diff check report.\n\n", digest.limited.len(), code(&format!("{}:{}", text(&row["file"]), row["line"])), label_code(&crate::output::review_comments::digest::limitation_label(row))));
    }
    if digest.is_clean() {
        body.push_str("RIPR found no weak-evidence spots on the changed lines of this revision (static, advisory; not a statement that the tests are sufficient).\n");
    }
    if !rows.is_empty() {
        body.push_str(&format!(
            "{} where the tests may not notice a wrong result.\n\n",
            digest.changed_spots()
        ));
        body.push_str("| Where | Changed code | What the tests may miss |\n| --- | --- | --- |\n");
        for row in rows.iter().take(MAX_ROWS) {
            let (file, line) = crate::output::review_comments::digest::row_location(row);
            let place = format!("{}:{line}", clean(&file));
            body.push_str(&format!(
                "| {} | {} | {} |\n",
                code(&place),
                changed_code(row),
                may_miss_cell(row)
            ));
        }
        let hidden = total.saturating_sub(MAX_ROWS);
        if hidden > 0 {
            body.push_str(&format!("\n…and {hidden} more in the full report.\n"));
        }
        // Shown whole or not at all: a cleaned or cut command would run
        // something else when copied.
        if let Some(command) = rows
            .first()
            .and_then(|row| row["llm_guidance"]["repair_command"].as_str())
            .filter(|command| is_plain_command(command))
        {
            body.push_str(&format!("\nStart the top repair: `{command}`\n"));
        }
    }
    // Cards with no test to suggest are counted apart from the weak spots
    // and never given a "what the tests may miss" cell (#20318).
    for (index, group) in digest.no_suggestion_groups().iter().enumerate() {
        let (file, line) = crate::output::review_comments::digest::row_location(group.first);
        let place = format!("{}:{line}", clean(&file));
        let lead = if rows.is_empty() && index == 0 {
            ""
        } else {
            "\n"
        };
        let step = group.next_step(code);
        let mut letters = step.chars();
        let step = letters.next().map_or_else(String::new, |first| {
            format!("{}{}", first.to_ascii_uppercase(), letters.as_str())
        });
        body.push_str(&format!(
            "{lead}{}. First: {} — {}. {step}\n",
            group.count,
            code(&place),
            changed_code(group.first)
        ));
    }
    if let Some(context) = digest.context_note() {
        body.push_str(&format!("\n{context}\n"));
    }
    if let Some(url) = safe_url(run_url) {
        body.push_str(&format!("\n[Full report and artifacts]({url})\n"));
    }
    body.push_str(&footer(head_sha, gate, head_unbound));
    body
}

/// The closing line: what the evidence describes and whether the check can
/// block. When the run receipt says the report was read from files that are
/// not, or were not shown to be, the head commit, the line says that instead
/// of calling the report evidence for that commit (#19107).
fn footer(head_sha: &str, gate: &GateState, head_unbound: Option<HeadUnbound>) -> String {
    let sha: String = head_sha.chars().take(7).collect();
    let subject = match head_unbound {
        None => format!("static evidence for {}.", code(&sha)),
        Some(unbound) => format!(
            "static evidence read from a working tree that {} {}, so it does not describe that commit.",
            unbound.relation(),
            code(&sha)
        ),
    };
    if gate.can_block() {
        let subject = subject.replacen("static", "Static", 1);
        format!(
            "\n<sub>{subject} Not a mutation run and not coverage. Not advisory: `RIPR_GATE_MODE` is set to {}, so this check can block merging.</sub>\n",
            code(&gate.mode)
        )
    } else {
        format!(
            "\n<sub>Advisory {subject} Not a mutation run, not coverage, and it does not block merging.</sub>\n"
        )
    }
}

/// The changed expression and the short name of its owner, or the seam kind
/// and full owner when the row carries no expression (#17807).
fn changed_code(row: &Value) -> String {
    let owner = row["owner"]
        .as_str()
        .filter(|owner| !owner.trim().is_empty());
    if is_preview_card(row)
        && let Some(expression) = non_blank(&row["changed_source"]["expression"])
    {
        let owner = row["changed_source"]["owner"].as_str();
        return in_owner(verbatim_code(&cut_to_cell(expression)), owner);
    }
    let Some(expression) = non_blank(&row["seam"]["expression"]) else {
        // A card with no changed source and no seam: its kind alone (#17926).
        return code(&clean(
            &crate::output::review_comments::digest::row_behavior(row),
        ));
    };
    in_owner(expression_code(&cut_to_cell(expression)), owner)
}

/// The quoted code, followed by the short name of its owner when there is one.
fn in_owner(quoted: String, owner: Option<&str>) -> String {
    match owner.and_then(|owner| owner.rsplit("::").next()) {
        Some(short) if !short.trim().is_empty() => {
            format!("{quoted} in {}", code(short.trim()))
        }
        _ => quoted,
    }
}

/// `raw` cut to the cell limit, with an ellipsis when something was cut.
fn cut_to_cell(raw: &str) -> String {
    if raw.chars().count() <= MAX_CELL_CHARS {
        return raw.to_string();
    }
    let mut cut: String = raw.chars().take(MAX_CELL_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// A gap-ledger card for a Python, TypeScript or JavaScript finding.
fn is_preview_card(row: &Value) -> bool {
    row["source"] == "gap_decision_ledger"
        && row["language"]
            .as_str()
            .is_some_and(crate::output::gap_decision_ledger::is_preview_source_language)
}

/// The third cell. A preview card's missing check and reason quote source, so
/// they are shown as code; everything else is escaped prose. So is a card
/// without its changed source, as an older ledger writes it.
fn may_miss_cell(row: &Value) -> String {
    if is_preview_card(row) && non_blank(&row["changed_source"]["expression"]).is_some() {
        verbatim_code(&cut_to_cell(may_miss(row)))
    } else {
        prose(may_miss(row))
    }
}

/// The missing discriminator, else the row's own reason, else a pointer to
/// the full report.
fn may_miss(row: &Value) -> &str {
    non_blank(&row["missing_discriminator"])
        .or_else(|| non_blank(&row["reason"]))
        .unwrap_or("see the full report")
}

fn non_blank(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| !value.trim().is_empty())
}

pub(crate) fn is_plain_command(command: &str) -> bool {
    command.len() <= 400
        && command.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '/' | ':' | '=' | '-')
        })
}

fn text(value: &Value) -> String {
    clean(value.as_str().unwrap_or("unknown"))
}

/// One line, no markup or mention can survive: the text comes from the
/// analyzed pull request.
fn clean(raw: &str) -> String {
    clean_for(raw, Angles::Parenthesize)
}

/// What `clean_for` does with `<` and `>`.
#[derive(Clone, Copy)]
enum Angles {
    Parenthesize,
    /// Keep only those that read as an operator (#17926): the text is plain
    /// Markdown, so a `<` before a tag name, `/`, `!` or `?` must not survive.
    KeepComparisons,
    Keep,
}

/// `clean`, except that with `Angles::Keep` the `<` and `>` are kept: GitHub
/// renders a code span literally, so no HTML can start there, and a changed
/// comparison such as `a >= b` must not read as `a )= b` (#18748). The
/// backtick (which would end the span) and `|` (which would end the table
/// cell) are still replaced.
fn clean_for(raw: &str, angles: Angles) -> String {
    let mut out = String::new();
    let mut chars = raw.chars().take(MAX_CELL_CHARS).peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '`' => out.push('\''),
            '|' => out.push('/'),
            '<' | '>' => {
                // One decision for the whole run, so a shift such as `>>`
                // is never half replaced.
                let mut run = String::from(ch);
                while let Some(next) = chars.next_if(|next| matches!(next, '<' | '>')) {
                    run.push(next);
                }
                let keep = match angles {
                    Angles::Keep => true,
                    Angles::Parenthesize => false,
                    Angles::KeepComparisons => reads_as_operator(&out, &run, chars.clone()),
                };
                if keep {
                    out.push_str(&run);
                } else {
                    out.extend(run.chars().map(|c| if c == '<' { '(' } else { ')' }));
                }
            }
            '@' => out.push_str("@\u{200b}"),
            '\r' | '\n' | '\t' => out.push(' '),
            // Controls and bidi/format marks that reorder or hide text.
            c if c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') =>
                {}
            c => out.push(c),
        }
    }
    out
}

/// Whether a run of `<`/`>` in a quoted expression is a comparison, shift or
/// arrow. A run holding `<` is kept only before `=`, whitespace or a number,
/// so a kept `<` can never start a tag, comment or autolink.
fn reads_as_operator(before: &str, run: &str, after: impl Iterator<Item = char> + Clone) -> bool {
    let next = after.clone().next();
    next == Some('=')
        // Not form feed: it is dropped from the output, which would join the
        // `<` to whatever follows it.
        || (before.ends_with(' ') && matches!(next, Some(' ' | '\t' | '\r' | '\n')))
        // `=>`: a closing angle alone opens nothing.
        || (before.ends_with('=') && run.chars().all(|c| c == '>'))
        || starts_numeric_operand(after)
}

// Look only within the cell's length limit. A sign or decimal point
// alone is insufficient, so text such as `<-tag>` still gets cleaned.
fn starts_numeric_operand(mut chars: impl Iterator<Item = char>) -> bool {
    let mut first = chars.find(|ch| !ch.is_ascii_whitespace());
    if matches!(first, Some('+' | '-')) {
        first = chars.find(|ch| !ch.is_ascii_whitespace());
    }
    if first == Some('.') {
        first = chars.next();
    }
    matches!(first, Some('0'..='9'))
}

fn code(raw: &str) -> String {
    format!("`{}`", clean(raw))
}

/// The changed expression as a code span. Only here are `<` and `>` kept:
/// the expression is the code under review, and a comparison must read as
/// written (#18748). Other code spans (paths, gate text) keep `clean`.
fn expression_code(raw: &str) -> String {
    format!("`{}`", clean_for(raw, Angles::Keep))
}

/// Cleaned plain text for a table cell outside a code span: the emphasis,
/// link and entity markup `clean` leaves alone is escaped as well. Comparison,
/// shift and arrow operators keep their `<` and `>` (#17926).
fn prose(raw: &str) -> String {
    let mut out = String::new();
    for ch in clean_for(raw, Angles::KeepComparisons).chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '\\' | '*' | '_' | '[' | ']' | '~' | '!' | '#' => {
                out.push('\\');
                out.push(ch);
            }
            c => out.push(c),
        }
    }
    out
}

/// Only the run URL GitHub gave the workflow: https, no whitespace or
/// markdown that could close the link early.
fn safe_url(url: &str) -> Option<&str> {
    let ok = url.starts_with("https://")
        && !url.contains(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | '`'));
    ok.then_some(url)
}

/// Source text as a code span that reads as written and stays inert in a
/// table cell (#20338): GFM turns `\|` back into `|` even inside a code span,
/// and a span holding backticks takes a longer fence. Every other character
/// goes through `clean_for`, as in `expression_code`.
fn verbatim_code(raw: &str) -> String {
    let text = raw
        .split('|')
        .map(|cell| {
            cell.split('`')
                .map(|part| clean_for(part, Angles::Keep))
                .collect::<Vec<_>>()
                .join("`")
        })
        .collect::<Vec<_>>()
        .join("\\|");
    code_span(&text)
}

/// `text` between fences longer than any run of backticks it holds.
fn code_span(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// A limitation label as a code span. It is bounded where it is built, so it
/// is not cut at the table-cell limit; `<` and `>` are kept as in
/// `expression_code`. It is not in a table, so `|` is kept too: a changed
/// `||` must not read as `//`. Backticks are kept behind a longer fence, so a
/// template literal does not read as a quoted string (#21981).
fn label_code(raw: &str) -> String {
    let label: String = raw.chars().take(MAX_LABEL_CHARS).collect();
    // `clean_for` stops at the cell limit, so the label goes through it in
    // pieces. With `Angles::Keep` no character depends on its neighbours.
    let mut cleaned = String::new();
    for part in label.split_inclusive(['|', '`']) {
        let text: Vec<char> = part.trim_end_matches(['|', '`']).chars().collect();
        for piece in text.chunks(MAX_CELL_CHARS) {
            cleaned.push_str(&clean_for(&piece.iter().collect::<String>(), Angles::Keep));
        }
        cleaned.extend(part.chars().next_back().filter(|c| matches!(c, '|' | '`')));
    }
    code_span(&cleaned)
}

#[cfg(test)]
mod tests;
