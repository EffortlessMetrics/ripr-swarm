//! Event envelope derivation (ripr#1652). The expected values are read from
//! the packet and locator directly, not from the envelope's own builder.

use serde_json::Value as Json;
use sha2::{Digest, Sha256};

use super::super::release_authorization_packet::tests::{
    KINDS, Kind, RECORD_ISSUE, REPOSITORY, REPOSITORY_ID, draft, parsed,
};
use super::super::release_authorization_packet::{EventKind, Packet};
use super::super::release_authorization_record::Locator;
use super::*;

fn locator() -> Locator {
    Locator {
        repository_id: REPOSITORY_ID,
        repository_name: REPOSITORY.to_string(),
        issue: RECORD_ISSUE,
        comment_id: 9001,
        body_sha256: "ab".repeat(32),
    }
}

fn view(envelope: &Envelope) -> Result<Json, String> {
    serde_json::from_slice(&envelope.canonical).map_err(|e| e.to_string())
}

// The envelope is one canonical line whose id is the SHA-256 of that line
// without the id field, and it restates the packet and locator exactly.
#[test]
fn release_authorization_event_envelope_restates_packet_and_locator() -> Result<(), String> {
    let mut tag_backed = 0;
    let mut continuations = 0;
    for kind in KINDS {
        let packet = parsed(&draft(kind))?;
        let envelope = Envelope::derive(&packet, &locator())?;
        assert_eq!(envelope, Envelope::derive(&packet, &locator())?, "{kind:?}");
        let seen = view(&envelope)?;

        // The id, recomputed here from the bytes with the id member cut out.
        let text = String::from_utf8(envelope.canonical.clone()).map_err(|e| e.to_string())?;
        let member = format!("\"event_envelope_id\":\"{}\",", envelope.id);
        assert_eq!(text.matches(&member).count(), 1, "{kind:?}: {text}");
        let without_id = text.replacen(&member, "", 1);
        let digest = Sha256::digest(without_id.as_bytes());
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(envelope.id, format!("sha256:{hex}"), "{kind:?}");
        assert_eq!(envelope.annotation(), format!("{text}\n"), "{kind:?}");
        assert!(!text.contains('\n'), "{kind:?}: one line");

        assert_eq!(seen["schema"], ENVELOPE_SCHEMA, "{kind:?}");
        assert_eq!(seen["event"]["kind"], packet.event_kind.as_str());
        assert_eq!(seen["event"]["ref"], Json::from(packet.event_ref.clone()));
        assert_eq!(seen["target"]["commit"], packet.source_commit.as_str());
        assert_eq!(seen["target"]["tree"], packet.source_tree.as_str());
        assert_eq!(seen["profile"], packet.profile.as_str());
        let authorization = &seen["authorization"];
        assert_eq!(authorization["repository"]["id"], REPOSITORY_ID);
        assert_eq!(authorization["repository"]["name"], REPOSITORY);
        assert_eq!(authorization["issue"], RECORD_ISSUE);
        assert_eq!(authorization["comment_id"], 9001);
        assert_eq!(authorization["body_sha256"], "ab".repeat(32));
        assert_eq!(
            authorization["authorization_id"],
            packet.authorization_id.as_str()
        );
        assert_eq!(authorization["sequence"], packet.sequence);
        assert_eq!(authorization["nonce"], packet.nonce.as_str());
        assert_eq!(seen["workflow"]["blob"], packet.workflow_blob.as_str());
        assert_eq!(seen["workflow"]["commit"], packet.workflow_commit.as_str());
        assert_eq!(
            seen["transaction"]["request_id"],
            packet.transaction_request_id.as_str()
        );
        assert_eq!(
            seen["subjects_digest"],
            Json::from(packet.subjects_digest())
        );
        assert_eq!(seen["reservation"]["mode"], "one_use");
        assert_eq!(
            seen["reservation"]["idempotency"],
            packet.idempotency.as_str()
        );
        let executors: Vec<(String, u64)> = seen["executors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| Some((entry["kind"].as_str()?.to_string(), entry["id"].as_u64()?)))
            .collect();
        assert_eq!(executors, packet.executors, "{kind:?}");

        match packet.event_kind {
            EventKind::AnnotatedTagPush => {
                tag_backed += 1;
                assert!(seen["continuation"].is_null(), "{kind:?}");
                assert!(seen["event"]["ref"].is_string(), "{kind:?}");
            }
            EventKind::ExactChannelContinuation => {
                continuations += 1;
                let channels = packet.authorized_channels();
                assert_eq!(channels.len(), 1, "{kind:?}");
                assert_eq!(seen["continuation"]["channel"], channels[0].as_str());
                assert_eq!(
                    seen["continuation"]["environment"],
                    packet.environments[0].name.as_str()
                );
            }
        }
    }
    // Both event kinds were exercised, so neither arm above was vacuous.
    assert!(
        tag_backed >= 2 && continuations >= 2,
        "{tag_backed} {continuations}"
    );
    Ok(())
}

// Every bound fact moves the envelope id, so an observed annotation derived
// from any other packet, record or placement cannot equal the expected one.
#[test]
fn release_authorization_event_envelope_id_moves_with_every_bound_fact() -> Result<(), String> {
    type Change = fn(&mut Packet, &mut Locator);
    let changes: [(&str, Change); 14] = [
        ("target commit", |p, _| p.source_commit = "9".repeat(40)),
        ("target tree", |p, _| p.source_tree = "9".repeat(40)),
        ("authorization id", |p, _| {
            p.authorization_id = format!("sha256:{}", "9".repeat(64));
        }),
        ("sequence", |p, _| p.sequence += 1),
        ("nonce", |p, _| p.nonce = "f".repeat(32)),
        ("workflow blob", |p, _| p.workflow_blob = "9".repeat(40)),
        ("plan digest", |p, _| {
            p.plan_digest = format!("sha256:{}", "9".repeat(64));
        }),
        ("transaction request", |p, _| {
            p.transaction_request_id.push('x');
        }),
        ("subject bytes", |p, _| {
            if let Some(subject) = p.subjects.first_mut() {
                subject.sha256 = format!("sha256:{}", "9".repeat(64));
            }
        }),
        ("executor", |p, _| {
            if let Some(executor) = p.executors.first_mut() {
                executor.1 += 1;
            }
        }),
        ("idempotency", |p, _| p.idempotency.push('x')),
        ("record comment", |_, l| l.comment_id += 1),
        ("record issue", |_, l| l.issue += 1),
        ("record body", |_, l| l.body_sha256 = "cd".repeat(32)),
    ];
    let packet = parsed(&draft(Kind::StableGithub))?;
    assert!(!packet.subjects.is_empty() && !packet.executors.is_empty());
    let base = Envelope::derive(&packet, &locator())?;
    let mut ids = vec![base.id.clone()];
    for (label, change) in changes {
        let (mut packet, mut locator) = (packet.clone(), locator());
        change(&mut packet, &mut locator);
        let moved = Envelope::derive(&packet, &locator)?;
        assert!(!ids.contains(&moved.id), "{label} did not move the id");
        assert_ne!(moved.canonical, base.canonical, "{label}");
        ids.push(moved.id);
    }
    // The event ref is bound too: the same packet for another tag differs.
    let mut other_ref = packet.clone();
    other_ref.event_ref = Some("refs/tags/v0.11.1".to_string());
    assert!(!ids.contains(&Envelope::derive(&other_ref, &locator())?.id));
    Ok(())
}

// A continuation that does not name exactly one channel with its own
// environment has no envelope at all.
#[test]
fn release_authorization_event_continuation_needs_one_channel_and_environment() -> Result<(), String>
{
    let packet = parsed(&draft(Kind::VsMarketplace))?;
    assert_eq!(packet.event_kind, EventKind::ExactChannelContinuation);
    Envelope::derive(&packet, &locator())?;

    let mut none = packet.clone();
    none.environments.clear();
    let mut two = packet.clone();
    two.environments.extend(packet.environments.clone());
    let mut no_channel = packet.clone();
    for authorized in no_channel.channels.values_mut() {
        *authorized = false;
    }
    let mut foreign = packet.clone();
    let other = parsed(&draft(Kind::OpenVsx))?;
    foreign.environments = other.environments;
    for (label, broken) in [
        ("no environment", none),
        ("two environments", two),
        ("no channel", no_channel),
        ("environment of another channel", foreign),
    ] {
        assert!(
            Envelope::derive(&broken, &locator()).is_err(),
            "{label}: an envelope was derived"
        );
    }
    Ok(())
}

// ---- Event verdict (ripr#1652 negative controls) --------------------------

use serde_json::json;

use super::super::release_authorization_consumption::{Consumption, State};
use super::super::release_authorization_packet::tests::{ISSUER_ID, oid};
use super::super::release_authorization_tag::{TagRead, parse_tag_object, tag_object_bytes};

/// One event as the workflow would observe it, plus the re-fetched durable
/// side. `scene` builds the exact admitted case; each row then moves one fact.
#[derive(Clone)]
struct Scene {
    packet: Packet,
    envelope: Envelope,
    expected: Option<String>,
    disposition: &'static str,
    admits: bool,
    state: State,
    pre_event: Option<Json>,
    envelope_refusal: Option<&'static str>,
    facts: EventFacts,
}

fn tag_read(packet: &Packet, envelope: &Envelope, expected: &str) -> Result<TagRead, String> {
    let bytes = tag_object_bytes(packet, envelope)?;
    Ok(TagRead::Annotated(parse_tag_object(expected, &bytes)?))
}

fn scene(kind: Kind) -> Result<Scene, String> {
    let packet = parsed(&draft(kind))?;
    let envelope = Envelope::derive(&packet, &locator())?;
    let tag_backed = packet.event_kind == EventKind::AnnotatedTagPush;
    let expected = tag_backed.then(|| oid('e'));
    let mut payload = json!({
        "repository": {"id": REPOSITORY_ID, "full_name": REPOSITORY},
        "sender": {"id": ISSUER_ID},
    });
    let tag = match &expected {
        Some(expected) => {
            payload["ref"] = json!(packet.event_ref);
            payload["created"] = json!(true);
            payload["deleted"] = json!(false);
            payload["forced"] = json!(false);
            payload["after"] = json!(expected);
            tag_read(&packet, &envelope, expected)?
        }
        None => TagRead::Missing,
    };
    let facts = EventFacts {
        event_name: if tag_backed {
            "push"
        } else {
            "workflow_dispatch"
        }
        .to_string(),
        payload: Ok(payload),
        actor_id: Ok(ISSUER_ID),
        workflow_blob: Ok(Some(packet.workflow_blob.clone())),
        workflow_commit: packet.workflow_commit.clone(),
        policy_pinned: Ok(true),
        tag,
        peeled_tree: Ok(Some(packet.source_tree.clone())),
        request: (!tag_backed).then(|| envelope.annotation().into_bytes()),
    };
    Ok(Scene {
        state: if tag_backed {
            State::ReservedTagExact
        } else {
            State::Unused
        },
        packet,
        envelope,
        expected,
        disposition: "authorized",
        admits: true,
        pre_event: None,
        envelope_refusal: None,
        facts,
    })
}

impl Scene {
    fn verdict(&self) -> EventReceipt {
        let consumption = Consumption {
            state: self.state,
            detail: "as observed".to_string(),
            records: Vec::new(),
            ignored: Vec::new(),
        };
        verify_event(
            &self.facts,
            &Authority {
                packet: self.admits.then_some(&self.packet),
                record_receipt_id: "sha256:record",
                record_disposition: self.disposition,
                record_admits: self.admits,
                envelope: (self.admits && self.envelope_refusal.is_none())
                    .then_some(&self.envelope),
                envelope_refusal: self.envelope_refusal,
                expected_tag_object: self.expected.as_deref(),
                consumption: &consumption,
                pre_event: self.pre_event.as_ref(),
            },
        )
    }

    fn payload(&mut self) -> Result<&mut Json, String> {
        self.facts.payload.as_mut().map_err(|e| e.clone())
    }

    fn tag(
        &mut self,
    ) -> Result<&mut super::super::release_authorization_tag::TagObservation, String> {
        match &mut self.facts.tag {
            TagRead::Annotated(tag) => Ok(tag),
            other => Err(format!("the scene has no annotated tag: {other:?}")),
        }
    }
}

fn state_of_check<'a>(value: &'a Json, id: &str) -> &'a str {
    value["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|check| check["id"] == id)
        .and_then(|check| check["state"].as_str())
        .unwrap_or("absent")
}

