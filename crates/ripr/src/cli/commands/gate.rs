//! Arg-parsing and dispatch for `ripr gate evaluate` and `ripr gate check`.
//!
//! `gate check` is a composition, not a second policy: it runs the existing
//! `review-comments` producer and hands its guidance document to the same
//! `gate evaluate` path (RIPR-SPEC-0435). This is the CLI adapter layer only. Gate evaluation and report rendering
//! live in `crate::output::gate`. This module owns argv parsing, output
//! destination selection, and exit mapping for the gate command family.

use crate::cli::CommandError;
use crate::cli::commands_options::GateOptions;
use crate::cli::help;
use crate::cli::parse::{default_output_under_root, expect_value, reconcile_root, reconcile_value};
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use super::{non_empty_path_arg, non_empty_string_arg, write_text_file};
use crate::output::gate::{GATE_STATUS_BLOCKED, GATE_STATUS_CONFIG_ERROR, GuidanceOrigin};
use previous_decision::PreviousDecision;

#[path = "gate/previous_decision.rs"]
mod previous_decision;

/// Map a failing gate-evaluate status onto the process exit contract.
/// The producer tokens live on `output::gate`; `blocked` is a completed
/// blocking decision (exit 3) and every other failing status, including
/// `config_error` and any unknown token, is could-not-complete (exit 2).
/// Callers only pass statuses `gate_decision_should_fail` already accepted.
pub(crate) fn gate_evaluate_exit_error(status: &str, message: String) -> CommandError {
    if status == GATE_STATUS_BLOCKED {
        CommandError::Decision(message)
    } else {
        CommandError::Failure(message)
    }
}

pub(in crate::cli) fn gate(args: &[String]) -> Result<(), CommandError> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_gate_help();
        return Ok(());
    }
    // The sole subcommand is implied when the first token is a flag rather
    // than a subcommand name (#7740):
    // `ripr gate --pr-guidance ...` behaves like `ripr gate evaluate --pr-guidance ...`.
    let (subcommand, rest) = match args.split_first() {
        Some((first, _)) if first.starts_with('-') => ("evaluate", args),
        Some((subcommand, rest)) => (subcommand.as_str(), rest),
        None => {
            help::print_gate_help();
            return Ok(());
        }
    };
    // The implicit form keeps its own spelling in refusals, so a script that
    // typed `ripr gate --bad` is not told about `gate evaluate` and vice versa.
    let evaluate_label = if args.first().is_some_and(|first| first == "evaluate") {
        "gate evaluate"
    } else {
        "gate"
    };
    // #21223: only a run that ends early, on a usage error or before the
    // evaluation, can leave an older decision in place.
    let previous = PreviousDecision::read(rest);
    let mut written = Vec::new();
    let result = match subcommand {
        "evaluate" => gate_evaluate(rest, evaluate_label, &mut written),
        "check" => gate_check(rest, &mut written),
        _ => {
            return Err(CommandError::from(unknown_value(
                "gate subcommand",
                subcommand,
                GATE_SUBCOMMANDS,
            )));
        }
    };
    if result.is_err() {
        previous.withdraw(&written);
    }
    result
}

const GATE_SUBCOMMANDS: &[&str] = &["evaluate", "check"];

fn gate_evaluate(
    args: &[String],
    command: &str,
    written: &mut Vec<PathBuf>,
) -> Result<(), CommandError> {
    let options = parse_gate_options_for(args, command)?;
    evaluate_and_write(&options, &GuidanceOrigin::EarlierCommand, written)
}

