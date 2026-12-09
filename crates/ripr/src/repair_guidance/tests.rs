#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "repair_guidance"))]
use super::*;
use crate::domain::DiscriminatorShape;
use std::fmt::{Debug, Display};

fn expect_error<T: Debug, E: Display>(result: Result<T, E>, expected: &str) -> Result<(), String> {
    match result {
        Ok(value) => Err(format!(
            "expected error containing `{expected}`, got success: {value:?}"
        )),
        Err(error) if error.to_string().contains(expected) => Ok(()),
        Err(error) => Err(format!(
            "expected error containing `{expected}`, got `{error}`"
        )),
    }
}

fn seam_facts<'a>(derived_example: Option<&'a str>) -> SeamAssertionFacts<'a> {
    SeamAssertionFacts {
        derived_example,
        kind: AssertionKind::ExactReturnValue,
        basis: None,
        observer_required: None,
        verification_only: false,
        fix_site_only: false,
        stale: false,
    }
}

fn unresolved_assertion() -> AssertionGuidance {
    AssertionGuidance::Unresolved {
        reason: GuidanceReason::NoBehavioralDiscriminatorDerived,
        recovery: GuidanceRecovery::InspectFixSite,
    }
}

#[test]
fn typed_guidance_tokens_cover_every_wire_variant() -> Result<(), String> {
    let reasons = [
        (GuidanceReason::ProducerFactAbsent, "producer_fact_absent"),
        (
            GuidanceReason::NoBehavioralDiscriminatorDerived,
            "no_behavioral_discriminator_derived",
        ),
        (
            GuidanceReason::ObserverNotStaticallyVisible,
            "observer_not_statically_visible",
        ),
        (
            GuidanceReason::RouteIsInspectionOnly,
            "route_is_inspection_only",
        ),
        (
            GuidanceReason::RouteIsVerificationOnly,
            "route_is_verification_only",
        ),
        (
            GuidanceReason::StaticLimitationBlocksDerivation,
            "static_limitation_blocks_derivation",
        ),
        (GuidanceReason::SnapshotStale, "snapshot_stale"),
        (
            GuidanceReason::CrossLanguageOracleUnresolved,
            "cross_language_oracle_unresolved",
        ),
    ];
    for (reason, expected) in reasons {
        if reason.as_str() != expected {
            return Err(format!("guidance reason token changed: {reason:?}"));
        }
    }

    let recoveries = [
        (GuidanceRecovery::InspectFixSite, "inspect_fix_site"),
        (GuidanceRecovery::RunExplain, "run_explain"),
        (
            GuidanceRecovery::AddObserverThenAssert,
            "add_observer_then_assert",
        ),
        (GuidanceRecovery::RefreshAnalysis, "refresh_analysis"),
        (
            GuidanceRecovery::ReviewExternalOracle,
            "review_external_oracle",
        ),
        (
            GuidanceRecovery::NoRecoveryAvailable,
            "no_recovery_available",
        ),
    ];
    for (recovery, expected) in recoveries {
        if recovery.as_str() != expected {
            return Err(format!("guidance recovery token changed: {recovery:?}"));
        }
    }

    let states = [
        (DiscriminatorState::Present, "present"),
        (DiscriminatorState::NotProduced, "not_produced"),
        (DiscriminatorState::NotApplicable, "not_applicable"),
        (DiscriminatorState::StaticLimitation, "static_limitation"),
        (DiscriminatorState::Stale, "stale"),
    ];
    for (state, expected) in states {
        if state.as_str() != expected {
            return Err(format!("discriminator state token changed: {state:?}"));
        }
    }
    Ok(())
}

#[test]
fn concrete_discriminator_round_trips_with_its_producer_basis() -> Result<(), String> {
    let facts = GapRouteGuidanceFacts {
        missing_discriminator: Some("boundary value 0"),
        ..GapRouteGuidanceFacts::default()
    };
    let availability = DiscriminatorAvailability::from_gap_route(facts)?;
    assert_eq!(
        availability,
        DiscriminatorAvailability::Present {
            text: "boundary value 0".to_string(),
            basis: DiscriminatorBasis::ActivationEvidenceFact,
        }
    );

    let expected = availability.view();
    let json = serde_json::to_string(&expected)
        .map_err(|error| format!("serialize discriminator view failed: {error}"))?;
    let actual: DiscriminatorGuidanceView = serde_json::from_str(&json)
        .map_err(|error| format!("parse discriminator view failed: {error}"))?;
    assert_eq!(actual, expected);
    assert_eq!(
        actual.basis,
        Some(DiscriminatorBasis::ActivationEvidenceFact)
    );
    Ok(())
}

