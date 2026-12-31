//! A method that runs on an object a test hands to other code (#23478).
//!
//! ```python
//! def run(spec, target):
//!     return spec.agg(target)
//!
//! assert run(First(), 1) == 2      # the test
//! ```
//!
//! The test never spells `agg`, and which class `spec` has is not followed, so
//! "no test reaches `First.agg`" is not a safe claim. The answer is a static
//! limit. It relates no test and credits nothing.

use super::related_tests::{PythonRelatedCandidate, is_dunder_name, test_references_owner_class};
use super::source_utils::{is_test_file, normalized_path};
use super::static_limits::PythonStaticLimit;
use super::{PythonOwner, PythonTest};
use crate::domain::{OwnerKind, StaticLimitKind};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

const EVIDENCE_MARKER: &str = "on a value a test may hand over";

/// Methods of the builtin containers, text and files. A call of one says
/// nothing about a project class unless it stands in the file of the class.
const EVERYDAY_NAMES: [&str; 40] = [
    "add",
    "append",
    "clear",
    "close",
    "copy",
    "count",
    "decode",
    "discard",
    "encode",
    "endswith",
    "extend",
    "find",
    "flush",
    "format",
    "get",
    "index",
    "insert",
    "items",
    "join",
    "keys",
    "lower",
    "open",
    "pop",
    "read",
    "remove",
    "replace",
    "reverse",
    "run",
    "seek",
    "send",
    "setdefault",
    "sort",
    "split",
    "start",
    "startswith",
    "strip",
    "update",
    "upper",
    "values",
    "write",
];

/// Calls that look at an object and run none of its own methods.
const LOOKING_CALLS: [&str; 12] = [
    "isinstance",
    "issubclass",
    "raises",
    "type",
    "print",
    "repr",
    "str",
    "id",
    "hasattr",
    "cast",
    "assertRaises",
    "assertIsInstance",
];

/// Records on each method of a changed file the production line that calls a
/// method of that name on a value of unknown class.
pub(super) fn mark_calls_on_values(
    owners: &mut [PythonOwner],
    sources: &HashMap<PathBuf, String>,
    changed: &[&Path],
) {
    let mut calls: BTreeMap<(String, String), Option<String>> = BTreeMap::new();
    for owner in owners.iter().filter(|owner| is_candidate(owner, changed)) {
        calls.insert((owner.name.clone(), normalized_path(&owner.file)), None);
    }
    if calls.is_empty() {
        return;
    }
    let mut files: Vec<(&PathBuf, &String)> = sources
        .iter()
        .filter(|(file, _)| !is_test_file(file))
        .collect();
    files.sort();
    for (file, source) in files {
        let path = normalized_path(file);
        for ((method, home), call) in &mut calls {
            let at_home = path == *home;
            if (call.is_some() && !at_home)
                || (!at_home && EVERYDAY_NAMES.contains(&method.as_str()))
            {
                continue;
            }
            if let Some(line) = call_on_a_value(source, method) {
                *call = Some(format!("{path}:{line}"));
            }
        }
    }
    for owner in owners {
        if is_candidate(owner, changed) {
            let key = (owner.name.clone(), normalized_path(&owner.file));
            owner.class_facts.called_on_a_value = calls.get(&key).cloned().flatten();
        }
    }
}

fn is_candidate(owner: &PythonOwner, changed: &[&Path]) -> bool {
    owner.owner_kind == Some(OwnerKind::Method)
        && !owner.class_path.is_empty()
        && !is_dunder_name(&owner.name)
        && changed.contains(&owner.file.as_path())
}

/// The first line of `source` that calls `.method(..)` on something else than
/// `self`, `cls` or `super()`, or reads it with `getattr(x, 'method')`.
fn call_on_a_value(source: &str, method: &str) -> Option<usize> {
    let call = format!(".{method}(");
    if !source.contains(&call) && !source.contains("getattr(") {
        return None;
    }
    let by_name = [format!("'{method}'"), format!("\"{method}\"")];
    source.lines().enumerate().find_map(|(at, line)| {
        let code = line.split(" #").next().unwrap_or_default();
        if code.trim_start().starts_with(['#', '>', '\'', '"']) {
            return None;
        }
        let called = code.match_indices(&call).any(|(at, _)| {
            let receiver = &code[..at];
            let start = receiver
                .rfind(|ch: char| !is_name_char(ch) && ch != '.')
                .map_or(0, |at| at + 1);
            let chain = receiver.get(start..).unwrap_or_default();
            !matches!(chain, "self" | "cls") && !receiver.ends_with("super()")
        });
        let looked_up = code.contains("getattr(") && by_name.iter().any(|name| code.contains(name));
        (called || looked_up).then_some(at + 1)
    })
}

