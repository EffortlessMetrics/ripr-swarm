use crate::agent::command_specs::report_regeneration_command_spec_from_display;
use crate::agent::loop_commands::{
    PILOT_BEFORE_SNAPSHOT_ARTIFACT, check_repo_exposure_command, display_path, shell_arg,
};
use crate::app::agent_status::pilot_select_command;
use crate::config::{TYPESCRIPT_PROJECT_MARKERS, detect_python_project, detect_typescript_project};
use crate::domain::{CommandSpec, LanguageId};
use crate::output::gap_decision_ledger::projection_eligible_from_value;
use crate::output::receipt_lifecycle::receipt_lifecycle_state;
use crate::output::receipt_write::receipt_write_command;
#[cfg(test)]
use crate::output::review_comments::SUMMARY_REASON_NO_SAFE_PLACEMENT;
use crate::output::review_comments::{SUMMARY_REASON_NAVIGATION_ONLY_CROSS_LANGUAGE, digest};
use crate::output::start_here_state::{
    START_HERE_PREVIEW_LIMITED, normalize_start_here_output_state, start_here_output_state_is_known,
};
#[cfg(test)]
#[cfg(not(windows))]
use crate::testing::cwd_placeholder::{project_cwd_text, project_renderer_cwd, project_root_text};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const SCHEMA_VERSION: &str = "0.1";
const DEFAULT_ROOT: &str = ".";
const DEFAULT_OUT_DIR: &str = "target/ripr/reports";
const DEFAULT_BASE: &str = "origin/main";
const DEFAULT_HEAD: &str = "HEAD";
const START_HERE_JSON: &str = "start-here.json";
const START_HERE_MD: &str = "start-here.md";
const DEFAULT_REPO_EXPOSURE: &str = "target/ripr/reports/repo-exposure.json";
/// The repo-exposure report `ripr pilot` writes (`repo-exposure-json` shape,
/// the same producer as the default report). First-pr reads it as the gap
/// ledger's input when the default report is absent (#3905).
const PILOT_REPO_EXPOSURE: &str = PILOT_BEFORE_SNAPSHOT_ARTIFACT;
const DEFAULT_REPO_EXPOSURE_LATENCY_JSON: &str = "target/ripr/reports/repo-exposure-latency.json";
const DEFAULT_REPO_EXPOSURE_LATENCY_REPORT: &str = "target/ripr/reports/repo-exposure-latency.md";
const DEFAULT_CHECK_OUTPUT: &str = "target/ripr/reports/check.json";
const DEFAULT_GAP_LEDGER: &str = "target/ripr/reports/gap-decision-ledger.json";
const DEFAULT_FIRST_ACTION: &str = "target/ripr/reports/first-useful-action.json";
const DEFAULT_REVIEW_COMMENTS: &str = "target/ripr/review/comments.json";
const DEFAULT_AGENT_PACKET: &str = "target/ripr/workflow/agent-packet.json";
const DEFAULT_GATE_DECISION: &str = "target/ripr/reports/gate-decision.json";
const DEFAULT_RECEIPTS_DIR: &str = "target/ripr/receipts";
const REPO_EXPOSURE_LATENCY_REPORT_COMMAND: &str = "cargo xtask repo-exposure-latency-report";
/// `selected.repair.route` for a review-card selection: the route is the
/// carried `agent repair` transaction rather than a ledger route kind.
const REVIEW_CARD_REPAIR_ROUTE: &str = "AgentRepairTransaction";
pub(crate) const STATIC_EVIDENCE_BOUNDARY: &str = "static advisory evidence only; not runtime proof, coverage adequacy, mutation confirmation, gate approval, or merge approval.";

// Human labels for the proof path (#3906). A low-level verify compares
// snapshots taken around a test edit and a receipt reads that verify, so
// neither can run before the edit; the labels say when each one runs.
// When a repair start is present, its after phase already runs verify and
// writes the receipt, so the low-level pair is only the manual alternative.
// JSON fields keep their names; only the human rendering changes.
pub(crate) const VERIFY_AFTER_EDIT_LABEL: &str = "Verify after the test edit";
pub(crate) const RECEIPT_AFTER_VERIFY_LABEL: &str = "Receipt after verify";
pub(crate) const REPAIR_AFTER_PHASE_LABEL: &str = "After the test edit";
pub(crate) const REPAIR_AFTER_PHASE_STEP: &str = "run the after-phase command the before phase prints; it verifies movement and writes the receipt.";
// The manual pair names its prerequisites (F60-2(c)): the low-level verify
// reads a before snapshot taken before the test edit and an after snapshot
// taken after it, so on a checkout without them it fails as printed. The
// repair's before and after phases write both snapshots themselves.
pub(crate) const MANUAL_VERIFY_LABEL: &str = "Manual verify without a repair attempt (needs before and after snapshots taken around the test edit)";
pub(crate) const MANUAL_RECEIPT_LABEL: &str =
    "Manual receipt without a repair attempt (after the manual verify)";

/// Label for the line that follows a receipt command recording `not_run`.
pub(crate) const RECEIPT_STATUS_LABEL: &str = "Receipt status";
/// What to pass as `--status` once verify has run. The printed receipt
/// command records `--status not_run` so it stays runnable and true as
/// printed; only the reader knows the verify outcome, so the line names the
/// values that carry it instead of the command claiming one.
pub(crate) const RECEIPT_STATUS_STEP: &str = "the command records `--status not_run` as printed; after the verify command runs, change it to `--status passed` if verify exited 0 or `--status failed` if it did not.";

/// Label for the command that re-checks the selected gap's static evidence
/// after verify, on the check-output route that has no repair after phase.
pub(crate) const STATIC_RECHECK_LABEL: &str = "Static re-check after verify";
/// Label for the line that says what the receipt does not show.
pub(crate) const RECEIPT_BOUNDARY_LABEL: &str = "Receipt boundary";
/// A `ripr receipt write` receipt records the verify status it is given and
/// nothing else, so nothing on that route shows whether the gap moved (MCP
/// agent walk, 2026-09-29). The static re-check reads the uncommitted test
/// edit and compares it with the check report the gap came from.
pub(crate) const RECEIPT_BOUNDARY_STEP: &str = "the receipt records the verify status you pass; it does not re-check the gap. The static re-check reads the test edit even before it is committed (`--worktree`) and compares it with the check report this gap came from; find this gap's line: under `Moved` or `Removed` its static evidence changed, under `Unchanged` it did not. Static movement is not a runtime or mutation result.";

/// The `Receipt status` step for a receipt command that records `not_run`,
/// `None` for any other command (a `ripr outcome` receipt, or one that already
/// carries an outcome).
pub(crate) fn receipt_status_step(receipt_command: &str) -> Option<&'static str> {
    let words = ripr_command_words(receipt_command)?;
    (is_receipt_write(&words) && ripr_flag_value(&words, "--status") == Some("not_run"))
        .then_some(RECEIPT_STATUS_STEP)
}

/// Whether `command` is `ripr receipt write`, whose receipt records the
/// verify status it is given and re-checks nothing; a `ripr outcome` receipt
/// compares snapshots itself.
fn is_receipt_write_command(command: &str) -> bool {
    ripr_command_words(command).is_some_and(|words| is_receipt_write(&words))
}

fn is_receipt_write(words: &[(String, bool)]) -> bool {
    words.get(1).map(|(word, _)| word.as_str()) == Some("receipt")
        && words.get(2).map(|(word, _)| word.as_str()) == Some("write")
}

/// The one selector for the low-level verify and receipt labels (#3906).
///
/// With a carried repair start, its after phase runs verify and writes the
/// receipt, so the pair is the manual alternative; without one, both are
/// steps that run after the focused test edit. Every human surface takes
/// its labels from here, so the transaction reads the same everywhere.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProofPathLabels {
    pub(crate) verify: &'static str,
    pub(crate) receipt: &'static str,
}

impl ProofPathLabels {
    pub(crate) fn for_repair_start(has_repair_start: bool) -> Self {
        if has_repair_start {
            Self {
                verify: MANUAL_VERIFY_LABEL,
                receipt: MANUAL_RECEIPT_LABEL,
            }
        } else {
            Self {
                verify: VERIFY_AFTER_EDIT_LABEL,
                receipt: RECEIPT_AFTER_VERIFY_LABEL,
            }
        }
    }
}

mod freshness;
mod options;
mod preflight;
mod rendering;
mod run_chain;
mod validation;

use freshness::{producing_ripr_version, start_here_packet_version_freshness};
pub(crate) use freshness::{start_here_json_version_freshness, start_here_version_stale_detail};
pub(crate) use options::{FIRST_PR_HELP, FirstPrOptions};
use preflight::{FirstPrPreflight, first_pr_preflight};
#[cfg(test)]
use rendering::markdown_code_or_text;
use rendering::{render_start_here_markdown_named, start_here_cli_summary};

#[cfg(test)]
fn render_start_here_markdown(packet: &Value) -> String {
    render_start_here_markdown_named("first-pr", packet)
}
/// Test-only path to first-pr's own start-here renderer, so another
/// surface's tests can pin pairing parity against the real producer
/// (#4950) instead of restating its expected lines.
#[cfg(test)]
pub(crate) fn first_pr_start_here_markdown(packet: &Value) -> String {
    render_start_here_markdown(packet)
}
#[cfg(test)]
use crate::agent::loop_commands::anchored_redirect_target;
#[cfg(test)]
use validation::validate_selected_state;
use validation::{validate_selected_command_root, validate_start_here_packet};

/// Run `first-pr` for already-parsed options. Argv parsing and `--help` live in
/// the CLI adapter (`cli::commands::first_pr`), so this layer never imports it.
pub(crate) fn first_pr_with_options(mut options: FirstPrOptions) -> Result<(), String> {
    let command = options.command;
    let repo = repo_root()?;
    // A root that is not a directory cannot be analyzed: refuse (exit 2) before
    // the disclosure and before writing a recovery packet, so a mistyped path
    // does not read as a completed run. The recovery packet still serves roots
    // that exist but are not workspaces.
    if !resolve_path(&repo, &options.root).is_dir() {
        return Err(format!(
            "{command}: --root {} is not a directory, so nothing was written. Pass the repository root with `--root`, or run from inside the repository.",
            options.root
        ));
    }
    print_side_effect_disclosure(&repo, &options);

    let resolution = omitted_base_resolution(&repo, &options);
    // A missing packet is answered before a base failure (#4285): `--check`
    // never diffs, so a repository where no default base resolves still gets
    // the recovery, and that recovery demands the `--base` its write needs.
    if options.check {
        let root = resolve_path(&repo, &options.root);
        let root_recovery = root_preflight_recovery(&root, &options).is_some();
        let base_error = resolution.as_ref().and_then(|result| result.as_ref().err());
        check_packet_paths(&repo, &root, root_recovery, base_error, &options)?;
    }
    match resolution {
        Some(Ok(base)) => options.base = base,
        Some(Err(err)) => return Err(format!("{command}: {err}")),
        None => {}
    }
    if options.check {
        check_first_pr(&repo, &options)
    } else {
        if options.run_chain {
            run_missing_artifact_chain(&repo, &options)?;
        }
        write_first_pr(&repo, &options)
    }
}

/// `--run-chain` (#11720): execute the missing-artifact chain before the
/// ordinary composition. A root or Git preflight that already blocks gets no
/// analysis run for it; the recovery packet below records that state.
fn run_missing_artifact_chain(repo: &Path, options: &FirstPrOptions) -> Result<(), String> {
    let root = resolve_path(repo, &options.root);
    if let Some(selection) =
        root_preflight_recovery(&root, options).or_else(|| git_preflight_recovery(&root, options))
    {
        println!(
            "run-chain: not run; the root or Git preflight is blocked ({}). The start-here packet records the recovery.",
            selection.to_json()["state"].as_str().unwrap_or("blocked")
        );
        return Ok(());
    }
    match run_chain::plan_chain(&root, options)? {
        run_chain::ChainPlan::NotApplicable(reason) => {
            println!("run-chain: not run; {reason}.");
            Ok(())
        }
        run_chain::ChainPlan::Steps(steps) if steps.is_empty() => {
            println!("run-chain: nothing to run; the chain artifacts already exist.");
            Ok(())
        }
        run_chain::ChainPlan::Steps(steps) => run_chain::run_steps(&root, options, &steps),
    }
}

/// Resolve an omitted `--base` through the diff loader's authority (#3952,
/// RIPR-SPEC-0084) instead of assuming `origin/main`, which need not exist:
/// in a repository without `origin` the packet used to record a base that
/// was never analyzed.
///
/// Only a root that is a Git work tree is resolved. A missing root or a
/// non-repository keeps the placeholder so the root and Git preflights still
/// write their own recovery packets; those block before the base is used.
/// When the root is a work tree and nothing resolves, the result is the
/// loader's named error: the run fails with it rather than recording a
/// guessed base. `None` means nothing is resolved (explicit base, or a root
/// the preflights handle).
fn omitted_base_resolution(
    repo: &Path,
    options: &FirstPrOptions,
) -> Option<Result<String, String>> {
    if options.base_explicit {
        return None;
    }
    let root = resolve_path(repo, &options.root);
    if !root.is_dir() || git_worktree_available_with_ceiling(&root, None) != Ok(true) {
        return None;
    }
    Some(crate::analysis::resolve_effective_base(&root, None, None))
}

/// Print the side-effect and cost disclosure for the *resolved* invocation, so
/// `--check` (validate-only) and custom `--output-dir` runs report their actual
/// write behavior rather than always claiming the defaults. Rendered after
/// `parse_options` and before any filesystem write.
fn print_side_effect_disclosure(repo: &Path, options: &FirstPrOptions) {
    println!(
        "ripr {} - side effects and cost disclosure",
        options.command
    );
    if options.run_chain {
        print_run_chain_disclosure(&resolve_path(repo, &options.root), options);
        return;
    }
    // first-pr composes existing artifacts; it runs no analysis, so it has
    // no analysis cache or diff-sized runtime to disclose.
    println!("  cost class:      artifact composition only; runs no analysis");
    if options.check {
        println!("  writes to:       none (--check validates an existing start-here packet)");
    } else {
        println!(
            "  writes to:       {}/",
            options.out_dir.trim_end_matches('/')
        );
    }
    println!("  cache location:  none");
    println!("  git reads:       yes (base and head preflight)");
    println!("  network:         none");
    println!("  runtime hint:    seconds\n");
}

/// The `--run-chain` disclosure (#11720). Unlike the default, this
/// invocation runs analysis, so it says so and names what it writes.
fn print_run_chain_disclosure(root: &Path, options: &FirstPrOptions) {
    // Python and TypeScript roots without a Cargo manifest build the ledger
    // from one `ripr check` run, not from a repo-exposure scan or review cards.
    let (steps, first_artifact) = if uses_check_output_gap_ledger(root) {
        (
            "check run, gap ledger, review cards",
            options
                .check_output
                .as_deref()
                .unwrap_or(DEFAULT_CHECK_OUTPUT),
        )
    } else {
        (
            "repo-exposure scan, gap ledger, review cards",
            DEFAULT_REPO_EXPOSURE,
        )
    };
    println!(
        "  cost class:      runs analysis for each missing artifact ({steps}); scales with repository size"
    );
    println!(
        "  writes to:       each missing artifact ({first_artifact}, {}, {}) and {}/",
        options.gap_ledger,
        options.review_comments,
        options.out_dir.trim_end_matches('/')
    );
    println!("  cache location:  analysis caches as `ripr check`, under target/ripr/");
    println!("  git reads:       yes (base and head preflight, diff for the review cards)");
    println!("  network:         none");
    println!(
        "  runtime hint:    minutes on a large repository; steps whose artifact already exists are skipped\n"
    );
}

fn write_first_pr(repo: &Path, options: &FirstPrOptions) -> Result<(), String> {
    let root = resolve_path(repo, &options.root);
    let root_recovery = root_preflight_recovery(&root, options);
    let preflight_recovery = root_recovery
        .clone()
        .or_else(|| git_preflight_recovery(&root, options));
    let output_root = if root_recovery.is_some() { repo } else { &root };
    let packet_base = std::env::var(super::first_run_ledger::PACKET_BASE).ok();
    let path = resolve_path(&root, &options.gap_ledger);
    let transaction = if preflight_recovery.is_none()
        && (packet_base.is_some() || options.check_output.is_some())
    {
        super::first_run_ledger::check_output_path(&path, &root, true)?;
        super::first_run_ledger::Transaction::acquire(&path, &root)?
    } else {
        None
    };
    let mut selected;
    let options = if let (Some(owner), Some(base), None) =
        (&transaction, packet_base, &options.check_output)
    {
        selected = options.clone();
        selected.gap_ledger = owner
            .select(Path::new(&options.gap_ledger), &root, &base)?
            .to_str()
            .ok_or("invalid first-run ledger path; pass a UTF-8 path to --gap-ledger")?
            .to_owned();
        &selected
    } else {
        options
    };
    let packet = match preflight_recovery {
        Some(selection) => render_start_here_recovery_packet(&root, options, selection),
        None => {
            let check_digest =
                materialize_check_output_gap_ledger(&root, options, transaction.as_ref())?;
            let mut packet = render_start_here_packet(&root, options);
            if packet["status"] == "actionable"
                && packet["inputs"]["gap_ledger_sha256"].is_string()
                && let Some(digest) = check_digest
            {
                packet["inputs"]["check_output_text_sha256"] = Value::String(digest);
            }
            packet
        }
    };
    let out_dir = resolve_path(output_root, &options.out_dir);
    crate::output::file_write::create_output_dir(&out_dir, "--output-dir")?;
    let json_path = out_dir.join(START_HERE_JSON);
    let markdown_path = out_dir.join(START_HERE_MD);
    let json_text = serde_json::to_string_pretty(&packet)
        .map_err(|err| {
            format!(
                "failed to serialize {} packet: {err}. Report this error with the RIPR version and reproduction steps.",
                options.command
            )
        })?;
    crate::output::file_write::write(&json_path, format!("{json_text}\n").as_bytes())
        .map_err(|err| crate::output::file_write::write_failure_message(&json_path, &err))?;
    crate::output::file_write::write(
        &markdown_path,
        render_start_here_markdown_named(options.command, &packet).as_bytes(),
    )
    .map_err(|err| crate::output::file_write::write_failure_message(&markdown_path, &err))?;
    validate_start_here_packet(&json_path, &markdown_path, options.command)?;
    print!(
        "{}",
        start_here_cli_summary(options.command, &packet, &json_path, &markdown_path)
    );
    println!("Wrote {}", crate::output::path::human_path(&json_path));
    println!("Wrote {}", crate::output::path::human_path(&markdown_path));
    Ok(())
}

