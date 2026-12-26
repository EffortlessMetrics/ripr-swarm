#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]

use super::{bare_owner_call, change_may_collapse_unproven, changed_part_may_collapse};
use crate::analysis::classify::owner_file_keeps_integer_names;
use crate::analysis::facts::compose_fixture_source_roles;
use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::analysis::test_grip_evidence::PointerReturnChange;
use std::path::{Path, PathBuf};

fn index_for(source: &str) -> RustIndex {
    let path = PathBuf::from("src/lib.rs");
    let facts = crate::analysis::rust_index::summarize_file(path.clone(), source.to_string());
    let mut index = RustIndex::default();
    index.package_names.insert("demo".to_string());
    index.extend_functions(facts.functions.iter().cloned());
    index.insert_file_only(path, facts);
    compose_fixture_source_roles(&mut index, Path::new(""));
    index
}

fn delay_ms_owner(source: &str) -> Result<FunctionSummary, String> {
    index_for(source)
        .functions()
        .iter()
        .find(|function| function.name == "delay_ms")
        .cloned()
        .ok_or_else(|| "delay_ms indexed".to_string())
}

#[test]
fn a_collapsing_step_around_the_changed_part_is_found() {
    for (expression, before) in [
        // The issue's cases.
        (
            "from_usize(current + 2).max(Some(9)).unwrap()",
            "from_usize(current + 1).max(Some(9)).unwrap()",
        ),
        (
            "from_usize(current + 2).min(Some(2)).unwrap()",
            "from_usize(current + 1).min(Some(2)).unwrap()",
        ),
        (
            "from_usize(current.saturating_sub(2)).unwrap()",
            "from_usize(current.saturating_sub(1)).unwrap()",
        ),
        (
            "from_usize(current % 4).unwrap()",
            "from_usize(current % 2).unwrap()",
        ),
        ("current.saturating_sub(2)", "current.saturating_sub(1)"),
        // A function form, a predicate and a length of the changed value.
        (
            "std::cmp::max(lookup(key + 2), 9)",
            "std::cmp::max(lookup(key + 1), 9)",
        ),
        ("lookup(key + 2).is_some()", "lookup(key + 1).is_some()"),
        ("names(count + 2).len()", "names(count + 1).len()"),
        ("lookup(key + 2).clamp(0, 9)", "lookup(key + 1).clamp(0, 9)"),
        // The change removed or added the step itself.
        ("lookup(key)", "lookup(key).min(4)"),
        ("lookup(key).min(4)", "lookup(key)"),
        // Two statements do not parse as one tail: searched whole.
        (
            "let a = lookup(key + 2); a.max(9)",
            "let a = lookup(key + 1); a.max(9)",
        ),
    ] {
        assert!(
            changed_part_may_collapse(expression, before),
            "{expression}"
        );
    }
}

#[test]
fn rebound_integer_name_makes_saturating_collapse_unproven() -> Result<(), String> {
    let source = "#[allow(non_camel_case_types)]\ntype u64 = u8;\n\npub fn delay_ms(n: u64) -> u64 {\n    200u8.saturating_add(n + 1).max(10)\n}\n";
    let index = index_for(source);
    let owner = delay_ms_owner(source)?;
    let before = "    200u8.saturating_add(n).max(10)";
    let after = "    200u8.saturating_add(n + 1).max(10)";
    assert!(changed_part_may_collapse(after, before));
    assert!(change_may_collapse_unproven(
        &owner,
        after,
        Some(before),
        &index
    ));
    let comparison =
        PointerReturnChange::new(&owner, Some(before), after, false).ok_or("comparison builds")?;
    assert!(
        !comparison.folds_both_versions(),
        "rebound spelling must not claim a trustworthy both-versions fold"
    );
    Ok(())
}

