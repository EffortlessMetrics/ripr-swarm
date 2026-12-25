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
    code.match_indices(name).any(|(at, _)| {
        let rest = &code[at + name.len()..];
        let rest = rest.strip_prefix("?.").unwrap_or(rest).trim_start();
        !code[..at].ends_with(is_javascript_identifier_char) && rest.starts_with('(')
    })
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
mod tests {
    use super::function_names_at;

    #[test]
    fn the_changed_line_is_named_by_the_functions_that_hold_it() {
        let cases: [(&str, &[&str]); 16] = [
            (
                "const impl = (a) => (set, api) => {\n  api.persist = {\n    setOptions: (next) => {\n      if (\n        next.name",
                &["setOptions"],
            ),
            (
                "function outer() {\n  return {\n    async load<T>(id: T): Promise<void> {\n      go()",
                &["load", "outer"],
            ),
            ("const o = {\n  ready: () => done,", &["ready"]),
            ("const o = {\n  size: item => item.length,", &["size"]),
            ("const o = {\n  clear: () => { store.clear() },", &["clear"]),
            (
                "const o = {\n  run: async function () {\n    go()",
                &["run"],
            ),
            (
                "const o = {\n  first: () => {\n    go()\n  },\n  second: () => {\n    go()",
                &["second"],
            ),
            (
                "function useCount() {\n  const add = () => {\n    set((n) => {\n      return n",
                &["add", "useCount"],
            ),
            (
                "function f() {\n  if (a) {\n    for (const b of c) {\n      go()",
                &["f"],
            ),
            ("const o = {\n  get size() {\n    return 1", &[]),
            ("class A {\n  constructor(a) {\n    go()", &[]),
            ("const v = ready ? run : () => {\n  go()", &[]),
            ("const add: Adder = (a) => {\n  go()", &[]),
            (
                "const o = {\n  // fake: () => {\n  real: () => {\n    go('}')",
                &["real"],
            ),
            ("function f() {\n  done()\n}\n}\nnext", &[]),
            ("plain text", &[]),
        ];
        for (text, expected) in cases {
            assert_eq!(function_names_at(text), expected, "{text}");
        }
    }
}
