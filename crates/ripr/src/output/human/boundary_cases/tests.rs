use super::super::agent_tests::finding;
use super::{block, comparison, names_its_case};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

fn case(line: &str) -> Option<String> {
    comparison(line).map(|found| found.case())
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
    ] {
        assert_eq!(case(line).as_deref(), Some(expected), "{line}");
    }
}

#[test]
fn a_condition_without_one_plain_boundary_names_none() {
    for line in [
        "a > b && c",
        "a > 0 and b < 1",
        "0 < n < 10",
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
    let text = block(root, &top, &omitted, false).ok_or("no block")?;
    assert!(text.contains(":7 `a == 0`\n"), "{text}");
    assert_eq!(text.matches(":9 `c == 2`\n").count(), 1, "{text}");
    assert!(!text.contains("b == 0"), "{text}");
    assert!(
        text.contains("`>` and `>=` (or `<` and `<=`) swapped on that line"),
        "{text}"
    );
    assert!(block(root, &open(1, "plain()"), &[], false).is_none());

    // One way to settle a finding is enough, and a case the digest already
    // names is not repeated.
    let alone = block(root, &top, &[], true).ok_or("no block")?;
    assert!(alone.contains(":7 `a == 0`\n"), "{alone}");
    assert!(!alone.contains("swapped on that line"), "{alone}");
    let only_above = block(root, &top, &[], false).ok_or("no block")?;
    assert!(
        only_above.contains("  `>` and `>=` swapped on that line"),
        "{only_above}"
    );
    let mut named = open(7, "a > 0");
    named.activation = finding("named", ExposureClass::WeaklyExposed, 7).activation;
    assert!(names_its_case(&named));
    assert!(block(root, &named, &[], false).is_none());
    Ok(())
}

#[test]
fn a_long_list_is_counted() -> Result<(), String> {
    let hidden: Vec<Finding> = (10..18)
        .map(|line| open(line, &format!("x{line} > 0")))
        .collect();
    let omitted: Vec<&Finding> = hidden.iter().collect();
    let text = block(Path::new("."), &open(9, "x9 > 0"), &omitted, true).ok_or("no block")?;
    assert_eq!(text.matches(" == 0`").count(), 5, "{text}");
    assert!(text.contains("  and 4 more\n"), "{text}");
    Ok(())
}
