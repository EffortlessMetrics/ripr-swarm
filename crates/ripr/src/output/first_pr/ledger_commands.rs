//! Build recovery and static re-check commands for gap-ledger inputs.

use super::options::{FirstPrOptions, PreviewChange};
use super::{
    DEFAULT_AGENT_PACKET, DEFAULT_CHECK_OUTPUT, DEFAULT_FIRST_ACTION, DEFAULT_GATE_DECISION,
    DEFAULT_HEAD, DEFAULT_OUT_DIR, DEFAULT_RECEIPTS_DIR, DEFAULT_REPO_EXPOSURE,
    DEFAULT_REVIEW_COMMENTS, PILOT_REPO_EXPOSURE, git_args, pilot_snapshot, preview_project,
    resolve_path, run_git, string_path, with_extension,
};
use crate::agent::loop_commands::{check_repo_exposure_command, shell_arg};
use crate::domain::LanguageId;
use serde_json::Value;
use std::path::Path;

pub(super) fn regenerate_gap_ledger_command(root: &Path, options: &FirstPrOptions) -> String {
    if uses_check_output_gap_ledger(root, options) {
        return regenerate_check_output_gap_ledger_command(options);
    }
    regenerate_repo_exposure_gap_ledger_command(
        options,
        available_repo_exposure(root, options).unwrap_or(DEFAULT_REPO_EXPOSURE),
    )
}

/// The repo-exposure report the gap ledger is built from: the default report
/// when present, else (only while the ledger itself is still missing) the
/// report `ripr pilot` wrote (#3905) when it parses, carries the producer
/// `artifact` identity and was written for the current `HEAD` (#17727), else
/// `None`. Pilot writes an identity-less snapshot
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
        && pilot_snapshot::pilot_repo_exposure_is_current(
            root,
            &resolve_path(root, PILOT_REPO_EXPOSURE),
        ))
    .then_some(PILOT_REPO_EXPOSURE)
}

/// The recovery for a check output whose producer root is relative
/// (#17618): `ripr check` with the canonical absolute root writes a JSON
/// whose root first-pr can bind, and the same first-pr reads it. The JSON
/// goes in first-pr's output directory, which this run has just written its
/// packet to (so a shell redirect into it cannot fail on a missing
/// directory), as `check.json`, or `check-rooted.json` when the supplied
/// input already is that file, so the recovery never overwrites the input it
/// refuses. Returns the command and the slot it writes, as first-pr spells
/// its output paths.
pub(super) fn relative_root_recovery(root: &Path, options: &FirstPrOptions) -> (String, String) {
    let out_dir = options.out_dir.trim_end_matches(['/', '\\']);
    let slot_named = |name: &str| {
        if out_dir.is_empty() {
            name.to_string()
        } else {
            format!("{out_dir}/{name}")
        }
    };
    // The printed `--json > <slot>` truncates the slot before the check runs,
    // so the slot must never be the supplied input under another spelling
    // (`..`, a symlink, or a case variant on a case-insensitive filesystem).
    let names_supplied = |slot: &str| {
        options
            .check_output
            .as_deref()
            .is_some_and(|supplied| slot_may_name_supplied(root, supplied, slot))
    };
    let slot = ["check.json", "check-rooted.json"]
        .into_iter()
        .map(slot_named)
        .find(|slot| !names_supplied(slot))
        .unwrap_or_else(|| slot_named("check-rerun.json"));
    let command_root = shell_arg(&options.command_root());
    let base = shell_arg(&options.base);
    let check_output = options.anchored_arg(&slot);
    // Replay the caller's own head and output locations so the rerun lands
    // where this run did; defaults stay implicit.
    let mut replay = String::new();
    if options.head != DEFAULT_HEAD {
        replay.push_str(&format!(" --head {}", shell_arg(&options.head)));
    }
    if options.gap_ledger_explicit {
        replay.push_str(&format!(
            " --gap-ledger {}",
            options.anchored_arg(&options.gap_ledger)
        ));
    }
    for (flag, value, default) in [
        (
            "--first-action",
            &options.first_action,
            DEFAULT_FIRST_ACTION,
        ),
        (
            "--review-comments",
            &options.review_comments,
            DEFAULT_REVIEW_COMMENTS,
        ),
        (
            "--agent-packet",
            &options.agent_packet,
            DEFAULT_AGENT_PACKET,
        ),
        (
            "--gate-decision",
            &options.gate_decision,
            DEFAULT_GATE_DECISION,
        ),
        (
            "--receipts-dir",
            &options.receipts_dir,
            DEFAULT_RECEIPTS_DIR,
        ),
    ] {
        if value != default {
            replay.push_str(&format!(" {flag} {}", options.anchored_arg(value)));
        }
    }
    if options.out_dir != DEFAULT_OUT_DIR {
        replay.push_str(&format!(
            " --output-dir {}",
            options.anchored_arg(&options.out_dir)
        ));
    }
    (
        format!(
            "ripr check --root {command_root} --base {base} --json > {check_output} && ripr {} --root {command_root} --base {base}{replay} --check-output {check_output}",
            options.command
        ),
        slot,
    )
}

