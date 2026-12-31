#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Work-count and parity checks for per-run Python caller facts (#20759).

use super::super::owners_tests::extract_owners;
use super::super::owners_tests::extract_tests;
use super::super::{ExposureClass, StaticLimitKind, classify_change};
use super::caller_facts_index::{
    CROSS_MODULE_CALLER_PROBE_STEPS, CROSS_MODULE_RESOLVE_OWNER_SCANS, INDEX_BUILD_OWNER_TOUCHES,
};
use super::{
    MAX_CROSS_MODULE_CALLERS, PythonCallerFactsIndex, RelatedCandidateMemo, cross_module_callers,
    helper_caller_chain_cut, helper_owner_is_unique_top_level_function, owner_key,
};
use crate::domain::OwnerKind;
use std::path::Path;

fn linear_chain_source(function_count: usize) -> String {
    let mut source = String::from("def f0(x):\n    return x > 0\n\n");
    for index in 1..function_count {
        source.push_str(&format!(
            "def f{index}(x):\n    return f{}(x)\n\n",
            index - 1
        ));
    }
    source
}

fn binary_fan_in_source(function_count: usize) -> String {
    let mut source = String::from("def f0(x):\n    return x > 0\n\n");
    for index in 1..function_count {
        let parent = (index - 1) / 2;
        source.push_str(&format!("def f{index}(x):\n    return f{parent}(x)\n\n"));
    }
    source
}

fn exercise_untested_owner_probes(
    source: &str,
    changed_count: usize,
) -> Result<(usize, usize), String> {
    let owners = extract_owners(Path::new("m.py"), source);
    let tests = Vec::new();
    let mut memo = RelatedCandidateMemo::default();
    CROSS_MODULE_CALLER_PROBE_STEPS.with(|counter| counter.set(0));
    super::HELPER_WALK_POSITION_CHECKS.with(|counter| counter.set(0));
    for index in 0..changed_count {
        let owner = owners
            .iter()
            .find(|owner| owner.name == format!("f{index}"))
            .ok_or_else(|| format!("missing owner f{index}"))?;
        let _ = memo.helper_candidates(owner, &owners, &tests);
        let _ = memo.cross_module_over_cap(owner, &owners);
        let _ = memo.caller_chain_cut(owner, &owners);
    }
    let cross_module_steps = CROSS_MODULE_CALLER_PROBE_STEPS.with(std::cell::Cell::get);
    let hop_checks = super::HELPER_WALK_POSITION_CHECKS.with(std::cell::Cell::get);
    Ok((cross_module_steps, hop_checks))
}

#[test]
fn cross_module_index_matches_legacy_scan_on_cap_fixture() -> Result<(), String> {
    const CORE: &str = "def discount(price):\n    return price\n";
    let mut owners = extract_owners(Path::new("wscore/core.py"), CORE);
    for index in 0..=MAX_CROSS_MODULE_CALLERS {
        owners.extend(extract_owners(
            Path::new(&format!("app{index}/app.py")),
            "from wscore.core import discount\n\n\ndef checkout(price):\n    return discount(price)\n",
        ));
    }
    let owner = owners
        .iter()
        .find(|owner| owner.file == Path::new("wscore/core.py"))
        .ok_or("discount owner missing")?;
    let facts = PythonCallerFactsIndex::build(&owners);
    let legacy = cross_module_callers(owner, &owners, None);
    let indexed = cross_module_callers(owner, &owners, Some(&facts));
    assert_eq!(
        legacy.len(),
        indexed.len(),
        "indexed cross-module caller count must match the legacy scan"
    );
    for (left, right) in legacy.iter().zip(indexed.iter()) {
        assert!(
            std::ptr::eq(*left, *right),
            "caller order and identity must match exactly"
        );
    }
    assert!(facts.cross_module_callers_exceed_cap(owner, MAX_CROSS_MODULE_CALLERS));
    assert_eq!(
        facts.cross_module_callers_exceed_cap(owner, MAX_CROSS_MODULE_CALLERS),
        legacy.len() > MAX_CROSS_MODULE_CALLERS
    );
    Ok(())
}

#[test]
fn many_untested_changed_functions_do_not_scale_quadratically_in_workspace_scans()
-> Result<(), String> {
    let changed = 8;
    let (cross_small, hop_small) =
        exercise_untested_owner_probes(&linear_chain_source(256), changed)?;
    let (cross_large, hop_large) =
        exercise_untested_owner_probes(&linear_chain_source(512), changed)?;
    assert_eq!(
        cross_small, 0,
        "same-file edits should not scan cross-module callers"
    );
    assert_eq!(cross_large, 0);
    assert!(hop_small > 0, "caller walk must run");
    assert!(
        hop_large <= hop_small * 3,
        "hop position checks grew {hop_small} -> {hop_large}; expected sub-quadratic scaling"
    );
    Ok(())
}

