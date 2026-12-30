//! Exercise capability construction and refresh through the production joins.
//! Only I/O observations are fixtures; no test fabricates an authorized
//! Receipt or deserializes a live capability.

use super::*;
use crate::release_authority::github_reader::{RecordReader, RepositoryObservation, Unavailable};
use crate::release_authority::publication_inputs::tests::{Case, case};
use crate::release_authority::publication_inputs::{ProvenanceDisposition, VerifiedShipInputs};
use crate::release_authority::release_authorization_consumption::{RemoteTag, state_of};
use crate::release_authority::release_authorization_event::Envelope;
use crate::release_authority::release_authorization_packet::{render_comment, tests::seal};
use crate::release_authority::release_authorization_record::{Bindings, Locator, verify};
use crate::release_authority::release_authorization_tag::{parse_tag_object, tag_object_bytes};
use crate::release_authority::{parse_utc_seconds, sha256_hex};

mod completion_journal;
mod crates_io_start;
mod github_job;
mod reserved_probe;
mod retained_capture;
mod start_journal;

struct Reader {
    repository: RepositoryObservation,
    comments: Vec<CommentObservation>,
}

impl RecordReader for Reader {
    fn source(&self) -> &'static str {
        "github_api"
    }

    fn repository(&self, _name: &str) -> Result<RepositoryObservation, Unavailable> {
        Ok(self.repository.clone())
    }

    fn comment(&self, _repository: &str, id: u64) -> Result<CommentObservation, Unavailable> {
        self.comments
            .iter()
            .find(|comment| comment.id == id)
            .cloned()
            .ok_or_else(|| Unavailable::new("missing_fixture_comment", "comment absent"))
    }

    fn issue_comments(
        &self,
        _repository: &str,
        issue: u64,
    ) -> Result<Vec<CommentObservation>, Unavailable> {
        Ok(self
            .comments
            .iter()
            .filter(|comment| comment.issue == issue)
            .cloned()
            .collect())
    }
}

fn observations(
    case: &Case,
    include_start: bool,
) -> Result<(RecordInputs, WorkflowObservation), String> {
    observations_of(&case.packet_draft, include_start)
}

fn observations_of(
    packet_draft: &serde_json::Value,
    include_start: bool,
) -> Result<(RecordInputs, WorkflowObservation), String> {
    let packet = parsed(packet_draft)?;
    let canonical = seal(packet_draft)?;
    let body = render_comment(&packet, &canonical);
    let locator = Locator {
        repository_id: packet.repository_id,
        repository_name: packet.repository_name.clone(),
        issue: packet.record_issue,
        comment_id: 8001,
        body_sha256: sha256_hex(body.as_bytes()),
    };
    let bindings = bindings(packet_draft)?;
    let envelope = Envelope::derive(&packet, &locator)?;
    let (tag, tag_bytes, expected_tag_object, remote) = if packet.event_ref.is_some() {
        let bytes = tag_object_bytes(&packet, &envelope)?;
        let oid = oid('a');
        let tag = TagRead::Annotated(parse_tag_object(&oid, &bytes)?);
        (tag, Some(bytes), Some(oid.clone()), RemoteTag::Present(oid))
    } else {
        (TagRead::Missing, None, None, RemoteTag::NotTagBacked)
    };
    let mut comments = vec![CommentObservation {
        id: locator.comment_id,
        issue: packet.record_issue,
        author_id: ISSUER_ID,
        author_login: ISSUER_LOGIN.to_string(),
        created_at: CREATED.into(),
        updated_at: CREATED.into(),
        body,
    }];
    if include_start {
        comments.push(started_for(
            &packet,
            202,
            &envelope.id,
            expected_tag_object.as_deref(),
        )?);
    }
    let reader = Reader {
        repository: RepositoryObservation {
            id: packet.repository_id,
            full_name: packet.repository_name.clone(),
        },
        comments,
    };
    let policy = AuthorizerPolicy::parse(POLICY)?;
    let now = parse_utc_seconds("2026-11-21T08:00:00Z").ok_or("fixture clock")?;
    let receipt = verify(&reader, &policy, &locator, &bindings, &|| now);
    assert!(
        receipt.live && receipt.admits(),
        "{}",
        receipt.reasons.join("; ")
    );
    let index = reader.issue_comments(&packet.repository_name, packet.record_issue);
    let consumption = state_of(
        index.as_deref(),
        &policy,
        &packet,
        expected_tag_object.as_deref(),
        &remote,
    );
    let mut runner = runner(&packet);
    runner.run_attempt = if include_start { 2 } else { 1 };
    runner.payload = json!({
        "repository": {"id": packet.repository_id, "full_name": packet.repository_name},
        "sender": {"id": ISSUER_ID}, "ref": packet.event_ref,
        "created": true, "deleted": false, "forced": false, "after": expected_tag_object,
    });
    if expected_tag_object.is_none() {
        runner.event_name = "workflow_dispatch".into();
        let envelope = envelope.annotation();
        runner.payload = json!({
            "repository": {"id": packet.repository_id, "full_name": packet.repository_name},
            "sender": {"id": ISSUER_ID}, "inputs": {"release_authorization": envelope},
        });
        runner.request = Some(envelope.into_bytes());
    }
    let facts = EventFacts {
        event_name: runner.event_name.clone(),
        payload: Ok(runner.payload.clone()),
        actor_id: Ok(runner.actor_id),
        workflow_commit: runner.workflow_commit.clone(),
        workflow_blob: Ok(Some(packet.workflow_blob.clone())),
        policy_pinned: Ok(true),
        tag,
        peeled_tree: Ok(Some(packet.source_tree.clone())),
        request: runner.request.clone(),
    };
    let observed = WorkflowObservation {
        runner,
        triggering_actor: ISSUER_ID,
        facts,
        checkout_head: Some(packet.workflow_commit.clone()),
        source_tree: Some(packet.source_tree.clone()),
        checkout_clean: true,
        durable: Durable {
            policy,
            policy_text: POLICY.into(),
            receipt,
            envelope: Some(envelope),
            envelope_refusal: None,
            tag_bytes,
            expected_tag_object,
            remote,
            remote_bound: Ok(true),
            consumption,
            consumption_index: index,
        },
    };
    Ok((RecordInputs { locator, bindings }, observed))
}

