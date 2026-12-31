//! The message check that closes a changed raise whose message is not on the
//! `raise` line.
//!
//! A one-line `raise E("text")` names its message in the missing check. A
//! wrapped `raise E(` and a message held in a local named only the type, or
//! nothing. A test that already checks the type then reads the same request
//! again after every rerun, although a message check is what closes the row.
//!
//! The named text is part of the argument the program passes to the class. It
//! holds no regular-expression metacharacter except `.`, comes from the
//! changed line when that line holds message text, and is short enough for a
//! one-line record. So `match=` with it finds the changed argument and does
//! not rest on text the edit kept. As for a one-line raise, a class that
//! rewrites its message, or an owner that catches the raise itself, can still
//! show a caller something else. Every other shape keeps the caller's own
//! wording.

use super::admission::nested_blocks;
use super::discriminators::first_python_string_literal;
use super::expr_full_name;
use super::message_pin::plain_message_runs;
use super::module_parse::parse_module_shared;
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start};
use rustpython_parser::ast::{Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Shorter text could sit in many messages, so it is not worth naming.
const SHORTEST_NAMED_TEXT: usize = 8;

/// Longer text is cut at a word end, so `explain --format agent` prints the
/// whole check on its record line.
const LONGEST_NAMED_TEXT: usize = 50;

/// `raises E matching "text"` for the raise that carries the changed line's
/// message.
pub(super) fn raised_message_discriminator(
    source: &str,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<String> {
    let (exception, runs) = raised_runs(source, line)?;
    let old = old_line_text
        .and_then(|old| raised_runs(&with_line(source, line, old)?, line))
        .map(
            |(old_exception, old_runs)| match old_exception == exception {
                // The gaps between runs hold a value or a character that a
                // pattern's `.` may match.
                true => old_runs.join("\0"),
                // Another class: a check of this one fails there with any text.
                false => String::new(),
            },
        );
    let named = named_text(
        &runs,
        line_text,
        old.as_deref().or(old_line_text),
        old.is_some(),
    )?;
    Some(format!("raises {exception} matching \"{named}\""))
}

/// The class and the plain message runs of the raise that `line` belongs to.
fn raised_runs(source: &str, line: usize) -> Option<(String, Vec<String>)> {
    let module = parse_module_shared(Path::new("<raised-message>"), source).ok()?;
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let (exception, message) = raise_at(&module.body, &SourceText::new(source), line)?;
    Some((exception, plain_message_runs(message)?))
}

/// `source` with its line `line` replaced by `old`, at the indentation the
/// line has now.
fn with_line(source: &str, line: usize, old: &str) -> Option<String> {
    let index = line.checked_sub(1)?;
    let current = source.lines().nth(index)?;
    let indent = &current[..current.len() - current.trim_start().len()];
    let replaced = format!("{indent}{}", old.trim());
    let lines: Vec<&str> = source
        .lines()
        .enumerate()
        .map(|(at, text)| if at == index { replaced.as_str() } else { text })
        .collect();
    Some(lines.join("\n"))
}

/// The class and message expression of the raise the changed line belongs to:
/// a wrapped raise around the line, a one-line `raise E(name)` right after
/// `name = <message>`, or that assignment itself.
fn raise_at<'a>(
    body: &'a [Stmt],
    source: &SourceText<'_>,
    line: usize,
) -> Option<(String, &'a Expr)> {
    let holds = |stmt: &Stmt| {
        (line_for_range_start(source, stmt.range())..=line_for_range_end(source, stmt.range()))
            .contains(&line)
    };
    let index = body.iter().position(holds)?;
    let stmt = &body[index];
    if let Some(block) = nested_blocks(stmt)
        .into_iter()
        .find(|block| block.iter().any(holds))
    {
        return raise_at(block, source, line);
    }
    match stmt {
        Stmt::Raise(_) => {
            let (exception, argument) = raised_argument(stmt)?;
            let Expr::Name(name) = argument else {
                // A one-line raise names its own message already.
                let wrapped = line_for_range_start(source, stmt.range())
                    != line_for_range_end(source, stmt.range());
                return wrapped.then_some((exception, argument));
            };
            let message = assigned(body.get(index.checked_sub(1)?)?, name.id.as_str())?;
            Some((exception, message))
        }
        Stmt::Assign(_) => {
            let (exception, argument) = raised_argument(body.get(index + 1)?)?;
            let Expr::Name(name) = argument else {
                return None;
            };
            Some((exception, assigned(stmt, name.id.as_str())?))
        }
        _ => None,
    }
}

/// `E` and `argument` of `raise E(argument)`.
fn raised_argument(stmt: &Stmt) -> Option<(String, &Expr)> {
    let Stmt::Raise(raise) = stmt else {
        return None;
    };
    let Expr::Call(call) = raise.exc.as_deref()? else {
        return None;
    };
    match call.args.as_slice() {
        [argument] if call.keywords.is_empty() => Some((expr_full_name(&call.func)?, argument)),
        _ => None,
    }
}

/// The value of `name = <value>`.
fn assigned<'a>(stmt: &'a Stmt, name: &str) -> Option<&'a Expr> {
    let Stmt::Assign(assign) = stmt else {
        return None;
    };
    match assign.targets.as_slice() {
        [Expr::Name(target)] if target.id.as_str() == name => Some(&assign.value),
        _ => None,
    }
}

