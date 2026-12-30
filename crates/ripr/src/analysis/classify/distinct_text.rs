//! #22858: a new fixed text that one test requires.
//!
//! `write!(f, "formatting would drop comment")` can lie many calls, a trait or
//! a whole program away from the test that spells the message. The text itself
//! shows where the value came from: when it stands on the changed line and
//! nowhere else it could be built from, a passing check that needs it
//! ([`expected`]) ran that line, and fails once the text is gone. No call is
//! followed.
//!
//! The reading holds only while every other source of the text is ruled out:
//!
//! - the text is one run of at least three words without a `{}` or an escape,
//!   and no message of the standard library or a common crate;
//! - no removed line of the whole diff holds it, so the old build lacked it;
//! - no other line of the workspace's Rust files holds it, and no other string
//!   there holds a run of two or more of its words that a template could
//!   complete. Test functions are left out: no other test reads their locals;
//! - in the crediting test the text stands only on the expected side of a check
//!   that always runs;
//! - no data file or template of the workspace holds it.

mod expected;
mod sources;

use self::expected::{Expected, expected_texts};
pub(in crate::analysis) use self::sources::WorkspaceTexts;
use super::OwnerPinSyntax;
use crate::analysis::diff::ChangedFile;
use crate::analysis::extract::{mask_comments_and_strings, string_literal_spans};
use crate::analysis::facts::TestSummary;
use crate::analysis::rust_index::{RustIndex, find_file_facts};
use crate::domain::{Probe, ProbeFamily};
use std::path::Path;

/// Fewer words than this can stand in a program for many reasons.
const MIN_WORDS: usize = 3;

/// Runs of words that the standard library, Cargo or a widely used crate
/// prints itself. A test can see one without the changed line.
const LIBRARY_TEXTS: [&str; 56] = [
    "No such file or directory",
    "Permission denied",
    "Is a directory",
    "Not a directory",
    "File exists",
    "Broken pipe",
    "Connection refused",
    "Address already in use",
    "Operation not permitted",
    "invalid digit found in string",
    "cannot parse integer",
    "number too large to fit",
    "number too small to fit",
    "invalid float literal",
    "provided string was not",
    "invalid utf-8 sequence",
    "stream did not contain",
    "failed to fill whole buffer",
    "failed to write whole buffer",
    "on a `None` value",
    "on an `Err` value",
    "on an `Ok` value",
    "index out of bounds",
    "out of range for",
    "attempt to divide by zero",
    "attempt to add with",
    "attempt to subtract with",
    "attempt to multiply with",
    "already borrowed",
    "already mutably borrowed",
    "not a char boundary",
    "not yet implemented",
    "not implemented",
    "entered unreachable code",
    "invalid socket address syntax",
    "invalid IP address syntax",
    "exit status",
    "expected value at line",
    "expected ident at line",
    "EOF while parsing",
    "trailing characters",
    "trailing comma",
    "key must be a string",
    "missing field",
    "unknown field",
    "unknown variant",
    "duplicate field",
    "invalid type",
    "invalid length",
    "invalid value",
    "unexpected argument",
    "unrecognized subcommand",
    "required arguments were not provided",
    "cannot be used with",
    "possible values",
    "For more information, try",
];

/// The check that requires the changed text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct DistinctTextFlow {
    pub test: String,
    pub file: std::path::PathBuf,
    /// The line the test starts on.
    pub line: usize,
    pub assertion: String,
    /// The run of words that only the changed line holds.
    pub text: String,
}

/// The test whose check needs a text that only the changed line can write, or
/// `None` when another source of the text cannot be ruled out.
pub(in crate::analysis) fn evaluate_distinct_text<'a>(
    probe: &Probe,
    changed: &ChangedFile,
    index: &'a RustIndex,
    syntax: &OwnerPinSyntax,
    texts: &WorkspaceTexts,
    root: &Path,
) -> Option<(DistinctTextFlow, &'a TestSummary)> {
    if probe.after.is_none() || probe.family == ProbeFamily::Predicate {
        return None;
    }
    let facts = find_file_facts(index, &changed.path)?;
    if facts.used_lexical_fallback {
        return None;
    }
    let written = changed_literal(probe, changed, &facts.source)?;
    let run = longest_run(&written.content)?;
    // Whole-line comparisons read the rest of a template too; a check for a
    // part of the output says nothing about its fields.
    let is_template = written.content.contains('{');
    let windows = word_windows(run);
    for test in index.tests() {
        if test.generated.is_some()
            || !windows
                .iter()
                .any(|part| test.body.contains(part) || holds(&test.attrs, part))
        {
            continue;
        }
        let Some(checks) = expected_texts(test, index, syntax) else {
            continue;
        };
        for check in &checks {
            let Some(text) = required_part(run, check, is_template) else {
                continue;
            };
            if !expected::stands_only_in_checks(test, &checks, text)
                || LIBRARY_TEXTS
                    .iter()
                    .any(|library| text.contains(library) || library.contains(text))
                || !texts.stands_alone(text, &changed.path, written.line, index)
                || texts.stands_in_data_file(text, root)
            {
                continue;
            }
            return Some((
                DistinctTextFlow {
                    test: test.name.clone(),
                    file: test.file.clone(),
                    line: test.start_line,
                    assertion: check.assertion.clone(),
                    text: text.to_string(),
                },
                test,
            ));
        }
    }
    None
}

/// The one string literal of the changed expression.
struct Written {
    content: String,
    /// The line of the file the literal starts on.
    line: usize,
}

