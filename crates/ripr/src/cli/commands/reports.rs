//! CLI adapter for `ripr reports` index, gap-ledger, and TypeScript routes (#4854).

use crate::cli::commands_context::ensure_command_root;
use crate::cli::commands_options::*;
use crate::cli::commands_timestamps::generated_at_unix_ms;
use crate::cli::help;
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use std::path::{Path, PathBuf};

use super::ci_packet;
use super::ci_summary;
use super::kani_report;
use super::{non_empty_path_arg, non_empty_string_arg};
use super::{read_optional_text_for_report, write_text_file};

/// No-source refusal for `reports gap-ledger` (#14076): names a concrete
/// source and the command that produces it.
const GAP_LEDGER_REQUIRES_SOURCE: &str = "reports gap-ledger requires --records PATH, --repo-exposure PATH, or --check-output PATH; pass one source, for example `--check-output check.json` saved by `ripr check --format json > check.json`";

/// The binary's `ripr reports` entry. `ci-packet` keeps the gate's decision
/// exit (`3` when the gate blocked); every other route maps its error to `2`.
pub(in crate::cli) fn reports_command(args: &[String]) -> Result<(), crate::cli::CommandError> {
    let wants_help = args.iter().any(|arg| arg == "--help" || arg == "-h");
    match args.split_first() {
        Some((subcommand, rest)) if subcommand == "ci-packet" && !wants_help => {
            ci_packet::ci_packet_command(rest)
        }
        _ => reports(args).map_err(crate::cli::CommandError::from),
    }
}

pub(in crate::cli) fn reports(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_group_help("reports", args);
        return Ok(());
    }
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_reports_help();
        return Ok(());
    };
    match subcommand.as_str() {
        "index" => report_packet_index(rest),
        "ci-packet" => ci_packet::ci_packet(rest),
        "ci-summary" => ci_summary::ci_summary(rest),
        "gap-ledger" => gap_decision_ledger(rest),
        "kani" => kani_report::run(rest),
        "ts-limitations" => typescript_limitations(rest),
        "ts-false-actionable" => typescript_false_actionable(rest),
        _ => Err(unknown_value(
            "reports subcommand",
            subcommand,
            &[
                "index",
                "ci-packet",
                "ci-summary",
                "gap-ledger",
                "kani",
                "ts-limitations",
                "ts-false-actionable",
            ],
        )),
    }
}

fn report_packet_index(args: &[String]) -> Result<(), String> {
    let mut options = parse_report_packet_index_options(args)?;
    // #18181: `--root` names the workspace whose artifacts are indexed and
    // where the index is written. A typed `--root` is kept; otherwise resolve
    // it the way `ripr check` does. The default artifact directories are
    // ripr's own locations under that root; a typed directory flag is read as
    // typed from the current directory.
    let mut resolved_root = PathBuf::from(&options.root);
    super::resolve_implicit_command_root(&mut resolved_root, options.root_explicit)?;
    options.root = resolved_root.display().to_string();
    options.out = output::path::anchor_under_root(&resolved_root, &options.out);
    options.out_md = output::path::anchor_under_root(&resolved_root, &options.out_md);
    let artifact_dir = |typed: Option<PathBuf>, default: &str| {
        typed.unwrap_or_else(|| output::path::anchor_under_root(&resolved_root, Path::new(default)))
    };
    ensure_command_root(Path::new(&options.root), "reports index")?;
    let input = output::report_packet_index::ReportPacketIndexInput {
        root: options.root,
        generated_at: report_packet_index_generated_at()?,
        reports_dir: artifact_dir(options.reports_dir, "target/ripr/reports"),
        review_dir: artifact_dir(options.review_dir, "target/ripr/review"),
        receipts_dir: artifact_dir(options.receipts_dir, "target/ripr/receipts"),
        workflow_dir: artifact_dir(options.workflow_dir, "target/ripr/workflow"),
        agent_dir: artifact_dir(options.agent_dir, "target/ripr/agent"),
        pilot_dir: artifact_dir(options.pilot_dir, "target/ripr/pilot"),
        ci_dir: artifact_dir(options.ci_dir, "target/ci"),
    };
    let report = output::report_packet_index::build_report_packet_index_report(input);
    let rendered_json = output::report_packet_index::render_report_packet_index_json(&report)?;
    let rendered_md = output::report_packet_index::render_report_packet_index_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    Ok(())
}

