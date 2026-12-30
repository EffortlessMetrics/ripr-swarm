//! A changed line inside a `catch` arm that no related test can reach
//! (RIPR-SPEC-0246 rule 6, #9437).
//!
//! `catch { return fallback; }` runs only when the guarded call throws or
//! rejects. When no related test file holds any signal that could make a call
//! throw or reject, the changed line never runs under the suite, so an exact
//! oracle on the happy path passes on both versions. The rule only withdraws
//! credit, and only when both facts are positively established; anything it
//! cannot read keeps the ladder verdict.

use super::classifier::ts_mask_keeping_byte_offsets;

/// Lower-case fragments that may make a call throw or reject, explicitly or
/// through bad input. Deliberately generous: any hit keeps the ladder verdict.
const THROW_SIGNALS: [&str; 20] = [
    "reject",
    "throw",
    "error",
    "exception",
    "fail",
    "abort",
    "timeout",
    "catch",
    "boom",
    "invalid",
    "bad",
    "malformed",
    "corrupt",
    "parse",
    "missing",
    "nonexist",
    "null",
    "undefined",
    "empty",
    "nan",
];

/// `true` when the text of a related test file holds a signal that could make
/// a guarded call throw or reject. Comments and string contents count too.
pub(crate) fn may_throw_or_reject(test_file_text: &str) -> bool {
    let lower = test_file_text.to_ascii_lowercase();
    THROW_SIGNALS.iter().any(|signal| lower.contains(signal))
}

/// One open `{` block while scanning.
struct Open {
    at: usize,
    /// `catch` clause (with the try body it guards) or `.catch(` handler
    /// (with the receiver text it guards).
    catch_guarding: Option<String>,
    is_try: bool,
}

/// `true` when the changed line is located exactly in the owner's source and
/// sits inside a `catch (...) { }` clause or a `.catch(` handler body, and the
/// code that catch guards is plain: it calls only owner parameters and holds no
/// `new`, member access, indexing, `throw` or immediately invoked expression.
/// A guarded call that can fail by itself (`JSON.parse`, a null dereference)
/// keeps the ladder verdict.
pub(crate) fn changed_line_in_catch_arm(
    owner_source: &str,
    start_line: usize,
    changed_line: usize,
    line_text: &str,
    params: &[String],
) -> bool {
    catch_guarded_code(owner_source, start_line, changed_line, line_text).is_some_and(|guarded| {
        guarded
            .iter()
            .all(|text| is_plain_guarded_code(text, params))
    })
}

/// #17777: the owner parameter whose text is the only input of the code the
/// changed line's `catch` guards, when that code is exactly one
/// `[return] [const|let|var] [name =] JSON.parse(param)` statement and the
/// changed line sits in exactly one catch arm. `JSON.parse` of a string
/// throws only on text that is not JSON, so a test that passes valid JSON
/// literals never runs the arm. Anything else is `None`.
pub(crate) fn catch_arm_guarding_json_parse(
    owner_source: &str,
    start_line: usize,
    changed_line: usize,
    line_text: &str,
    params: &[String],
) -> Option<String> {
    let guarded = catch_guarded_code(owner_source, start_line, changed_line, line_text)?;
    let [text] = guarded.as_slice() else {
        return None;
    };
    let mut statements = text
        .split([';', '\n'])
        .map(str::trim)
        .filter(|statement| !statement.is_empty());
    let statement = statements.next()?;
    if statements.next().is_some() {
        return None;
    }
    let mut rest = strip_word(statement, "return");
    for keyword in ["const", "let", "var"] {
        rest = strip_word(rest, keyword);
    }
    // An optional plain `name =` target.
    if let Some((target, value)) = rest.split_once('=')
        && !value.starts_with('=')
        && !target.trim().is_empty()
        && target
            .trim()
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$'))
    {
        rest = value.trim_start();
    }
    let argument = rest.strip_prefix("JSON.parse(")?.strip_suffix(')')?.trim();
    params
        .iter()
        .any(|param| param == argument)
        .then(|| argument.to_string())
}

/// `true` when a related test's owner-call argument is a quoted string literal
/// with no escape that `JSON.parse` accepts. Anything else (a variable, a
/// template, an escape this reader does not decode, invalid JSON) is `false`.
pub(crate) fn argument_is_valid_json_literal(argument: &str) -> bool {
    let argument = argument.trim();
    let Some(quote) = argument.chars().next().filter(|c| matches!(c, '\'' | '"')) else {
        return false;
    };
    let Some(inner) = argument
        .strip_prefix(quote)
        .and_then(|rest| rest.strip_suffix(quote))
    else {
        return false;
    };
    !inner.contains(quote)
        && !inner.contains('\\')
        && !inner.contains(['\n', '\r'])
        && serde_json::from_str::<serde_json::Value>(inner).is_ok()
}

