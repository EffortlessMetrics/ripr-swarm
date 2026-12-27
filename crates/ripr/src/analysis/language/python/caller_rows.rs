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
use super::owner_substitution::body_replaces_owner;
use super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, contains_call_name, cross_module_owner_binding,
    helper_owner_call_candidates, helper_owner_is_unique_top_level_function,
    import_source_module_matches_owner, related_test_relation,
};
use super::static_limits::test_has_mocked_module;
use super::test_activation::activation_control;
use crate::domain::{OracleStrength, OwnerKind};

/// Tests that call a pure forwarder of `owner` and assert strongly on that
/// call, as candidates whose calls of the forwarder are read as owner rows.
///
/// Only a direct, runnable caller test counts. A test with a recognized
/// execution control may never run; a caller reached through further hops or
/// only by an import is not a forwarder of the owner. A caller in another
/// module is ungraded reach (#12955) unless it is a pure forwarder there too
/// ([`cross_module_forwarded`], #21491). The strong assertion must call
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
    if owner.owner_kind != Some(OwnerKind::Function) || !owner.class_path.is_empty() {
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
                    forwarder: Some(forwarder.name.as_str()),
                })
            })
            .collect();
    found.extend(cross_module_forwarded(owner, owners, all_tests, focus));
    found
}

/// The same for a pure forwarder in another project file (#21491): `from
/// .core import fee` and `def run(size): return fee(size)`, where the import
/// is exact and the only binding of the name in that file
/// ([`cross_module_owner_binding`]). Both functions are the one definition of
/// their name in their file. A test whose own body or decorators patch,
/// or store into, a module, or that runs under a fixture or setup hook the
/// substitution pass flags, may run a stand-in, so its call is not read. A
/// stand-in another file installs (an imported helper, a base class's setup)
/// is not seen, as for a forwarder in the owner's file.
fn cross_module_forwarded<'a>(
    owner: &PythonOwner,
    owners: &'a [PythonOwner],
    all_tests: &'a [PythonTest],
    focus: &PythonAssertionFocus,
) -> Vec<PythonRelatedCandidate<'a>> {
    if !helper_owner_is_unique_top_level_function(owner, owners) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for forwarder in owners.iter().filter(|caller| {
        caller.term_facts.forwards_to().is_some_and(|callee| {
            cross_module_owner_binding(caller, owner, owners) == Some(callee)
                && parameters_forwarded(caller, owner)
                && helper_owner_is_unique_top_level_function(caller, owners)
        })
    }) {
        found.extend(
            all_tests
                .iter()
                .filter(|test| {
                    imports_only(test, forwarder)
                        && related_test_relation(test, forwarder)
                            .is_some_and(|relation| relation.uses_oracle())
                        && activation_control(test).is_none()
                        && !test_has_mocked_module(test)
                        && !test.constant_rebinding.fixture_substitution
                        && !body_replaces_owner(test, owner)
                        && !body_replaces_owner(test, forwarder)
                        && strong_assertion_calls(test, &forwarder.name, focus)
                })
                .map(|test| PythonRelatedCandidate {
                    test,
                    relation: PythonRelationKind::SyntacticCall,
                    forwarder: Some(forwarder.name.as_str()),
                }),
        );
    }
    found
}

/// Whether the one thing the test's file and body bind the forwarder's name to
/// is `from <its module> import <forwarder>`: a `def run` or a local `run`
/// beside it is another function.
fn imports_only(test: &PythonTest, forwarder: &PythonOwner) -> bool {
    let mut imports = test
        .imports
        .iter()
        .filter(|import| import.imported == forwarder.name || import.alias == forwarder.name);
    let (Some(import), None) = (imports.next(), imports.next()) else {
        return false;
    };
    import.imported == forwarder.name
        && import_source_module_matches_owner(import, forwarder, &test.file)
        && forwarder_call_names(&forwarder.name, test)
            .iter()
            .all(|name| !test.constant_rebinding.rebinds(name))
}

/// Whether the parameters of `caller` are the owner's first parameters by
/// name, plain and without defaults, and the owner's other parameters have
/// defaults.
fn parameters_forwarded(caller: &PythonOwner, owner: &PythonOwner) -> bool {
    caller.parameters.len() <= owner.parameters.len()
        && caller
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
            })
        // An owner parameter the forwarder does not pass takes its default.
        && owner.parameters[caller.parameters.len()..]
            .iter()
            .all(|parameter| parameter.default.is_some())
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
        || caller.start_line == 0
        || caller.end_line < caller.start_line
    {
        return false;
    }
    if !parameters_forwarded(caller, owner) {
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