/// Nothing a non-admitted receipt says can be read as authority.
fn assert_no_authority(label: &str, value: &Json) {
    let channels = value["channel_authority"].as_object();
    assert!(
        channels.is_some_and(|map| !map.is_empty() && map.values().all(|v| v == false)),
        "{label}: {}",
        value["channel_authority"]
    );
    assert_eq!(value["credential_request_eligible"], false, "{label}");
    assert_eq!(value["external_mutation_attempts"], false, "{label}");
    assert_eq!(value["credential_requests"], false, "{label}");
}

#[test]
fn release_authorization_event_exact_events_are_admitted() -> Result<(), String> {
    for kind in KINDS {
        let scene = scene(kind)?;
        let receipt = scene.verdict();
        assert_eq!(
            receipt.outcome,
            Outcome::Admitted,
            "{kind:?}: {}",
            receipt.value["reasons"]
        );
        assert_eq!(receipt.value["schema"], EVENT_RECEIPT_SCHEMA);
        assert_eq!(receipt.value["outcome"], "admitted");
        assert_eq!(
            receipt.value["authorization_id"],
            scene.packet.authorization_id.as_str()
        );
        assert_eq!(
            receipt.value["event_envelope_id"],
            scene.envelope.id.as_str()
        );
        // Channel authority is exactly the packet's, as typed booleans.
        let authorized: Vec<&str> = scene
            .packet
            .authorized_channels()
            .iter()
            .map(|channel| channel.as_str())
            .collect();
        for (channel, value) in receipt.value["channel_authority"]
            .as_object()
            .ok_or("no channel authority")?
        {
            assert_eq!(
                value,
                &json!(authorized.contains(&channel.as_str())),
                "{kind:?} {channel}"
            );
        }
        // The typed accessor and the rendered booleans are one answer.
        for channel in Channel::ALL {
            assert_eq!(
                receipt.authorizes(*channel),
                authorized.contains(&channel.as_str()),
                "{kind:?} {}",
                channel.as_str()
            );
        }
        assert_eq!(
            receipt.value["credential_request_eligible"],
            !scene.packet.environments.is_empty(),
            "{kind:?}"
        );
        assert_eq!(receipt.value["external_mutation_attempts"], false);
        assert_eq!(receipt.value["credential_requests"], false);
        let checks = receipt.value["checks"].as_array().ok_or("no checks")?;
        assert_eq!(checks.len(), EVENT_CHECKS.len(), "{kind:?}");
        assert!(
            checks
                .iter()
                .all(|check| matches!(check["state"].as_str(), Some("passed" | "not_applicable"))),
            "{kind:?}: {checks:?}"
        );
        // The receipt id is the digest of the receipt without it.
        let mut body = receipt.value.clone();
        let id = body
            .as_object_mut()
            .and_then(|map| map.remove("receipt_id"))
            .ok_or("no receipt id")?;
        assert_eq!(with_receipt_id(body)["receipt_id"], id, "{kind:?}");
    }
    Ok(())
}

