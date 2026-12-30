#![cfg(not(ripr_lib_test_skip = "app"))]

use super::*;
use crate::app::CheckInput;
use crate::app::check_workspace;
use crate::config::RiprConfig;
use std::path::{Path, PathBuf};

fn scratch_stub_crate(label: &str, source: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-const-consumer-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = \"{label}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    Ok(root)
}

fn const_diff(old_line: &str, new_line: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-{old_line}\n+{new_line}\n"
    )
}

fn selected_route(root: &Path, diff_text: &str) -> Result<StubRouteDecision, String> {
    let diff_path = root.join("change.patch");
    std::fs::write(&diff_path, diff_text).map_err(|error| error.to_string())?;
    let config = RiprConfig::default();
    let output = check_workspace(CheckInput {
        root: root.to_path_buf(),
        diff_file: Some(diff_path),
        ..Default::default()
    })?;
    let mut index = None;
    let routes = check_stub_routes(root, &config, &output, &mut index);
    let route = routes
        .first()
        .ok_or_else(|| format!("expected one stub route, got {routes:?}"))?;
    Ok(route.decision.clone())
}

fn expect_predicate_with_was(decision: &StubRouteDecision, was: &str) -> Result<(), String> {
    match decision {
        StubRouteDecision::Stub {
            kind, was: named, ..
        } => {
            if *kind != "predicate" {
                return Err(format!("expected predicate stub, got {kind}"));
            }
            let named = named
                .as_deref()
                .ok_or_else(|| format!("expected --was {was:?}, route had none: {decision:?}"))?;
            if named != was {
                return Err(format!("expected was {was:?}, got {named:?}"));
            }
            Ok(())
        }
        other => Err(format!("expected stub route, got {other:?}")),
    }
}

fn expect_return_value(decision: &StubRouteDecision) -> Result<(), String> {
    match decision {
        StubRouteDecision::Stub { kind, .. } if *kind == "return_value" => Ok(()),
        other => Err(format!("expected return_value route, got {other:?}")),
    }
}

#[test]
fn comparison_operand_detection_ignores_arithmetic() {
    assert!(constant_is_direct_comparison_operand(
        "if v >= MAX {",
        "MAX"
    ));
    assert!(constant_is_direct_comparison_operand(
        "return v >= MAX;",
        "MAX"
    ));
    assert!(constant_is_direct_comparison_operand(
        "let hit = v < MAX;",
        "MAX"
    ));
    assert!(constant_is_direct_comparison_operand(
        "if MAX <= v {",
        "MAX"
    ));
    assert!(constant_is_direct_comparison_operand(
        "_ if v >= MAX => 1,",
        "MAX"
    ));
    assert!(constant_is_direct_comparison_operand(
        "return MAX <= v;",
        "MAX"
    ));
    assert!(constant_is_direct_comparison_operand(
        "let hit = MAX <= v;",
        "MAX"
    ));
    assert!(constant_is_direct_comparison_operand(
        "_ if MAX <= v => 1,",
        "MAX"
    ));
    assert!(constant_is_direct_comparison_operand(
        "if v >= MAX && ok {",
        "MAX"
    ));
    assert!(constant_is_direct_comparison_operand(
        "if ok && MAX <= v {",
        "MAX"
    ));
    assert!(!constant_is_direct_comparison_operand("return MAX;", "MAX"));
    assert!(!constant_is_direct_comparison_operand("v + MAX", "MAX"));
    assert!(!constant_is_direct_comparison_operand("MAX + 1", "MAX"));
    assert!(!constant_is_direct_comparison_operand(
        "v + MAX >= 10",
        "MAX"
    ));
    assert!(!constant_is_direct_comparison_operand("v >> MAX", "MAX"));
    assert!(!constant_is_direct_comparison_operand(
        "if v >= MAX - 1 {",
        "MAX"
    ));
    assert!(!constant_is_direct_comparison_operand(
        "if v >= MAX-1 {",
        "MAX"
    ));
    assert!(!constant_is_direct_comparison_operand(
        "return g::<MAX>(v);",
        "MAX"
    ));
    assert!(!constant_is_direct_comparison_operand(
        "if v >= (MAX << 1) {",
        "MAX"
    ));
    assert!(constant_is_direct_comparison_operand("if MAX>(v) {", "MAX"));
    assert!(constant_is_direct_comparison_operand(
        "return MAX>(v);",
        "MAX"
    ));
}

