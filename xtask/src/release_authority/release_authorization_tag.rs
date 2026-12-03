//! The annotated tag that carries one authorization, and the pre-event
//! control that proposes or pushes exactly that tag (ripr#1652).
//!
//! The tag object is a pure function of the verified packet and its locator:
//! fixed tagger, timestamp taken from the packet, canonical envelope as the
//! message. Its object id is therefore known before anything is pushed, two
//! controllers build the identical object, and the triggered workflow can
//! recompute the id instead of trusting the annotation it was handed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;

use super::release_authorization_consumption::{Consumption, RemoteTag, State};
use super::release_authorization_event::{Envelope, Outcome, Steps};
use super::release_authorization_packet::{EventKind, Packet, Profile, is_git_object};

/// The tagger is a fixed label, not an identity claim. Here the executor is
/// only declared by the caller; `verify-event` checks the observed actor.
pub(crate) const TAGGER: &str = "ripr-release-authority <release-authority@ripr.invalid>";

/// The exact bytes of the tag object for a tag-backed packet.
pub(crate) fn tag_object_bytes(packet: &Packet, envelope: &Envelope) -> Result<Vec<u8>, String> {
    let name = tag_name(packet)?;
    Ok(format!(
        "object {}\ntype commit\ntag {name}\ntagger {TAGGER} {} +0000\n\n{}",
        packet.source_commit,
        packet.not_before,
        envelope.annotation()
    )
    .into_bytes())
}

pub(crate) fn tag_name(packet: &Packet) -> Result<&str, String> {
    packet
        .event_ref
        .as_deref()
        .filter(|_| packet.event_kind == EventKind::AnnotatedTagPush)
        .and_then(|full| full.strip_prefix("refs/tags/"))
        .ok_or_else(|| "the packet is not tag-backed".to_string())
}