/// Evaluate a parsed gate request, write both reports, and map the decision
/// onto the exit contract. Shared by `gate evaluate` and `gate check` so the
/// two commands cannot drift into separate decision or exit paths. Each report
/// this run wrote is added to `written`.
fn evaluate_and_write(
    options: &GateOptions,
    guidance_origin: &GuidanceOrigin,
    written: &mut Vec<PathBuf>,
) -> Result<(), CommandError> {
    crate::atomic_file::ensure_report_output_contained(&options.input.root)?;
    // Surface the missing-input requirement directly instead of burying it
    // inside the gate-decision.json config_errors array (#2589 review).
    // Only `--pr-guidance` and `--gap-ledger` feed gate candidates.
    // `--baseline` is a comparison input, not a candidate source (#7654);
    // `--repo-exposure` is advisory context the producer never reads for
    // candidates, so a repo-exposure-only run would always end as a
    // config_error after writing reports (#7741). Refuse both up front and
    // name the inputs that actually feed candidates.
    if options.input.pr_guidance.is_none() && options.input.gap_ledger.is_none() {
        return Err(CommandError::from(missing_candidate_input_message(
            &options.input,
        )));
    }
    let report = output::gate::build_gate_decision_report_for(&options.input, guidance_origin)?;
    // Mode disclosure is only meaningful after a completed evaluation (#7447).
    // A config_error report is a written fail-closed artifact, not a mode
    // decision: the run never applied visible-only to findings.
    if let Some(warning) = default_visible_only_warning_for_completed_report(
        options.mode_explicit,
        !std::io::stderr().is_terminal(),
        output::gate::gate_decision_status(&report),
    ) {
        eprintln!("{warning}");
    }
    for unavailable in output::gate::gate_decision_unavailable_inputs(&report) {
        // "optional labels_json PATH is unavailable: why" names the field;
        // say the flag the caller typed.
        let rest = unavailable.strip_prefix("optional ").unwrap_or(unavailable);
        let (field, detail) = rest.split_once(' ').unwrap_or((rest, ""));
        let flag = format!("--{}", field.replace('_', "-"));
        if !unavailable.contains(" is unavailable: ") {
            // #21198: a labels file that parsed but was not read as labels.
            eprintln!(
                "ripr gate: {flag} {detail}. Write the labels as a JSON array, or an object with a `labels` array, of strings or objects with a string `name`, then rerun"
            );
            continue;
        }
        eprintln!(
            "ripr gate: {flag} {detail}; the decision was evaluated without it. Pass a readable file of the kind {flag} names, or drop the flag"
        );
    }
    if let Some(warning) = output::gate::gate_decision_other_commit_warning(&report) {
        eprintln!("ripr gate: {warning}");
    }
    if let Some(detail) = output::gate::gate_decision_baseline_change(&report) {
        eprintln!("ripr gate: {detail}");
    }
    let rendered_json = output::gate::render_gate_decision_json(&report)?;
    let rendered_md = output::gate::render_gate_decision_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    written.push(options.out.clone());
    write_text_file(&options.out_md, &rendered_md)?;
    written.push(options.out_md.clone());
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    // An exit 0 would otherwise not tell a waived or unjudged change from a pass.
    for line in output::gate::gate_decision_console_lines(&report) {
        eprintln!("ripr gate {line}");
    }
    // #21204: seams the review cap left out got no decision. Say so here as
    // well as in the report, so an exit-0 run is not silent about them.
    let cap_notice = output::gate::gate_decision_cap_omission_notice(&report);
    if output::gate::gate_decision_should_fail(&report) {
        let detail = output::gate::gate_decision_inline_detail(&report);
        if let Some(notice) = cap_notice.as_deref().filter(|n| !detail.contains(*n)) {
            eprintln!("ripr gate: {notice}");
        }
        let message = format!(
            "ripr gate decision is {}{}; see {} for the full report",
            output::gate::gate_decision_status(&report),
            detail,
            options.out.display()
        );
        // A config_error means the evaluation could not complete (exit 2);
        // only a completed evaluation reaching its blocking decision is a
        // Decision (exit 3).
        return Err(gate_evaluate_exit_error(
            output::gate::gate_decision_status(&report),
            message,
        ));
    }
    if let Some(notice) = cap_notice {
        eprintln!("ripr gate: {notice}");
    }
    // #21220: exit 0 otherwise reads as "every changed file was judged".
    for warning in output::gate::gate_decision_unjudged_files(&report) {
        eprintln!("ripr gate: this result does not cover every changed file: {warning}");
    }
    Ok(())
}

