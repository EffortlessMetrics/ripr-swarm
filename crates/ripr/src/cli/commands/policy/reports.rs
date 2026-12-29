use crate::cli::commands_context::ensure_command_root;
use crate::output;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::{
    SuppliedInputReads, maybe_append_jsonl, policy_readiness_generated_at,
    read_optional_manifest_for_report, read_optional_text_for_report,
    read_optional_text_with_errno_for_report, write_text_file,
};
use super::parse::{
    parse_policy_history_options, parse_policy_operations_options,
    parse_policy_preview_promotion_options, parse_policy_promotion_options,
    parse_policy_readiness_options, parse_policy_suppression_health_options,
    parse_policy_waiver_aging_options, refuse_policy_history_output_naming_input,
    refuse_policy_operations_output_naming_input,
    refuse_policy_preview_promotion_output_naming_input,
    refuse_policy_promotion_output_naming_input, refuse_policy_readiness_output_naming_input,
    refuse_policy_suppression_health_output_naming_input,
    refuse_policy_waiver_aging_output_naming_input,
};

fn write_policy_report_files(
    out: &Path,
    out_md: &Path,
    rendered_json: &str,
    rendered_md: &str,
) -> Result<(), String> {
    write_text_file(out, rendered_json)?;
    write_text_file(out_md, rendered_md)?;
    println!("Wrote {}", output::path::human_path(out));
    println!("Wrote {}", output::path::human_path(out_md));
    Ok(())
}

/// Resolve the workspace root the way `ripr check` does (a typed `--root` is
/// kept) for a policy report command (#18181).
fn resolve_policy_root(root: &str, root_explicit: bool) -> Result<PathBuf, String> {
    let mut resolved_root = PathBuf::from(root);
    crate::cli::commands::resolve_implicit_command_root(&mut resolved_root, root_explicit)?;
    Ok(resolved_root)
}

/// The root label a policy report records. A typed root keeps its spelling.
/// A walked-up root is the canonical directory, recorded in the same stable
/// spelling `ripr check` reports: on Windows without the `\\?\` prefix and
/// with `/` separators (#19665). Unix text is unchanged. It is a label only:
/// the root gate and every read or write use the resolved path, because the
/// fold also drops `\\?\` from roots that need it (a trailing dot or space).
fn recorded_policy_root(resolved_root: &Path, root_explicit: bool) -> String {
    if root_explicit {
        resolved_root.display().to_string()
    } else {
        crate::agent::loop_commands::root_path_display(resolved_root)
    }
}