fn holds_ge(v: i64, limit: i64) -> bool {
    v >= limit
}

#[test]
fn literal_input_separates_both_const_revisions_but_max_minus_one_does_not() {
    let old_at_max_minus_one = holds_ge(9, 10);
    let new_at_max_minus_one = holds_ge(10, 11);
    assert_eq!(old_at_max_minus_one, new_at_max_minus_one);
    assert_ne!(holds_ge(10, 10), holds_ge(10, 11));
}

#[test]
fn const_max_predicate_stub_emits_literal_separating_input_with_was() -> Result<(), String> {
    let source =
        "const MAX: i64 = 11;\npub fn f(v: i64) -> i64 {\n    if v >= MAX { 1 } else { 2 }\n}\n";
    let root = scratch_stub_crate("max-stub-input", source)?;
    let config = RiprConfig::default();
    let resolution = resolve_at_location(
        &root,
        &config,
        "src/lib.rs",
        3,
        Some("predicate"),
        &mut None,
        OldCondition::Stated("v >= 10"),
    )
    .map_err(|error| format!("{error:?}"))?;
    let stub = resolution
        .outcome
        .map_err(|refusal| refusal.reason().to_string())?;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        stub.derived_inputs,
        vec!["v = 10".to_string()],
        "the generated stub must name the old literal limit, not MAX - 1 evaluated per revision"
    );
    assert!(
        stub.text.contains("v: i64 = 10"),
        "assignment must use the separating literal, not MAX: {}",
        stub.text
    );
    assert_ne!(holds_ge(10, 10), holds_ge(10, 11));
    assert_eq!(holds_ge(9, 10), holds_ge(10, 11));
    Ok(())
}

#[test]
fn weak_oracle_names_separating_input_from_actual_old_limit_not_neighbor() -> Result<(), String> {
    let source = "const LIMIT: u32 = 11;\npub fn discount(price: u32, qty: u32) -> u32 {\n    if qty > LIMIT { price * 10 / 100 } else { 0 }\n}\n";
    let root = scratch_stub_crate("weakactualold", source)?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/weak.rs"),
        "#[test]\nfn weak_at_boundary() {\n    assert!(weakactualold::discount(10, 10) > 0);\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let decision = selected_route(
        &root,
        &const_diff("const LIMIT: u32 = 12;", "const LIMIT: u32 = 11;"),
    )?;
    let _ = std::fs::remove_dir_all(&root);
    match decision {
        StubRouteDecision::WeakOracle { guidance } => {
            assert!(
                guidance.contains("`qty = 12`"),
                "12→11 strict > must use old limit 12 from the diff, not neighbor 10: {guidance}"
            );
            assert!(
                !guidance.contains("`qty = 10`"),
                "must not guess new-1 when the old limit was 12: {guidance}"
            );
            Ok(())
        }
        other => Err(format!("expected weak-oracle route, got {other:?}")),
    }
}

#[test]
fn weak_existing_test_route_stays_weak_oracle_not_stub_command() -> Result<(), String> {
    let source = "const LIMIT: u32 = 11;\npub fn discount(price: u32, qty: u32) -> u32 {\n    if qty > LIMIT { price * 10 / 100 } else { 0 }\n}\n";
    let root = scratch_stub_crate("weakconst", source)?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/weak.rs"),
        "#[test]\nfn weak_at_boundary() {\n    assert!(weakconst::discount(10, 10) > 0);\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let decision = selected_route(
        &root,
        &const_diff("const LIMIT: u32 = 10;", "const LIMIT: u32 = 11;"),
    )?;
    let _ = std::fs::remove_dir_all(&root);
    match decision {
        StubRouteDecision::WeakOracle { guidance } => {
            assert!(guidance.contains("equality boundary"));
            assert!(guidance.contains("weak_at_boundary"));
            assert!(guidance.contains("tests/weak.rs"));
            assert!(
                guidance.contains("`qty = 11`"),
                "strict > limit must name a separating input, not only the boundary value 10: {guidance}"
            );
            Ok(())
        }
        other => Err(format!("expected weak-oracle route, got {other:?}")),
    }
}

