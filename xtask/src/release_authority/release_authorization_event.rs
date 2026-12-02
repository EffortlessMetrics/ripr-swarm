//! The event envelope and the in-workflow event verdict (ripr#1652).
//!
//! An envelope is a pure function of one verified packet and the locator of
//! its durable record. Nothing in it is chosen by whoever pushes a tag or
//! dispatches a continuation, so an observed annotation or request is never
//! parsed for authority: it is compared, byte for byte, with the envelope the
//! verifier derives itself from the re-fetched record.

use serde_json::{Value as Json, json};

use super::release_authorization_consumption::{Consumption, State};
use super::release_authorization_packet::{
    Channel, EventKind, EvidenceKind, Packet, Profile, identity_of,
};
use super::release_authorization_record::Locator;
use super::release_authorization_tag::{TAGGER, TagRead};
use super::{digest, parse_canonical};

pub(crate) const ENVELOPE_SCHEMA: &str = "ripr-release-event/v1";
pub(crate) const EVENT_RECEIPT_SCHEMA: &str = "ripr-release-event-receipt/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Admitted,
    VerifyOnly,
    Rejected,
    Unavailable,
}

impl Outcome {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Admitted => "admitted",
            Self::VerifyOnly => "verify_only",
            Self::Rejected => "rejected",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Ordered check ledger shared by the pre-event and event verdicts. A check
/// that was never reached is reported as `not_evaluated`, never as passed.
pub(crate) struct Steps {
    order: &'static [&'static str],
    seen: Vec<(&'static str, &'static str, String)>,
    pub(crate) reasons: Vec<String>,
}

impl Steps {
    pub(crate) fn new(order: &'static [&'static str]) -> Self {
        Self {
            order,
            seen: Vec::new(),
            reasons: Vec::new(),
        }
    }

    pub(crate) fn pass(&mut self, id: &'static str, detail: impl Into<String>) {
        self.seen.push((id, "passed", detail.into()));
    }

    pub(crate) fn skip(&mut self, id: &'static str, detail: &str) {
        self.seen.push((id, "not_applicable", detail.to_string()));
    }

    pub(crate) fn reject(&mut self, id: &'static str, detail: String) -> Outcome {
        self.reasons.push(format!("{id}: {detail}"));
        self.seen.push((id, "rejected", detail));
        Outcome::Rejected
    }

    pub(crate) fn unavailable(&mut self, id: &'static str, detail: &str) -> Outcome {
        self.reasons.push(format!("{id}: {detail}"));
        self.seen.push((id, "unavailable", detail.to_string()));
        Outcome::Unavailable
    }

    pub(crate) fn json(&self) -> Json {
        self.order
            .iter()
            .map(|id| {
                let (state, detail) = self
                    .seen
                    .iter()
                    .find(|(seen, _, _)| seen == id)
                    .map_or(("not_evaluated", ""), |(_, state, detail)| {
                        (*state, detail.as_str())
                    });
                json!({"id": id, "state": state, "detail": detail})
            })
            .collect()
    }
}

