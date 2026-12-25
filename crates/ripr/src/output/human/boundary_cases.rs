//! The boundary cases of a change's `<`, `<=`, `>` and `>=` comparisons that
//! ripr neither credits nor names as a Missing check (#20297).
//!
//! When ripr cannot read a test's inputs, its reason explains the limit and
//! names nothing to try, and a right test does not move the answer. The case
//! itself needs no test evidence: a changed `a > b` is told from `a >= b` only
//! where `a == b`. The block names that case for the finding on top and the
//! hidden ones, and says how to tell a sufficient test without ripr.

use super::triage::{HumanTriage, file_role_rank, triage_role_context};
use crate::analysis::SourceRoleContext;
use crate::app::CheckOutput;
use crate::config::RiprConfig;
use crate::domain::{ExposureClass, Finding, SourceCurrentness};
use crate::output::path::human_location_text;
use std::collections::BTreeSet;
use std::path::Path;

/// Lines listed before the rest is counted.
const MAX_CASES: usize = 5;
/// Longest case shown; a longer one is too much to read as an input to try.
const MAX_CASE_CHARS: usize = 60;

/// One ordering comparison, as written.
#[derive(Debug, PartialEq, Eq)]
struct Comparison<'a> {
    left: &'a str,
    operator: &'static str,
    right: &'a str,
}

impl Comparison<'_> {
    /// The input on which the comparison and its neighbour differ.
    fn case(&self) -> String {
        if is_number(self.left) {
            format!("{} == {}", self.right, self.left)
        } else {
            format!("{} == {}", self.left, self.right)
        }
    }
}

fn is_number(operand: &str) -> bool {
    operand.replace('_', "").parse::<f64>().is_ok()
}

/// The comparisons `line` decides on: an `if`, `elif` or `while` condition, a
/// returned or asserted condition, or the condition of `a ? b : c`. Each side of an `and`
/// or `or` is read on its own, and a side that is not one plain spaced
/// comparison names nothing.
fn comparisons(line: &str) -> Vec<Comparison<'_>> {
    let mut text = without_comment(line).trim();
    if let Some((condition, _)) = text.split_once(" ? ") {
        text = condition;
        if let Some((_, value)) = text.rsplit_once(" = ") {
            text = value;
        }
    }
    text = text.trim_start_matches(['}', ' ']);
    for keyword in ["else ", "if ", "elif ", "while ", "return ", "assert "] {
        text = text.strip_prefix(keyword).unwrap_or(text).trim_start();
    }
    text = text.trim_end_matches(['{', ':', ';', ' ']);
    sides(without_parentheses(text))
        .into_iter()
        .filter_map(comparison)
        .collect()
}

/// `line` without a trailing comment. `//` counts only after `{` or `;`,
/// because it divides in Python, and a `#` after a quote may be text.
fn without_comment(line: &str) -> &str {
    if let Some((code, _)) = line.split_once(" # ")
        && !code.contains(['"', '\''])
    {
        return code;
    }
    match line.split_once(" // ") {
        Some((code, _)) if code.trim_end().ends_with(['{', ';']) => code,
        _ => line,
    }
}

fn without_parentheses(mut text: &str) -> &str {
    text = text.trim();
    while let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .filter(|inner| is_balanced(inner))
    {
        text = inner.trim();
    }
    text
}

/// `text` cut at each connective outside parentheses. Text holding a quote is
/// not cut, because the connective may stand inside it.
fn sides(text: &str) -> Vec<&str> {
    if text.contains(['"', '\'', '`']) {
        return vec![text];
    }
    let mut out = Vec::new();
    let mut rest = text;
    let mut from = 0;
    while let Some((at, connective)) = [" || ", " && ", " or ", " and "]
        .into_iter()
        .filter_map(|word| rest.get(from..)?.find(word).map(|at| (from + at, word)))
        .min()
    {
        let (side, after) = (rest.get(..at), rest.get(at + connective.len()..));
        let (Some(side), Some(after)) = (side, after) else {
            break;
        };
        if is_balanced(side) {
            out.push(side);
            rest = after;
            from = 0;
        } else {
            from = at + connective.len();
        }
    }
    out.push(rest);
    out
}

fn comparison(side: &str) -> Option<Comparison<'_>> {
    let text = without_parentheses(side);
    let mut found = None;
    for operator in ["<=", ">=", "<", ">"] {
        let spaced = format!(" {operator} ");
        if let Some((left, right)) = text.split_once(spaced.as_str()) {
            if found.is_some() {
                return None;
            }
            found = Some(Comparison {
                left: left.trim(),
                operator,
                right: right.trim(),
            });
        }
    }
    found.filter(|found| {
        plain_operand(found.left)
            && plain_operand(found.right)
            && !(is_number(found.left) && is_number(found.right))
    })
}

/// Whether `operand` reads as one value: names, numbers, calls and arithmetic.
fn plain_operand(operand: &str) -> bool {
    !operand.is_empty()
        && is_balanced(operand)
        && !operand.starts_with('!')
        && !operand.contains([
            '"', '\'', '`', ',', '=', '|', '&', '?', ';', '{', '}', '<', '>', ':',
        ])
        && !operand.split_whitespace().any(|word| {
            matches!(
                word,
                "and"
                    | "or"
                    | "not"
                    | "if"
                    | "else"
                    | "for"
                    | "in"
                    | "is"
                    | "as"
                    | "let"
                    | "await"
                    | "yield"
                    | "lambda"
                    | "match"
                    | "const"
                    | "return"
            )
        })
}

