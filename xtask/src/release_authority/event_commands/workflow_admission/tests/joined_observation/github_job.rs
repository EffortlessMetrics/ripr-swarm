//! The GitHub publication job preconditions over the real admission join.
use super::*;
use crate::release_authority::event_commands::workflow_admission::{github_publish, route};
use crate::release_authority::release_authorization_packet::tests::draft;

/// The reviewed route of `kind`. Route admission itself is covered by the
/// route tests; here it only names the channel and environment.
fn reviewed_route(kind: Kind) -> Result<route::PublicationRoute, String> {
    let mut value = draft(kind);
    let (environment, credential) = match kind {
        Kind::StableCrates => ("crates-io-publish", "CARGO_REGISTRY_TOKEN"),
        _ => ("github-release-publish", "RIPR_GITHUB_RELEASE_TOKEN"),
    };
    value["environments"][0]["name"] = json!(environment);
    value["environments"][0]["credentials"] = json!([credential]);
    route::for_packet(&parsed(&value)?)
}

#[test]
fn github_publication_needs_its_route_environment_and_this_runs_start() -> Result<(), String> {
    let github = case(Kind::StableGithub)?;
    let (inputs, observed) = observations(&github, true)?;
    let started = construct(inputs, observed)?;
    let route = reviewed_route(Kind::StableGithub)?;
    github_publish::check_job(&started, route, Some(route.environment()))?;
    for environment in [None, Some("another-environment")] {
        let Err(_) = github_publish::check_job(&started, route, environment) else {
            return Err(format!("environment {environment:?} must be refused"));
        };
    }
    let (inputs, observed) = observations(&github, false)?;
    let unstarted = construct(inputs, observed)?;
    match github_publish::check_job(&unstarted, route, Some(route.environment())) {
        Err(reason) if reason.contains("record-publication-start") => {}
        other => {
            return Err(format!(
                "a run without its start must be refused: {other:?}"
            ));
        }
    }

    let crates = case(Kind::StableCrates)?;
    let (inputs, observed) = observations(&crates, true)?;
    let admitted = construct(inputs, observed)?;
    let crates_route = reviewed_route(Kind::StableCrates)?;
    match github_publish::check_job(&admitted, crates_route, Some(crates_route.environment())) {
        Err(reason) if reason.contains("not a GitHub publication") => Ok(()),
        other => Err(format!("a crates.io route must be refused: {other:?}")),
    }
}
