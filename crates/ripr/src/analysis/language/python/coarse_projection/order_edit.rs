//! An edit that only changes the order of the returned elements (#23231).
//!
//! `return sorted(xs)` made `return list(xs)`, `return list(xs)[::-1]` or
//! `return sorted(xs, reverse=True)` returns the same elements in another
//! order, so `sorted(f(..))` and `set(f(..))` read both versions alike.
//!
//! Both lines must return (or `yield from`) the same expression under nothing
//! but `list(..)`, `tuple(..)`, `sorted(..)` with at most a literal
//! `reverse=`, `reversed(..)` and `[::-1]`. A `key=` runs code. `reversed(..)`
//! and `[::-1]` raise for a set or a generator, so they count only over a
//! value the line itself makes a list or a tuple.
//!
//! Another use of the function may show the order: `",".join(f(..))`, a caller
//! that returns `f(..)[0]`, `pytest.raises(TypeError)` around `f(None)`. One
//! such use anywhere, and the edit is read as any other.

use super::super::source_facts::parse_module_result;
use super::super::source_utils::text_for_range;
use super::super::{PythonOwner, related_tests::PythonRelatedCandidate};
use super::{EditShape, owner_call_only_in_coarse_projection};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// The two lines return the same elements, in another order or container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct OrderOnly {
    /// Both versions sort, or neither does. Otherwise only one of them raises
    /// for elements that have no order (`[1, "a"]`).
    pub(super) sorts_alike: bool,
}

impl OrderOnly {
    /// The reading of an edit in the file `source`, whose own `sorted` or
    /// `list` would do something else.
    pub(in super::super) fn of(source: &str, old: Option<&str>, new: &str) -> Option<Self> {
        let old = old?;
        let edit = Self::between(old.trim(), new.trim())?;
        ["sorted", "list", "tuple", "reversed"]
            .iter()
            .filter(|name| old.contains(**name) || new.contains(**name))
            .all(|name| super::super::self_container_reader::builtin_is_unshadowed(source, name))
            .then_some(edit)
    }

    /// Whether each use of the owner in its tests stands in an assertion that
    /// reads both versions alike.
    pub(in super::super) fn is_unseen_by(
        self,
        tests: &[PythonRelatedCandidate<'_>],
        owner: &PythonOwner,
    ) -> bool {
        let names = std::slice::from_ref(&owner.name);
        let edit = EditShape {
            order_only: Some(self),
            ..EditShape::default()
        };
        tests.iter().all(|candidate| {
            let read: usize = candidate
                .test
                .assertions
                .iter()
                .filter(|assertion| {
                    owner_call_only_in_coarse_projection(&assertion.gate_text, names, edit)
                })
                .map(|assertion| uses(&assertion.gate_text, &owner.name))
                .sum();
            uses(&candidate.test.body_text, &owner.name) == read
        })
    }

    fn between(old: &str, new: &str) -> Option<Self> {
        let (old, old_sorts) = elements(old)?;
        let (new, new_sorts) = elements(new)?;
        (old == new).then_some(Self {
            sorts_alike: old_sorts == new_sorts,
        })
    }
}

/// How often `text` names `name`, in strings and comments too.
fn uses(text: &str, name: &str) -> usize {
    text.split(|letter: char| letter != '_' && !letter.is_alphanumeric())
        .filter(|word| *word == name)
        .count()
}

/// The expression whose elements the line returns, and whether it sorts them.
fn elements(line: &str) -> Option<(String, bool)> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<line>"), line) else {
        return None;
    };
    let [statement] = module.body.as_slice() else {
        return None;
    };
    let mut value = match statement {
        Stmt::Return(returned) => returned.value.as_deref()?,
        Stmt::Expr(expression) => match expression.value.as_ref() {
            Expr::YieldFrom(from) => from.value.as_ref(),
            _ => return None,
        },
        _ => return None,
    };
    let mut sorts = false;
    while let Some((inner, sorted)) = reordered(value) {
        value = inner;
        sorts |= sorted;
    }
    Some((text_for_range(line, value.range()), sorts))
}

/// What a value holds in another order or container, and whether it sorts it.
fn reordered(value: &Expr) -> Option<(&Expr, bool)> {
    match value {
        Expr::Call(call) => {
            let (Expr::Name(name), [only]) = (call.func.as_ref(), call.args.as_slice()) else {
                return None;
            };
            let plain = call.keywords.is_empty() && !matches!(only, Expr::Starred(_));
            match name.id.as_str() {
                "list" | "tuple" if plain => Some((only, false)),
                "reversed" if plain && is_sequence(only) => Some((only, false)),
                "sorted" if !matches!(only, Expr::Starred(_)) => call
                    .keywords
                    .iter()
                    .all(is_literal_reverse)
                    .then_some((only, true)),
                _ => None,
            }
        }
        Expr::Subscript(subscript) => (is_backwards(&subscript.slice)
            && is_sequence(&subscript.value))
        .then_some((subscript.value.as_ref(), false)),
        _ => None,
    }
}

fn is_literal_reverse(keyword: &ast::Keyword) -> bool {
    keyword.arg.as_deref() == Some("reverse")
        && matches!(&keyword.value, Expr::Constant(constant)
            if matches!(constant.value, Constant::Bool(_)))
}

/// `[::-1]`.
fn is_backwards(slice: &Expr) -> bool {
    let Expr::Slice(slice) = slice else {
        return false;
    };
    slice.lower.is_none()
        && slice.upper.is_none()
        && matches!(slice.step.as_deref(), Some(Expr::UnaryOp(step))
            if step.op == ast::UnaryOp::USub
                && matches!(step.operand.as_ref(), Expr::Constant(one)
                    if matches!(&one.value, Constant::Int(one) if one.to_string() == "1")))
}

/// Whether the expression is a list or a tuple by its own text.
fn is_sequence(value: &Expr) -> bool {
    match value {
        Expr::List(_) | Expr::Tuple(_) | Expr::ListComp(_) => true,
        Expr::Call(call) => matches!(call.func.as_ref(), Expr::Name(name)
            if matches!(name.id.as_str(), "list" | "tuple" | "sorted")),
        Expr::Subscript(subscript) => {
            is_backwards(&subscript.slice) && is_sequence(&subscript.value)
        }
        _ => false,
    }
}

/// Whether the assertion compares with a set of numbers or a set of strings:
/// elements that sort, so no version raises for them.
pub(super) fn compares_sortable_set(statement: &Stmt) -> bool {
    let Stmt::Assert(assertion) = statement else {
        return false;
    };
    let Expr::Compare(compare) = assertion.test.as_ref() else {
        return false;
    };
    std::iter::once(compare.left.as_ref())
        .chain(&compare.comparators)
        .any(|side| {
            let Expr::Set(set) = side else {
                return false;
            };
            let all = |kind: fn(&Constant) -> bool| {
                set.elts.iter().all(
                    |element| matches!(element, Expr::Constant(element) if kind(&element.value)),
                )
            };
            all(|value| matches!(value, Constant::Int(_) | Constant::Float(_)))
                || all(|value| matches!(value, Constant::Str(_)))
        })
}