/// The text to name: the first plain text of the message that a check would
/// not also find in `old`, cut to a length that fits a record line.
///
/// `old_is_message` says that `old` is the whole message before the edit, so
/// whatever it lacks comes from the changed line. Otherwise `old` is at most
/// the replaced line, and the text must be on the changed line itself, except
/// that a changed line which only opens the raise (`raise E(`) stands for the
/// message's first run.
fn named_text<'a>(
    runs: &'a [String],
    line_text: &str,
    old: Option<&str>,
    old_is_message: bool,
) -> Option<&'a str> {
    let on_line = first_python_string_literal(line_text);
    let on_line = on_line
        .as_deref()
        .map(|literal| literal.trim_matches(['"', '\'']).trim())
        .filter(|text| !text.is_empty());
    let opens_raise =
        line_text.trim_start().starts_with("raise ") && !line_text.contains(['"', '\'']);
    let nameable = |text: &str| {
        text.len() >= SHORTEST_NAMED_TEXT && !old.is_some_and(|old| pattern_finds(text, old))
    };
    let run = runs.iter().map(|run| run.trim()).find(|run| {
        nameable(run)
            && (old_is_message
                || opens_raise
                || line_text.contains(run)
                || on_line.is_some_and(|text| run.contains(text)))
    })?;
    // A run built from several lines is cut from the changed line's own text.
    let start = on_line
        .filter(|_| !line_text.contains(run))
        .and_then(|text| run.find(text))
        .unwrap_or(0);
    let tail = run.get(start..)?;
    // A change past the cut moves the start on, word by word.
    let later_words = tail
        .char_indices()
        .filter(|(_, ch)| ch.is_whitespace())
        .map(|(index, _)| tail[index..].trim_start());
    std::iter::once(tail)
        .chain(later_words)
        .map(shortened)
        .find(|text| nameable(text))
        .or(Some(run))
}

/// Whether `pytest.raises(match=text)` would find `text` in `message`. The
/// only character of a run that a pattern reads differently is `.`, which
/// matches any character.
fn pattern_finds(text: &str, message: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let message: Vec<char> = message.chars().collect();
    message.windows(text.len()).any(|part| {
        text.iter()
            .zip(part)
            .all(|(wanted, found)| *wanted == '.' || wanted == found)
    })
}

/// `text`, cut after its last whole word within [`LONGEST_NAMED_TEXT`].
fn shortened(text: &str) -> &str {
    if text.len() <= LONGEST_NAMED_TEXT {
        return text;
    }
    text.char_indices()
        .take_while(|(index, _)| *index <= LONGEST_NAMED_TEXT)
        .filter(|(_, ch)| ch.is_whitespace())
        .last()
        .map_or(text, |(index, _)| text[..index].trim_end())
}
