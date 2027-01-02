//! Arg-parsing and dispatch for `ripr context`.
//!
//! This is the CLI adapter layer only. Context collection semantics live in
//! `crate::app`. This module owns argv parsing, output destination selection,
//! and exit mapping for the context command family.

use crate::app::{self, CheckInput, OutputFormat};
use crate::cli::help;
use crate::cli::parse::{
    base_with_diff_conflict_error, disclose_attached_terminal_stdin_read, expect_value, parse_mode,
    reconcile_root,
};
use crate::config::{CheckInputExplicit, apply_to_check_input, load_for_root};
use std::path::PathBuf;

pub(in crate::cli) fn context(args: &[String]) -> Result<(), String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "context",
        &[
            "--base",
            "--diff",
            "--from",
            "--perl-facts",
            "--suppression-policy",
        ],
        &[
            "--root",
            "--mode",
            "--path",
            "--exclude",
            "--max-related-tests",
            "--format",
            "--at",
            "--finding",
        ],
    )?;
    let mut input = CheckInput {
        format: OutputFormat::Json,
        ..CheckInput::default()
    };
    let mut explicit = CheckInputExplicit::default();
    let mut selector: Option<String> = None;
    let mut max_tests = crate::config::DEFAULT_CONTEXT_RELATED_TESTS;
    let mut explicit_max_tests = false;
    let mut quiet = false;
    let mut selected_format = None;
    // RIPR-SPEC-0140: `--from` loads a previously written check artifact
    // instead of re-running the pipeline. Scope flags passed alongside it
    // are assertions verified against the recording, not overrides.
    // `--mode` and `--no-unchanged-tests` feed the identity recomputation:
    // an artifact recorded with non-default values is only consumable when
    // the same values resolve here (flag or config).
    let mut from_artifact: Option<PathBuf> = None;
    let mut base_explicitly_provided = false;
    // `--worktree` matches `ripr check --worktree` (see `explain`).
    let mut worktree = false;
    let mut committed = false;
    let mut root_explicitly_provided = false;
    // #9340: same `--path`/`--exclude` narrowing `ripr check` binds, so a
    // pasted drill-in from a scoped oversized-diff run re-analyzes the same
    // files instead of tripping `diff_scope_oversized`.
    let mut scope_include: Vec<String> = Vec::new();
    let mut scope_exclude: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = expect_value(args, i, "--root")?;
                let reconciled =
                    reconcile_root(&input.root, root_explicitly_provided, value, "context")?;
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
            "--worktree" => worktree = true,
            "--committed" => committed = true,
            "--path" => {
                i += 1;
                scope_include.push(expect_value(args, i, "--path")?.to_string());
            }
            "--exclude" => {
                i += 1;
                scope_exclude.push(expect_value(args, i, "--exclude")?.to_string());
            }
            "--at" | "--finding" => {
                super::take_flagged_finding_selector("context", args, &mut i, &mut selector)?;
            }
            "--max-related-tests" => {
                i += 1;
                // #4318 review: a cap is a render knob, and zero is valid —
                // the packet renders zero related tests, matching the config
                // surface. Only the count-style flags are positive-only.
                max_tests = crate::cli::commands_numeric::parse_non_negative_usize(
                    expect_value(args, i, "--max-related-tests")?,
                    "--max-related-tests",
                )?;
                explicit_max_tests = true;
            }
            "--json" => select_context_format(&mut selected_format, OutputFormat::Json)?,
            "--format" => {
                i += 1;
                let format = match expect_value(args, i, "--format")? {
                    "json" => OutputFormat::Json,
                    "json-compact" => OutputFormat::JsonCompact,
                    _ => return Err("context --format accepts json or json-compact".to_string()),
                };
                select_context_format(&mut selected_format, format)?;
            }
            // #8739: same meaning as `ripr check --quiet`: stderr progress only.
            "--quiet" => quiet = true,
            "--help" | "-h" => {
                help::print_context_help();
                return Ok(());
            }
            // #8745: a non-dash token is the explain-habit paste, not an
            // unknown flag. Keep the grammar flag-only (`--at`/`--finding`);
            // name the retry instead of accepting a positional selector.
            other if !other.starts_with('-') => {
                return Err(positional_selector_hint(other));
            }
            other => return Err(crate::cli::suggest::unknown_argument("context", other)),
        }
        i += 1;
    }
    let format = selected_format.unwrap_or(OutputFormat::Json);
    super::bind_diff_scope_flags(&mut input, scope_include, scope_exclude)?;
    // #4319: same parse-time `--base`+`--diff` conflict as `explain`. Only
    // the fresh path conflicts: beside `--from`, both flags are assertions
    // verified against the recording (RIPR-SPEC-0140), so that verification
    // path is intentionally left alone.
    if from_artifact.is_none() && base_explicitly_provided && input.diff_file.is_some() {
        return Err(base_with_diff_conflict_error("context"));
    }
    super::drill_in_scope_conflict(
        "context",
        worktree,
        committed,
        input.diff_file.is_some(),
        from_artifact.is_some(),
    )?;
    if selector.is_none() && !worktree && !committed {
        return Err(missing_context_selector(
            "missing --at or --finding selector",
            "ripr check --json",
        ));
    }
    // #7331 review: `--from` + `--diff -` is an argv usage conflict, not an
    // artifact defect — the stdin sentinel can never verify a recorded
    // diff-file identity (RIPR-SPEC-0140) — so the CLI keeps it prose-only
    // (empty stdout, exit 2) like the gates above, before any refusal
    // envelope can reach stdout. The app layer keeps the identical check
    // for library callers.
    if from_artifact.is_some() && input.diff_file.as_deref() == Some(std::path::Path::new("-")) {
        return Err(app::check_artifact::from_stdin_sentinel_scope_conflict());
    }
    // #7331 review: implicit `--worktree` root discovery runs below argv
    // parsing and can fail on the Git probe; `context` is JSON-only, so the
    // failure writes the shared refusal envelope (with a root-unusable
    // identity) instead of leaving stdout empty.
    //
    // #8902: the implicit root is the one `ripr check` uses (this subsumes the
    // `--worktree` resolution); `--root .` opts out. A member-relative
    // `file:line` selector binds to the invocation directory like `explain`.
    // `--diff` and `--from` are read as typed from the invocation directory,
    // which is already the file the operator named.
    let prefix = match super::check::resolve_implicit_command_root(
        &mut input.root,
        root_explicitly_provided,
    ) {
        Ok(prefix) => prefix,
        Err(err) => {
            return Err(
                crate::cli::commands_context::refuse_json_envelope_with_format(
                    crate::output::json::CONTEXT_PACKET_VERSION_CONTRACT,
                    "diff",
                    Some(input.mode.as_str()),
                    &input.root,
                    input.base.as_deref(),
                    crate::core_error::CoreError::repository_root_unusable(err),
                    format,
                ),
            );
        }
    };
    // #3920: a missing or non-directory `--root` is the shared root refusal
    // (`repository_root_unusable`), as for `check`, `diff`, `rerun` and the
    // agent commands, not an `analysis_failed` from the later config load.
    // The directory-only gate: it adds no output-containment refusal.
    if let Err(err) = crate::cli::commands_context::ensure_command_root_dir(&input.root, "context")
    {
        return Err(
            crate::cli::commands_context::refuse_json_envelope_with_format(
                crate::output::json::CONTEXT_PACKET_VERSION_CONTRACT,
                "diff",
                Some(input.mode.as_str()),
                &input.root,
                input.base.as_deref(),
                crate::core_error::CoreError::repository_root_unusable(err),
                format,
            ),
        );
    }
    let replay = from_artifact.is_some() || input.diff_file.is_some();
    // A binding failure (for example a shadowed member selector) is a
    // post-argv-parse failure like the root and config refusals, so it writes
    // the shared refusal envelope before the prose error reaches stderr.
    let selector = selector
        .map(|item| {
            super::bind_member_drill_in_selector(prefix.as_deref(), &input.root, item, replay)
        })
        .transpose()
        .map_err(|err| {
            crate::cli::commands_context::refuse_json_envelope_with_format(
                crate::output::json::CONTEXT_PACKET_VERSION_CONTRACT,
                "diff",
                Some(input.mode.as_str()),
                &input.root,
                input.base.as_deref(),
                err,
                format,
            )
        })?;
    // #7331: `context` produces JSON only, so every post-argv-parse failure
    // below writes the shared refusal envelope (keyed with the context
    // packet's own version) to stdout before the prose error reaches
    // stderr. The usage gates above (selector requirement, flag conflicts)
    // stay prose-only, exactly like `check`. The refusal context owns its
    // snapshot so `input` can move into the pipeline call afterwards.
    let parsed_context = (input.root.clone(), input.base.clone(), input.mode.as_str());
    let config = load_for_root(&input.root).map_err(|err| {
        crate::cli::commands_context::refuse_json_envelope_with_format(
            crate::output::json::CONTEXT_PACKET_VERSION_CONTRACT,
            "diff",
            Some(parsed_context.2),
            &parsed_context.0,
            parsed_context.1.as_deref(),
            crate::cli::commands_context::config_load_refusal(&parsed_context.0, err),
            format,
        )
    })?;
    apply_to_check_input(&mut input, &config, explicit);
    let worktree_from_default = !worktree
        && super::dirty_tree_default_is_worktree(&input, from_artifact.is_some(), committed);
    let worktree = worktree || worktree_from_default;
    // Capture the effective mode after config merging: a configured
    // `[analysis] mode` replaces the default, and later refusals must name
    // the mode analysis actually ran with, not the pre-merge default
    // (#7331 review).
    let envelope_context = (input.root.clone(), input.base.clone(), input.mode.as_str());
    // #15260: the listing commands a selector miss can name, composed from
    // the typed run (root, base, both scopes; the artifact route's own
    // spelling), never from the selector, so `error.next` can carry the one
    // the owner's prose leads with. A dirty-default worktree miss leads with
    // the committed listing (#9015), so the scope this run used is not
    // assumed.
    let miss_list_commands = if from_artifact.is_some() {
        vec!["ripr check --json".to_string()]
    } else {
        vec![
            app::finding_navigation_with_worktree(&input, None, explicit.mode, worktree)
                .list_command(),
            app::finding_navigation_with_worktree(&input, None, explicit.mode, !worktree)
                .list_command(),
        ]
    };
    let refuse = |error: crate::core_error::CoreError, selector: &str| -> String {
        // A selector miss is usage-class, not an operational refusal: it
        // bypasses the operational envelope (#7331 review) and keeps exit 2
        // with guidance and the retry listing on stderr. Under an explicit
        // `--json` the boundary also writes a standalone `cli_refusal`
        // document naming the selector (#11584); the note is typed here.
        if error.is_selector_miss() {
            let message = error.to_string();
            // Only a miss whose own prose names the listing carries it as
            // `next` (a seam-id miss points at `repair` instead).
            let list_next = miss_list_commands
                .iter()
                .filter_map(|command| {
                    message
                        .find(&format!("`{command}`"))
                        .map(|at| (at, command.as_str()))
                })
                .min_by_key(|(at, _)| *at)
                .map(|(_, command)| command);
            crate::cli::usage_refusal::note_selector_miss(selector, &message, list_next);
            return message;
        }
        crate::cli::commands_context::refuse_json_envelope_with_format(
            crate::output::json::CONTEXT_PACKET_VERSION_CONTRACT,
            "diff",
            Some(envelope_context.2),
            &envelope_context.0,
            envelope_context.1.as_deref(),
            error,
            format,
        )
    };
    let Some(selector) = selector else {
        return Err(missing_context_selector(
            "missing --at or --finding selector",
            &app::finding_navigation_with_worktree(&input, None, explicit.mode, worktree)
                .list_command(),
        ));
    };
    if !explicit_max_tests {
        max_tests = config.reports().max_related_tests();
    }
    let asserted_base = if base_explicitly_provided {
        input.base.clone()
    } else {
        None
    };
    // #4319: `--diff -` reads the diff from stdin. On an attached terminal
    // that blocks until EOF with no visible sign of why, so the cli adapter
    // discloses the read before dispatching; the analysis loader itself
    // stays silent for library callers.
    // #7352: a fresh context run re-executes the full check pipeline; on a
    // cold large repository the silent window looked like a hang. The same
    // stderr-only stage lines `ripr check` projects (throttled heartbeats
    // included) disclose the work without touching machine stdout. The
    // `--from` artifact path runs no pipeline and wires no sink.
    let progress = (!crate::cli::progress::progress_silenced(quiet, true)).then(|| {
        crate::cli::progress::CliProgressSink::for_stderr(
            crate::cli::progress::stderr_interactive(),
            crate::cli::progress::ProgressPolicy::STANDARD,
        )
    });
    let progress_sink = progress
        .as_ref()
        .map(|sink| sink as &dyn app::AnalysisProgressSink);
    let rendered = match from_artifact.as_deref() {
        Some(artifact_path) => app::collect_context_from_artifact(
            input,
            &selector,
            max_tests,
            &config,
            artifact_path,
            asserted_base.as_deref(),
            explicit.mode,
        )
        .map_err(|error| refuse(error, &selector))?,
        None => {
            disclose_attached_terminal_stdin_read(input.diff_file.as_deref());
            app::collect_context_with_config_worktree_and_progress(
                input,
                &selector,
                max_tests,
                &config,
                worktree,
                worktree_from_default,
                explicit.mode,
                progress_sink,
            )
            .map_err(|error| {
                // #9244 item 9: a selector miss is user-fixable usage, not an
                // internal failure, so the held-success sink must not project
                // `ripr progress: failed` beside the real error.
                if error.is_selector_miss()
                    && let Some(sink) = &progress
                {
                    app::AnalysisProgressSink::user_fixable_failure(sink);
                }
                refuse(error, &selector)
            })?
        }
    };
    // #7352 review: commit the held `completed` terminal before the sink
    // drops, or the drop projects `ripr progress: failed` on success; the
    // artifact path wired no sink and has nothing to commit.
    if let Some(progress) = &progress {
        progress.commit_success();
    }
    // #9244: a newcomer who runs `ripr context` at a prompt otherwise sees a
    // bare JSON blob. Frame it on stderr only, and only when stdout is an
    // attached terminal, so piped, redirected and captured stdout stay
    // byte-identical machine JSON.
    if let Some(note) =
        terminal_stdout_note(std::io::IsTerminal::is_terminal(&std::io::stdout()), quiet)
    {
        eprintln!("{note}");
    }
    if format == OutputFormat::JsonCompact {
        print!("{}", crate::output::compact_json::finish(rendered, &format));
    } else {
        println!("{rendered}");
    }
    Ok(())
}

