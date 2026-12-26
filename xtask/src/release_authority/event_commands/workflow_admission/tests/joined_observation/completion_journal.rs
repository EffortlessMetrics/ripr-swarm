//! Record a completed publication over the real admission and consumption
//! owners. Only the account, clock and network I/O are substituted.
use super::*;
use crate::release_authority::event_commands::workflow_admission::journal::{
    Execution, record_completion_with,
};
use crate::release_authority::release_authorization_consumption::ConsumptionRecord;
use std::cell::RefCell;

const DONE: &str = "2026-11-21T07:30:00Z";
const WROTE: Execution = Execution {
    credentials_used: true,
    publication_performed: true,
};

/// The issue after this run's start, with `extra` comments appended.
fn observed_with(
    case: &Case,
    extra: &[CommentObservation],
) -> Result<(RecordInputs, WorkflowObservation), String> {
    let (inputs, mut observed) = observations(case, true)?;
    let packet = observed.durable.packet().ok_or("fixture packet")?.clone();
    let index = observed
        .durable
        .consumption_index
        .as_mut()
        .map_err(|error| error.detail.clone())?;
    index.extend_from_slice(extra);
    observed.durable.consumption = state_of(
        Ok(index.as_slice()),
        &observed.durable.policy,
        &packet,
        observed.durable.expected_tag_object.as_deref(),
        &observed.durable.remote,
    );
    Ok((inputs, observed))
}

fn posted(issue: u64, body: &str) -> CommentObservation {
    CommentObservation {
        id: 9002,
        issue,
        author_id: ISSUER_ID,
        author_login: ISSUER_LOGIN.into(),
        created_at: DONE.into(),
        updated_at: DONE.into(),
        body: body.into(),
    }
}

fn intent() -> std::path::PathBuf {
    crate::tests::temp_dir("publication-completion").join("completion.intent")
}

fn admitted(case: &Case) -> Result<VerifiedWorkflowEvent, String> {
    let (inputs, observed) = observed_with(case, &[])?;
    construct(inputs, observed)
}

#[test]
fn a_completed_publication_closes_its_authorization_after_one_post() -> Result<(), String> {
    for kind in [Kind::StableGithub, Kind::StableCrates] {
        let case = case(kind)?;
        for lose_response in [false, true] {
            let mut event = admitted(&case)?;
            let issue = RefCell::new(Vec::new());
            let receipt = record_completion_with(
                &mut event,
                (ISSUER_ID, ISSUER_LOGIN),
                (DONE, &intent()),
                WROTE,
                || admitted(&case),
                || Ok(observed_with(&case, &issue.borrow())?.1.durable),
                |_, number, body| {
                    let comment = posted(number, body);
                    issue.borrow_mut().push(comment.clone());
                    if lose_response {
                        Err("response lost".into())
                    } else {
                        Ok(comment)
                    }
                },
            )?;
            assert_eq!(receipt["outcome"], "completion_recorded");
            assert_eq!(receipt["consumption_state"], "completed_exact");
            assert_eq!(receipt["execution_start"]["comment_id"], 9001);
            assert_eq!(issue.borrow().len(), 1);

            // The consumption owner reads the posted bytes as the result of
            // every authorized channel.
            let comment = issue.borrow().first().ok_or("nothing posted")?.clone();
            let line = comment.body.lines().nth(2).ok_or("no record line")?;
            let value: serde_json::Value =
                serde_json::from_str(line).map_err(|error| error.to_string())?;
            let packet = event.packet()?;
            let channels = value["channels"].as_array().ok_or("no channels")?;
            assert_eq!(channels.len(), packet.authorized_channels().len());
            assert!(!channels.is_empty());
            assert!(
                channels
                    .iter()
                    .all(|entry| entry["result"] == "completed_exact")
            );
            assert_eq!(value["publication_performed"], true);
            assert_eq!(value["run_id"], 202);
            let policy = AuthorizerPolicy::parse(POLICY)?;
            assert!(ConsumptionRecord::checked_comment(&policy, packet, &comment)?.is_some());

            // The same run can no longer be admitted as a writer.
            let (inputs, observed) = observed_with(&case, &[comment])?;
            assert!(
                construct(inputs, observed)
                    .is_err_and(|error| error.contains("workflow event is not admitted"))
            );
        }
    }
    Ok(())
}

