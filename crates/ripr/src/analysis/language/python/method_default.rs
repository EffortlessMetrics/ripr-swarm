//! #21821: a changed default of a method parameter that every strong related
//! test passes.
//!
//! `def dump(self, n=1)` changed to `n=2`, with `Box().dump(7)` the only call
//! a test makes, gives 7 on both versions. The free-function gate
//! (`changed_default_overridden_params`) reads such a call; this one reads
//! method calls (`obj.dump(..)`), where the receiver fills `self` or `cls`, so
//! a positional argument binds the parameter one place further on.
//!
//! Withholding only: it blocks `exposed`, and any shape it cannot place keeps
//! the earlier reading. Refused: a constructor or other dunder (reached as
//! `Box(..)`), a decorator other than `classmethod` or `staticmethod`, a
//! line inside a multi-line header, an instance method called through its
//! class (`Box.dump(b, 7)`, where the test fills `self` itself), a free call of
//! the name, and every call shape the free-function gate refuses.
//!
//! The default can also run where the test bodies do not call the method by
//! name, so these refuse too: the name anywhere in a test body other than a
//! read call (`g = b.dump`, `getattr(b, "dump")`, `Box.dump.__defaults__`), a
//! receiver that is a class or comes from `type(..)` or `super()`, code of a
//! related test file outside its test functions (a fixture, `setUp`, a helper
//! or a subclass that calls `self.dump()`), and a use of the name in the
//! owner's own file that a test can run: at module scope, in the method itself,
//! or in a function a test names (`def save(self): return self.dump()` with
//! `b.save()` in a test), or in a dunder Python runs without its name. Any
//! other file that spells the name, except as a method call in a test file,
//! refuses as well (`def main(): return Box().dump()` in another module).

use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::no_behavior::{
    ChangedDefaultParam, analyze_call_args, call_arglists_with_offsets,
    changed_default_value_params, free_function_call_arglists,
};
use super::related_tests::PythonRelatedCandidate;
use super::source_utils::is_test_file;
use super::{PythonOwner, PythonTest};
use crate::domain::{OracleStrength, OwnerKind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The owner's file and the tests, which other calls of the method are read
/// from.
#[derive(Clone, Copy)]
pub(super) struct OwnerFile<'a> {
    /// The owner's file; `None` refuses.
    pub(super) source: Option<&'a str>,
    /// The owners of that file.
    pub(super) owners: &'a [PythonOwner],
    pub(super) all_tests: &'a [PythonTest],
}

