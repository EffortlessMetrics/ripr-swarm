//! Tests that call the function holding the changed line come first (#21405).
//!
//! An owner is often an outer function that builds an object of methods:
//!
//! ```ts
//! const persistImpl = (config, options) => (set, get, api) => {
//!   api.persist = {
//!     setOptions: (next) => { /* changed line */ },
//!   }
//! }
//! ```
//!
//! Every test that reaches `persistImpl` is related to the change, so the
//! file name used to decide which one was shown first and named as the fix
//! site. [`callers_first`] finds the named functions around the changed line
//! and moves the tests that call the nearest one ahead of equally related,
//! equally strong tests. It only breaks ties: no test is added, dropped or
//! given a different oracle.

use super::classifier::owner_source_lines;
use super::related_tests::{candidate_rank, is_javascript_identifier_char};
use super::tests_extract::mask_comments_and_strings_text;
use super::*;

/// The candidates with callers of the changed inner function first among
/// equals. `None` when no order would change.
pub(super) fn callers_first<'a>(
    owner: &TypeScriptOwner,
    line: usize,
    candidates: &[TypeScriptRelatedCandidate<'a>],
    workspace_root: Option<&Path>,
) -> Option<Vec<TypeScriptRelatedCandidate<'a>>> {
    if candidates.len() < 2 {
        return None;
    }
    for name in enclosing_function_names(owner, line, workspace_root) {
        let calls: Vec<bool> = candidates
            .iter()
            .map(|candidate| test_calls(candidate.test, &name))
            .collect();
        // A name no test calls (a private helper) says nothing about which
        // test to prefer, so the next function out decides.
        if !calls.contains(&true) {
            continue;
        }
        let mut ranked: Vec<_> = candidates.iter().copied().zip(calls).collect();
        ranked.sort_by_key(|(candidate, calls)| {
            let (relation, strength) = candidate_rank(candidate);
            std::cmp::Reverse((relation, strength, *calls))
        });
        return Some(ranked.into_iter().map(|(candidate, _)| candidate).collect());
    }
    None
}

/// Whether the test's code calls `name`, on any receiver or bare.
fn test_calls(test: &TypeScriptTest, name: &str) -> bool {
    let body = test.reach_body_text.as_deref().unwrap_or(&test.body_text);
    if !body.contains(name) {
        return false;
    }
    let code = mask_comments_and_strings_text(body);
    code.match_indices(name)
        .any(|(at, _)| is_named_function_call(body, &code, at, name))
}

/// A call of the enclosing function `name`: bare `name(`, optional `name?.(`,
/// or `recv.name(`. Builtin collection receivers (`new Set()`, `new Map()`,
/// array literals, …) are not credited (#21464).
pub(super) fn is_named_function_call(body: &str, code: &str, at: usize, name: &str) -> bool {
    let rest = &code[at + name.len()..];
    let rest = rest.strip_prefix("?.").unwrap_or(rest).trim_start();
    if code[..at].ends_with(is_javascript_identifier_char) || !rest.starts_with('(') {
        return false;
    }
    let Some(dot_at) = at
        .checked_sub(1)
        .filter(|&index| code.as_bytes().get(index) == Some(&b'.'))
    else {
        return true;
    };
    if code
        .as_bytes()
        .get(dot_at.wrapping_sub(1))
        .is_some_and(|byte| *byte == b']' || *byte == b')')
    {
        return true;
    }
    let Some(ident) = receiver_identifier_before_dot(code, dot_at) else {
        return true;
    };
    let before = code[..dot_at].trim_end();
    let ident_start = before
        .trim_end_matches(is_javascript_identifier_char)
        .len();
    if ident_start > 0 && before.as_bytes().get(ident_start - 1) == Some(&b'.') {
        return true;
    }
    !obvious_local_collection_receiver(body, ident, dot_at)
}

/// The identifier immediately before `.` in `code[..dot_at]`.
fn receiver_identifier_before_dot(code: &str, dot_at: usize) -> Option<&str> {
    let before = code[..dot_at].trim_end();
    if before.is_empty() {
        return None;
    }
    let start = before.trim_end_matches(is_javascript_identifier_char).len();
    let ident = &before[start..];
    (!ident.is_empty() && ident.chars().all(is_javascript_identifier_char)).then_some(ident)
}