#[test]
fn adjacent_prose_cannot_become_a_discriminator() -> Result<(), String> {
    let facts = GapRouteGuidanceFacts {
        missing_discriminator: None,
        assertion_shape: Some("assert the returned value"),
        changed_behavior: Some("the predicate boundary moved"),
        ..GapRouteGuidanceFacts::default()
    };
    let availability = DiscriminatorAvailability::from_gap_route(facts)?;
    assert_eq!(
        availability,
        DiscriminatorAvailability::NotProduced {
            reason: GuidanceReason::ProducerFactAbsent,
            recovery: GuidanceRecovery::InspectFixSite,
        }
    );

    let view = availability.view();
    assert_eq!(view.text, None);
    assert_eq!(view.basis, None);

    let json = serde_json::to_value(&view)
        .map_err(|error| format!("serialize discriminator view failed: {error}"))?;
    assert_eq!(json["text"], serde_json::Value::Null);
    assert_eq!(json["state"], serde_json::json!("not_produced"));
    Ok(())
}

#[test]
fn absent_discriminator_cannot_serialize_as_a_concrete_string() -> Result<(), String> {
    let forged = serde_json::json!({
        "state": "not_produced",
        "text": "assert the returned value",
        "basis": null,
        "reason": "producer_fact_absent",
        "recovery": "inspect_fix_site",
        "static_limit_kind": null
    });
    expect_error(
        serde_json::from_value::<DiscriminatorGuidanceView>(forged),
        "cannot carry text or basis",
    )?;

    let missing_basis = serde_json::json!({
        "state": "present",
        "text": "boundary value 0",
        "basis": null,
        "reason": null,
        "recovery": null,
        "static_limit_kind": null
    });
    expect_error(
        serde_json::from_value::<DiscriminatorGuidanceView>(missing_basis),
        "requires a producer basis",
    )
}

#[test]
fn concrete_assertion_requires_code_plus_producer_basis() -> Result<(), String> {
    let without_basis =
        AssertionGuidance::from_seam_facts(seam_facts(Some("assert_eq!(actual, 0)")))?;
    assert_eq!(
        without_basis,
        AssertionGuidance::Unresolved {
            reason: GuidanceReason::ProducerFactAbsent,
            recovery: GuidanceRecovery::InspectFixSite,
        }
    );
    assert_eq!(without_basis.view().example, None);

    let with_basis = AssertionGuidance::from_seam_facts(SeamAssertionFacts {
        basis: Some(AssertionBasis::SeamRequiredDiscriminator),
        ..seam_facts(Some("assert_eq!(actual, 0)"))
    })?;
    assert_eq!(
        with_basis,
        AssertionGuidance::Concrete {
            kind: AssertionKind::ExactReturnValue,
            example: "assert_eq!(actual, 0)".to_string(),
            basis: AssertionBasis::SeamRequiredDiscriminator,
        }
    );

    let forged = serde_json::json!({
        "state": "concrete",
        "example": "assert_eq!(actual, expected)",
        "kind": null,
        "basis": null,
        "observer_kind": null,
        "reason": null,
        "recovery": null
    });
    expect_error(
        serde_json::from_value::<AssertionGuidanceView>(forged),
        "requires an assertion kind and producer basis",
    )
}