/// The packet `--check` validates lives under the root, or under the
/// invocation directory when the root failed its preflight (where the write
/// run puts that recovery packet). A missing packet file is the validate-only
/// recovery error, never a later preflight or base failure; `base_error` is
/// the default-base failure the suggested write would otherwise hit.
fn check_packet_paths(
    repo: &Path,
    root: &Path,
    root_recovery: bool,
    base_error: Option<&String>,
    options: &FirstPrOptions,
) -> Result<(PathBuf, PathBuf), String> {
    let output_root = if root_recovery { repo } else { root };
    let out_dir = resolve_path(output_root, &options.out_dir);
    let json_path = out_dir.join(START_HERE_JSON);
    let markdown_path = out_dir.join(START_HERE_MD);
    if !json_path.exists() || !markdown_path.exists() {
        return Err(first_pr_missing_packet_recovery_error(
            &json_path,
            &markdown_path,
            options,
            &out_dir,
            base_error.map(String::as_str),
        ));
    }
    Ok((json_path, markdown_path))
}

fn check_first_pr(repo: &Path, options: &FirstPrOptions) -> Result<(), String> {
    let command = options.command;
    let root = resolve_path(repo, &options.root);
    let root_recovery = root_preflight_recovery(&root, options);
    let (json_path, markdown_path) =
        check_packet_paths(repo, &root, root_recovery.is_some(), None, options)?;
    let preflight_recovery = root_recovery.or_else(|| git_preflight_recovery(&root, options));
    let current_preflight_no_action =
        matches!(&preflight_recovery, Some(Selection::NoAction { .. }));
    let packet = validate_start_here_packet(&json_path, &markdown_path, options.command)?;
    let out_dir = json_path.parent().ok_or_else(|| {
        format!(
            "{command} start-here packet {} is missing a parent directory. Report this error with the RIPR version and steps to reproduce it.",
            json_path.display()
        )
    })?;
    if let Some(detail) =
        start_here_version_stale_detail(&start_here_packet_version_freshness(&packet))
    {
        return Err(format!(
            "{command} start-here packet is {detail}; rerun `{}` before relying on it",
            first_pr_write_command(options, out_dir, false)
        ));
    }
    validate_current_preflight_recovery(&packet, &root, options, preflight_recovery)?;
    validate_selected_command_root(&packet, &root).map_err(|detail| {
        format!(
            "{command} start-here packet command context is stale or unavailable for the selected repository root: {detail}; rerun `{}` before relying on it",
            first_pr_write_command(options, out_dir, false)
        )
    })?;
    let requested_base = if options.base_explicit {
        options.base.as_str()
    } else {
        packet["inputs"]["base"].as_str().unwrap_or(&options.base)
    };
    let requested_range = Some((requested_base, options.head.as_str()));
    let resolve_input =
        |locator: &str| {
            let explicit = [
                options
                    .gap_ledger_explicit
                    .then_some(options.gap_ledger.as_str()),
                options.check_output.as_deref(),
            ];
            if let Some(path) = explicit.into_iter().flatten().find(|arg| {
                crate::output::first_useful_action::same_artifact_path(&root, locator, arg)
            }) {
                let path = resolve_path(&root, path);
                return path.is_file().then_some(path);
            }
            crate::output::first_useful_action::checkout_ledger_path(&root, locator)
        };
    if saved_python_repair_is_stale(&packet, &root, requested_range, resolve_input) {
        return Err(format!(
            "{command} --check: stale_evidence; the saved Python repair could not be confirmed for this checkout and revision range. Refresh the original check output, rebuild the gap ledger and rerun `{command}` before relying on it"
        ));
    }
    // Historical packets can already contain the old no-action projection.
    // `--check` must not validate that conclusion merely because its schema
    // and producer version are intact. This is validation only: do not run
    // analysis or rewrite the packet here.
    if packet.get("status").and_then(Value::as_str) == Some("no_action")
        && !current_preflight_no_action
    {
        let direct_check_output = packet
            .pointer("/inputs/check_output")
            .and_then(Value::as_str)
            .is_some();
        let ledger_path = string_path(&packet, &["inputs", "gap_ledger"])
            .ok_or_else(|| format!("{command} --check: no-action source ledger is unavailable; run `ripr {command}` again with the packet's original inputs, then rerun --check"))?;
        // Recomposing alone does not rebuild a standalone `--gap-ledger`
        // input, so the advice names the ledger and how each route restores it.
        let (ledger, ledger_digest) = read_json_with_digest(&resolve_path(&root, &ledger_path)).map_err(|_ledger_error| {
            format!("{command} --check: no-action source ledger is missing or malformed (`{ledger_path}`); regenerate or restore that file, then rerun --check. Rerunning `ripr {command}` with the packet's original --check-output rebuilds it; a ledger passed with --gap-ledger comes from `ripr reports gap-ledger` with its original inputs")
        })?;
        let recorded_digest = string_path(&packet, &["inputs", "gap_ledger_sha256"]).ok_or_else(|| format!(
            "{command} --check: source_currentness_unavailable; this historical no-action packet does not bind its source ledger bytes. Recompose it: run `ripr {command}` again with the packet's original inputs, then rerun --check",
        ))?;
        if recorded_digest != ledger_digest {
            return Err(format!(
                "{command} --check: stale_evidence; the no-action source ledger differs from the bytes used to compose the packet. Recompose it: run `ripr {command}` again with the packet's original inputs, then rerun --check"
            ));
        }
        let source_kind = string_path(&ledger, &["inputs", "source_kind"])
            .ok_or_else(|| format!("{command} --check: no-action source kind is unavailable; run `ripr {command}` again with the packet's original inputs, then rerun --check"))?;
        if direct_check_output || requires_no_action_source_limit(&ledger) {
            return Err(format!(
                "{command} --check: source_currentness_unavailable; this historical no-action packet cannot establish current source-corpus identity. Recompose it (run `ripr {command}` again with its original inputs) and inspect a fresh selected-workspace check; a fresh check alone cannot establish unavailable preview/mixed corpus provenance (#7452)."
            ));
        }
        if !matches!(source_kind.as_str(), "records" | "repo_exposure") {
            return Err(format!(
                "{command} --check: no-action source kind is unrecognized; run `ripr {command}` again with the packet's original inputs, then rerun --check"
            ));
        }
    }
    print!(
        "{}",
        start_here_cli_summary(options.command, &packet, &json_path, &markdown_path)
    );
    // A valid packet can still record a fail-closed state (wrong root, missing,
    // stale or malformed artifacts). `--check` is the gate, so it must not
    // pass such a packet (#7373); write mode still exits 0 because it wrote
    // the packet it was asked to compose.
    if packet.get("status").and_then(Value::as_str) == Some("blocked") {
        let state = packet["selected"]["output_state"]
            .as_str()
            .unwrap_or("blocked");
        return Err(format!(
            "{command} --check: the start-here packet is current but records the blocked state `{state}`; follow its safe next action before repair work ({})",
            json_path.display()
        ));
    }
    println!("First PR start-here packet ok: {}", json_path.display());
    Ok(())
}

fn first_pr_missing_packet_recovery_error(
    json_path: &Path,
    markdown_path: &Path,
    options: &FirstPrOptions,
    out_dir: &Path,
    base_error: Option<&str>,
) -> String {
    let command = options.command;
    let missing = if !json_path.exists() {
        json_path
    } else {
        markdown_path
    };
    // Render the already-resolved locations: the suggested command must
    // reproduce the exact directory `--check` validated, even when pasted
    // from a different working directory, and paths render with stable
    // separators on every host.
    let mut message = format!(
        "{command} --check validates an existing start-here packet; it does not create one.\n\nMissing:\n  {}\n\nCreate and validate it with:\n  {}",
        display_path(missing),
        first_pr_write_command(options, out_dir, base_error.is_some())
    );
    // Without a resolvable default base the write needs an explicit one; the
    // placeholder is never filled with a guess (#4285).
    if let Some(err) = base_error {
        message.push_str(&format!(
            "\n\nReplace <ref> with the branch or commit this PR is based on: {err}"
        ));
    }
    message
}

fn first_pr_write_command(options: &FirstPrOptions, out_dir: &Path, base_required: bool) -> String {
    let mut parts = vec![
        "ripr".to_string(),
        options.command.to_string(),
        "--root".to_string(),
        shell_arg(&options.command_root()),
    ];
    // An omitted base stays omitted when the write run can resolve it through
    // the diff loader (#3952); rendering a default here would be a guess. When
    // nothing resolves, the command names the `--base` the user must supply.
    if options.base_explicit {
        parts.push("--base".to_string());
        parts.push(shell_arg(&options.base));
    } else if base_required {
        parts.push("--base".to_string());
        parts.push("<ref>".to_string());
    }
    parts.push("--head".to_string());
    parts.push(shell_arg(&options.head));
    if let Some(check_output) = &options.check_output {
        parts.push("--check-output".to_string());
        parts.push(shell_arg(check_output));
    }
    if options.gap_ledger_explicit {
        parts.push("--gap-ledger".to_string());
        parts.push(shell_arg(&options.gap_ledger));
    }
    parts.push("--output-dir".to_string());
    parts.push(shell_arg(&display_path(out_dir)));
    parts.join(" ")
}

fn validate_current_preflight_recovery(
    packet: &Value,
    root: &Path,
    options: &FirstPrOptions,
    preflight_recovery: Option<Selection>,
) -> Result<(), String> {
    let command = options.command;
    let Some(selection) = preflight_recovery else {
        return Ok(());
    };
    let expected = render_start_here_recovery_packet(root, options, selection);
    if packet.get("status") == expected.get("status")
        && packet.get("selected") == expected.get("selected")
    {
        return Ok(());
    }
    Err(format!(
        "{command} start-here packet is stale for current root/git preflight; rerun `ripr {command} --root {} --base {} --head {}` before relying on it",
        shell_arg(&options.command_root()),
        shell_arg(&options.base),
        shell_arg(&options.head)
    ))
}

fn render_start_here_packet(root: &Path, options: &FirstPrOptions) -> Value {
    let gap_path = resolve_path(root, &options.gap_ledger);
    let mut warnings = Vec::new();
    let (selection, ledger_digest) = match read_json_with_digest(&gap_path) {
        Ok((gap_ledger, digest)) => (
            select_from_gap_ledger(&gap_ledger, root, options),
            Some(digest),
        ),
        Err(ArtifactReadError::Missing) => (missing_gap_ledger_selection(root, options), None),
        Err(ArtifactReadError::Malformed(message)) if options.gap_ledger_explicit => (
            Selection::Blocked {
                state: "malformed_artifact".to_string(),
                message: format!(
                    "The gap decision ledger could not be parsed: {message}. Choose a new output path for the regenerated ledger and pass that path with --gap-ledger on your next run. Leave the original file unchanged."
                ),
                next_command: None,
                reason_code: None,
                withhold_gap_ledger_regeneration: true,
            },
            None,
        ),
        Err(ArtifactReadError::Malformed(message)) => (
            Selection::blocked(
                "malformed_artifact",
                format!("The gap decision ledger could not be parsed: {message}"),
                Some(format!(
                    "Regenerate the gap ledger with `{}` before assigning repair work.",
                    regenerate_gap_ledger_command(root, options)
                )),
            ),
            None,
        ),
    };
    if let Some(warning) = selection.warning() {
        warnings.push(warning);
    }
    let preflight = options.preflight.then(|| first_pr_preflight(root, options));
    if let Some(preflight) = &preflight {
        warnings.extend(preflight.warnings());
    }

    let bind_ledger = matches!(&selection, Selection::NoAction { .. })
        || matches!(&selection, Selection::TopGap(gap)
            if gap.language.as_deref() == Some("python") && gap.source_artifact == options.gap_ledger);
    let mut packet =
        render_start_here_packet_with_selection(root, options, selection, warnings, preflight);
    if bind_ledger && let Some(digest) = ledger_digest {
        packet["inputs"]["gap_ledger_sha256"] = Value::String(digest);
    }
    packet
}

/// A saved Python ledger repair can outlive both its input ledger and the
/// checkout it described. Validate the same bytes that supplied the selection.
pub(super) fn saved_python_repair_is_stale(
    packet: &Value,
    root: &Path,
    requested_range: Option<(&str, &str)>,
    resolve_input: impl Fn(&str) -> Option<PathBuf>,
) -> bool {
    let selected = &packet["selected"];
    let inputs = &packet["inputs"];
    if packet["status"] != "actionable" || selected["language"] != "python" {
        return false;
    }
    let Some(path) = inputs["gap_ledger"].as_str() else {
        return true;
    };
    let Some(source) = selected["source_artifact"].as_str() else {
        return true;
    };
    if !crate::output::first_useful_action::same_artifact_path(root, source, path) {
        // A real review-card selection has its own source and currentness contract.
        return !inputs["review_comments"].as_str().is_some_and(|comments| {
            crate::output::first_useful_action::same_artifact_path(root, source, comments)
        });
    }
    let Some(path) = resolve_input(path) else {
        return true;
    };
    let Ok((ledger, digest)) = read_json_with_digest(&path) else {
        return true;
    };
    // Older non-check-output ledgers retain their existing display contract.
    if inputs["gap_ledger_sha256"].is_null() && !is_check_output_derived(&ledger) {
        return false;
    }
    if inputs["gap_ledger_sha256"].as_str() != Some(digest.as_str()) {
        return true;
    }
    if !is_check_output_derived(&ledger) {
        return false;
    }
    let (Some(base), Some(head)) = (inputs["base"].as_str(), inputs["head"].as_str()) else {
        return true;
    };
    if let Some((requested_base, requested_head)) = requested_range
        && (crate::agent::artifact::resolve_commit_rev(root, requested_base)
            .ok()
            .as_deref()
            != ledger["check_output_provenance"]["base_commit"].as_str()
            || crate::agent::artifact::resolve_commit_rev(root, requested_head)
                .ok()
                .as_deref()
                != ledger["check_output_provenance"]["head"]["commit"].as_str())
    {
        return true;
    }
    let range = Some((base, head));
    if let Some(check) = inputs["check_output"].as_str() {
        let Some(check) = resolve_input(check) else {
            return true;
        };
        let Ok(text) = crate::bounded_input::read_artifact_text(check) else {
            return true;
        };
        // Direct materialization records the CLI root spelling (often ".").
        // The original check still has to bind this checkout by absolute root.
        if ledger["root"] != packet["root"]
            || inputs["check_output_text_sha256"] != text_digest(&text)
        {
            return true;
        }
        let row = gap_records(&ledger)
            .into_iter()
            .find(is_first_run_repairable_gap);
        return row.is_none_or(|row| {
            row["gap_id"] != selected["gap_id"]
                || crate::output::first_useful_action::current_record_subject(
                    &ledger, root, row, range,
                )
                .is_none()
        });
    }
    crate::output::first_useful_action::current_python_gap(&ledger, root, range)
        .is_none_or(|row| row["gap_id"] != selected["gap_id"])
}

fn render_start_here_recovery_packet(
    root: &Path,
    options: &FirstPrOptions,
    mut selection: Selection,
) -> Value {
    // A root or Git failure bypasses the ledger read. An explicit input is
    // therefore unverified and must not become a regeneration destination.
    if options.gap_ledger_explicit
        && options.check_output.is_none()
        && !options.run_chain
        && let Selection::Blocked {
            message,
            withhold_gap_ledger_regeneration,
            ..
        } = &mut selection
    {
        *withhold_gap_ledger_regeneration = true;
        message.push_str(" The supplied gap decision ledger was not inspected. Leave it unchanged. If it needs regeneration, choose a new output path and pass it with --gap-ledger.");
    }
    let mut warnings = selection.warning().into_iter().collect::<Vec<_>>();
    let preflight = options.preflight.then(|| first_pr_preflight(root, options));
    if let Some(preflight) = &preflight {
        warnings.extend(preflight.warnings());
    }
    render_start_here_packet_with_selection(root, options, selection, warnings, preflight)
}

