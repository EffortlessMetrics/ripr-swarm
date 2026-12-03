//! Real sealed workflow/ship construction, with only origin GETs substituted.

use super::*;
use crate::release_authority::publication_inputs::RetainedRole;
use crate::release_authority::release_authorization_packet::tests::{REPOSITORY, REPOSITORY_ID};
use crate::release_github_transaction::{
    RetainedOriginReader, RetainedOriginResponse, capture_retained_inputs_with_reader,
};
use std::collections::BTreeMap;
use std::io::Write;
use zip::{CompressionMethod, System, ZipWriter, write::SimpleFileOptions};

const JSON: &str = "application/vnd.github+json";
const RAW: &str = "application/vnd.github.raw+json";
const BYTES: &str = "application/octet-stream";

struct Origins {
    replies: BTreeMap<(String, String), Vec<u8>>,
    calls: Vec<String>,
}

impl Origins {
    fn bytes(&mut self, path: String, accept: &str, bytes: Vec<u8>) {
        self.replies.insert((path, accept.into()), bytes);
    }

    fn json(&mut self, path: String, value: serde_json::Value) -> Result<(), String> {
        let bytes = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
        self.bytes(path, JSON, bytes);
        Ok(())
    }
}

impl RetainedOriginReader for Origins {
    fn get(&mut self, path: &str, accept: &str) -> Result<RetainedOriginResponse, String> {
        self.calls.push(path.into());
        let bytes = self
            .replies
            .get(&(path.into(), accept.into()))
            .ok_or_else(|| format!("unexpected retained fixture GET {path} ({accept})"))?;
        Ok(RetainedOriginResponse {
            status: 200,
            body: bytes.clone(),
        })
    }
}

fn capture_case() -> Result<(Case, Origins), String> {
    let mut case = case(Kind::StableGithub)?;
    let mut writer = ZipWriter::new_stream(Vec::new());
    for (name, bytes) in [
        ("server.tar.gz", b"abc".as_slice()),
        ("qualification.json", b"retained control".as_slice()),
    ] {
        writer
            .start_file(
                name,
                SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Deflated)
                    .system(System::Unix)
                    .unix_permissions(0o644),
            )
            .map_err(|error| error.to_string())?;
        writer.write_all(bytes).map_err(|error| error.to_string())?;
    }
    let archive = writer
        .finish()
        .map_err(|error| error.to_string())?
        .into_inner();
    let archive_sha = sha256_hex(&archive);
    for member in case.catalog["members"]
        .as_array_mut()
        .ok_or("fixture catalog members")?
        .iter_mut()
        .filter(|member| member["source"]["kind"] == "github_actions_artifact")
    {
        member["source"]["artifact_sha256"] = json!(archive_sha);
    }
    // Use the single actual canonical request/ship/catalog binding owner.
    case.refresh()?;
    let mut api = Origins {
        replies: BTreeMap::new(),
        calls: Vec::new(),
    };
    let repo = format!("repos/{REPOSITORY}");
    api.json(
        repo.clone(),
        json!({"id": REPOSITORY_ID, "full_name": REPOSITORY}),
    )?;
    api.json(
        format!("{repo}/git/commits/{}", oid('3')),
        json!({"sha": oid('3'), "tree": {"sha": oid('4')}}),
    )?;
    api.json(
        format!("{repo}/git/trees/{}", oid('4')),
        json!({"sha": oid('4'), "truncated": false, "tree": [
            {"path": "release", "mode": "040000", "type": "tree", "sha": oid('5')}
        ]}),
    )?;
    api.json(
        format!("{repo}/git/trees/{}", oid('5')),
        json!({"sha": oid('5'), "truncated": false, "tree": [
            {"path": "body.md", "mode": "100644", "type": "blob", "sha": oid('6')}
        ]}),
    )?;
    api.bytes(
        format!("{repo}/git/blobs/{}", oid('6')),
        RAW,
        b"release text".to_vec(),
    );
    api.json(
        format!("{repo}/actions/runs/202"),
        json!({
            "id": 202, "repository": {"id": REPOSITORY_ID, "full_name": REPOSITORY},
            "head_sha": oid('8'), "run_attempt": 9,
            "status": "completed", "conclusion": "failure"
        }),
    )?;
    api.json(
        format!("{repo}/actions/artifacts/303"),
        json!({"id": 303, "expired": false, "digest": format!("sha256:{archive_sha}"),
            "workflow_run": {"id": 202, "repository_id": REPOSITORY_ID, "head_sha": oid('8')}}),
    )?;
    api.bytes(format!("{repo}/actions/artifacts/303/zip"), BYTES, archive);
    Ok((case, api))
}

