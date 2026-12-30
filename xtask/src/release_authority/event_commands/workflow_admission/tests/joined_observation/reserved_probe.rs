//! The reserved probe over the real admission, route and consumption owners.
//! Only the network, clock and release lookup are substituted.
use super::*;
use crate::release_authority::event_commands::workflow_admission::probe::{consumed, evaluate};
use crate::release_authority::release_authorization_consumption::ConsumptionRecord;

const PROBED: &str = "2026-11-21T07:30:00Z";
const CLOSED: &str = "2026-11-21T07:45:00Z";

fn probe() -> Result<VerifiedWorkflowEvent, String> {
    let (inputs, observed) = observations_of(&draft(Kind::Probe), false)?;
    construct(inputs, observed)
}

fn no_release(_repository: &str, _tag: &str) -> Result<bool, String> {
    Ok(false)
}

fn posted(id: u64, issue: u64, body: &str, at: &str) -> CommentObservation {
    CommentObservation {
        id,
        issue,
        author_id: ISSUER_ID,
        author_login: ISSUER_LOGIN.into(),
        created_at: at.into(),
        updated_at: at.into(),
        body: body.into(),
    }
}

/// The durable side after `bodies` were posted and the tag became `remote`.
fn durable_after(
    bodies: &[&str],
    remote: impl FnOnce(&Durable) -> RemoteTag,
) -> Result<Durable, String> {
    let (_, observed) = observations_of(&draft(Kind::Probe), false)?;
    let mut durable = observed.durable;
    let packet = durable.packet().ok_or("fixture packet")?.clone();
    let index = durable
        .consumption_index
        .as_mut()
        .map_err(|error| error.detail.clone())?;
    for (id, body) in (9100..).zip(bodies) {
        index.push(posted(id, packet.record_issue, body, PROBED));
    }
    let index = index.clone();
    durable.remote = remote(&durable);
    durable.consumption = state_of(
        Ok(index.as_slice()),
        &durable.policy,
        &packet,
        durable.expected_tag_object.as_deref(),
        &durable.remote,
    );
    Ok(durable)
}

#[test]
fn a_real_probe_event_is_admitted_and_every_publication_owner_refuses_it() -> Result<(), String> {
    let admitted = probe()?;
    let asked = std::cell::RefCell::new(None);
    let (receipt, comment) = evaluate(&admitted, PROBED, |repository, tag| {
        *asked.borrow_mut() = Some((repository.to_string(), tag.to_string()));
        Ok(false)
    })?;
    let packet = admitted.packet()?;
    assert_eq!(
        asked.into_inner(),
        Some((
            packet.repository_name.clone(),
            format!("v{}", packet.version)
        ))
    );
    assert_eq!(receipt["outcome"], "admitted_without_publication_route");
    assert_eq!(
        receipt["classification"],
        json!({
            "reserved_probe": true, "public_rc": false,
            "stable_core": false, "stable_channel_continuation": false,
        })
    );
    // The refusals are the production owners' own words, not a restatement.
    assert_eq!(
        receipt["publication_refusals"],
        json!([
            {"owner": "publication_route",
             "refusal": "this publication route does not support the selected transaction"},
            {"owner": "publication_concurrency",
             "refusal": "this publication route does not support the selected transaction"},
            {"owner": "github_release_writer",
             "refusal": "the admitted packet is not a GitHub transaction"},
        ])
    );
    for claim in [
        "live_write_authority",
        "execution_start_written",
        "external_mutation_attempts",
        "publication_credentials_requested",
        "published_github_release_for_tag",
    ] {
        assert_eq!(receipt[claim], false, "{claim}");
    }
    let record = ConsumptionRecord::checked_comment(
        &admitted.durable.policy,
        packet,
        &posted(9100, packet.record_issue, &comment, PROBED),
    )?
    .ok_or("the cleanup record does not name this probe")?;
    assert_eq!(record.state, State::CleanupPending);
    assert_eq!(record.run_id, admitted.runner.run_id);
    assert_eq!(
        receipt["cleanup_pending_consumption_id"],
        record.consumption_id
    );
    Ok(())
}

#[test]
fn a_probe_receipt_is_refused_for_a_release_or_an_unclean_probe() -> Result<(), String> {
    // A packet that can publish never becomes a probe, whatever its tag.
    for kind in [Kind::StableGithub, Kind::StableCrates] {
        let (inputs, observed) = observations_of(&draft(kind), false)?;
        let admitted = construct(inputs, observed)?;
        assert_eq!(
            evaluate(&admitted, PROBED, no_release).err().as_deref(),
            Some("the authorization is not a reserved probe"),
            "{kind:?}"
        );
    }
    let admitted = probe()?;
    assert!(
        evaluate(&admitted, PROBED, |_, _| Ok(true))
            .is_err_and(|error| error.contains("treat it as an incident"))
    );
    // An unreadable release state is not an absent release.
    assert_eq!(
        evaluate(&admitted, PROBED, |_, _| Err("HTTP 503".into()))
            .err()
            .as_deref(),
        Some("HTTP 503")
    );
    Ok(())
}

#[test]
fn a_probe_is_consumed_only_after_its_record_and_its_deletion() -> Result<(), String> {
    let (_, pending) = evaluate(&probe()?, PROBED, no_release)?;
    let absent = |_: &Durable| RemoteTag::Absent;
    let present = |durable: &Durable| {
        RemoteTag::Present(durable.expected_tag_object.clone().unwrap_or_default())
    };

    let comment = consumed(&durable_after(&[&pending], absent)?, CLOSED)?;
    // Posting the rendered record is what closes the authorization.
    let closed = durable_after(&[&pending, &comment], absent)?;
    assert_eq!(closed.consumption.state, State::Consumed);
    assert_eq!(closed.consumption.records.len(), 2);

    let refusal = |durable: Durable| consumed(&durable, CLOSED).err().unwrap_or_default();
    let still_there = refusal(durable_after(&[&pending], present)?);
    assert!(still_there.contains("still exists"), "{still_there}");
    let unreadable = refusal(durable_after(&[&pending], |_| {
        RemoteTag::Unavailable("offline".into())
    })?);
    assert!(unreadable.contains("could not be read"), "{unreadable}");
    // A deleted tag with no earlier record is not evidence of a probe run.
    let unrecorded = refusal(durable_after(&[], absent)?);
    assert!(unrecorded.contains("cleanup_pending"), "{unrecorded}");
    let again = refusal(closed);
    assert!(again.contains("nothing later"), "{again}");
    Ok(())
}
