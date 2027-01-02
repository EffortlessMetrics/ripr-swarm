use crate::cli::commands_options::*;
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use std::path::PathBuf;

use super::super::{non_empty_path_arg, non_empty_string_arg};

pub(crate) fn parse_policy_readiness_options(
    args: &[String],
) -> Result<PolicyReadinessOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "policy readiness",
        &[
            "--gate-decision",
            "--baseline-delta",
            "--recommendation-calibration",
            "--mutation-calibration",
            "--waiver-aging",
            "--suppression-health",
            "--repo-config",
            "--previous-readiness",
            "--out",
            "--out-md",
        ],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut gate_decision = None;
    let mut baseline_delta = None;
    let mut recommendation_calibration = None;
    let mut mutation_calibration = None;
    let mut waiver_aging = None;
    let mut suppression_health = None;
    let mut repo_config = None;
    let mut previous_readiness = None;
    let mut out = PathBuf::from(output::policy_readiness::DEFAULT_POLICY_READINESS_OUT);
    let mut out_md = PathBuf::from(output::policy_readiness::DEFAULT_POLICY_READINESS_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "policy readiness")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "policy readiness",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--gate-decision" => {
                i += 1;
                gate_decision = Some(non_empty_path_arg(
                    args,
                    i,
                    "--gate-decision",
                    "policy readiness",
                )?);
            }
            "--baseline-delta" => {
                i += 1;
                baseline_delta = Some(non_empty_path_arg(
                    args,
                    i,
                    "--baseline-delta",
                    "policy readiness",
                )?);
            }
            "--recommendation-calibration" => {
                i += 1;
                recommendation_calibration = Some(non_empty_path_arg(
                    args,
                    i,
                    "--recommendation-calibration",
                    "policy readiness",
                )?);
            }
            "--mutation-calibration" => {
                i += 1;
                mutation_calibration = Some(non_empty_path_arg(
                    args,
                    i,
                    "--mutation-calibration",
                    "policy readiness",
                )?);
            }
            "--waiver-aging" => {
                i += 1;
                waiver_aging = Some(non_empty_path_arg(
                    args,
                    i,
                    "--waiver-aging",
                    "policy readiness",
                )?);
            }
            "--suppression-health" => {
                i += 1;
                suppression_health = Some(non_empty_path_arg(
                    args,
                    i,
                    "--suppression-health",
                    "policy readiness",
                )?);
            }
            "--repo-config" => {
                i += 1;
                repo_config = Some(non_empty_path_arg(
                    args,
                    i,
                    "--repo-config",
                    "policy readiness",
                )?);
            }
            "--previous-readiness" => {
                i += 1;
                previous_readiness = Some(non_empty_path_arg(
                    args,
                    i,
                    "--previous-readiness",
                    "policy readiness",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "policy readiness")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "policy readiness")?;
            }
            other => return Err(unknown_argument("policy readiness", other)),
        }
        i += 1;
    }

    Ok(PolicyReadinessOptions {
        root,
        root_explicit,
        gate_decision,
        baseline_delta,
        recommendation_calibration,
        mutation_calibration,
        waiver_aging,
        suppression_health,
        repo_config,
        previous_readiness,
        out,
        out_md,
    })
}

/// Refuse a report destination that would replace a supplied input (#17768).
/// Runs after the outputs and `--previous-readiness` are anchored to the
/// resolved root, so it compares the paths the command will actually open and
/// write; a parse-time check would compare the typed, cwd-relative spellings.
pub(crate) fn refuse_policy_readiness_output_naming_input(
    options: &PolicyReadinessOptions,
) -> Result<(), String> {
    // `--previous-readiness` naming `--out` is the rolling trend update: the
    // previous report is read whole before the new one replaces it, like
    // `baseline update` in place, so it is deliberately not guarded.
    super::super::refuse_output_naming_input(
        "policy readiness",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[
            ("--gate-decision", options.gate_decision.as_deref()),
            ("--baseline-delta", options.baseline_delta.as_deref()),
            (
                "--recommendation-calibration",
                options.recommendation_calibration.as_deref(),
            ),
            (
                "--mutation-calibration",
                options.mutation_calibration.as_deref(),
            ),
            ("--waiver-aging", options.waiver_aging.as_deref()),
            (
                "--suppression-health",
                options.suppression_health.as_deref(),
            ),
            ("--repo-config", options.repo_config.as_deref()),
        ],
    )?;
    // The exemption covers only the JSON rolling update: the Markdown
    // companion must never replace the previous JSON report.
    super::super::refuse_output_naming_input(
        "policy readiness",
        &[("--out-md", &options.out_md)],
        &[(
            "--previous-readiness",
            options.previous_readiness.as_deref(),
        )],
    )
}