#[test]
fn binary_fan_in_chain_work_stays_sub_quadratic() -> Result<(), String> {
    let (_cross_small, hop_small) = exercise_untested_owner_probes(&binary_fan_in_source(256), 8)?;
    let (_cross_large, hop_large) = exercise_untested_owner_probes(&binary_fan_in_source(512), 8)?;
    assert!(hop_small > 0);
    assert!(
        hop_large <= hop_small * 3,
        "binary fan-in hop checks {hop_small} -> {hop_large} scaled worse than linearly in total owners"
    );
    Ok(())
}

fn padded_workspace_source(pad_functions: usize) -> String {
    let mut source = String::from("def discount(price):\n    return price\n\n");
    for index in 0..pad_functions {
        source.push_str(&format!("def pad{index}(x):\n    return x + {index}\n\n"));
    }
    source
}

#[test]
fn same_file_alias_callee_is_indexed_for_helper_walk() -> Result<(), String> {
    let source =
        "def helper(x):\n    return x\n\n\ndef wrapper(x):\n    h = helper\n    return h(x)\n";
    let owners = extract_owners(Path::new("m.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_wrapper.py"),
        "from m import wrapper\n\n\ndef test_wrapper():\n    assert wrapper(1) == 1\n",
    );
    let helper = owners
        .iter()
        .find(|owner| owner.name == "helper")
        .ok_or("helper owner missing")?;
    let wrapper = owners
        .iter()
        .find(|owner| owner.name == "wrapper")
        .ok_or("wrapper owner missing")?;
    assert!(
        wrapper.alias_callees.iter().any(|name| name == "helper"),
        "wrapper must call helper only through a local alias"
    );
    assert!(
        !wrapper.module_callees.iter().any(|name| name == "helper"),
        "fixture must not also record a direct helper callee"
    );
    let facts = PythonCallerFactsIndex::build(&owners);
    let callers = facts.same_file_callers(Path::new("m.py"), "helper");
    assert!(
        callers
            .iter()
            .any(|position| owners[*position].name == "wrapper"),
        "alias callees must populate the same-file inverted index"
    );
    let mut memo = RelatedCandidateMemo::default();
    let candidates = memo.helper_candidates(helper, &owners, &tests);
    assert!(
        candidates
            .iter()
            .any(|row| row.candidate.test.name == "test_wrapper"),
        "helper reach through an alias-only wrapper must keep the tested row"
    );
    Ok(())
}

#[test]
fn cloned_recursive_owner_shares_definition_key_with_memo() -> Result<(), String> {
    let source = "def recurse(x):\n    if x < 0:\n        return 0\n    return recurse(x - 1) + 1\n\n\ndef wrapper(x):\n    return recurse(x)\n";
    let owners = extract_owners(Path::new("m.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_wrapper.py"),
        "from m import wrapper\n\n\ndef test_wrapper():\n    assert wrapper(1) == 2\n",
    );
    let recurse = owners
        .iter()
        .find(|owner| owner.name == "recurse")
        .ok_or("recurse owner missing")?;
    let marked = super::super::owner_reentry::marked_if_run_again(recurse, &owners, Some(source))
        .ok_or("recurse must run again in its file")?;
    let facts = PythonCallerFactsIndex::build(&owners);
    assert_eq!(
        facts.owner_position(recurse),
        facts.owner_position(&marked),
        "cloned run-again owners must map through owner_key, not pointer identity"
    );
    let mut memo = RelatedCandidateMemo::default();
    let from_definition = memo.helper_candidates(recurse, &owners, &tests);
    let from_clone = memo.helper_candidates(&marked, &owners, &tests);
    assert_eq!(
        owner_key(recurse),
        owner_key(&marked),
        "memo keys must match for definition and clone"
    );
    assert_eq!(
        from_definition.len(),
        from_clone.len(),
        "helper memo must hit for cloned recursive owners"
    );
    assert!(
        from_clone
            .iter()
            .any(|row| row.candidate.test.name == "test_wrapper"),
        "recursive helper with a tested wrapper must keep reach after clone"
    );
    Ok(())
}

