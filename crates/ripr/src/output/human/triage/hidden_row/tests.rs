#![cfg(not(ripr_lib_test_skip = "output"))]
//! RIPR-SPEC-0122 / #20248: the text of one `Hidden:` row.

use super::super::{
    FindingDrillIn, HumanTriage, HumanTriageState, hidden_rows, render_human_triage,
};
use super::hidden_tail;
use crate::app::CheckDiffProvenance;
use crate::app::test_stub::{StubRoute, StubRouteDecision};
use crate::domain::{
    ConfidenceCap, ExposureClass, Finding, SourceCurrentness, StageState, StaticLimitKind,
    StopReason, SymbolId,
};
use crate::output::human::render;
use crate::output::human::tests::{bounded_output_with_findings, sample_finding};
use std::path::PathBuf;

/// What a row says after its kind, beside `selected` shown in full. A gap row
/// prints it only when it carries a test id (#21212), so these tests read the
/// text itself; `a_row_with_a_test_id_prints_its_reason_and_test_file` reads
/// the screen.
fn row_beside(selected: &Finding, hidden: &Finding) -> String {
    hidden_tail(hidden, Some(selected)).to_string()
}

fn row_of(hidden: Finding) -> String {
    row_beside(&sample_finding(), &hidden)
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
    assert_eq!(
        row,
        "reason: missing strong oracle; test file: tests/other.rs"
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
    assert_eq!(
        row,
        "reason: missing strong oracle; test file: tests/suggested.rs"
    );
}

#[test]
fn gap_row_beside_the_same_suggested_file_adds_nothing() {
    let row = row_beside(
        &suggesting("tests/suggested.rs"),
        &suggesting("tests/suggested.rs"),
    );
    assert_eq!(row, "reason: missing strong oracle");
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
    let selected = suggesting("tests/suggested.rs");
    let rendered = render(&bounded_output_with_findings(vec![selected.clone()]));
    assert!(
        rendered.contains("Related test: tests/sample.rs")
            && rendered.contains("Suggested test file: tests/suggested.rs"),
        "{rendered}"
    );
    let row = row_beside(&selected, &sample_finding());
    assert_eq!(row, "reason: missing strong oracle");
}

#[test]
fn gap_row_beside_the_same_test_adds_nothing() {
    let row = row_of(sample_finding());
    assert_eq!(row, "reason: missing strong oracle");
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
    assert_eq!(row, format!("reason: {whole}"));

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
    assert_eq!(row, format!("reason: {reason}"));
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
        assert_eq!(row, "reason: missing strong oracle");
    }
}

#[test]
fn a_weak_or_no_path_row_with_a_static_limit_takes_no_note() {
    for class in [ExposureClass::WeaklyExposed, ExposureClass::NoStaticPath] {
        let mut finding = elsewhere();
        finding.class = class;
        finding.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
        let row = row_of(finding);
        assert!(row.starts_with("reason: "), "{row}");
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
        assert_eq!(row, "reason: missing strong oracle");
    }
}

#[test]
fn a_row_the_digest_calls_an_analyzer_limit_takes_no_note() {
    let mut finding = elsewhere();
    finding.confidence_basis = vec![ConfidenceCap::BoundaryInputNotEstablished];
    let row = row_of(finding);
    assert_eq!(row, "reason: missing strong oracle");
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
    assert_eq!(row, "reason: missing strong oracle");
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

/// How many rows two findings on different lines take.
fn row_count(first: Finding, mut second: Finding) -> usize {
    second.probe.location.line += 1;
    hidden_rows(&[&first, &second], Some(&sample_finding())).len()
}

#[test]
fn near_duplicates_group_only_when_the_whole_row_text_agrees() {
    assert_eq!(row_count(owned(elsewhere()), owned(elsewhere())), 1);

    // Another test file is another row, and keeps its own note.
    let mut third = sample_finding();
    if let Some(test) = third.related_tests.first_mut() {
        test.file = PathBuf::from("tests/third.rs");
    }
    assert_eq!(row_count(owned(elsewhere()), owned(third)), 2);

    // So is a reason that differs only past the old cut.
    let long = |ending: &str| {
        let mut finding = elsewhere();
        finding.missing = vec![format!("{}{ending}", "the same opening ".repeat(15))];
        finding
    };
    assert_eq!(row_count(owned(long("one")), owned(long("one"))), 1);
    assert_eq!(row_count(owned(long("one")), owned(long("two"))), 2);
}

/// The screen for `selected` and rows that each carry a test id.
fn screen_with_test_ids(selected: &Finding, hidden: &[Finding]) -> String {
    let routes = hidden
        .iter()
        .map(|finding| StubRoute {
            finding_id: finding.id.clone(),
            decision: StubRouteDecision::SeamStub {
                seam_id: format!("seam-{}", finding.id),
                was: None,
            },
        })
        .collect();
    let mut findings = vec![selected.clone()];
    findings.extend(hidden.iter().cloned());
    let drill_in =
        FindingDrillIn::Commands(crate::app::FindingNavigation::legacy().with_stub_routes(routes));
    let mut text = String::new();
    render_human_triage(
        &mut text,
        &HumanTriage {
            state: HumanTriageState::TopGap,
            selected: Some(selected),
            omitted: hidden.iter().collect(),
        },
        &bounded_output_with_findings(findings),
        &crate::config::RiprConfig::default(),
        Some(&drill_in),
        CheckDiffProvenance::CommittedHistory,
    );
    text
}

#[test]
fn a_row_with_a_test_id_prints_its_reason_and_test_file() {
    let reason = "a reason long enough to be written only once in the list";
    let with = |id: &str, test_file: &str, line: usize| {
        let mut finding = sample_finding();
        finding.id = id.to_string();
        finding.missing = vec![reason.to_string()];
        finding.probe.location.line = line;
        if let Some(test) = finding.related_tests.first_mut() {
            test.file = PathBuf::from(test_file);
        }
        finding
    };
    let screen = screen_with_test_ids(
        &sample_finding(),
        &[
            with("one", "tests/other.rs", 40),
            with("two", "tests/third.rs", 41),
        ],
    );
    let first = format!(
        ":40 (weak); kind: predicate; reason: {reason}; test file: tests/other.rs\n      Test id: seam-one\n"
    );
    assert!(screen.contains(&first), "{screen}");
    // The next row does not write the same reason again, and keeps its note.
    assert!(
        screen.contains(
            ":41 (weak); kind: predicate; reason: same as above; test file: tests/third.rs\n      Test id: seam-two\n"
        ),
        "{screen}"
    );
}
