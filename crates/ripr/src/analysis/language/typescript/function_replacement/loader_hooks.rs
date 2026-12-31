//! A test file that replaces Node's CommonJS loader (`Module._load = ...`,
//! `Module._resolveFilename = ...`), so a later `require` of the owner's
//! module may run something else (#22594).
//!
//! The common stub of one absent package hands every other request on:
//!
//! ```js
//! const load = Module._load;
//! Module._load = function (request) {
//!   if (request === 'vscode') return fake;
//!   return load.apply(this, arguments);
//! };
//! ```
//!
//! That form and the restore (`Module._load = load`) replace nothing here.
//! Any other write counts, because the text does not say what it answers.

use super::{assignment_follows, in_comment_line, plain_string_literal, word_offsets};

const HOOKS: [&str; 2] = ["_load", "_resolveFilename"];

/// Whether `source` may hand a later `require` of a workspace module another
/// module. `code` is `source` with literals and comments masked in place.
pub(super) fn replaces_loads(source: &str, code: &str) -> bool {
    HOOKS.iter().any(|hook| {
        word_offsets(code, hook).any(|at| {
            let after = at + hook.len();
            code[..at].trim_end().ends_with('.')
                && !in_comment_line(code, at)
                && assignment_follows(&code[after..])
                && !hands_modules_on(source, code, after, hook)
        }) || word_offsets(source, hook).any(|at| stubbed_by_name(source, at, hook))
    })
}

/// `sinon.stub(Module, '_load')`, `mock.method(Module, '_load', fake)` and
/// `jest.spyOn(Module, '_load').mockImplementation(fake)`.
fn stubbed_by_name(source: &str, at: usize, hook: &str) -> bool {
    let before = &source[..at];
    let after = &source[at + hook.len()..];
    let Some(quote) = before.chars().next_back().filter(|ch| "'\"`".contains(*ch)) else {
        return false;
    };
    let Some(after) = after.strip_prefix(quote) else {
        return false;
    };
    let before = before[..before.len() - 1].trim_end();
    if !before.ends_with(',') || in_comment_line(source, at) {
        return false;
    }
    let after = after.trim_start();
    if let Some(rest) = after.strip_prefix(')') {
        let callee = before.rsplit('(').nth(1).unwrap_or(before);
        return callee.trim_end().ends_with("stub") || rest.trim_start().starts_with(".mock");
    }
    after.starts_with(',')
}

/// Whether the value assigned at `from` keeps every module that is not a
/// named package: the real loader, or a function that answers only requests
/// equal to a bare package name and passes the rest to the real loader.
fn hands_modules_on(source: &str, code: &str, from: usize, hook: &str) -> bool {
    let Some(value) = code[from..]
        .trim_start()
        .strip_prefix('=')
        .map(str::trim_start)
    else {
        return false;
    };
    let start = code.len() - value.len();
    let name = leading_name(value);
    if !name.is_empty() && ends_statement(&value[name.len()..]) {
        return is_real_loader(code, name, hook);
    }
    let Some(open) = value.find('{') else {
        return false;
    };
    let Some(request) = first_parameter(&value[..open]) else {
        return false;
    };
    let Some(end) = closing(&value[open..]) else {
        return false;
    };
    let mut at = start + open + 1;
    let end = start + open + end;
    loop {
        at += code[at..end].len() - code[at..end].trim_start().len();
        let statement = &code[at..end];
        if let Some(rest) = statement.strip_prefix("return") {
            return rest.starts_with(char::is_whitespace)
                && calls_real_loader(code, rest.trim(), request, hook);
        }
        let Some(rest) = statement.strip_prefix("if") else {
            return false;
        };
        let condition = at + statement.len() - rest.trim_start().len();
        let Some(close) = closing(&code[condition..end]) else {
            return false;
        };
        let named = source[condition + 1..condition + close]
            .split("||")
            .all(|part| names_a_package(part, request));
        if !named {
            return false;
        }
        let rest = code[condition + close + 1..end].trim_start();
        let taken = if rest.starts_with('{') {
            closing(rest).map(|close| close + 1)
        } else {
            rest.find(';').map(|semicolon| semicolon + 1)
        };
        let Some(taken) = taken else {
            return false;
        };
        at = end - rest.len() + taken;
    }
}

/// `request === 'vscode'`: a bare name, which no path of the workspace is.
fn names_a_package(condition: &str, request: &str) -> bool {
    condition
        .trim()
        .strip_prefix(request)
        .map(str::trim_start)
        .and_then(|rest| rest.strip_prefix("===").or_else(|| rest.strip_prefix("==")))
        .and_then(|literal| plain_string_literal(literal.trim()))
        .is_some_and(|name| !name.starts_with(['.', '/', '#']))
}

/// `load(request, parent)`, `load.call(this, request)` or
/// `load.apply(this, arguments)`, as the whole returned value.
fn calls_real_loader(code: &str, value: &str, request: &str, hook: &str) -> bool {
    let value = value.trim_end_matches(';').trim_end();
    let name = leading_name(value);
    let call = &value[name.len()..];
    let name = name
        .strip_suffix(".apply")
        .or_else(|| name.strip_suffix(".call"))
        .unwrap_or(name);
    call.starts_with('(')
        && closing(call) == Some(call.len() - 1)
        && (word_offsets(call, request).next().is_some()
            || word_offsets(call, "arguments").next().is_some())
        && is_real_loader(code, name, hook)
}

/// Whether `name` is assigned from the loader once and from nothing else.
fn is_real_loader(code: &str, name: &str, hook: &str) -> bool {
    let mut real = false;
    for at in word_offsets(code, name) {
        let Some(value) = code[at + name.len()..].trim_start().strip_prefix('=') else {
            continue;
        };
        if value.starts_with(['=', '>']) {
            continue;
        }
        let value = value.trim_start();
        let from = leading_name(value);
        if !from.ends_with(&format!(".{hook}")) || !ends_statement(&value[from.len()..]) {
            return false;
        }
        real = true;
    }
    real
}

/// The dotted name `text` starts with.
fn leading_name(text: &str) -> &str {
    let end = text
        .find(|ch: char| ch != '.' && !super::is_javascript_identifier_char(ch))
        .unwrap_or(text.len());
    &text[..end]
}

fn ends_statement(after: &str) -> bool {
    let after = after.trim_start_matches([' ', '\t', '\r']);
    after.is_empty() || after.starts_with([';', '\n', '}', ','])
}

/// The first parameter of the function whose header is `header`.
fn first_parameter(header: &str) -> Option<&str> {
    let list = match header.split_once('(') {
        Some((_, list)) => list,
        None => header,
    };
    let name = leading_name(list.trim_start());
    let after = list.trim_start()[name.len()..].trim_start();
    (!name.is_empty()
        && !name.contains('.')
        && (after.starts_with([',', ')', ':']) || after.starts_with("=>")))
    .then_some(name)
}

/// The offset of the bracket that closes the one `text` starts with.
fn closing(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;