/// Whether `url` is GitHub's address of exactly `repository` (`owner/name`).
pub(crate) fn names_repository(url: &str, repository: &str) -> bool {
    [
        "https://github.com/",
        "ssh://git@github.com/",
        "git@github.com:",
    ]
    .iter()
    .filter_map(|prefix| url.strip_prefix(prefix))
    .any(|path| path.strip_suffix(".git").unwrap_or(path) == repository)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TagObservation {
    pub(crate) oid: String,
    pub(crate) object: String,
    pub(crate) kind: String,
    pub(crate) tag: String,
    pub(crate) tagger: String,
    pub(crate) message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TagRead {
    Annotated(TagObservation),
    /// The ref resolves to something that is not a tag object.
    Lightweight(String),
    Missing,
    Unavailable(String),
}

/// Parses a raw tag object. An unknown or repeated header is refused, so the
/// four known headers and the message are the whole object.
pub(crate) fn parse_tag_object(oid: &str, bytes: &[u8]) -> Result<TagObservation, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("tag object is not UTF-8: {e}"))?;
    let (headers, message) = text
        .split_once("\n\n")
        .ok_or("tag object has no message separator")?;
    let mut fields: [Option<&str>; 4] = [None; 4];
    for line in headers.split('\n') {
        let (key, value) = line.split_once(' ').ok_or("malformed tag header")?;
        let slot = match key {
            "object" => 0,
            "type" => 1,
            "tag" => 2,
            "tagger" => 3,
            other => return Err(format!("unexpected tag header `{other}`")),
        };
        if fields[slot].replace(value).is_some() {
            return Err(format!("repeated tag header `{key}`"));
        }
    }
    match fields {
        [Some(object), Some(kind), Some(tag), Some(tagger)] => Ok(TagObservation {
            oid: oid.to_string(),
            object: object.to_string(),
            kind: kind.to_string(),
            tag: tag.to_string(),
            tagger: tagger.to_string(),
            message: message.to_string(),
        }),
        _ => Err("tag object lacks object, type, tag or tagger".to_string()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PushResult {
    Created,
    /// The remote already held the identical object: another controller won.
    AlreadyExact,
    Refused(String),
}

/// Performs the one push of `(object id, full ref)`.
pub(crate) type Pusher<'a> = &'a dyn Fn(&str, &str) -> PushResult;

/// The complete push argument list: one explicit `<oid>:<ref>` refspec for one
/// tag. No force marker, no glob, no deletion, no follow-tags, no mirror.
pub(crate) fn push_argv(remote: &str, oid: &str, full_ref: &str) -> Result<Vec<String>, String> {
    let name = full_ref.strip_prefix("refs/tags/").unwrap_or_default();
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        && !name.starts_with(['.', '-'])
        && !name.contains("..");
    if !is_git_object(oid) || !plain || remote.is_empty() || remote.starts_with('-') {
        return Err("push needs one exact object id, one exact tag ref and a remote".to_string());
    }
    Ok([
        "-c",
        "core.hooksPath=/dev/null",
        "push",
        "--porcelain",
        "--no-signed",
        "--no-follow-tags",
        "--no-recurse-submodules",
        remote,
        &format!("{oid}:{full_ref}"),
    ]
    .iter()
    .map(|part| (*part).to_string())
    .collect())
}

/// Git plumbing over one repository directory.
pub(crate) struct Git {
    dir: PathBuf,
}

impl Git {
    pub(crate) fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
        }
    }

    fn run(&self, args: &[String], input: Option<&[u8]>) -> Result<(bool, Vec<u8>), String> {
        // Remote reads and the push may use the operator's configured
        // transport; nothing prompts and no hook runs.
        let env = [
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
        ];
        let remove = [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_NAMESPACE",
        ];
        let output = crate::run::capture_bytes_in_dir_with_input_env_budget(
            Path::new("git"),
            args,
            (&self.dir, input),
            (&env, &remove),
            crate::run::ByteCaptureBudget {
                timeout: Duration::from_mins(2),
                stdout_bytes: 1024 * 1024,
                stderr_bytes: 256 * 1024,
            },
            "release-authority git",
        )?;
        if output.timed_out {
            return Err("git timed out".to_string());
        }
        Ok((
            output.status.is_some_and(|status| status.success()),
            output.stdout,
        ))
    }

    fn text(&self, args: &[&str], input: Option<&[u8]>) -> Result<Option<String>, String> {
        let args = args
            .iter()
            .map(|part| (*part).to_string())
            .collect::<Vec<_>>();
        let (ok, stdout) = self.run(&args, input)?;
        Ok(ok.then(|| String::from_utf8_lossy(&stdout).trim().to_string()))
    }

    /// The object id of a tag object, optionally writing it to the store.
    pub(crate) fn hash_tag(&self, bytes: &[u8], write: bool) -> Result<String, String> {
        let mut args = vec!["hash-object", "-t", "tag", "--stdin"];
        if write {
            args.push("-w");
        }
        self.text(&args, Some(bytes))?
            .filter(|oid| is_git_object(oid))
            .ok_or_else(|| "git could not hash the tag object".to_string())
    }

    pub(crate) fn tree_of(&self, commit: &str) -> Result<Option<String>, String> {
        // The tag declares its object a commit; a tree or tag id is not one.
        if !is_git_object(commit)
            || self.text(&["cat-file", "-t", commit], None)?.as_deref() != Some("commit")
        {
            return Ok(None);
        }
        self.text(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{commit}^{{tree}}"),
            ],
            None,
        )
    }

    /// The commit the control checkout is at.
    pub(crate) fn head(&self) -> Result<Option<String>, String> {
        self.text(&["rev-parse", "--verify", "--quiet", "HEAD"], None)
    }

    /// Whether every fetch and push URL of the configured remote, after
    /// `insteadOf` and `pushInsteadOf` rewriting, is `repository` on GitHub.
    /// `ls-remote` reads the fetch URL and `push` writes the push URL, so the
    /// absence read and the push address one repository only if all agree.
    pub(crate) fn remote_is(&self, remote: &str, repository: &str) -> Result<bool, String> {
        if remote.is_empty() || remote.starts_with('-') {
            return Ok(false);
        }
        let mut urls = Vec::new();
        for direction in [&["--all"][..], &["--push", "--all"]] {
            let args = [&["remote", "get-url"], direction, &["--", remote]].concat();
            match self.text(&args, None)? {
                Some(listing) if !listing.is_empty() => {
                    urls.extend(listing.lines().map(str::to_string));
                }
                _ => return Ok(false),
            }
        }
        Ok(urls.iter().all(|url| names_repository(url, repository)))
    }

    /// Git blob id of `path` in the tree of one commit object. Nothing is
    /// read from the working tree, so an edited checkout cannot stand in for
    /// the commit.
    pub(crate) fn blob_at(&self, commit: &str, path: &str) -> Result<Option<String>, String> {
        if !is_git_object(commit) {
            return Ok(None);
        }
        Ok(self
            .text(
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{commit}:{path}"),
                ],
                None,
            )?
            .filter(|oid| is_git_object(oid)))
    }

    /// The bytes of `path` in the tree of one commit object.
    pub(crate) fn file_at(&self, commit: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(blob) = self.blob_at(commit, path)? else {
            return Ok(None);
        };
        let args = ["cat-file", "blob", &blob].map(str::to_string);
        let (ok, bytes) = self.run(&args, None)?;
        Ok(ok.then_some(bytes))
    }

    pub(crate) fn worktree_clean(&self) -> Result<bool, String> {
        Ok(self
            .text(&["status", "--porcelain", "--untracked-files=all"], None)?
            .is_some_and(|status| status.is_empty()))
    }

    /// Resolves a local ref and reads what it points at without peeling.
    pub(crate) fn read_tag(&self, full_ref: &str) -> TagRead {
        let oid = match self.text(&["rev-parse", "--verify", "--quiet", full_ref], None) {
            Ok(Some(oid)) if is_git_object(&oid) => oid,
            Ok(_) => return TagRead::Missing,
            Err(error) => return TagRead::Unavailable(error),
        };
        match self.text(&["cat-file", "-t", &oid], None) {
            Ok(Some(kind)) if kind == "tag" => {}
            Ok(Some(kind)) => return TagRead::Lightweight(kind),
            Ok(None) => return TagRead::Unavailable("tag object is not readable".to_string()),
            Err(error) => return TagRead::Unavailable(error),
        }
        let args = ["cat-file", "tag", &oid].map(str::to_string);
        match self.run(&args, None) {
            Ok((true, bytes)) => match parse_tag_object(&oid, &bytes) {
                Ok(tag) => TagRead::Annotated(tag),
                Err(error) => TagRead::Unavailable(error),
            },
            Ok((false, _)) => TagRead::Unavailable("tag object is not readable".to_string()),
            Err(error) => TagRead::Unavailable(error),
        }
    }

    /// What the remote holds at exactly `full_ref`, without fetching.
    pub(crate) fn remote_tag(&self, remote: &str, full_ref: &str) -> RemoteTag {
        if remote.is_empty() || remote.starts_with('-') {
            return RemoteTag::Unavailable("no usable remote was named".to_string());
        }
        match self.text(&["ls-remote", "--", remote, full_ref], None) {
            Err(error) => RemoteTag::Unavailable(error),
            Ok(None) => RemoteTag::Unavailable("ls-remote failed".to_string()),
            Ok(Some(listing)) => listing
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .find(|(_, name)| *name == full_ref)
                .map_or(RemoteTag::Absent, |(oid, _)| {
                    RemoteTag::Present(oid.to_string())
                }),
        }
    }

    pub(crate) fn push_exact(&self, remote: &str, oid: &str, full_ref: &str) -> PushResult {
        let args = match push_argv(remote, oid, full_ref) {
            Ok(args) => args,
            Err(error) => return PushResult::Refused(error),
        };
        match self.run(&args, None) {
            Err(error) => PushResult::Refused(error),
            Ok((ok, stdout)) => {
                let report = String::from_utf8_lossy(&stdout);
                let line = report
                    .lines()
                    .find(|line| line.contains(&format!(":{full_ref}\t")))
                    .unwrap_or_default();
                match (ok, line.chars().next()) {
                    (true, Some('*')) => PushResult::Created,
                    (true, Some('=')) => PushResult::AlreadyExact,
                    _ => PushResult::Refused(
                        "the remote refused the tag; a failed push is not a reservation"
                            .to_string(),
                    ),
                }
            }
        }
    }
}