pub(crate) fn policy_readiness(args: &[String]) -> Result<(), String> {
    let mut options = parse_policy_readiness_options(args)?;
    // #17768: resolve the workspace root the way `ripr check` does (a typed
    // `--root` is kept) and write the default and relative report paths under
    // it. Supplied input paths are read as typed from the current directory.
    let mut resolved_root = PathBuf::from(&options.root);
    crate::cli::commands::resolve_implicit_command_root(&mut resolved_root, options.root_explicit)?;
    options.root = recorded_policy_root(&resolved_root, options.root_explicit);
    options.out = output::path::anchor_under_root(&resolved_root, &options.out);
    options.out_md = output::path::anchor_under_root(&resolved_root, &options.out_md);
    // The rolling report is the file ripr itself writes, so a relative
    // `--previous-readiness` is root-anchored like `--out`.
    options.previous_readiness = options
        .previous_readiness
        .as_ref()
        .map(|path| output::path::anchor_under_root(&resolved_root, path));
    refuse_policy_readiness_output_naming_input(&options)?;
    ensure_command_root(&resolved_root, "policy readiness")?;
    let input = output::policy_readiness::PolicyReadinessInput {
        root: options.root,
        generated_at: policy_readiness_generated_at()?,
        gate_decision_path: options
            .gate_decision
            .as_ref()
            .map(|path| output::policy_readiness::display_path(path)),
        baseline_delta_path: options
            .baseline_delta
            .as_ref()
            .map(|path| output::policy_readiness::display_path(path)),
        recommendation_calibration_path: options
            .recommendation_calibration
            .as_ref()
            .map(|path| output::policy_readiness::display_path(path)),
        mutation_calibration_path: options
            .mutation_calibration
            .as_ref()
            .map(|path| output::policy_readiness::display_path(path)),
        waiver_aging_path: options
            .waiver_aging
            .as_ref()
            .map(|path| output::policy_readiness::display_path(path)),
        suppression_health_path: options
            .suppression_health
            .as_ref()
            .map(|path| output::policy_readiness::display_path(path)),
        repo_config_path: options
            .repo_config
            .as_ref()
            .map(|path| output::policy_readiness::display_path(path)),
        previous_readiness_path: options
            .previous_readiness
            .as_ref()
            .map(|path| output::policy_readiness::display_path(path)),
        gate_decision_json: options
            .gate_decision
            .as_ref()
            .map(|path| read_optional_text_for_report("gate decision", path)),
        baseline_delta_json: options
            .baseline_delta
            .as_ref()
            .map(|path| read_optional_text_for_report("baseline debt delta", path)),
        recommendation_calibration_json: options
            .recommendation_calibration
            .as_ref()
            .map(|path| read_optional_text_for_report("recommendation calibration", path)),
        mutation_calibration_json: options
            .mutation_calibration
            .as_ref()
            .map(|path| read_optional_text_for_report("mutation calibration", path)),
        waiver_aging_json: options
            .waiver_aging
            .as_ref()
            .map(|path| read_optional_text_for_report("waiver aging", path)),
        suppression_health_json: options
            .suppression_health
            .as_ref()
            .map(|path| read_optional_text_for_report("suppression health", path)),
        repo_config_json: options
            .repo_config
            .as_ref()
            .map(|path| read_optional_text_for_report("repo config summary", path)),
        previous_readiness_json: options
            .previous_readiness
            .as_ref()
            .map(|path| read_optional_text_for_report("previous policy readiness", path)),
    };
    let report = output::policy_readiness::build_policy_readiness_report(input);
    let rendered_json = output::policy_readiness::render_policy_readiness_json(&report)?;
    let rendered_md = output::policy_readiness::render_policy_readiness_markdown(&report);
    write_policy_report_files(&options.out, &options.out_md, &rendered_json, &rendered_md)?;
    println!(
        "Status: {}",
        output::policy_readiness::policy_readiness_status(&report)
    );
    println!(
        "Recommended mode: {}",
        output::policy_readiness::policy_readiness_recommended_mode(&report)
    );
    // An input the caller supplied that could not be used means readiness
    // could not complete (exit 2, docs/EXIT_CODES.md). The `config_error`
    // report is written first so it replaces any earlier readiness report a
    // later step would otherwise read as current (#14311).
    let failures = output::policy_readiness::supplied_input_failures(&report);
    if !failures.is_empty() {
        return Err(format!(
            "policy readiness could not use {} supplied input{}: {}; the report was written as `config_error`. Pass the artifact each flag names (see `ripr help policy readiness`), or drop the flag to leave that input out",
            failures.len(),
            if failures.len() == 1 { "" } else { "s" },
            failures.join("; ")
        ));
    }
    Ok(())
}