type Move = fn(&mut Scene) -> Result<(), String>;

fn refusals(kind: Kind, rows: &[(&str, Move, &str, Outcome)]) -> Result<(), String> {
    for (label, change, check, outcome) in rows {
        let mut scene = scene(kind)?;
        change(&mut scene)?;
        let receipt = scene.verdict();
        let value = &receipt.value;
        assert_eq!(receipt.outcome, *outcome, "{label}: {}", value["reasons"]);
        assert_eq!(value["outcome"], outcome.as_str(), "{label}");
        assert_eq!(
            state_of_check(value, check),
            outcome.as_str(),
            "{label}: {}",
            value["checks"]
        );
        // The refusing check is the only failed one, and nothing after it ran.
        let checks = value["checks"].as_array().ok_or("no checks")?;
        let at = checks
            .iter()
            .position(|entry| entry["id"] == *check)
            .ok_or("unknown check")?;
        assert!(
            checks[at + 1..]
                .iter()
                .all(|entry| entry["state"] == "not_evaluated"),
            "{label}: {checks:?}"
        );
        assert!(
            value["reasons"]
                .as_array()
                .is_some_and(|reasons| reasons.len() == 1),
            "{label}"
        );
        assert_no_authority(label, value);
    }
    Ok(())
}

#[test]
fn release_authorization_event_tag_push_refusals() -> Result<(), String> {
    use Outcome::{Rejected, Unavailable};
    let rows: Vec<(&str, Move, &str, Outcome)> = vec![
        (
            "payload unreadable",
            |s| {
                s.facts.payload = Err("no payload".to_string());
                Ok(())
            },
            "event_payload",
            Unavailable,
        ),
        (
            "payload not an object",
            |s| {
                s.facts.payload = Ok(json!([]));
                Ok(())
            },
            "event_payload",
            Unavailable,
        ),
        (
            "record unavailable",
            |s| {
                (s.admits, s.disposition) = (false, "unavailable");
                Ok(())
            },
            "record_authorized",
            Unavailable,
        ),
        (
            "record revoked",
            |s| {
                (s.admits, s.disposition) = (false, "revoked");
                Ok(())
            },
            "record_authorized",
            Rejected,
        ),
        (
            "record expired",
            |s| {
                (s.admits, s.disposition) = (false, "expired");
                Ok(())
            },
            "record_authorized",
            Rejected,
        ),
        (
            "manual dispatch for a tag packet",
            |s| {
                s.facts.event_name = "workflow_dispatch".to_string();
                Ok(())
            },
            "event_kind",
            Rejected,
        ),
        (
            "release UI event",
            |s| {
                s.facts.event_name = "release".to_string();
                Ok(())
            },
            "event_kind",
            Rejected,
        ),
        (
            "pull request event",
            |s| {
                s.facts.event_name = "pull_request".to_string();
                Ok(())
            },
            "event_kind",
            Rejected,
        ),
        (
            "fork with the same name",
            |s| {
                s.payload()?["repository"]["id"] = json!(REPOSITORY_ID + 1);
                Ok(())
            },
            "repository",
            Rejected,
        ),
        (
            "renamed repository",
            |s| {
                s.payload()?["repository"]["full_name"] = json!("someone/ripr");
                Ok(())
            },
            "repository",
            Rejected,
        ),
        (
            "branch push",
            |s| {
                s.payload()?["ref"] = json!("refs/heads/main");
                Ok(())
            },
            "event_ref",
            Rejected,
        ),
        (
            "another tag",
            |s| {
                s.payload()?["ref"] = json!("refs/tags/v0.11.1");
                Ok(())
            },
            "event_ref",
            Rejected,
        ),
        (
            "tag deletion",
            |s| {
                s.payload()?["deleted"] = json!(true);
                Ok(())
            },
            "event_ref",
            Rejected,
        ),
        (
            "tag move",
            |s| {
                s.payload()?["created"] = json!(false);
                Ok(())
            },
            "event_ref",
            Rejected,
        ),
        (
            "forced push",
            |s| {
                s.payload()?["forced"] = json!(true);
                Ok(())
            },
            "event_ref",
            Rejected,
        ),
        (
            "forced flag missing",
            |s| {
                s.payload()?
                    .as_object_mut()
                    .and_then(|map| map.remove("forced"))
                    .map(|_| ())
                    .ok_or_else(|| "no forced flag".to_string())
            },
            "event_ref",
            Rejected,
        ),
        (
            "lightweight tag",
            |s| {
                s.facts.tag = TagRead::Lightweight("commit".to_string());
                Ok(())
            },
            "tag_object",
            Rejected,
        ),
        (
            "tag missing",
            |s| {
                s.facts.tag = TagRead::Missing;
                Ok(())
            },
            "tag_object",
            Unavailable,
        ),
        (
            "tag unreadable",
            |s| {
                s.facts.tag = TagRead::Unavailable("io".to_string());
                Ok(())
            },
            "tag_object",
            Unavailable,
        ),
        (
            "another tag object",
            |s| {
                s.tag()?.oid = oid('d');
                Ok(())
            },
            "tag_object",
            Rejected,
        ),
        (
            "event names another object",
            |s| {
                s.payload()?["after"] = json!(oid('d'));
                Ok(())
            },
            "tag_object",
            Rejected,
        ),
        (
            "annotation edited",
            |s| {
                s.tag()?.message.push_str("extra\n");
                Ok(())
            },
            "annotation",
            Rejected,
        ),
        (
            "annotation of another packet",
            |s| {
                let mut other = s.packet.clone();
                other.nonce = "f".repeat(32);
                s.tag()?.message = Envelope::derive(&other, &locator())?.annotation();
                Ok(())
            },
            "annotation",
            Rejected,
        ),
        (
            "annotation for another record",
            |s| {
                let mut elsewhere = locator();
                elsewhere.comment_id += 1;
                s.tag()?.message = Envelope::derive(&s.packet.clone(), &elsewhere)?.annotation();
                Ok(())
            },
            "annotation",
            Rejected,
        ),
        (
            "another tagger",
            |s| {
                s.tag()?.tagger = "Someone <s@example.invalid> 1 +0000".to_string();
                Ok(())
            },
            "tagger",
            Rejected,
        ),
        (
            "another tag name inside the object",
            |s| {
                s.tag()?.tag = "v0.11.1".to_string();
                Ok(())
            },
            "tagger",
            Rejected,
        ),
        (
            "tag of a tag",
            |s| {
                s.tag()?.kind = "tag".to_string();
                Ok(())
            },
            "target",
            Rejected,
        ),
        (
            "another commit",
            |s| {
                s.tag()?.object = oid('9');
                Ok(())
            },
            "target",
            Rejected,
        ),
        (
            "another tree",
            |s| {
                s.facts.peeled_tree = Ok(Some(oid('9')));
                Ok(())
            },
            "target",
            Rejected,
        ),
        (
            "commit absent",
            |s| {
                s.facts.peeled_tree = Ok(None);
                Ok(())
            },
            "target",
            Rejected,
        ),
        (
            "tree unreadable",
            |s| {
                s.facts.peeled_tree = Err("io".to_string());
                Ok(())
            },
            "target",
            Unavailable,
        ),
        (
            "actor unreadable",
            |s| {
                s.facts.actor_id = Err("no actor".to_string());
                Ok(())
            },
            "actor",
            Unavailable,
        ),
        (
            "actor is not the sender",
            |s| {
                s.payload()?["sender"]["id"] = json!(ISSUER_ID + 1);
                Ok(())
            },
            "actor",
            Rejected,
        ),
        (
            "actor is not an executor",
            |s| {
                s.facts.actor_id = Ok(ISSUER_ID + 1);
                s.payload()?["sender"]["id"] = json!(ISSUER_ID + 1);
                Ok(())
            },
            "actor",
            Rejected,
        ),
        (
            // Review repair: an App id and an account id are different number
            // spaces, so an `app` entry with the sender's number is no match.
            "actor number is only an app executor",
            |s| {
                s.packet.executors = vec![("app".to_string(), ISSUER_ID)];
                Ok(())
            },
            "actor",
            Rejected,
        ),
        (
            // Review repair: an authorized packet with no envelope is a
            // recorded rejection, not a missing receipt.
            "authorized packet derives no envelope",
            |s| {
                s.envelope_refusal = Some("a continuation carries exactly one channel");
                Ok(())
            },
            "record_authorized",
            Rejected,
        ),
        (
            "workflow bytes moved",
            |s| {
                s.facts.workflow_blob = Ok(Some(oid('9')));
                Ok(())
            },
            "workflow",
            Rejected,
        ),
        (
            "workflow file absent",
            |s| {
                s.facts.workflow_blob = Ok(None);
                Ok(())
            },
            "workflow",
            Rejected,
        ),
        (
            "workflow commit moved",
            |s| {
                s.facts.workflow_commit = oid('9');
                Ok(())
            },
            "workflow",
            Rejected,
        ),
        (
            "workflow unreadable",
            |s| {
                s.facts.workflow_blob = Err("io".to_string());
                Ok(())
            },
            "workflow",
            Unavailable,
        ),
        (
            "policy is not the authorized commit's",
            |s| {
                s.facts.policy_pinned = Ok(false);
                Ok(())
            },
            "workflow",
            Rejected,
        ),
        (
            "policy at the authorized commit unreadable",
            |s| {
                s.facts.policy_pinned = Err("io".to_string());
                Ok(())
            },
            "workflow",
            Unavailable,
        ),
        (
            "consumption unreadable",
            |s| {
                s.state = State::Unavailable;
                Ok(())
            },
            "consumption_state",
            Unavailable,
        ),
        (
            "tag event without its reservation",
            |s| {
                s.state = State::Unused;
                Ok(())
            },
            "consumption_state",
            Rejected,
        ),
        (
            "terminal failure",
            |s| {
                s.state = State::FailedTerminal;
                Ok(())
            },
            "consumption_state",
            Rejected,
        ),
        (
            "cleanup pending",
            |s| {
                s.state = State::CleanupPending;
                Ok(())
            },
            "consumption_state",
            Rejected,
        ),
        (
            "conflicting records",
            |s| {
                s.state = State::Conflict;
                Ok(())
            },
            "consumption_state",
            Rejected,
        ),
        (
            "pre-event receipt for another authorization",
            |s| {
                s.pre_event = Some(json!({
                    "authorization_id": format!("sha256:{}", "9".repeat(64)),
                    "event_envelope_id": s.envelope.id,
                    "expected_tag_object": s.expected,
                    "record_disposition": "authorized",
                }));
                Ok(())
            },
            "pre_event_agreement",
            Rejected,
        ),
        (
            "pre-event receipt for another tag object",
            |s| {
                s.pre_event = Some(json!({
                    "authorization_id": s.packet.authorization_id,
                    "event_envelope_id": s.envelope.id,
                    "expected_tag_object": oid('d'),
                    "record_disposition": "authorized",
                }));
                Ok(())
            },
            "pre_event_agreement",
            Rejected,
        ),
        (
            "empty pre-event receipt",
            |s| {
                s.pre_event = Some(json!({}));
                Ok(())
            },
            "pre_event_agreement",
            Rejected,
        ),
    ];
    refusals(Kind::StableGithub, &rows)
}

