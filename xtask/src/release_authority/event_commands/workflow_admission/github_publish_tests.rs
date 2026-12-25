use super::*;
use crate::blind_journey::sha256_hex;
use crate::release_authority::release_authorization_packet::tests::{Kind, draft, parsed};
use crate::release_github_transaction::model::{
    ExpectedSubject, Mode, Provenance, REQUEST_SCHEMA, WithheldChannels, subject_inventory_sha256,
};
use serde_json::json;

const TAG_OBJECT: &str = "3333333333333333333333333333333333333333";

/// A GitHub request for the fixture packet's own subjects and source.
fn request_for(kind: Kind) -> Result<GitHubReleaseTransactionRequest, String> {
    let fixture = parsed(&draft(kind))?;
    let subjects = fixture
        .subjects
        .iter()
        .map(|subject| ExpectedSubject {
            name: subject.name.clone(),
            kind: subject.class.as_str().to_string(),
            size: 1,
            sha256: subject
                .sha256
                .strip_prefix("sha256:")
                .unwrap_or_default()
                .to_string(),
        })
        .collect::<Vec<_>>();
    let stable = kind == Kind::StableGithub;
    Ok(GitHubReleaseTransactionRequest {
        schema: REQUEST_SCHEMA.to_string(),
        repository: fixture.repository_name.clone(),
        mode: if stable { Mode::Stable } else { Mode::PublicRc },
        product_version: "0.11.0".to_string(),
        candidate_sha: fixture.source_commit.clone(),
        candidate_tree: fixture.source_tree.clone(),
        tag: fixture
            .event_ref
            .as_deref()
            .and_then(|full| full.strip_prefix("refs/tags/"))
            .ok_or("fixture packet has no tag event")?
            .to_string(),
        title: "fixture".to_string(),
        body_sha256: sha256_hex(b"notes"),
        prerelease: !stable,
        ship_packet_sha256: "d".repeat(64),
        stable_decision_sha256: stable.then(|| "e".repeat(64)),
        subject_inventory_sha256: subject_inventory_sha256(&subjects)?,
        subjects,
        provenance: Provenance {
            signer_workflow: format!("{}/.github/workflows/release.yml", fixture.repository_name),
            source_ref: "refs/heads/main".to_string(),
        },
        withheld_channels: WithheldChannels::default(),
    })
}

/// The packet of `kind` naming exactly `request`.
fn packet_naming(kind: Kind, request: &GitHubReleaseTransactionRequest) -> Result<Packet, String> {
    let mut value = draft(kind);
    value["transaction"]["request_id"] = json!(request.request_id()?);
    parsed(&value)
}

#[test]
fn the_admitted_packet_names_exactly_its_github_request() -> Result<(), String> {
    for kind in [Kind::PublicRc, Kind::StableGithub] {
        let request = request_for(kind)?;
        assert!(
            request.violations().is_empty(),
            "{:?}",
            request.violations()
        );
        let packet = packet_naming(kind, &request)?;
        let authorization = authorization_for(&packet, Some(TAG_OBJECT))?;
        assert_eq!(authorization.authorization_id, packet.authorization_id);
        assert_eq!(authorization.expected_tag_object, TAG_OBJECT);
        // The decision core accepts the projection for this request and
        // refuses it for a request the packet does not name.
        let empty = crate::release_github_transaction::empty_inventory_for(&request);
        let accepted = crate::release_github_transaction::authorization_mismatch(
            &request,
            &authorization,
            &empty,
        );
        assert!(!accepted, "{kind:?}: the projection must name its request");
        let mut other = request.clone();
        other.title = "another".to_string();
        assert!(crate::release_github_transaction::authorization_mismatch(
            &other,
            &authorization,
            &empty
        ));
    }
    Ok(())
}

fn refused(result: Result<VerifiedAuthorization, String>, case: &str) -> Result<(), String> {
    match result {
        Err(_) => Ok(()),
        Ok(_) => Err(format!("{case} must not project to a GitHub authorization")),
    }
}

#[test]
fn only_a_tag_backed_github_packet_projects() -> Result<(), String> {
    let crates = parsed(&draft(Kind::StableCrates))?;
    refused(
        authorization_for(&crates, Some(TAG_OBJECT)),
        "a crates.io packet",
    )?;
    let request = request_for(Kind::PublicRc)?;
    let packet = packet_naming(Kind::PublicRc, &request)?;
    refused(authorization_for(&packet, None), "no reserved tag object")?;
    let mut with_crate = packet.clone();
    if let Some(subject) = with_crate.subjects.first_mut() {
        subject.class = SubjectClass::Crate;
    }
    refused(
        authorization_for(&with_crate, Some(TAG_OBJECT)),
        "a crate subject",
    )?;
    Ok(())
}
