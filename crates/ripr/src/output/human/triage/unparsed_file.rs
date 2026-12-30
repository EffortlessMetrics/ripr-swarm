//! The action line when the leading finding is in a Rust file that does not
//! parse (#23085).
//!
//! No test can run against a crate with a syntax error, so the finding's own
//! instruction (add a test, inspect the related one) comes too early. The
//! producer already says which changed file it could not parse; this puts that
//! step where the reader is told to start.

use crate::analysis_outcome::RUST_PARSE_FAILURE_RECOVERY;
use crate::app::CheckOutput;
use crate::domain::Finding;

/// `Next step` for a selected finding whose own file has a syntax error.
/// `None` for a file ripr declined for its nesting or its encoding: those
/// limitations carry another recovery text and the file may well compile.
pub(super) fn next_step(output: &CheckOutput, finding: &Finding) -> Option<String> {
    let file = finding.probe.location.file.to_string_lossy();
    let file = file.replace('\\', "/");
    let file = file.trim_start_matches("./");
    output
        .analysis_outcome
        .as_ref()?
        .limitations
        .iter()
        .any(|limitation| {
            limitation.recovery.detail == RUST_PARSE_FAILURE_RECOVERY
                && limitation.path.as_deref() == Some(file)
        })
        .then(|| {
            format!(
                "  Next step: fix the syntax error in {} first (`cargo check` shows it), then\n    rerun `ripr check`. Until the file parses, what ripr says about it can be wrong\n",
                crate::terminal_text::prose_path_text(file)
            )
        })
}