#[cfg(test)]
fn parse_gate_options(args: &[String]) -> Result<GateOptions, String> {
    parse_gate_options_for(args, "gate evaluate")
}

/// `command` names the command actually run in a refused-root message, so
/// `gate check` does not blame `gate evaluate` (#15249).
fn parse_gate_options_for(args: &[String], command: &str) -> Result<GateOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut repo_exposure = None;
    let mut pr_guidance = None;
    let mut gap_ledger = None;
    let mut sarif_policy = None;
    let mut labels_json = None;
    let mut labels = Vec::new();
    let mut agent_verify = None;
    let mut agent_receipt = None;
    let mut recommendation_calibration = None;
    let mut mutation_calibration = None;
    let mut baseline = None;
    let mut exception_policy = None;
    let mut acknowledgements = None;
    let mut mode = output::gate::GateMode::VisibleOnly;
    let mut mode_explicit = false;
    let mut acknowledgement_labels = Vec::new();
    let mut out = None;
    let mut out_md = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", command)?;
                let reconciled = reconcile_root(&root, root_explicit, &value, command)?;
                root = reconciled;
                root_explicit = true;
            }
            "--repo-exposure" => {
                i += 1;
                super::set_single_path(&mut repo_exposure, args, i, "--repo-exposure", command)?;
            }
            "--pr-guidance" => {
                i += 1;
                super::set_single_path(&mut pr_guidance, args, i, "--pr-guidance", command)?;
            }
            "--gap-ledger" => {
                i += 1;
                super::set_single_path(&mut gap_ledger, args, i, "--gap-ledger", command)?;
            }
            "--sarif-policy" => {
                i += 1;
                super::set_single_path(&mut sarif_policy, args, i, "--sarif-policy", command)?;
            }
            "--labels-json" => {
                i += 1;
                super::set_single_path(&mut labels_json, args, i, "--labels-json", command)?;
            }
            "--label" => {
                i += 1;
                labels.push(non_empty_string_arg(args, i, "--label", command)?);
            }
            "--agent-verify" => {
                i += 1;
                super::set_single_path(&mut agent_verify, args, i, "--agent-verify", command)?;
            }
            "--agent-receipt" => {
                i += 1;
                super::set_single_path(&mut agent_receipt, args, i, "--agent-receipt", command)?;
            }
            "--recommendation-calibration" => {
                i += 1;
                super::set_single_path(
                    &mut recommendation_calibration,
                    args,
                    i,
                    "--recommendation-calibration",
                    command,
                )?;
            }
            "--mutation-calibration" => {
                i += 1;
                super::set_single_path(
                    &mut mutation_calibration,
                    args,
                    i,
                    "--mutation-calibration",
                    command,
                )?;
            }
            "--baseline" => {
                i += 1;
                super::set_single_path(&mut baseline, args, i, "--baseline", command)?;
            }
            "--exception-policy" => {
                i += 1;
                super::set_single_path(
                    &mut exception_policy,
                    args,
                    i,
                    "--exception-policy",
                    command,
                )?;
            }
            "--acknowledgements" => {
                i += 1;
                super::set_single_path(
                    &mut acknowledgements,
                    args,
                    i,
                    "--acknowledgements",
                    command,
                )?;
            }
            "--mode" => {
                i += 1;
                mode_explicit = true;
                mode = output::gate::GateMode::parse(expect_value(args, i, "--mode")?)?;
            }
            "--acknowledgement-label" => {
                i += 1;
                acknowledgement_labels.push(non_empty_string_arg(
                    args,
                    i,
                    "--acknowledgement-label",
                    command,
                )?);
            }
            "--out" => {
                i += 1;
                super::set_single_path(&mut out, args, i, "--out", command)?;
            }
            "--out-md" => {
                i += 1;
                super::set_single_path(&mut out_md, args, i, "--out-md", command)?;
            }
            other => return Err(unknown_argument(command, other)),
        }
        i += 1;
    }

    // #15378: the default report lands under --root, where ci-summary and
    // the report's own hints read it; an explicit --out keeps its meaning.
    let out =
        out.unwrap_or_else(|| default_output_under_root(&root, output::gate::DEFAULT_GATE_OUT));
    let out_md = out_md.unwrap_or_else(|| output::gate::markdown_path_for(&out));
    // Explicit destinations follow the invoking cwd, independently of --root. Resolve
    // relative/absolute spellings without traversing the filesystem, then use
    // the shared native lexical comparison (no symlink/case-folding guarantee).
    let absolute_out =
        std::path::absolute(&out).map_err(|err| format!("gate could not resolve --out: {err}; pass a path whose directory exists, such as `--out target/ripr/gate.json`"))?;
    let absolute_out_md = std::path::absolute(&out_md)
        .map_err(|err| format!("gate could not resolve --out-md: {err}; pass a path whose directory exists, such as `--out-md target/ripr/gate.md`"))?;
    if output::path::same_output_leaf(&absolute_out, &absolute_out_md) {
        return Err(
            "gate --out and --out-md must not be the same path; choose distinct JSON and Markdown destinations"
                .to_string(),
        );
    }
    crate::cli::commands_context::ensure_command_root_dir(&root, command)?;
    Ok(GateOptions {
        input: output::gate::GateEvaluateInput {
            root,
            repo_exposure,
            pr_guidance,
            gap_ledger,
            sarif_policy,
            labels_json,
            labels,
            agent_verify,
            agent_receipt,
            recommendation_calibration,
            mutation_calibration,
            baseline,
            mode,
            acknowledgement_labels,
            exception_policy,
            acknowledgements,
        },
        out,
        out_md,
        mode_explicit,
    })
}

