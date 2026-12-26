//! #21049: an assertion that passes on one version of the owner and fails on
//! the other.
//!
//! `assert_eq!(label(" ab "), "short")` for a changed line that reads
//! `let text = value.trim();`: no argument of the call stands next to the
//! changed comparison, so the text readers cannot tie the assertion to it.
//! Running the body on both versions can. The rest of this module only takes
//! credit away; this reading is the one that grants it, so it asks for more:
//! the two results have to differ in a way `==` cannot overlook, and the
//! expected side has to state exactly one of them. A wrong reading of the
//! owner would have to agree with what the test's author wrote down.

use super::{BodyOwner, Operand, Reading, parse_operand};
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::analysis::test_grip_evidence::value_contradiction::{
    body_declares_same_name_fn, body_imports_same_name, single_occurrence,
};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList},
};
use std::cell::{Cell, RefCell};

/// What the assertion observes with the old text and with the new one, as a
/// reader would write it. `None` for a value too long to show.
#[derive(Debug, PartialEq)]
pub(in crate::analysis) struct SeparatedValues {
    pub(in crate::analysis) before: Option<String>,
    pub(in crate::analysis) after: Option<String>,
}

/// The longest value a message shows.
const SHOWN: usize = 60;

/// How one assertion ends on the two versions.
#[derive(Debug, PartialEq)]
pub(in crate::analysis) struct AssertionOnVersions {
    pub(in crate::analysis) passed_before: bool,
    pub(in crate::analysis) passes_after: bool,
    /// Set when the assertion states what exactly one version returns.
    pub(in crate::analysis) separated: Option<SeparatedValues>,
}

/// Runs `oracle_text` against the owner's current text and `old_owner`.
/// `rebinds` answers whether a file the reading spans gives another meaning to
/// a name it reads by its spelling. `None` for an assertion that is not read.
///
/// Reads `assert_eq!(owner(..), value)` in either order, and `assert!(owner(..))`
/// with or without `!`. `assert_ne!` is read too, but never separates.
pub(in crate::analysis) fn assertion_on_versions(
    owner: &FunctionSummary,
    old_owner: &str,
    test: &TestSummary,
    oracle_text: &str,
    rebinds: &dyn Fn() -> bool,
) -> Option<AssertionOnVersions> {
    let current = owner.body.as_str();
    let name = owner.name.as_str();
    if old_owner == current
        || !test.body.contains(name)
        || test.let_bindings.iter().any(|binding| binding.name == name)
        || body_declares_same_name_fn(test, name)
        || body_imports_same_name(test, name)
    {
        return None;
    }
    let reading = Reading {
        names: vec![name],
        wrappers: Vec::new(),
        owner: None,
        body_owner: Some(BodyOwner::read(current, old_owner)?.into()),
        receiver: None,
        test_body: test.body.as_str(),
        assertion_at: single_occurrence(test.body.as_str(), oracle_text.trim()),
        initializers: RefCell::default(),
        helper_ignores_argument: &|_| false,
        constants: std::rc::Rc::default(),
        may_overflow: Cell::default(),
        unsettled_collection: Cell::default(),
    };
    let (passes_after, passed_before, observed) =
        match (compared(oracle_text), boolean_condition(oracle_text)) {
            (Some((equal, left, right)), _) => {
                let holds_call =
                    |side: &ast::Expr| reading.may_hold_call(&side.syntax().text().to_string(), 0);
                let (observed, stated) = match (holds_call(&left), holds_call(&right)) {
                    (true, false) => (left, right),
                    (false, true) => (right, left),
                    _ => return None,
                };
                let (stated, on_old) = reading.on_both(&stated)?;
                let (after, before) = reading.on_both(&observed)?;
                if !stated.same(&on_old) {
                    return None;
                }
                (
                    agree(&stated, &after)? == equal,
                    agree(&stated, &before)? == equal,
                    equal.then_some((after, before)),
                )
            }
            (None, Some(condition)) => {
                let of_owner = condition
                    .strip_prefix('!')
                    .map_or(condition, |inner| inner.trim_start());
                if !matches!(parse_operand(of_owner)?, ast::Expr::CallExpr(_))
                    || !reading.may_hold_call(of_owner, 0)
                {
                    return None;
                }
                let (after, before) = reading.on_both(&parse_operand(condition)?)?;
                let (Operand::Bool(now), Operand::Bool(then)) = (&after, &before) else {
                    return None;
                };
                (*now, *then, Some((after, before)))
            }
            (None, None) => return None,
        };
    if reading.may_overflow.get() || reading.unsettled_collection.get() || rebinds() {
        return None;
    }
    Some(AssertionOnVersions {
        passed_before,
        passes_after,
        separated: observed
            .filter(|(after, before)| passes_after != passed_before && differs(after, before))
            .map(|(after, before)| SeparatedValues {
                before: shown(&before),
                after: shown(&after),
            }),
    })
}

