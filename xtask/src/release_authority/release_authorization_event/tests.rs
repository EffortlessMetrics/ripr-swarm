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
