//! Reuse the two existing request owners; no second request schema or hash.

use super::super::release_authorization_packet::{
    EvidenceKind, Packet, Profile, SubjectClass, TransactionKind,
};
use super::model::Projection;
use crate::release_crates_io_transaction::CratesIoTransactionRequest;
use crate::release_github_transaction::model::{GitHubReleaseTransactionRequest, Mode};

pub(super) fn bind(
    packet: &Packet,
    projection: &Projection,
    ship_sha256: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let (request_id, subjects) = match packet.transaction_kind {
        TransactionKind::Github => {
            let request: GitHubReleaseTransactionRequest = serde_json::from_slice(bytes)
                .map_err(|error| format!("GitHub request: {error}"))?;
            reject_violations(request.violations())?;
            let selected = projection
                .github
                .as_ref()
                .ok_or("ship has no GitHub selection")?;
            let profile = match request.mode {
                Mode::PublicRc => Profile::PublicRc,
                Mode::Stable => Profile::StableCore,
            };
            let event_ref = format!("refs/tags/{}", request.tag);
            if packet.profile != profile
                || packet.transaction_schema != request.schema
                || request.repository != projection.repository.name
                || request.product_version != projection.product_version
                || request.candidate_sha != projection.source.commit
                || request.candidate_tree != projection.source.tree
                || request.ship_packet_sha256 != ship_sha256
                || packet.version != request.tag.strip_prefix('v').unwrap_or_default()
                || packet.event_ref.as_deref() != Some(event_ref.as_str())
                || request.body_sha256 != selected.body_sha256
                || request.subject_inventory_sha256 != selected.subject_inventory_sha256
                || request.subjects != selected.subjects
                || !stable_decision_matches(packet, request.stable_decision_sha256.as_deref())
            {
                return Err(
                    "GitHub request differs from the authenticated ship/packet identities".into(),
                );
            }
            let subjects = request
                .subjects
                .iter()
                .map(|subject| {
                    (
                        subject.name.clone(),
                        subject.kind.clone(),
                        format!("sha256:{}", subject.sha256),
                    )
                })
                .collect::<Vec<_>>();
            (request.request_id()?, subjects)
        }
        TransactionKind::CratesIo => {
            let request: CratesIoTransactionRequest = serde_json::from_slice(bytes)
                .map_err(|error| format!("crates.io request: {error}"))?;
            reject_violations(request.violations())?;
            let selected = projection
                .crates_io
                .as_ref()
                .ok_or("ship has no crates.io selection")?;
            if packet.profile != Profile::StableCore
                || packet.transaction_schema != request.schema
                || packet.version != projection.product_version
                || request.candidate_sha != projection.source.commit
                || request.candidate_tree != projection.source.tree
                || request.ship_packet_sha256 != ship_sha256
                || request.package_set_sha256 != selected.package_set_sha256
                || request.packages != selected.packages
                || !stable_decision_matches(packet, Some(&request.stable_decision_sha256))
            {
                return Err(
                    "crates.io request differs from the authenticated ship/packet identities"
                        .into(),
                );
            }
            let subjects = request
                .packages
                .iter()
                .map(|package| {
                    (
                        format!("{}-{}.crate", package.name, package.version),
                        SubjectClass::Crate.as_str().to_string(),
                        format!("sha256:{}", package.crate_sha256),
                    )
                })
                .collect::<Vec<_>>();
            (request.request_id()?, subjects)
        }
        _ => {
            return Err(
                "this ship-input reader supports only GitHub and crates.io transactions".into(),
            );
        }
    };
    let mut expected = subjects;
    expected.sort();
    let actual = packet
        .subjects
        .iter()
        .map(|subject| {
            (
                subject.name.clone(),
                subject.class.as_str().to_string(),
                subject.sha256.clone(),
            )
        })
        .collect::<Vec<_>>();
    if expected != actual || request_id != packet.transaction_request_id {
        return Err(
            "exact request identity or complete subject inventory differs from the live packet"
                .into(),
        );
    }
    Ok(request_id)
}

fn reject_violations(violations: Vec<String>) -> Result<(), String> {
    if !violations.is_empty() {
        return Err(format!(
            "transaction request rejected: {}",
            violations.join("; ")
        ));
    }
    Ok(())
}

fn stable_decision_matches(packet: &Packet, bare: Option<&str>) -> bool {
    let expected = bare.map(|value| format!("sha256:{value}"));
    packet
        .evidence
        .get(&EvidenceKind::StableDecision)
        .and_then(Option::as_deref)
        == expected.as_deref()
}