pub(crate) fn parse_policy_operations_options(
    args: &[String],
) -> Result<PolicyOperationsOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "policy operations",
        &[
            "--policy-readiness",
            "--waiver-aging",
            "--suppression-health",
            "--baseline-delta",
            "--gate-decision",
            "--recommendation-calibration",
            "--mutation-calibration",
            "--preview-boundary",
            "--out",
            "--out-md",
        ],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut policy_readiness = None;
    let mut waiver_aging = None;
    let mut suppression_health = None;
    let mut baseline_delta = None;
    let mut gate_decision = None;
    let mut recommendation_calibration = None;
    let mut mutation_calibration = None;
    let mut preview_boundary = None;
    let mut out = PathBuf::from(output::policy_operations::DEFAULT_POLICY_OPERATIONS_OUT);
    let mut out_md = PathBuf::from(output::policy_operations::DEFAULT_POLICY_OPERATIONS_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "policy operations")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "policy operations",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--policy-readiness" => {
                i += 1;
                policy_readiness = Some(non_empty_path_arg(
                    args,
                    i,
                    "--policy-readiness",
                    "policy operations",
                )?);
            }
            "--waiver-aging" => {
                i += 1;
                waiver_aging = Some(non_empty_path_arg(
                    args,
                    i,
                    "--waiver-aging",
                    "policy operations",
                )?);
            }
            "--suppression-health" => {
                i += 1;
                suppression_health = Some(non_empty_path_arg(
                    args,
                    i,
                    "--suppression-health",
                    "policy operations",
                )?);
            }
            "--baseline-delta" => {
                i += 1;
                baseline_delta = Some(non_empty_path_arg(
                    args,
                    i,
                    "--baseline-delta",
                    "policy operations",
                )?);
            }
            "--gate-decision" => {
                i += 1;
                gate_decision = Some(non_empty_path_arg(
                    args,
                    i,
                    "--gate-decision",
                    "policy operations",
                )?);
            }
            "--recommendation-calibration" => {
                i += 1;
                recommendation_calibration = Some(non_empty_path_arg(
                    args,
                    i,
                    "--recommendation-calibration",
                    "policy operations",
                )?);
            }
            "--mutation-calibration" => {
                i += 1;
                mutation_calibration = Some(non_empty_path_arg(
                    args,
                    i,
                    "--mutation-calibration",
                    "policy operations",
                )?);
            }
            "--preview-boundary" => {
                i += 1;
                preview_boundary = Some(non_empty_path_arg(
                    args,
                    i,
                    "--preview-boundary",
                    "policy operations",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "policy operations")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "policy operations")?;
            }
            other => return Err(unknown_argument("policy operations", other)),
        }
        i += 1;
    }

    let policy_readiness = policy_readiness
        .ok_or_else(|| crate::cli::usage_refusal::missing_required("--policy-readiness", "policy operations requires --policy-readiness <path>; add `--policy-readiness <path>` to the command"))?;

    Ok(PolicyOperationsOptions {
        root,
        root_explicit,
        policy_readiness: Some(policy_readiness),
        waiver_aging,
        suppression_health,
        baseline_delta,
        gate_decision,
        recommendation_calibration,
        mutation_calibration,
        preview_boundary,
        out,
        out_md,
    })
}

/// Refuse a `policy operations` report destination that would replace a
/// supplied input (#18181). Runs after `--out` / `--out-md` are anchored to the
/// resolved root, so it compares the paths the command will open and write.
pub(crate) fn refuse_policy_operations_output_naming_input(
    options: &PolicyOperationsOptions,
) -> Result<(), String> {
    super::super::refuse_output_naming_input(
        "policy operations",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[
            ("--policy-readiness", options.policy_readiness.as_deref()),
            ("--waiver-aging", options.waiver_aging.as_deref()),
            (
                "--suppression-health",
                options.suppression_health.as_deref(),
            ),
            ("--baseline-delta", options.baseline_delta.as_deref()),
            ("--gate-decision", options.gate_decision.as_deref()),
            (
                "--recommendation-calibration",
                options.recommendation_calibration.as_deref(),
            ),
            (
                "--mutation-calibration",
                options.mutation_calibration.as_deref(),
            ),
            ("--preview-boundary", options.preview_boundary.as_deref()),
        ],
    )
}

