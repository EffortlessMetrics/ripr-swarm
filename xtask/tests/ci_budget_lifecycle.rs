//! Synthetic, attempt-specific evidence through the real report writer.
use serde_json::{Value, json};
use std::fs;

#[path = "common/xtask_bin.rs"]
mod xtask_bin;

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const LOST: &str = "The runner has received a shutdown signal.";
const REPLACED: &str = "Canceling since a higher priority waiting request for review-42 exists";

fn sample(id: u64, conclusion: &str, messages: &[&str], steps: Value) -> Value {
    let job = id * 10;
    let annotations: Vec<_> = messages
        .iter()
        .map(|m| {
            json!({
                "path": ".github", "annotation_level": "failure", "message": m
            })
        })
        .collect();
    json!({
        "databaseId": id, "status": "completed", "conclusion": conclusion,
        "headSha": HEAD, "attempt": 2,
        "jobs": [{"databaseId": job, "name": "gate", "status": "completed",
            "conclusion": conclusion, "native_job": {
                "id": job, "runner_id": 8, "started_at": "2026-11-01T03:00:01Z", "run_id": id, "run_attempt": 2, "head_sha": HEAD,
                "name": "gate", "status": "completed", "conclusion": conclusion, "steps": steps
            }, "annotations": annotations}]
    })
}

