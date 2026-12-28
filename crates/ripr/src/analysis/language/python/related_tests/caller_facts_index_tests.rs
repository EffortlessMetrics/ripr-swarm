#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Work-count and parity checks for per-run Python caller facts (#20759).

use super::super::owners_tests::extract_owners;
use super::super::{ExposureClass, StaticLimitKind, classify_change};
use super::caller_facts_index::CROSS_MODULE_CALLER_PROBE_STEPS;
use super::{
    MAX_CROSS_MODULE_CALLERS, PythonCallerFactsIndex, RelatedCandidateMemo, cross_module_callers,
    helper_owner_is_unique_top_level_function,
};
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
