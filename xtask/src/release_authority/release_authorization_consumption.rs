//! Reservation and consumption state of one authorization (ripr#1652).
//!
//! A packet is one-use. Its state is read from two durable places only: the
//! exact remote tag (for tag-backed packets) and canonical consumption records
//! posted on the authorization issue. A record that is malformed, edited,
//! pasted with a credential, posted by anyone but the issuer it names, written
//! by someone who is neither a policy authorizer nor a packet executor, or
//! inconsistent with the packet changes nothing and is listed as ignored.
//!
//! Nothing here posts a comment, creates or deletes a ref, or reads a remote.

use serde_json::{Value as Json, json};

use super::authorizer_policy::AuthorizerPolicy;
use super::github_reader::{CommentObservation, Unavailable};
use super::release_authorization_packet::{
    CONSUMPTION_RECEIPT_SCHEMA, Channel, EventKind, Obj, Packet, Profile, identity_of, is_digest,
    is_git_object, seal_draft,
};
use super::release_authorization_record::extract_marked_block;
use super::{parse_canonical, parse_utc_seconds, secret_shaped};

pub(crate) const CONSUMPTION_MARKER: &str = "<!-- ripr-release-authorization-consumption:v1 -->";
const CONSUMPTION_PURPOSE: &str = "release_authorization_consumption";
/// The aggregate of a record whose execution has not reached a result.
const PENDING: &str = "pending";
const COMPLETED: &str = "completed_exact";
const FAILED: &str = "failed_terminal";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum State {
    Unused,
    ReservedTagExact,
    ExecutionStarted,
    CompletedExact,
    FailedTerminal,
    CleanupPending,
    Consumed,
    Conflict,
    Unavailable,
}

impl State {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Unused => "unused",
            Self::ReservedTagExact => "reserved_tag_exact",
            Self::ExecutionStarted => "execution_started",
            Self::CompletedExact => "completed_exact",
            Self::FailedTerminal => "failed_terminal",
            Self::CleanupPending => "cleanup_pending",
            Self::Consumed => "consumed",
            Self::Conflict => "conflict",
            Self::Unavailable => "unavailable",
        }
    }

    /// The states a posted record may declare.
    fn recorded(text: &str) -> Option<Self> {
        [
            Self::ExecutionStarted,
            Self::CompletedExact,
            Self::FailedTerminal,
            Self::CleanupPending,
            Self::Consumed,
        ]
        .into_iter()
        .find(|state| state.as_str() == text)
    }
}

/// What the remote says about the packet's exact tag ref.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RemoteTag {
    /// The packet is a continuation and has no tag.
    NotTagBacked,
    Absent,
    Present(String),
    Unavailable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConsumptionRecord {
    pub(crate) consumption_id: String,
    repository_id: u64,
    repository_name: String,
    record_issue: u64,
    issuer_id: u64,
    issuer_login: String,
    pub(crate) authorization_id: String,
    pub(crate) event_envelope_id: String,
    pub(crate) run_id: u64,
    tag_object: Option<String>,
    pub(crate) state: State,
    channels: Vec<(Channel, String)>,
    aggregate: String,
    created_at: u64,
    credentials_requested: bool,
    credentials_used: bool,
    publication_performed: bool,
    probe_tag_deleted: Option<bool>,
}

