//! A changed field of a returned struct literal that no test reads.
//!
//! `Err(Er { code: n + n, m: "too long" })` was `Err(Er { code: n, m: "bad" })`.
//! A test that compares only `run("long").unwrap_err().m` notices the new text
//! and passes with any `code`. The line is noticed only in part (#22907).
//!
//! The literal is what the owner returns, as it is or in `Ok`, `Some` or
//! `Err`, and the diff changes nothing of the owner outside it. Every use of
//! the owner's result in the related tests must be read: it picks a field,
//! asks only for the variant, takes the other side of the `Result`, is
//! dropped, or goes to a plain local that is used that way. Nothing else in
//! the workspace may name the owner, so no other test can read the field. Any
//! other use (a whole comparison, a pattern, a getter, a helper) may read
//! every field and keeps the earlier answer. It narrows credit and never adds
//! any.

use super::{
    PLAIN_METHODS, PartReadWorkspace, field_name, is_constant_name, is_returned_in, mentions,
    parsed_function, stored_or_dropped, tests_may_reach_owner_unread, with_macro_arguments,
    word_count,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionContainer;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::domain::{Probe, ProbeFamily, RelationReason};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, TextRange, TextSize,
    ast::{self, HasName},
};
use spelling::spelling;
use std::collections::{BTreeMap, BTreeSet};

mod spelling;

/// More methods that only make a value.
const QUIET_METHODS: [&str; 5] = ["as_str", "clone", "into", "to_owned", "to_string"];

/// What the owner returns the literal in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrapper {
    /// As it is, or in `Ok` or `Some`.
    Value,
    Err,
}

/// What one use of the owner's result takes from it.
enum Use {
    Nothing,
    Field(String),
    /// Kept in a plain immutable local; `true` when that holds the error alone.
    Local(String, bool),
}

/// The first changed field that no related test reads.
pub(in crate::analysis) fn unread_changed_field(
    probe: &Probe,
    owner: &FunctionSummary,
    old_line: &str,
    related: &[(&TestSummary, RelationReason)],
    index: &RustIndex,
) -> Option<String> {
    if !matches!(
        probe.family,
        ProbeFamily::ReturnValue | ProbeFamily::ErrorPath | ProbeFamily::FieldConstruction
    ) || !matches!(
        owner.item.container,
        FunctionContainer::Free | FunctionContainer::Inherent { .. }
    ) {
        return None;
    }
    let line = probe.location.line.checked_sub(owner.start_line)?;
    let (changed, wrapper) = changed_fields(owner.body.as_str(), line, old_line)?;
    let tests: Vec<&TestSummary> = related.iter().map(|(test, _)| *test).collect();
    if named_outside(owner, &tests, index)
        || tests_may_reach_owner_unread(tests.iter().copied(), &owner.name, index)
    {
        return None;
    }
    let mut read = BTreeSet::new();
    for test in &tests {
        fields_read_in(test, owner, wrapper, index, &mut read)?;
    }
    changed
        .into_iter()
        .find(|field| !read.contains(&field.name))
        .filter(|field| {
            [&field.new, &field.old]
                .into_iter()
                .all(|text| shows_only_in_its_value(index, text))
        })
        .map(|field| field.name)
}

/// One field that the diff writes anew.
struct ChangedField {
    name: String,
    old: String,
    new: String,
}

/// Whether a test can notice `text` only by reading the value it gives: it
/// neither panics on everyday inputs, writes, nor runs code of the workspace.
fn shows_only_in_its_value(index: &RustIndex, text: &str) -> bool {
    let Some(function) = parsed_function(&format!("fn probe() {{ {text}\n }}")) else {
        return false;
    };
    let is_workspace = |name: &str| super::named(index, name).next().is_some();
    function
        .syntax()
        .descendants()
        .filter_map(ast::Expr::cast)
        .all(|code| match code {
            ast::Expr::Literal(_)
            | ast::Expr::PathExpr(_)
            | ast::Expr::FieldExpr(_)
            | ast::Expr::ParenExpr(_) => true,
            ast::Expr::BlockExpr(block) => {
                block.syntax().parent().as_ref() == Some(function.syntax())
            }
            ast::Expr::RefExpr(inner) => inner.mut_token().is_none(),
            ast::Expr::BinExpr(operation) => match operation.op_kind() {
                Some(ast::BinaryOp::ArithOp(ast::ArithOp::Add | ast::ArithOp::Mul)) => {
                    !PartReadWorkspace::of(index).has_small_numbers_or_operators
                }
                Some(ast::BinaryOp::CmpOp(_) | ast::BinaryOp::LogicOp(_)) => true,
                _ => false,
            },
            ast::Expr::MethodCallExpr(call) => call.name_ref().is_some_and(|name| {
                let name = name.text();
                (PLAIN_METHODS.contains(&name) || QUIET_METHODS.contains(&name))
                    && !is_workspace(name)
            }),
            ast::Expr::CallExpr(call) => super::call_path(&call).is_some_and(|path| {
                path.syntax().text() == "String::from"
                    || super::last_name(&path)
                        .is_some_and(|name| is_constant_name(&name) && !is_workspace(&name))
            }),
            _ => false,
        })
}

