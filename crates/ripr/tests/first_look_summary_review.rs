//! #20339: `docs/ADOPTING_IN_CI.md` says `blocked` in the job summary means
//! the pull request analysis did not run. A start-here packet that read the
//! analysis and only found no ready repair must not print it: next to an
//! advisory gate it reads as a merge block that the author cannot clear.

use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::Command;

const COMMENTS: &str = "target/ripr/review/comments.json";
const START_HERE: &str = "target/ripr/reports/start-here.json";
const CHECK: &str = "target/ripr/pr/check.json";
const REASON: &str = "1 weak finding at `src/lib.rs:2`. Read them with the one command below.";
const MANUAL_REVIEW: &str =
    "manual review needed; no finding on this change comes with a ready repair";

/// Workflow settings the summary otherwise reads from the environment.
const SETTINGS: [&str; 7] = [
    "GITHUB_BASE_REF",
    "GITHUB_EVENT_NAME",
    "GITHUB_EVENT_PATH",
    "RIPR_GATE_MODE",
    "RIPR_UPLOAD_SARIF",
    "RIPR_GATE_BASELINE",
    "RIPR_COMMENT_MODE",
];

fn write(root: &Path, relative: &str, body: &Value) -> Result<(), String> {
    let path = root.join(relative);
    let parent = path.parent().ok_or("report path has no parent")?;
    fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    fs::write(&path, body.to_string()).map_err(|err| err.to_string())
}

fn ci_summary(root: &Path, extra: &[&str]) -> Result<String, String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command
        .args(["reports", "ci-summary", "--base-ref", "main", "--root"])
        .arg(root)
        .args(extra);
    for name in SETTINGS {
        command.env_remove(name);
    }
    let output = command.output().map_err(|err| err.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    String::from_utf8(output.stdout).map_err(|err| err.to_string())
}

/// The packet `ripr first-pr` writes for a `blocked` selection.
fn packet(root: &Path, state: &str, reason_code: Option<&str>) -> Value {
    let command = format!(
        "ripr check --root {} --base origin/main --format human-full",
        root.display()
    );
    let mut packet = json!({
        "kind": "first_pr_start_here",
        "status": "blocked",
        "selected": {
            "state": state,
            "output_state": "missing_artifacts",
            "message": REASON,
            "next_command": command,
        },
        "warnings": [REASON],
    });
    if let Some(code) = reason_code {
        packet["selected"]["reason_code"] = json!(code);
    }
    packet
}

/// The compact pull request page and the first-run section of the full page.
fn pages(root: &Path) -> Result<(String, String), String> {
    let compact = ci_summary(root, &[])?;
    if !compact.contains("### Reports in the `ripr-reports` artifact") {
        return Err(format!("not the compact page:\n{compact}"));
    }
    let full = ci_summary(root, &["--full"])?;
    let first_run = full
        .split("#### First-run status\n")
        .nth(1)
        .and_then(|rest| rest.split("\n### ").next())
        .ok_or("the full page has no first-run section")?;
    Ok((compact, first_run.to_string()))
}

#[test]
fn a_packet_with_no_ready_repair_is_not_called_blocked() -> Result<(), String> {
    for code in [
        "changed_gaps_without_repair_start",
        "source_currentness_unavailable",
    ] {
        let temp = tempfile::tempdir().map_err(|err| err.to_string())?;
        let root = temp.path().canonicalize().map_err(|err| err.to_string())?;
        write(&root, COMMENTS, &json!({"comments": []}))?;
        write(
            &root,
            START_HERE,
            &packet(&root, "blocked_artifact", Some(code)),
        )?;
        let (compact, first_run) = pages(&root)?;
        assert!(
            compact.contains(&format!(
                "- Start-here packet: {MANUAL_REVIEW}.\n- Reason: ``{REASON}``\n- Next command: `ripr check --root . --base origin/main --format human-full`\n"
            )),
            "{code}:\n{compact}"
        );
        assert!(!compact.contains("blocked"), "{code}:\n{compact}");
        assert!(
            first_run.starts_with(&format!(
                "- Status: {MANUAL_REVIEW}\n- Reason: ``{REASON}``\n"
            )),
            "{code}:\n{first_run}"
        );
        assert!(!first_run.contains("blocked"), "{code}:\n{first_run}");
        assert!(
            first_run.contains("- Safe next action command: `ripr check --root . "),
            "{code}:\n{first_run}"
        );
    }
    Ok(())
}

/// Fail closed: a packet that could not read its inputs, or one with a reason
/// code this summary does not know, keeps `blocked`.
#[test]
fn a_packet_that_could_not_be_composed_stays_blocked() -> Result<(), String> {
    for (state, code) in [
        ("blocked_artifact", None),
        ("blocked_artifact", Some("check_output_relative_root")),
        ("wrong_root", Some("check_output_wrong_root")),
        ("stale_artifact", Some("changed_gaps_without_repair_start")),
    ] {
        let temp = tempfile::tempdir().map_err(|err| err.to_string())?;
        let root = temp.path();
        write(root, COMMENTS, &json!({"comments": []}))?;
        write(root, START_HERE, &packet(root, state, code))?;
        let (compact, first_run) = pages(root)?;
        assert!(
            compact.contains("- Start-here packet: blocked.\n"),
            "{state} {code:?}:\n{compact}"
        );
        assert!(
            first_run.contains(&format!(
                "- Status: `blocked`\n- Selected state: `{state}`\n"
            )),
            "{state} {code:?}:\n{first_run}"
        );
        assert!(!compact.contains("manual review"), "{compact}");
        assert!(!first_run.contains("manual review"), "{first_run}");
    }
    Ok(())
}

/// A declined pull request check means the analysis did not run, whatever the
/// packet beside it says.
#[test]
fn a_declined_check_keeps_blocked() -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|err| err.to_string())?;
    let root = temp.path();
    write(root, COMMENTS, &json!({"comments": []}))?;
    write(
        root,
        START_HERE,
        &packet(
            root,
            "blocked_artifact",
            Some("changed_gaps_without_repair_start"),
        ),
    )?;
    write(
        root,
        CHECK,
        &json!({
            "analysis_scope": {
                "run_status": "diff_scope_oversized",
                "downstream_consumable": false,
            },
            "run_limitations": [{
                "run_status": "diff_scope_oversized",
                "downstream_consumable": false,
                "message": "analysis was not run.",
                "repair_route": "analysis/diff-scope-budget",
            }],
        }),
    )?;
    let (compact, first_run) = pages(root)?;
    assert!(
        compact.contains("#### PR analysis did not run\n"),
        "{compact}"
    );
    assert!(
        compact.contains("- Start-here packet: blocked.\n"),
        "{compact}"
    );
    assert!(first_run.contains("- Status: `blocked`\n"), "{first_run}");
    Ok(())
}
