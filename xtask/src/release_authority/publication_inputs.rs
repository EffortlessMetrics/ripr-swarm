//! Read-only join of authenticated ship bytes and one exact transaction.
//!
//! The outer ship producer still owns its complete release verdict. This
//! reader owns only the closed publication-input projection and never turns a
//! JSON receipt, an offline authorization DTO or an operation denial into a
//! live permission. Capturing the named artifact bytes is a separate owner.

use std::io::Read;
use std::path::Path;

use serde_json::{Value as Json, json};

use super::event_commands::VerifiedWorkflowEvent;
use super::release_authorization_event::with_receipt_id;
use super::release_authorization_packet::{EvidenceKind, Packet};
use super::release_authorization_tag::Git;
use super::sha256_hex;
use crate::exact_schema_json::Value;
use crate::release_github_transaction::model::{is_hex, is_stable_version};

mod catalog;
mod model;
mod request;

pub(crate) use model::{
    AcceptedScope, CatalogChannel, ProvenanceDisposition, RetainedMember, RetainedRole,
    RetainedSource,
};
use model::{Catalog, Projection, SelectedPolicy};

const MAX_INPUT: usize = 1024 * 1024;
const NONCLAIM: &str = "no_signed_source_provenance_attestation";

/// Immutable metadata approved by one current live authorization. There is
/// no Deserialize, Clone or caller-supplied authority constructor. In
/// particular this is not a proof that an artifact exists or a write permit.
pub(crate) struct VerifiedShipInputs {
    packet: Packet,
    inputs: Inputs,
}

struct Inputs {
    projection: Projection,
    catalog: Catalog,
    request_id: String,
    ship_sha256: String,
}

impl VerifiedShipInputs {
    pub(super) fn observe(
        admitted: &VerifiedWorkflowEvent,
        ship: &[u8],
        catalog: &[u8],
        request: &[u8],
        git: &Git,
    ) -> Result<Self, String> {
        let packet = admitted.packet()?;
        let inputs = bind_inputs(packet, ship, catalog, request, |scope| {
            read_scope_git(git, scope)
        })?;
        Ok(Self {
            packet: packet.clone(),
            inputs,
        })
    }

    /// The caller first revalidates the actual workflow. Rebinding these
    /// immutable inputs to a different current packet or missing scope bytes
    /// is refused even when a request happens to name the same public files.
    pub(super) fn revalidate(
        &self,
        admitted: &VerifiedWorkflowEvent,
        git: &Git,
    ) -> Result<(), String> {
        let packet = admitted.packet()?;
        if packet != &self.packet {
            return Err("ship inputs belong to a different live authorization".into());
        }
        self.check_request_id(&packet.transaction_request_id)?;
        check_policy(&self.inputs.projection, |scope| read_scope_git(git, scope))
    }

    pub(crate) fn check_request_id(&self, request_id: &str) -> Result<(), String> {
        if request_id != self.inputs.request_id {
            return Err("transaction request differs from the authenticated ship inputs".into());
        }
        Ok(())
    }

    pub(crate) fn retained_members(&self) -> &[RetainedMember] {
        &self.inputs.catalog.members
    }

    pub(crate) fn ship_packet_sha256(&self) -> &str {
        &self.inputs.ship_sha256
    }

    pub(crate) fn retained_catalog_sha256(&self) -> &str {
        &self.inputs.projection.retained_catalog_sha256
    }

    pub(crate) fn provenance_disposition(&self) -> ProvenanceDisposition<'_> {
        match &self.inputs.projection.signed_provenance {
            SelectedPolicy::Required {} => ProvenanceDisposition::Required,
            SelectedPolicy::NotApplicableWithReason {
                reason,
                nonclaim,
                accepted_scope,
            } => ProvenanceDisposition::NotClaimedBySelectedPolicy {
                reason,
                nonclaim,
                accepted_scope,
            },
        }
    }

    pub(super) fn receipt(&self) -> Json {
        let provenance = match self.provenance_disposition() {
            ProvenanceDisposition::Required => json!({
                "disposition": "required", "subject_verification": "not_established",
            }),
            ProvenanceDisposition::NotClaimedBySelectedPolicy {
                reason,
                nonclaim,
                accepted_scope,
            } => json!({
                "disposition": "not_claimed_by_selected_policy",
                "reason": reason, "nonclaim": nonclaim, "accepted_scope": accepted_scope,
            }),
        };
        with_receipt_id(json!({
            "schema": "ripr.release.publication_inputs.receipt.v1",
            "authorization_id": self.packet.authorization_id,
            "transaction_request_id": self.inputs.request_id,
            "transaction_kind": self.packet.transaction_kind.as_str(),
            "ship_packet_sha256": self.ship_packet_sha256(),
            "retained_catalog_sha256": self.retained_catalog_sha256(),
            "repository": {
                "id": self.packet.repository_id, "name": self.packet.repository_name,
            },
            "source": {
                "commit": self.packet.source_commit, "tree": self.packet.source_tree,
            },
            "product_version": self.inputs.projection.product_version,
            "retained_members": self.retained_members(),
            "signed_provenance": provenance,
            "artifact_byte_custody": "not_observed",
            "artifact_creation_attempt": "not_established",
            "full_ship_readiness": "not_evaluated_by_this_reader",
            "live_write_authority": false,
            "external_mutation_attempts": false,
            "credential_requests": false,
            "outcome": "admitted",
        }))
    }
}