/// Default guidance path for `gate check`: the same path `review-comments`
/// writes by default, so the gate report names the document CI already
/// archives.
const DEFAULT_GATE_CHECK_GUIDANCE: &str = "target/ripr/review/comments.json";

/// A parsed `gate check` request: the producer argv for `review-comments` and
/// the fully validated `gate evaluate` options that consume its output.
#[derive(Debug)]
struct GateCheckPlan {
    review_comments_args: Vec<String>,
    guidance_out: PathBuf,
    /// True when `--guidance-out` was passed. A defaulted guidance path sits
    /// under `<root>/target/ripr` (#15378), which the root's report-output
    /// containment already guards; only an explicit path, which resolves
    /// against the invoking directory, takes the cwd containment checks.
    guidance_explicit: bool,
    gate: GateOptions,
}

/// `ripr gate check`: run `review-comments`, then `gate evaluate` over the
/// guidance it wrote, in one process with one exit status.
///
/// Fail-closed contract: a stale guidance document from an earlier run is
/// removed first, so a producer that fails before writing leaves no document
/// and the gate's `config_error` path (exit 2) decides, naming that failure. A producer
/// that writes an incomplete or refused document is likewise a
/// `config_error`. No decision is derived here; `evaluate_and_write` owns it.
fn gate_check(args: &[String], written: &mut Vec<PathBuf>) -> Result<(), CommandError> {
    gate_check_with_producer(args, written, super::review_comments)
}

