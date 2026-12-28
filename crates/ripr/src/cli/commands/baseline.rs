//! Arg-parsing and dispatch for `ripr baseline create / diff / update`.
//!
//! This is the CLI adapter layer only. Baseline report construction and
//! rendering live in `crate::output::baseline`, `crate::output::baseline_delta`,
//! and `crate::output::baseline_update`. This module owns argv parsing, output
//! destination selection, and exit mapping for the baseline command family.

use crate::cli::commands_options::{
    BaselineCreateOptions, BaselineDiffOptions, BaselineUpdateOptions,
};
use crate::cli::help;
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use std::path::{Path, PathBuf};

use super::{
    baseline_created_at, non_empty_path_arg, set_single_path, set_single_path_value,
    write_text_file,
};
use crate::cli::parse::{expect_path_value, reconcile_root};

/// Recovery route for a missing `--current` input: either producer (#21852).
const CURRENT_EVIDENCE_RECOVERY: &str = "Run `ripr check --candidate-tree HEAD --format json > check.json` for a baseline made with `--from-check`, or `ripr gate evaluate --gap-ledger <gap-ledger> --out <gate-decision.json> --out-md <gate-decision.md>` otherwise, or pass the correct path";

/// Recovery route for a missing gate-decision input, in the sibling commands'
/// vocabulary (#9851): `baseline create --from` / `baseline update --current`
/// consume the artifact `ripr gate evaluate` writes.
const GATE_DECISION_RECOVERY: &str = "Run `ripr gate evaluate --gap-ledger <gap-ledger> --out <gate-decision.json> --out-md <gate-decision.md>` first, or pass the correct path";

/// Recovery route for a missing `--baseline` ledger (#9851 review follow-up):
/// `baseline update` requires the reviewed historical-debt ledger with kind
/// `gate_baseline` and an `entries` array, which only `baseline create`
/// writes — pointing at `gate evaluate` hands the caller a gate-decision
/// artifact the consumer still rejects. The route chains through a
/// gate-decision file: create adopts it, update consumes the adoption.
/// Recovery route for a missing `--from-check` artifact (#11206 item 3): the
/// whole-repository producer is `ripr check` over the candidate tree.
const CHECK_ARTIFACT_RECOVERY: &str = "Run `ripr check --candidate-tree HEAD --format json > check.json` first, or pass the correct path";

type BaselineBuilder =
    fn(&str, &str, &str) -> Result<output::baseline::BaselineCreateReport, String>;

const BASELINE_LEDGER_RECOVERY: &str = "Run `ripr baseline create --from <gate-decision.json> --out <baseline.json>` first, or pass the correct path";

pub(in crate::cli) fn baseline(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_group_help("baseline", args);
        return Ok(());
    }
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_baseline_help();
        return Ok(());
    };
    match subcommand.as_str() {
        "create" => baseline_create(rest),
        "diff" => baseline_diff(rest),
        "update" => baseline_update(rest),
        _ => Err(unknown_value(
            "baseline subcommand",
            subcommand,
            &["create", "diff", "update"],
        )),
    }
}

