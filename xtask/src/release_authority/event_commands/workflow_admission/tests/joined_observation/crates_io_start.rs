//! The crates.io capability is built only from a real admitted event whose
//! run has a durable start, on the crates.io route.

use super::*;
use crate::release_authority::event_commands::workflow_admission::crates_io::{archives, started};
use crate::release_authority::event_commands::workflow_admission::route::for_packet;
use crate::release_crates_io_transaction::CratesIoTransactionRequest;

/// The fixture case with the reviewed route's environment and credential.
fn routed(kind: Kind) -> Result<Case, String> {
    let mut case = case(kind)?;
    let (environment, credential) = match kind {
        Kind::StableCrates => ("crates-io-publish", "CARGO_REGISTRY_TOKEN"),
        _ => ("github-release-publish", "RIPR_GITHUB_RELEASE_TOKEN"),
    };
    case.packet_draft["environments"][0]["name"] = json!(environment);
    case.packet_draft["environments"][0]["credentials"] = json!([credential]);
    Ok(case)
}

#[test]
fn crates_io_capability_requires_this_runs_start_and_the_crates_route() -> Result<(), String> {
    let case = routed(Kind::StableCrates)?;
    let packet = parsed(&case.packet_draft)?;
    let route = for_packet(&packet)?;

    let (inputs, observed) = observations(&case, true)?;
    let admitted = construct(inputs, observed)?;
    let execution = started(&admitted, route)?;
    let authorization = execution.authorization();
    assert_eq!(authorization.authorization_id, packet.authorization_id);
    assert_eq!(
        authorization.transaction_request_id,
        packet.transaction_request_id
    );
    assert!(
        authorization
            .allowed_operations
            .contains("crates_io_publish")
    );
    let mut subjects = authorization.subjects.clone();
    subjects.sort();
    let request: CratesIoTransactionRequest =
        serde_json::from_value(case.request.clone()).map_err(|error| error.to_string())?;
    let mut expected: Vec<(String, String)> = request
        .packages
        .iter()
        .map(|node| {
            (
                format!("{}-{}.crate", node.name, node.version),
                node.crate_sha256.clone(),
            )
        })
        .collect();
    expected.sort();
    assert_eq!(
        subjects, expected,
        "bare-hex subjects the decision core compares"
    );
    assert_eq!((execution.run_id(), execution.run_attempt()), (202, 2));
    assert!(!execution.consumption_id().is_empty());

    // Admitted, but no durable start for this run: no capability.
    let (inputs, observed) = observations(&case, false)?;
    let unstarted = construct(inputs, observed)?;
    assert!(
        started(&unstarted, route).is_err_and(|error| error.contains("no durable execution start"))
    );

    // A started GitHub execution is not a crates.io capability.
    let github = case_with_start(Kind::StableGithub)?;
    let github_route = for_packet(github.packet()?)?;
    assert!(
        started(&github, github_route)
            .is_err_and(|error| error == "this publication route does not publish to crates.io")
    );
    Ok(())
}

fn case_with_start(kind: Kind) -> Result<VerifiedWorkflowEvent, String> {
    let (inputs, observed) = observations(&routed(kind)?, true)?;
    construct(inputs, observed)
}

#[test]
fn crates_io_archives_are_exactly_the_requested_retained_members() -> Result<(), String> {
    let case = case(Kind::StableCrates)?;
    let request: CratesIoTransactionRequest =
        serde_json::from_value(case.request.clone()).map_err(|error| error.to_string())?;
    let members = [
        ("support-0.2.0.crate", b"support".as_slice()),
        ("facade-0.11.0.crate", b"facade".as_slice()),
    ];
    let selected = archives(&request, members)?;
    assert_eq!(
        selected.get("support").map(Vec::as_slice),
        Some(b"support".as_slice())
    );
    assert_eq!(selected.len(), 2);
    for (refused, error) in [
        (
            vec![members[0]],
            "a requested package archive is not among the retained inputs",
        ),
        (
            vec![members[0], members[1], ("extra.crate", b"x".as_slice())],
            "the retained inputs hold a member outside the crates.io request",
        ),
        (
            vec![members[0], members[0], members[1]],
            "the retained inputs name one archive twice",
        ),
    ] {
        assert!(
            archives(&request, refused).is_err_and(|e| e == error),
            "{error}"
        );
    }
    Ok(())
}
