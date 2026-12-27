#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! `#20756`: test files holding a deep chain of braceless `if`s or `else if`s
//! must not make conditional-credit discovery quadratic in depth.

use super::tests_extract::extract_tests;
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
    // 4× depth would be ~16× time if the walker stayed quadratic; 12×
    // leaves room for linear file growth and fixed extract overhead (#20756).
    if large > small.saturating_mul(12) {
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