/// The changed defaults of a method header, from `old_line_text` to
/// `new_line_text`, that every strong related test binds in each call of the
/// method: the parameters to exercise by omission. `None` when any call or
/// shape is not read, so the caller keeps its reading.
pub(super) fn changed_method_default_overridden_params(
    old_line_text: Option<&str>,
    new_line_text: &str,
    multi_line_header_line: bool,
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    file: OwnerFile<'_>,
) -> Option<Vec<String>> {
    let OwnerFile {
        source: owner_source,
        owners,
        all_tests,
    } = file;
    if multi_line_header_line || owner.name.starts_with("__") {
        return None;
    }
    // `def save(self): return self.dump()` in the owner's file reaches the
    // default through a call no test spells, once a test runs `save`.
    // `def main(): return Box().dump()` in another module, `g = b.dump` in
    // another test file.
    if owner.method_named_elsewhere != Some(false)
        || file_callers_reached(owner, owner_source?, owners, all_tests)
        || super::boundary::owner_named_outside_test_bodies(owner, related_candidates)
    {
        return None;
    }
    let receiver_fills_first = receiver_fills_first(owner)?;
    let changed = changed_default_value_params(old_line_text?, new_line_text)?;
    // The parameters as a call through a receiver sees them.
    let shift = usize::from(receiver_fills_first);
    let changed = changed
        .into_iter()
        .map(|param| {
            Some(ChangedDefaultParam {
                index: param.index.checked_sub(shift)?,
                ..param
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let class = owner
        .qualified_name
        .rsplit_once('.')
        .map(|(class, _)| class.rsplit('.').next().unwrap_or(class))?;
    let mut saw_strong = false;
    for candidate in related_candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        let is_strong = select_relevant_assertion(&candidate.test.assertions, Some(focus))
            .assertion()
            .is_some_and(|assertion| {
                assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
            });
        if !is_strong {
            continue;
        }
        saw_strong = true;
        let body = candidate.test.body_text.as_str();
        // A bare `dump(..)` is another function of the name, or an alias.
        if !free_function_call_arglists(body, &owner.name).is_empty() {
            return None;
        }
        let calls = call_arglists_with_offsets(body, &owner.name, true);
        // Every spelling of the name is a call this reads: `g = b.dump`,
        // `getattr(b, "dump")` and `Box.dump.__defaults__` are not.
        let starts: Vec<usize> = calls.iter().map(|(start, _)| *start).collect();
        if calls.is_empty() || word_offsets(body, &owner.name) != starts {
            return None;
        }
        for (name_start, arglist) in calls {
            // `Box.dump(b, 7)`, `Sub.dump(b)`, `type(b).dump(b)`: the test
            // passes `self` itself.
            if receiver_fills_first
                && matches!(owner.owner_kind, Some(OwnerKind::Method))
                && !instance_receiver(body, name_start, class, &candidate.test.imports)
            {
                return None;
            }
            let shape = analyze_call_args(arglist)?;
            if changed.iter().any(|param| !shape.binds(param)) {
                return None;
            }
        }
    }
    saw_strong.then(|| changed.iter().map(|param| param.name.clone()).collect())
}

/// Whether a call through a receiver fills the first parameter: `self` of a
/// method, `cls` of a class method, nothing for a static method. `None` for a
/// decorator that may change how the method is called.
fn receiver_fills_first(owner: &PythonOwner) -> Option<bool> {
    let ends = |suffix: &str| {
        owner
            .decorators
            .iter()
            .any(|decorator| decorator.ends_with(suffix))
    };
    let known = owner
        .decorators
        .iter()
        .all(|decorator| decorator.ends_with("classmethod") || decorator.ends_with("staticmethod"));
    if !known {
        return None;
    }
    match owner.owner_kind {
        Some(OwnerKind::Method) if owner.decorators.is_empty() => Some(true),
        Some(OwnerKind::ClassMethod) if owner.decorators.len() == 1 => {
            if ends("staticmethod") {
                Some(false)
            } else {
                ends("classmethod").then_some(true)
            }
        }
        _ => None,
    }
}

/// Sets `method_named_elsewhere` on each method and class method whose header
/// (its `def` line or a decorator line) is among the added lines of a changed
/// file, the only lines the default reading reads: whether a workspace file other than its own spells the name other
/// than as a method call (`.dump(`) in a test file. Another module's
/// `def main(): return Box().dump()` or a test file's `g = b.dump` may run the
/// default where no related test body shows it.
pub(super) fn mark_method_uses_elsewhere<'c>(
    owners: &mut [PythonOwner],
    changed: impl Iterator<Item = (&'c Path, Vec<usize>)>,
    sources: &HashMap<PathBuf, String>,
) {
    for (file, added) in changed {
        for owner in owners.iter_mut().filter(|owner| {
            owner.file == file
                && added.iter().any(|line| {
                    (owner.start_line..=owner.start_line + owner.decorators.len()).contains(line)
                })
                && matches!(
                    owner.owner_kind,
                    Some(OwnerKind::Method | OwnerKind::ClassMethod)
                )
        }) {
            let named = sources.iter().any(|(path, source)| {
                path != &owner.file
                    && word_offsets(source, &owner.name).into_iter().any(|at| {
                        !(is_test_file(path) && method_call_at(source, at, owner.name.len()))
                    })
            });
            owner.method_named_elsewhere = Some(named);
        }
    }
}

/// Whether the name at `at` is spelled `.name(`, with only blanks before the
/// `(`.
fn method_call_at(source: &str, at: usize, len: usize) -> bool {
    source[..at].ends_with('.')
        && source[at + len..]
            .trim_start_matches([' ', '\t'])
            .starts_with('(')
}

/// Whether another use of the owner's name in its own file may run while the
/// tests run: a use at module scope, in the owner itself, or in a function of
/// the file (followed to the functions that name it in turn) whose name a
/// test spells, in a test body or outside its test functions. A test file
/// whose outside names were not read counts as spelling it.
fn file_callers_reached(
    owner: &PythonOwner,
    source: &str,
    owners: &[PythonOwner],
    all_tests: &[PythonTest],
) -> bool {
    let line_of = |at: usize| 1 + source[..at].matches('\n').count();
    let enclosing = |line: usize| {
        owners
            .iter()
            .filter(|other| {
                other.file == owner.file && other.start_line <= line && line <= other.end_line
            })
            .min_by_key(|other| other.end_line - other.start_line)
    };
    let mut reached: Vec<&str> = Vec::new();
    let mut pending = vec![owner.name.as_str()];
    while let Some(name) = pending.pop() {
        if reached.len() > 64 {
            return true;
        }
        for at in word_offsets(source, name) {
            let line = line_of(at);
            let Some(caller) = enclosing(line) else {
                return true;
            };
            if caller.start_line == line && caller.name == name {
                // The `def` of the name itself.
                continue;
            }
            // Recursion, or a dunder Python runs without its name (`__init__`,
            // `__str__`, `__eq__`).
            if caller.qualified_name == owner.qualified_name
                || (caller.name.starts_with("__") && caller.name.ends_with("__"))
            {
                return true;
            }
            if !reached.contains(&caller.name.as_str()) {
                reached.push(&caller.name);
                pending.push(&caller.name);
            }
        }
    }
    all_tests.iter().any(|test| {
        reached.iter().any(|name| {
            !word_offsets(&test.body_text, name).is_empty()
                || test
                    .constant_rebinding
                    .outside_test_names
                    .as_deref()
                    .is_none_or(|names| names.iter().any(|spelled| spelled == name))
        })
    })
}

/// Whether the receiver before the method name at `name_start` is an
/// instance rather than a class: a call result such as `Box()` (not
/// `type(b)` or `super()`), or a lower-case name that is not imported, not
/// `cls` or `self.__class__`, and not the owner's class.
fn instance_receiver(
    body: &str,
    name_start: usize,
    class: &str,
    imports: &[super::PythonImport],
) -> bool {
    let Some(before) = body
        .get(..name_start)
        .and_then(|text| text.strip_suffix('.'))
    else {
        return false;
    };
    if let Some(head) = before.strip_suffix(')') {
        let Some(open) = matching_open(head) else {
            return false;
        };
        let callee = trailing_word(&head[..open]);
        return !matches!(callee, "type" | "super" | "");
    }
    let Some(name) = receiver_name(body, name_start) else {
        return false;
    };
    let receiver_start = name_start - 1 - name.len();
    let qualified = body[..receiver_start].ends_with('.');
    !qualified
        && name != class
        && name != "cls"
        && !name.starts_with("__")
        && name
            .chars()
            .next()
            .is_some_and(|ch| ch.is_lowercase() || ch == '_')
        && !imports.iter().any(|import| import.alias == name)
}

/// The byte offset of the `(` that the `)` just past the end of `head` closes.
fn matching_open(head: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (at, ch) in head.char_indices().rev() {
        match ch {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The identifier that ends `text`.
fn trailing_word(text: &str) -> &str {
    let start = text
        .rfind(|ch: char| !(ch == '_' || ch.is_alphanumeric()))
        .map_or(0, |at| at + 1);
    &text[start..]
}

/// Where `name` stands as a whole word in `text`, strings and comments
/// included.
fn word_offsets(text: &str, name: &str) -> Vec<usize> {
    let is_word = |ch: char| ch == '_' || ch.is_alphanumeric();
    text.match_indices(name)
        .filter(|(at, _)| {
            !text[..*at].chars().next_back().is_some_and(is_word)
                && !text[at + name.len()..].chars().next().is_some_and(is_word)
        })
        .map(|(at, _)| at)
        .collect()
}

/// The name just before the `.` that precedes the method name at
/// `name_start`: `Box` in `Box.dump(`, `b` in `b.dump(`, `None` after a call
/// or a subscript.
fn receiver_name(body: &str, name_start: usize) -> Option<&str> {
    let before = body.get(..name_start)?.strip_suffix('.')?;
    let start = before
        .rfind(|ch: char| !(ch == '_' || ch.is_alphanumeric()))
        .map_or(0, |at| at + 1);
    let name = before.get(start..)?;
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests;
