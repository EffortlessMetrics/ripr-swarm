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
//!
//! [`handed_out_functions`] finds the ones among those functions that only a
//! caller outside the owner can run. An error check that does not run such a
//! function saw another error (#22675).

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

/// The functions around the changed line that the owner declares and only
/// hands out: every use of the name in the owner lists it as a property of the
/// same name (`{ setLimit }`, `setLimit: setLimit`, `app.setLimit = setLimit`).
/// A name the owner also calls, passes on or lists under another name is left
/// out, because it can run without a test naming it.
pub(super) fn handed_out_functions(
    owner: &TypeScriptOwner,
    line: usize,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let mut names = enclosing_function_names(owner, line, workspace_root);
    if names.is_empty() {
        return names;
    }
    let Some(lines) = owner_source_lines(owner, workspace_root) else {
        return Vec::new();
    };
    let text = lines.join("\n");
    let code = mask_comments_and_strings_text(&text);
    names.retain(|name| only_handed_out(&code, name) && !in_interpolation(&text, name));
    names
}

/// Whether the checked expression can run every named function: it holds the
/// name, or a local it uses does (`const run = () => app.setLimit(-1)`). An
/// expression that calls nothing (`error.message` in a `catch`) does not say
/// where its error came from, so there the whole test counts. A check that runs
/// a helper from outside the test, or a member with a computed name, can run
/// any function: it keeps its reading.
pub(super) fn checks_all(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    names: &[String],
) -> bool {
    let body = test.reach_body_text.as_deref().unwrap_or(&test.body_text);
    let texts = [without_comments(body), without_comments(&test.body_text)];
    let in_test = |name: &String| texts.iter().any(|text| has_word(text, name));
    let Some(observed) = assertion.observed_expression.as_deref() else {
        return names.iter().all(in_test);
    };
    let mut checked = vec![without_comments(observed)];
    let mut followed: Vec<String> = Vec::new();
    let mut at = 0;
    while at < checked.len() && checked.len() < 32 {
        for word in words(&checked[at]) {
            if followed.contains(&word) {
                continue;
            }
            checked.extend(texts.iter().filter_map(|text| {
                stored_value(text, &word).or_else(|| renamed_member(text, &word))
            }));
            followed.push(word);
        }
        at += 1;
    }
    let helpers: Vec<&str> = test
        .scope_bindings
        .iter()
        .map(|binding| binding.name.as_str())
        .filter(|name| !texts.iter().any(|text| stored_value(text, name).is_some()))
        .collect();
    let whole = assertion.matcher.contains("hrow") && helpers.contains(&observed.trim());
    let runs_unread = whole
        || checked.iter().enumerate().any(|(at, text)| {
            (at == 0 || text.contains("=>") || text.contains('{')) && calls_unread(text, &helpers)
        });
    if runs_unread {
        return true;
    }
    if !names.iter().all(in_test) {
        return false;
    }
    let names_it = |name: &String| {
        checked
            .iter()
            .any(|text| uses_handed_out(text, &texts, name))
    };
    let alone = observed.trim().chars().all(is_javascript_identifier_char);
    let calls = checked[0].contains('(')
        || alone && checked.get(1).is_some_and(|value| value.contains('('));
    !calls || names.iter().all(names_it)
}

/// Whether `text` calls one of `helpers` for its own result (`low(app)`, not
/// `build().close()`), or a member whose name is computed (`app[key](1)`).
fn calls_unread(text: &str, helpers: &[&str]) -> bool {
    let computed = text.match_indices(']').any(|(at, _)| {
        let after = text[at + 1..].trim_start();
        let called = after.strip_prefix("?.").unwrap_or(after).starts_with('(');
        let inside = text[..at]
            .rsplit_once('[')
            .map_or("", |(_, key)| key.trim());
        called && !inside.starts_with(['\'', '"'])
    });
    computed
        || helpers.iter().any(|name| {
            text.match_indices(name).any(|(at, _)| {
                let (before, after) = (&text[..at], &text[at + name.len()..]);
                if before.ends_with(is_javascript_identifier_char)
                    || before.ends_with('.')
                    || after.starts_with(is_javascript_identifier_char)
                {
                    return false;
                }
                after_call(after.trim_start())
                    .is_some_and(|rest| !rest.trim_start().starts_with(['.', '?', '[']))
            })
        })
}

