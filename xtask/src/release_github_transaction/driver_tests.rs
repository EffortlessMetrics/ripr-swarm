use super::driver::{Outcome, RECEIPT_SCHEMA, Receipt, Transport, run};
use super::inventory::RemoteInventory;
use super::model::{
    ExpectedSubject, GitHubReleaseTransactionRequest, Mode, Provenance, REQUEST_SCHEMA,
    WithheldChannels, subject_inventory_sha256,
};
use super::plan::{AuthorizedSubject, Decision, Step, StopKind, VerifiedAuthorization};
use super::simulate::{Fault, SimulatedRemote};

fn hex(seed: char, len: usize) -> String {
    std::iter::repeat_n(seed, len).collect()
}

fn request() -> Result<GitHubReleaseTransactionRequest, String> {
    let subject = |name: &str, kind: &str, seed: char| ExpectedSubject {
        name: name.to_string(),
        kind: kind.to_string(),
        size: 10,
        sha256: hex(seed, 64),
    };
    let subjects = vec![
        subject("a.vsix", "vsix", 'a'),
        subject("b.json", "server_manifest", 'b'),
    ];
    let request = GitHubReleaseTransactionRequest {
        schema: REQUEST_SCHEMA.to_string(),
        repository: "EffortlessMetrics/ripr".to_string(),
        mode: Mode::PublicRc,
        product_version: "0.11.0".to_string(),
        candidate_sha: hex('1', 40),
        candidate_tree: hex('2', 40),
        tag: "v0.11.0-rc.1".to_string(),
        title: "ripr 0.11.0-rc.1".to_string(),
        body_sha256: hex('c', 64),
        prerelease: true,
        ship_packet_sha256: hex('d', 64),
        stable_decision_sha256: None,
        subject_inventory_sha256: subject_inventory_sha256(&subjects)?,
        subjects,
        provenance: Provenance {
            signer_workflow: "EffortlessMetrics/ripr/.github/workflows/release.yml".to_string(),
            source_ref: "refs/heads/main".to_string(),
        },
        withheld_channels: WithheldChannels::default(),
    };
    match request.violations().as_slice() {
        [] => Ok(request),
        violations => Err(format!("fixture request rejected: {violations:?}")),
    }
}

const ALL_OPERATIONS: [&str; 2] = ["github_prerelease_create", "github_asset_upload"];

fn authorization(
    request: &GitHubReleaseTransactionRequest,
    operations: &[&str],
) -> Result<VerifiedAuthorization, String> {
    Ok(VerifiedAuthorization {
        authorization_id: format!("sha256:{}", hex('f', 64)),
        profile: "public_rc".to_string(),
        transaction_kind: "github".to_string(),
        transaction_request_id: request.request_id()?,
        source_commit: request.candidate_sha.clone(),
        event_ref: format!("refs/tags/{}", request.tag),
        expected_tag_object: hex('3', 40),
        allowed_operations: operations.iter().map(|name| name.to_string()).collect(),
        subjects: request
            .subjects
            .iter()
            .map(|subject| AuthorizedSubject {
                name: subject.name.clone(),
                class: subject.kind.clone(),
                digest: format!("sha256:{}", subject.sha256),
            })
            .collect(),
    })
}

fn upload(name: &str) -> Step {
    Step::UploadSubject {
        name: name.to_string(),
    }
}

fn stop_kind(receipt: &Receipt) -> Option<StopKind> {
    match &receipt.last.decision {
        Decision::Stop { stop } => Some(stop.kind),
        Decision::Proceed { .. } => None,
    }
}

fn rehearse(fault: Fault) -> Result<(Receipt, SimulatedRemote), String> {
    let request = request()?;
    let authorization = authorization(&request, &ALL_OPERATIONS)?;
    let mut remote = SimulatedRemote::new(&authorization, fault);
    let receipt = run(&request, &authorization, &mut remote);
    Ok((receipt, remote))
}