fn is_balanced(text: &str) -> bool {
    let mut depth = 0i32;
    text.chars().all(|ch| {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        depth >= 0
    }) && depth == 0
}

/// A finding whose boundary the reader still has to settle: on present code,
/// not credited, and not one an existing test already sits on (#17344).
fn is_open(finding: &Finding) -> bool {
    finding.class != ExposureClass::Exposed
        && !matches!(
            finding.source_currentness,
            SourceCurrentness::BaseDeleted
                | SourceCurrentness::MovedOrRenamed
                | SourceCurrentness::UnresolvedSubject
        )
        && super::triage::uncredited_boundary_test(&finding.evidence).is_none()
}

/// Drops the rows the digest above already prints as a Missing check. A lone
/// comparison is matched by any named boundary, because the producer may spell
/// it differently; of several sides only the one it spells the same way.
fn drop_named(rows: &mut Vec<Row>, finding: &Finding) {
    let lone = rows.len() == 1;
    let missing = &finding.activation.missing_discriminators;
    rows.retain(|row| {
        !missing.iter().any(|missing| {
            missing.value.contains(row.case.as_str()) || (lone && missing.value.contains(" == "))
        })
    });
}

/// How to tell a sufficient test without ripr: the two spellings of one
/// comparison differ only on its boundary, so a test on it fails under one,
/// unless the code gives the same result either way (`if x > 0 { x } else { 0 }`).
fn swap_step(operators: &[&str]) -> String {
    let above = operators.iter().any(|op| op.starts_with('>'));
    let below = operators.iter().any(|op| op.starts_with('<'));
    let swap = match (above, below) {
        (true, true) => "`>` and `>=` (or `<` and `<=`)",
        (true, false) => "`>` and `>=`",
        _ => "`<` and `<=`",
    };
    format!(
        "  A test you add here may not change ripr's answer. To settle it, run it with\n  {swap} swapped on that line: it should fail,\n  unless both give the same result\n"
    )
}

/// One listed case. The derived order is the reading order: the finding on
/// top, then the possible gaps, then what ripr could not judge.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    rank: u8,
    file: String,
    line: usize,
    case: String,
    operator: &'static str,
}

fn rows(root: &Path, finding: &Finding, rank: u8) -> Vec<Row> {
    if !is_open(finding) {
        return Vec::new();
    }
    comparisons(finding.probe.expression.as_str())
        .into_iter()
        .map(|found| Row {
            rank,
            file: human_location_text(root, &finding.probe.location.file),
            line: finding.probe.location.line,
            case: found.case(),
            operator: found.operator,
        })
        .filter(|row| row.case.chars().count() <= MAX_CASE_CHARS)
        .collect()
}

/// The block for the finding on top and the hidden ones, or nothing when no
/// such comparison is left.
fn block(root: &Path, selected: Option<&Finding>, omitted: &[&Finding]) -> Option<String> {
    let mut listed = Vec::new();
    if let Some(finding) = selected {
        listed = rows(root, finding, 0);
        drop_named(&mut listed, finding);
    }
    for finding in omitted {
        let rank = match finding.class {
            ExposureClass::NoStaticPath
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::WeaklyExposed => 1,
            _ => 2,
        };
        listed.extend(rows(root, finding, rank));
    }
    listed.sort();
    let mut seen = BTreeSet::new();
    listed.retain(|row| seen.insert((row.file.clone(), row.line, row.case.clone())));
    if listed.is_empty() {
        return None;
    }
    let mut out = String::from("Boundary cases to test, if no test has them yet:\n");
    for row in listed.iter().take(MAX_CASES) {
        out.push_str(&format!(
            "  {}:{} `{}`\n",
            row.file,
            row.line,
            super::escape_terminal_display(&row.case)
        ));
    }
    if listed.len() > MAX_CASES {
        out.push_str(&format!("  and {} more\n", listed.len() - MAX_CASES));
    }
    let operators: Vec<&str> = listed.iter().map(|row| row.operator).collect();
    out.push_str(&swap_step(&operators));
    Some(out)
}

/// Whether the finding is on code whose behavior a test should pin. The source
/// roles describe a Cargo package, so a changed Rust test or bench file is left
/// out; the preview languages list no finding on their test files at all.
fn is_production(finding: &Finding, root: &Path, context: &SourceRoleContext) -> bool {
    let rust = finding
        .probe
        .location
        .file
        .extension()
        .is_some_and(|extension| extension == "rs");
    !rust || file_role_rank(finding, root, context) == 0
}

/// Prints the block as a paragraph of its own below the digest.
pub(super) fn push_block(
    out: &mut String,
    output: &CheckOutput,
    triage: &HumanTriage<'_>,
    config: &RiprConfig,
) {
    let context = triage_role_context(config);
    let production = |finding: &&Finding| is_production(finding, &output.root, &context);
    let omitted: Vec<&Finding> = triage.omitted.iter().copied().filter(production).collect();
    let selected = triage.selected.filter(production);
    if let Some(text) = block(&output.root, selected, &omitted) {
        let paragraph_open = !out.ends_with("\n\n");
        if paragraph_open {
            out.push('\n');
        }
        out.push_str(&text);
        if !paragraph_open {
            out.push('\n');
        }
    }
}

#[cfg(test)]
mod tests;
