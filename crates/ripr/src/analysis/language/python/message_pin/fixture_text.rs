//! Message text behind a fixture the wider reading resolves (#23798).
//!
//! A conftest fixture that returns the owner is read like the construction
//! in the test body even beside an on-request fixture the test does not ask
//! for, and beside writers that run in test bodies and undo themselves. That
//! reading binds many more assertions to the owner. An edit that only changes
//! the text of a `raise` or `assert` message is rarely checked by any of
//! them: on seven projects 57 of 59 such edits passed the tests (#23803). So
//! where a related test takes its receiver through that wider reading, and no
//! related test spells any of the old text or a pattern that can match it,
//! such an edit is held at `weakly_exposed`.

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
    let candidates = || {
        related_candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
    };
    let wider = candidates().any(|candidate| {
        candidate
            .test
            .fixture_defs
            .iter()
            .any(|def| def.isolated_on_request || def.test_module_writes_late)
    });
    if !wider {
        return None;
    }
    let edit = message_text_only_edit(line_text, old_line_text?, owner, owner_source?, line)?;
    // A test may be the one that checks the text when it spells a literal
    // that holds the old text, or that one version contains and the other
    // does not, or a pattern that reads the two versions differently.
    let whole = |texts: &[(String, String)], old: bool| -> String {
        texts
            .iter()
            .map(|(before, after)| if old { before.as_str() } else { after.as_str() })
            .collect()
    };
    let (old_message, new_message) = (whole(&edit.texts, true), whole(&edit.texts, false));
    let tells_apart = |literal: &str| {
        !literal.is_empty()
            && edit.texts.iter().any(|(before, after)| {
                let (before, after) = (before.trim(), after.trim());
                before.contains(literal) != after.contains(literal)
                    || (before.chars().count() >= 4
                        && literal.contains(before) != literal.contains(after))
            })
    };
    // Only a test that can catch or capture the failure reads its text.
    let captures = |test: &super::super::PythonTest| {
        [
            "raises", "Raises", "except", "caplog", "capsys", "capfd", "warns",
        ]
        .iter()
        .any(|word| test.body_text.contains(word))
    };
    let read = candidates().any(|candidate| {
        let test = candidate.test;
        if !captures(test) {
            return false;
        }
        test.assertions.iter().any(|assertion| {
            literal_message_pattern(&assertion.text).is_some_and(|pattern| {
                pattern_reading(&pattern, &old_message) != pattern_reading(&pattern, &new_message)
            })
        }) || test
            .body_text
            .lines()
            .filter(|line| CHECK_WORDS.iter().any(|word| line.contains(word)))
            .any(|line| match code_and_literals(line) {
                Some((_, literals)) => literals.iter().any(|literal| tells_apart(literal)),
                // A line the scanner does not read (a triple-quoted literal)
                // counts when it spells the old text.
                None => edit.texts.iter().any(|(before, _)| {
                    before.trim().chars().count() >= 4 && line.contains(before.trim())
                }),
            })
    });
    if read {
        return None;
    }
    let statement = edit.statement;
    Some(MessagePinGap {
        action: "Add a test that reaches this statement and checks its message text.",
        discriminator: "the message text".to_string(),
        reason: format!(
            "the edit only changes the text of this `{statement}` message, and no related test spells that text"
        ),
        matches_neither_only: true,
    })
}

/// What a line that checks text spells. A literal elsewhere in a test (a
/// call argument, a docstring) says nothing about the message.
const CHECK_WORDS: [&str; 17] = [
    "assert",
    "match",
    "raises",
    "Raises",
    "warns",
    "==",
    "!=",
    " in ",
    "startswith",
    "endswith",
    "str(",
    "repr(",
    ".args",
    ".message",
    "caplog",
    "capsys",
    "capfd",
];

/// A message-text edit: the statement kind and the old and the new content of
/// each string literal that changed.
struct TextEdit {
    statement: &'static str,
    texts: Vec<(String, String)>,
}

