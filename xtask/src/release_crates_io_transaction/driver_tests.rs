use super::driver::{Outcome, RECEIPT_SCHEMA, Receipt, Transport, run};
use super::plan::{
    AggregateState, CratesIoTransactionRequest, Decision, PUBLISH_OPERATION, PackageNode,
    PackageObservation, PackageState, REQUEST_SCHEMA, RegistryInventory, RegistryObservation,
    StopKind, VerifiedAuthorization, package_set_sha256,
};
use super::simulate::{Fault, SimulatedRegistry};
use std::collections::BTreeSet;

fn hex(seed: char, len: usize) -> String {
    std::iter::repeat_n(seed, len).collect()
}

fn request() -> Result<CratesIoTransactionRequest, String> {
    request_requiring("ripr-contract")
}

/// The fixture set, with the facade naming its dependency as `dependency`.
fn request_requiring(dependency: &str) -> Result<CratesIoTransactionRequest, String> {
    let node = |name: &str, seed: char, requires: &[&str]| PackageNode {
        name: name.to_string(),
        version: "0.11.0".to_string(),
        crate_sha256: hex(seed, 64),
        size: 100,
        requires: requires.iter().map(|name| name.to_string()).collect(),
    };
    let packages = vec![
        node("ripr-contract", 'a', &[]),
        node("ripr", 'b', &[dependency]),
    ];
    let request = CratesIoTransactionRequest {
        schema: REQUEST_SCHEMA.to_string(),
        registry: "crates.io".to_string(),
        candidate_sha: hex('1', 40),
        candidate_tree: hex('2', 40),
        ship_packet_sha256: hex('c', 64),
        stable_decision_sha256: hex('d', 64),
        package_set_sha256: package_set_sha256(&packages)?,
        packages,
    };
    match request.violations().as_slice() {
        [] => Ok(request),
        violations => Err(format!("fixture request rejected: {violations:?}")),
    }
}

fn authorization(
    request: &CratesIoTransactionRequest,
    publish: bool,
) -> Result<VerifiedAuthorization, String> {
    let operations: &[&str] = if publish { &[PUBLISH_OPERATION] } else { &[] };
    Ok(VerifiedAuthorization {
        authorization_id: format!("sha256:{}", hex('f', 64)),
        transaction_request_id: request.request_id()?,
        allowed_operations: operations.iter().map(|name| name.to_string()).collect(),
        subjects: request
            .packages
            .iter()
            .map(|package| {
                (
                    format!("{}-{}.crate", package.name, package.version),
                    package.crate_sha256.clone(),
                )
            })
            .collect(),
    })
}

