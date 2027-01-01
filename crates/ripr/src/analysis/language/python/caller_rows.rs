//! Inputs a test passes to a changed owner through a pure forwarder
//! (#19203).
//!
//! The guarded-arm readers (`guard_activation.rs`, `arm_activation.rs`,
//! `conditional_expression.rs` and the other readers that feed the
//! classifier's `guarded_arm_gap`) say "every observed input leaves the
//! changed line unexecuted". Their rows come only from owner calls in the
//! related tests. A test that reaches the owner through a same-module caller
//! (`parse(s)` returning `to_int(s)`) is not a related test, so its input is
//! not a row, and it may be exactly the input the reading tells the user to
//! add.
//!
//! When the caller is a pure forwarder, a call to it is a call to the owner
//! with the same arguments and the same result, so the test's calls are read
//! as owner rows and the reading is evaluated with them: an input that enters
//! the changed arm refuses the reading, and one that does not leaves it in
//! place. Any other caller (one that transforms its input, guards it, or
//! does more work) is not read: its input says nothing certain about the
//! owner's, so the reading stands as it did before this rule. A review of
//! #19443 showed that refusing the reading for every strong caller test,
//! whatever its input, credited changed arms no observed input enters.

use super::PythonOwner;
use super::PythonTest;
use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::forwarder_rows::{PythonForwarder, imported_forwarder_candidates};
use super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, contains_call_name, helper_owner_call_candidates,
    module_bindings_enumerated,
};
use crate::domain::{OracleStrength, OwnerKind};

/// Tests that call a pure forwarder of `owner` and assert strongly on that
/// call, as candidates whose calls of the forwarder are read as owner rows.
///
/// Only a direct, same-module, runnable caller test counts. A test with a
/// recognized execution control may never run; a caller in another module is
/// ungraded reach (#12955) unless `forwarder_rows.rs` reads it; a caller reached through further hops or only by
/// an import is not a forwarder of the owner. The strong assertion must call
/// the forwarder itself (`assert parse("x") == 4`): an exact check of some
/// other function in the same test says nothing about the inputs that reach
/// the owner.
pub(super) fn forwarded_caller_candidates<'a>(
    owner: &PythonOwner,
    owners: &'a [PythonOwner],
    all_tests: &'a [PythonTest],
    owner_source: &str,
    focus: &PythonAssertionFocus,
) -> Vec<PythonRelatedCandidate<'a>> {
    // A star import or a dynamic writer may bind the owner's or the forwarder's
    // name again; such a caller lists its tests (#21238) but passes no input.
    if owner.owner_kind != Some(OwnerKind::Function)
        || !owner.class_path.is_empty()
        || !module_bindings_enumerated(owner)
    {
        return Vec::new();
    }
    let mut found: Vec<PythonRelatedCandidate<'a>> =
        helper_owner_call_candidates(owner, owners, all_tests)
            .into_iter()
            .filter(|helper| {
                helper.candidate.relation == PythonRelationKind::HelperOwnerCall
                    && helper.via.is_empty()
                    && !helper.cross_module
                    && !helper.import_time
            })
            .filter_map(|helper| {
                let forwarder = unique_top_level_function(owners, owner, &helper.caller)?;
                (pure_forwarder(forwarder, owner, owner_source)
                    && strong_assertion_calls(helper.candidate.test, &forwarder.name, focus))
                .then_some(PythonRelatedCandidate {
                    test: helper.candidate.test,
                    relation: PythonRelationKind::SyntacticCall,
                    forwarder: Some(PythonForwarder {
                        owner: forwarder,
                        by_import: false,
                    }),
                })
            })
            .collect();
    for candidate in imported_forwarder_candidates(owner, owners, all_tests, focus) {
        if !found
            .iter()
            .any(|known| std::ptr::eq(known.test, candidate.test))
        {
            found.push(candidate);
        }
    }
    found
}

/// Whether `test` may check what `caller` returns: a strong assertion calls
/// it, or no assertion does and another one is strong (`got = show(9)`, then
/// `assert got == "<large>"`).
pub(super) fn may_check_caller(
    test: &PythonTest,
    caller: &str,
    focus: &PythonAssertionFocus,
) -> bool {
    let called = |text: &str| {
        forwarder_call_names(caller, test)
            .iter()
            .any(|name| contains_call_name(text, name))
    };
    strong_assertion_calls(test, caller, focus)
        || (!test
            .assertions
            .iter()
            .any(|assertion| called(&assertion.gate_text))
            && test
                .assertions
                .iter()
                .any(|assertion| assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()))
}