pub(crate) fn policy_operations(args: &[String]) -> Result<(), String> {
    let mut options = parse_policy_operations_options(args)?;
    // #18181: `--root` anchors the default and relative report paths; supplied
    // input paths are read as typed from the current directory.
    let resolved_root = resolve_policy_root(&options.root, options.root_explicit)?;
    options.root = recorded_policy_root(&resolved_root, options.root_explicit);
    options.out = output::path::anchor_under_root(&resolved_root, &options.out);
    options.out_md = output::path::anchor_under_root(&resolved_root, &options.out_md);
    refuse_policy_operations_output_naming_input(&options)?;
    ensure_command_root(&resolved_root, "policy operations")?;
    let mut reads = SuppliedInputReads::default();
    let input = output::policy_operations::PolicyOperationsInput {
        root: options.root,
        generated_at: policy_readiness_generated_at()?,
        policy_readiness_path: options
            .policy_readiness
            .as_ref()
            .map(|path| output::policy_operations::display_path(path)),
        waiver_aging_path: options
            .waiver_aging
            .as_ref()
            .map(|path| output::policy_operations::display_path(path)),
        suppression_health_path: options
            .suppression_health
            .as_ref()
            .map(|path| output::policy_operations::display_path(path)),
        baseline_delta_path: options
            .baseline_delta
            .as_ref()
            .map(|path| output::policy_operations::display_path(path)),
        gate_decision_path: options
            .gate_decision
            .as_ref()
            .map(|path| output::policy_operations::display_path(path)),
        recommendation_calibration_path: options
            .recommendation_calibration
            .as_ref()
            .map(|path| output::policy_operations::display_path(path)),
        mutation_calibration_path: options
            .mutation_calibration
            .as_ref()
            .map(|path| output::policy_operations::display_path(path)),
        preview_boundary_path: options
            .preview_boundary
            .as_ref()
            .map(|path| output::policy_operations::display_path(path)),
        policy_readiness_json: options
            .policy_readiness
            .as_ref()
            .map(|path| reads.read_json_with_errno("--policy-readiness", "policy readiness", path)),
        waiver_aging_json: options
            .waiver_aging
            .as_ref()
            .map(|path| reads.read_json_with_errno("--waiver-aging", "waiver aging", path)),
        suppression_health_json: options.suppression_health.as_ref().map(|path| {
            reads.read_json_with_errno("--suppression-health", "suppression health", path)
        }),
        baseline_delta_json: options.baseline_delta.as_ref().map(|path| {
            reads.read_json_with_errno("--baseline-delta", "baseline debt delta", path)
        }),
        gate_decision_json: options
            .gate_decision
            .as_ref()
            .map(|path| reads.read_json_with_errno("--gate-decision", "gate decision", path)),
        recommendation_calibration_json: options.recommendation_calibration.as_ref().map(|path| {
            reads.read_json_with_errno(
                "--recommendation-calibration",
                "recommendation calibration",
                path,
            )
        }),
        mutation_calibration_json: options.mutation_calibration.as_ref().map(|path| {
            reads.read_json_with_errno("--mutation-calibration", "mutation calibration", path)
        }),
        preview_boundary_json: options
            .preview_boundary
            .as_ref()
            .map(|path| reads.read_json_with_errno("--preview-boundary", "preview boundary", path)),
    };
    let report = output::policy_operations::build_policy_operations_report(input);
    let rendered_json = output::policy_operations::render_policy_operations_json(&report)?;
    let rendered_md = output::policy_operations::render_policy_operations_markdown(&report);
    write_policy_report_files(&options.out, &options.out_md, &rendered_json, &rendered_md)?;
    println!(
        "Current ceiling: {}",
        output::policy_operations::policy_operations_current_ceiling(&report)
    );
    println!(
        "Next safe action: {}",
        output::policy_operations::policy_operations_next_action(&report)
    );
    reads.finish("policy operations")?;
    Ok(())
}

/// Whether two typed paths spell the same file, ignoring `.` components, so
/// `./roll.jsonl` and `roll.jsonl` count as one rolling history (#18181).
fn same_typed_file(a: &Path, b: &Path) -> bool {
    a.components()
        .filter(|part| !matches!(part, std::path::Component::CurDir))
        .eq(b
            .components()
            .filter(|part| !matches!(part, std::path::Component::CurDir)))
}

/// Cooperative ceiling for resolving the `policy history --commit` value.
const HISTORY_COMMIT_DEADLINE: Duration = Duration::from_mins(1);

