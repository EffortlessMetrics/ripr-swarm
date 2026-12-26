//! Owner calls the boundary rows cannot read because they run outside the
//! related test bodies (#18246).
//!
//! The boundary rule builds its rows from owner calls inside strong related
//! test bodies. The runner also executes code around them: module scope,
//! class bodies, `setUp`/`setup_method` hooks, fixtures and helpers of the
//! test file, and fixtures a `conftest.py` supplies. A call there
//! (`V = check(0)`, `self.v = check(0)`, `@pytest.fixture def v(): return
//! check(0)`) may sit on the changed boundary while a test that never calls
//! the owner reads its value, so the rows alone cannot show that no call
//! reaches it. Such a channel is an unread input: the boundary is not
//! handed out as a repair target, the same as a `*args` row.

use super::super::related_tests::{PythonRelatedCandidate, PythonRelationKind, fixture_owner_call};
use super::super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;

/// A description of the first related test file whose code outside the test
/// functions names the owner, or of a related test that requests a fixture
/// calling it; None when every related file is read and names it nowhere
/// else. A file whose outside-test names could not be read counts as naming
/// it.
pub(super) fn setup_side_owner_channel(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<String> {
    for candidate in related_candidates {
        let test = candidate.test;
        // A test that also calls the owner in its body takes a stronger
        // relation, so its requested fixtures are read directly with the
        // relation rule's own body-rebinding check.
        if candidate.relation == PythonRelationKind::FixtureOwnerCall
            || fixture_owner_call(test, owner)
        {
            return Some(format!(
                "`{}` in {} requests a fixture that calls `{}`",
                test.name,
                display_path(&test.file),
                owner.name
            ));
        }
        if named_outside_tests(owner, test).unwrap_or(true) {
            return Some(format!(
                "code outside the test functions of {} (module scope, a class body, a setup hook, a fixture or a helper) names `{}`",
                display_path(&test.file),
                owner.name
            ));
        }
    }
    None
}

/// Whether the code of the test's file outside its test functions names the
/// owner. `None` when the names could not be read.
pub(super) fn named_outside_tests(owner: &PythonOwner, test: &PythonTest) -> Option<bool> {
    let names = test.constant_rebinding.outside_test_names.as_deref()?;
    let spellings = owner_spellings(owner, test);
    Some(
        names
            .iter()
            .any(|name| spellings.iter().any(|spelling| spelling == name)),
    )
}

/// Whether the test's body uses a name from a module beside the tests
/// (`from tests.helpers import big`), whose code no reader follows. Such a
/// module lies in a folder of the test file that does not also hold the owner.
pub(super) fn uses_a_support_module(owner: &PythonOwner, test: &PythonTest) -> bool {
    let folders = |path: &std::path::Path| -> Vec<String> {
        path.parent()
            .into_iter()
            .flat_map(std::path::Path::components)
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect()
    };
    let owned = folders(&owner.file);
    let beside: Vec<String> = folders(&test.file)
        .into_iter()
        .filter(|folder| !owned.contains(folder))
        .collect();
    test.imports.iter().any(|import| {
        let module = if import.source_module.is_empty() {
            import.imported.as_str()
        } else {
            import.source_module.as_str()
        };
        (test
            .bare_sibling_modules
            .iter()
            .filter(|sibling| **sibling != owner.file)
            .any(|sibling| {
                sibling.file_stem().and_then(|stem| stem.to_str()) == module.split('.').next()
            })
            || module
                .split('.')
                .any(|part| beside.iter().any(|folder| folder == part)))
            && super::super::module_constants::mentions_identifier(&test.body_text, &import.alias)
    })
}

/// A test path as the reason shows it, with `/` on every platform so the
/// text (and the goldens that pin it) does not change with the host.
fn display_path(path: &std::path::Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// The bare names a call to the owner can be spelled with in `test`'s file:
/// its own name, its import aliases and, for a constructor, its class.
fn owner_spellings(owner: &PythonOwner, test: &PythonTest) -> Vec<String> {
    let mut spellings = vec![owner.name.clone()];
    let method = matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    );
    if method {
        if owner.name == "__init__"
            && let Some(class) = owner.class_path.rsplit('.').next()
            && !class.is_empty()
        {
            spellings.push(class.to_string());
        }
    } else {
        spellings.extend(
            test.imports
                .iter()
                .filter(|import| import.imported == owner.name && import.alias != owner.name)
                .map(|import| import.alias.clone()),
        );
    }
    spellings.sort();
    spellings.dedup();
    spellings
}

#[cfg(test)]
mod tests;
