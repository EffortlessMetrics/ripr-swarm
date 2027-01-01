//! The test command a repair finish repeats (#17731, #21103).
//!
//! A Python or TypeScript finish asks the user to run the focused test, and
//! the command that runs it was last printed by `ripr check`, screens ago.
//! The attempt's repair packet carries that command, so the finish prints it
//! again under its `Next:` line. A Rust attempt's packet carries its command
//! too, as `suggested_test_command` in the agent packet, and no Rust output
//! printed it.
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

/// The packets an attempt can be bound to, each with its command field. The
/// recorded digest decides which one this attempt used.
const BOUND_PACKETS: [(&str, &str); 2] = [
    (
        crate::app::gap_bound_repair::GAP_BOUND_PACKET_ARTIFACT,
        "verify_command",
    ),
    (
        crate::agent::loop_commands::WORKFLOW_AGENT_PACKET_ARTIFACT,
        "suggested_test_command",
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
pub(super) fn finish_line(root: &Path, receipt_path: &Path, run_reported: bool) -> Option<String> {
    if run_reported {
        return None;
    }
    let receipt = crate::bounded_input::read_artifact_text(receipt_path).ok()?;
    packet_verify_command_line(root, &receipt)
}

/// The line for the receipt at hand, or `None` when any binding is missing.
fn packet_verify_command_line(root: &Path, receipt: &str) -> Option<String> {
    let receipt: serde_json::Value = serde_json::from_str(receipt).ok()?;
    let recorded = |pointer: &str| receipt.pointer(pointer).and_then(serde_json::Value::as_str);
    if recorded("/status") != Some(crate::output::agent_receipt::AGENT_RECEIPT_STATUS_ADVISORY)
        || recorded("/provenance/movement") != Some("improved")
    {
        return None;
    }
    let bound_digest = recorded("/repair_attempt/packet_sha256")?;
    let (text, command_field) = BOUND_PACKETS.iter().find_map(|(artifact, field)| {
        let (bytes, text) =
            crate::bounded_input::read_regular_artifact_bytes_and_text(root.join(artifact)).ok()?;
        (sha256(&bytes) == bound_digest).then_some((text, *field))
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
    let command = field(command_field)?;
    let from = match field("verify_cwd") {
        Some(cwd) => format!("`{cwd}` under the repository root"),
        None => "the repository root".to_string(),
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
    Some(format!(
        "  test command from the repair packet (run from {from}; ripr did not run it{written_for}): {command}"
    ))
}

#[cfg(test)]
#[path = "agent_finish_verify_command_tests.rs"]
mod tests;
