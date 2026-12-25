//! A changed condition that only chooses between returned list literals
//! (#20316).
//!
//! ```python
//! def tier(n):
//!     if n > 5:
//!         return ["gold", n]
//!     return ["base", n]
//! ```
//!
//! Editing `n > 5` can change which list comes back, and nothing else. Both
//! lists hold two elements and the same `n` at index 1, so only index 0 can
//! differ between the old and the new result. `len(tier(5))` and
//! `tier(5)[1]` read the same value whichever list the condition chooses,
//! so an assertion that reads the owner only through them does not observe
//! the change (RIPR-SPEC-0238 rule 30).
//!
//! Narrow by construction. The owner is an undecorated function or method
//! whose body (after an optional docstring) holds only `if`/`elif`/`else`
//! blocks and `return [...]` statements, and ends in a `return` on every
//! path. Every returned list has the same number of plain elements, at most
//! 64. An element counts as shared only when it is the same parameter or
//! literal in every list. Any other statement, a `:=`, `await`, `yield`, a
//! starred element or a list of another length answers `None`, as does an
//! edited condition that may raise where the other one does not, and the
//! changed line keeps the reading it had. A condition whose call mutates a
//! shared parameter on one path only is a documented limit.
//!
//! Static evidence only: this compares source text, it does not run the test.

use super::PythonOwner;
use super::boundary::discarded_call::weak_read::is_inert;
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_start, text_for_range};
use rustpython_parser::ast::{Constant, Expr, Mod, Ranged, Stmt, StmtFunctionDef, UnaryOp};
use std::path::Path;

/// What every list the owner can return has in common, when a changed
/// condition only chooses between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct ChosenLists {
    /// The number of elements of every returned list.
    len: usize,
    /// Bit `i` is set when index `i` holds the same value in every list.
    shared: u64,
}

impl ChosenLists {
    /// Whether the literal `index` (negative counts from the end) names an
    /// element every returned list shares.
    pub(super) fn shares_index(self, index: i64) -> bool {
        let len = i64::try_from(self.len).unwrap_or(i64::MAX);
        let at = if index < 0 { index + len } else { index };
        (0..len).contains(&at) && (self.shared >> at) & 1 == 1
    }
}

/// The lists a changed `if`/`elif` condition chooses between, when the owner
/// only returns same-length list literals.
pub(super) fn chosen_lists(
    source: &str,
    owner: &PythonOwner,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<ChosenLists> {
    let keyword = condition_keyword(line_text)?;
    let old_line = old_line_text?;
    if condition_keyword(old_line)? != keyword
        || !owner.decorators.is_empty()
        || !only_chooses(
            condition(old_line, keyword)?,
            condition(line_text, keyword)?,
        )
    {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<owner>"), source) else {
        return None;
    };
    let text = SourceText::new(source);
    let function = owner_function(&module.body, owner, &text)?;
    if !function.decorator_list.is_empty() {
        return None;
    }
    let owner_text = text_for_range(source, function.range());
    if [":=", "await", "yield"]
        .iter()
        .any(|word| owner_text.contains(word))
    {
        return None;
    }
    let mut body = function.body.as_slice();
    if let [Stmt::Expr(docstring), rest @ ..] = body
        && matches!(
            docstring.value.as_ref(),
            Expr::Constant(constant) if matches!(constant.value, Constant::Str(_))
        )
    {
        body = rest;
    }
    let mut lists: Vec<&[Expr]> = Vec::new();
    if !collect_returned_lists(body, &mut lists) || lists.len() < 2 {
        return None;
    }
    let (first, others) = lists.split_first()?;
    if others.iter().any(|list| list.len() != first.len()) {
        return None;
    }
    if first.len() > 64 {
        return None;
    }
    let element_text = |element: &Expr| text_for_range(source, element.range());
    let shared = (0..first.len())
        .filter(|index| {
            is_parameter_or_literal(&first[*index], owner)
                && others
                    .iter()
                    .all(|list| element_text(&list[*index]) == element_text(&first[*index]))
        })
        .fold(0u64, |bits, index| bits | (1 << index));
    Some(ChosenLists {
        len: first.len(),
        shared,
    })
}

/// `if` or `elif` when `line` is a one-line header of that kind.
fn condition_keyword(line: &str) -> Option<&'static str> {
    let code = line.trim();
    if !code.ends_with(':') || code.contains('#') {
        return None;
    }
    ["if", "elif"].into_iter().find(|keyword| {
        code.strip_prefix(keyword)
            .is_some_and(|rest| rest.starts_with([' ', '(']))
    })
}

