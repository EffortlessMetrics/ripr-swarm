#![cfg(not(ripr_lib_test_skip = "output"))]

use super::*;
use crate::domain::SourceLocation;

fn text(places: &[(&str, usize)]) -> String {
    let findings: Vec<Finding> = places
        .iter()
        .map(|(file, line)| {
            let mut finding = crate::output::human::tests::sample_finding();
            finding.probe.location = SourceLocation::new(*file, *line, 1);
            finding
        })
        .collect();
    line(Path::new("."), "gaps", &findings.iter().collect::<Vec<_>>())
}

/// The starlette shape from #21275, plus a second file.
#[test]
fn hidden_lines_are_named_once_per_file_with_runs_joined() {
    assert_eq!(
        text(&[
            ("src/routing.py", 148),
            ("src/routing.py", 147),
            ("src/routing.py", 165),
            ("src/a.py", 7),
            ("src/routing.py", 165),
        ]),
        "+5 more gaps not shown: src/routing.py:147-148,165; src/a.py:7\n"
    );
}

/// Scattered lines past the budget are counted, and the line stays short.
#[test]
fn lines_past_the_budget_are_counted_not_dropped() {
    let places: Vec<(&str, usize)> = (0..900).map(|index| ("src/a.py", index * 2)).collect();
    let text = text(&places);
    assert!(text.len() < LOCATION_BUDGET + 120, "{text}");
    let listed = text
        .split_once("src/a.py:")
        .and_then(|(_, rest)| rest.split_once("; "))
        .map_or(0, |(lines, _)| lines.split(',').count());
    assert!(listed > 0, "{text}");
    assert!(
        text.ends_with(&format!(
            "; {} further lines: `--format human-full` lists all\n",
            900 - listed
        )),
        "{text}"
    );
}
