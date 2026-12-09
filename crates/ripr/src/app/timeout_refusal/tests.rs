#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;
use crate::analysis::PublishedInputFacts;
use crate::app::{Mode, OutputFormat};

fn input(root: &str, base: Option<&str>, diff_file: Option<&str>) -> CheckInput {
    CheckInput {
        root: PathBuf::from(root),
        base: base.map(str::to_string),
        diff_file: diff_file.map(PathBuf::from),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    }
}

fn requested(source: InputSource) -> RequestedSourceContext {
    RequestedSourceContext {
        source,
        worktree_explicit: false,
        committed_explicit: false,
        candidate_tree: None,
        candidate_base: None,
    }
}

/// A projection with no explicit format, output directory or facts.
fn bare(
    input: &CheckInput,
    requested: RequestedSourceContext,
    budget: Duration,
    json_output: bool,
) -> TimeoutRefusalProjection {
    build(input, requested, budget, json_output, None, None, None)
}

fn published_full() -> PublishedInputFacts {
    PublishedInputFacts {
        source: Some(InputSource::Committed),
        effective_base: Some("origin/main".to_string()),
        resolved_base_commit: Some("abc123".to_string()),
        merge_base_origin: None,
        scoped_changed_file_count: Some(6),
        out_of_scope_file_count: Some(2),
    }
}

/// Facts that arrived before the deadline stamp: nothing masked, and
/// both producing stages completed.
fn captured(facts: PublishedInputFacts) -> CapturedInputFacts {
    CapturedInputFacts {
        facts,
        post_deadline: PublishedInputFacts::default(),
        loader_published: true,
        intake_published: true,
    }
}

/// Facts a producer published at or after the deadline stamp (a worker
/// finishing inside the cancel grace): every field masked post-deadline,
/// and no stage reads as a before-deadline completion.
fn captured_post_deadline(facts: PublishedInputFacts) -> CapturedInputFacts {
    CapturedInputFacts {
        post_deadline: facts.clone(),
        facts,
        loader_published: false,
        intake_published: false,
    }
}

/// Only the load stage completed before the deadline; the intake was
/// interrupted (#10796 review).
fn captured_loader_only() -> CapturedInputFacts {
    CapturedInputFacts {
        facts: PublishedInputFacts {
            source: Some(InputSource::Committed),
            effective_base: Some("origin/main".to_string()),
            resolved_base_commit: Some("abc123".to_string()),
            merge_base_origin: None,
            ..PublishedInputFacts::default()
        },
        post_deadline: PublishedInputFacts::default(),
        loader_published: true,
        intake_published: false,
    }
}

