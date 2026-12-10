//! Names checked-out submodules when a Git-backed run found nothing to
//! analyze (#17816).
//!
//! Every diff and status call ripr makes passes `--ignore-submodules=dirty`
//! ([`crate::git::SUBMODULE_POINTERS_ONLY`], #15101), so Git never examines a
//! submodule's working tree: that examination runs a `git status` child
//! inside the submodule under the submodule's own configuration. An
//! uncommitted edit inside a submodule is therefore invisible from the
//! superproject, and the run reads as a settled "nothing to check".
//!
//! This note keeps that boundary. It never asks whether a submodule is
//! dirty. It reads the gitlink entries of the superproject index (one
//! `git ls-files --stage` in the analyzed root) and names the ones that are
//! checked out, so an empty result says what it did not look at and where to
//! run `ripr check` instead. Advisory stderr text only: no finding,
//! limitation, outcome field or exit code changes.

use std::path::Path;
use std::time::Duration;

const MAX_NAMED_PATHS: usize = 3;
/// Index mode of a gitlink (submodule) entry.
const GITLINK_MODE: &[u8] = b"160000";

/// The stderr line naming the checked-out submodules under `root`, or `None`
/// when there are none or Git cannot answer. Call only for a Git-backed run
/// whose result is empty, so ordinary runs pay nothing.
pub(super) fn unread_submodule_note(root: &Path, git_timeout: Option<Duration>) -> Option<String> {
    let output =
        crate::git::run_git_output_with_deadline(root, &["ls-files", "--stage", "-z"], git_timeout)
            .ok()
            .filter(|output| output.status.success())?;
    let checked_out = gitlink_paths(&output.stdout)
        .into_iter()
        // A submodule that was never initialized has an empty directory and
        // no `.git` entry: there is no working tree to edit there.
        .filter(|path| root.join(path).join(".git").exists())
        .collect::<Vec<_>>();
    unread_submodule_message(&checked_out)
}

/// The gitlink paths in NUL-separated `git ls-files --stage -z` output
/// (`<mode> <object> <stage>\t<path>`), in index order, without duplicates
/// (an unmerged gitlink has one entry per stage).
fn gitlink_paths(stage_listing: &[u8]) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for entry in stage_listing.split(|byte| *byte == 0) {
        let Some(rest) = entry.strip_prefix(GITLINK_MODE) else {
            continue;
        };
        let Some(tab) = rest.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        let Ok(path) = std::str::from_utf8(&rest[tab + 1..]) else {
            continue;
        };
        if !path.is_empty() && paths.last().is_none_or(|last| last != path) {
            paths.push(path.to_string());
        }
    }
    paths
}

/// Whether `path` can be quoted inside the note: printable, and free of the
/// characters that would end the quoting or read as another command.
fn path_is_quotable(path: &str) -> bool {
    path.chars()
        .all(|cell| !cell.is_control() && !matches!(cell, '`' | '\'' | '"' | '$' | ';' | '&' | '|'))
}

fn unread_submodule_message(checked_out: &[String]) -> Option<String> {
    if checked_out.is_empty() {
        return None;
    }
    let named = checked_out
        .iter()
        .filter(|path| path_is_quotable(path))
        .take(MAX_NAMED_PATHS)
        .map(|path| format!("`{path}`"))
        .collect::<Vec<_>>();
    let mut listed = named.join(", ");
    let unnamed = checked_out.len() - named.len();
    if unnamed > 0 && !named.is_empty() {
        listed.push_str(&format!(" and {unnamed} more"));
    }
    let which = if listed.is_empty() {
        String::new()
    } else {
        format!(" ({listed})")
    };
    Some(format!(
        "ripr: this repository has {} checked-out submodule(s){which}, and ripr does not look \
         inside a submodule, so edits made there are not part of this result. To check a \
         submodule's own changes, run `ripr check` from inside it.",
        checked_out.len()
    ))
}

#[cfg(test)]
mod tests;
