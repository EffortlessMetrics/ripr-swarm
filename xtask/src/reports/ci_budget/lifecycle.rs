//! Advisory observations for the selected run attempt. Job duration and attempt
//! accounting have separate owners.
use super::{RawJob, RawRun, markdown_cell};
use crate::run::run_output_optional;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt::Write as _;

const LOST: &str = "The hosted runner lost communication with the server.";
const LOST_DETAIL: &str = " Anything in your workflow that terminates the runner process, starves it for CPU/Memory, or blocks its network access can cause this error.";
const SHUTDOWN: &str = "The runner has received a shutdown signal";
const SUPERSEDED: &str = "Canceling since a higher priority waiting request for ";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(super) struct Observation {
    pub(super) category: &'static str,
    run_id: u64,
    attempt: Option<u64>,
    head_sha: String,
    run_conclusion: String,
    job_id: Option<u64>,
    job_name: Option<String>,
    job_conclusion: Option<String>,
    evidence: String,
}

pub(super) fn terminal_problem(status: &str, conclusion: &str) -> bool {
    status.eq_ignore_ascii_case("completed")
        && (conclusion.eq_ignore_ascii_case("failure")
            || conclusion.eq_ignore_ascii_case("cancelled"))
}

fn native_read(endpoint: &str) -> Value {
    run_output_optional("gh", &["api", endpoint])
        .ok()
        .and_then(|body| serde_json::from_str(&body).ok())
        .unwrap_or(Value::Null)
}

// Use only numeric IDs from the selected inventory. Never follow an arbitrary
// URL from the job or execute a command from a diagnostic.
pub(super) fn collect(job: &mut RawJob) {
    let Some(id) = job.database_id else { return };
    if !terminal_problem(&job.status, &job.conclusion) {
        return;
    }
    job.native_job = native_read(&format!("repos/{{owner}}/{{repo}}/actions/jobs/{id}"));
    let Some(check) = job.native_job["check_run_url"]
        .as_str()
        .and_then(|url| url.rsplit_once("/check-runs/"))
        .and_then(|(_, id)| id.parse::<u64>().ok())
    else {
        return;
    };
    job.annotations = native_read(&format!(
        "repos/{{owner}}/{{repo}}/check-runs/{check}/annotations?per_page=100"
    ));
}

fn product_step(name: &str) -> bool {
    matches!(
        name,
        "Required Rust tests"
            | "Required Rust tests (concurrent native partitions)"
            | "Required Rust doctests"
            | "Build the test binaries one memory-heavy crate at a time"
            | "Strict all-features ripr Clippy"
            | "Strict workspace Clippy"
            | "Strict Rust-only ripr library Clippy"
            | "Strict Rust and Python ripr library Clippy"
            | "Strict Rust and TypeScript ripr library Clippy"
    ) || name
        .strip_prefix("Required Rust tests (shard ")
        .and_then(|suffix| suffix.strip_suffix(')'))
        .and_then(|suffix| suffix.split_once(" of "))
        .is_some_and(|(n, total)| {
            // Only a canonical `n of total` with 1 <= n <= total names a real shard.
            let canonical = |text: &str| text.parse::<u32>().ok().filter(|v| v.to_string() == text);
            matches!((canonical(n), canonical(total)), (Some(n), Some(total)) if n >= 1 && n <= total)
        })
}

/// Run, attempt and job identity of one observed job record.
pub(super) type JobKey = (u64, Option<u64>, u64);

/// Job identities that appear more than once in the input. Two records for one
/// job cannot both be authoritative, so neither may carry an attribution.
pub(super) fn duplicate_jobs(runs: &[RawRun]) -> BTreeSet<JobKey> {
    let mut seen = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    for run in runs {
        for job in &run.jobs {
            if let Some(id) = job.database_id {
                let key = (run.database_id, run.observed_attempt, id);
                if !seen.insert(key) {
                    duplicates.insert(key);
                }
            }
        }
    }
    duplicates
}

fn runner_started(native: &Value) -> Option<(u64, &str)> {
    let runner = native["runner_id"].as_u64().filter(|id| *id > 0)?;
    let started = native["started_at"]
        .as_str()
        .filter(|time| crate::branch_inventory::parse_rfc3339_epoch_seconds(time).is_ok())?;
    Some((runner, started))
}