#[test]
fn concrete_guidance_round_trips_with_example_kind_and_basis() -> Result<(), String> {
    // The one case where a packet legitimately emits paste-ready guidance.
    // Everything else in this module is about refusing to; this pins that
    // the permitted path still projects and survives a round trip intact.
    let discriminator = DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
        missing_discriminator: Some("amount == discount_threshold"),
        ..GapRouteGuidanceFacts::default()
    })?;
    let assertion = AssertionGuidance::from_seam_facts(SeamAssertionFacts {
        basis: Some(AssertionBasis::ObservedValueFact),
        ..seam_facts(Some("assert_eq!(discounted_total(100), 90)"))
    })?;

    let view = assertion.view();
    assert_eq!(view.state, AssertionState::Concrete);
    assert_eq!(
        view.example.as_deref(),
        Some("assert_eq!(discounted_total(100), 90)")
    );
    assert_eq!(view.kind, Some(AssertionKind::ExactReturnValue));
    assert_eq!(view.basis, Some(AssertionBasis::ObservedValueFact));
    assert_eq!(view.observer_kind, None);
    assert_eq!(view.reason, None);
    assert_eq!(view.recovery, None);

    let expected = RepairGuidance::new(&discriminator, &assertion)?;
    let json = serde_json::to_string(&expected)
        .map_err(|error| format!("serialize concrete guidance failed: {error}"))?;
    let actual: RepairGuidance = serde_json::from_str(&json)
        .map_err(|error| format!("parse concrete guidance failed: {error}"))?;
    assert_eq!(actual, expected);
    assert_eq!(actual.semantic_digest()?, expected.semantic_digest()?);
    Ok(())
}

#[test]
fn every_assertion_kind_has_a_distinct_stable_wire_token() -> Result<(), String> {
    let kinds = [
        (AssertionKind::ExactReturnValue, "exact_return_value"),
        (AssertionKind::ExactErrorVariant, "exact_error_variant"),
        (AssertionKind::FieldEquality, "field_equality"),
        (AssertionKind::SideEffectObserver, "side_effect_observer"),
        (AssertionKind::MatchResult, "match_result"),
        (AssertionKind::CallExpectation, "call_expectation"),
    ];
    for (kind, token) in kinds {
        let guidance = AssertionGuidance::from_seam_facts(SeamAssertionFacts {
            kind,
            basis: Some(AssertionBasis::SeamRequiredDiscriminator),
            ..seam_facts(Some("assert_eq!(actual, 0)"))
        })?;
        let json = serde_json::to_value(guidance.view())
            .map_err(|error| format!("serialize assertion view failed: {error}"))?;
        assert_eq!(json["kind"], serde_json::json!(token));
    }
    Ok(())
}

#[test]
fn a_stale_snapshot_suppresses_the_classified_seam_fact_too() -> Result<(), String> {
    // The gap-ledger adapter's staleness precedence is covered elsewhere;
    // the classified-seam adapter has the same rule and must not diverge.
    let fact = MissingDiscriminatorFact {
        value: "boundary value 0".to_string(),
        reason: "no test observes the boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    };
    let stale = DiscriminatorAvailability::from_missing_discriminator_fact(Some(&fact), true)?;
    assert_eq!(
        stale,
        DiscriminatorAvailability::Stale {
            reason: GuidanceReason::SnapshotStale,
            refresh: GuidanceRecovery::RefreshAnalysis,
        }
    );
    assert_eq!(stale.view().text, None);

    let stale_via_gap = DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
        missing_discriminator: Some("boundary value 0"),
        stale: true,
        ..GapRouteGuidanceFacts::default()
    })?;
    assert_eq!(stale, stale_via_gap);
    Ok(())
}

#[test]
fn non_concrete_assertion_states_serialize_example_as_null() -> Result<(), String> {
    let cases = [
        AssertionGuidance::from_seam_facts(SeamAssertionFacts {
            observer_required: Some(ObserverKind::SideEffectSink),
            ..seam_facts(Some("assert_eq!(actual, expected)"))
        })?,
        AssertionGuidance::from_seam_facts(SeamAssertionFacts {
            fix_site_only: true,
            ..seam_facts(Some("assert_eq!(actual, expected)"))
        })?,
        AssertionGuidance::from_seam_facts(SeamAssertionFacts {
            verification_only: true,
            ..seam_facts(Some("assert_eq!(actual, expected)"))
        })?,
        AssertionGuidance::from_seam_facts(seam_facts(None))?,
        AssertionGuidance::from_seam_facts(SeamAssertionFacts {
            stale: true,
            basis: Some(AssertionBasis::SeamRequiredDiscriminator),
            ..seam_facts(Some("assert_eq!(actual, expected)"))
        })?,
    ];

    let states = cases
        .iter()
        .map(|guidance| guidance.view().state)
        .collect::<Vec<_>>();
    assert_eq!(
        states,
        vec![
            AssertionState::RequiresObserverSetup,
            AssertionState::FixSiteOnly,
            AssertionState::VerificationOnly,
            AssertionState::Unresolved,
            AssertionState::Stale,
        ]
    );

    for guidance in &cases {
        let view = guidance.view();
        let json = serde_json::to_value(&view)
            .map_err(|error| format!("serialize assertion view failed: {error}"))?;
        assert_eq!(json["example"], serde_json::Value::Null);
        assert_eq!(json["kind"], serde_json::Value::Null);
        assert_eq!(json["basis"], serde_json::Value::Null);

        let parsed: AssertionGuidanceView = serde_json::from_value(json)
            .map_err(|error| format!("parse assertion view failed: {error}"))?;
        assert_eq!(parsed, view);
    }
    Ok(())
}

