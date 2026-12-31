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
//!
//! #20159 adds one more receiver: a number the test wrote (`5u32`, or a local
//! bound once to a number literal) whose primitive defines the method itself,
//! in an assertion made only of such numbers.

use super::super::rust_index::{RustIndex, TestSummary};
use super::helper_transfer::{impl_self_type, receiver_expression};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, FunctionSummary, OracleFact};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasName},
};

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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let number_scope = std::cell::OnceCell::new();
    let number_only = std::cell::OnceCell::new();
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
        let other = other_type_method(index, test, owner, &owner_type, &receiver).or_else(|| {
            assertion_is_written_in_test(test, assertion)
                .then(|| number_scope.get_or_init(|| SoleLets::of_test(test)))
                .and_then(|lets| {
                    written_value_method(index, test, owner, &owner_type, lets, &receiver)
                })
        });
        let Some(other) = other else {
            // #20159: a receiver the test wrote as a primitive number runs
            // that primitive's own method, which wins over any trait's.
            // The names are read in the test function, so the assertion
            // must be written there: one lent by a helper names the
            // helper's own parameters and locals.
            if !assertion_is_written_in_test(test, assertion) {
                return false;
            }
            let lets = number_scope.get_or_init(|| SoleLets::of_test(test));
            if primitive_receiver(lets, &receiver)
                .is_some_and(|primitive| primitive_defines_method(primitive, name))
                && *number_only.get_or_init(|| assertion_reads_only_numbers(lets, &masked, name))
            {
                calls += 1;
                continue;
            }
            return false;
        };
        if method_may_run_owner(other, name, reaches_owner) {
            return false;
        }
        calls += 1;
    }
    calls > 0
}

/// #21039: whether a value the owner returned may reach `assertion` through the
/// test's locals, so that it compares the other type's result with the
/// owner's (`let got = m.discount(100); assert_eq!(got, f.discount(100));`).
/// Calls shown to run another type's method are no source; every other mention
/// of the owner is, a function value (`Meta::discount`) included. An assertion
/// written outside the test reads names this does not follow: the answer is
/// "may".
pub(in crate::analysis) fn owner_result_may_reach_assertion(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    assertion: &OracleFact,
    reaches_owner: &dyn Fn(&str) -> bool,
) -> bool {
    let Some(owner_type) = impl_self_type(owner) else {
        return true;
    };
    if !assertion_is_written_in_test(test, assertion) {
        return true;
    }
    let name = owner.name.as_str();
    let lets = std::cell::OnceCell::new();
    let runs_another_method = |receiver: &str| {
        other_type_method(index, test, owner, &owner_type, receiver)
            .or_else(|| {
                let lets = lets.get_or_init(|| SoleLets::of_test(test));
                written_value_method(index, test, owner, &owner_type, lets, receiver)
            })
            .is_some_and(|other| !method_may_run_owner(other, name, reaches_owner))
            || primitive_receiver(lets.get_or_init(|| SoleLets::of_test(test)), receiver)
                .is_some_and(|primitive| primitive_defines_method(primitive, name))
    };
    let is_source = |called: &str| called == name || reaches_owner(called);
    let carrying = super::derived_value::carrying_locals(
        &spell_owner_calls(&test.body, name, &runs_another_method),
        &is_source,
    );
    super::derived_value::asserted_value_may_derive(
        &carrying,
        &spell_owner_calls(&assertion.text, name, &runs_another_method),
        &is_source,
    )
}

