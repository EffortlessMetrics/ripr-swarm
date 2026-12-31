//! Hand-over outside every function body (#23358).
//!
//! `class Policy: on: object = rate`, `Annotated[int, After(rate)]` in a model,
//! `@wraps(rate)` on a function and `TABLE = [rate]` all pass the owner on as a
//! value where no function holds it. A test that names the class, the decorated
//! function or the table, or that reaches a function of that file which uses
//! it, may run the owner. This names the same limitation as a hand-over in a
//! reached function (#18171, #19922), and gives no credit.

use super::cross_module_dispatch_table::{imported_owner_local_names, referrer_invocation_witness};
use super::{
    PythonTransitiveWitness, caller_reach_witness, find_python_transitive_witness,
    import_provenanced_class_locals, value_name_is_the_owner,
};
use crate::analysis::language::python::related_tests::{
    contains_name_reference, module_bindings_enumerated,
};
use crate::analysis::language::python::{PythonOwner, PythonTest};

/// The first holder (by file and name) a test leads to, with that test.
pub(super) fn find_held_value_witness(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<(String, PythonTransitiveWitness)> {
    if !value_name_is_the_owner(owner, owners) {
        return None;
    }
    let mut holders: Vec<(&PythonOwner, &str)> = Vec::new();
    for module in owners
        .iter()
        .filter(|module| !module.class_facts.held_values.is_empty())
    {
        let names = if module.file == owner.file {
            vec![owner.name.clone()]
        } else if may_bind_any_name(module, owners) {
            continue;
        } else {
            imported_owner_local_names(module, owner, owners)
        };
        if names.is_empty() {
            continue;
        }
        holders.extend(
            module
                .class_facts
                .held_values
                .iter()
                .filter(|(_, held)| held.iter().any(|name| names.contains(name)))
                .map(|(holder, _)| (module, holder.as_str())),
        );
    }
    holders.sort_by(|left, right| (&left.0.file, left.1).cmp(&(&right.0.file, right.1)));
    holders.iter().find_map(|(module, holder)| {
        named_in_a_test(module, holder, tests)
            .or_else(|| used_by_a_reached_function(module, holder, owners, tests))
            .map(|witness| ((*holder).to_string(), witness))
    })
}

/// Whether the module holds a star import, which may bind the owner's name or
/// the holder's again (#21238).
fn may_bind_any_name(module: &PythonOwner, owners: &[PythonOwner]) -> bool {
    owners
        .iter()
        .any(|other| other.file == module.file && !module_bindings_enumerated(other))
}

/// A test whose body names the holder it imports from the module.
fn named_in_a_test(
    module: &PythonOwner,
    holder: &str,
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    tests
        .iter()
        .find(|test| {
            import_provenanced_class_locals(test, module, holder)
                .iter()
                .any(|local| contains_name_reference(&test.body_text, local))
        })
        .map(|test| PythonTransitiveWitness {
            test_name: test.name.clone(),
            test_file: test.file.clone(),
            test_line: test.line,
            entry_symbol: holder.to_string(),
            other_test_count: 0,
        })
}

/// A function or method of the module that calls the holder or passes it on,
/// and that a test calls or otherwise reaches. Naming it (`callable(f)`) does
/// not run it.
fn used_by_a_reached_function(
    module: &PythonOwner,
    holder: &str,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    owners
        .iter()
        .filter(|user| {
            user.file == module.file
                && user
                    .module_callees
                    .iter()
                    .chain(&user.value_refs)
                    .any(|name| name == holder)
        })
        .find_map(|user| {
            referrer_invocation_witness(user, tests)
                .or_else(|| caller_reach_witness(user, owners, tests))
                .or_else(|| find_python_transitive_witness(user, owners, tests))
        })
}
