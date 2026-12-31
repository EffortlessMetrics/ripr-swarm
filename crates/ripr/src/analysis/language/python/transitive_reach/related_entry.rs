//! A test that calls a public method on an object it does not build itself
//! (#23565).
//!
//! ```python
//! @pytest.fixture
//! def table():
//!     return Table(3)
//!
//! def test_width(table):
//!     assert table.width() == 4      # `width` runs `self._padding()`
//! ```
//!
//! The related-test graph knows this test for `width`. A change in `_padding`
//! is then behind an entry that a test runs, so ripr cannot tell whether the
//! test would notice it, as with any caller (`caller_reach.rs`). The object may come from a fixture, a helper method or a
//! class attribute; the file that writes it must import the owner's class.

use super::{
    has_named_reach_witness, import_provenanced_class_locals, method_graph,
    method_reaches_owner_from_another_method, owner_class_name, reaches_owner,
    relation_calls_the_owner, same_class_methods,
};
use crate::analysis::language::python::caller_reach::CallerReach;
use crate::analysis::language::python::related_tests::{
    import_source_module_matches_owner, owner_class_locals, related_test_relation,
};
use crate::analysis::language::python::{PythonOwner, PythonTest};

/// The first test, by file and line, that is related to a method of the owner's
/// class whose calls through `self` lead to `owner`. A test that builds the
/// object itself keeps the witness of the bounded route.
pub(in super::super) fn related_entry_reach(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<CallerReach> {
    let class = owner_class_name(owner)?;
    if !method_reaches_owner_from_another_method(owner, owners)
        || has_named_reach_witness(owner, owners, tests)
    {
        return None;
    }
    let methods = same_class_methods(owner, owners);
    let graph = method_graph(&methods);
    let mut entries: Vec<&PythonOwner> = methods
        .iter()
        .copied()
        .filter(|method| {
            method.name != owner.name && reaches_owner(&method.name, &owner.name, &graph)
        })
        .collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    tests
        .iter()
        .filter_map(|test| {
            let entry = entries.iter().find(|entry| {
                test.body_text.contains(&format!(".{}(", entry.name))
                    && related_test_relation(test, entry).is_some_and(relation_calls_the_owner)
            })?;
            (brings_the_class(test, owner, class)
                && super::super::test_activation::never_runs(test).is_none())
            .then_some((test, entry))
        })
        .min_by(|(left, _), (right, _)| {
            (&left.file, left.line, &left.name).cmp(&(&right.file, right.line, &right.name))
        })
        .map(|(test, entry)| CallerReach {
            caller: entry.qualified_name.clone(),
            test_file: test.file.clone(),
        })
}

/// Whether the file of the test, or of a fixture it asks for, imports the class
/// from the owner's module. A method name alone does not say whose it is.
fn brings_the_class(test: &PythonTest, owner: &PythonOwner, class: &str) -> bool {
    !import_provenanced_class_locals(test, owner, class).is_empty()
        || !owner_class_locals(test, owner, class).is_empty()
        || test.fixture_defs.iter().any(|fixture| {
            fixture.imports.iter().any(|import| {
                import.imported == class
                    && import_source_module_matches_owner(import, owner, &fixture.file)
            })
        })
}

#[cfg(test)]
mod tests;