#[test]
fn clean_integer_names_still_trust_the_both_versions_comparison() -> Result<(), String> {
    let source = "pub fn delay_ms(n: u32) -> u32 {\n    200u32.saturating_add(n + 1).max(10)\n}\n";
    let index = index_for(source);
    let owner = delay_ms_owner(source)?;
    let before = "    200u32.saturating_add(n).max(10)";
    let after = "    200u32.saturating_add(n + 1).max(10)";
    let comparison =
        PointerReturnChange::new(&owner, Some(before), after, true).ok_or("comparison builds")?;
    assert!(comparison.folds_both_versions());
    assert!(!change_may_collapse_unproven(
        &owner,
        after,
        Some(before),
        &index
    ));
    Ok(())
}

#[test]
fn a_glob_import_beyond_the_parent_refuses_the_both_versions_comparison() -> Result<(), String> {
    let source = "use std::collections::*;\n\npub fn delay_ms(n: u32) -> u32 {\n    200u32.saturating_add(n + 1).max(10)\n}\n";
    let index = index_for(source);
    let owner = delay_ms_owner(source)?;
    let before = "    200u32.saturating_add(n).max(10)";
    let after = "    200u32.saturating_add(n + 1).max(10)";
    assert!(
        !owner_file_keeps_integer_names(&owner, &index),
        "foreign glob import must refuse trusted integer names"
    );
    assert!(changed_part_may_collapse(after, before));
    let integer_names_trusted = owner_file_keeps_integer_names(&owner, &index);
    let comparison = PointerReturnChange::new(&owner, Some(before), after, integer_names_trusted)
        .ok_or("comparison builds")?;
    assert!(!comparison.folds_both_versions());
    assert!(change_may_collapse_unproven(
        &owner,
        after,
        Some(before),
        &index
    ));
    Ok(())
}

#[test]
fn a_change_beside_or_outside_a_collapsing_step_is_not() {
    for (expression, before) in [
        ("lookup(key + 2).unwrap()", "lookup(key + 1).unwrap()"),
        ("current + 2", "current + 1"),
        ("Some(current * 3)", "Some(current * 2)"),
        // #18209: the whole tail is rewritten, so no changed part sits
        // inside a step (rust-verdict-corpus `tokens-long-flag-strip-prefix`
        // and `idiom-out-of-line-test-module`).
        ("2 <= name.len()", "name.len() >= 2"),
        (
            "(hi - lo).abs()",
            "if hi >= lo { hi - lo } else { lo - hi }",
        ),
        // The collapsing call is a sibling operand, not around the change.
        ("current.max(9) + 2", "current.max(9) + 1"),
        (
            "lookup(key.len()) + offset(2)",
            "lookup(key.len()) + offset(1)",
        ),
        // A name that only contains a collapsing one.
        ("maximum(current + 2)", "maximum(current + 1)"),
        ("current.this_min + 2", "current.this_min + 1"),
        // A `%` inside a string is not the operator.
        (
            "label(\"100%\", current + 2)",
            "label(\"100%\", current + 1)",
        ),
    ] {
        assert!(
            !changed_part_may_collapse(expression, before),
            "{expression}"
        );
    }
}

#[test]
fn a_bare_owner_call_is_read_only_when_a_path_alone_precedes_the_name() {
    for (operand, call) in [
        ("delay_ms(0)", Some("delay_ms(0)")),
        (" krate::delay_ms(0) ", Some("delay_ms(0)")),
        (
            "crate::retry::delay_ms(0).unwrap()",
            Some("delay_ms(0).unwrap()"),
        ),
        ("delay_ms (0)", Some("delay_ms (0)")),
        // A receiver, a wrapper, a borrow, a parenthesis or another name.
        ("policy(1).delay_ms(0)", None),
        ("wrap(delay_ms(0))", None),
        ("&delay_ms(0)", None),
        ("(delay_ms(0))", None),
        ("my_delay_ms(0)", None),
        ("other::my_delay_ms(0)", None),
        ("delay_ms", None),
        ("-delay_ms(0)", None),
    ] {
        assert_eq!(bare_owner_call(operand, "delay_ms"), call, "{operand}");
    }
}