fn gap_decision_ledger(args: &[String]) -> Result<(), String> {
    let mut options = parse_gap_decision_ledger_options(args)?;
    // #18181: `--root` anchors the default and relative ledger paths; the
    // source (`--records`, `--repo-exposure`, `--check-output`) is read as
    // typed from the current directory.
    let mut resolved_root = PathBuf::from(&options.root);
    super::resolve_implicit_command_root(&mut resolved_root, options.root_explicit)?;
    options.root = resolved_root.display().to_string();
    options.out = output::path::anchor_under_root(&resolved_root, &options.out);
    options.out_md = output::path::anchor_under_root(&resolved_root, &options.out_md);
    refuse_gap_ledger_output_naming_input(&options)?;
    // A root that is not a directory cannot be analyzed, whether or not the
    // source reads: refuse (exit 2 per docs/EXIT_CODES.md) before writing a
    // ledger and exiting 0 as if the run succeeded.
    if !Path::new(&options.root).is_dir() {
        return Err(format!(
            "reports gap-ledger --root {} is not a directory; pass the repository root with --root",
            options.root
        ));
    }
    // Persist the producer's selected directory, not a label that a consumer
    // would resolve in its own invocation directory (#7382).
    let selected_root = std::fs::canonicalize(&options.root).map_err(|error| {
        format!(
            "resolve gap-ledger root {} failed: {error}; pass an existing directory as `--root`",
            options.root
        )
    })?;
    use output::first_run_ledger::{self, Transaction};
    first_run_ledger::check_output_path(&options.out, &selected_root, true)?;
    first_run_ledger::check_output_path(&options.out_md, &selected_root, false)?;
    let transaction = Transaction::acquire(&options.out, &selected_root)?;
    let preview = transaction.as_ref().and_then(|owner| {
        let base = std::env::var(first_run_ledger::PACKET_BASE).ok()?;
        if !matches!(options.source, GapDecisionLedgerSource::RepoExposure(_))
            || !owner.is_canonical(&options.out)
        {
            return None;
        }
        owner.preview(&selected_root, &base)
    });
    let records_path = ledger_source_path(options.source.path())?;
    // An unreadable source means the command could not complete for the same
    // reason: refuse before writing a `blocked` ledger.
    let records_json = read_optional_text_for_report(options.source.label(), options.source.path())
        .map_err(|error| {
            format!(
                "{error}; generate it first with {} or pass the correct path",
                gap_ledger_source_producer(
                    &options.source,
                    &crate::agent::loop_commands::shell_arg(&options.root)
                )
            )
        })?;
    let input = output::gap_decision_ledger::GapDecisionLedgerInput {
        // `root` is consumed as a native path. Display escaping would turn
        // a literal `%` into a different directory named `%25` (#7382). On
        // Windows the canonical root is a `\\?\` verbatim path; fold it to
        // the stable command spelling that `check` records as `root`, so the
        // ledger's `root` equals its `input_root` (#19665). Unix is unchanged.
        root: crate::agent::loop_commands::root_path_text_for_host(
            selected_root.to_str().ok_or_else(|| {
                format!(
                    "reports gap-ledger root {} resolves to a non-UTF-8 path; select a UTF-8 repository root",
                    options.root
                )
            })?,
            cfg!(windows),
        ),
        generated_at: gap_decision_ledger_generated_at()?,
        source_kind: options.source.kind(),
        records_path,
        records_json: Ok(records_json),
    };
    let mut report = output::gap_decision_ledger::build_gap_decision_ledger_report(input);
    output::gap_decision_ledger::stamp_gap_decision_ledger_source_subject(
        &mut report,
        &selected_root,
    )?;
    let rendered_json = output::gap_decision_ledger::render_gap_decision_ledger_json(&report)?;
    let rendered_md = output::gap_decision_ledger::render_gap_decision_ledger_markdown(&report);
    let selected = preview.filter(|_| {
        serde_json::from_str(&rendered_json)
            .is_ok_and(|ledger| first_run_ledger::repo_scoped_only(&ledger))
    });
    if let Some(owner) = &transaction {
        owner.begin(&options.out, rendered_json.as_bytes(), selected.as_ref())?;
    }
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    if let Some(owner) = &transaction {
        owner.finish(rendered_json.as_bytes(), selected.as_ref())?;
    }
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    // A readable source that is not this kind's input (invalid JSON, an
    // empty file, another artifact) means the command could not complete
    // (exit 2, docs/EXIT_CODES.md). The `blocked` ledger is still written
    // first so it replaces any earlier ledger at `--out`: a stale ledger left
    // in place would be read downstream as this run's result (#14311).
    if let Some(cause) = report.source_parse_error() {
        return Err(gap_ledger_source_refusal(
            &options.source,
            &options.root,
            cause,
        ));
    }
    // A source that parsed but is a producer refusal (`downstream_consumable:
    // false`) means nothing was analyzed, so the ledger cannot be built from
    // it either: same exit 2 after the `blocked` write (#14434).
    if let Some(refusal) = report.source_refusal() {
        // A saved `blocked` ledger keeps `run_limitations[]` routes, but a
        // refusal disclosed only in `analysis_scope` is saved marker-only, so
        // only name a route the source actually records.
        let route_hint = match report.source_refusal_repair_route() {
            Some(route) => format!(" after following its repair_route `{route}`"),
            None => " (it records no repair_route; narrow the diff or scope budget if it was refused as oversized)".to_string(),
        };
        return Err(format!(
            "reports gap-ledger {} {} is {refusal}: nothing was analyzed, so the ledger was written as `blocked` with no records. Re-run the check that produced it{route_hint}, then rebuild this ledger from that fresh output",
            source_flag(&options.source),
            output::path::human_path(options.source.path()),
        ));
    }
    Ok(())
}

