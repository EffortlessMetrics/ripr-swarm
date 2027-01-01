//! Freshness of on-disk start-here packets and of the evidence behind them.
//!
//! A 0.10 packet has no `ripr_version`, so `doctor` and `first-pr --check`
//! cannot tell it from a current packet. Missing or mismatched values are
//! `stale_evidence`; they are not schema violations on additive `0.1`.

use super::resolve_path;
use super::selection::TopGapSelection;
use crate::output::gap_source_subject::subject_relative_path;
use crate::output::start_here_state::START_HERE_STALE_EVIDENCE;
use serde_json::Value;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

pub(crate) const START_HERE_RIPR_VERSION_FIELD: &str = "ripr_version";

pub(crate) fn producing_ripr_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum StartHereVersionFreshness {
    Current,
    Missing,
    Mismatch { recorded: String },
    Unreadable,
}

pub(crate) fn start_here_json_version_freshness(json_path: &Path) -> StartHereVersionFreshness {
    // `ripr doctor` reads this fixed checkout path; a FIFO there must read as
    // unreadable, not block (#19025).
    let Ok(text) = crate::bounded_input::read_repository_artifact(json_path) else {
        return StartHereVersionFreshness::Unreadable;
    };
    let Ok(packet) = serde_json::from_str::<Value>(&text) else {
        return StartHereVersionFreshness::Unreadable;
    };
    start_here_packet_version_freshness(&packet)
}

pub(crate) fn start_here_packet_version_freshness(packet: &Value) -> StartHereVersionFreshness {
    match packet
        .get(START_HERE_RIPR_VERSION_FIELD)
        .and_then(Value::as_str)
    {
        Some(recorded) if recorded == producing_ripr_version() => {
            StartHereVersionFreshness::Current
        }
        Some(recorded) => StartHereVersionFreshness::Mismatch {
            recorded: recorded.to_string(),
        },
        None => StartHereVersionFreshness::Missing,
    }
}

/// Human detail for a stale packet, including the `stale_evidence` state name.
/// `None` when the packet was written by this ripr.
pub(crate) fn start_here_version_stale_detail(
    freshness: &StartHereVersionFreshness,
) -> Option<String> {
    match freshness {
        StartHereVersionFreshness::Current => None,
        StartHereVersionFreshness::Missing => Some(format!(
            "{START_HERE_STALE_EVIDENCE}; missing {START_HERE_RIPR_VERSION_FIELD}"
        )),
        StartHereVersionFreshness::Mismatch { recorded } => Some(format!(
            "{START_HERE_STALE_EVIDENCE}; recorded {START_HERE_RIPR_VERSION_FIELD} {recorded}, this ripr is {}",
            producing_ripr_version()
        )),
        StartHereVersionFreshness::Unreadable => Some(format!(
            "{START_HERE_STALE_EVIDENCE}; start-here.json is missing or unreadable"
        )),
    }
}

/// The test file or changed source a selected gap names, when it was modified
/// after the oldest of the `evidence` artifacts was written. The gap may
/// already be repaired then, so the selection is stale. An evidence path that
/// is missing says nothing, and a named file that is missing or whose
/// timestamp cannot be read is not treated as an edit.
pub(super) fn edited_after_evidence(
    root: &Path,
    evidence: &[&str],
    top_gap: &TopGapSelection,
) -> Option<String> {
    let modified = |path: &str| {
        fs::metadata(resolve_path(root, path))
            .and_then(|metadata| metadata.modified())
            .ok()
    };
    let evidence_written = evidence.iter().filter_map(|path| modified(path)).min()?;
    [&top_gap.target_file, &top_gap.anchor_file]
        .into_iter()
        .flatten()
        .find(|file| modified(file).is_some_and(|edited| edited > evidence_written))
        .cloned()
}

/// The test file or changed source a selected gap names, when the ledger
/// recorded its content and it is gone now (#22826). A named file without a
/// recorded digest says nothing: a repair may ask for a new test file.
pub(super) fn removed_since_evidence(
    gap_ledger: &Value,
    root: &Path,
    top_gap: &TopGapSelection,
) -> Option<String> {
    let recorded = gap_ledger.pointer("/source_subject/files")?.as_array()?;
    [&top_gap.anchor_file, &top_gap.target_file]
        .into_iter()
        .flatten()
        .find(|file| {
            subject_relative_path(root, file).is_some_and(|relative| {
                recorded.iter().any(|entry| {
                    entry["path"].as_str() == Some(relative.as_str()) && entry["digest"].is_string()
                }) && fs::metadata(root.join(&relative))
                    .is_err_and(|error| error.kind() == ErrorKind::NotFound)
            })
        })
        .cloned()
}

#[cfg(test)]
mod tests;
