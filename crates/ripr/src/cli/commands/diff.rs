//! Arg-parsing and dispatch for `ripr diff`.
//!
//! This is the CLI adapter layer only. Diff report construction and rendering
//! live in `crate::output::diff_report`. This module owns argv parsing, the
//! temporary diff file lifecycle, and exit mapping for the diff command.

use crate::analysis;
use crate::app::{self, CheckInput, Mode, OutputFormat};
use crate::cli::help;
use crate::cli::parse::{expect_value, parse_mode, reconcile_root};
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::config::{CheckInputExplicit, RiprConfig, apply_to_check_input, load_for_root};
use crate::output;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffReportFormat {
    Human,
    Json,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DiffOptions {
    root: PathBuf,
    /// `true` when `--root` was typed, so implicit workspace-root resolution
    /// must not rewrite `.` (#8872). Same opt-out as `ripr check`.
    root_explicit: bool,
    /// `None` when `--base` was omitted; resolved by the loader's base
    /// authority at run time, never defaulted to a literal branch here.
    base: Option<String>,
    head: String,
    mode: Mode,
    format: DiffReportFormat,
    include_unchanged_tests: bool,
    explicit: CheckInputExplicit,
}

/// The `ripr diff --json` refusal envelope keys its document with the diff
/// report's schema version (#7331). Owner: the `DiffReport.schema_version`
/// literal in `output/diff_report.rs` (pinned there by the output-contract
/// version gate), mirrored here because the report value exists only on the
/// success path.
const DIFF_REFUSAL_SCHEMA_VERSION: &str = "0.1";

pub(in crate::cli) fn diff(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_diff_help();
        return Ok(());
    }
    let mut options = parse_diff_options(args)?;
    let json = matches!(options.format, DiffReportFormat::Json);
    // #8872: same implicit root `ripr check` uses; `--root .` opts out. A
    // resolution failure is a post-argv failure, so a JSON run still gets the
    // refusal envelope (#7331), keyed to the root as typed.
    let typed_root = options.root.clone();
    if let Err(error) =
        super::resolve_implicit_command_root(&mut options.root, options.root_explicit)
    {
        if !json {
            return Err(error);
        }
        return Err(crate::cli::commands_context::refuse_json_envelope(
            DIFF_REFUSAL_SCHEMA_VERSION,
            "diff",
            Some(options.mode.as_str()),
            &typed_root,
            options.base.as_deref(),
            crate::core_error::CoreError::from(error),
        ));
    }
    // #15249: a missing or non-directory `--root` is the shared root refusal
    // before config loading or default-base resolution, so it is not reported
    // as an unresolvable base (which would misdirect the caller to `--base`).
    if let Err(error) = crate::cli::commands_context::ensure_command_root(&options.root, "diff") {
        if !json {
            return Err(error);
        }
        return Err(crate::cli::commands_context::refuse_json_envelope(
            DIFF_REFUSAL_SCHEMA_VERSION,
            "diff",
            Some(options.mode.as_str()),
            &options.root,
            options.base.as_deref(),
            crate::core_error::CoreError::repository_root_unusable(error),
        ));
    }
    // #7331: every post-argv-parse failure of a JSON diff run writes the
    // shared refusal envelope (the diff report's own schema version) to
    // stdout before the prose error reaches stderr. Argv usage errors above
    // stay prose-only. Config loading comes first and has no merged mode
    // yet, so its refusal names the parsed mode.
    let config = load_for_root(&options.root).map_err(|err| {
        let error = crate::cli::commands_context::config_load_refusal(&options.root, err);
        if !json {
            return error.to_string();
        }
        crate::cli::commands_context::refuse_json_envelope(
            DIFF_REFUSAL_SCHEMA_VERSION,
            "diff",
            Some(options.mode.as_str()),
            &options.root,
            options.base.as_deref(),
            error,
        )
    })?;
    // Effective mode after config merging: `run_diff_check_from_file`
    // applies `config.analysis.mode()` unless `--mode` was explicit, and a
    // later refusal must name the mode the check actually ran with, not
    // the pre-merge default (#7331 review).
    let effective_mode = if options.explicit.mode {
        options.mode.clone()
    } else {
        config
            .analysis
            .mode()
            .cloned()
            .unwrap_or_else(|| options.mode.clone())
    };
    let refuse = |error: crate::core_error::CoreError| -> String {
        if !json {
            return error.to_string();
        }
        crate::cli::commands_context::refuse_json_envelope(
            DIFF_REFUSAL_SCHEMA_VERSION,
            "diff",
            Some(effective_mode.as_str()),
            &options.root,
            options.base.as_deref(),
            error,
        )
    };
    // #3952 / RIPR-SPEC-0084: an omitted --base resolves the repository's
    // default branch through the same authority as `ripr check`, and an
    // explicit one is verified there, instead of assuming `origin/main`.
    // The typed core keeps the refusal identity (`base_unresolvable` /
    // `repository_root_unusable`) that the String wrapper would flatten
    // (#7331); Display is a pure projection, so stderr prose is unchanged.
    let base = analysis::resolve_effective_base_core(&options.root, options.base.as_deref(), None)
        .map_err(&refuse)?;
    let diff_text = analysis::load_diff_range(&options.root, &base, &options.head)
        .map_err(|err| refuse(crate::core_error::CoreError::from(err)))?;
    let changed_files = diff_changed_files_from_text(&diff_text);
    let diff_file = crate::app::temp_diff::write_temporary_diff_file(&diff_text)
        .map_err(|err| refuse(crate::core_error::CoreError::from(err)))?;

    let typed_root = options
        .root_explicit
        .then(|| options.root.to_string_lossy().into_owned());
    let check_result = analysis::with_git_range_input(
        &base,
        &options.head,
        analysis::GitRangeScope::AnalyzedRoot,
        typed_root.as_deref(),
        || run_diff_check_from_file(&options, &base, &config, &diff_file),
    );
    let _ = std::fs::remove_file(&diff_file);
    // The temporary diff lives in a per-invocation private directory
    // (#2102); remove it too so runs do not accumulate empty dirs.
    if let Some(parent) = diff_file.parent() {
        let _ = std::fs::remove_dir(parent);
    }
    let output = check_result.map_err(|err| refuse(crate::core_error::CoreError::from(err)))?;

    let report = output::diff_report::build_diff_report(
        &output,
        &base,
        &options.head,
        changed_files,
        diff_receipt_path(&base, &options.head),
    );
    match options.format {
        DiffReportFormat::Human => {
            print!("{}", output::diff_report::render_diff_report_human(&report))
        }
        DiffReportFormat::Json => {
            print!("{}", output::diff_report::render_diff_report_json(&report)?)
        }
    }
    // Preserve the already-rendered report, including supported subjects in
    // an unsupported input. A second refusal would corrupt JSON stdout.
    crate::cli::commands_context::analysis_outcome_exit_result(
        "diff",
        output.analysis_outcome.as_ref(),
    )
}

