//! The GitHub channel leg of the source release controller (ripr#1646 →
//! ripr#1644). It runs inside the admitted environment job after
//! `record-publication-start`, and hands the live GitHub transaction only
//! what this invocation itself verified: the admitted event with this run's
//! durable start, the packet-derived authorization, the captured retained
//! bytes and a revalidation that re-reads all of them before every write.

use serde_json::{Value, json};

use super::route::PublicationRoute;
use super::{Git, VerifiedWorkflowEvent, with_receipt_id};
use crate::release_authority::publication_inputs::{ProvenanceDisposition, VerifiedShipInputs};
use crate::release_authority::release_authorization_packet::{
    Channel, Packet, Profile, SubjectClass, TransactionKind,
};
use crate::release_github_transaction::{
    AuthorizedSubject, CapturedRetained, ProvenancePolicy, VerifiedAuthorization,
    model::GitHubReleaseTransactionRequest, publish_admitted,
};

pub(super) const RECEIPT: &str = "github-publication-receipt.json";
const SCHEMA: &str = "ripr.release.github_publication.receipt.v1";

/// Project the authenticated packet onto the GitHub transaction's
/// authorization. The decision core then compares it with the request.
pub(super) fn authorization_for(
    packet: &Packet,
    expected_tag_object: Option<&str>,
) -> Result<VerifiedAuthorization, String> {
    if packet.transaction_kind != TransactionKind::Github {
        return Err("the admitted packet is not a GitHub transaction".into());
    }
    let profile = match packet.profile {
        Profile::PublicRc | Profile::StableCore => packet.profile.as_str(),
        _ => return Err("this profile has no GitHub publication leg".into()),
    };
    let subjects = packet
        .subjects
        .iter()
        .map(|subject| {
            if subject.class == SubjectClass::Crate {
                return Err("a crate subject cannot be a GitHub asset".to_string());
            }
            Ok(AuthorizedSubject {
                name: subject.name.clone(),
                class: subject.class.as_str().to_string(),
                digest: subject.sha256.clone(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(VerifiedAuthorization {
        authorization_id: packet.authorization_id.clone(),
        profile: profile.to_string(),
        transaction_kind: packet.transaction_kind.as_str().to_string(),
        transaction_request_id: packet.transaction_request_id.clone(),
        source_commit: packet.source_commit.clone(),
        event_ref: packet
            .event_ref
            .clone()
            .ok_or("the admitted packet names no tag event")?,
        expected_tag_object: expected_tag_object
            .ok_or("no reserved tag object was derived for the admitted packet")?
            .to_string(),
        allowed_operations: packet
            .allowed
            .iter()
            .map(|operation| operation.as_str().to_string())
            .collect(),
        subjects,
    })
}

fn provenance_policy(ship: &VerifiedShipInputs) -> ProvenancePolicy {
    match ship.provenance_disposition() {
        ProvenanceDisposition::Required => ProvenancePolicy::Required,
        ProvenanceDisposition::NotClaimedBySelectedPolicy { .. } => {
            ProvenancePolicy::NotClaimedBySelectedPolicy
        }
    }
}

/// Every precondition the environment job must meet before the publication
/// credential is used: a GitHub route, the reviewed environment, and this
/// run's own durable execution start.
pub(super) fn check_job(
    admitted: &VerifiedWorkflowEvent,
    route: PublicationRoute,
    environment: Option<&str>,
) -> Result<(), String> {
    if !matches!(
        route.channel(),
        Channel::GithubPrerelease | Channel::GithubRelease
    ) {
        return Err("the admitted route is not a GitHub publication".into());
    }
    route.check_environment(
        environment.ok_or("the publication job did not name its environment")?,
    )?;
    let start = admitted
        .start
        .as_ref()
        .ok_or("no durable execution start for this run; run record-publication-start first")?;
    start.record.check_journal_body(&start.comment.body)?;
    if start.comment.id == 0 {
        return Err("the durable start has no positive comment identity".into());
    }
    Ok(())
}

pub(super) fn publish(
    admitted: &mut VerifiedWorkflowEvent,
    route: PublicationRoute,
    ship: &VerifiedShipInputs,
    retained: &CapturedRetained<'_>,
    request_bytes: &[u8],
    git: &Git,
) -> Result<(Value, bool), String> {
    let environment = std::env::var("RIPR_RELEASE_ENVIRONMENT").ok();
    check_job(admitted, route, environment.as_deref())?;
    let token = std::env::var(route.credential())
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or("the publication job did not supply its publication credential")?;
    let request: GitHubReleaseTransactionRequest = serde_json::from_slice(request_bytes)
        .map_err(|_error| "the authenticated GitHub request cannot be decoded")?;
    let authorization = authorization_for(
        admitted.packet()?,
        admitted.durable.expected_tag_object.as_deref(),
    )?;
    let provenance = provenance_policy(ship);
    let mut revalidate = || -> Result<(), String> {
        admitted.revalidate()?;
        ship.revalidate(admitted, git)?;
        check_job(admitted, route, environment.as_deref())
    };
    let receipt = publish_admitted(
        &request,
        &authorization,
        retained,
        provenance,
        &token,
        &mut revalidate,
    )?;
    let complete = receipt.outcome == crate::release_github_transaction::Outcome::Complete;
    let start = admitted
        .start
        .as_ref()
        .ok_or("execution start is unavailable")?;
    let transaction =
        serde_json::to_value(&receipt).map_err(|error| format!("render receipt: {error}"))?;
    let value = with_receipt_id(json!({
        "schema": SCHEMA,
        "repository_id": admitted.runner.repository_id,
        "repository": admitted.runner.repository,
        "authorization_id": authorization.authorization_id,
        "transaction_request_id": authorization.transaction_request_id,
        "run_id": admitted.runner.run_id,
        "run_attempt": admitted.runner.run_attempt,
        "execution_start": {
            "comment_id": start.comment.id,
            "consumption_id": start.record.consumption_id,
        },
        "channel": route.channel().as_str(),
        "environment": route.environment(),
        "signed_provenance": match provenance {
            ProvenancePolicy::Required => "required",
            ProvenancePolicy::NotClaimedBySelectedPolicy => "not_claimed_by_selected_policy",
        },
        "transaction": transaction,
        "outcome": if complete { "complete" } else { "not_complete" },
        "publication_attempted": !receipt.performed.is_empty(),
    }));
    Ok((value, complete))
}

#[cfg(test)]
#[path = "github_publish_tests.rs"]
mod tests;
