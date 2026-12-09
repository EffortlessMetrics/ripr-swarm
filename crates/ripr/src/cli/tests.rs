#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
/// The manifest binding is read from the retained before snapshot, so a
/// ref that moved after the snapshot was produced cannot split the two.
#[test]
fn gap_binding_takes_the_snapshot_base_not_a_fresh_resolution() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-gap-binding-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let snapshot = dir.join("before.check-findings.json");
    let commit_a = "a".repeat(40);
    std::fs::write(
        &snapshot,
        serde_json::json!({"artifact": {"analysis": {"base_revision": commit_a}}}).to_string(),
    )
    .map_err(|error| error.to_string())?;
    let binding = super::gap_binding_from_snapshot("main", &snapshot);
    let short = dir.join("short.json");
    std::fs::write(
        &short,
        serde_json::json!({"artifact": {"analysis": {"base_revision": "main"}}}).to_string(),
    )
    .map_err(|error| error.to_string())?;
    let refused = super::gap_binding_from_snapshot("main", &short);
    let _ = std::fs::remove_dir_all(&dir);
    let binding = binding?;
    if binding.base != "main" || binding.base_commit.as_deref() != Some(commit_a.as_str()) {
        return Err(format!(
            "binding did not take the snapshot base: {binding:?}"
        ));
    }
    if refused.is_ok() {
        return Err("a non-commit snapshot base was accepted".to_string());
    }
    Ok(())
}

use super::*;