fn baseline_create(args: &[String]) -> Result<(), String> {
    let mut options = parse_baseline_create_options(args)?;
    // #18180: resolve the workspace root the way `ripr check` does (a typed
    // `--root` is kept) and write the default and relative `--out` under it.
    // Supplied input paths are read as typed from the current directory.
    super::resolve_implicit_command_root(&mut options.root, options.root_explicit)?;
    // The typed spelling and typed root are kept for the rerun hint: a retry
    // from the same directory must reach the same destination.
    let typed_out = options.out.clone();
    let typed_root = options.root_explicit.then(|| options.root.clone());
    options.out = if options.dry_run {
        output::path::anchor_under_root(&options.root, &options.out)
    } else {
        super::anchor_contained_output(&options.root, &options.out)?
    };
    // `--dry-run` prints the baseline and never writes `--out`. Compared as
    // anchored: the typed spelling is not the file the command writes.
    if !options.dry_run {
        let from_flag = if options.from_check {
            "--from-check"
        } else {
            "--from"
        };
        super::refuse_output_naming_input(
            "baseline create",
            &[("--out", &options.out)],
            &[(from_flag, Some(&options.from))],
        )?;
    }
    if options.dry_run {
        // A dry run writes nothing, so only the directory check applies.
        crate::cli::commands_context::ensure_command_root_dir(&options.root, "baseline create")?;
    } else {
        crate::cli::commands_context::ensure_command_root(&options.root, "baseline create")?;
    }
    crate::cli::commands_context::note_inputs_found_only_under_root(
        &options.root,
        &[(
            if options.from_check {
                "--from-check"
            } else {
                "--from"
            },
            Some(&options.from),
        )],
    );
    let (recovery, build_report): (&str, BaselineBuilder) = if options.from_check {
        (
            CHECK_ARTIFACT_RECOVERY,
            output::baseline::baseline_create_report_from_check_json,
        )
    } else {
        (
            GATE_DECISION_RECOVERY,
            output::baseline::baseline_create_report_from_gate_decision_json,
        )
    };
    let source_json = crate::bounded_input::read_required_input(
        "read baseline create source",
        &options.from,
        Some(recovery),
    )?;
    let created_at = baseline_created_at()?;
    let source_report = output::baseline::display_path(&options.from);
    let report = build_report(&source_report, &created_at, &source_json)?;
    let rendered = output::baseline::render_baseline_create_json(&report)?;
    if options.dry_run {
        print!("{rendered}");
        return Ok(());
    }
    if options.out.exists() && !options.force {
        return Err(baseline_create_overwrite_error(
            &options.from,
            options.from_check,
            &options.out,
            &typed_out,
            typed_root.as_deref(),
            cfg!(windows),
        ));
    }
    write_text_file(&options.out, &rendered)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!(
        "Entries: {}",
        output::baseline::baseline_entry_count(&report)
    );
    // Creation-time disclosure (issue #7421 review): a source report that
    // predates producing-build identity must warn the operator here, not
    // only inside the written ledger. Warnings ride stderr like every
    // other advisory surface, so piping stdout cannot drop them (#9806).
    let warnings = output::baseline::baseline_warnings(&report);
    if !warnings.is_empty() {
        eprintln!("Warnings: {}", warnings.len());
        for warning in warnings {
            eprintln!("Warning: {warning}");
        }
    }
    Ok(())
}

/// The retry command repeats the typed `--from` and `--out` spellings (inputs
/// are read from, and a relative `--out` is anchored by, the directory and root
/// the retry runs against) and a typed `--root`; a discovered root is found
/// again by the retry.
fn baseline_create_overwrite_error(
    from: &Path,
    from_check: bool,
    out: &Path,
    typed_out: &Path,
    typed_root: Option<&Path>,
    windows: bool,
) -> String {
    let from_flag = if from_check { "--from-check" } else { "--from" };
    let quoted_from = crate::agent::loop_commands::shell_arg_for(&from.to_string_lossy(), windows);
    let quoted_out =
        crate::agent::loop_commands::shell_arg_for(&typed_out.to_string_lossy(), windows);
    let root_arg = typed_root
        .map(|root| {
            format!(
                " --root {}",
                crate::agent::loop_commands::shell_arg_for(&root.to_string_lossy(), windows)
            )
        })
        .unwrap_or_default();
    let shell_hint = if windows {
        ". On Windows, use Git Bash (not WSL) if a path contains $, backticks or %, or this command uses printf escape fragments. Command Prompt does not support those forms."
    } else {
        ""
    };
    format!(
        "{} already exists; rerun `ripr baseline create{root_arg} {from_flag} {quoted_from} --out {quoted_out} --force` to overwrite it{shell_hint}",
        out.display()
    )
}

