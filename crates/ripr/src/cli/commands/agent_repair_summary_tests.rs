#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::{
    OpenAttemptEnd, SharedWorkflowArtifacts, WORKFLOW_ARTIFACT_BACKUP_SUFFIX,
    gap_closure_summary_lines, repair_after_summary_lines, repair_receipt_summary_lines,
};

#[test]
fn repair_after_summary_names_a_receipt_it_could_not_read() {
    let missing = std::env::temp_dir()
        .join(format!("ripr-missing-receipt-{}", std::process::id()))
        .join("agent-receipt.json");
    let lines = repair_after_summary_lines(&missing, None, None);
    assert_eq!(lines.len(), 1, "expected one read-failure line: {lines:?}");
    // Diagnostics print through human_path: `/` separators on Windows,
    // the native spelling on Unix.
    let printed = if cfg!(windows) {
        missing.display().to_string().replace('\\', "/")
    } else {
        missing.display().to_string()
    };
    let expected_prefix = format!("could not read {printed} to summarize the result: ");
    assert!(
        lines
            .first()
            .is_some_and(|line| line.starts_with(&expected_prefix)),
        "read failure must name the receipt path: {lines:?}"
    );
}

#[test]
fn repair_summary_names_movement_and_next_action_from_the_receipt() {
    let receipt = r#"{
            "status": "advisory",
            "seam": {"seam_id": "67fc764ba37d77bd"},
            "provenance": {"before_class": "weakly_gripped", "after_class": "strongly_gripped", "movement": "improved"},
            "summary": {"next_action": {"summary": "Static grip improved.", "recommended_action": "Run the focused test and keep it only if it passes; ripr did not run it. Then include this receipt in review."}}
        }"#;
    assert_eq!(
        repair_receipt_summary_lines(receipt, None, None),
        vec![
            "result for gap `67fc764ba37d77bd`: weak -> exposed (weakly_gripped -> strongly_gripped, improved). Static grip improved.".to_string(),
            "next: Run the focused test and keep it only if it passes; ripr did not run it. Then include this receipt in review.".to_string(),
        ]
    );
}

/// #14079: a recorded caller-reported run replaces "none recorded" with
/// its counts; a reported failure is named and is never a pass. Without
/// one, a `verification_not_run` receipt keeps the "none recorded" line.
/// #23777: a receipt from a seam-file pair prints what was compared, right
/// after the result it qualifies; a whole-repository receipt prints no such
/// line (the test above pins those lines exactly).
#[test]
fn repair_summary_states_the_seam_file_scope_of_the_receipt() {
    let receipt = r#"{
            "status": "advisory",
            "seam": {"seam_id": "67fc764ba37d77bd"},
            "provenance": {"before_class": "weakly_gripped", "after_class": "strongly_gripped", "movement": "improved"},
            "snapshot_scope": {"kind": "seam_file", "file": "src/pricing.rs", "statement": "ignored: the line is built from `file`"},
            "summary": {"next_action": {"summary": "Static grip improved.", "recommended_action": "Run the focused test."}}
        }"#;
    assert_eq!(
        repair_receipt_summary_lines(receipt, None, None),
        vec![
            "result for gap `67fc764ba37d77bd`: weak -> exposed (weakly_gripped -> strongly_gripped, improved). Static grip improved.".to_string(),
            "scope: This comparison covered only the seams of `src/pricing.rs`; seams in other files were not compared.".to_string(),
            "next: Run the focused test.".to_string(),
        ]
    );
}