#[test]
fn a_completion_is_claimed_only_from_current_authority_and_exact_readback() -> Result<(), String> {
    let case = case(Kind::StableGithub)?;
    for (fault, posts, expected) in [
        ("control account", 0, "neither a policy authorizer"),
        ("start gone", 0, "admission changed"),
        ("not visible", 1, "reads `execution_started`"),
        ("edited", 1, "reads `execution_started`"),
        ("other response", 1, "response differs"),
        ("start replaced", 1, "durable start changed"),
        ("duplicate", 1, "not visible exactly once"),
        ("failed elsewhere", 1, "reads `conflict`"),
        ("unreadable", 1, "completion readback"),
    ] {
        let mut event = admitted(&case)?;
        let issue = RefCell::new(Vec::new());
        let sent = RefCell::new(0);
        let account = if fault == "control account" {
            999
        } else {
            ISSUER_ID
        };
        let result = record_completion_with(
            &mut event,
            (account, ISSUER_LOGIN),
            (DONE, &intent()),
            WROTE,
            || {
                if fault == "start gone" {
                    let (inputs, observed) = observations(&case, false)?;
                    return construct(inputs, observed);
                }
                admitted(&case)
            },
            || {
                if fault == "unreadable" {
                    return Err("no answer".into());
                }
                let mut durable = observed_with(&case, &issue.borrow())?.1.durable;
                if fault == "start replaced" {
                    durable
                        .consumption_index
                        .as_mut()
                        .map_err(|error| error.detail.clone())?
                        .iter_mut()
                        .filter(|comment| comment.id == 9001)
                        .for_each(|comment| comment.id = 9009);
                }
                Ok(durable)
            },
            |_, number, body| {
                *sent.borrow_mut() += 1;
                let mut comment = posted(number, body);
                let mut comments = issue.borrow_mut();
                match fault {
                    "not visible" => return Ok(comment),
                    "edited" => {
                        comment.updated_at = "2026-11-21T07:31:00Z".into();
                        comments.push(comment.clone());
                    }
                    "duplicate" => {
                        comments.push(comment.clone());
                        comments.push(CommentObservation {
                            id: 9003,
                            ..comment.clone()
                        });
                    }
                    "failed elsewhere" => {
                        let failed = failed_twin(body)?;
                        comments.push(comment.clone());
                        comments.push(CommentObservation {
                            id: 9003,
                            body: failed,
                            ..comment.clone()
                        });
                    }
                    _ => comments.push(comment.clone()),
                }
                if fault == "other response" {
                    comment.id += 40;
                }
                Ok(comment)
            },
        );
        match result {
            Err(error) if error.contains(expected) => {}
            other => return Err(format!("{fault}: {other:?}")),
        }
        assert_eq!(*sent.borrow(), posts, "{fault}");
    }
    Ok(())
}

/// The same record with every channel failed.
fn failed_twin(body: &str) -> Result<String, String> {
    let line = body.lines().nth(2).ok_or("no record line")?;
    let mut draft: serde_json::Value =
        serde_json::from_str(&line.replace("completed_exact", "failed_terminal"))
            .map_err(|error| error.to_string())?;
    draft
        .as_object_mut()
        .ok_or("record is not an object")?
        .remove("consumption_id");
    Ok(render_consumption(draft.to_string().as_bytes())?.1)
}

#[test]
fn an_uncertain_completion_post_is_never_repeated_on_its_runner() -> Result<(), String> {
    let case = case(Kind::StableCrates)?;
    let marker = intent();
    let sent = RefCell::new(0);
    for expected in ["reads `execution_started`", "already reserved"] {
        let mut event = admitted(&case)?;
        let result = record_completion_with(
            &mut event,
            (ISSUER_ID, ISSUER_LOGIN),
            (DONE, &marker),
            WROTE,
            || admitted(&case),
            || Ok(observed_with(&case, &[])?.1.durable),
            |_, _, _| {
                *sent.borrow_mut() += 1;
                Err("response lost".into())
            },
        );
        assert!(result.is_err_and(|error| error.contains(expected)));
        assert_eq!(*sent.borrow(), 1);
    }
    Ok(())
}

#[test]
fn a_completion_never_denies_a_write_it_cannot_rule_out() {
    let of = |channel, attempted, attempt| {
        let execution = Execution::of(channel, attempted, attempt);
        (execution.credentials_used, execution.publication_performed)
    };
    assert_eq!(of(Channel::CratesIo, true, 1), (true, true));
    // Already public before this run: no upload, so no credential left it.
    assert_eq!(of(Channel::CratesIo, false, 1), (false, false));
    // An earlier attempt of the same run may have uploaded.
    assert_eq!(of(Channel::CratesIo, false, 2), (true, true));
    // The GitHub writer also reads with its publication credential.
    assert_eq!(of(Channel::GithubRelease, false, 1), (true, false));
    assert_eq!(of(Channel::GithubPrerelease, false, 2), (true, true));
}
