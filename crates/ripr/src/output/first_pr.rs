use crate::agent::command_words::tokenize_command_words;
use crate::agent::loop_commands::{PILOT_BEFORE_SNAPSHOT_ARTIFACT, display_path, shell_arg};
use crate::app::receipt::receipt_default_path;
use crate::output::path::human_path;
use crate::output::start_here_state::start_here_output_state_is_known;
#[cfg(test)]
#[cfg(not(windows))]
use crate::testing::cwd_placeholder::{project_cwd_text, project_renderer_cwd, project_root_text};
use serde_json::Value;
use std::env;
use std::path::{Path, PathBuf};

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

mod artifacts;
mod freshness;
mod gap_repair;
mod git_support;
mod ledger_commands;
mod ledger_selection;
mod options;
mod packet;
mod pilot_snapshot;
mod preflight;
#[cfg(test)]
pub(crate) use preflight::preflight_project_check_text;
mod rendering;
mod review_cards;
mod run_chain;
mod selection;
mod validation;

use artifacts::{
    bool_path, first_string_array_item, gap_records, read_json, read_json_with_digest,
    string_from_sources, string_path, u64_from_sources,
};
use freshness::start_here_packet_version_freshness;
pub(crate) use freshness::{start_here_json_version_freshness, start_here_version_stale_detail};
#[cfg(test)]
use gap_repair::{
    first_pr_language_is_supported, recommended_gap_repair_command, top_gap_from_record,
};
use gap_repair::{focused_proof_intent, is_first_run_repairable_gap};
pub(crate) use git_support::base_fetch_refspec;
use git_support::{CommandOutput, git_args, git_worktree_available_with_ceiling, run_git};
#[cfg(all(test, unix))]
use ledger_commands::check_output_gap_ledger_command;
#[cfg(test)]
use ledger_commands::rerun_check_output_gap_ledger_command;
use ledger_commands::{
    available_repo_exposure, changed_preview_code, regenerate_check_output_gap_ledger_command,
    regenerate_gap_ledger_command, regenerate_repo_exposure_command,
    regenerate_repo_exposure_gap_ledger_command, uses_check_output_gap_ledger,
};
use ledger_selection::{
    direct_check_output_bound_to_root, is_check_output_derived, missing_gap_ledger_selection,
    repo_exposure_latency_report_available, requires_no_action_source_limit, root_mismatch,
    select_from_gap_ledger,
};
#[cfg(test)]
use ledger_selection::{
    latency_report_schema_is_readable, missing_repo_exposure_selection, unbound_no_action_limit,
};
use options::PreviewChange;
pub(crate) use options::{FIRST_PR_HELP, FirstPrOptions};
#[cfg(test)]
use packet::render_start_here_packet_with_selection;
pub(super) use packet::saved_python_repair_is_stale;
use packet::{
    materialize_check_output_gap_ledger, render_start_here_packet,
    render_start_here_recovery_packet,
};
use preflight::preview_project;
use preflight::{git_preflight_recovery, root_preflight_recovery};
#[cfg(test)]
use rendering::markdown_code_or_text;
use rendering::{render_start_here_markdown_named, start_here_cli_summary};
#[cfg(test)]
use review_cards::top_gap_from_review_card;
use review_cards::{CardFallback, review_card_repair_start, review_comments_regeneration_command};
use selection::{Selection, TopGapSelection};

#[cfg(test)]
fn render_start_here_markdown(packet: &Value) -> String {
    render_start_here_markdown_named("first-pr", packet)
}

/// Whether a `blocked` selection only means that nothing comes with a ready
/// repair: the analysis reports were read, and a person has to look next. The
/// packet state stays `blocked_artifact`; the CLI and the CI job summary say
/// "manual review needed" (#20339).
pub(crate) fn needs_manual_review(selected: &Value) -> bool {
    matches!(
        selected["reason_code"].as_str(),
        Some("changed_gaps_without_repair_start" | "source_currentness_unavailable")
    )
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
    let resolution = omitted_base_resolution(&repo, &options);
    let base = match &resolution {
        Some(base) => base.as_deref().ok(),
        None => Some(options.base.as_str()),
    };
    options.preview_change = base.map_or(PreviewChange::None, |base| {
        changed_preview_code(&resolve_path(&repo, &options.root), base, &options.head)
    });
    print_side_effect_disclosure(&repo, &options);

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
        ensure_default_outputs_contained(&repo, &options)?;
        if options.run_chain {
            run_missing_artifact_chain(&repo, &options)?;
        }
        write_first_pr(&repo, &options)
    }
}

