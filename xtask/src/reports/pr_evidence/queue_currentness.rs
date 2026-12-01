//! Optional retirement of this run's scoped analysis after a complete native
//! ref observation. This reuses the phase guard's decision bytes; it does not
//! publish proof, cancel a workflow, or infer obsolescence from another run.

use super::{
    PR_QUEUE_STOP_JSON, PrEvidenceOptions, describe_native_status, relay_analysis_trace, repo_root,
};
use crate::run::{ChildStopReason, TimedOutput, capture_output_with_stop_probe};
use serde::Deserialize;
use serde_json::json;
use std::env;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ACTION: &str = include_str!("../../../../.github/actions/queue-group-current/action.yml");
const INTERVAL: Duration = Duration::from_mins(1);
const OBSERVER_TIMEOUT: Duration = Duration::from_secs(8);
const REPOSITORY: &str = "EffortlessMetrics/ripr-swarm";
const PROTOCOL: &str = "ripr-queue-observation-v1";
const BINDINGS: &[&str] = &[
    "GH_TOKEN",
    "QUEUE_EVENT",
    "QUEUE_ACTION",
    "QUEUE_SERVER",
    "QUEUE_REPOSITORY",
    "QUEUE_BASE_REF",
    "QUEUE_HEAD_REF",
    "QUEUE_HEAD_SHA",
    "QUEUE_NATIVE_REF",
    "QUEUE_NATIVE_SHA",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    protocol: String,
    repository: String,
    head_ref: String,
    head_sha: String,
    observed: String,
    status: String,
    reason: String,
    api_reads: u8,
}

struct QueueGuard {
    script: String,
    head_ref: String,
    head_sha: String,
    environment: Vec<(String, String)>,
    last_probe: Instant,
    interval: Duration,
    observations: u64,
    observer_ms: u128,
    reason: Option<&'static str>,
}

impl QueueGuard {
    fn from_environment(head: &str) -> Option<Self> {
        if env::var("RIPR_PR_EVIDENCE_QUEUE_GUARD").ok().as_deref() != Some("1") {
            return None;
        }
        let values = BINDINGS
            .iter()
            .map(|key| env::var(key).ok().map(|value| ((*key).to_string(), value)))
            .collect::<Option<Vec<_>>>()?;
        Self::from_values(head, values, INTERVAL)
    }

