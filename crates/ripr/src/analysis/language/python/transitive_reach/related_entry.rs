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
//! is then behind an entry that a test runs, so "no test references it" is not
//! the whole answer. The object may come from a fixture, a helper method or a
//! class attribute; the file that writes it must import the owner's class.

use super::{
    PythonTransitiveWitness, import_provenanced_class_locals, reaches_owner,
    relation_calls_the_owner,
};
use crate::analysis::language::python::related_tests::{
    import_source_module_matches_owner, owner_class_locals, related_test_relation,
};
use crate::analysis::language::python::{PythonOwner, PythonTest};
use std::collections::HashMap;

/// The first test, by file and line, that is related to one of `methods` whose
/// calls through `self` lead to `owner`.
pub(super) fn related_entry_witness(
    owner: &PythonOwner,
    class: &str,
    methods: &[&PythonOwner],
    graph: &HashMap<&str, Vec<&str>>,
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    let mut entries: Vec<&PythonOwner> = methods
        .iter()
        .copied()
        .filter(|method| {
            method.name != owner.name && reaches_owner(&method.name, &owner.name, graph)
        })
        .collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    let mut found: Vec<(&PythonTest, &str)> = tests
        .iter()
        .filter_map(|test| {
            let entry = entries.iter().find(|entry| {
                test.body_text.contains(&format!(".{}(", entry.name))
                    && related_test_relation(test, entry).is_some_and(relation_calls_the_owner)
            })?;
            (brings_the_class(test, owner, class)
                && super::super::test_activation::never_runs(test).is_none())
            .then_some((test, entry.name.as_str()))
        })
        .collect();
    found.sort_by_key(|(test, _)| (&test.file, test.line, &test.name));
    let (first, entry) = found.first()?;
    Some(PythonTransitiveWitness {
        test_name: first.name.clone(),
        test_file: first.file.clone(),
        test_line: first.line,
        entry_symbol: entry.to_string(),
        other_test_count: found.len() - 1,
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
