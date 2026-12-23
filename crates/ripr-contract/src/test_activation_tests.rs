//! Exercise the activation contract and its wire representation at the crate boundary.

use std::collections::BTreeSet;

use crate::domain::LanguageId;
use crate::domain::test_activation::*;
use serde_json::json;

fn registered(language: LanguageId, framework: &str) -> TestActivationFactV1 {
    TestActivationFactV1 {
        generation: ActivationGeneration::V1,
        identity: TestIdentity {
            language,
            framework: framework.into(),
            owner: "pkg/tests/subject".into(),
            test: "rejects_stale".into(),
        },
        registration: Registration::Registered,
        selection: Selection::Selected,
        activation: Activation::Active,
        expected_outcome: ExpectedOutcome::OrdinaryPass,
        certainty: FactCertainty::Established,
        currentness: FactCurrentness::Current,
        basis: ["source:decl:46", "config:default"]
            .map(String::from)
            .into(),
        limitations: BTreeSet::new(),
    }
}

fn check(
    fact: &TestActivationFactV1,
    stages: [bool; 5],
    blocker: Option<EligibilityBlocker>,
) -> Result<(), String> {
    let row = fact.oracle_eligibility();
    let actual = [
        row.may_establish_relation(),
        row.may_establish_activation(),
        row.may_establish_observation(),
        row.may_establish_discrimination(),
        row.may_be_repair_target(),
    ];
    if actual != stages
        || row.first_blocker() != blocker
        || row.identity() != &fact.identity
        || row.basis() != &fact.basis
    {
        return Err(format!("unexpected eligibility for {fact:?}: {row:?}"));
    }
    Ok(())
}

#[test]
fn language_native_identity_survives_without_framework_interpretation() -> Result<(), String> {
    for (language, framework) in [
        (LanguageId::Rust, "libtest"),
        (LanguageId::Python, "unittest"),
        (LanguageId::TypeScript, "vitest"),
        (LanguageId::JavaScript, "node:test"),
        (LanguageId::Perl, "Test2"),
    ] {
        let fact = registered(language, framework);
        let wire = serde_json::to_value(&fact).map_err(|e| e.to_string())?;
        let decoded: TestActivationFactV1 =
            serde_json::from_value(wire).map_err(|e| e.to_string())?;
        if decoded != fact {
            return Err("round-trip changed test identity or evidence".into());
        }
        check(&decoded, [true; 5], None)?;
    }
    Ok(())
}

#[test]
fn skip_expected_failure_and_conditional_have_distinct_ceilings() -> Result<(), String> {
    let mut row = registered(LanguageId::Python, "pytest");
    let related = [true, false, false, false, false];
    for activation in [
        Activation::InactiveSkip,
        Activation::ConditionalUnknown,
        Activation::QuarantinedIgnored,
        Activation::TodoPending,
        Activation::Unsupported,
        Activation::NotProven,
    ] {
        row.activation = activation;
        check(
            &row,
            related,
            Some(EligibilityBlocker::Activation(activation)),
        )?;
    }
    row.activation = Activation::Active;
    for outcome in [
        ExpectedOutcome::ExpectedFailure,
        ExpectedOutcome::KnownIssue,
        ExpectedOutcome::Unknown,
    ] {
        row.expected_outcome = outcome;
        check(
            &row,
            [true, true, false, false, false],
            Some(EligibilityBlocker::ExpectedOutcome(outcome)),
        )?;
    }
    Ok(())
}

#[test]
fn registration_selection_and_current_evidence_bound_each_case() -> Result<(), String> {
    let mut row = registered(LanguageId::Rust, "libtest");
    let related = [true, false, false, false, false];
    row.registration = Registration::Generated;
    row.activation = Activation::NotProven;
    check(
        &row,
        related,
        Some(EligibilityBlocker::Activation(Activation::NotProven)),
    )?;
    row.activation = Activation::Active;
    check(&row, [true; 5], None)?;
    row.registration = Registration::RegistrationOnly;
    check(
        &row,
        related,
        Some(EligibilityBlocker::Registration(
            Registration::RegistrationOnly,
        )),
    )?;
    for state in [Registration::Unsupported, Registration::NotProven] {
        row.registration = state;
        check(
            &row,
            [false; 5],
            Some(EligibilityBlocker::Registration(state)),
        )?;
    }
    row.registration = Registration::Registered;
    for state in [Selection::Filtered, Selection::Unknown] {
        row.selection = state;
        check(&row, related, Some(EligibilityBlocker::Selection(state)))?;
    }
    row.selection = Selection::NotApplicable;
    check(&row, [true; 5], None)?;
    for state in [FactCurrentness::Stale, FactCurrentness::Unknown] {
        row.currentness = state;
        check(
            &row,
            [false; 5],
            Some(EligibilityBlocker::Currentness(state)),
        )?;
    }
    row.currentness = FactCurrentness::Current;
    for certainty in [FactCertainty::Inferred, FactCertainty::Unknown] {
        row.certainty = certainty;
        check(
            &row,
            related,
            Some(EligibilityBlocker::Certainty(certainty)),
        )?;
    }
    Ok(())
}

