//! Exact data retrieval before live release admission (ripr#1646).
//!
//! A locator in the complete, event-bound comment identifies one retained
//! Actions archive. Neither that locator nor these files grants authority.
//! The execution command independently verifies the live record/event and
//! constructs sealed publication inputs before any execution capability.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::{Locator, RecordReader};
use super::{Flags, Git, LiveReader, RunnerFacts, TagRead, with_current_receipt};
use crate::blind_journey::sha256_hex;
use crate::release_authority::github_reader::{CommentObservation, valid_repository_name};
use crate::release_authority::publication_inputs::RetainedSource;
use crate::release_authority::release_authorization_consumption::RemoteTag;
use crate::release_authority::release_authorization_event::with_receipt_id;
use crate::release_github_transaction::model::is_hex;

const MARKER: &str = "<!-- ripr-workflow-inputs:v1 -->";
const SCHEMA: &str = "ripr.release.workflow_inputs.locator.v1";
const RECEIPT: &str = "workflow-inputs-receipt.json";
const INPUTS: [&str; 4] = ["bindings.json", "ship.json", "catalog.json", "request.json"];
const INPUT_BYTES: usize = 1024 * 1024;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct BundleLocator {
    schema: String,
    repository: String,
    repository_id: u64,
    run_id: u64,
    head_sha: String,
    artifact_id: u64,
    archive_sha256: String,
}

impl BundleLocator {
    fn validate(&self) -> Result<(), String> {
        if self.schema != SCHEMA
            || !valid_repository_name(&self.repository)
            || self.repository_id == 0
            || self.run_id == 0
            || self.artifact_id == 0
            || !is_hex(&self.head_sha, 40)
            || !is_hex(&self.archive_sha256, 64)
        {
            return Err("workflow input bundle has an invalid exact locator".into());
        }
        Ok(())
    }

    fn source(&self) -> RetainedSource {
        RetainedSource::GithubActionsArtifact {
            repository: self.repository.clone(),
            repository_id: self.repository_id,
            run_id: self.run_id,
            artifact_id: self.artifact_id,
            head_sha: self.head_sha.clone(),
            artifact_sha256: self.archive_sha256.clone(),
            // The archive owner captures the complete fixed data member set.
            // This data locator never constructs a RetainedMember capability.
            member: String::new(),
        }
    }

    fn block(&self) -> Result<String, String> {
        self.validate()?;
        let line = serde_json::to_string(self).map_err(|error| error.to_string())?;
        Ok(format!("{MARKER}\n```json\n{line}\n```\n"))
    }
}

