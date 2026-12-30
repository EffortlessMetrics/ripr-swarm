//! `prepare-tag` and `verify-event`: the two commands that gather the
//! observations and hand them to the pure decisions (ripr#1652).
//!
//! Neither command decides anything. The record verdict belongs to
//! `release_authorization_record`, the consumption state to
//! `release_authorization_consumption`, and the outcome to `prepare_tag` and
//! `verify_event`.

use std::path::{Path, PathBuf};

use serde_json::Value as Json;

use super::authorizer_policy::{AuthorizerPolicy, POLICY_PATH};
use super::github_reader::{
    CommentObservation, FixtureReader, LiveReader, RecordReader, Unavailable,
};
use super::release_authorization_consumption::{Consumption, RemoteTag, state_of};
use super::release_authorization_event::{
    Authority, Envelope, EventFacts, Outcome, verify_event as decide_event,
};
use super::release_authorization_packet::{Channel, EventKind, Packet};
use super::release_authorization_record::{Bindings, Locator, Receipt, verify};
use super::release_authorization_tag::{
    Git, PreEvent, PushResult, TagRead, prepare_tag as decide_tag, tag_object_bytes,
};
use super::{DEFAULT_OUT, Flags, parse_plain_u64, read_bounded};

mod workflow_admission;
pub(crate) use workflow_admission::StartedCratesIoExecution;
pub(super) use workflow_admission::VerifiedWorkflowEvent;

const RECORD_FLAGS: [&str; 7] = [
    "--repository",
    "--issue",
    "--comment",
    "--expected-body-sha256",
    "--bindings",
    "--fixture",
    "--out",
];

fn number(flags: &Flags<'_>, flag: &str) -> Result<u64, String> {
    parse_plain_u64(flags.required(flag)?)
        .filter(|number| *number > 0)
        .ok_or_else(|| format!("`{flag}` must be a positive integer"))
}

pub(super) fn verify_workflow(args: &[String]) -> Result<(), String> {
    workflow_admission::verify_workflow(args)
}

pub(super) fn bootstrap_workflow(args: &[String]) -> Result<(), String> {
    workflow_admission::bootstrap_workflow(args)
}

pub(super) fn render_workflow_input_locator(args: &[String]) -> Result<(), String> {
    workflow_admission::render_workflow_input_locator(args)
}

pub(super) fn verify_probe(args: &[String]) -> Result<(), String> {
    workflow_admission::verify_probe(args)
}

pub(super) fn render_probe_consumed(args: &[String]) -> Result<(), String> {
    workflow_admission::render_probe_consumed(args)
}

pub(super) fn verify_ship_inputs(args: &[String]) -> Result<(), String> {
    workflow_admission::verify_ship_inputs(args)
}

pub(super) fn verify_retained_inputs(args: &[String]) -> Result<(), String> {
    workflow_admission::verify_retained_inputs(args)
}

pub(super) fn verify_publication_route(args: &[String]) -> Result<(), String> {
    workflow_admission::verify_publication_route(args)
}

pub(super) fn record_publication_start(args: &[String]) -> Result<(), String> {
    workflow_admission::record_publication_start(args)
}

pub(super) fn publish_github(args: &[String]) -> Result<(), String> {
    workflow_admission::publish_github(args)
}

pub(super) fn publish_crates_io(args: &[String]) -> Result<(), String> {
    workflow_admission::publish_crates_io(args)
}

#[derive(Clone)]
struct RecordInputs {
    locator: Locator,
    bindings: Bindings,
}

impl RecordInputs {
    fn read(flags: &Flags<'_>, policy: &AuthorizerPolicy) -> Result<Self, String> {
        Ok(Self {
            locator: Locator {
                repository_id: policy.repository_id,
                repository_name: flags.required("--repository")?.to_string(),
                issue: number(flags, "--issue")?,
                comment_id: number(flags, "--comment")?,
                body_sha256: flags.required("--expected-body-sha256")?.to_string(),
            },
            bindings: Bindings::parse(&read_bounded(flags.required("--bindings")?)?)?,
        })
    }
}

