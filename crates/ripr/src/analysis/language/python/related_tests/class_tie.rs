//! Which tests have a tie to a changed method's class (#22984).
//!
//! A `.process(` call relates a test to every class with a `process` method.
//! When the test's file names neither the owner's class nor its module, the
//! call may run any of them. Such tests keep their relation, but a test with a
//! tie is listed first. When none has one, the finding says so, and names a
//! test file that does.

use super::{
    PythonRelatedCandidate, import_source_module_matches_owner, imports_owner_class,
    imports_owner_module, is_dunder_name, strongest_rank, test_may_reach_owner_class,
};
use crate::analysis::language::python::admission::PYTEST_BUILTIN_FIXTURES;
use crate::analysis::language::python::{PythonImport, PythonOwner, PythonTest, normalized_path};
use crate::domain::OwnerKind;
use std::collections::BTreeMap;
use std::path::Path;

/// The class of a method owner that a test reaches by a call on an instance.
/// A dunder method is run by syntax and has its own relations.
fn called_method_class(owner: &PythonOwner) -> Option<&str> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) || is_dunder_name(&owner.name)
    {
        return None;
    }
    owner
        .qualified_name
        .rsplit_once('.')
        .map(|(class, _)| class)
}

fn top_class(class: &str) -> &str {
    class.split_once('.').map_or(class, |(top, _)| top)
}

/// Whether the import binds the owner's class, from its module or a package
/// that hands it on.
fn imports_class(import: &PythonImport, owner: &PythonOwner, top: &str, test_file: &Path) -> bool {
    imports_owner_class(import, owner, top, test_file)
        || (import.imported == top && import_source_module_matches_owner(import, owner, test_file))
}

/// A fixture of pytest itself. `request` can hand over any fixture.
fn builtin_fixture(name: &str) -> bool {
    name != "request" && PYTEST_BUILTIN_FIXTURES.contains(&name)
}

/// Whether the test's file, or a fixture it uses, names the class or its
/// module. A fixture ripr did not read may build the class, so it counts; a
/// parametrized value or a fixture of pytest itself is not one.
fn test_has_tie(test: &PythonTest, owner: &PythonOwner, class: &str) -> bool {
    let top = top_class(class);
    test.file == owner.file
        // A member of a mixin runs on the class its subclass names.
        || test.collected_from.is_some()
        || test
            .imports
            .iter()
            .any(|import| imports_class(import, owner, top, &test.file))
        || test_may_reach_owner_class(test, owner, class)
        || test.fixtures.iter().any(|name| {
            !test.direct_parametrized.contains(name)
                && !builtin_fixture(name)
                && !test.fixture_defs.iter().any(|def| def.name == *name)
        })
        || test.fixture_defs.iter().any(|def| {
            let mut view = test.clone();
            view.body_text = def.body_text.clone();
            view.imports = def.imports.clone();
            test_may_reach_owner_class(&view, owner, class)
        })
}

/// Among candidates of equal rank, lists the ones with a tie first. The order
/// is kept otherwise.
pub(super) fn list_tied_tests_first(
    candidates: &mut [PythonRelatedCandidate<'_>],
    owner: &PythonOwner,
) {
    let Some(class) = called_method_class(owner) else {
        return;
    };
    let rank = |candidate: &PythonRelatedCandidate<'_>| {
        (candidate.relation.rank(), strongest_rank(candidate.test))
    };
    for equal in candidates.chunk_by_mut(|left, right| rank(left) == rank(right)) {
        if equal.len() > 1 {
            equal.sort_by_cached_key(|candidate| !test_has_tie(candidate.test, owner, class));
        }
    }
}

/// The class, and the test file that imports it if there is one, when no
/// related test has a tie to the class. The file with the most tests is named.
pub(in crate::analysis::language::python) fn class_no_related_test_names<'a>(
    owner: &'a PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
    all_tests: &[PythonTest],
) -> Option<(&'a str, Option<String>)> {
    let class = called_method_class(owner)?;
    if candidates.is_empty()
        || candidates
            .iter()
            .any(|candidate| test_has_tie(candidate.test, owner, class))
    {
        return None;
    }
    let top = top_class(class);
    let mut files: BTreeMap<String, usize> = BTreeMap::new();
    for test in all_tests {
        if test.imports.iter().any(|import| {
            import.imported != "*"
                && (imports_class(import, owner, top, &test.file)
                    || (imports_owner_module(import, owner, &test.file)
                        && test.body_text.contains(&format!(".{top}"))))
        }) {
            *files.entry(normalized_path(&test.file)).or_default() += 1;
        }
    }
    let most = files.values().copied().max();
    let file = files
        .into_iter()
        .find(|(_, count)| Some(*count) == most)
        .map(|(file, _)| file);
    Some((class, file))
}
