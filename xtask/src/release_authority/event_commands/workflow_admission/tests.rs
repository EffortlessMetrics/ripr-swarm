use serde_json::json;

use super::*;
use crate::release_authority::release_authorization_consumption::{
    CONSUMPTION_MARKER, render_consumption,
};
use crate::release_authority::release_authorization_packet::CONSUMPTION_RECEIPT_SCHEMA;
use crate::release_authority::release_authorization_packet::tests::{
    ISSUER_ID, ISSUER_LOGIN, KINDS, Kind, draft, oid, parsed, sha,
};

const POLICY: &str = include_str!("../../../../../policy/release-authorizers.toml");
const CREATED: &str = "2026-11-21T06:00:00Z";

fn runner(packet: &Packet) -> RunnerFacts {
    RunnerFacts {
        repository: packet.repository_name.clone(),
        repository_id: packet.repository_id,
        run_id: 202,
        run_attempt: 1,
        event_name: "push".to_string(),
        actor_id: ISSUER_ID,
        workflow_commit: packet.workflow_commit.clone(),
        workflow_path: packet.workflow_path.clone(),
        head_commit: packet.workflow_commit.clone(),
        payload: json!({"sender": {"id": ISSUER_ID}}),
        request: None,
    }
}

#[test]
fn workflow_admission_binds_runtime_to_each_packet_profile() -> Result<(), String> {
    for kind in KINDS {
        let packet = parsed(&draft(kind))?;
        let facts = runner(&packet);
        bind_runtime(&packet, &facts, ISSUER_ID)?;
        assert!(bind_runtime(&packet, &facts, ISSUER_ID + 1).is_err());
        for field in ["repository_id", "repository", "workflow_path"] {
            let mut changed = facts.clone();
            match field {
                "repository_id" => changed.repository_id += 1,
                "repository" => changed.repository.push_str("-other"),
                "workflow_path" => changed.workflow_path.push_str(".other"),
                _ => return Err("unknown fixture field".to_string()),
            }
            assert!(
                bind_runtime(&packet, &changed, ISSUER_ID).is_err(),
                "{field}"
            );
        }
    }
    Ok(())
}

#[test]
fn workflow_rerun_executor_is_an_account_not_an_app_id() -> Result<(), String> {
    let mut value = draft(Kind::StableGithub);
    value["executors"] = json!([
        {"kind": "app", "id": 777},
        {"kind": "user", "id": ISSUER_ID},
    ]);
    let packet = parsed(&value)?;
    let mut facts = runner(&packet);
    facts.run_attempt = 2;
    assert!(bind_runtime(&packet, &facts, 777).is_err());
    bind_runtime(&packet, &facts, ISSUER_ID)?;
    value["executors"] = json!([
        {"kind": "user", "id": 777},
        {"kind": "user", "id": ISSUER_ID},
    ]);
    let packet = parsed(&value)?;
    bind_runtime(&packet, &facts, 777)
}

#[test]
fn workflow_verifier_refuses_caller_substituted_event_facts() {
    for forbidden in [
        "--fixture",
        "--event-name",
        "--event-payload",
        "--actor-id",
        "--workflow-sha",
        "--request",
        "--pre-event-receipt",
    ] {
        let args = [forbidden.to_string(), "caller-chosen".to_string()];
        assert!(
            verify_workflow(&args).is_err_and(|error| error.contains("unknown argument")),
            "{forbidden}"
        );
        assert!(
            verify_ship_inputs(&args).is_err_and(|error| error.contains("unknown argument")),
            "ship input verifier: {forbidden}"
        );
        assert!(
            verify_retained_inputs(&args).is_err_and(|error| {
                error.starts_with(&format!("unknown argument `{forbidden}`\n"))
            }),
            "retained input verifier: {forbidden}"
        );
        assert!(
            record_publication_start(&args).is_err_and(|error| error.contains("unknown argument")),
            "publication start accepted {forbidden}"
        );
        assert!(
            verify_publication_route(&args).is_err_and(|error| {
                error.starts_with(&format!("unknown argument `{forbidden}`\n"))
            }),
            "publication route verifier: {forbidden}"
        );
    }
}