#[test]
fn command_error_display_escapes_control_text_but_message_stays_raw() {
    let err = CommandError::Failure("bad value \u{1b}[2J\u{202e}x".to_string());
    assert_eq!(err.to_string(), "bad value \\u{1b}[2J\\u{202e}x");
    assert_eq!(err.message(), "bad value \u{1b}[2J\u{202e}x");
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

fn test_root(label: &str) -> Result<std::path::PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("test clock failed: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-before-lock-{label}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("create {} failed: {error}", root.display()))?;
    Ok(root)
}

#[test]
fn gap_artifact_backup_restores_prior_bytes_and_removes_only_new_files() -> Result<(), String> {
    let root = test_root("gap-backup")?;
    let result = (|| -> Result<(), String> {
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow).map_err(|e| e.to_string())?;
        let snapshot = workflow.join("before.check-findings.json");
        let packet = workflow.join("gap-repair-packet.json");
        let baseline = workflow.join("attempt-baseline.json");
        std::fs::write(&snapshot, b"sentinel-snapshot").map_err(|e| e.to_string())?;
        std::fs::write(&baseline, b"sentinel-baseline").map_err(|e| e.to_string())?;
        let backup = GapWorkflowArtifactBackup::capture(&root);
        // A failed start overwrote one prior file and created the other.
        std::fs::write(&snapshot, b"overwritten").map_err(|e| e.to_string())?;
        std::fs::write(&packet, b"new").map_err(|e| e.to_string())?;
        backup.restore()?;
        if std::fs::read(&snapshot).map_err(|e| e.to_string())? != b"sentinel-snapshot"
            || std::fs::read(&baseline).map_err(|e| e.to_string())? != b"sentinel-baseline"
        {
            return Err("prior artifact bytes were not preserved".to_string());
        }
        if packet.exists() {
            return Err("a file the failed start created was kept".to_string());
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    result
}

/// The restore replaces each overwritten file instead of rewriting it in
/// place: a reader still holding the overwritten file (modelled by a hard
/// link) keeps its bytes, while the path carries the complete prior bytes.
/// An in-place truncate-and-write changes the held bytes too, and is what
/// leaves a truncated baseline behind when a restore is interrupted.
#[test]
fn gap_artifact_backup_restore_replaces_files_instead_of_rewriting_them() -> Result<(), String> {
    let root = test_root("gap-backup-replace")?;
    let result = (|| -> Result<(), String> {
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow).map_err(|e| e.to_string())?;
        let baseline = workflow.join("attempt-baseline.json");
        std::fs::write(&baseline, b"sentinel-baseline").map_err(|e| e.to_string())?;
        let backup = GapWorkflowArtifactBackup::capture(&root);
        std::fs::write(&baseline, b"overwritten-by-failed-start").map_err(|e| e.to_string())?;
        let held = workflow.join("attempt-baseline.json.held");
        std::fs::hard_link(&baseline, &held).map_err(|e| e.to_string())?;
        backup.restore()?;
        if std::fs::read(&baseline).map_err(|e| e.to_string())? != b"sentinel-baseline" {
            return Err("prior baseline bytes were not restored".to_string());
        }
        if std::fs::read(&held).map_err(|e| e.to_string())? != b"overwritten-by-failed-start" {
            return Err("the baseline was rewritten in place".to_string());
        }
        let mut names = std::fs::read_dir(&workflow)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        if names != ["attempt-baseline.json", "attempt-baseline.json.held"] {
            return Err(format!("restore left extra files: {names:?}"));
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    result
}

#[test]
fn gap_artifact_backup_restore_reports_write_failure_and_still_restores_remaining_entries()
-> Result<(), String> {
    let root = test_root("gap-backup-restore-failure")?;
    let result = (|| -> Result<(), String> {
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow).map_err(|e| e.to_string())?;
        let snapshot = workflow.join("before.check-findings.json");
        let packet = workflow.join("gap-repair-packet.json");
        let baseline = workflow.join("attempt-baseline.json");
        std::fs::write(&snapshot, b"sentinel-snapshot").map_err(|e| e.to_string())?;
        std::fs::write(&baseline, b"sentinel-baseline").map_err(|e| e.to_string())?;
        let backup = GapWorkflowArtifactBackup::capture(&root);
        // A failed start overwrote the baseline, created the packet, and
        // replaced the snapshot file with a directory of the same name,
        // so restoring the snapshot bytes must fail portably.
        std::fs::write(&baseline, b"overwritten").map_err(|e| e.to_string())?;
        std::fs::write(&packet, b"new").map_err(|e| e.to_string())?;
        std::fs::remove_file(&snapshot).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&snapshot).map_err(|e| e.to_string())?;
        let error = backup
            .restore()
            .err()
            .ok_or_else(|| "restore write failure was discarded".to_string())?;
        if !error.contains("before.check-findings.json") {
            return Err(format!("restore error did not name the snapshot: {error}"));
        }
        // Collect-all semantics: the other entries were still restored.
        if std::fs::read(&baseline).map_err(|e| e.to_string())? != b"sentinel-baseline" {
            return Err("baseline was not restored after the snapshot failure".to_string());
        }
        if packet.exists() {
            return Err("packet was not removed after the snapshot failure".to_string());
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    result
}

#[test]
fn command_error_exit_codes_are_the_typed_contract() {
    assert_eq!(
        CommandError::Failure("could not complete".to_string()).exit_code(),
        EXIT_COULD_NOT_COMPLETE
    );
    assert_eq!(
        CommandError::Decision("blocked or refused".to_string()).exit_code(),
        EXIT_DECISION_OR_REFUSAL
    );
    assert_eq!(EXIT_COMPLETED, 0);
    assert_eq!(EXIT_COULD_NOT_COMPLETE, 2);
    assert_eq!(EXIT_DECISION_OR_REFUSAL, 3);
}

/// The #7204 before-phase disclosure names the recorded ambiguity, the
/// artifact that records it, and the honest consequence, so an agent can
/// choose a clean state before investing the focused test edit.
#[test]
fn baseline_ambiguous_disclosure_names_flag_artifact_and_consequence() {
    let baseline = Path::new("target/ripr/workflow/attempt-baseline.json");
    let joined = baseline_ambiguous_disclosure_lines(baseline).join("\n");
    for fragment in [
        "ambiguous: true",
        "attempt-baseline.json",
        "Incomparable",
        "--phase before",
    ] {
        assert!(
            joined.contains(fragment),
            "ambiguity disclosure must name `{fragment}`:\n{joined}"
        );
    }
}

#[test]
fn before_lock_fails_closed_while_held_and_releases_on_drop() -> Result<(), String> {
    let root = test_root("contention")?;
    let result = (|| -> Result<(), String> {
        let guard = lock_before_repair_attempt(&root)?;
        let second = lock_before_repair_attempt(&root);
        drop(guard);
        match second {
            Err(error) if error.contains("in progress") => {}
            other => {
                return Err(format!(
                    "second before-phase lock acquisition was not rejected: {other:?}"
                ));
            }
        }
        let reacquired = lock_before_repair_attempt(&root)?;
        drop(reacquired);
        Ok(())
    })();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    result
}

#[test]
fn repair_workflow_lock_survives_workflow_cleanup() -> Result<(), String> {
    let root = test_root("workflow-contention")?;
    let result = (|| -> Result<(), String> {
        crate::testing::fixture_git::fixture_git_ok(&root, &["init", "-q"])?;
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow).map_err(|error| error.to_string())?;
        let guard = lock_repair_workflow(&root)?;
        std::fs::remove_dir_all(&workflow).map_err(|error| error.to_string())?;
        if lock_repair_workflow(&root).is_ok() {
            return Err("cleanup replaced the held workflow lock".to_string());
        }
        drop(guard);
        drop(lock_repair_workflow(&root)?);
        Ok(())
    })();
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    result
}

#[test]
fn before_lock_reports_an_unusable_lock_path() -> Result<(), String> {
    let root = test_root("unusable-path")?;
    let lock_path = root
        .join(crate::app::repair_attempt::REPAIR_ATTEMPT_DIRECTORY)
        .join(".before.lock");
    std::fs::create_dir_all(&lock_path).map_err(|error| {
        format!(
            "create lock collision {} failed: {error}",
            lock_path.display()
        )
    })?;
    let result = lock_before_repair_attempt(&root);
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    match result {
        Err(error) if error.contains("create") && error.contains(".before.lock") => Ok(()),
        other => Err(format!("unusable lock path was not reported: {other:?}")),
    }
}

#[test]
fn before_repair_attempt_selects_only_the_before_phase() -> Result<(), String> {
    let before = before_repair_attempt(&args(&[
        "ripr",
        "agent",
        "repair",
        "--root",
        ".",
        "--seam-id",
        "seam:sample",
        "--phase",
        "before",
    ]))?;
    let Some(before) = before else {
        return Err("before phase was not selected for attempt persistence".to_string());
    };
    if before.seam_id.as_deref() != Some("seam:sample")
        || before.attempt_id.is_some()
        || before.phase != agent::AgentRepairPhase::Before
    {
        return Err(format!("unexpected before-phase options: {before:?}"));
    }

    let seam_after = before_repair_attempt(&args(&[
        "ripr",
        "agent",
        "repair",
        "--seam-id",
        "seam:sample",
        "--phase",
        "after",
    ]))?;
    if seam_after.is_some() {
        return Err(
            "seam-selected after phase attempted to create a new repair attempt".to_string(),
        );
    }
    let attempt_after = before_repair_attempt(&args(&[
        "ripr",
        "agent",
        "repair",
        "--attempt",
        "repair-attempt-0123456789abcdef01234567",
        "--phase",
        "after",
    ]))?;
    if attempt_after.is_some() {
        return Err(
            "attempt-selected after phase attempted to create a new repair attempt".to_string(),
        );
    }
    let unrelated = before_repair_attempt(&args(&["ripr", "check", "--help"]))?;
    if unrelated.is_some() {
        return Err("unrelated command attempted to create a repair attempt".to_string());
    }
    Ok(())
}

#[test]
fn run_rejects_unknown_command() {
    assert_eq!(
        run(args(&["ripr", "unknown"])),
        Err(CommandError::Failure(
            "unknown command \"unknown\". Run `ripr --help`.".to_string()
        ))
    );
}

#[test]
fn run_dispatches_check_parse_errors() {
    assert_eq!(
        run(args(&["ripr", "check", "--format", "xml"])),
        Err(CommandError::Failure(
            "unknown format \"xml\". Common analysis formats: human, human-full, json, github, sarif. Run `ripr check --help --all` for every accepted format."
                .to_string()
        ))
    );
}

#[test]
fn run_dispatches_doctor_root_parse_errors() {
    assert_eq!(
        run(args(&["ripr", "doctor", "--root"])),
        Err(CommandError::Failure(
            "missing value for --root; pass a value right after it".to_string()
        ))
    );
}

#[test]
fn run_dispatches_init_parse_errors() {
    assert_eq!(
        run(args(&["ripr", "init", "--root"])),
        Err(CommandError::Failure(
            "missing value for --root; pass a value right after it".to_string()
        ))
    );
}

#[test]
fn run_dispatches_remaining_top_level_commands() {
    assert_eq!(run(args(&["ripr"])), Ok(()));
    assert_eq!(run(args(&["ripr", "--version"])), Ok(()));
    assert_eq!(
        run(args(&["ripr", "explain"])),
        Err(CommandError::Failure(
            "missing finding selector; pass a finding id (e.g. `probe:src_lib.rs:error_path:abc123`) or `file:line`. Run `ripr check --json` to list finding ids".to_string()
        ))
    );
    assert_eq!(
        run(args(&["ripr", "context"])),
        Err(CommandError::Failure(
            "missing --at or --finding selector; pass a finding id (e.g. `probe:src_lib.rs:error_path:abc123`) or `file:line`. Run `ripr check --json` to list finding ids".to_string()
        ))
    );
    assert_eq!(
        run(args(&["ripr", "diff", "--format", "xml"])),
        Err(CommandError::Failure(
            "unknown diff format \"xml\". Accepted: human, text, md, markdown, json.".to_string()
        ))
    );
    assert_eq!(
        run(args(&["ripr", "lsp", "--bad"])),
        Err(CommandError::Failure(
            "unknown lsp argument \"--bad\". Run `ripr lsp --help`.".to_string()
        ))
    );
    assert_eq!(
        run(args(&["ripr", "agent", "brief", "--diff", "change.diff"])),
        Err(CommandError::Failure(
            "agent brief requires --json (the supported output for this subcommand); add --json to the command"
                .to_string()
        ))
    );
    assert_eq!(
        run(args(&["ripr", "first-pr", "--gap-ledger"])),
        Err(CommandError::Failure(
            "missing value for --gap-ledger; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        run(args(&["ripr", "start-here", "--gap-ledger"])),
        Err(CommandError::Failure(
            "missing value for --gap-ledger; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        run(args(&["ripr", "first-action", "--assistant-proof"])),
        Err(CommandError::Failure(
            "missing value for --assistant-proof; pass a value right after it".to_string()
        ))
    );
}

#[test]
fn run_treats_a_repeated_global_verbose_as_one_enable() {
    // #5009 regression guard for the dispatch path: both occurrences are
    // stripped before the check parser runs, so the invocation reaches
    // check's own argument validation instead of failing on a stray
    // second `-v`.
    assert_eq!(
        run(args(&["ripr", "-v", "-v", "check", "--format", "xml"])),
        Err(CommandError::Failure(
            "unknown format \"xml\". Common analysis formats: human, human-full, json, github, sarif. Run `ripr check --help --all` for every accepted format."
                .to_string()
        ))
    );
}

#[test]
fn run_reads_flag_equals_value_like_the_spaced_spelling() {
    // #14292: the rewrite runs on the `run` path, so `--format=xml`
    // reaches check's own format validation like `--format xml`.
    let format_error = Err(CommandError::Failure(
        "unknown format \"xml\". Common analysis formats: human, human-full, json, github, sarif. Run `ripr check --help --all` for every accepted format."
            .to_string(),
    ));
    assert_eq!(run(args(&["ripr", "check", "--format=xml"])), format_error);
    assert_eq!(
        run(args(&["ripr", "check", "--format", "xml"])),
        format_error
    );
    // A switch given a boolean literal stays one token and is refused
    // as typed, never read as the switch plus a stray value. The refusal
    // names it as a switch (#15898).
    assert_eq!(
        run(args(&["ripr", "check", "--quiet=false"])),
        Err(CommandError::Failure(
            "unknown check argument \"--quiet=false\". `--quiet` is a switch and takes no value: write `--quiet` alone; a switch is on when present and off when absent. Run `ripr check --help --all`."
                .to_string()
        ))
    );
}

#[test]
fn run_keeps_the_global_verbose_out_of_flag_value_position() {
    // #5009 documented boundary: extraction is flag-arity blind, so a
    // `-v` token after a value-taking flag is the global flag, not the
    // value; check then reports its own missing-value error instead of
    // silently analyzing a base the user never supplied.
    assert_eq!(
        run(args(&["ripr", "check", "--base", "-v"])),
        Err(CommandError::Failure(
            "missing value for --base; pass a value right after it".to_string()
        ))
    );
}

#[test]
fn run_rejects_verbose_on_the_machine_discovery_route() {
    // #4825 contract, pinned for the #5009 single-pass extraction: the
    // refusal fires identically for one flag, a repeat, and the
    // appended spelling.
    for argv in [
        args(&["ripr", "-v", "help", "--json"]),
        args(&["ripr", "-v", "-v", "help", "--json"]),
        args(&["ripr", "help", "--json", "--verbose"]),
    ] {
        assert_eq!(
            run(argv),
            Err(CommandError::Failure(
                "usage: ripr help --json (this route accepts no other arguments); drop the extra arguments, or run `ripr --help` to list commands".to_string()
            ))
        );
    }
}

#[test]
fn command_error_exit_codes_distinguish_failure_from_decision() {
    assert_eq!(CommandError::Failure("usage".to_string()).exit_code(), 2);
    assert_eq!(CommandError::Decision("blocked".to_string()).exit_code(), 3);
    assert_eq!(
        CommandError::Decision("blocked".to_string()).message(),
        "blocked"
    );
    assert_eq!(
        format!("{}", CommandError::Failure("usage".to_string())),
        "usage"
    );
}