/// The limit of a method with no related test, when a test hands an object of
/// its class, or the class, to a call.
pub(super) fn handed_object_limit(
    owner: &PythonOwner,
    all_tests: &[PythonTest],
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    let call = owner.class_facts.called_on_a_value.as_deref()?;
    if !related_candidates.is_empty() {
        return None;
    }
    let class = owner.class_path.as_str();
    all_tests.iter().find(|test| {
        test_references_owner_class(test, owner, class) && hands_over(&test.body_text, class)
    })?;
    let method = &owner.qualified_name;
    let name = &owner.name;
    Some(PythonStaticLimit {
        kind: StaticLimitKind::DynamicDispatch,
        evidence: format!(
            "static_limit dynamic_dispatch: `{call}` calls `.{name}` {EVIDENCE_MARKER}, which may be `{method}`"
        ),
        missing: format!(
            "Static limit `dynamic_dispatch`: a test hands `{class}` to a call, and `{call}` calls `.{name}(..)` on a value whose class ripr does not know; it may be `{method}`, so ripr does not claim that no test reaches it."
        ),
    })
}

pub(super) fn is_handed_object_limit(limit: &PythonStaticLimit) -> bool {
    limit.evidence.contains(EVIDENCE_MARKER)
}

/// Whether `body` passes `class`, `class(..)` or a local made by `class(..)`
/// as an argument of another call.
fn hands_over(body: &str, class: &str) -> bool {
    let class = class.rsplit('.').next().unwrap_or(class);
    if is_argument(body, class) {
        return true;
    }
    body.lines().any(|line| {
        line.split_once('=').is_some_and(|(target, value)| {
            let target = target.trim();
            let value = value.trim();
            let made = value.split('(').next().unwrap_or_default();
            !target.is_empty()
                && target.chars().all(is_name_char)
                && value.ends_with(')')
                && made.rsplit('.').next() == Some(class)
                && is_argument(body, target)
        })
    })
}

/// Whether the name `word`, or the call `word(..)`, is an argument, also
/// inside a list, tuple or dict argument.
fn is_argument(body: &str, word: &str) -> bool {
    body.match_indices(word).any(|(at, _)| {
        let after = &body[at + word.len()..];
        if body[..at].ends_with(is_name_char) || after.starts_with(is_name_char) {
            return false;
        }
        // `First().other` hands over what `other` is.
        let rest = after
            .strip_prefix('(')
            .map_or(after, |arguments| after_close(arguments));
        if rest.starts_with(['.', '[']) || rest.trim_start_matches(' ').starts_with("= ") {
            return false;
        }
        receiving_call(&body[..at]).is_some_and(|callee| {
            let name = callee.rsplit('.').next().unwrap_or(callee);
            name != word && !LOOKING_CALLS.contains(&name)
        })
    })
}

/// The text after the bracket that closes `text`, which starts inside it.
fn after_close(text: &str) -> &str {
    let mut depth = 1usize;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &text[at + ch.len_utf8()..];
        }
    }
    ""
}

/// The callee of the innermost call still open at the end of `before`.
fn receiving_call(before: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (at, ch) in before.char_indices().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '(' => {
                let head = &before[..at];
                let start = head
                    .rfind(|ch: char| !is_name_char(ch) && ch != '.')
                    .map_or(0, |at| at + 1);
                let callee = head.get(start..).unwrap_or_default();
                if !matches!(
                    callee,
                    "" | "in" | "and" | "or" | "not" | "assert" | "return"
                ) {
                    return Some(callee);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_name_char(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

#[cfg(test)]
mod tests;