#[test]
fn repair_summary_reports_a_recorded_caller_run_instead_of_none_recorded() {
    use crate::output::agent_receipt::ReportedTestRun;
    let receipt = r#"{
            "seam": {"seam_id": "s"},
            "provenance": {"before_class": "weakly_gripped", "after_class": "strongly_gripped", "movement": "improved"},
            "verification": {"status": "verification_not_run"}
        }"#;
    let run = |passed, failed| ReportedTestRun {
        file: "tests/p.rs".to_string(),
        ran: passed + failed,
        passed,
        failed,
        edited_test: None,
    };
    let line = |run: Option<&ReportedTestRun>| {
        repair_receipt_summary_lines(receipt, run, None)
            .into_iter()
            .find(|line| line.starts_with("test run: "))
    };
    assert_eq!(
        line(None).as_deref(),
        Some(
            "test run: none recorded. This receipt compares static evidence only; a failing test can still show `improved`."
        )
    );
    assert_eq!(
        line(Some(&run(1, 0))).as_deref(),
        Some(
            "test run: reported by the caller, not run by ripr: 1 test(s) ran in `tests/p.rs` (1 passed, 0 failed). ripr checked that the result is bound to this attempt, its HEAD and the test file; it did not run or observe the tests, and the receipt's static movement is separate evidence."
        )
    );
    assert_eq!(
        line(Some(&run(0, 1))).as_deref(),
        Some(
            "test run: reported by the caller, not run by ripr: 1 test(s) ran in `tests/p.rs` (0 passed, 1 failed). The reported run has a failing test: make the focused test pass before keeping it. Static movement `improved` does not establish a passing test."
        )
    );
}

#[test]
fn repair_summary_reports_unchanged_movement_verbatim() {
    let receipt = r#"{
            "seam": {"seam_id": "s"},
            "provenance": {"before_class": "weakly_gripped", "after_class": "weakly_gripped", "movement": "unchanged"}
        }"#;
    assert_eq!(
        repair_receipt_summary_lines(receipt, None, None),
        vec![
            "result for gap `s`: weak -> weak (weakly_gripped -> weakly_gripped, unchanged)."
                .to_string()
        ]
    );
}

/// #17339: an `unchanged` finish ends its attempt. Neither branch may
/// forward the receipt's `rerun agent verify`, which needs `--before` and
/// `--after` paths the facade never names; the withheld branch names the
/// edited test file and the by-hand recheck instead of a restart, and never
/// reads the gap as closed.
#[test]
fn repair_summary_routes_an_ended_unchanged_attempt_away_from_agent_verify() {
    let receipt = r#"{
            "status": "advisory",
            "test_changed": "tests/pricing.rs",
            "seam": {"seam_id": "s", "guidance_note": "the discriminate leg is still weak."},
            "provenance": {"before_class": "weakly_gripped", "after_class": "weakly_gripped", "movement": "unchanged"},
            "summary": {"next_action": {"summary": "Static grip did not improve.", "recommended_action": "Strengthen the oracle asserting the changed behavior, then rerun agent verify."}}
        }"#;
    // Without a gap-open reading for the attempt, the receipt's step is
    // forwarded as before (the advanced verify flow owns it).
    assert!(
        repair_receipt_summary_lines(receipt, None, None)
            .iter()
            .any(|line| line.contains("rerun agent verify"))
    );
    let withheld = OpenAttemptEnd {
        restart: None,
        root_arg: "/repo".to_string(),
        base_arg: None,
    };
    let lines = repair_receipt_summary_lines(receipt, None, Some(&withheld));
    assert_eq!(
        lines,
        vec![
            "result for gap `s`: weak -> weak (weakly_gripped -> weakly_gripped, unchanged). Static grip did not improve.".to_string(),
            "the discriminate leg is still weak.".to_string(),
            "next: this attempt has ended with the gap still open, and ripr offers no new repair attempt for it, so `ripr continue` has nothing left to run. By hand, make the test you added in `tests/pricing.rs` assert the exact value the change is meant to produce at the changed input (if the code produces something else, report it instead of asserting it), then rerun `ripr check --root /repo --base <commit before your source change>` to re-read the gap; `ripr status --root /repo` says why no new attempt is offered.".to_string(),
        ]
    );
    // A gap-bound attempt recorded its diff base: the recheck names it.
    let gap_bound = OpenAttemptEnd {
        base_arg: Some("abc123".to_string()),
        ..withheld
    };
    let lines = repair_receipt_summary_lines(receipt, None, Some(&gap_bound));
    assert!(
        lines.iter().any(|line| line
            .contains("rerun `ripr check --root /repo --base abc123` to re-read the gap"))
            && !lines
                .iter()
                .any(|line| line.contains("<commit before your source change>")),
        "{lines:?}"
    );
    let admitted = OpenAttemptEnd {
        restart: Some("ripr repair s --root /repo".to_string()),
        root_arg: "/repo".to_string(),
        base_arg: None,
    };
    let lines = repair_receipt_summary_lines(receipt, None, Some(&admitted));
    assert!(
        lines
            .iter()
            .any(|line| line == "restart: ripr repair s --root /repo")
            && !lines.iter().any(|line| line.contains("rerun agent verify")),
        "{lines:?}"
    );
}

