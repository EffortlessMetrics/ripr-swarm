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