#[test]
fn caller_facts_build_and_resolve_scale_with_workspace_size_not_quadratically() -> Result<(), String>
{
    const PAD_SMALL: usize = 256;
    const PAD_LARGE: usize = 512;
    const WRAPPERS: usize = MAX_CROSS_MODULE_CALLERS + 1;
    let mut owners_small = extract_owners(
        Path::new("wscore/core.py"),
        &padded_workspace_source(PAD_SMALL),
    );
    let mut owners_large = extract_owners(
        Path::new("wscore/core.py"),
        &padded_workspace_source(PAD_LARGE),
    );
    for index in 0..WRAPPERS {
        let module = format!("app{index}/app.py");
        let source = "from wscore.core import discount\n\n\ndef checkout(price):\n    return discount(price)\n";
        owners_small.extend(extract_owners(Path::new(&module), source));
        owners_large.extend(extract_owners(Path::new(&module), source));
    }
    let owner_small = owners_small
        .iter()
        .find(|owner| owner.file == Path::new("wscore/core.py") && owner.name == "discount")
        .ok_or("discount owner missing in small workspace")?;
    let owner_large = owners_large
        .iter()
        .find(|owner| owner.file == Path::new("wscore/core.py") && owner.name == "discount")
        .ok_or("discount owner missing in large workspace")?;

    INDEX_BUILD_OWNER_TOUCHES.with(|counter| counter.set(0));
    let _facts_small = PythonCallerFactsIndex::build(&owners_small);
    let build_small = INDEX_BUILD_OWNER_TOUCHES.with(std::cell::Cell::get);

    INDEX_BUILD_OWNER_TOUCHES.with(|counter| counter.set(0));
    let _facts_large = PythonCallerFactsIndex::build(&owners_large);
    let build_large = INDEX_BUILD_OWNER_TOUCHES.with(std::cell::Cell::get);

    assert!(build_small >= owners_small.len());
    assert!(
        build_large <= build_small * 3,
        "index build touched {build_small} then {build_large} owners; expected roughly linear growth"
    );

    CROSS_MODULE_RESOLVE_OWNER_SCANS.with(|counter| counter.set(0));
    let facts_small = PythonCallerFactsIndex::build(&owners_small);
    let _ = facts_small.cross_module_caller_positions(owner_small);
    let resolve_small = CROSS_MODULE_RESOLVE_OWNER_SCANS.with(std::cell::Cell::get);

    CROSS_MODULE_RESOLVE_OWNER_SCANS.with(|counter| counter.set(0));
    let facts_large = PythonCallerFactsIndex::build(&owners_large);
    let _ = facts_large.cross_module_caller_positions(owner_large);
    let resolve_large = CROSS_MODULE_RESOLVE_OWNER_SCANS.with(std::cell::Cell::get);

    assert!(resolve_small > WRAPPERS);
    assert!(
        resolve_large <= resolve_small * 3,
        "cross-module resolve scanned {resolve_small} then {resolve_large} owners; expected sub-quadratic growth for one callee"
    );
    Ok(())
}

#[test]
fn indexed_caller_chain_enforces_cross_module_cap_at_thirty_three_callers() -> Result<(), String> {
    const CORE: &str = "def discount(price):\n    return price\n";
    let mut at_cap = extract_owners(Path::new("wscore/core.py"), CORE);
    let mut over_cap = extract_owners(Path::new("wscore/core.py"), CORE);
    for index in 0..MAX_CROSS_MODULE_CALLERS {
        let wrapper = "from wscore.core import discount\n\n\ndef checkout(price):\n    return discount(price)\n";
        at_cap.extend(extract_owners(
            Path::new(&format!("app{index}/app.py")),
            wrapper,
        ));
        over_cap.extend(extract_owners(
            Path::new(&format!("app{index}/app.py")),
            wrapper,
        ));
    }
    over_cap.extend(extract_owners(
        Path::new(&format!("app{}/app.py", MAX_CROSS_MODULE_CALLERS)),
        "from wscore.core import discount\n\n\ndef checkout(price):\n    return discount(price)\n",
    ));
    let owner = at_cap
        .iter()
        .find(|owner| owner.file == Path::new("wscore/core.py"))
        .ok_or("discount owner missing")?;
    let facts_at_cap = PythonCallerFactsIndex::build(&at_cap);
    let facts_over_cap = PythonCallerFactsIndex::build(&over_cap);
    assert_eq!(
        facts_at_cap.cross_module_caller_positions(owner).len(),
        MAX_CROSS_MODULE_CALLERS
    );
    assert_eq!(
        facts_over_cap.cross_module_caller_positions(owner).len(),
        MAX_CROSS_MODULE_CALLERS + 1
    );
    assert!(!facts_at_cap.cross_module_callers_exceed_cap(owner, MAX_CROSS_MODULE_CALLERS));
    assert!(facts_over_cap.cross_module_callers_exceed_cap(owner, MAX_CROSS_MODULE_CALLERS));
    assert_eq!(
        helper_caller_chain_cut(owner, &at_cap, Some(&facts_at_cap)),
        helper_caller_chain_cut(owner, &at_cap, None),
        "indexed chain must match legacy at the cross-module cap"
    );
    assert_eq!(
        helper_caller_chain_cut(owner, &over_cap, Some(&facts_over_cap)),
        helper_caller_chain_cut(owner, &over_cap, None),
        "indexed chain must enforce the cross-module cap like the legacy path"
    );
    Ok(())
}