/// The text of the condition of a one-line `keyword` header.
fn condition<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    Some(line.trim().strip_prefix(keyword)?.strip_suffix(':')?.trim())
}

/// Whether the edit of the condition can change the branch and nothing else.
/// `if n[1] > 5:`, which was `if n[0] > 5:`, raises for `[3]`, and every test
/// that calls the owner observes that. Either no part of the two conditions
/// can raise, or both compare the same two operands.
fn only_chooses(old: &str, new: &str) -> bool {
    let parsed = |text: &str| match parse_module_result(Path::new("<condition>"), text) {
        Ok(Mod::Module(module)) => match module.body.as_slice() {
            [Stmt::Expr(statement)] => Some(statement.value.as_ref().clone()),
            _ => None,
        },
        _ => None,
    };
    let (Some(old_test), Some(new_test)) = (parsed(old), parsed(new)) else {
        return false;
    };
    if is_inert(&old_test) && is_inert(&new_test) {
        return true;
    }
    let (Expr::Compare(was), Expr::Compare(is)) = (&old_test, &new_test) else {
        return false;
    };
    let ([was_right], [is_right]) = (was.comparators.as_slice(), is.comparators.as_slice()) else {
        return false;
    };
    text_for_range(old, was.left.range()) == text_for_range(new, is.left.range())
        && text_for_range(old, was_right.range()) == text_for_range(new, is_right.range())
}

/// The owner's definition: a module-level function or a method of a
/// (possibly nested) class, found by name and first line.
fn owner_function<'a>(
    body: &'a [Stmt],
    owner: &PythonOwner,
    text: &SourceText<'_>,
) -> Option<&'a StmtFunctionDef> {
    body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function)
            if function.name.as_str() == owner.name
                && line_for_range_start(text, function.range) == owner.start_line =>
        {
            Some(function)
        }
        Stmt::ClassDef(class) => owner_function(&class.body, owner, text),
        _ => None,
    })
}

/// Collects every returned list of `block`. `false` when the block holds
/// anything but `if` blocks and `return [...]` statements, or can end
/// without returning.
fn collect_returned_lists<'a>(block: &'a [Stmt], lists: &mut Vec<&'a [Expr]>) -> bool {
    let Some((last, before)) = block.split_last() else {
        return false;
    };
    for stmt in before {
        let Stmt::If(branch) = stmt else {
            return false;
        };
        // An `if` ahead of the last statement may fall through to it.
        if !collect_returned_lists(&branch.body, lists)
            || (!branch.orelse.is_empty() && !collect_returned_lists(&branch.orelse, lists))
        {
            return false;
        }
    }
    match last {
        Stmt::Return(returned) => match returned.value.as_deref() {
            Some(Expr::List(list))
                if !list.elts.is_empty()
                    && !list.elts.iter().any(|e| matches!(e, Expr::Starred(_))) =>
            {
                lists.push(&list.elts);
                true
            }
            _ => false,
        },
        Stmt::If(branch) => {
            !branch.orelse.is_empty()
                && collect_returned_lists(&branch.body, lists)
                && collect_returned_lists(&branch.orelse, lists)
        }
        _ => false,
    }
}

/// A parameter or a number, string, bool or `None` literal: reading it runs
/// no code, and a body that binds nothing leaves a parameter bound to the
/// object the caller passed on every path.
fn is_parameter_or_literal(element: &Expr, owner: &PythonOwner) -> bool {
    match element {
        Expr::Name(name) => owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == name.id.as_str()),
        Expr::Constant(constant) => !matches!(constant.value, Constant::Ellipsis),
        Expr::UnaryOp(unary) => {
            matches!(unary.op, UnaryOp::USub | UnaryOp::UAdd)
                && matches!(
                    unary.operand.as_ref(),
                    Expr::Constant(constant)
                        if matches!(constant.value, Constant::Int(_) | Constant::Float(_))
                )
        }
        _ => false,
    }
}