fn source_flag(source: &GapDecisionLedgerSource) -> &'static str {
    match source {
        GapDecisionLedgerSource::Records(_) => "--records",
        GapDecisionLedgerSource::RepoExposure(_) => "--repo-exposure",
        GapDecisionLedgerSource::CheckOutput(_) => "--check-output",
    }
}

fn ledger_source_path(path: &Path) -> Result<String, String> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| format!("resolve gap-ledger source path failed: {error}; run `ripr` from an existing directory (the current one may have been deleted)"))?
            .join(path)
    };
    Ok(output::baseline_delta::display_path(&absolute))
}

/// The refusal for a readable `reports gap-ledger` source that is not a valid
/// input of its kind: the flag and path, the parse cause, that the ledger was
/// written as `blocked`, and the command that produces a valid input (#14311).
fn gap_ledger_source_refusal(source: &GapDecisionLedgerSource, root: &str, cause: &str) -> String {
    let root = crate::agent::loop_commands::shell_arg(root);
    let (flag, expected) = match source {
        GapDecisionLedgerSource::Records(_) => (
            "--records",
            "GapRecord JSON (a records/gap_records/cases object or a record array)",
        ),
        GapDecisionLedgerSource::RepoExposure(_) => ("--repo-exposure", "repo-exposure JSON"),
        GapDecisionLedgerSource::CheckOutput(_) => ("--check-output", "`ripr check` JSON output"),
    };
    let producer = gap_ledger_source_producer(source, &root);
    // The parsers end their causes with a generic regenerate remedy; this
    // refusal names the concrete producer instead, so keep one remedy.
    let cause = cause
        .strip_suffix("; regenerate the input with the command that wrote it, then rerun")
        .unwrap_or(cause);
    // A cause that already names its own next step (a repo-exposure file
    // that does not cover the repository, #23777) keeps it alone: the generic
    // producer writes a seam-limited file in the same repository.
    if cause.contains("next step:") {
        return format!(
            "reports gap-ledger {flag} {} could not be read as {expected}: {cause}; the ledger was written as `blocked` with no records",
            output::path::human_path(source.path()),
        );
    }
    format!(
        "reports gap-ledger {flag} {} could not be read as {expected}: {cause}; the ledger was written as `blocked` with no records. Pass the right file, or generate one with {producer}",
        output::path::human_path(source.path()),
    )
}