/// `gate check` over an injectable producer, so tests can prove the
/// fail-closed contract for a producer that writes guidance and then fails.
fn gate_check_with_producer(
    args: &[String],
    written: &mut Vec<PathBuf>,
    produce: impl FnOnce(&[String]) -> Result<(), String>,
) -> Result<(), CommandError> {
    let plan = parse_gate_check_plan(args)?;
    // Refuse escaping output paths (for example a committed `target` symlink)
    // before deleting anything, not only before the producer writes.
    crate::atomic_file::ensure_report_output_contained(&plan.gate.input.root)?;
    if plan.guidance_explicit {
        crate::atomic_file::ensure_relative_output_contained(&plan.guidance_out)?;
        ensure_guidance_parent_contained(&plan.guidance_out)?;
    }
    remove_stale_guidance(&plan.guidance_out)?;
    if let Err(error) = produce(&plan.review_comments_args) {
        // The producer can fail after it wrote a complete-looking document
        // (for example its deadline or receipt write fails afterwards). An
        // errored run never feeds the gate: drop whatever it left so the
        // evaluator sees a missing input and decides config_error.
        remove_stale_guidance(&plan.guidance_out)?;
        eprintln!(
            "ripr gate check: review-comments could not complete: {error}; the gate fails closed with config_error (exit 2)"
        );
        // The evaluator writes the same failure into its config_error report
        // (#20358). stderr already printed it above, so the exit message points
        // there instead of repeating it (#15257).
        return evaluate_and_write(&plan.gate, &GuidanceOrigin::ThisRunFailed(error), written).map_err(|failure| match failure {
            CommandError::Failure(message)
                if message.starts_with("ripr gate decision is config_error") =>
            {
                CommandError::Failure(format!(
                    "gate check wrote a config_error decision because review-comments produced no guidance; fix the review-comments failure above and rerun `ripr gate check --base <rev>`; the decision report is {}",
                    plan.gate.out.display()
                ))
            }
            other => other,
        });
    }
    evaluate_and_write(&plan.gate, &GuidanceOrigin::ThisRun, written)
}

/// Refuse destinations that would overwrite each other. review-comments
/// writes the guidance JSON and its `.md` companion (the same leaf when the
/// guidance path itself ends in `.md`), and the gate then writes its two
/// reports; any shared leaf would lose the guidance or feed the gate a
/// Markdown file. Compared lexically on absolute spellings, like
/// `parse_gate_options` compares `--out` and `--out-md`.
fn refuse_overlapping_outputs(guidance_out: &Path, gate: &GateOptions) -> Result<(), String> {
    let absolute = |path: &Path, flag: &str| {
        std::path::absolute(path).map_err(|err| {
            format!(
                "gate check could not resolve {flag}: {err}; pass a path whose directory exists"
            )
        })
    };
    let guidance = absolute(guidance_out, "--guidance-out")?;
    let guidance_md = absolute(
        &super::review_comments::review_comments_markdown_path(guidance_out),
        "--guidance-out",
    )?;
    if output::path::same_output_leaf(&guidance, &guidance_md) {
        return Err(
            "gate check --guidance-out names a Markdown path; pass a JSON path such as target/ripr/review/comments.json, because review-comments writes its .md companion next to it"
                .to_string(),
        );
    }
    let out = absolute(&gate.out, "--out")?;
    let out_md = absolute(&gate.out_md, "--out-md")?;
    for produced in [&guidance, &guidance_md] {
        for report in [&out, &out_md] {
            if output::path::same_output_leaf(produced, report) {
                return Err(format!(
                    "gate check --guidance-out and the gate report path {} name the same file; choose distinct guidance and report destinations",
                    output::path::human_path(report)
                ));
            }
        }
    }
    Ok(())
}

/// A relative guidance path is resolved against the invoking directory. Its
/// existing parent must resolve inside that directory, so a committed
/// symlink on the way (for example `out -> /elsewhere`) cannot make gate
/// check delete files outside the workspace. Absolute paths are the caller's
/// explicit choice, as for the shared report guards.
fn ensure_guidance_parent_contained(path: &Path) -> Result<(), String> {
    if path.is_absolute() {
        return Ok(());
    }
    let cwd = std::env::current_dir()
        .map_err(|err| format!("gate check cannot resolve the current directory: {err}; run ripr from an existing, readable directory"))?;
    let Some(parent) = cwd.join(path).parent().map(Path::to_path_buf) else {
        return Ok(());
    };
    // Walk up to the nearest existing ancestor; missing directories are
    // created later by the producer under that ancestor.
    let mut existing = parent.as_path();
    while !existing.exists() {
        match existing.parent() {
            Some(next) => existing = next,
            None => return Ok(()),
        }
    }
    let canonical_cwd = cwd
        .canonicalize()
        .map_err(|err| format!("gate check cannot resolve the current directory: {err}; run ripr from an existing, readable directory"))?;
    let canonical_parent = existing.canonicalize().map_err(|err| {
        format!(
            "gate check cannot resolve the --guidance-out directory {}: {err}; pass a --guidance-out whose directory is readable",
            existing.display()
        )
    })?;
    if canonical_parent.starts_with(&canonical_cwd) {
        Ok(())
    } else {
        Err(format!(
            "refusing gate check --guidance-out {}: its directory resolves outside the current directory ({}); pass a path inside the workspace or an explicit absolute path",
            output::path::human_path(path),
            canonical_parent.display()
        ))
    }
}