/// Whether anything but the bodies of `tests` and the owner's own header
/// spells the owner's name.
fn named_outside(owner: &FunctionSummary, tests: &[&TestSummary], index: &RustIndex) -> bool {
    index.files().iter().any(|(path, file)| {
        let in_tests = tests
            .iter()
            .filter(|test| test.file == *path)
            .map(|test| (test.start_line, test.body.as_str()))
            .collect::<BTreeMap<_, _>>()
            .values()
            .map(|body| word_count(body, &owner.name))
            .sum::<usize>();
        let header = usize::from(*path == owner.file);
        mentions(file.source.as_ref(), &owner.name) != in_tests + header
    })
}

/// The fields whose value (`spelling`) differs between the old and the new
/// literal that `line` of `body` belongs to, when everything around it is the
/// same.
fn changed_fields(body: &str, line: usize, old_line: &str) -> Option<(Vec<ChangedField>, Wrapper)> {
    let start = body
        .split_inclusive('\n')
        .take(line)
        .map(str::len)
        .sum::<usize>();
    let new_line = body.get(start..)?.lines().next()?;
    let end = start + new_line.len();
    let old_body = format!("{}{old_line}{}", body.get(..start)?, body.get(end..)?);
    let (new, wrapper) = literal_at(body, start, new_line.len())?;
    let (old, old_wrapper) = literal_at(&old_body, start, old_line.len())?;
    let same_around = body.get(..new.start) == old_body.get(..old.start)
        && body.get(new.end..) == old_body.get(old.end..);
    if !same_around || wrapper != old_wrapper || new.head != old.head {
        return None;
    }
    if !new.fields.keys().eq(old.fields.keys()) {
        return None;
    }
    let changed = new
        .fields
        .iter()
        .filter_map(|(name, new)| {
            let old = old.fields.get(name)?;
            (old.spelling != new.spelling).then(|| ChangedField {
                name: name.clone(),
                old: old.text.clone(),
                new: new.text.clone(),
            })
        })
        .collect();
    Some((changed, wrapper))
}

struct Literal {
    start: usize,
    end: usize,
    /// The struct's path and its `..base`.
    head: (String, Option<String>),
    fields: BTreeMap<String, Written>,
}

/// The value of one field, as the literal writes it.
struct Written {
    text: String,
    spelling: String,
}

/// The outermost returned struct literal that touches the line at `start`.
fn literal_at(body: &str, start: usize, length: usize) -> Option<(Literal, Wrapper)> {
    let indent = body.get(start..start + length)?;
    let indent = indent.len() - indent.trim_start().len();
    let line = TextRange::new(
        TextSize::try_from(start + indent).ok()?,
        TextSize::try_from(start + length).ok()?,
    );
    let function = parsed_function(body)?;
    let literal = function
        .syntax()
        .descendants()
        .filter_map(ast::RecordExpr::cast)
        .find(|literal| {
            literal
                .syntax()
                .text_range()
                .intersect(line)
                .is_some_and(|shared| !shared.is_empty())
        })?;
    let node = literal.syntax();
    let wrapper = if is_returned_in(node, function.syntax(), &["Ok", "Some"]) {
        Wrapper::Value
    } else if is_returned_in(node, function.syntax(), &["Err"]) {
        Wrapper::Err
    } else {
        return None;
    };
    let list = literal.record_expr_field_list()?;
    let mut fields = BTreeMap::new();
    for field in list.fields() {
        let name = field.field_name()?.text().to_string();
        let value = field.expr()?;
        let written = Written {
            text: value.syntax().text().to_string(),
            spelling: spelling(value.syntax()),
        };
        if fields.insert(name, written).is_some() {
            return None;
        }
    }
    let range = node.text_range();
    Some((
        Literal {
            start: range.start().into(),
            end: range.end().into(),
            head: (
                literal.path()?.syntax().text().to_string(),
                list.spread().map(|base| base.syntax().text().to_string()),
            ),
            fields,
        },
        wrapper,
    ))
}

