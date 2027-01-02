#![cfg(not(ripr_lib_test_skip = "app"))]
#[test]
fn pilot_withheld_items_are_not_called_gaps() {
    let limits = |seam_limit_applied, declined_files, evidence_failed| {
        Some(PilotRepoExposureLimits {
            seam_limit_applied,
            declined_files,
            evidence_failed,
        })
    };
    for limit in [
        None,
        limits(true, false, false),
        limits(false, true, false),
        limits(false, false, false),
        limits(false, false, true),
        limits(true, true, true),
    ] {
        for (count, noun) in [(1, "1 item"), (2, "2 items")] {
            let message = pilot_withheld_message(count, limit);
            assert!(
                message.contains(&format!(
                    "{noun} whose static evidence is unknown or opaque"
                )) || message.contains(&format!(
                    "at least {noun} whose static evidence is unknown or opaque"
                )),
                "{message}"
            );
            assert!(
                message.contains("static limitations, not gaps"),
                "{message}"
            );
            assert!(!message.contains(&format!("{count} gap")), "{message}");
        }
    }
}

#[test]
fn pilot_withheld_message_separates_declined_files_from_a_seam_cut() {
    // #9308: raising a seam limit cannot restore a declined file's seams.
    let declined = pilot_withheld_message(
        2,
        Some(PilotRepoExposureLimits {
            declined_files: true,
            ..PilotRepoExposureLimits::default()
        }),
    );
    assert!(declined.contains("declined_rust_files"), "{declined}");
    assert!(!declined.contains("RIPR_PILOT_SEAM_BUDGET"), "{declined}");
    let cut = pilot_withheld_message(
        2,
        Some(PilotRepoExposureLimits {
            seam_limit_applied: true,
            ..PilotRepoExposureLimits::default()
        }),
    );
    assert!(cut.contains("RIPR_PILOT_SEAM_BUDGET"), "{cut}");
    let plain = pilot_withheld_message(2, Some(PilotRepoExposureLimits::default()));
    assert!(plain.contains("no repair attempt applies"), "{plain}");
}

/// #13340: a failed seam-evidence warm is a transient pass failure, not
/// the settled opaque-evidence story: it never says a rerun withholds
/// again or that no repair applies, and it keeps the other limits.
#[test]
fn pilot_withheld_message_names_a_failed_evidence_warm() {
    let failed = pilot_withheld_message(
        3,
        Some(PilotRepoExposureLimits {
            evidence_failed: true,
            ..PilotRepoExposureLimits::default()
        }),
    );
    for expected in [
        "withheld 3 items",
        "producer_failure",
        "limited_seam_evidence",
        "rerun `ripr pilot` after the producer recovers",
    ] {
        assert!(failed.contains(expected), "{failed}");
    }
    for banned in [
        "withholds them again",
        "no repair attempt applies",
        "RIPR_PILOT_SEAM_BUDGET",
        "declined_rust_files",
    ] {
        assert!(!failed.contains(banned), "{failed}");
    }
    let mixed = pilot_withheld_message(
        3,
        Some(PilotRepoExposureLimits {
            seam_limit_applied: true,
            declined_files: true,
            evidence_failed: true,
        }),
    );
    for expected in [
        "producer_failure",
        "RIPR_PILOT_SEAM_BUDGET",
        "declined_rust_files",
    ] {
        assert!(mixed.contains(expected), "{mixed}");
    }
    assert!(!mixed.contains("withholds them again"), "{mixed}");
}

use super::*;
use crate::app::repair_attempt::diverged_head_recovery;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// #11395: a root with no Cargo.toml and no source is not something
/// `ripr pilot` will inspect, so status must not recommend it. The positive
/// control (a Cargo.toml root) still gets the pilot command.
#[test]
fn status_does_not_recommend_pilot_where_pilot_refuses() -> Result<(), String> {
    let empty = unique_agent_status_test_dir("no-workspace");
    write_file(&empty.join("README.md"), "hi\n")?;
    let report = build_agent_status_report(&empty, Path::new("."));
    assert!(report.next_command.is_none(), "{:?}", report.next_command);
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "no_workspace_to_inspect")
        .ok_or_else(|| "expected a no_workspace_to_inspect warning".to_string())?;
    assert!(
        warning.message.contains("ripr doctor"),
        "{}",
        warning.message
    );
    assert!(warning.message.contains("--root"), "{}", warning.message);
    // The suggested doctor command is bound to the selected root (a root
    // with a space is shell-quoted), not left to default to `.`.
    let spaced = unique_agent_status_test_dir("no workspace spaced");
    write_file(&spaced.join("README.md"), "hi\n")?;
    let spaced_display = spaced.to_string_lossy().into_owned();
    let report = build_agent_status_report(&spaced, &spaced);
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "no_workspace_to_inspect")
        .ok_or_else(|| "expected a warning for the spaced root".to_string())?;
    assert!(
        warning.message.contains(&format!(
            "`ripr doctor --root {}`",
            shell_arg(&crate::agent::loop_commands::bound_root(&spaced_display))
        )),
        "{}",
        warning.message
    );
    assert!(
        shell_arg(&spaced_display).starts_with(['\'', '"']),
        "the spaced root must be quoted: {spaced_display}"
    );
    std::fs::remove_dir_all(&spaced).map_err(|err| format!("remove: {err}"))?;

    let cargo = unique_agent_status_test_dir("with-cargo");
    write_file(&cargo.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
    let report = build_agent_status_report(&cargo, Path::new("."));
    let next = report
        .next_command
        .as_ref()
        .ok_or_else(|| "a Cargo workspace keeps the pilot route".to_string())?;
    assert_eq!(next.step, "select_seam");
    assert!(
        !report
            .warnings
            .iter()
            .any(|warning| warning.kind == "no_workspace_to_inspect")
    );
    std::fs::remove_dir_all(&empty).map_err(|err| format!("remove: {err}"))?;
    std::fs::remove_dir_all(&cargo).map_err(|err| format!("remove: {err}"))?;
    Ok(())
}

/// #13624: a named and a pathless (refused name) unreadable-path
/// limitation are both detected by category, and neither reads as a failed
/// evidence pass or a "rerun pilot" recommendation.
#[test]
fn pilot_unreadable_paths_detects_named_and_pathless_entries() -> Result<(), String> {
    let root = unique_agent_status_test_dir("unreadable-paths");
    let summary = |limitations: &str| {
        format!(
            r#"{{"status":"complete","top_actionable_seams":[],"next":{{"repair_command":null}},"inventory_evidence_limitations":[{limitations}]}}"#
        )
    };
    let named = r#"{"category":"language_scope_unsupported","path":"src/locked"}"#;
    let pathless = r#"{"category":"language_scope_unsupported"}"#;
    let other = r#"{"category":"producer_failure"}"#;
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &summary(&format!("{named},{pathless}")),
    )?;
    let (total, paths) = pilot_unreadable_paths(&root).ok_or("both entries must match")?;
    let message = pilot_unreadable_paths_message(total, &paths);
    assert_eq!((total, paths.clone()), (2, vec!["src/locked".to_string()]));
    assert!(
        message.contains("src/locked, 1 path(s) whose name could not be shown"),
        "{message}"
    );
    assert!(message.contains("restore read access"), "{message}");
    assert!(!message.contains("transient"), "{message}");
    write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &summary(pathless))?;
    let (total, paths) = pilot_unreadable_paths(&root).ok_or("pathless must match")?;
    assert_eq!((total, paths.len()), (1, 0));
    assert!(pilot_unreadable_paths_message(total, &paths).contains("1 path(s) whose name"));
    write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &summary(other))?;
    assert!(pilot_unreadable_paths(&root).is_none());
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
    Ok(())
}

/// A FIFO at `pilot-summary.json` must read as absent without blocking status.
#[cfg(unix)]
#[test]
fn pilot_summary_fifo_is_not_read_without_blocking() -> Result<(), String> {
    use std::sync::mpsc;
    use std::time::Duration;

    let root = unique_agent_status_test_dir("pilot-summary-fifo");
    std::fs::create_dir_all(root.join("target/ripr/pilot"))
        .map_err(|err| format!("mkdir: {err}"))?;
    let fifo = root.join(PILOT_SUMMARY_ARTIFACT);
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .map_err(|err| format!("mkfifo: {err}"))?;
    assert!(made.success(), "mkfifo failed");
    let (tx, rx) = mpsc::channel();
    let probe = root.clone();
    std::thread::spawn(move || {
        let _ = tx.send(pilot_unreadable_paths(&probe));
    });
    let paths = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|err| format!("pilot summary fifo blocked status: {err}"))?;
    assert!(paths.is_none());
    std::fs::remove_file(&fifo).map_err(|err| format!("remove fifo: {err}"))?;
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        r#"{"status":"complete","top_actionable_seams":[],"next":{"repair_command":null},"inventory_evidence_limitations":[]}"#,
    )?;
    assert!(pilot_unreadable_paths(&root).is_none());
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
    Ok(())
}

fn unique_agent_status_test_dir(label: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-agent-status-{label}-{}-{stamp}",
        std::process::id()
    ))
}

fn write_file(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
    }
    std::fs::write(path, text).map_err(|err| format!("write {}: {err}", path.display()))
}

fn artifact(name: &str, present: bool, modified: Option<SystemTime>) -> AgentStatusArtifact {
    AgentStatusArtifact {
        name: name.to_string(),
        label: name.replace('_', " "),
        path: format!("target/ripr/{name}.json"),
        present,
        bytes: Some(1),
        modified,
    }
}

/// #4287: `pilot_select_command` binds its root once, so a raw root and an
/// already bound root render the same command and the pilot directory is
/// anchored exactly once under the bound root.
#[test]
fn pilot_select_command_binds_raw_and_bound_roots_once() {
    let bound = bound_root(".");
    let command = pilot_select_command(&bound);
    assert_eq!(pilot_select_command("."), command);
    assert_eq!(pilot_select_command(&bound_root(&bound)), command);
    assert_eq!(
        command,
        format!(
            "ripr pilot --root {} --out {}",
            shell_arg(&bound),
            shell_arg(&format!("{bound}/target/ripr/pilot"))
        )
    );
    assert_eq!(command.matches("target/ripr/pilot").count(), 1, "{command}");
}

