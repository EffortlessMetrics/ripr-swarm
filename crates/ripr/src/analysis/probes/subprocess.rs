use super::super::rust_index::{RustIndex, find_owner_function};
use crate::domain::ProbeFamily;
use std::path::Path;

/// Commands whose bounded adapter shape is understood by the static analyzer.
/// Keep this list deliberately small: an unknown or dynamic command must stay
/// on the ordinary exposure path until a fixture-backed boundary is added.
const ALLOWED_COMMANDS: &[&str] = &["curl"];

/// Classify a changed line as an observable outbound effect only when the
/// owning function is a bounded, literal-command adapter.
///
/// This is intentionally deny-by-default. The owner must contain exactly one
/// literal allowlisted command, argument construction, a timeout bound, and
/// captured process output. Shell dispatch, dynamic command names, and missing
/// bounds do not qualify.
pub(super) fn bounded_subprocess_family(
    index: &RustIndex,
    path: &Path,
    line: usize,
    changed_text: &str,
) -> Option<ProbeFamily> {
    if !looks_like_subprocess_builder_line(changed_text) {
        return None;
    }

    let owner = find_owner_function(index, path, line)?;
    let body: &str = owner.body.as_ref();
    let invocation = body.split("Command::new(").collect::<Vec<_>>();
    if invocation.len() != 2 {
        return None;
    }

    let command = invocation[1].trim_start().strip_prefix('"')?;
    let command = command.split_once('"')?.0;
    if !ALLOWED_COMMANDS.contains(&command) {
        return None;
    }

    let has_arguments = body.contains(".arg(") || body.contains(".args(");
    let has_timeout =
        body.contains("--max-time") || body.contains("timeout_sec") || body.contains(".timeout(");
    let captures_output = body.contains(".output(")
        || body.contains(".status(")
        || (body.contains(".spawn(") && body.contains("wait_for_child_output_files"));
    let cleans_up_receipts =
        body.contains("remove_output_files(") && body.contains(".kill(") && body.contains(".wait(");
    let handles_errors =
        body.contains("is_err()") || body.contains("if let Err") || body.contains("return Err(");
    let invokes_shell = ["sh -c", "bash -c", "cmd /c", "\"-c\"", ".shell("]
        .iter()
        .any(|marker| body.contains(marker));

    (has_arguments
        && has_timeout
        && captures_output
        && cleans_up_receipts
        && handles_errors
        && !invokes_shell)
        .then_some(ProbeFamily::SideEffect)
}

fn looks_like_subprocess_builder_line(text: &str) -> bool {
    [
        "Command::new(",
        ".arg(",
        ".args(",
        ".output(",
        ".status(",
        ".spawn(",
        "--max-time",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}

#[cfg(test)]
mod tests;