fn select_context_format(
    selection: &mut Option<OutputFormat>,
    chosen: OutputFormat,
) -> Result<(), String> {
    if selection.is_some_and(|previous| previous != chosen) {
        return Err("context output options select different formats; pass one".to_string());
    }
    *selection = Some(chosen);
    Ok(())
}

/// One-line stderr framing printed above the packet when it is about to land
/// on an interactive terminal (#9244). The packet is JSON for a coding agent
/// or script; the note says so and names the way to keep it. Pure so both
/// arms can be pinned without a tty.
pub(crate) const TERMINAL_STDOUT_NOTE: &str = "ripr: the JSON below is a context packet for a coding agent or script, not a report to read; save it with `ripr context --at <finding> > context.json` or pipe it to your agent, and run `ripr explain <finding>` for a human reading";

pub(crate) fn terminal_stdout_note(stdout_is_terminal: bool, quiet: bool) -> Option<&'static str> {
    (stdout_is_terminal && !quiet).then_some(TERMINAL_STDOUT_NOTE)
}

fn positional_selector_hint(arg: &str) -> String {
    let message = format!(
        "unknown context argument {arg:?}: `ripr context` takes the finding selector via `--at` (or `--finding`); try `ripr context --at {arg}`. Run `ripr context --help`."
    );
    // #11584: a stray positional is the `unknown_argument` class. `next` is
    // the fixed help route, never the `--at {arg}` retry, which would lift
    // caller-controlled text into a command.
    crate::cli::usage_refusal::note_unknown_argument(
        arg,
        &message,
        &crate::cli::suggest::help_pointer("context"),
    );
    message
}

/// #14877: `context` names its selector with `--at` (or `--finding`), so a
/// missing selector is the required flag left out. `explain` shares the
/// wording but takes a positional selector, so the typing lives here.
fn missing_context_selector(what: &str, listing: &str) -> String {
    let message = super::missing_selector_error(what, listing);
    crate::cli::usage_refusal::missing_required("--at", &message)
}

#[cfg(test)]
#[path = "context_tests.rs"]
mod tests;
