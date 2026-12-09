//! Build recovery and static re-check commands for gap-ledger inputs.

use super::options::FirstPrOptions;
use super::{
    DEFAULT_CHECK_OUTPUT, DEFAULT_REPO_EXPOSURE, PILOT_REPO_EXPOSURE, preview_project, read_json,
    resolve_path, string_path, with_extension,
};
use crate::agent::loop_commands::{check_repo_exposure_command, shell_arg};
use serde_json::Value;
use std::path::Path;

pub(super) fn regenerate_gap_ledger_command(root: &Path, options: &FirstPrOptions) -> String {
    if uses_check_output_gap_ledger(root) {
        return regenerate_check_output_gap_ledger_command(options);
    }
    regenerate_repo_exposure_gap_ledger_command(
        options,
        available_repo_exposure(root, options).unwrap_or(DEFAULT_REPO_EXPOSURE),
    )
}

/// The repo-exposure report the gap ledger is built from: the default report
/// when present, else (only while the ledger itself is still missing) the
/// report `ripr pilot` wrote (#3905) when it parses and carries the producer
/// `artifact` identity, else `None`. Pilot writes an identity-less snapshot
/// when its seam budget truncated the population, which is not comparable
/// with the default report, so that one stays missing. A ledger that already
/// exists is stale, timed out, wrong-rooted or malformed, and regenerating it
/// from the same pilot snapshot would reproduce that state, so those routes
/// keep naming the default report.
pub(super) fn available_repo_exposure(
    root: &Path,
    options: &FirstPrOptions,
) -> Option<&'static str> {
    if resolve_path(root, DEFAULT_REPO_EXPOSURE).exists() {
        return Some(DEFAULT_REPO_EXPOSURE);
    }
    (!resolve_path(root, &options.gap_ledger).exists()
        && pilot_repo_exposure_is_identified(&resolve_path(root, PILOT_REPO_EXPOSURE)))
    .then_some(PILOT_REPO_EXPOSURE)
}

fn pilot_repo_exposure_is_identified(path: &Path) -> bool {
    path.is_file()
        && read_json(path).is_ok_and(|report| report.get("artifact").is_some_and(Value::is_object))
}

/// A blocked ledger could not use its input, so regenerating the ledger
/// alone reproduces the same state (onboarding re-walk 4: an empty
/// repo-exposure file looped first-pr on the ledger command). A Rust root
/// regenerates the repo-exposure input first; the check-output form already
/// reruns `ripr check` unless the caller supplied its own check output.
pub(super) fn regenerate_blocked_gap_ledger_command(
    root: &Path,
    options: &FirstPrOptions,
) -> String {
    if uses_check_output_gap_ledger(root) {
        return regenerate_check_output_gap_ledger_command(options);
    }
    // Every path in the compound anchors at --root, like the redirect in its
    // first half: a cwd-relative read or write would split the retry across
    // directories when first-pr runs with a --root other than the cwd.
    format!(
        "{} && {}",
        regenerate_repo_exposure_command(&options.command_root()),
        regenerate_repo_exposure_gap_ledger_command(options, DEFAULT_REPO_EXPOSURE)
    )
}

pub(super) fn uses_check_output_gap_ledger(root: &Path) -> bool {
    preview_project(root).is_some()
}

/// `ripr reports gap-ledger` resolves `--repo-exposure`, `--out` and
/// `--out-md` against its working directory, so each anchors at the bound
/// root that `--root` names (#3948, #4287).
pub(super) fn regenerate_repo_exposure_gap_ledger_command(
    options: &FirstPrOptions,
    repo_exposure: &str,
) -> String {
    format!(
        "ripr reports gap-ledger --root {} --repo-exposure {} --out {} --out-md {}",
        shell_arg(&options.command_root()),
        options.anchored_arg(repo_exposure),
        options.anchored_arg(&options.gap_ledger),
        options.anchored_arg(&with_extension(&options.gap_ledger, "md"))
    )
}