/// #22672: `text` with each call that runs another workspace type's method of
/// the owner's name blanked, every other byte in its place. `None` when no call
/// is shown to do that.
pub(in crate::analysis::classify) fn without_other_receiver_calls(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    text: &str,
) -> Option<String> {
    if !matches!(owner.item.container, FunctionContainer::Inherent { .. }) {
        return None;
    }
    let owner_type = impl_self_type(owner)?;
    let name = owner.name.as_str();
    let masked = mask_comments_and_strings(text);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let lets = std::cell::OnceCell::new();
    let mut blanked = text.to_string();
    for (at, _) in masked.match_indices(name) {
        let end = at + name.len();
        if masked[..at].chars().next_back().is_some_and(is_word)
            || !masked[end..].trim_start().starts_with('(')
        {
            continue;
        }
        let runs_another = masked[..at]
            .trim_end()
            .strip_suffix('.')
            .and_then(|before| receiver_expression(&masked, before.len()))
            .is_some_and(|receiver| {
                receiver_runs_another_type(index, test, owner, &owner_type, &lets, &receiver)
            });
        if runs_another && blanked.is_char_boundary(at) && blanked.is_char_boundary(end) {
            blanked.replace_range(at..end, &"_".repeat(name.len()));
        }
    }
    (blanked != text).then_some(blanked)
}

/// Whether `receiver` is a value of another workspace type whose own method of
/// the owner's name cannot run the owner.
fn receiver_runs_another_type(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    owner_type: &str,
    lets: &std::cell::OnceCell<SoleLets>,
    receiver: &str,
) -> bool {
    let name = owner.name.as_str();
    other_type_method(index, test, owner, owner_type, receiver)
        .or_else(|| {
            let lets = lets.get_or_init(|| SoleLets::of_test(test));
            written_value_method(index, test, owner, owner_type, lets, receiver)
        })
        .is_some_and(|other| {
            !method_may_run_owner(other, name, &|called| {
                may_run_by_name(index, called, name, &mut std::collections::BTreeSet::new())
            })
        })
}

/// #22871: whether `text`, a call line of `test`, mentions the owner's name only
/// in method calls that run another type's or a number's own method. Its
/// arguments are then no input of the owner.
pub(in crate::analysis::classify) fn line_calls_only_other_receivers(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    text: &str,
) -> bool {
    if !matches!(owner.item.container, FunctionContainer::Inherent { .. }) {
        return false;
    }
    let name = owner.name.as_str();
    let number_method = INTEGER_METHODS.contains(&name) || FLOAT_METHODS.contains(&name);
    let namesakes = index
        .call_identity_memos
        .function_positions_named(index, name)
        .len();
    if !number_method && namesakes < 2 {
        return false;
    }
    let Some(owner_type) = impl_self_type(owner) else {
        return false;
    };
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let lets = std::cell::OnceCell::new();
    // Each whole-word mention of the name in `masked`, with the text after it
    // and whether it is a method call that runs another type's method.
    let mentions = |masked: &str| -> Vec<(String, bool)> {
        masked
            .match_indices(name)
            .filter_map(|(at, _)| {
                let after = &masked[at + name.len()..];
                if masked[..at].chars().next_back().is_some_and(is_word)
                    || after.chars().next().is_some_and(is_word)
                {
                    return None;
                }
                let runs_another = after.trim_start().starts_with('(')
                    && masked[..at]
                        .trim_end()
                        .strip_suffix('.')
                        .and_then(|before| receiver_expression(masked, before.len()))
                        .is_some_and(|receiver| {
                            receiver_runs_another_type(
                                index,
                                test,
                                owner,
                                &owner_type,
                                &lets,
                                &receiver,
                            ) || (number_method
                                && primitive_receiver(
                                    lets.get_or_init(|| SoleLets::of_test(test)),
                                    &receiver,
                                )
                                .is_some_and(|primitive| primitive_defines_method(primitive, name)))
                        });
                Some((after.trim_start().to_string(), runs_another))
            })
            .collect()
    };
    let line = mask_comments_and_strings(text);
    // A block, closure or `match` in the line can bind the receiver's name again.
    if line.contains(['{', '|']) {
        return false;
    }
    let on_line = mentions(&line);
    !on_line.is_empty()
        && on_line.iter().all(|(_, another)| *another)
        // `let run = |x| m.over(x);` gives the owner values its call does not
        // show, so the line may name one of them.
        && mentions(&mask_comments_and_strings(&test.body))
            .iter()
            .all(|(after, another)| *another || arguments_are_written_out(after))
}