/// The commit id a history record stores for `--commit value` (#20553).
///
/// A history is read after refs have moved, so a branch, tag, short id or
/// `HEAD` is recorded as the full id it names now, and refused when it names no
/// commit. A full commit id is already an identity: it is kept as typed even
/// when this checkout does not hold it (CI checkouts are often shallow),
/// unless the object it names here is not a commit.
fn history_commit_identity(root: &Path, value: &str) -> Result<String, String> {
    let verify = |spec: &str| crate::git::rev_parse_verify(root, spec, HISTORY_COMMIT_DEADLINE);
    let full = is_full_commit_id(value);
    // Resolve any other spelling first, so `^{commit}` only ever follows an id.
    let named = (!full).then(|| verify(value));
    // A short id shared by a commit and another object fails the bare lookup;
    // Git still names the commit when asked in commit context, and a hex-only
    // value cannot carry a path or a search that the suffix would change.
    let hex_abbreviation =
        !full && value.len() >= 4 && value.bytes().all(|b| b.is_ascii_hexdigit());
    let target = match &named {
        None => Some(value.to_string()),
        Some(resolved) => {
            verified_id(resolved).or_else(|| hex_abbreviation.then(|| value.to_string()))
        }
    };
    let peeled = target.map(|id| verify(&format!("{id}^{{commit}}")));
    if let Some(id) = peeled.as_ref().and_then(verified_id) {
        return Ok(if full && id.eq_ignore_ascii_case(value) {
            value.to_string()
        } else {
            // The id a ref or short id names, or a tag object's commit.
            id
        });
    }
    let shown = crate::terminal_text::terminal_safe(value.to_string());
    let root_shown = output::path::human_path(root);
    if full {
        // Refuse only on Git's own answer: it found no commit, yet holds the
        // object. A missing object, no repository or a failed run keeps the id.
        let other_object = peeled
            .is_some_and(|peeled| peeled.is_ok_and(|output| !output.status.success()))
            && verify(&format!("{value}^{{object}}")).is_ok_and(|output| output.status.success());
        return if other_object {
            Err(format!(
                "policy history --commit `{shown}` names an object at root {root_shown} that is not a commit; pass a commit id"
            ))
        } else {
            Ok(value.to_string())
        };
    }
    // Git missing or a deadline says nothing about the revision.
    for run in [named, peeled].into_iter().flatten() {
        if let Err(error) = run {
            let cause = crate::git::without_saved_diff_route(&error.to_string());
            return Err(format!(
                "policy history --commit `{shown}` cannot be resolved: {cause}; or pass the full 40- or 64-character commit id"
            ));
        }
    }
    let repository = crate::git::rev_parse_shallow(root, HISTORY_COMMIT_DEADLINE)
        .map_err(|error| error.to_string())?;
    if repository.status.success() {
        let shallow = if repository.stdout.starts_with(b"true") {
            "; this checkout is shallow, so older history may be missing (`git fetch --unshallow`)"
        } else {
            ""
        };
        return Err(format!(
            "policy history --commit `{shown}` does not name a commit at root {root_shown}; pass a commit id or a ref that exists in that repository{shallow}"
        ));
    }
    if let Some(message) = crate::git::dubious_ownership_message(root, &repository.stderr, "") {
        let message = message.trim_end_matches('.');
        return Err(format!(
            "policy history --commit `{shown}` cannot be resolved: {message}; or pass the full 40- or 64-character commit id"
        ));
    }
    let stderr = String::from_utf8_lossy(&repository.stderr);
    let cause = crate::git::bounded_git_output(
        stderr.lines().next().unwrap_or("no diagnostic").as_bytes(),
        200,
    );
    Err(format!(
        "policy history --commit `{shown}` cannot be resolved because Git could not read a repository at {root_shown} ({cause}); point --root at a Git repository, or pass the full 40- or 64-character commit id"
    ))
}

/// The object id a successful `rev-parse --verify` printed.
fn verified_id(run: &Result<std::process::Output, crate::core_error::CoreError>) -> Option<String> {
    let output = run.as_ref().ok().filter(|output| output.status.success())?;
    let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
    is_full_commit_id(&id).then_some(id)
}