/// Remove the guidance JSON and its Markdown companion, if present.
fn remove_stale_guidance(path: &Path) -> Result<(), String> {
    for target in [
        path.to_path_buf(),
        super::review_comments::review_comments_markdown_path(path),
    ] {
        match std::fs::remove_file(&target) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(format!(
                    "gate check could not remove the previous guidance document {}: {err}; delete it or pass --guidance-out naming a writable path, then rerun",
                    output::path::human_path(&target)
                ));
            }
        }
    }
    Ok(())
}

fn parse_gate_check_plan(args: &[String]) -> Result<GateCheckPlan, String> {
    let mut review_args: Vec<String> = Vec::new();
    let mut gate_args: Vec<String> = Vec::new();
    let mut root_explicit = false;
    let mut root = PathBuf::from(".");
    let mut base = None;
    let mut head = None;
    let mut mode = None;
    let mut guidance_out = None;
    let mut suppression_policy: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        match flag {
            // #21621: the range and the guidance path are inputs, so a
            // repeat with a different value is refused, not last-wins.
            "--base" => {
                i += 1;
                let value = non_empty_string_arg(args, i, flag, "gate check")?;
                reconcile_value(base.as_deref(), flag, &value, "gate check")?;
                base = Some(value);
            }
            "--head" => {
                i += 1;
                let value = non_empty_string_arg(args, i, flag, "gate check")?;
                reconcile_value(head.as_deref(), flag, &value, "gate check")?;
                head = Some(value);
            }
            "--timeout-ms" => {
                i += 1;
                let value = non_empty_string_arg(args, i, flag, "gate check")?;
                // Validate here so a bad budget is a usage error before any
                // file is removed, not a config_error after.
                crate::cli::commands_numeric::parse_positive_u64(&value, flag)?;
                review_args.extend([flag.to_string(), value]);
            }
            "--guidance-out" => {
                i += 1;
                let value = non_empty_path_arg(args, i, flag, "gate check")?;
                super::set_single_path_value(&mut guidance_out, value, flag, "gate check")?;
            }
            // #13895: the suppression policy belongs to the producer, so a
            // suppressed seam reaches the gate as non-blocking.
            "--suppression-policy" => {
                i += 1;
                let value = non_empty_string_arg(args, i, flag, "gate check")?;
                reconcile_value(suppression_policy.as_deref(), flag, &value, "gate check")?;
                suppression_policy = Some(value.clone());
                review_args.extend([flag.to_string(), value]);
            }
            "--mode" => {
                i += 1;
                let value = expect_value(args, i, flag)?;
                // Validate here so a bad mode fails before analysis starts.
                output::gate::GateMode::parse(value)?;
                mode = Some(value.to_string());
            }
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, flag, "gate check")?;
                root = reconcile_root(&root, root_explicit, &value, "gate check")?;
                root_explicit = true;
                review_args.extend([flag.to_string(), value.clone()]);
                gate_args.extend([flag.to_string(), value]);
            }
            "--label"
            | "--labels-json"
            | "--acknowledgement-label"
            | "--exception-policy"
            | "--acknowledgements"
            | "--baseline"
            | "--out"
            | "--out-md" => {
                i += 1;
                let value = non_empty_string_arg(args, i, flag, "gate check")?;
                gate_args.extend([flag.to_string(), value]);
            }
            other => return Err(unknown_argument("gate check", other)),
        }
        i += 1;
    }

    let base = base.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required("--base", "gate check requires --base <rev>; pass the pull request's base, for example `ripr gate check --base origin/main`")
    })?;
    let head = head.unwrap_or_else(|| "HEAD".to_string());
    // #15378: the default guidance lands under --root, next to the gate
    // report and where `reports ci-summary --root` reads it.
    let guidance_explicit = guidance_out.is_some();
    let guidance_out = guidance_out
        .unwrap_or_else(|| default_output_under_root(&root, DEFAULT_GATE_CHECK_GUIDANCE));
    review_args.extend([
        "--base".to_string(),
        base,
        "--head".to_string(),
        head,
        "--out".to_string(),
        guidance_out.display().to_string(),
    ]);

    // `review-comments --out` follows the invoking directory while gate
    // inputs resolve against `--root`; hand the gate an absolute path when a
    // root is named so both sides name the same file.
    let gate_guidance = if root_explicit || guidance_out.is_absolute() {
        std::path::absolute(&guidance_out).map_err(|err| {
            format!("gate check could not resolve --guidance-out: {err}; pass a path whose directory exists")
        })?
    } else {
        guidance_out.clone()
    };
    gate_args.extend([
        "--pr-guidance".to_string(),
        gate_guidance.display().to_string(),
        "--mode".to_string(),
        mode.unwrap_or_else(|| output::gate::GateMode::Acknowledgeable.as_str().to_string()),
    ]);
    let gate = parse_gate_options_for(&gate_args, "gate check")?;
    refuse_overlapping_outputs(&guidance_out, &gate)?;
    Ok(GateCheckPlan {
        review_comments_args: review_args,
        guidance_out,
        guidance_explicit,
        gate,
    })
}