/// Whether the parenthesized arguments that `after` starts with name no local:
/// they are literals, constants and type paths.
fn arguments_are_written_out(after: &str) -> bool {
    let mut depth = 0usize;
    let mut in_word = false;
    for ch in after.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if !in_word && (ch.is_lowercase() || ch == '_') => return false,
            _ => {}
        }
        if depth == 0 {
            return ch == ')';
        }
        in_word = ch.is_alphanumeric() || ch == '_';
    }
    false
}

/// `text` with each call of a one-line closure of the test written as what it
/// runs: `run(10)` reads `(l.over(10))` for `let run = |x| l.over(x);`. Only an
/// immutable, once-bound closure of one plain parameter, called with one name
/// or literal, is read. `None` when there is no such call.
pub(in crate::analysis::classify) fn with_closure_calls_written(
    text: &str,
    body: &str,
) -> Option<String> {
    let plain = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    };
    let mut written = text.to_string();
    for line in mask_comments_and_strings(body).lines() {
        let Some((name, rest)) = line
            .trim()
            .strip_prefix("let ")
            .and_then(|rest| rest.split_once(" = |"))
        else {
            continue;
        };
        let Some((parameter, value)) = rest.strip_suffix(';').and_then(|rest| rest.split_once('|'))
        else {
            continue;
        };
        let parameter = parameter
            .split_once(':')
            .map_or(parameter, |(name, _)| name)
            .trim();
        if !plain(name)
            || !plain(parameter)
            || value.contains(['{', ';', '|', '"', '\''])
            || body.matches(&format!("let {name} ")).count() != 1
        {
            continue;
        }
        let call = format!("{name}(");
        let Some((before, after)) = written.split_once(&call) else {
            continue;
        };
        let Some((argument, after)) = after.split_once(')') else {
            continue;
        };
        if !plain(argument)
            || before.ends_with(|ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '.' | ':'))
            || after.contains(&call)
        {
            continue;
        }
        let runs = super::owner_value::replace_word(value.trim(), parameter, "", argument);
        written = format!("{before}({runs}){after}");
    }
    (written != text).then_some(written)
}

/// Whether a workspace function named `called` may run one named `owner_name`:
/// a body that calls it, directly or through other workspace functions, or
/// holds a macro. A name the workspace does not define runs nothing of it.
fn may_run_by_name(
    index: &RustIndex,
    called: &str,
    owner_name: &str,
    seen: &mut std::collections::BTreeSet<String>,
) -> bool {
    if called == owner_name {
        return true;
    }
    if !seen.insert(called.to_string()) {
        return false;
    }
    let functions = index.functions();
    let bodies: Vec<String> = index
        .call_identity_memos
        .function_positions_named(index, called)
        .iter()
        .filter_map(|&position| functions.get(position))
        .map(|function| mask_comments_and_strings(&function.body))
        .collect();
    bodies.iter().any(|body| {
        body.find('{').is_some_and(|open| {
            let block = &body[open..];
            block.contains('!')
                || super::reveal::called_names(block)
                    .iter()
                    .any(|next| may_run_by_name(index, next, owner_name, seen))
        })
    })
}