/// The durable side of either command: the re-fetched record verdict, the
/// envelope and tag object it derives, and the consumption state.
struct Durable {
    policy: AuthorizerPolicy,
    /// The policy bytes the record was verified against.
    policy_text: String,
    receipt: Receipt,
    envelope: Option<Envelope>,
    /// Why an authorized packet has no envelope, when it has none.
    envelope_refusal: Option<String>,
    tag_bytes: Option<Vec<u8>>,
    expected_tag_object: Option<String>,
    remote: RemoteTag,
    remote_bound: Result<bool, String>,
    consumption: Consumption,
    consumption_index: Result<Vec<CommentObservation>, Unavailable>,
}

impl Durable {
    fn packet(&self) -> Option<&Packet> {
        self.receipt.packet()
    }
}

fn durable(flags: &Flags<'_>, git: &Git, remote: &str) -> Result<Durable, String> {
    let policy_text =
        std::fs::read_to_string(POLICY_PATH).map_err(|e| format!("read {POLICY_PATH}: {e}"))?;
    let policy = AuthorizerPolicy::parse(&policy_text)?;
    let inputs = RecordInputs::read(flags, &policy)?;
    let reader: Box<dyn RecordReader> = match flags.get("--fixture") {
        Some(dir) => Box::new(FixtureReader::new(Path::new(dir))),
        None => Box::new(LiveReader::new()),
    };
    observe_durable(&inputs, git, remote, reader.as_ref(), policy, policy_text)
}

fn observe_durable(
    inputs: &RecordInputs,
    git: &Git,
    remote: &str,
    reader: &dyn RecordReader,
    policy: AuthorizerPolicy,
    policy_text: String,
) -> Result<Durable, String> {
    let clock = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs())
    };
    let receipt = verify(reader, &policy, &inputs.locator, &inputs.bindings, &clock);

    let mut out = Durable {
        policy,
        policy_text,
        receipt,
        envelope: None,
        envelope_refusal: None,
        tag_bytes: None,
        expected_tag_object: None,
        remote: RemoteTag::NotTagBacked,
        remote_bound: Ok(false),
        consumption: Consumption::unread("the record is not a live authorization"),
        consumption_index: Err(Unavailable::new("not_read", "no live authorization")),
    };
    let Some(packet) = out.receipt.packet().cloned() else {
        return Ok(out);
    };
    // A packet with no envelope is a verdict for the decision to record, not
    // an error that leaves an earlier receipt standing in the output.
    let envelope = match Envelope::derive(&packet, &inputs.locator) {
        Ok(envelope) => envelope,
        Err(refusal) => {
            out.envelope_refusal = Some(refusal);
            return Ok(out);
        }
    };
    if packet.event_kind == EventKind::AnnotatedTagPush {
        let bytes = tag_object_bytes(&packet, &envelope)?;
        out.expected_tag_object = Some(git.hash_tag(&bytes, false)?);
        out.tag_bytes = Some(bytes);
        // No remote read or push is addressed anywhere but the packet's
        // repository.
        out.remote_bound = git.remote_is(remote, &packet.repository_name);
        out.remote = match out.remote_bound {
            Ok(true) => git.remote_tag(remote, packet.event_ref.as_deref().unwrap_or_default()),
            _ => RemoteTag::Unavailable("the remote is not the packet's repository".into()),
        };
    }
    let index = reader.issue_comments(&inputs.locator.repository_name, packet.record_issue);
    out.consumption = state_of(
        index.as_deref(),
        &out.policy,
        &packet,
        out.expected_tag_object.as_deref(),
        &out.remote,
    );
    out.consumption_index = index;
    out.envelope = Some(envelope);
    Ok(out)
}