fn bindings(draft: &serde_json::Value) -> Result<Bindings, String> {
    let text = |pointer: &str| {
        draft
            .pointer(pointer)
            .cloned()
            .unwrap_or(serde_json::Value::Null)
    };
    let mut evidence = draft["evidence"].clone();
    evidence
        .as_object_mut()
        .ok_or("fixture evidence")?
        .remove("policy_ruling");
    Bindings::parse(
        json!({
        "profile": text("/profile"), "version": text("/version"),
        "source_commit": text("/source/commit"), "source_tree": text("/source/tree"),
        "workflow_path": text("/workflow/path"), "workflow_blob": text("/workflow/blob"),
        "workflow_commit": text("/workflow/commit"), "plan_schema": text("/workflow/plan_schema"),
        "plan_digest": text("/workflow/plan_digest"), "transaction_kind": text("/transaction/kind"),
        "transaction_schema": text("/transaction/schema"), "transaction_tool": text("/transaction/tool"),
        "transaction_request_id": text("/transaction/request_id"), "event_ref": text("/event/ref"),
        "evidence": evidence, "policy_ruling": text("/evidence/policy_ruling"), "subjects": text("/subjects"),
        })
        .to_string()
        .as_bytes(),
    )
}

fn construct(
    inputs: RecordInputs,
    observed: WorkflowObservation,
) -> Result<VerifiedWorkflowEvent, String> {
    VerifiedWorkflowEvent::from_observation(inputs, "origin".into(), observed)
}

