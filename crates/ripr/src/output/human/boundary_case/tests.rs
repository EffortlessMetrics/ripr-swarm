use super::super::agent_tests::finding;
use super::{comparisons, line};
use crate::domain::{
    DiscriminatorShape, ExposureClass, Finding, LanguageId, MissingDiscriminatorFact, StageState,
};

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
        ("while kept < limit {", "kept == limit"),
        ("if index < items.len() {", "index == items.len()"),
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
    ] {
        assert_eq!(case(text), None, "{text}");
    }
}

fn open(line: usize, expression: &str) -> Finding {
    let mut open = finding("open", ExposureClass::InfectionUnknown, line);
    open.probe.expression = expression.to_string();
    open.activation.missing_discriminators.clear();
    open.ripr.infect.state = StageState::Unknown;
    open
}

#[test]
fn the_line_names_the_case_and_how_to_tell_that_a_test_has_it() {
    assert_eq!(
        line(&open(7, "self.minor > 0")),
        Some((
            "Case to check",
            "`self.minor == 0`; a test has it if it fails with `>` and `>=` swapped there"
                .to_string()
        ))
    );
    assert_eq!(
        line(&open(7, "at < 0 || at > len")),
        Some((
            "Cases to check",
            "`at == 0` and `at == len`; a test has one if it fails with `>` and `>=` \
             (or `<` and `<=`) swapped there"
                .to_string()
        ))
    );
    assert_eq!(line(&open(7, "plain()")), None);
}

#[test]
fn a_case_already_settled_or_named_prints_no_line() {
    let mut credited = open(8, "b > 0");
    credited.class = ExposureClass::Exposed;
    assert_eq!(line(&credited), None);

    // A related Rust test already passes the boundary input.
    let mut reached = open(8, "b > 0");
    reached.ripr.infect.state = StageState::Yes;
    assert_eq!(line(&reached), None);
    reached.language = Some(LanguageId::Python);
    assert!(line(&reached).is_some());

    let missing = |value: &str| MissingDiscriminatorFact {
        value: value.to_string(),
        reason: "the boundary is never an input".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    };
    let mut named = open(7, "a > 0");
    named.activation.missing_discriminators = vec![missing("limit == 0")];
    assert_eq!(line(&named), None);
    named.probe.expression = "a > 0 || b > 1".to_string();
    named.activation.missing_discriminators = vec![missing("b == 1")];
    assert!(line(&named).is_some_and(|(_, text)| text.starts_with("`a == 0`; ")));
}

#[test]
fn a_changed_loop_over_a_length_prints_no_line() {
    let mut finding = open(4, "index < items.len()");
    finding.probe.before = Some("if index <= items.len() {".to_string());
    assert!(line(&finding).is_some());
    finding.probe.before = Some("    while index <= items.len() {".to_string());
    assert_eq!(line(&finding), None);
}