#[test]
fn incomplete_provenance_or_identity_cannot_silently_grant_credit() -> Result<(), String> {
    let mut row = registered(LanguageId::Perl, "Test2");
    row.basis.clear();
    check(&row, [false; 5], Some(EligibilityBlocker::MissingBasis))?;
    row.basis.insert(" ".into());
    check(&row, [false; 5], Some(EligibilityBlocker::MissingBasis))?;
    row.identity.owner.clear();
    check(
        &row,
        [false; 5],
        Some(EligibilityBlocker::IncompleteIdentity),
    )
}

#[test]
fn semantic_digest_is_portable_sensitive_and_versioned() -> Result<(), String> {
    let base = registered(LanguageId::TypeScript, "vitest");
    let digest = base.semantic_digest()?;
    let mut row = base.clone();
    row.basis = base.basis.iter().rev().cloned().collect();
    if row.semantic_digest()? != digest {
        return Err("producer insertion order changed digest".into());
    }
    let mut changed = base.clone();
    changed.identity.owner = "another/package/tests".into();
    if changed.semantic_digest()? == digest {
        return Err("same-named test rebound across owners".into());
    }
    let mut changed = base.clone();
    changed.expected_outcome = ExpectedOutcome::ExpectedFailure;
    if changed.semantic_digest()? == digest {
        return Err("expected failure shared ordinary digest".into());
    }
    let wire = serde_json::to_value(&base).map_err(|e| e.to_string())?;
    for (key, value) in [
        ("generation", json!("test_activation_fact.v2")),
        ("selection", json!("process_passed")),
        ("activation", json!("assumed_active")),
        ("absolute_checkout", json!("/worker/test")),
        ("observed_at", json!("yesterday")),
    ] {
        let mut bad = wire.clone();
        bad.as_object_mut()
            .ok_or("expected object")?
            .insert(key.into(), value);
        if serde_json::from_value::<TestActivationFactV1>(bad).is_ok() {
            return Err(format!(
                "accepted nonsemantic metadata or unknown state in {key}"
            ));
        }
    }
    Ok(())
}

#[test]
fn one_tests_oracle_eligibility_cannot_flow_to_its_neighbor() -> Result<(), String> {
    let mut disabled = registered(LanguageId::JavaScript, "node:test");
    disabled.activation = Activation::InactiveSkip;
    let mut ordinary = registered(LanguageId::JavaScript, "node:test");
    ordinary.identity.test = "other_case".into();
    let first = disabled.oracle_eligibility();
    let second = ordinary.oracle_eligibility();
    if first.identity() == second.identity()
        || first.may_establish_discrimination()
        || !second.may_establish_discrimination()
        || !first.may_establish_relation()
    {
        return Err("eligibility moved between adjacent test identities".into());
    }
    Ok(())
}

#[test]
fn digests_bind_configuration_freshness_and_limitations() -> Result<(), String> {
    let base = registered(LanguageId::Rust, "libtest");
    let mut changed_basis = base.clone();
    changed_basis.basis.insert("cfg:target-linux".into());
    let mut stale = base.clone();
    stale.currentness = FactCurrentness::Stale;
    let mut limited = base.clone();
    limited.limitations.insert("macro_origin_unknown".into());
    let mut filtered = base.clone();
    filtered.selection = Selection::Filtered;
    let digests = [base, changed_basis, stale, limited, filtered]
        .iter()
        .map(TestActivationFactV1::semantic_digest)
        .collect::<Result<BTreeSet<_>, _>>()?;
    if digests.len() != 5 {
        return Err("semantic configuration and evidence changes shared a digest".into());
    }
    Ok(())
}
