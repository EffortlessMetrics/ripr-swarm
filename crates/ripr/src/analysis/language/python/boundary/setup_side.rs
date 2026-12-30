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
/// it. The last such channel is a `parametrize` table whose expected-failure
/// rows may run as ordinary cases (#21977).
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
        let spellings = owner_spellings(owner, test);
        let named = test
            .constant_rebinding
            .outside_test_names
            .as_deref()
            .is_none_or(|names| {
                names
                    .iter()
                    .any(|name| spellings.iter().any(|spelling| spelling == name))
            });
        if named {
            return Some(format!(
                "code outside the test functions of {} (module scope, a class body, a setup hook, a fixture or a helper) names `{}`",
                display_path(&test.file),
                owner.name
            ));
        }
    }
    related_candidates
        .iter()
        .find(|candidate| {
            candidate
                .test
                .parametrize
                .as_ref()
                .is_some_and(|table| table.may_have_more)
        })
        .map(|candidate| {
            format!(
                "`--runxfail` may also run the expected-failure rows of `{}` in {}",
                candidate.test.name,
                display_path(&candidate.test.file)
            )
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