#[test]
fn equivalent_seam_and_gap_record_facts_produce_the_same_state() -> Result<(), String> {
    let fact = MissingDiscriminatorFact {
        value: "boundary value 0".to_string(),
        reason: "no test observes the boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    };
    let from_seam = DiscriminatorAvailability::from_missing_discriminator_fact(Some(&fact), false)?;
    let from_gap = DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
        missing_discriminator: Some("boundary value 0"),
        ..GapRouteGuidanceFacts::default()
    })?;
    assert_eq!(from_seam, from_gap);
    assert_eq!(from_seam.view(), from_gap.view());

    let absent_seam = DiscriminatorAvailability::from_missing_discriminator_fact(None, false)?;
    let absent_gap = DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
        assertion_shape: Some("assert the returned value"),
        ..GapRouteGuidanceFacts::default()
    })?;
    assert_eq!(absent_seam, absent_gap);
    assert_eq!(absent_seam.view(), absent_gap.view());
    Ok(())
}

#[test]
fn manual_and_serde_projections_cannot_disagree_on_nullability() -> Result<(), String> {
    let availability = DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
        static_limit: Some(StaticLimitKind::RustMacroReachUnresolved),
        ..GapRouteGuidanceFacts::default()
    })?;
    let view = availability.view();

    // A hand-built producer that names the state but omits the typed limit
    // kind is rejected by the same validation the Serde path runs.
    let hand_built = serde_json::json!({
        "state": "static_limitation",
        "text": null,
        "basis": null,
        "reason": "static_limitation_blocks_derivation",
        "recovery": null,
        "static_limit_kind": null
    });
    expect_error(
        serde_json::from_value::<DiscriminatorGuidanceView>(hand_built),
        "static_limit_kind is present exactly when",
    )?;

    let faithful = serde_json::to_value(&view)
        .map_err(|error| format!("serialize discriminator view failed: {error}"))?;
    let parsed: DiscriminatorGuidanceView = serde_json::from_value(faithful)
        .map_err(|error| format!("parse discriminator view failed: {error}"))?;
    assert_eq!(parsed, view);
    assert_eq!(
        parsed.static_limit_kind,
        Some(StaticLimitKind::RustMacroReachUnresolved)
    );
    Ok(())
}

#[test]
fn stale_state_suppresses_current_concrete_guidance() -> Result<(), String> {
    let stale = DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
        missing_discriminator: Some("boundary value 0"),
        static_limit: Some(StaticLimitKind::RustMacroReachUnresolved),
        stale: true,
        ..GapRouteGuidanceFacts::default()
    })?;
    assert_eq!(
        stale,
        DiscriminatorAvailability::Stale {
            reason: GuidanceReason::SnapshotStale,
            refresh: GuidanceRecovery::RefreshAnalysis,
        }
    );
    assert_eq!(stale.view().text, None);

    let stale_assertion = AssertionGuidance::from_seam_facts(SeamAssertionFacts {
        stale: true,
        basis: Some(AssertionBasis::SeamRequiredDiscriminator),
        ..seam_facts(Some("assert_eq!(actual, 0)"))
    })?;
    assert_eq!(stale_assertion.view().example, None);

    let concrete = AssertionGuidance::Concrete {
        kind: AssertionKind::ExactReturnValue,
        example: "assert_eq!(actual, 0)".to_string(),
        basis: AssertionBasis::SeamRequiredDiscriminator,
    };
    expect_error(
        RepairGuidance::new(&stale, &concrete),
        "stale discriminator state cannot accompany concrete assertion guidance",
    )
}