/// `receipt_id` over the canonical receipt, as the record receipt computes it.
pub(crate) fn with_receipt_id(mut value: Json) -> Json {
    let canonical = crate::exact_schema_json::parse(value.to_string().as_bytes())
        .map(|exact| exact.to_string())
        .unwrap_or_default();
    value["receipt_id"] = json!(digest(canonical.as_bytes()));
    value
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Envelope {
    pub(crate) id: String,
    pub(crate) canonical: Vec<u8>,
}

impl Envelope {
    /// Derives the one envelope of `packet` as located by `locator`.
    pub(crate) fn derive(packet: &Packet, locator: &Locator) -> Result<Self, String> {
        let continuation = match packet.event_kind {
            EventKind::AnnotatedTagPush => Json::Null,
            EventKind::ExactChannelContinuation => {
                // The packet matrix allows a continuation exactly one channel
                // and one environment; anything else is not an envelope.
                let (channels, environments) = (packet.authorized_channels(), &packet.environments);
                let ([channel], [environment]) = (channels.as_slice(), environments.as_slice())
                else {
                    return Err(
                        "a continuation carries exactly one channel and one environment".into(),
                    );
                };
                if environment.channel != *channel {
                    return Err("the environment belongs to another channel".to_string());
                }
                json!({
                    "channel": channel.as_str(),
                    "environment": environment.name,
                    "predecessor_receipt": packet.evidence.get(&EvidenceKind::PredecessorReceipt),
                })
            }
        };
        let draft = json!({
            "schema": ENVELOPE_SCHEMA,
            "event": {"kind": packet.event_kind.as_str(), "ref": packet.event_ref},
            "target": {"commit": packet.source_commit, "tree": packet.source_tree},
            "profile": packet.profile.as_str(),
            "authorization": {
                "repository": {"id": packet.repository_id, "name": packet.repository_name},
                "issue": locator.issue,
                "comment_id": locator.comment_id,
                "body_sha256": locator.body_sha256,
                "authorization_id": packet.authorization_id,
                "sequence": packet.sequence,
                "nonce": packet.nonce,
            },
            "workflow": {
                "path": packet.workflow_path,
                "blob": packet.workflow_blob,
                "commit": packet.workflow_commit,
                "plan_schema": packet.plan_schema,
                "plan_digest": packet.plan_digest,
            },
            "transaction": {
                "kind": packet.transaction_kind.as_str(),
                "schema": packet.transaction_schema,
                "tool": packet.transaction_tool,
                "request_id": packet.transaction_request_id,
            },
            "ship_packet": packet.evidence.get(&EvidenceKind::ShipPacket),
            "subjects_digest": packet.subjects_digest(),
            "executors": packet.executors.iter().map(|(kind, id)| json!({
                "kind": kind,
                "id": id,
            })).collect::<Vec<_>>(),
            "continuation": continuation,
            "reservation": {"mode": "one_use", "idempotency": packet.idempotency},
        });
        let exact = crate::exact_schema_json::parse(draft.to_string().as_bytes())
            .map_err(|e| format!("envelope: {e}"))?;
        let id = identity_of(&exact, "event_envelope_id")?;
        let mut map = exact
            .as_object()
            .ok_or("envelope: not an object")?
            .to_owned();
        map.insert(
            "event_envelope_id".to_string(),
            crate::exact_schema_json::Value::String(id.clone()),
        );
        let canonical = crate::exact_schema_json::Value::Object(map)
            .to_string()
            .into_bytes();
        // The derived bytes must themselves be the strict canonical form.
        parse_canonical(&canonical)?;
        Ok(Self { id, canonical })
    }

    /// The tag message, and the continuation request file: one canonical line.
    pub(crate) fn annotation(&self) -> String {
        let mut text = String::from_utf8_lossy(&self.canonical).into_owned();
        text.push('\n');
        text
    }
}

/// What the triggered workflow observed about its own event. Every field is
/// an observation; none of them selects a channel, environment or credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EventFacts {
    pub(crate) event_name: String,
    /// The event payload as delivered. Absent or unparseable is unavailable.
    pub(crate) payload: Result<Json, String>,
    pub(crate) actor_id: Result<u64, String>,
    /// The commit the runner reports this workflow run was loaded from.
    pub(crate) workflow_commit: String,
    /// Git blob id of the workflow file in that commit's tree, read from the
    /// commit object and never from the working tree.
    pub(crate) workflow_blob: Result<Option<String>, String>,
    /// Whether the authorizer policy this run verified the record against is
    /// byte-for-byte the policy in the authorized workflow commit's tree.
    pub(crate) policy_pinned: Result<bool, String>,
    /// Tag-backed events only: the tag object read from the repository and
    /// the tree its target commit peels to.
    pub(crate) tag: TagRead,
    pub(crate) peeled_tree: Result<Option<String>, String>,
    /// Continuation events only: the request bytes as supplied.
    pub(crate) request: Option<Vec<u8>>,
}

/// The durable side, re-fetched inside the workflow.
pub(crate) struct Authority<'a> {
    pub(crate) packet: Option<&'a Packet>,
    pub(crate) record_receipt_id: &'a str,
    pub(crate) record_disposition: &'a str,
    pub(crate) record_admits: bool,
    pub(crate) envelope: Option<&'a Envelope>,
    /// Why an authorized packet has no envelope, when it has none.
    pub(crate) envelope_refusal: Option<&'a str>,
    pub(crate) expected_tag_object: Option<&'a str>,
    pub(crate) consumption: &'a Consumption,
    /// The pre-event receipt, when the controller retained one for this run.
    pub(crate) pre_event: Option<&'a Json>,
}

