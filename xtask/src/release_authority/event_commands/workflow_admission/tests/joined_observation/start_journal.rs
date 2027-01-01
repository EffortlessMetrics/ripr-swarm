//! Exercise the existing authenticated record/event constructors and the real
//! journal transition. Substitute the account, clock and exact network I/O.
use super::*;
use crate::release_authority::event_commands::workflow_admission::journal::record_with;
use std::cell::Cell;

fn snapshot(case: &Case, start: bool, attempt: u64) -> Result<VerifiedWorkflowEvent, String> {
    let (inputs, mut observed) = observations(case, start)?;
    observed.runner.run_attempt = attempt;
    construct(inputs, observed)
}

fn intent_path() -> std::path::PathBuf {
    crate::tests::temp_dir("publication-journal-send").join("start.intent")
}

#[test]
fn publication_start_recovers_exact_post_and_refuses_duplicate_or_missing_history()
-> Result<(), String> {
    for kind in [Kind::StableGithub, Kind::StableCrates] {
        let case = case(kind)?;
        let repository = parsed(&case.packet_draft)?.repository_name;
        for lose_response in [false, true] {
            let mut first = snapshot(&case, false, 1)?;
            let expected = snapshot(&case, true, 1)?
                .start
                .ok_or("missing control start")?
                .comment;
            let marker = intent_path();
            let posted = Cell::new(false);
            let result = record_with(
                &mut first,
                (ISSUER_ID, ISSUER_LOGIN),
                CREATED,
                &marker,
                || snapshot(&case, posted.get(), 1),
                |repo, issue, body| {
                    assert_eq!(repo, repository);
                    assert_eq!(issue, expected.issue);
                    assert_eq!(body, expected.body);
                    assert!(
                        !posted.replace(true),
                        "a lost response triggered a repeated POST"
                    );
                    if lose_response {
                        Err("response lost".into())
                    } else {
                        Ok(expected.clone())
                    }
                },
            )?;
            assert!(posted.get());
            assert_eq!(result["outcome"], "new_start_verified");
            assert_eq!(result["comment_id"], expected.id);
            assert_eq!(result["live_write_authority"], false);
            assert_eq!(
                std::fs::read_to_string(&marker)
                    .map_err(|e| e.to_string())?
                    .lines()
                    .next()
                    .ok_or("missing intent")?,
                result["consumption_id"]
            );
            for attempt in [1, 2] {
                let mut resumed = snapshot(&case, true, attempt)?;
                let receipt = record_with(
                    &mut resumed,
                    (ISSUER_ID, ISSUER_LOGIN),
                    CREATED,
                    &marker,
                    || snapshot(&case, true, attempt),
                    |_, _, _| Err("unexpected POST".into()),
                )?;
                assert_eq!(receipt["outcome"], "existing_start_verified");
                assert_eq!(receipt["start_post_attempted"], false);
                assert_eq!(receipt["consumption_id"], result["consumption_id"]);
            }
        }
        assert!(
            snapshot(&case, false, 2).is_err_and(|e| e.contains("no retained execution start"))
        );
    }
    Ok(())
}

#[test]
fn publication_start_post_requires_current_authority_and_exact_independent_readback()
-> Result<(), String> {
    let case = case(Kind::StableGithub)?;
    for fault in [
        "control account",
        "stale preflight",
        "missing",
        "duplicate",
        "conflicting response",
        "lost plus wrong body",
    ] {
        let mut before = snapshot(&case, false, 1)?;
        let marker = intent_path();
        let posted = Cell::new(false);
        let id = if fault == "control account" {
            999
        } else {
            ISSUER_ID
        };
        let result = record_with(
            &mut before,
            (id, ISSUER_LOGIN),
            CREATED,
            &marker,
            || {
                if !posted.get() {
                    return snapshot(&case, fault == "stale preflight", 1);
                }
                let (inputs, mut observed) = observations(&case, fault != "missing")?;
                observed.runner.run_attempt = 1;
                let index = observed
                    .durable
                    .consumption_index
                    .as_mut()
                    .map_err(|e| e.detail.clone())?;
                if fault == "duplicate" {
                    let mut other = index.last().ok_or("missing start fixture")?.clone();
                    other.id += 1;
                    index.push(other);
                } else if fault == "lost plus wrong body" {
                    index
                        .last_mut()
                        .ok_or("missing start fixture")?
                        .body
                        .push_str("\nother");
                }
                construct(inputs, observed)
            },
            |_, _, _| {
                assert!(!posted.replace(true));
                if fault == "conflicting response" {
                    let mut reply = snapshot(&case, true, 1)?
                        .start
                        .ok_or("missing start fixture")?
                        .comment;
                    reply.id += 42;
                    Ok(reply)
                } else {
                    Err("indeterminate POST".into())
                }
            },
        );
        assert!(result.is_err(), "{fault} produced a start receipt");
        assert_eq!(
            posted.get(),
            !matches!(fault, "control account" | "stale preflight"),
            "{fault}"
        );
    }
    Ok(())
}