#[test]
fn workflow_record_locator_requires_positive_plain_ids() -> Result<(), String> {
    for flag in ["--issue", "--comment"] {
        let valid = [flag.to_string(), "42".to_string()];
        assert_eq!(
            super::super::number(&Flags::parse(&valid, &WORKFLOW_FLAGS)?, flag)?,
            42
        );
        for value in ["0", "01", "1.0", "-1"] {
            let args = [flag.to_string(), value.to_string()];
            let flags = Flags::parse(&args, &WORKFLOW_FLAGS)?;
            assert!(
                super::super::number(&flags, flag).is_err(),
                "{flag}: {value}"
            );
        }
    }
    Ok(())
}

fn started(packet: &Packet, run_id: u64) -> Result<CommentObservation, String> {
    let tag = packet.event_ref.as_ref().map(|_| oid('a'));
    started_for(packet, run_id, &sha('b'), tag.as_deref())
}

fn started_for(
    packet: &Packet,
    run_id: u64,
    envelope_id: &str,
    tag_object: Option<&str>,
) -> Result<CommentObservation, String> {
    let mut channels = packet.authorized_channels();
    channels.sort_by_key(|channel| channel.as_str());
    let channels = channels
        .iter()
        .map(|channel| json!({"channel": channel.as_str(), "result": "not_started"}))
        .collect::<Vec<_>>();
    let draft = json!({
        "schema": CONSUMPTION_RECEIPT_SCHEMA,
        "repository": {"id": packet.repository_id, "name": packet.repository_name},
        "record": {"issue": packet.record_issue, "purpose": "release_authorization_consumption"},
        "issuer": {"user_id": ISSUER_ID, "login": ISSUER_LOGIN},
        "authorization_id": packet.authorization_id,
        "event_envelope_id": envelope_id,
        "tag_object": tag_object,
        "run_id": run_id,
        "state": "execution_started",
        "channels": channels,
        "aggregate": "pending",
        "credentials": {"requested": false, "used": false},
        "publication_performed": false,
        "probe_tag_deleted": null,
        "created_at": CREATED,
    });
    let (_, body) =
        render_consumption(&serde_json::to_vec(&draft).map_err(|error| error.to_string())?)?;
    Ok(CommentObservation {
        id: 9001,
        issue: packet.record_issue,
        author_id: ISSUER_ID,
        author_login: ISSUER_LOGIN.to_string(),
        created_at: CREATED.to_string(),
        updated_at: CREATED.to_string(),
        body,
    })
}

mod joined_observation;

#[test]
fn workflow_start_resume_requires_the_exact_event_tag_and_run() -> Result<(), String> {
    let policy = AuthorizerPolicy::parse(POLICY)?;
    for kind in [Kind::StableGithub, Kind::StableCrates] {
        let packet = parsed(&draft(kind))?;
        let comment = started(&packet, 202)?;
        let tag = packet.event_ref.as_ref().map(|_| oid('a'));
        let index = [comment];
        let current = owned_start(&index, &policy, &packet, &sha('b'), tag.as_deref(), 202)?
            .ok_or("current run's valid start was not retained")?;
        assert_eq!(current.comment.id, 9001);
        assert_eq!(current.record.run_id, 202);
        assert!(
            owned_start(&index, &policy, &packet, &sha('b'), tag.as_deref(), 203)
                .is_err_and(|error| error == "execution start belongs to another event, tag or run")
        );
        assert!(
            owned_start(&index, &policy, &packet, &sha('c'), tag.as_deref(), 202)
                .is_err_and(|error| error == "execution start belongs to another event, tag or run")
        );
        let changed_tag = oid('c');
        assert!(
            owned_start(&index, &policy, &packet, &sha('b'), Some(&changed_tag), 202)
                .is_err_and(|error| error == "execution start belongs to another event, tag or run")
        );
        let missing = owned_start(&[], &policy, &packet, &sha('b'), tag.as_deref(), 202)?;
        // Revalidation compares the retained full observation; a deleted start
        // cannot silently become a fresh execution in the same capability.
        assert_ne!(Some(current), missing);
    }
    Ok(())
}