const EVENT_CHECKS: &[&str] = &[
    "event_payload",
    "record_authorized",
    "event_kind",
    "repository",
    "event_ref",
    "tag_object",
    "annotation",
    "tagger",
    "target",
    "continuation_request",
    "actor",
    "workflow",
    "consumption_state",
    "pre_event_agreement",
];

pub(crate) struct EventReceipt {
    pub(crate) outcome: Outcome,
    pub(crate) value: Json,
    /// The channels this event may write to: empty unless admitted.
    authorized: Vec<Channel>,
}

impl EventReceipt {
    /// Whether this event carries write authority for `channel`. The receipt
    /// JSON's `channel_authority` is rendered from this same answer.
    pub(crate) fn authorizes(&self, channel: Channel) -> bool {
        self.authorized.contains(&channel)
    }
}

/// Decides whether this exact event carries this exact authorization.
pub(crate) fn verify_event(facts: &EventFacts, authority: &Authority<'_>) -> EventReceipt {
    let mut steps = Steps::new(EVENT_CHECKS);
    let outcome = decide(facts, authority, &mut steps).unwrap_or_else(|stop| stop);
    let admitted = outcome == Outcome::Admitted;
    let packet = authority.packet;
    // Typed booleans and identities only. Nothing here is a raw packet string
    // meant for a workflow expression, and nothing is true unless admitted.
    let authorized = match packet {
        Some(packet) if admitted => packet.authorized_channels(),
        _ => Vec::new(),
    };
    let mut receipt = EventReceipt {
        outcome,
        value: Json::Null,
        authorized,
    };
    let channels = Channel::ALL
        .iter()
        .map(|channel| {
            (
                channel.as_str().to_string(),
                json!(receipt.authorizes(*channel)),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    receipt.value = with_receipt_id(json!({
        "schema": EVENT_RECEIPT_SCHEMA,
        "event_name": facts.event_name,
        "record_receipt_id": authority.record_receipt_id,
        "record_disposition": authority.record_disposition,
        "authorization_id": packet.map(|packet| packet.authorization_id.as_str()),
        "event_envelope_id": authority.envelope.map(|envelope| envelope.id.as_str()),
        "expected_tag_object": authority.expected_tag_object,
        "observed": {
            "actor_id": facts.actor_id.as_ref().ok(),
            "workflow_blob": facts.workflow_blob.as_ref().ok().and_then(Option::as_deref),
            "workflow_commit": facts.workflow_commit,
            "policy_pinned": facts.policy_pinned.as_ref().ok(),
            "tag_object": match &facts.tag {
                TagRead::Annotated(tag) => Some(tag.oid.as_str()),
                _ => None,
            },
        },
        "consumption": authority.consumption.json(),
        "channel_authority": channels,
        "credential_request_eligible": admitted
            && packet.is_some_and(|packet| !packet.environments.is_empty()),
        "external_mutation_attempts": false,
        "credential_requests": false,
        "checks": steps.json(),
        "reasons": steps.reasons,
        "outcome": outcome.as_str(),
    }));
    receipt
}

fn decide(
    facts: &EventFacts,
    authority: &Authority<'_>,
    steps: &mut Steps,
) -> Result<Outcome, Outcome> {
    let payload = match &facts.payload {
        Ok(payload) if payload.is_object() => payload,
        Ok(_) => {
            return Err(steps.unavailable("event_payload", "the event payload is not an object"));
        }
        Err(error) => return Err(steps.unavailable("event_payload", error)),
    };
    steps.pass("event_payload", "event payload read");

    let packet = match authority.packet {
        Some(packet) if authority.record_admits => packet,
        _ if authority.record_disposition == "unavailable" => {
            return Err(steps.unavailable("record_authorized", "the record could not be read"));
        }
        _ => {
            return Err(steps.reject(
                "record_authorized",
                format!(
                    "the re-fetched record is `{}`, not a live authorization",
                    authority.record_disposition
                ),
            ));
        }
    };
    let Some(envelope) = authority.envelope else {
        return Err(steps.reject(
            "record_authorized",
            format!(
                "no envelope derives from the packet: {}",
                authority.envelope_refusal.unwrap_or("none was derived")
            ),
        ));
    };
    steps.pass("record_authorized", "live authorized record re-fetched");

    // The packet, not the event, says which kind of event may carry it. A
    // tag packet is never admitted by a dispatch, nor a continuation by a tag.
    let tag_backed = packet.event_kind == EventKind::AnnotatedTagPush;
    let expected_events: &[&str] = if tag_backed {
        &["push"]
    } else {
        &["workflow_dispatch", "repository_dispatch"]
    };
    if !expected_events.contains(&facts.event_name.as_str()) {
        return Err(steps.reject(
            "event_kind",
            format!(
                "a `{}` event cannot carry a `{}` authorization",
                facts.event_name,
                packet.event_kind.as_str()
            ),
        ));
    }
    steps.pass("event_kind", packet.event_kind.as_str());

    let repository = &payload["repository"];
    if repository["id"].as_u64() != Some(packet.repository_id)
        || repository["full_name"].as_str() != Some(packet.repository_name.as_str())
    {
        return Err(steps.reject(
            "repository",
            "the event is from another repository".to_string(),
        ));
    }
    steps.pass(
        "repository",
        "event repository id and name match the packet",
    );

    if tag_backed {
        tag_event(facts, payload, packet, envelope, authority, steps)?;
        steps.skip("continuation_request", "tag-backed event");
    } else {
        for id in ["event_ref", "tag_object", "annotation", "tagger", "target"] {
            steps.skip(id, "continuation event");
        }
        match &facts.request {
            None => {
                return Err(steps.reject(
                    "continuation_request",
                    "no continuation request was supplied".to_string(),
                ));
            }
            Some(request) if request.as_slice() != envelope.annotation().as_bytes() => {
                return Err(steps.reject(
                    "continuation_request",
                    "the request is not the exact envelope of the authorized packet".to_string(),
                ));
            }
            Some(_) => steps.pass("continuation_request", "request bytes equal the envelope"),
        }
    }

    let actor = match &facts.actor_id {
        Ok(actor) => *actor,
        Err(error) => return Err(steps.unavailable("actor", error)),
    };
    // The sender id is an account id. An App id is a different number space,
    // so an `app` entry never matches a sender: an App's event is authorized
    // by listing its bot account as a `user` executor.
    if payload["sender"]["id"].as_u64() != Some(actor)
        || !packet
            .executors
            .iter()
            .any(|(kind, id)| kind == "user" && *id == actor)
    {
        return Err(steps.reject(
            "actor",
            format!("actor {actor} is not the event sender or not an allowed `user` executor"),
        ));
    }
    steps.pass("actor", "event sender is an allowed `user` executor");

    let blob = match &facts.workflow_blob {
        Ok(blob) => blob.as_deref(),
        Err(error) => return Err(steps.unavailable("workflow", error)),
    };
    if blob != Some(packet.workflow_blob.as_str())
        || facts.workflow_commit != packet.workflow_commit
    {
        return Err(steps.reject(
            "workflow",
            "the running workflow bytes or commit are not the authorized ones".to_string(),
        ));
    }
    match &facts.policy_pinned {
        Err(error) => return Err(steps.unavailable("workflow", error)),
        Ok(false) => {
            return Err(steps.reject(
                "workflow",
                "the authorizer policy read is not the one in the authorized workflow commit"
                    .to_string(),
            ));
        }
        Ok(true) => steps.pass(
            "workflow",
            "workflow blob, commit and authorizer policy are the authorized commit's",
        ),
    }

    let probe = packet.profile == Profile::ReservedProbe;
    let state = authority.consumption.state;
    let outcome = match state {
        State::Unavailable => {
            return Err(steps.unavailable("consumption_state", &authority.consumption.detail));
        }
        State::ReservedTagExact if tag_backed => Outcome::Admitted,
        State::Unused if !tag_backed => Outcome::Admitted,
        // A recorded start without a terminal result is the resume case.
        State::ExecutionStarted if !probe => Outcome::Admitted,
        State::CompletedExact | State::Consumed if !probe => Outcome::VerifyOnly,
        _ => {
            return Err(steps.reject(
                "consumption_state",
                format!(
                    "{}: {}; a new attempt needs a new packet",
                    state.as_str(),
                    authority.consumption.detail
                ),
            ));
        }
    };
    steps.pass("consumption_state", state.as_str());

    match authority.pre_event {
        None => steps.skip("pre_event_agreement", "no pre-event receipt was supplied"),
        Some(before) => {
            // The record receipt id is not compared: it covers how many
            // comments the issue held, so any bystander's comment between the
            // two verifications would otherwise refuse a valid event.
            let same = |key: &str, now: Option<&str>| before[key].as_str() == now;
            if !same("authorization_id", Some(&packet.authorization_id))
                || !same("event_envelope_id", Some(&envelope.id))
                || !same("expected_tag_object", authority.expected_tag_object)
                || !same("record_disposition", Some(authority.record_disposition))
            {
                return Err(steps.reject(
                    "pre_event_agreement",
                    "the pre-event receipt and this verification disagree".to_string(),
                ));
            }
            steps.pass(
                "pre_event_agreement",
                "identities equal the pre-event receipt",
            );
        }
    }
    Ok(outcome)
}

fn tag_event(
    facts: &EventFacts,
    payload: &Json,
    packet: &Packet,
    envelope: &Envelope,
    authority: &Authority<'_>,
    steps: &mut Steps,
) -> Result<(), Outcome> {
    let (Some(full_ref), Some(expected)) =
        (packet.event_ref.as_deref(), authority.expected_tag_object)
    else {
        return Err(steps.reject("event_ref", "the packet names no tag".to_string()));
    };
    // A tag creation only: not a branch, not a deletion, not a forced move.
    let created = payload["created"] == true && payload["deleted"] == false;
    if payload["ref"].as_str() != Some(full_ref) || !created || payload["forced"] != false {
        return Err(steps.reject(
            "event_ref",
            "the event is not an unforced creation of the authorized tag ref".to_string(),
        ));
    }
    steps.pass("event_ref", "unforced creation of the authorized tag ref");

    let tag = match &facts.tag {
        TagRead::Annotated(tag) => tag,
        TagRead::Lightweight(kind) => {
            return Err(steps.reject(
                "tag_object",
                format!("the ref points at a {kind}; a lightweight tag carries no authority"),
            ));
        }
        TagRead::Missing => return Err(steps.unavailable("tag_object", "the tag is missing")),
        TagRead::Unavailable(detail) => return Err(steps.unavailable("tag_object", detail)),
    };
    if tag.oid != expected || payload["after"].as_str() != Some(expected) {
        return Err(steps.reject(
            "tag_object",
            "the tag object is not the one this authorization derives".to_string(),
        ));
    }
    steps.pass("tag_object", "tag object id equals the derived object id");
    if tag.message != envelope.annotation() {
        return Err(steps.reject(
            "annotation",
            "the annotation is not the exact envelope of the authorized packet".to_string(),
        ));
    }
    steps.pass("annotation", "annotation bytes equal the envelope");
    let expected_tagger = format!("{TAGGER} {} +0000", packet.not_before);
    if tag.tagger != expected_tagger
        || Some(tag.tag.as_str()) != full_ref.strip_prefix("refs/tags/")
    {
        return Err(steps.reject(
            "tagger",
            "the tag name or tagger line is not the derived one".to_string(),
        ));
    }
    steps.pass("tagger", "tag name and tagger line are the derived ones");
    match &facts.peeled_tree {
        Err(error) => return Err(steps.unavailable("target", error)),
        Ok(tree)
            if tag.kind != "commit"
                || tag.object != packet.source_commit
                || tree.as_deref() != Some(packet.source_tree.as_str()) =>
        {
            return Err(steps.reject(
                "target",
                "the tag does not peel to the authorized commit and tree".to_string(),
            ));
        }
        Ok(_) => steps.pass("target", "tag peels to the authorized commit and tree"),
    }
    Ok(())
}

#[cfg(test)]
mod tests;
