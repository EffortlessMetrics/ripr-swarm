//! A changed default no strong related test reaches (#1289 trap 45, #20448).
//!
//! `def clip(text, width=78)` to `width=80` changes only calls that leave
//! `width` out. When every strong related test passes it, the tests give the
//! same answer before and after the edit.
//!
//! The gate withholds credit, so it must read every way a strong test can
//! run the owner: bare calls, calls through an import alias or a module
//! receiver (`lib.clip(...)`), the same calls in the test-file helpers and
//! fixtures the test uses, and the functions, classes and module values that
//! can run the owner without the parameter (`reaching`). A use it cannot read
//! (a `*args` call, the function passed as a value, `getattr`) leaves the
//! credit alone.

mod reaching;

use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::no_behavior::{ChangedDefaultParam, analyze_call_args, call_arglists_with_offsets};
use super::related_tests::{PythonRelatedCandidate, owner_module_callees};
use super::term_activation::code_mention_count;
use super::{PythonOwner, PythonTest};
use crate::domain::OracleStrength;
use std::collections::{BTreeMap, BTreeSet};

/// The names of the changed parameters when every strong related test that
/// calls the owner passes all of them, so the changed default is never used.
/// None when a strong test leaves one out, or reaches the owner in a way this
/// reader cannot follow.
pub(super) fn changed_default_overridden_params(
    changed: &[ChangedDefaultParam],
    owner: &PythonOwner,
    owners: &[PythonOwner],
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<Vec<String>> {
    // The family-selected assertion (#5572), the one the row displays.
    let strong: Vec<&PythonRelatedCandidate<'_>> = related_candidates
        .iter()
        .filter(|candidate| {
            candidate.relation.uses_oracle()
                && select_relevant_assertion(&candidate.test.assertions, Some(focus))
                    .assertion()
                    .is_some_and(|assertion| {
                        assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    })
        })
        .collect();
    if strong.is_empty() {
        return None; // no strong oracle -> the exposed branch is unreachable anyway
    }
    if !strong
        .iter()
        .all(|candidate| every_use_binds(candidate.test, owner, changed))
    {
        return None;
    }
    // Without the source, the uses in the owner's file cannot be read; the
    // workspace pass always hands it in.
    let reaching = match owner_source {
        Some(source) => reaching::names_reaching_default(changed, owner, source)?,
        None => BTreeSet::new(),
    };
    if reaching.contains(owner.name.as_str()) {
        return None;
    }
    let reached = strong
        .iter()
        .any(|candidate| reaching::test_reaches(candidate.test, &reaching, owner, owners));
    (!reached).then(|| changed.iter().map(|param| param.name.clone()).collect())
}

/// The test's own body, then the test-file helpers it calls and the fixtures
/// it requests.
fn test_texts(test: &PythonTest) -> impl Iterator<Item = &str> {
    std::iter::once(test.body_text.as_str())
        .chain(test.replacing_helpers.iter().map(String::as_str))
        .chain(
            test.fixture_defs
                .iter()
                .map(|fixture| fixture.body_text.as_str()),
        )
}

/// Whether the test calls the owner, passes every changed parameter in each
/// call, and names the owner nowhere else.
fn every_use_binds(
    test: &PythonTest,
    owner: &PythonOwner,
    changed: &[ChangedDefaultParam],
) -> bool {
    let mut spellings: BTreeSet<String> = owner_module_callees(test, owner).into_iter().collect();
    spellings.insert(owner.name.clone());
    let mut called = false;
    for text in test_texts(test) {
        let Some(words) = reaching::code_words(text) else {
            return false;
        };
        // The calls read under each last name (`clip` for `lib.clip`).
        let mut calls: BTreeMap<&str, usize> = BTreeMap::new();
        for spelling in &spellings {
            let last_name = spelling.rsplit('.').next().unwrap_or(spelling);
            let count = calls.entry(last_name).or_default();
            for (_, arglist) in call_arglists_with_offsets(text, spelling, false) {
                if !binds_all(arglist, changed) {
                    return false;
                }
                *count += 1;
            }
        }
        if calls
            .iter()
            .any(|(name, count)| code_uses(text, &words, name) > *count)
        {
            return false;
        }
        called |= calls.values().any(|count| *count > 0);
    }
    called
}

fn binds_all(arglist: &str, changed: &[ChangedDefaultParam]) -> bool {
    analyze_call_args(arglist).is_some_and(|shape| changed.iter().all(|param| shape.binds(param)))
}

/// How often the body names `name` as code, its import statements aside.
fn code_uses(body: &str, words: &[(String, usize)], name: &str) -> usize {
    let imported: usize = body
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("from ") || line.starts_with("import "))
        .map(|line| code_mention_count(line, name))
        .sum();
    words
        .iter()
        .filter(|(word, _)| word == name)
        .count()
        .saturating_sub(imported)
}