fn baseline_diff(args: &[String]) -> Result<(), String> {
    let mut options = parse_baseline_diff_options(args)?;
    // #18180: same root resolution as `baseline create`.
    super::resolve_implicit_command_root(&mut options.root, options.root_explicit)?;
    options.out = super::anchor_contained_output(&options.root, &options.out)?;
    options.out_md = super::anchor_contained_output(&options.root, &options.out_md)?;
    super::refuse_output_naming_input(
        "baseline diff",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[
            ("--baseline", Some(&options.baseline)),
            ("--current", Some(&options.current)),
        ],
    )?;
    crate::cli::commands_context::ensure_command_root(&options.root, "baseline diff")?;
    crate::cli::commands_context::note_inputs_found_only_under_root(
        &options.root,
        &[
            ("--baseline", Some(&options.baseline)),
            ("--current", Some(&options.current)),
        ],
    );
    let baseline_path = output::baseline_delta::display_path(&options.baseline);
    let current_path = output::baseline_delta::display_path(&options.current);
    let mut reads = super::SuppliedInputReads::default();
    let baseline_json = reads.read_json("--baseline", "baseline", &options.baseline);
    let current_json = reads.read_json("--current", "current gate-decision", &options.current);
    let current_json = current_json.and_then(|current| {
        output::baseline_whole_check::prepare_current(
            current,
            baseline_json.as_deref().unwrap_or_default(),
            &options.root,
        )
    });
    let report = output::baseline_delta::build_baseline_delta_report(
        output::baseline_delta::BaselineDeltaInput {
            root: options.root.display().to_string(),
            baseline_path,
            current_gate_decision_path: current_path,
            baseline_json,
            current_gate_decision_json: current_json,
        },
    );
    let rendered_json = output::baseline_delta::render_baseline_delta_json(&report)?;
    let rendered_md = output::baseline_delta::render_baseline_delta_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    println!(
        "Items: {}",
        output::baseline_delta::baseline_delta_item_count(&report)
    );
    // Missing-input warnings ride stderr like every other advisory surface
    // (#9856): a run that routed from nothing must not look like a healthy
    // "no debt movement" run in the terminal or in `2>&1` CI logs.
    super::emit_report_warnings(output::baseline_delta::baseline_delta_warnings(&report));
    reads.finish("baseline diff")
}

fn baseline_update(args: &[String]) -> Result<(), String> {
    let mut options = parse_baseline_update_options(args)?;
    // #18180: same root resolution as `baseline create`. `--baseline` is an
    // input and is read as typed, like `baseline diff --baseline`, so one
    // spelling names one file across the family; without `--out` the update
    // rewrites that same file in place.
    super::resolve_implicit_command_root(&mut options.root, options.root_explicit)?;
    options.out = options
        .out
        .as_ref()
        .map(|out| super::anchor_contained_output(&options.root, out))
        .transpose()?;
    // `--out` naming `--baseline` is the documented in-place update (the
    // default when `--out` is omitted); only `--current` is protected, and
    // it is checked against the effective destination either way.
    super::refuse_output_naming_input(
        "baseline update",
        &[match options.out.as_deref() {
            Some(out) => ("--out", out),
            None => ("--baseline", options.baseline.as_path()),
        }],
        &[("--current", Some(&options.current))],
    )?;
    crate::cli::commands_context::ensure_command_root(&options.root, "baseline update")?;
    crate::cli::commands_context::note_inputs_found_only_under_root(
        &options.root,
        &[
            ("--baseline", Some(&options.baseline)),
            ("--current", Some(&options.current)),
        ],
    );
    if !options.remove_resolved && !options.migrate_legacy_identities {
        return Err(crate::cli::usage_refusal::missing_required(
            "--remove-resolved",
            "baseline update requires --remove-resolved or --migrate-legacy-identities; adopting new debt is not supported; pass `--remove-resolved` or `--migrate-legacy-identities`",
        ));
    }
    let baseline_path = output::baseline_update::display_path(&options.baseline);
    let current_path = output::baseline_update::display_path(&options.current);
    let baseline_json = crate::bounded_input::read_required_input(
        "read baseline update baseline",
        &options.baseline,
        Some(BASELINE_LEDGER_RECOVERY),
    )?;
    let current_json = crate::bounded_input::read_required_input(
        "read baseline update current gate-decision",
        &options.current,
        Some(CURRENT_EVIDENCE_RECOVERY),
    )?;
    let current_json =
        output::baseline_whole_check::prepare_current(current_json, &baseline_json, &options.root)?;
    let report = output::baseline_update::build_baseline_update_remove_resolved(
        output::baseline_update::BaselineUpdateInput {
            baseline_path,
            current_gate_decision_path: current_path,
            baseline_json,
            current_gate_decision_json: current_json,
            remove_resolved: options.remove_resolved,
            migrate_legacy_identities: options.migrate_legacy_identities,
        },
    )?;
    let rendered = output::baseline_update::render_baseline_update_json(&report)?;
    let out = options.out.unwrap_or_else(|| options.baseline.clone());
    write_text_file(&out, &rendered)?;
    println!("Wrote {}", output::path::human_path(&out));
    println!(
        "Entries: {} -> {}",
        output::baseline_update::baseline_update_before_entry_count(&report),
        output::baseline_update::baseline_update_after_entry_count(&report)
    );
    println!(
        "Removed resolved: {}",
        output::baseline_update::baseline_update_removed_resolved_count(&report)
    );
    println!(
        "Ignored new current: {}",
        output::baseline_update::baseline_update_ignored_new_current_count(&report)
    );
    if options.migrate_legacy_identities {
        println!(
            "Migrated legacy identities: {}",
            output::baseline_update::baseline_update_migrated_count(&report)
        );
    }
    let warnings = output::baseline_update::baseline_update_warnings(&report);
    if !warnings.is_empty() {
        eprintln!("Warnings: {}", warnings.len());
        for warning in warnings {
            eprintln!("Warning: {warning}");
        }
    }
    Ok(())
}