pub(crate) fn parse_policy_history_options(
    args: &[String],
) -> Result<PolicyHistoryOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "policy history",
        &[
            "--current",
            "--history",
            "--commit",
            "--pr-number",
            "--out",
            "--out-md",
            "--out-jsonl",
        ],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut current = None;
    let mut history = None;
    let mut commit = None;
    let mut pr_number = None;
    let mut out = PathBuf::from(output::policy_history::DEFAULT_POLICY_HISTORY_OUT);
    let mut out_md = PathBuf::from(output::policy_history::DEFAULT_POLICY_HISTORY_MD_OUT);
    let mut out_jsonl = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "policy history")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "policy history",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--current" => {
                i += 1;
                current = Some(non_empty_path_arg(args, i, "--current", "policy history")?);
            }
            "--history" => {
                i += 1;
                history = Some(non_empty_path_arg(args, i, "--history", "policy history")?);
            }
            "--commit" => {
                i += 1;
                commit = Some(non_empty_string_arg(args, i, "--commit", "policy history")?);
            }
            "--pr-number" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--pr-number", "policy history")?;
                let parsed =
                    crate::cli::commands_numeric::parse_positive_u64(&value, "--pr-number")?;
                pr_number = Some(parsed.to_string());
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "policy history")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "policy history")?;
            }
            "--out-jsonl" => {
                i += 1;
                out_jsonl = Some(non_empty_path_arg(
                    args,
                    i,
                    "--out-jsonl",
                    "policy history",
                )?);
            }
            other => return Err(unknown_argument("policy history", other)),
        }
        i += 1;
    }

    let current = current.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--current",
            "policy history requires --current <path>; add `--current <path>` to the command",
        )
    })?;
    Ok(PolicyHistoryOptions {
        root,
        root_explicit,
        current,
        history,
        commit,
        pr_number,
        out,
        out_md,
        out_jsonl,
    })
}

/// Refuse a `policy history` destination that would replace a supplied input
/// or collide with the appended JSONL (#18181). Runs after the outputs are
/// anchored to the resolved root.
pub(crate) fn refuse_policy_history_output_naming_input(
    options: &PolicyHistoryOptions,
) -> Result<(), String> {
    if let Some(jsonl) = options.out_jsonl.as_ref()
        && [&options.out, &options.out_md, &options.current]
            .into_iter()
            .any(|path| {
                crate::output::path::same_output_leaf(jsonl, path)
                    || crate::output::path::output_replaces_input(jsonl, path)
            })
    {
        return Err(
            "policy history --out-jsonl must not be the same path as --out, --out-md, or --current"
                .to_string(),
        );
    }
    super::super::refuse_output_naming_input(
        "policy history",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[
            ("--current", Some(&options.current)),
            ("--history", options.history.as_deref()),
        ],
    )
}