const PRE_EVENT_CHECKS: &[&str] = &[
    "record_authorized",
    "tag_backed_packet",
    "remote_identity",
    "control_checkout",
    "candidate_tree",
    "executor",
    "consumption_state",
    "remote_ref",
    "push",
];
pub(crate) const PRE_EVENT_SCHEMA: &str = "ripr-release-pre-event-receipt/v1";

/// Everything the pre-event control observed before deciding.
pub(crate) struct PreEvent<'a> {
    pub(crate) packet: Option<&'a Packet>,
    pub(crate) record_receipt_id: &'a str,
    pub(crate) record_disposition: &'a str,
    pub(crate) record_admits: bool,
    pub(crate) envelope: Option<&'a Envelope>,
    pub(crate) expected_tag_object: Option<&'a str>,
    pub(crate) remote_bound: Result<bool, String>,
    pub(crate) checkout_clean: Result<bool, String>,
    pub(crate) checkout_head: Result<Option<String>, String>,
    pub(crate) candidate_tree: Result<Option<String>, String>,
    pub(crate) executor_id: u64,
    pub(crate) consumption: &'a Consumption,
    pub(crate) remote: &'a RemoteTag,
}

pub(crate) struct PreEventReceipt {
    pub(crate) outcome: Outcome,
    pub(crate) pushed: bool,
    pub(crate) value: serde_json::Value,
}