#[test]
fn release_authorization_event_continuation_refusals() -> Result<(), String> {
    use Outcome::Rejected;
    let rows: Vec<(&str, Move, &str, Outcome)> = vec![
        (
            "tag push for a continuation packet",
            |s| {
                s.facts.event_name = "push".to_string();
                Ok(())
            },
            "event_kind",
            Rejected,
        ),
        (
            "no request",
            |s| {
                s.facts.request = None;
                Ok(())
            },
            "continuation_request",
            Rejected,
        ),
        (
            "request without the final newline",
            |s| {
                s.facts.request = Some(s.envelope.canonical.clone());
                Ok(())
            },
            "continuation_request",
            Rejected,
        ),
        (
            "request of another channel's packet",
            |s| {
                let other = parsed(&draft(Kind::OpenVsx))?;
                s.facts.request = Some(
                    Envelope::derive(&other, &locator())?
                        .annotation()
                        .into_bytes(),
                );
                Ok(())
            },
            "continuation_request",
            Rejected,
        ),
        (
            "request with a widened channel",
            |s| {
                let text = s
                    .envelope
                    .annotation()
                    .replace("\"channel\":", "\"channel \":");
                s.facts.request = Some(text.into_bytes());
                Ok(())
            },
            "continuation_request",
            Rejected,
        ),
        (
            "continuation already reserved by a tag",
            |s| {
                s.state = State::ReservedTagExact;
                Ok(())
            },
            "consumption_state",
            Rejected,
        ),
    ];
    refusals(Kind::VsMarketplace, &rows)
}

