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

use super::super::assertion_selection::PythonAssertionFocus;
use super::super::caller_rows::may_check_caller;
use super::super::constant_arithmetic::{RunOwnersAndTests, names_outside};
use super::super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, fixture_owner_call, helper_owner_call_candidates,
};
use super::super::source_facts::parse_module_result;
use super::super::{PythonOwner, PythonTest};
use crate::domain::{OracleStrength, OwnerKind};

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
        if named_outside_tests(owner, test).unwrap_or(true) {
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

/// How a test may run the owner with inputs no reader sees: through a caller, a
/// setup hook, a fixture, a helper module or the owner's name handed on
/// (#21949). The owner's own calls in related tests, and the tests of
/// `forwarded`, are read as rows and are no other route. A caller, a helper
/// module or a handed-on name counts only in a test with a strong assertion.
pub(in super::super) fn another_route(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    forwarded: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    (owners, all_tests): RunOwnersAndTests<'_>,
) -> Option<String> {
    let strong = |test: &PythonTest| {
        test.assertions
            .iter()
            .any(|assertion| assertion.oracle_strength.rank() >= OracleStrength::Strong.rank())
    };
    if let Some(channel) = setup_side_owner_channel(owner, related_candidates) {
        return Some(channel);
    }
    if let Some(test) = all_tests
        .iter()
        .find(|test| named_outside_tests(owner, test) == Some(true))
    {
        return Some(format!(
            "code outside the test functions of {} names `{}`",
            display_path(&test.file),
            owner.name
        ));
    }
    if let Some(helper) = helper_owner_call_candidates(owner, owners, all_tests)
        .into_iter()
        .find(|helper| {
            helper.candidate.relation != PythonRelationKind::ActivationLimited
                && may_check_caller(helper.candidate.test, &helper.caller, focus)
                && !forwarded
                    .iter()
                    .any(|read| std::ptr::eq(read.test, helper.candidate.test))
        })
    {
        return Some(format!(
            "`{}` in {} reaches `{}` through `{}`",
            helper.candidate.test.name,
            display_path(&helper.candidate.test.file),
            owner.name,
            helper.caller
        ));
    }
    all_tests
        .iter()
        .filter(|test| strong(test))
        .find_map(|test| {
            let way = if uses_a_support_module(owner, test) {
                "uses a helper module that may call"
            } else if passes_the_owner_on(owner, test) {
                "hands on or stores"
            } else {
                return None;
            };
            Some(format!(
                "`{}` in {} {way} `{}`",
                test.name,
                display_path(&test.file),
                owner.name
            ))
        })
}

/// Whether the module of `owner` uses it at import time, as in
/// `short = partial(total, limit=2)` or a dispatch table: a test may then run
/// it with inputs that no call in a test shows.
pub(in super::super) fn used_by_its_module(owner: &PythonOwner, source: &str) -> Option<String> {
    let module = parse_module_result(&owner.file, source).ok()?;
    let names = names_outside(source, &module.module()?.body, |_| true)?;
    names.contains(&owner.name).then(|| {
        format!(
            "module-level code of {} uses `{}`",
            display_path(&owner.file),
            owner.name
        )
    })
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
            .filter(|sibling| {
                sibling
                    .parent()
                    .is_some_and(|folder| !owner.file.starts_with(folder))
            })
            .any(|sibling| {
                sibling.file_stem().and_then(|stem| stem.to_str()) == module.split('.').next()
            })
            || module
                .split('.')
                .any(|part| beside.iter().any(|folder| folder == part)))
            && super::super::module_constants::mentions_identifier(&test.body_text, &import.alias)
    })
}

/// Whether the test's body names the owner without calling it there, as in
/// `run = pick`, `map(pick, sizes)` or `retry(pick)`: a call may follow with
/// an input that no reader places.
pub(super) fn passes_the_owner_on(owner: &PythonOwner, test: &PythonTest) -> bool {
    // An unrelated test may use the same word for something else.
    let module = match owner.file.file_stem().and_then(|stem| stem.to_str()) {
        Some("__init__") => owner.file.parent().and_then(|folder| folder.file_name()),
        _ => owner.file.file_stem(),
    };
    let Some(module) = module.and_then(|module| module.to_str()) else {
        return false;
    };
    let imports_it = test.imports.iter().any(|import| {
        import.imported == owner.name
            || import.source_module.split('.').any(|part| part == module)
            || import.imported.split('.').any(|part| part == module)
    });
    if !imports_it {
        return false;
    }
    // `demo.pick` is the owner; `result.pick` is a field of something else.
    let is_method = matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    );
    let names_the_module = |receiver: &str| {
        test.imports.iter().any(|import| {
            import.alias == receiver && import.imported.rsplit('.').next() == Some(module)
        })
    };
    let code = super::super::route_client::blank_strings_and_comments(&test.body_text);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    owner_spellings(owner, test).iter().any(|spelling| {
        code.match_indices(spelling.as_str()).any(|(at, _)| {
            let before = &code[..at];
            let after = &code[at + spelling.len()..];
            let next = after.trim_start();
            let line = before.rsplit('\n').next().unwrap_or_default().trim_start();
            let own_name = before.strip_suffix('.').is_none_or(|before| {
                let receiver = before
                    .rsplit(|ch: char| !is_word(ch) && ch != '.')
                    .next()
                    .unwrap_or_default();
                is_method || names_the_module(receiver)
            });
            own_name
                && !before.ends_with(is_word)
                && !after.starts_with(is_word)
                // A call is read elsewhere; `pick.__name__` runs nothing.
                && !next.starts_with(['(', '.'])
                // `dict(pick=3)` and `pick = 3` name something else.
                && (!next.starts_with('=') || next.starts_with("=="))
                // An import inside the test.
                && !line.starts_with("from ")
                && !line.starts_with("import ")
        })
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
