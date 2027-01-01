//! Arg-parsing and dispatch for `ripr explain`.
//!
//! This is the CLI adapter layer only. Finding explanation semantics live in
//! `crate::app`. This module owns argv parsing and stderr progress for the
//! explain command family.

use crate::app::{self, CheckInput};
use crate::cli::help;
use crate::cli::parse::{
    base_with_diff_conflict_error, disclose_attached_terminal_stdin_read, expect_value, parse_mode,
    reconcile_root,
};
use crate::cli::suggest::unknown_argument;
use crate::config::{CheckInputExplicit, apply_to_check_input, load_for_root};
use std::path::PathBuf;

pub(in crate::cli) fn explain(args: &[String]) -> Result<(), String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "explain",
        &[
            "--base",
            "--diff",
            "--from",
            "--perl-facts",
            "--suppression-policy",
        ],
        &[
            "--format",
            "--root",
            "--mode",
            "--path",
            "--exclude",
            "--at",
        ],
    )?;
    let mut input = CheckInput::default();
    let mut explicit = CheckInputExplicit::default();
    let mut selector: Option<String> = None;
    // RIPR-SPEC-0140: `--from` loads a previously written check artifact
    // instead of re-running the pipeline. Scope flags passed alongside it
    // are assertions verified against the recording, not overrides.
    // `--mode` and `--no-unchanged-tests` feed the identity recomputation:
    // an artifact recorded with non-default values is only consumable when
    // the same values resolve here (flag or config).
    let mut from_artifact: Option<PathBuf> = None;
    let mut base_explicitly_provided = false;
    // `--worktree` matches `ripr check --worktree`: the finding may come
    // from uncommitted edits the committed-history diff never sees.
    let mut worktree = false;
    let mut committed = false;
    // #8739: same meaning as `ripr check --quiet`: stderr progress only.
    let mut quiet = false;
    // #12104: `--format human` (default) or `agent`.
    let mut format = app::ExplainFormat::Human;
    let mut root_explicitly_provided = false;
    // #9340: same `--path`/`--exclude` narrowing `ripr check` binds, so a
    // pasted drill-in from a scoped oversized-diff run re-analyzes the same
    // files instead of tripping `diff_scope_oversized`.
    let mut scope_include: Vec<String> = Vec::new();
    let mut scope_exclude: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--quiet" => quiet = true,
            "--format" => {
                i += 1;
                format = parse_explain_format(expect_value(args, i, "--format")?)?;
            }
            "--root" => {
                i += 1;
                let value = expect_value(args, i, "--root")?;
                let reconciled =
                    reconcile_root(&input.root, root_explicitly_provided, value, "explain")?;
                input.root = reconciled;
                root_explicitly_provided = true;
            }
            "--base" => {
                i += 1;
                input.base = Some(expect_value(args, i, "--base")?.to_string());
                base_explicitly_provided = true;
            }
            "--diff" => {
                i += 1;
                input.diff_file = Some(PathBuf::from(expect_value(args, i, "--diff")?));
            }
            "--from" => {
                i += 1;
                from_artifact = Some(PathBuf::from(expect_value(args, i, "--from")?));
            }
            "--worktree" => worktree = true,
            "--committed" => committed = true,
            "--mode" => {
                i += 1;
                input.mode = parse_mode(expect_value(args, i, "--mode")?)?;
                explicit.mode = true;
            }
            "--no-unchanged-tests" => {
                input.include_unchanged_tests = false;
                explicit.include_unchanged_tests = true;
            }
            "--perl-facts" => {
                i += 1;
                input.perl_facts_path = Some(PathBuf::from(expect_value(args, i, "--perl-facts")?));
            }
            "--suppression-policy" => {
                i += 1;
                input.suppression_policy = Some(PathBuf::from(expect_value(
                    args,
                    i,
                    "--suppression-policy",
                )?));
            }
            "--path" => {
                i += 1;
                scope_include.push(expect_value(args, i, "--path")?.to_string());
            }
            "--exclude" => {
                i += 1;
                scope_exclude.push(expect_value(args, i, "--exclude")?.to_string());
            }
            "--help" | "-h" => {
                help::print_explain_help();
                return Ok(());
            }
            "--at" => super::drill_in::take_flagged_finding_selector(
                "explain",
                args,
                &mut i,
                &mut selector,
            )?,
            value if selector.is_none() && super::drill_in::is_finding_selector_argument(value) => {
                selector = Some(value.to_string());
            }
            other => return Err(unknown_argument("explain", other)),
        }
        i += 1;
    }
    super::drill_in::bind_diff_scope_flags(&mut input, scope_include, scope_exclude)?;
    // #4319: the synopsis reads `[--base REV|--diff PATH]` — alternatives —
    // but the loader gives `--diff` precedence and never validates `--base`
    // beside it, so both flags on one command line silently analyzed the
    // diff while appearing to assert the base. Fail at parse time, before
    // any pipeline run. Only the fresh path conflicts: beside `--from`, both
    // flags are assertions verified against the recording (RIPR-SPEC-0140),
    // so that verification path is intentionally left alone.
    if from_artifact.is_none() && base_explicitly_provided && input.diff_file.is_some() {
        return Err(base_with_diff_conflict_error("explain"));
    }
    super::drill_in::drill_in_scope_conflict(
        "explain",
        worktree,
        committed,
        input.diff_file.is_some(),
        from_artifact.is_some(),
    )?;
    if selector.is_none() && !worktree && !committed {
        return Err(super::drill_in::missing_selector_error(
            "missing finding selector",
            "ripr check --json",
        ));
    }
    // #8872: the implicit workspace root `ripr check` uses (this subsumes the
    // `--worktree` resolution); `--root .` opts out. A member-relative
    // `file:line` selector binds to the invocation directory.
    let prefix = super::resolve_implicit_command_root(&mut input.root, root_explicitly_provided)?;
    // With `--from` or `--diff` the named file need not exist in the working
    // tree (for example a file the diff deletes), so a selector that binds to
    // nothing is not refused. It is anchored to the invocation directory
    // instead (never left as a bare suffix that could match a sibling member's
    // finding); with an unmoved root it is used as typed.
    let replay = from_artifact.is_some() || input.diff_file.is_some();
    let selector = selector
        .map(|item| {
            super::drill_in::bind_member_drill_in_selector(
                prefix.as_deref(),
                &input.root,
                item,
                replay,
            )
        })
        .transpose()?;
    let config = load_for_root(&input.root)?;
    apply_to_check_input(&mut input, &config, explicit);
    let worktree_from_default = !worktree
        && super::drill_in::dirty_tree_default_is_worktree(
            &input,
            from_artifact.is_some(),
            committed,
        );
    let worktree = worktree || worktree_from_default;
    let Some(selector) = selector else {
        return Err(super::drill_in::missing_selector_error(
            "missing finding selector",
            &app::finding_navigation_with_worktree(&input, None, explicit.mode, worktree)
                .list_command(),
        ));
    };
    let asserted_base = if base_explicitly_provided {
        input.base.clone()
    } else {
        None
    };
    // #4319: `--diff -` reads the diff from stdin. On an attached terminal
    // that blocks until EOF with no visible sign of why, so the cli adapter
    // discloses the read before dispatching; the analysis loader itself
    // stays silent for library callers.
    // #7352: a fresh explain run re-executes the full check pipeline to
    // resolve one finding id; on a cold large repository the silent window
    // looked like a hang. The same stderr-only stage lines `ripr check`
    // projects disclose the work without touching machine stdout. The
    // `--from` artifact path runs no pipeline and wires no sink.
    // `--quiet` / `RIPR_QUIET` always silence it. `--format agent` is the
    // compact report a coding agent reads, so it takes the same machine-format
    // default as `ripr check --format agent`: silent on a non-terminal stderr
    // unless `RIPR_PROGRESS` asks for the stream. The agent loop follows the
    // `next=ripr explain ...` line check prints, which carries no `--quiet`.
    if from_artifact.is_some()
        && input.suppression_policy.is_some()
        && format == app::ExplainFormat::Agent
    {
        return Err("`ripr explain --format agent` cannot apply `--suppression-policy` to a `--from` replay, so a suppressed finding could print as open; drop `--from` or `--suppression-policy`".to_string());
    }
    let machine_format = format == app::ExplainFormat::Agent;
    let progress = (!crate::cli::progress::progress_silenced(quiet, machine_format)).then(|| {
        crate::cli::progress::CliProgressSink::for_stderr(
            crate::cli::progress::stderr_interactive(),
            crate::cli::progress::ProgressPolicy::STANDARD,
        )
    });
    let progress_sink = progress
        .as_ref()
        .map(|sink| sink as &dyn app::AnalysisProgressSink);
    let rendered = match from_artifact.as_deref() {
        Some(artifact_path) => app::explain_finding_from_artifact_with_navigation_mode(
            input,
            &selector,
            &config,
            artifact_path,
            asserted_base.as_deref(),
            explicit.mode,
            format,
        )?,
        None => {
            disclose_attached_terminal_stdin_read(input.diff_file.as_deref());
            app::explain_finding_with_config_navigation_mode_and_progress(
                input,
                &selector,
                &config,
                explicit.mode,
                worktree,
                worktree_from_default,
                app::ExplainRun {
                    format,
                    sink: progress_sink,
                },
            )?
        }
    };
    // #7352 review: producer `completed` is held until `commit_success`;
    // without this call the dropped sink projects `ripr progress: failed`
    // despite the successful render, exactly the `ripr check` contract the
    // stage lines borrow.
    if let Some(progress) = &progress {
        progress.commit_success();
    }
    println!("{rendered}");
    Ok(())
}

/// `ripr explain --format`: the human explanation or the compact agent lines
/// (#12104). `json` is deliberately not offered: `ripr context` is the JSON
/// route for one finding, and the refusal says so.
fn parse_explain_format(value: &str) -> Result<app::ExplainFormat, String> {
    match value {
        "human" | "text" => Ok(app::ExplainFormat::Human),
        "agent" => Ok(app::ExplainFormat::Agent),
        "json" => {
            let message = "`ripr explain --format json` is not offered; use `ripr context --at <finding-id>` for the JSON packet, or `--format agent` for compact lines"
                .to_string();
            // #11584: a JSON-requesting caller gets the typed refusal too.
            crate::cli::usage_refusal::note_unknown_value(
                "json",
                &message,
                Some("ripr explain --help"),
            );
            Err(message)
        }
        other => Err(crate::cli::suggest::unknown_value(
            "explain format",
            other,
            &["human", "text", "agent"],
        )),
    }
}