pub(crate) fn parse_policy_promotion_options(
    args: &[String],
) -> Result<PolicyPromotionOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "policy promote",
        &["--operations", "--history", "--out", "--out-md", "--to"],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut target_mode = None;
    let mut operations = None;
    let mut history = None;
    let mut out = None;
    let mut out_md = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "policy promote")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "policy promote",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--to" => {
                i += 1;
                target_mode = Some(non_empty_string_arg(args, i, "--to", "policy promote")?);
            }
            "--operations" => {
                i += 1;
                operations = Some(non_empty_path_arg(
                    args,
                    i,
                    "--operations",
                    "policy promote",
                )?);
            }
            "--history" => {
                i += 1;
                history = Some(non_empty_path_arg(args, i, "--history", "policy promote")?);
            }
            "--out" => {
                i += 1;
                out = Some(non_empty_path_arg(args, i, "--out", "policy promote")?);
            }
            "--out-md" => {
                i += 1;
                out_md = Some(non_empty_path_arg(args, i, "--out-md", "policy promote")?);
            }
            other => return Err(unknown_argument("policy promote", other)),
        }
        i += 1;
    }

    let target_mode = target_mode.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--to",
            "policy promote requires --to <mode>; add `--to <mode>` to the command",
        )
    })?;
    if !output::policy_promotion::is_supported_target_mode(&target_mode) {
        return Err(unknown_value(
            "policy promotion target",
            &target_mode,
            &[
                "visible-only",
                "acknowledgeable",
                "baseline-check",
                "calibrated-gate",
            ],
        ));
    }
    let operations = operations.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--operations",
            "policy promote requires --operations <path>; add `--operations <path>` to the command",
        )
    })?;
    let out = out.unwrap_or_else(|| {
        PathBuf::from(output::policy_promotion::default_policy_promotion_out(
            &target_mode,
        ))
    });
    let out_md = out_md.unwrap_or_else(|| {
        PathBuf::from(output::policy_promotion::default_policy_promotion_md_out(
            &target_mode,
        ))
    });

    Ok(PolicyPromotionOptions {
        root,
        root_explicit,
        target_mode,
        operations,
        history,
        out,
        out_md,
    })
}

/// Refuse a `policy promote` destination that would replace a supplied input
/// (#18181), after the outputs are anchored to the resolved root.
pub(crate) fn refuse_policy_promotion_output_naming_input(
    options: &PolicyPromotionOptions,
) -> Result<(), String> {
    super::super::refuse_output_naming_input(
        "policy promote",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[
            ("--operations", Some(&options.operations)),
            ("--history", options.history.as_deref()),
        ],
    )
}

pub(crate) fn parse_policy_preview_promotion_options(
    args: &[String],
) -> Result<PolicyPreviewPromotionOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "policy preview-promote",
        &["--language", "--class", "--evidence", "--out", "--out-md"],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut language = None;
    let mut candidate_class = None;
    let mut evidence = None;
    let mut out = None;
    let mut out_md = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "policy preview-promote")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "policy preview-promote",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--language" => {
                i += 1;
                language = Some(non_empty_string_arg(
                    args,
                    i,
                    "--language",
                    "policy preview-promote",
                )?);
            }
            "--class" => {
                i += 1;
                candidate_class = Some(non_empty_string_arg(
                    args,
                    i,
                    "--class",
                    "policy preview-promote",
                )?);
            }
            "--evidence" => {
                i += 1;
                evidence = Some(non_empty_path_arg(
                    args,
                    i,
                    "--evidence",
                    "policy preview-promote",
                )?);
            }
            "--out" => {
                i += 1;
                out = Some(non_empty_path_arg(
                    args,
                    i,
                    "--out",
                    "policy preview-promote",
                )?);
            }
            "--out-md" => {
                i += 1;
                out_md = Some(non_empty_path_arg(
                    args,
                    i,
                    "--out-md",
                    "policy preview-promote",
                )?);
            }
            other => {
                return Err(unknown_argument("policy preview-promote", other));
            }
        }
        i += 1;
    }

    let language = language
        .ok_or_else(|| crate::cli::usage_refusal::missing_required("--language", "policy preview-promote requires --language <language>; add `--language <language>` to the command"))?;
    if !output::policy_preview_promotion::is_supported_language(&language) {
        return Err(unknown_value(
            "preview promotion language",
            &language,
            &["typescript", "python"],
        ));
    }
    let candidate_class = candidate_class.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--class",
            "policy preview-promote requires --class <class>; add `--class <class>` to the command",
        )
    })?;
    if !output::policy_preview_promotion::is_valid_class_name(&candidate_class) {
        return Err(format!(
            "policy preview-promote --class must be letters, digits, `_` or `-` only, for example `boundary_gap`; pass --class naming such a class instead of {candidate_class:?}"
        ));
    }
    let out = out.unwrap_or_else(|| {
        PathBuf::from(
            output::policy_preview_promotion::default_preview_promotion_out(
                &language,
                &candidate_class,
            ),
        )
    });
    let out_md = out_md.unwrap_or_else(|| {
        PathBuf::from(
            output::policy_preview_promotion::default_preview_promotion_md_out(
                &language,
                &candidate_class,
            ),
        )
    });

    Ok(PolicyPreviewPromotionOptions {
        root,
        root_explicit,
        language,
        candidate_class,
        evidence,
        out,
        out_md,
    })
}