fn read_scope_git(git: &Git, scope: &AcceptedScope) -> Result<Option<Vec<u8>>, String> {
    if git.tree_of(scope.commit())?.is_none() {
        return Err("accepted scope locator is not a Git commit".into());
    }
    git.file_at(scope.commit(), scope.path())
}

/// Capture bounded input bytes once. Paths select data whose digest must
/// match live authority; they never select a later upload or credential.
pub(super) fn read_input(path: &str) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(Path::new(path))
        .map_err(|error| format!("open publication input {path}: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("stat publication input {path}: {error}"))?;
    if !metadata.is_file() || metadata.len() > MAX_INPUT as u64 {
        return Err("publication input must be a regular file of at most 1 MiB".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_INPUT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("read publication input {path}: {error}"))?;
    check_size(&bytes)?;
    Ok(bytes)
}

fn check_size(bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > MAX_INPUT {
        return Err("publication input must contain 1 byte through 1 MiB".into());
    }
    Ok(())
}

/// Preserve exact JSON number/escape/object spelling before typed decoding.
/// Whole-document canonical equality also refuses duplicate keys rather than
/// accepting the last duplicate after a normalizing parse.
fn canonical(bytes: &[u8]) -> Result<Value, String> {
    check_size(bytes)?;
    let value = crate::exact_schema_json::parse(bytes)?;
    if value.to_string().as_bytes() != bytes {
        return Err("publication input is not exact canonical JSON".into());
    }
    Ok(value)
}

fn bind_inputs(
    packet: &Packet,
    ship: &[u8],
    catalog_bytes: &[u8],
    request_bytes: &[u8],
    read_scope: impl FnOnce(&AcceptedScope) -> Result<Option<Vec<u8>>, String>,
) -> Result<Inputs, String> {
    let ship_sha256 = sha256_hex(ship);
    if packet
        .evidence
        .get(&EvidenceKind::ShipPacket)
        .and_then(Option::as_deref)
        != Some(format!("sha256:{ship_sha256}").as_str())
    {
        return Err("ship bytes do not match the live Packet ShipPacket digest".into());
    }
    let outer = canonical(ship)?;
    if outer.get("schema").and_then(Value::as_str) != Some("ripr.release.ship_packet.v1") {
        return Err("unsupported outer ship schema".into());
    }
    let projection: Projection = serde_json::from_str(
        &outer
            .get("publication_inputs")
            .ok_or("missing publication_inputs")?
            .to_string(),
    )
    .map_err(|error| format!("publication_inputs: {error}"))?;
    if projection.schema != "ripr.release.publication_inputs.v1"
        || projection.decision != "ship"
        || projection.repository.id != packet.repository_id
        || projection.repository.name != packet.repository_name
        || projection.source.commit != packet.source_commit
        || projection.source.tree != packet.source_tree
        || !is_stable_version(&projection.product_version)
    {
        return Err("ship projection schema, decision or source identity is not admitted".into());
    }
    if !is_hex(&projection.retained_catalog_sha256, 64)
        || projection.retained_catalog_sha256 != sha256_hex(catalog_bytes)
    {
        return Err("retained catalog bytes differ from the authenticated ship digest".into());
    }
    let catalog_value = canonical(catalog_bytes)?;
    let catalog: Catalog = serde_json::from_str(&catalog_value.to_string())
        .map_err(|error| format!("retained catalog: {error}"))?;
    catalog::validate(&catalog, &projection)?;
    check_size(request_bytes)?;
    let request_id = request::bind(packet, &projection, &ship_sha256, request_bytes)?;
    check_policy(&projection, read_scope)?;
    Ok(Inputs {
        projection,
        catalog,
        request_id,
        ship_sha256,
    })
}

fn check_policy(
    projection: &Projection,
    read_scope: impl FnOnce(&AcceptedScope) -> Result<Option<Vec<u8>>, String>,
) -> Result<(), String> {
    match &projection.signed_provenance {
        SelectedPolicy::Required {} => Ok(()),
        SelectedPolicy::NotApplicableWithReason {
            reason,
            nonclaim,
            accepted_scope,
        } => {
            let scope = accepted_scope;
            if reason.trim().is_empty()
                || reason.len() > 1024
                || nonclaim != NONCLAIM
                || scope.kind() != "git_blob"
                || scope.repository() != projection.repository.name
                || !is_hex(scope.commit(), 40)
                || !is_hex(scope.sha256(), 64)
                || !catalog::safe_path(scope.path())
                || scope.section().trim().is_empty()
                || scope.section().len() > 512
            {
                return Err("selected nonclaim lacks an exact supported scope binding".into());
            }
            let bytes = read_scope(scope)?.ok_or("accepted scope Git bytes are unavailable")?;
            if bytes.is_empty() || bytes.len() > MAX_INPUT || sha256_hex(&bytes) != scope.sha256() {
                return Err("accepted scope bytes differ from the selected content digest".into());
            }
            Ok(())
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