/// An edit where the old and the new line differ only in the content of
/// string literals (an f-string counts whole, fields included), and the line
/// belongs to a message of the owner: the arguments of `raise Exc(...)`, the
/// message of `assert test, message`, or an assignment `name = ...` whose
/// name the owner reads only in those places.
fn message_text_only_edit(
    line_text: &str,
    old_line_text: &str,
    owner: &PythonOwner,
    source: &str,
    line: usize,
) -> Option<TextEdit> {
    let (new_code, new_literals) = code_and_literals(line_text.trim_end_matches(['\r', '\n']))?;
    let (old_code, old_literals) = code_and_literals(old_line_text.trim_end_matches(['\r', '\n']))?;
    if new_code != old_code || new_literals.len() != old_literals.len() {
        return None;
    }
    let changed: Vec<usize> = (0..new_literals.len())
        .filter(|index| new_literals[*index] != old_literals[*index])
        .collect();
    let first_changed = *changed.first()?;
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return None;
    };
    let text = SourceText::new(source);
    let (body, function_range) = owner_body(&module.body, &text, owner)?;
    let lines_of = |stmt: &Stmt| {
        line_for_range_start(&text, stmt.range())..=line_for_range_end(&text, stmt.range())
    };
    // Message regions of the owner, as byte ranges, and the statement at the
    // changed line.
    let mut regions: Vec<(usize, usize)> = Vec::new();
    let mut at_line: Option<&Stmt> = None;
    let mut pending = vec![body];
    while let Some(block) = pending.pop() {
        for stmt in block {
            match stmt {
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {
                    if lines_of(stmt).contains(&line) {
                        return None;
                    }
                }
                Stmt::Raise(raise) => {
                    let start = match raise.exc.as_deref() {
                        Some(Expr::Call(call)) => call.func.range().end(),
                        Some(exc) => exc.range().start(),
                        None => continue,
                    };
                    regions.push((usize::from(start), usize::from(stmt.range().end())));
                }
                Stmt::Assert(assert) => {
                    if let Some(message) = assert.msg.as_deref() {
                        regions.push((
                            usize::from(message.range().start()),
                            usize::from(message.range().end()),
                        ));
                    }
                }
                _ => pending.extend(nested_blocks(stmt)),
            }
            if lines_of(stmt).contains(&line)
                && !matches!(
                    stmt,
                    Stmt::If(_)
                        | Stmt::For(_)
                        | Stmt::AsyncFor(_)
                        | Stmt::While(_)
                        | Stmt::With(_)
                        | Stmt::AsyncWith(_)
                        | Stmt::Try(_)
                        | Stmt::TryStar(_)
                        | Stmt::Match(_)
                )
            {
                at_line = Some(stmt);
            }
        }
    }
    let line_start: usize = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    // Where the first changed literal opens on the line.
    let current = source.get(line_start..)?.lines().next()?;
    if current != line_text.trim_end_matches(['\r', '\n']) {
        return None;
    }
    let literal_at = line_start + literal_offset(current, first_changed)?;
    let in_region = |at: usize| {
        regions
            .iter()
            .any(|(start, end)| (*start..*end).contains(&at))
    };
    let statement = match at_line? {
        Stmt::Raise(_) if in_region(literal_at) => "raise",
        Stmt::Assert(_) if in_region(literal_at) => "assert",
        stmt @ (Stmt::Assign(_) | Stmt::AugAssign(_)) => {
            let target = match stmt {
                Stmt::Assign(assign) => match assign.targets.as_slice() {
                    [target] => target,
                    _ => return None,
                },
                Stmt::AugAssign(assign) if matches!(assign.op, ast::Operator::Add) => {
                    assign.target.as_ref()
                }
                _ => return None,
            };
            let Expr::Name(name) = target else {
                return None;
            };
            let name = name.id.as_str();
            let function = source
                .get(usize::from(function_range.start())..usize::from(function_range.end()))?;
            let base = usize::from(function_range.start());
            let mut reads = 0;
            for at in identifier_starts(function, name) {
                if inside_literal(function, at) {
                    continue;
                }
                let rest = function[at + name.len()..].trim_start_matches(' ');
                if in_region(base + at) {
                    reads += 1;
                } else if !rest
                    .strip_prefix("+=")
                    .or_else(|| rest.strip_prefix('='))
                    .is_some_and(|rest| !rest.starts_with('='))
                {
                    // Anything but another plain assignment of the name.
                    return None;
                }
            }
            if reads == 0 {
                return None;
            }
            "raise"
        }
        _ => return None,
    };
    Some(TextEdit {
        statement,
        texts: changed
            .into_iter()
            .map(|index| (old_literals[index].clone(), new_literals[index].clone()))
            .collect(),
    })
}