#[test]
fn repair_summary_forwards_the_receipt_owned_next_step_for_a_non_advisory_receipt() {
    let movement = r#""seam": {"seam_id": "s"},
            "provenance": {"before_class": "weakly_gripped", "after_class": "strongly_gripped", "movement": "improved"}"#;
    let result =
        "result for gap `s`: weak -> exposed (weakly_gripped -> strongly_gripped, improved). Static grip improved."
            .to_string();
    let step = "This receipt is not review evidence because its status is `invalid` (Analysis outcome artifact base does not match its typed identity); do not include it in review.";
    let invalid = format!(
        r#"{{"status": "invalid", {movement}, "summary": {{"next_action": {{"summary": "Static grip improved.", "recommended_action": "{step}"}}}}}}"#
    );
    assert_eq!(
        repair_receipt_summary_lines(&invalid, None, None),
        vec![result.clone(), format!("next: {step}")]
    );
    // Without a status nothing vouches for the receipt, so its
    // recommendation is not forwarded.
    let unstated = format!(
        r#"{{{movement}, "summary": {{"next_action": {{"summary": "Static grip improved.", "recommended_action": "Run the focused test and keep it only if it passes; ripr did not run it. Then include this receipt in review."}}}}}}"#
    );
    assert_eq!(
        repair_receipt_summary_lines(&unstated, None, None),
        vec![result]
    );
}