/// The command that produces a valid input for the ledger source flag the
/// user passed. A missing `--check-output` file must not be sent to
/// `ripr pilot`, which writes repo-exposure evidence, not check JSON (#15257).
fn gap_ledger_source_producer(source: &GapDecisionLedgerSource, shell_root: &str) -> String {
    match source {
        GapDecisionLedgerSource::Records(_) => {
            "`ripr reports gap-ledger --repo-exposure PATH` or `--check-output PATH` to derive records instead".to_string()
        }
        GapDecisionLedgerSource::RepoExposure(_) => {
            format!("`ripr pilot --root {shell_root}` (pass the repo-exposure.json it writes)")
        }
        GapDecisionLedgerSource::CheckOutput(_) => "`ripr check --format json > check.json`".to_string(),
    }
}

fn typescript_limitations(args: &[String]) -> Result<(), String> {
    let options = parse_typescript_limitations_options(args)?;
    // An unreadable check output means the command could not complete:
    // surface the read failure (exit 2 per docs/EXIT_CODES.md) instead of
    // writing a `blocked` report and exiting 0 as if the run succeeded.
    let check_output_json = read_optional_text_for_report("check output", &options.check_output)?;
    let input = output::typescript_limitations::TypeScriptLimitationLeaderboardInput {
        root: options.root,
        generated_at: typescript_limitations_generated_at()?,
        check_output_path: output::baseline_delta::display_path(&options.check_output),
        check_output_json: Ok(check_output_json),
    };
    let report =
        output::typescript_limitations::build_typescript_limitation_leaderboard_report(input);
    let rendered_json =
        output::typescript_limitations::render_typescript_limitation_leaderboard_json(&report)?;
    let rendered_md =
        output::typescript_limitations::render_typescript_limitation_leaderboard_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    let reasons = output::typescript_limitations::typescript_limitation_blocked_reasons(&report);
    if !reasons.is_empty() {
        return Err(format!(
            "reports ts-limitations could not use --check-output: {}; the report was written as `blocked`. Pass --check-output naming `ripr check --format json` output, e.g. `ripr check --format json > check.json`",
            reasons.join("; ")
        ));
    }
    Ok(())
}

fn typescript_false_actionable(args: &[String]) -> Result<(), String> {
    let options = parse_typescript_false_actionable_options(args)?;
    // #15249: the shared root refusal, before the corpus is read or a report
    // is written. `--root` is the report's label; its outputs follow `--out`.
    crate::cli::commands_context::ensure_command_root_dir(
        Path::new(&options.root),
        "reports ts-false-actionable",
    )?;
    // An unreadable corpus means the command could not complete: surface the
    // read failure (exit 2 per docs/EXIT_CODES.md) instead of writing a
    // `blocked` report and exiting 0 as if the run succeeded.
    let corpus_json =
        read_optional_text_for_report("TypeScript false-actionable audit corpus", &options.corpus)?;
    let input = output::typescript_false_actionable::TypeScriptFalseActionableAuditInput {
        root: options.root,
        generated_at: typescript_false_actionable_generated_at()?,
        corpus_path: output::baseline_delta::display_path(&options.corpus),
        corpus_json: Ok(corpus_json),
    };
    let report =
        output::typescript_false_actionable::build_typescript_false_actionable_audit_report(input);
    let rendered_json =
        output::typescript_false_actionable::render_typescript_false_actionable_audit_json(
            &report,
        )?;
    let rendered_md =
        output::typescript_false_actionable::render_typescript_false_actionable_audit_markdown(
            &report,
        );
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    let reasons =
        output::typescript_false_actionable::typescript_false_actionable_blocked_reasons(&report);
    if !reasons.is_empty() {
        return Err(format!(
            "reports ts-false-actionable could not use --corpus: {}; the report was written as `blocked`. Pass --corpus naming a TypeScript false-actionable audit corpus JSON with schema_version 0.1",
            reasons.join("; ")
        ));
    }
    Ok(())
}

