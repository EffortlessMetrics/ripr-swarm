//! #18863: a changed push whose old and new payloads agree at the tested call.
//!
//! `fn add(v: &mut Vec<u32>, x: u32) { v.push(x * 2); }` edited to
//! `v.push(x + 2)` pushes 4 either way at `x = 2`. A test that calls
//! `add(&mut v, 2)` or `add(&mut b.0, 2)` and asserts the contents equal
//! `vec![4]` passes on both versions. The separation check of #17496 reads
//! only a fresh bare local with another name, so the same-named and the
//! field-projected forms kept their credit.
//!
//! This reading does not look at which place the test passes. It asks only
//! whether every related test calls the owner exactly once, directly, with
//! arguments at which both payloads fold to the same value. Then no call
//! the tests make reaches a difference, wherever the vector lives.
//! Withholding only: an argument that is not a literal (or a literal
//! constant beside the test), a payload outside built-in integer
//! arithmetic, a second mention of the owner, or a call the syntax does not
//! settle on the owner keeps today's reading.

use super::{
    call_last_segment, call_resolves_to_owner, mentions_word, payloads_separate, push_payload,
    pushed_parameter_of,
};
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasAttrs},
};

/// Whether `tests` is non-empty and each test's one direct call of `owner`
/// gives the pushes `before` and `after` the same value.
pub(in crate::analysis) fn pushed_payload_agrees_at_every_call(
    before: Option<&str>,
    after: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    tests: &[&TestSummary],
    syntax: &OwnerPinSyntax,
) -> bool {
    let Some(receiver) = super::super::direct_collection_mutation_receiver(after) else {
        return false;
    };
    if tests.is_empty() || owner.item.has_self_param {
        return false;
    }
    let Some((old, new)) = before
        .and_then(|old| push_payload(old, receiver))
        .zip(push_payload(after, receiver))
    else {
        return false;
    };
    let Some(parameter) = index
        .source_syntax
        .get(index, &owner.file)
        .and_then(|file| file.declaration(owner))
        .and_then(|function| pushed_parameter_of(receiver, &function))
    else {
        return false;
    };
    let Some(element) = parameter
        .contents_type
        .as_deref()
        .and_then(|vector| vector.strip_prefix("Vec<"))
        .and_then(|rest| rest.strip_suffix('>'))
    else {
        return false;
    };
    tests.iter().all(|test| {
        sole_direct_owner_call(test, owner, parameter.count).is_some_and(|call| {
            call_resolves_to_owner(&call, owner, index, test, syntax)
                && payloads_separate(&old, &new, element, &call, owner, test, index) == Some(false)
        })
    })
}

/// The one call expression of `owner`'s name in `test`'s body, when the
/// name is mentioned nowhere else and the call passes `arguments` arguments.
/// A call inside a macro's tokens is not a call expression and is not read.
fn sole_direct_owner_call(
    test: &TestSummary,
    owner: &FunctionSummary,
    arguments: usize,
) -> Option<ast::CallExpr> {
    if !test.body.contains(owner.name.as_str()) {
        return None;
    }
    let tree = parse_clean_source_file(&test.body)?.tree();
    let function = tree.syntax().descendants().find_map(ast::Fn::cast)?;
    if mentions_word(function.syntax(), &owner.name) != 1 {
        return None;
    }
    let mut calls = function
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| call_last_segment(call).is_some_and(|name| name == owner.name));
    let call = calls.next()?;
    (calls.next().is_none()
        && call.attrs().next().is_none()
        && call.arg_list()?.args().count() == arguments)
        .then_some(call)
}

#[cfg(test)]
mod tests;
