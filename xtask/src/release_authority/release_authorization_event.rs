//! The event envelope (ripr#1652).
//!
//! An envelope is a pure function of one verified packet and the locator of
//! its durable record. Nothing in it is chosen by whoever pushes a tag or
//! dispatches a continuation, so an observed annotation or request is never
//! parsed for authority: it is compared, byte for byte, with the envelope the
//! verifier derives itself from the re-fetched record.

use serde_json::{Value as Json, json};

use super::parse_canonical;
use super::release_authorization_packet::{EventKind, EvidenceKind, Packet, identity_of};
use super::release_authorization_record::Locator;

pub(crate) const ENVELOPE_SCHEMA: &str = "ripr-release-event/v1";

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

#[cfg(test)]
mod tests;