#[test]
fn a_clean_run_writes_each_object_once_in_order_and_ends_on_a_public_read() -> Result<(), String> {
    let (receipt, remote) = rehearse(Fault::None)?;
    assert_eq!(receipt.schema, RECEIPT_SCHEMA);
    assert_eq!(receipt.outcome, Outcome::Complete);
    assert_eq!(
        receipt.performed,
        vec![
            Step::CreateDraftRelease,
            upload("a.vsix"),
            upload("b.json"),
            Step::FinalizeRelease { release_id: 1 },
        ]
    );
    assert!(remote.is_public());
    // Completion is the decision on a read made after the last write.
    assert_eq!(
        receipt.last.decision,
        Decision::Proceed {
            step: Step::Complete
        }
    );

    // A second run over the completed remote verifies and writes nothing,
    // even with no write authority at all.
    let request = request()?;
    let mut remote = remote;
    let again = run(&request, &authorization(&request, &[])?, &mut remote);
    assert_eq!(again.outcome, Outcome::Complete);
    assert_eq!(again.performed, Vec::<Step>::new());
    Ok(())
}

#[test]
fn an_interrupted_transaction_resumes_with_only_the_missing_writes() -> Result<(), String> {
    let request = request()?;
    let auth = authorization(&request, &ALL_OPERATIONS)?;
    for (uploaded, expected) in [
        (
            0,
            vec![
                upload("a.vsix"),
                upload("b.json"),
                Step::FinalizeRelease { release_id: 1 },
            ],
        ),
        (
            1,
            vec![upload("b.json"), Step::FinalizeRelease { release_id: 1 }],
        ),
        (2, vec![Step::FinalizeRelease { release_id: 1 }]),
    ] {
        let mut remote = SimulatedRemote::interrupted(&request, &auth, uploaded)?;
        let receipt = run(&request, &auth, &mut remote);
        assert_eq!(receipt.outcome, Outcome::Complete, "{uploaded} uploaded");
        assert_eq!(receipt.performed, expected, "{uploaded} uploaded");
    }
    // More uploads than the request has subjects is not a state of it.
    assert_eq!(
        SimulatedRemote::interrupted(&request, &auth, 3).err(),
        Some("cannot resume after 3 uploads: the request has 2".to_string())
    );
    Ok(())
}

#[test]
fn every_fault_stops_the_run_before_the_release_is_public() -> Result<(), String> {
    let created = vec![Step::CreateDraftRelease];
    let with_first_upload = [created.clone(), vec![upload("a.vsix")]].concat();
    let with_both_uploads = [with_first_upload.clone(), vec![upload("b.json")]].concat();
    let cases = [
        (
            Fault::UploadCorrupts,
            Outcome::Stopped,
            Some(StopKind::RemoteConflict),
            with_first_upload,
        ),
        (
            Fault::NoProvenance,
            Outcome::Stopped,
            Some(StopKind::AttestationNotVerified),
            with_both_uploads,
        ),
        (
            Fault::ReadsFailAfterWrite,
            Outcome::Stopped,
            Some(StopKind::RemoteUnavailable),
            vec![Step::CreateDraftRelease],
        ),
        // The draft exists remotely; the failed write is reported, not retried,
        // and the receipt's last read shows what it left behind.
        (
            Fault::WriteErrorAfterApply,
            Outcome::WriteOutcomeUnknown,
            None,
            created,
        ),
        (
            Fault::WriteLost,
            Outcome::StepNotObserved,
            None,
            vec![Step::CreateDraftRelease],
        ),
    ];
    for (fault, outcome, stop, performed) in cases {
        let (receipt, remote) = rehearse(fault)?;
        assert_eq!(receipt.outcome, outcome, "{fault:?}");
        assert_eq!(stop_kind(&receipt), stop, "{fault:?}");
        assert_eq!(receipt.performed, performed, "{fault:?}");
        assert!(!remote.is_public(), "{fault:?} left a public release");
    }
    let (receipt, _) = rehearse(Fault::WriteErrorAfterApply)?;
    assert_eq!(receipt.detail, "simulated: connection reset");
    assert_eq!(
        receipt.last.decision,
        Decision::Proceed {
            step: upload("a.vsix")
        }
    );
    Ok(())
}