/// `text` with the calls of `name` that run another type's method renamed, and
/// each mention of `name` that is not a call written as one.
fn spell_owner_calls(text: &str, name: &str, runs_another_method: &dyn Fn(&str) -> bool) -> String {
    let masked = mask_comments_and_strings(text);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut spelled = String::with_capacity(masked.len());
    let mut from = 0;
    for (at, _) in masked.match_indices(name) {
        let after = &masked[at + name.len()..];
        if masked[..at].chars().next_back().is_some_and(is_word)
            || after.chars().next().is_some_and(is_word)
        {
            continue;
        }
        spelled.push_str(&masked[from..at]);
        from = at + name.len();
        let called = after.trim_start().starts_with(['(', ':']);
        let another = called
            && masked[..at]
                .trim_end()
                .strip_suffix('.')
                .and_then(|before| receiver_expression(&masked, before.len()))
                .is_some_and(|receiver| runs_another_method(&receiver));
        spelled.push_str(if another { "another_method" } else { name });
        if !called {
            spelled.push_str("()");
        }
    }
    spelled.push_str(&masked[from..]);
    spelled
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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

/// [`other_type_method`] for a value the test writes in a form the receiver
/// reader does not type: behind a borrow or in a `Box` (`&Other { m: 1 }`),
/// under a module path (`k::Other { m: 1 }`), or a unit struct (`Free`).
/// `receiver` is that value, or a local the test binds once to it.
fn written_value_method<'a>(
    index: &'a RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    owner_type: &str,
    lets: &SoleLets,
    receiver: &str,
) -> Option<&'a FunctionSummary> {
    let written = match lets.get(receiver.trim()) {
        Some((_, initializer)) => initializer,
        None => receiver,
    };
    let value = plain_value(written);
    if value != receiver.trim()
        && let Some(method) = other_type_method(index, test, owner, owner_type, value)
    {
        return Some(method);
    }
    let named = value;
    if named == owner_type
        || named.is_empty()
        || !named
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        || test.body.contains(&format!("let {named}"))
        || !sole_unit_struct_value(index, test, owner_type, named)
        || super::owner_pin::workspace_type_name_count(named, index) != 1
    {
        return None;
    }
    let functions = index.functions();
    index
        .call_identity_memos
        .function_positions_named(index, &owner.name)
        .iter()
        .filter_map(|&position| functions.get(position))
        .find(|function| {
            function.id != owner.id
                && function.item.has_self_param
                && matches!(function.item.container, FunctionContainer::Inherent { .. })
                && impl_self_type(function).as_deref() == Some(named)
        })
        .filter(|function| sole_method_of_type(index, function, named))
}

/// `written` without borrows, a `Box::new(..)` around it and the module path
/// in front of its type.
fn plain_value(written: &str) -> &str {
    let mut value = written.trim();
    loop {
        let inner = value
            .strip_prefix('&')
            .map(|rest| rest.strip_prefix("mut ").unwrap_or(rest))
            .or_else(|| value.strip_prefix("Box::new(")?.strip_suffix(')'));
        let Some(inner) = inner else {
            break;
        };
        value = inner.trim();
    }
    while let Some((module, rest)) = value.split_once("::")
        && module.starts_with(|ch: char| ch.is_ascii_lowercase())
        && module
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        value = rest;
    }
    value
}

/// Whether `named` as a value in the test's file is the workspace's unit struct
/// of that name: one file declares `struct Free;`, no file declares a constant
/// of the name, and the test's file imports it from no other crate and as no
/// variant of the owner's type.
fn sole_unit_struct_value(
    index: &RustIndex,
    test: &TestSummary,
    owner_type: &str,
    named: &str,
) -> bool {
    let mut declared = 0usize;
    for (_, facts) in index.files().iter() {
        if !facts.source.contains(named) {
            continue;
        }
        let masked = mask_comments_and_strings(&facts.source);
        let spelled = |text: String| masked.contains(&text);
        declared += masked.matches(&format!("struct {named};")).count();
        if spelled(format!("const {named}:")) || spelled(format!("static {named}:")) {
            return false;
        }
    }
    declared == 1
        && index.files().get(&test.file).is_some_and(|facts| {
            let source: &str = facts.data().source.as_ref();
            !source.contains(&format!("{owner_type}::{{"))
                && !source.contains(&format!("{owner_type}::*"))
                && !source.contains(&format!("{owner_type}::{named}"))
                && !super::reveal::indexed_file_imports_foreign_callee_name(
                    &test.file,
                    source,
                    named,
                    &index.package_names,
                )
        })
}

/// The primitive number types a receiver can be read as.
const PRIMITIVES: &[&str] = &[
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64",
];