    fn from_values(
        head: &str,
        mut environment: Vec<(String, String)>,
        interval: Duration,
    ) -> Option<Self> {
        let value = |key| {
            environment
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        // The shared script owns full native-subject/ref validation. Bind the
        // command's own head here too, before enabling its optional observer.
        if value("QUEUE_EVENT") != Some("merge_group")
            || !is_sha(head)
            || value("QUEUE_HEAD_SHA") != Some(head)
            || value("QUEUE_NATIVE_SHA") != Some(head)
            || value("QUEUE_REPOSITORY") != Some(REPOSITORY)
        {
            return None;
        }
        let head_ref = value("QUEUE_HEAD_REF")?.to_string();
        let script = action_script(ACTION)?;
        environment.push(("QUEUE_OBSERVATION_ONLY".into(), "1".into()));
        Some(Self {
            script,
            head_ref,
            head_sha: head.into(),
            environment,
            last_probe: Instant::now(),
            interval,
            observations: 0,
            observer_ms: 0,
            reason: None,
        })
    }

    fn probe(&mut self, repo: &Path) -> Option<ChildStopReason> {
        if self.last_probe.elapsed() < self.interval {
            return None;
        }
        let started = Instant::now();
        let args = vec![
            "--noprofile".into(),
            "--norc".into(),
            "-c".into(),
            self.script.clone(),
        ];
        let environment = self
            .environment
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>();
        // The observer is another bounded owned child with no stop decision
        // of its own. Observation mode keeps timeout/gh in this isolated group
        // by using the shared action's foreground-timeout invocation.
        let result = capture_output_with_stop_probe(
            "bash",
            &args,
            Some(repo),
            &environment,
            OBSERVER_TIMEOUT,
            &mut || None,
            "native queue observation for scoped PR evidence",
        );
        self.observations += 1;
        self.observer_ms += started.elapsed().as_millis();
        self.last_probe = Instant::now();
        self.reason = result.ok().and_then(|captured| {
            known_supersession(&captured.output, &self.head_ref, &self.head_sha)
        });
        self.reason.map(|_| ChildStopReason::Superseded)
    }
}

fn action_script(action: &str) -> Option<String> {
    let marker = "      run: |\n";
    if action.matches(marker).count() != 1 {
        return None;
    }
    let (_, body) = action.split_once(marker)?;
    let lines = body
        .lines()
        .map(|line| {
            if line.is_empty() {
                Some("")
            } else {
                line.strip_prefix("        ")
            }
        })
        .collect::<Option<Vec<_>>>()?;
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn is_sha(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn known_supersession(
    output: &TimedOutput,
    head_ref: &str,
    head_sha: &str,
) -> Option<&'static str> {
    if output.timed_out
        || output.status.and_then(|status| status.code()) != Some(1)
        || !output.stderr.is_empty()
        || output.stdout.len() > 4096
    {
        return None;
    }
    // Typed deserialization rejects duplicate and unknown keys; from_str also
    // refuses extra JSON values or human output. An exit code alone is never
    // evidence that the native ref disappeared.
    let observed: Observation = serde_json::from_str(&output.stdout).ok()?;
    if observed.protocol != PROTOCOL
        || observed.repository != REPOSITORY
        || observed.head_ref != head_ref
        || observed.head_sha != head_sha
        || observed.status != "superseded"
        || observed.api_reads != 1
    {
        return None;
    }
    match observed.reason.as_str() {
        "exact_ref_absent" if observed.observed == "absent" => Some("exact_ref_absent"),
        "exact_ref_changed" if is_sha(&observed.observed) && observed.observed != head_sha => {
            Some("exact_ref_changed")
        }
        _ => None,
    }
}

pub(super) fn capture_if_enabled(
    binary: &str,
    args: &[String],
    options: &PrEvidenceOptions,
    timeout: Duration,
    child_env: &[(&str, &str)],
) -> Result<Option<TimedOutput>, String> {
    let Some(mut guard) = QueueGuard::from_environment(&options.head) else {
        return Ok(None);
    };
    let Ok(repo) = repo_root() else {
        eprintln!("pr_evidence_queue_observation=unknown reason=checkout_unavailable");
        return Ok(None);
    };
    capture_guarded(binary, args, &repo, timeout, child_env, &mut guard).map(Some)
}

fn capture_guarded(
    binary: &str,
    args: &[String],
    repo: &Path,
    timeout: Duration,
    child_env: &[(&str, &str)],
    guard: &mut QueueGuard,
) -> Result<TimedOutput, String> {
    let result = capture_output_with_stop_probe(
        binary,
        args,
        None,
        child_env,
        timeout,
        &mut || guard.probe(repo),
        "ripr check for PR evidence",
    );
    eprintln!(
        "{}",
        json!({"pr_evidence_queue_observation": {
            "head": guard.head_sha, "observations": guard.observations,
            "observer_ms": guard.observer_ms,
            "stop_reason": result.as_ref().ok().and_then(|captured| captured.stopped).and(guard.reason),
        }})
    );
    let captured = match result {
        Ok(captured) => captured,
        Err(error) => {
            let report = json!({
                "status": "not_proven", "reason": "capture_failed", "head": guard.head_sha,
                "head_ref": guard.head_ref, "last_known_supersession": guard.reason,
                "observations": guard.observations, "observer_ms": guard.observer_ms,
                "capture_error": error,
            });
            return Err(match write_diagnostic(repo, &report) {
                Ok(()) => error,
                Err(write_error) => format!(
                    "{error}; additionally could not retain scoped capture diagnostics: {write_error}"
                ),
            });
        }
    };
    if captured.stopped.is_none() {
        return Ok(captured.output);
    }
    relay_analysis_trace(&captured.output.stderr);
    // Preserve both captured stream values, including any incomplete-drain
    // diagnostics, separately from the bounded public error-packet message.
    // Existing failed-run artifact upload owns this directory; this diagnostic
    // never supplies proof or qualification authority.
    let report = json!({
        "status": "not_proven", "reason": guard.reason, "head": guard.head_sha,
        "head_ref": guard.head_ref, "native_status": describe_native_status(captured.output.status),
        "timed_out": captured.output.timed_out, "duration_ms": captured.output.duration.as_millis(),
        "observations": guard.observations, "observer_ms": guard.observer_ms,
        "stdout": captured.output.stdout, "stderr": captured.output.stderr,
    });
    let error = format!(
        "NOT_PROVEN: scoped PR evidence stopped after verified native queue supersession ({}); {}; captured output: target/ripr/pr/queue-stop.json",
        guard.reason.unwrap_or("unavailable"),
        describe_native_status(captured.output.status),
    );
    Err(match write_diagnostic(repo, &report) {
        Ok(()) => error,
        Err(write_error) => format!(
            "{error}; additionally could not retain scoped capture diagnostics: {write_error}"
        ),
    })
}

fn write_diagnostic(repo: &Path, report: &serde_json::Value) -> Result<(), String> {
    let path: PathBuf = repo.join(PR_QUEUE_STOP_JSON);
    super::write_parented_file(
        &path,
        "scoped PR-evidence stop diagnostics",
        format!("{report}\n"),
    )
}

#[cfg(test)]
mod tests;