// Existing exact state resumes or verifies; a probe packet is never reused.
#[test]
fn release_authorization_event_existing_state_resumes_or_verifies_only() -> Result<(), String> {
    for (kind, state, expected) in [
        (
            Kind::StableGithub,
            State::ExecutionStarted,
            Outcome::Admitted,
        ),
        (
            Kind::StableGithub,
            State::CompletedExact,
            Outcome::VerifyOnly,
        ),
        (Kind::StableGithub, State::Consumed, Outcome::VerifyOnly),
        (Kind::PublicRc, State::CompletedExact, Outcome::VerifyOnly),
        (
            Kind::VsMarketplace,
            State::ExecutionStarted,
            Outcome::Admitted,
        ),
        // A replayed continuation verifies and grants nothing.
        (Kind::VsMarketplace, State::Consumed, Outcome::VerifyOnly),
        (Kind::Probe, State::ReservedTagExact, Outcome::Admitted),
        (Kind::Probe, State::ExecutionStarted, Outcome::Rejected),
        (Kind::Probe, State::CompletedExact, Outcome::Rejected),
        (Kind::Probe, State::Consumed, Outcome::Rejected),
    ] {
        let mut scene = scene(kind)?;
        scene.state = state;
        let receipt = scene.verdict();
        assert_eq!(receipt.outcome, expected, "{kind:?} {state:?}");
        if expected != Outcome::Admitted {
            // Verify-only grants nothing either: no channel, no credential.
            assert_no_authority(&format!("{kind:?} {state:?}"), &receipt.value);
        }
    }
    // An agreeing pre-event receipt passes; a later bystander comment changes
    // the record receipt id, which is deliberately not compared.
    let mut scene = scene(Kind::StableGithub)?;
    scene.pre_event = Some(json!({
        "record_receipt_id": "sha256:an-earlier-reading",
        "authorization_id": scene.packet.authorization_id,
        "event_envelope_id": scene.envelope.id,
        "expected_tag_object": scene.expected,
        "record_disposition": "authorized",
    }));
    let receipt = scene.verdict();
    assert_eq!(
        receipt.outcome,
        Outcome::Admitted,
        "{}",
        receipt.value["reasons"]
    );
    assert_eq!(
        state_of_check(&receipt.value, "pre_event_agreement"),
        "passed"
    );
    Ok(())
}