fn parse_baseline_create_options(args: &[String]) -> Result<BaselineCreateOptions, String> {
    let mut parse = BaselineCreateParseState::default();

    let mut i = 0usize;
    while i < args.len() {
        parse.apply_arg(args, &mut i)?;
        i += 1;
    }

    parse.into_options()
}

#[derive(Debug)]
struct BaselineCreateParseState {
    root: PathBuf,
    root_explicit: bool,
    from: Option<PathBuf>,
    from_check: bool,
    out: Option<PathBuf>,
    dry_run: bool,
    force: bool,
}

impl Default for BaselineCreateParseState {
    fn default() -> Self {
        Self {
            root: PathBuf::from("."),
            root_explicit: false,
            from: None,
            from_check: false,
            out: None,
            dry_run: false,
            force: false,
        }
    }
}

impl BaselineCreateParseState {
    fn apply_arg(&mut self, args: &[String], i: &mut usize) -> Result<(), String> {
        match args[*i].as_str() {
            "--root" => {
                *i += 1;
                self.root = reconcile_root(
                    &self.root,
                    self.root_explicit,
                    expect_path_value(args, *i, "--root")?,
                    "baseline create",
                )?;
                self.root_explicit = true;
                Ok(())
            }
            "--from" => self.parse_from(args, i, false),
            "--from-check" => self.parse_from(args, i, true),
            "--out" => self.parse_out(args, i),
            "--dry-run" => {
                self.dry_run = true;
                Ok(())
            }
            "--force" => {
                self.force = true;
                Ok(())
            }
            other => Err(unknown_argument("baseline create", other)),
        }
    }

    fn parse_from(
        &mut self,
        args: &[String],
        i: &mut usize,
        from_check: bool,
    ) -> Result<(), String> {
        let flag = if from_check { "--from-check" } else { "--from" };
        if self.from.is_some() {
            return Err(format!(
                "baseline create takes exactly one source: pass either --from <gate-decision.json> or --from-check <check.json>, once ({flag} repeated or combined)"
            ));
        }
        *i += 1;
        self.from = Some(non_empty_path_arg(args, *i, flag, "baseline create")?);
        self.from_check = from_check;
        Ok(())
    }

    fn parse_out(&mut self, args: &[String], i: &mut usize) -> Result<(), String> {
        *i += 1;
        // #21654: a second, different --out is refused, not last-wins.
        set_single_path(&mut self.out, args, *i, "--out", "baseline create")
    }

    fn into_options(self) -> Result<BaselineCreateOptions, String> {
        let from = self.from.ok_or_else(|| {
            crate::cli::usage_refusal::missing_required(
                "--from",
                "baseline create requires --from <gate-decision.json> or --from-check <check.json>",
            )
        })?;
        Ok(BaselineCreateOptions {
            root: self.root,
            root_explicit: self.root_explicit,
            from,
            from_check: self.from_check,
            out: self
                .out
                .unwrap_or_else(|| PathBuf::from(output::baseline::DEFAULT_BASELINE_OUT)),
            dry_run: self.dry_run,
            force: self.force,
        })
    }
}