#[test]
fn adding_renderer_prose_does_not_change_the_domain_state() -> Result<(), String> {
    let bare = DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts::default())?;
    let with_prose = DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
        assertion_shape: Some("assert the returned value"),
        changed_behavior: Some("the predicate boundary moved"),
        ..GapRouteGuidanceFacts::default()
    })?;
    assert_eq!(bare, with_prose);

    let left = RepairGuidance::new(&bare, &unresolved_assertion())?;
    let right = RepairGuidance::new(&with_prose, &unresolved_assertion())?;
    assert_eq!(left.semantic_digest()?, right.semantic_digest()?);
    Ok(())
}

#[test]
fn inspection_only_routes_are_not_applicable_rather_than_missing() -> Result<(), String> {
    let inspection = DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
        inspection_only: true,
        ..GapRouteGuidanceFacts::default()
    })?;
    assert_eq!(
        inspection,
        DiscriminatorAvailability::NotApplicable {
            reason: GuidanceReason::RouteIsInspectionOnly,
        }
    );
    let view = inspection.view();
    assert_eq!(view.recovery, None);

    let forged = serde_json::json!({
        "state": "not_applicable",
        "text": null,
        "basis": null,
        "reason": "route_is_inspection_only",
        "recovery": "inspect_fix_site",
        "static_limit_kind": null
    });
    expect_error(
        serde_json::from_value::<DiscriminatorGuidanceView>(forged),
        "cannot carry a recovery",
    )
}

#[test]
fn every_state_pair_round_trips_through_the_canonical_dto() -> Result<(), String> {
    let discriminators = [
        DiscriminatorAvailability::Present {
            text: "boundary value 0".to_string(),
            basis: DiscriminatorBasis::SeamRequiredDiscriminator,
        },
        DiscriminatorAvailability::NotProduced {
            reason: GuidanceReason::ProducerFactAbsent,
            recovery: GuidanceRecovery::InspectFixSite,
        },
        DiscriminatorAvailability::NotApplicable {
            reason: GuidanceReason::RouteIsInspectionOnly,
        },
        DiscriminatorAvailability::StaticLimitation {
            kind: StaticLimitKind::CrossLanguageOracleVisibilityUnresolved,
            reason: GuidanceReason::CrossLanguageOracleUnresolved,
        },
        DiscriminatorAvailability::Stale {
            reason: GuidanceReason::SnapshotStale,
            refresh: GuidanceRecovery::RefreshAnalysis,
        },
    ];
    let assertions = [
        AssertionGuidance::RequiresObserverSetup {
            observer_kind: ObserverKind::ExternalLanguageOracle,
            reason: GuidanceReason::ObserverNotStaticallyVisible,
        },
        AssertionGuidance::FixSiteOnly {
            reason: GuidanceReason::RouteIsInspectionOnly,
        },
        AssertionGuidance::VerificationOnly {
            reason: GuidanceReason::RouteIsVerificationOnly,
        },
        unresolved_assertion(),
        AssertionGuidance::Stale {
            reason: GuidanceReason::SnapshotStale,
            refresh: GuidanceRecovery::NoRecoveryAvailable,
        },
    ];

    for discriminator in &discriminators {
        for assertion in &assertions {
            let expected = RepairGuidance::new(discriminator, assertion)?;
            let json = serde_json::to_string(&expected)
                .map_err(|error| format!("serialize repair guidance failed: {error}"))?;
            let actual: RepairGuidance = serde_json::from_str(&json)
                .map_err(|error| format!("parse repair guidance failed: {error}"))?;
            assert_eq!(actual, expected);
        }
    }
    Ok(())
}

#[test]
fn distinct_states_have_distinct_semantic_identity() -> Result<(), String> {
    let absent = RepairGuidance::new(
        &DiscriminatorAvailability::NotProduced {
            reason: GuidanceReason::ProducerFactAbsent,
            recovery: GuidanceRecovery::InspectFixSite,
        },
        &unresolved_assertion(),
    )?;
    let limited = RepairGuidance::new(
        &DiscriminatorAvailability::StaticLimitation {
            kind: StaticLimitKind::RustMacroReachUnresolved,
            reason: GuidanceReason::StaticLimitationBlocksDerivation,
        },
        &unresolved_assertion(),
    )?;
    assert_ne!(absent.semantic_digest()?, limited.semantic_digest()?);

    let repeated = RepairGuidance::new(
        &DiscriminatorAvailability::NotProduced {
            reason: GuidanceReason::ProducerFactAbsent,
            recovery: GuidanceRecovery::InspectFixSite,
        },
        &unresolved_assertion(),
    )?;
    assert_eq!(absent.semantic_digest()?, repeated.semantic_digest()?);
    Ok(())
}

