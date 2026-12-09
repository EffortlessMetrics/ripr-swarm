#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;
use crate::app::feedback::FEEDBACK_DIRECTORY;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_root(label: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "ripr-feedback-cli-{label}-{}-{stamp}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).map_err(|error| format!("create: {error}"))?;
    Ok(path)
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn unknown_feedback_subcommand_suggests_record_for_recrod() {
    assert_eq!(
        run_feedback(&args(&["recrod"])),
        Err(
            "unknown feedback subcommand \"recrod\". Did you mean `record`? Accepted: record, export."
                .to_string()
        )
    );
}

// #7781: feedback export refuses a checked-in `target` link that escapes
// the workspace before it reads or writes anything under it.
#[cfg(unix)]
#[test]
fn export_refuses_target_symlink_escaping_the_workspace() -> Result<(), String> {
    if std::env::var("RIPR_CACHE_DIR").is_ok_and(|value| !value.trim().is_empty()) {
        return Ok(());
    }
    let base = unique_root("hostile-target")?;
    let ws = base.join("ws");
    let outside = base.join("outside");
    fs::create_dir_all(&ws).map_err(|e| e.to_string())?;
    fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, ws.join("target")).map_err(|e| e.to_string())?;
    let result = run_export(&args(&["--root", &ws.display().to_string()]));
    let _ = fs::remove_dir_all(&base);
    let error = result.err().ok_or("hostile target link must be refused")?;
    assert!(error.contains("RIPR_CACHE_DIR"), "{error}");
    Ok(())
}

#[test]
fn public_cli_records_idempotently_and_rejects_file_line_identity() -> Result<(), String> {
    let root = unique_root("cli-record")?;
    let root_s = root.to_string_lossy().into_owned();
    run_feedback(&args(&[
        "record",
        "--root",
        &root_s,
        "--snapshot",
        "snap-1",
        "--reason",
        "useful_limitation",
        "--idempotency-key",
        "cli-key",
        "--actor",
        "human",
    ]))?;
    run_feedback(&args(&[
        "record",
        "--root",
        &root_s,
        "--snapshot",
        "snap-1",
        "--reason",
        "useful_limitation",
        "--idempotency-key",
        "cli-key",
        "--actor",
        "human",
    ]))?;
    let files: Vec<_> = fs::read_dir(root.join(FEEDBACK_DIRECTORY))
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    assert_eq!(files.len(), 1);

    let file_line = run_feedback(&args(&[
        "record",
        "--file",
        "src/lib.rs",
        "--line",
        "12",
        "--reason",
        "useful_actionable",
    ]))
    .err()
    .ok_or_else(|| "file/line".to_string())?;
    assert!(file_line.contains("not file/line"));

    let mismatch = run_feedback(&args(&[
        "record",
        "--root",
        &root_s,
        "--snapshot",
        "snap-2",
        "--reason",
        "wrong_target",
        "--idempotency-key",
        "cli-key",
        "--actor",
        "human",
    ]))
    .err()
    .ok_or_else(|| "conflict".to_string())?;
    assert!(mismatch.contains("idempotency conflict"));
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn public_cli_export_joins_without_network_or_policy_verbs() -> Result<(), String> {
    let root = unique_root("cli-export")?;
    let root_s = root.to_string_lossy().into_owned();
    run_feedback(&args(&[
        "record",
        "--root",
        &root_s,
        "--snapshot",
        "snap-1",
        "--item",
        "gap:alpha",
        "--reason",
        "intentional_defensive_code",
        "--actor",
        "human",
        "--idempotency-key",
        "no-action",
    ]))?;
    let out = root.join("join.json");
    let out_s = out.to_string_lossy().into_owned();
    run_feedback(&args(&[
        "export", "--root", &root_s, "--out", &out_s, "--json",
    ]))?;
    let join: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&out).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    assert_eq!(join["kind"], "usefulness_feedback_join");
    assert_eq!(join["denominators"]["receipts_total"], 1);
    assert!(join["reviewed_human_useful_rate"].is_null());
    assert!(!FEEDBACK_HELP.contains("http://"));
    assert!(!FEEDBACK_HELP.contains("https://"));
    assert!(FEEDBACK_HELP.contains("No network"));
    assert!(FEEDBACK_HELP.contains("Non-effects"));
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn public_cli_rejects_other_without_judgment_and_mismatched_class() -> Result<(), String> {
    let root = unique_root("cli-other")?;
    let root_s = root.to_string_lossy().into_owned();
    let missing_judgment = run_feedback(&args(&[
        "record",
        "--root",
        &root_s,
        "--snapshot",
        "snap-1",
        "--reason",
        "other",
        "--note",
        "custom",
    ]))
    .err()
    .ok_or_else(|| "other needs judgment".to_string())?;
    assert!(missing_judgment.contains("--judgment"));

    let mismatch = run_feedback(&args(&[
        "record",
        "--root",
        &root_s,
        "--snapshot",
        "snap-1",
        "--reason",
        "useful_limitation",
        "--judgment",
        "incorrect",
    ]))
    .err()
    .ok_or_else(|| "class mismatch".to_string())?;
    assert!(mismatch.contains("--judgment"));
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn help_states_writes_privacy_output_and_non_effects() {
    for body in [FEEDBACK_HELP, FEEDBACK_RECORD_HELP, FEEDBACK_EXPORT_HELP] {
        assert!(body.contains("ripr feedback"));
        assert!(body.contains("target/ripr/feedback"));
    }
    assert!(FEEDBACK_HELP.contains("schema_version 0.1"));
    assert!(FEEDBACK_HELP.contains("usefulness_feedback_receipt"));
    assert!(FEEDBACK_RECORD_HELP.contains("file/line"));
    assert!(FEEDBACK_EXPORT_HELP.contains("success percentages"));
    assert!(FEEDBACK_RECORD_HELP.contains("does not suppress"));
    assert!(FEEDBACK_RECORD_HELP.contains("--file PATH"));
    assert!(FEEDBACK_RECORD_HELP.contains("--line N"));
}
