//! Canonical `ripr receipt write` command construction (RIPR-SPEC-0079).
//!
//! Lives in the ripr output layer rather than `agent::loop_commands` because it
//! is consumed only by ripr's gap-ledger and first-PR receipt fallbacks, not by
//! the agent-loop cockpit commands that `xtask`'s `operator.rs` `#[path]`-shares.
//!
//! The built string stays bash source (`shell_arg`); presentation surfaces that
//! offer a copy-paste form derive the PowerShell variant with the shared
//! `output::markdown::powershell_command` translation (#2628) rather than a
//! second quoting implementation.

use crate::agent::loop_commands::shell_arg_for;

/// Build the canonical `ripr receipt write` command per RIPR-SPEC-0079.
///
/// `receipt_command` fields MUST name the command that **writes** a receipt.
/// `ripr outcome` is a movement command and MUST NOT appear in that slot.
///
/// Parameters:
/// - `canonical_gap_id`: the gap's stable canonical identifier.
/// - `verify_command`: the best-available verification command for this gap.
/// - `out_path`: if `Some`, appended as `--out <path>`.
///
/// Status is always `not_run` for synthesized template commands — the agent
/// will update this to `passed`, `failed`, or `unknown` after running.
pub(crate) fn receipt_write_command(
    canonical_gap_id: &str,
    verify_command: &str,
    out_path: Option<&str>,
) -> String {
    // The canonical command is stored in versioned JSON records and
    // compared byte-for-byte across hosts, so it always uses the POSIX
    // quoting form (this module's "stays bash source" rule, #8437).
    // Presentation surfaces derive the host paste form from it.
    let base = format!(
        "ripr receipt write --gap {} --verify-command {} --status not_run",
        shell_arg_for(canonical_gap_id, false),
        shell_arg_for(verify_command, false),
    );
    match out_path {
        Some(path) => format!("{base} --out {}", shell_arg_for(path, false)),
        None => base,
    }
}

#[cfg(test)]
mod tests;