/// A whole SHA-1 or SHA-256 object id.
fn is_full_commit_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn policy_history(args: &[String]) -> Result<(), String> {
    let mut options = parse_policy_history_options(args)?;
    // #18181: the appended JSONL is a file ripr writes, so it is anchored with
    // the reports; `--current` and `--history` are read as typed. The rolling
    // form names one file for both (`--history X --out-jsonl X`): that file is
    // the run's own history, so the read is anchored with the append, or a run
    // from another directory would read one file and append to another.
    let resolved_root = resolve_policy_root(&options.root, options.root_explicit)?;
    options.root = recorded_policy_root(&resolved_root, options.root_explicit);
    options.out = output::path::anchor_under_root(&resolved_root, &options.out);
    options.out_md = output::path::anchor_under_root(&resolved_root, &options.out_md);
    if let (Some(history), Some(out_jsonl)) = (&options.history, &options.out_jsonl)
        && same_typed_file(history, out_jsonl)
    {
        options.history = options
            .history
            .as_ref()
            .map(|path| output::path::anchor_under_root(&resolved_root, path));
    }
    options.out_jsonl = options
        .out_jsonl
        .as_ref()
        .map(|path| output::path::anchor_under_root(&resolved_root, path));
    refuse_policy_history_output_naming_input(&options)?;
    ensure_command_root(&resolved_root, "policy history")?;
    let commit = options
        .commit
        .as_deref()
        .map(|value| history_commit_identity(&resolved_root, value))
        .transpose()?;
    let mut reads = SuppliedInputReads::default();
    let input = output::policy_history::PolicyHistoryInput {
        root: options.root,
        generated_at: policy_readiness_generated_at()?,
        current_path: output::policy_history::display_path(&options.current),
        history_path: options
            .history
            .as_ref()
            .map(|path| output::policy_history::display_path(path)),
        commit,
        pr_number: options.pr_number,
        current_json: reads.read_json_with_errno(
            "--current",
            "policy operations",
            &options.current,
        ),
        history_jsonl: options
            .history
            .as_ref()
            .map(|path| read_optional_text_with_errno_for_report("policy history", path)),
    };
    let report = output::policy_history::build_policy_history_report(input);
    let rendered_json = output::policy_history::render_policy_history_json(&report)?;
    let rendered_md = output::policy_history::render_policy_history_markdown(&report);
    write_policy_report_files(&options.out, &options.out_md, &rendered_json, &rendered_md)?;
    if options.out_jsonl.is_some()
        && !output::policy_history::policy_history_current_is_durable(&report)
    {
        return Err(
            "policy history --out-jsonl refuses to append when current policy operations are unavailable or malformed; regenerate them with `ripr policy operations`, then rerun"
                .to_string(),
        );
    }
    reads.finish("policy history")?;
    maybe_append_jsonl(
        options.out_jsonl.as_deref(),
        &output::policy_history::render_policy_history_jsonl_record(&report)?,
    )?;
    println!(
        "Current ceiling: {}",
        output::policy_history::policy_history_current_ceiling(&report)
    );
    println!(
        "Readiness trend: {}",
        output::policy_history::policy_history_trend_direction(&report)
    );
    Ok(())
}

