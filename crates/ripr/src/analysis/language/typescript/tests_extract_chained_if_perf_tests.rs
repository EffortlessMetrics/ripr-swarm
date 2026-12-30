#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! `#20756`: test files holding a deep chain of braceless `if`s or `else if`s
//! must not make conditional-credit discovery quadratic in depth.

use super::tests_extract::{detect_conditional_assertion_credit, extract_tests};
use std::path::Path;
use std::time::{Duration, Instant};

const HEADER: &str =
    "import { f } from '../src/m';\nit('b', () => { expect(f(1)).toBe(true); });\n";

fn issue_20756_suffix(shape: &str, depth: usize) -> String {
    match shape {
        "noblk" => format!("{}\ny();\n", "if(x)\n".repeat(depth)),
        "elseif" => format!(
            "function g(x){{ if(x==0){{}}\n{}}}\n",
            "else if(x==1){}\n".repeat(depth)
        ),
        _ => String::new(),
    }
}

fn issue_20756_source(shape: &str, depth: usize) -> String {
    format!("{}{}", HEADER, issue_20756_suffix(shape, depth))
}

fn timed_extract(shape: &str, depth: usize) -> (Duration, usize, usize) {
    let source = issue_20756_source(shape, depth);
    let start = Instant::now();
    let tests = extract_tests(Path::new("tests/m.test.ts"), &source);
    let elapsed = start.elapsed();
    let tests_len = tests.len();
    let assertions = tests.first().map(|test| test.assertions.len()).unwrap_or(0);
    (elapsed, tests_len, assertions)
}

fn assert_near_linear(shape: &str) -> Result<(), String> {
    let (small, tests_small, assertions_small) = timed_extract(shape, 500);
    let (large, tests_large, assertions_large) = timed_extract(shape, 2_000);
    if tests_small != 1 || tests_large != 1 {
        return Err(format!(
            "each depth must still register one test (500 => {tests_small}, 2000 => {tests_large})"
        ));
    }
    if assertions_small != 1 || assertions_large != 1 {
        return Err(format!(
            "the registered test must still expose one assertion (500 => {assertions_small}, 2000 => {assertions_large})"
        ));
    }
    if small.is_zero() {
        return Err("the shallow run must take measurable time".into());
    }
    // 4× depth would be ~16× time if the walker stayed quadratic; 14×
    // leaves room for linear file growth, fixed extract overhead, and timing
    // jitter after unrelated main changes to the extraction path (#20756).
    if large > small.saturating_mul(14) {
        return Err(format!(
            "extract must stay near-linear for shape {shape}: 500-deep={small:?}, 2000-deep={large:?}"
        ));
    }
    Ok(())
}

#[test]
fn chained_braceless_ifs_stay_near_linear_in_depth() -> Result<(), String> {
    assert_near_linear("noblk")
}

#[test]
fn chained_else_ifs_stay_near_linear_in_depth() -> Result<(), String> {
    assert_near_linear("elseif")
}

fn credit_gap_for_issue_20756_tail(tail: &str) -> Option<super::TypeScriptConditionalCreditGap> {
    let source = format!("{}{}", HEADER, tail);
    let tests = extract_tests(Path::new("tests/m.test.ts"), &source);
    if tests.is_empty() {
        return None;
    }
    detect_conditional_assertion_credit(Path::new("tests/m.test.ts"), &source, &tests)
}

/// Assertion in the first `else if` arm must still disclose that arm's
/// condition, not be skipped by chain fast paths (#20756).
#[test]
fn chained_else_if_records_assertion_in_first_arm() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail(
        "if (a) {\n  expect(f(1)).toBe(true);\n} else if (b) {\n} else if (c) {\n}\n",
    )
    .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert_eq!(
        gap.condition.trim(),
        "a",
        "gap must name the condition guarding the credited assertion: {gap:?}"
    );
    Ok(())
}

/// Braceless nested `if`s disclose the outer unevaluated guard first (#20756).
#[test]
fn chained_braceless_if_records_outer_assertion_condition() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail("if (a)\n  if (b)\n    expect(f(1)).toBe(true);\n")
        .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert_eq!(
        gap.condition.trim(),
        "a",
        "gap must name the outer condition: {gap:?}"
    );
    Ok(())
}

/// A constant-truthy inner `if` must not hide the outer guard caveat (#20756).
#[test]
fn chained_braceless_if_records_enabled_before_constant_truthy_inner() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail(
        "if (enabled)\n  if (true)\n    expect(f(1)).toBe(true);\n",
    )
    .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert_eq!(
        gap.condition.trim(),
        "enabled",
        "gap must name the outer live guard: {gap:?}"
    );
    assert!(
        !gap.sites.iter().any(|site| site.withheld),
        "enabled is not an environment withheld site: {gap:?}"
    );
    Ok(())
}

/// An environment outer guard must stay withheld when a braceless inner `if`
/// holds the assertion (#20756).
#[test]
fn chained_braceless_if_records_environment_withheld_on_outer_guard() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail(
        "if (process.env.RUN_SLOW)\n  if (enabled)\n    expect(f(1)).toBe(true);\n",
    )
    .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert!(
        gap.condition.contains("process.env.RUN_SLOW"),
        "gap sample must name the environment guard: {gap:?}"
    );
    let outer = gap
        .sites
        .iter()
        .find(|site| site.condition.contains("process.env.RUN_SLOW"))
        .ok_or_else(|| format!("expected an environment credit site: {gap:?}"))?;
    assert!(
        outer.withheld,
        "environment guard must be marked withheld: {outer:?}"
    );
    assert!(
        !gap.sites
            .iter()
            .any(|site| site.condition.trim() == "enabled" && !site.withheld),
        "inner enabled must not be credited as a non-withheld site: {gap:?}"
    );
    Ok(())
}

/// Assertions in the final `else` of a chain must still produce disclosure
/// (#20756).
#[test]
fn chained_else_if_records_assertion_in_final_else() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail(
        "if (a) {\n} else if (b) {\n} else {\n  expect(f(1)).toBe(true);\n}\n",
    )
    .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert_eq!(
        gap.condition.trim(),
        "a",
        "gap must name the first guard controlling the terminal assertion: {gap:?}"
    );
    Ok(())
}

/// A constant-false empty `else if` before an asserting `else` must not hide the
/// first guard's caveat (#20756).
#[test]
fn chained_else_if_records_first_guard_before_constant_false_link() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail(
        "if (enabled) {\n} else if (false) {\n} else {\n  expect(f(1)).toBe(true);\n}\n",
    )
    .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert_eq!(
        gap.condition.trim(),
        "enabled",
        "gap must name the live first guard: {gap:?}"
    );
    Ok(())
}