/// Refuse a `policy preview-promote` destination that would replace the
/// supplied evidence (#18181), after the outputs are anchored to the root.
pub(crate) fn refuse_policy_preview_promotion_output_naming_input(
    options: &PolicyPreviewPromotionOptions,
) -> Result<(), String> {
    super::super::refuse_output_naming_input(
        "policy preview-promote",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[("--evidence", options.evidence.as_deref())],
    )
}

pub(crate) fn parse_policy_waiver_aging_options(
    args: &[String],
) -> Result<PolicyWaiverAgingOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "policy waiver-aging",
        &["--ledger", "--history", "--out", "--out-md"],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut ledger = None;
    let mut history = None;
    let mut out = PathBuf::from(output::waiver_aging::DEFAULT_WAIVER_AGING_OUT);
    let mut out_md = PathBuf::from(output::waiver_aging::DEFAULT_WAIVER_AGING_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "policy waiver-aging")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "policy waiver-aging",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--ledger" => {
                i += 1;
                ledger = Some(non_empty_path_arg(
                    args,
                    i,
                    "--ledger",
                    "policy waiver-aging",
                )?);
            }
            "--history" => {
                i += 1;
                history = Some(non_empty_path_arg(
                    args,
                    i,
                    "--history",
                    "policy waiver-aging",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "policy waiver-aging")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "policy waiver-aging")?;
            }
            other => return Err(unknown_argument("policy waiver-aging", other)),
        }
        i += 1;
    }

    Ok(PolicyWaiverAgingOptions {
        root,
        root_explicit,
        ledger,
        history,
        out,
        out_md,
    })
}

/// Refuse a `policy waiver-aging` destination that would replace a supplied
/// input (#18181), after the outputs are anchored to the resolved root.
pub(crate) fn refuse_policy_waiver_aging_output_naming_input(
    options: &PolicyWaiverAgingOptions,
) -> Result<(), String> {
    super::super::refuse_output_naming_input(
        "policy waiver-aging",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[
            ("--ledger", options.ledger.as_deref()),
            ("--history", options.history.as_deref()),
        ],
    )
}

pub(crate) fn parse_policy_suppression_health_options(
    args: &[String],
) -> Result<PolicySuppressionHealthOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "policy suppression-health",
        &["--manifest", "--out", "--out-md"],
        &["--root"],
    )?;
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut manifest = PathBuf::from(output::suppressions::SUPPRESSIONS_PATH);
    let mut manifest_explicit = false;
    let mut out = PathBuf::from(output::suppression_health::DEFAULT_SUPPRESSION_HEALTH_OUT);
    let mut out_md = PathBuf::from(output::suppression_health::DEFAULT_SUPPRESSION_HEALTH_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "policy suppression-health")?;
                let reconciled =
                    reconcile_root(&root, root_explicit, &value, "policy suppression-health")?;
                root = reconciled;
                root_explicit = true;
            }
            "--manifest" => {
                i += 1;
                manifest = non_empty_path_arg(args, i, "--manifest", "policy suppression-health")?;
                manifest_explicit = true;
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "policy suppression-health")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "policy suppression-health")?;
            }
            other => {
                return Err(unknown_argument("policy suppression-health", other));
            }
        }
        i += 1;
    }

    Ok(PolicySuppressionHealthOptions {
        root,
        root_explicit,
        manifest,
        manifest_explicit,
        out,
        out_md,
    })
}

/// Refuse a `policy suppression-health` destination that would replace the
/// manifest it reads (#18181). Runs after the root is resolved and the outputs
/// are anchored to it.
pub(crate) fn refuse_policy_suppression_health_output_naming_input(
    options: &PolicySuppressionHealthOptions,
) -> Result<(), String> {
    // The manifest is read relative to `--root`, so compare where it is read.
    let manifest_read = if options.manifest.is_absolute() {
        options.manifest.clone()
    } else {
        options.root.join(&options.manifest)
    };
    super::super::refuse_output_naming_input(
        "policy suppression-health",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[("--manifest", Some(&manifest_read))],
    )
}