pub(crate) fn policy_promotion(args: &[String]) -> Result<(), String> {
    let mut options = parse_policy_promotion_options(args)?;
    // #18181: anchor the default and relative report paths to the root.
    let resolved_root = resolve_policy_root(&options.root, options.root_explicit)?;
    options.root = recorded_policy_root(&resolved_root, options.root_explicit);
    options.out = output::path::anchor_under_root(&resolved_root, &options.out);
    options.out_md = output::path::anchor_under_root(&resolved_root, &options.out_md);
    refuse_policy_promotion_output_naming_input(&options)?;
    ensure_command_root(&resolved_root, "policy promote")?;
    let mut reads = SuppliedInputReads::default();
    let input = output::policy_promotion::PolicyPromotionInput {
        root: options.root,
        generated_at: policy_readiness_generated_at()?,
        target_mode: options.target_mode,
        operations_path: output::policy_promotion::display_path(&options.operations),
        history_path: options
            .history
            .as_ref()
            .map(|path| output::policy_promotion::display_path(path)),
        operations_json: reads.read_json_with_errno(
            "--operations",
            "policy operations",
            &options.operations,
        ),
        history_json: options
            .history
            .as_ref()
            .map(|path| reads.read_json_with_errno("--history", "policy history", path)),
    };
    let report = output::policy_promotion::build_policy_promotion_report(input);
    let rendered_json = output::policy_promotion::render_policy_promotion_json(&report)?;
    let rendered_md = output::policy_promotion::render_policy_promotion_markdown(&report);
    write_policy_report_files(&options.out, &options.out_md, &rendered_json, &rendered_md)?;
    println!(
        "Allowed now: {}",
        if output::policy_promotion::policy_promotion_allowed_now(&report) {
            "yes"
        } else {
            "no"
        }
    );
    reads.finish("policy promotion")?;
    Ok(())
}

pub(crate) fn policy_preview_promotion(args: &[String]) -> Result<(), String> {
    let mut options = parse_policy_preview_promotion_options(args)?;
    // #18181: anchor the default and relative report paths to the root.
    let resolved_root = resolve_policy_root(&options.root, options.root_explicit)?;
    options.root = recorded_policy_root(&resolved_root, options.root_explicit);
    options.out = output::path::anchor_under_root(&resolved_root, &options.out);
    options.out_md = output::path::anchor_under_root(&resolved_root, &options.out_md);
    refuse_policy_preview_promotion_output_naming_input(&options)?;
    ensure_command_root(&resolved_root, "policy preview-promote")?;
    let mut reads = SuppliedInputReads::default();
    let input = output::policy_preview_promotion::PreviewPromotionInput {
        root: options.root,
        generated_at: policy_readiness_generated_at()?,
        language: options.language,
        candidate_class: options.candidate_class,
        evidence_path: options
            .evidence
            .as_ref()
            .map(|path| output::policy_preview_promotion::display_path(path)),
        evidence_json: options.evidence.as_ref().map(|path| {
            reads.read_json_with_errno("--evidence", "preview promotion evidence", path)
        }),
    };
    let report = output::policy_preview_promotion::build_preview_promotion_report(input);
    let rendered_json = output::policy_preview_promotion::render_preview_promotion_json(&report)?;
    let rendered_md = output::policy_preview_promotion::render_preview_promotion_markdown(&report);
    write_policy_report_files(&options.out, &options.out_md, &rendered_json, &rendered_md)?;
    println!(
        "Allowed now: {}",
        if output::policy_preview_promotion::preview_promotion_allowed_now(&report) {
            "yes"
        } else {
            "no"
        }
    );
    reads.finish("policy preview-promote")?;
    Ok(())
}

pub(crate) fn policy_waiver_aging(args: &[String]) -> Result<(), String> {
    let mut options = parse_policy_waiver_aging_options(args)?;
    // #18181: anchor the default and relative report paths to the root.
    let resolved_root = resolve_policy_root(&options.root, options.root_explicit)?;
    options.root = recorded_policy_root(&resolved_root, options.root_explicit);
    options.out = output::path::anchor_under_root(&resolved_root, &options.out);
    options.out_md = output::path::anchor_under_root(&resolved_root, &options.out_md);
    refuse_policy_waiver_aging_output_naming_input(&options)?;
    ensure_command_root(&resolved_root, "policy waiver-aging")?;
    let mut reads = SuppliedInputReads::default();
    let input = output::waiver_aging::WaiverAgingInput {
        root: options.root,
        generated_at: policy_readiness_generated_at()?,
        ledger_path: options
            .ledger
            .as_ref()
            .map(|path| output::waiver_aging::display_path(path)),
        history_path: options
            .history
            .as_ref()
            .map(|path| output::waiver_aging::display_path(path)),
        ledger_json: options
            .ledger
            .as_ref()
            .map(|path| reads.read_json_with_errno("--ledger", "PR evidence ledger", path)),
        history_json: options
            .history
            .as_ref()
            .map(|path| read_optional_text_for_report("PR evidence ledger history", path)),
    };
    let report = output::waiver_aging::build_waiver_aging_report(input);
    let rendered_json = output::waiver_aging::render_waiver_aging_json(&report)?;
    let rendered_md = output::waiver_aging::render_waiver_aging_markdown(&report);
    write_policy_report_files(&options.out, &options.out_md, &rendered_json, &rendered_md)?;
    println!(
        "Status: {}",
        output::waiver_aging::waiver_aging_status(&report)
    );
    reads.finish("policy waiver-aging")?;
    Ok(())
}