#[test]
fn descending_limit_ge_routes_to_predicate_with_separating_input() -> Result<(), String> {
    let source =
        "const MAX: i64 = 10;\npub fn f(v: i64) -> i64 {\n    if v >= MAX { 1 } else { 2 }\n}\n";
    let root = scratch_stub_crate("max-descend", source)?;
    let decision = selected_route(
        &root,
        &const_diff("const MAX: i64 = 11;", "const MAX: i64 = 10;"),
    )?;
    expect_predicate_with_was(&decision, "v >= 11")?;
    let config = RiprConfig::default();
    let resolution = resolve_at_location(
        &root,
        &config,
        "src/lib.rs",
        3,
        Some("predicate"),
        &mut None,
        OldCondition::Stated("v >= 11"),
    )
    .map_err(|error| format!("{error:?}"))?;
    let stub = resolution
        .outcome
        .map_err(|refusal| refusal.reason().to_string())?;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        stub.derived_inputs,
        vec!["v = 10".to_string()],
        "a lowered inclusive limit must suggest the old threshold literal, not the new one that matches both versions"
    );
    assert!(
        stub.text.contains("v: i64 = 10"),
        "stub body must assign the separating literal, not MAX: {}",
        stub.text
    );
    assert_ne!(holds_ge(10, 11), holds_ge(10, 10));
    Ok(())
}

#[test]
fn consumer_kinds_prefer_predicate_on_comparison_lines() {
    assert_eq!(
        consumer_kinds_for_const_use("if v >= MAX {", "MAX"),
        &CONSUMER_KINDS_COMPARISON_LIMIT
    );
    assert_eq!(
        consumer_kinds_for_const_use("return MAX;", "MAX"),
        &CONSUMER_KINDS
    );
    assert_eq!(
        consumer_kinds_for_const_use("if v >= MAX {", "MAX"),
        &["predicate", "error_path", "match_arm", "return_value"]
    );
}

#[test]
fn if_ge_constant_tail_expression_routes_to_predicate_with_was() -> Result<(), String> {
    let source = "const MAX: i64 = 11;\npub fn f(v: i64) -> i64 {\n    if v >= MAX {\n        return 1;\n    }\n    2\n}\n";
    let root = scratch_stub_crate("if-ge-tail", source)?;
    let decision = selected_route(
        &root,
        &const_diff("const MAX: i64 = 10;", "const MAX: i64 = 11;"),
    )?;
    let _ = std::fs::remove_dir_all(&root);
    expect_predicate_with_was(&decision, "v >= 10")
}

#[test]
fn common_comparison_shapes_route_to_predicate_with_was() -> Result<(), String> {
    let diff = const_diff("const MAX: i64 = 10;", "const MAX: i64 = 11;");
    let cases = [
        (
            "lt",
            "const MAX: i64 = 11;\npub fn f(v: i64) -> i64 {\n    if v < MAX {\n        return 1;\n    }\n    2\n}\n",
            "v < 10",
        ),
        (
            "reversed",
            "const MAX: i64 = 11;\npub fn f(v: i64) -> i64 {\n    if MAX <= v {\n        return 1;\n    }\n    2\n}\n",
            "10 <= v",
        ),
        (
            "returned-comparison",
            "const MAX: i64 = 11;\npub fn f(v: i64) -> bool {\n    v >= MAX\n}\n",
            "v >= 10",
        ),
        (
            "let-binding",
            "const MAX: i64 = 11;\npub fn f(v: i64) -> bool {\n    let hit = v >= MAX;\n    hit\n}\n",
            "v >= 10",
        ),
        (
            "if-else-values",
            "const MAX: i64 = 11;\npub fn f(v: i64) -> i64 {\n    if v >= MAX { 1 } else { 2 }\n}\n",
            "v >= 10",
        ),
        (
            "match-guard",
            "const MAX: i64 = 11;\npub fn f(v: i64) -> i64 {\n    match v {\n        _ if v >= MAX => 1,\n        _ => 2,\n    }\n}\n",
            "v >= 10",
        ),
    ];
    for (label, source, was) in cases {
        let root = scratch_stub_crate(label, source)?;
        let decision = selected_route(&root, &diff)?;
        let _ = std::fs::remove_dir_all(&root);
        expect_predicate_with_was(&decision, was).map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}

#[test]
fn weak_off_boundary_input_still_routes_to_predicate_stub() -> Result<(), String> {
    let source =
        "const MAX: i64 = 12;\npub fn f(v: i64) -> i64 {\n    if v >= MAX { 1 } else { 2 }\n}\n";
    let root = scratch_stub_crate("weak-far", source)?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/weak.rs"),
        "#[test]\nfn weak_far() {\n    assert!(weak_far::f(100) >= 0);\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let decision = selected_route(
        &root,
        &const_diff("const MAX: i64 = 10;", "const MAX: i64 = 12;"),
    )?;
    let _ = std::fs::remove_dir_all(&root);
    expect_predicate_with_was(&decision, "v >= 10")
}

