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

use super::PythonOwner;
use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::no_behavior::{
    ChangedDefaultParam, analyze_call_args, call_arglists_with_offsets,
    changed_default_value_params, free_function_call_arglists,
};
use super::related_tests::PythonRelatedCandidate;
use crate::domain::{OracleStrength, OwnerKind};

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
) -> Option<Vec<String>> {
    if multi_line_header_line || owner.name.starts_with("__") {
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
        if calls.is_empty() {
            return None;
        }
        for (name_start, arglist) in calls {
            // `Box.dump(b, 7)`: the test passes `self` itself.
            if receiver_fills_first
                && matches!(owner.owner_kind, Some(OwnerKind::Method))
                && receiver_name(body, name_start) == Some(class)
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