/// Adds the fields `test` reads off the owner's result to `read`. `None` when
/// a use of the result is not read.
fn fields_read_in(
    test: &TestSummary,
    owner: &FunctionSummary,
    wrapper: Wrapper,
    index: &RustIndex,
    read: &mut BTreeSet<String>,
) -> Option<()> {
    let body = test.body.as_str();
    let spelled = word_count(&mask_comments_and_strings(body), &owner.name);
    if spelled == 0 {
        // The name stands nowhere else either, so this test never runs it.
        return Some(());
    }
    if !test
        .attrs
        .iter()
        .all(|attribute| attribute.trim() == "#[test]")
    {
        return None;
    }
    let function = parsed_function(body)?;
    // Each local, and whether it holds the error alone.
    let mut locals = BTreeMap::<String, bool>::new();
    let mut calls = 0usize;
    for root in &with_macro_arguments(&function)? {
        for node in root.syntax().descendants() {
            let is_call = calls_owner(&node, &owner.name);
            calls += usize::from(is_call);
            let error_taken = match (is_call, node.kind()) {
                (true, _) => false,
                (false, SyntaxKind::PATH_EXPR) => match locals.get(&node.text().to_string()) {
                    Some(taken) => *taken,
                    None => continue,
                },
                _ => continue,
            };
            match use_of(&node, root.syntax(), wrapper, error_taken, index)? {
                Use::Nothing => {}
                Use::Field(name) => {
                    read.insert(name);
                }
                Use::Local(name, taken) => {
                    locals.insert(name, taken);
                }
            }
        }
    }
    let unspaced = body.replace(' ', "");
    let is_plain_local = |name: &String| {
        let bound = function
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name))
            .count();
        bound == 1 && !unspaced.contains(&format!("{{{name}"))
    };
    (calls == spelled && locals.keys().all(is_plain_local)).then_some(())
}

fn calls_owner(node: &SyntaxNode, name: &str) -> bool {
    if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
        return call.name_ref().is_some_and(|called| called.text() == name);
    }
    ast::CallExpr::cast(node.clone())
        .and_then(|call| super::call_path(&call))
        .and_then(|path| super::last_name(&path))
        .is_some_and(|called| called == name)
}

/// What the expression around `node`, a value of the owner's result, takes
/// from it. `None` when that is not read.
fn use_of(
    node: &SyntaxNode,
    root: &SyntaxNode,
    wrapper: Wrapper,
    mut error_taken: bool,
    index: &RustIndex,
) -> Option<Use> {
    let mut at = node.clone();
    while at != *root {
        let parent = at.parent()?;
        if let Some(field) = ast::FieldExpr::cast(parent.clone()) {
            return field_name(&field).map(Use::Field);
        }
        if let Some(call) = ast::MethodCallExpr::cast(parent.clone()) {
            if call.receiver()?.syntax() != &at {
                return None;
            }
            let method = call.name_ref()?.text().to_string();
            if super::named(index, &method).next().is_some() {
                return None;
            }
            match (method.as_str(), wrapper) {
                ("as_ref" | "clone", _) => {}
                ("is_ok" | "is_err" | "is_some" | "is_none", _)
                | ("unwrap_err" | "expect_err" | "err", Wrapper::Value) => {
                    return Some(Use::Nothing);
                }
                ("unwrap" | "expect" | "ok", Wrapper::Value) => {}
                ("unwrap_err" | "expect_err" | "err", Wrapper::Err) => error_taken = true,
                // After `.err()` the error is unwrapped like any value.
                ("unwrap" | "expect", Wrapper::Err) if error_taken => {}
                ("unwrap" | "expect", Wrapper::Err) => return Some(Use::Nothing),
                _ => return None,
            }
        } else {
            match parent.kind() {
                SyntaxKind::PAREN_EXPR | SyntaxKind::REF_EXPR => {}
                SyntaxKind::TRY_EXPR if wrapper == Wrapper::Value || error_taken => {}
                SyntaxKind::TRY_EXPR => return Some(Use::Nothing),
                SyntaxKind::ARG_LIST if beside_the_other_side(&at, &parent, wrapper) => {
                    return Some(Use::Nothing);
                }
                SyntaxKind::LET_STMT | SyntaxKind::EXPR_STMT => {
                    return Some(match stored_or_dropped(index, &at)? {
                        Some(name) => Use::Local(name, error_taken),
                        None => Use::Nothing,
                    });
                }
                _ => return None,
            }
        }
        at = parent;
    }
    None
}

/// Whether `value` is compared with the `Result` side the literal is not on
/// (`assert_eq!(run("ab"), Ok(2))` for an error).
fn beside_the_other_side(value: &SyntaxNode, list: &SyntaxNode, wrapper: Wrapper) -> bool {
    let other = match wrapper {
        Wrapper::Value => "Err",
        Wrapper::Err => "Ok",
    };
    let Some(arguments) = ast::ArgList::cast(list.clone()) else {
        return false;
    };
    let is_operands = list
        .parent()
        .and_then(ast::CallExpr::cast)
        .and_then(|call| super::call_path(&call))
        .is_some_and(|path| path.syntax().text() == "probe");
    let arguments = arguments.args().collect::<Vec<_>>();
    let [left, right] = arguments.as_slice() else {
        return false;
    };
    let beside = if left.syntax() == value { right } else { left };
    is_operands
        && matches!(beside, ast::Expr::CallExpr(call) if super::call_path(call)
            .is_some_and(|path| path.syntax().text() == other))
}