/// `true` when `ident` is bound in `body` to a fresh builtin collection the
/// test alone owns (`const z = new Set()`), not a product under test.
fn obvious_local_collection_receiver(body: &str, ident: &str, use_site: usize) -> bool {
    let masked = mask_comments_and_strings_text(body);
    let use_end = use_site.min(masked.len());
    let mut last_fresh: Option<bool> = None;
    for keyword in ["const", "let"] {
        let mut search = 0usize;
        let marker = format!("{keyword} {ident}");
        while let Some(at) = masked[search..use_end].find(&marker) {
            let at = search + at;
            let tail = masked[at + marker.len()..].trim_start();
            if !tail.starts_with('=') {
                search = at + marker.len();
                continue;
            }
            let init = cut_binding_initializer(tail.trim_start_matches('=').trim_start());
            let fresh = initializes_obvious_fresh_collection(init);
            if let Some(previous) = last_fresh
                && previous != fresh
            {
                return false;
            }
            last_fresh = Some(fresh);
            search = at + marker.len();
        }
    }
    last_fresh == Some(true)
}

fn cut_binding_initializer(init: &str) -> &str {
    let mut depth_paren = 0i32;
    let mut depth_bracket = 0i32;
    let mut depth_angle = 0i32;
    for (index, ch) in init.char_indices() {
        match ch {
            '(' => depth_paren += 1,
            ')' => depth_paren -= 1,
            '[' => depth_bracket += 1,
            ']' => depth_bracket -= 1,
            '<' if depth_paren == 0 && depth_bracket == 0 => depth_angle += 1,
            '>' if depth_angle > 0 => depth_angle -= 1,
            ';' | '\n' if depth_paren == 0 && depth_bracket == 0 && depth_angle == 0 => {
                return init[..index].trim_end();
            }
            _ => {}
        }
    }
    init.trim_end()
}

fn rest_after_balanced_delimiter(init: &str, open: u8, close: u8) -> Option<&str> {
    let mut depth = 0i32;
    for (index, byte) in init.bytes().enumerate() {
        if byte == open {
            depth += 1;
        } else if byte == close {
            depth -= 1;
            if depth == 0 {
                return init.get(index + 1..);
            }
        }
    }
    None
}

fn initializes_obvious_fresh_collection(init: &str) -> bool {
    let init = init.trim_start();
    if init.starts_with('[') {
        return rest_after_balanced_delimiter(init, b'[', b']')
            .is_some_and(|rest| rest.trim_start().is_empty());
    }
    const HEADS: &[&str] = &["new WeakMap", "new WeakSet", "new Map", "new Set"];
    let Some(rest) = HEADS.iter().find_map(|head| init.strip_prefix(head)) else {
        return false;
    };
    match rest.chars().next() {
        Some('(') | Some('<') => {}
        _ => return false,
    }
    let Some(paren_at) = init.find('(') else {
        return false;
    };
    rest_after_balanced_delimiter(&init[paren_at..], b'(', b')')
        .is_some_and(|rest| rest.trim_start().is_empty())
}

/// Names of the functions inside `owner` whose text holds `line`, innermost
/// first. The owner's own name is left out: every related test reaches it.
fn enclosing_function_names(
    owner: &TypeScriptOwner,
    line: usize,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let first_line = if owner.source_text.is_some() {
        owner.source_start_line()
    } else {
        owner.start_line
    };
    let Some(index) = line.checked_sub(first_line) else {
        return Vec::new();
    };
    let Some(lines) = owner_source_lines(owner, workspace_root) else {
        return Vec::new();
    };
    let Some(before) = lines.get(..=index) else {
        return Vec::new();
    };
    let mut names = function_names_at(&before.join("\n"));
    names.retain(|name| *name != owner.name);
    names
}