#[test]
fn guidance_text_is_bounded_and_non_empty() -> Result<(), String> {
    let too_long = "x".repeat(MAX_REPAIR_GUIDANCE_TEXT_CHARS + 1);
    expect_error(
        DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
            missing_discriminator: Some(too_long.as_str()),
            ..GapRouteGuidanceFacts::default()
        }),
        "maximum",
    )?;
    expect_error(
        DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
            missing_discriminator: Some("   "),
            ..GapRouteGuidanceFacts::default()
        }),
        "must not be empty",
    )?;
    expect_error(
        AssertionGuidance::from_seam_facts(SeamAssertionFacts {
            basis: Some(AssertionBasis::ObservedValueFact),
            ..seam_facts(Some(too_long.as_str()))
        }),
        "maximum",
    )
}

#[test]
fn a_state_cannot_borrow_another_states_reason_or_recovery() -> Result<(), String> {
    // A stale snapshot explained as an absent producer fact, routed to a
    // fix site whose evidence is known to be out of date. Presence-only
    // validation accepted this; the consumer got the wrong explanation
    // and the wrong recovery while the contract still reported valid.
    let mismatched_stale = serde_json::json!({
        "state": "stale",
        "text": null,
        "basis": null,
        "reason": "producer_fact_absent",
        "recovery": "inspect_fix_site",
        "static_limit_kind": null
    });
    expect_error(
        serde_json::from_value::<DiscriminatorGuidanceView>(mismatched_stale),
        "cannot carry reason",
    )?;

    let stale_with_wrong_recovery = serde_json::json!({
        "state": "stale",
        "text": null,
        "basis": null,
        "reason": "snapshot_stale",
        "recovery": "inspect_fix_site",
        "static_limit_kind": null
    });
    expect_error(
        serde_json::from_value::<DiscriminatorGuidanceView>(stale_with_wrong_recovery),
        "cannot carry recovery",
    )?;

    let observer_setup_with_stale_reason = serde_json::json!({
        "state": "requires_observer_setup",
        "example": null,
        "kind": null,
        "basis": null,
        "observer_kind": "side_effect_sink",
        "reason": "snapshot_stale",
        "recovery": null
    });
    expect_error(
        serde_json::from_value::<AssertionGuidanceView>(observer_setup_with_stale_reason),
        "cannot carry reason",
    )?;

    let assertion_stale_with_wrong_recovery = serde_json::json!({
        "state": "stale",
        "example": null,
        "kind": null,
        "basis": null,
        "observer_kind": null,
        "reason": "snapshot_stale",
        "recovery": "add_observer_then_assert"
    });
    expect_error(
        serde_json::from_value::<AssertionGuidanceView>(assertion_stale_with_wrong_recovery),
        "cannot carry recovery",
    )?;

    // Every state the adapters actually produce still validates.
    let produced = RepairGuidance::new(
        &DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts::default())?,
        &AssertionGuidance::from_seam_facts(seam_facts(None))?,
    )?;
    assert_eq!(
        produced.discriminator.state,
        DiscriminatorState::NotProduced
    );
    Ok(())
}

#[test]
fn deserialization_revalidates_the_versioned_claim() -> Result<(), String> {
    let valid = RepairGuidance::new(
        &DiscriminatorAvailability::NotProduced {
            reason: GuidanceReason::ProducerFactAbsent,
            recovery: GuidanceRecovery::InspectFixSite,
        },
        &unresolved_assertion(),
    )?;
    let mut value = serde_json::to_value(valid)
        .map_err(|error| format!("serialize repair guidance value failed: {error}"))?;
    value["schema_version"] = serde_json::json!("9.9");
    expect_error(
        serde_json::from_value::<RepairGuidance>(value.clone()),
        "schema_version must be",
    )?;

    value["schema_version"] = serde_json::json!(REPAIR_GUIDANCE_SCHEMA_VERSION);
    value["claim_boundary"] = serde_json::json!("Repair correctness established.");
    expect_error(
        serde_json::from_value::<RepairGuidance>(value),
        "claim_boundary does not match",
    )
}
