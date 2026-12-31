//! `pr-comments` CLI adapter (group dispatch and `plan` subcommand).

use crate::cli::commands_options::PrCommentsPlanOptions;
use crate::cli::commands_timestamps::generated_at_unix_ms;
use crate::cli::help;
use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use std::path::{Path, PathBuf};

use super::super::{non_empty_path_arg, non_empty_string_arg};
use super::super::{
    read_optional_text_for_report, refuse_output_naming_input, resolve_implicit_command_root,
    write_text_file,
};

pub(super) fn pr_comments(args: &[String]) -> Result<(), String> {
    // The bare group prints its help, like every other group. It used to
    // imply `plan` (#2013, when `plan` was the only subcommand) and so wrote
    // the default plan files for a command that named no action (#15985).
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_group_help("pr-comments", args);
        return Ok(());
    };
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_group_help("pr-comments", args);
        return Ok(());
    }
    let subcommand = subcommand.as_str();
    match subcommand {
        "plan" => plan(rest),
        "existing" => super::super::pr_comments_github::pr_comments_existing(rest),
        "requests" => super::super::pr_comments_github::pr_comments_requests(rest),
        "summary" => super::super::pr_comments_github::pr_comments_summary(rest),
        _ => Err(unknown_value(
            "pr-comments subcommand",
            subcommand,
            &["plan", "existing", "requests", "summary"],
        )),
    }
}

/// Reads one plan input as typed. The plan's text is posted on the pull
/// request, so a relative path that a link takes outside both the project and
/// the current directory is refused (#17514).
fn read_plan_input(root: &Path, label: &str, path: &Path) -> Result<String, String> {
    if let Err(reason) = output::gate::contained_input_path(Path::new("."), path) {
        let inside_root = match (root.canonicalize(), path.canonicalize()) {
            (Ok(root), Ok(path)) => path.starts_with(&root),
            _ => false,
        };
        if !inside_root {
            return Err(format!(
                "read {label} {} failed: it {reason}; pass a file inside the project, then rerun",
                output::path::human_path(path)
            ));
        }
    }
    read_optional_text_for_report(label, path)
}

fn plan(args: &[String]) -> Result<(), String> {
    let mut options = parse_pr_comments_plan_options(args)?;
    // #18181: `--root` anchors the default and relative plan paths; the
    // guidance and existing-comments inputs are read as typed.
    let mut resolved_root = PathBuf::from(&options.root);
    resolve_implicit_command_root(&mut resolved_root, options.root_explicit)?;
    options.root = resolved_root.display().to_string();
    options.out = output::path::anchor_under_root(&resolved_root, &options.out);
    options.out_md = output::path::anchor_under_root(&resolved_root, &options.out_md);
    refuse_output_naming_input(
        "pr-comments plan",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[
            ("--pr-guidance", options.pr_guidance.as_deref()),
            ("--existing-comments", options.existing_comments.as_deref()),
        ],
    )?;
    crate::cli::commands_context::ensure_command_root(
        Path::new(&options.root),
        "pr-comments plan",
    )?;
    let pr_guidance_path = options
        .pr_guidance
        .as_ref()
        .map(|path| output::pr_inline_comment_publish_plan::display_path(path));
    let existing_comments_path = options
        .existing_comments
        .as_ref()
        .map(|path| output::pr_inline_comment_publish_plan::display_path(path));
    let input = output::pr_inline_comment_publish_plan::CommentPublishPlanInput {
        root: options.root,
        generated_at: comment_publish_plan_generated_at()?,
        mode: options.mode,
        max_inline_comments: options.max_inline_comments,
        pr_guidance_path,
        pr_guidance_json: options
            .pr_guidance
            .as_ref()
            .map(|path| read_plan_input(&resolved_root, "PR guidance", path)),
        existing_comments_path,
        existing_comments_json: options
            .existing_comments
            .as_ref()
            .map(|path| read_plan_input(&resolved_root, "existing comments", path)),
        permission: output::pr_inline_comment_publish_plan::CommentPermissionContext {
            pull_request: options.pull_request,
            event_name: options.event_name,
            head_repo: options.head_repo,
            base_repo: options.base_repo,
            token_available: options.token_available,
            write_permission: options.write_permission,
        },
    };
    let report = output::pr_inline_comment_publish_plan::build_comment_publish_plan_report(input);
    let rendered_json =
        output::pr_inline_comment_publish_plan::render_comment_publish_plan_json(&report)?;
    let rendered_md =
        output::pr_inline_comment_publish_plan::render_comment_publish_plan_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    Ok(())
}