fn parse_baseline_diff_options(args: &[String]) -> Result<BaselineDiffOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut baseline = None;
    let mut current = None;
    let mut out = None;
    let mut out_md = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root = reconcile_root(
                    &root,
                    root_explicit,
                    expect_path_value(args, i, "--root")?,
                    "baseline diff",
                )?;
                root_explicit = true;
            }
            // #21654: each input and output is named once; a repeat with a
            // different path is refused, not last-wins.
            "--baseline" => {
                i += 1;
                let value = baseline_diff_path_arg(args, i, "--baseline")?;
                set_single_path_value(&mut baseline, value, "--baseline", "baseline diff")?;
            }
            "--current" => {
                i += 1;
                let value = baseline_diff_path_arg(args, i, "--current")?;
                set_single_path_value(&mut current, value, "--current", "baseline diff")?;
            }
            "--out" => {
                i += 1;
                let value = baseline_diff_path_arg(args, i, "--out")?;
                set_single_path_value(&mut out, value, "--out", "baseline diff")?;
            }
            "--out-md" => {
                i += 1;
                let value = baseline_diff_path_arg(args, i, "--out-md")?;
                set_single_path_value(&mut out_md, value, "--out-md", "baseline diff")?;
            }
            other => return Err(unknown_argument("baseline diff", other)),
        }
        i += 1;
    }

    let baseline = baseline.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--baseline",
            "baseline diff requires --baseline <path>; add `--baseline <path>` to the command",
        )
    })?;
    let current = current.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--current",
            "baseline diff requires --current <path>; add `--current <path>` to the command",
        )
    })?;
    Ok(BaselineDiffOptions {
        root,
        root_explicit,
        baseline,
        current,
        out: out
            .unwrap_or_else(|| PathBuf::from(output::baseline_delta::DEFAULT_BASELINE_DELTA_OUT)),
        out_md: out_md.unwrap_or_else(|| {
            PathBuf::from(output::baseline_delta::DEFAULT_BASELINE_DELTA_MD_OUT)
        }),
    })
}

// A following option is a missing value, not an advisory input filename.
// Literal option-shaped filenames remain available as `./--name`.
fn baseline_diff_path_arg(args: &[String], index: usize, flag: &str) -> Result<PathBuf, String> {
    if args.get(index).is_some_and(|value| value.starts_with("--")) {
        return Err(crate::cli::parse::missing_value(flag));
    }
    non_empty_path_arg(args, index, flag, "baseline diff")
}

fn parse_baseline_update_options(args: &[String]) -> Result<BaselineUpdateOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut baseline = None;
    let mut current = None;
    let mut out = None;
    let mut remove_resolved = false;
    let mut migrate_legacy_identities = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root = reconcile_root(
                    &root,
                    root_explicit,
                    expect_path_value(args, i, "--root")?,
                    "baseline update",
                )?;
                root_explicit = true;
            }
            "--baseline" => {
                i += 1;
                set_single_path(&mut baseline, args, i, "--baseline", "baseline update")?;
            }
            "--current" => {
                i += 1;
                set_single_path(&mut current, args, i, "--current", "baseline update")?;
            }
            "--out" => {
                i += 1;
                set_single_path(&mut out, args, i, "--out", "baseline update")?;
            }
            "--remove-resolved" => remove_resolved = true,
            "--migrate-legacy-identities" => migrate_legacy_identities = true,
            other => return Err(unknown_argument("baseline update", other)),
        }
        i += 1;
    }

    let baseline = baseline.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--baseline",
            "baseline update requires --baseline <path>; add `--baseline <path>` to the command",
        )
    })?;
    let current = current.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--current",
            "baseline update requires --current <path>; add `--current <path>` to the command",
        )
    })?;
    Ok(BaselineUpdateOptions {
        root,
        root_explicit,
        baseline,
        current,
        out,
        remove_resolved,
        migrate_legacy_identities,
    })
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "baseline_tests.rs"]
mod tests;
