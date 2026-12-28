#![cfg(not(ripr_lib_test_skip = "output"))]
use super::whole_statement;
use crate::domain::{Finding, SourceCurrentness};
use crate::output::human::tests::sample_finding;
use std::path::PathBuf;

fn lines(first: usize, texts: &[&str]) -> Vec<Finding> {
    texts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let mut finding = sample_finding();
            finding.probe.location.file = PathBuf::from("src/replace.py");
            finding.probe.location.line = first + index;
            finding.probe.before = None;
            finding.probe.after = None;
            finding.probe.expression = format!("    {text}");
            finding
        })
        .collect()
}

fn whole(findings: &[Finding]) -> Option<(usize, usize, String)> {
    let first = findings.first()?;
    whole_statement(first, &first.probe.expression, findings)
}

#[test]
fn an_open_condition_is_completed_from_the_next_lines() {
    let mut findings = lines(
        87,
        &["if (", "isinstance(src, Set)", "and chain", "):", "run()"],
    );
    // Report order is not line order.
    findings.swap(1, 4);
    assert_eq!(
        whole(&findings),
        Some((87, 90, "if ( isinstance(src, Set) and chain ):".to_string()))
    );
}

/// A line with no finding was not analyzed, so the text stops there and says
/// that more follows.
#[test]
fn a_missing_line_ends_the_text_with_an_ellipsis() {
    let findings = lines(87, &["if (", "self.command"]);
    assert_eq!(
        whole(&findings),
        Some((87, 88, "if ( self.command …".to_string()))
    );
}

#[test]
fn other_lines_are_never_joined() {
    assert_eq!(whole(&lines(3, &["if total > limit {", "run()"])), None);
    assert_eq!(whole(&lines(3, &["log(\"(\")", "run()"])), None);
    assert_eq!(whole(&lines(3, &["log('(')", "run()"])), None);
    assert_eq!(whole(&lines(3, &["if ("])), None);

    let mut other_file = lines(3, &["if (", "ready"]);
    other_file[1].probe.location.file = PathBuf::from("src/other.py");
    assert_eq!(whole(&other_file), None);

    let mut old_code = lines(3, &["if (", "ready"]);
    old_code[1].source_currentness = SourceCurrentness::BaseDeleted;
    assert_eq!(whole(&old_code), None);
}

/// Each first line is complete, or holds text whose brackets may not count.
#[test]
fn a_line_that_cannot_be_counted_joins_nothing() {
    let joined = |file: &str, texts: &[&str]| {
        let mut findings = lines(3, texts);
        for finding in &mut findings {
            finding.probe.location.file = PathBuf::from(file);
        }
        whole(&findings)
    };
    for (file, first) in [
        ("src/a.py", "a = n > 10  # (see docs"),
        ("src/a.py", "text = max(\"(\"\"\""),
        ("src/a.py", "log(\"\"\"he said \"(\" loudly\"\"\")"),
        ("src/a.py", "log(f\"{d[\"(\"]}\")"),
        ("src/a.ts", "useEffect(() => {"),
        ("src/a.ts", "const b = n > 10; // (see docs"),
        (
            "src/a.ts",
            "const clean = url.replace(/^https?:\\/\\//, \"\");",
        ),
        ("src/a.ts", "s = s.replace(/\\(/g, \"\");"),
        ("src/a.ts", "log(`(${name}"),
        (
            "src/a.rs",
            "fn pick(&self, input: &'a str, n: usize) -> &'a str {",
        ),
        ("src/a.rs", "log("),
        ("src/a.pl", "max($n // 0, 1"),
    ] {
        assert_eq!(joined(file, &[first, "next()"]), None, "{file}: {first}");
    }
    // The same holds for a line further down, and for a line that closes more
    // than the statement opened.
    assert_eq!(joined("src/a.ts", &["if (", "/[(]/.test(name)"]), None);
    assert_eq!(joined("src/a.ts", &["if (", "ready))"]), None);
    // A function passed to an open call holds statements of its own.
    let callback = ["it(", "\"adds\",", "async () => {", "const a = 1;"];
    assert_eq!(joined("src/a.ts", &callback), None);
    assert_eq!(joined("src/a.ts", &["each(", "(a) => { run(a);"]), None);
    assert_eq!(joined("src/a.ts", &["for (let i = 0;", "i < n;"]), None);
    // Python's `//` divides, and a quoted bracket or comment is text.
    assert_eq!(
        joined("src/a.py", &["a = n // max(", "2, \"# (\")"]),
        Some((3, 4, "a = n // max( 2, \"# (\")".to_string()))
    );
    assert_eq!(
        joined("src/a.ts", &["if (", "url === \"http://a\"", ") {"]),
        Some((3, 5, "if ( url === \"http://a\" ) {".to_string()))
    );
}

#[test]
fn two_readings_of_one_line_join_nothing() {
    let mut findings = lines(3, &["if (", "ready and set", "):"]);
    let mut part = findings[1].clone();
    part.probe.expression = "ready".to_string();
    findings.push(part);
    assert_eq!(whole(&findings), None);
}

/// The screen prints the joined text with its range.
#[test]
fn the_changed_behavior_line_shows_the_whole_statement() {
    let findings = lines(3, &["if (", "ready", "):"]);
    let digest = |report: &[Finding]| {
        super::super::render_finding_digest_with_config(
            &findings[0],
            &crate::config::RiprConfig::default(),
            std::path::Path::new("."),
            report,
        )
    };
    let text = digest(&findings);
    assert!(
        text.contains("\n  Changed behavior (lines 3-5): if ( ready ):\n"),
        "{text}"
    );
    let alone = digest(&findings[..1]);
    assert!(alone.contains("\n  Changed behavior: if (\n"), "{alone}");
}