#[test]
fn publication_start_uncertain_absence_never_resends_from_the_same_runner() -> Result<(), String> {
    let case = case(Kind::StableGithub)?;
    let marker = crate::tests::temp_dir("publication-start-intent").join("intent");
    let posts = Cell::new(0);
    for expected in ["no durable start", "already reserved"] {
        let mut before = snapshot(&case, false, 1)?;
        let result = record_with(
            &mut before,
            (ISSUER_ID, ISSUER_LOGIN),
            CREATED,
            &marker,
            || snapshot(&case, false, 1),
            |_, _, _| {
                posts.set(posts.get() + 1);
                Err("lost POST response".into())
            },
        );
        assert!(result.is_err_and(|error| error.contains(expected)));
        assert_eq!(posts.get(), 1, "an indeterminate prior send was repeated");
    }
    let retained = std::fs::read_to_string(marker).map_err(|error| error.to_string())?;
    assert_eq!(retained.len(), "sha256:".len() + 64);
    Ok(())
}

#[test]
fn publication_start_refuses_prior_channel_activity_on_resume() -> Result<(), String> {
    let case = case(Kind::StableGithub)?;
    for (pointer, value) in [
        ("/credentials/requested", json!(true)),
        ("/publication_performed", json!(true)),
        ("/channels/0/result", json!("completed_exact")),
    ] {
        let previous = || -> Result<VerifiedWorkflowEvent, String> {
            let (inputs, mut observed) = observations(&case, true)?;
            let index = observed
                .durable
                .consumption_index
                .as_mut()
                .map_err(|error| error.detail.clone())?;
            let start = index.last_mut().ok_or("fixture start is absent")?;
            let text = start
                .body
                .lines()
                .nth(2)
                .ok_or("fixture start block is absent")?;
            let mut draft: serde_json::Value =
                serde_json::from_str(text).map_err(|error| error.to_string())?;
            draft
                .as_object_mut()
                .ok_or("fixture start is not an object")?
                .remove("consumption_id");
            *draft
                .pointer_mut(pointer)
                .ok_or("fixture field is absent")? = value.clone();
            start.body = render_consumption(draft.to_string().as_bytes())?.1;
            let packet = parsed(&case.packet_draft)?;
            observed.durable.consumption = state_of(
                Ok(index.as_slice()),
                &observed.durable.policy,
                &packet,
                observed.durable.expected_tag_object.as_deref(),
                &observed.durable.remote,
            );
            construct(inputs, observed)
        };
        let mut admitted = previous()?;
        assert!(
            admitted.start.is_some(),
            "the underlying record verifier recognized the start"
        );
        let result = record_with(
            &mut admitted,
            (ISSUER_ID, ISSUER_LOGIN),
            CREATED,
            &intent_path(),
            previous,
            |_, _, _| Err("unexpected post".into()),
        );
        assert!(
            result.is_err_and(|error| error.contains("already reports channel activity")),
            "{pointer}"
        );
    }
    Ok(())
}

#[test]
fn publication_start_resumes_only_the_retained_local_intent() -> Result<(), String> {
    let case = case(Kind::StableGithub)?;
    let marker = intent_path();
    let mut admitted = snapshot(&case, true, 2)?;
    std::fs::write(&marker, sha('a')).map_err(|error| error.to_string())?;
    let result = record_with(
        &mut admitted,
        (ISSUER_ID, ISSUER_LOGIN),
        CREATED,
        &marker,
        || snapshot(&case, true, 2),
        |_, _, _| Err("unexpected post".into()),
    );
    assert!(result.is_err_and(|error| error.contains("differs from the durable record")));
    std::fs::remove_file(&marker).map_err(|error| error.to_string())?;
    let recovered = record_with(
        &mut admitted,
        (ISSUER_ID, ISSUER_LOGIN),
        CREATED,
        &marker,
        || snapshot(&case, true, 2),
        |_, _, _| Err("unexpected post".into()),
    )?;
    assert_eq!(recovered["outcome"], "existing_start_verified");
    Ok(())
}

