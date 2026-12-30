//! The test command a repair finish repeats (#17731, #21103).
//!
//! A Python or TypeScript finish asks the user to run the focused test, and
//! the command that runs it was last printed by `ripr check`, screens ago.
//! The attempt's repair packet carries that command, so the finish prints it
//! again under its `Next:` line.
//!
//! A Rust attempt's packet names the test, but its `suggested_test_command` is
//! a bare name filter: run from the repository root it reaches no test of a
//! member crate and exits 0 (#21836). So a Rust finish prints the command the
//! start step printed, worked out from the same packet by the same function,
//! and no line when the start had none.
//!
//! The line is display only and fail closed. It appears only when the receipt
//! is the advisory, improved one whose next step is to run the test, when the
//! packet file still has the digest that receipt recorded for this attempt (a
//! later attempt replaces the shared file), and when the packet holds exactly
//! one entry with a command. ripr runs nothing; the line says so, and names
//! the test the command was written for, because an edit placed in another
//! test is not run by it.

use sha2::{Digest, Sha256};
use std::path::Path;

/// The packets an attempt can be bound to. The recorded digest decides which
/// one this attempt used.
#[derive(Clone, Copy)]
enum BoundPacket {
    /// Python or TypeScript: the packet carries the whole command.
    Gap,
    /// Rust: the packet names the test the start step's command runs.
    RustAgent,
}

const BOUND_PACKETS: [(&str, BoundPacket); 2] = [
    (
        crate::app::gap_bound_repair::GAP_BOUND_PACKET_ARTIFACT,
        BoundPacket::Gap,
    ),
    (
        crate::agent::loop_commands::WORKFLOW_AGENT_PACKET_ARTIFACT,
        BoundPacket::RustAgent,
    ),
];

fn sha256(bytes: &[u8]) -> String {
    let mut rendered = String::from("sha256:");
    for byte in Sha256::digest(bytes) {
        rendered.push_str(&format!("{byte:02x}"));
    }
    rendered
}

/// The line a finish adds under its summary: only when the caller reported
/// no run (a reported run has its own next step) and the receipt is readable.
/// `caller_root` is the root as the user spelled it: the start step's command
/// spells the manifest from it, so the finish does too.
pub(super) fn finish_line(
    root: &Path,
    caller_root: &Path,
    receipt_path: &Path,
    run_reported: bool,
) -> Option<String> {
    if run_reported {
        return None;
    }
    let receipt = crate::bounded_input::read_artifact_text(receipt_path).ok()?;
    packet_verify_command_line(root, caller_root, &receipt)
}

/// The line for the receipt at hand, or `None` when any binding is missing.
fn packet_verify_command_line(root: &Path, caller_root: &Path, receipt: &str) -> Option<String> {
    let receipt: serde_json::Value = serde_json::from_str(receipt).ok()?;
    let recorded = |pointer: &str| receipt.pointer(pointer).and_then(serde_json::Value::as_str);
    if recorded("/status") != Some(crate::output::agent_receipt::AGENT_RECEIPT_STATUS_ADVISORY)
        || recorded("/provenance/movement") != Some("improved")
    {
        return None;
    }
    let bound_digest = recorded("/repair_attempt/packet_sha256")?;
    let (text, kind) = BOUND_PACKETS.iter().find_map(|(artifact, kind)| {
        let (bytes, text) =
            crate::bounded_input::read_regular_artifact_bytes_and_text(root.join(artifact)).ok()?;
        (sha256(&bytes) == bound_digest).then_some((text, *kind))
    })?;
    let packet: serde_json::Value = serde_json::from_str(&text).ok()?;
    let [item] = packet.get("packets")?.as_array()?.as_slice() else {
        return None;
    };
    let field = |name: &str| {
        item.get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(crate::terminal_text::single_line)
    };
    let written_for = item
        .pointer("/recommended_test/name")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            format!(
                "; written for `{}`, so run your test instead if you added a different one",
                crate::terminal_text::single_line(name)
            )
        })
        .unwrap_or_default();
    Some(match kind {
        BoundPacket::Gap => {
            let command = field("verify_command")?;
            let from = match field("verify_cwd") {
                Some(cwd) => format!("`{cwd}` under the repository root"),
                None => "the repository root".to_string(),
            };
            format!(
                "  test command from the repair packet (run from {from}; ripr did not run it{written_for}): {command}"
            )
        }
        BoundPacket::RustAgent => {
            let command = crate::terminal_text::single_line(&crate::cli::focused_test_command(
                caller_root,
                item,
            )?);
            format!(
                "  test command from the repair start (ripr did not run it{written_for}): {command}"
            )
        }
    })
}

#[cfg(test)]
#[path = "agent_finish_verify_command_tests.rs"]
mod tests;