fn render_start_here_packet_with_selection(
    root: &Path,
    options: &FirstPrOptions,
    selection: Selection,
    warnings: Vec<String>,
    preflight: Option<FirstPrPreflight>,
) -> Value {
    let mut artifacts = Vec::new();
    if let Some(check_output) = options.check_output.as_deref() {
        artifacts.push(artifact_status(
            root,
            "check_output",
            "Check output",
            check_output,
            (!selection.is_unbound_no_action_limit()
                || direct_check_output_bound_to_root(root, options))
            .then(|| {
                format!(
                    "ripr check --root {} --base {} --json > {}",
                    shell_arg(&options.command_root()),
                    shell_arg(&options.base),
                    options.anchored_arg(check_output)
                )
            }),
        ));
    }
    artifacts.extend([
        artifact_status(
            root,
            "gap_ledger",
            "Gap decision ledger",
            &options.gap_ledger,
            selection.gap_ledger_regeneration_command(root, options),
        ),
        artifact_status(
            root,
            "first_action",
            "First useful action",
            &options.first_action,
            Some(format!(
                "ripr first-action --root {} --gap-ledger {} --out {} --out-md {}",
                shell_arg(&options.command_root()),
                options.anchored_arg(&options.gap_ledger),
                options.anchored_arg(&options.first_action),
                options.anchored_arg(&with_extension(&options.first_action, "md"))
            )),
        ),
        artifact_status(
            root,
            "review_comments",
            "PR repair cards",
            &options.review_comments,
            Some(review_comments_regeneration_command(root, options)),
        ),
        artifact_status(
            root,
            "agent_packet",
            "Agent repair packet",
            &options.agent_packet,
            selection.agent_packet_command(),
        ),
        artifact_status(
            root,
            "gate_decision",
            "Gate decision",
            &options.gate_decision,
            Some(format!(
                "ripr gate evaluate --gap-ledger {} --out {} --out-md {}",
                options.anchored_arg(&options.gap_ledger),
                options.anchored_arg(&options.gate_decision),
                options.anchored_arg(&with_extension(&options.gate_decision, "md"))
            )),
        ),
    ]);

    let mut inputs = json!({
        "gap_ledger": options.gap_ledger,
        "base": options.base,
        "head": options.head,
        "first_action": options.first_action,
        "review_comments": options.review_comments,
        "agent_packet": options.agent_packet,
        "gate_decision": options.gate_decision,
        "receipts_dir": options.receipts_dir
    });
    if let Some(check_output) = options.check_output.as_deref()
        && let Some(inputs) = inputs.as_object_mut()
    {
        inputs.insert(
            "check_output".to_string(),
            Value::String(check_output.to_string()),
        );
    }

    let mut selected = selection.to_json();
    // The repo-exposure report, gap ledger and PR repair cards form one Rust
    // recovery chain. Keep the primary recovery route, but disclose every
    // later missing input in dependency order now (#3905) instead of making
    // the operator discover each on the next invocation. This reads artifact
    // presence only; it runs no analysis. Other artifact rows are optional
    // until a particular selection needs them.
    // The chain only applies to missing-artifact selections: any other
    // selection has no `artifact` id and falls through to the empty arm.
    let chain: &[&str] = match selected["artifact"]["id"].as_str() {
        Some("repo_exposure") => &["gap_ledger", "review_comments"],
        Some("gap_ledger") => &["review_comments"],
        _ => &[],
    };
    if !chain.is_empty() && !uses_check_output_gap_ledger(root) {
        let also_missing = chain
            .iter()
            .filter_map(|id| {
                artifacts
                    .iter()
                    .find(|artifact| artifact["id"] == *id && artifact["status"] == "missing")
            })
            .map(|artifact| {
                let mut entry = json!({
                    "id": artifact["id"],
                    "label": artifact["label"],
                    "path": artifact["path"],
                    "regeneration_command": artifact["regeneration_command"]
                });
                // The cards are only consulted when the ledger names no
                // repair start, so say so instead of implying a fixed step.
                if artifact["id"] == "review_comments" {
                    entry["needed_when"] = json!("the gap ledger names no repair start");
                }
                entry
            })
            .collect::<Vec<_>>();
        if !also_missing.is_empty() {
            selected["also_missing"] = Value::Array(also_missing);
        }
    }

    let mut packet = json!({
        "schema_version": SCHEMA_VERSION,
        "tool": "ripr",
        "kind": "first_pr_start_here",
        "ripr_version": producing_ripr_version(),
        "status": selection.status(),
        "posture": "advisory",
        "root": options.root,
        "inputs": inputs,
        "selected": selected,
        "commands": selection.commands_json(root, options),
        "artifacts": artifacts,
        "authority": {
            "status": "advisory",
            "gate_decision": options.gate_decision,
            "boundary": "Pass/fail authority remains with explicit gate-decision artifacts when configured; this first-run packet does not gate."
        },
        "warnings": warnings,
        "limits": [
            "Composes explicit RIPR artifacts only.",
            "Does not run hidden analysis.",
            "Does not edit source or generate tests.",
            "Does not run mutation testing.",
            "Does not change CI blocking or gate policy."
        ]
    });
    if let Some(preflight) = preflight {
        packet["preflight"] = preflight.to_json();
    }
    packet
}

/// The derived `--gap-ledger` file needs its parent directory. A file in the
/// way (or an unwritable location) is a wrong `--gap-ledger` value, so the
/// refusal names the flag and the fix instead of a bare OS error.
fn create_gap_ledger_parent(parent: &Path) -> Result<(), String> {
    fs::create_dir_all(parent).map_err(|err| {
        format!(
            "first-pr --gap-ledger directory {} cannot be created: {}; pass a --gap-ledger \
             path whose parent is a writable directory (or can be created as one)",
            crate::output::path::human_path(parent),
            crate::bounded_input::read_failure_detail(&err)
        )
    })
}

fn text_digest(text: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(text.as_bytes()))
}

fn materialize_check_output_gap_ledger(
    root: &Path,
    options: &FirstPrOptions,
    transaction: Option<&super::first_run_ledger::Transaction>,
) -> Result<Option<String>, String> {
    let Some(check_output) = options.check_output.as_deref() else {
        return Ok(None);
    };
    let check_output_path = resolve_path(root, check_output);
    let contents = crate::bounded_input::read_artifact_text(&check_output_path).map_err(|err| {
        format!(
            "{} --check-output {} {}",
            options.command,
            check_output_path.display(),
            crate::bounded_input::unreadable_input_phrase(
                &err,
                "pass the file written by `ripr check --json`"
            )
        )
    })?;
    let digest = text_digest(&contents);
    let mut report = crate::output::gap_decision_ledger::build_gap_decision_ledger_report(
        crate::output::gap_decision_ledger::GapDecisionLedgerInput {
            root: options.root.clone(),
            generated_at: "first-pr-check-output".to_string(),
            source_kind:
                crate::output::gap_decision_ledger::GapDecisionLedgerSourceKind::CheckOutput,
            records_path: check_output.to_string(),
            records_json: Ok(contents),
        },
    );
    crate::output::gap_decision_ledger::stamp_gap_decision_ledger_source_subject(
        &mut report,
        root,
    )?;
    let json = crate::output::gap_decision_ledger::render_gap_decision_ledger_json(&report)?;
    let markdown = crate::output::gap_decision_ledger::render_gap_decision_ledger_markdown(&report);
    let gap_ledger_path = resolve_path(root, &options.gap_ledger);
    if let Some(parent) = gap_ledger_path.parent() {
        create_gap_ledger_parent(parent)?;
    }
    if let Some(owner) = transaction {
        owner.begin(&gap_ledger_path, json.as_bytes(), None)?;
    }
    crate::output::file_write::write(&gap_ledger_path, json.as_bytes())
        .map_err(|err| crate::output::file_write::write_failure_message(&gap_ledger_path, &err))?;
    let gap_ledger_markdown = resolve_path(root, &with_extension(&options.gap_ledger, "md"));
    if let Some(parent) = gap_ledger_markdown.parent() {
        create_gap_ledger_parent(parent)?;
    }
    crate::output::file_write::write(&gap_ledger_markdown, markdown.as_bytes()).map_err(|err| {
        crate::output::file_write::write_failure_message(&gap_ledger_markdown, &err)
    })?;
    if let Some(owner) = transaction {
        owner.finish(json.as_bytes(), None)?;
    }
    Ok(Some(digest))
}

fn missing_base_command(options: &FirstPrOptions) -> String {
    let command = options.command;
    options.base.strip_prefix("origin/")
        .filter(|branch| !branch.trim().is_empty())
        .map(|branch| {
            format!(
                "git fetch origin -- {}; then rerun `ripr {command} --root {} --base {} --head {}`.",
                shell_arg(&base_fetch_refspec(branch)),
                shell_arg(&options.command_root()),
                shell_arg(&options.base),
                shell_arg(&options.head)
            )
        })
        .unwrap_or_else(|| {
            format!(
                "Fetch or choose a local base ref, then rerun `ripr {command} --root {} --base {} --head {}`.",
                shell_arg(&options.command_root()),
                shell_arg(&options.base),
                shell_arg(&options.head)
            )
        })
}

fn git_args(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_string()).collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CommandOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl CommandOutput {
    fn success(&self) -> bool {
        matches!(self.code, Some(0))
    }
}

/// Cooperative deadline for the first-pr git probes (#4363): revision,
/// worktree and ref questions that must not pin the command on a hung git.
const FIRST_PR_GIT_DEADLINE: Duration = Duration::from_mins(1);

/// Deadline for the diff-range probes, which walk the whole range and can
/// take far longer than a revision probe on a large pull request.
const FIRST_PR_GIT_DIFF_DEADLINE: Duration = Duration::from_mins(5);

fn run_git(root: &Path, args: &[String]) -> Result<CommandOutput, String> {
    let deadline = if args.first().map(String::as_str) == Some("diff") {
        FIRST_PR_GIT_DIFF_DEADLINE
    } else {
        FIRST_PR_GIT_DEADLINE
    };
    run_git_within(root, args, deadline)
}

/// [`run_git`] with the deadline as a parameter, so a test can prove the
/// deadline reaches the shared git runner.
fn run_git_within(
    root: &Path,
    args: &[String],
    deadline: Duration,
) -> Result<CommandOutput, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = crate::git::run_git_output_with_deadline(root, &args, Some(deadline))?;
    Ok(CommandOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    })
}

fn command_problem(summary: &str, output: &CommandOutput, fallback: &str) -> String {
    let detail = output
        .stderr
        .trim()
        .lines()
        .next()
        .or_else(|| output.stdout.trim().lines().next())
        .filter(|line| !line.trim().is_empty());
    match detail {
        Some(detail) => format!("{summary} {detail}"),
        None => fallback.to_string(),
    }
}

fn root_preflight_recovery(root: &Path, options: &FirstPrOptions) -> Option<Selection> {
    if !root.is_dir() {
        return Some(Selection::blocked(
            "wrong_root",
            format!(
                "The first-pr root `{}` is not a directory. Pass an existing Rust/Cargo workspace with `--root` before assigning repair work.",
                options.root
            ),
            Some(doctor_command(&options.command_root())),
        ));
    }
    if !root.join("Cargo.toml").is_file() {
        if preview_project(root).is_some() {
            return None;
        }
        // `doctor` detects TypeScript or JavaScript from a `package.json` or
        // shallow source files, but the no-config rule above enables the
        // adapter from a supported project marker, detectable source, or a
        // `package.json` beside JavaScript or TypeScript source at the root or
        // in `src`/`test`/`tests` (`package.json` alone is deliberately not a
        // marker). The root is the right one in that case, so name the
        // missing marker instead of calling it a wrong root and looping back
        // to `doctor` (#10713). A root `doctor` also detects as Python keeps
        // `wrong_root` (its `package.json` is likely tooling), and Rust below
        // the root still means a wrong root.
        let doctor_languages = crate::config::language_detection::detect_languages(root);
        let doctor_javascript = doctor_languages.contains(&LanguageId::JavaScript);
        if LanguageId::TypeScript.is_available()
            && (doctor_javascript || doctor_languages.contains(&LanguageId::TypeScript))
            && !doctor_languages.contains(&LanguageId::Python)
            && !doctor_languages.contains(&LanguageId::Rust)
            && !crate::analysis::workspace_has_rust_source(root)
        {
            let (kind, marker) = if doctor_javascript {
                ("JavaScript", "jsconfig.json")
            } else {
                ("TypeScript", "tsconfig.json")
            };
            let project_markers = TYPESCRIPT_PROJECT_MARKERS.join("` or `");
            return Some(Selection::blocked_with_reason(
                "blocked_artifact",
                "typescript_project_marker_missing",
                format!(
                    "The first-pr root `{}` looks like a {kind} project, but first-pr needs a `{project_markers}` at the root, or a `package.json` with JavaScript or TypeScript files at the root or under `src/`, `test/` or `tests/`; a `package.json` alone is not enough. This root is not necessarily wrong: add a `{marker}` (an empty `{{}}` is enough) and rerun `ripr first-pr`.",
                    options.root
                ),
                None,
            ));
        }
        // A Go or Java repository is the right root; sending it to `--root`
        // and doctor loops. Name the languages ripr cannot analyze instead.
        // Rust or preview source below the root (a nested crate) means the
        // root really is wrong, so that case keeps `wrong_root`.
        let analyzable_below = crate::analysis::workspace_has_rust_source(root)
            || !crate::analysis::workspace_preview_language_files(root).is_empty();
        let unanalyzed = crate::analysis::workspace_unanalyzed_source_languages(root);
        if !analyzable_below && !unanalyzed.is_empty() {
            let found = unanalyzed
                .iter()
                .map(|(language, count)| format!("{language} ({count} file(s))"))
                .collect::<Vec<_>>()
                .join(", ");
            return Some(Selection::no_action(
                "no_action",
                format!(
                    "The first-pr root `{}` has {found} source and no Rust, Python or TypeScript project. ripr does not analyze these languages, so there is no gap to assign; review their changes with their own tests.",
                    options.root
                ),
                0,
            ));
        }
        // #15573: Python packages below a root whose `ripr.toml` does not
        // enable Python are named, instead of reporting that no markers
        // exist. The hint names the two routes `ripr check` itself accepts.
        let nested = crate::config::language_detection::nested_python_packages_unclaimed(root);
        if !nested.is_empty() {
            let names = nested
                .iter()
                .map(|package| format!("`{}`", package.display()))
                .collect::<Vec<_>>()
                .join(", ");
            return Some(Selection::blocked(
                "wrong_root",
                format!(
                    "The first-pr root `{}` has no Cargo.toml and no Python or TypeScript project markers at the root, but Python packages were found below it: {names}. Pass the package with the changes as `--root`, or enable Python for this root with `[languages] enabled = [\"python\"]` in its ripr.toml, then rerun `ripr check` and `ripr first-pr`.",
                    options.root
                ),
                Some(doctor_command(&options.command_root())),
            ));
        }
        return Some(Selection::blocked(
            "wrong_root",
            format!(
                "The first-pr root `{}` is not a Rust/Cargo workspace because Cargo.toml is missing, and no Python or TypeScript project markers were found. Pass the repository root with `--root` before assigning repair work.",
                options.root
            ),
            Some(doctor_command(&options.command_root())),
        ));
    }
    None
}

fn git_preflight_recovery(root: &Path, options: &FirstPrOptions) -> Option<Selection> {
    match git_worktree_available_with_ceiling(root, options.git_ceiling.as_deref()) {
        Ok(true) => {}
        Ok(false) => {
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr root `{}` is not a git worktree. Run setup checks before assigning repair work.",
                    options.root
                ),
                Some(doctor_command(&options.command_root())),
            ));
        }
        Err(message) => {
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr git preflight could not run for root `{}`: {message}. Run setup checks before assigning repair work.",
                    options.root
                ),
                Some(doctor_command(&options.command_root())),
            ));
        }
    }

    match git_rev_exists(root, &options.base) {
        Ok(true) => {}
        Ok(false) => {
            // A shallow clone (actions/checkout's default `fetch-depth: 1`)
            // is a likely cause in CI: the base branch is usually not
            // fetched. A mistyped `--base` lands here too, so the wording
            // stays conditional. The command fetches the base branch with
            // full history; a bare `fetch --unshallow` would not create
            // `origin/<base>` in a single-branch clone.
            if crate::analysis::is_shallow_repository(root, None) {
                return Some(Selection::blocked(
                    "blocked_artifact",
                    format!(
                        "The first-pr base `{}` does not resolve to a commit. This is a shallow clone, which usually means the base branch was not fetched (in GitHub Actions, set `fetch-depth: 0` on actions/checkout); if you passed `--base`, also check its spelling. Fix the base before assigning repair work.",
                        options.base
                    ),
                    Some(fetch_base_deep_command(options)),
                ));
            }
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr base `{}` does not resolve to a commit. Fetch the base ref or pass a valid `--base` before assigning repair work.",
                    options.base
                ),
                Some(fetch_base_command(options)),
            ));
        }
        Err(message) => {
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr base `{}` could not be checked: {message}. Run setup checks before assigning repair work.",
                    options.base
                ),
                Some(doctor_command(&options.command_root())),
            ));
        }
    }

    match git_rev_exists(root, &options.head) {
        Ok(true) => {}
        Ok(false) => {
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr head `{}` does not resolve to a commit. Pass a valid `--head` before assigning repair work.",
                    options.head
                ),
                Some(verify_ref_command(options, &options.head)),
            ));
        }
        Err(message) => {
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr head `{}` could not be checked: {message}. Run setup checks before assigning repair work.",
                    options.head
                ),
                Some(doctor_command(&options.command_root())),
            ));
        }
    }

    if let Err(message) = git_diff_range_valid(root, &options.base, &options.head) {
        // #4538: a range with no merge base names its cause (shallow clone or
        // unrelated histories) like `ripr check` does, and a shallow clone's
        // next command is the unshallow repair, not the same failing diff.
        if message.contains("no merge base") {
            let (diagnosis, shallow) =
                crate::analysis::no_merge_base_diagnosis(root, &options.base, &options.head, None);
            let command = if shallow {
                unshallow_command(options)
            } else {
                diff_range_command(options)
            };
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr diff range `{}...{}` has no merge base: {diagnosis}",
                    options.base, options.head
                ),
                Some(command),
            ));
        }
        return Some(Selection::blocked(
            "blocked_artifact",
            format!(
                "The first-pr diff range `{}...{}` could not be checked: {message}. Refresh the base/head inputs before assigning repair work.",
                options.base, options.head
            ),
            Some(diff_range_command(options)),
        ));
    }

    None
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Selection {
    TopGap(Box<TopGapSelection>),
    MissingArtifact {
        id: String,
        label: String,
        path: String,
        regeneration_command: String,
        // Boxed to keep the variant small: CommandSpec is a wide struct
        // and `Selection` is matched by value on the render paths.
        command_spec: Option<Box<CommandSpec>>,
    },
    Blocked {
        state: String,
        message: String,
        next_command: Option<String>,
        reason_code: Option<String>,
        withhold_gap_ledger_regeneration: bool,
    },
    NoAction {
        state: String,
        reason: String,
        records_total: usize,
    },
}

impl Selection {
    fn missing_artifact(
        id: &str,
        label: &str,
        path: &str,
        regeneration_command: String,
        command_spec: Option<CommandSpec>,
    ) -> Self {
        Self::MissingArtifact {
            id: id.to_string(),
            label: label.to_string(),
            path: path.to_string(),
            regeneration_command,
            command_spec: command_spec.map(Box::new),
        }
    }