#[test]
fn sealed_ship_inputs_capture_members_without_publication_claims() -> Result<(), String> {
    let (case, mut api) = capture_case()?;
    let (inputs, observed) = observations(&case, true)?;
    let mut admitted = construct(inputs, observed)?;
    let request_id = admitted.packet()?.transaction_request_id.clone();
    let (ship, catalog, request) = case.wire()?;
    let git = Git::new(Path::new("."));
    let selected = VerifiedShipInputs::observe(&admitted, &ship, &catalog, &request, &git)?;
    let captured = capture_retained_inputs_with_reader(&selected, &mut api)?;
    let members = captured.members().collect::<Vec<_>>();
    assert_eq!(members.len(), 3);
    assert_eq!(members[0].1, b"release text");
    assert_eq!(members[1].1, b"abc");
    assert_eq!(members[2].0.role(), RetainedRole::RetainedControl);
    assert_eq!(members[2].1, b"retained control");
    let payload = crate::release_github_transaction::inspect_retained_github_payload(
        &selected, &captured, &request,
    )?;
    assert_eq!(payload["schema"], "ripr.release.github_payload_custody.v1");
    assert_eq!(payload["transaction_request_id"], request_id);
    assert_eq!(payload["body"]["sha256"], sha256_hex(b"release text"));
    assert_eq!(payload["subjects"].as_array().map(Vec::len), Some(1));
    assert_eq!(payload["subjects"][0]["name"], "server.tar.gz");
    assert_eq!(payload["subjects"][0]["size"], 3);
    assert_eq!(payload["subjects"][0]["sha256"], sha256_hex(b"abc"));
    assert_eq!(payload["live_write_authority"], false);
    assert_eq!(payload["qualification"], "not_evaluated");
    let mut rebound = case.request.clone();
    rebound["candidate_tree"] = json!(oid('f'));
    let rebound = serde_json::to_vec(&rebound).map_err(|error| error.to_string())?;
    let Err(_error) = crate::release_github_transaction::inspect_retained_github_payload(
        &selected, &captured, &rebound,
    ) else {
        return Err("expected rebound request refusal".into());
    };
    assert_eq!(
        crate::release_github_transaction::inspect_retained_github_payload(
            &selected, &captured, &request
        )?,
        payload
    );
    assert_eq!(
        api.calls
            .iter()
            .filter(|path| path.ends_with("/zip"))
            .count(),
        1
    );
    assert!(api.calls.iter().all(|path| !path.contains("/attempts/")));
    let error = captured
        .require_request("other request")
        .err()
        .ok_or("captured bytes were admitted for another request")?;
    assert_eq!(
        error,
        "transaction request differs from the authenticated ship inputs"
    );

    let (inputs, observed) = observations(&case, true)?;
    admitted.accept_revalidation(construct(inputs, observed)?)?;
    selected.revalidate(&admitted, &git)?;
    let evidence = captured.receipt_evidence(&selected, &request_id)?;
    let receipt = retained_receipt(&admitted, &selected, evidence);
    assert_eq!(receipt["publication_inputs"], selected.receipt());
    assert_eq!(receipt["workflow_event_receipt"], admitted.receipt.value);
    assert_eq!(receipt["execution_observation"]["run_id"], 202);
    assert_eq!(receipt["execution_observation"]["run_attempt"], 2);
    assert_eq!(
        receipt["capture"]["captured_members"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
    assert_eq!(
        receipt["capture"]["captured_members"][2]["sha256"],
        sha256_hex(b"retained control")
    );
    assert_eq!(
        receipt["artifact_byte_custody"],
        "captured_and_matched_in_this_invocation"
    );
    assert_eq!(receipt["artifact_creation_attempt"], "not_established");
    assert_eq!(receipt["qualification"], "not_evaluated");
    for fact in [
        "live_write_authority",
        "execution_start_written",
        "external_mutation_attempts",
        "publication_credentials_requested",
    ] {
        assert_eq!(receipt[fact], false, "{fact}");
    }
    assert_eq!(
        receipt["publication_inputs"]["signed_provenance"]["subject_verification"],
        "not_established"
    );

    let root = crate::tests::temp_dir("retained-input-receipt-custody");
    for sibling in [WORKFLOW_RECEIPT, SHIP_INPUTS_RECEIPT] {
        std::fs::write(root.join(sibling), b"retained sibling").map_err(|e| e.to_string())?;
    }
    let output = root.join(RETAINED_INPUTS_RECEIPT);
    crate::write_report_in(&root, RETAINED_INPUTS_RECEIPT, &receipt.to_string())?;
    assert!(output.is_file(), "admitted receipt setup");
    api.bytes(
        format!("repos/{REPOSITORY}/actions/artifacts/303/zip"),
        BYTES,
        b"changed archive".to_vec(),
    );
    // Already captured bytes cannot change underneath this invocation.
    assert_eq!(members[1].1, b"abc");
    let refused = with_current_receipt(&root, RETAINED_INPUTS_RECEIPT, || {
        capture_retained_inputs_with_reader(&selected, &mut api).map(|_| ())
    });
    assert_eq!(
        refused,
        Err("downloaded retained artifact archive digest differs".into())
    );
    assert!(!output.exists(), "failed capture retained old admission");

    crate::write_report_in(&root, RETAINED_INPUTS_RECEIPT, &receipt.to_string())?;
    let (inputs, mut observed) = observations(&case, true)?;
    observed.runner.run_attempt += 1;
    let fresh = construct(inputs, observed)?;
    let refused = with_current_receipt(&root, RETAINED_INPUTS_RECEIPT, || {
        admitted.accept_revalidation(fresh)?;
        selected.revalidate(&admitted, &git)
    });
    assert_eq!(
        refused,
        Err("workflow admission changed during revalidation".into())
    );
    assert!(!output.exists(), "changed attempt retained old admission");
    for sibling in [WORKFLOW_RECEIPT, SHIP_INPUTS_RECEIPT] {
        assert_eq!(
            std::fs::read(root.join(sibling)).map_err(|e| e.to_string())?,
            b"retained sibling"
        );
    }
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())
}