/// Refuse before the first write when a link in the checkout would move one of
/// this run's outputs out of it. Only paths this run writes are judged, so an
/// unrelated `target` link does not block an independent `--output-dir`. The
/// `--run-chain` steps are judged from their plan, before the first one runs.
fn ensure_default_outputs_contained(repo: &Path, options: &FirstPrOptions) -> Result<(), String> {
    let root = resolve_path(repo, &options.root);
    let output_root = if root_preflight_recovery(&root, options).is_some() {
        repo
    } else {
        &root
    };
    let contained = crate::atomic_file::ensure_output_tree_contained;
    contained(output_root, Path::new(&options.out_dir))?;
    if options.check_output.is_some() {
        contained(&root, Path::new(&options.gap_ledger))?;
    }
    Ok(())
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
        run_chain::ChainPlan::Steps(steps) => {
            run_chain::ensure_step_outputs_contained(&root, options, &steps)?;
            run_chain::run_steps(&root, options, &steps)
        }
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
    // Python and TypeScript roots without a Cargo manifest, and pull requests
    // that change only such code, build the ledger from one `ripr check` run,
    // not from a repo-exposure scan or review cards.
    let (steps, first_artifact) = if uses_check_output_gap_ledger(root, options) {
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
        selected.gap_ledger = recorded_locator(
            owner
                .select(Path::new(&options.gap_ledger), &root, &base)?
                .to_str()
                .ok_or("invalid first-run ledger path; pass a UTF-8 path to --gap-ledger")?,
            cfg!(windows),
        );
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
    if let Some(hint) = run_chain_hint(options, &packet) {
        println!("{hint}");
    }
    println!("Wrote {}", crate::output::path::human_path(&json_path));
    println!("Wrote {}", crate::output::path::human_path(&markdown_path));
    Ok(())
}

/// How to skip the one-command-at-a-time recovery of a missing artifact:
/// `--run-chain` runs those same commands (#20681). `None` when this run
/// already asked for it or supplied a check output, which the flag refuses.
fn run_chain_hint(options: &FirstPrOptions, packet: &Value) -> Option<String> {
    (packet["selected"]["state"] == "missing_artifact"
        && !options.run_chain
        && options.check_output.is_none())
    .then(|| {
        format!(
            "Or let first-pr run these steps: add `--run-chain` to the `ripr {}` command you just ran.",
            options.command
        )
    })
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
    // the packet it was asked to compose. A finished manual-review packet is
    // not missing evidence (#21854).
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

/// Shell words of a single `ripr ...` command, read with POSIX quoting (the
/// `shell_arg` form every receipt command is rendered in), each with whether
/// any part of it was quoted. `None` for a command this reader cannot take literally:
/// unbalanced quotes, a trailing escape, another program, or an unquoted
/// shell operator (a redirect or a chained command writes elsewhere).
fn ripr_command_words(command: &str) -> Option<Vec<(String, bool)>> {
    let words = tokenize_command_words(command, |_, _| false, |_| false)?.pop()?;
    if words.first().map(|(word, _)| word.as_str()) != Some("ripr") {
        return None;
    }
    let operator = words.iter().any(|(word, quoted)| {
        !quoted && matches!(word.as_str(), ">" | ">>" | "|" | "&&" | "||" | ";")
    });
    (!operator).then_some(words)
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
    is_receipt_write.then(|| human_path(&receipt_default_path(gap)))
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

fn command_like_path(value: &Value, path: &[&str]) -> Option<String> {
    string_path(value, path).filter(|text| text.trim_start().starts_with("ripr "))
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

/// `PathBuf::with_file_name` pushes the host separator, so a selected ledger
/// would be recorded as `target/ripr/reports\saved.json` on Windows. Record
/// the stable `/` spelling there; on Unix a backslash is a literal file byte.
fn recorded_locator(text: &str, windows: bool) -> String {
    if windows {
        crate::output::path::display_path_text(text)
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests;
