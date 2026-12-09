//! An exact assertion credits a side-effect edit only when it reads the state
//! the changed statement writes (#18059).
//!
//! The effect branch of the changed-sink reading confirms a strong assertion
//! whose observed expression names neither the owner nor a changed token, on
//! the theory that it observes the effect through a side channel (a log, a
//! counter, a module export). That theory over-claims when the statement that
//! changed cannot write the observed state: `audit("..")` never touches `log`,
//! so `expect(log).toEqual([..])` cannot notice the call being deleted.
//!
//! This reader only WITHDRAWS credit, and only for a plain state read
//! (`name`, `a.b`, `a["k"].length`). Credit stays when the observed state is
//! named by the changed statement, when a callee the changed statement
//! invokes (resolved in the owner's file, up to a few levels) names it, or
//! when anything cannot be resolved (an imported or unknown callee, a
//! test-built instance read whole, an unreadable file).

use super::classifier::ts_mask_literals_and_comments;
use std::collections::BTreeSet;

const MAX_CALLEE_DEPTH: usize = 3;

/// Method names that compute a value and write nothing on their receiver.
const PURE_METHODS: &[&str] = &[
    "replace",
    "replaceAll",
    "slice",
    "map",
    "filter",
    "join",
    "concat",
    "trim",
    "trimStart",
    "trimEnd",
    "toString",
    "toUpperCase",
    "toLowerCase",
    "split",
    "includes",
    "indexOf",
    "startsWith",
    "endsWith",
    "padStart",
    "padEnd",
    "String",
    "Number",
    "Boolean",
    "stringify",
];

const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "function", "typeof", "await", "async",
    "new", "this", "const", "let", "var", "void", "delete", "else", "of", "in",
];

/// How the test binds the root of the observed state.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ObservedRoot {
    /// An import, or a local initialized from a literal: state the owner
    /// reaches only by naming it (or by being handed it).
    Plain,
    /// A local built by a call or `new`: an instance whose whole state an
    /// assertion on the bare name may read.
    Built,
}

fn ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'
}

fn identifiers(text: &str) -> Vec<&str> {
    text.split(|c: char| !ident_char(c))
        .filter(|t| {
            t.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        })
        .collect()
}

/// The name segments of a plain state read, or `None` when the observed
/// expression is anything else (a call, an operator, a template).
fn state_path_segments(observed: &str) -> Option<Vec<String>> {
    let masked = ts_mask_literals_and_comments(observed.trim());
    if masked.contains('(')
        || masked.contains('`')
        || masked.chars().any(|c| {
            !(ident_char(c) || matches!(c, '.' | '[' | ']' | '?' | '!' | '"' | '\'' | ' '))
        })
    {
        return None;
    }
    let segments: Vec<String> = identifiers(&masked)
        .into_iter()
        .filter(|s| !matches!(*s, "length" | "size"))
        .map(str::to_string)
        .collect();
    (!segments.is_empty()).then_some(segments)
}

/// Callee names invoked in `code` (already masked), as `(name, is_method)`.
fn callees(code: &str) -> Vec<(String, bool)> {
    let bytes = code.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if ident_char(bytes[i] as char) {
            let start = i;
            while i < bytes.len() && ident_char(bytes[i] as char) {
                i += 1;
            }
            let mut j = i;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            let name = &code[start..i];
            if bytes.get(j) == Some(&b'(')
                && !KEYWORDS.contains(&name)
                && !name.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                let is_method = code[..start].trim_end().ends_with('.');
                found.push((name.to_string(), is_method));
            }
        } else {
            // A call through a computed or call-result callee (`handlers[key]()`,
            // `make()()`, `f?.()`) names nothing resolvable.
            if bytes[i] == b'(' {
                let before = code[..i].trim_end();
                if before.ends_with([']', ')', '`', '.']) {
                    found.push((String::from("<dynamic>"), false));
                }
            }
            i += 1;
        }
    }
    found
}

/// The masked body of the function-like declaration named `name` in
/// `source` (masked), from its declaration line through the matching close.
fn declaration_body<'s>(source: &'s str, name: &str) -> Option<&'s str> {
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let rest = trimmed
            .strip_prefix("export ")
            .unwrap_or(trimmed)
            .trim_start();
        let rest = rest.strip_prefix("default ").unwrap_or(rest);
        let rest = rest
            .strip_prefix("static ")
            .or_else(|| rest.strip_prefix("private "))
            .or_else(|| rest.strip_prefix("public "))
            .or_else(|| rest.strip_prefix("protected "))
            .unwrap_or(rest);
        let rest = rest.strip_prefix("async ").unwrap_or(rest);
        let rest = rest.strip_prefix("function").map_or(rest, str::trim_start);
        let variable = rest
            .strip_prefix("const ")
            .or_else(|| rest.strip_prefix("let "));
        let rest = variable.unwrap_or(rest);
        if let Some(after) = rest.strip_prefix(name)
            && !after.starts_with(ident_char)
            && (after.trim_start().starts_with(['(', '<'])
                || (variable.is_some() && after.trim_start().starts_with(['=', ':'])))
            && !line.trim_end().ends_with(';')
        {
            let from = offset + (line.len() - line.trim_start().len());
            let mut depth = 0usize;
            let mut opened = false;
            for (idx, ch) in source[from..].char_indices() {
                match ch {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' if opened => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            return Some(&source[from..from + idx + 1]);
                        }
                    }
                    _ => {}
                }
            }
            return None;
        }
        offset += line.len();
    }
    None
}

/// `true` when some callee reachable from `code` names a segment, or cannot
/// be resolved.
fn callees_reach(
    code: &str,
    source: &str,
    segments: &BTreeSet<&str>,
    visited: &mut BTreeSet<String>,
    depth: usize,
) -> bool {
    for (name, is_method) in callees(code) {
        if is_method && PURE_METHODS.contains(&name.as_str()) {
            continue;
        }
        if !visited.insert(name.clone()) {
            continue;
        }
        let Some(body) = declaration_body(source, &name) else {
            return true;
        };
        if identifiers(body).iter().any(|id| segments.contains(id)) {
            return true;
        }
        if depth + 1 >= MAX_CALLEE_DEPTH {
            return true;
        }
        if callees_reach(body, source, segments, visited, depth + 1) {
            return true;
        }
    }
    false
}

/// `true` when the observed state may be written by the changed statement.
/// `false` only for an affirmatively unrelated plain state read.
pub(super) fn observed_may_reach_changed_statement(
    observed: &str,
    root_binding: ObservedRoot,
    changed_line: &str,
    owner_file_source: Option<&str>,
) -> bool {
    let Some(segments) = state_path_segments(observed) else {
        return true;
    };
    // A bare instance the test built may be read whole.
    if segments.len() == 1 && root_binding == ObservedRoot::Built {
        return true;
    }
    let Some(source) = owner_file_source else {
        return true;
    };
    let segment_set: BTreeSet<&str> = segments.iter().map(String::as_str).collect();
    let changed = ts_mask_literals_and_comments(changed_line);
    if identifiers(&changed)
        .iter()
        .any(|id| segment_set.contains(id))
    {
        return true;
    }
    let masked_source = ts_mask_literals_and_comments(source);
    let mut visited = BTreeSet::new();
    callees_reach(&changed, &masked_source, &segment_set, &mut visited, 0)
}