#[test]
fn repair_summary_is_empty_when_the_receipt_lacks_movement() {
    assert!(repair_receipt_summary_lines(r#"{"seam": {"seam_id": "s"}}"#, None, None).is_empty());
    assert!(repair_receipt_summary_lines("not json", None, None).is_empty());
}

fn temp_root(label: &str) -> Result<std::path::PathBuf, String> {
    Ok(std::env::temp_dir().join(format!(
        "ripr-gap-track-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    )))
}

/// A gap-bound after phase now writes its own analysis outcome (its
/// receipt reads it), so it is tracked like the seam path: success keeps
/// the fresh bytes and a terminal refusal restores the prior ones.
#[test]
fn gap_bound_tracking_covers_the_analysis_outcome_it_now_writes() -> Result<(), String> {
    let outcome_rel = crate::agent::loop_commands::WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT;
    for (label, phase_ok, terminal, expected) in [
        ("ok", true, false, b"fresh-outcome".as_slice()),
        ("refused", false, true, b"prior-outcome".as_slice()),
    ] {
        let root = temp_root(label)?;
        let outcome = root.join(outcome_rel);
        let parent = outcome.parent().ok_or("outcome has no parent")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(&outcome, b"prior-outcome").map_err(|error| error.to_string())?;
        let mut tracked = SharedWorkflowArtifacts::track(&root, true)?;
        std::fs::write(&outcome, b"fresh-outcome").map_err(|error| error.to_string())?;
        tracked.note_write(&outcome, b"fresh-outcome")?;
        tracked.resolve(phase_ok, terminal, true)?;
        let kept = std::fs::read(&outcome).map_err(|error| error.to_string());
        let leftovers = parent
            .read_dir()
            .map_err(|error| error.to_string())?
            .filter_map(Result::ok)
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .ends_with(WORKFLOW_ARTIFACT_BACKUP_SUFFIX)
            });
        let _ = std::fs::remove_dir_all(&root);
        if kept? != expected || leftovers {
            return Err(format!(
                "{label}: gap-bound tracking left the wrong analysis outcome"
            ));
        }
    }
    Ok(())
}

#[test]
fn tracking_refuses_unknown_backup_without_touching_either_file() -> Result<(), String> {
    let root = temp_root("collision")?;
    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow).map_err(|error| error.to_string())?;
    let current = workflow.join("after.check-findings.json");
    let backup = workflow.join("after.check-findings.json.ripr-preattempt-backup");
    std::fs::write(&current, b"current").map_err(|error| error.to_string())?;
    std::fs::write(&backup, b"unknown").map_err(|error| error.to_string())?;
    let result = SharedWorkflowArtifacts::track(&root, true);
    let preserved = std::fs::read(&current).map_err(|error| error.to_string())? == b"current"
        && std::fs::read(&backup).map_err(|error| error.to_string())? == b"unknown";
    let _ = std::fs::remove_dir_all(&root);
    if result.is_ok() || !preserved {
        return Err("unknown backup was accepted or changed".to_string());
    }
    Ok(())
}

#[test]
fn tracking_preserves_backup_when_another_writer_changes_projection() -> Result<(), String> {
    let root = temp_root("outside-write")?;
    let path = root.join("target/ripr/workflow/after.check-findings.json");
    std::fs::create_dir_all(path.parent().ok_or("missing parent")?)
        .map_err(|error| error.to_string())?;
    std::fs::write(&path, b"prior").map_err(|error| error.to_string())?;
    let mut tracked = SharedWorkflowArtifacts::track(&root, true)?;
    std::fs::write(&path, b"phase").map_err(|error| error.to_string())?;
    tracked.note_write(&path, b"phase")?;
    std::fs::write(&path, b"outside").map_err(|error| error.to_string())?;
    let backup = path.with_extension("json.ripr-preattempt-backup");
    let refused = tracked.resolve(false, true, true).is_err();
    let preserved = std::fs::read(&path).map_err(|error| error.to_string())? == b"outside"
        && std::fs::read(&backup).map_err(|error| error.to_string())? == b"prior";
    let _ = std::fs::remove_dir_all(&root);
    if !refused || !preserved {
        return Err("outside writer or backup was overwritten".to_string());
    }
    Ok(())
}

#[test]
fn later_conflict_preserves_every_previously_validated_backup() -> Result<(), String> {
    let root = temp_root("later-conflict")?;
    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow).map_err(|error| error.to_string())?;
    let first = workflow.join("after.check-findings.json");
    let second = workflow.join("agent-verify.json");
    std::fs::write(&first, b"first prior").map_err(|error| error.to_string())?;
    std::fs::write(&second, b"second prior").map_err(|error| error.to_string())?;
    let mut tracked = SharedWorkflowArtifacts::track(&root, true)?;
    std::fs::write(&first, b"first phase").map_err(|error| error.to_string())?;
    tracked.note_write(&first, b"first phase")?;
    std::fs::write(&second, b"second phase").map_err(|error| error.to_string())?;
    tracked.note_write(&second, b"second phase")?;
    std::fs::write(&second, b"outside").map_err(|error| error.to_string())?;
    let refused = tracked.resolve(true, false, true).is_err();
    let first_backup = workflow.join("after.check-findings.json.ripr-preattempt-backup");
    let second_backup = workflow.join("agent-verify.json.ripr-preattempt-backup");
    let preserved = std::fs::read(&first_backup).map_err(|error| error.to_string())?
        == b"first prior"
        && std::fs::read(&second_backup).map_err(|error| error.to_string())? == b"second prior"
        && std::fs::read(&second).map_err(|error| error.to_string())? == b"outside";
    let _ = std::fs::remove_dir_all(&root);
    if !refused || !preserved {
        return Err("later conflict lost an earlier backup".to_string());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn failed_restore_keeps_the_original_backup() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let root = temp_root("restore-denied")?;
    let path = root.join("target/ripr/workflow/after.check-findings.json");
    let directory = path.parent().ok_or("missing parent")?;
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    std::fs::write(&path, b"prior").map_err(|error| error.to_string())?;
    let mut tracked = SharedWorkflowArtifacts::track(&root, true)?;
    std::fs::write(&path, b"phase").map_err(|error| error.to_string())?;
    tracked.note_write(&path, b"phase")?;
    let permissions = std::fs::metadata(directory)
        .map_err(|error| error.to_string())?
        .permissions();
    std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o555))
        .map_err(|error| error.to_string())?;
    let probe = directory.join("restore-permission-probe");
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            std::fs::set_permissions(directory, permissions).map_err(|error| error.to_string())?;
            std::fs::remove_file(&probe).map_err(|error| error.to_string())?;
            tracked.resolve(false, true, true)?;
            let _ = std::fs::remove_dir_all(&root);
            eprintln!("permission-denial premise unavailable: workflow directory is writable");
            return Ok(());
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
        Err(error) => {
            std::fs::set_permissions(directory, permissions).map_err(|error| error.to_string())?;
            return Err(format!("permission probe failed unexpectedly: {error}"));
        }
    }
    let result = tracked.resolve(false, true, true);
    std::fs::set_permissions(directory, permissions).map_err(|error| error.to_string())?;
    let backup = path.with_extension("json.ripr-preattempt-backup");
    let intact = std::fs::read(&backup).map_err(|error| error.to_string())? == b"prior"
        && std::fs::read(&path).map_err(|error| error.to_string())? == b"phase";
    let _ = std::fs::remove_dir_all(&root);
    if result.is_ok() || !intact {
        return Err(
            "denied restore lost the original backup or changed the phase output".to_string(),
        );
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn tracking_restores_original_mode_on_refusal() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let root = temp_root("restore-mode")?;
    let path = root.join("target/ripr/workflow/after.check-findings.json");
    std::fs::create_dir_all(path.parent().ok_or("missing parent")?)
        .map_err(|error| error.to_string())?;
    std::fs::write(&path, b"prior").map_err(|error| error.to_string())?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o751))
        .map_err(|error| error.to_string())?;
    let mut tracked = SharedWorkflowArtifacts::track(&root, true)?;
    std::fs::write(&path, b"phase").map_err(|error| error.to_string())?;
    tracked.note_write(&path, b"phase")?;
    tracked.resolve(false, true, true)?;
    let restored = std::fs::read(&path).map_err(|error| error.to_string())? == b"prior"
        && std::fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .permissions()
            .mode()
            & 0o777
            == 0o751;
    let _ = std::fs::remove_dir_all(&root);
    if !restored {
        return Err("prior bytes or mode not restored".to_string());
    }
    Ok(())
}