/// The only string of the probe's expression, when it is a value of its own
/// (no condition chooses between it and another) and stands whole on lines the
/// diff adds.
fn changed_literal(probe: &Probe, changed: &ChangedFile, source: &str) -> Option<Written> {
    let expression = match probe.family {
        // An arm's probe holds its pattern alone; the text stands behind it.
        ProbeFamily::MatchArm => {
            arm_body(source.lines().nth(probe.location.line.checked_sub(1)?)?)?
        }
        _ => probe.expression.as_str(),
    };
    let spans = string_literal_spans(expression);
    let [(open, close, _)] = spans.as_slice() else {
        return None;
    };
    let content = &expression[open + 1..*close];
    let mut code = mask_comments_and_strings(expression);
    // The mask blanks the text; one quote keeps its place among the arguments.
    code.replace_range(*open..open + 1, "\"");
    if code.contains("&&")
        || code.contains("||")
        || words(&code).any(|word| matches!(word, "if" | "match" | "while" | "for" | "loop"))
        || !holds_nothing_else(&code)
    {
        return None;
    }
    let first = probe.location.line;
    let last = first + expression.matches('\n').count();
    let mut found = string_literal_spans(source)
        .into_iter()
        .filter(|(open, close, _)| source[open + 1..*close] == *content)
        .map(|(open, close, _)| (line_at(source, open), line_at(source, close)))
        .filter(|(start, _)| (first..=last).contains(start));
    let (start, end) = found.next()?;
    let added = |line: usize| changed.added_lines.iter().any(|added| added.line == line);
    (found.next().is_none() && (start..=end).all(added)).then(|| Written {
        content: content.to_string(),
        line: start,
    })
}

/// Macros that print every argument into the text.
const PRINTING_MACROS: [&str; 16] = [
    "anyhow",
    "bail",
    "eprint",
    "eprintln",
    "eyre",
    "format",
    "format_args",
    "panic",
    "print",
    "println",
    "todo",
    "unimplemented",
    "unreachable",
    "write",
    "writeln",
    "format_err",
];

/// Whether the text is all that `code` hands on. In `Error::new(404, "text")` a
/// check of the text says nothing about the number beside it, so a value with
/// other parts, a number or a flag is not read.
fn holds_nothing_else(code: &str) -> bool {
    if words(code)
        .any(|word| word.starts_with(char::is_numeric) || matches!(word, "true" | "false"))
    {
        return false;
    }
    let mut prints = Vec::new();
    for (at, character) in code.char_indices() {
        match character {
            '(' | '[' | '{' => {
                let before = code[..at].trim_end();
                prints.push(before.strip_suffix('!').is_some_and(|name| {
                    words(name)
                        .last()
                        .is_some_and(|name| PRINTING_MACROS.contains(&name))
                }));
            }
            ')' | ']' | '}' => {
                prints.pop();
            }
            ',' => {
                let rest = code[at + 1..].trim_start();
                let is_trailing = rest.is_empty() || rest.starts_with([')', ']', '}']);
                if !is_trailing && prints.last() != Some(&true) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// The part of an arm's line behind its `=>`, when no guard chooses the arm.
fn arm_body(line: &str) -> Option<&str> {
    let code = mask_comments_and_strings(line);
    let arrow = code.find("=>")?;
    let is_guarded = words(&code[..arrow]).any(|word| word == "if");
    (!is_guarded).then(|| line.get(arrow + 2..)).flatten()
}

/// The part of the changed text that `check` needs.
fn required_part<'t>(run: &'t str, check: &'t Expected, is_template: bool) -> Option<&'t str> {
    if check.whole {
        return check.content.contains(run).then_some(run);
    }
    if is_template {
        return None;
    }
    if check.content.contains(run) {
        return Some(run);
    }
    let part = longest_run(&check.content)?;
    // A piece beside the run would have to come from another place.
    (part == check.content.trim() && run.contains(part)).then_some(part)
}

/// The longest run of `content` that a program prints as it stands, when it is
/// long enough to tell its line from others.
fn longest_run(content: &str) -> Option<&str> {
    fixed_runs(content)
        .into_iter()
        .filter(|run| words(run).count() >= MIN_WORDS && run.len() >= 12)
        .max_by_key(|run| run.len())
}

/// The parts of a string's source between its `{..}` fields, escapes and line
/// ends.
pub(super) fn fixed_runs(content: &str) -> Vec<&str> {
    let mut runs = Vec::new();
    let mut start = 0;
    let mut in_field = false;
    let mut escaped = false;
    for (at, character) in content.char_indices() {
        let next = at + character.len_utf8();
        if escaped {
            escaped = false;
            start = next;
        } else if in_field {
            in_field = character != '}';
            start = next;
        } else if matches!(character, '{' | '}' | '\\' | '\n') {
            runs.push(content[start..at].trim());
            start = next;
            in_field = character == '{';
            escaped = character == '\\';
        }
    }
    if start < content.len() {
        runs.push(content[start..].trim());
    }
    runs.retain(|run| !run.is_empty());
    runs
}

pub(super) fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !character.is_alphanumeric() && character != '_')
        .filter(|word| !word.is_empty())
}

/// Every three neighbouring words of `run`, as they stand in it. A test that
/// requires a part of the run holds one of them.
fn word_windows(run: &str) -> Vec<&str> {
    let bounds: Vec<(usize, usize)> = words(run)
        .map(|word| {
            let start = word.as_ptr() as usize - run.as_ptr() as usize;
            (start, start + word.len())
        })
        .collect();
    bounds
        .windows(MIN_WORDS)
        .map(|window| &run[window[0].0..window[MIN_WORDS - 1].1])
        .collect()
}

fn holds(attributes: &[String], text: &str) -> bool {
    attributes.iter().any(|attribute| attribute.contains(text))
}

pub(super) fn line_at(source: &str, offset: usize) -> usize {
    source.as_bytes()[..offset.min(source.len())]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
        + 1
}