#[test]
fn report_keeps_native_outcomes_and_attempts_distinct() -> Result<(), Box<dyn std::error::Error>> {
    let failed_step = json!([{"name":"Required Rust tests", "number":4, "status":"completed","conclusion":"failure"}]);
    let mut product = sample(100, "failure", &[LOST], failed_step);
    product["failed_log"] = json!("##[error]The runner has received a shutdown signal.");
    let interrupted = sample(101, "failure", &[LOST], json!([]));
    let superseded = sample(102, "cancelled", &[REPLACED], json!([]));
    let mut unknown = sample(103, "cancelled", &[], json!([]));
    unknown["failed_log"] = json!("Process completed with exit code 143.");
    let mut stale = sample(104, "cancelled", &[REPLACED], json!([]));
    stale["jobs"][0]["native_job"]["run_attempt"] = json!(1);
    let mut jobless = sample(105, "cancelled", &[], json!([]));
    jobless["jobs"] = json!([]);
    let conflicting = sample(106, "cancelled", &[LOST, REPLACED], json!([]));
    let mut bare_exit = sample(107, "failure", &[], json!([]));
    bare_exit["failed_log"] = json!("Process completed with exit code 143.");
    let malformed = sample(108, "cancelled", &[LOST], json!([{}]));
    let mut other_head = sample(109, "cancelled", &[REPLACED], json!([]));
    other_head["jobs"][0]["native_job"]["head_sha"] =
        json!("1111111111111111111111111111111111111111");
    let wrong_conclusion = sample(110, "failure", &[REPLACED], json!([]));
    let mut unassigned = sample(111, "cancelled", &[LOST], json!([]));
    unassigned["jobs"][0]["native_job"]["runner_id"] = json!(0);
    let mut no_start = sample(112, "cancelled", &[LOST], json!([]));
    no_start["jobs"][0]["native_job"]["started_at"] = Value::Null;
    // A matching sentinel on both sides cannot identify an Actions run.
    let mut zero_run = interrupted.clone();
    zero_run["databaseId"] = json!(0);
    zero_run["jobs"][0]["native_job"]["run_id"] = json!(0);
    // A completed product step on a job never assigned or started is inconsistent.
    let failed = |name: &str| json!([{"name": name, "number": 4, "status": "completed", "conclusion": "failure"}]);
    let mut product_unassigned = sample(113, "failure", &[], failed("Required Rust tests"));
    product_unassigned["jobs"][0]["native_job"]["runner_id"] = json!(0);
    let mut product_no_start = sample(114, "failure", &[], failed("Required Rust tests"));
    product_no_start["jobs"][0]["native_job"]["started_at"] = Value::Null;
    // Only a canonical shard n of total with 1 <= n <= total is a product step.
    let shard_zero = sample(
        115,
        "failure",
        &[],
        failed("Required Rust tests (shard 0 of 0)"),
    );
    let shard_over = sample(
        116,
        "failure",
        &[],
        failed("Required Rust tests (shard 3 of 2)"),
    );
    let shard_padded = sample(
        117,
        "failure",
        &[],
        failed("Required Rust tests (shard 01 of 2)"),
    );
    let shard_real = sample(
        118,
        "failure",
        &[LOST],
        failed("Required Rust tests (shard 1 of 2)"),
    );
    let packed = "Required Rust tests (concurrent native partitions)";
    let packed_failure = sample(119, "failure", &[LOST], failed(packed));
    let fixture = json!([
        zero_run,
        product_unassigned,
        product_no_start,
        shard_zero,
        shard_over,
        shard_padded,
        shard_real,
        packed_failure,
        product,
        interrupted,
        superseded,
        unknown,
        stale,
        jobless,
        conflicting,
        bare_exit,
        malformed,
        other_head,
        wrong_conclusion,
        unassigned,
        no_start
    ]);
    let dir = std::env::temp_dir().join(format!("ripr-ci-budget-lifecycle-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("runs.json"), fixture.to_string())?;
    let output = xtask_bin::output(|cmd| {
        cmd.current_dir(&dir)
            .args(["ci-budget", "--input", "runs.json"]);
    })?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = dir.join("target/ripr/reports");
    let body: Value = serde_json::from_slice(&fs::read(report.join("ci-budget.json"))?)?;
    let md = fs::read_to_string(report.join("ci-budget.md"))?;
    let rows = body["lifecycle"]
        .as_array()
        .ok_or("missing lifecycle rows")?;
    assert_eq!(rows.len(), 21);
    for (id, category, evidence) in [
        (0, "unknown", "identity"),
        (
            113,
            "unknown",
            "runner assignment or start unavailable; native step 4",
        ),
        (
            114,
            "unknown",
            "runner assignment or start unavailable; native step 4",
        ),
        (115, "unknown", "outside recognized product steps"),
        (116, "unknown", "outside recognized product steps"),
        (117, "unknown", "outside recognized product steps"),
        (118, "product_failed", "Required Rust tests (shard 1 of 2)"),
        (119, "product_failed", packed),
        (100, "product_failed", "Required Rust tests"),
        (101, "runner_interruption_reported", LOST),
        (102, "supersession_reported", REPLACED),
        (103, "unknown", "no distinguishing"),
        (104, "unknown", "identity"),
        (105, "unknown", "no terminal"),
        (106, "unknown", "conflicting"),
        (107, "unknown", "Process completed with exit code 143."),
        (108, "unknown", "native step incomplete"),
        (109, "unknown", "identity"),
        (110, "unknown", "no distinguishing"),
        (111, "unknown", "runner assignment or start unavailable"),
        (112, "unknown", "runner assignment or start unavailable"),
    ] {
        let row = rows
            .iter()
            .find(|r| r["run_id"] == id)
            .ok_or("missing run")?;
        assert_eq!(row["category"], category, "{row}");
        assert_eq!(row["attempt"], 2);
        assert_eq!(row["head_sha"], HEAD);
        if id == 0 {
            assert_eq!(row["job_id"], 1010);
        } else if id != 105 {
            assert_eq!(row["job_id"], id * 10);
        }
        assert!(
            row["evidence"]
                .as_str()
                .is_some_and(|s| s.contains(evidence)),
            "{row}"
        );
        assert!(
            md.lines().any(|l| l.contains(&format!("| {id} | 2 |"))
                && l.contains(category)
                && l.contains(evidence)),
            "missing Markdown finding for {id}"
        );
    }
    assert_eq!(body["failure_classification"]["unknown"], 8);
    assert_eq!(body["failure_classification"]["product"], 3);
    assert_eq!(
        body["failure_classification"]["runner_interruption_reported"],
        1
    );
    assert_eq!(body["failure_classification"]["infra_other"], 0);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn duplicate_job_records_withhold_attribution() -> Result<(), Box<dyn std::error::Error>> {
    // Two records for one run, attempt and job that disagree. Neither is authoritative.
    let interrupted = sample(130, "failure", &[LOST], json!([]));
    let mut superseded = sample(130, "cancelled", &[REPLACED], json!([]));
    superseded["failed_log"] = json!("");
    // Control: the same two diagnostics on distinct job IDs stay individually attributable.
    let mut distinct = sample(131, "cancelled", &[LOST], json!([]));
    let mut other = sample(131, "cancelled", &[REPLACED], json!([]))["jobs"][0].take();
    other["databaseId"] = json!(1311);
    other["native_job"]["id"] = json!(1311);
    distinct["jobs"]
        .as_array_mut()
        .ok_or("missing jobs")?
        .push(other);
    let fixture = json!([interrupted, superseded, distinct]);
    let dir = std::env::temp_dir().join(format!("ripr-ci-budget-duplicate-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("runs.json"), fixture.to_string())?;
    let output = xtask_bin::output(|cmd| {
        cmd.current_dir(&dir)
            .args(["ci-budget", "--input", "runs.json"]);
    })?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let body: Value =
        serde_json::from_slice(&fs::read(dir.join("target/ripr/reports/ci-budget.json"))?)?;
    let rows: Vec<_> = body["lifecycle"]
        .as_array()
        .ok_or("missing lifecycle rows")?
        .iter()
        .map(|r| {
            (
                r["run_id"].as_u64(),
                r["job_id"].as_u64(),
                r["category"].as_str().unwrap_or_default().to_owned(),
                r["evidence"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(rows.len(), 4, "{rows:?}");
    // Report order is not part of this contract; select rows by identity.
    let duplicates: Vec<_> = rows.iter().filter(|r| r.0 == Some(130)).collect();
    assert_eq!(duplicates.len(), 2, "{rows:?}");
    for message in [LOST, REPLACED] {
        assert!(
            duplicates.iter().any(|r| r.1 == Some(1300)
                && r.2 == "unknown"
                && r.3.starts_with("duplicate records")
                && r.3.contains(message)),
            "{message}: {rows:?}"
        );
    }
    for (job, category) in [
        (1310, "runner_interruption_reported"),
        (1311, "supersession_reported"),
    ] {
        assert!(
            rows.iter()
                .any(|r| r.0 == Some(131) && r.1 == Some(job) && r.2 == category),
            "{job}: {rows:?}"
        );
    }
    assert_eq!(
        body["failure_classification"]["runner_interruption_reported"],
        0
    );
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn disk_guard_log_keeps_precedence_over_lifecycle() -> Result<(), Box<dyn std::error::Error>> {
    // A disk guard can stop a product step or the runner. Both still count as disk guard.
    let failed_step = json!([{"name":"Required Rust tests", "number":4, "status":"completed","conclusion":"failure"}]);
    let mut product = sample(140, "failure", &[], failed_step);
    product["failed_log"] = json!("disk guard: 0.4 GB free\nProcess completed with exit code 75.");
    let mut interrupted = sample(141, "failure", &[LOST], json!([]));
    interrupted["failed_log"] =
        json!("disk guard: 0.3 GB free\nProcess completed with exit code 75.");
    let dir = std::env::temp_dir().join(format!("ripr-ci-budget-disk-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join("runs.json"),
        json!([product, interrupted]).to_string(),
    )?;
    let output = xtask_bin::output(|cmd| {
        cmd.current_dir(&dir)
            .args(["ci-budget", "--input", "runs.json"]);
    })?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let body: Value =
        serde_json::from_slice(&fs::read(dir.join("target/ripr/reports/ci-budget.json"))?)?;
    let classes = &body["failure_classification"];
    assert_eq!(classes["infra_disk_guard"], 2, "{classes}");
    assert_eq!(classes["product"], 0, "{classes}");
    assert_eq!(classes["runner_interruption_reported"], 0, "{classes}");
    assert_eq!(
        body["disk_guard_events"].as_array().map(Vec::len),
        Some(2),
        "{body}"
    );
    // The lifecycle rows still show what the native job reported.
    let categories: Vec<_> = body["lifecycle"]
        .as_array()
        .ok_or("missing lifecycle rows")?
        .iter()
        .map(|r| r["category"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(
        categories.iter().any(|c| c == "product_failed"),
        "{categories:?}"
    );
    assert!(
        categories
            .iter()
            .any(|c| c == "runner_interruption_reported"),
        "{categories:?}"
    );
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn live_collector_reads_the_selected_attempt_and_its_check()
-> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("ripr-ci-budget-live-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let mut fixture = sample(123, "cancelled", &[REPLACED], json!([]));
    let mut job = fixture["jobs"][0].take();
    let mut native = job["native_job"].take();
    // A check ID comes from the job's check_run_url and can differ from its job ID.
    native["check_run_url"] = json!("https://api.github.com/repos/example/repo/check-runs/987");
    fs::write(
        dir.join("annotations.json"),
        job["annotations"].take().to_string(),
    )?;
    fs::write(dir.join("native.json"), native.to_string())?;
    fs::write(dir.join("jobs.json"), json!({"jobs":[job]}).to_string())?;
    fixture
        .as_object_mut()
        .ok_or("missing fixture run")?
        .remove("jobs");
    fs::write(dir.join("list.json"), json!([fixture]).to_string())?;
    let gh = dir.join("gh");
    fs::write(
        &gh,
        r#"#!/bin/sh
set -eu
case "$*" in
  'run list --workflow Routed Rust Small --limit 40 --json '*headSha*) cat list.json ;;
  'run view 123 --attempt 2 --json jobs') cat jobs.json ;;
  'api repos/{owner}/{repo}/actions/jobs/1230') cat native.json ;;
  'api repos/{owner}/{repo}/check-runs/987/annotations?per_page=100') cat annotations.json ;;
  *) echo "unexpected gh call: $*" >> unexpected; exit 1 ;;
esac
"#,
    )?;
    fs::set_permissions(gh, fs::Permissions::from_mode(0o755))?;
    let mut path = vec![dir.clone()];
    path.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let path = std::env::join_paths(path)?;
    let output = xtask_bin::output(|cmd| {
        cmd.current_dir(&dir).arg("ci-budget").env("PATH", &path);
    })?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let body: Value =
        serde_json::from_slice(&fs::read(dir.join("target/ripr/reports/ci-budget.json"))?)?;
    assert_eq!(
        body["lifecycle"][0]["category"], "supersession_reported",
        "{body}"
    );
    assert_eq!(body["lifecycle"][0]["job_id"], 1230);
    assert!(!dir.join("unexpected").exists());
    fs::remove_dir_all(dir)?;
    Ok(())
}
