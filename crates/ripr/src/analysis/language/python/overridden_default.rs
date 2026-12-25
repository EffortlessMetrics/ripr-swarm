//! A changed default no strong related test reaches (#1289 trap 45, #20448).
//!
//! `def clip(text, width=78)` to `width=80` changes only calls that leave
//! `width` out. When every strong related test passes it, the tests give the
//! same answer before and after the edit.
//!
//! The gate withholds credit, so it must read every way a strong test can
//! run the owner: bare calls, calls through an import alias or a module
//! receiver (`lib.clip(...)`), the same calls in the test-file helpers and
//! fixtures the test uses, and the functions and module values that call the
//! owner without the parameter. A use it cannot read (a `*args` call, the
//! function passed as a value, `getattr`) leaves the credit alone.

use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::no_behavior::{ChangedDefaultParam, analyze_call_args, call_arglists_with_offsets};
use super::related_tests::{PythonRelatedCandidate, cross_module_callers, owner_module_callees};
use super::static_limits::is_simple_python_identifier;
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
    let mut reaching = owner_source.map_or_else(BTreeSet::new, |source| {
        names_reaching_default(changed, owner, owners, source)
    });
    if reaching.contains(owner.name.as_str()) {
        return None;
    }
    // What a function of another file passes on is not read here.
    reaching.extend(
        cross_module_callers(owner, owners)
            .into_iter()
            .map(|caller| caller.name.clone()),
    );
    let reached = strong.iter().any(|candidate| {
        test_texts(candidate.test).any(|text| {
            reaching
                .iter()
                .any(|name| code_mention_count(text, name) > 0)
        })
    });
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
    let quoted = [format!("'{}'", owner.name), format!("\"{}\"", owner.name)];
    let mut called = false;
    for text in test_texts(test) {
        if code_mention_count(text, "getattr") > 0 && quoted.iter().any(|name| text.contains(name))
        {
            return false;
        }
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
            .any(|(name, count)| code_uses(text, name) > *count)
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
fn code_uses(body: &str, name: &str) -> usize {
    let imported: usize = body
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("from ") || line.starts_with("import "))
        .map(|line| code_mention_count(line, name))
        .sum();
    code_mention_count(body, name).saturating_sub(imported)
}

/// The names of the owner's file whose use can run the owner with a changed
/// parameter left out: functions and module values holding such a call, and
/// functions naming one of those. The owner is among them when it calls
/// itself that way.
fn names_reaching_default(
    changed: &[ChangedDefaultParam],
    owner: &PythonOwner,
    owners: &[PythonOwner],
    source: &str,
) -> BTreeSet<String> {
    let lines: Vec<&str> = source.lines().collect();
    let functions: Vec<(&PythonOwner, String)> = owners
        .iter()
        .filter(|function| function.file == owner.file && !function.is_module_owner())
        .map(|function| {
            // Past the `def` line, which names the function without a call.
            let end = function.end_line.min(lines.len());
            let body = &lines[function.start_line.min(end)..end];
            (function, body.join("\n"))
        })
        .collect();
    let mut reaching: BTreeSet<String> = functions
        .iter()
        .filter(|(_, body)| {
            call_arglists_with_offsets(body, &owner.name, false)
                .into_iter()
                .any(|(_, arglist)| !binds_all(arglist, changed))
        })
        .map(|(function, _)| function.name.clone())
        .collect();
    // `HEADER = clip(TEXT)` at module level: the value the default produced.
    for (offset, arglist) in call_arglists_with_offsets(source, &owner.name, false) {
        let line = source[..offset].matches('\n').count();
        let text = lines.get(line).copied().unwrap_or_default();
        if !text.starts_with(char::is_whitespace)
            && !binds_all(arglist, changed)
            && let Some((target, _)) = text.split_once('=')
        {
            let target = target.split(':').next().unwrap_or(target).trim();
            if is_simple_python_identifier(target) {
                reaching.insert(target.to_string());
            }
        }
    }
    loop {
        let more: Vec<String> = functions
            .iter()
            .filter(|(function, body)| {
                !reaching.contains(&function.name)
                    && reaching
                        .iter()
                        .any(|callee| code_mention_count(body, callee) > 0)
            })
            .map(|(function, _)| function.name.clone())
            .collect();
        if more.is_empty() {
            return reaching;
        }
        reaching.extend(more);
    }
}
