//! The test-run axis of an issued repair receipt (#14079): what status says
//! about a focused run. ripr runs no test, so the only run it can report is
//! the one the caller reported and the finished attempt retained.

use super::{test_not_run_json, test_not_run_next_step};
use crate::app::repair_attempt::RepairAttemptManifest;
use crate::app::repair_attempt::retained_run::retained_focused_run;
use crate::output::agent_receipt::{AgentReceiptReading, ReportedTestRun};
use serde_json::Value;

/// The reading of the receipt issued for `manifest`'s attempt. The retained
/// caller-reported run rides the reading of the receipt issued for this same
/// attempt, never another's.
pub(super) fn issued_reading(
    manifest: &RepairAttemptManifest,
    value: &Value,
) -> AgentReceiptReading {
    let mut reading = AgentReceiptReading::from_value(value);
    reading.reported_test_run = retained_focused_run(manifest);
    reading
}

/// The `test_run` object for the receipt issued to `manifest`'s attempt, for
/// a transport that projects one attempt (#16251). It is the object `ripr agent
/// status --attempt` emits, built from the same retained record, and is `None`
/// when the receipt does not record that ripr ran no test.
pub(crate) fn issued_test_run_json(
    manifest: &RepairAttemptManifest,
    value: &Value,
) -> Option<Value> {
    let reading = issued_reading(manifest, value);
    reading.test_not_run().then(|| test_run_json(&reading))
}

/// What a failing run adds when none of its tests is the edited one (#16311).
const NOT_COVERED_FAILURE: &str = "The reported run also did not include the test this attempt's edit added or changed, so that test has no reported run.";

/// The counts of a caller-reported run, in the words the finish printed.
pub(crate) fn reported_test_run_counts(run: &ReportedTestRun) -> String {
    format!(
        "{} test(s) ran in `{}` ({} passed, {} failed)",
        run.ran, run.file, run.passed, run.failed
    )
}

/// What a caller-reported run leaves to do. A reported failure is named:
/// static movement `improved` never turns a failing test into a pass.
pub(crate) fn reported_test_run_next_step(run: &ReportedTestRun) -> String {
    const BOUND: &str = "ripr checked that the result is bound to this attempt, its HEAD and the test file; it did not run or observe the tests, and the receipt's static movement is separate evidence.";
    if run.failed > 0 {
        let failing = "The reported run has a failing test: make the focused test pass before keeping it. Static movement `improved` does not establish a passing test.";
        // #16311: a failing sibling must not hide that the edited test has
        // no reported run.
        match run.edited_test {
            Some("not_covered") => format!("{failing} {NOT_COVERED_FAILURE}"),
            _ => failing.to_string(),
        }
    } else {
        // #16311: say whether the run included a test the edit added or
        // changed, when ripr could tell.
        match run.edited_test {
            Some("covered") => {
                format!("The run included a test this attempt's edit added or changed. {BOUND}")
            }
            Some("not_covered") => format!(
                "None of the reported tests is one this attempt's edit added or changed, so the edited test has no reported run. {BOUND}"
            ),
            _ => BOUND.to_string(),
        }
    }
}