#[test]
fn tracked_byte_outputs_refuse_oversize_before_mutation_and_resolve_cleanly() -> Result<(), String>
{
    let oversized = vec![b'x'; crate::edit_cage::MAX_CAPTURE_FILE_BYTES as usize + 1];
    for gap_bound in [false, true] {
        for existed in [false, true] {
            let root = temp_root("tracked-output-size")?;
            std::fs::create_dir_all(root.join("target/ripr/workflow"))
                .map_err(|error| error.to_string())?;
            let paths = [
                root.join("target/ripr/workflow").join(if gap_bound {
                    "after.check-findings.json"
                } else {
                    "after.repo-exposure.json"
                }),
                root.join("target/ripr/workflow/agent-verify.json"),
                root.join("target/ripr/workflow/analysis-outcome.json"),
            ];
            if existed {
                for path in &paths {
                    std::fs::write(path, b"prior").map_err(|error| error.to_string())?;
                }
            }
            let mut tracked = SharedWorkflowArtifacts::track(&root, gap_bound)?;
            for path in &paths {
                assert!(tracked.write(path, &oversized).is_err());
                if existed {
                    assert_eq!(
                        std::fs::read(path).map_err(|error| error.to_string())?,
                        b"prior"
                    );
                } else {
                    assert!(
                        !path.exists(),
                        "oversized output created {}",
                        path.display()
                    );
                }
            }
            tracked.resolve(false, false, false)?;
            // A clean retry must not encounter an abandoned backup.
            SharedWorkflowArtifacts::track(&root, gap_bound)?.resolve(true, false, false)?;
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[test]
fn snapshot_publication_streams_before_and_bounds_after_before_replacement() -> Result<(), String> {
    use std::io::Write as _;
    let root = temp_root("snapshot-size-boundary")?;
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let path = root.join("snapshot.json");
    let limit = crate::edit_cage::MAX_CAPTURE_FILE_BYTES;
    let render = |writer: &mut std::io::BufWriter<&mut std::fs::File>| -> Result<(), String> {
        let block = [b'x'; 8192];
        for _ in 0..(limit / block.len() as u64) {
            writer
                .write_all(&block)
                .map_err(|error| error.to_string())?;
        }
        writer.write_all(b"x").map_err(|error| error.to_string())
    };
    super::publish_agent_snapshot(&path, None, render)?;
    assert_eq!(
        std::fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .len(),
        limit + 1
    );
    std::fs::write(&path, b"prior snapshot").map_err(|error| error.to_string())?;
    let refused = super::publish_agent_snapshot(&path, Some(limit), render);
    assert!(refused.is_err(), "oversized after snapshot must refuse");
    assert_eq!(
        std::fs::read(&path).map_err(|error| error.to_string())?,
        b"prior snapshot"
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn tracking_refuses_an_oversized_projection_without_mutating_it() -> Result<(), String> {
    let root = temp_root("oversized")?;
    let path = root.join("target/ripr/workflow/after.check-findings.json");
    std::fs::create_dir_all(path.parent().ok_or("missing parent")?)
        .map_err(|error| error.to_string())?;
    let file = std::fs::File::create(&path).map_err(|error| error.to_string())?;
    file.set_len(crate::edit_cage::MAX_CAPTURE_FILE_BYTES + 1)
        .map_err(|error| error.to_string())?;
    drop(file);
    let result = SharedWorkflowArtifacts::track(&root, true);
    let unchanged = std::fs::metadata(&path)
        .map_err(|error| error.to_string())?
        .len()
        == crate::edit_cage::MAX_CAPTURE_FILE_BYTES + 1;
    let _ = std::fs::remove_dir_all(&root);
    if result.is_ok() || !unchanged {
        return Err("oversized projection was accepted or changed".to_string());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn tracking_refuses_a_symlinked_workflow_ancestor() -> Result<(), String> {
    let root = temp_root("symlink-parent")?;
    let outside = temp_root("symlink-outside")?;
    std::fs::create_dir_all(root.join("target/ripr")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|error| error.to_string())?;
    let sentinel = outside.join("after.check-findings.json");
    std::fs::write(&sentinel, b"outside").map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink(&outside, root.join("target/ripr/workflow"))
        .map_err(|error| error.to_string())?;
    let result = SharedWorkflowArtifacts::track(&root, true);
    let intact = std::fs::read(&sentinel).map_err(|error| error.to_string())? == b"outside";
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    if result.is_ok() || !intact {
        return Err("symlinked workflow was accepted or changed".to_string());
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn tracking_removes_readonly_backup_after_unchanged_phase() -> Result<(), String> {
    let root = temp_root("readonly")?;
    let path = root.join("target/ripr/workflow/after.check-findings.json");
    std::fs::create_dir_all(path.parent().ok_or("missing parent")?)
        .map_err(|error| error.to_string())?;
    std::fs::write(&path, b"prior").map_err(|error| error.to_string())?;
    let original_permissions = std::fs::metadata(&path)
        .map_err(|error| error.to_string())?
        .permissions();
    let mut permissions = original_permissions.clone();
    permissions.set_readonly(true);
    std::fs::set_permissions(&path, permissions).map_err(|error| error.to_string())?;
    let tracked = SharedWorkflowArtifacts::track(&root, true)?;
    let backup = path.with_extension("json.ripr-preattempt-backup");
    if !std::fs::metadata(&backup)
        .map_err(|error| error.to_string())?
        .permissions()
        .readonly()
    {
        return Err("readonly backup premise was not established".to_string());
    }
    tracked.resolve(true, false, false)?;
    if backup.exists() {
        return Err("readonly backup remained".to_string());
    }
    if std::fs::read(&path).map_err(|error| error.to_string())? != b"prior"
        || !std::fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .permissions()
            .readonly()
    {
        return Err("unchanged readonly projection was modified".to_string());
    }
    std::fs::set_permissions(&path, original_permissions).map_err(|error| error.to_string())?;
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn gap_closure_narration_names_the_gap_and_its_classifications() -> Result<(), String> {
    let verify = serde_json::json!({"bound_gap": {
        "gap_id": "g1", "before_classification": "weakly_exposed",
        "after_classification": "exposed", "file": "src/a.ts", "line": 7, "closed": true}});
    let lines = gap_closure_summary_lines(&verify);
    if lines != vec!["gap g1 closed: weakly_exposed -> exposed at src/a.ts:7.".to_string()] {
        return Err(format!("unexpected closure narration: {lines:?}"));
    }
    // An unbound verify document narrates no closure.
    if !gap_closure_summary_lines(&serde_json::json!({})).is_empty() {
        return Err("an unbound verify document narrated a closure".to_string());
    }
    Ok(())
}