#[test]
fn publication_start_resume_refuses_the_same_noncanonical_post_readback() -> Result<(), String> {
    let case = case(Kind::StableGithub)?;
    let marker = intent_path();
    let posted = Cell::new(false);
    let observe = || {
        let (inputs, mut observed) = observations(&case, posted.get())?;
        observed.runner.run_attempt = 1;
        if posted.get() {
            observed
                .durable
                .consumption_index
                .as_mut()
                .map_err(|error| error.detail.clone())?
                .last_mut()
                .ok_or("fixture start is missing")?
                .body
                .push_str("\nextra context");
        }
        construct(inputs, observed)
    };
    let mut before = observe()?;
    let first = record_with(
        &mut before,
        (ISSUER_ID, ISSUER_LOGIN),
        CREATED,
        &marker,
        observe,
        |_, _, _| {
            posted.set(true);
            Err("lost response".into())
        },
    );
    assert!(first.is_err_and(|error| error.contains("start readback disagrees")));
    let mut resumed = observe()?;
    assert!(
        resumed.start.is_some(),
        "the marked record itself remains valid"
    );
    let second = record_with(
        &mut resumed,
        (ISSUER_ID, ISSUER_LOGIN),
        CREATED,
        &marker,
        observe,
        |_, _, _| Err("unexpected POST".into()),
    );
    assert!(second.is_err_and(|error| error.contains("canonical whole comment")));
    Ok(())
}

#[test]
fn publication_start_resume_retains_a_contradictory_post_identity() -> Result<(), String> {
    let case = case(Kind::StableGithub)?;
    let marker = intent_path();
    let posted = Cell::new(false);
    let observe = || snapshot(&case, posted.get(), 1);
    let mut before = observe()?;
    let first = record_with(
        &mut before,
        (ISSUER_ID, ISSUER_LOGIN),
        CREATED,
        &marker,
        observe,
        |_, _, _| {
            posted.set(true);
            let mut reply = observe()?.start.ok_or("fixture start missing")?.comment;
            reply.id += 1;
            Ok(reply)
        },
    );
    assert!(first.is_err_and(|error| error.contains("start readback disagrees")));
    let mut resumed = observe()?;
    let second = record_with(
        &mut resumed,
        (ISSUER_ID, ISSUER_LOGIN),
        CREATED,
        &marker,
        observe,
        |_, _, _| Err("unexpected POST".into()),
    );
    assert!(
        second.is_err_and(|error| error.contains("POST response differs from the durable record"))
    );
    Ok(())
}

#[test]
fn publication_start_refuses_concurrent_resume_while_sender_owns_intent() -> Result<(), String> {
    let case = case(Kind::StableGithub)?;
    let marker = intent_path();
    let posted = Cell::new(false);
    let observe = || snapshot(&case, posted.get(), 1);
    let mut first = observe()?;
    let receipt = record_with(
        &mut first,
        (ISSUER_ID, ISSUER_LOGIN),
        CREATED,
        &marker,
        observe,
        |_, _, _| {
            posted.set(true);
            let mut other = observe()?;
            let result = record_with(
                &mut other,
                (ISSUER_ID, ISSUER_LOGIN),
                CREATED,
                &marker,
                observe,
                |_, _, _| Err("unexpected second POST".into()),
            );
            assert!(result.is_err_and(|error| error.contains("another sender still owns")));
            Ok(other.start.ok_or("fixture start absent")?.comment)
        },
    )?;
    assert_eq!(receipt["outcome"], "new_start_verified");
    Ok(())
}

#[test]
fn publication_start_pins_the_first_verified_comment_after_response_loss_or_remote_only_resume()
-> Result<(), String> {
    let case = case(Kind::StableGithub)?;
    for origin in ["lost response", "delayed readback", "fresh runner"] {
        let marker = intent_path();
        let visible = Cell::new(origin == "fresh runner");
        let replacement = Cell::new(false);
        let observe = || {
            let (inputs, mut observed) = observations(&case, visible.get())?;
            observed.runner.run_attempt = 1;
            if replacement.get() {
                observed
                    .durable
                    .consumption_index
                    .as_mut()
                    .map_err(|e| e.detail.clone())?
                    .last_mut()
                    .ok_or("missing start")?
                    .id += 1;
            }
            construct(inputs, observed)
        };
        let mut initial = observe()?;
        let first = record_with(
            &mut initial,
            (ISSUER_ID, ISSUER_LOGIN),
            CREATED,
            &marker,
            observe,
            |_, _, _| {
                visible.set(origin == "lost response");
                Err("response lost".into())
            },
        );
        if origin == "delayed readback" {
            assert!(first.is_err_and(|e| e.contains("no durable start")));
            visible.set(true);
        } else {
            assert_eq!(first?["comment_id"], 9001, "{origin}");
        }
        let verify = || -> Result<serde_json::Value, String> {
            let mut seen = observe()?;
            record_with(
                &mut seen,
                (ISSUER_ID, ISSUER_LOGIN),
                CREATED,
                &marker,
                observe,
                |_, _, _| Err("unexpected second POST".into()),
            )
        };
        assert_eq!(verify()?["comment_id"], 9001, "{origin}");
        replacement.set(true);
        assert!(
            verify().is_err_and(|e| e.contains("differs from the durable record")),
            "{origin}"
        );
    }
    Ok(())
}