fn classify(run: &RawRun, job: &RawJob) -> (&'static str, String) {
    let native = &job.native_job;
    if run.database_id == 0
        || job.database_id.is_none()
        || job.database_id != native["id"].as_u64()
        || native["run_id"].as_u64() != Some(run.database_id)
        || run.observed_attempt.is_none()
        || native["run_attempt"].as_u64() != run.observed_attempt
        || run.head_sha.len() != 40
        || !run.head_sha.bytes().all(|c| c.is_ascii_hexdigit())
        || native["head_sha"].as_str() != Some(run.head_sha.as_str())
        || native["name"].as_str() != Some(job.name.as_str())
        || native["status"].as_str() != Some(job.status.as_str())
        || native["conclusion"].as_str() != Some(job.conclusion.as_str())
    {
        return (
            "unknown",
            "native job identity or state unavailable or inconsistent".into(),
        );
    }
    let Some(steps) = native["steps"].as_array() else {
        return ("unknown", "native step inventory unavailable".into());
    };
    let mut other_failure = false;
    for step in steps {
        if step["name"].as_str().is_none_or(str::is_empty)
            || step["number"].as_u64().is_none()
            || step["status"] != "completed"
            || !matches!(
                step["conclusion"].as_str(),
                Some("success" | "failure" | "cancelled" | "skipped" | "neutral")
            )
        {
            other_failure = true;
            continue;
        }
        if step["conclusion"] == "failure" {
            if step["status"] == "completed"
                && let Some(name) = step["name"].as_str()
                && product_step(name)
            {
                let step = format!("native step {} {name}: completed/failure", step["number"]);
                // A completed product step needs a job that was assigned and started.
                return if runner_started(native).is_some() {
                    ("product_failed", step)
                } else {
                    (
                        "unknown",
                        format!("runner assignment or start unavailable; {step}"),
                    )
                };
            }
            other_failure = true;
        }
    }
    if other_failure {
        return (
            "unknown",
            "native step incomplete or failed outside recognized product steps".into(),
        );
    }
    let Some(annotations) = job.annotations.as_array().filter(|items| items.len() < 100) else {
        return (
            "unknown",
            "annotation inventory unavailable or page limit reached".into(),
        );
    };
    let mut interruption = None;
    let mut supersession = None;
    for note in annotations {
        if note["path"] != ".github" || note["annotation_level"] != "failure" {
            continue;
        }
        let Some(msg) = note["message"].as_str() else {
            continue;
        };
        if msg.strip_suffix('.').unwrap_or(msg) == SHUTDOWN
            || msg == LOST
            || msg.strip_prefix(LOST) == Some(LOST_DETAIL)
        {
            interruption = Some(msg);
        }
        if msg
            .strip_prefix(SUPERSEDED)
            .and_then(|s| s.strip_suffix(" exists"))
            .is_some_and(|group| !group.trim().is_empty() && !group.contains(['\n', '\r']))
        {
            supersession = Some(msg);
        }
    }
    match (interruption, supersession) {
        (Some(a), Some(b)) => (
            "unknown",
            format!("conflicting check annotations: {a} / {b}"),
        ),
        (Some(msg), None) => match runner_started(native) {
            Some((id, time)) => (
                "runner_interruption_reported",
                format!("runner {id} started {time}; {msg}"),
            ),
            None => (
                "unknown",
                format!("runner assignment or start unavailable; {msg}"),
            ),
        },
        (None, Some(msg))
            if run.conclusion.eq_ignore_ascii_case("cancelled")
                && job.conclusion.eq_ignore_ascii_case("cancelled") =>
        {
            ("supersession_reported", msg.into())
        }
        _ => ("unknown", "no distinguishing lifecycle evidence".into()),
    }
}

pub(super) fn observations(run: &RawRun, duplicates: &BTreeSet<JobKey>) -> Vec<Observation> {
    if !terminal_problem(&run.status, &run.conclusion) {
        return Vec::new();
    }
    let row = |job: Option<&RawJob>, category, evidence| Observation {
        category,
        evidence,
        run_id: run.database_id,
        attempt: run.observed_attempt,
        head_sha: run.head_sha.clone(),
        run_conclusion: run.conclusion.clone(),
        job_id: job.and_then(|j| j.database_id),
        job_name: job.map(|j| j.name.clone()),
        job_conclusion: job.map(|j| j.conclusion.clone()),
    };
    let mut rows = Vec::new();
    for job in &run.jobs {
        if terminal_problem(&job.status, &job.conclusion) {
            let (mut category, mut evidence) = classify(run, job);
            if let Some(id) = job.database_id
                && duplicates.contains(&(run.database_id, run.observed_attempt, id))
            {
                // Keep the diagnostic visible but withhold the attribution.
                evidence = format!("duplicate records for this run attempt and job; {evidence}");
                category = "unknown";
            }
            rows.push(row(Some(job), category, evidence));
        }
    }
    if rows.is_empty() {
        rows.push(row(
            None,
            "unknown",
            "no terminal failed or cancelled job observed".into(),
        ));
    }
    if rows.iter().any(|r| r.category == "unknown") {
        let runtime = super::runtime_log(&run.failed_log);
        if let Some(exit) = runtime
            .lines()
            .map(super::runner_log_message)
            .find(|message| {
                matches!(
                    message.strip_prefix("##[error]").unwrap_or(message),
                    "Process completed with exit code 143."
                        | "Process completed with exit code 143"
                )
            })
        {
            for observation in rows.iter_mut().filter(|r| r.category == "unknown") {
                let _ = write!(observation.evidence, " (run log: {exit})");
            }
        }
    }
    rows
}

pub(super) fn markdown(rows: &[Observation], body: &mut String) {
    body.push_str("## Run lifecycle observations\n\nA reported interruption or supersession is a diagnostic from a check annotation. Its emitter and underlying cause are unverified. A cancelled run supplies no passing test result.\n\n");
    if rows.is_empty() {
        body.push_str("(no failed or cancelled runs)\n\n");
        return;
    }
    body.push_str("| Run | Attempt | Head | Run conclusion | Job | Job conclusion | Category | Evidence |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for r in rows {
        let id = |value: Option<u64>| value.map_or_else(|| "unknown".to_owned(), |v| v.to_string());
        let _ = writeln!(
            body,
            "| {} | {} | {} | {} | {} {} | {} | {} | {} |",
            r.run_id,
            id(r.attempt),
            markdown_cell(&r.head_sha),
            markdown_cell(&r.run_conclusion),
            id(r.job_id),
            markdown_cell(r.job_name.as_deref().unwrap_or("")),
            markdown_cell(r.job_conclusion.as_deref().unwrap_or("unknown")),
            r.category,
            markdown_cell(&r.evidence)
        );
    }
    body.push('\n');
}