fn parse_report_packet_index_options(args: &[String]) -> Result<ReportPacketIndexOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "reports index",
        &[
            "--reports-dir",
            "--review-dir",
            "--receipts-dir",
            "--workflow-dir",
            "--agent-dir",
            "--pilot-dir",
            "--ci-dir",
            "--out",
            "--out-md",
        ],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut reports_dir = None;
    let mut review_dir = None;
    let mut receipts_dir = None;
    let mut workflow_dir = None;
    let mut agent_dir = None;
    let mut pilot_dir = None;
    let mut ci_dir = None;
    let mut out = PathBuf::from(output::report_packet_index::DEFAULT_REPORT_PACKET_INDEX_OUT);
    let mut out_md = PathBuf::from(output::report_packet_index::DEFAULT_REPORT_PACKET_INDEX_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "reports index")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "reports index",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--reports-dir" => {
                i += 1;
                reports_dir = Some(non_empty_path_arg(
                    args,
                    i,
                    "--reports-dir",
                    "reports index",
                )?);
            }
            "--review-dir" => {
                i += 1;
                review_dir = Some(non_empty_path_arg(
                    args,
                    i,
                    "--review-dir",
                    "reports index",
                )?);
            }
            "--receipts-dir" => {
                i += 1;
                receipts_dir = Some(non_empty_path_arg(
                    args,
                    i,
                    "--receipts-dir",
                    "reports index",
                )?);
            }
            "--workflow-dir" => {
                i += 1;
                workflow_dir = Some(non_empty_path_arg(
                    args,
                    i,
                    "--workflow-dir",
                    "reports index",
                )?);
            }
            "--agent-dir" => {
                i += 1;
                agent_dir = Some(non_empty_path_arg(args, i, "--agent-dir", "reports index")?);
            }
            "--pilot-dir" => {
                i += 1;
                pilot_dir = Some(non_empty_path_arg(args, i, "--pilot-dir", "reports index")?);
            }
            "--ci-dir" => {
                i += 1;
                ci_dir = Some(non_empty_path_arg(args, i, "--ci-dir", "reports index")?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "reports index")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "reports index")?;
            }
            other => return Err(unknown_argument("reports index", other)),
        }
        i += 1;
    }

    Ok(ReportPacketIndexOptions {
        root,
        root_explicit,
        reports_dir,
        review_dir,
        receipts_dir,
        workflow_dir,
        agent_dir,
        pilot_dir,
        ci_dir,
        out,
        out_md,
    })
}

fn parse_gap_decision_ledger_options(args: &[String]) -> Result<GapDecisionLedgerOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "reports gap-ledger",
        &[
            "--records",
            "--repo-exposure",
            "--check-output",
            "--out",
            "--out-md",
        ],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut records = None;
    let mut repo_exposure = None;
    let mut check_output = None;
    let mut out = PathBuf::from(output::gap_decision_ledger::DEFAULT_GAP_DECISION_LEDGER_OUT);
    let mut out_md = PathBuf::from(output::gap_decision_ledger::DEFAULT_GAP_DECISION_LEDGER_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "reports gap-ledger")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "reports gap-ledger",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--records" => {
                i += 1;
                records = Some(non_empty_path_arg(
                    args,
                    i,
                    "--records",
                    "reports gap-ledger",
                )?);
            }
            "--repo-exposure" => {
                i += 1;
                repo_exposure = Some(non_empty_path_arg(
                    args,
                    i,
                    "--repo-exposure",
                    "reports gap-ledger",
                )?);
            }
            "--check-output" => {
                i += 1;
                check_output = Some(non_empty_path_arg(
                    args,
                    i,
                    "--check-output",
                    "reports gap-ledger",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "reports gap-ledger")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "reports gap-ledger")?;
            }
            other => return Err(unknown_argument("reports gap-ledger", other)),
        }
        i += 1;
    }

    let supplied_sources =
        records.is_some() as u8 + repo_exposure.is_some() as u8 + check_output.is_some() as u8;
    if supplied_sources == 0 {
        return Err(GAP_LEDGER_REQUIRES_SOURCE.to_string());
    }
    if supplied_sources > 1 {
        return Err(
            "reports gap-ledger accepts only one of --records, --repo-exposure, or --check-output"
                .to_string(),
        );
    }
    let source = if let Some(records) = records {
        GapDecisionLedgerSource::Records(records)
    } else if let Some(repo_exposure) = repo_exposure {
        GapDecisionLedgerSource::RepoExposure(repo_exposure)
    } else if let Some(check_output) = check_output {
        GapDecisionLedgerSource::CheckOutput(check_output)
    } else {
        return Err(GAP_LEDGER_REQUIRES_SOURCE.to_string());
    };

    Ok(GapDecisionLedgerOptions {
        root,
        root_explicit,
        source,
        out,
        out_md,
    })
}

