#![cfg(not(ripr_lib_test_skip = "output"))]
//! RIPR-SPEC-0122 / #20248: the text of one `Hidden:` row.

use crate::domain::{
    ConfidenceCap, ExposureClass, Finding, SourceCurrentness, StageState, StaticLimitKind,
    StopReason, SymbolId,
};
use crate::output::human::render;
use crate::output::human::tests::{bounded_output_with_findings, sample_finding};
use std::path::PathBuf;

/// The rendered report with `hidden` behind a headline whose related test is
/// `headline_tests` (`tests/sample.rs` unless cleared).
fn report(headline: Finding, mut hidden: Vec<Finding>) -> String {
    for (index, finding) in hidden.iter_mut().enumerate() {
        finding.id = format!("hidden:{index}");
        finding.probe.location.line = 40 + index;
        // The headline is the finding with the higher confidence.
        finding.confidence = 0.1;
    }
    let mut findings = vec![headline];
    findings.append(&mut hidden);
    render(&bounded_output_with_findings(findings))
}

fn rows(rendered: &str) -> Vec<String> {
    rendered
        .lines()
        .filter(|line| {
            line.starts_with("    - ")
                && (line.contains("sample.rs:4") || line.contains("sample.py:4"))
        })
        .map(str::to_string)
        .collect()
}

fn row_of(hidden: Finding) -> String {
    rows(&report(sample_finding(), vec![hidden])).join("\n")
}

/// A weak finding whose test is not the headline's, so a gap row notes it.
fn elsewhere() -> Finding {
    let mut finding = sample_finding();
    if let Some(test) = finding.related_tests.first_mut() {
        test.file = PathBuf::from("tests/other.rs");
    }
    finding
}

#[test]
fn gap_row_keeps_the_producer_reason_and_adds_a_different_test_file() {
    let row = row_of(elsewhere());
    assert!(
        row.ends_with(
            "(weak); kind: predicate; reason: missing strong oracle; test file: tests/other.rs"
        ),
        "{row}"
    );
}

/// The sample finding with a producer-suggested test file, which is not the
/// file of its related test.
fn suggesting(file: &str) -> Finding {
    let mut finding = sample_finding();
    finding.evidence.extend([
        format!("suggested_test_file: {file}"),
        "suggested_test_name: test_boundary".to_string(),
        "suggested_verify_command: cargo test test_boundary".to_string(),
        "suggested_verify_command_confidence: high".to_string(),
    ]);
    finding
}

#[test]
fn gap_row_names_the_suggested_file_over_the_related_test() {
    let row = row_of(suggesting("tests/suggested.rs"));
    assert!(
        row.ends_with("; reason: missing strong oracle; test file: tests/suggested.rs"),
        "{row}"
    );
}

#[test]
fn gap_row_beside_the_same_suggested_file_adds_nothing() {
    let rendered = report(
        suggesting("tests/suggested.rs"),
        vec![suggesting("tests/suggested.rs")],
    );
    let row = rows(&rendered).join("\n");
    assert!(row.ends_with("; reason: missing strong oracle"), "{row}");
}

/// A reason can quote a generated expression of any length. The row keeps the
/// claim and the hedge around it, and stays bounded.
#[test]
fn a_reason_quoting_a_huge_expression_keeps_both_ends() {
    let start = "The changed boundary compares with `";
    let end = "`, so whether these tests would notice it is not established.";
    let row_for = |operand: &str| {
        let mut finding = sample_finding();
        finding.missing = vec![format!("{start}{operand}{end}")];
        row_of(finding)
    };
    let row = row_for(&"é".repeat(9_000));
    let length = 9_000 + start.len() + end.len();
    assert!(row.contains(&format!("reason: {start}éé")), "{row}");
    assert!(row.ends_with(&format!("éé{end}")), "{row}");
    assert!(
        row.contains(&format!("… ({} characters left out) …", length - 800)),
        "{row}"
    );
    assert!(row.chars().count() < 1_000, "{row}");

    let fits = "x".repeat(900 - start.len() - end.len());
    assert!(row_for(&fits).ends_with(&format!("reason: {start}{fits}{end}")));
    assert!(row_for(&format!("{fits}x")).contains("(101 characters left out)"));
}

/// The digest prints its related test beside its suggested file, so a row on
/// that related test repeats nothing.
#[test]
fn gap_row_on_the_selected_related_test_adds_nothing() {
    let rendered = report(suggesting("tests/suggested.rs"), vec![sample_finding()]);
    assert!(
        rendered.contains("Related test: tests/sample.rs")
            && rendered.contains("Suggested test file: tests/suggested.rs"),
        "{rendered}"
    );
    let row = rows(&rendered).join("\n");
    assert!(row.ends_with("; reason: missing strong oracle"), "{row}");
}

#[test]
fn gap_row_beside_the_same_test_adds_nothing() {
    let row = row_of(sample_finding());
    assert!(
        row.ends_with("(weak); kind: predicate; reason: missing strong oracle"),
        "{row}"
    );
}

#[test]
fn a_long_hedged_reason_is_printed_whole_on_one_line() {
    let reason = format!(
        "The changed line {}\nso whether these tests would notice it is not established.",
        "has no comparable boundary, ".repeat(20)
    );
    let mut finding = sample_finding();
    finding.missing = vec![reason.clone()];
    let row = row_of(finding.clone());
    let whole = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(row.ends_with(&format!("; reason: {whole}")), "{row}");

    // With a note, only the reason's final period goes.
    if let Some(test) = finding.related_tests.first_mut() {
        test.file = PathBuf::from("tests/other.rs");
    }
    let row = row_of(finding);
    assert!(
        row.ends_with("is not established; test file: tests/other.rs"),
        "{row}"
    );
}