/// Whether the printed redirect target `slot` could be the supplied
/// `--check-output` file under another spelling. The supplied file exists
/// (first-pr read it), so its canonical form resolves `..` and symlinks. The
/// slot may not exist yet: then its parent directory is canonicalized and
/// the file name is compared. Names compare without regard to ASCII case, so
/// a case variant on a case-insensitive filesystem counts as the same file.
/// Erring toward "same" only moves the printed slot to another name; a slot
/// whose directory does not exist cannot be the supplied file. A supplied
/// path that does not resolve here falls back to comparing spellings.
fn slot_may_name_supplied(root: &Path, supplied: &str, slot: &str) -> bool {
    let slot = resolve_path(root, slot);
    let supplied = resolve_path(root, supplied);
    let Ok(supplied) = supplied.canonicalize() else {
        // Not readable here: keep the plain spelling comparison.
        return supplied
            .to_string_lossy()
            .eq_ignore_ascii_case(&slot.to_string_lossy());
    };
    let slot = match slot.canonicalize() {
        Ok(slot) => slot,
        Err(_) => match (slot.parent().map(Path::canonicalize), slot.file_name()) {
            (Some(Ok(parent)), Some(name)) => parent.join(name),
            _ => return false,
        },
    };
    supplied == slot
        || supplied
            .to_string_lossy()
            .eq_ignore_ascii_case(&slot.to_string_lossy())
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
    if uses_check_output_gap_ledger(root, options) {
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

/// Whether the gap ledger comes from `ripr check --json`: at a root without a
/// Cargo package, and at a Cargo root whose pull request changes only
/// preview-language code. The repo-exposure report reads Rust alone, so there
/// it ended in "no actionable gap" beside an open Python gap (#21573).
pub(super) fn uses_check_output_gap_ledger(root: &Path, options: &FirstPrOptions) -> bool {
    options.preview_change == PreviewChange::Only || preview_project(root).is_some()
}

/// The preview-language code `base...head` changes at a Cargo root. `None` when
/// Git or the configuration cannot say; the Rust route then stays.
pub(super) fn changed_preview_code(root: &Path, base: &str, head: &str) -> PreviewChange {
    if !root.join("Cargo.toml").is_file() {
        return PreviewChange::None;
    }
    let Ok(config) = crate::config::load_for_root(root) else {
        return PreviewChange::None;
    };
    let rust_only = |language: &LanguageId| *language == LanguageId::Rust;
    if config.languages.enabled.iter().all(rust_only) {
        return PreviewChange::None;
    }
    let args = git_args(&[
        "diff",
        "--name-only",
        "-z",
        "--no-ext-diff",
        "--no-renames",
        "--relative",
        "--end-of-options",
        &format!("{base}...{head}"),
        "--",
    ]);
    let Ok(output) = run_git(root, &args) else {
        return PreviewChange::None;
    };
    let paths: Vec<&Path> = output
        .stdout
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(Path::new)
        .collect();
    let is_rust_input = |path: &&Path| {
        path.extension().is_some_and(|extension| extension == "rs")
            || path.file_name().is_some_and(|name| name == "Cargo.toml")
    };
    let is_preview_code =
        |path: &&Path| crate::analysis::is_enabled_preview_code(path, &config.languages);
    if !output.success() || !paths.iter().any(is_preview_code) {
        PreviewChange::None
    } else if paths.iter().any(is_rust_input) {
        PreviewChange::BesideRust
    } else {
        PreviewChange::Only
    }
}

/// `ripr reports gap-ledger` resolves `--repo-exposure` against its working
/// directory and a relative `--out`/`--out-md` under `--root` (#18181), so
/// each is printed absolute at the bound root that `--root` names (#3948,
/// #4287) and means the same file under either rule.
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
    if !uses_check_output_gap_ledger(root, options) {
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
