#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;

fn reading(run: Option<ReportedTestRun>) -> AgentReceiptReading {
    let mut reading = AgentReceiptReading::from_value(&serde_json::json!({}));
    reading.reported_test_run = run;
    reading
}

fn run(passed: usize, failed: usize) -> ReportedTestRun {
    ReportedTestRun {
        file: "tests/pricing.rs".to_string(),
        ran: passed + failed,
        passed,
        failed,
        edited_test: None,
    }
}

#[test]
fn the_edited_test_is_credited_only_when_the_run_covered_it() {
    let step = "Run the focused test and keep it only if it passes.";
    let with = |edited_test| ReportedTestRun {
        edited_test,
        ..run(1, 0)
    };
    let next = |run: &ReportedTestRun| {
        next_step_after_reported_run(Some(run), Some("advisory"), Some("improved"), step)
    };
    let covered = with(Some("covered"));
    assert!(next(&covered).starts_with("Keep the focused test"));
    assert_eq!(
        test_run_json(&reading(Some(covered.clone())))["edited_test"],
        "covered"
    );
    let missed = with(Some("not_covered"));
    assert!(next(&missed).starts_with("Run the test you added or edited"));
    assert!(reported_test_run_next_step(&missed).starts_with("None of the reported tests"));
    for unknown in [with(Some("unknown")), with(None)] {
        assert!(next(&unknown).starts_with("Confirm the reported run included"));
    }
    // A failing sibling still names the edited test's missing run.
    let failed_sibling = ReportedTestRun {
        edited_test: Some("not_covered"),
        ..run(0, 1)
    };
    let failed_edited = ReportedTestRun {
        edited_test: Some("covered"),
        ..run(0, 1)
    };
    for (failed, names_missing) in [(&failed_sibling, true), (&failed_edited, false)] {
        let status_step = reported_test_run_next_step(failed);
        let finish_step = next(failed);
        assert!(status_step.starts_with("The reported run has a failing test"));
        assert!(finish_step.starts_with("Make the focused test pass"));
        for text in [&status_step, &finish_step] {
            assert_eq!(text.contains(NOT_COVERED_FAILURE), names_missing, "{text}");
        }
    }
    assert!(
        test_run_json(&reading(Some(with(None))))
            .get("edited_test")
            .is_none()
    );
}

#[test]
fn a_reported_run_replaces_only_the_improved_advisory_run_the_test_step() {
    let step = "Run the focused test and keep it only if it passes.";
    let advisory = Some("advisory");
    let improved = Some("improved");
    let passed = run(1, 0);
    let failed = run(0, 1);
    assert_eq!(
        next_step_after_reported_run(None, advisory, improved, step),
        step
    );
    let kept = next_step_after_reported_run(Some(&passed), advisory, improved, step);
    assert!(
        kept.starts_with("Confirm the reported run included the test you added or edited"),
        "{kept}"
    );
    assert!(!kept.contains("Run the focused test"), "{kept}");
    let fix = next_step_after_reported_run(Some(&failed), advisory, improved, step);
    assert!(fix.starts_with("Make the focused test pass"), "{fix}");
    assert!(fix.contains("do not include it in review"), "{fix}");
    for (status, movement) in [
        (Some("limited"), improved),
        (advisory, Some("unchanged")),
        (None, improved),
    ] {
        assert_eq!(
            next_step_after_reported_run(Some(&passed), status, movement, step),
            step
        );
    }
}

#[test]
fn a_reported_run_is_read_back_with_its_counts_and_a_failure_is_named() {
    let none = reading(None);
    assert!(test_run_line(&none).starts_with("Test run: none recorded. "));
    assert_eq!(test_run_json(&none)["status"], "not_recorded");
    assert_eq!(test_run_json(&none).get("ran"), None);

    let passed = reading(Some(run(2, 0)));
    let line = test_run_line(&passed);
    assert!(
        line.starts_with(
            "Test run: reported by the caller, not run by ripr: 2 test(s) ran in `tests/pricing.rs` (2 passed, 0 failed). "
        ),
        "{line}"
    );
    assert!(line.contains("did not run or observe the tests"), "{line}");
    assert!(!line.contains("failing test"), "{line}");
    let json = test_run_json(&passed);
    assert_eq!(json["status"], "caller_reported");
    assert_eq!(json["file"], "tests/pricing.rs");
    assert_eq!(json["ran"], 2);
    assert_eq!(json["passed"], 2);
    assert_eq!(json["failed"], 0);

    let failed = reading(Some(run(1, 1)));
    let line = test_run_line(&failed);
    assert!(line.contains("(1 passed, 1 failed)"), "{line}");
    assert!(
        line.contains("The reported run has a failing test"),
        "{line}"
    );
    let json = test_run_json(&failed);
    assert_eq!(json["failed"], 1);
    assert_eq!(
        json["next_step"],
        reported_test_run_next_step(&run(1, 1)).as_str()
    );
}