pub(crate) fn parse_pr_comments_plan_options(
    args: &[String],
) -> Result<PrCommentsPlanOptions, String> {
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut pr_guidance = None;
    let mut existing_comments = None;
    let mut mode = output::pr_inline_comment_publish_plan::CommentMode::Off;
    let mut pull_request = None;
    let mut token_seen: Option<bool> = None;
    let mut write_seen: Option<bool> = None;
    let mut event_name = None;
    let mut head_repo = None;
    let mut base_repo = None;
    let mut token_available = false;
    let mut write_permission = true;
    let mut max_inline_comments =
        output::pr_inline_comment_publish_plan::DEFAULT_MAX_INLINE_COMMENTS;
    let mut out =
        PathBuf::from(output::pr_inline_comment_publish_plan::DEFAULT_COMMENT_PUBLISH_PLAN_OUT);
    let mut out_md =
        PathBuf::from(output::pr_inline_comment_publish_plan::DEFAULT_COMMENT_PUBLISH_PLAN_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "pr-comments plan")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "pr-comments plan",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--pr-guidance" => {
                i += 1;
                pr_guidance = Some(non_empty_path_arg(
                    args,
                    i,
                    "--pr-guidance",
                    "pr-comments plan",
                )?);
            }
            "--existing-comments" => {
                i += 1;
                existing_comments = Some(non_empty_path_arg(
                    args,
                    i,
                    "--existing-comments",
                    "pr-comments plan",
                )?);
            }
            "--mode" => {
                i += 1;
                mode = output::pr_inline_comment_publish_plan::CommentMode::parse(expect_value(
                    args, i, "--mode",
                )?)?;
            }
            "--pull-request" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--pull-request", "pr-comments plan")?;
                pull_request = Some(crate::cli::commands_numeric::parse_positive_u64(
                    &value,
                    "--pull-request",
                )?);
            }
            "--event-name" => {
                i += 1;
                event_name = Some(non_empty_string_arg(
                    args,
                    i,
                    "--event-name",
                    "pr-comments plan",
                )?);
            }
            "--head-repo" => {
                i += 1;
                head_repo = Some(non_empty_string_arg(
                    args,
                    i,
                    "--head-repo",
                    "pr-comments plan",
                )?);
            }
            "--base-repo" => {
                i += 1;
                base_repo = Some(non_empty_string_arg(
                    args,
                    i,
                    "--base-repo",
                    "pr-comments plan",
                )?);
            }
            "--token-available" | "--no-token" => {
                let available = args[i] == "--token-available";
                if token_seen.is_some_and(|prior| prior != available) {
                    return Err(crate::cli::usage_refusal::conflicting_flags(
                        &args[i],
                        "pr-comments plan takes either --token-available or --no-token, not both; pass only one",
                    ));
                }
                token_seen = Some(available);
                token_available = available;
            }
            "--write-permission" | "--no-write-permission" => {
                let granted = args[i] == "--write-permission";
                if write_seen.is_some_and(|prior| prior != granted) {
                    return Err(crate::cli::usage_refusal::conflicting_flags(
                        &args[i],
                        "pr-comments plan takes either --write-permission or --no-write-permission, not both; pass only one",
                    ));
                }
                write_seen = Some(granted);
                write_permission = granted;
            }
            "--max-inline-comments" => {
                i += 1;
                let value =
                    non_empty_string_arg(args, i, "--max-inline-comments", "pr-comments plan")?;
                max_inline_comments = crate::cli::commands_numeric::parse_non_negative_usize(
                    &value,
                    "--max-inline-comments",
                )?;
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "pr-comments plan")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "pr-comments plan")?;
            }
            other => return Err(unknown_argument("pr-comments plan", other)),
        }
        i += 1;
    }

    if max_inline_comments == 0 {
        return Err("pr-comments plan --max-inline-comments must be greater than zero; pass a whole number of 1 or more".to_string());
    }

    Ok(PrCommentsPlanOptions {
        root,
        root_explicit,
        pr_guidance,
        existing_comments,
        mode,
        pull_request,
        event_name,
        head_repo,
        base_repo,
        token_available,
        write_permission,
        max_inline_comments,
        out,
        out_md,
    })
}

fn comment_publish_plan_generated_at() -> Result<String, String> {
    generated_at_unix_ms()
}