#[test]
fn a_long_reason_of_an_unknown_row_is_whole_and_takes_no_note() {
    let mut finding = elsewhere();
    finding.class = ExposureClass::StaticUnknown;
    let reason = "unread input ".repeat(20).trim_end().to_string();
    finding.missing = vec![reason.clone()];
    let row = row_of(finding);
    assert!(row.ends_with(&format!("; reason: {reason}")), "{row}");
}

#[test]
fn exposed_unknown_and_base_side_rows_take_no_note() {
    for (class, currentness) in [
        (ExposureClass::Exposed, SourceCurrentness::CandidateCurrent),
        (
            ExposureClass::PropagationUnknown,
            SourceCurrentness::CandidateCurrent,
        ),
        (
            ExposureClass::StaticUnknown,
            SourceCurrentness::CandidateCurrent,
        ),
        (ExposureClass::WeaklyExposed, SourceCurrentness::BaseDeleted),
    ] {
        let mut finding = elsewhere();
        finding.class = class;
        finding.source_currentness = currentness;
        let row = row_of(finding);
        assert!(row.ends_with("; reason: missing strong oracle"), "{row}");
    }
}

#[test]
fn a_weak_or_no_path_row_with_a_static_limit_takes_no_note() {
    for class in [ExposureClass::WeaklyExposed, ExposureClass::NoStaticPath] {
        let mut finding = elsewhere();
        finding.class = class;
        finding.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
        let row = row_of(finding);
        assert!(row.contains("; reason: "), "{row}");
        assert!(!row.contains("test file"), "{row}");
    }
}

#[test]
fn a_no_path_row_with_untraced_reach_takes_no_note() {
    for stop in [
        StopReason::TransitiveReachUnresolved,
        StopReason::MacroReachUnresolved,
    ] {
        let mut finding = elsewhere();
        finding.class = ExposureClass::NoStaticPath;
        finding.stop_reasons = vec![stop];
        let row = row_of(finding);
        assert!(row.ends_with("; reason: missing strong oracle"), "{row}");
    }
}

#[test]
fn a_row_the_digest_calls_an_analyzer_limit_takes_no_note() {
    let mut finding = elsewhere();
    finding.confidence_basis = vec![ConfidenceCap::BoundaryInputNotEstablished];
    let row = row_of(finding);
    assert!(row.ends_with("; reason: missing strong oracle"), "{row}");
}

#[test]
fn a_no_path_row_with_no_nameable_test_takes_no_note() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding
        .evidence
        .push("related_test_observer_missing: tests/sample.rs:22".to_string());
    assert!(finding.headline_related_test().is_none());
    let row = row_of(finding);
    assert!(row.ends_with("; reason: missing strong oracle"), "{row}");
}

#[test]
fn a_note_keeps_the_hedge_on_a_test_reach_ripr_has_not_established() {
    let mut finding = elsewhere();
    finding.class = ExposureClass::NoStaticPath;
    let row = row_of(finding);
    assert!(
        row.ends_with("; test file: tests/other.rs (no call path found)"),
        "{row}"
    );

    let mut finding = elsewhere();
    finding.ripr.reach.state = StageState::Weak;
    let row = row_of(finding);
    assert!(
        row.ends_with("; test file: tests/other.rs (test reach not confirmed)"),
        "{row}"
    );
}

/// Rows group by owner. A Rust row that offers a test stub stays alone, so
/// these findings are in a Python file.
fn owned(mut finding: Finding) -> Finding {
    finding.probe.location.file = PathBuf::from("src/sample.py");
    finding.probe.owner = Some(SymbolId("sample::check".to_string()));
    finding
}

#[test]
fn near_duplicates_group_only_when_the_whole_row_text_agrees() {
    let grouped = rows(&report(
        sample_finding(),
        vec![owned(elsewhere()), owned(elsewhere())],
    ));
    assert_eq!(grouped.len(), 1, "{grouped:?}");
    assert!(
        grouped.iter().all(|row| row.contains("2 changed behaviors")
            && row.ends_with("; test file: tests/other.rs")),
        "{grouped:?}"
    );

    // Another test file is another row, and keeps its own note.
    let mut third = sample_finding();
    if let Some(test) = third.related_tests.first_mut() {
        test.file = PathBuf::from("tests/third.rs");
    }
    let apart = rows(&report(
        sample_finding(),
        vec![owned(elsewhere()), owned(third)],
    ));
    assert_eq!(apart.len(), 2, "{apart:?}");

    // So is a reason that differs only past the old cut.
    let long = |ending: &str| {
        let mut finding = elsewhere();
        finding.missing = vec![format!("{}{ending}", "the same opening ".repeat(15))];
        finding
    };
    let apart = rows(&report(
        sample_finding(),
        vec![owned(long("one")), owned(long("two"))],
    ));
    assert_eq!(apart.len(), 2, "{apart:?}");
}

#[test]
fn a_repeated_long_reason_keeps_each_rows_own_note() {
    let reason = "a reason long enough to be written only once in the list";
    let with = |file: &str, line: &str| {
        let mut finding = sample_finding();
        finding.missing = vec![reason.to_string()];
        finding.probe.location.file = PathBuf::from(line);
        if let Some(test) = finding.related_tests.first_mut() {
            test.file = PathBuf::from(file);
        }
        finding
    };
    let rows = rows(&report(
        sample_finding(),
        vec![
            with("tests/other.rs", "src/a_sample.rs"),
            with("tests/third.rs", "src/b_sample.rs"),
        ],
    ));
    assert!(
        rows.iter()
            .any(|row| row.ends_with("; reason: same as above; test file: tests/third.rs")),
        "{rows:?}"
    );
}