#[test]
fn agent_status_reports_missing_artifacts_and_next_commands() -> Result<(), String> {
    let root = unique_agent_status_test_dir("missing");
    // #11395: status withholds the pilot route for a root pilot would refuse.
    write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;

    let report = build_agent_status_report(&root, Path::new("."));
    let rendered = render_agent_status_json(&report)?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse status JSON: {err}"))?;

    assert_eq!(value["schema_version"], AGENT_STATUS_SCHEMA_VERSION);
    assert_eq!(value["status"], "incomplete");
    assert_eq!(value["seam"], Value::Null);
    assert_eq!(value["artifacts"].as_array().map(Vec::len), Some(7));
    // No repair attempt is present, so the legacy artifact loop is the
    // active mode and every workflow artifact is required
    // (docs/LEARNINGS.md, 2026-07-25 false-confidence gates).
    let artifacts = value["artifacts"]
        .as_array()
        .ok_or_else(|| "status JSON must carry an artifacts array".to_string())?;
    for artifact in artifacts {
        assert_eq!(
            artifact["required"], true,
            "legacy loop must require `{}`",
            artifact["name"]
        );
    }
    assert_eq!(value["missing_commands"].as_array().map(Vec::len), Some(7));
    assert_eq!(value["repair_attempts"], serde_json::json!([]));
    // A fresh workspace knows no seam and has no workflow directory, so the
    // next command is the product route that selects a seam, not a
    // redirect into `target/ripr/workflow/` (#3906).
    assert_eq!(value["next_command"]["step"], "select_seam");
    assert_eq!(
        value["next_command"]["command"],
        pilot_select_command(&bound_root("."))
    );

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #13244: `missing_commands[]` entries whose command embeds the
/// unresolved `<seam-id>` placeholder (no seam could be recovered) carry
/// `requires_substitution: true` in the JSON surface, so a blind-executing
/// agent can filter template commands mechanically instead of parsing
/// angle brackets out of the command string. Ready-to-run entries carry
/// no marker, and the fresh-workspace `next_command` routes to pilot
/// (`select_seam`), never a template.
#[test]
fn agent_status_marks_unresolved_seam_command_templates() -> Result<(), String> {
    let root = unique_agent_status_test_dir("template-marker");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;

    let report = build_agent_status_report(&root, Path::new("."));
    let rendered = render_agent_status_json(&report)?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse status JSON: {err}"))?;

    let commands = value["missing_commands"]
        .as_array()
        .ok_or_else(|| "status JSON must carry a missing_commands array".to_string())?;
    assert_eq!(commands.len(), 7);
    let mut marked = 0;
    for entry in commands {
        let command = entry["command"]
            .as_str()
            .ok_or_else(|| "missing_commands entry must carry a command string".to_string())?;
        if command.contains(UNRESOLVED_SEAM_ID_PLACEHOLDER) {
            assert_eq!(
                entry["requires_substitution"], true,
                "placeholder command must be marked non-executable: {command}"
            );
            marked += 1;
        } else {
            assert!(
                entry.get("requires_substitution").is_none(),
                "ready-to-run command must not carry the marker: {command}"
            );
        }
    }
    // Only the seam-bound steps (packet, brief, receipt) embed the
    // placeholder when no seam is known.
    assert_eq!(marked, 3, "unexpected marked set:\n{rendered}");
    // The mechanical consumer filter: entries without the marker are
    // exactly the executable ones.
    let executable = commands
        .iter()
        .filter(|entry| entry.get("requires_substitution") != Some(&serde_json::json!(true)))
        .count();
    assert_eq!(executable, 4, "unexpected executable set:\n{rendered}");
    assert!(
        value["next_command"].get("requires_substitution").is_none(),
        "the pilot select route must stay unmarked:\n{rendered}"
    );

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #13244: the marker tracks the unresolved `<seam-id>` placeholder on the
/// DTO itself, and the JSON renderer emits it only for template commands,
/// so every surface rendering `AgentStatusCommand` agrees.
#[test]
fn agent_status_command_json_marks_templates_only() {
    let template = AgentStatusCommand {
        step: "agent_packet".to_string(),
        artifact: WORKFLOW_AGENT_PACKET_ARTIFACT.to_string(),
        reason: "agent packet artifact is missing".to_string(),
        command: "ripr agent packet --root . --seam-id \"<seam-id>\" --json > out".to_string(),
    };
    assert!(template.requires_substitution());
    assert_eq!(
        agent_status_command_json(&template)["requires_substitution"],
        true
    );
    let ready = AgentStatusCommand {
        command: "ripr agent packet --root . --seam-id 67fc764ba37d77bd --json > out".to_string(),
        ..template
    };
    assert!(!ready.requires_substitution());
    assert!(
        agent_status_command_json(&ready)
            .get("requires_substitution")
            .is_none()
    );
}

/// The artifact `required` flags must claim no more than the active loop
/// mode enforces (docs/LEARNINGS.md, 2026-07-25 false-confidence gates).
/// With no repair attempt present the legacy artifact loop is active and
/// requires every workflow artifact; with a trusted repair attempt
/// present the attempt authority supersedes the repository-global
/// projections (docs/REPAIR_ATTEMPT.md, "Durable location" and
/// "Compatibility outputs"), so none of them is required.
#[test]
fn agent_status_artifact_required_flags_follow_the_enforced_loop_mode() -> Result<(), String> {
    let root = unique_agent_status_test_dir("required-flags-repair");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    run_git(&root, &["init"])?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    run_git(&root, &["config", "user.name", "RIPR Test"])?;
    write_file(&root.join("README.md"), "# test\n")?;
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    prepare_attempt_fixture(&root, "seam:status-honesty")?;

    let report = build_agent_status_report(&root, &root);
    assert_eq!(
        report.repair_attempts.len(),
        1,
        "the prepared attempt must be the active loop mode"
    );
    let rendered = render_agent_status_json(&report)?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse status JSON: {err}"))?;
    let artifacts = value["artifacts"]
        .as_array()
        .ok_or_else(|| "status JSON must carry an artifacts array".to_string())?;
    for artifact in artifacts {
        assert_eq!(
            artifact["required"], false,
            "repair loop must not require the superseded projection `{}`",
            artifact["name"]
        );
    }

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// Status consumes the same store resolver as before/after. An attempt in
/// an explicit store is invisible to the default store, and a missing
/// explicit store does not fall back to the default inventory.
#[test]
fn agent_status_reads_only_the_selected_store() -> Result<(), String> {
    let root = unique_agent_status_test_dir("selected-store");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    run_git(&root, &["init"])?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    run_git(&root, &["config", "user.name", "RIPR Test"])?;
    write_file(&root.join("README.md"), "# test\n")?;
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    let alt = Path::new("target/ripr/alt-attempts");
    prepare_attempt_fixture_in(&root, "seam:explicit-store", Some(alt))?;

    let default_report = build_agent_status_report(&root, &root);
    if !default_report.repair_attempts.is_empty() {
        let _ = std::fs::remove_dir_all(&root);
        return Err(format!(
            "default status saw explicit-store attempts: {:?}",
            default_report.repair_attempts
        ));
    }

    let explicit_report = build_agent_status_report_from(&root, &root, Some(alt));
    if explicit_report.repair_attempts.len() != 1 {
        let _ = std::fs::remove_dir_all(&root);
        return Err(format!(
            "explicit status missed the prepared attempt: {:?}",
            explicit_report.repair_attempts
        ));
    }
    let attempt = &explicit_report.repair_attempts[0];
    if !attempt.manifest.starts_with("target/ripr/alt-attempts/")
        || attempt.manifest.contains(REPAIR_ATTEMPT_DIRECTORY)
    {
        let _ = std::fs::remove_dir_all(&root);
        return Err(format!(
            "status projected the default store path for an explicit attempt: {}",
            attempt.manifest
        ));
    }
    let restart = explicit_report
        .next_command
        .as_ref()
        .map(|command| command.command.as_str())
        .or(attempt.command.as_deref())
        .unwrap_or("");
    if !restart.contains("--store") || !restart.contains("target/ripr/alt-attempts") {
        let _ = std::fs::remove_dir_all(&root);
        return Err(format!(
            "explicit status follow-up lost --store: restart={restart:?} next={:?}",
            explicit_report.next_command
        ));
    }

    let missing = Path::new("target/ripr/missing-store");
    let missing_report = build_agent_status_report_from(&root, &root, Some(missing));
    let warned = missing_report.warnings.iter().any(|warning| {
        warning.kind == "repair_attempt_unreadable"
            && warning.message.contains("does not fall back")
    });
    if !missing_report.repair_attempts.is_empty() || !warned {
        let _ = std::fs::remove_dir_all(&root);
        return Err(format!(
            "missing explicit store fell back or stayed silent: attempts={:?} warnings={:?}",
            missing_report.repair_attempts, missing_report.warnings
        ));
    }

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// The #4798 exact-attempt surface: a fresh process selects one attempt
/// by ID and gets its typed state, currentness, and the exact after
/// command the before phase retained — never a newest/first guess and
/// never state inferred from prose.
#[test]
fn agent_attempt_status_selects_and_resumes_an_awaiting_attempt() -> Result<(), String> {
    let root = unique_agent_status_test_dir("attempt-status-resume");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let result = (|| {
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        prepare_attempt_fixture(&root, "seam:attempt-resume")?;
        let attempt_id = only_attempt_id(&root, None)?;

        let report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
        if report.attempt.status_class != "awaiting_edit"
            || report.attempt.state != Some("awaiting_edit")
            || report.attempt.head_current != Some(true)
            || report.attempt.currentness != "current"
        {
            return Err(format!("unexpected attempt status: {:?}", report.attempt));
        }
        let next = report.next_action.as_ref().ok_or_else(|| {
            "an awaiting attempt must name its retained after command".to_string()
        })?;
        if next.step != "repair_attempt_after"
            || !next.command.starts_with("ripr continue --root ")
            || !next.command.contains("--attempt")
            || !next.command.contains(attempt_id.as_str())
            || next.command.contains("--phase after")
        {
            return Err(format!(
                "next action must name ordinary `ripr continue`, not `--phase after`: {next:?}"
            ));
        }

        let rendered = render_agent_attempt_status_json(&report)?;
        let again = render_agent_attempt_status_json(&report)?;
        if rendered != again {
            return Err("attempt status JSON was not byte-stable across reads".to_string());
        }
        let value: Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("parse attempt status JSON: {err}"))?;
        if value["schema_version"] != AGENT_ATTEMPT_STATUS_SCHEMA_VERSION
            || value["kind"] != "agent_attempt_status"
        {
            return Err(format!("attempt status JSON lost its envelope: {value}"));
        }
        if value["attempt"]["status_class"] != "awaiting_edit"
            || value["attempt"]["attempt_id"] != attempt_id.as_str()
            || value["attempt"]["currentness"] != "current"
        {
            return Err(format!("attempt JSON disagreed with the DTO: {value}"));
        }
        if value["next_action"]["command"] != next.command {
            return Err(format!("JSON next action diverged from the DTO: {value}"));
        }
        if !report
            .claim_boundary
            .iter()
            .any(|claim| claim.contains("read-only"))
        {
            return Err(format!(
                "attempt status omitted its read-only claim boundary: {:?}",
                report.claim_boundary
            ));
        }
        let markdown = render_agent_attempt_status_markdown(&report);
        if !markdown.contains("awaiting_edit") || !markdown.contains(&next.command) {
            return Err(format!(
                "markdown rendering dropped the typed state or command:\n{markdown}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// An empty store is not a generic clean result and not an opaque error:
/// selecting an attempt that is not there is the typed
/// `corrupt_or_unavailable` result naming the missing manifest.
#[test]
fn agent_attempt_status_types_a_missing_attempt_instead_of_erroring() -> Result<(), String> {
    let root = unique_agent_status_test_dir("attempt-status-missing");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let result = (|| {
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        let attempt_id =
            RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567".to_string())?;

        let report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
        if report.attempt.status_class != "corrupt_or_unavailable" {
            return Err(format!(
                "missing attempt was not typed corrupt_or_unavailable: {:?}",
                report.attempt
            ));
        }
        let reason = report.attempt.unreadable_reason.as_deref().ok_or_else(|| {
            "corrupt_or_unavailable must name why the attempt was refused".to_string()
        })?;
        if !reason.contains("not found") {
            return Err(format!("missing-attempt reason was opaque: {reason}"));
        }
        if report.next_action.is_some() || report.attempt.receipt.is_some() {
            return Err(format!(
                "a missing attempt invented action or receipt: {:?}",
                report.attempt
            ));
        }
        let rendered = render_agent_attempt_status_json(&report)?;
        let value: Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("parse attempt status JSON: {err}"))?;
        if value["attempt"]["status_class"] != "corrupt_or_unavailable" {
            return Err(format!("JSON dropped the corrupt class: {value}"));
        }
        // #15903: the human status still invents no restart, but it no
        // longer ends in a dead end: it names the one command that reads
        // the current state without trusting the unreadable attempt.
        let human = render_agent_attempt_status_markdown(&report);
        let recheck = format!("ripr check --root {}", shell_arg(&report.root));
        if !human.contains(&recheck) || !human.contains("cannot produce a receipt") {
            return Err(format!(
                "unreadable attempt status named no way forward:\n{human}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// Exact selection consumes the same typed store resolver as the
/// inventory: an attempt in an explicit store is `corrupt_or_unavailable`
/// through the default store (never silently resolved), and resumable
/// through its own store with the `--store` flag repeated on the next
/// command.
#[test]
fn agent_attempt_status_uses_only_the_selected_store() -> Result<(), String> {
    let root = unique_agent_status_test_dir("attempt-status-store");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let result = (|| {
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        let alt = Path::new("target/ripr/alt-attempts");
        prepare_attempt_fixture_in(&root, "seam:attempt-explicit", Some(alt))?;
        let attempt_id = only_attempt_id(&root, Some(alt))?;

        let default_report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
        if default_report.attempt.status_class != "corrupt_or_unavailable" {
            return Err(format!(
                "default store resolved an explicit-store attempt: {:?}",
                default_report.attempt
            ));
        }

        let explicit = build_agent_attempt_status(&root, &root, Some(alt), &attempt_id)?;
        if explicit.attempt.status_class != "awaiting_edit"
            || explicit.store.location_class != "explicit_repository"
            || explicit.store.locator != "target/ripr/alt-attempts"
        {
            return Err(format!(
                "explicit selection lost the typed store identity: {:?}",
                explicit
            ));
        }
        let next = explicit.next_action.as_ref().ok_or_else(|| {
            "an awaiting explicit-store attempt must name its after command".to_string()
        })?;
        if !next.command.contains("--store") || !next.command.contains("alt-attempts") {
            return Err(format!(
                "explicit-store resume lost the --store flag: {next:?}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// A resumed attempt never receives stronger state than its evidence:
/// once HEAD moves off the attempt's prepared head, the class is `stale`
/// with a recovery action, not `awaiting_edit`.
#[test]
fn agent_attempt_status_never_claims_resumable_past_a_moved_head() -> Result<(), String> {
    let root = unique_agent_status_test_dir("attempt-status-stale");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let result = (|| {
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        prepare_attempt_fixture(&root, "seam:attempt-stale")?;
        let attempt_id = only_attempt_id(&root, None)?;
        run_git(
            &root,
            &[
                "commit",
                "--amend",
                "--allow-empty",
                "--no-gpg-sign",
                "-m",
                "rewritten history",
            ],
        )?;

        let report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
        if report.attempt.status_class != "stale"
            || report.attempt.head_current != Some(false)
            || report.attempt.currentness != "historical"
        {
            return Err(format!(
                "moved-head attempt kept too strong a state: {:?}",
                report.attempt
            ));
        }
        let next = report
            .next_action
            .as_ref()
            .ok_or_else(|| "a stale attempt must name its recovery action".to_string())?;
        if next.step != "repair_attempt_before" || !next.command.contains("--phase before") {
            return Err(format!("stale recovery was not a restart: {next:?}"));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// #9103 (RIPR-SPEC-0311): a gap-bound attempt's recovery and restart text
/// names `--gap-id`/`--base`, never a `--seam-id`, and the Rust seam gate
/// does not withhold it.
#[test]
fn gap_bound_attempt_status_recovers_with_a_gap_start_not_a_seam_id() -> Result<(), String> {
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeforeRepairAttemptIdentity, BeginRepairAttemptOptions,
        RepairAttemptGapBinding, begin_gap_bound_repair_attempt_with_identity,
        edit_cage_policy_from_packet, write_edit_cage_baseline,
    };
    const GAP: &str = "gap:typescript:typescript_preview:1a2b3c4d";
    let root = unique_agent_status_test_dir("gap-bound-status");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let result = (|| {
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow)
            .map_err(|err| format!("create {}: {err}", workflow.display()))?;
        let before = workflow.join("before.check-findings.json");
        let packet = workflow.join("gap-repair-packet.json");
        let baseline = workflow.join("attempt-baseline.json");
        write_file(&before, "{}\n")?;
        let packet_text = serde_json::json!({
            "packets": [{
                "seam_id": GAP,
                "allowed_edit_surface": ["test/pricing.test.ts"],
                "forbidden_files": ["src/pricing.ts"]
            }]
        })
        .to_string();
        write_file(&packet, &packet_text)?;
        let policy = edit_cage_policy_from_packet(&packet_text, GAP)?;
        write_edit_cage_baseline(&root, &baseline, &policy)?;
        let identity = BeforeRepairAttemptIdentity::prepare(&root, GAP)?;
        begin_gap_bound_repair_attempt_with_identity(
            BeginRepairAttemptOptions {
                root: &root,
                root_argument: &root,
                seam_id: GAP,
                sources: &[
                    BeforeArtifactSource {
                        role: "before_check_findings",
                        path: &before,
                    },
                    BeforeArtifactSource {
                        role: "agent_packet",
                        path: &packet,
                    },
                    BeforeArtifactSource {
                        role: "edit_cage_baseline",
                        path: &baseline,
                    },
                ],
                expected_repository_head: None,
                next_command_suffix: None,
                store: None,
            },
            &identity,
            RepairAttemptGapBinding {
                base: "HEAD~1".to_string(),
                base_commit: Some("b".repeat(40)),
            },
        )?;
        let attempt_id = only_attempt_id(&root, None)?;
        run_git(
            &root,
            &[
                "commit",
                "--amend",
                "--allow-empty",
                "--no-gpg-sign",
                "-m",
                "rewritten history",
            ],
        )?;

        let report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
        let next = report
            .next_action
            .as_ref()
            .ok_or_else(|| "a stale gap-bound attempt must name a recovery".to_string())?;
        if next.step != "repair_attempt_before"
            || !next
                .command
                .contains(&format!("--gap-id {GAP} --base {}", shell_arg("HEAD~1")))
            || !next.command.ends_with("--phase before")
            || next.command.contains("--seam-id")
        {
            return Err(format!("gap-bound recovery is not a gap start: {next:?}"));
        }
        let inventory = render_agent_status_json(&build_agent_status_report(&root, &root))?;
        // The attempt's own routes (next command, per-attempt command and
        // the reasons) never name `--seam-id`; the legacy-artifact loop's
        // missing-artifact placeholders are a separate projection.
        let document: serde_json::Value =
            serde_json::from_str(&inventory).map_err(|error| error.to_string())?;
        let attempt_routes = [
            document["next_command"].to_string(),
            document["repair_attempts"].to_string(),
            document["seam"].to_string(),
        ]
        .join("\n");
        if attempt_routes.contains("--seam-id") {
            return Err(format!("attempt routes leak --seam-id:\n{attempt_routes}"));
        }
        // The inventory is JSON text, so match the JSON-escaped spelling:
        // on Windows `shell_arg` double-quotes `HEAD~1`, which JSON
        // writes as `\"HEAD~1\"` (#9272).
        let gap_start =
            serde_json::to_string(&format!("--gap-id {GAP} --base {}", shell_arg("HEAD~1")))
                .map_err(|error| error.to_string())?;
        let gap_start = gap_start.trim_matches('"');
        if !inventory.contains(gap_start) {
            return Err(format!("inventory status names no gap start:\n{inventory}"));
        }
        // The seam-inventory gate has no verdict on a gap subject, while
        // it still refuses a seam it cannot find.
        let gate = RepairStartGate::preloaded(&root, Vec::new());
        if gate.check(GAP).is_some() || gate.check("seam:missing").is_none() {
            return Err(
                "the seam gate must pass a gap subject and refuse a missing seam".to_string(),
            );
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// #9103: a gap-bound attempt at its current head and still awaiting the
/// edit names the executable gap-bound `--phase after` continuation
/// (C2b), never a seam-bound command.
#[test]
fn current_gap_bound_attempt_status_offers_the_executable_continuation() -> Result<(), String> {
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeforeRepairAttemptIdentity, BeginRepairAttemptOptions,
        RepairAttemptGapBinding, begin_gap_bound_repair_attempt_with_identity,
        edit_cage_policy_from_packet, write_edit_cage_baseline,
    };
    const GAP: &str = "gap:typescript:typescript_preview:1a2b3c4d";
    let root = unique_agent_status_test_dir("gap-bound-current-status");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let result = (|| {
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow)
            .map_err(|err| format!("create {}: {err}", workflow.display()))?;
        let before = workflow.join("before.check-findings.json");
        let packet = workflow.join("gap-repair-packet.json");
        let baseline = workflow.join("attempt-baseline.json");
        write_file(&before, "{}\n")?;
        let packet_text = serde_json::json!({
            "packets": [{
                "seam_id": GAP,
                "allowed_edit_surface": ["test/pricing.test.ts"],
                "forbidden_files": ["src/pricing.ts"]
            }]
        })
        .to_string();
        write_file(&packet, &packet_text)?;
        let policy = edit_cage_policy_from_packet(&packet_text, GAP)?;
        write_edit_cage_baseline(&root, &baseline, &policy)?;
        let identity = BeforeRepairAttemptIdentity::prepare(&root, GAP)?;
        begin_gap_bound_repair_attempt_with_identity(
            BeginRepairAttemptOptions {
                root: &root,
                root_argument: &root,
                seam_id: GAP,
                sources: &[
                    BeforeArtifactSource {
                        role: "before_check_findings",
                        path: &before,
                    },
                    BeforeArtifactSource {
                        role: "agent_packet",
                        path: &packet,
                    },
                    BeforeArtifactSource {
                        role: "edit_cage_baseline",
                        path: &baseline,
                    },
                ],
                expected_repository_head: None,
                next_command_suffix: None,
                store: None,
            },
            &identity,
            RepairAttemptGapBinding {
                base: "HEAD~1".to_string(),
                base_commit: Some("b".repeat(40)),
            },
        )?;
        let attempt_id = only_attempt_id(&root, None)?;
        let attempt_report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
        let attempt_command = attempt_report
            .next_action
            .as_ref()
            .map(|next| next.command.clone())
            .unwrap_or_default();
        // The gap-bound after phase is executable, so the ordinary
        // continuation is offered; no seam-bound start is.
        if !attempt_command.contains("--attempt") || attempt_command.contains("--seam-id") {
            return Err(format!(
                "attempt status offers no gap-bound continuation: {attempt_command}"
            ));
        }
        let rendered = render_agent_status_json(&build_agent_status_report(&root, &root))?;
        if !rendered.contains("\"resumable\"") {
            return Err(format!("the attempt must be resumable:\n{rendered}"));
        }
        if rendered.contains(&format!("--seam-id {GAP}")) {
            return Err(format!("status names a seam start for a gap:\n{rendered}"));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// #9103: a C2a-era gap marker (no recorded base commit) is readable, and
/// status names a fresh gap-bound start, never an `--phase after` its
/// run would refuse and never a re-resolution of the symbolic base.
#[test]
fn legacy_gap_bound_attempt_status_names_a_fresh_start_not_an_after_phase() -> Result<(), String> {
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeforeRepairAttemptIdentity, BeginRepairAttemptOptions,
        RepairAttemptGapBinding, begin_gap_bound_repair_attempt_with_identity,
        edit_cage_policy_from_packet, write_edit_cage_baseline,
    };
    const GAP: &str = "gap:typescript:typescript_preview:1a2b3c4d";
    let root = unique_agent_status_test_dir("gap-bound-legacy-status");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let result = (|| {
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow)
            .map_err(|err| format!("create {}: {err}", workflow.display()))?;
        let before = workflow.join("before.check-findings.json");
        let packet = workflow.join("gap-repair-packet.json");
        let baseline = workflow.join("attempt-baseline.json");
        write_file(&before, "{}\n")?;
        let packet_text = serde_json::json!({
            "packets": [{
                "seam_id": GAP,
                "allowed_edit_surface": ["test/pricing.test.ts"],
                "forbidden_files": ["src/pricing.ts"]
            }]
        })
        .to_string();
        write_file(&packet, &packet_text)?;
        let policy = edit_cage_policy_from_packet(&packet_text, GAP)?;
        write_edit_cage_baseline(&root, &baseline, &policy)?;
        let identity = BeforeRepairAttemptIdentity::prepare(&root, GAP)?;
        begin_gap_bound_repair_attempt_with_identity(
            BeginRepairAttemptOptions {
                root: &root,
                root_argument: &root,
                seam_id: GAP,
                sources: &[
                    BeforeArtifactSource {
                        role: "before_check_findings",
                        path: &before,
                    },
                    BeforeArtifactSource {
                        role: "agent_packet",
                        path: &packet,
                    },
                    BeforeArtifactSource {
                        role: "edit_cage_baseline",
                        path: &baseline,
                    },
                ],
                expected_repository_head: None,
                next_command_suffix: None,
                store: None,
            },
            &identity,
            RepairAttemptGapBinding {
                base: "HEAD~1".to_string(),
                base_commit: None,
            },
        )?;
        let attempt_id = only_attempt_id(&root, None)?;
        let attempt_report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
        let attempt_command = attempt_report
            .next_action
            .as_ref()
            .map(|next| next.command.clone())
            .unwrap_or_default();
        let report = build_agent_status_report(&root, &root);
        let rendered = render_agent_status_json(&report)?;
        if attempt_command.contains("--phase after")
            || attempt_command.contains("--seam-id")
            || !attempt_command.contains(&format!("--gap-id {GAP} --base"))
            || !attempt_command.ends_with("--phase before")
        {
            return Err(format!(
                "legacy attempt status is not a fresh gap start: {attempt_command}\n{rendered}"
            ));
        }
        if rendered.contains("corrupt_or_unavailable") || rendered.contains("\"resumable\"") {
            return Err(format!(
                "legacy attempt must be readable and not resumable:\n{rendered}"
            ));
        }
        if !rendered.contains("did not record the immutable base commit") {
            return Err(format!("status omits the legacy explanation:\n{rendered}"));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// Normalized JSON is byte-stable: rendering the same report twice, and
/// the inventory discovery document across repeated reads of the same
/// store, produces identical bytes (the inventory is ordered by attempt
/// identity, so directory traversal order cannot leak into output).
#[test]
fn agent_attempt_status_renders_byte_stable_across_repeated_reads() -> Result<(), String> {
    let root = unique_agent_status_test_dir("attempt-status-stable");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let result = (|| {
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        prepare_attempt_fixture(&root, "seam:stable-a")?;
        prepare_attempt_fixture(&root, "seam:stable-b")?;

        let inventory_first = render_agent_status_json(&build_agent_status_report(&root, &root))?;
        let inventory_second = render_agent_status_json(&build_agent_status_report(&root, &root))?;
        if inventory_first != inventory_second {
            return Err("inventory status JSON was not byte-stable across reads".to_string());
        }
        for entry in inventory_repair_attempts_from(&root, None)? {
            let RepairAttemptInventoryEntry::Valid(manifest) = entry else {
                return Err("a fixture attempt was refused".to_string());
            };
            let report =
                build_agent_attempt_status(&root, &root, None, &manifest.repair_attempt_id)?;
            let first = render_agent_attempt_status_json(&report)?;
            let second = render_agent_attempt_status_json(&report)?;
            if first != second {
                return Err(format!(
                    "attempt status JSON was not byte-stable for {}",
                    manifest.repair_attempt_id.as_str()
                ));
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// The published status-class vocabulary stays distinct and matches the
/// spec document, so a refactor cannot silently merge two classes.
#[test]
fn agent_attempt_status_classes_are_distinct_and_documented() {
    let mut sorted = ATTEMPT_STATUS_CLASSES.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        ATTEMPT_STATUS_CLASSES.len(),
        "status classes must not contain duplicates"
    );
    for required in [
        "awaiting_edit",
        "prepared",
        "finished_current",
        "finished_historical",
        "stale",
        "incomparable",
        "failed",
        "limited",
        "corrupt_or_unavailable",
        "legacy_compatibility_only",
    ] {
        assert!(
            ATTEMPT_STATUS_CLASSES.contains(&required),
            "status class `{required}` left the vocabulary"
        );
    }
}

/// Every artifact status reports on must carry an explicit classification
/// for the repair-attempt loop mode, so a newly added artifact cannot
/// silently inherit an all-`true` or all-`false` claim.
#[test]
fn agent_status_every_artifact_has_a_loop_mode_classification() {
    let reported = ARTIFACTS
        .iter()
        .map(|artifact| artifact.name)
        .collect::<Vec<_>>();
    assert_eq!(
        REPAIR_ATTEMPT_SUPERSEDED_ARTIFACTS, reported,
        "each reported artifact needs an explicit active-loop classification"
    );
}

/// Reading the workflow receipt must distinguish a missing file from a
/// malformed one: they are different facts, and only the second makes the
/// receipt's content unreachable.
#[test]
fn agent_status_receipt_read_distinguishes_missing_from_malformed() -> Result<(), String> {
    let root = unique_agent_status_test_dir("receipt-read");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;

    assert_eq!(
        read_workflow_receipt(&root),
        WorkflowReceiptRead::Missing,
        "no receipt file must read as missing"
    );

    write_file(&root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT), "{not json")?;
    assert_eq!(
        read_workflow_receipt(&root),
        WorkflowReceiptRead::Unreadable,
        "a malformed receipt file must read as unreadable, not missing"
    );

    write_file(&root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT), "{}")?;
    match read_workflow_receipt(&root) {
        WorkflowReceiptRead::Parsed(_) => {}
        other => return Err(format!("a valid receipt must parse, got {other:?}")),
    }

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// A read failure that is not simple absence (e.g. the receipt path is a
/// directory, or permissions deny the read) must read as `Unreadable`,
/// never as `Missing` — `Missing` claims the receipt was never issued.
#[test]
fn agent_status_receipt_read_treats_io_errors_as_unreadable() -> Result<(), String> {
    let root = unique_agent_status_test_dir("receipt-read-io-error");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    // A directory at the receipt path makes read_to_string fail with a
    // non-NotFound error on every supported platform.
    std::fs::create_dir_all(root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT))
        .map_err(|err| format!("create receipt-dir: {err}"))?;
    assert_eq!(
        read_workflow_receipt(&root),
        WorkflowReceiptRead::Unreadable,
        "an unreadable receipt path must not be reported as missing"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// A `ready_to_finish` attempt whose workflow receipt file is malformed
/// must report the typed receipt as `Unreadable`, not `NotIssued`: an
/// orchestrator's next-command decision needs "a receipt exists but
/// cannot be read", not "no receipt was ever issued".
#[test]
fn agent_status_ready_to_finish_attempt_reports_unreadable_receipt() -> Result<(), String> {
    let manifest = ready_to_finish_manifest()?;

    assert_eq!(
        attempt_receipt(Path::new("."), &manifest, &WorkflowReceiptRead::Unreadable),
        AgentStatusAttemptReceipt::Unreadable
    );
    assert_eq!(
        attempt_receipt(Path::new("."), &manifest, &WorkflowReceiptRead::Missing),
        AgentStatusAttemptReceipt::NotIssued,
        "a missing receipt file stays not issued"
    );
    let unbound = serde_json::json!({});
    assert_eq!(
        attempt_receipt(
            Path::new("."),
            &manifest,
            &WorkflowReceiptRead::Parsed(unbound)
        ),
        AgentStatusAttemptReceipt::NotIssued,
        "a readable receipt bound to other work stays not issued"
    );

    // The JSON rendering exposes the distinction machine-readably.
    let unreadable = attempt_receipt_json(&AgentStatusAttemptReceipt::Unreadable);
    assert_eq!(unreadable["unreadable"], true);
    assert_eq!(unreadable["issued_for_attempt"], false);
    let not_issued = attempt_receipt_json(&AgentStatusAttemptReceipt::NotIssued);
    assert_eq!(not_issued["unreadable"], false);
    Ok(())
}

/// A finished attempt that never retained `terminal_artifacts` still reads
/// the one-slot compatibility file — but only with valid verify evidence.
/// An exact match backed by the workflow verify document is issued; a
/// receipt bound to another attempt stays superseded and is not
/// reconstructed; a bound receipt whose verdict disagrees with its verify
/// document is unavailable.
#[test]
fn agent_status_legacy_manifest_does_not_reconstruct_a_superseded_receipt() -> Result<(), String> {
    use crate::app::repair_attempt::RepairAttemptAfter;
    use crate::edit_cage::{EditCageVerdict, EditCageVerdictStatus};
    let manifest = ready_to_finish_manifest()?;
    let after = manifest
        .after
        .as_ref()
        .ok_or_else(|| "fixture after missing".to_string())?;
    let other = serde_json::json!({
        "repair_attempt": {
            "attempt_id": "repair-attempt-aaaaaaaaaaaaaaaaaaaaaaaa",
            "after_head": after.repository_head,
            "delta_sha256": after.delta_sha256,
            "packet_sha256": after.packet_sha256
        }
    });
    assert_eq!(
        attempt_receipt(
            Path::new("."),
            &manifest,
            &WorkflowReceiptRead::Parsed(other)
        ),
        AgentStatusAttemptReceipt::Superseded {
            by_attempt_id: "repair-attempt-aaaaaaaaaaaaaaaaaaaaaaaa".to_string()
        }
    );
    let superseded = attempt_receipt_json(&AgentStatusAttemptReceipt::Superseded {
        by_attempt_id: "repair-attempt-aaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
    });
    assert_eq!(superseded["issued_for_attempt"], false);
    assert_eq!(superseded["unavailable"], false);
    assert_eq!(
        superseded["superseded_by"],
        "repair-attempt-aaaaaaaaaaaaaaaaaaaaaaaa"
    );

    // The issued half needs a real finished attempt: a synthetic manifest
    // carries no retained before snapshot to bind the verify document to.
    // The manifest below is legacy-shaped (no `terminal_artifacts`) with
    // a compliant after verdict attached in memory.
    let root = unique_agent_status_test_dir("legacy-issued");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    run_git(&root, &["init"])?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    run_git(&root, &["config", "user.name", "RIPR Test"])?;
    write_file(&root.join("README.md"), "# test\n")?;
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    prepare_attempt_fixture(&root, "seam:legacy")?;
    let attempt_id = only_attempt_id(&root, None)?;
    let stored = load_repair_attempt_manifest_from(&root, None, &attempt_id)?;
    let mut legacy = stored.clone();
    legacy.state = RepairAttemptState::ReadyToFinish;
    legacy.after = Some(RepairAttemptAfter {
        attempt_id: legacy.repair_attempt_id.clone(),
        repository_head: stored.repository_head.clone(),
        delta_sha256: "sha256:fixture-delta".to_string(),
        delta_binding: None,
        receipt_projection_predecessor: None,
        focused_result: None,
        packet_sha256: "sha256:fixture-packet".to_string(),
        line_ending_only_paths: Vec::new(),
        current: true,
        verdict: EditCageVerdict {
            status: EditCageVerdictStatus::Compliant,
            changed_paths: vec!["tests/target.rs".to_string()],
            violations: Vec::new(),
        },
    });
    // The issued half needs a genuinely canonical pair: mint the
    // verify from real before/after snapshots so canonical admission
    // admits it. A fabricated pair with no evaluable basis reads
    // unavailable now (missing-basis pairs stay unconfirmed).
    write_file(&root.join("tests/target.rs"), "// focused test\n")?;
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
    let after_path = root.join("target/ripr/workflow/after.json");
    let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        &root,
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            "seam:legacy",
            "predicate_boundary",
            "src/lib.rs",
            1,
            "weakly_gripped",
        )]),
    )?;
    write_file(&after_path, &after_snapshot)?;
    let retained_before = root.join(
        &crate::app::repair_attempt::find_manifest_artifact_by_role(&legacy, "before_snapshot")
            .ok_or_else(|| "fixture manifest has no before_snapshot".to_string())?
            .path,
    );
    let verify = crate::testing::verify_fixture::mint_canonical_verify(
        &root,
        &retained_before,
        &after_path,
    )?;
    let verify_bytes = verify.into_bytes();
    let digest = {
        use sha2::Digest;
        let sum = sha2::Sha256::digest(&verify_bytes);
        let mut rendered = String::from("sha256:");
        for byte in sum {
            rendered.push_str(&format!("{byte:02x}"));
        }
        rendered
    };
    let receipt_bytes =
        crate::testing::verify_fixture::mint_bound_receipt(&legacy, "unchanged", &digest)?;
    write_file(
        &root.join(WORKFLOW_AGENT_VERIFY_ARTIFACT),
        std::str::from_utf8(&verify_bytes).map_err(|err| format!("verify not UTF-8: {err}"))?,
    )?;
    let matching: Value = serde_json::from_slice(&receipt_bytes)
        .map_err(|err| format!("parse matching receipt: {err}"))?;
    match attempt_receipt(&root, &legacy, &WorkflowReceiptRead::Parsed(matching)) {
        AgentStatusAttemptReceipt::Issued { path, .. } => {
            assert_eq!(path, WORKFLOW_AGENT_RECEIPT_ARTIFACT);
        }
        other => {
            return Err(format!(
                "an exact matching legacy receipt must stay issued, not {other:?}"
            ));
        }
    }
    // A bound receipt whose verdict disagrees with its verify document
    // is unavailable, never issued.
    let mut forged: Value = serde_json::from_slice(&receipt_bytes)
        .map_err(|err| format!("parse forged receipt: {err}"))?;
    forged["seam"]["change"] = Value::String("improved".to_string());
    match attempt_receipt(&root, &legacy, &WorkflowReceiptRead::Parsed(forged)) {
        AgentStatusAttemptReceipt::Unavailable { .. } => {}
        other => {
            return Err(format!(
                "a legacy receipt with a forged verdict must be unavailable, not {other:?}"
            ));
        }
    }
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn gap_bound_attempt_without_retained_receipt_never_reads_the_shared_receipt() -> Result<(), String>
{
    let root = std::env::temp_dir().join(format!("ripr-gap-receipt-{}", std::process::id()));
    let mut manifest = ready_to_finish_manifest()?;
    manifest.gap_binding = Some(crate::app::repair_attempt::RepairAttemptGapBinding {
        base: "HEAD~1".to_string(),
        base_commit: Some("a".repeat(40)),
    });
    // Unreadable and other-attempt shared receipts would surface as
    // `Unreadable` / `Superseded` through the legacy path; a gap-bound
    // attempt must ignore both and stay `NotIssued`.
    let other_attempt = WorkflowReceiptRead::Parsed(serde_json::json!({
        "repair_attempt": {"attempt_id": "repair-attempt-ffffffffffffffffffffffff"}
    }));
    for (label, shared) in [
        ("unreadable", WorkflowReceiptRead::Unreadable),
        ("other_attempt", other_attempt),
    ] {
        match attempt_receipt(&root, &manifest, &shared) {
            AgentStatusAttemptReceipt::NotIssued => {}
            other => {
                return Err(format!(
                    "{label}: a gap-bound attempt must be NotIssued, got {other:?}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn legacy_gap_attempt_restart_names_the_missing_base_commit() -> Result<(), String> {
    let mut manifest = canonical_test_manifest(RepairAttemptState::AwaitingEdit)?;
    manifest.gap_binding = Some(crate::app::repair_attempt::RepairAttemptGapBinding {
        base: "HEAD~1".to_string(),
        base_commit: None,
    });
    let view = synthetic_attempt("a", "seam", "prepared_at_other_head", None);
    let command =
        restart_attempt_command(&manifest, &view, "stale", "root", "manifest", "--store x")
            .ok_or("no restart command")?;
    if !command
        .reason
        .contains("did not record the immutable base commit")
        || command.reason.contains("another HEAD")
    {
        return Err(format!("unexpected reason: {}", command.reason));
    }
    Ok(())
}

/// #13203: an accepted, trust-bound focused finish is recoverable only while
/// nothing exists at the apply-record compatibility path, so status offers
/// the same-result retry only then and the new-attempt route otherwise.
#[test]
fn trust_bound_focused_retry_is_withheld_when_the_apply_record_path_is_occupied()
-> Result<(), String> {
    use crate::app::repair_attempt::{FocusedReceiptEvaluation, PendingFocusedResult};
    use sha2::{Digest, Sha256};
    let digest = |bytes: &[u8]| {
        let mut rendered = String::from("sha256:");
        for byte in Sha256::digest(bytes) {
            rendered.push_str(&format!("{byte:02x}"));
        }
        rendered
    };
    let root = unique_agent_status_test_dir("trust-apply-occupied");
    let receipt = b"{\"receipt\":true}\n";
    let verify = b"{\"verify\":true}\n";
    write_file(
        &root.join(crate::agent::loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT),
        std::str::from_utf8(receipt).map_err(|error| error.to_string())?,
    )?;
    write_file(
        &root.join(crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT),
        std::str::from_utf8(verify).map_err(|error| error.to_string())?,
    )?;
    let mut manifest = ready_to_finish_manifest()?;
    if let Some(after) = manifest.after.as_mut() {
        after.focused_result = Some(PendingFocusedResult {
            record: "{}".to_string(),
            custody: "test".to_string(),
            receipt_protocol: Some("durable-v1".to_string()),
        });
    }
    manifest.focused_receipt_evaluation = Some(FocusedReceiptEvaluation::Accepted {
        receipt_sha256: digest(receipt),
        verify_sha256: digest(verify),
    });
    // Without a trust binding the occupied path is irrelevant.
    let apply = root.join(crate::app::python_repair_binding::APPLY_RECORD_COMPAT_PATH);
    write_file(&apply, "{\"earlier\":true}\n")?;
    let untrusted = focused_receipt_recovery(&root, &manifest);
    assert!(
        untrusted.is_some_and(|recovery| recovery.retry_same_result),
        "{untrusted:?}"
    );
    manifest
        .artifacts
        .push(crate::app::repair_attempt::RepairAttemptArtifact {
            role: crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE.to_string(),
            path: "target/ripr/repair-attempts/x/artifacts/binding.json".to_string(),
            sha256: "sha256:binding".to_string(),
            bytes: 1,
        });
    let occupied = focused_receipt_recovery(&root, &manifest);
    assert!(
        occupied.is_some_and(|recovery| !recovery.retry_same_result
            && recovery
                .limitation
                .contains("apply record path is already occupied")),
        "{occupied:?}"
    );
    std::fs::remove_file(&apply).map_err(|error| error.to_string())?;
    let free = focused_receipt_recovery(&root, &manifest);
    assert!(
        free.is_some_and(|recovery| recovery.retry_same_result),
        "{free:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

fn ready_to_finish_manifest() -> Result<RepairAttemptManifest, String> {
    use crate::app::repair_attempt::{RepairAttemptAfter, RepairAttemptId};
    use crate::edit_cage::{EditCageVerdict, EditCageVerdictStatus};
    let attempt_id = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")
        .map_err(|err| format!("parse attempt id: {err}"))?;
    let schema_version = crate::app::repair_attempt::REPAIR_ATTEMPT_SCHEMA_VERSION;
    let head = "0123456789abcdef0123456789abcdef01234567".to_string();
    Ok(RepairAttemptManifest {
        schema_version: schema_version.to_string(),
        kind: "repair_attempt".to_string(),
        repair_attempt_id: attempt_id.clone(),
        state: RepairAttemptState::ReadyToFinish,
        root: ".".to_string(),
        repository_head: head.clone(),
        producer_version: "test".to_string(),
        seam_id: "seam-a".to_string(),
        gap_binding: None,
        created_unix_ms: 0,
        artifacts: Vec::new(),
        next_command: "ripr agent repair --root . --seam-id seam-a --phase after".to_string(),
        limitations: Vec::new(),
        non_claims: Vec::new(),
        after: Some(RepairAttemptAfter {
            attempt_id,
            repository_head: head,
            delta_sha256: "sha256:delta".to_string(),
            delta_binding: None,
            receipt_projection_predecessor: None,
            focused_result: None,
            packet_sha256: "sha256:packet".to_string(),
            line_ending_only_paths: Vec::new(),
            current: true,
            verdict: EditCageVerdict {
                status: EditCageVerdictStatus::Compliant,
                changed_paths: vec!["tests/target.rs".to_string()],
                violations: Vec::new(),
            },
        }),
        focused_receipt_evaluation: None,
        last_after_refusal: None,
        after_refusal_count: 0,
        after_refusal_history: Vec::new(),
        terminal_artifacts: Vec::new(),
        store: None,
    })
}

fn run_git(root: &Path, args: &[&str]) -> Result<(), String> {
    crate::testing::fixture_git::fixture_git_ok(root, args)
}

/// Publishes one real repair attempt the way the before phase does, so
/// status reads a trusted attempt directory rather than a synthetic one.
fn prepare_attempt_fixture(root: &Path, seam_id: &str) -> Result<(), String> {
    prepare_attempt_fixture_in(root, seam_id, None)
}

fn prepare_attempt_fixture_in(
    root: &Path,
    seam_id: &str,
    store: Option<&Path>,
) -> Result<(), String> {
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeginRepairAttemptOptions, begin_repair_attempt_with,
        edit_cage_policy_from_packet, write_edit_cage_baseline,
    };
    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow)
        .map_err(|err| format!("create {}: {err}", workflow.display()))?;
    // The selected external test file is pure-insertion confined (#8710),
    // so the baseline needs it committed and clean at HEAD.
    if !root.join("tests/target.rs").exists() {
        write_file(&root.join("tests/target.rs"), "#[test]\nfn existing() {}\n")?;
        run_git(root, &["add", "tests/target.rs"])?;
        run_git(
            root,
            &["commit", "--no-gpg-sign", "-m", "baseline external test"],
        )?;
    }
    let before = workflow.join("before-status-honesty.json");
    let packet = workflow.join("packet-status-honesty.json");
    let baseline = workflow.join("baseline-status-honesty.json");
    // Evidence-grade before snapshot: legacy receipt reads bind the
    // verify document to its recomputed content commitment.
    let before_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root,
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            seam_id,
            "predicate_boundary",
            "src/lib.rs",
            1,
            "weakly_gripped",
        )]),
    )?;
    write_file(&before, &before_snapshot)?;
    let packet_text = serde_json::json!({
        "seam_id": seam_id,
        "allowed_edit_surface": ["tests/target.rs"],
        "forbidden_files": []
    })
    .to_string();
    write_file(&packet, &packet_text)?;
    let policy = edit_cage_policy_from_packet(&packet_text, seam_id)?;
    write_edit_cage_baseline(root, &baseline, &policy)?;
    begin_repair_attempt_with(BeginRepairAttemptOptions {
        root,
        root_argument: root,
        seam_id,
        sources: &[
            BeforeArtifactSource {
                role: "before_snapshot",
                path: &before,
            },
            BeforeArtifactSource {
                role: "agent_packet",
                path: &packet,
            },
            BeforeArtifactSource {
                role: "edit_cage_baseline",
                path: &baseline,
            },
        ],
        expected_repository_head: None,
        next_command_suffix: None,
        store,
    })?;
    Ok(())
}

/// The single prepared attempt's ID, for tests that select it exactly.
fn only_attempt_id(root: &Path, store: Option<&Path>) -> Result<RepairAttemptId, String> {
    let entries = inventory_repair_attempts_from(root, store)?;
    match entries.as_slice() {
        [RepairAttemptInventoryEntry::Valid(manifest)] => Ok(manifest.repair_attempt_id.clone()),
        other => Err(format!("expected exactly one valid attempt, got {other:?}")),
    }
}

#[test]
fn agent_status_reports_complete_when_all_artifacts_are_present() -> Result<(), String> {
    let root = unique_agent_status_test_dir("complete");
    write_file(&root.join(WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT), "{}")?;
    write_file(&root.join(WORKFLOW_AFTER_SNAPSHOT_ARTIFACT), "{}")?;
    write_file(&root.join(WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT), "{}")?;
    write_file(&root.join(WORKFLOW_AGENT_BRIEF_ARTIFACT), "{}")?;
    write_file(&root.join(WORKFLOW_AGENT_PACKET_ARTIFACT), "{}")?;
    write_file(
        &root.join(WORKFLOW_AGENT_VERIFY_ARTIFACT),
        r#"{
  "changed_seams": [],
  "unchanged_seams": [{"seam_id": "from-verify"}],
  "new_gaps": [],
  "resolved_gaps": []
}"#,
    )?;
    write_file(
        &root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
        r#"{"seam":{"seam_id":"from-receipt"}}"#,
    )?;

    let report = build_agent_status_report(&root, Path::new("."));
    let rendered = render_agent_status_json(&report)?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse status JSON: {err}"))?;

    assert_eq!(value["status"], "complete");
    assert_eq!(value["seam"]["seam_id"], "from-receipt");
    assert_eq!(value["seam"]["source"], "agent_receipt");
    assert_eq!(value["missing_commands"].as_array().map(Vec::len), Some(0));
    assert_eq!(value["next_command"], Value::Null);
    assert_eq!(
        value["artifacts"][0]["state"],
        serde_json::Value::String("present".to_string())
    );
    assert!(value["artifacts"][0]["bytes"].as_u64().is_some());
    assert!(value["artifacts"][0]["modified_unix_ms"].as_u64().is_some());

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #10696 review: the artifact table is hidden only while nothing has
/// started; one present artifact brings it (and the `Seam:` line) back.
#[test]
fn agent_status_markdown_keeps_artifact_table_once_an_artifact_exists() -> Result<(), String> {
    let root = unique_agent_status_test_dir("table-returns");
    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow).map_err(|err| format!("create workflow: {err}"))?;
    std::fs::write(workflow.join("before.repo-exposure.json"), "{}")
        .map_err(|err| format!("write artifact: {err}"))?;

    let report = build_agent_status_report(&root, Path::new("."));
    let rendered = render_agent_status_markdown(&report);

    assert!(!rendered.contains("No repair in progress."), "{rendered}");
    assert!(rendered.contains("Seam: unknown"), "{rendered}");
    assert!(
        rendered.contains("| before snapshot | present |"),
        "{rendered}"
    );

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn agent_status_markdown_names_next_command_and_limits() -> Result<(), String> {
    let root = unique_agent_status_test_dir("markdown");
    // #11395: status withholds the pilot route for a root pilot would refuse.
    write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;

    let report = build_agent_status_report(&root, Path::new("."));
    let rendered = render_agent_status_markdown(&report);

    assert!(rendered.contains("# RIPR Agent Status"));
    assert!(rendered.contains("Status: incomplete"));
    // #10696: nothing has run yet, so no table of `missing` rows.
    assert!(rendered.contains("No repair in progress."), "{rendered}");
    assert!(!rendered.contains("| before snapshot |"), "{rendered}");
    assert!(!rendered.contains("Seam: unknown"), "{rendered}");
    assert!(rendered.contains("## Next Command"));
    assert!(rendered.contains(&pilot_select_command(&bound_root("."))));
    assert!(rendered.contains("No runtime mutation execution."));
    assert!(rendered.contains("No generated tests."));

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #3906 (F60-2): a next command that needs a snapshot taken after the
/// focused test edit carries the post-edit note; any other command does
/// not. The labeller is checked over every loop step on constructed
/// commands, so the contract does not depend on which step status routes
/// a given artifact set to.
#[test]
fn agent_status_command_labels_only_post_edit_steps() {
    let command = |step: &str| AgentStatusCommand {
        step: step.to_string(),
        artifact: "target/ripr/workflow/x.json".to_string(),
        reason: format!("{step} is missing"),
        command: format!("ripr {step}"),
    };
    for step in AFTER_TEST_EDIT_STEPS {
        assert!(command(step).runs_after_test_edit(), "{step}");
    }
    // Pre-edit loop steps, and the routes a status that reads repair
    // attempts or pilot may select instead (#3931): none is post-edit.
    for step in [
        "before_snapshot",
        "agent_start",
        "agent_brief",
        "agent_packet",
        "select_seam",
        "repair_attempt_before",
        "repair_attempt_after",
    ] {
        assert!(!command(step).runs_after_test_edit(), "{step}");
    }
}

/// #3906 (F60-2): the rendered Next Command places the post-edit note
/// between the reason and the command when, and only when, that command
/// runs after the test edit. The before-side fixture names its seam in
/// the packet and keeps the workflow directory, so the after snapshot is
/// the next step whether status reads only the artifact loop or also
/// repair attempts and pilot (#3931); an empty root's next command is a
/// pre-edit step in both.
#[test]
fn agent_status_markdown_labels_post_edit_next_commands() -> Result<(), String> {
    let empty = unique_agent_status_test_dir("markdown-before-side-missing");
    std::fs::create_dir_all(&empty).map_err(|err| format!("create root: {err}"))?;
    let report = build_agent_status_report(&empty, Path::new("."));
    let rendered = render_agent_status_markdown(&report);
    assert!(rendered.contains("## Next Command"), "{rendered}");
    assert!(!rendered.contains(AFTER_TEST_EDIT_NOTE), "{rendered}");
    std::fs::remove_dir_all(&empty).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_agent_status_test_dir("markdown-before-side-present");
    write_file(&root.join(WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT), "{}")?;
    write_file(
        &root.join(WORKFLOW_AGENT_PACKET_ARTIFACT),
        r#"{"packets":[{"seam_id":"seam-a"}]}"#,
    )?;
    write_file(&root.join(WORKFLOW_AGENT_BRIEF_ARTIFACT), "{}")?;
    let report = build_agent_status_report(&root, Path::new("."));
    let steps = report
        .missing_commands
        .iter()
        .map(|command| (command.step.as_str(), command.runs_after_test_edit()))
        .collect::<Vec<_>>();
    assert_eq!(
        steps,
        vec![
            ("after_snapshot", true),
            ("analysis_outcome", true),
            ("agent_verify", true),
            ("agent_receipt", true),
        ]
    );
    let rendered = render_agent_status_markdown(&report);
    let reason = rendered
        .find("after snapshot artifact is missing")
        .ok_or_else(|| format!("next-command reason missing:\n{rendered}"))?;
    let note = rendered
        .find(AFTER_TEST_EDIT_NOTE)
        .ok_or_else(|| format!("post-edit note missing:\n{rendered}"))?;
    let fence = rendered
        .find(&format!(
            "```bash\n{}\n```",
            check_repo_exposure_command(
                &bound_root("."),
                "draft",
                WORKFLOW_AFTER_SNAPSHOT_ARTIFACT
            )
        ))
        .ok_or_else(|| format!("after-snapshot command missing:\n{rendered}"))?;
    assert!(reason < note && note < fence, "{rendered}");

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// The agent-status Next Command block must offer both shells (#2628): the
/// bash fence stays byte-identical, the PowerShell fence derives through
/// the shared `powershell_command` translation (redirect becomes a UTF-8
/// .NET write; the quoted root survives as a single-quoted literal), and
/// the cmd.exe boundary is stated.
#[test]
fn agent_status_markdown_next_command_offers_powershell_variant() -> Result<(), String> {
    let root = unique_agent_status_test_dir("markdown-powershell");
    // A known seam and an existing workflow directory keep the legacy
    // redirect route selected, which is the translation this pins.
    write_file(
        &root.join(WORKFLOW_AGENT_PACKET_ARTIFACT),
        r#"{"packets":[{"seam_id":"seam-a"}]}"#,
    )?;

    let report = build_agent_status_report(&root, Path::new("repo root"));
    let rendered = render_agent_status_markdown(&report);

    // Issue #3872: the next-command redirect anchors at the resolved
    // --root, so both presented forms build from the same builder output
    // (the anchor math itself is pinned in loop_commands tests).
    let next = check_repo_exposure_command(
        &bound_root("repo root"),
        "draft",
        WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
    );
    let bash_form = format!("```bash\n{next}\n```\n");
    assert!(
        rendered.contains(bash_form.as_str()),
        "bash next command drifted:\n{rendered}"
    );
    let powershell_form = format!(
        "```powershell\n{}\n```\n",
        crate::output::markdown::powershell_command(&next)
            .ok_or_else(|| "redirect commands gain a powershell variant".to_string())?
    );
    assert!(
        rendered.contains(powershell_form.as_str()),
        "powershell next command missing or drifted:\n{rendered}"
    );
    let bash_fence = rendered
        .find(bash_form.as_str())
        .ok_or_else(|| format!("bash fence must exist: {rendered}"))?;
    let powershell_fence = rendered
        .find(powershell_form.as_str())
        .ok_or_else(|| format!("powershell fence must exist: {rendered}"))?;
    assert!(
        bash_fence < powershell_fence,
        "bash form must be presented before the PowerShell variant"
    );
    // Host-aware shell boundary (#7729): off Windows the disclosure
    // states cmd.exe is unsupported; on Windows the commands are
    // double-quoted for the Windows console, so the disclosure names
    // the consoles they paste into instead.
    let boundary_disclosed = if cfg!(windows) {
        rendered.contains("Windows console")
    } else {
        rendered.contains("cmd.exe is not supported.")
    };
    assert!(
        boundary_disclosed,
        "next command presentation must state the host shell boundary:\n{rendered}"
    );

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #13242: plain `ripr status` is the quickstart's polling surface, so the
/// default markdown render must not repeat the full shell-quoting essay on
/// every poll. The one-line note keeps the host boundary claim and names
/// the `-v`/`--verbose` route to the full disclosure; the command fence
/// and its per-command PowerShell variant are unchanged.
#[test]
fn agent_status_markdown_poll_note_stays_short_and_points_at_verbose() -> Result<(), String> {
    let root = unique_agent_status_test_dir("markdown-poll-note");
    write_file(
        &root.join(WORKFLOW_AGENT_PACKET_ARTIFACT),
        r#"{"packets":[{"seam_id":"seam-a"}]}"#,
    )?;

    let report = build_agent_status_report(&root, Path::new("repo root"));
    let rendered = render_agent_status_markdown(&report);

    // The full essay markers are gone from the default poll surface.
    assert!(
        !rendered.contains("WSL bash is not a drop-in substitute"),
        "full essay must not repeat on the polling surface:\n{rendered}"
    );
    // The one-line note replaces them and names the verbose route.
    let note = crate::output::markdown::status_poll_shell_note(cfg!(windows));
    assert!(rendered.contains(note.trim_end()), "{rendered}");
    assert!(
        rendered.contains("`-v`/`--verbose`"),
        "route to the full disclosure missing:\n{rendered}"
    );
    // Host boundary claim survives, pinned like the variant test above.
    let boundary = if cfg!(windows) {
        "Windows console"
    } else {
        "cmd.exe is not supported."
    };
    assert!(
        rendered.contains(boundary),
        "host shell boundary claim lost:\n{rendered}"
    );
    // The command presentation itself is untouched.
    let next = check_repo_exposure_command(
        &bound_root("repo root"),
        "draft",
        WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
    );
    assert!(
        rendered.contains(&format!("```bash\n{next}\n```")),
        "bash fence must survive:\n{rendered}"
    );
    assert!(
        rendered.contains("```powershell\n"),
        "per-command PowerShell variant must survive:\n{rendered}"
    );

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn agent_status_recovers_seam_id_from_receipt() -> Result<(), String> {
    let root = unique_agent_status_test_dir("receipt");
    write_file(
        &root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
        r#"{"seam":{"seam_id":"67fc764ba37d77bd"}}"#,
    )?;

    let report = build_agent_status_report(&root, Path::new("repo root"));
    let seam = report
        .seam
        .as_ref()
        .ok_or_else(|| "expected recovered seam".to_string())?;

    assert_eq!(seam.seam_id, "67fc764ba37d77bd");
    assert_eq!(seam.source, "agent_receipt");
    assert!(report.missing_commands.iter().any(|command| {
        command.step == "agent_packet"
            && command.command
                == agent_packet_command(
                    &bound_root("repo root"),
                    "67fc764ba37d77bd",
                    WORKFLOW_AGENT_PACKET_ARTIFACT,
                )
    }));

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn agent_status_warns_for_malformed_present_json() -> Result<(), String> {
    let root = unique_agent_status_test_dir("malformed");
    write_file(&root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT), "{not json")?;

    let report = build_agent_status_report(&root, Path::new("."));

    assert!(report.seam.is_none());
    assert!(report.warnings.iter().any(|warning| {
        warning.kind == "artifact_json_unreadable" && warning.artifact == "agent_receipt"
    }));

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn agent_status_recovers_seam_id_from_verify_packet_or_brief() {
    let verify: Value = serde_json::json!({
        "changed_seams": [],
        "unchanged_seams": [{"seam_id": "from-verify"}],
        "new_gaps": [],
        "resolved_gaps": []
    });
    let packet: Value = serde_json::json!({
        "packets": [{"seam_id": "from-packet"}]
    });
    let brief: Value = serde_json::json!({
        "working_set": {"seam_id": "from-brief"},
        "top_seams": [{"seam_id": "from-top-seam"}]
    });

    assert_eq!(
        seam_id_from_source(&verify, "agent_verify"),
        Some("from-verify".to_string())
    );
    assert_eq!(
        seam_id_from_source(&packet, "agent_packet"),
        Some("from-packet".to_string())
    );
    assert_eq!(
        seam_id_from_source(&brief, "agent_brief"),
        Some("from-brief".to_string())
    );
}

#[test]
fn agent_status_recovers_brief_top_seam_without_working_set_seam() {
    let brief: Value = serde_json::json!({
        "working_set": {"seam_id": null},
        "top_seams": [{"seam_id": "from-top-seam"}]
    });

    assert_eq!(
        seam_id_from_source(&brief, "agent_brief"),
        Some("from-top-seam".to_string())
    );
}

#[test]
fn agent_status_warns_when_verify_or_receipt_look_stale() {
    let early = UNIX_EPOCH + Duration::from_secs(1);
    let middle = UNIX_EPOCH + Duration::from_secs(2);
    let late = UNIX_EPOCH + Duration::from_secs(3);
    let warnings = stale_warnings(&[
        artifact("before_snapshot", true, Some(late)),
        artifact("after_snapshot", true, Some(late)),
        artifact("agent_verify", true, Some(middle)),
        artifact("agent_receipt", true, Some(early)),
    ]);

    assert_eq!(warnings.len(), 3);
    assert!(warnings.iter().any(|warning| {
        warning.artifact == "agent_verify"
            && warning.message.contains("older than the before snapshot")
    }));
    assert!(warnings.iter().any(|warning| {
        warning.artifact == "agent_receipt" && warning.message.contains("older than agent verify")
    }));
}

#[test]
fn agent_status_warns_when_before_snapshot_is_newer_than_after() {
    let after = UNIX_EPOCH + Duration::from_secs(2);
    let before = UNIX_EPOCH + Duration::from_secs(3);
    let completed = UNIX_EPOCH + Duration::from_secs(4);
    let warnings = stale_warnings(&[
        artifact("before_snapshot", true, Some(before)),
        artifact("after_snapshot", true, Some(after)),
        artifact("agent_verify", true, Some(completed)),
        artifact("agent_receipt", true, Some(completed)),
    ]);

    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].artifact, "before_snapshot");
    assert!(
        warnings[0]
            .message
            .contains("before snapshot is newer than after snapshot")
    );
}

fn synthetic_attempt(
    id: &str,
    seam: &str,
    disposition: &'static str,
    command: Option<&str>,
) -> AgentStatusRepairAttempt {
    AgentStatusRepairAttempt {
        attempt_id: id.to_string(),
        seam_id: seam.to_string(),
        gap_base: None,
        legacy_gap_binding: false,
        state: "failed",
        head_current: Some(true),
        disposition,
        baseline: RepairAttemptBaselineReading::Unambiguous,
        manifest: format!("{REPAIR_ATTEMPT_DIRECTORY}/{id}/attempt.json"),
        command: command.map(str::to_string),
        start_withheld: false,
        evidence_head: "0123456789abcdef0123456789abcdef01234567".to_string(),
        receipt: AgentStatusAttemptReceipt::NotApplicable,
        last_after_refusal: None,
        diverged_recovery: None,
        focused_recovery: None,
    }
}

#[test]
fn agent_status_refuses_to_choose_between_open_seams() -> Result<(), String> {
    let root = unique_agent_status_test_dir("open-seams");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let attempts = vec![
        synthetic_attempt("a", "seam-a", "ended", Some("restart a")),
        synthetic_attempt("b", "seam-b", "ended", Some("restart b")),
    ];
    let mut warnings = Vec::new();
    let next = select_next_command(
        ".",
        None,
        Some(&attempts),
        &[],
        &mut warnings,
        StoreFollowUp {
            locator: REPAIR_ATTEMPT_DIRECTORY,
            flag: "",
        },
        &RepairStartGate::new(&root),
    );
    assert_eq!(next, None);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].kind, "multiple_open_repair_seams");
    assert!(warnings[0].message.contains("--seam-id seam-a"));
    assert!(warnings[0].message.contains("--seam-id seam-b"));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

fn inventory_store() -> StoreFollowUp<'static> {
    StoreFollowUp {
        locator: REPAIR_ATTEMPT_DIRECTORY,
        flag: "",
    }
}

/// #6986 inventory slice: the inventory's choose-vs-continue refusal
/// follows the canonical decision for each state, and the render keeps
/// its per-surface prose.
#[test]
fn inventory_render_follows_the_canonical_decision() -> Result<(), String> {
    let root = unique_agent_status_test_dir("inventory-canonical");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let one = synthetic_attempt("a", "seam-a", "resumable", Some("after a"));
    let two = synthetic_attempt("b", "seam-b", "resumable", Some("after b"));

    // Several resumable attempts: the decision is a choice, the render
    // refuses to pick one and names every after command.
    let gate = RepairStartGate::new(&root);
    let decision =
        canonical_next_action_for_inventory(".", &inventory_store(), &[&one, &two], &[], &gate)?;
    assert_eq!(decision.action_class(), NextActionClass::ChooseAttempt);
    let mut warnings = Vec::new();
    let next = select_next_command(
        ".",
        None,
        Some(&vec![one.clone(), two.clone()]),
        &[],
        &mut warnings,
        inventory_store(),
        &RepairStartGate::new(&root),
    );
    assert_eq!(next, None);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].kind, "ambiguous_repair_attempts");
    assert!(warnings[0].message.contains("`after a`"));
    assert!(warnings[0].message.contains("`after b`"));

    // One resumable attempt: the decision binds it and awaits its edit,
    // and the render offers that attempt's recorded after command.
    let gate = RepairStartGate::new(&root);
    let decision =
        canonical_next_action_for_inventory(".", &inventory_store(), &[&one], &[], &gate)?;
    assert_eq!(
        decision.action_class(),
        NextActionClass::SatisfyPrerequisite
    );
    assert_eq!(decision.subject().item.as_deref(), Some("seam-a"));
    let mut warnings = Vec::new();
    let next = select_next_command(
        ".",
        None,
        Some(&vec![one.clone()]),
        &[],
        &mut warnings,
        inventory_store(),
        &RepairStartGate::new(&root),
    )
    .ok_or_else(|| "one resumable attempt must name its after command".to_string())?;
    assert_eq!(next.step, "repair_attempt_after");
    assert_eq!(next.command, "after a");
    assert!(warnings.is_empty(), "{warnings:?}");

    // Several open seams: the decision is an item choice.
    let gate = RepairStartGate::new(&root);
    let decision = canonical_next_action_for_inventory(
        ".",
        &inventory_store(),
        &[],
        &["seam-a", "seam-b"],
        &gate,
    )?;
    assert_eq!(decision.action_class(), NextActionClass::ChooseItem);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// When the projection cannot be built (an unbound root), the shared
/// count fallback keeps the same refusal and the same continue.
#[test]
fn inventory_render_falls_back_when_the_projection_cannot_be_built() -> Result<(), String> {
    let root = unique_agent_status_test_dir("inventory-fallback");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let one = synthetic_attempt("a", "seam-a", "resumable", Some("after a"));
    let two = synthetic_attempt("b", "seam-b", "resumable", Some("after b"));
    let gate = RepairStartGate::new(&root);
    assert!(
        canonical_next_action_for_inventory("", &inventory_store(), &[&one], &[], &gate).is_err(),
        "an unbound root must not produce a decision"
    );
    let mut warnings = Vec::new();
    let next = select_next_command(
        "",
        None,
        Some(&vec![one.clone(), two.clone()]),
        &[],
        &mut warnings,
        inventory_store(),
        &RepairStartGate::new(&root),
    );
    assert_eq!(next, None);
    assert_eq!(warnings[0].kind, "ambiguous_repair_attempts");
    let mut warnings = Vec::new();
    let next = select_next_command(
        "",
        None,
        Some(&vec![one]),
        &[],
        &mut warnings,
        inventory_store(),
        &RepairStartGate::new(&root),
    )
    .ok_or_else(|| "fallback must still continue one resumable attempt".to_string())?;
    assert_eq!(next.command, "after a");
    let open = vec![
        synthetic_attempt("c", "seam-c", "ended", Some("restart c")),
        synthetic_attempt("d", "seam-d", "ended", Some("restart d")),
    ];
    let mut warnings = Vec::new();
    let next = select_next_command(
        "",
        None,
        Some(&open),
        &[],
        &mut warnings,
        inventory_store(),
        &RepairStartGate::new(&root),
    );
    assert_eq!(next, None);
    assert_eq!(warnings[0].kind, "multiple_open_repair_seams");
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// Control 9 for the inventory surface: the inventory report has no
/// canonical JSON field, so the human and JSON projections of the one
/// inventory DTO are pinned directly and must name the same class and
/// candidates.
#[test]
fn inventory_decision_human_and_json_agree_from_one_dto() -> Result<(), String> {
    let root = unique_agent_status_test_dir("inventory-dto-agree");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let one = synthetic_attempt("a", "seam-a", "resumable", Some("after a"));
    let two = synthetic_attempt("b", "seam-b", "resumable", Some("after b"));
    let gate = RepairStartGate::new(&root);
    let decision =
        canonical_next_action_for_inventory(".", &inventory_store(), &[&one, &two], &[], &gate)?;
    let json = crate::output::next_action::render_next_action_json_value(&decision);
    let human = crate::output::next_action::render_next_action_human(&decision);
    assert_eq!(json["action_class"], "choose_attempt");
    assert!(human.contains("next action: choose_attempt"), "{human}");
    assert_eq!(json["stop"]["total"], 2);
    let candidates = json["stop"]["candidates"]
        .as_array()
        .ok_or_else(|| format!("candidates missing: {json}"))?;
    assert_eq!(candidates.len(), 2);
    for candidate in candidates {
        let id = candidate
            .as_str()
            .ok_or_else(|| format!("candidate not a string: {candidate}"))?;
        assert!(human.contains(id), "human lost candidate {id}: {human}");
    }
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #9006: open-seam inventory decisions carry file:line labels beside seam
/// ids in the canonical select_item stop.
#[test]
fn inventory_select_item_stop_labels_open_seams_from_the_gate() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    let root = unique_agent_status_test_dir("inventory-select-item-labels");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let first = crate::app::task_first::tests::gate_entry(SeamGripClass::Ungripped, Vec::new());
    let second = crate::app::task_first::tests::gate_entry(SeamGripClass::Ungripped, Vec::new());
    let first_id = first.seam.id().as_str().to_string();
    let second_id = second.seam.id().as_str().to_string();
    let gate = RepairStartGate::preloaded(&root, vec![first, second]);
    let decision = canonical_next_action_for_inventory(
        ".",
        &inventory_store(),
        &[],
        &[first_id.as_str(), second_id.as_str()],
        &gate,
    )?;
    assert_eq!(decision.action_class(), NextActionClass::ChooseItem);
    let stop = decision
        .stop()
        .ok_or_else(|| "choose_item must carry a stop".to_string())?;
    let crate::domain::NextActionStop::SelectItem { labels, .. } = stop else {
        return Err(format!("expected select_item stop, got {stop:?}"));
    };
    assert_eq!(labels.len(), 2);
    assert!(
        labels[0].contains("src/pricing.rs:") && labels[1].contains("src/pricing.rs:"),
        "labels must name file:line rows: {labels:?}"
    );
    let human = crate::output::next_action::render_next_action_human(&decision);
    assert!(
        human.contains(&format!("{first_id} (src/pricing.rs:")),
        "human must show id with location:\n{human}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #8766: with a gate that refuses the open seam (route not ready) or
/// cannot verify it (stale seam id), the default status path prints no
/// start, names the withheld seam in a `repair_start_withheld` warning,
/// and the multi-seam branch lists no start either.
#[test]
fn agent_status_withholds_a_start_the_repair_gate_refuses() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    let root = unique_agent_status_test_dir("withheld-start");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let refused = crate::app::task_first::tests::gate_entry(
        SeamGripClass::WeaklyGripped,
        vec![crate::app::task_first::tests::weak_related_test()],
    );
    let refused_id = refused.seam.id().as_str().to_string();
    let gate = RepairStartGate::preloaded(&root, vec![refused]);
    let store = || StoreFollowUp {
        locator: REPAIR_ATTEMPT_DIRECTORY,
        flag: "",
    };

    // One open seam, refused with "repair route not ready".
    let attempts = vec![synthetic_attempt(
        "a",
        &refused_id,
        "ended",
        Some("restart a"),
    )];
    let mut warnings = Vec::new();
    let next = select_next_command(
        ".",
        None,
        Some(&attempts),
        &[],
        &mut warnings,
        store(),
        &gate,
    );
    assert!(
        next.is_none(),
        "a refused seam must not get a start: {next:?}"
    );
    let kinds = warnings.iter().map(|w| w.kind.as_str()).collect::<Vec<_>>();
    assert_eq!(kinds, ["repair_start_withheld"], "{warnings:?}");
    assert!(
        warnings[0].message.contains("repair route not ready")
            && warnings[0].message.contains("by hand")
            && !warnings[0].message.contains("--phase before"),
        "{}",
        warnings[0].message
    );

    // Several open seams: one refused, one the inventory no longer
    // names (unverified); neither is listed with a start command.
    let attempts = vec![
        synthetic_attempt("a", &refused_id, "ended", Some("restart a")),
        synthetic_attempt("b", "stale-seam-id", "ended", Some("restart b")),
    ];
    let mut warnings = Vec::new();
    let next = select_next_command(
        ".",
        None,
        Some(&attempts),
        &[],
        &mut warnings,
        store(),
        &gate,
    );
    assert!(next.is_none(), "{next:?}");
    let rendered = warnings
        .iter()
        .map(|w| w.message.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        warnings.iter().all(|w| w.kind == "repair_start_withheld")
            && warnings.len() == 2
            && rendered.contains("could not verify")
            && !rendered.contains("--phase before"),
        "{warnings:?}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #13216: baseline recovery obeys the existing start gate even when its
/// real retained capture is ambiguous. No reset/after alternative can
/// evade that immutable limitation.
#[test]
fn ambiguous_baseline_recovery_obeys_the_repair_start_gate() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    let root = unique_agent_status_test_dir("baseline-gate");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let result = (|| -> Result<(), String> {
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "fixture\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "baseline gate"])?;
        crate::testing::fixture_git::stage_case_collision_index_entries(&root)?;
        let refused = crate::app::task_first::tests::gate_entry(
            SeamGripClass::WeaklyGripped,
            vec![crate::app::task_first::tests::weak_related_test()],
        );
        let seam = refused.seam.id().as_str().to_string();
        prepare_attempt_fixture(&root, &seam)?;
        let id = only_attempt_id(&root, None)?;
        let manifest = load_repair_attempt_manifest_from(&root, None, &id)?;
        let gate = RepairStartGate::preloaded(&root, vec![refused]);
        let head = crate::agent::artifact::current_git_head(&root)?;
        let view = status_repair_attempt(
            ".",
            REPAIR_ATTEMPT_DIRECTORY,
            "",
            &manifest,
            Some(&head),
            &WorkflowReceiptRead::Missing,
            &gate,
        );
        assert_eq!(view.disposition, "baseline_ambiguous");
        assert_eq!(attempt_status_class(&manifest, &view), "limited");
        assert!(view.start_withheld);
        assert!(view.command.is_none());
        assert!(view.diverged_recovery.is_none());
        let decision = canonical_next_action_for_attempt(
            &manifest,
            &view,
            "limited",
            ".",
            &view.manifest,
            "",
            true,
        )?;
        assert!(!matches!(
            decision.action_class(),
            NextActionClass::RetryCurrentSubject | NextActionClass::SatisfyPrerequisite
        ));
        let attempts = vec![view];
        let mut warnings = Vec::new();
        let next = select_next_command(
            ".",
            None,
            Some(&attempts),
            &[],
            &mut warnings,
            inventory_store(),
            &gate,
        );
        assert!(next.is_none());
        assert!(
            warnings
                .iter()
                .any(|warning| warning.kind == "repair_start_withheld")
        );
        assert!(
            warnings
                .iter()
                .all(|warning| !warning.message.contains("--phase before"))
        );
        // Isolate decoding after the binding check: only this reader's
        // in-memory descriptor is rebound, not the durable commitment.
        // Unavailable evidence must not smuggle restart advice around
        // the very same closed gate through its diagnostic prose.
        use sha2::{Digest, Sha256};
        let mut malformed = manifest.clone();
        let artifact = malformed
            .artifacts
            .iter_mut()
            .find(|entry| entry.role == "edit_cage_baseline")
            .ok_or_else(|| "fixture lost its baseline".to_string())?;
        let bytes = b"{malformed baseline";
        std::fs::write(root.join(&artifact.path), bytes).map_err(|error| error.to_string())?;
        artifact.bytes = u64::try_from(bytes.len()).map_err(|error| error.to_string())?;
        artifact.sha256 = format!("sha256:{:x}", Sha256::digest(bytes));
        let unavailable = status_repair_attempt(
            ".",
            REPAIR_ATTEMPT_DIRECTORY,
            "",
            &malformed,
            Some(&head),
            &WorkflowReceiptRead::Missing,
            &gate,
        );
        assert_eq!(unavailable.disposition, "baseline_unavailable");
        assert!(unavailable.start_withheld && unavailable.command.is_none());
        let reason = unavailable
            .baseline
            .unavailable_reason()
            .ok_or_else(|| "malformed baseline lost its diagnostic".to_string())?;
        assert!(reason.contains("decode edit-cage baseline failed"));
        let limitation = unavailable
            .baseline
            .limitation()
            .ok_or_else(|| "malformed baseline lost its limitation".to_string())?;
        for disclosure in [reason, limitation.as_str()] {
            assert!(!disclosure.contains("ripr agent repair"));
            assert!(!disclosure.contains("start a new attempt"));
            assert!(!disclosure.contains("--phase before"));
        }
        let decision = canonical_next_action_for_attempt(
            &malformed,
            &unavailable,
            "limited",
            ".",
            &unavailable.manifest,
            "",
            true,
        )?;
        assert!(!matches!(
            decision.action_class(),
            NextActionClass::RetryCurrentSubject | NextActionClass::SatisfyPrerequisite
        ));
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// #8766: the recorded-refusal sanitizer cuts the `--phase before` recipe
/// but keeps the undo guidance before it, on both recorded line shapes and
/// on the diverged-head restart line.
#[test]
fn without_start_recipe_cuts_the_recipe_and_keeps_the_guidance() {
    let edit_cage = "refused paths: stray.txt\nto recover: undo the refused changes, check for a git-invisible line-ending flip (`core.autocrlf` can rewrite CRLF), set your test edit aside (for example `git stash`), run `ripr agent repair --root '/r' --seam-id abc --phase before` while the gap still exists, restore the test edit (`git stash pop`), then run the new --attempt command it prints.";
    let cleaned = without_start_recipe(edit_cage);
    assert!(
        !cleaned.contains("--phase before")
            && cleaned.contains("refused paths: stray.txt")
            && cleaned.contains("undo the refused changes")
            && cleaned.contains("`core.autocrlf` can rewrite CRLF")
            && cleaned.contains("a new attempt is not offered"),
        "{cleaned}"
    );

    let fresh = "to recover: start a fresh attempt from a clean state: set your test edit aside, run `ripr agent repair --root '/r' --seam-id abc --phase before` from the clean state, restore your test edit, then run the new --attempt command it prints.";
    let cleaned = without_start_recipe(fresh);
    assert!(
        !cleaned.contains("--phase before") && cleaned.contains("a new attempt is not offered"),
        "{cleaned}"
    );

    let recovery = diverged_head_recovery(".", "attempt-1", "seam-1", "aaaa", "bbbb", "");
    let cleaned = without_start_recipe(&recovery.restart);
    assert!(!cleaned.contains("--phase before"), "{cleaned}");

    // Text with no recipe is untouched.
    assert_eq!(without_start_recipe("plain refusal."), "plain refusal.");
}

/// #8766: the sanitizer cuts only the `--phase before` recipe's own
/// clause. It never cuts mid-word, never drops a legitimate
/// `--phase after` rerun, and keeps the guidance after the recipe, on the
/// recorded shapes the after phase and the before phase print.
#[test]
fn without_start_recipe_cuts_only_the_before_clause_on_every_recorded_shape() {
    let cut = "a new attempt is not offered";
    // Cage-input change (cli/commands/agent.rs): a legitimate after-phase
    // rerun, then a keep-the-change sentence carrying the recipe.
    let inputs = "to recover: restore those files to their before-phase state (for example `git checkout abc -- <path>`), then rerun `ripr agent repair --root '/r' --attempt id --phase after`. To keep the change, set your test edit aside, run `ripr agent repair --root '/r' --seam-id abc --phase before`, restore the edit, then run the new --attempt command it prints.";
    let cleaned = without_start_recipe(inputs);
    assert!(
        cleaned.contains("then rerun `ripr agent repair --root '/r' --attempt id --phase after`")
            && cleaned.contains("restore those files to their before-phase state")
            && !cleaned.contains("--phase before`")
            && !cleaned.contains("then re ")
            && cleaned.contains(cut),
        "{cleaned}"
    );

    // Dirty-premise start refusal: the recipe is the tail of a clause and
    // a later sentence must survive.
    let dirty = "ripr repair needs your source changes committed first, so it can tell your new test apart from them. Uncommitted: src/lib.rs. Commit them (for example `git commit -- src/lib.rs`) or restore them, then rerun `ripr agent repair --root '/r' --seam-id abc --phase before`. A test file you are still editing is fine. Nothing was started.";
    let cleaned = without_start_recipe(dirty);
    assert!(
        !cleaned.contains("--phase before")
            && cleaned.contains("or restore them")
            && cleaned.contains("Nothing was started.")
            && cleaned.contains(cut),
        "{cleaned}"
    );

    // Before-phase gitignore refusal (no `ripr agent repair` in the
    // recipe): the guidance after it is kept.
    let ignore = "Rust repair requires Cargo's build directory `target` to be Git-ignored before the test edit. Add `/target` to the repository's .gitignore (or an equivalent Git exclude rule), then rerun --phase before. A rule for only a child directory is insufficient: Cargo also writes files at the build-directory root.";
    let cleaned = without_start_recipe(ignore);
    assert!(
        !cleaned.contains("--phase before")
            && cleaned.contains("Add `/target` to the repository's .gitignore")
            && cleaned.contains("A rule for only a child directory is insufficient")
            && cleaned.contains(cut),
        "{cleaned}"
    );

    // `Then start a new attempt:` sentence after inspect guidance.
    let moved = "to recover: first inspect what moved (`git diff -- <path>`). Only `git checkout abc -- <path>` restores the before-phase content. Then start a new attempt: set your test edit aside (`git stash`), run `ripr agent repair --root '/r' --seam-id abc --phase before` while the gap still exists, restore the test edit (`git stash pop`), and run the new --attempt command it prints.";
    let cleaned = without_start_recipe(moved);
    assert!(
        !cleaned.contains("--phase before")
            && cleaned.contains("first inspect what moved")
            && cleaned.contains("restores the before-phase content")
            && cleaned.contains(cut),
        "{cleaned}"
    );

    // Receipt recommended action: the generic after-phase command mention
    // belongs to the new attempt and goes with it.
    let receipt = "This receipt is not review evidence; rerun agent verify and agent receipt; in the repair loop, start a new attempt with `ripr agent repair --seam-id <seam-id> --phase before` and run the after-phase command it prints.";
    let cleaned = without_start_recipe(receipt);
    assert!(
        !cleaned.contains("--phase before")
            && cleaned.contains("rerun agent verify and agent receipt")
            && cleaned.contains(cut),
        "{cleaned}"
    );
}

/// #8766: with several open seams, the refused one is named by its own
/// warning and the single remaining startable seam is selected with the
/// normal restart command instead of leaving status with no next step.
#[test]
fn agent_status_selects_the_one_admitted_seam_among_refused_ones() -> Result<(), String> {
    use crate::analysis::seams::SeamGripClass;
    let root = unique_agent_status_test_dir("mixed-open-seams");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let refused = crate::app::task_first::tests::gate_entry(
        SeamGripClass::WeaklyGripped,
        vec![crate::app::task_first::tests::weak_related_test()],
    );
    let refused_id = refused.seam.id().as_str().to_string();
    let gate = RepairStartGate::preloaded_admitting(&root, vec![refused], &["seam-ok"]);
    let attempts = vec![
        synthetic_attempt("a", &refused_id, "ended", Some("restart a")),
        synthetic_attempt("b", "seam-ok", "ended", Some("restart b")),
    ];
    let mut warnings = Vec::new();
    let next = select_next_command(
        ".",
        None,
        Some(&attempts),
        &[],
        &mut warnings,
        StoreFollowUp {
            locator: REPAIR_ATTEMPT_DIRECTORY,
            flag: "",
        },
        &gate,
    )
    .ok_or("the one admitted seam must be selected")?;
    assert_eq!(next.step, "repair_attempt_before");
    assert_eq!(
        next.command,
        "ripr agent repair --root . --seam-id seam-ok --phase before"
    );
    let kinds = warnings.iter().map(|w| w.kind.as_str()).collect::<Vec<_>>();
    assert_eq!(kinds, ["repair_start_withheld"], "{warnings:?}");
    assert!(
        warnings[0].message.contains(&refused_id),
        "{}",
        warnings[0].message
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn agent_status_does_not_restart_a_seam_that_finished() -> Result<(), String> {
    let root = unique_agent_status_test_dir("finished-seam");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let attempts = vec![
        synthetic_attempt("a", "seam-a", "ended", Some("restart a")),
        synthetic_attempt("b", "seam-a", "finished", None),
        synthetic_attempt("c", "seam-b", "ended", Some("restart c")),
    ];
    let mut warnings = Vec::new();
    let next = select_next_command(
        ".",
        None,
        Some(&attempts),
        &[],
        &mut warnings,
        StoreFollowUp {
            locator: REPAIR_ATTEMPT_DIRECTORY,
            flag: "",
        },
        &RepairStartGate::new(&root),
    )
    .ok_or_else(|| "expected a restart for the one open seam".to_string())?;
    assert_eq!(next.step, "repair_attempt_before");
    assert_eq!(
        next.command,
        "ripr agent repair --root . --seam-id seam-b --phase before"
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// The default status path (no `--attempt`) builds the restart reason in
/// `select_next_command`; a terminal attempt's recorded after-phase
/// refusal (#7378) must reach that reason too, not only the `--attempt`
/// path's, and the reason must stay refusal-free when nothing recorded one.
#[test]
fn agent_status_default_restart_names_the_recorded_refusal() -> Result<(), String> {
    let root = unique_agent_status_test_dir("default-refusal-restart");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let mut refused = synthetic_attempt("a", "seam-a", "ended", Some("restart a"));
    refused.last_after_refusal = Some(AgentStatusAfterRefusal {
        reason: "the edit cage refused 1 path(s): src/lib.rs (ForbiddenPath)".to_string(),
        recorded_unix_ms: 1_700_000_000_000,
        refusal_count: 1,
        retry_budget_exhausted: false,
        history: Vec::new(),
    });
    let store = || StoreFollowUp {
        locator: REPAIR_ATTEMPT_DIRECTORY,
        flag: "",
    };
    let mut warnings = Vec::new();
    let next = select_next_command(
        ".",
        None,
        Some(&vec![refused]),
        &[],
        &mut warnings,
        store(),
        &RepairStartGate::new(&root),
    )
    .ok_or_else(|| "expected a restart for the one open seam".to_string())?;
    assert_eq!(next.step, "repair_attempt_before");
    if !next.reason.contains("recorded refusal") || !next.reason.contains("ForbiddenPath") {
        return Err(format!(
            "the default restart reason lost the recorded refusal: {}",
            next.reason
        ));
    }

    let plain = synthetic_attempt("b", "seam-b", "ended", Some("restart b"));
    let mut warnings = Vec::new();
    let next = select_next_command(
        ".",
        None,
        Some(&vec![plain]),
        &[],
        &mut warnings,
        store(),
        &RepairStartGate::new(&root),
    )
    .ok_or_else(|| "expected a restart for the one open seam".to_string())?;
    if next.reason.contains("recorded refusal") {
        return Err(format!(
            "the default restart reason invented a refusal: {}",
            next.reason
        ));
    }
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}
/// recorded rather than sending the user back to pilot. A summary whose
/// top seam did not pass the flip (`null`) leaves status on `select_seam`.
#[test]
fn agent_status_continues_from_the_pilot_repair_start() -> Result<(), String> {
    let root = unique_agent_status_test_dir("after-pilot");
    // #11395: status withholds the pilot route for a root pilot would refuse.
    write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
    let command = "ripr agent repair --root . --seam-id 8f7fa8644fd12280 --phase before";
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &serde_json::json!({"next": {"repair_command": command}}).to_string(),
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    let next = report
        .next_command
        .as_ref()
        .ok_or_else(|| "expected a next command".to_string())?;
    assert_eq!(next.step, "repair_attempt_before");
    assert_eq!(next.command, command);
    assert_eq!(next.artifact, PILOT_SUMMARY_ARTIFACT);

    // #16409: a start pilot withheld over its dirty premise is never
    // offered as runnable; status names pilot's reason instead (and, for
    // `commit_required`, the commit prerequisite), not "no repair target".
    let commit = "git -C . --literal-pathspecs commit -m \"<message>\" -- src/lib.rs";
    let advisory = "no repair start offered: no commit ripr can print records your files as they are: `src/lib.rs` has staged changes that differ from its working copy";
    // This root is not a Git repository, so status cannot re-check that
    // the recorded commit still records the files: it names a pilot
    // rerun, never the commit (an integration test covers the echo).
    let rerun = format!("rerun `{}`", pilot_select_command(&bound_root(".")));
    for (state, prerequisite, expected) in [
        ("commit_required", Some(commit), rerun.as_str()),
        ("path_commit_unsafe", None, advisory),
        ("start_withheld", None, advisory),
        ("premise_unknown", None, advisory),
    ] {
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &serde_json::json!({
                "status": "complete",
                "top_actionable_seams": [{"seam_id": "8f7fa8644fd12280"}],
                "next": {
                    "repair_start_premise": {
                        "state": state,
                        "commit_prerequisite_command": prerequisite,
                        "advisory": (state != "commit_required").then_some(advisory),
                        "withheld_repair_command": command,
                    },
                    "repair_command": null,
                }
            })
            .to_string(),
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert_eq!(
            report.next_command, None,
            "{state}: {:?}",
            report.next_command
        );
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_repair_start_premise_withheld")
            .ok_or_else(|| {
                format!(
                    "{state}: expected a withheld warning: {:?}",
                    report.warnings
                )
            })?;
        assert!(
            warning.message.contains(expected),
            "{state}: {}",
            warning.message
        );
        assert!(
            !warning.message.contains("ripr agent repair"),
            "{state}: the withheld start is not offered: {}",
            warning.message
        );
        assert!(
            !report
                .warnings
                .iter()
                .any(|warning| warning.kind == "pilot_found_no_repair_target"),
            "{state}: {:?}",
            report.warnings
        );
        let rendered = render_agent_status_markdown(&report);
        assert!(!rendered.contains(command), "{state}: {rendered}");
    }
    // Negative: `no_known_block` keeps the start in `repair_command`, and
    // status repeats it unchanged.
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &serde_json::json!({"next": {
            "repair_start_premise": {"state": "no_known_block"},
            "repair_command": command,
        }})
        .to_string(),
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    let next = report
        .next_command
        .as_ref()
        .ok_or_else(|| "expected a next command".to_string())?;
    assert_eq!(next.step, "repair_attempt_before");
    assert_eq!(next.command, command);
    assert!(
        !report
            .warnings
            .iter()
            .any(|warning| warning.kind == "pilot_repair_start_premise_withheld"),
        "{:?}",
        report.warnings
    );

    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        r#"{"next": {"repair_command": null}}"#,
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    let next = report
        .next_command
        .as_ref()
        .ok_or_else(|| "expected a next command".to_string())?;
    assert_eq!(next.step, "select_seam");
    assert_eq!(next.command, pilot_select_command(&bound_root(".")));

    // #4216 row 3: a complete pilot run that ranked a top seam and
    // recorded no repair start is terminal for status. Sending the user
    // back to `ripr pilot` would only rank the same seam again.
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        r#"{"status": "complete", "top_actionable_seams": [{"seam_id": "601d0f60f676a636"}], "next": {"repair_command": null}}"#,
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    assert_eq!(report.next_command, None, "{:?}", report.next_command);
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_found_no_repair_target")
        .ok_or_else(|| format!("expected a no-repair-target warning: {:?}", report.warnings))?;
    assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
    assert!(
        warning
            .message
            .contains("add a test for it by hand in the crate that owns it"),
        "{}",
        warning.message
    );
    let rendered = render_agent_status_markdown(&report);
    assert!(!rendered.contains("ripr pilot --root"), "{rendered}");

    // A pilot run that timed out is not that fact: rerunning pilot is
    // still the way forward.
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        r#"{"status": "timed_out", "top_actionable_seams": [{"seam_id": "601d0f60f676a636"}], "next": {"repair_command": null}}"#,
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    let next = report
        .next_command
        .as_ref()
        .ok_or_else(|| "expected a next command".to_string())?;
    assert_eq!(next.step, "select_seam");

    // Status repeats the pilot value as its next command, so only a repair
    // start may pass. Any other string, even another ripr command, leaves
    // status on `select_seam`, exactly as `null` does. `ripr pilot` never
    // writes such a value, so no end-to-end run reaches this case.
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        r#"{"next": {"repair_command": "ripr check --root ."}}"#,
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    let next = report
        .next_command
        .as_ref()
        .ok_or_else(|| "expected a next command".to_string())?;
    assert_eq!(next.step, "select_seam");
    assert_eq!(next.command, pilot_select_command(&bound_root(".")));

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #4216 (Python and TypeScript re-walks): a complete pilot run that
/// ranked no seam, produced no repair card, and routed the code to
/// `ripr check` is terminal for status, whatever the language. Status
/// names the hand step and the recorded check command instead of looping
/// back to pilot; a route not enabled in `[languages]` names the enable
/// step instead of promising a discriminator. Every other summary still
/// routes to pilot.
#[test]
fn agent_status_stops_when_pilot_routed_changed_code_to_check() -> Result<(), String> {
    let root = unique_agent_status_test_dir("pilot-routed-to-check");
    // #11395: status withholds the pilot route for a root pilot would refuse.
    write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
    let enabled_routes = r#"[{"language": "typescript", "enabled": true, "command": "ripr check --root ."}, {"language": "python", "enabled": true, "command": "ripr check --root ."}]"#;
    let summary = |status: &str, state: &str, first_use: &str, routes: &str, repair: &str| {
        format!(
            r#"{{"status": "{status}", "top_actionable_seams": [], {first_use} "language_routes": {{"state": "{state}", "routes": {routes}}}, "next": {{"repair_command": {repair}}}}}"#
        )
    };
    let stopped = |text: &str| -> Result<String, String> {
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), text)?;
        let report = build_agent_status_report(&root, Path::new("."));
        if report.next_command.is_some() {
            return Err(format!(
                "expected no next command for {text}: {:?}",
                report.next_command
            ));
        }
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_routed_to_check_no_repair_target")
            .ok_or_else(|| format!("expected a routed-to-check warning: {:?}", report.warnings))?;
        assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
        let rendered = render_agent_status_markdown(&report);
        assert!(
            !rendered.contains("```bash\nripr pilot --root"),
            "{rendered}"
        );
        assert!(!warning.message.contains("  "), "{}", warning.message);
        Ok(warning.message.clone())
    };

    // Positive: python_first_use null, missing key, or a no-repair-card
    // status; the enabled routes name the check command and hand step.
    for first_use in [
        r#""python_first_use": null,"#,
        "",
        r#""python_first_use": {"status": "no_repair_cards", "repair_cards_total": 0},"#,
        r#""python_first_use": {"status": "no_python_findings", "repair_cards_total": 0},"#,
    ] {
        let message = stopped(&summary(
            "complete",
            "required",
            first_use,
            enabled_routes,
            "null",
        ))?;
        // The carried route keeps the pilot artifact's text; the rerun
        // hint status generates binds the selected root (#4000).
        for expected in [
            "routed the typescript, python code to `ripr check --root .`".to_string(),
            "status could not confirm a gap-bound start".to_string(),
            format!(
                "If the workspace changed since that run, rerun `{}`",
                pilot_select_command(&bound_root("."))
            ),
        ] {
            assert!(message.contains(&expected), "{message}");
        }
    }

    // A route not enabled in `[languages]` names the enable step and
    // promises no discriminator.
    let message = stopped(&summary(
        "complete",
        "required",
        "",
        r#"[{"language": "javascript", "enabled": false, "command": "ripr check --root ."}]"#,
        "null",
    ))?;
    assert!(
        message.contains("the typescript code is not enabled in ripr.toml [languages]"),
        "{message}"
    );
    assert!(
        message.contains(r#"add "typescript" to `[languages] enabled` in ripr.toml"#),
        "{message}"
    );
    assert!(!message.contains("discriminator"), "{message}");

    // A route without a language renders without a double space.
    let message = stopped(&summary(
        "complete",
        "required",
        "",
        r#"[{"enabled": true, "command": "ripr check --root ."}]"#,
        "null",
    ))?;
    assert!(
        message.contains("routed the code to `ripr check --root .`"),
        "{message}"
    );

    // Controls: every other summary keeps status on `select_seam`.
    for control in [
        summary("timed_out", "required", "", enabled_routes, "null"),
        summary("complete", "supplementary", "", enabled_routes, "null"),
        summary("complete", "not_detected", "", enabled_routes, "null"),
        summary(
            "complete",
            "required",
            r#""python_first_use": {"status": "analysis_unavailable", "repair_cards_total": 0},"#,
            enabled_routes,
            "null",
        ),
        summary(
            "complete",
            "required",
            "",
            enabled_routes,
            r#""ripr check --root .""#,
        ),
        summary(
            "complete",
            "required",
            "",
            r#"[{"language": "perl", "enabled": false, "command": null}]"#,
            "null",
        ),
        "{ not json".to_string(),
    ] {
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &control)?;
        let report = build_agent_status_report(&root, Path::new("."));
        let next = report
            .next_command
            .as_ref()
            .ok_or_else(|| format!("expected pilot for control {control}"))?;
        assert_eq!(next.step, "select_seam", "{control}");
        assert_eq!(
            next.command,
            pilot_select_command(&bound_root(".")),
            "{control}"
        );
    }
    std::fs::remove_file(root.join(PILOT_SUMMARY_ARTIFACT))
        .map_err(|err| format!("remove summary: {err}"))?;
    let report = build_agent_status_report(&root, Path::new("."));
    assert_eq!(
        report.next_command.as_ref().map(|next| next.step.as_str()),
        Some("select_seam")
    );

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #5205 (Codex P1): a complete pilot run that excluded Rust ranks no
/// seam and records no routed state, which used to fall through to
/// `select_seam` — rerunning the same pilot forever. Status now stops
/// and names the config-edit remedy.
#[test]
fn agent_status_stops_when_pilot_excluded_rust_from_scope() -> Result<(), String> {
    let root = unique_agent_status_test_dir("pilot-rust-excluded");
    let summary = |status: &str, seams: &str, repair: &str, excluded: &str| {
        format!(
            r#"{{"status": "{status}", "top_actionable_seams": {seams}, "language_routes": {{"state": "not_detected", "routes": []{excluded}}}, "next": {{"repair_command": {repair}}}}}"#
        )
    };
    // Positive: complete, no seams, no repair, exclusion present.
    let text = summary(
        "complete",
        "[]",
        "null",
        r#", "rust_excluded_from_scope": {"language": "rust", "file_count": 3, "enabled": false, "guidance": "g"}"#,
    );
    write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &text)?;
    let report = build_agent_status_report(&root, Path::new("."));
    assert!(
        report.next_command.is_none(),
        "exclusion must stop, not loop: {:?}",
        report.next_command
    );
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_rust_excluded_no_repair_target")
        .ok_or_else(|| format!("expected an exclusion warning: {:?}", report.warnings))?;
    assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
    for expected in [
        "ranked no Rust gap because Rust is not enabled",
        "3 files not analyzed",
        crate::output::pilot::RUST_EXCLUDED_GUIDANCE,
    ] {
        assert!(warning.message.contains(expected), "{}", warning.message);
    }
    assert!(!warning.message.contains("  "), "{}", warning.message);

    // Controls: the exclusion member alone never stops an otherwise
    // actionable packet; each control keeps routing as before.
    let excluded = r#", "rust_excluded_from_scope": {"language": "rust", "file_count": 3, "enabled": false, "guidance": "g"}"#;
    for control in [
        // Missing member: the pre-#5205 shape still loops to select_seam.
        summary("complete", "[]", "null", ""),
        // Non-complete, ranked, or repairing packets divert elsewhere.
        summary("timed_out", "[]", "null", excluded),
        summary("complete", r#"[{"seam_id": "s"}]"#, "null", excluded),
        summary("complete", "[]", r#""ripr check --root .""#, excluded),
    ] {
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &control)?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(
            !report
                .warnings
                .iter()
                .any(|warning| warning.kind == "pilot_rust_excluded_no_repair_target"),
            "control must not raise the exclusion warning: {control}"
        );
    }

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #13340: status reads the failed evidence warm from the retained
/// `repo-exposure.json` (typed fixtures: the consumer only reads the file),
/// including a failure that coexists with a seam cap, and leaves the
/// healthy shapes byte-identical.
#[test]
fn agent_status_reads_a_failed_evidence_warm_in_the_pilot_report() -> Result<(), String> {
    let root = unique_agent_status_test_dir("pilot-withheld-failed-warm");
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        r#"{"status": "complete", "top_actionable_seams": [], "withheld_static_limitations_total": 9, "next": {"repair_command": null}}"#,
    )?;
    let failure = r#"{"category": "producer_failure", "producer_stage": "seam_evidence", "scope": "pass_wide", "repair_route": "rerun"}"#;
    let cap = r#"{"category": "pilot_seam_budget_applied", "seams_analyzed": 5, "seams_total": 9, "limit_source": "default", "control": "RIPR_PILOT_SEAM_BUDGET", "repair_route": "raise"}"#;
    let warning_for = |report: &str| -> Result<String, String> {
        write_file(&root.join(PILOT_REPO_EXPOSURE_ARTIFACT), report)?;
        let status = build_agent_status_report(&root, Path::new("."));
        if status.next_command.is_some() {
            return Err(format!("must stop: {:?}", status.next_command));
        }
        status
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_withheld_static_limitations_no_repair_target")
            .map(|warning| warning.message.clone())
            .ok_or_else(|| format!("expected a withheld warning: {:?}", status.warnings))
    };

    let failed = warning_for(&format!(
        r#"{{"run_status": "limited_seam_evidence", "limitations": [{failure}]}}"#
    ))?;
    assert!(failed.contains("producer_failure"), "{failed}");
    assert!(
        failed.contains("rerun `ripr pilot` after the producer recovers"),
        "{failed}"
    );
    assert!(!failed.contains("withholds them again"), "{failed}");
    assert!(!failed.contains("no repair attempt applies"), "{failed}");
    assert!(!failed.contains("RIPR_PILOT_SEAM_BUDGET"), "{failed}");

    // Mixed: the failure outranks the cap in run_status, but the cap
    // entry still names its control.
    let mixed = warning_for(&format!(
        r#"{{"run_status": "limited_seam_evidence", "limitations": [{cap}, {failure}]}}"#
    ))?;
    assert!(mixed.contains("producer_failure"), "{mixed}");
    assert!(mixed.contains("RIPR_PILOT_SEAM_BUDGET"), "{mixed}");
    assert!(!mixed.contains("withholds them again"), "{mixed}");

    // The category alone is enough when run_status is a different status.
    let by_category = warning_for(&format!(
        r#"{{"run_status": "seam_limit_applied", "limitations": [{cap}, {failure}]}}"#
    ))?;
    assert!(by_category.contains("producer_failure"), "{by_category}");

    // A per-file producer_failure (no pass_wide scope) is not the
    // pass-wide failure, and a healthy report keeps the opaque story.
    let per_file = warning_for(
        r#"{"run_status": "complete", "limitations": [{"category": "producer_failure", "path": "src/lib.rs"}]}"#,
    )?;
    assert!(per_file.contains("withholds them again"), "{per_file}");
    let healthy = warning_for(r#"{"run_status": "complete"}"#)?;
    assert!(healthy.contains("no repair attempt applies"), "{healthy}");
    assert!(!healthy.contains("producer_failure"), "{healthy}");

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #5497: a complete pilot run that withheld every seam as a static
/// limitation ranks nothing, so `select_seam` would rerun the same pilot
/// forever. Status stops and names the inspection route.
#[test]
fn agent_status_stops_when_pilot_withheld_every_seam() -> Result<(), String> {
    let root = unique_agent_status_test_dir("pilot-withheld");
    let summary = |status: &str, seams: &str, repair: &str, withheld: &str| {
        format!(
            r#"{{"status": "{status}", "top_actionable_seams": {seams}, "withheld_static_limitations_total": {withheld}, "next": {{"repair_command": {repair}}}}}"#
        )
    };
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &summary("complete", "[]", "null", "138"),
    )?;
    write_file(
        &root.join(PILOT_REPO_EXPOSURE_ARTIFACT),
        r#"{"run_status": "complete"}"#,
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    assert!(
        report.next_command.is_none(),
        "withheld-only pilot must stop, not loop: {:?}",
        report.next_command
    );
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_withheld_static_limitations_no_repair_target")
        .ok_or_else(|| format!("expected a withheld warning: {:?}", report.warnings))?;
    assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
    for expected in [
        "withheld 138 items whose static evidence is unknown or opaque",
        "target/ripr/pilot/repo-exposure.md",
        "no repair attempt applies until a gap ranks",
    ] {
        assert!(warning.message.contains(expected), "{}", warning.message);
    }

    // A seam limit cut the classified seams: gaps may sit past the cut,
    // so the warning names raising the limit, not "no repair applies".
    write_file(
        &root.join(PILOT_REPO_EXPOSURE_ARTIFACT),
        r#"{"run_status": "seam_limit_applied"}"#,
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    assert!(report.next_command.is_none(), "{:?}", report.next_command);
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_withheld_static_limitations_no_repair_target")
        .ok_or_else(|| format!("expected a withheld warning: {:?}", report.warnings))?;
    for expected in [
        "withheld at least 138 items",
        "repairable gaps may sit past the cut",
        "raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT",
    ] {
        assert!(warning.message.contains(expected), "{}", warning.message);
    }
    assert!(
        !warning.message.contains("no repair attempt applies"),
        "{}",
        warning.message
    );
    std::fs::remove_file(root.join(PILOT_REPO_EXPOSURE_ARTIFACT))
        .map_err(|err| format!("remove repo exposure: {err}"))?;

    // Without the repo exposure report status cannot rule out a cut, so
    // it fails closed: no "no repair applies", and the limit is named.
    let report = build_agent_status_report(&root, Path::new("."));
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_withheld_static_limitations_no_repair_target")
        .ok_or_else(|| format!("expected a withheld warning: {:?}", report.warnings))?;
    for expected in [
        "is missing or unreadable, so status cannot tell whether an analysis limit cut the run",
        "raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT",
    ] {
        assert!(warning.message.contains(expected), "{}", warning.message);
    }
    assert!(
        !warning.message.contains("no repair attempt applies"),
        "{}",
        warning.message
    );

    // Controls: nothing withheld (the old empty ranking), a pre-0.3
    // summary without the field, a timed-out run, and a ranked seam all
    // keep their previous routing.
    for control in [
        summary("complete", "[]", "null", "0"),
        r#"{"status": "complete", "top_actionable_seams": [], "next": {"repair_command": null}}"#
            .to_string(),
        summary("timed_out", "[]", "null", "null"),
        // Only the status differs from the stopping summary.
        summary("partial", "[]", "null", "138"),
        summary("complete", r#"[{"seam_id": "s"}]"#, "null", "5"),
    ] {
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &control)?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(
            !report.warnings.iter().any(|warning| warning.kind
                == "pilot_withheld_static_limitations_no_repair_target"),
            "control must not raise the withheld warning: {control}"
        );
    }

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #9371: a complete pilot run that ranked and withheld nothing because a
/// parse limit declined Rust files must name them, not rerun pilot.
#[test]
fn agent_status_names_declined_files_when_pilot_ranks_and_withholds_nothing() -> Result<(), String>
{
    let root = unique_agent_status_test_dir("pilot-declined-only");
    let summary = |status: &str, seams: &str, repair: &str, declined: &str| {
        format!(
            r#"{{"status": "{status}", "top_actionable_seams": {seams}, "withheld_static_limitations_total": 0, "next": {{"repair_command": {repair}}}{declined}}}"#
        )
    };
    let declined = r#", "declined_rust_files": {"file_count": 3, "files": [{"path": "src/deep.rs", "reason": "rust_nesting_budget"}, {"path": "src/b.rs", "reason": "x"}], "files_omitted": 1, "guidance": "g"}"#;
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &summary("complete", "[]", "null", declined),
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    assert!(
        report.next_command.is_none(),
        "declined-only pilot must stop, not loop: {:?}",
        report.next_command
    );
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
        .ok_or_else(|| format!("expected a declined warning: {:?}", report.warnings))?;
    assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
    for expected in [
        "3 Rust files (`src/deep.rs`, `src/b.rs` and 1 more)",
        "Split the file(s) below the Rust parse budget",
        "declines them again",
        "then rerun `ripr pilot --root ",
    ] {
        assert!(warning.message.contains(expected), "{}", warning.message);
    }

    assert!(
        !warning.message.contains("RIPR_PILOT_SEAM_BUDGET"),
        "{}",
        warning.message
    );

    // A seam limit that also cut the run keeps its remedy.
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &summary(
            "complete",
            "[]",
            "null",
            &declined.replacen(
                "\"declined_rust_files\"",
                "\"seam_limit\": {\"analyzed\": 1, \"total\": 2, \"source\": \"s\"}, \"declined_rust_files\"",
                1,
            ),
        ),
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
        .ok_or_else(|| format!("expected a declined warning: {:?}", report.warnings))?;
    for expected in [
        "Split the file(s) below the Rust parse budget",
        "raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT",
    ] {
        assert!(warning.message.contains(expected), "{}", warning.message);
    }

    // #13340: a failed evidence pass named by the summary (or the repo
    // exposure report) adds its own transient step beside the repair.
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &summary("complete", "[]", "null", declined),
    )?;
    let plain = build_agent_status_report(&root, Path::new("."));
    let plain = plain
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
        .ok_or("expected a declined warning")?
        .message
        .clone();
    assert!(!plain.contains("producer_failure"), "{plain}");
    let failure = r#"{"category": "producer_failure", "producer_stage": "seam_evidence", "scope": "pass_wide", "repair_route": "rerun"}"#;
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &summary(
            "complete",
            "[]",
            "null",
            &declined.replacen(
                "\"declined_rust_files\"",
                &format!(
                    "\"inventory_evidence_limitations\": [{failure}], \"declined_rust_files\""
                ),
                1,
            ),
        ),
    )?;
    let by_summary = build_agent_status_report(&root, Path::new("."));
    let by_summary = by_summary
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
        .ok_or("expected a declined warning")?
        .message
        .clone();
    assert!(by_summary.contains("producer_failure"), "{by_summary}");
    assert!(by_summary.contains("may be transient"), "{by_summary}");
    assert!(by_summary.contains("Split the file(s)"), "{by_summary}");
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &summary("complete", "[]", "null", declined),
    )?;
    write_file(
        &root.join(PILOT_REPO_EXPOSURE_ARTIFACT),
        &format!(r#"{{"run_status": "limited_seam_evidence", "limitations": [{failure}]}}"#),
    )?;
    let by_report = build_agent_status_report(&root, Path::new("."));
    let by_report = by_report
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
        .ok_or("expected a declined warning")?
        .message
        .clone();
    assert!(by_report.contains("may be transient"), "{by_report}");
    // A healthy report beside the same summary keeps the plain message.
    write_file(
        &root.join(PILOT_REPO_EXPOSURE_ARTIFACT),
        r#"{"run_status": "limited_declined_files"}"#,
    )?;
    let healthy = build_agent_status_report(&root, Path::new("."));
    let healthy = healthy
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
        .ok_or("expected a declined warning")?
        .message
        .clone();
    assert_eq!(healthy, plain);

    // Controls: each keeps its previous routing.
    for control in [
        // Nothing declined, and a zero count.
        summary("complete", "[]", "null", ""),
        summary(
            "complete",
            "[]",
            "null",
            r#", "declined_rust_files": {"file_count": 0, "files": []}"#,
        ),
        // Non-complete, ranked, or repairing packets divert elsewhere.
        summary("timed_out", "[]", "null", declined),
        summary("complete", r#"[{"seam_id": "s"}]"#, "null", declined),
        summary("complete", "[]", r#""ripr check --root .""#, declined),
    ] {
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &control)?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(
            !report
                .warnings
                .iter()
                .any(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target"),
            "control must not raise the declined warning: {control}"
        );
    }

    // Withheld seams keep the withheld warning, which already names the
    // declined files.
    write_file(
        &root.join(PILOT_REPO_EXPOSURE_ARTIFACT),
        r#"{"run_status": "limited_declined_files"}"#,
    )?;
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &summary("complete", "[]", "null", declined).replace(
            "\"withheld_static_limitations_total\": 0",
            "\"withheld_static_limitations_total\": 4",
        ),
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    assert!(
        report.warnings.iter().any(|warning| warning.kind
            == "pilot_withheld_static_limitations_no_repair_target"
            && warning
                .message
                .contains("declined Rust files with a parse limit"))
            && !report
                .warnings
                .iter()
                .any(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target"),
        "{:?}",
        report.warnings
    );

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #5205/#5248 review: a packet that routes preview files to check AND
/// excludes Rust keeps both warnings — the route hand-off and the
/// exclusion's config remedy — instead of dropping the remedy.
#[test]
fn agent_status_keeps_rust_exclusion_alongside_check_routes() -> Result<(), String> {
    let root = unique_agent_status_test_dir("pilot-routed-plus-excluded");
    let text = r#"{"status": "complete", "top_actionable_seams": [], "language_routes": {"state": "required", "routes": [{"language": "python", "enabled": true, "command": "ripr check --root ."}], "rust_excluded_from_scope": {"language": "rust", "file_count": 2, "enabled": false, "guidance": "g"}}, "next": {"repair_command": null}}"#;
    write_file(&root.join(PILOT_SUMMARY_ARTIFACT), text)?;
    let report = build_agent_status_report(&root, Path::new("."));
    assert!(
        report.next_command.is_none(),
        "routed plus excluded must stop: {:?}",
        report.next_command
    );
    for kind in [
        "pilot_routed_to_check_no_repair_target",
        "pilot_rust_excluded_no_repair_target",
    ] {
        assert!(
            report.warnings.iter().any(|warning| warning.kind == kind),
            "expected {kind}: {:?}",
            report.warnings
        );
    }

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #5205/#5248 review: a Python repair card plus a Rust exclusion keeps
/// the card as the preferred action and the exclusion's config remedy
/// alongside it.
#[test]
fn agent_status_keeps_rust_exclusion_alongside_python_card() -> Result<(), String> {
    let root = unique_agent_status_test_dir("pilot-card-plus-excluded");
    let text = r#"{"status": "complete", "top_actionable_seams": [], "python_first_use": {"status": "ready", "repair_cards_total": 1, "top_repair_card": {"missing_discriminator": "d", "verify_command": "v"}}, "language_routes": {"rust_excluded_from_scope": {"language": "rust", "file_count": 3, "enabled": false, "guidance": "g"}}, "next": {"repair_command": null}}"#;
    write_file(&root.join(PILOT_SUMMARY_ARTIFACT), text)?;
    let report = build_agent_status_report(&root, Path::new("."));
    assert!(
        report.next_command.is_none(),
        "card plus excluded must stop: {:?}",
        report.next_command
    );
    for kind in [
        "pilot_python_repair_card_no_agent_repair",
        "pilot_rust_excluded_no_repair_target",
    ] {
        assert!(
            report.warnings.iter().any(|warning| warning.kind == kind),
            "expected {kind}: {:?}",
            report.warnings
        );
    }

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #4227 onboarding Python walk: a complete pilot run that ranked no seam
/// and recorded no repair start but produced a Python preview repair card
/// used to send status back to `ripr pilot`, which records the same card
/// again. Status now stops and names the first-pr route for the card.
#[test]
fn agent_status_routes_a_pilot_python_repair_card_to_first_pr() -> Result<(), String> {
    let root = unique_agent_status_test_dir("pilot-python-card");
    // #11395: status withholds the pilot route for a root pilot would refuse.
    write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
    let summary = |status: &str, seams: &str, first_use: &str, repair: &str| {
        format!(
            r#"{{"status": "{status}", "top_actionable_seams": {seams}, "python_first_use": {first_use}, "language_routes": {{"state": "required", "routes": [{{"language": "python", "enabled": true, "command": "ripr check --root ."}}]}}, "next": {{"repair_command": {repair}}}}}"#
        )
    };
    let ready = r#"{"status": "ready", "repair_cards_total": 1, "top_repair_card": {"missing_discriminator": "amount == DISCOUNT_THRESHOLD", "verify_command": "pytest tests/test_pricing.py::test_discount"}}"#;
    write_file(
        &root.join(PILOT_SUMMARY_ARTIFACT),
        &summary("complete", "[]", ready, "null"),
    )?;
    let report = build_agent_status_report(&root, Path::new("."));
    assert!(report.next_command.is_none(), "{:?}", report.next_command);
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "pilot_python_repair_card_no_agent_repair")
        .ok_or_else(|| format!("expected a Python card warning: {:?}", report.warnings))?;
    assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
    for expected in [
        "produced a Python preview repair card for the missing check `amount == DISCOUNT_THRESHOLD`",
        "running pilot again unchanged records the same card",
        "`ripr first-pr --root",
        "(`pytest tests/test_pricing.py::test_discount`)",
        "then rerun `ripr check --root",
        "If the workspace changed since that run, rerun `ripr pilot --root",
    ] {
        assert!(warning.message.contains(expected), "{}", warning.message);
    }
    // The card names the gap as "the missing check", never the internal term.
    assert!(
        !warning.message.contains("discriminator"),
        "{}",
        warning.message
    );
    let rendered = render_agent_status_markdown(&report);
    assert!(
        !rendered.contains("```bash\nripr pilot --root"),
        "{rendered}"
    );

    // #15302: a nested project's card names its directory.
    #[cfg(not(windows))]
    {
        let nested = r#"{"status": "ready", "repair_cards_total": 1, "top_repair_card": {"missing_discriminator": "qty >= 5", "verify_command": "python -m pytest tests/test_price.py::test_discount", "verify_cwd": "py"}}"#;
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &summary("complete", "[]", nested, "null"),
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_python_repair_card_no_agent_repair")
            .ok_or_else(|| format!("expected a nested card warning: {:?}", report.warnings))?;
        assert!(
            warning
                .message
                .contains("(`(cd -- py && python -m pytest tests/test_price.py::test_discount)`)"),
            "{}",
            warning.message
        );
    }

    // Controls: a ranked seam, a recorded repair start, an incomplete run,
    // or a ready status without cards keeps status on `select_seam`.
    for control in [
        summary("timed_out", "[]", ready, "null"),
        summary("complete", "[]", ready, r#""ripr check --root .""#),
        summary(
            "complete",
            "[]",
            r#"{"status": "ready", "repair_cards_total": 0}"#,
            "null",
        ),
    ] {
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &control)?;
        let report = build_agent_status_report(&root, Path::new("."));
        let next = report
            .next_command
            .as_ref()
            .ok_or_else(|| format!("expected pilot for control {control}"))?;
        assert_eq!(next.step, "select_seam", "{control}");
    }

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #10698: the pilot-routing messages print the gap-bound start bare on
/// a clean tree, but name the commit step first when the analyzed tree has
/// uncommitted production files, since the start refuses to begin then.
#[test]
fn pilot_routing_messages_name_the_commit_before_a_start_on_a_dirty_tree() -> Result<(), String> {
    let route = |uncommitted: &[&str]| crate::app::GapRepairRoute {
        finding_id: "f".to_string(),
        gap_id: "gap-1".to_string(),
        base: "main".to_string(),
        uncommitted_files: uncommitted.iter().map(|file| file.to_string()).collect(),
    };
    let routes = PilotCheckRoutes {
        commands: vec!["ripr check --root .".to_string()],
        enabled_languages: vec!["python".to_string()],
        disabled_config_languages: Vec::new(),
    };
    let card = PilotPythonCard {
        missing_discriminator: None,
        verify_command: None,
    };
    let start = "ripr agent repair --gap-id gap-1 --base main --root . --phase before";
    let clean = PilotGapStart::from_route(".", &route(&[]));
    let dirty = PilotGapStart::from_route(".", &route(&["src/pricing.py"]));
    let commit = "git -C . --literal-pathspecs commit -m \"<message>\" -- src/pricing.py";

    // A decoy-cwd user needs the commit anchored at the analyzed root.
    // The expectation goes through the same production quoting the
    // producer uses (`shell_arg` renders console-quoted on Windows and
    // single-quoted on Unix, the #10833 expectation pattern), so the
    // anchored commit step stays discriminated on both hosts (#10996).
    let anchored = PilotGapStart::from_route("/repo root", &route(&["src/[ab].py"]));
    let anchored_message =
        pilot_routed_to_check_message(&routes, "/repo root", "/repo root", Some(&anchored));
    let anchored_commit = format!(
        "git -C {} --literal-pathspecs commit -m \"<message>\" -- {}",
        shell_arg("/repo root"),
        shell_arg("src/[ab].py")
    );
    assert!(
        anchored_message.contains(&anchored_commit),
        "Expected message to contain:\n{anchored_commit}\n\nActual message:\n{anchored_message}"
    );

    let clean_routed = pilot_routed_to_check_message(&routes, ".", ".", Some(&clean));
    let clean_card = pilot_python_repair_card_message(&card, ".", Some(&clean));
    for message in [&clean_routed, &clean_card] {
        assert!(message.contains(&format!("`{start}`")), "{message}");
        assert!(!message.contains("git commit"), "{message}");
    }
    let dirty_routed = pilot_routed_to_check_message(&routes, ".", ".", Some(&dirty));
    let dirty_card = pilot_python_repair_card_message(&card, ".", Some(&dirty));
    for message in [&dirty_routed, &dirty_card] {
        let start_at = message
            .find(&format!("`{start}`"))
            .ok_or_else(|| format!("start missing: {message}"))?;
        assert!(
            message[start_at..].contains(&format!(
                "first committing your production change with `{commit}`"
            )),
            "{message}"
        );
    }
    Ok(())
}

/// A seam known only from the receipt, with no workflow directory: the
/// first missing artifact would be a redirect into that missing directory,
/// so status starts a repair attempt instead.
#[test]
fn agent_status_never_redirects_into_a_missing_workflow_directory() -> Result<(), String> {
    let root = unique_agent_status_test_dir("receipt-only");
    write_file(
        &root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
        r#"{"seam":{"seam_id":"from-receipt"}}"#,
    )?;

    let report = build_agent_status_report(&root, Path::new("repo root"));
    let next = report
        .next_command
        .as_ref()
        .ok_or_else(|| "expected a next command".to_string())?;
    assert_eq!(report.missing_commands[0].step, "before_snapshot");
    assert_eq!(next.step, "repair_attempt_before");
    assert_eq!(
        next.command,
        format!(
            "ripr agent repair --root {} --seam-id from-receipt --phase before",
            shell_arg(&bound_root("repo root"))
        )
    );
    assert!(!next.command.contains('>'));

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn agent_status_emits_all_missing_command_templates() {
    let artifacts = ARTIFACTS
        .iter()
        .map(|def| AgentStatusArtifact {
            name: def.name.to_string(),
            label: def.label.to_string(),
            path: def.path.to_string(),
            present: false,
            bytes: None,
            modified: None,
        })
        .collect::<Vec<_>>();
    let seam = AgentStatusSeam {
        seam_id: "seam-a".to_string(),
        source: "agent_verify".to_string(),
    };
    let commands = missing_commands(Path::new("."), Some(&seam), &artifacts);

    assert_eq!(commands.len(), 7);
    assert!(commands.iter().any(|command| {
        command.step == "after_snapshot"
            && command.command
                == check_repo_exposure_command(
                    &bound_root("."),
                    "draft",
                    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
                )
    }));
    assert!(commands.iter().any(|command| {
        command.step == "analysis_outcome"
            && command.command
                == check_analysis_outcome_command(
                    &bound_root("."),
                    "draft",
                    WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT,
                )
    }));
    assert!(commands.iter().any(|command| {
        command.step == "agent_brief"
            && command.command
                == agent_brief_command(&bound_root("."), "seam-a", WORKFLOW_AGENT_BRIEF_ARTIFACT)
    }));
    assert!(commands.iter().any(|command| {
        command.step == "agent_verify"
            && command.command
                == agent_verify_command(
                    &bound_root("."),
                    WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
                    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
                    Some(WORKFLOW_AGENT_VERIFY_ARTIFACT),
                )
    }));
    assert!(commands.iter().any(|command| {
        command.step == "agent_receipt"
            && command.command
                == format!(
                    "ripr agent receipt --root {} --verify-json target/ripr/workflow/agent-verify.json --seam-id seam-a --json --out target/ripr/reports/agent-receipt.json",
                    shell_arg(&bound_root("."))
                )
    }));
}

#[test]
fn agent_status_quotes_paths_with_spaces() {
    // Issue #3872: the redirect anchors at the resolved root, so the
    // quoted expectation names the anchored absolute target. The quoting
    // form is host-dependent (#7729): single quotes off Windows, double
    // quotes on it.
    let quote = |value: &str| shell_arg(value);
    let command = agent_packet_command("repo root", "seam-a", WORKFLOW_AGENT_PACKET_ARTIFACT);
    assert!(
        command.starts_with(&format!(
            "ripr agent packet --root {} --seam-id seam-a --json > ",
            quote("repo root")
        )),
        "root must stay host-quoted: {command}"
    );
    assert!(
        command.ends_with(&format!(
            "/repo root/target/ripr/workflow/agent-packet.json{}",
            if cfg!(windows) { "\"" } else { "'" }
        )),
        "redirect must anchor under the resolved root: {command}"
    );
}

fn canonical_test_manifest(state: RepairAttemptState) -> Result<RepairAttemptManifest, String> {
    Ok(RepairAttemptManifest {
        schema_version: "0.1".to_string(),
        kind: "repair".to_string(),
        repair_attempt_id: RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")
            .map_err(|error| error.to_string())?,
        state,
        root: ".".to_string(),
        repository_head: "abc123".to_string(),
        producer_version: "test".to_string(),
        seam_id: "seam:demo".to_string(),
        gap_binding: None,
        created_unix_ms: 0,
        artifacts: Vec::new(),
        next_command: "ripr agent repair --phase after".to_string(),
        limitations: Vec::new(),
        non_claims: Vec::new(),
        after: None,
        focused_receipt_evaluation: None,
        last_after_refusal: None,
        after_refusal_count: 0,
        after_refusal_history: Vec::new(),
        terminal_artifacts: Vec::new(),
        store: None,
    })
}

fn canonical_test_view() -> AgentStatusRepairAttempt {
    AgentStatusRepairAttempt {
        attempt_id: "repair-attempt-0123456789abcdef01234567".to_string(),
        seam_id: "seam:demo".to_string(),
        gap_base: None,
        legacy_gap_binding: false,
        state: "awaiting_edit",
        head_current: Some(true),
        disposition: "resumable",
        baseline: RepairAttemptBaselineReading::Unambiguous,
        manifest: "target/ripr/repair-attempts/repair-attempt-01/attempt.json".to_string(),
        command: Some("ripr agent repair --phase after".to_string()),
        start_withheld: false,
        evidence_head: "abc123".to_string(),
        receipt: AgentStatusAttemptReceipt::NotApplicable,
        last_after_refusal: None,
        diverged_recovery: None,
        focused_recovery: None,
    }
}

fn open_gap_reading() -> AgentReceiptReading {
    AgentReceiptReading {
        status: Some("advisory".to_string()),
        movement: Some("unchanged".to_string()),
        receipt_state: "unchanged".to_string(),
        recommended_action: None,
        analysis_outcome_error: None,
        verification_status: None,
        test_changed: None,
        reported_test_run: None,
        snapshot_scope_file: None,
    }
}

/// #23777 review: a receipt whose snapshots covered one production file
/// says so wherever status reports its movement: the attempt table cell, the
/// one-line receipt reading and the receipt JSON. A whole-repository receipt
/// carries none of it.
#[test]
fn seam_file_receipt_states_its_scope_in_every_status_reading() {
    const STATEMENT: &str = "This comparison covered only the seams of `src/pricing.rs`; seams in other files were not compared";
    for scope in [Some("src/pricing.rs"), None] {
        let receipt = AgentStatusAttemptReceipt::Issued {
            path: "receipt.json".to_string(),
            reading: Box::new(AgentReceiptReading {
                snapshot_scope_file: scope.map(str::to_string),
                ..open_gap_reading()
            }),
        };
        let scoped = scope.is_some();

        // The receipt object keeps its published shape; the scope is the
        // attempt's sibling member.
        let json = attempt_receipt_json(&receipt);
        assert_eq!(json["movement"], "unchanged", "{json}");
        assert!(json.get("snapshot_scope").is_none(), "{json}");
        let attempt = with_receipt_snapshot_scope(
            serde_json::json!({"receipt": json}),
            attempt_receipt_snapshot_scope_json(&receipt),
        );
        if scoped {
            let scope = &attempt["receipt_snapshot_scope"];
            assert_eq!(scope["kind"], "seam_file", "{attempt}");
            assert_eq!(scope["file"], "src/pricing.rs", "{attempt}");
            assert_eq!(scope["statement"], format!("{STATEMENT}."), "{attempt}");
        } else {
            assert!(attempt.get("receipt_snapshot_scope").is_none(), "{attempt}");
        }

        let line = receipt_summary(&receipt);
        assert!(line.contains("movement `unchanged`"), "{line}");
        assert_eq!(line.contains(STATEMENT), scoped, "{line}");

        let mut attempt = canonical_test_view();
        attempt.receipt = receipt;
        let cell = attempt_outcome(&attempt);
        assert!(cell.contains("movement `unchanged`"), "{cell}");
        assert_eq!(
            cell.contains("(compared only the seams of `src/pricing.rs`)"),
            scoped,
            "{cell}"
        );
    }
}

/// #10984: the aggregate status of a current finished gap-bound attempt
/// is not `incomplete` solely because legacy seam files are absent, and
/// every unconfirmed variant keeps the absence counted.
#[test]
fn finished_gap_attempt_is_not_incomplete_for_absent_legacy_artifacts() {
    let improved = || AgentReceiptReading {
        movement: Some("improved".to_string()),
        receipt_state: crate::output::receipt_lifecycle::RECEIPT_MOVEMENT_IMPROVED.to_string(),
        ..open_gap_reading()
    };
    assert!(
        improved().shows_gap_closed(),
        "positive reading must close the gap"
    );
    assert!(
        !open_gap_reading().shows_gap_closed(),
        "unchanged reading must not close the gap"
    );
    let finished = || {
        let mut attempt = canonical_test_view();
        attempt.gap_base = Some("0d2028aa".to_string());
        attempt.state = "ready_to_finish";
        attempt.disposition = "finished";
        attempt.command = None;
        attempt.receipt = AgentStatusAttemptReceipt::Issued {
            path: "receipt.json".to_string(),
            reading: Box::new(improved()),
        };
        attempt
    };
    let report = |attempt: AgentStatusRepairAttempt| AgentStatusReport {
        root: ".".to_string(),
        seam: None,
        artifacts: vec![AgentStatusArtifact {
            name: "agent_brief".to_string(),
            label: "agent brief".to_string(),
            path: "target/ripr/workflow/agent-brief.md".to_string(),
            present: false,
            bytes: None,
            modified: None,
        }],
        repair_attempts: vec![attempt],
        missing_commands: Vec::new(),
        next_command: None,
        warnings: Vec::new(),
    };
    assert_eq!(report(finished()).status(), "complete");

    let mut aggregate = report(finished());
    let mut second = finished();
    second.attempt_id = "repair-attempt-000000000000000000000002".to_string();
    aggregate.repair_attempts.push(second);
    assert_eq!(aggregate.status(), "complete");

    aggregate.repair_attempts[1].head_current = Some(false);
    assert_eq!(aggregate.status(), "incomplete");
    aggregate.repair_attempts.reverse();
    assert_eq!(aggregate.status(), "incomplete");

    aggregate.repair_attempts.clear();
    assert_eq!(aggregate.status(), "incomplete");

    let mut seam_bound = finished();
    seam_bound.gap_base = None;
    assert_eq!(report(seam_bound).status(), "incomplete");

    let mut legacy = finished();
    legacy.legacy_gap_binding = true;
    assert_eq!(report(legacy).status(), "incomplete");

    let mut historical = finished();
    historical.head_current = Some(false);
    assert_eq!(report(historical).status(), "incomplete");

    let mut unknown_head = finished();
    unknown_head.head_current = None;
    assert_eq!(report(unknown_head).status(), "incomplete");

    let mut unavailable = finished();
    unavailable.receipt = AgentStatusAttemptReceipt::Unavailable {
        path: None,
        reason: "retained terminal evidence is missing".to_string(),
    };
    assert_eq!(report(unavailable).status(), "incomplete");

    let mut not_advisory = finished();
    not_advisory.receipt = AgentStatusAttemptReceipt::Issued {
        path: "receipt.json".to_string(),
        reading: Box::new(AgentReceiptReading {
            status: Some("invalid".to_string()),
            ..improved()
        }),
    };
    assert_eq!(report(not_advisory).status(), "incomplete");

    let mut open_gap = finished();
    open_gap.receipt = AgentStatusAttemptReceipt::Issued {
        path: "receipt.json".to_string(),
        reading: Box::new(open_gap_reading()),
    };
    assert_eq!(report(open_gap).status(), "incomplete");
}

/// Every status class routes its arm through the canonical decision:
/// the DTO class selects after/restart/none, and the arm prose is
/// unchanged. The (class, DTO class, step) rows below are the mapping
/// contract.
#[test]
fn canonical_decision_selects_the_status_arm() -> Result<(), String> {
    struct Row {
        status_class: &'static str,
        manifest_state: RepairAttemptState,
        receipt: fn() -> AgentStatusAttemptReceipt,
        dto_class: crate::domain::NextActionClass,
        step: Option<&'static str>,
    }
    let rows = vec![
        Row {
            status_class: "awaiting_edit",
            manifest_state: RepairAttemptState::AwaitingEdit,
            receipt: || AgentStatusAttemptReceipt::NotApplicable,
            dto_class: crate::domain::NextActionClass::SatisfyPrerequisite,
            step: Some("repair_attempt_after"),
        },
        Row {
            status_class: "prepared",
            manifest_state: RepairAttemptState::Prepared,
            receipt: || AgentStatusAttemptReceipt::NotApplicable,
            dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
            step: Some("repair_attempt_before"),
        },
        Row {
            status_class: "stale",
            manifest_state: RepairAttemptState::Stale,
            receipt: || AgentStatusAttemptReceipt::NotApplicable,
            dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
            step: Some("repair_attempt_before"),
        },
        Row {
            status_class: "incomparable",
            manifest_state: RepairAttemptState::Incomparable,
            receipt: || AgentStatusAttemptReceipt::NotApplicable,
            dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
            step: Some("repair_attempt_before"),
        },
        Row {
            status_class: "failed",
            manifest_state: RepairAttemptState::Failed,
            receipt: || AgentStatusAttemptReceipt::NotApplicable,
            dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
            step: Some("repair_attempt_before"),
        },
        Row {
            status_class: "limited",
            manifest_state: RepairAttemptState::ReadyToFinish,
            receipt: || AgentStatusAttemptReceipt::Issued {
                path: "receipt.json".to_string(),
                reading: Box::new(open_gap_reading()),
            },
            dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
            step: Some("repair_attempt_before"),
        },
        Row {
            status_class: "limited",
            manifest_state: RepairAttemptState::AwaitingEdit,
            receipt: || AgentStatusAttemptReceipt::NotApplicable,
            dto_class: crate::domain::NextActionClass::InspectDetails,
            step: None,
        },
        Row {
            status_class: "corrupt_or_unavailable",
            manifest_state: RepairAttemptState::ReadyToFinish,
            receipt: || AgentStatusAttemptReceipt::Unreadable,
            dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
            step: Some("repair_attempt_before"),
        },
        Row {
            status_class: "legacy_compatibility_only",
            manifest_state: RepairAttemptState::ReadyToFinish,
            receipt: || AgentStatusAttemptReceipt::NotIssued,
            dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
            step: Some("repair_attempt_before"),
        },
        Row {
            status_class: "legacy_compatibility_only",
            manifest_state: RepairAttemptState::ReadyToFinish,
            receipt: || AgentStatusAttemptReceipt::Issued {
                path: "receipt.json".to_string(),
                reading: Box::new(open_gap_reading()),
            },
            dto_class: crate::domain::NextActionClass::InspectDetails,
            step: None,
        },
        Row {
            status_class: "finished_current",
            manifest_state: RepairAttemptState::ReadyToFinish,
            receipt: || AgentStatusAttemptReceipt::Issued {
                path: "receipt.json".to_string(),
                reading: Box::new(open_gap_reading()),
            },
            dto_class: crate::domain::NextActionClass::TerminalNoAction,
            step: None,
        },
        Row {
            status_class: "finished_historical",
            manifest_state: RepairAttemptState::ReadyToFinish,
            receipt: || AgentStatusAttemptReceipt::Issued {
                path: "receipt.json".to_string(),
                reading: Box::new(open_gap_reading()),
            },
            dto_class: crate::domain::NextActionClass::TerminalNoAction,
            step: None,
        },
    ];
    for row in rows {
        let manifest = canonical_test_manifest(row.manifest_state)?;
        let mut view = canonical_test_view();
        view.receipt = (row.receipt)();
        let manifest_label = "store/repair-attempt-01/attempt.json";
        let canonical = canonical_next_action_for_attempt(
            &manifest,
            &view,
            row.status_class,
            ".",
            manifest_label,
            "",
            false,
        )
        .map_err(|error| format!("{} must project: {error}", row.status_class))?;
        if canonical.action_class() != row.dto_class {
            return Err(format!(
                "{} decided {}, expected {}",
                row.status_class,
                canonical.action_class().as_str(),
                row.dto_class.as_str()
            ));
        }
        // The canonical decision is never executable: status commands
        // are recorded lines, not specs.
        if canonical.is_executable() || canonical.command().is_some() {
            return Err(format!(
                "{} decision must not be executable",
                row.status_class
            ));
        }
        let action =
            attempt_next_action(&manifest, &view, row.status_class, ".", manifest_label, "");
        match (action.as_ref(), row.step) {
            (Some(command), Some(step)) if command.step == step => {}
            (None, None) => {}
            (got, want) => {
                return Err(format!(
                    "{} armed {:?}, expected step {want:?}",
                    row.status_class,
                    got.map(|command| command.step.as_str())
                ));
            }
        }
    }
    Ok(())
}

/// A terminal attempt's recorded after-phase refusal (the edit cage's
/// narration, persisted beside the verdict, #7378) must reach the
/// restart reason `agent status` prints: without the projection the
/// message can only repeat "ended failed" and a fresh session restarts
/// blind to the cause the refusal names.
#[test]
fn failed_restart_reason_projects_the_recorded_terminal_refusal() -> Result<(), String> {
    let manifest = canonical_test_manifest(RepairAttemptState::Failed)?;
    let mut view = canonical_test_view();
    view.last_after_refusal = Some(AgentStatusAfterRefusal {
        reason: "the edit cage refused 1 path(s); only the packet's allowed test surface may change: src/lib.rs (ForbiddenPath). To recover: undo the refused changes, then start a new attempt.".to_string(),
        recorded_unix_ms: 1_700_000_000_000,
        refusal_count: 1,
        retry_budget_exhausted: false,
        history: Vec::new(),
    });
    let action = attempt_next_action(
        &manifest,
        &view,
        "failed",
        ".",
        "store/repair-attempt-01/attempt.json",
        "",
    )
    .ok_or_else(|| "the failed class must arm a restart command".to_string())?;
    if action.step != "repair_attempt_before" {
        return Err(format!("unexpected step: {}", action.step));
    }
    if !action.reason.contains("ended failed") || !action.reason.contains("ForbiddenPath") {
        return Err(format!(
            "the restart reason lost the recorded refusal: {}",
            action.reason
        ));
    }
    Ok(())
}

#[test]
fn canonical_subject_root_uses_the_bound_root_not_the_manifest() -> Result<(), String> {
    // The fixture manifest records "." (the before phase's spelling);
    // the subject must name the caller's bound root (#3999), matching
    // the recorded restart/after commands.
    let manifest = canonical_test_manifest(RepairAttemptState::ReadyToFinish)?;
    let view = canonical_test_view();
    let canonical = canonical_next_action_for_attempt(
        &manifest,
        &view,
        "finished_current",
        "/repo/checkout",
        "store/repair-attempt-01/attempt.json",
        "",
        false,
    )?;
    if canonical.subject().root.as_str() != "/repo/checkout" {
        return Err(format!(
            "subject root must be the bound root, got {:?}",
            canonical.subject().root
        ));
    }
    Ok(())
}

#[test]
fn canonical_terminal_status_carries_receipt_details() -> Result<(), String> {
    let manifest = canonical_test_manifest(RepairAttemptState::ReadyToFinish)?;
    let view = canonical_test_view();
    let manifest_label = "store/repair-attempt-01/attempt.json";
    let canonical = canonical_next_action_for_attempt(
        &manifest,
        &view,
        "finished_current",
        ".",
        manifest_label,
        "",
        false,
    )?;
    match canonical.stop() {
        Some(crate::domain::NextActionStop::TerminalComplete { receipt_ref })
            if receipt_ref == manifest_label => {}
        other => {
            return Err(format!(
                "terminal status stop must name the manifest, got {other:?}"
            ));
        }
    }
    if canonical.alternatives().is_empty() {
        return Err("terminal status must carry its details alternative".to_string());
    }
    if attempt_next_action(
        &manifest,
        &view,
        "finished_current",
        ".",
        manifest_label,
        "",
    )
    .is_some()
    {
        return Err("terminal status armed a continue command".to_string());
    }
    Ok(())
}

#[test]
fn canonical_status_json_embeds_the_decision() -> Result<(), String> {
    let manifest = canonical_test_manifest(RepairAttemptState::AwaitingEdit)?;
    let view = canonical_test_view();
    let report = AgentAttemptStatusReport {
        root: ".".to_string(),
        store: AgentAttemptStatusStore {
            locator: "target/ripr/repair-attempts".to_string(),
            location_class: "default_repository",
            currentness: "present",
        },
        attempt: AgentAttemptStatusAttempt {
            attempt_id: "repair-attempt-0123456789abcdef01234567".to_string(),
            seam_id: Some("seam:demo".to_string()),
            manifest: "store/repair-attempt-01/attempt.json".to_string(),
            state: Some("awaiting_edit"),
            status_class: "awaiting_edit",
            baseline_ambiguous: Some(false),
            baseline_unavailable_reason: None,
            head_current: Some(true),
            currentness: "current",
            evidence_head: Some("abc123".to_string()),
            receipt: None,
            last_after_refusal: None,
            diverged_recovery: None,
            unreadable_reason: None,
        },
        next_action: attempt_next_action(
            &manifest,
            &view,
            "awaiting_edit",
            ".",
            "store/repair-attempt-01/attempt.json",
            "",
        ),
        canonical_next_action: canonical_next_action_for_attempt(
            &manifest,
            &view,
            "awaiting_edit",
            ".",
            "store/repair-attempt-01/attempt.json",
            "",
            false,
        )
        .ok(),
        test_run: None,
        claim_boundary: Vec::new(),
        limitations: Vec::new(),
        non_claims: Vec::new(),
    };
    let rendered = render_agent_attempt_status_json(&report)?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|error| format!("parse status JSON: {error}"))?;
    if value["canonical_next_action"]["action_class"] != "satisfy_prerequisite" {
        return Err(format!(
            "status JSON must embed the canonical decision: {rendered}"
        ));
    }
    if value["canonical_next_action"]["stop"]["kind"] != "provide_input" {
        return Err(format!(
            "status JSON must embed the canonical stop: {rendered}"
        ));
    }
    if value["next_action"]["step"] != "repair_attempt_after" {
        return Err(format!("status JSON lost the after arm: {rendered}"));
    }
    Ok(())
}

/// Control 9 (#6305, renderer half): human and JSON status derive from
/// one semantic state for every attempt state. Both renderers consume
/// the same report value, so the attempt identity, operational state,
/// status class, and receipt presence must agree on both surfaces; the
/// process half (`status_human_and_json_agree_on_live_attempts`) pins
/// live attempts through the façade binary.
#[test]
fn status_projections_agree_for_every_attempt_state() -> Result<(), String> {
    struct Row {
        state: Option<&'static str>,
        status_class: &'static str,
        receipt: Option<AgentStatusAttemptReceipt>,
    }
    let rows = vec![
        Row {
            state: Some("prepared"),
            status_class: "prepared",
            receipt: None,
        },
        Row {
            state: Some("awaiting_edit"),
            status_class: "awaiting_edit",
            receipt: None,
        },
        Row {
            state: Some("ready_to_finish"),
            status_class: "finished_current",
            receipt: Some(AgentStatusAttemptReceipt::Issued {
                path: "target/ripr/repair-attempts/repair-attempt-01/artifacts/agent-receipt.json"
                    .to_string(),
                reading: Box::new(open_gap_reading()),
            }),
        },
        Row {
            state: Some("stale"),
            status_class: "stale",
            receipt: None,
        },
        Row {
            state: Some("incomparable"),
            status_class: "incomparable",
            receipt: Some(AgentStatusAttemptReceipt::Unavailable {
                path: None,
                reason: "retention unreadable".to_string(),
            }),
        },
        Row {
            state: Some("failed"),
            status_class: "failed",
            receipt: None,
        },
        Row {
            state: None,
            status_class: "corrupt_or_unavailable",
            receipt: None,
        },
    ];
    for row in rows {
        let report = AgentAttemptStatusReport {
            root: ".".to_string(),
            store: AgentAttemptStatusStore {
                locator: "target/ripr/repair-attempts".to_string(),
                location_class: "default_repository",
                currentness: "present",
            },
            attempt: AgentAttemptStatusAttempt {
                attempt_id: "repair-attempt-0123456789abcdef01234567".to_string(),
                seam_id: Some("seam:demo".to_string()),
                manifest: "store/repair-attempt-01/attempt.json".to_string(),
                state: row.state,
                status_class: row.status_class,
                baseline_ambiguous: None,
                baseline_unavailable_reason: None,
                head_current: Some(true),
                currentness: "current",
                evidence_head: Some("abc123".to_string()),
                receipt: row.receipt,
                last_after_refusal: None,
                diverged_recovery: None,
                unreadable_reason: None,
            },
            next_action: None,
            canonical_next_action: None,
            test_run: None,
            claim_boundary: Vec::new(),
            limitations: Vec::new(),
            non_claims: Vec::new(),
        };
        let human = render_agent_attempt_status_markdown(&report);
        let rendered = render_agent_attempt_status_json(&report)?;
        let value: Value = serde_json::from_str(&rendered)
            .map_err(|error| format!("parse status JSON: {error}"))?;
        let label = row.status_class;
        if value["attempt"]["attempt_id"] != "repair-attempt-0123456789abcdef01234567" {
            return Err(format!("{label}: JSON lost the attempt id: {rendered}"));
        }
        if !human.contains("repair-attempt-0123456789abcdef01234567") {
            return Err(format!("{label}: human lost the attempt id:\n{human}"));
        }
        if value["attempt"]["status_class"] != label {
            return Err(format!("{label}: JSON lost the class: {rendered}"));
        }
        if !human.contains(&format!("Status: {label}")) {
            return Err(format!("{label}: human lost the class:\n{human}"));
        }
        match row.state {
            Some(state) => {
                if value["attempt"]["state"] != state {
                    return Err(format!("{label}: JSON lost the state: {rendered}"));
                }
                if !human.contains(&format!("Operational state: {state}")) {
                    return Err(format!("{label}: human lost the state:\n{human}"));
                }
            }
            None => {
                if !value["attempt"]["state"].is_null() {
                    return Err(format!("{label}: JSON must null the state: {rendered}"));
                }
                if human.contains("Operational state:") {
                    return Err(format!("{label}: human must omit the state:\n{human}"));
                }
            }
        }
        let receipt_present = !value["attempt"]["receipt"].is_null();
        if receipt_present != human.contains("Receipt:") {
            return Err(format!(
                "{label}: receipt presence disagrees (json={receipt_present}):\n{human}\n{rendered}"
            ));
        }
        if !human.contains("Status names no next action") {
            return Err(format!(
                "{label}: human lost the empty next action:\n{human}"
            ));
        }
        // #15903 control: the re-check sentence belongs to an attempt
        // status could not read, never to a readable one.
        if human.contains("cannot produce a receipt") {
            return Err(format!(
                "{label}: a readable attempt got the unreadable-attempt recovery:\n{human}"
            ));
        }
    }
    Ok(())
}

/// #14146: with several finished attempts, the aggregate test-run reading
/// names the attempt it speaks for, and one attempt's `none recorded`
/// never hides another attempt's caller-reported failure.
#[test]
fn aggregate_test_run_names_each_attempt_and_never_hides_a_reported_failure() -> Result<(), String>
{
    use crate::output::agent_receipt::ReportedTestRun;
    let issued = |id: &str, run: Option<ReportedTestRun>| {
        let mut reading = AgentReceiptReading::from_value(&serde_json::json!({
            "verification": {"status": "verification_not_run"},
            "test_changed": "tests/p.rs"
        }));
        reading.reported_test_run = run;
        let mut attempt = synthetic_attempt(id, &format!("seam-{id}"), "finished", None);
        attempt.receipt = AgentStatusAttemptReceipt::Issued {
            path: format!("{id}/receipt.json"),
            reading: Box::new(reading),
        };
        attempt
    };
    let report_of = |repair_attempts: Vec<AgentStatusRepairAttempt>| AgentStatusReport {
        root: ".".to_string(),
        seam: None,
        artifacts: Vec::new(),
        repair_attempts,
        missing_commands: Vec::new(),
        next_command: None,
        warnings: Vec::new(),
    };
    let failing = ReportedTestRun {
        file: "tests/p.rs".to_string(),
        ran: 1,
        passed: 0,
        failed: 1,
        edited_test: None,
    };

    // A (earlier, no run recorded) and B (reported failure): the reading
    // first in attempt order is A's, which the old aggregate printed alone.
    let report = report_of(vec![issued("a", None), issued("b", Some(failing.clone()))]);
    let markdown = render_agent_status_markdown(&report);
    if !markdown.contains("Test run (attempt `a`): none recorded. ") {
        return Err(format!("A's reading must name its attempt:\n{markdown}"));
    }
    if !markdown.contains(
        "Test run (attempt `b`): reported by the caller, not run by ripr: 1 test(s) ran in `tests/p.rs` (0 passed, 1 failed). The reported run has a failing test",
    ) {
        return Err(format!("B's reported failure must be shown:\n{markdown}"));
    }
    if markdown.find("attempt `b`") > markdown.find("attempt `a`") {
        return Err(format!("the reported failure must come first:\n{markdown}"));
    }
    let json: Value = serde_json::from_str(&render_agent_status_json(&report)?)
        .map_err(|error| format!("parse status JSON: {error}"))?;
    if json["test_run"]["attempt_id"] != "b"
        || json["test_run"]["status"] != "caller_reported"
        || json["test_run"]["failed"] != 1
    {
        return Err(format!(
            "JSON must report B's failure: {}",
            json["test_run"]
        ));
    }

    // One finished attempt keeps the unlabeled line; JSON names it.
    let report = report_of(vec![issued("a", None)]);
    let markdown = render_agent_status_markdown(&report);
    if !markdown.contains("\nTest run: none recorded. ") || markdown.contains("Test run (attempt") {
        return Err(format!("one attempt keeps the plain line:\n{markdown}"));
    }
    let json: Value = serde_json::from_str(&render_agent_status_json(&report)?)
        .map_err(|error| format!("parse status JSON: {error}"))?;
    if json["test_run"]["attempt_id"] != "a" || json["test_run"]["status"] != "not_recorded" {
        return Err(format!(
            "JSON must name the one attempt: {}",
            json["test_run"]
        ));
    }

    // A reported pass ranks behind a missing run on another attempt.
    let passing = ReportedTestRun {
        passed: 1,
        failed: 0,
        edited_test: None,
        ..failing
    };
    let report = report_of(vec![issued("a", Some(passing)), issued("b", None)]);
    let json: Value = serde_json::from_str(&render_agent_status_json(&report)?)
        .map_err(|error| format!("parse status JSON: {error}"))?;
    if json["test_run"]["attempt_id"] != "b" || json["test_run"]["status"] != "not_recorded" {
        return Err(format!(
            "a missing run outranks a reported pass: {}",
            json["test_run"]
        ));
    }
    Ok(())
}

/// Status repeats the repair start of a pilot run in this checkout, in the form
/// pilot writes. A summary that Git tracks reads as absent (#17514).
#[test]
fn agent_status_repeats_only_a_local_pilot_repair_start() -> Result<(), String> {
    let start = "ripr agent repair --root . --seam-id 8f7fa8644fd12280 --phase before";
    for (command, tracked, repeated) in [
        (start.to_string(), false, true),
        (start.to_string(), true, false),
        (
            start.replace("--root .", "--root '/work/R&D; $5'"),
            false,
            true,
        ),
        (start.replace("--root .", "--root /work/R&D"), false, false),
        (format!("{start} --json"), false, false),
    ] {
        let root = unique_agent_status_test_dir("local-pilot-summary");
        write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &serde_json::json!({"next": {"repair_command": command}}).to_string(),
        )?;
        run_git(&root, &["init"])?;
        if tracked {
            run_git(&root, &["add", "--force", PILOT_SUMMARY_ARTIFACT])?;
        }
        let report = build_agent_status_report(&root, Path::new("."));
        let offered = report.next_command.as_ref().map(|next| &next.command);
        assert_eq!(
            offered == Some(&command),
            repeated,
            "tracked: {tracked}, {command}: {offered:?}"
        );
        assert_eq!(
            report
                .warnings
                .iter()
                .any(|warning| warning.kind == "pilot_summary_not_local"),
            tracked,
            "{:?}",
            report.warnings
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    }
    Ok(())
}