// Review repair: a workflow step that gates on `verify-event`'s status must
// not proceed on a replay of a completed authorization.
#[test]
fn release_authorization_event_only_an_admitted_live_event_exits_zero() {
    use super::super::event_commands::exit_status;
    use Outcome::{Admitted, Rejected, Unavailable, VerifyOnly};
    for (outcome, live, verify_only_passes, passes) in [
        (Admitted, true, false, true),
        (VerifyOnly, true, false, false),
        (Admitted, false, false, false),
        (VerifyOnly, false, false, false),
        (Rejected, true, false, false),
        (Unavailable, true, false, false),
        // `prepare-tag`: the exact tag already in place is a success.
        (Admitted, true, true, true),
        (VerifyOnly, true, true, true),
        (VerifyOnly, false, true, false),
        (Rejected, true, true, false),
        (Unavailable, true, true, false),
    ] {
        assert_eq!(
            exit_status(outcome, live, verify_only_passes).is_ok(),
            passes,
            "{outcome:?} live={live} verify_only_passes={verify_only_passes}"
        );
    }
}

// Review repair: the verdict over observations read by the production Git
// readers from a real annotated tag, not over a synthetic `TagRead`.
#[test]
fn release_authorization_event_real_tag_read_is_admitted_and_a_moved_ref_is_not()
-> Result<(), String> {
    use super::super::release_authorization_tag::tests::sandbox;

    let sandbox = sandbox("release-authorization-event-real-tag")?;
    let git = &sandbox.git;
    let mut scene = scene(Kind::PublicRc)?;
    scene.packet = sandbox.packet(Kind::PublicRc)?;
    scene.envelope = Envelope::derive(&scene.packet, &locator())?;
    let full_ref = scene.packet.event_ref.clone().ok_or("not tag-backed")?;
    let bytes = tag_object_bytes(&scene.packet, &scene.envelope)?;
    let expected = git.hash_tag(&bytes, true)?;
    let point = |oid: &str| sandbox.point(&full_ref, oid);
    let observe = |scene: &mut Scene| -> Result<(), String> {
        scene.facts.tag = git.read_tag(&full_ref);
        scene.facts.peeled_tree = match &scene.facts.tag {
            TagRead::Annotated(tag) => git.tree_of(&tag.object),
            _ => Ok(None),
        };
        Ok(())
    };
    scene.expected = Some(expected.clone());
    scene.payload()?["after"] = json!(expected);

    point(&expected)?;
    observe(&mut scene)?;
    match &scene.facts.tag {
        TagRead::Annotated(tag) if tag.oid == expected => {}
        other => return Err(format!("the pushed tag read as {other:?}")),
    }
    let receipt = scene.verdict();
    assert_eq!(
        receipt.outcome,
        Outcome::Admitted,
        "{}",
        receipt.value["reasons"]
    );

    // The same ref holding another annotated tag of the same commit, even
    // when the event payload names that other object.
    let other_bytes = String::from_utf8_lossy(&bytes).replacen("\n\n", "\n\nx", 1);
    let other = git.hash_tag(other_bytes.as_bytes(), true)?;
    assert_ne!(other, expected);
    point(&other)?;
    let mut moved = scene.clone();
    observe(&mut moved)?;
    moved.payload()?["after"] = json!(other);
    let receipt = moved.verdict();
    assert_eq!(receipt.outcome, Outcome::Rejected);
    assert_eq!(state_of_check(&receipt.value, "tag_object"), "rejected");
    assert_no_authority("another annotated tag", &receipt.value);

    // The same ref as a lightweight tag of the authorized commit.
    point(&scene.packet.source_commit)?;
    let mut lightweight = scene.clone();
    observe(&mut lightweight)?;
    let receipt = lightweight.verdict();
    assert_eq!(receipt.outcome, Outcome::Rejected);
    assert_eq!(state_of_check(&receipt.value, "tag_object"), "rejected");
    assert_no_authority("lightweight tag", &receipt.value);
    Ok(())
}