#[test]
fn enclosing_shadow_lookup_matches_legacy_scan_on_fixture() -> Result<(), String> {
    let source = "def f0(x):\n    return x\n\n\ndef outer(x):\n    inner = f0\n    return inner(x)\n\n\ndef shadowed(x, f0):\n    return f0(x)\n";
    let owners = extract_owners(Path::new("m.py"), source);
    let facts = PythonCallerFactsIndex::build(&owners);
    for owner in &owners {
        if owner.owner_kind != Some(OwnerKind::Function) {
            continue;
        }
        for name in ["f0", "inner", "outer"] {
            assert_eq!(
                super::enclosing_function_shadows_bare_name(owner, name, &owners, Some(&facts)),
                super::enclosing_function_shadows_bare_name(owner, name, &owners, None),
                "shadow parity for {} calling {}",
                owner.name,
                name
            );
        }
    }
    Ok(())
}

#[test]
fn below_cap_cross_module_verdict_matches_indexed_facts() -> Result<(), String> {
    let mut owners = extract_owners(Path::new("lib.py"), "def target(v):\n    return v\n");
    owners.extend(extract_owners(
        Path::new("wrap.py"),
        "from lib import target\n\n\ndef wrap(v):\n    return target(v)\n",
    ));
    let tests = super::super::owners_tests::extract_tests(
        Path::new("tests/test_wrap.py"),
        "from wrap import wrap\n\n\ndef test_wrap():\n    assert wrap(1) == 1\n",
    );
    let owner = owners
        .iter()
        .find(|owner| owner.name == "target")
        .ok_or("target owner missing")?;
    assert!(helper_owner_is_unique_top_level_function(owner, &owners));
    let finding = classify_change(Path::new("lib.py"), 2, "    return v + 1", &owners, &tests)
        .ok_or("expected a finding")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MissingImportGraph)
    );
    Ok(())
}

/// A star import is no evidence that a function's name was replaced, so the
/// index answers as the scan of the owners does.
#[test]
fn a_star_import_keeps_a_function_followable() -> Result<(), String> {
    let source = "from tools import *\n\n\ndef helper(x):\n    return x\n\n\ndef wrapper(x):\n    return helper(x)\n";
    let owners = extract_owners(Path::new("m.py"), source);
    let helper = owners
        .iter()
        .find(|owner| owner.name == "helper")
        .ok_or("helper owner missing")?;
    assert!(
        !super::module_bindings_enumerated(helper),
        "the star import must leave the module's bindings open"
    );
    let facts = PythonCallerFactsIndex::build(&owners);
    assert!(helper_owner_is_unique_top_level_function(helper, &owners));
    assert!(facts.is_unique_top_level(helper));
    let tests = extract_tests(
        Path::new("tests/test_m.py"),
        "from m import wrapper\n\n\ndef test_wrapper():\n    assert wrapper(1) == 1\n",
    );
    let mut memo = RelatedCandidateMemo::default();
    assert_eq!(memo.helper_candidates(helper, &owners, &tests).len(), 1);
    Ok(())
}

/// A name defined twice resolves to its first definition, with the index and
/// without it.
#[test]
fn a_function_defined_twice_resolves_to_its_first_definition() -> Result<(), String> {
    let source = "def outer(helper):\n    def inner(x):\n        return helper(x)\n    return inner\n\n\ndef outer(x):\n    return x\n";
    let owners = extract_owners(Path::new("m.py"), source);
    let inner = owners
        .iter()
        .find(|owner| owner.name == "inner")
        .ok_or("inner owner missing")?;
    assert_eq!(
        owners
            .iter()
            .filter(|owner| owner.qualified_name == "outer")
            .count(),
        2
    );
    let facts = PythonCallerFactsIndex::build(&owners);
    let scanned = super::enclosing_function_shadows_bare_name(inner, "helper", &owners, None);
    assert!(scanned, "the first `outer` binds `helper`");
    assert_eq!(
        super::enclosing_function_shadows_bare_name(inner, "helper", &owners, Some(&facts)),
        scanned
    );
    Ok(())
}