#[test]
fn workflow_start_refuses_ambiguous_or_invalid_owned_records() -> Result<(), String> {
    let policy = AuthorizerPolicy::parse(POLICY)?;
    let packet = parsed(&draft(Kind::StableGithub))?;
    let comment = started(&packet, 202)?;
    let check = |index: &[CommentObservation]| {
        owned_start(index, &policy, &packet, &sha('b'), Some(&oid('a')), 202)
    };
    let mut duplicate = comment.clone();
    duplicate.id += 1;
    assert!(check(&[comment.clone(), duplicate]).is_err_and(|error| {
        error == "execution start is ambiguous in the complete comment index"
    }));
    for change in ["edited", "malformed", "wrong_issue", "wrong_named_issuer"] {
        let mut changed = comment.clone();
        match change {
            "edited" => changed.updated_at = "2026-11-21T06:01:00Z".to_string(),
            "malformed" => {
                changed.body = format!(
                    "{}\n{{\"authorization_id\":\"{}\"}}",
                    CONSUMPTION_MARKER, packet.authorization_id
                )
            }
            "wrong_issue" => changed.issue += 1,
            "wrong_named_issuer" => changed.body = changed.body.replace(ISSUER_LOGIN, "other"),
            _ => return Err("unknown fixture mutation".to_string()),
        }
        assert!(check(&[changed]).is_err(), "{change}");
    }
    let mut unrelated = comment;
    unrelated.author_id = 888;
    unrelated.author_login = "untrusted-commenter".to_string();
    unrelated.body.push_str("\nmalformed untrusted claim");
    assert_eq!(check(&[unrelated])?, None);
    Ok(())
}

#[test]
fn refused_workflow_observation_cannot_leave_an_admitted_receipt() -> Result<(), String> {
    let root = crate::tests::temp_dir("workflow-receipt-custody");
    let receipt = root.join(WORKFLOW_RECEIPT);
    let sibling = root.join("other-receipt.json");
    std::fs::write(&sibling, b"retained sibling").map_err(|error| error.to_string())?;
    for refusal in ["refused observation", "unavailable observation"] {
        with_current_receipt(&root, WORKFLOW_RECEIPT, || {
            crate::write_report_in(&root, WORKFLOW_RECEIPT, "{\"outcome\":\"admitted\"}")
        })?;
        assert!(receipt.is_file(), "admitted-output setup");
        let refused = with_current_receipt(&root, WORKFLOW_RECEIPT, || {
            assert!(!receipt.exists(), "prior result must be invalidated first");
            Err(refusal.to_string())
        });
        assert_eq!(refused, Err(refusal.to_string()));
        assert!(!receipt.exists(), "a refusal retained prior admission");
    }
    with_current_receipt(&root, WORKFLOW_RECEIPT, || {
        crate::write_report_in(&root, WORKFLOW_RECEIPT, "{\"outcome\":\"current\"}")
    })?;
    assert_eq!(
        std::fs::read_to_string(&receipt).map_err(|error| error.to_string())?,
        "{\"outcome\":\"current\"}"
    );
    let sibling_bytes = std::fs::read(&sibling).map_err(|error| error.to_string())?;
    assert_eq!(sibling_bytes.as_slice(), b"retained sibling");
    std::fs::remove_file(&receipt).map_err(|error| error.to_string())?;
    std::fs::create_dir(&receipt).map_err(|error| error.to_string())?;
    let mut observed = false;
    let blocked = with_current_receipt(&root, WORKFLOW_RECEIPT, || {
        observed = true;
        Ok(())
    });
    assert!(blocked.is_err_and(|error| error.contains("invalidate previous")));
    assert!(
        !observed,
        "failed invalidation must stop before observation"
    );
    assert!(receipt.is_dir(), "the existing directory must survive");
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}

#[test]
fn refused_ship_input_observation_invalidates_only_its_own_receipt() -> Result<(), String> {
    let root = crate::tests::temp_dir("ship-input-receipt-custody");
    let receipt = root.join(SHIP_INPUTS_RECEIPT);
    let workflow = root.join(WORKFLOW_RECEIPT);
    std::fs::write(&workflow, b"retained workflow evidence").map_err(|e| e.to_string())?;
    with_current_receipt(&root, SHIP_INPUTS_RECEIPT, || {
        crate::write_report_in(&root, SHIP_INPUTS_RECEIPT, "{\"outcome\":\"admitted\"}")
    })?;
    assert!(receipt.is_file(), "prior admitted result setup");
    let refused = with_current_receipt(&root, SHIP_INPUTS_RECEIPT, || Err("changed ship".into()));
    assert_eq!(refused, Err("changed ship".into()));
    assert!(!receipt.exists());
    assert_eq!(
        std::fs::read(workflow).map_err(|e| e.to_string())?,
        b"retained workflow evidence"
    );
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())
}
