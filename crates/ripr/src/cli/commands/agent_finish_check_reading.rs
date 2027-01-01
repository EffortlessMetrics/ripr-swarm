//! What `ripr check` says about the change a finished repair closed (#23045).
//!
//! The receipt compares the whole spot in the new source before and after the
//! test edit. It has no old version, so an exact test at an input where the
//! old and the new code agree (`assert_eq!(f(0), 0)` for `a * 2` changed to
//! `a * 3`) still reads `improved`. `ripr check` reads both versions, and the
//! repair brief says the repair is done when check reports no gap. The finish
//! therefore asks it, and says so when check still reads the change as open.
//!
//! The line is display only: the receipt, its movement and the exit code stay
//! as they are, and nothing is printed when check has nothing against the
//! result or the change is not one a bare `ripr check` reads.

use crate::analysis::seams::SeamGripClass;
use crate::app::task_first::CheckReadingOfGrippedSeam as Reading;
use crate::domain::ExposureClass;
use std::path::Path;

/// The line a finish adds under its result, or `None` when there is nothing
/// to add. Check runs only for a seam that this attempt closed.
pub(super) fn finish_line(root: &Path, receipt_path: &Path) -> Option<String> {
    let receipt = crate::bounded_input::read_artifact_text(receipt_path).ok()?;
    let seam_id = closed_seam(&receipt)?;
    let config = crate::config::load_for_root(root).ok()?;
    reading_line(&crate::app::test_stub::check_reading_of_gripped_stub_seam(
        root, &config, &seam_id,
    ))
}

/// The seam of an advisory receipt that reads improved and now covered.
fn closed_seam(receipt: &str) -> Option<String> {
    let receipt: serde_json::Value = serde_json::from_str(receipt).ok()?;
    let text = |pointer: &str| receipt.pointer(pointer).and_then(serde_json::Value::as_str);
    (text("/status") == Some(crate::output::agent_receipt::AGENT_RECEIPT_STATUS_ADVISORY)
        && text("/provenance/movement") == Some("improved")
        && text("/provenance/after_class") == Some(SeamGripClass::StronglyGripped.as_str()))
    .then(|| text("/seam/seam_id").map(str::to_string))
    .flatten()
}

fn reading_line(reading: &Reading) -> Option<String> {
    match reading {
        Reading::Stands => None,
        Reading::Open { class, .. } => Some(match class {
            ExposureClass::InfectionUnknown
            | ExposureClass::PropagationUnknown
            | ExposureClass::StaticUnknown => format!(
                "not settled yet: `ripr check` still cannot tell from the code whether a test notices your change ({}). Make sure the new test uses an input where the old and the new code give different results.",
                class.as_str()
            ),
            _ => format!(
                "not closed yet: `ripr check` still reads your change here as {} ({}). The new test may give the same result before and after the change: use an input where the old and the new code give different results, then rerun `ripr check`. If it already does, keep it: check cannot follow every test.",
                class.plain_label(),
                class.as_str()
            ),
        }),
        Reading::Unavailable => Some(
            "not confirmed: ripr could not run `ripr check` on your change here. Run it yourself before you count this gap as closed."
                .to_string(),
        ),
    }
}

#[cfg(test)]
#[path = "agent_finish_check_reading_tests.rs"]
mod tests;