#[test]
fn whole_workflow_observation_constructs_and_revalidates_bound_ship_inputs() -> Result<(), String> {
    let case = case(Kind::StableGithub)?;
    let (inputs, observed) = observations(&case, true)?;
    let mut admitted = construct(inputs, observed)?;
    assert_eq!(
        admitted
            .start
            .as_ref()
            .ok_or("no exact resumed start")?
            .record
            .run_id,
        202
    );
    let (ship, catalog, request) = case.wire()?;
    let git = Git::new(Path::new("."));
    // Required policy does not perform a scope-file read or assert that any
    // subject's real attestation was verified.
    let selected = VerifiedShipInputs::observe(&admitted, &ship, &catalog, &request, &git)?;
    assert!(matches!(
        selected.provenance_disposition(),
        ProvenanceDisposition::Required
    ));
    assert_eq!(selected.retained_members().len(), 3);
    assert!(
        selected
            .check_request_id("another request")
            .is_err_and(|error| {
                error == "transaction request differs from the authenticated ship inputs"
            })
    );
    let (inputs, observed) = observations(&case, true)?;
    admitted.accept_revalidation(construct(inputs, observed)?)?;
    selected.revalidate(&admitted, &git)?;
    let receipt = selected.receipt();
    assert_eq!(receipt["live_write_authority"], false);
    assert_eq!(
        receipt["signed_provenance"]["subject_verification"],
        "not_established"
    );
    assert_eq!(receipt["artifact_byte_custody"], "not_observed");

    for change in [
        "event",
        "start",
        "workflow",
        "actor",
        "triggering_actor",
        "checkout",
    ] {
        let (inputs, mut observed) = observations(&case, true)?;
        match change {
            "event" => {
                observed.runner.payload["ref"] = json!("refs/tags/other");
                observed.facts.payload = Ok(observed.runner.payload.clone());
            }
            "start" => {
                let packet = observed.durable.packet().ok_or("fixture packet")?;
                let envelope = observed
                    .durable
                    .envelope
                    .as_ref()
                    .ok_or("fixture envelope")?;
                let foreign_start = started_for(
                    packet,
                    203,
                    &envelope.id,
                    observed.durable.expected_tag_object.as_deref(),
                )?;
                observed.durable.consumption_index = Ok(vec![foreign_start]);
            }
            "workflow" => observed.facts.workflow_blob = Ok(Some(oid('9'))),
            "actor" => {
                observed.runner.actor_id += 1;
                observed.runner.payload["sender"]["id"] = json!(observed.runner.actor_id);
                observed.facts.actor_id = Ok(observed.runner.actor_id);
                observed.facts.payload = Ok(observed.runner.payload.clone());
            }
            "triggering_actor" => observed.triggering_actor += 1,
            "checkout" => observed.checkout_clean = false,
            _ => return Err("unknown whole-observation change".into()),
        }
        let expected = match change {
            "event" => {
                "workflow event is not admitted: event_ref: the event is not an unforced creation of the authorized tag ref"
                    .to_string()
            }
            "start" => "execution start belongs to another event, tag or run".to_string(),
            "workflow" => {
                "workflow event is not admitted: workflow: the running workflow bytes or commit are not the authorized ones"
                    .to_string()
            }
            "actor" => format!(
                "workflow event is not admitted: actor: actor {} is not the event sender or not an allowed `user` executor",
                ISSUER_ID + 1
            ),
            "triggering_actor" => {
                "this attempt's triggering account is not an authorized executor".to_string()
            }
            "checkout" => {
                "workflow checkout or candidate tree differs from the authorization".to_string()
            }
            _ => return Err("unknown whole-observation refusal".into()),
        };
        let error = construct(inputs, observed)
            .err()
            .ok_or_else(|| format!("{change}: invalid workflow observations were admitted"))?;
        assert_eq!(error, expected, "{change}");
    }

    // Each fresh observation still admits independently, but cannot replace
    // a capability whose exact event, attempt or retained start changed.
    for change in ["event_bytes", "attempt", "start_comment", "deleted_start"] {
        let (inputs, mut observed) = observations(&case, change != "deleted_start")?;
        match change {
            "event_bytes" => {
                observed.runner.payload["extra_observed_field"] = json!(true);
                observed.facts.payload = Ok(observed.runner.payload.clone());
            }
            "attempt" => observed.runner.run_attempt += 1,
            "start_comment" => {
                observed
                    .durable
                    .consumption_index
                    .as_mut()
                    .map_err(|e| e.detail.clone())?
                    .last_mut()
                    .ok_or("fixture start")?
                    .id += 1;
            }
            "deleted_start" => {}
            _ => return Err("unknown refresh mutation".into()),
        }
        let fresh = construct(inputs, observed)?;
        assert!(
            admitted
                .accept_revalidation(fresh)
                .is_err_and(|error| { error == "workflow admission changed during revalidation" }),
            "{change}"
        );
    }
    selected.revalidate(&admitted, &git)?;
    Ok(())
}