#[test]
fn late_timeout_marks_published_facts_available() {
    let projection = build(
        &input("repo", Some("origin/main"), None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        true,
        None,
        None,
        Some(captured(published_full())),
    );
    let value = projection.input_context_value();
    assert_eq!(
        value["resolved"]["effective_base"],
        json!({"available": true, "value": "origin/main"})
    );
    assert_eq!(
        value["resolved"]["base_commit"],
        json!({"available": true, "value": "abc123"})
    );
    // A committed-history diff never computes a merge base: explicit
    // unavailability, not a missing key.
    assert_eq!(
        value["resolved"]["merge_base"],
        json!({"available": false, "reason": "not_computed_for_source"})
    );
    assert_eq!(
        value["resolved"]["scoped_changed_files"],
        json!({"available": true, "value": 6, "producer": "scoped-diff-intake"})
    );
    assert_eq!(value["recovery"]["budget_seconds"], json!(120));
    assert_eq!(
        value["recovery"]["command"],
        json!("ripr check --root repo --base origin/main --mode draft --json --timeout 120")
    );
}

#[test]
fn early_timeout_marks_every_fact_unpublished() {
    let projection = bare(
        &input("repo", Some("origin/main"), None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        true,
    );
    let value = projection.input_context_value();
    for pointer in [
        "/resolved/effective_base",
        "/resolved/base_commit",
        "/resolved/merge_base",
        "/resolved/scoped_changed_files",
        "/resolved/out_of_scope_files",
    ] {
        assert_eq!(
            value
                .pointer(pointer)
                .and_then(|fact| fact.get("available")),
            Some(&Value::Bool(false)),
            "{pointer} must be unavailable: {value}"
        );
        assert_eq!(
            value.pointer(pointer).and_then(|fact| fact.get("reason")),
            Some(&Value::String("not_published_before_deadline".to_string())),
            "{pointer} must name the deadline reason: {value}"
        );
    }
}

#[test]
fn requested_echo_distinguishes_source_from_analysis_mode() {
    let projection = bare(
        &input("repo", Some("origin/main"), None),
        requested(InputSource::WorkingTree),
        Duration::from_secs(30),
        false,
    );
    let value = projection.input_context_value();
    assert_eq!(value["requested"]["source"], json!("working-tree"));
    assert_eq!(value["requested"]["analysis_mode"], json!("draft"));
    assert_eq!(value["requested"]["base"], json!("origin/main"));
}

#[test]
fn quoted_roots_and_refs_stay_shell_safe() {
    let projection = bare(
        &input("my repo", Some("feature/it''s"), None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        true,
    );
    let command = projection.recovery_command();
    // The host's quoting form is owned and pinned by
    // `loop_commands::shell_arg_for`; here we pin that the recovery
    // command routes the values through it (the #4378 human_path_text
    // pattern).
    let windows = cfg!(windows);
    let root = crate::agent::loop_commands::shell_arg_for("my repo", windows);
    let base = crate::agent::loop_commands::shell_arg_for("feature/it''s", windows);
    assert!(
        command.contains(&format!("--root {root}")),
        "root with a space must be quoted: {command}"
    );
    assert!(
        command.contains(&format!("--base {base}")),
        "base with a quote must be escaped: {command}"
    );
    assert!(command.ends_with("--timeout 120"), "bounded: {command}");
}

#[test]
fn supplied_diff_retry_repeats_the_diff_and_never_broadens() {
    let projection = build(
        &input("repo", None, Some("change.diff")),
        requested(InputSource::SuppliedDiff),
        Duration::from_secs(45),
        false,
        None,
        None,
        // The loader published only the source label for the supplied
        // diff: its producer never computes base facts.
        Some(captured(PublishedInputFacts {
            source: Some(InputSource::SuppliedDiff),
            ..PublishedInputFacts::default()
        })),
    );
    let command = projection.recovery_command();
    assert!(
        command.contains("--diff change.diff"),
        "supplied diff must be preserved: {command}"
    );
    assert!(
        !command.contains("--base"),
        "base is ignored for a supplied diff and must not appear: {command}"
    );
    let value = projection.input_context_value();
    assert_eq!(value["recovery"]["rereads"], json!(["diff-file-bytes"]));
    assert_eq!(
        value["resolved"]["effective_base"],
        json!({
            "available": false,
            "reason": "not_computed_for_source",
        })
    );
}

#[test]
fn explicit_source_flags_and_scope_are_preserved() -> Result<(), String> {
    let mut check_input = input("repo", Some("main"), None);
    check_input.scope = crate::analysis::DiffScopeFilter::new(
        vec!["crates/api".to_string()],
        vec!["crates/api/tests".to_string()],
    )
    .map_err(|err| format!("scope patterns are valid: {err}"))?;
    let mut requested_context = requested(InputSource::Committed);
    requested_context.committed_explicit = true;
    let projection = bare(
        &check_input,
        requested_context,
        Duration::from_secs(10),
        false,
    );
    let command = projection.recovery_command();
    assert!(
        command.contains("--committed"),
        "explicit --committed must be preserved: {command}"
    );
    assert!(
        command.contains("--path crates/api"),
        "include scope must be preserved: {command}"
    );
    assert!(
        command.contains("--exclude crates/api/tests"),
        "exclude scope must be preserved: {command}"
    );
    Ok(())
}

#[test]
fn auto_selected_worktree_states_rereads_instead_of_fake_flags() {
    // A working-tree source selected by default (no --worktree flag) keeps
    // no fabricated flag and names the live-byte re-read.
    let projection = bare(
        &input("repo", None, None),
        requested(InputSource::WorkingTree),
        Duration::from_mins(1),
        false,
    );
    let command = projection.recovery_command();
    assert!(
        !command.contains("--worktree"),
        "auto selection must not fabricate --worktree: {command}"
    );
    assert!(
        !command.contains("--committed"),
        "auto selection must not fabricate --committed: {command}"
    );
    let value = projection.input_context_value();
    assert_eq!(
        value["recovery"]["rereads"],
        json!(["worktree-bytes", "default-base-resolution"])
    );
}

#[test]
fn human_text_covers_late_and_early_timeouts() {
    let late = build(
        &input("repo", Some("origin/main"), None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        false,
        None,
        None,
        Some(captured(published_full())),
    );
    let text = late.human_recovery_text();
    assert!(text.contains("source=committed"), "{text}");
    assert!(text.contains("effective base origin/main"), "{text}");
    assert!(
        text.contains("scoped changed files 6 (2 out of scope)"),
        "{text}"
    );
    assert!(text.contains("bounded retry: ripr check"), "{text}");
    assert!(text.contains("not pinned"), "{text}");

    let early = bare(
        &input("repo", Some("origin/main"), None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        false,
    );
    let text = early.human_recovery_text();
    assert!(
        text.contains("none (no input producer had published"),
        "{text}"
    );
}

#[test]
fn stash_take_and_clear_are_scoped_to_one_projection() {
    clear_stashed();
    assert!(take_stashed().is_none());
    stash(bare(
        &input("repo", None, None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        false,
    ));
    assert!(take_stashed().is_some(), "first take consumes the stash");
    assert!(
        take_stashed().is_none(),
        "a second take must find nothing (no leak into a later refusal)"
    );
}

#[test]
fn post_deadline_facts_read_unavailable_and_are_named_in_human_text() {
    // #10796 review (MINOR 1): a producer finishing inside the cancel
    // grace publishes after the deadline; the projection must render the
    // fact as published_after_deadline, never available:true.
    let projection = build(
        &input("repo", Some("origin/main"), None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        true,
        None,
        None,
        Some(captured_post_deadline(published_full())),
    );
    let value = projection.input_context_value();
    for pointer in [
        "/resolved/effective_base",
        "/resolved/base_commit",
        "/resolved/scoped_changed_files",
        "/resolved/out_of_scope_files",
    ] {
        assert_eq!(
            value.pointer(pointer).and_then(|fact| fact.get("reason")),
            Some(&Value::String("published_after_deadline".to_string())),
            "{pointer} must name the grace-window reason: {value}"
        );
    }
    let text = projection.human_recovery_text();
    assert!(
        text.contains("published after the deadline (not retained)"),
        "{text}"
    );
    assert!(
        !text.contains("resolved before the deadline: effective base"),
        "a post-deadline fact must not be listed as resolved: {text}"
    );
}

#[test]
fn explicit_format_is_preserved_and_occupied_output_dir_is_disclosed() {
    // #10796 review (MINOR 2): the bounded retry must repeat the explicit
    // output choices argv made — here a non-JSON --format, shell-quoted
    // like every other preserved value. The explicit --output-dir is
    // NEVER repeated: the refused set occupies that directory and custody
    // rejects an existing destination, so the note names it instead.
    let projection = build(
        &input("repo", None, Some("change.diff")),
        requested(InputSource::SuppliedDiff),
        Duration::from_secs(45),
        false,
        Some("sarif".to_string()),
        Some(PathBuf::from("out dir")),
        None,
    );
    let command = projection.recovery_command();
    assert!(
        command.contains("--format sarif"),
        "explicit non-JSON format must be preserved: {command}"
    );
    assert!(
        !command.contains("--output-dir"),
        "the retry must not reuse the occupied output destination: {command}"
    );
    assert!(
        !command.contains("--json"),
        "--json must not appear when the user chose --format sarif: {command}"
    );
    let note = retry_note(&projection);
    assert!(
        note.contains("occupies out dir"),
        "the note must name the occupied destination: {note}"
    );
    assert!(
        note.contains("name a new --output-dir"),
        "the note must name the honest continuation: {note}"
    );
}

#[test]
fn stdin_diff_gets_no_literal_retry_command() {
    // #10796 review: a `--diff -` refusal must not emit a command that
    // waits for new stdin or analyzes different bytes. The consumed
    // bytes cannot be replayed, so the recovery names the honest
    // continuation instead of a bounded literal retry.
    let projection = bare(
        &input("repo", None, Some("-")),
        requested(InputSource::SuppliedDiff),
        Duration::from_secs(45),
        false,
    );
    let value = projection.input_context_value();
    assert_eq!(
        value["recovery"]["kind"],
        json!("save_stdin_diff_to_named_file")
    );
    assert!(
        value["recovery"]["command"].is_null(),
        "no literal command for a stdin diff: {value}"
    );
    assert_eq!(
        value["recovery"]["rereads"],
        json!(["none (stdin bytes are consumed and not retained)"])
    );
    let text = projection.human_recovery_text();
    assert!(
        text.contains("bounded retry: unavailable — stdin diff bytes are consumed"),
        "{text}"
    );
    assert!(text.contains("save the diff to a named file"), "{text}");
    // A named diff file keeps the executable retry.
    let named = bare(
        &input("repo", None, Some("change.diff")),
        requested(InputSource::SuppliedDiff),
        Duration::from_secs(45),
        false,
    );
    let value = named.input_context_value();
    assert_eq!(value["recovery"]["kind"], json!("retry_with_larger_budget"));
    assert!(
        value["recovery"]["command"]
            .as_str()
            .is_some_and(|command| command.contains("--diff change.diff")),
        "{value}"
    );
}

#[test]
fn retry_preserves_explicit_draft_over_configured_deep() -> Result<(), String> {
    let config = crate::config::parse_config_diagnostic("[analysis]\nmode = \"deep\"\n")
        .map_err(|error| error.message.clone())?;
    for (explicit, expected_mode, expected_flag) in [
        (true, Mode::Draft, "--mode draft"),
        (false, Mode::Deep, "--mode deep"),
    ] {
        let mut input = input("repo", None, None);
        crate::config::apply_to_check_input(
            &mut input,
            &config,
            crate::config::CheckInputExplicit {
                mode: explicit,
                ..Default::default()
            },
        );
        assert_eq!(input.mode, expected_mode);
        let command = bare(
            &input,
            requested(InputSource::Committed),
            Duration::from_secs(45),
            false,
        )
        .recovery_command();
        assert!(
            command.contains(expected_flag),
            "effective mode must survive: {command}"
        );
    }
    Ok(())
}

#[test]
fn retry_repeats_analysis_settings_that_change_the_finding_set() {
    // #10796 review: a timed-out `--mode deep --no-unchanged-tests`
    // (plus explicit facts/suppression paths) must not be "retried" as a
    // materially different analysis. The effective settings ride the
    // retry; the default profile is explicit too so config cannot change it.
    let mut deep = input("repo", None, Some("change.diff"));
    deep.mode = Mode::Deep;
    deep.include_unchanged_tests = false;
    deep.perl_facts_path = Some(PathBuf::from("facts packet"));
    deep.suppression_policy = Some(PathBuf::from("policy file"));
    let projection = bare(
        &deep,
        requested(InputSource::SuppliedDiff),
        Duration::from_secs(45),
        false,
    );
    let command = projection.recovery_command();
    let windows = cfg!(windows);
    assert!(
        command.contains("--mode deep"),
        "the effective mode must ride the retry: {command}"
    );
    assert!(
        command.contains("--no-unchanged-tests"),
        "excluded unchanged tests must ride the retry: {command}"
    );
    assert!(
        command.contains(&format!(
            "--perl-facts {}",
            crate::agent::loop_commands::shell_arg_for("facts packet", windows)
        )),
        "the facts packet must ride the retry: {command}"
    );
    assert!(
        command.contains(&format!(
            "--suppression-policy {}",
            crate::agent::loop_commands::shell_arg_for("policy file", windows)
        )),
        "the suppression policy must ride the retry: {command}"
    );
    // Default-profile controls: only the effective mode is added.
    let draft = bare(
        &input("repo", None, None),
        requested(InputSource::Committed),
        Duration::from_secs(45),
        false,
    );
    let command = draft.recovery_command();
    assert!(
        command.contains("--mode draft"),
        "default mode must be preserved: {command}"
    );
    assert!(
        !command.contains("--no-unchanged-tests"),
        "default test recall adds no flag: {command}"
    );
    assert!(
        !command.contains("--perl-facts") && !command.contains("--suppression-policy"),
        "absent paths add no flags: {command}"
    );
}

#[test]
fn percent_root_retry_names_the_raw_path() {
    // #10796 review: `display_path` is the check-JSON spelling and
    // escapes `%` (`repo%41` renders `repo%2541`); a retry command built
    // from it would name a different directory. The command uses the raw
    // path; the JSON echo keeps the display spelling.
    let projection = bare(
        &input("repo%41", Some("origin/main"), None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        true,
    );
    let command = projection.recovery_command();
    let raw = crate::agent::loop_commands::shell_arg("repo%41");
    assert!(
        command.contains(&format!("--root {raw}")),
        "the retry must carry the raw root (shell-quoted as the host requires): {command}"
    );
    assert!(
        !command.contains("repo%2541"),
        "the display spelling must not enter the command: {command}"
    );
    let value = projection.input_context_value();
    assert_eq!(
        value["requested"]["root"],
        json!("repo%2541"),
        "the JSON echo keeps the check-JSON spelling: {value}"
    );
}

#[test]
fn interrupted_intake_keeps_the_deadline_reason_in_json() {
    // #10796 review: with only the load stage completed, an absent count
    // must read `not_published_before_deadline` — never the false
    // `not_computed_for_source` the loader's completion used to imply.
    let projection = build(
        &input("repo", Some("origin/main"), None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        true,
        None,
        None,
        Some(captured_loader_only()),
    );
    let value = projection.input_context_value();
    assert_eq!(
        value["resolved"]["effective_base"],
        json!({"available": true, "value": "origin/main"})
    );
    assert_eq!(
        value["resolved"]["scoped_changed_files"],
        json!({"available": false, "reason": "not_published_before_deadline"}),
        "an interrupted intake must keep the deadline reason: {value}"
    );
    assert_eq!(
        value["resolved"]["out_of_scope_files"],
        json!({"available": false, "reason": "not_published_before_deadline"}),
        "{value}"
    );
}

#[test]
fn auto_selected_format_and_output_stay_absent() {
    // No explicit --format/--output-dir: the retry keeps the --json
    // spelling (or the default human renderer) and adds no output dir —
    // nothing the user did not ask for.
    let json_run = bare(
        &input("repo", None, None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        true,
    );
    let command = json_run.recovery_command();
    assert!(command.contains("--json"), "{command}");
    assert!(!command.contains("--format"), "{command}");
    assert!(!command.contains("--output-dir"), "{command}");
    let human_run = bare(
        &input("repo", None, None),
        requested(InputSource::Committed),
        Duration::from_mins(1),
        false,
    );
    let command = human_run.recovery_command();
    assert!(!command.contains("--json"), "{command}");
    assert!(!command.contains("--format"), "{command}");
}

#[test]
fn committed_and_worktree_rereads_name_every_live_ref() {
    // #10796 review (NIT 3): a committed diff is the <base>...HEAD range,
    // so both endpoint refs are live; a working-tree retry re-resolves
    // the merge base, which reads the base ref and HEAD as well.
    for (base, source, expected) in [
        (
            Some("origin/main"),
            InputSource::Committed,
            json!(["base-ref", "head-ref"]),
        ),
        (
            None,
            InputSource::Committed,
            json!(["base-ref", "head-ref", "default-base-resolution"]),
        ),
        (
            Some("origin/main"),
            InputSource::WorkingTree,
            json!(["worktree-bytes", "base-ref", "head-ref"]),
        ),
    ] {
        let projection = bare(
            &input("repo", base, None),
            requested(source),
            Duration::from_mins(1),
            false,
        );
        assert_eq!(
            projection.input_context_value()["recovery"]["rereads"],
            expected
        );
    }
}
