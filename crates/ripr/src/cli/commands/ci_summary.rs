//! `ripr reports ci-summary`: print the generated workflow's step summary.

use crate::cli::commands_context::ensure_command_root;
use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::unknown_argument;
use crate::output::ci_summary::{CiSummaryInput, render_ci_summary};
use std::io::Write;
use std::path::PathBuf;

use super::non_empty_string_arg;

const COMMAND: &str = "reports ci-summary";

/// The flags carry the workflow's environment as values, so an unset
/// variable arrives as an empty string and keeps its shell meaning. A flag
/// left out reads the workflow environment instead (#5409): `RIPR_*` for
/// the settings, and `github.base_ref || default_branch` for the base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CiSummaryOptions {
    pub(super) full: bool,
    pub(super) root: PathBuf,
    pub(super) base_ref: String,
    pub(super) upload_sarif: String,
    pub(super) gate_baseline: String,
    pub(super) comment_mode: String,
}

pub(super) fn ci_summary(args: &[String]) -> Result<(), String> {
    let settings = super::ci_packet::CiSettings::from_env()?;
    let options = parse_ci_summary_options_with(args, &settings)?;
    ensure_command_root(std::path::Path::new(&options.root), "reports ci-summary")?;
    let input = CiSummaryInput {
        configured_languages: configured_languages(&options.root),
        root: options.root,
        base_ref: options.base_ref,
        event_name: settings.event_name.clone(),
        upload_sarif: options.upload_sarif == "true",
        pull_request: settings.pull_request(),
        gate_baseline: !options.gate_baseline.is_empty(),
        gate_configured: gate_configured(&settings.gate_mode),
        gate_mode: settings.gate_mode.clone(),
        comment_mode: options.comment_mode,
    };
    let summary = render_ci_summary(&input, options.full);
    write_summary(&mut std::io::stdout().lock(), &summary)
}

/// The summary is bytes (full reports are included verbatim), so it keeps
/// its own writer, but its errors carry the shared stdout-writer prefixes:
/// a reader that closed stdout early (`ripr reports ci-summary | head`)
/// then exits `2` quietly, as every other command does
/// (docs/EXIT_CODES.md), instead of blaming a "summary path" that was
/// never involved.
fn write_summary(out: &mut impl Write, summary: &[u8]) -> Result<(), String> {
    out.write_all(summary)
        .map_err(|err| format!("write to stdout failed: {err}; check where ripr's output goes (a full disk, a closed or read-only file) and rerun; the output is incomplete"))?;
    out.flush()
        .map_err(|err| format!("flush stdout failed: {err}; check where ripr's output goes (a full disk, a closed or read-only file) and rerun; the output is incomplete"))
}

/// `RIPR_GATE_MODE` counts as set when it is non-empty, read raw as
/// `ci_packet` reads it (no trim); an invalid or whitespace-only value is
/// still "configured" and fails in the gate itself.
fn gate_configured(mode: &str) -> bool {
    !mode.is_empty()
}

/// The enabled languages `ripr doctor --json` reports; none when the
/// configuration does not load, as the doctor projection leaves them.
fn configured_languages(root: &std::path::Path) -> Vec<String> {
    crate::config::load_for_root(root)
        .map(|config| {
            config
                .languages()
                .enabled()
                .iter()
                .map(|language| language.as_str().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
pub(super) fn parse_ci_summary_options(args: &[String]) -> Result<CiSummaryOptions, String> {
    parse_ci_summary_options_with(args, &super::ci_packet::CiSettings::default())
}

/// The options, with every flag left out taken from `workflow`.
pub(super) fn parse_ci_summary_options_with(
    args: &[String],
    workflow: &super::ci_packet::CiSettings,
) -> Result<CiSummaryOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        COMMAND,
        &["--base-ref", "--gate-baseline"],
        &["--root", "--upload-sarif", "--comment-mode"],
    )?;
    // #7368: preserve an absent base instead of inventing `main`. When the
    // event payload names neither base_ref nor default_branch, substituting
    // `main` would print `origin/main` even for a repository whose default
    // branch is `trunk`; the summary then cannot tell "missing base" apart
    // from "base is main". An empty base_ref keeps the fail-closed wording in
    // `first_run_status` reachable. A local run with no event at all gets the
    // same honest answer: pass `--base-ref` explicitly.
    let base_ref = [&workflow.base_ref, &workflow.default_branch]
        .into_iter()
        .find(|name| !name.is_empty())
        .cloned()
        .unwrap_or_default();
    let mut options = CiSummaryOptions {
        full: false,
        root: PathBuf::from("."),
        base_ref,
        upload_sarif: workflow.upload_sarif.clone(),
        gate_baseline: workflow.gate_baseline.clone(),
        comment_mode: workflow.comment_mode.clone(),
    };
    let mut root_explicit = false;
    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        i += 1;
        match flag {
            "--full" => {
                options.full = true;
                continue;
            }
            "--root" => {
                let value = non_empty_string_arg(args, i, flag, COMMAND)?;
                let reconciled = reconcile_root(&options.root, root_explicit, &value, COMMAND)?;
                options.root = reconciled;
                root_explicit = true;
            }
            "--base-ref" => options.base_ref = non_empty_string_arg(args, i, flag, COMMAND)?,
            "--upload-sarif" => options.upload_sarif = expect_value(args, i, flag)?.to_string(),
            "--gate-baseline" => options.gate_baseline = expect_value(args, i, flag)?.to_string(),
            "--comment-mode" => options.comment_mode = expect_value(args, i, flag)?.to_string(),
            other => return Err(unknown_argument(COMMAND, other)),
        }
        i += 1;
    }
    Ok(options)
}

#[cfg(test)]
#[path = "ci_summary_tests.rs"]
mod tests;