/// What follows the call whose arguments start `text`.
fn after_call(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    let end = text.starts_with('(').then(|| {
        text.find(|ch| {
            match ch {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            depth == 0
        })
    });
    end.flatten().map(|end| &text[end + 1..])
}

/// The member that `text` takes under the name `local`: `add` in
/// `const { add: local } = app`.
fn renamed_member(text: &str, local: &str) -> Option<String> {
    text.match_indices(local).find_map(|(at, _)| {
        let (before, after) = (&text[..at], text[at + local.len()..].trim_start());
        let (ahead, member) = split_word(before.trim_end().strip_suffix(':')?.trim_end());
        let (_, rest) = after
            .starts_with([',', '}'])
            .then(|| after.split_once('}'))
            .flatten()?;
        (!member.is_empty() && in_braces(ahead) && is_plain_assignment(rest.trim_start()))
            .then(|| member.to_string())
    })
}

/// Whether `text` uses `name` other than on an object of the test that defines
/// a member of that name itself (`const other = { setLimit() { .. } }`).
fn uses_handed_out(text: &str, test: &[String], name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + name.len()..]);
        if before.ends_with(is_javascript_identifier_char)
            || after.starts_with(is_javascript_identifier_char)
            || defines_member(before, after)
        {
            return false;
        }
        let dotted = before.trim_end().strip_suffix('.');
        let quoted = || {
            let key = before.strip_suffix(['\'', '"', '`'])?;
            key.trim_end().strip_suffix('[')
        };
        let Some(receiver) = dotted.or_else(quoted) else {
            return true;
        };
        let (ahead, receiver) = split_word(receiver.trim_end().trim_end_matches(['?', '.']));
        if receiver.is_empty() || ahead.ends_with('.') {
            return true;
        }
        !test
            .iter()
            .filter_map(|text| stored_value(text, receiver))
            .any(|value| only_defines(&value, name))
    })
}

/// Whether `value` is an object literal that defines a member `name` and takes
/// nothing of that name, and no spread, from elsewhere.
fn only_defines(value: &str, name: &str) -> bool {
    let value = value.trim_start_matches(|ch: char| ch == '=' || ch.is_whitespace());
    if !value.starts_with('{') || value.contains("...") {
        return false;
    }
    let mut defined = false;
    for (at, _) in value.match_indices(name) {
        let (before, after) = (&value[..at], &value[at + name.len()..]);
        if before.ends_with(is_javascript_identifier_char)
            || after.starts_with(is_javascript_identifier_char)
        {
            continue;
        }
        if !defines_member(before, after) {
            return false;
        }
        defined = true;
    }
    defined
}

/// Whether a name between `before` and `after` is the key of a member:
/// `{ add: ..`, `{ add() { ..` or `{ async add() { ..`.
fn defines_member(before: &str, after: &str) -> bool {
    let before = before.trim_end().trim_end_matches('*');
    let (ahead, word) = split_word(before);
    let before = if word == "async" { ahead } else { before };
    if !in_braces(before) {
        return false;
    }
    let after = after.trim_start();
    after.starts_with(':')
        || after_call(after).is_some_and(|rest| rest.trim_start().starts_with('{'))
}

/// Every identifier of `text`, member names left out.
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut from = 0;
    while let Some(start) = text[from..].find(is_javascript_identifier_char) {
        let start = from + start;
        let end = text[start..]
            .find(|ch| !is_javascript_identifier_char(ch))
            .map_or(text.len(), |length| start + length);
        if !text[..start].ends_with('.') || text[..start].ends_with("...") {
            words.push(text[start..end].to_string());
        }
        from = end;
    }
    words
}

/// What `text` stores under `name`: from `name =` or `function name` to the end
/// of the statement, which is the first `;` or new line outside brackets.
fn stored_value(text: &str, name: &str) -> Option<String> {
    let at = text.match_indices(name).find_map(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + name.len()..]);
        let (ahead, keyword) = split_word(before.trim_end_matches('*'));
        let whole = !before.ends_with(is_javascript_identifier_char)
            && !after.starts_with(is_javascript_identifier_char);
        let stored = keyword == "function"
            || is_plain_assignment(after.trim_start()) && !before.trim_end().ends_with('.');
        (whole && stored && !ahead.ends_with('.')).then_some(at + name.len())
    })?;
    let mut depth = 0usize;
    let mut empty = true;
    let value = &text[at..];
    let end = value.find(|ch: char| {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return true,
            ')' | ']' | '}' => depth -= 1,
            ';' if depth == 0 => return true,
            '\n' if depth == 0 && !empty => return true,
            _ => {}
        }
        empty = empty && (ch.is_whitespace() || ch == '=');
        false
    });
    Some(value[..end.unwrap_or(value.len())].to_string())
}

