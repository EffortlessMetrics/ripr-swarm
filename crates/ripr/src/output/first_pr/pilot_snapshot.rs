//! Whether the repo-exposure report `ripr pilot` wrote still describes the
//! repository `ripr first-pr` runs in (#17727).
//!
//! `first-pr` reuses pilot's report as the gap-ledger input so the
//! `pilot` then `first-pr` route does not ask for a second analysis (#3905).
//! Pilot stamps the commit it analyzed in `artifact.repository.head`. After a
//! repair is committed, that report still lists the repaired gap as open, and
//! a ledger built from it reports the gap as repairable. The report is
//! therefore reused only while the recorded commit is the current `HEAD`;
//! otherwise it is treated as missing and `first-pr` asks for a fresh
//! repo-exposure report.
//!
//! Fail-closed: a report with no producer identity (a truncated pilot run),
//! no recorded commit, or a `HEAD` Git cannot resolve is not reused. The
//! check compares commits only; uncommitted edits made after pilot are not
//! detected here.

use super::{CommandOutput, git_args, read_json, run_git};
use serde_json::Value;
use std::path::Path;

/// `root` is the repository `first-pr` runs in; `path` is pilot's report.
pub(super) fn pilot_repo_exposure_is_current(root: &Path, path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(report) = read_json(path) else {
        return false;
    };
    let Some(recorded) = recorded_head(&report) else {
        return false;
    };
    current_head(root).is_some_and(|head| head == recorded)
}

/// The commit pilot recorded, when the report carries the producer identity.
fn recorded_head(report: &Value) -> Option<&str> {
    report
        .get("artifact")
        .filter(|artifact| artifact.is_object())?
        .get("repository")?
        .get("head")?
        .as_str()
        .filter(|head| !head.is_empty())
}

fn current_head(root: &Path) -> Option<String> {
    run_git(
        root,
        &git_args(&[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            "HEAD^{commit}",
        ]),
    )
    .ok()
    .filter(CommandOutput::success)
    .map(|output| output.stdout)
    .filter(|head| !head.is_empty())
}

#[cfg(test)]
mod tests;