/// The code each enclosing `catch` arm of the changed line guards, innermost
/// last, when the changed line is located exactly in the owner's source and
/// sits inside at least one `catch (...) { }` clause or `.catch(` handler
/// body. Masked: literals and comments are blanked.
fn catch_guarded_code(
    owner_source: &str,
    start_line: usize,
    changed_line: usize,
    line_text: &str,
) -> Option<Vec<String>> {
    let wanted = line_text.trim();
    if wanted.is_empty() || wanted.starts_with('}') || owner_source.contains('\r') {
        return None;
    }
    let lines: Vec<&str> = owner_source.lines().collect();
    let index = changed_line
        .checked_sub(start_line)
        .filter(|at| lines.get(*at).is_some_and(|line| line.trim() == wanted))?;
    let target: usize = lines.iter().take(index).map(|line| line.len() + 1).sum();
    let masked = ts_mask_keeping_byte_offsets(owner_source);
    if masked.len() != owner_source.len() {
        return None;
    }
    let mut stack: Vec<Open> = Vec::new();
    let mut header_start = 0usize;
    let mut last_closed_try: Option<String> = None;
    for (at, c) in masked.char_indices() {
        if at >= target {
            break;
        }
        match c {
            '{' => {
                let header = masked[header_start..at].trim();
                let after_brace = masked[..header_start].trim_end().ends_with('}');
                let catch_guarding = catch_clause(header, after_brace, last_closed_try.take())
                    .or_else(|| dot_catch_receiver(header));
                stack.push(Open {
                    at,
                    catch_guarding,
                    // Without semicolons (`let result\n  try {`) the header
                    // also holds the previous statement: its last line is
                    // the `try` (#17777).
                    is_try: header.lines().next_back().map(str::trim) == Some("try"),
                });
                header_start = at + 1;
            }
            '}' => {
                last_closed_try = stack
                    .pop()
                    .filter(|open| open.is_try)
                    .map(|open| masked[open.at + 1..at].to_string());
                header_start = at + 1;
            }
            ';' => header_start = at + 1,
            _ => {}
        }
    }
    let guarded: Vec<String> = stack
        .into_iter()
        .filter_map(|open| open.catch_guarding)
        .collect();
    (!guarded.is_empty()).then_some(guarded)
}

/// A `catch` clause header that directly follows a closed `try` block: the
/// try body it guards.
fn catch_clause(header: &str, after_brace: bool, closed_try: Option<String>) -> Option<String> {
    let rest = header.strip_prefix("catch")?;
    if !after_brace
        || !rest
            .chars()
            .next()
            .is_none_or(|c| c == '(' || c.is_whitespace())
    {
        return None;
    }
    closed_try
}

/// The text before a `{` opens the body of a function passed to `.catch(`:
/// the receiver the handler guards (the header text before `.catch(`).
fn dot_catch_receiver(header: &str) -> Option<String> {
    let at = header.rfind(".catch(")?;
    let after = &header[at + ".catch(".len()..];
    let mut depth = 1i32;
    for c in after.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        // The `.catch(` call closed before the brace: not its handler body.
        if depth == 0 {
            return None;
        }
    }
    (after.contains("=>") || after.contains("function")).then(|| header[..at].to_string())
}

/// `true` when every statement of masked guarded code is exactly
/// `[return] [await] param(<identifier or literal args>)`. Any operator, member
/// access, nested call or other form (`0 in read()`, `read() + 1`, `new X`,
/// `JSON.parse(s)`) can fail on its own and keeps the ladder verdict.
fn is_plain_guarded_code(text: &str, params: &[String]) -> bool {
    let mut statements = 0usize;
    for statement in text.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        if !is_plain_statement(statement, params) {
            return false;
        }
        statements += 1;
    }
    statements > 0
}

fn strip_word<'a>(text: &'a str, word: &str) -> &'a str {
    match text.strip_prefix(word) {
        Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
        _ => text,
    }
}

fn is_plain_statement(statement: &str, params: &[String]) -> bool {
    let rest = strip_word(statement, "return");
    let rest = strip_word(rest, "await");
    let name_len = rest
        .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .unwrap_or(rest.len());
    let (name, after) = rest.split_at(name_len);
    if name.is_empty() || !params.iter().any(|p| p == name) {
        return false;
    }
    let Some(args) = after
        .trim_start()
        .strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
    else {
        return false;
    };
    args.chars().all(|c| {
        crate::analysis::is_name_letter(c)
            || c.is_whitespace()
            || matches!(c, '_' | '$' | ',' | '"' | '\'' | '`')
    })
}

#[cfg(test)]
mod tests;