/// The primitive a suffixed number literal states (`5u32`, `1_000i64`,
/// `2.5f32`), a leading minus aside.
fn suffixed_literal(text: &str) -> Option<&'static str> {
    let text = text.trim();
    let text = text.strip_prefix('-').unwrap_or(text).trim_start();
    let primitive = PRIMITIVES
        .iter()
        .find(|primitive| text.ends_with(**primitive))?;
    let digits = text.strip_suffix(primitive)?;
    let digits = digits.strip_suffix('_').unwrap_or(digits);
    let mut characters = digits.chars();
    (characters
        .next()
        .is_some_and(|first| first.is_ascii_digit())
        && characters.all(|ch| ch.is_ascii_digit() || ch == '_' || ch == '.'))
    .then_some(*primitive)
}

/// #20159: the primitive number type the test wrote `receiver` as. Either a
/// suffixed literal, or a plain name that the test function binds exactly
/// once, by an immutable `let name` whose initializer is a number literal
/// that is suffixed or ascribed the primitive. A name bound anywhere else in the
/// test (a second `let`, a parameter, a pattern, a loop variable), a local
/// macro and anything that does not parse answer `None`.
fn primitive_receiver(lets: &SoleLets, receiver: &str) -> Option<&'static str> {
    if let Some(primitive) = suffixed_literal(receiver) {
        return Some(primitive);
    }
    let (ascription, initializer) = lets.get(receiver.trim())?;
    // The value is a number literal either way, so the local cannot carry
    // the owner's result under a primitive ascription.
    match ascription {
        Some(written) => {
            let primitive = PRIMITIVES
                .iter()
                .find(|primitive| **primitive == written.trim())
                .copied()?;
            // The literal's own kind matches the ascription, so the name
            // written there cannot be an alias of another kind of type.
            let float = matches!(primitive, "f32" | "f64");
            (suffixed_literal(initializer).is_none_or(|suffix| suffix == primitive)
                && plain_number(initializer)
                && (initializer.contains('.') == float || suffixed_literal(initializer).is_some()))
            .then_some(primitive)
        }
        None => suffixed_literal(initializer),
    }
}

/// Whether `assertion` sits in the test function's own text: its line is
/// inside the test's span and that line of the body holds the assertion's
/// first line. A helper's assertion is outside the span, or, from another
/// file, does not match the test's text there.
fn assertion_is_written_in_test(test: &TestSummary, assertion: &OracleFact) -> bool {
    if !(test.start_line..=test.end_line).contains(&assertion.line) {
        return false;
    }
    let Some(first) = assertion.text.lines().next().map(str::trim) else {
        return false;
    };
    !first.is_empty()
        && test
            .body
            .lines()
            .nth(assertion.line - test.start_line)
            .is_some_and(|line| line.contains(first))
}

/// The locals of one test whose single `let name [: T] = ..;` is the only
/// thing the name can mean anywhere in the test, each with its type
/// ascription and initializer text. Read once per assertion.
///
/// The test text must be one function with nothing in it that can give a
/// name another meaning out of the binding scan's sight: no nested item (a
/// `use` in an inner block renames a local there; a `static`, `const` or
/// `fn` does too), no macro call but a standard assertion (a macro can bind
/// or import a name), no macro declaration and no raw identifier. A local
/// then qualifies when its name is declared exactly once in the function, by
/// an immutable, by-value, unattributed `let` without `else` that is a direct
/// statement of the function body and the name's first mention.
struct SoleLets {
    lets: std::collections::BTreeMap<String, (Option<String>, String)>,
    /// Whether each local's initializer reads only numbers, per owner name
    /// asked once: a long assertion mentions one local many times.
    number_only: std::cell::RefCell<std::collections::BTreeMap<String, bool>>,
}

impl SoleLets {
    fn get(&self, name: &str) -> Option<(&Option<String>, &str)> {
        self.lets
            .get(name)
            .map(|(ascription, initializer)| (ascription, initializer.as_str()))
    }

    /// Whether `word` is a local here whose initializer holds only number
    /// literals, number locals and `.name(` calls. One owner name is asked
    /// per `SoleLets`, so the word alone keys the memo.
    fn initializer_reads_only_numbers(&self, word: &str, name: &str) -> bool {
        if let Some(known) = self.number_only.borrow().get(word) {
            return *known;
        }
        let verdict = self.get(word).is_some_and(|(_, initializer)| {
            let initializer = mask_comments_and_strings(initializer);
            reads_only_numbers(self, &initializer, name, false)
        });
        self.number_only
            .borrow_mut()
            .insert(word.to_string(), verdict);
        verdict
    }