impl ConsumptionRecord {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let value = parse_canonical(bytes)?;
        let mut root = Obj::new(&value, "$")?;
        if root.str("schema")? != CONSUMPTION_RECEIPT_SCHEMA {
            return Err("schema: unsupported consumption schema".to_string());
        }
        let consumption_id = root.str("consumption_id")?.to_string();
        let mut repository = root.obj("repository")?;
        let repository_id = repository.id("id")?;
        let repository_name = repository.str("name")?.to_string();
        repository.finish()?;
        let mut record = root.obj("record")?;
        let record_issue = record.id("issue")?;
        if record.str("purpose")? != CONSUMPTION_PURPOSE {
            return Err(format!("record.purpose: must be `{CONSUMPTION_PURPOSE}`"));
        }
        record.finish()?;
        let mut issuer = root.obj("issuer")?;
        let issuer_id = issuer.id("user_id")?;
        let issuer_login = issuer.str("login")?.to_string();
        issuer.finish()?;
        let authorization_id = root.str("authorization_id")?.to_string();
        let event_envelope_id = root.str("event_envelope_id")?.to_string();
        let tag_object = root.opt_str("tag_object")?.map(str::to_string);
        let run_id = root.id("run_id")?;
        let state_text = root.str("state")?;
        let state = State::recorded(state_text)
            .ok_or_else(|| format!("state: `{state_text}` cannot be recorded"))?;
        let mut channels = Vec::new();
        for (index, item) in root.arr("channels")?.iter().enumerate() {
            let mut entry = Obj::new(item, &format!("$.channels[{index}]"))?;
            let name = entry.str("channel")?;
            let channel =
                Channel::parse(name).ok_or_else(|| format!("channels: unknown `{name}`"))?;
            let result = entry.str("result")?;
            if !matches!(result, COMPLETED | FAILED | "not_started") {
                return Err(format!("channels: unknown result `{result}`"));
            }
            channels.push((channel, result.to_string()));
            entry.finish()?;
        }
        if channels
            .windows(2)
            .any(|pair| pair[0].0.as_str() >= pair[1].0.as_str())
        {
            return Err("channels: one entry per channel, ascending".to_string());
        }
        let aggregate = root.str("aggregate")?.to_string();
        let mut credentials = root.obj("credentials")?;
        let credentials_requested = credentials.bool("requested")?;
        let credentials_used = credentials.bool("used")?;
        credentials.finish()?;
        let publication_performed = root.bool("publication_performed")?;
        let probe_tag_deleted = root.opt_bool("probe_tag_deleted")?;
        let created_at = parse_utc_seconds(root.str("created_at")?)
            .ok_or("created_at: expected YYYY-MM-DDTHH:MM:SSZ")?;
        root.finish()?;
        if !is_digest(&authorization_id) || !is_digest(&event_envelope_id) {
            return Err("authorization_id and event_envelope_id are sha256 digests".to_string());
        }
        if tag_object.as_deref().is_some_and(|oid| !is_git_object(oid)) {
            return Err("tag_object: expected a Git object id or null".to_string());
        }
        if !matches!(aggregate.as_str(), PENDING | COMPLETED | FAILED) {
            return Err("aggregate: expected pending, completed_exact or failed_terminal".into());
        }
        // Only a record of an execution still in progress has no result yet.
        if (state == State::ExecutionStarted) != (aggregate == PENDING) {
            return Err("aggregate: pending exactly while the state is execution_started".into());
        }
        // Checked here, not only against a packet, so a draft cannot render.
        if state == State::CompletedExact && aggregate != COMPLETED {
            return Err("completed_exact is claimed without a completed result".to_string());
        }
        if state == State::FailedTerminal && aggregate == COMPLETED {
            return Err("failed_terminal is claimed although the result is completed".to_string());
        }
        if credentials_used && !credentials_requested {
            return Err("credentials: used without being requested".to_string());
        }
        if consumption_id != identity_of(&value, "consumption_id")? {
            return Err("consumption_id does not match the canonical record".to_string());
        }
        Ok(Self {
            consumption_id,
            repository_id,
            repository_name,
            record_issue,
            issuer_id,
            issuer_login,
            authorization_id,
            event_envelope_id,
            run_id,
            tag_object,
            state,
            channels,
            aggregate,
            created_at,
            credentials_requested,
            credentials_used,
            publication_performed,
            probe_tag_deleted,
        })
    }

    /// The record must name this packet's location, account for exactly its
    /// authorized channels, and claim a result that follows from them.
    fn check_against(&self, packet: &Packet) -> Result<(), String> {
        if self.repository_id != packet.repository_id
            || self.repository_name != packet.repository_name
            || self.record_issue != packet.record_issue
        {
            return Err("the record names another repository or record issue".to_string());
        }
        if self.created_at < packet.created_at {
            return Err("the record is dated before the packet it names".to_string());
        }
        let tag_backed = packet.event_kind == EventKind::AnnotatedTagPush;
        if tag_backed != self.tag_object.is_some() {
            return Err("tag_object: required exactly for tag-backed packets".to_string());
        }
        let reported = self
            .channels
            .iter()
            .map(|(channel, _)| *channel)
            .collect::<Vec<_>>();
        let mut expected = packet.authorized_channels();
        expected.sort_by_key(|channel| channel.as_str());
        if reported != expected {
            return Err(
                "channels: a result is required for every authorized channel and no other"
                    .to_string(),
            );
        }
        // A packet that authorizes no channel (a probe) states its result
        // directly; otherwise the result is derived from the channels.
        let all_completed = self.channels.iter().all(|(_, result)| result == COMPLETED);
        if !self.channels.is_empty() && (self.aggregate == COMPLETED) != all_completed {
            return Err("aggregate disagrees with the per-channel results".to_string());
        }
        if packet.profile == Profile::ReservedProbe {
            if self.publication_performed || self.credentials_requested || self.credentials_used {
                return Err("a probe record reports publication or credential use".to_string());
            }
            let deleted = self
                .probe_tag_deleted
                .ok_or("probe_tag_deleted: required")?;
            if (self.state == State::Consumed) != deleted {
                return Err(
                    "a probe is consumed exactly when its tag deletion is recorded".to_string(),
                );
            }
        } else {
            if self.probe_tag_deleted.is_some() {
                return Err("probe_tag_deleted: only a probe record carries it".to_string());
            }
            if self.state == State::Consumed && self.aggregate != COMPLETED {
                return Err("consumed is claimed without every channel completed".to_string());
            }
            if self.state == State::CleanupPending {
                return Err("cleanup_pending applies only to a probe tag".to_string());
            }
        }
        Ok(())
    }

    /// The parity rules of a later record: unedited, posted by the issuer it
    /// names, who is a policy authorizer or one of the packet's executors.
    fn check_writer(
        &self,
        policy: &AuthorizerPolicy,
        packet: &Packet,
        comment: &CommentObservation,
    ) -> Result<(), String> {
        if comment.issue != packet.record_issue {
            return Err("the record is not on the packet's record issue".to_string());
        }
        if comment.created_at != comment.updated_at {
            return Err("the record was edited".to_string());
        }
        if self.issuer_id != comment.author_id || self.issuer_login != comment.author_login {
            return Err("the comment author is not the record's named issuer".to_string());
        }
        Self::check_writer_account(policy, packet, comment)
    }

    pub(crate) fn check_writer_account(
        policy: &AuthorizerPolicy,
        packet: &Packet,
        comment: &CommentObservation,
    ) -> Result<(), String> {
        Self::check_account(policy, packet, comment.author_id, &comment.author_login)
    }

    pub(super) fn check_account(
        policy: &AuthorizerPolicy,
        packet: &Packet,
        id: u64,
        login: &str,
    ) -> Result<(), String> {
        match policy.authorizer(id) {
            Some(authorizer) if authorizer.login == login => Ok(()),
            Some(authorizer) => Err(format!(
                "user id {} no longer has the policy login {}",
                id, authorizer.login
            )),
            None if packet
                .executors
                .iter()
                .any(|(kind, executor)| kind == "user" && *executor == id) =>
            {
                Ok(())
            }
            None => Err("the author is neither a policy authorizer nor a packet executor".into()),
        }
    }

    /// One semantic owner for parsing and authenticating a retained record.
    /// Unrelated comments return None; callers retain the existing distinction
    /// between an ignored untrusted claim and an unavailable owned record.
    pub(crate) fn checked_comment(
        policy: &AuthorizerPolicy,
        packet: &Packet,
        comment: &CommentObservation,
    ) -> Result<Option<Self>, String> {
        if !comment.body.contains(CONSUMPTION_MARKER) {
            return Ok(None);
        }
        if let Some(kind) = secret_shaped(&comment.body) {
            return Err(format!("credential-shaped value ({kind}); value withheld"));
        }
        let block = extract_marked_block(
            &comment.body,
            CONSUMPTION_MARKER,
            CONSUMPTION_RECEIPT_SCHEMA,
        )?;
        let record = Self::parse(block.as_bytes())?;
        if record.authorization_id != packet.authorization_id {
            return Ok(None);
        }
        record.check_writer(policy, packet, comment)?;
        record.check_against(packet)?;
        Ok(Some(record))
    }

    fn comment(&self, canonical: &str) -> String {
        format!(
            "{CONSUMPTION_MARKER}\n```json\n{}\n```\n\nConsumption record for release authorization \
         `{}`: `{}`. The marked block above is the only part that is read. Editing this comment \
         voids the record.\n",
            canonical,
            self.authorization_id,
            self.state.as_str()
        )
    }

    /// The live journal's writer always posts the complete rendered comment.
    /// Other consumers can still read valid marked blocks with extra context.
    pub(super) fn check_journal_body(&self, body: &str) -> Result<(), String> {
        let block = extract_marked_block(body, CONSUMPTION_MARKER, CONSUMPTION_RECEIPT_SCHEMA)?;
        if self.comment(block) != body {
            return Err("execution start differs from its canonical whole comment".into());
        }
        Ok(())
    }

    pub(super) fn aggregate(&self) -> &str {
        &self.aggregate
    }

    pub(super) fn before_channel_execution(&self) -> bool {
        self.state == State::ExecutionStarted
            && !self.credentials_requested
            && !self.credentials_used
            && !self.publication_performed
            && self
                .channels
                .iter()
                .all(|(_, result)| result == "not_started")
    }

    pub(crate) fn belongs_to_start(
        &self,
        envelope_id: &str,
        run_id: u64,
        tag_object: Option<&str>,
    ) -> bool {
        self.state == State::ExecutionStarted
            && self.event_envelope_id == envelope_id
            && self.run_id == run_id
            && self.tag_object.as_deref() == tag_object
    }
}