/// The two sides `assert_eq!` (`true`) or `assert_ne!` compares, as written:
/// a local is looked up later, where a `let mut` is not taken for its first
/// value.
fn compared(oracle_text: &str) -> Option<(bool, ast::Expr, ast::Expr)> {
    let text = oracle_text.trim().trim_end_matches(';').trim_end();
    let (equal, rest) = match text.strip_prefix("assert_eq!") {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix("assert_ne!")?),
    };
    let ast::Expr::CallExpr(call) = parse_operand(&format!("sides{rest}"))? else {
        return None;
    };
    let mut sides = call.arg_list()?.args();
    let (Some(left), Some(right), None) = (sides.next(), sides.next(), sides.next()) else {
        return None;
    };
    Some((equal, left, right))
}

/// The condition of `assert!(..)` without its message.
fn boolean_condition(oracle_text: &str) -> Option<&str> {
    let inside = oracle_text
        .trim()
        .trim_end_matches(';')
        .trim_end()
        .strip_prefix("assert!(")?
        .strip_suffix(')')?;
    // A message, or a call with several arguments: only the first is read.
    let condition = inside.trim().trim_end_matches(',').trim_end();
    parse_operand(condition).is_some().then_some(condition)
}

/// Whether `left == right`, when the reading settles it.
fn agree(left: &Operand, right: &Operand) -> Option<bool> {
    if left.same(right) {
        return Some(true);
    }
    differs(left, right).then_some(false)
}

/// Whether no `==` of the standard library takes `left` for `right`. A
/// constant's path says nothing about its value, and a struct's `==` may be
/// written by hand, so neither counts.
fn differs(left: &Operand, right: &Operand) -> bool {
    match (left, right) {
        (Operand::Int { value: left, .. }, Operand::Int { value: right, .. }) => left != right,
        (Operand::Bool(left), Operand::Bool(right)) => left != right,
        (Operand::Text(left), Operand::Text(right)) => left != right,
        (Operand::Maybe(Some(left)), Operand::Maybe(Some(right)))
        | (Operand::Outcome(Ok(left)), Operand::Outcome(Ok(right)))
        | (Operand::Outcome(Err(left)), Operand::Outcome(Err(right))) => differs(left, right),
        (Operand::Maybe(Some(_)), Operand::Maybe(None) | Operand::Empty(_))
        | (Operand::Maybe(None) | Operand::Empty(_), Operand::Maybe(Some(_)))
        | (Operand::Outcome(Ok(_)), Operand::Outcome(Err(_)))
        | (Operand::Outcome(Err(_)), Operand::Outcome(Ok(_))) => true,
        (Operand::List(left), Operand::List(right))
        | (Operand::Vector(left), Operand::Vector(right)) => {
            left.len() != right.len()
                || left
                    .iter()
                    .zip(right)
                    .any(|(left, right)| differs(left, right))
        }
        _ => false,
    }
}

/// `value` in Rust's spelling, when it is short.
fn shown(value: &Operand) -> Option<String> {
    let list = |values: &[Operand]| -> Option<String> {
        Some(
            values
                .iter()
                .map(shown)
                .collect::<Option<Vec<_>>>()?
                .join(", "),
        )
    };
    let text = match value {
        Operand::Int { value, .. } => value.to_string(),
        Operand::Bool(value) => value.to_string(),
        Operand::Text(text) => format!("{text:?}"),
        Operand::Maybe(Some(value)) => format!("Some({})", shown(value)?),
        Operand::Maybe(None) | Operand::Empty(_) => String::from("None"),
        Operand::Outcome(Ok(value)) => format!("Ok({})", shown(value)?),
        Operand::Outcome(Err(value)) => format!("Err({})", shown(value)?),
        Operand::List(values) | Operand::Vector(values) => format!("[{}]", list(values)?),
        Operand::Path(path) => path.clone(),
        _ => return None,
    };
    (text.chars().count() <= SHOWN).then_some(text)
}