/// Decides `ready`, `verify_only`, `rejected` or `unavailable`, and pushes
/// the one exact tag only when `push` is supplied and the decision is ready.
pub(crate) fn prepare_tag(seen: &PreEvent<'_>, push: Option<Pusher<'_>>) -> PreEventReceipt {
    let mut steps = Steps::new(PRE_EVENT_CHECKS);
    let mut pushed = false;
    let outcome = decide(seen, push, &mut steps, &mut pushed).unwrap_or_else(|stop| stop);
    let refspec = match (
        seen.expected_tag_object,
        seen.packet.and_then(|p| p.event_ref.as_deref()),
    ) {
        (Some(oid), Some(full_ref)) => Some(format!("{oid}:{full_ref}")),
        _ => None,
    };
    let label = match outcome {
        Outcome::Admitted => "ready",
        other => other.as_str(),
    };
    let value = json!({
        "schema": PRE_EVENT_SCHEMA,
        "record_receipt_id": seen.record_receipt_id,
        "record_disposition": seen.record_disposition,
        "authorization_id": seen.packet.map(|packet| packet.authorization_id.as_str()),
        "event_envelope_id": seen.envelope.map(|envelope| envelope.id.as_str()),
        "expected_tag_object": seen.expected_tag_object,
        "declared_executor_id": seen.executor_id,
        "consumption": seen.consumption.json(),
        "proposed_operation": {
            "refspec": refspec,
            "force": false,
            "push_requested": push.is_some(),
            "pushed": pushed,
        },
        "unrelated_operations": {
            "other_refs_created_or_moved": false,
            "release_or_registry_publication": false,
            "environment_or_credential_requested": false,
        },
        "checks": steps.json(),
        "reasons": steps.reasons,
        "outcome": label,
    });
    PreEventReceipt {
        outcome,
        pushed,
        value,
    }
}