/// Names of the functions open on the last line of `text`, innermost first,
/// including one that opens and closes on that line.
fn function_names_at(text: &str) -> Vec<String> {
    let code = mask_comments_and_strings_text(text);
    let last_line = code.rfind('\n').map_or(0, |at| at + 1);
    let mut open: Vec<Option<&str>> = Vec::new();
    let mut on_line: Option<&str> = None;
    for (at, ch) in code.char_indices() {
        match ch {
            '{' => {
                let name = function_name(&code[..at]);
                if at >= last_line && on_line.is_none() {
                    on_line = name;
                }
                open.push(name);
            }
            '}' => {
                // The changed line's own closing brace still belongs to it.
                if at < last_line && open.pop().is_none() {
                    return Vec::new();
                }
            }
            // `hasHydrated: () => hydrated,` has no braces.
            '>' if at >= last_line && on_line.is_none() && code[..at].ends_with('=') => {
                on_line = function_name(&code[..=at]);
            }
            _ => {}
        }
    }
    let mut names: Vec<String> = Vec::new();
    for name in on_line.into_iter().chain(open.into_iter().rev().flatten()) {
        if !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// The name of the function whose body starts right after `header`: a method
/// (`name(..)`), a declaration (`function name(..)`), or a function stored
/// under a key or variable (`name: (..) =>`, `name = function (..)`). `None`
/// for control flow, accessors, callbacks and anything else.
fn function_name(header: &str) -> Option<&str> {
    let header = header.trim_end();
    let arrow = header.strip_suffix("=>").map(str::trim_end);
    let signature = arrow.unwrap_or(header);
    let before = match before_parameters(signature) {
        Some(before) => before,
        // `name: value => ...`
        None if arrow.is_some() => {
            let (before, parameter) = split_word(signature);
            (!parameter.is_empty()).then_some(before)?
        }
        None => return None,
    };
    let (ahead, word) = split_word(before);
    if arrow.is_some() {
        return stored_name(if word == "async" { ahead } else { before });
    }
    if word == "function" {
        let (outer, modifier) = split_word(ahead);
        return stored_name(if modifier == "async" { outer } else { ahead });
    }
    let accessor = matches!(split_word(ahead).1, "get" | "set");
    let keyword = matches!(
        word,
        "" | "if" | "for" | "while" | "switch" | "catch" | "with" | "await" | "constructor"
    );
    (!keyword && !accessor).then_some(word)
}

/// The text before the parameter list that ends `signature`, with a return
/// type and type parameters removed.
fn before_parameters(signature: &str) -> Option<&str> {
    let close = signature.rfind(')')?;
    let returns = signature[close + 1..].trim();
    if !returns.is_empty() && (!returns.starts_with(':') || returns.contains(['{', '}', ';', '=']))
    {
        return None;
    }
    let before = before_opener(&signature[..=close], '(', ')')?.trim_end();
    if before.ends_with('>') && !before.ends_with("=>") {
        return Some(before_opener(before, '<', '>')?.trim_end());
    }
    Some(before)
}

/// The text before the `open` that matches the `close` ending `text`.
fn before_opener(text: &str, open: char, close: char) -> Option<&str> {
    let mut depth = 0usize;
    for (at, ch) in text.char_indices().rev() {
        if ch == close {
            depth += 1;
        } else if ch == open {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(&text[..at]);
            }
        }
    }
    None
}

/// The key or variable a function value is stored under: `name:` in an object
/// literal, or `name =`.
fn stored_name(before: &str) -> Option<&str> {
    let before = before.trim_end();
    if let Some(target) = before.strip_suffix(':') {
        let (ahead, name) = split_word(target);
        // `ready ? run : () => ..` is a conditional, not a key.
        return (!name.is_empty() && ahead.trim_end().ends_with(['{', ','])).then_some(name);
    }
    let (ahead, name) = split_word(before.strip_suffix('=')?);
    // `const name: Type = ..` ends with the type, which is not the name.
    (!name.is_empty() && !ahead.trim_end().ends_with([':', '|', '&', '<'])).then_some(name)
}

/// `text` split before its trailing identifier; the word is empty when it
/// does not end with one.
fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim_end();
    text.split_at(text.trim_end_matches(is_javascript_identifier_char).len())
}

#[cfg(test)]
mod tests;
