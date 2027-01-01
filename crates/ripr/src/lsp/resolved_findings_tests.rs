#![cfg(not(ripr_lib_test_skip = "lsp"))]

use super::{closing_test_name, resolved_since};
use crate::domain::{
    ExposureClass, Finding, OracleKind, OracleStrength, RelatedTest, RelatedTestRole,
};
use crate::lsp::state::AnalysisSnapshot;
use crate::lsp::tests::{sample_finding, sample_workspace_diagnostics};
use std::path::PathBuf;

fn related(
    name: &str,
    line: usize,
    oracle: &str,
    kind: OracleKind,
    strength: OracleStrength,
) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/pricing.rs"),
        line,
        oracle: Some(oracle.to_string()),
        oracle_kind: kind,
        oracle_strength: strength,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: RelatedTestRole::Contributing,
    }
}

fn snapshot(root: PathBuf, findings: Vec<Finding>) -> Result<AnalysisSnapshot, String> {
    let uri = "file:///workspace/src/pricing.rs"
        .parse()
        .map_err(|err| format!("uri: {err}"))?;
    Ok(sample_workspace_diagnostics(root, uri, Vec::new(), findings).snapshot)
}

fn gap_with_tests(tests: Vec<RelatedTest>) -> Finding {
    let mut gap = sample_finding();
    gap.related_tests = tests;
    gap
}

fn exposed_with_tests(tests: Vec<RelatedTest>) -> Finding {
    let mut exposed = gap_with_tests(tests);
    exposed.class = ExposureClass::Exposed;
    exposed
}

fn named_test(before: &Finding, after: &Finding) -> Result<Option<String>, String> {
    let root = PathBuf::from("/workspace");
    let rows = resolved_since(
        &snapshot(root.clone(), vec![before.clone()])?,
        &snapshot(root, vec![after.clone()])?,
    );
    let [row] = rows.as_slice() else {
        return Err(format!("expected one resolved row, got {}", rows.len()));
    };
    Ok(row.test.clone())
}

fn direct_closing(before: &Finding, after: &Finding) -> Option<String> {
    closing_test_name(before, after)
}

/// Strengthening `old` plus a new weak-oracle test must not name the weak test
/// (#22081 / #21630).
#[test]
fn closing_test_name_ignores_new_weak_oracle_when_old_strengthens() -> Result<(), String> {
    let old = related(
        "old",
        5,
        "assert_eq!(price(10), 90)",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let extra = related(
        "extra",
        11,
        "assert!(price(3) > 0)",
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
    );
    let before = gap_with_tests(vec![RelatedTest {
        oracle: Some("assert_eq!(price(10), 50)".to_string()),
        ..old.clone()
    }]);
    let mut after = exposed_with_tests(vec![old, extra]);
    after.related_tests[0].oracle = Some("assert_eq!(price(10), 90)".to_string());
    assert_eq!(direct_closing(&before, &after), None);
    assert_eq!(named_test(&before, &after)?, None);
    Ok(())
}

/// A new strong exact test is still named.
#[test]
fn closing_test_name_names_new_strong_exact_test() -> Result<(), String> {
    let old = related(
        "old",
        5,
        "assert!(price(1) > 0)",
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
    );
    let boundary = related(
        "pins_boundary",
        11,
        "assert_eq!(price(10), 90)",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let before = gap_with_tests(vec![old]);
    let after = exposed_with_tests(vec![before.related_tests[0].clone(), boundary]);
    assert_eq!(
        direct_closing(&before, &after).as_deref(),
        Some("pins_boundary")
    );
    assert_eq!(
        named_test(&before, &after)?.as_deref(),
        Some("pins_boundary")
    );
    Ok(())
}

/// When several tests were added, only a strong new test is named, not a weak
/// one.
#[test]
fn closing_test_name_picks_strong_new_test_not_weak_peer() -> Result<(), String> {
    let old = related(
        "old",
        5,
        "assert!(total > 0)",
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
    );
    let weak_new = related(
        "extra",
        9,
        "assert!(price(3) > 0)",
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
    );
    let strong_new = related(
        "pins_boundary",
        13,
        "assert_eq!(price(10), 90)",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let before = gap_with_tests(vec![old]);
    let after = exposed_with_tests(vec![before.related_tests[0].clone(), weak_new, strong_new]);
    assert_eq!(
        direct_closing(&before, &after).as_deref(),
        Some("pins_boundary")
    );
    Ok(())
}
