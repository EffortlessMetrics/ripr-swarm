//! #17875: an assertion that calls another type's method of the owner's name.
//!
//! `Meta::discount` changed. A test calls `m.discount(5)` on a `Meta`, drops
//! the result, and asserts `assert_eq!(f.discount(100), 100)` where `f` is a
//! `Flag`, a different type with its own `discount`. The assertion spells
//! the owner's name, so the name-based match read it as observing the
//! owner, although it runs `Flag::discount` and passes whichever way
//! `Meta::discount` goes.
//!
//! This module answers one narrow question about one assertion: is every
//! call of the owner's name in it a method call whose receiver the test
//! built as a value of another workspace type that declares its own inherent
//! method of that name, and can none of those methods run the owner? Only a
//! positive reading withdraws the match. A receiver whose type is not
//! established, a path call, a trait method, a type without its own method
//! (it may reach the owner through `Deref`) and a method that calls anything
//! with a name path to the owner all keep the existing reading.

use super::super::rust_index::{RustIndex, TestSummary};
use super::helper_transfer::{impl_self_type, receiver_expression};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, FunctionSummary, OracleFact};

/// Whether `assertion_text` reads only other types' same-named methods.
/// `reaches_owner` answers whether a function name has a name path to the
/// owner.
///
/// Two readers establish the other type. The owner-pin receiver reader types
/// each receiver of `assertion_text` (the assertion with its local
/// initializers written in, so `let got = f.discount(100);
/// assert_eq!(got, 100);` is read too). The reach reader
/// ([`assertion_calls_bind_other_type`]) reads the assertion as written and
/// carries every authority a receiver relation has: a crate-qualified
/// constructor (`mk::Flag::new(1)`), a workspace member's own tests and a
/// test of another package.
pub(in crate::analysis) fn assertion_reads_other_receiver_method(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    assertion: &OracleFact,
    assertion_text: &str,
    reaches_owner: &dyn Fn(&str) -> bool,
) -> bool {
    if !matches!(owner.item.container, FunctionContainer::Inherent { .. }) {
        return false;
    }
    let Some(owner_type) = impl_self_type(owner) else {
        return false;
    };
    if assertion_calls_bind_other_type(index, test, owner, &owner_type, assertion, reaches_owner) {
        return true;
    }
    let masked = mask_comments_and_strings(assertion_text);
    let name = owner.name.as_str();
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut calls = 0usize;
    for (at, _) in masked.match_indices(name) {
        if masked[..at].chars().next_back().is_some_and(is_word)
            || masked[at + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
        {
            continue;
        }
        // Every mention must be a plain method call `<receiver>.name(`.
        let before = masked[..at].trim_end();
        let Some(dot) = before.strip_suffix('.').map(str::len) else {
            return false;
        };
        if !masked[at + name.len()..].trim_start().starts_with('(') {
            return false;
        }
        let Some(receiver) = receiver_expression(&masked, dot) else {
            return false;
        };
        let Some(other) = other_type_method(index, test, owner, &owner_type, &receiver) else {
            return false;
        };
        if method_may_run_owner(other, name, reaches_owner) {
            return false;
        }
        calls += 1;
    }
    calls > 0
}

/// Whether every call of the owner's name in `assertion` is a method call
/// that the receiver relation binds to one other workspace type's own
/// inherent method, which cannot run the owner. The relation is the one
/// `ripr check` uses to credit a direct owner call, asked here for the other
/// type; it answers for all calls of the name in the assertion at once, so
/// an assertion that also calls the owner binds nothing.
fn assertion_calls_bind_other_type(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    owner_type: &str,
    assertion: &OracleFact,
    reaches_owner: &dyn Fn(&str) -> bool,
) -> bool {
    let masked = mask_comments_and_strings(&assertion.text);
    let name = owner.name.as_str();
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut calls = 0usize;
    for (at, _) in masked.match_indices(name) {
        if masked[..at].chars().next_back().is_some_and(is_word)
            || masked[at + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
        {
            continue;
        }
        if !masked[..at].trim_end().ends_with('.')
            || !masked[at + name.len()..].trim_start().starts_with('(')
        {
            return false;
        }
        calls += 1;
    }
    if calls == 0 {
        return false;
    }
    let functions = index.functions();
    index
        .call_identity_memos
        .function_positions_named(index, &owner.name)
        .iter()
        .filter_map(|&position| functions.get(position))
        .filter(|candidate| {
            candidate.id != owner.id
                && candidate.item.has_self_param
                && matches!(candidate.item.container, FunctionContainer::Inherent { .. })
        })
        .any(|candidate| {
            impl_self_type(candidate).is_some_and(|candidate_type| {
                candidate_type != owner_type
                    && sole_method_of_type(index, candidate, &candidate_type)
                    && !method_may_run_owner(candidate, name, reaches_owner)
                    && super::owner_pin::workspace_type_name_count(&candidate_type, index) == 1
                    && super::related_tests::assertion_inherent_owner_calls_resolve(
                        test, assertion, candidate, index,
                    )
            })
        })
}

/// The one inherent method named like the owner on the workspace type the
/// test built `receiver` as, when that type is established and is not the
/// owner's.
fn other_type_method<'a>(
    index: &'a RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    owner_type: &str,
    receiver: &str,
) -> Option<&'a FunctionSummary> {
    let functions = index.functions();
    let mut candidates = index
        .call_identity_memos
        .function_positions_named(index, &owner.name)
        .iter()
        .filter_map(|&position| functions.get(position))
        .filter(|function| {
            function.id != owner.id
                && function.item.has_self_param
                && matches!(function.item.container, FunctionContainer::Inherent { .. })
        });
    candidates.find(|candidate| {
        let Some(candidate_type) = impl_self_type(candidate) else {
            return false;
        };
        if candidate_type == owner_type {
            return false;
        }
        // The receiver reader resolves the name as the candidate's scope
        // sees it and refuses a foreign, renamed, aliased or ambiguous type.
        let scope = super::owner_pin::OwnerScope::new(
            &candidate.name,
            candidate.start_line,
            &candidate.file,
        );
        super::owner_pin::test_receiver_named_type(test, receiver, scope, index)
            .is_some_and(|named| named == candidate_type)
            && sole_method_of_type(index, candidate, &candidate_type)
    })
}

/// Whether `candidate` is the only function named like it in an `impl` of
/// `type_name`, inherent or trait: a second one makes the dispatch unread.
fn sole_method_of_type(index: &RustIndex, candidate: &FunctionSummary, type_name: &str) -> bool {
    let functions = index.functions();
    index
        .call_identity_memos
        .function_positions_named(index, &candidate.name)
        .iter()
        .filter_map(|&position| functions.get(position))
        .filter(|function| impl_self_type(function).as_deref() == Some(type_name))
        .count()
        == 1
}

/// Whether the body of `method` calls the owner's name again or any function
/// with a name path to the owner, or holds a macro whose expansion is not
/// read. Its own signature is not a call.
fn method_may_run_owner(
    method: &FunctionSummary,
    owner_name: &str,
    reaches_owner: &dyn Fn(&str) -> bool,
) -> bool {
    let masked = mask_comments_and_strings(&method.body);
    let Some(open) = masked.find('{') else {
        return true;
    };
    let block = &masked[open..];
    block.contains('!')
        || super::reveal::called_names(block)
            .iter()
            .any(|called| called == owner_name || reaches_owner(called))
}
