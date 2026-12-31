//! Cross-module dispatch-table value-reference witness (#19922).
//!
//! When a test reaches a function in another module that loads a module-level
//! table whose entries call or hold the owner, name the same value-reference
//! limitation as same-file #18171. Fail-closed only.

use super::{PythonTransitiveWitness, caller_reach_witness, find_python_transitive_witness};
use crate::analysis::language::python::related_tests::{
    PythonRelationKind, cross_module_attribute_binding, cross_module_owner_binding,
    module_bindings_enumerated, related_test_relation,
};
use crate::analysis::language::python::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;

fn top_level_function(candidate: &PythonOwner) -> bool {
    candidate.owner_kind == Some(OwnerKind::Function)
        && candidate.class_path.is_empty()
        && candidate.qualified_name == candidate.name
}

pub(super) fn imported_owner_local_names(
    caller: &PythonOwner,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> Vec<String> {
    let mut locals = Vec::new();
    if let Some(local) = cross_module_owner_binding(caller, owner, owners) {
        locals.push(local.to_string());
    }
    if let Some(spelled) = cross_module_attribute_binding(caller, owner, owners) {
        locals.push(spelled);
    }
    locals
}

fn referrer_holds_owner_as_value(
    referrer: &PythonOwner,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    let bindings = imported_owner_local_names(referrer, owner, owners);
    if bindings.is_empty() {
        return false;
    }
    bindings
        .iter()
        .any(|local| referrer.value_refs.iter().any(|held| held == local))
}

pub(super) fn referrer_invocation_witness(
    referrer: &PythonOwner,
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    tests
        .iter()
        .find(|test| {
            related_test_relation(test, referrer).is_some_and(|kind| {
                !matches!(
                    kind,
                    PythonRelationKind::SameStem
                        | PythonRelationKind::TestNameSimilarity
                        | PythonRelationKind::FixtureName
                )
            })
        })
        .map(|test| PythonTransitiveWitness {
            test_name: test.name.clone(),
            test_file: test.file.clone(),
            test_line: test.line,
            entry_symbol: referrer.qualified_name.clone(),
            other_test_count: 0,
        })
}

/// A reached function in another module that holds the owner as a value through
/// a dispatch table (or partial/callback), with the witness for that reach.
pub(super) fn find_cross_module_dispatch_table_witness(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<(String, PythonTransitiveWitness)> {
    if !super::value_name_is_the_owner(owner, owners) {
        return None;
    }
    let mut referrers: Vec<&PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.file != owner.file
                && top_level_function(other)
                && module_bindings_enumerated(other)
                && other.qualified_name != owner.qualified_name
                && referrer_holds_owner_as_value(other, owner, owners)
        })
        .collect();
    referrers.sort_by(|left, right| left.qualified_name.cmp(&right.qualified_name));
    for referrer in referrers {
        let witness = referrer_invocation_witness(referrer, tests)
            .or_else(|| caller_reach_witness(referrer, owners, tests))
            .or_else(|| find_python_transitive_witness(referrer, owners, tests));
        if let Some(witness) = witness {
            return Some((referrer.qualified_name.clone(), witness));
        }
    }
    None
}
