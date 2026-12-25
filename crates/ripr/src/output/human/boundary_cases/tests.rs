use super::super::agent_tests::finding;
use super::super::triage::triage_role_context;
use super::{block, comparisons, is_production};
use crate::config::RiprConfig;
use crate::domain::{DiscriminatorShape, ExposureClass, Finding, MissingDiscriminatorFact};
use std::path::Path;

fn case(line: &str) -> Option<String> {
    let cases: Vec<String> = comparisons(line).iter().map(|found| found.case()).collect();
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
        ("while (a + b) < (c - d) {", "(a + b) == (c - d)"),
        ("return hours >= 24 ? `1d` : `${hours}h`;", "hours == 24"),
        ("const sign = ms < 0 ? '-' : '';", "ms == 0"),
        ("18 <= age", "age == 18"),
        ("return self.cents > 0", "self.cents == 0"),
        (
            "if position < 0 or position > length:",
            "position == 0, position == length",
        ),
        ("if ready && n >= max {", "n == max"),
        ("assert x > -1", "x == -1"),
        ("if x > 3:  # above three", "x == 3"),
        ("if x > 3 { // above three", "x == 3"),
        ("if total // size > 3:", "total // size == 3"),
        ("a > 0 && (b < 1)", "a == 0, b == 1"),
    ] {
        assert_eq!(case(line).as_deref(), Some(expected), "{line}");
    }
}

#[test]
fn a_condition_without_one_plain_boundary_names_none() {
    for line in [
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
    ] {
        assert_eq!(case(line), None, "{line}");
    }
}

fn open(line: usize, expression: &str) -> Finding {
    let mut open = finding("open", ExposureClass::InfectionUnknown, line);
    open.probe.expression = expression.to_string();
    open.activation.missing_discriminators.clear();
    open
}

#[test]
fn the_block_lists_the_top_and_the_hidden_cases_once() -> Result<(), String> {
    let root = Path::new(".");
    let top = open(7, "a > 0");
    let mut credited = open(8, "b > 0");
    credited.class = ExposureClass::Exposed;
    let hidden = [open(9, "c <= 2"), open(9, "c <= 2"), open(3, "plain()")];
    let omitted: Vec<&Finding> = hidden.iter().chain([&credited]).collect();
    let text = block(root, Some(&top), &omitted).ok_or("no block")?;
    assert!(text.contains(":7 `a == 0`\n"), "{text}");
    assert_eq!(text.matches(":9 `c == 2`\n").count(), 1, "{text}");
    assert!(!text.contains("b == 0"), "{text}");
    assert!(
        text.contains("`>` and `>=` (or `<` and `<=`) swapped on that line"),
        "{text}"
    );
    assert!(block(root, Some(&open(1, "plain()")), &[]).is_none());

    // A case the digest already names is not repeated.
    let alone = block(root, Some(&top), &[]).ok_or("no block")?;
    assert!(
        alone.contains("  `>` and `>=` swapped on that line"),
        "{alone}"
    );
    let mut named = open(7, "a > 0");
    let missing = |value: &str| MissingDiscriminatorFact {
        value: value.to_string(),
        reason: "the boundary is never an input".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    };
    named.activation.missing_discriminators = vec![missing("limit == 0")];
    assert!(block(root, Some(&named), &[]).is_none());
    named.probe.expression = "a > 0 || b > 1".to_string();
    named.activation.missing_discriminators = vec![missing("b == 1")];
    let text = block(root, Some(&named), &[]).ok_or("no block")?;
    assert!(
        text.contains("`a == 0`") && !text.contains("`b == 1`"),
        "{text}"
    );
    Ok(())
}

#[test]
fn a_long_list_is_counted() -> Result<(), String> {
    let hidden: Vec<Finding> = (10..18)
        .map(|line| open(line, &format!("x{line} > 0")))
        .collect();
    let omitted: Vec<&Finding> = hidden.iter().collect();
    let text = block(Path::new("."), Some(&open(9, "x9 > 0")), &omitted).ok_or("no block")?;
    assert_eq!(text.matches(" == 0`").count(), 5, "{text}");
    assert!(text.contains("  and 4 more\n"), "{text}");
    Ok(())
}

#[test]
fn the_top_finding_and_the_possible_gaps_come_first() -> Result<(), String> {
    let unjudged = open(3, "a > 0");
    let mut gap = open(20, "b > 0");
    gap.class = ExposureClass::NoStaticPath;
    let top = open(9, "c > 0");
    let text = block(Path::new("."), Some(&top), &[&unjudged, &gap]).ok_or("no block")?;
    let order: Vec<Option<usize>> = ["`c == 0`", "`b == 0`", "`a == 0`"]
        .iter()
        .map(|case| text.find(case))
        .collect();
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{text}"
    );
    Ok(())
}

#[test]
fn changed_rust_tests_are_left_out_and_other_languages_are_not() {
    let context = triage_role_context(&RiprConfig::default());
    for (file, expected) in [
        ("src/lib.rs", true),
        ("tests/fee.rs", false),
        ("fee.py", true),
        ("web/fee.ts", true),
    ] {
        let mut finding = open(3, "a > 0");
        finding.probe.location.file = file.into();
        assert_eq!(
            is_production(&finding, Path::new("."), &context),
            expected,
            "{file}"
        );
    }
}