    fn of_test(test: &TestSummary) -> Self {
        Self {
            lets: Self::read(test).unwrap_or_default(),
            number_only: std::cell::RefCell::default(),
        }
    }

    fn read(
        test: &TestSummary,
    ) -> Option<std::collections::BTreeMap<String, (Option<String>, String)>> {
        if test.body.contains("macro_rules") || test.body.contains("r#") || !test.body.is_ascii() {
            return None;
        }
        let parse = crate::analysis::syntax::parse_clean_source_file_memoized(&test.body)?;
        let root = parse.tree();
        let mut items = 0usize;
        for node in root.syntax().descendants() {
            if let Some(call) = ast::MacroCall::cast(node.clone()) {
                let standard = call.path().is_some_and(|path| {
                    STANDARD_ASSERTIONS.contains(&path.syntax().text().to_string().as_str())
                });
                if !standard {
                    return None;
                }
            } else if ast::Item::can_cast(node.kind()) {
                items += 1;
            }
        }
        if items != 1 {
            return None;
        }
        let function = root.syntax().children().find_map(ast::Fn::cast)?;
        let mut declared = std::collections::BTreeMap::<String, usize>::new();
        for name in root.syntax().descendants().filter_map(ast::Name::cast) {
            *declared.entry(name.text().to_string()).or_default() += 1;
        }
        let masked_body = mask_comments_and_strings(&test.body);
        let is_word = |byte: u8| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_';
        // The start of the first whole-word mention of each word.
        let mut first_mention = std::collections::BTreeMap::<&str, usize>::new();
        let bytes = masked_body.as_bytes();
        let mut start = 0;
        while start < bytes.len() {
            if !is_word(bytes[start]) {
                start += 1;
                continue;
            }
            let mut end = start;
            while end < bytes.len() && is_word(bytes[end]) {
                end += 1;
            }
            first_mention
                .entry(&masked_body[start..end])
                .or_insert(start);
            start = end;
        }
        let mut lets = std::collections::BTreeMap::new();
        for statement in function.body()?.statements() {
            let ast::Stmt::LetStmt(statement) = statement else {
                continue;
            };
            let Some(ast::Pat::IdentPat(pattern)) = statement.pat() else {
                continue;
            };
            let Some(name) = pattern.name() else {
                continue;
            };
            let name = name.text().to_string();
            if statement.let_else().is_some()
                || statement.attrs().next().is_some()
                || pattern.ref_token().is_some()
                || pattern.mut_token().is_some()
                || pattern.pat().is_some()
                || declared.get(&name) != Some(&1)
                || first_mention.get(name.as_str())
                    != Some(&usize::from(pattern.syntax().text_range().start()))
            {
                continue;
            }
            let Some(initializer) = statement.initializer() else {
                continue;
            };
            lets.insert(
                name,
                (
                    statement.ty().map(|ty| ty.syntax().text().to_string()),
                    initializer.syntax().text().to_string(),
                ),
            );
        }
        Some(lets)
    }
}

const STANDARD_ASSERTIONS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// Whether `text` is one decimal number literal, suffixed or not, with an
/// optional leading minus.
fn plain_number(text: &str) -> bool {
    let text = text.trim();
    let text = text.strip_prefix('-').unwrap_or(text).trim_start();
    let digits = PRIMITIVES
        .iter()
        .find_map(|primitive| text.strip_suffix(primitive))
        .unwrap_or(text);
    let mut characters = digits.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_digit())
        && characters.all(|ch| ch.is_ascii_digit() || ch == '_' || ch == '.')
}