fn stop_kind(receipt: &Receipt) -> Option<StopKind> {
    match &receipt.last.decision {
        Decision::Stop { stop } => Some(stop.kind),
        Decision::Proceed { .. } => None,
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn rehearse(fault: Fault) -> Result<(Receipt, SimulatedRegistry), String> {
    let request = request()?;
    let mut registry = SimulatedRegistry::new(fault);
    let receipt = run(&request, &authorization(&request, true)?, &mut registry);
    Ok((receipt, registry))
}

#[test]
fn a_clean_run_uploads_each_package_once_in_dependency_order() -> Result<(), String> {
    let (receipt, registry) = rehearse(Fault::None)?;
    assert_eq!(receipt.schema, RECEIPT_SCHEMA);
    assert_eq!(receipt.outcome, Outcome::Complete);
    assert_eq!(receipt.attempted, names(&["ripr-contract", "ripr"]));
    assert_eq!(registry.published_count(), 2);
    assert_eq!(
        receipt.last.aggregate,
        AggregateState::PackageSetPublishedExact
    );

    // A second run over the complete set verifies and uploads nothing, even
    // with no publish authority and both attempts on record.
    let request = request()?;
    let mut registry = registry;
    let again = run(&request, &authorization(&request, false)?, &mut registry);
    assert_eq!(again.outcome, Outcome::Complete);
    assert_eq!(again.attempted, Vec::<String>::new());
    Ok(())
}

#[test]
fn a_partial_set_resumes_with_only_the_missing_upload() -> Result<(), String> {
    let request = request()?;
    let auth = authorization(&request, true)?;
    let mut registry = SimulatedRegistry::partial(&request, 1)?;
    let receipt = run(&request, &auth, &mut registry);
    assert_eq!(receipt.outcome, Outcome::Complete);
    assert_eq!(receipt.attempted, names(&["ripr"]));
    assert_eq!(registry.published_count(), 2);

    // The whole set is a state of this request; one more is not.
    let mut whole = SimulatedRegistry::partial(&request, 2)?;
    let receipt = run(&request, &auth, &mut whole);
    assert_eq!(receipt.outcome, Outcome::Complete);
    assert_eq!(receipt.attempted, Vec::<String>::new());
    assert_eq!(
        SimulatedRegistry::partial(&request, 3).err(),
        Some("cannot resume after 3 packages: the set has 2".to_string())
    );
    Ok(())
}

#[test]
fn a_dependency_spelled_as_the_registry_folds_it_is_the_same_package() -> Result<(), String> {
    let request = request_requiring("Ripr_Contract")?;
    let auth = authorization(&request, true)?;
    let mut registry = SimulatedRegistry::new(Fault::None);
    let receipt = run(&request, &auth, &mut registry);
    assert_eq!(receipt.outcome, Outcome::Complete);
    assert_eq!(receipt.attempted, names(&["ripr-contract", "ripr"]));
    assert_eq!(registry.published_count(), 2);
    Ok(())
}

#[test]
fn every_fault_holds_the_set_without_a_second_upload_of_any_package() -> Result<(), String> {
    let cases = [
        // Reported success, nothing appeared: the attempt is spent.
        (
            Fault::PublishLost,
            Outcome::Stopped,
            Some(StopKind::AttemptConsumed),
            0,
        ),
        (
            Fault::PublishesOtherBytes,
            Outcome::Stopped,
            Some(StopKind::ImmutableConflict),
            1,
        ),
        // Published but not readable yet: hold, and do not upload the dependent.
        (
            Fault::PropagationDelay,
            Outcome::Stopped,
            Some(StopKind::RegistryUnavailable),
            1,
        ),
        (
            Fault::PublishErrorAfterApply,
            Outcome::WriteOutcomeUnknown,
            None,
            1,
        ),
    ];
    for (fault, outcome, stop, published) in cases {
        let (receipt, registry) = rehearse(fault)?;
        assert_eq!(receipt.outcome, outcome, "{fault:?}");
        assert_eq!(stop_kind(&receipt), stop, "{fault:?}");
        assert_eq!(receipt.attempted, names(&["ripr-contract"]), "{fault:?}");
        assert_eq!(registry.published_count(), published, "{fault:?}");
    }
    // After the failed-but-applied upload the receipt shows the registry as
    // read afterwards: the support package exact, the facade still to come.
    let (receipt, _) = rehearse(Fault::PublishErrorAfterApply)?;
    assert_eq!(receipt.detail, "simulated: connection reset");
    assert_eq!(
        receipt.last.packages,
        vec![
            ("ripr-contract".to_string(), PackageState::ExactExisting),
            ("ripr".to_string(), PackageState::AbsentAdmitted),
        ]
    );
    assert_eq!(
        receipt.last.aggregate,
        AggregateState::PartialPublicationHold
    );

    // The propagation hold clears on a later run, which uploads only the facade.
    let request = request()?;
    let auth = authorization(&request, true)?;
    let mut registry = SimulatedRegistry::new(Fault::PropagationDelay);
    let held = run(&request, &auth, &mut registry);
    assert_eq!(stop_kind(&held), Some(StopKind::RegistryUnavailable));
    // The upload could not be read back: that is not "nothing published".
    assert_eq!(
        held.last.aggregate,
        AggregateState::PublicationNotEstablished
    );
    let resumed = run(&request, &auth, &mut registry);
    assert_eq!(resumed.outcome, Outcome::Complete);
    assert_eq!(resumed.attempted, names(&["ripr"]));

    // The lost upload stays held on every later run under this authorization.
    let mut registry = SimulatedRegistry::new(Fault::PublishLost);
    for _run in 0..3 {
        let receipt = run(&request, &auth, &mut registry);
        assert_eq!(stop_kind(&receipt), Some(StopKind::AttemptConsumed));
        // Both sources read the package as absent, so the aggregate says
        // so; the spent attempt is what the stop carries.
        assert_eq!(receipt.last.aggregate, AggregateState::NothingPublished);
    }
    assert_eq!(registry.published_count(), 0);
    Ok(())
}

#[test]
fn a_run_without_publish_authority_uploads_nothing() -> Result<(), String> {
    let request = request()?;
    let mut registry = SimulatedRegistry::new(Fault::None);
    let receipt = run(&request, &authorization(&request, false)?, &mut registry);
    assert_eq!(receipt.outcome, Outcome::Stopped);
    assert_eq!(stop_kind(&receipt), Some(StopKind::NotAuthorized));
    assert_eq!(receipt.attempted, Vec::<String>::new());
    assert_eq!(registry.published_count(), 0);
    Ok(())
}

/// A transport that keeps no attempt record and whose uploads never appear.
struct Forgetful {
    uploads: usize,
}

impl Transport for Forgetful {
    fn observe(&mut self, request: &CratesIoTransactionRequest) -> RegistryInventory {
        RegistryInventory {
            request_id: request.request_id().unwrap_or_default(),
            packages: request
                .packages
                .iter()
                .map(|package| PackageObservation {
                    name: package.name.clone(),
                    registry: RegistryObservation::Absent,
                })
                .collect(),
            attempted: BTreeSet::new(),
        }
    }

    fn publish(
        &mut self,
        _request: &CratesIoTransactionRequest,
        _name: &str,
    ) -> Result<(), String> {
        self.uploads += 1;
        // Bound the run so a driver that keeps uploading fails instead of hanging.
        if self.uploads > 3 {
            return Err("uploaded the same package again".to_string());
        }
        Ok(())
    }
}

#[test]
fn the_driver_never_repeats_an_upload_even_if_the_transport_forgets_it() -> Result<(), String> {
    let request = request()?;
    let mut transport = Forgetful { uploads: 0 };
    let receipt = run(&request, &authorization(&request, true)?, &mut transport);
    assert_eq!(transport.uploads, 1);
    assert_eq!(receipt.outcome, Outcome::Stopped);
    assert_eq!(stop_kind(&receipt), Some(StopKind::AttemptConsumed));
    assert_eq!(receipt.attempted, names(&["ripr-contract"]));
    Ok(())
}

#[test]
fn fault_names_parse_exactly() {
    assert_eq!(Fault::parse("none"), Ok(Fault::None));
    assert_eq!(Fault::parse("publish_lost"), Ok(Fault::PublishLost));
    assert_eq!(
        Fault::parse("publish_error_after_apply"),
        Ok(Fault::PublishErrorAfterApply)
    );
    assert_eq!(
        Fault::parse("publishes_other_bytes"),
        Ok(Fault::PublishesOtherBytes)
    );
    assert_eq!(
        Fault::parse("propagation_delay"),
        Ok(Fault::PropagationDelay)
    );
    for unknown in ["None", "", "publish"] {
        assert_eq!(
            Fault::parse(unknown),
            Err(format!("unknown fault `{unknown}`"))
        );
    }
}