fn parse_diff_options(args: &[String]) -> Result<DiffOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "diff",
        &["--base", "--head"],
        &["--root", "--mode", "--format"],
    )?;
    let mut options = DiffOptions {
        root: PathBuf::from("."),
        root_explicit: false,
        base: None,
        head: "HEAD".to_string(),
        mode: Mode::Draft,
        format: DiffReportFormat::Human,
        include_unchanged_tests: true,
        explicit: CheckInputExplicit::default(),
    };

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &options.root,
                    options.root_explicit,
                    expect_value(args, i, "--root")?,
                    "diff",
                )?;
                options.root = reconciled;
                options.root_explicit = true;
            }
            "--base" => {
                i += 1;
                options.base = Some(expect_value(args, i, "--base")?.to_string());
            }
            "--head" => {
                i += 1;
                options.head = expect_value(args, i, "--head")?.to_string();
            }
            "--mode" => {
                i += 1;
                options.mode = parse_mode(expect_value(args, i, "--mode")?)?;
                options.explicit.mode = true;
            }
            "--format" => {
                i += 1;
                options.format = parse_diff_format(expect_value(args, i, "--format")?)?;
            }
            "--json" => options.format = DiffReportFormat::Json,
            "--no-unchanged-tests" => {
                options.include_unchanged_tests = false;
                options.explicit.include_unchanged_tests = true;
            }
            other => return Err(unknown_argument("diff", other)),
        }
        i += 1;
    }

    if options
        .base
        .as_deref()
        .is_some_and(|base| base.trim().is_empty())
    {
        return Err(crate::cli::usage_refusal::empty_value(
            "--base",
            "diff --base requires a non-empty revision",
        ));
    }
    if options.head.trim().is_empty() {
        return Err(crate::cli::usage_refusal::empty_value(
            "--head",
            "diff --head requires a non-empty revision",
        ));
    }

    Ok(options)
}

fn parse_diff_format(value: &str) -> Result<DiffReportFormat, String> {
    match value {
        "human" | "text" | "md" | "markdown" => Ok(DiffReportFormat::Human),
        "json" => Ok(DiffReportFormat::Json),
        // Share the enum-value diagnostic and near-miss suggestion with
        // pilot and outcome without changing diff's accepted aliases.
        _ => Err(unknown_value(
            "diff format",
            value,
            &["human", "text", "md", "markdown", "json"],
        )),
    }
}

fn run_diff_check_from_file(
    options: &DiffOptions,
    base: &str,
    config: &RiprConfig,
    diff_file: &Path,
) -> Result<app::CheckOutput, String> {
    let mut input = CheckInput {
        root: options.root.clone(),
        base: Some(base.to_string()),
        diff_file: Some(diff_file.to_path_buf()),
        mode: options.mode.clone(),
        format: OutputFormat::Json,
        include_unchanged_tests: options.include_unchanged_tests,
        perl_facts_path: None,
        suppression_policy: None,
        git_timeout: None,
        git_candidate: None,
        scope: crate::analysis::DiffScopeFilter::default(),
    };
    apply_to_check_input(&mut input, config, options.explicit);
    app::check_workspace_with_config(input, config)
}

pub(in crate::cli) fn diff_changed_files_from_text(
    diff_text: &str,
) -> Vec<output::diff_report::DiffChangedFile> {
    analysis::parse_unified_diff(diff_text)
        .into_iter()
        .map(|file| {
            let added_lines = file
                .added_lines
                .iter()
                .map(|line| line.line)
                .collect::<Vec<_>>();
            let removed_lines = file
                .removed_lines
                .iter()
                .map(|line| line.line)
                .collect::<Vec<_>>();
            output::diff_report::DiffChangedFile {
                // Rendering policy lives in the output layer; this stays an
                // adapter. The internal `PathBuf` remains platform-native for
                // filesystem joins.
                path: output::diff_report::portable_relative_path(&file.path),
                added_count: added_lines.len(),
                removed_count: removed_lines.len(),
                added_lines,
                removed_lines,
            }
        })
        .collect()
}

fn diff_receipt_path(base: &str, head: &str) -> String {
    format!(
        "target/ripr/receipts/diff-first-{}-{}.json",
        sanitize_ref_for_path(base),
        sanitize_ref_for_path(head)
    )
}

fn sanitize_ref_for_path(value: &str) -> String {
    let sanitized = value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    if sanitized.is_empty() {
        "ref".to_string()
    } else {
        sanitized
    }
}
