//! #21223: a gate command that ends before it decides must not leave the
//! decision of an earlier run where the next step reads this run's.

use crate::cli::parse::default_output_under_root;
use crate::output::gate::{DEFAULT_GATE_OUT, GATE_DECISION_MARKDOWN_TITLE, markdown_path_for};
use crate::output::path::human_path;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The decision reports on disk before the command starts, each with the time
/// it was written.
pub(super) struct PreviousDecision(Vec<(PathBuf, SystemTime)>);

impl PreviousDecision {
    /// Read the destinations from the arguments themselves, because the
    /// arguments may be what the command refuses.
    pub(super) fn read(args: &[String]) -> Self {
        let named = |flag: &str| {
            args.windows(2)
                .rev()
                .find(|pair| pair[0] == flag)
                .map(|pair| PathBuf::from(&pair[1]))
        };
        let root = named("--root").unwrap_or_else(|| PathBuf::from("."));
        let out =
            named("--out").unwrap_or_else(|| default_output_under_root(&root, DEFAULT_GATE_OUT));
        let out_md = named("--out-md").unwrap_or_else(|| markdown_path_for(&out));
        if crate::atomic_file::ensure_report_output_contained(&root).is_err() {
            return Self(Vec::new());
        }
        Self(
            [out, out_md]
                .into_iter()
                .filter(|path| crate::atomic_file::ensure_relative_output_contained(path).is_ok())
                .filter_map(|path| written_at(&path).map(|time| (path, time)))
                .collect(),
        )
    }

    /// Remove each report the command did not replace, and say so.
    pub(super) fn withdraw(self) {
        for (path, before) in self.0 {
            if written_at(&path) != Some(before) || !is_gate_decision(&path) {
                continue;
            }
            let shown = human_path(&path);
            match std::fs::remove_file(&path) {
                Ok(()) => eprintln!(
                    "ripr gate: this run made no decision, so the report an earlier run left at {shown} was removed"
                ),
                Err(error) => eprintln!(
                    "ripr gate: this run made no decision, and the report at {shown} is from an earlier run; ripr could not remove it: {error}"
                ),
            }
        }
    }
}

fn written_at(path: &Path) -> Option<SystemTime> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    metadata.is_file().then(|| metadata.modified().ok())?
}

/// Whether the file is a report this command writes. `--out` can name any
/// file, and only a gate report may go.
fn is_gate_decision(path: &Path) -> bool {
    let Ok(text) = crate::bounded_input::read_regular_input(path) else {
        return false;
    };
    if text.starts_with(GATE_DECISION_MARKDOWN_TITLE) {
        return true;
    }
    serde_json::from_str::<Value>(&text).is_ok_and(|value| {
        value["tool"] == "ripr"
            && value["decisions"].is_array()
            && value["new_unsuppressed"].is_object()
            && value["status"].is_string()
    })
}
