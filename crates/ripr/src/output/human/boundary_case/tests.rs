#![cfg(not(ripr_lib_test_skip = "output"))]

use super::super::agent_tests::finding;
use super::{changed_comparison, comparisons, line};
use crate::domain::{
    ExposureClass, Finding, NO_INDEXED_RUST_TESTS_NEXT_STEP, NO_PYTHON_TESTS, NO_TYPESCRIPT_TESTS,
};

fn case(line: &str, python: bool) -> Option<String> {
    let cases: Vec<String> = comparisons(line, python)
        .iter()
        .map(|found| found.case())
        .collect();
    (!cases.is_empty()).then(|| cases.join(", "))
}

#[test]
fn one_plain_comparison_names_its_boundary() {
    for (line, expected) in [
        ("self.major > 0", "self.major == 0"),
        ("if age > max_age + leeway:", "age == max_age + leeway"),
        ("            if age < -leeway:", "age == -leeway"),
        ("    elif len(items) <= limit:", "len(items) == limit"),
        ("} else if seconds >= 10.0 {", "seconds == 10.0"),
        ("if (total >= limit) {", "total == limit"),
        ("while kept < limit {", "kept == limit"),
        ("if index < items.len() {", "index == items.len()"),
        ("while (a + b) < (c - d) {", "(a + b) == (c - d)"),
        ("return hours >= 24 ? `1d` : `${hours}h`;", "hours == 24"),
        ("const sign = ms < 0 ? '-' : '';", "ms == 0"),
        ("18 <= age", "age == 18"),
        ("if (x > 3) return 1", "x == 3"),
        ("if (x > y) { return f(1) }", "x == y"),
        ("if (at < 0 || at > len) throw e", "at == 0, at == len"),
        ("if (a) > b or c < d:", "(a) == b, c == d"),
        ("return self.cents > 0", "self.cents == 0"),
        (
            "if position < 0 or position > length:",
            "position == 0, position == length",
        ),
        ("if ready && n >= max {", "n == max"),
        ("assert x > -1", "x == -1"),
        ("if x > 3 { // above three", "x == 3"),
        ("return n > limit // cap when over", "n == limit"),
        ("if (n / 2 > 3) {", "n / 2 == 3"),
        ("a > 0 && (b < 1)", "a == 0, b == 1"),
    ] {
        assert_eq!(case(line, false).as_deref(), Some(expected), "{line}");
    }
    for (line, expected) in [
        ("if x > 3:  # above three", "x == 3"),
        ("if total // size > 3:", "total // size == 3"),
    ] {
        assert_eq!(case(line, true).as_deref(), Some(expected), "{line}");
    }
}

#[test]
fn a_condition_without_one_plain_boundary_names_none() {
    for text in [
        "0 < n < 10",
        "(n < 1 || n >= max) && ready",
        "name == \"a or b > c\"",
        "not a > b",
        "!(a) > b",
        "name > \"m\"",
        "f(a, b) > 1",
        "a == b",
        "a != b",
        "1 > 2",
        "let v: Vec<u32> = make();",
        "x if a > b else c",
        "let ok = a > b;",
        "fn f(a: u32) -> u32 {",
        "value << 2",
        " > b",
        "while index < items.len() {",
        "while position < len(text):",
        "while (i < rows.length) {",
        "case n > limit:",
        "throw n > limit ? late : early",
        "return typeof a > b",
        "if (new Date(a) > new Date(b)) {",
    ] {
        assert_eq!(case(text, false), None, "{text}");
    }
}

#[test]
fn comments_and_regular_expressions_name_none() {
    for text in [
        "return n // cap when n > limit",
        "a.log(b) // retries < limit",
        "return n /* when n > limit */",
        "return n /* a || n > limit || b */",
        "if (ready /* a > b */) {",
        "if (/a >= b/.test(value)) {",
        "return / > /.test(a);",
        "if (ready || / a || n > b /.test(value)) {",
    ] {
        assert_eq!(case(text, false), None, "{text}");
    }
    for text in ["return n  # cap when n > limit", "if total > limit \\"] {
        assert_eq!(case(text, true), None, "{text}");
    }
}

/// The reviewer's rows on #21488: only the comparison the edit changed counts.
#[test]
fn the_changed_comparison_is_named_and_no_other() {
    let named = |old: &str, new: &str| changed_comparison(old, new, false).map(|one| one.case());
    for (old, new, expected) in [
        ("if (n > limit) {", "  if (n >= limit) {", "n == limit"),
        ("if (n > 100) return 1", "if (n > 200) return 1", "n == 200"),
        (
            "if (at < 0 || at > len) throw e",
            "if (at < 0 || at >= len) throw e",
            "at == len",
        ),
        (
            "if (n > limit) return 1 // was n >= limit",
            "if (n >= limit) return 1 // was n >= limit",
            "n == limit",
        ),
    ] {
        assert_eq!(named(old, new).as_deref(), Some(expected), "{old} -> {new}");
    }
    for (old, new) in [
        // The first comparison changed; the reading finds the second one.
        (
            "if (n >= 100) a = limit > 7 ? 5 : 1;",
            "if (n > 100) a = limit > 7 ? 5 : 1;",
        ),
        // The second comparison changed; the reading finds the first one.
        (
            "if (n > 100) return 1; if (limit >= 7) return 2;",
            "if (n > 100) return 1; if (limit > 7) return 2;",
        ),
        ("if (n > limit) return 2;", "if (n > limit) return 3;"),
        ("if (a > 0 || b > 1) {", "if (a >= 0 || b >= 1) {"),
        ("if (ready) {", "if (n > limit) {"),
        ("return n + 1 // n > limit", "return n // n > limit"),
    ] {
        assert_eq!(named(old, new), None, "{old} -> {new}");
    }
}

/// A finding on the edit from `before` to `expression` whose Next step is `step`.
fn asking(before: &str, expression: &str, step: &str) -> Finding {
    let mut finding = finding("open", ExposureClass::NoStaticPath, 7);
    finding.probe.before = Some(before.to_string());
    finding.probe.expression = expression.to_string();
    finding.recommended_next_step = Some(step.to_string());
    finding
}

#[test]
fn a_project_without_tests_gets_the_case_its_first_test_should_include() {
    for no_tests in [NO_PYTHON_TESTS, NO_TYPESCRIPT_TESTS] {
        let step = format!("{no_tests}, so none calls `fee(`; add a test");
        assert_eq!(
            line(&asking("if age >= max_age:", "if age > max_age:", &step)),
            Some((
                "Case to include",
                "`age == max_age`; there `>` and `>=` can differ".to_string()
            ))
        );
        assert_eq!(line(&asking("LIMIT = 4", "LIMIT = 5", &step)), None);
        let mut added = asking("", "if age > max_age:", &step);
        added.probe.before = None;
        assert_eq!(line(&added), None, "no old line to compare with");
    }
}

/// #21432: with a test in the project ripr cannot tell that the case is missing.
#[test]
fn a_project_that_may_hold_a_test_gets_no_case() {
    for step in [
        "no statically linked test calls `fee(`; check the existing tests",
        "Open the related test, check whether it reaches the changed code",
        NO_INDEXED_RUST_TESTS_NEXT_STEP,
    ] {
        let finding = asking("if age >= max_age:", "if age > max_age:", step);
        assert_eq!(line(&finding), None, "{step}");
    }
    let mut silent = asking("if age >= max_age:", "if age > max_age:", "");
    silent.recommended_next_step = None;
    assert_eq!(line(&silent), None);
}