/// The body and range of the owner's `def`, sync or async, wherever it is
/// nested.
fn owner_body<'a>(
    block: &'a [Stmt],
    text: &SourceText<'_>,
    owner: &PythonOwner,
) -> Option<(&'a [Stmt], rustpython_parser::text_size::TextRange)> {
    for stmt in block {
        let (name, body, range) = match stmt {
            Stmt::FunctionDef(function) => (
                function.name.as_str(),
                function.body.as_slice(),
                function.range,
            ),
            Stmt::AsyncFunctionDef(function) => (
                function.name.as_str(),
                function.body.as_slice(),
                function.range,
            ),
            Stmt::ClassDef(class) => match owner_body(&class.body, text, owner) {
                Some(found) => return Some(found),
                None => continue,
            },
            _ => {
                for nested in nested_blocks(stmt) {
                    if let Some(found) = owner_body(nested, text, owner) {
                        return Some(found);
                    }
                }
                continue;
            }
        };
        if name == owner.name && line_for_range_start(text, range) == owner.start_line {
            return Some((body, range));
        }
        if let Some(found) = owner_body(body, text, owner) {
            return Some(found);
        }
    }
    None
}

/// Whether offset `at` of `text` sits inside a single-line string literal:
/// the quotes its line opens before it are not all closed.
fn inside_literal(text: &str, at: usize) -> bool {
    let line_start = text[..at].rfind('\n').map_or(0, |found| found + 1);
    let mut open: Option<char> = None;
    let mut chars = text[line_start..at].chars();
    while let Some(c) = chars.next() {
        match open {
            Some(_) if c == '\\' => {
                chars.next();
            }
            Some(quote) if c == quote => open = None,
            Some(_) => {}
            None if c == '#' => return false,
            None if c == '"' || c == '\'' => open = Some(c),
            None => {}
        }
    }
    open.is_some()
}

/// Start offsets of every whole-word occurrence of `name` in `text`.
fn identifier_starts<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    let word = |c: char| c == '_' || c.is_alphanumeric();
    text.match_indices(name).filter_map(move |(at, found)| {
        let before = text[..at].chars().next_back().is_some_and(word);
        let after = text[at + found.len()..].chars().next().is_some_and(word);
        (!before && !after).then_some(at)
    })
}

/// A line split into its code, with each string literal's content replaced
/// by a marker, and those contents in order. Prefix letters and quotes stay
/// in the code, so a changed prefix or quote is a code change. `None` for a
/// triple-quoted or unterminated literal; a comment is code.
fn code_and_literals(line: &str) -> Option<(String, Vec<String>)> {
    let mut code = String::with_capacity(line.len());
    let mut literals = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        code.push(c);
        if c == '#' {
            code.extend(chars);
            break;
        }
        if c != '"' && c != '\'' {
            continue;
        }
        if chars.peek() == Some(&c) {
            chars.next();
            if chars.peek() == Some(&c) {
                return None;
            }
            // An empty literal.
            code.push('\u{0}');
            code.push(c);
            literals.push(String::new());
            continue;
        }
        let mut content = String::new();
        loop {
            match chars.next()? {
                '\\' => {
                    content.push('\\');
                    content.push(chars.next()?);
                }
                end if end == c => break,
                other => content.push(other),
            }
        }
        code.push('\u{0}');
        code.push(c);
        literals.push(content);
    }
    Some((code, literals))
}

/// The byte offset in `line` where the content of literal number `index`
/// starts.
fn literal_offset(line: &str, index: usize) -> Option<usize> {
    let mut seen = 0;
    let mut chars = line.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '#' {
            return None;
        }
        if c != '"' && c != '\'' {
            continue;
        }
        if seen == index {
            return Some(at + 1);
        }
        seen += 1;
        loop {
            match chars.next()?.1 {
                '\\' => {
                    chars.next()?;
                }
                end if end == c => break,
                _ => {}
            }
        }
    }
    None
}