fn finish(
    out: &Path,
    name: &str,
    value: &Json,
    outcome: Outcome,
    live: bool,
    verify_only_passes: bool,
) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    text.push('\n');
    crate::write_report_in(out, name, &text)?;
    println!("Wrote {}/{name}", out.display());
    println!("outcome: {}", value["outcome"].as_str().unwrap_or_default());
    exit_status(outcome, live, verify_only_passes).map_err(|refusal| match outcome {
        Outcome::Rejected | Outcome::Unavailable => format!(
            "{refusal}: {}",
            value["reasons"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        _ => refusal.to_string(),
    })
}

/// The process status of a command for one outcome. `verify_only_passes` is
/// true for `prepare-tag`, where it means the exact tag is already in place,
/// and false for `verify-event`, where a step gating on the status must not
/// proceed without write authority.
pub(super) fn exit_status(
    outcome: Outcome,
    live: bool,
    verify_only_passes: bool,
) -> Result<(), &'static str> {
    match outcome {
        Outcome::Rejected | Outcome::Unavailable => Err("not admitted"),
        _ if !live => Err("a saved-fixture replay is never live authority"),
        Outcome::VerifyOnly if !verify_only_passes => {
            Err("verify_only: the receipt records the state; this run has no write authority")
        }
        Outcome::Admitted | Outcome::VerifyOnly => Ok(()),
    }
}

/// Whether this invocation may push. A replay is never authority, and a
/// workflow run must not create the tag whose push is meant to trigger it.
pub(super) fn push_requested(
    value: Option<&str>,
    fixture: bool,
    workflow_run: bool,
) -> Result<bool, String> {
    match value {
        None => Ok(false),
        Some("exact-tag") if fixture => {
            Err("`--push` cannot be combined with a `--fixture` replay".to_string())
        }
        Some("exact-tag") if workflow_run => Err(
            "`--push` is refused inside a CI or workflow run: the release workflow \
             must not create the tag whose push triggers it"
                .to_string(),
        ),
        Some("exact-tag") => Ok(true),
        Some(_) => Err("`--push` takes exactly the value `exact-tag`".to_string()),
    }
}

pub(super) fn prepare_tag(args: &[String]) -> Result<(), String> {
    let mut known = RECORD_FLAGS.to_vec();
    known.extend(["--remote", "--executor-id", "--push"]);
    let flags = Flags::parse(args, &known)?;
    let push = push_requested(
        flags.get("--push"),
        flags.get("--fixture").is_some(),
        std::env::var_os("CI").is_some() || std::env::var_os("GITHUB_ACTIONS").is_some(),
    )?;
    let remote = flags.required("--remote")?;
    let executor_id = number(&flags, "--executor-id")?;
    let git = Git::new(Path::new("."));
    let seen = durable(&flags, &git, remote)?;
    let packet = seen.packet();
    let candidate_tree = match packet {
        Some(packet) => git.tree_of(&packet.source_commit),
        None => Ok(None),
    };
    let observed = PreEvent {
        packet,
        record_receipt_id: seen.receipt.receipt_id(),
        record_disposition: seen.receipt.disposition.as_str(),
        record_admits: seen.receipt.admits(),
        envelope: seen.envelope.as_ref(),
        expected_tag_object: seen.expected_tag_object.as_deref(),
        remote_bound: seen.remote_bound.clone(),
        checkout_clean: git.worktree_clean(),
        checkout_head: git.head(),
        candidate_tree,
        executor_id,
        consumption: &seen.consumption,
        remote: &seen.remote,
    };
    // The tag object is written to the local store only on the way to the
    // one push, and only if the hash of what was written is the planned id.
    let pusher = |oid: &str, full_ref: &str| match &seen.tag_bytes {
        Some(bytes) => match git.hash_tag(bytes, true) {
            // A push that did not report success may still have landed.
            Ok(written) if written == oid => match git.push_exact(remote, oid, full_ref) {
                PushResult::Refused(reason) => match git.remote_tag(remote, full_ref) {
                    RemoteTag::Present(seen) if seen == oid => PushResult::AlreadyExact,
                    RemoteTag::Absent => PushResult::Refused(reason),
                    _ => PushResult::Refused(format!("{reason}; the ref could not be re-read")),
                },
                done => done,
            },
            Ok(_) => PushResult::Refused("the written tag object is not the planned one".into()),
            Err(error) => PushResult::Refused(error),
        },
        None => PushResult::Refused("no tag object was derived".to_string()),
    };
    // The receipt of a push must be writable before anything is pushed.
    let out = PathBuf::from(flags.get("--out").unwrap_or(DEFAULT_OUT));
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let receipt = decide_tag(&observed, push.then_some(&pusher));
    println!(
        "{}",
        if receipt.pushed {
            "Pushed exactly one tag with a no-force refspec."
        } else {
            "This run created no tag; the receipt states what the remote holds."
        }
    );
    finish(
        &out,
        "pre-event-receipt.json",
        &receipt.value,
        receipt.outcome,
        seen.receipt.live,
        true,
    )
}