    fn blocked(state: &str, message: String, next_command: Option<String>) -> Self {
        Self::Blocked {
            state: state.to_string(),
            message,
            next_command,
            reason_code: None,
            withhold_gap_ledger_regeneration: false,
        }
    }

    fn blocked_with_reason(
        state: &str,
        reason_code: &str,
        message: String,
        next_command: Option<String>,
    ) -> Self {
        Self::Blocked {
            state: state.to_string(),
            message,
            next_command,
            reason_code: Some(reason_code.to_string()),
            withhold_gap_ledger_regeneration: false,
        }
    }

    fn no_action(state: &str, reason: String, records_total: usize) -> Self {
        Self::NoAction {
            state: state.to_string(),
            reason,
            records_total,
        }
    }

    fn status(&self) -> &'static str {
        match self {
            Self::TopGap(_) => "actionable",
            Self::MissingArtifact { .. } | Self::Blocked { .. } => "blocked",
            Self::NoAction { .. } => "no_action",
        }
    }

    fn warning(&self) -> Option<String> {
        match self {
            Self::MissingArtifact { label, path, .. } => {
                Some(format!("{label} is missing: {path}"))
            }
            Self::Blocked { message, .. } => Some(message.clone()),
            Self::TopGap(_) | Self::NoAction { .. } => None,
        }
    }

    fn is_unbound_no_action_limit(&self) -> bool {
        matches!(self, Self::Blocked { reason_code: Some(code), .. }
        if matches!(
            code.as_str(),
            "check_output_wrong_root"
                | "check_output_relative_root"
                | "source_currentness_unavailable"
        ))
    }

    fn agent_packet_command(&self) -> Option<String> {
        let Self::TopGap(top_gap) = self else {
            return None;
        };
        top_gap.agent_packet_command.clone()
    }

    fn gap_ledger_regeneration_command(
        &self,
        root: &Path,
        options: &FirstPrOptions,
    ) -> Option<String> {
        // The normal generator writes to the selected ledger path, so it
        // cannot be offered for an explicitly supplied malformed or unread input.
        (!self.is_unbound_no_action_limit()
            && !matches!(
                self,
                Self::Blocked {
                    withhold_gap_ledger_regeneration: true,
                    ..
                }
            ))
        .then(|| regenerate_gap_ledger_command(root, options))
    }

    fn commands_json(&self, root: &Path, options: &FirstPrOptions) -> Value {
        let mut commands = Map::new();
        if let Some(command) = self.gap_ledger_regeneration_command(root, options) {
            commands.insert("regenerate_gap_ledger".to_string(), Value::String(command));
        }
        match self {
            Self::TopGap(top_gap) => {
                if let Some(command) = &top_gap.agent_packet_command {
                    commands.insert("agent_packet".to_string(), Value::String(command.clone()));
                }
                // The review card's repair start stays on `selected` only: the
                // editor's first-pr projection fails the whole packet closed on
                // a `commands` value outside its allowlist, and `agent repair`
                // is not on it.
                // The carried analysis-outcome step also stays in selected
                // metadata and Markdown: `ripr check` is outside that editor
                // allowlist. Do not make an otherwise usable packet unsafe.
                commands.insert(
                    "verify".to_string(),
                    Value::String(top_gap.verify_command.clone()),
                );
                commands.insert(
                    "receipt".to_string(),
                    Value::String(top_gap.receipt_command.clone()),
                );
            }
            Self::MissingArtifact {
                regeneration_command,
                ..
            } => {
                commands.insert(
                    "next".to_string(),
                    Value::String(regeneration_command.clone()),
                );
            }
            Self::Blocked { next_command, .. } => {
                if let Some(command) = next_command {
                    commands.insert("next".to_string(), Value::String(command.clone()));
                }
            }
            Self::NoAction { .. } => {}
        }
        Value::Object(commands)
    }

    fn to_json(&self) -> Value {
        match self {
            Self::TopGap(top_gap) => top_gap.to_json(),
            Self::MissingArtifact {
                id,
                label,
                path,
                regeneration_command,
                command_spec,
            } => {
                // FIX #1617 slice 2: the typed spec is additive beside the
                // legacy string; the `commands` map stays string-only.
                let mut value = json!({
                    "state": "missing_artifact",
                    "output_state": normalize_start_here_output_state("missing_artifact"),
                    "artifact": {
                        "id": id,
                        "label": label,
                        "path": path
                    },
                    "next_action": "regenerate_missing_artifact",
                    "regeneration_command": regeneration_command
                });
                if let Some(spec) = command_spec
                    && let Ok(spec_value) = serde_json::to_value(spec)
                {
                    value["regeneration_command_spec"] = spec_value;
                }
                value
            }
            Self::Blocked {
                state,
                message,
                next_command,
                reason_code,
                ..
            } => {
                let mut value = json!({
                    "state": state,
                    "output_state": normalize_start_here_output_state(state),
                    "message": message,
                    "next_command": next_command
                });
                if let Some(reason_code) = reason_code {
                    value["reason_code"] = Value::String(reason_code.clone());
                }
                value
            }
            Self::NoAction {
                state,
                reason,
                records_total,
            } => json!({
                "state": state,
                "output_state": normalize_start_here_output_state(state),
                "reason": reason,
                "records_total": records_total
            }),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TopGapSelection {
    gap_id: String,
    canonical_gap_id: Option<String>,
    language: Option<String>,
    language_status: Option<String>,
    kind: String,
    source_artifact: String,
    changed_behavior: Option<String>,
    current_evidence_strength: String,
    missing_discriminator: String,
    focused_proof_intent: String,
    why: String,
    repair_route: String,
    target_file: Option<String>,
    related_test: Option<String>,
    suggested_assertion: Option<String>,
    anchor_file: Option<String>,
    anchor_line: Option<u64>,
    anchor_owner: Option<String>,
    dedupe_fingerprint: Option<String>,
    analysis_outcome_command: Option<String>,
    verify_command: String,
    receipt_command: String,
    /// Human-only shell forms; never execution or receipt identity authority.
    command_context: Option<Value>,
    /// `None` for a review-card selection: its carried receipt command names
    /// its own output, and first-pr does not parse commands for paths.
    receipt_path: Option<String>,
    receipt_command_source: String,
    receipt_state: Option<String>,
    static_limit_kind: Option<String>,
    static_limit_detail: Option<String>,
    /// `None` for a review-card selection: `agent packet --gap-id` resolves
    /// ledger gaps, and the card is not one of them.
    agent_packet_command: Option<String>,
    /// The review card's `llm_guidance.repair_command`, carried unchanged
    /// (#3906). Ledger selections never carry one: first-pr does not build
    /// `agent repair` from a gap id, probe id, or seam id.
    repair_command: Option<String>,
    /// The static re-check after verify on the check-output route: rerun
    /// check over the working tree and compare it with the check report the
    /// gap came from. `None` when that report is absent or a repair start
    /// carries its own after phase.
    static_recheck_command: Option<String>,
    /// The one recommended follow-through for a Python/TypeScript ledger gap
    /// (#10709): the gap-bound `ripr agent repair` start, present only when
    /// the shared agent-packet validator accepts the record, the same
    /// decision `ripr check` uses to print that start. `None` leaves the
    /// by-hand verify/receipt route as the only route (fail closed).
    recommended_repair_command: Option<String>,
    /// Why the recommended start above was withheld (#15488): a repair
    /// attempt starts only at the exact Git top-level, so under a `--root`
    /// below it the start would refuse at its before phase. Uses the
    /// `ripr check` wording for the same refusal.
    repair_start_withheld: Option<String>,
}

impl TopGapSelection {
    fn to_json(&self) -> Value {
        let mut value = json!({
            "state": "top_gap",
            "output_state": self.output_state(),
            "gap_id": self.gap_id,
            "canonical_gap_id": self.canonical_gap_id,
            "language": self.language,
            "language_status": self.language_status,
            "kind": self.kind,
            "source_artifact": self.source_artifact,
            "changed_behavior": self.changed_behavior,
            "current_evidence_strength": self.current_evidence_strength,
            "missing_discriminator": self.missing_discriminator,
            "focused_proof_intent": self.focused_proof_intent,
            "why": self.why,
            "repair": {
                "route": self.repair_route,
                "target_file": self.target_file,
                "related_test": self.related_test,
                "suggested_assertion": self.suggested_assertion
            },
            "anchor": {
                "file": self.anchor_file,
                "line": self.anchor_line,
                "owner": self.anchor_owner,
                "dedupe_fingerprint": self.dedupe_fingerprint
            },
            "verify_command": self.verify_command,
            "receipt_command": self.receipt_command,
            "receipt_path": self.receipt_path,
            "receipt_command_source": self.receipt_command_source,
            "receipt_state": self.receipt_state,
            "static_limit_kind": self.static_limit_kind,
            "static_limit_detail": self.static_limit_detail,
            "static_evidence_boundary": STATIC_EVIDENCE_BOUNDARY,
            "agent_packet_command": self.agent_packet_command
        });
        if let Some(context) = &self.command_context {
            value["command_context"] = context.clone();
        }
        // Present only when carried, like the card field it projects; ledger
        // selections keep their existing shape.
        if let Some(command) = &self.repair_command {
            value["repair_command"] = Value::String(command.clone());
        }
        if let Some(command) = &self.recommended_repair_command {
            value["recommended_repair_command"] = Value::String(command.clone());
        }
        if let Some(reason) = &self.repair_start_withheld {
            value["repair_start_withheld"] = Value::String(reason.clone());
        }
        if let Some(command) = &self.analysis_outcome_command {
            value["analysis_outcome_command"] = Value::String(command.clone());
        }
        if let Some(command) = &self.static_recheck_command {
            value["static_recheck_command"] = Value::String(command.clone());
        }
        value
    }

    fn output_state(&self) -> &'static str {
        if self.language_status.as_deref() == Some("preview") || self.static_limit_kind.is_some() {
            START_HERE_PREVIEW_LIMITED
        } else {
            normalize_start_here_output_state("top_gap")
        }
    }
}

fn select_from_gap_ledger(gap_ledger: &Value, root: &Path, options: &FirstPrOptions) -> Selection {
    let records = gap_records(gap_ledger);
    // A foreign or unknown producer root cannot authorize a command that
    // overwrites the supplied check artifact, regardless of ledger status or
    // record count. Only a verified same-root producer may use that route.
    // One exception stays fail-closed either way: a zero-record projection
    // miss whose input is the selected root's own root-relative artifact
    // falls through to its blocked recovery, which regenerates the
    // repo-exposure/ledger inputs under the selected root and never promotes
    // the supplied evidence to an actionable or no-action conclusion.
    if is_check_output_derived(gap_ledger)
        && !matches!(check_output_root(gap_ledger, root), CheckOutputRoot::Same)
        && !(direct_check_output_bound_to_root(root, options)
            && ledger_check_output_projected_nothing(gap_ledger))
        && let Some(limitation) = unbound_no_action_limit(gap_ledger, root, options)
    {
        return limitation;
    }
    if ledger_reports_timeout(gap_ledger) {
        return Selection::blocked(
            "timeout",
            "The gap decision ledger reports a timeout; refresh the first-run evidence before assigning repair work.".to_string(),
            Some(regenerate_gap_ledger_command(root, options)),
        );
    }
    if ledger_reports_stale(gap_ledger) {
        return Selection::blocked(
            "stale_artifact",
            "The gap decision ledger is stale; refresh the first-run evidence before assigning repair work.".to_string(),
            Some(regenerate_gap_ledger_command(root, options)),
        );
    }
    if let Some(observed_root) = string_path(gap_ledger, &["root"])
        && root_mismatch(root, &options.root, &observed_root)
    {
        return Selection::blocked(
            "wrong_root",
            format!(
                "The gap decision ledger was generated for root `{observed_root}`, but first-pr is running for `{}`.",
                options.root
            ),
            Some(regenerate_gap_ledger_command(root, options)),
        );
    }
    if ledger_reports_blocked(gap_ledger) {
        let message = first_string_array_item(gap_ledger, &["warnings"]).map_or_else(
            || {
                "The gap decision ledger is blocked; refresh the first-run evidence before assigning repair work.".to_string()
            },
            |warning| {
                format!(
                    "The gap decision ledger is blocked: {warning}. Refresh the first-run evidence before assigning repair work."
                )
            },
        );
        return Selection::blocked(
            "blocked_artifact",
            message,
            Some(regenerate_blocked_gap_ledger_command(root, options)),
        );
    }
    if ledger_check_output_projected_nothing(gap_ledger) {
        // #5264: a clean-parse zero-record ledger from the --check-output
        // route means the route projected nothing for this PR's language
        // (it projects Python/TypeScript/Perl only), not that the evidence
        // is corrupt. Recovery is the same regeneration compound the
        // blocked state offers; the ledger's own warning names the coverage.
        let message = first_string_array_item(gap_ledger, &["warnings"]).map_or_else(
            || {
                "The check-output gap ledger parsed but projected no records. The --check-output route covers presentation/output-text and Python/TypeScript/Perl findings only; if this PR changes Rust behavior, use `ripr check` to read the Rust findings and `ripr repair` to start a repair, otherwise regenerate the ledger from the workspace evidence.".to_string()
            },
            |warning| {
                format!(
                    "The check-output gap ledger parsed but projected no records: {warning}. If the warning points to `ripr check`/`ripr repair`, follow it; otherwise regenerate the ledger from the workspace evidence."
                )
            },
        );
        return Selection::blocked(
            "blocked_artifact",
            message,
            Some(regenerate_blocked_gap_ledger_command(root, options)),
        );
    }
    if ledger_reports_empty_diff(gap_ledger) {
        if let Some(limitation) = unbound_no_action_limit(gap_ledger, root, options) {
            return limitation;
        }
        return Selection::no_action(
            "empty_diff",
            "The PR diff is empty, so no repairable Rust gap was selected.".to_string(),
            records.len(),
        );
    }
    if let Some(record) = records.iter().copied().find(is_first_run_repairable_gap) {
        let confirmed_record =
            if record["language"] == "python" && is_check_output_derived(gap_ledger) {
                let range = Some((options.base.as_str(), options.head.as_str()));
                // A direct check binds the selected row. A persisted ledger must
                // also satisfy the Python first-action ledger contract.
                if options.check_output.is_some() {
                    crate::output::first_useful_action::current_record_subject(
                        gap_ledger, root, record, range,
                    )
                } else {
                    crate::output::first_useful_action::current_python_gap(gap_ledger, root, range)
                }
            } else {
                Some(record)
            };
        // Keep the original row only for the stale-input recovery diagnostic.
        let top_gap = top_gap_from_record(
            confirmed_record.unwrap_or(record),
            gap_ledger,
            root,
            options,
        );
        // Keep the existing mtime recovery, except for an unconfirmed
        // caller-supplied ledger: never suggest rewriting that input.
        let supplied_ledger = options.gap_ledger_explicit && options.check_output.is_none();
        if (confirmed_record.is_some() || !supplied_ledger)
            && let Some(edited) = check_output_evidence_predates_edit(root, options, &top_gap)
        {
            return Selection::blocked(
                "stale_artifact",
                format!(
                    "The gap decision ledger predates the last edit to `{edited}`, so its repair instruction may already be done; refresh the evidence, then rerun first-pr to see whether the gap is still open."
                ),
                // The freshness check reads the check output's timestamp, so
                // the recovery must rewrite it, not only the ledger.
                Some(rerun_check_output_gap_ledger_command(options)),
            );
        }
        if confirmed_record.is_none() {
            return Selection::blocked("blocked_artifact",
                "The Python ledger could not confirm a repair for this checkout and revision range. Refresh the original check output and rebuild the gap ledger.".to_string(),
                None);
        }
        return Selection::TopGap(Box::new(top_gap));
    }
    match review_card_repair_start(root, options) {
        Ok(top_gap) => Selection::TopGap(Box::new(top_gap)),
        Err(CardFallback::Recover(selection)) => selection,
        Err(CardFallback::NoCard(note)) => {
            if let Some(limitation) = unbound_no_action_limit(gap_ledger, root, options) {
                return limitation;
            }
            let mut reason = "No repairable PR-local stable Rust or preview Python/TypeScript gap was selected from the gap decision ledger."
                .to_string();
            if let Some(limitation) = records
                .iter()
                .find_map(|record| static_limitation_note(record))
            {
                reason.push(' ');
                reason.push_str(&limitation);
            }
            if let Some(note) = note {
                reason.push(' ');
                reason.push_str(&note);
            }
            // #16230: the ledger and cards read the whole-code seam view,
            // which can judge a changed line covered where `ripr check`'s
            // changed-line view still lists a weak finding. Say so and name
            // the command, so "no actionable gap" is not read as "tested".
            reason.push_str(&format!(
                " This is not a statement that the change is tested: `ripr check --root {} --base {}` can still list changed-line findings that have no repair start; read them before treating this pull request as covered.",
                shell_arg(&options.command_root()),
                shell_arg(&options.base)
            ));
            // #7374: the printed regeneration chain mixes a repo-scoped
            // repo-exposure/gap-ledger artifact with a diff-scoped
            // review-cards artifact. On a local checkout where the work is
            // committed on the base branch itself, the cards render from an
            // empty base..head diff while the ledger still carries
            // repo-scoped rows, and a bare "no actionable gap" is vacuous.
            // Name the scope mismatch and the one flag that repairs it.
            if !records.is_empty() && review_comments_report_empty_diff(root, options) {
                reason.push_str(&format!(
                    " The review cards at `{}` were rendered from an empty `{}..{}` diff, so no PR-local repair start exists, while the gap ledger carries repo-scoped rows (repo-exposure is repo-scoped by design); regenerate the cards with the real PR base, for example `ripr review-comments --root {} --base {}~1 --head {} --out {}` when the work is one local commit, then rerun first-pr with the same base, for example `ripr first-pr --root {} --base {}~1 --head {}`.",
                    options.review_comments,
                    options.base,
                    options.head,
                    shell_arg(&options.command_root()),
                    options.head,
                    options.head,
                    options.anchored_arg(&options.review_comments),
                    shell_arg(&options.command_root()),
                    options.head,
                    options.head
                ));
            }
            Selection::no_action("no_action", reason, records.len())
        }
    }
}

/// A check-output ledger is a projection of an earlier analysis, not a new
/// analysis of the selected workspace. Its named-file stamp cannot establish
/// the complete preview/mixed test corpus (#7452), especially for no-action
/// records that do not name the tests they observed. Keep that limitation
/// explicit instead of promoting a lack of repair rows to current no-action.
fn unbound_no_action_limit(
    ledger: &Value,
    root: &Path,
    options: &FirstPrOptions,
) -> Option<Selection> {
    if !requires_no_action_source_limit(ledger) {
        return None;
    }

    // A supplied input or any guessed output can alias existing data. Offer a
    // direct human check with no redirected artifact, so the operator can
    // inspect current findings without overwriting a foreign or valuable file.
    let inspect = format!(
        "ripr check --root {} --base {} --worktree --format human-full",
        shell_arg(&options.command_root()),
        shell_arg(&options.base)
    );
    let resolve_commit = |revision: &str| {
        let commit = format!("{revision}^{{commit}}");
        run_git(
            root,
            &git_args(&[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &commit,
            ]),
        )
        .ok()
        .filter(CommandOutput::success)
        .map(|output| output.stdout)
    };
    let selected_head = resolve_commit(&options.head);
    let live_head = resolve_commit("HEAD");
    let inspect = match (selected_head, live_head) {
        (Some(selected), Some(live)) if selected == live => Some(inspect),
        _ => None,
    };
    let inspection_boundary = if inspect.is_some() {
        "The suggested command is a fresh default worktree analysis, not a replay of the input's mode or policy."
    } else {
        "No worktree check is offered because the selected head is not established as the live HEAD; use a checkout at the selected head and the intended analysis configuration."
    };
    let source_root = string_path(ledger, &["input_root"]);
    let root_identity = check_output_root(ledger, root);
    // #17618: a check run without `--root` records its root as `.`. That
    // names no directory first-pr can verify, so the refusal stands, but the
    // shared human-full inspection cannot be passed back as `--check-output`.
    // Name the cause and print the JSON route first-pr will bind: a fresh
    // check with the absolute root, written to the root's own report slot,
    // then the same first-pr over it.
    if matches!(root_identity, CheckOutputRoot::Unknown)
        && let Some(relative) = source_root
            .as_deref()
            .filter(|source| !Path::new(source).is_absolute())
    {
        let recovery = inspect
            .is_some()
            .then(|| relative_root_recovery(root, options));
        let boundary = match &recovery {
            Some((_, slot)) => format!(
                "The next command writes a fresh check JSON with the absolute root to `{slot}` and runs first-pr on it."
            ),
            None => inspection_boundary.to_string(),
        };
        let recovery = recovery.map(|(command, _)| command);
        let mut message = format!(
            "The check output records its root as `{relative}`, a relative path, so first-pr cannot tell which directory that check analyzed. Run `ripr check` with an absolute `--root` and pass its JSON back. {boundary} The supplied input is not overwritten."
        );
        if let Some(note) = gap_records(ledger)
            .iter()
            .find_map(|record| static_limitation_note(record))
        {
            message.push(' ');
            message.push_str(&note);
        }
        return Some(Selection::blocked_with_reason(
            "blocked_artifact",
            "check_output_relative_root",
            message,
            recovery,
        ));
    }
    if let CheckOutputRoot::Foreign(source) = &root_identity {
        return Some(Selection::blocked_with_reason(
            "wrong_root",
            "check_output_wrong_root",
            format!(
                "The check output was produced for `{source}`, not the selected root `{}`. {inspection_boundary} The supplied input is not overwritten.",
                options.command_root()
            ),
            inspect,
        ));
    }

    let subject = string_path(
        ledger,
        &["check_output_provenance", "source_subject_unavailable"],
    )
    .or_else(|| string_path(ledger, &["source_subject_unavailable"]))
    .unwrap_or_else(|| "source_corpus_provenance_unavailable".to_string());
    let source_label = source_root.as_deref().unwrap_or("unavailable");
    let root_boundary = if matches!(root_identity, CheckOutputRoot::Unknown) {
        "The check-output producer root cannot be established; the supplied input must not be overwritten."
    } else {
        "Complete source-corpus currentness is unavailable (preview/mixed corpus provenance: #7452)."
    };
    let mut message = format!(
        "The check evidence cannot be bound to the current workspace: source root `{source_label}`; source subject `{subject}`. {root_boundary} {inspection_boundary} If a fresh check still has no repairable gap, this limitation remains until the producer can establish corpus currentness. Do not treat the fresh check alone as proof of no action."
    );
    if let Some(note) = gap_records(ledger)
        .iter()
        .find_map(|record| static_limitation_note(record))
    {
        message.push(' ');
        message.push_str(&note);
    }
    Some(Selection::blocked_with_reason(
        "blocked_artifact",
        "source_currentness_unavailable",
        message,
        inspect,
    ))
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
fn relative_root_recovery(root: &Path, options: &FirstPrOptions) -> (String, String) {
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

/// A `--check-output` supplied as a plain root-relative path names the
/// selected root's own artifact slot: first-pr resolves it against the
/// selected root, so regenerating it with the anchored `--root` can only
/// write under that root. An absolute (or `..`-escaping) path can name a
/// foreign file, so it keeps the fail-closed treatment for unknown or
/// foreign producer roots. The artifact must be present and canonicalize
/// inside the selected root, so a symlink cannot smuggle the write out.
fn direct_check_output_bound_to_root(root: &Path, options: &FirstPrOptions) -> bool {
    let Some(check_output) = options.check_output.as_deref() else {
        return false;
    };
    let path = Path::new(check_output);
    if path.as_os_str().is_empty()
        || !path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
    {
        return false;
    }
    match (
        resolve_path(root, check_output).canonicalize(),
        root.canonicalize(),
    ) {
        (Ok(target), Ok(root)) => target.starts_with(&root),
        _ => false,
    }
}

enum CheckOutputRoot {
    Same,
    Foreign(String),
    Unknown,
}

fn check_output_root(ledger: &Value, root: &Path) -> CheckOutputRoot {
    let Some(source) = string_path(ledger, &["input_root"]) else {
        return CheckOutputRoot::Unknown;
    };
    let source_path = Path::new(&source);
    if !source_path.is_absolute()
        || source_path.canonicalize().is_err()
        || root.canonicalize().is_err()
    {
        return CheckOutputRoot::Unknown;
    }
    if crate::output::gap_source_subject::same_root(root, source_path) {
        CheckOutputRoot::Same
    } else {
        CheckOutputRoot::Foreign(source)
    }
}

fn is_check_output_derived(ledger: &Value) -> bool {
    string_path(ledger, &["inputs", "source_kind"]).as_deref() == Some("check_output")
        || ledger.get("check_output_provenance").is_some()
}

/// Older `--records` projections may already have lost their check-output
/// origin. Preview/mixed, presentation-text, or unclassifiable populations
/// lack complete corpus authority; changing the immediate input kind cannot
/// turn them into a current no-action. Keep explicitly non-presentation Rust
/// records on their existing route; their separate corpus authority is owned
/// elsewhere.
fn requires_no_action_source_limit(ledger: &Value) -> bool {
    if is_check_output_derived(ledger) {
        return true;
    }
    match string_path(ledger, &["inputs", "source_kind"]).as_deref() {
        Some("repo_exposure") => return false,
        Some("records") | None => {}
        Some(_) => return true,
    }
    let records = gap_records(ledger);
    records.is_empty()
        || records.iter().any(|record| {
            string_path(record, &["language"]).as_deref() != Some("rust")
                || string_path(record, &["language_status"]).as_deref() != Some("stable")
                || string_path(record, &["evidence_class"])
                    .is_none_or(|class| class == "presentation_text")
        })
}

/// #7374: true when the current review-cards artifact was rendered from a
/// diff-scoped `review-comments` run whose `base..head` diff was empty (the
/// local-checkout-committed-on-base shape). `CardFallback::NoCard` is only
/// reached after the report passed the root/base/head currentness checks, so
/// the scope fields here describe this invocation's own artifacts.
fn review_comments_report_empty_diff(root: &Path, options: &FirstPrOptions) -> bool {
    let Ok(report) = read_json(&resolve_path(root, &options.review_comments)) else {
        return false;
    };
    string_path(&report, &["analysis_scope", "scope"]).as_deref()
        == Some("diff_scoped_changed_files")
        && report
            .get("analysis_scope")
            .and_then(|scope| scope.get("changed_files"))
            .and_then(Value::as_array)
            .is_some_and(|files| files.is_empty())
}

/// Second source for a start (#3906): when the ledger yields no top gap, the
/// first review card that carries `llm_guidance.repair_command` becomes the
/// selection. Generated CI builds the ledger from repo-exposure, whose records
/// are all repo-scoped, so without this a PR with an eligible seam card never
/// reaches `agent repair`.
///
/// The card's command is carried, never rebuilt: the card producer offers it
/// only past the fail-closed repair-packet flip and only for a test-surface
/// target (`evidence_record::repair_start_command_for`). Every field of the
/// selection comes from that one card, never mixed with a ledger record.
///
/// Why no review card became the selection.
///
/// `Recover` means the cards could not be read at all (missing, unreadable,
/// or for another root or range): first-pr stops on that input with its
/// regeneration command, because "no actionable gap" would be a verdict on
/// cards it never saw (F60-10). `NoCard` means current cards were read and
/// none carries a repair start; its note is appended to the no-action reason.
enum CardFallback {
    Recover(Selection),
    NoCard(Option<String>),
}

fn review_card_repair_start(
    root: &Path,
    options: &FirstPrOptions,
) -> Result<TopGapSelection, CardFallback> {
    let path = &options.review_comments;
    let seam_route = seam_review_comments_command(options);
    let report = match read_json(&resolve_path(root, path)) {
        Ok(report) => report,
        // Seam cards come from Rust seam analysis; a preview-language root
        // has no seam-level route to name.
        Err(ArtifactReadError::Missing) if uses_check_output_gap_ledger(root) => {
            return Err(CardFallback::NoCard(None));
        }
        Err(ArtifactReadError::Missing) => {
            let command_spec = report_regeneration_command_spec_from_display(
                &seam_route,
                display_selected_root(options),
            );
            return Err(CardFallback::Recover(Selection::missing_artifact(
                "review_comments",
                "PR repair cards",
                path,
                seam_route,
                command_spec,
            )));
        }
        Err(ArtifactReadError::Malformed(message)) => {
            return Err(CardFallback::Recover(Selection::blocked(
                "malformed_artifact",
                format!(
                    "The review cards at `{path}` could not be read ({message}); regenerate them before first-pr can say whether this PR has a repair start."
                ),
                Some(seam_route),
            )));
        }
    };
    if let Some((state, problem)) = review_comments_currentness_problem(&report, root, options) {
        return Err(CardFallback::Recover(Selection::blocked(
            state,
            format!(
                "The review cards at `{path}` were not used because {problem}; regenerate them before first-pr can say whether this PR has a repair start."
            ),
            Some(seam_route),
        )));
    }
    let cards = ["comments", "summary_only"]
        .into_iter()
        .filter_map(|bucket| report.get(bucket).and_then(Value::as_array))
        .flatten();
    let mut unplaced_card = false;
    let mut outside_diff_starts = 0usize;
    let mut changed_line_gaps_without_start: Vec<String> = Vec::new();
    let cards_from_gap_ledger = string_path(&report, &["analysis_scope", "scope"]).as_deref()
        == Some("gap_ledger_artifact");
    for card in cards {
        // A card with no safe changed-line placement is a seam whose line and
        // owner sit outside every hunk. It is a repository repair, not this
        // PR's changed behavior, so it never becomes the PR's top gap.
        if digest::outside_changed_lines(card) {
            if top_gap_from_review_card(card, options).is_some() {
                outside_diff_starts += 1;
            }
            continue;
        }
        if card["summary_reason"] == SUMMARY_REASON_NAVIGATION_ONLY_CROSS_LANGUAGE {
            continue;
        }
        if !cards_from_gap_ledger && !digest::exact_changed_line(card) {
            unplaced_card = true;
            continue;
        }
        if let Some(top_gap) = top_gap_from_review_card(card, options) {
            return Ok(top_gap);
        }
        // Only a card with a real changed-line placement counts. A
        // navigation-only cross-language card names a test target, not a
        // changed line; a placed card past the inline cap still counts.
        if !cards_from_gap_ledger && card_is_unrepaired_changed_line_gap(card) {
            let placement = card.get("placement");
            if let (Some(file), Some(line)) = (
                placement
                    .and_then(|placement| placement.get("path"))
                    .and_then(Value::as_str)
                    .filter(|file| !file.trim().is_empty()),
                placement
                    .and_then(|placement| placement.get("line"))
                    .and_then(Value::as_u64),
            ) {
                let place = format!("`{file}:{line}`");
                if !changed_line_gaps_without_start.contains(&place) {
                    changed_line_gaps_without_start.push(place);
                }
            }
        }
    }
    if let Some(row) = super::review_comments::digest::changed_limitations(&report).next()
        && !cards_from_gap_ledger
    {
        if !selected_head_is_live(root, options) {
            return Err(CardFallback::Recover(Selection::blocked("blocked_artifact", "The selected revision has a changed-line static limitation. Check out that revision to inspect its changed behavior and tests.".to_string(), None)));
        }
        return Err(CardFallback::Recover(Selection::blocked_with_reason(
            "blocked_artifact",
            "changed_gaps_without_repair_start",
            format!(
                "{}:{}: {} Inspect the changed behavior and its tests before selecting a repair.",
                row["file"].as_str().unwrap_or_default(),
                row["line"],
                super::review_comments::digest::limitation_label(row)
            ),
            Some(format!(
                "ripr check --root {} --base {} --format human-full",
                shell_arg(&options.command_root()),
                shell_arg(&options.base)
            )),
        )));
    }
    if !cards_from_gap_ledger
        && (unplaced_card
            || digest::has_unplaced_limitation(&report)
            || digest::unlisted_count(&report) > 0)
    {
        return Err(CardFallback::Recover(Selection::blocked(
            "blocked_artifact",
            "The saved review contains evidence without verified changed-line placement. Regenerate the review cards for the selected diff before deciding whether to stop.".to_string(),
            Some(seam_route),
        )));
    }
    if !changed_line_gaps_without_start.is_empty() && selected_head_is_live(root, options) {
        // A weak or unrevealed changed-line finding with no machine repair
        // start is not "no actionable gap": the diff-aware `check` names the
        // missing check and its by-hand route, so stopping here would be a
        // false all-clear. Hand over that one command instead.
        let places = changed_line_gaps_without_start.join(", ");
        return Err(CardFallback::Recover(Selection::blocked_with_reason(
            "blocked_artifact",
            "changed_gaps_without_repair_start",
            format!(
                "The review cards in `{path}` report {} weak or unrevealed changed-line finding(s) at {places}, but none carries a machine repair start, so first-pr cannot say `no actionable gap`. Read them with the one command below: it names the missing check and the by-hand route for each.",
                changed_line_gaps_without_start.len()
            ),
            Some(format!(
                "ripr check --root {} --base {} --format human-full",
                shell_arg(&options.command_root()),
                shell_arg(&options.base)
            )),
        )));
    }
    if !cards_from_gap_ledger
        && (digest::bounded_report(&report)
            || report
                .pointer("/analysis_outcome/analysis_complete")
                .is_some_and(|v| v.as_bool() != Some(true)))
    {
        return Err(CardFallback::Recover(Selection::blocked(
            "blocked_artifact",
            "The review report covers only a subset of the scoped evidence. Inspect the diff before concluding that no repair is needed.".to_string(),
            selected_head_is_live(root, options).then(|| format!("ripr check --root {} --base {} --format human-full",
                shell_arg(&options.command_root()), shell_arg(&options.base))),
        )));
    }
    if outside_diff_starts > 0 {
        return Err(CardFallback::NoCard(Some(format!(
            "{outside_diff_starts} review card(s) in `{path}` carry a repair start for code outside this PR's changed lines; `{}` ranks repository-wide repairs.",
            pilot_select_command(&options.root)
        ))));
    }
    // Gap-ledger-scoped cards never carry a repair start; the seam-level
    // report is the route that can.
    if string_path(&report, &["analysis_scope", "scope"]).as_deref() == Some("gap_ledger_artifact")
    {
        return Err(CardFallback::NoCard(Some(format!(
            "No review card in `{path}` carries a repair start (`llm_guidance.repair_command`) because the cards were rendered from the gap ledger; for a seam-level repair start, run `{seam_route}`."
        ))));
    }
    Err(CardFallback::NoCard(Some(format!(
        "No review card in `{path}` carries a repair start (`llm_guidance.repair_command`)."
    ))))
}

/// Fail closed on a review-comments report that is not a complete, current
/// RIPR report for this invocation: a card for another root or range must not
/// become this PR's repair start.
fn review_comments_currentness_problem(
    report: &Value,
    root: &Path,
    options: &FirstPrOptions,
) -> Option<(&'static str, String)> {
    if string_path(report, &["tool"]).as_deref() != Some("ripr") {
        return Some((
            "malformed_artifact",
            "the file is not a RIPR review-comments report".to_string(),
        ));
    }
    match string_path(report, &["status"]) {
        Some(status) if status == "advisory" => {}
        Some(status) => {
            return Some((
                "blocked_artifact",
                format!("the report status is `{status}`"),
            ));
        }
        None => {
            return Some((
                "malformed_artifact",
                "the report does not record a status".to_string(),
            ));
        }
    }
    match string_path(report, &["root"]) {
        Some(observed) if root_mismatch(root, &options.root, &observed) => {
            return Some((
                "wrong_root",
                format!(
                    "they were generated for root `{observed}`, not `{}`",
                    options.root
                ),
            ));
        }
        Some(_) => {}
        None => {
            return Some((
                "malformed_artifact",
                "the report does not record its root".to_string(),
            ));
        }
    }
    for (field, expected) in [("base", &options.base), ("head", &options.head)] {
        match string_path(report, &[field]) {
            Some(observed) if observed == *expected => {}
            Some(observed) => {
                return Some((
                    "stale_artifact",
                    format!("they were generated for {field} `{observed}`, not `{expected}`"),
                ));
            }
            None => {
                return Some((
                    "malformed_artifact",
                    format!("the report does not record its {field}"),
                ));
            }
        }
    }
    None
}

/// How to regenerate the review cards first-pr reads. A Rust root needs the
/// seam-level cards, the only ones that can carry a repair start; cards
/// rendered from the gap ledger never do, so offering that form sent a
/// fresh checkout to cards that could not help it. A preview-language root
/// has no seam analysis, so its cards come from the gap ledger.
fn review_comments_regeneration_command(root: &Path, options: &FirstPrOptions) -> String {
    if uses_check_output_gap_ledger(root) {
        return format!(
            "ripr review-comments --root {} --base {} --head {} --gap-ledger {} --out {}",
            shell_arg(&options.command_root()),
            shell_arg(&options.base),
            shell_arg(&options.head),
            options.anchored_arg(&options.gap_ledger),
            options.anchored_arg(&options.review_comments)
        );
    }
    seam_review_comments_command(options)
}

/// The seam-level review-comments command: without `--gap-ledger`, so the
/// cards come from working-set seam analysis, the only cards that can carry a
/// repair start.
fn seam_review_comments_command(options: &FirstPrOptions) -> String {
    format!(
        "ripr review-comments --root {} --base {} --head {} --out {}",
        shell_arg(&options.command_root()),
        shell_arg(&options.base),
        shell_arg(&options.head),
        options.anchored_arg(&options.review_comments)
    )
}

/// Project one review card into the start-here top gap, or `None` when it
/// carries no repair start or lacks a field the top-gap contract requires.
fn top_gap_from_review_card(card: &Value, options: &FirstPrOptions) -> Option<TopGapSelection> {
    if string_path(card, &["gap_state"]).as_deref() != Some("actionable") {
        return None;
    }
    let repair_command = string_path(card, &["llm_guidance", "repair_command"])?;
    let verify_command = string_path(card, &["llm_guidance", "verify_command"])?;
    let receipt_command = string_path(card, &["receipt_command"])?;
    let changed_behavior = string_path(card, &["seam", "expression"])?;
    let missing_discriminator = string_path(card, &["missing_discriminator"])?;
    let canonical_gap_id = string_path(card, &["canonical_gap_id"]);
    let gap_id = canonical_gap_id
        .clone()
        .or_else(|| string_path(card, &["id"]))?;
    let suggested_test = card.get("suggested_test");
    let target_file = string_from_sources(&[(suggested_test, &["recommended_file"])]);
    let related_test = string_from_sources(&[(suggested_test, &["related_test", "name"])]);
    let suggested_assertion = string_from_sources(&[(suggested_test, &["assertion_shape"])]);
    let repair_route = REVIEW_CARD_REPAIR_ROUTE.to_string();
    Some(TopGapSelection {
        gap_id,
        canonical_gap_id,
        // The card producer builds a repair start only from a classified
        // Rust seam; preview languages have no `agent repair` transaction.
        language: Some("rust".to_string()),
        language_status: Some("stable".to_string()),
        kind: string_path(card, &["kind"]).unwrap_or_else(|| "Unknown".to_string()),
        source_artifact: options.review_comments.clone(),
        changed_behavior: Some(changed_behavior),
        current_evidence_strength: current_evidence_strength_for_card(card),
        missing_discriminator,
        focused_proof_intent: focused_proof_intent(
            &repair_route,
            target_file.as_deref(),
            suggested_assertion.as_deref(),
            related_test.as_deref(),
        ),
        why: string_path(card, &["reason"]).unwrap_or_else(|| {
            "The review card names a missing discriminator for this changed seam.".to_string()
        }),
        repair_route,
        target_file,
        related_test,
        suggested_assertion,
        anchor_file: string_path(card, &["seam", "file"])
            .or_else(|| string_path(card, &["placement", "path"])),
        anchor_line: u64_from_sources(&[
            (Some(card), &["seam", "line"]),
            (Some(card), &["placement", "line"]),
        ]),
        anchor_owner: string_path(card, &["owner"]),
        dedupe_fingerprint: string_path(card, &["dedupe_key"]),
        analysis_outcome_command: string_path(card, &["llm_guidance", "analysis_outcome_command"]),
        verify_command,
        receipt_command,
        command_context: None,
        receipt_path: None,
        receipt_command_source: "review_comments.receipt_command".to_string(),
        receipt_state: None,
        static_limit_kind: None,
        static_limit_detail: None,
        agent_packet_command: None,
        repair_command: Some(repair_command),
        static_recheck_command: None,
        recommended_repair_command: None,
        repair_start_withheld: None,
    })
}

/// A card placed on a changed line whose grip class says a test would not
/// notice the change (weak, ungripped or reached-but-unrevealed). Static
/// limitations and unknown states still carry these grip classes; only the
/// repair start is missing.
fn card_is_unrepaired_changed_line_gap(card: &Value) -> bool {
    matches!(
        string_path(card, &["grip_class"]).as_deref(),
        Some("weakly_gripped" | "ungripped" | "reachable_unrevealed")
    ) && matches!(
        string_path(card, &["gap_state"]).as_deref(),
        Some("static_limitation" | "unknown")
    )
}

/// Whether the selected head is the live `HEAD`, the only case where a bare
/// `ripr check --base <base>` (which analyzes the worktree) reads the same
/// change first-pr was asked about.
fn selected_head_is_live(root: &Path, options: &FirstPrOptions) -> bool {
    let resolve = |revision: &str| {
        let commit = format!("{revision}^{{commit}}");
        run_git(
            root,
            &git_args(&[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &commit,
            ]),
        )
        .ok()
        .filter(CommandOutput::success)
        .map(|output| output.stdout)
    };
    matches!((resolve(&options.head), resolve("HEAD")), (Some(a), Some(b)) if a == b)
}

fn current_evidence_strength_for_card(card: &Value) -> String {
    let grip = string_path(card, &["grip_class"]).unwrap_or_else(|| "unknown".to_string());
    let oracle = match (
        string_path(card, &["oracle_strength"]),
        string_path(card, &["oracle_kind"]),
    ) {
        (Some(strength), Some(kind)) => {
            // #7752: the displayed phrase opens with the strength adjective
            // ("a `strong` ..."), so the article agrees with the strength,
            // not the oracle-kind label (Devin review on #8096).
            format!(
                " with {} `{strength}` `{kind}` related-test oracle",
                crate::domain::indefinite_article(&strength)
            )
        }
        _ => String::new(),
    };
    format!(
        "Static evidence classifies this seam as `{grip}`{oracle}; the review card names the missing discriminator."
    )
}

fn missing_gap_ledger_selection(root: &Path, options: &FirstPrOptions) -> Selection {
    if uses_check_output_gap_ledger(root) {
        return missing_gap_ledger_artifact(
            "gap_ledger",
            "Gap decision ledger",
            &options.gap_ledger,
            root,
            options,
        );
    }

    if available_repo_exposure(root, options).is_none() {
        return missing_repo_exposure_selection(root, options);
    }
    missing_gap_ledger_artifact(
        "gap_ledger",
        "Gap decision ledger",
        &options.gap_ledger,
        root,
        options,
    )
}

/// FIX #1617 slice 2: attach the typed spec recovered from the display. The
/// compound `&&` form fails the exact-shape recovery and stays
/// legacy-string-only.
fn missing_gap_ledger_artifact(
    id: &str,
    label: &str,
    path: &str,
    root: &Path,
    options: &FirstPrOptions,
) -> Selection {
    let regeneration_command = regenerate_gap_ledger_command(root, options);
    let command_spec = report_regeneration_command_spec_from_display(
        &regeneration_command,
        display_selected_root(options),
    );
    Selection::missing_artifact(id, label, path, regeneration_command, command_spec)
}

fn missing_repo_exposure_selection(root: &Path, options: &FirstPrOptions) -> Selection {
    if repo_exposure_latency_report_available(root) {
        if let Some(summary) = repo_exposure_latency_report_summary(root) {
            return Selection::blocked(
                summary.selection_state(),
                summary.message(),
                Some(repo_exposure_latency_report_command(&options.root)),
            );
        }
        return Selection::blocked(
            "blocked_artifact",
            format!(
                "Repo exposure report is missing at `{DEFAULT_REPO_EXPOSURE}`; run the bounded repo-exposure latency report before assigning repair work."
            ),
            Some(repo_exposure_latency_report_command(&options.root)),
        );
    }
    let regeneration_command = regenerate_repo_exposure_command(&options.command_root());
    let command_spec = report_regeneration_command_spec_from_display(
        &regeneration_command,
        display_selected_root(options),
    );
    Selection::missing_artifact(
        "repo_exposure",
        "Repo exposure report",
        DEFAULT_REPO_EXPOSURE,
        regeneration_command,
        command_spec,
    )
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RepoExposureLatencySummary {
    format: String,
    status: String,
    trace_phase: Option<String>,
    trace_status: Option<String>,
}

impl RepoExposureLatencySummary {
    fn selection_state(&self) -> &'static str {
        match self.status.as_str() {
            "timeout" => "timeout",
            _ => "blocked_artifact",
        }
    }

    fn message(&self) -> String {
        let mut message = format!(
            "Repo exposure report is missing at `{DEFAULT_REPO_EXPOSURE}`; bounded latency JSON `{DEFAULT_REPO_EXPOSURE_LATENCY_JSON}` shows `{}` `{}`",
            self.format, self.status
        );
        if let (Some(phase), Some(status)) = (&self.trace_phase, &self.trace_status) {
            message.push_str(&format!(" at `{phase}` `{status}`"));
        }
        message.push_str(&format!(
            ". Inspect `{DEFAULT_REPO_EXPOSURE_LATENCY_REPORT}` before assigning repair work."
        ));
        message
    }
}

fn latency_report_schema_is_readable(version: Option<&str>) -> bool {
    version
        .and_then(|version| version.split_once('.'))
        .is_some_and(|(major, minor)| major == "0" && minor.parse::<u32>().is_ok())
}

fn repo_exposure_latency_report_summary(root: &Path) -> Option<RepoExposureLatencySummary> {
    let report = read_json(&resolve_path(root, DEFAULT_REPO_EXPOSURE_LATENCY_JSON)).ok()?;
    // Every 0.x revision so far only added fields (0.2 the file-fact cache
    // receipt, 0.3 the analyzer's resource cost, 0.4 and 0.5 the output-parity
    // and store receipts); the run status and trace fields read here are
    // unchanged, so any 0.x version stays usable. A new major would not be.
    if !latency_report_schema_is_readable(string_path(&report, &["schema_version"]).as_deref())
        || string_path(&report, &["tool"]).as_deref() != Some("ripr")
        || string_path(&report, &["report"]).as_deref() != Some("repo-exposure-latency")
    {
        return None;
    }
    let run = report
        .get("runs")?
        .as_array()?
        .iter()
        .find(|run| string_path(run, &["format"]).as_deref() == Some("repo-exposure-json"))?;
    let status = string_path(run, &["status"])?;
    if !matches!(status.as_str(), "timeout" | "fail") {
        return None;
    }
    let last_trace = run
        .get("trace")
        .and_then(Value::as_array)
        .and_then(|trace| trace.last());
    Some(RepoExposureLatencySummary {
        format: "repo-exposure-json".to_string(),
        status,
        trace_phase: last_trace.and_then(|trace| string_path(trace, &["phase"])),
        trace_status: last_trace.and_then(|trace| string_path(trace, &["status"])),
    })
}

fn repo_exposure_latency_report_available(root: &Path) -> bool {
    fs::read_to_string(root.join("xtask/src/command.rs"))
        .is_ok_and(|text| text.contains("\"repo-exposure-latency-report\""))
}

fn repo_exposure_latency_report_command(root: &str) -> String {
    if root == DEFAULT_ROOT {
        return REPO_EXPOSURE_LATENCY_REPORT_COMMAND.to_string();
    }
    let manifest_path = display_path(&Path::new(root).join("Cargo.toml"));
    format!(
        "cargo run --manifest-path {} -p xtask -- repo-exposure-latency-report",
        shell_arg(&manifest_path)
    )
}

/// A check-output ledger (Python or TypeScript root) records no head or
/// file identity, so after the operator edits the named test, first-pr would
/// repeat the same repair from the old ledger on every run (onboarding
/// Python walk, #4227). The selection is stale when the test file or changed
/// source it names was modified after the evidence was written: the
/// `--check-output` report when one is given (first-pr re-materializes the
/// ledger from it on every run), otherwise the ledger itself. A missing file
/// or unreadable timestamp is not treated as an edit.
fn check_output_evidence_predates_edit(
    root: &Path,
    options: &FirstPrOptions,
    top_gap: &TopGapSelection,
) -> Option<String> {
    if !uses_check_output_gap_ledger(root) {
        return None;
    }
    let evidence = options
        .check_output
        .as_deref()
        .unwrap_or(&options.gap_ledger);
    let evidence_written = fs::metadata(resolve_path(root, evidence))
        .and_then(|metadata| metadata.modified())
        .ok()?;
    [&top_gap.target_file, &top_gap.anchor_file]
        .into_iter()
        .flatten()
        .find(|file| {
            fs::metadata(resolve_path(root, file))
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|edited| edited > evidence_written)
        })
        .cloned()
}

fn ledger_reports_timeout(value: &Value) -> bool {
    matches!(
        string_path(value, &["status"])
            .or_else(|| string_path(value, &["state"]))
            .as_deref(),
        Some("timeout" | "timed_out")
    ) || matches!(bool_path(value, &["timeout"]), Some(true))
}

fn ledger_reports_stale(value: &Value) -> bool {
    matches!(
        string_path(value, &["status"])
            .or_else(|| string_path(value, &["state"]))
            .as_deref(),
        Some("stale" | "analysis_stale")
    ) || matches!(bool_path(value, &["stale"]), Some(true))
}

fn ledger_reports_empty_diff(value: &Value) -> bool {
    matches!(
        string_path(value, &["status"])
            .or_else(|| string_path(value, &["state"]))
            .or_else(|| string_path(value, &["reason"]))
            .as_deref(),
        Some("empty_diff")
    )
}

/// Name a PR-local static limitation the ledger recorded (#4224), so a
/// finding whose repair packet failed closed reads as that limitation instead
/// of a bare "no action". The detail and target shape are the ledger record's
/// own fields; nothing here makes the record delegatable.
fn static_limitation_note(record: &Value) -> Option<String> {
    if string_path(record, &["scope"]).as_deref() != Some("pr_local")
        || string_path(record, &["gap_state"]).as_deref() != Some("static_limitation")
    {
        return None;
    }
    let detail = string_path(record, &["static_limit_detail"])?;
    let kind = string_path(record, &["static_limit_kind"])
        .unwrap_or_else(|| "static_limitation".to_string());
    let location = match (
        string_path(record, &["anchor", "file"]),
        record
            .get("anchor")
            .and_then(|anchor| anchor.get("line"))
            .and_then(Value::as_u64),
    ) {
        (Some(file), Some(line)) => format!(" at `{file}:{line}`"),
        (Some(file), None) => format!(" at `{file}`"),
        _ => String::new(),
    };
    let mut note = format!("Static limitation `{kind}`{location}: {detail}.");
    let shape = record
        .get("static_limits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|limit| {
            limit.get("kind").and_then(Value::as_str) == Some("not_delegatable_target_shape")
        })
        .and_then(|limit| limit.get("detail").and_then(Value::as_str))
        .filter(|shape| !shape.trim().is_empty());
    if let Some(shape) = shape {
        note.push_str(&format!(" Target shape (not delegatable): {shape}"));
    }
    Some(note)
}

fn ledger_reports_blocked(value: &Value) -> bool {
    matches!(
        string_path(value, &["status"])
            .or_else(|| string_path(value, &["state"]))
            .as_deref(),
        Some("blocked")
    )
}

/// #5264: `no_records` from a `--check-output` ledger is the honest healthy
/// no-op for languages that route cannot project. first-pr must still
/// recover (the route did not see this PR's language), but only for that
/// source: `no_records` from repo-exposure is a genuine empty result, not a
/// projection miss. An empty records input may lack origin and is separately
/// limited before a no-action conclusion (#10983).
fn ledger_check_output_projected_nothing(value: &Value) -> bool {
    string_path(value, &["status"]).as_deref() == Some("no_records")
        && string_path(value, &["inputs", "source_kind"]).as_deref() == Some("check_output")
}

fn root_mismatch(expected_root: &Path, expected_arg: &str, observed_root: &str) -> bool {
    let observed = observed_root.trim();
    if observed.is_empty() || observed == "." || observed == expected_arg {
        return false;
    }
    let observed_path = Path::new(observed);
    if observed_path.is_absolute() {
        return normalized_path(observed_path) != normalized_path(expected_root);
    }
    true
}

fn is_first_run_repairable_gap(record: &&Value) -> bool {
    first_pr_language_is_supported(record)
        && string_path(record, &["scope"]).is_some_and(|value| value == "pr_local")
        && string_path(record, &["gap_state"]).is_some_and(|value| value == "actionable")
        && string_path(record, &["repairability"]).is_some_and(|value| value == "repairable")
        && string_path(record, &["policy_state"])
            .is_some_and(|value| value == "new" || value == "reintroduced")
        && record.get("repair_route").is_some()
        && first_string_array_item(record, &["verification_commands"]).is_some()
        && (!matches!(
            (
                string_path(record, &["language"]).as_deref(),
                string_path(record, &["language_status"]).as_deref(),
            ),
            (Some("python"), Some("preview"))
        ) || projection_eligible_from_value(record, "agent_packet"))
}

fn first_pr_language_is_supported(record: &Value) -> bool {
    matches!(
        (
            string_path(record, &["language"]).as_deref(),
            string_path(record, &["language_status"]).as_deref(),
        ),
        (Some("rust"), Some("stable"))
            | (Some("python"), Some("preview"))
            | (Some("typescript"), Some("preview"))
            | (Some("javascript"), Some("preview"))
    )
}

fn top_gap_from_record(
    record: &Value,
    gap_ledger: &Value,
    root: &Path,
    options: &FirstPrOptions,
) -> TopGapSelection {
    let repair_route = record.get("repair_route");
    let anchor = record.get("anchor");
    let gap_id = string_path(record, &["gap_id"]).unwrap_or_else(|| "unknown-gap".to_string());
    let kind = string_path(record, &["kind"]).unwrap_or_else(|| "Unknown".to_string());
    let language = string_path(record, &["language"]);
    let language_status = string_path(record, &["language_status"]);
    let changed_behavior = string_from_sources(&[
        (repair_route, &["changed_behavior"]),
        (Some(record), &["changed_behavior"]),
    ]);
    let verify_command = first_string_array_item(record, &["verification_commands"])
        .unwrap_or_else(|| regenerate_gap_ledger_command(root, options));
    let ledger_receipt_command = string_path(record, &["receipt_command"]);
    let ledger_receipt_or_path_command = command_like_path(record, &["receipt_command_or_path"]);
    let ledger_command = ledger_receipt_command
        .map(|command| (command, "gap_ledger.receipt_command"))
        .or_else(|| {
            ledger_receipt_or_path_command
                .map(|command| (command, "gap_ledger.receipt_command_or_path"))
        });
    let receipt_path = selected_receipt_path(
        record,
        ledger_command.as_ref().map(|(command, _)| command.as_str()),
    )
    .unwrap_or_else(|| first_pr_receipt_path(&options.receipts_dir, &gap_id));
    let canonical_gap_id_for_receipt =
        string_path(record, &["canonical_gap_id"]).unwrap_or_else(|| gap_id.clone());
    let (receipt_command, receipt_command_source) = match ledger_command {
        Some((command, source)) => (command, source.to_string()),
        None => (
            receipt_write_command(
                &canonical_gap_id_for_receipt,
                &verify_command,
                Some(&receipt_path),
            ),
            "first_pr.default_receipt_write_command".to_string(),
        ),
    };
    let command_context = crate::output::markdown::selected_nested_verify_command_context(
        root,
        record,
        &verify_command,
        &receipt_command,
    );
    let static_recheck_command = if is_receipt_write_command(&receipt_command) {
        static_recheck_command(gap_ledger, root, options)
    } else {
        None
    };
    let (recommended_repair_command, repair_start_withheld) =
        match recommended_gap_repair_command(record, gap_ledger, options) {
            Some(command) => match subdirectory_root_refusal(options) {
                Some(reason) => (None, Some(reason)),
                None => (Some(command), None),
            },
            None => (None, None),
        };
    let repair_route_kind = string_from_sources(&[(repair_route, &["route_kind"])])
        .unwrap_or_else(|| "RepairRouteUnavailable".to_string());
    let target_file = string_from_sources(&[(repair_route, &["target_file"])]);
    let related_test = string_from_sources(&[(repair_route, &["related_test"])]);
    let suggested_assertion = string_from_sources(&[(repair_route, &["assertion_shape"])]);
    let missing_discriminator = if matches!(
        language.as_deref(),
        Some("python" | "typescript" | "javascript")
    ) {
        string_from_sources(&[
            (repair_route, &["missing_discriminator"]),
            (Some(record), &["missing_discriminator"]),
        ])
    } else {
        None
    }
    .unwrap_or_else(|| missing_discriminator_for_gap(&kind, suggested_assertion.as_deref()));
    TopGapSelection {
        gap_id: gap_id.clone(),
        canonical_gap_id: string_path(record, &["canonical_gap_id"]),
        language: language.clone(),
        language_status: language_status.clone(),
        kind: kind.clone(),
        source_artifact: options.gap_ledger.clone(),
        changed_behavior,
        current_evidence_strength: current_evidence_strength_for_gap(&kind, language.as_deref()),
        missing_discriminator,
        focused_proof_intent: focused_proof_intent(
            &repair_route_kind,
            target_file.as_deref(),
            suggested_assertion.as_deref(),
            related_test.as_deref(),
        ),
        why: why_for_gap(&kind, language.as_deref()),
        repair_route: repair_route_kind,
        target_file,
        related_test,
        suggested_assertion,
        anchor_file: string_from_sources(&[(anchor, &["file"])]),
        anchor_line: u64_from_sources(&[(anchor, &["line"])]),
        anchor_owner: string_from_sources(&[(anchor, &["owner"])]),
        dedupe_fingerprint: string_from_sources(&[(anchor, &["dedupe_fingerprint"])]),
        analysis_outcome_command: None,
        verify_command,
        receipt_command,
        command_context: Some(command_context),
        receipt_path: Some(receipt_path),
        receipt_command_source,
        receipt_state: string_path(record, &["receipt", "state"])
            .or_else(|| string_path(record, &["receipt", "movement"]))
            .map(|state| receipt_lifecycle_state(Some(&state))),
        static_limit_kind: string_path(record, &["static_limit_kind"]),
        static_limit_detail: string_path(record, &["static_limit_detail"]),
        repair_command: None,
        static_recheck_command,
        recommended_repair_command,
        repair_start_withheld,
        agent_packet_command: Some(format!(
            "ripr agent packet --root {} --gap-ledger {} --gap-id {} --json > {}",
            shell_arg(&options.command_root()),
            options.anchored_arg(&options.gap_ledger),
            shell_arg(&gap_id),
            // Issue #3872: the shell redirect anchors at --root like every
            // other funnel redirect, so the pasted packet command reproduces
            // the validated write location from any working directory (and
            // the derived PowerShell WriteAllText form inherits the anchor).
            options.anchored_arg(&options.agent_packet)
        )),
    }
}

/// The gap-bound start `ripr check` recommends for a Python/TypeScript gap
/// (#10709), so `first-pr` and `check` name one route. The ledger record is
/// parsed back into the typed `GapRecord` and judged by the shared
/// `validate_agent_gap_record_packet`; nothing is decided here. A record that
/// does not parse, has no canonical gap id, is another language, or fails the
/// validator yields `None` and keeps the by-hand route alone. The command is
/// spelled as `check` spells it (`--base`, `--root`, `--phase before`). This
/// judges the ledger record and the ledger's recorded analysis outcome. Unlike
/// `check`, first-pr cannot see the working tree, so it does not decide
/// whether the start is currently available: the start itself still refuses a
/// dirty tree, and the rendered text says to commit first.
fn recommended_gap_repair_command(
    record: &Value,
    gap_ledger: &Value,
    options: &FirstPrOptions,
) -> Option<String> {
    use crate::output::agent_seam_packets::validate_agent_gap_record_packet;
    use crate::output::gap_decision_ledger::GapRecord;
    let language = string_path(record, &["language"])?;
    if !matches!(language.as_str(), "python" | "typescript" | "javascript") {
        return None;
    }
    if string_path(record, &["gap_state"]).as_deref() != Some("actionable") {
        return None;
    }
    if options.base.trim().is_empty() {
        return None;
    }
    // `check` withholds the start unless the producing run's analysis was
    // complete (`gap_bound_route`); the ledger carries that outcome, so read
    // it through the same predicate. Missing or incomplete fails closed, and
    // so does a bounded run (`run_limitations`).
    let outcome = gap_ledger.get("analysis_outcome");
    let analysis_complete = outcome
        .and_then(|value| value.get("analysis_complete"))
        .and_then(Value::as_bool);
    let document_complete = outcome
        .and_then(|value| value.get("document_complete"))
        .and_then(Value::as_bool);
    if !crate::agent::artifact::check_findings_outcome_is_complete(
        analysis_complete,
        document_complete,
    ) || gap_ledger
        .get("run_limitations")
        .and_then(Value::as_array)
        .is_some_and(|limits| !limits.is_empty())
    {
        return None;
    }
    // A canonical gap id shared by two records is ambiguous; `check` refuses
    // it for Python, so refuse it here for every language.
    let canonical = string_path(record, &["canonical_gap_id"])?;
    let sharing = gap_ledger
        .get("records")
        .and_then(Value::as_array)
        .map_or(0, |records| {
            records
                .iter()
                .filter(|other| {
                    string_path(other, &["canonical_gap_id"]).as_deref() == Some(canonical.as_str())
                })
                .count()
        });
    if sharing > 1 {
        return None;
    }
    let typed: GapRecord = serde_json::from_value(record.clone()).ok()?;
    if typed.canonical_gap_id.trim().is_empty() {
        return None;
    }
    validate_agent_gap_record_packet(&typed).ok()?;
    Some(format!(
        "ripr agent repair --gap-id {} --base {} --root {} --phase before",
        shell_arg(&typed.canonical_gap_id),
        shell_arg(&options.base),
        shell_arg(&options.command_root())
    ))
}

/// The `ripr check` refusal for a root below the exact Git top-level (#15488).
/// `ripr agent repair` refuses such a root before writing anything, so
/// first-pr names that top-level instead of printing a start that cannot run.
/// `None` at the top-level itself or when Git cannot place the root.
fn subdirectory_root_refusal(options: &FirstPrOptions) -> Option<String> {
    let top = crate::edit_cage::exact_git_top_level_above(Path::new(&options.root))?;
    Some(
        crate::app::RepairRouteRefusal::SubdirectoryRoot {
            top_level: crate::agent::loop_commands::root_path_display(&top),
        }
        .advisory("ripr check"),
    )
}

/// The TypeScript-family wording, with JavaScript named for JavaScript records.
fn current_evidence_strength_for_gap(kind: &str, language: Option<&str>) -> String {
    if language == Some("javascript") {
        return current_evidence_strength_for_gap_inner(kind, Some("typescript"))
            .replace("TypeScript", "JavaScript");
    }
    current_evidence_strength_for_gap_inner(kind, language)
}

fn current_evidence_strength_for_gap_inner(kind: &str, language: Option<&str>) -> String {
    match (language, kind) {
        (Some("python"), "MissingBoundaryAssertion")
        | (Some("python"), "MissingValueAssertion")
        | (Some("python"), "MissingErrorDiscriminator") => {
            "Static evidence found related Python test context, but the current proof is weak because the discriminator is missing.".to_string()
        }
        (Some("python"), "MissingSideEffectObserver") => {
            "Static evidence found related Python test context, but the current proof does not observe the changed output or side effect.".to_string()
        }
        (Some("typescript"), "MissingBoundaryAssertion")
        | (Some("typescript"), "MissingValueAssertion")
        | (Some("typescript"), "MissingErrorDiscriminator") => {
            "Static evidence found related TypeScript test context, but the current proof is weak because the discriminator is missing.".to_string()
        }
        (Some("typescript"), "MissingSideEffectObserver") => {
            "Static evidence found related TypeScript test context, but the current proof does not observe the changed output or side effect.".to_string()
        }
        (_, "MissingBoundaryAssertion")
        | (_, "MissingValueAssertion")
        | (_, "MissingErrorDiscriminator") => {
            "Static evidence found related Rust test context, but the current proof is weak because the discriminator is missing.".to_string()
        }
        (_, "MissingOutputContract") => {
            "Static evidence found changed user-facing output, but no checked output or golden proof is attached.".to_string()
        }
        _ => {
            let language_label = match language {
                Some("python") => "preview Python",
                Some("typescript") => "preview TypeScript",
                Some("rust") | None => "stable Rust",
                Some(other) => other,
            };
            format!(
                "The gap ledger marked this PR-local {language_label} gap as actionable and repairable; no runtime proof is claimed."
            )
        }
    }
}

fn missing_discriminator_for_gap(kind: &str, suggested_assertion: Option<&str>) -> String {
    match kind {
        "MissingBoundaryAssertion" => {
            "Equality-boundary assertion for the changed behavior.".to_string()
        }
        "MissingOutputContract" => {
            "Checked output or golden proof for the changed text.".to_string()
        }
        "MissingValueAssertion" => "Exact value assertion for the changed behavior.".to_string(),
        "MissingErrorDiscriminator" => {
            "Error discriminator assertion for the changed behavior.".to_string()
        }
        _ => suggested_assertion
            .map(|assertion| {
                format!(
                    "Assertion or output proof shaped as {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| {
                "Specific assertion or output proof that observes the changed behavior.".to_string()
            }),
    }
}

fn focused_proof_intent(
    repair_route: &str,
    target_file: Option<&str>,
    suggested_assertion: Option<&str>,
    related_test: Option<&str>,
) -> String {
    let target = target_file
        .or(related_test)
        .map(|target| format!(" in {}", crate::output::markdown::code_span(target)))
        .unwrap_or_default();
    match repair_route {
        "AddOutputGolden" => suggested_assertion
            .map(|assertion| {
                format!(
                    "Add or update the output proof{target} so {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add or update the output proof{target}.")),
        "AddBoundaryAssertion" => suggested_assertion
            .map(|assertion| {
                format!(
                    "Add a focused boundary assertion{target}: {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add a focused boundary assertion{target}.")),
        "StrengthenExistingTest" => suggested_assertion
            .map(|assertion| {
                format!(
                    "Strengthen the existing related test{target}: {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Strengthen the existing related test{target}.")),
        "AddValueAssertion" => suggested_assertion
            .map(|assertion| {
                format!(
                    "Add a focused value assertion{target}: {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add a focused value assertion{target}.")),
        "AddErrorDiscriminator" => suggested_assertion
            .map(|assertion| {
                format!(
                    "Add a focused error-path assertion{target}: {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add a focused error-path assertion{target}.")),
        _ => suggested_assertion
            .map(|assertion| {
                format!(
                    "Add the focused proof{target}: {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add the focused proof{target}.")),
    }
}

/// The TypeScript-family wording, with JavaScript named for JavaScript records.
fn why_for_gap(kind: &str, language: Option<&str>) -> String {
    if language == Some("javascript") {
        return why_for_gap_inner(kind, Some("typescript")).replace("TypeScript", "JavaScript");
    }
    why_for_gap_inner(kind, language)
}

fn why_for_gap_inner(kind: &str, language: Option<&str>) -> String {
    match (language, kind) {
        (Some("python"), "MissingBoundaryAssertion") => {
            "A related Python test reaches this change, but no boundary discriminator was found for the changed behavior.".to_string()
        }
        (Some("python"), "MissingValueAssertion") => {
            "A related Python test reaches this change, but no exact value assertion was found for the changed behavior.".to_string()
        }
        (Some("python"), "MissingErrorDiscriminator") => {
            "A related Python test reaches this error path, but no error discriminator was found for the changed behavior.".to_string()
        }
        (Some("python"), "MissingSideEffectObserver") => {
            "A related Python test reaches this change, but no output or side-effect observer was found for the changed behavior.".to_string()
        }
        (Some("typescript"), "MissingBoundaryAssertion") => {
            "A related TypeScript test reaches this change, but no boundary discriminator was found for the changed behavior.".to_string()
        }
        (Some("typescript"), "MissingValueAssertion") => {
            "A related TypeScript test reaches this change, but no exact value assertion was found for the changed behavior.".to_string()
        }
        (Some("typescript"), "MissingErrorDiscriminator") => {
            "A related TypeScript test reaches this error path, but no error discriminator was found for the changed behavior.".to_string()
        }
        (Some("typescript"), "MissingSideEffectObserver") => {
            "A related TypeScript test reaches this change, but no output or side-effect observer was found for the changed behavior.".to_string()
        }
        (_, "MissingBoundaryAssertion") => {
            "A related Rust test reaches this change, but no equality-boundary assertion was found for the changed behavior.".to_string()
        }
        (_, "MissingOutputContract") => {
            "User-facing output changed, but the gap ledger did not find checked output or golden evidence for the changed text.".to_string()
        }
        (_, "MissingValueAssertion") => {
            "A related Rust test reaches this change, but no exact value assertion was found for the changed behavior.".to_string()
        }
        (_, "MissingErrorDiscriminator") => {
            "A related Rust test reaches this error path, but no error discriminator was found for the changed behavior.".to_string()
        }
        _ => {
            let language_label = match language {
                Some("python") => "preview Python",
                Some("typescript") => "preview TypeScript",
                Some("rust") | None => "stable Rust",
                Some(other) => other,
            };
            format!(
                "The gap ledger marked this PR-local {language_label} gap as repairable and policy-targeted."
            )
        }
    }
}

/// Shell words of a single `ripr ...` command, read with POSIX quoting (the
/// `shell_arg` form every receipt command is rendered in), each with whether
/// any part of it was quoted. `None` for a command this reader cannot take literally:
/// unbalanced quotes, a trailing escape, another program, or an unquoted
/// shell operator (a redirect or a chained command writes elsewhere).
fn ripr_command_words(command: &str) -> Option<Vec<(String, bool)>> {
    let words = tokenize_command_words(command)?;
    if words.first().map(|(word, _)| word.as_str()) != Some("ripr") {
        return None;
    }
    let operator = words.iter().any(|(word, quoted)| {
        !quoted && matches!(word.as_str(), ">" | ">>" | "|" | "&&" | "||" | ";")
    });
    (!operator).then_some(words)
}

/// Split a printed command into words, each with whether any part of it was
/// quoted. `None` for unbalanced quotes or a trailing escape. Shell operators
/// stay ordinary unquoted words: the caller decides what they mean.
fn tokenize_command_words(command: &str) -> Option<Vec<(String, bool)>> {
    let mut words: Vec<(String, bool)> = Vec::new();
    let mut current = String::new();
    let mut quoted_word = false;
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = command.chars();
    while let Some(character) = chars.next() {
        match (quote, character) {
            (Some(active), value) if value == active => quote = None,
            (Some('"'), '\\') => current.push(chars.next()?),
            (Some(_), value) => current.push(value),
            (None, '\'' | '"') => {
                quote = Some(character);
                quoted_word = true;
                in_word = true;
            }
            (None, '\\') => {
                current.push(chars.next()?);
                in_word = true;
            }
            (None, value) if value.is_whitespace() => {
                if in_word {
                    words.push((std::mem::take(&mut current), quoted_word));
                }
                quoted_word = false;
                in_word = false;
            }
            (None, value) => {
                current.push(value);
                in_word = true;
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if in_word {
        words.push((current, quoted_word));
    }
    Some(words)
}

/// Value of the last unquoted `flag` in a ripr command's words.
fn ripr_flag_value<'a>(words: &'a [(String, bool)], flag: &str) -> Option<&'a str> {
    words
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, (word, quoted))| !quoted && word == flag)
        .find_map(|(index, _)| words.get(index + 1).map(|(value, _)| value.as_str()))
}

/// The file a printed `ripr receipt write` command writes: its `--out`, or
/// the receipt writer's own default for its `--gap` when it names no
/// `--out`. `None` when the command cannot be read literally.
fn receipt_command_out_path(command: &str) -> Option<String> {
    let words = ripr_command_words(command)?;
    if words
        .iter()
        .any(|(word, quoted)| !quoted && word == "--out")
    {
        // A flag with no usable value fails in the CLI; name no path for it.
        return ripr_flag_value(&words, "--out")
            .filter(|out| !out.trim().is_empty())
            .map(str::to_string);
    }
    let is_receipt_write = words.get(1).map(|(word, _)| word.as_str()) == Some("receipt")
        && words.get(2).map(|(word, _)| word.as_str()) == Some("write");
    let gap = ripr_flag_value(&words, "--gap").filter(|gap| !gap.trim().is_empty())?;
    is_receipt_write.then(|| {
        crate::app::receipt::receipt_default_path(gap)
            .to_string_lossy()
            .replace('\\', "/")
    })
}

/// One source of truth for where the receipt lands: the file the printed
/// ledger receipt command writes (its `--out`, or the receipt writer's
/// default for its `--gap`), else a recorded path, else `None` so the
/// caller uses the first-pr default that its synthesized command then
/// writes. A path chosen independently of the printed command named a file
/// that command never writes (Python preview: `gap-pr-...targeted-test-outcome.json`
/// beside a `--out gap-python-....json`), so the command's own `--out` wins
/// even over a recorded path that disagrees with it.
fn selected_receipt_path(record: &Value, ledger_command: Option<&str>) -> Option<String> {
    ledger_command
        .and_then(receipt_command_out_path)
        .or_else(|| string_path(record, &["receipt_path"]))
        .or_else(|| string_path(record, &["receipt", "path"]))
}

fn first_pr_receipt_path(receipts_dir: &str, gap_id: &str) -> String {
    let directory = receipts_dir.trim_end_matches(['/', '\\']);
    let file_name = format!("{}.targeted-test-outcome.json", slugify_gap_id(gap_id));
    if directory.is_empty() {
        file_name
    } else {
        format!("{directory}/{file_name}")
    }
}

fn slugify_gap_id(gap_id: &str) -> String {
    let mut slug = String::new();
    let mut previous_dash = false;
    for ch in gap_id.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            previous_dash = false;
        } else if !previous_dash {
            slug.push('-');
            previous_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "gap".to_string()
    } else {
        trimmed.to_string()
    }
}

fn command_like_path(value: &Value, path: &[&str]) -> Option<String> {
    string_path(value, path).filter(|text| text.trim_start().starts_with("ripr "))
}

fn artifact_status(
    root: &Path,
    id: &str,
    label: &str,
    path: &str,
    regeneration_command: Option<String>,
) -> Value {
    let resolved = resolve_path(root, path);
    let status = if resolved.exists() {
        "present"
    } else {
        "missing"
    };
    json!({
        "id": id,
        "label": label,
        "path": path,
        "status": status,
        "regeneration_command": regeneration_command
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ArtifactReadError {
    Missing,
    Malformed(String),
}

fn read_json(path: &Path) -> Result<Value, ArtifactReadError> {
    let text = crate::bounded_input::read_artifact_text(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ArtifactReadError::Missing
        } else {
            ArtifactReadError::Malformed(format!("read failed: {error}"))
        }
    })?;
    serde_json::from_str(&text).map_err(|err| ArtifactReadError::Malformed(err.to_string()))
}

/// Read and hash the same bytes that selection consumes. A later replacement
/// at the same path cannot validate an older no-action packet as current.
fn read_json_with_digest(path: &Path) -> Result<(Value, String), ArtifactReadError> {
    let bytes = crate::bounded_input::read(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ArtifactReadError::Missing
        } else {
            ArtifactReadError::Malformed(format!("read failed: {error}"))
        }
    })?;
    // The digest covers the file as written; the parse decodes a PowerShell
    // 5.1 encoding of the same bytes when one is marked (#15936).
    let text = crate::bounded_input::decode_artifact_text(&bytes)
        .map_err(|error| ArtifactReadError::Malformed(format!("read failed: {error}")))?;
    let value = serde_json::from_str(&text)
        .map_err(|error| ArtifactReadError::Malformed(error.to_string()))?;
    Ok((value, format!("sha256:{:x}", Sha256::digest(&bytes))))
}

fn gap_records(value: &Value) -> Vec<&Value> {
    if let Some(records) = value.as_array() {
        return records.iter().collect();
    }
    if let Some(records) = value.get("records").and_then(Value::as_array) {
        return records.iter().collect();
    }
    if let Some(records) = value.get("gap_records").and_then(Value::as_array) {
        return records.iter().collect();
    }
    value
        .get("cases")
        .and_then(Value::as_array)
        .map(|cases| {
            cases
                .iter()
                .filter_map(|case| case.get("expected_gap_record"))
                .collect()
        })
        .unwrap_or_default()
}

fn path_value<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for segment in path {
        current = current.get(*segment)?;
    }
    Some(current)
}

fn string_path(value: &Value, path: &[&str]) -> Option<String> {
    path_value(value, path)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(ToOwned::to_owned)
}

fn string_from_sources(sources: &[(Option<&Value>, &[&str])]) -> Option<String> {
    sources
        .iter()
        .filter_map(|(value, path)| value.and_then(|value| string_path(value, path)))
        .find(|value| !value.trim().is_empty())
}

fn u64_from_sources(sources: &[(Option<&Value>, &[&str])]) -> Option<u64> {
    sources
        .iter()
        .filter_map(|(value, path)| {
            let value = value.and_then(|value| path_value(value, path))?;
            value.as_u64()
        })
        .next()
}

fn first_string_array_item(value: &Value, path: &[&str]) -> Option<String> {
    path_value(value, path)?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .find(|item| !item.trim().is_empty())
        .map(ToOwned::to_owned)
}

fn bool_path(value: &Value, path: &[&str]) -> Option<bool> {
    path_value(value, path)?.as_bool()
}

fn regenerate_gap_ledger_command(root: &Path, options: &FirstPrOptions) -> String {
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
fn available_repo_exposure(root: &Path, options: &FirstPrOptions) -> Option<&'static str> {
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
fn regenerate_blocked_gap_ledger_command(root: &Path, options: &FirstPrOptions) -> String {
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

fn uses_check_output_gap_ledger(root: &Path) -> bool {
    preview_project(root).is_some()
}

/// The preview-language project a first-pr root without `Cargo.toml` holds.
/// Root admission, the packet's project row and the check-output ledger
/// route all read this one decision, so they cannot disagree (#15573).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PreviewProject {
    /// Python project markers or source at the root.
    Python,
    /// TypeScript or JavaScript project markers at the root.
    TypeScript,
    /// The `ripr.toml` resolved for the root enables Python and Python source sits
    /// below the root (a nested `py/pyproject.toml` monorepo layout).
    ConfiguredPython,
    /// The `ripr.toml` resolved for the root enables TypeScript and TypeScript or
    /// JavaScript source sits below the root.
    ConfiguredTypeScript,
}

pub(super) fn preview_project(root: &Path) -> Option<PreviewProject> {
    if root.join("Cargo.toml").is_file() {
        return None;
    }
    if detect_python_project(root) {
        return Some(PreviewProject::Python);
    }
    if detect_typescript_project(root) {
        return Some(PreviewProject::TypeScript);
    }
    configured_nested_preview_project(root)
}

/// A nested project counts only when the configuration `ripr check` resolves
/// for this root explicitly enables its language: the root's own `ripr.toml`
/// or one inherited from an ancestor inside the repository. `ripr check`
/// analyzes the nested project on exactly that evidence, so first-pr admits
/// the root on the same evidence. Marker presence below the root is not
/// enough on its own: a tooling-only `tools/pyproject.toml` is not a project
/// `ripr check` reads, and source of that language must sit below the root.
fn configured_nested_preview_project(root: &Path) -> Option<PreviewProject> {
    let config = crate::config::load_for_root(root).ok()?;
    if !crate::config::languages_enabled_is_explicit(&config) {
        return None;
    }
    let enabled = |language: LanguageId| {
        language.is_available() && config.languages.enabled.contains(&language)
    };
    let python = enabled(LanguageId::Python);
    let typescript = enabled(LanguageId::TypeScript) || enabled(LanguageId::JavaScript);
    if !python && !typescript {
        return None;
    }
    let files = crate::analysis::workspace_preview_language_files(root);
    if python
        && files
            .iter()
            .any(|(language, _)| *language == LanguageId::Python)
    {
        return Some(PreviewProject::ConfiguredPython);
    }
    if typescript
        && files.iter().any(|(language, _)| {
            matches!(language, LanguageId::TypeScript | LanguageId::JavaScript)
        })
    {
        return Some(PreviewProject::ConfiguredTypeScript);
    }
    None
}

/// `ripr reports gap-ledger` resolves `--repo-exposure`, `--out` and
/// `--out-md` against its working directory, so each anchors at the bound
/// root that `--root` names (#3948, #4287).
fn regenerate_repo_exposure_gap_ledger_command(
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

fn regenerate_check_output_gap_ledger_command(options: &FirstPrOptions) -> String {
    check_output_gap_ledger_command(options, options.check_output.is_none(), false)
}

/// Rewrites the check output (the supplied `--check-output` path when there
/// is one) before rebuilding the ledger from it. This is the stale-evidence
/// refresh after a test or source edit, and that edit is usually still
/// uncommitted. The refresh names `--worktree` explicitly rather than relying
/// on `ripr check`'s dirty-tree default, so a committed-history read can never
/// select the gap the edit just closed again (MCP agent walk, 2026-09-29).
fn rerun_check_output_gap_ledger_command(options: &FirstPrOptions) -> String {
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
fn static_recheck_command(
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

fn check_output_gap_ledger_command(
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

fn regenerate_repo_exposure_command(root: &str) -> String {
    check_repo_exposure_command(root, "instant", DEFAULT_REPO_EXPOSURE)
}

fn git_worktree_available_with_ceiling(
    root: &Path,
    ceiling: Option<&Path>,
) -> Result<bool, String> {
    git_success_with_ceiling(root, &["rev-parse", "--is-inside-work-tree"], ceiling)
}

fn git_rev_exists(root: &Path, rev: &str) -> Result<bool, String> {
    let commit = format!("{rev}^{{commit}}");
    git_success(root, &["rev-parse", "--verify", "--quiet", &commit])
}

fn git_diff_range_valid(root: &Path, base: &str, head: &str) -> Result<(), String> {
    // Validity probe only (#4006): the exit status is the entire signal —
    // stdout is never parsed, so no path identity flows from this call. It
    // still passes `-z` so the grammar is unambiguous and no C-quoted
    // rendering is ever produced on this route.
    let range = format!("{base}...{head}");
    let output = crate::git::run_git_output_with_deadline(
        root,
        &["diff", "--name-only", "-z", "--no-ext-diff", &range],
        Some(FIRST_PR_GIT_DIFF_DEADLINE),
    )
    .map_err(|err| format!("failed to run git diff: {err}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if stderr.is_empty() {
        Err("git diff failed without stderr".to_string())
    } else {
        Err(stderr)
    }
}

fn git_success(root: &Path, args: &[&str]) -> Result<bool, String> {
    git_success_with_ceiling(root, args, None)
}

fn git_success_with_ceiling(
    root: &Path,
    args: &[&str],
    ceiling: Option<&Path>,
) -> Result<bool, String> {
    let envs: Vec<(&str, &std::ffi::OsStr)> = ceiling
        .map(|c| ("GIT_CEILING_DIRECTORIES", c.as_os_str()))
        .into_iter()
        .collect();
    let output = crate::git::run_git_output_with_deadline_and_env(
        root,
        args,
        &envs,
        Some(FIRST_PR_GIT_DEADLINE),
    )
    .map_err(|err| format!("failed to run git: {err}"))?;
    Ok(output.status.success())
}

/// Fetch refspec with an explicit destination. In a single-branch or shallow
/// checkout the remote has no mapping for the branch, so a bare
/// `git fetch origin -- <branch>` only fills FETCH_HEAD and `origin/<branch>`
/// stays unresolved. Every printed missing-base fetch uses this one spelling.
pub(crate) fn base_fetch_refspec(branch: &str) -> String {
    format!("+refs/heads/{branch}:refs/remotes/origin/{branch}")
}

fn fetch_base_command(options: &FirstPrOptions) -> String {
    if let Some(branch) = options.base.strip_prefix("origin/") {
        if branch.is_empty() {
            // Fail closed (#7368): an `origin/` base with an empty branch is
            // an invalid ref that no fetch spelling can make resolve, so
            // fetch-everything advice would be dead recovery. Point at a
            // rerun with a valid base instead; the example ref is concrete so
            // the line stays safe to copy into a shell (an unquoted `<ref>`
            // would parse as redirection).
            return format!(
                "ripr {} --root {} --base origin/main --head HEAD",
                options.command,
                shell_arg(&options.command_root())
            );
        }
        format!(
            "git -C {} fetch origin -- {}",
            shell_arg(&options.command_root()),
            shell_arg(&base_fetch_refspec(branch))
        )
    } else {
        format!(
            "git -C {} fetch --all --prune",
            shell_arg(&options.command_root())
        )
    }
}

fn verify_ref_command(options: &FirstPrOptions, rev: &str) -> String {
    format!(
        "git -C {} rev-parse --verify {}",
        shell_arg(&options.command_root()),
        shell_arg(&format!("{rev}^{{commit}}"))
    )
}

/// Human-facing suggested command (#4006 named non-claim): this string is
/// rendered into a blocked-selection message for the operator to read and
/// run — it is never executed by ripr and its output is never machine-parsed,
/// so no path identity flows through it. It intentionally stays
/// human-readable (no `-z`): NUL-delimited output is a machine grammar, and
/// suggesting it to a human reader would degrade the message it lives in.
fn diff_range_command(options: &FirstPrOptions) -> String {
    format!(
        "git -C {} diff --name-only --no-ext-diff {}",
        shell_arg(&options.command_root()),
        shell_arg(&format!("{}...{}", options.base, options.head))
    )
}

/// Fetch the base branch with its full history into a shallow clone. Unlike a
/// bare `fetch --unshallow`, the explicit refspec creates `origin/<base>` even
/// in a single-branch clone. Without a nameable `origin/<branch>` base there
/// is nothing to fetch by name, so it falls back to the plain unshallow.
fn fetch_base_deep_command(options: &FirstPrOptions) -> String {
    match options.base.strip_prefix("origin/") {
        Some(branch) if !branch.is_empty() => format!(
            "git -C {} fetch --unshallow origin -- {}",
            shell_arg(&options.command_root()),
            shell_arg(&base_fetch_refspec(branch))
        ),
        _ => unshallow_command(options),
    }
}

fn unshallow_command(options: &FirstPrOptions) -> String {
    format!(
        "git -C {} fetch --unshallow",
        shell_arg(&options.command_root())
    )
}

fn doctor_command(root: &str) -> String {
    format!("ripr doctor --root {}", shell_arg(root))
}

fn with_extension(path: &str, extension: &str) -> String {
    let mut path = PathBuf::from(path);
    path.set_extension(extension);
    path.display().to_string().replace('\\', "/")
}

/// Join a possibly relative path onto the command root, without carrying the
/// root's own `.` into every path this command prints.
///
/// `ripr first-pr --root .` makes `root` end in a `CurDir` component, so a
/// plain `root.join(...)` renders as `/repo/./target/ripr/reports/start-here.md`
/// in the `Start here:`, `Artifacts:` and `Wrote` lines — a path nobody would
/// type, on the command whose whole job is handing a reader a file to open.
/// Collecting the components drops the interior `CurDir` while keeping both a
/// leading `./`, which other surfaces already render, and every `ParentDir`:
/// dropping a `..` would name a different directory. The filesystem target is
/// unchanged either way.
fn resolve_path(root: &Path, path: &str) -> PathBuf {
    let candidate = Path::new(path);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        root.join(candidate)
    };
    let resolved: PathBuf = joined.components().collect();
    // A path made only of `.` components keeps one `CurDir` and collects back
    // to `.`, so the fallback is for the empty-path case alone, which would
    // name nothing at all.
    if resolved.as_os_str().is_empty() {
        return PathBuf::from(".");
    }
    resolved
}

fn normalized_path(path: &Path) -> String {
    let text = path
        .display()
        .to_string()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase();
    // A Windows `canonicalize` yields a verbatim prefix (`//?/D:/...`,
    // `//?/UNC/host/share`) that names the same directory as the plain form,
    // so a ledger recorded canonically is not a foreign root.
    match text.strip_prefix("//?/") {
        Some(rest) => match rest.strip_prefix("unc/") {
            Some(unc) => format!("//{unc}"),
            None => rest.to_string(),
        },
        None => text,
    }
}

/// The selected root first-pr displays are rendered against: `--root` as
/// the invocation spelled it, which `loop_commands::bound_root` resolves
/// once against this process's working directory — the same directory
/// `repo_root` resolved it against. Typed recovery binds to the same root so
/// a display and its spec cannot name different repositories (#3999).
fn display_selected_root(options: &FirstPrOptions) -> &Path {
    Path::new(&options.root)
}

fn repo_root() -> Result<PathBuf, String> {
    env::current_dir().map_err(|err| format!("failed to resolve current directory: {err}"))
}

#[cfg(test)]
mod tests;