#[test]
fn strict_gt_descending_limit_assigns_old_threshold_not_max_plus_one() -> Result<(), String> {
    let source =
        "const MAX: i64 = 10;\npub fn f(v: i64) -> i64 {\n    if v > MAX { 1 } else { 2 }\n}\n";
    let root = scratch_stub_crate("strict-gt-desc", source)?;
    let config = RiprConfig::default();
    let resolution = resolve_at_location(
        &root,
        &config,
        "src/lib.rs",
        3,
        Some("predicate"),
        &mut None,
        OldCondition::Stated("v > 11"),
    )
    .map_err(|error| format!("{error:?}"))?;
    let stub = resolution
        .outcome
        .map_err(|refusal| refusal.reason().to_string())?;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(stub.derived_inputs, vec!["v = 11".to_string()]);
    assert!(
        stub.text.contains("v: i64 = 11"),
        "lowering 11→10 strict > must use old threshold 11 in the stub: {}",
        stub.text
    );
    assert!(!stub.text.contains("MAX + 1"));
    Ok(())
}

#[test]
fn strict_gt_stub_assigns_literal_not_max_plus_one() -> Result<(), String> {
    let source =
        "const MAX: i64 = 11;\npub fn f(v: i64) -> i64 {\n    if v > MAX { 1 } else { 2 }\n}\n";
    let root = scratch_stub_crate("strict-gt", source)?;
    let config = RiprConfig::default();
    let resolution = resolve_at_location(
        &root,
        &config,
        "src/lib.rs",
        3,
        Some("predicate"),
        &mut None,
        OldCondition::Stated("v > 10"),
    )
    .map_err(|error| format!("{error:?}"))?;
    let stub = resolution
        .outcome
        .map_err(|refusal| refusal.reason().to_string())?;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(stub.derived_inputs, vec!["v = 11".to_string()]);
    assert!(
        stub.text.contains("v: i64 = 11"),
        "strict > must write the separating literal 11, not MAX or MAX + 1: {}",
        stub.text
    );
    assert!(!stub.text.contains("MAX + 1"));
    Ok(())
}

#[test]
fn max_gt_paren_operand_routes_to_predicate_with_was() -> Result<(), String> {
    let source =
        "const MAX: i64 = 11;\npub fn f(v: i64) -> i64 {\n    if MAX>(v) { 1 } else { 2 }\n}\n";
    let root = scratch_stub_crate("max-paren", source)?;
    let decision = selected_route(
        &root,
        &const_diff("const MAX: i64 = 10;", "const MAX: i64 = 11;"),
    )?;
    let _ = std::fs::remove_dir_all(&root);
    expect_predicate_with_was(&decision, "10>(v)")
}

#[test]
fn non_comparison_constant_uses_still_route_to_return_value() -> Result<(), String> {
    let diff = const_diff("const MAX: i64 = 10;", "const MAX: i64 = 11;");
    let cases = [
        (
            "return-const",
            "const MAX: i64 = 11;\npub fn f() -> i64 {\n    return MAX;\n}\n",
        ),
        (
            "arithmetic",
            "const MAX: i64 = 11;\npub fn f(v: i64) -> i64 {\n    v + MAX\n}\n",
        ),
    ];
    for (label, source) in cases {
        let root = scratch_stub_crate(label, source)?;
        let decision = selected_route(&root, &diff)?;
        let _ = std::fs::remove_dir_all(&root);
        expect_return_value(&decision).map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}