#[test]
fn a_run_without_the_needed_authority_writes_nothing() -> Result<(), String> {
    let request = request()?;
    let unauthorized = authorization(&request, &[])?;
    let mut remote = SimulatedRemote::new(&unauthorized, Fault::None);
    let receipt = run(&request, &unauthorized, &mut remote);
    assert_eq!(receipt.outcome, Outcome::Stopped);
    assert_eq!(stop_kind(&receipt), Some(StopKind::NotAuthorized));
    assert_eq!(receipt.performed, Vec::<Step>::new());

    // Tag authority belongs to the reservation owner, not this transaction.
    let tag_only = authorization(&request, &["create_annotated_tag"])?;
    let mut remote = SimulatedRemote::new(&tag_only, Fault::None);
    let receipt = run(&request, &tag_only, &mut remote);
    assert_eq!(stop_kind(&receipt), Some(StopKind::NotAuthorized));
    assert_eq!(receipt.performed, Vec::<Step>::new());
    assert!(!remote.is_public());
    Ok(())
}

#[test]
fn a_pre_dispatch_refusal_does_not_attempt_or_count_a_write() -> Result<(), String> {
    struct Refusing {
        remote: SimulatedRemote,
        attempted: Vec<Step>,
    }
    impl Transport for Refusing {
        fn observe(&mut self, request: &GitHubReleaseTransactionRequest) -> RemoteInventory {
            self.remote.observe(request)
        }

        fn prepare(
            &mut self,
            _request: &GitHubReleaseTransactionRequest,
            _authorization: &VerifiedAuthorization,
            _step: &Step,
        ) -> Result<(), String> {
            Err("fixture: live preparation refused".to_string())
        }

        fn perform(
            &mut self,
            request: &GitHubReleaseTransactionRequest,
            authorization: &VerifiedAuthorization,
            step: &Step,
        ) -> Result<(), String> {
            self.attempted.push(step.clone());
            self.remote.perform(request, authorization, step)
        }
    }
    let request = request()?;
    let authorization = authorization(&request, &ALL_OPERATIONS)?;
    let mut refusing = Refusing {
        remote: SimulatedRemote::new(&authorization, Fault::None),
        attempted: Vec::new(),
    };
    let receipt = run(&request, &authorization, &mut refusing);
    assert_eq!(receipt.outcome, Outcome::RefusedBeforeWrite);
    assert_eq!(receipt.detail, "fixture: live preparation refused");
    assert_eq!(
        receipt.last.decision,
        Decision::Proceed {
            step: Step::CreateDraftRelease
        }
    );
    assert!(receipt.performed.is_empty());
    assert!(refusing.attempted.is_empty());
    assert!(!refusing.remote.is_public());
    Ok(())
}

#[test]
fn fault_names_parse_exactly() {
    assert_eq!(Fault::parse("none"), Ok(Fault::None));
    assert_eq!(Fault::parse("write_lost"), Ok(Fault::WriteLost));
    assert_eq!(
        Fault::parse("reads_fail_after_write"),
        Ok(Fault::ReadsFailAfterWrite)
    );
    assert_eq!(Fault::parse("upload_corrupts"), Ok(Fault::UploadCorrupts));
    assert_eq!(
        Fault::parse("write_error_after_apply"),
        Ok(Fault::WriteErrorAfterApply)
    );
    assert_eq!(Fault::parse("no_provenance"), Ok(Fault::NoProvenance));
    for unknown in ["None", "", "upload"] {
        assert_eq!(
            Fault::parse(unknown),
            Err(format!("unknown fault `{unknown}`"))
        );
    }
}