/// The names a test calls `forwarder` by: the bare name and any
/// `from M import forwarder as alias` alias.
pub(super) fn forwarder_call_names(forwarder: &str, test: &PythonTest) -> Vec<String> {
    let mut names = vec![forwarder.to_string()];
    names.extend(
        test.imports
            .iter()
            .filter(|import| import.imported == forwarder && import.alias != forwarder)
            .map(|import| import.alias.clone()),
    );
    names.sort();
    names.dedup();
    names
}

/// The one top-level function named `name` in the owner's file.
fn unique_top_level_function<'o>(
    owners: &'o [PythonOwner],
    owner: &PythonOwner,
    name: &str,
) -> Option<&'o PythonOwner> {
    let mut matches = owners.iter().filter(|candidate| {
        candidate.file == owner.file
            && candidate.owner_kind == Some(OwnerKind::Function)
            && candidate.class_path.is_empty()
            && candidate.qualified_name == candidate.name
            && candidate.name == name
    });
    let found = matches.next()?;
    matches.next().is_none().then_some(found)
}

/// Whether `caller` is `def caller(p1, .., pn): return owner(p1, .., pn)`:
/// undecorated, a one-line header with no `*args`, `**kwargs`, `/`, `*`
/// marker or defaults, a body of that one `return`, and parameters that are
/// the owner's first parameters by name. Its result is then the owner's
/// result for the same arguments, and its arguments bind the owner's
/// parameters as written. Any other shape is not a forwarder.
fn pure_forwarder(caller: &PythonOwner, owner: &PythonOwner, source: &str) -> bool {
    if !caller.decorators.is_empty()
        || caller.file != owner.file
        || caller.parameters.len() > owner.parameters.len()
        || caller.start_line == 0
        || caller.end_line < caller.start_line
    {
        return false;
    }
    let parameters_match =
        caller
            .parameters
            .iter()
            .zip(&owner.parameters)
            .all(|(forwarded, received)| {
                forwarded.default.is_none()
                    && !forwarded.keyword_only
                    && !forwarded.positional_only
                    && forwarded.name == received.name
                    && !received.keyword_only
                    && !received.positional_only
            });
    // An owner parameter the forwarder does not pass takes its default.
    let rest_defaulted = owner.parameters[caller.parameters.len()..]
        .iter()
        .all(|parameter| parameter.default.is_some());
    if !parameters_match || !rest_defaulted {
        return false;
    }
    let lines: Vec<&str> = source
        .lines()
        .skip(caller.start_line - 1)
        .take(caller.end_line - caller.start_line + 1)
        .collect();
    let Some((header, body)) = lines.split_first() else {
        return false;
    };
    let header = header.trim();
    if !header.starts_with("def ")
        || !header.ends_with(':')
        || header.contains('*')
        || header.contains('/')
        || header.contains('#')
    {
        return false;
    }
    let mut statements = body
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let (Some(statement), None) = (statements.next(), statements.next()) else {
        return false;
    };
    let arguments: Vec<&str> = caller
        .parameters
        .iter()
        .map(|parameter| parameter.name.as_str())
        .collect();
    let expected = format!("return{}({})", owner.name, arguments.join(","));
    let written: String = statement.chars().filter(|c| !c.is_whitespace()).collect();
    written == expected
}

/// Whether the test's selected assertion among those that call `caller`
/// (by its name or an import alias) is strong.
fn strong_assertion_calls(test: &PythonTest, caller: &str, focus: &PythonAssertionFocus) -> bool {
    let observing: Vec<_> = test
        .assertions
        .iter()
        .filter(|assertion| {
            forwarder_call_names(caller, test)
                .iter()
                .any(|name| contains_call_name(&assertion.gate_text, name))
        })
        .cloned()
        .collect();
    select_relevant_assertion(&observing, Some(focus))
        .assertion()
        .is_some_and(|assertion| assertion.oracle_strength.rank() >= OracleStrength::Strong.rank())
}