/// Copy-ready comment body for a consumption draft (the record without
/// `consumption_id`). Rendered here; posted by the separately authorized
/// closeout, never by a candidate job.
pub(crate) fn render_consumption(draft: &[u8]) -> Result<(String, String), String> {
    let (id, canonical) = seal_draft(draft, "consumption_id")?;
    if let Some(kind) = secret_shaped(&String::from_utf8_lossy(&canonical)) {
        // A posted comment is public and permanent; the value is not echoed.
        return Err(format!(
            "the consumption record contains a credential-shaped value ({kind}); value withheld"
        ));
    }
    let record = ConsumptionRecord::parse(&canonical)?;
    let comment = record.comment(&String::from_utf8_lossy(&canonical));
    Ok((id, comment))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Consumption {
    pub(crate) state: State,
    pub(crate) detail: String,
    pub(crate) records: Vec<String>,
    pub(crate) ignored: Vec<(u64, String)>,
}

impl Consumption {
    /// The state when nothing was read, for example because no packet was
    /// established. It is unavailable, never unused.
    pub(crate) fn unread(detail: &str) -> Self {
        Self {
            state: State::Unavailable,
            detail: detail.to_string(),
            records: Vec::new(),
            ignored: Vec::new(),
        }
    }

    pub(crate) fn json(&self) -> Json {
        json!({
            "state": self.state.as_str(),
            "detail": self.detail,
            "records": self.records,
            "ignored_records": self.ignored.iter().map(|(comment_id, reason)| json!({
                "comment_id": comment_id,
                "reason": reason,
            })).collect::<Vec<_>>(),
        })
    }
}

/// Derives the one state of `packet` from the comment index and the remote
/// tag. Two sources that disagree are a conflict; neither is preferred. An
/// observation that could not be made is `unavailable`, never `unused`.
pub(crate) fn state_of(
    index: Result<&[CommentObservation], &Unavailable>,
    policy: &AuthorizerPolicy,
    packet: &Packet,
    expected_tag_object: Option<&str>,
    remote: &RemoteTag,
) -> Consumption {
    let mut out = Consumption {
        state: State::Unavailable,
        detail: String::new(),
        records: Vec::new(),
        ignored: Vec::new(),
    };
    let comments = match index {
        Ok(comments) => comments,
        Err(cause) => {
            out.detail = format!("consumption index: {}: {}", cause.kind, cause.detail);
            return out;
        }
    };
    let tag_backed = packet.event_kind == EventKind::AnnotatedTagPush;
    match remote {
        RemoteTag::Unavailable(detail) => {
            out.detail = format!("remote tag: {detail}");
            return out;
        }
        other if tag_backed == (*other == RemoteTag::NotTagBacked) => {
            out.detail = "remote tag: the observation does not fit the packet's event kind".into();
            return out;
        }
        _ => {}
    }

    let mut states = Vec::new();
    let mut results = Vec::new();
    let mut other_tag = false;
    for comment in comments {
        if !comment.body.contains(CONSUMPTION_MARKER) {
            continue;
        }
        // A record that cannot be read cannot be shown to name this packet;
        // it is reported only when it mentions this authorization id.
        let mentions = comment.body.contains(&packet.authorization_id);
        let record = match ConsumptionRecord::checked_comment(policy, packet, comment) {
            Ok(Some(record)) => record,
            Ok(None) => continue,
            Err(reason) => {
                if mentions {
                    out.ignored.push((comment.id, reason));
                }
                continue;
            }
        };
        other_tag |= record.tag_object.as_deref() != expected_tag_object;
        states.push(record.state);
        if record.aggregate != PENDING {
            results.push(record.aggregate);
        }
        out.records.push(record.consumption_id);
    }
    // Enumeration order of the index must not change the result.
    out.records.sort();
    out.records.dedup();
    out.ignored.sort();
    results.sort();
    results.dedup();

    let probe = packet.profile == Profile::ReservedProbe;
    let top = states.iter().copied().max();
    let (state, detail) = if other_tag {
        (
            State::Conflict,
            "a consumption record names another tag object",
        )
    } else if results.len() > 1 {
        (State::Conflict, "records disagree on the terminal result")
    } else {
        match (remote, top) {
            (RemoteTag::Present(oid), _) if Some(oid.as_str()) != expected_tag_object => (
                State::Conflict,
                "the remote tag is not the expected tag object",
            ),
            (RemoteTag::Present(_), None) => (
                State::ReservedTagExact,
                "the exact tag exists and no execution is recorded",
            ),
            (_, None) => (State::Unused, "no reservation or consumption record"),
            (RemoteTag::Present(_), Some(State::Consumed)) if probe => (
                State::Conflict,
                "a consumed probe record exists but its tag is still present",
            ),
            (RemoteTag::Absent, Some(State::Consumed)) if probe => (
                State::Consumed,
                "probe consumed and its tag deletion recorded",
            ),
            (RemoteTag::Absent, Some(State::CleanupPending)) if probe => (
                State::CleanupPending,
                "the probe tag is absent and its deletion is not yet recorded",
            ),
            (RemoteTag::Absent, Some(_)) => (
                State::Conflict,
                "the tag is absent although its execution is recorded and no deletion is",
            ),
            (_, Some(state)) => (state, "furthest recorded state"),
        }
    };
    out.state = state;
    out.detail = detail.to_string();
    out
}

#[cfg(test)]
mod tests;