fn decide(
    seen: &PreEvent<'_>,
    push: Option<Pusher<'_>>,
    steps: &mut Steps,
    pushed: &mut bool,
) -> Result<Outcome, Outcome> {
    let packet = match seen.packet {
        Some(packet) if seen.record_admits => packet,
        _ if seen.record_disposition == "unavailable" => {
            return Err(steps.unavailable("record_authorized", "the record could not be read"));
        }
        _ => {
            return Err(steps.reject(
                "record_authorized",
                format!(
                    "the record is `{}`, not a live authorization",
                    seen.record_disposition
                ),
            ));
        }
    };
    steps.pass("record_authorized", "live authorized record");
    let (Some(envelope), Some(expected), Some(full_ref)) = (
        seen.envelope,
        seen.expected_tag_object,
        packet.event_ref.as_deref(),
    ) else {
        return Err(steps.reject(
            "tag_backed_packet",
            "the packet authorizes a continuation, not a tag".to_string(),
        ));
    };
    steps.pass("tag_backed_packet", format!("envelope {}", envelope.id));

    match &seen.remote_bound {
        Err(error) => return Err(steps.unavailable("remote_identity", error)),
        Ok(false) => {
            return Err(steps.reject(
                "remote_identity",
                "the remote's fetch and push URLs are not exactly the packet's repository"
                    .to_string(),
            ));
        }
        Ok(true) => steps.pass("remote_identity", "fetch and push URLs name the repository"),
    }
    // The authorizer policy is read from this checkout, so it must be the
    // unmodified commit the packet pins for the release workflow.
    match (&seen.checkout_clean, &seen.checkout_head) {
        (Err(error), _) | (_, Err(error)) => {
            return Err(steps.unavailable("control_checkout", error));
        }
        (Ok(false), _) => {
            return Err(steps.reject(
                "control_checkout",
                "the control checkout has uncommitted or untracked changes".to_string(),
            ));
        }
        (Ok(true), Ok(head)) if head.as_deref() != Some(packet.workflow_commit.as_str()) => {
            return Err(steps.reject(
                "control_checkout",
                "the control checkout is not at the packet's workflow commit".to_string(),
            ));
        }
        (Ok(true), Ok(_)) => steps.pass("control_checkout", "clean, at the workflow commit"),
    }
    match &seen.candidate_tree {
        Err(error) => return Err(steps.unavailable("candidate_tree", error)),
        Ok(tree) if tree.as_deref() != Some(packet.source_tree.as_str()) => {
            return Err(steps.reject(
                "candidate_tree",
                "the candidate commit is absent or does not have the authorized tree".to_string(),
            ));
        }
        Ok(_) => steps.pass("candidate_tree", "candidate commit has the authorized tree"),
    }
    if !packet
        .executors
        .iter()
        .any(|(_, id)| *id == seen.executor_id)
    {
        return Err(steps.reject(
            "executor",
            format!("executor {} is not allowed by the packet", seen.executor_id),
        ));
    }
    steps.pass("executor", "declared executor is allowed by the packet");

    let probe = packet.profile == Profile::ReservedProbe;
    let mut verify_only = false;
    match seen.consumption.state {
        State::Unavailable => {
            return Err(steps.unavailable("consumption_state", &seen.consumption.detail));
        }
        State::Unused => steps.pass("consumption_state", "unused"),
        State::ReservedTagExact | State::ExecutionStarted | State::CompletedExact if !probe => {
            verify_only = true;
            steps.pass(
                "consumption_state",
                format!("{}: verify only", seen.consumption.state.as_str()),
            );
        }
        State::Consumed if !probe => {
            verify_only = true;
            steps.pass("consumption_state", "consumed: verify only");
        }
        state => {
            return Err(steps.reject(
                "consumption_state",
                format!(
                    "{}: {}; a new attempt needs a new packet, nonce and tag",
                    state.as_str(),
                    seen.consumption.detail
                ),
            ));
        }
    }

    match seen.remote {
        RemoteTag::Unavailable(detail) => return Err(steps.unavailable("remote_ref", detail)),
        RemoteTag::NotTagBacked => {
            return Err(steps.reject("remote_ref", "no tag ref was inspected".to_string()));
        }
        RemoteTag::Present(oid) if oid != expected => {
            return Err(steps.reject(
                "remote_ref",
                format!("{full_ref} already exists as another object; it is never replaced"),
            ));
        }
        RemoteTag::Present(_) => {
            steps.pass("remote_ref", "the exact tag object already exists");
            steps.skip("push", "verify only");
            return Ok(Outcome::VerifyOnly);
        }
        RemoteTag::Absent if verify_only => {
            return Err(steps.reject(
                "remote_ref",
                "execution was recorded but the tag is absent".to_string(),
            ));
        }
        RemoteTag::Absent => steps.pass("remote_ref", "the tag ref is absent"),
    }

    let Some(push) = push else {
        steps.skip("push", "plan only; nothing was pushed");
        return Ok(Outcome::Admitted);
    };
    match push(expected, full_ref) {
        PushResult::Created => {
            *pushed = true;
            steps.pass("push", "created the exact tag with a no-force refspec");
            Ok(Outcome::Admitted)
        }
        PushResult::AlreadyExact => {
            steps.pass("push", "another controller created the identical tag first");
            Ok(Outcome::VerifyOnly)
        }
        PushResult::Refused(reason) => Err(steps.reject("push", reason)),
    }
}

#[cfg(test)]
pub(crate) mod tests;
