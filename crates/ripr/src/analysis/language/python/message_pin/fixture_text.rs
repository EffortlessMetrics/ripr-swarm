//! Message text behind a fixture the wider reading resolves (#23798).
//!
//! A conftest fixture that returns the owner is read like the construction
//! in the test body even beside an on-request fixture the test does not ask
//! for, and beside writers that run in test bodies and undo themselves. That
//! reading binds many more assertions to the owner. An edit that only changes
//! the text of a `raise` or `assert` message is rarely checked by any of
//! them: on seven projects 57 of 59 such edits passed the tests (#23803). So
//! where a related test takes its receiver through that wider reading, such
//! an edit is held at `weakly_exposed`. A test that builds the receiver in
//! its own body keeps the reading it had.

use super::*;
use rustpython_parser::ast::Ranged;

/// The gap of a message-text edit whose related tests resolve their receiver
/// only through the wider fixture reading.
pub(in crate::analysis::language::python) fn python_fixture_message_text_gap(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<MessagePinGap> {
    let wider = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .any(|candidate| {
            candidate
                .test
                .fixture_defs
                .iter()
                .any(|def| def.isolated_on_request || def.test_module_writes_late)
        });
    if !wider {
        return None;
    }
    let statement = message_text_only_edit(line_text, old_line_text?, owner, owner_source?, line)?;
    Some(MessagePinGap {
        action: "Add a test that reaches this statement and checks its message text.",
        discriminator: "the message text".to_string(),
        reason: format!(
            "the edit only changes the text of this `{statement}` message, and no related assertion is read to check that text"
        ),
        matches_neither_only: true,
    })
}

/// `raise` or `assert` when the old and the new line differ only inside the
/// content of a string literal of that statement's message: the arguments of
/// `raise Exc(...)`, or the message of `assert test, message`. The differing
/// text holds no quote, backslash, `%` or brace, so the literal keeps its
/// shape and its format fields, and it sits outside an f-string's braces.
fn message_text_only_edit(
    line_text: &str,
    old_line_text: &str,
    owner: &PythonOwner,
    source: &str,
    line: usize,
) -> Option<&'static str> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return None;
    };
    let text = SourceText::new(source);
    let is_owner = |function: &ast::StmtFunctionDef| {
        function.name.as_str() == owner.name
            && line_for_range_start(&text, function.range) == owner.start_line
    };
    let function = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if is_owner(function) => Some(function),
        Stmt::ClassDef(class) => class.body.iter().find_map(|inner| match inner {
            Stmt::FunctionDef(function) if is_owner(function) => Some(function),
            _ => None,
        }),
        _ => None,
    })?;
    let holds = |stmt: &Stmt| {
        (line_for_range_start(&text, stmt.range())..=line_for_range_end(&text, stmt.range()))
            .contains(&line)
    };
    let mut found: Option<(&'static str, usize, usize)> = None;
    let mut pending = vec![function.body.as_slice()];
    while let Some(block) = pending.pop() {
        for stmt in block {
            match stmt {
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
                Stmt::Raise(raise) if holds(stmt) => {
                    let Some(Expr::Call(call)) = raise.exc.as_deref() else {
                        return None;
                    };
                    found = Some((
                        "raise",
                        usize::from(call.func.range().end()),
                        usize::from(call.range().end()),
                    ));
                }
                Stmt::Assert(assert) if holds(stmt) => {
                    let message = assert.msg.as_deref()?;
                    found = Some((
                        "assert",
                        usize::from(message.range().start()),
                        usize::from(message.range().end()),
                    ));
                }
                _ => pending.extend(nested_blocks(stmt)),
            }
        }
    }
    let (statement, start, end) = found?;
    let region = source.get(start..end)?;
    if region.contains("\"\"\"") || region.contains("'''") || region.contains("\\\n") {
        return None;
    }
    // The changed line as the source holds it, and where it starts.
    let line_start: usize = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let current = source.get(line_start..)?.lines().next()?;
    if current != line_text.trim_end_matches(['\r', '\n']) || current == old_line_text {
        return None;
    }
    let prefix = current
        .bytes()
        .zip(old_line_text.bytes())
        .take_while(|(new, old)| new == old)
        .count();
    let tail = current.len().min(old_line_text.len()) - prefix;
    let suffix = current
        .bytes()
        .rev()
        .zip(old_line_text.bytes().rev())
        .take(tail)
        .take_while(|(new, old)| new == old)
        .count();
    let new_part = current.get(prefix..current.len() - suffix)?;
    let old_part = old_line_text.get(prefix..old_line_text.len() - suffix)?;
    let plain = |part: &str| !part.contains(['"', '\'', '\\', '%', '{', '}', '#']);
    if !plain(new_part) || !plain(old_part) {
        return None;
    }
    if line_start + prefix < start || line_start + current.len() - suffix > end {
        return None;
    }
    inside_literal_text(current, prefix).then_some(statement)
}

/// Whether byte `at` of `line` sits in the content of a string literal that
/// opens on the line, outside the braces of an f-string. The line holds no
/// triple quote and starts outside a literal.
fn inside_literal_text(line: &str, at: usize) -> bool {
    // The open literal: its quote, whether it is an f-string, brace depth.
    let mut open: Option<(char, bool, usize)> = None;
    let mut chars = line.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        if index >= at {
            break;
        }
        match open {
            None if c == '#' => return false,
            None if c == '"' || c == '\'' => {
                let kind = line.get(..index).map_or("", |head| {
                    let start = head
                        .rfind(|c: char| !c.is_ascii_alphabetic())
                        .map_or(0, |at| at + 1);
                    head.get(start..).unwrap_or("")
                });
                open = Some((c, kind.contains(['f', 'F']), 0));
            }
            None => {}
            Some(_) if c == '\\' => {
                chars.next();
            }
            Some((quote, _, _)) if c == quote => open = None,
            Some((quote, true, depth)) if c == '{' => {
                if depth == 0 && chars.peek().is_some_and(|(_, next)| *next == '{') {
                    chars.next();
                } else {
                    open = Some((quote, true, depth + 1));
                }
            }
            Some((quote, true, depth)) if c == '}' && depth > 0 => {
                open = Some((quote, true, depth - 1));
            }
            Some(_) => {}
        }
    }
    matches!(open, Some((_, _, 0)))
}
