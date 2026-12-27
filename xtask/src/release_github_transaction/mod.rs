//! Exact, no-clobber, resumable GitHub release publication (ripr#1644).
//!
//! A typed request, classification of observed remote state, and the single
//! next step. `release-github-transaction-plan` evaluates supplied files.
//! `release-github-transaction-observe` only reads GitHub (GET requests and
//! `gh attestation verify`) and prints the inventory the plan consumes.
//! `release-github-transaction-rehearse` drives the whole transaction against
//! an in-memory remote. None of those commands mutates remote state. The live
//! transport in `live.rs` writes only when `release-authority publish-github`
//! (ripr#1646) hands it an admitted, started workflow event.
//! The exact annotated tag is reserved by ripr#1652 before this transaction;
//! no decision or rehearsal step creates or replaces it.

mod custody;
mod driver;
#[cfg(test)]
mod driver_tests;
mod http;
mod inventory;
mod live;
pub(crate) mod model;
mod observe;
#[cfg(test)]
mod observe_tests;
mod origin;
mod origin_archive;
mod origin_http;
mod plan;
mod simulate;
#[cfg(test)]
mod tests;
mod workflow_input_bundle;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub(crate) use custody::inspect_retained_github_payload;
pub(crate) use driver::Outcome;
pub(crate) use live::publish_admitted;
pub(crate) use observe::published_release_exists;
pub(crate) use origin::CapturedRetained;
pub(crate) use plan::{AuthorizedSubject, ProvenancePolicy, VerifiedAuthorization};
pub(crate) use workflow_input_bundle::capture_workflow_input_bundle;

/// Capture the complete retained catalog through fixed-host GETs. The
/// authorizer's sealed input value is required; a diagnostic receipt or
/// caller-shaped catalog cannot construct this production capture.
pub(crate) fn capture_retained_inputs(
    ship: &crate::release_authority::publication_inputs::VerifiedShipInputs,
) -> Result<CapturedRetained<'_>, String> {
    CapturedRetained::capture(&mut origin_http::OriginRead, ship)
}

#[cfg(test)]
pub(crate) use observe::{GitHubRead as RetainedOriginReader, Response as RetainedOriginResponse};

/// Substitute only the byte-read I/O in the joined authority control. The
/// real sealed input constructor and complete capture still run unchanged.
#[cfg(test)]
pub(crate) fn capture_retained_inputs_with_reader<'a>(
    ship: &'a crate::release_authority::publication_inputs::VerifiedShipInputs,
    reader: &mut dyn RetainedOriginReader,
) -> Result<CapturedRetained<'a>, String> {
    CapturedRetained::capture(reader, ship)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &str, what: &str) -> Result<T, String> {
    let bytes =
        fs::read(Path::new(path)).map_err(|error| format!("read {what} {path}: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("parse {what} {path}: {error}"))
}

/// Exactly the three `--flag <path>` pairs, each once, in any order.
fn paths(args: &[String]) -> Result<BTreeMap<&'static str, String>, String> {
    const FLAGS: [&str; 3] = ["--request", "--authorization", "--inventory"];
    let mut found = BTreeMap::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let Some(name) = FLAGS.iter().find(|flag| *flag == arg) else {
            return Err(format!("unexpected argument `{arg}`"));
        };
        let value = rest.next().ok_or_else(|| format!("{name} needs a path"))?;
        if found.insert(*name, value.clone()).is_some() {
            return Err(format!("{name} given more than once"));
        }
    }
    match FLAGS.iter().find(|flag| !found.contains_key(*flag)) {
        Some(missing) => Err(format!("missing {missing} <path>")),
        None => Ok(found),
    }
}

/// `release-github-transaction-plan`: print the decision for supplied files.
/// Exit is nonzero for a stop, so a caller cannot read a refusal as a plan.
pub(crate) fn plan_command(args: &[String]) -> Result<(), String> {
    let paths = paths(args)?;
    let path = |name: &str| paths.get(name).map(String::as_str).unwrap_or_default();
    let request: model::GitHubReleaseTransactionRequest = read_json(path("--request"), "request")?;
    let authorization: plan::VerifiedAuthorization =
        read_json(path("--authorization"), "authorization")?;
    let inventory: inventory::RemoteInventory = read_json(path("--inventory"), "inventory")?;
    let planned = plan::decide(&request, &authorization, &inventory);
    let rendered = serde_json::to_string_pretty(&planned)
        .map_err(|error| format!("render decision: {error}"))?;
    println!("{rendered}");
    match planned.decision {
        plan::Decision::Proceed { .. } => Ok(()),
        plan::Decision::Stop { stop } => Err(format!(
            "release-github-transaction-plan: stop ({:?}): {}",
            stop.kind, stop.detail
        )),
    }
}