/// Refuse a `reports gap-ledger` destination that would replace the source it
/// reads (#18181), after the outputs are anchored to the resolved root.
fn refuse_gap_ledger_output_naming_input(options: &GapDecisionLedgerOptions) -> Result<(), String> {
    super::refuse_output_naming_input(
        "reports gap-ledger",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[(source_flag(&options.source), Some(options.source.path()))],
    )
}

fn parse_typescript_limitations_options(
    args: &[String],
) -> Result<TypeScriptLimitationsOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "reports ts-limitations",
        &["--check-output", "--out", "--out-md"],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut check_output = None;
    let mut out = PathBuf::from(output::typescript_limitations::DEFAULT_TYPESCRIPT_LIMITATIONS_OUT);
    let mut out_md =
        PathBuf::from(output::typescript_limitations::DEFAULT_TYPESCRIPT_LIMITATIONS_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "reports ts-limitations")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "reports ts-limitations",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--check-output" => {
                i += 1;
                check_output = Some(non_empty_path_arg(
                    args,
                    i,
                    "--check-output",
                    "reports ts-limitations",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "reports ts-limitations")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "reports ts-limitations")?;
            }
            other => return Err(unknown_argument("reports ts-limitations", other)),
        }
        i += 1;
    }

    let Some(check_output) = check_output else {
        return Err(crate::cli::usage_refusal::missing_required(
            "--check-output",
            "reports ts-limitations requires --check-output PATH; pass the JSON saved by `ripr check --format json > check.json`",
        ));
    };

    super::refuse_output_naming_input(
        "reports ts-limitations",
        &[("--out", &out), ("--out-md", &out_md)],
        &[("--check-output", Some(&check_output))],
    )?;
    Ok(TypeScriptLimitationsOptions {
        root,
        check_output,
        out,
        out_md,
    })
}

fn parse_typescript_false_actionable_options(
    args: &[String],
) -> Result<TypeScriptFalseActionableOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "reports ts-false-actionable",
        &["--corpus", "--out", "--out-md"],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut corpus = None;
    let mut out =
        PathBuf::from(output::typescript_false_actionable::DEFAULT_TYPESCRIPT_FALSE_ACTIONABLE_OUT);
    let mut out_md = PathBuf::from(
        output::typescript_false_actionable::DEFAULT_TYPESCRIPT_FALSE_ACTIONABLE_MD_OUT,
    );

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "reports ts-false-actionable")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "reports ts-false-actionable",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--corpus" => {
                i += 1;
                corpus = Some(non_empty_path_arg(
                    args,
                    i,
                    "--corpus",
                    "reports ts-false-actionable",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "reports ts-false-actionable")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "reports ts-false-actionable")?;
            }
            other => {
                return Err(unknown_argument("reports ts-false-actionable", other));
            }
        }
        i += 1;
    }

    let Some(corpus) = corpus else {
        return Err(crate::cli::usage_refusal::missing_required(
            "--corpus",
            "reports ts-false-actionable requires --corpus PATH; pass the TypeScript preview audit corpus JSON (`ripr reports ts-false-actionable --help` documents the corpus format)",
        ));
    };

    super::refuse_output_naming_input(
        "reports ts-false-actionable",
        &[("--out", &out), ("--out-md", &out_md)],
        &[("--corpus", Some(&corpus))],
    )?;
    Ok(TypeScriptFalseActionableOptions {
        root,
        corpus,
        out,
        out_md,
    })
}

fn report_packet_index_generated_at() -> Result<String, String> {
    generated_at_unix_ms()
}

fn gap_decision_ledger_generated_at() -> Result<String, String> {
    generated_at_unix_ms()
}

fn typescript_limitations_generated_at() -> Result<String, String> {
    generated_at_unix_ms()
}

fn typescript_false_actionable_generated_at() -> Result<String, String> {
    generated_at_unix_ms()
}

#[cfg(test)]
#[path = "reports_tests.rs"]
mod tests;