/// Render data-only context to append before the owner posts the complete
/// authorization comment. The posted body's exact hash binds this context.
pub(super) fn render(args: &[String]) -> Result<(), String> {
    let flags = Flags::parse(args, &["--input", "--out"])?;
    let bytes = crate::release_authority::read_bounded(flags.required("--input")?)?;
    let locator: BundleLocator = serde_json::from_slice(&bytes)
        .map_err(|_error| "workflow input locator is not a closed JSON record")?;
    let out = PathBuf::from(
        flags
            .get("--out")
            .unwrap_or("target/ripr/reports/release-inputs"),
    );
    crate::write_report_in(&out, "workflow-inputs-locator.md", &locator.block()?)?;
    println!("Rendered workflow input data locator; no record or publication was written.");
    Ok(())
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    let flags = Flags::parse(args, &["--remote", "--out"])?;
    let out = PathBuf::from(
        flags
            .get("--out")
            .unwrap_or("target/ripr/reports/release-inputs"),
    );
    with_current_receipt(&out, RECEIPT, || {
        let reader = LiveReader::new();
        let remote = flags.required("--remote")?;
        let (runtime, captured) = capture_current(
            || RuntimeObservation::read(&reader, remote),
            &reader,
            crate::release_github_transaction::capture_workflow_input_bundle,
        )?;
        for (name, bytes) in &captured.members {
            let text =
                std::str::from_utf8(bytes).map_err(|_error| "workflow input data is not UTF-8")?;
            crate::write_report_in(&out, name, text)?;
        }
        let receipt = captured.receipt(&runtime.runner);
        let text = serde_json::to_string_pretty(&receipt).map_err(|error| error.to_string())?;
        crate::write_report_in(&out, RECEIPT, &text)?;
        println!("Captured exact workflow input data; live authorization remains unestablished.");
        Ok(())
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RuntimeObservation {
    runner: RunnerFacts,
    triggering_actor: u64,
    remote_matches: bool,
    checkout_head: Option<String>,
    worktree_clean: bool,
    envelope: Vec<u8>,
}

impl RuntimeObservation {
    fn read(reader: &LiveReader, remote: &str) -> Result<Self, String> {
        let runner = RunnerFacts::read()?;
        let git = Git::new(Path::new("."));
        let mut observed = Self {
            triggering_actor: runner.live_attempt(reader)?,
            remote_matches: git.remote_is(remote, &runner.repository)?,
            checkout_head: git.head()?,
            worktree_clean: git.worktree_clean()?,
            envelope: Vec::new(),
            runner,
        };
        // Check the configured repository before a tag observation can read
        // that remote. Git config changes do not dirty the source checkout.
        observed.require_checkout()?;
        observed.envelope = observed_envelope(&observed.runner, &git, remote)?;
        Ok(observed)
    }

    fn require_checkout(&self) -> Result<(), String> {
        if !self.remote_matches
            || self.checkout_head.as_deref() != Some(self.runner.head_commit.as_str())
            || !self.worktree_clean
        {
            return Err("workflow bootstrap checkout or remote differs from its runner".into());
        }
        Ok(())
    }
}

// The seam replaces I/O observations only. Production always reads the actual
// runner, attempt, Git configuration and event through RuntimeObservation::read.
fn capture_current(
    mut observe: impl FnMut() -> Result<RuntimeObservation, String>,
    reader: &dyn RecordReader,
    capture: impl FnOnce(&RetainedSource) -> Result<BTreeMap<String, Vec<u8>>, String>,
) -> Result<(RuntimeObservation, Captured), String> {
    let before = observe()?;
    before.require_checkout()?;
    let captured = collect(&before.runner, &before.envelope, reader, capture)?;
    let after = observe()?;
    after.require_checkout()?;
    if before != after {
        return Err("workflow bootstrap observations changed during capture".into());
    }
    Ok((before, captured))
}

fn observed_envelope(runner: &RunnerFacts, git: &Git, remote: &str) -> Result<Vec<u8>, String> {
    if runner.event_name != "push" {
        return runner.request.clone().ok_or_else(|| {
            "workflow bootstrap has no event-delivered continuation envelope".into()
        });
    }
    let full_ref = runner.payload["ref"]
        .as_str()
        .filter(|value| value.starts_with("refs/tags/") && !value.contains(['\n', '\r', '\0']))
        .ok_or("workflow bootstrap requires an exact tag creation")?;
    if runner.payload["created"] != true
        || runner.payload["deleted"] != false
        || runner.payload["forced"] != false
    {
        return Err("workflow bootstrap requires an unforced tag creation".into());
    }
    let TagRead::Annotated(tag) = git.read_tag(full_ref) else {
        return Err("workflow bootstrap requires an observed annotated tag".into());
    };
    if runner.payload["after"].as_str() != Some(tag.oid.as_str())
        || tag.kind != "commit"
        || tag.object != runner.head_commit
        || git.remote_tag(remote, full_ref) != RemoteTag::Present(tag.oid)
    {
        return Err("workflow bootstrap tag object or target changed".into());
    }
    Ok(tag.message.into_bytes())
}

fn exact_json(bytes: &[u8]) -> Result<Value, String> {
    if bytes.is_empty() || bytes.len() > INPUT_BYTES {
        return Err("workflow input JSON is empty or exceeds one MiB".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_error| "workflow input JSON is not UTF-8")?;
    let value = crate::python_judged_panel::parse_json_without_duplicate_keys(text)
        .map_err(|_error| "workflow input JSON is malformed or has duplicate fields")?;
    if !value.is_object() {
        return Err("workflow input JSON is not an object".into());
    }
    Ok(value)
}

fn record_locator(runner: &RunnerFacts, envelope: &[u8]) -> Result<Locator, String> {
    let value = exact_json(envelope)?;
    let authorization = &value["authorization"];
    let positive = |value: &Value| value.as_u64().filter(|number| *number > 0);
    let issue = positive(&authorization["issue"]).ok_or("bootstrap issue is missing")?;
    let comment_id =
        positive(&authorization["comment_id"]).ok_or("bootstrap comment is missing")?;
    let body_sha256 = authorization["body_sha256"]
        .as_str()
        .filter(|digest| is_hex(digest, 64))
        .ok_or("bootstrap body digest is invalid")?;
    let kind = if runner.event_name == "push" {
        "annotated_tag_push"
    } else {
        "exact_channel_continuation"
    };
    if value["schema"] != "ripr-release-event/v1"
        || value["event"]["kind"] != kind
        || authorization["repository"]["id"].as_u64() != Some(runner.repository_id)
        || authorization["repository"]["name"].as_str() != Some(runner.repository.as_str())
        || value["target"]["commit"].as_str() != Some(runner.head_commit.as_str())
    {
        return Err("workflow bootstrap envelope differs from its observed event".into());
    }
    Ok(Locator {
        repository_id: runner.repository_id,
        repository_name: runner.repository.clone(),
        issue,
        comment_id,
        body_sha256: body_sha256.to_string(),
    })
}

fn bundle_locator(body: &str) -> Result<BundleLocator, String> {
    if body.matches("<!-- ripr-workflow-inputs").count() != 1
        || body
            .matches("ripr.release.workflow_inputs.locator.")
            .count()
            != 1
    {
        return Err("workflow comment must contain one input locator block".into());
    }
    let lines = body.lines().collect::<Vec<_>>();
    let at = lines
        .iter()
        .position(|line| *line == MARKER)
        .ok_or("workflow input locator marker is not exact")?;
    let line = match lines.get(at + 1..at + 4) {
        Some(["```json", line, "```"]) => *line,
        _ => return Err("workflow input locator block is incomplete".into()),
    };
    let locator: BundleLocator = serde_json::from_str(line)
        .map_err(|_error| "workflow input locator is malformed or ambiguous")?;
    locator.validate()?;
    if serde_json::to_string(&locator).map_err(|error| error.to_string())? != line {
        return Err("workflow input locator bytes are not canonical".into());
    }
    Ok(locator)
}

fn exact_comment(
    reader: &dyn RecordReader,
    locator: &Locator,
) -> Result<CommentObservation, String> {
    let comment = reader
        .comment(&locator.repository_name, locator.comment_id)
        .map_err(|error| format!("workflow input record is unavailable: {}", error.kind))?;
    if comment.id != locator.comment_id
        || comment.issue != locator.issue
        || comment.created_at != comment.updated_at
        || sha256_hex(comment.body.as_bytes()) != locator.body_sha256
    {
        return Err("workflow input record identity, edit state or bytes changed".into());
    }
    Ok(comment)
}

struct Captured {
    record: Locator,
    bundle: BundleLocator,
    members: BTreeMap<String, Vec<u8>>,
}

fn collect(
    runner: &RunnerFacts,
    envelope: &[u8],
    reader: &dyn RecordReader,
    capture: impl FnOnce(&RetainedSource) -> Result<BTreeMap<String, Vec<u8>>, String>,
) -> Result<Captured, String> {
    let record = record_locator(runner, envelope)?;
    let repository = reader
        .repository(&record.repository_name)
        .map_err(|error| format!("workflow input repository is unavailable: {}", error.kind))?;
    if repository.id != record.repository_id || repository.full_name != record.repository_name {
        return Err("workflow input repository identity differs".into());
    }
    let before = exact_comment(reader, &record)?;
    let bundle = bundle_locator(&before.body)?;
    let members = capture(&bundle.source())?;
    if members.len() != INPUTS.len() || INPUTS.iter().any(|name| !members.contains_key(*name)) {
        return Err("workflow input bundle does not contain exactly the four data files".into());
    }
    for bytes in members.values() {
        exact_json(bytes)?;
    }
    if exact_comment(reader, &record)? != before {
        return Err("workflow input record observation changed during capture".into());
    }
    Ok(Captured {
        record,
        bundle,
        members,
    })
}

impl Captured {
    fn receipt(&self, runner: &RunnerFacts) -> Value {
        let members = self.members.iter().map(|(name, bytes)| {
            json!({"name": name, "size": bytes.len(), "sha256": sha256_hex(bytes)})
        }).collect::<Vec<_>>();
        with_receipt_id(json!({
            "schema": "ripr.release.workflow_inputs.receipt.v1",
            "repository": self.record.repository_name,
            "issue": self.record.issue,
            "comment_id": self.record.comment_id,
            "body_sha256": self.record.body_sha256,
            "run_id": runner.run_id,
            "run_attempt": runner.run_attempt,
            "workflow_commit": runner.workflow_commit,
            "bundle": self.bundle,
            "members": members,
            "artifact_creation_attempt": "not_established",
            "qualification": "not_evaluated",
            "authorization": "not_evaluated",
            "live_write_authority": false,
            "execution_start_written": false,
            "external_mutation_attempts": false,
            "publication_credentials_requested": false,
            "outcome": "data_captured",
        }))
    }
}
