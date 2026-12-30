use super::*;
use crate::release_github_transaction::model::{
    ExpectedSubject, Mode, Provenance, REQUEST_SCHEMA, WithheldChannels, subject_inventory_sha256,
};

pub(in crate::release_github_transaction) const REPOSITORY: &str = "EffortlessMetrics/ripr";
pub(in crate::release_github_transaction) const TAG: &str = "v0.11.0-rc.1";
pub(in crate::release_github_transaction) const CANDIDATE: &str =
    "1111111111111111111111111111111111111111";
pub(in crate::release_github_transaction) const BODY: &[u8] = b"A bounded fixture release.\n";
pub(in crate::release_github_transaction) const VSIX: &[u8] = b"fixture vsix\0\xff\x00";
pub(in crate::release_github_transaction) const MANIFEST: &[u8] =
    b"{\"version\":\"0.11.0\",\"assets\":{}}\n";

pub(in crate::release_github_transaction) fn named_bytes() -> Vec<NamedBytes> {
    vec![
        NamedBytes {
            name: "a.vsix".to_string(),
            bytes: VSIX.to_vec(),
        },
        NamedBytes {
            name: "b.json".to_string(),
            bytes: MANIFEST.to_vec(),
        },
    ]
}

pub(in crate::release_github_transaction) fn request()
-> Result<GitHubReleaseTransactionRequest, String> {
    let subjects = named_bytes()
        .into_iter()
        .map(|subject| ExpectedSubject {
            kind: if subject.name.ends_with(".vsix") {
                "vsix"
            } else {
                "server_manifest"
            }
            .to_string(),
            name: subject.name,
            size: subject.bytes.len() as u64,
            sha256: sha256_hex(&subject.bytes),
        })
        .collect::<Vec<_>>();
    Ok(GitHubReleaseTransactionRequest {
        schema: REQUEST_SCHEMA.to_string(),
        repository: REPOSITORY.to_string(),
        mode: Mode::PublicRc,
        product_version: "0.11.0".to_string(),
        candidate_sha: CANDIDATE.to_string(),
        candidate_tree: "2".repeat(40),
        tag: TAG.to_string(),
        title: "fixture RC".to_string(),
        body_sha256: sha256_hex(BODY),
        prerelease: true,
        ship_packet_sha256: "d".repeat(64),
        stable_decision_sha256: None,
        subject_inventory_sha256: subject_inventory_sha256(&subjects)?,
        subjects,
        provenance: Provenance {
            signer_workflow: format!("{REPOSITORY}/.github/workflows/release.yml"),
            source_ref: "refs/heads/main".to_string(),
        },
        withheld_channels: WithheldChannels::default(),
    })
}

#[test]
fn byte_capture_is_exact_closed_and_request_bound() -> Result<(), String> {
    let request = request()?;
    let captured = CapturedGithubBytes::capture(&request, BODY.to_vec(), named_bytes())?;
    assert_eq!(captured.body().as_bytes(), BODY);
    assert_eq!(captured.subject("a.vsix")?, VSIX);
    let mut rebound = request.clone();
    rebound.candidate_tree = "4".repeat(40);
    assert!(captured.require_request(&rebound).is_err());
    assert!(CapturedGithubBytes::capture(&request, b"other body".to_vec(), named_bytes()).is_err());
    for control in 0..5 {
        let mut supplied = named_bytes();
        match control {
            0 => {
                supplied[0].bytes[0] ^= 1;
            }
            1 => {
                supplied[0].name = "A.vsix".to_string();
            }
            2 => {
                supplied[1].name = "a.vsix".to_string();
                supplied[1].bytes = VSIX.to_vec();
            }
            3 => {
                supplied.pop();
            }
            _ => {
                supplied.push(NamedBytes {
                    name: "extra".to_string(),
                    bytes: vec![0],
                });
            }
        }
        assert!(
            CapturedGithubBytes::capture(&request, BODY.to_vec(), supplied).is_err(),
            "control {control}"
        );
    }
    // The request and raw inventory remain distinct: changing expected size
    // and recomputing its inventory digest does not make the original bytes fit.
    let mut other_size = request.clone();
    other_size.subjects[0].size += 1;
    other_size.subject_inventory_sha256 = subject_inventory_sha256(&other_size.subjects)?;
    assert!(CapturedGithubBytes::capture(&other_size, BODY.to_vec(), named_bytes()).is_err());
    assert_eq!(captured.require_request(&request), Ok(()));
    Ok(())
}