fn missing_candidate_input_message(input: &output::gate::GateEvaluateInput) -> String {
    let received = match (input.baseline.is_some(), input.repo_exposure.is_some()) {
        (true, true) => {
            "gate evaluate received --baseline and --repo-exposure but neither is a candidate source; "
        }
        (true, false) => "gate evaluate received --baseline but it is not a candidate source; ",
        (false, true) => {
            "gate evaluate received --repo-exposure but it is not a candidate source; "
        }
        (false, false) => "",
    };
    let requirement =
        "gate evaluate requires at least one of --pr-guidance <path> or --gap-ledger <path>";
    if input.agent_receipt.is_some() || input.agent_verify.is_some() {
        format!(
            "{received}{requirement}. The --agent-receipt and --agent-verify inputs only attach evidence to existing candidates. From the repository root, run `ripr gate check --base <rev>` with your review base to write guidance for the committed diff. Then add `--pr-guidance {DEFAULT_GATE_CHECK_GUIDANCE}` to your `gate evaluate` command, even if `gate check` reports a blocking gap (exit 3)."
        )
    } else {
        format!("{received}{requirement}; see `ripr gate --help` for all options")
    }
}

const DEFAULT_VISIBLE_ONLY_WARNING: &str = "ripr: gate evaluate is using default mode visible-only; it records advisory evidence and never blocks on findings, but exception-policy violations still can. Pass --mode acknowledgeable, --mode baseline-check, or --mode calibrated-gate to opt into blocking policy.";

fn default_visible_only_warning(
    mode_explicit: bool,
    non_interactive: bool,
) -> Option<&'static str> {
    if non_interactive && !mode_explicit {
        Some(DEFAULT_VISIBLE_ONLY_WARNING)
    } else {
        None
    }
}

fn default_visible_only_warning_for_completed_report(
    mode_explicit: bool,
    non_interactive: bool,
    status: &str,
) -> Option<&'static str> {
    if status == GATE_STATUS_CONFIG_ERROR {
        None
    } else {
        default_visible_only_warning(mode_explicit, non_interactive)
    }
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