/// Methods every primitive integer type defines inherently. An inherent
/// method is chosen before any trait method, so no workspace or external
/// trait can be what `<integer>.name(..)` runs.
const INTEGER_METHODS: &[&str] = &[
    "wrapping_add",
    "wrapping_sub",
    "wrapping_mul",
    "wrapping_div",
    "wrapping_rem",
    "wrapping_neg",
    "wrapping_shl",
    "wrapping_shr",
    "wrapping_pow",
    "checked_add",
    "checked_sub",
    "checked_mul",
    "checked_div",
    "checked_rem",
    "checked_neg",
    "checked_shl",
    "checked_shr",
    "checked_pow",
    "saturating_add",
    "saturating_sub",
    "saturating_mul",
    "saturating_pow",
    "overflowing_add",
    "overflowing_sub",
    "overflowing_mul",
    "overflowing_neg",
    "overflowing_shl",
    "overflowing_shr",
    "overflowing_pow",
    "pow",
    "count_ones",
    "count_zeros",
    "leading_zeros",
    "trailing_zeros",
    "leading_ones",
    "trailing_ones",
    "rotate_left",
    "rotate_right",
    "swap_bytes",
    "reverse_bits",
    "to_be",
    "to_le",
    "to_be_bytes",
    "to_le_bytes",
    "to_ne_bytes",
    "div_euclid",
    "rem_euclid",
    "abs_diff",
];

/// Methods both float types define inherently, in `core`, taking `self` by
/// value (a by-reference inherent method loses to a by-value trait method).
const FLOAT_METHODS: &[&str] = &[
    "min",
    "max",
    "clamp",
    "is_nan",
    "is_finite",
    "is_infinite",
    "to_bits",
];

/// Whether `primitive` itself defines a method `name`.
fn primitive_defines_method(primitive: &str, name: &str) -> bool {
    if matches!(primitive, "f32" | "f64") {
        FLOAT_METHODS.contains(&name)
    } else {
        INTEGER_METHODS.contains(&name)
    }
}

/// #20159: whether the masked assertion (its local initializers written in)
/// is made of nothing but number literals, locals the test wrote as number
/// literals, calls of `name` and punctuation, under a standard assertion
/// macro. Any other word (a local that may hold the owner's result, a helper
/// or closure call, a path, a nested macro, a block) answers `false`, so an
/// owner result reaching the number method as an argument keeps the earlier
/// reading.
fn assertion_reads_only_numbers(lets: &SoleLets, masked: &str, name: &str) -> bool {
    let text = masked.trim_start();
    let Some((macro_name, rest)) = text.split_once('!') else {
        return false;
    };
    STANDARD_ASSERTIONS.contains(&macro_name.trim()) && reads_only_numbers(lets, rest, name, true)
}

/// Whether `text` holds only number literals, number locals, method calls
/// `.name(` and punctuation. With `result_locals`, a word may also be a local
/// bound once to an initializer of that same kind (`let got =
/// b.wrapping_add(5);`), read one step deep and no further.
fn reads_only_numbers(lets: &SoleLets, text: &str, name: &str, result_locals: bool) -> bool {
    // `!=` is the one bang a number comparison spells. A non-ASCII name
    // would not split into whole words below.
    if !text.is_ascii()
        || text.replace("!=", "").contains(['{', '#', '|', '!'])
        || text.contains("::")
        || text.contains("=>")
    {
        return false;
    }
    let is_word = |byte: u8| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_';
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if !is_word(bytes[start]) {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < bytes.len() && is_word(bytes[end]) {
            end += 1;
        }
        let word = &text[start..end];
        // `0..name(5)` is a range over a free call, not a method call.
        let before = text[..start].trim_end();
        let method = before.ends_with('.') && !before.ends_with("..");
        let ranged = before.ends_with("..");
        let called = text[end..].trim_start().starts_with('(');
        let admitted = if bytes[start].is_ascii_digit() {
            // A literal, or a tuple index on one; never a call.
            !called
        } else if word == name {
            method && called
        } else {
            !method
                && !called
                && !ranged
                && (primitive_receiver(lets, word).is_some()
                    || (result_locals && lets.initializer_reads_only_numbers(word, name)))
        };
        if !admitted {
            return false;
        }
        start = end;
    }
    true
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