pub(crate) fn policy_suppression_health(args: &[String]) -> Result<(), String> {
    let mut options = parse_policy_suppression_health_options(args)?;
    // #18181: the manifest is already read under the root; the default and
    // relative report paths now land there too.
    crate::cli::commands::resolve_implicit_command_root(&mut options.root, options.root_explicit)?;
    options.out = output::path::anchor_under_root(&options.root, &options.out);
    options.out_md = output::path::anchor_under_root(&options.root, &options.out_md);
    refuse_policy_suppression_health_output_naming_input(&options)?;
    // A root that does not exist has no manifest to read, which would otherwise
    // report `no_suppressions` (clean) and write reports into the cwd.
    match std::fs::metadata(&options.root) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "policy suppression-health --root {} is not a directory; pass the repository root that holds {}",
                options.root.display(),
                output::suppressions::SUPPRESSIONS_PATH
            ));
        }
        Err(err) => {
            return Err(format!(
                "policy suppression-health --root {} {}",
                options.root.display(),
                crate::bounded_input::unreadable_input_phrase(
                    &err,
                    &format!(
                        "pass the repository root that holds {}",
                        output::suppressions::SUPPRESSIONS_PATH
                    ),
                ),
            ));
        }
    }
    let manifest_text = read_optional_manifest_for_report(&options.root, &options.manifest);
    // A missing default manifest is a quiet `no_suppressions`; a manifest the
    // caller named that is not there is a typo, not a clean report.
    if options.manifest_explicit && manifest_text.is_none() {
        let location = if options.manifest.is_absolute() {
            String::new()
        } else {
            format!(" under --root {}", options.root.display())
        };
        return Err(format!(
            "policy suppression-health --manifest {} does not exist{location}; pass --manifest naming an existing suppression manifest, or omit it to use {}",
            options.manifest.display(),
            output::suppressions::SUPPRESSIONS_PATH
        ));
    }
    let input = output::suppression_health::SuppressionHealthInput {
        root: output::suppression_health::display_path(&options.root),
        generated_at: policy_readiness_generated_at()?,
        today: output::suppressions::current_iso_date(),
        manifest_path: output::suppression_health::display_path(&options.manifest),
        manifest_text,
    };
    let report = output::suppression_health::build_suppression_health_report(input);
    let rendered_json = output::suppression_health::render_suppression_health_json(&report)?;
    let rendered_md = output::suppression_health::render_suppression_health_markdown(&report);
    write_policy_report_files(&options.out, &options.out_md, &rendered_json, &rendered_md)?;
    println!(
        "Status: {}",
        output::suppression_health::suppression_health_status(&report)
    );
    // An explicitly named manifest that is unreadable or malformed means the
    // run could not complete; the report is already written so a stale one is
    // not left behind for `policy readiness`.
    let config_errors = output::suppression_health::suppression_health_config_errors(&report);
    if options.manifest_explicit && !config_errors.is_empty() {
        return Err(format!(
            "policy suppression-health could not use --manifest {}: {}; the report was written as `config_error`. Pass --manifest naming a readable, well-formed suppression manifest, or omit it to use {}",
            options.manifest.display(),
            config_errors.join("; "),
            output::suppressions::SUPPRESSIONS_PATH
        ));
    }
    Ok(())
}
