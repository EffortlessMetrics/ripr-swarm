//! A changed element of a returned tuple, `return low, high + 1` (#20312).
//!
//! `span(3)[0] == 1` reads the first element whatever the second one is, and
//! `len(span(3)) == 2` reads neither, so neither observes the edit. Only an
//! assertion this reader places on elements that did not change loses credit;
//! every other assertion keeps the reading it had.

use super::super::no_behavior::matching_call_paren;
use super::super::related_tests::builtin_is_shadowed;
use super::super::source_utils::text_for_range;
use super::list_subscript::{
    compared_operands, is_literal_text, is_owner_result, selected_elements,
};
use super::*;
use rustpython_parser::ast::Ranged;

/// Which elements of the owner's returned tuple the edit changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TupleChange {
    len: usize,
    changed: Vec<usize>,
}

impl TupleChange {
    /// The edit of one `return a, b` or `return (a, b)` line that keeps the
    /// number of elements. `None` for a wrapped or generator owner, whose
    /// caller may receive another object.
    pub(super) fn of(old_line: Option<&str>, new_line: &str, owner: &PythonOwner) -> Option<Self> {
        let plain = owner
            .decorators
            .iter()
            .all(|name| matches!(name.as_str(), "async_def" | "staticmethod" | "classmethod"));
        if !plain || owner.term_facts.may_yield() {
            return None;
        }
        let old = returned_elements(old_line?)?;
        let new = returned_elements(new_line)?;
        if old.len() != new.len() {
            return None;
        }
        let changed: Vec<usize> = (0..new.len())
            .filter(|index| old[*index] != new[*index])
            .collect();
        (!changed.is_empty()).then_some(Self {
            len: new.len(),
            changed,
        })
    }

    /// Whether `oracle` reads the owner's result only at elements that did
    /// not change, or only its length.
    pub(super) fn unseen_by(&self, oracle: &str, test: &PythonTest, owner: &PythonOwner) -> bool {
        match selected_elements(oracle, self.len) {
            Some(selection) => {
                !selection
                    .positions
                    .iter()
                    .any(|position| self.changed.contains(position))
                    && is_owner_result(&selection.base, test, owner)
            }
            None => reads_only_the_length(oracle, test, owner),
        }
    }
}

/// `len(<owner result>) == 3`, in either order.
fn reads_only_the_length(oracle: &str, test: &PythonTest, owner: &PythonOwner) -> bool {
    let blank = blank_quoted_strings(oracle);
    let Some((left, right)) = blank
        .split('#')
        .next()
        .and_then(|code| compared_operands(code.trim()))
    else {
        return false;
    };
    let measured = |operand: &str, expected: &str| {
        is_literal_text(expected)
            && operand
                .strip_prefix("len(")
                .and_then(|rest| rest.strip_suffix(')'))
                .is_some_and(|inner| {
                    matching_call_paren(operand, "len".len()) == Some(operand.len() - 1)
                        && is_owner_result(inner.trim(), test, owner)
                })
    };
    (measured(left, right) || measured(right, left)) && !builtin_is_shadowed(test, "len")
}

/// The elements of a one-line `return` of a tuple display, as spelled.
/// `None` for a starred element, which adds any number of them.
fn returned_elements(line: &str) -> Option<Vec<String>> {
    let code = line.trim();
    if !code.starts_with("return ") || !code.contains(',') {
        return None;
    }
    let source = format!("def _():\n    {code}\n");
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<return>"), &source) else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    let [Stmt::Return(returned)] = function.body.as_slice() else {
        return None;
    };
    let Some(Expr::Tuple(tuple)) = returned.value.as_deref() else {
        return None;
    };
    if tuple
        .elts
        .iter()
        .any(|element| matches!(element, Expr::Starred(_)))
    {
        return None;
    }
    Some(
        tuple
            .elts
            .iter()
            .map(|element| text_for_range(&source, element.range()))
            .collect(),
    )
}