pub(super) fn regenerate_check_output_gap_ledger_command(options: &FirstPrOptions) -> String {
    check_output_gap_ledger_command(options, options.check_output.is_none(), false)
}

/// Rewrites the check output (the supplied `--check-output` path when there
/// is one) before rebuilding the ledger from it. This is the stale-evidence
/// refresh after a test or source edit, and that edit is usually still
/// uncommitted. The refresh names `--worktree` explicitly rather than relying
/// on `ripr check`'s dirty-tree default, so a committed-history read can never
/// select the gap the edit just closed again (MCP agent walk, 2026-09-29).
pub(super) fn rerun_check_output_gap_ledger_command(options: &FirstPrOptions) -> String {
    check_output_gap_ledger_command(options, true, true)
}

/// The static re-check after verify (MCP agent walk, 2026-09-29): on the
/// check-output route the receipt records only the verify status it is given,
/// so this reruns check over the working tree, where the test edit usually
/// still is, and compares it with the check report the gap came from.
///
/// That report is the one the ledger names as its input
/// (`inputs.records` with `inputs.source_kind == "check_output"`), never a
/// default path that merely exists: comparing against a report that did not
/// produce the selected gap would show movement that is not the edit's. The
/// command is omitted when the ledger names no check-output input, when it
/// disagrees with a supplied `--check-output`, or when the report is absent.
pub(super) fn static_recheck_command(
    gap_ledger: &Value,
    root: &Path,
    options: &FirstPrOptions,
) -> Option<String> {
    if !uses_check_output_gap_ledger(root) {
        return None;
    }
    if string_path(gap_ledger, &["inputs", "source_kind"]).as_deref() != Some("check_output") {
        return None;
    }
    let before_raw =
        string_path(gap_ledger, &["inputs", "records"]).filter(|path| !path.trim().is_empty())?;
    let before_path = resolve_path(root, &before_raw);
    if let Some(supplied) = options.check_output.as_deref()
        && resolve_path(root, supplied) != before_path
    {
        return None;
    }
    if !before_path.is_file() {
        return None;
    }
    let after_raw = match before_raw.strip_suffix(".json") {
        Some(stem) => format!("{stem}.after.json"),
        None => format!("{before_raw}.after.json"),
    };
    let before = options.anchored_arg(&before_raw);
    let after = options.anchored_arg(&after_raw);
    Some(format!(
        "ripr check --root {} --base {} --worktree --json > {after} && ripr outcome --before {before} --after {after}",
        shell_arg(&options.command_root()),
        shell_arg(&options.base),
    ))
}

pub(super) fn check_output_gap_ledger_command(
    options: &FirstPrOptions,
    rerun_check: bool,
    worktree: bool,
) -> String {
    let root = shell_arg(&options.command_root());
    let base = shell_arg(&options.base);
    let check_output_raw = options
        .check_output
        .as_deref()
        .unwrap_or(DEFAULT_CHECK_OUTPUT);
    let check_output = options.anchored_arg(check_output_raw);
    let out = options.anchored_arg(&options.gap_ledger);
    let out_md = options.anchored_arg(&with_extension(&options.gap_ledger, "md"));
    let ledger = format!(
        "ripr reports gap-ledger --check-output {check_output} --root {root} --out {out} --out-md {out_md}"
    );
    if !rerun_check {
        return ledger;
    }
    // The shell redirect target anchors at --root (issue #3872) so the
    // pasted compound reproduces the validated write location from any
    // working directory. The paired --check-output read names the same
    // anchored file: a relative read next to an absolute write would
    // split the compound across directories when pasted elsewhere.
    let worktree = if worktree { " --worktree" } else { "" };
    format!("ripr check --root {root} --base {base}{worktree} --json > {check_output} && {ledger}")
}

pub(super) fn regenerate_repo_exposure_command(root: &str) -> String {
    check_repo_exposure_command(root, "instant", DEFAULT_REPO_EXPOSURE)
}