/// `release-github-transaction-observe`: read the request's tag and release
/// state from GitHub and print the inventory. It only reads.
pub(crate) fn observe_command(args: &[String]) -> Result<(), String> {
    let [flag, path] = args else {
        return Err("usage: release-github-transaction-observe --request <request.json>".into());
    };
    if flag != "--request" {
        return Err(format!("unexpected argument `{flag}`"));
    }
    let request: model::GitHubReleaseTransactionRequest = read_json(path, "request")?;
    let violations = request.violations();
    if !violations.is_empty() {
        // A rejected request is never turned into remote reads.
        return Err(format!("request rejected: {}", violations.join("; ")));
    }
    let inventory = observe::observe(&mut observe::GhCli, &mut observe::GhAttestation, &request);
    let rendered = serde_json::to_string_pretty(&inventory)
        .map_err(|error| format!("render inventory: {error}"))?;
    println!("{rendered}");
    Ok(())
}

/// `release-github-transaction-rehearse`: drive the whole transaction against
/// an in-memory remote and print the receipt. It reads and writes nothing
/// outside the process. Exit is nonzero unless the rehearsal completes with
/// the simulated release public.
pub(crate) fn rehearse_command(args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: release-github-transaction-rehearse --request <request.json> --authorization <authorization.json> [--fault <fault> | --resume-after <uploads>]";
    let (request, authorization, option) = match args {
        [r, request, a, authorization, option @ ..]
            if r == "--request" && a == "--authorization" =>
        {
            (request, authorization, option)
        }
        _ => return Err(USAGE.to_string()),
    };
    let request: model::GitHubReleaseTransactionRequest = read_json(request, "request")?;
    let authorization: plan::VerifiedAuthorization = read_json(authorization, "authorization")?;
    let mut remote = match option {
        [] => simulate::SimulatedRemote::new(&authorization, simulate::Fault::None),
        [flag, fault] if flag == "--fault" => {
            simulate::SimulatedRemote::new(&authorization, simulate::Fault::parse(fault)?)
        }
        [flag, uploads] if flag == "--resume-after" => {
            let uploads = uploads
                .parse()
                .map_err(|error| format!("--resume-after {uploads}: {error}"))?;
            simulate::SimulatedRemote::interrupted(&request, &authorization, uploads)?
        }
        _ => return Err(USAGE.to_string()),
    };
    let receipt = driver::run(&request, &authorization, &mut remote);
    let rendered = serde_json::to_string_pretty(&receipt)
        .map_err(|error| format!("render receipt: {error}"))?;
    println!("{rendered}");
    match receipt.outcome {
        driver::Outcome::Complete if remote.is_public() => Ok(()),
        outcome => Err(format!(
            "release-github-transaction-rehearse: {outcome:?}: {}",
            receipt.detail
        )),
    }
}

/// Whether the decision core refuses `authorization` as naming another
/// request. Lets the packet projection be checked against the real core.
#[cfg(test)]
pub(crate) fn authorization_mismatch(
    request: &model::GitHubReleaseTransactionRequest,
    authorization: &plan::VerifiedAuthorization,
    inventory: &inventory::RemoteInventory,
) -> bool {
    matches!(
        plan::decide(request, authorization, inventory).decision,
        plan::Decision::Stop { stop } if stop.kind == plan::StopKind::AuthorizationMismatch
    )
}

#[cfg(test)]
pub(crate) fn empty_inventory_for(
    request: &model::GitHubReleaseTransactionRequest,
) -> inventory::RemoteInventory {
    inventory::RemoteInventory {
        repository: request.repository.clone(),
        tag_name: request.tag.clone(),
        provenance: request.provenance.clone(),
        tag: inventory::TagObservation::Absent,
        releases: inventory::ReleasesObservation::Listed {
            releases: Vec::new(),
        },
        attestations: Vec::new(),
    }
}