/// The finish's next step once the caller reported a focused run (#16263).
///
/// An `advisory` receipt whose static movement is `improved` asks the caller
/// to run the focused test; that guidance is the receipt's static-only
/// default and stays in its digest-bound bytes. When the finish recorded a
/// run, the summary names what is left instead. A pass credits the added or
/// edited test only when the finish saw it among the ran tests (#16311);
/// otherwise it names the missing run or asks the caller to confirm it.
/// A failure means the patch must change, and a changed patch leaves this
/// receipt stale. Any other receipt keeps its own step: only it decides
/// whether it is review evidence.
pub(crate) fn next_step_after_reported_run(
    run: Option<&ReportedTestRun>,
    receipt_status: Option<&str>,
    movement: Option<&str>,
    receipt_step: &str,
) -> String {
    match run {
        Some(run) if receipt_status == Some("advisory") && movement == Some("improved") => {
            if run.failed > 0 {
                let fix = "Make the focused test pass before keeping it; ripr did not run it. A fix that edits the patch leaves this receipt stale, so do not include it in review; re-check the gap with `ripr check` after the fix.";
                match run.edited_test {
                    Some("not_covered") => format!("{fix} {NOT_COVERED_FAILURE}"),
                    _ => fix.to_string(),
                }
            } else {
                // #16311: credit the edited test only when the finish saw it
                // among the ran tests.
                match run.edited_test {
                    Some("covered") => "Keep the focused test (the reported run included the test you added or edited; ripr ran nothing) and include this receipt in review.".to_string(),
                    Some("not_covered") => "Run the test you added or edited and keep it only if it passes: the reported run did not include it, and ripr ran nothing. Then include this receipt in review.".to_string(),
                    _ => "Confirm the reported run included the test you added or edited (ripr could not tell which tests the edit changed, and ran nothing), then include this receipt in review.".to_string(),
                }
            }
        }
        _ => receipt_step.to_string(),
    }
}

/// The status line for the test-run axis of an issued receipt: the caller's
/// reported run when the attempt retained one, otherwise that none is
/// recorded. Both say ripr ran nothing.
pub(super) fn test_run_line(reading: &AgentReceiptReading) -> String {
    // The next step can name the test file: keep the status line one line.
    let line = match &reading.reported_test_run {
        Some(run) => format!(
            "Test run: reported by the caller, not run by ripr: {}. {}",
            reported_test_run_counts(run),
            reported_test_run_next_step(run)
        ),
        None => format!(
            "Test run: none recorded. {}",
            test_not_run_next_step(reading)
        ),
    };
    crate::output::path::prose_path_text(&line)
}

/// The same line for one of several finished attempts in the aggregate
/// status (#14146): it names the attempt it speaks for.
pub(super) fn attempt_test_run_line(attempt_id: &str, reading: &AgentReceiptReading) -> String {
    let line = test_run_line(reading);
    match line.strip_prefix("Test run: ") {
        Some(rest) => format!("Test run (attempt `{attempt_id}`): {rest}"),
        None => line,
    }
}

/// How telling a reading is for the aggregate status (#14146), lowest first:
/// a caller-reported failure, then no recorded run, then a caller-reported
/// pass. A failure must never sit behind another attempt's reading.
pub(super) fn aggregate_rank(reading: &AgentReceiptReading) -> u8 {
    match &reading.reported_test_run {
        Some(run) if run.failed > 0 => 0,
        None => 1,
        Some(_) => 2,
    }
}

/// The aggregate JSON `test_run` object: the per-attempt object plus the
/// `attempt_id` it speaks for (#14146).
pub(super) fn aggregate_test_run_json(attempt_id: &str, reading: &AgentReceiptReading) -> Value {
    let mut value = test_run_json(reading);
    if let Some(object) = value.as_object_mut() {
        object.insert("attempt_id".to_string(), Value::from(attempt_id));
    }
    value
}

/// The JSON `test_run` object for the same axis. `not_recorded` keeps its
/// prior shape; `caller_reported` adds the reported counts.
pub(super) fn test_run_json(reading: &AgentReceiptReading) -> Value {
    match &reading.reported_test_run {
        Some(run) => {
            let mut value = serde_json::json!({
            "status": "caller_reported",
            "test_changed": reading.test_changed,
            "file": run.file,
            "ran": run.ran,
            "passed": run.passed,
            "failed": run.failed,
            "next_step": reported_test_run_next_step(run)
            });
            // #16311: absent for a run retained before the reading existed.
            if let (Some(edited_test), Some(object)) = (run.edited_test, value.as_object_mut()) {
                object.insert("edited_test".to_string(), Value::from(edited_test));
            }
            value
        }
        None => test_not_run_json(reading),
    }
}

#[cfg(test)]
mod tests;