pub(super) fn verify_event(args: &[String]) -> Result<(), String> {
    let mut known = RECORD_FLAGS.to_vec();
    known.extend([
        "--remote",
        "--event-name",
        "--event-payload",
        "--actor-id",
        "--workflow-sha",
        "--request",
        "--pre-event-receipt",
    ]);
    let flags = Flags::parse(args, &known)?;
    let git = Git::new(Path::new("."));
    let seen = durable(&flags, &git, flags.required("--remote")?)?;
    let packet = seen.packet();
    let json_file = |flag: &str| -> Option<Result<Json, String>> {
        flags.get(flag).map(|path| {
            read_bounded(path).and_then(|bytes| {
                serde_json::from_slice(&bytes).map_err(|e| format!("{path} is not JSON: {e}"))
            })
        })
    };
    let tag = match packet.and_then(|packet| packet.event_ref.as_deref()) {
        Some(full_ref) => git.read_tag(full_ref),
        None => TagRead::Missing,
    };
    let peeled_tree = match &tag {
        TagRead::Annotated(tag) => git.tree_of(&tag.object),
        _ => Ok(None),
    };
    let workflow_commit = flags.required("--workflow-sha")?;
    let facts = EventFacts {
        event_name: flags.required("--event-name")?.to_string(),
        payload: json_file("--event-payload")
            .unwrap_or_else(|| Err("no event payload was supplied".to_string())),
        actor_id: number(&flags, "--actor-id"),
        // Both are read from commit objects, so the directory this runs in
        // cannot substitute another workflow file or another policy.
        workflow_blob: match packet {
            Some(packet) => git.blob_at(workflow_commit, &packet.workflow_path),
            None => Ok(None),
        },
        policy_pinned: match packet {
            Some(packet) => git
                .file_at(&packet.workflow_commit, POLICY_PATH)
                .map(|pinned| pinned.as_deref() == Some(seen.policy_text.as_bytes())),
            None => Ok(false),
        },
        workflow_commit: workflow_commit.to_string(),
        tag,
        peeled_tree,
        request: flags.get("--request").map(read_bounded).transpose()?,
    };
    let pre_event = json_file("--pre-event-receipt").transpose()?;
    let authority = Authority {
        packet,
        record_receipt_id: seen.receipt.receipt_id(),
        record_disposition: seen.receipt.disposition.as_str(),
        record_admits: seen.receipt.admits(),
        envelope: seen.envelope.as_ref(),
        envelope_refusal: seen.envelope_refusal.as_deref(),
        expected_tag_object: seen.expected_tag_object.as_deref(),
        consumption: &seen.consumption,
        pre_event: pre_event.as_ref(),
    };
    let receipt = decide_event(&facts, &authority);
    let granted = Channel::ALL
        .iter()
        .filter(|channel| receipt.authorizes(**channel))
        .map(|channel| channel.as_str())
        .collect::<Vec<_>>();
    println!(
        "write authority: {}",
        if granted.is_empty() {
            "none".to_string()
        } else {
            granted.join(", ")
        }
    );
    let out = PathBuf::from(flags.get("--out").unwrap_or(DEFAULT_OUT));
    // Only an admitted event exits zero: a step that gates on this command's
    // status must not proceed on a replay of a completed authorization.
    finish(
        &out,
        "event-receipt.json",
        &receipt.value,
        receipt.outcome,
        seen.receipt.live,
        false,
    )
}