/// `text` with its comments left out. Where a quote inside a regular expression
/// hides the end of a string, block comments go first, and then each line is cut
/// at its first `//` that is no part of an address or an escape.
fn without_comments(text: &str) -> String {
    super::committed_snapshot::blank_comments(text).unwrap_or_else(|| {
        let mut code = String::new();
        let mut rest = text;
        while let Some((before, comment)) = rest.split_once("/*") {
            let Some((_, after)) = comment.split_once("*/") else {
                break;
            };
            code.push_str(before);
            code.push(' ');
            rest = after;
        }
        code.push_str(rest);
        code.lines()
            .map(|line| {
                let cut = line
                    .match_indices("//")
                    .find(|(at, _)| !line[..*at].ends_with([':', '\\']));
                cut.map_or(line, |(at, _)| &line[..at])
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn has_word(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        !text[..at].ends_with(is_javascript_identifier_char)
            && !text[at + name.len()..].starts_with(is_javascript_identifier_char)
    })
}

/// Whether a `${ ... }` of the raw text holds the name. The masked text blanks
/// templates whole, so a call there would go unseen. A comment can hide where
/// the placeholder ends, so then the rest of the text counts.
fn in_interpolation(text: &str, name: &str) -> bool {
    text.match_indices("${").any(|(at, _)| {
        let inside = &text[at + 2..];
        let mut depth = 0usize;
        let mut quote = None;
        let mut escaped = false;
        let end = inside.find(|ch| {
            if quote.is_some() {
                if !escaped && quote == Some(ch) {
                    quote = None;
                }
                escaped = ch == '\\' && !escaped;
                return false;
            }
            match ch {
                '\'' | '"' => quote = Some(ch),
                '{' => depth += 1,
                '}' if depth == 0 => return true,
                '}' => depth -= 1,
                _ => {}
            }
            false
        });
        let held = &inside[..end.unwrap_or(inside.len())];
        let unsure = held.contains("/*") || held.contains("//");
        has_word(if unsure { inside } else { held }, name)
    })
}

fn only_handed_out(code: &str, name: &str) -> bool {
    let mut declared = 0usize;
    let mut listed = 0usize;
    for (at, _) in code.match_indices(name) {
        let (before, after) = (&code[..at], &code[at + name.len()..]);
        if before.ends_with(is_javascript_identifier_char)
            || after.starts_with(is_javascript_identifier_char)
        {
            continue;
        }
        let value_ends = ends_value(after);
        let (before, after) = (before.trim_end(), after.trim_start());
        let word = split_word(before.trim_end_matches('*')).1;
        let own_key = before.strip_suffix(':').is_some_and(|key| {
            let (ahead, key) = split_word(key);
            key == name && in_braces(ahead)
        });
        let own_member = before.strip_suffix('=').is_some_and(|target| {
            let (ahead, member) = split_word(target);
            member == name && ahead.trim_end().ends_with('.')
        });
        if matches!(word, "function" | "const") {
            declared += 1;
        } else if (own_key || own_member) && value_ends
            || (after.starts_with([',', '}']) && in_braces(before) && !before.ends_with("={"))
        {
            listed += 1;
        } else if !(after.starts_with(':') && in_braces(before)
            || before.ends_with('.') && is_plain_assignment(after))
        {
            return false;
        }
    }
    declared == 1 && listed > 0
}

/// Whether the value ends before `after`: `add` in `add: add,`, not in
/// `add: add()` or `add: add.bind(app)`.
fn ends_value(after: &str) -> bool {
    let next = after.trim_start();
    next.is_empty()
        || next.starts_with([',', '}', ';'])
        || after[..after.len() - next.len()].contains('\n')
            && next.starts_with(is_javascript_identifier_char)
}

/// `= value`, not `==` or `=>`.
fn is_plain_assignment(after: &str) -> bool {
    after
        .strip_prefix('=')
        .is_some_and(|rest| !rest.starts_with(['=', '>']))
}

/// Whether `before` ends where a property of an open `{` can start.
fn in_braces(before: &str) -> bool {
    let before = before.trim_end();
    if !before.ends_with(['{', ',']) {
        return false;
    }
    let mut depth = 0usize;
    for ch in before.chars().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth == 0 => return ch == '{',
            '(' | '[' | '{' => depth -= 1,
            _ => {}
        }
    }
    false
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
    let ident_start = before.trim_end_matches(is_javascript_identifier_char).len();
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
