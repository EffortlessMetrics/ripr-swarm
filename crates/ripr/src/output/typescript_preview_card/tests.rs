#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{
    TypeScriptBunCrossLanguageGrip, TypeScriptBunTestPlacement, bun_cross_language_advisory_packet,
    stable_byte_proof_mode, typescript_preview_card, typescript_preview_card_json_value,
    unactivated_typescript_input,
};
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, DiscriminatorShape, ExposureClass, Finding,
    LanguageId, LanguageStatus, MissingDiscriminatorFact, OracleKind, OracleStrength, OwnerKind,
    Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence,
    STRONG_CHECK_UNTIED_NEXT_STEP, SourceLocation, StageEvidence, StageState, StaticLimitKind,
};
use std::path::PathBuf;

/// #7689: a deleted or moved line is base-side evidence and names a line
/// the candidate no longer has, so the finding that carries a card on
/// the candidate side carries none.
#[test]
fn base_side_finding_gets_no_preview_card() {
    let mut finding = sample_finding(OracleKind::SmokeOnly, OracleStrength::Smoke);
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount == threshold".to_string(),
        reason: "missing exact boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    assert!(typescript_preview_card(&finding).is_some());
    for currentness in [
        crate::domain::SourceCurrentness::BaseDeleted,
        crate::domain::SourceCurrentness::MovedOrRenamed,
    ] {
        let mut base_side = finding.clone();
        base_side.source_currentness = currentness;
        assert!(
            typescript_preview_card(&base_side).is_none(),
            "{currentness:?}"
        );
    }
}

#[test]
fn typescript_preview_card_projects_advisory_fields() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::SmokeOnly, OracleStrength::Smoke);
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount == threshold".to_string(),
        reason: "missing exact boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];

    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    assert_eq!(card.card_version, "typescript_preview_card.v1");
    assert_eq!(card.language, "typescript");
    assert_eq!(card.language_status, "preview");
    assert_eq!(card.authority_boundary, "preview_advisory_only");
    assert_eq!(card.owner, "discountedTotal");
    assert_eq!(card.owner_kind.as_deref(), Some("function"));
    assert!(!card.repair_packet_ready);
    assert!(card.suggested_assertion_shape.contains("truthiness check"));

    let json = typescript_preview_card_json_value(&card);
    assert_eq!(json["repair_packet_ready"], false);
    assert_eq!(json["related_test"]["name"], "discount smoke");
    assert_eq!(json["missing_discriminator"], "amount == threshold");
    Ok(())
}

/// #19729: the fixed limits line names no runner, so a `node:test`, Mocha
/// or AVA project is not told the preview lacks a Jest/Vitest runtime.
#[test]
fn typescript_preview_card_limits_name_no_runner() -> Result<(), String> {
    let finding = sample_finding(OracleKind::SmokeOnly, OracleStrength::Smoke);
    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    assert!(
        card.limits
            .iter()
            .any(|limit| limit.contains("test runtime")),
        "limits: {:?}",
        card.limits
    );
    assert!(
        card.limits
            .iter()
            .all(|limit| !limit.contains("Jest/Vitest")),
        "limits: {:?}",
        card.limits
    );
    Ok(())
}

#[test]
fn typescript_preview_card_smoke_error_path_avoids_value_equality_shape() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::SmokeOnly, OracleStrength::Smoke);
    finding.probe.family = ProbeFamily::ErrorPath;
    finding.probe.expression = "return Promise.reject(error)".to_string();
    finding.recommended_next_step = Some(
        "TypeScript preview advisory: exercise the changed line with a test that asserts the exact error the caller receives.".to_string(),
    );
    for test in &mut finding.related_tests {
        test.oracle = Some("expect(await load(() => 'ok')).toBeTruthy()".to_string());
    }
    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    let shape = &card.suggested_assertion_shape;
    assert!(
        shape.contains("rejects") || shape.contains("toThrow"),
        "{shape}"
    );
    assert!(
        !shape.contains("Replace or augment the truthiness check with an exact-value toBe"),
        "{shape}"
    );
    Ok(())
}

#[test]
fn typescript_preview_card_handled_error_path_encourages_return_value_equality()
-> Result<(), String> {
    let mut finding = sample_finding(OracleKind::SmokeOnly, OracleStrength::Smoke);
    finding.probe.family = ProbeFamily::ErrorPath;
    finding.recommended_next_step = Some(
        "TypeScript preview advisory: trace what reaches the caller when the changed line runs. If the error is handled internally, check the exact return value.".to_string(),
    );
    for test in &mut finding.related_tests {
        test.oracle = Some("expect(await load(-1)).toBeTruthy()".to_string());
    }
    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    assert!(
        card.suggested_assertion_shape.contains("return value"),
        "{}",
        card.suggested_assertion_shape
    );
    assert!(
        card.suggested_assertion_shape
            .contains("toBe/toEqual/toStrictEqual"),
        "{}",
        card.suggested_assertion_shape
    );
    Ok(())
}

#[test]
fn typescript_preview_card_exposed_error_path_suggests_no_extra_assertion() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::BroadError, OracleStrength::Strong);
    finding.probe.family = ProbeFamily::ErrorPath;
    finding.class = ExposureClass::Exposed;
    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    assert!(
        card.suggested_assertion_shape
            .contains("no additional assertion"),
        "{}",
        card.suggested_assertion_shape
    );
    Ok(())
}

/// A test that already checks for an error keeps the advice for its own check
/// (#17576), and a caught error is not asked for as an error payload.
#[test]
fn typescript_preview_card_error_path_keeps_the_advice_of_an_error_check() -> Result<(), String> {
    let handled = "TypeScript preview advisory: trace what reaches the caller when the changed line runs. If the error is handled internally, check the exact return value.";
    for (kind, strength, oracle, step, expected) in [
        (
            OracleKind::BroadError,
            OracleStrength::Weak,
            "expect(() => load('')).toThrow()",
            None,
            "Use literal toThrow/rejects.toThrow",
        ),
        (
            OracleKind::BroadError,
            OracleStrength::Weak,
            "assert.throws(() => load(''))",
            None,
            "Pass the exact expected error (its literal message, or its class and message)",
        ),
        (
            OracleKind::MockExpectation,
            OracleStrength::Medium,
            "expect(spy).toHaveBeenCalled()",
            None,
            "Name the mock callee and payload",
        ),
        (
            OracleKind::Unknown,
            OracleStrength::Unknown,
            "",
            Some(handled),
            "Add an exact-value assertion on the return value",
        ),
        (
            OracleKind::Unknown,
            OracleStrength::Unknown,
            "",
            None,
            "Add an exact error payload or variant assertion",
        ),
    ] {
        let mut finding = sample_finding(kind, strength);
        finding.probe.family = ProbeFamily::ErrorPath;
        finding.recommended_next_step = step.map(str::to_string);
        for test in &mut finding.related_tests {
            test.oracle = Some(oracle.to_string());
        }
        let card = typescript_preview_card(&finding)
            .ok_or_else(|| "expected TypeScript preview card".to_string())?;
        assert!(
            card.suggested_assertion_shape.starts_with(expected),
            "{oracle}: {}",
            card.suggested_assertion_shape
        );
    }
    Ok(())
}

/// #17786: `toBe` is named only when the related test is written with
/// Jest-style matchers. A `node:assert`, chai or AVA test has no such call.
#[test]
fn typescript_preview_card_names_jest_matchers_only_for_jest_style_tests() -> Result<(), String> {
    for (oracle, kind, strength, jest_form) in [
        (
            "expect(...).toBeTruthy(...)",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
            true,
        ),
        (
            "expect(...).not.toBeNull(...)",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
            true,
        ),
        (
            "expect(...).toMatchSnapshot(...)",
            OracleKind::Snapshot,
            OracleStrength::Weak,
            true,
        ),
        (
            "assert.ok(...)",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
            false,
        ),
        (
            "assert(...)",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
            false,
        ),
        (
            "expect(...).to.be.ok",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
            false,
        ),
        (
            "t.truthy(...)",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
            false,
        ),
        (
            "t.snapshot(...)",
            OracleKind::Snapshot,
            OracleStrength::Weak,
            false,
        ),
    ] {
        let mut finding = sample_finding(kind, strength);
        for test in &mut finding.related_tests {
            test.oracle = Some(oracle.to_string());
        }
        let card = typescript_preview_card(&finding)
            .ok_or_else(|| format!("expected TypeScript preview card for {oracle}"))?;
        let shape = &card.suggested_assertion_shape;
        assert_eq!(
            shape.contains("toBe/toEqual/toStrictEqual"),
            jest_form,
            "{oracle}: {shape}"
        );
        assert_eq!(
            shape.contains("from the test's own assertion library"),
            !jest_form,
            "{oracle}: {shape}"
        );
    }
    Ok(())
}

/// #11228: with two equally strong tests the card names the same row the
/// check headline names (the first), not the last.
#[test]
fn typescript_preview_card_names_the_headline_test_when_oracles_tie() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::ExactValue, OracleStrength::Strong);
    let mut second = finding.related_tests[0].clone();
    second.name = "discount small".to_string();
    second.line = 8;
    finding.related_tests[0].name = "discount big".to_string();
    finding.related_tests.push(second);
    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    let json = typescript_preview_card_json_value(&card);
    assert_eq!(json["related_test"]["name"], "discount big");
    // Negative: a strictly stronger later row still wins.
    finding.related_tests[0].oracle_strength = OracleStrength::Smoke;
    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    let json = typescript_preview_card_json_value(&card);
    assert_eq!(json["related_test"]["name"], "discount small");
    Ok(())
}

/// #12463: the strong-but-untied wording fires only when every condition
/// holds; each excluded condition keeps the old shape.
#[test]
fn typescript_preview_card_strong_check_untied_gate() -> Result<(), String> {
    let untied = "already strong, but ripr cannot tie it to the changed line";
    let shape = |finding: &Finding| -> Result<String, String> {
        typescript_preview_card(finding)
            .map(|card| card.suggested_assertion_shape)
            .ok_or_else(|| "expected TypeScript preview card".to_string())
    };
    let mut eligible = sample_finding(OracleKind::Snapshot, OracleStrength::Strong);
    eligible.recommended_next_step = Some(STRONG_CHECK_UNTIED_NEXT_STEP.to_string());
    assert!(shape(&eligible)?.contains(untied));
    eligible.related_tests[0].oracle_kind = OracleKind::ExactValue;
    assert!(shape(&eligible)?.contains(untied));
    eligible.related_tests[0].oracle_kind = OracleKind::Snapshot;

    // Exposed: the tie exists.
    let mut exposed = eligible.clone();
    exposed.class = ExposureClass::Exposed;
    assert!(!shape(&exposed)?.contains(untied));

    // A missing check is named: keep naming it.
    let mut named = eligible.clone();
    named.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount == threshold".to_string(),
        reason: "missing exact boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    assert!(!shape(&named)?.contains(untied));

    // Heuristic-only relation or mock gap: the classifier chose other
    // next-step text, so the card keeps the old shape.
    for other in [
        "TypeScript preview advisory: related-test proximity is heuristic only; add a direct owner call before treating this as an actionable repair target.",
        "TypeScript preview advisory: related mock interaction evidence is present.",
    ] {
        let mut finding = eligible.clone();
        finding.recommended_next_step = Some(other.to_string());
        assert!(!shape(&finding)?.contains(untied), "{other}");
    }
    let mut no_next_step = eligible.clone();
    no_next_step.recommended_next_step = None;
    assert!(!shape(&no_next_step)?.contains(untied));

    // Not a strong snapshot or exact-value check.
    let mut weak = eligible.clone();
    weak.related_tests[0].oracle_strength = OracleStrength::Weak;
    assert!(!shape(&weak)?.contains(untied));
    let mut mock = eligible.clone();
    mock.related_tests[0].oracle_kind = OracleKind::MockExpectation;
    assert!(!shape(&mock)?.contains(untied));
    Ok(())
}

#[test]
fn unactivated_input_advice_requires_established_reach() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::SmokeOnly, OracleStrength::Smoke);
    finding.class = ExposureClass::ReachableUnrevealed;
    finding.ripr.reach = stage(StageState::Weak);
    finding.ripr.infect = stage(StageState::No);
    finding.ripr.infect.summary =
        "No related test call enters `amount == 0`: observed values: 1.".into();
    assert!(
        unactivated_typescript_input(&finding).is_none(),
        "weak reach must not read as a missing-input predicate"
    );
    finding.ripr.reach = stage(StageState::Yes);
    assert!(
        unactivated_typescript_input(&finding).is_some(),
        "established reach with infection no still names the missed input"
    );
    let mut card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    assert!(
        card.suggested_assertion_shape
            .contains("Add a test input that exercises the changed behavior."),
        "{}",
        card.suggested_assertion_shape
    );
    finding.ripr.reach = stage(StageState::Weak);
    card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    assert!(
        !card
            .suggested_assertion_shape
            .contains("Add a test input that exercises the changed behavior."),
        "{}",
        card.suggested_assertion_shape
    );
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_preview_card_projects_bun_cross_language_grip() -> Result<(), String> {
    let finding = sample_bun_missing_resizable_finding()?;

    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    let grip = card
        .bun_cross_language_grip
        .as_ref()
        .ok_or_else(|| "expected Bun cross-language grip".to_string())?;
    assert_eq!(grip.state, "rust_ungripped_ts_missing_discriminator");
    assert_eq!(grip.rust_file, "src/jsc/Blob.rs");
    assert_eq!(grip.rust_owner, "Blob::from_js_without_defer_gc");
    assert_eq!(
        grip.rust_boundary,
        "array_buffer.shared || array_buffer.resizable"
    );
    assert_eq!(grip.missing_discriminators, vec!["resizable_array_buffer"]);
    assert_eq!(
        grip.limitation_category,
        "cross_language_oracle_visibility_unresolved"
    );
    assert_eq!(
        grip.repair_route,
        "analysis/cross-language-oracle-visibility"
    );
    assert_eq!(
        grip.missing_graph_legs,
        vec!["boundary_discriminator:resizable_array_buffer"]
    );
    assert_eq!(
        grip.unlock_condition.as_deref(),
        Some(
            "add or inspect the missing external TypeScript discriminator(s) in test/js/web/fetch/blob.test.ts and keep repair-packet projection blocked until verify, receipt, and edit-surface evidence exists"
        )
    );
    assert_eq!(grip.raw_evidence_refs[0].leg.as_deref(), Some("rust_seam"));
    assert!(
        grip.raw_evidence_refs
            .iter()
            .any(|raw_ref| raw_ref.leg.as_deref() == Some("binding_edge"))
    );
    assert_eq!(grip.suggested_test_file, "test/js/web/fetch/blob.test.ts");
    let placement = grip
        .placement
        .as_ref()
        .ok_or_else(|| "expected advisory TypeScript placement".to_string())?;
    assert_eq!(placement.rank, 1);
    assert_eq!(
        placement.suggested_test_file,
        "test/js/web/fetch/blob.test.ts"
    );
    assert_eq!(
        placement.reason,
        "existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer"
    );
    assert_eq!(
        placement.basis,
        vec![
            "configured_bridge_suggested_test_file",
            "same_js_surface",
            "same_boundary_vocabulary"
        ]
    );
    assert!(!placement.repair_packet_ready);
    assert!(!grip.repair_packet_ready);

    let json = typescript_preview_card_json_value(&card);
    let projected = &json["bun_cross_language_grip"];
    assert_eq!(
        projected["state"],
        "rust_ungripped_ts_missing_discriminator"
    );
    assert_eq!(projected["rust_seam"]["file"], "src/jsc/Blob.rs");
    assert_eq!(
        projected["typescript_evidence"]["missing_discriminators"][0],
        "resizable_array_buffer"
    );
    assert_eq!(
        projected["suggested_test_file"],
        "test/js/web/fetch/blob.test.ts"
    );
    assert_eq!(
        projected["placement"]["suggested_test_file"],
        "test/js/web/fetch/blob.test.ts"
    );
    assert_eq!(
        projected["placement"]["reason"],
        "existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer"
    );
    assert_eq!(projected["placement"]["repair_packet_ready"], false);
    assert_eq!(
        projected["limitation_category"],
        "cross_language_oracle_visibility_unresolved"
    );
    assert_eq!(
        projected["missing_graph_legs"][0],
        "boundary_discriminator:resizable_array_buffer"
    );
    assert_eq!(projected["raw_evidence_refs"][0]["leg"], "rust_seam");
    assert!(
        projected["raw_evidence_refs"]
            .as_array()
            .ok_or_else(|| "expected raw refs array".to_string())?
            .iter()
            .any(|raw_ref| raw_ref["leg"] == "binding_edge")
    );
    assert_eq!(projected["authority_boundary"], "preview_advisory_only");
    assert_eq!(projected["repair_packet_ready"], false);
    assert_eq!(projected["proof_mode"]["mode"], "observable_red_green");
    assert_eq!(
        projected["proof_mode"]["authority_boundary"],
        "preview_advisory_only"
    );
    assert_eq!(projected["proof_mode"]["runtime_execution"], false);
    assert_eq!(projected["proof_mode"]["mutation_execution"], false);
    assert_eq!(projected["proof_mode"]["miri_execution"], false);
    assert_eq!(projected["proof_mode"]["proof_claim"], false);
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_preview_card_retains_copy_bridge_group_when_multiple_profiles_exist()
-> Result<(), String> {
    let finding = sample_bun_multiple_profile_finding()?;

    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    assert_eq!(card.bun_cross_language_grips.len(), 2);
    let compatibility_grip = card
        .bun_cross_language_grip
        .as_ref()
        .ok_or_else(|| "expected Bun cross-language grip".to_string())?;
    assert_eq!(compatibility_grip.rust_file, "src/jsc/Blob.rs");
    assert_eq!(
        compatibility_grip.rust_owner,
        "Blob::from_js_without_defer_gc"
    );
    let copy_grip = card
        .bun_cross_language_grips
        .get(1)
        .ok_or_else(|| "expected copy profile".to_string())?;
    assert_eq!(copy_grip.rust_file, "src/jsc/array_buffer.rs");
    assert_eq!(copy_grip.rust_owner, "copy_to_unshared");
    assert_eq!(copy_grip.ts_verdict, "ts_discriminated");

    let json = typescript_preview_card_json_value(&card);
    assert_eq!(
        json["bun_cross_language_grip"]["rust_seam"]["file"],
        "src/jsc/Blob.rs"
    );
    assert_eq!(
        json["bun_cross_language_grip"]["profiles"][1]["rust_seam"]["owner"],
        "copy_to_unshared"
    );
    assert_eq!(
        json["bun_cross_language_grip"]["typescript_evidence"]["test_file"],
        "test/js/web/fetch/blob.test.ts"
    );
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_preview_card_keeps_blob_group_without_copy_profile() -> Result<(), String> {
    let card = typescript_preview_card(&sample_bun_missing_resizable_finding()?)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    let grip = card
        .bun_cross_language_grip
        .as_ref()
        .ok_or_else(|| "expected Bun cross-language grip".to_string())?;

    assert_eq!(grip.rust_file, "src/jsc/Blob.rs");
    assert_eq!(grip.rust_owner, "Blob::from_js_without_defer_gc");
    assert_eq!(grip.ts_verdict, "ts_missing_resizable");
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn bun_cross_language_agent_packet_projects_missing_discriminator() -> Result<(), String> {
    let card = typescript_preview_card(&sample_bun_missing_resizable_finding()?)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    let json = typescript_preview_card_json_value(&card);
    let packet = &json["bun_cross_language_grip"]["advisory_packet"];

    assert_eq!(
        packet["packet_version"],
        "bun_cross_language_advisory_packet.v1"
    );
    assert_eq!(
        packet["cross_language_state"],
        "rust_ungripped_ts_missing_discriminator"
    );
    assert_eq!(packet["rust_file"], "src/jsc/Blob.rs");
    assert_eq!(packet["rust_owner"], "Blob::from_js_without_defer_gc");
    assert_eq!(
        packet["rust_boundary"],
        "array_buffer.shared || array_buffer.resizable"
    );
    assert_eq!(packet["ts_test_file"], "test/js/web/fetch/blob.test.ts");
    assert_eq!(
        packet["missing_discriminators"][0],
        "resizable_array_buffer"
    );
    assert!(
        packet["suggested_shape"]
            .as_str()
            .ok_or_else(|| "expected suggested shape".to_string())?
            .contains("maxByteLength")
    );
    assert_eq!(packet["bridge_confidence"], "configured_hint");
    assert_eq!(
        packet["missing_graph_legs"][0],
        "boundary_discriminator:resizable_array_buffer"
    );
    assert_eq!(
        packet["next_action"],
        "add_typescript_discriminator_in_suggested_file"
    );
    assert_eq!(packet["proof_mode"]["mode"], "observable_red_green");
    assert_eq!(packet["proof_mode"]["proof_claim"], false);
    assert_eq!(packet["authority_boundary"], "preview_advisory_only");
    assert_eq!(packet["repair_packet_ready"], false);
    assert_eq!(packet["public_repair_packet"], false);
    assert!(
        packet["must_not_change"]
            .as_array()
            .ok_or_else(|| "expected must_not_change array".to_string())?
            .iter()
            .any(|value| value == "Rust production behavior")
    );
    assert!(
        packet["must_not_change"]
            .as_array()
            .ok_or_else(|| "expected must_not_change array".to_string())?
            .iter()
            .any(|value| value == "public repair-packet authority")
    );
    assert!(
        packet["stop_condition"]
            .as_str()
            .ok_or_else(|| "expected stop condition".to_string())?
            .contains("placement evidence")
    );
    assert_eq!(packet["raw_evidence_refs"][0]["leg"], "rust_seam");
    assert!(
        packet["raw_evidence_refs"]
            .as_array()
            .ok_or_else(|| "expected raw refs array".to_string())?
            .iter()
            .any(|raw_ref| raw_ref["leg"] == "binding_edge")
    );
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_preview_card_retains_multiple_bun_profiles() -> Result<(), String> {
    let finding = sample_bun_multiple_profile_finding()?;
    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;

    if card.bun_cross_language_grips.len() != 2 {
        return Err(format!(
            "expected two Bun profiles, got {}",
            card.bun_cross_language_grips.len()
        ));
    }
    assert_eq!(
        card.bun_cross_language_grips[1].rust_owner,
        "copy_to_unshared"
    );
    assert_eq!(
        card.bun_cross_language_grips[0]
            .placement
            .as_ref()
            .map(|placement| placement.reason.as_str()),
        Some(
            "existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer"
        )
    );
    assert!(card.bun_cross_language_grips[1].placement.is_none());
    let json = typescript_preview_card_json_value(&card);
    assert_eq!(
        json["bun_cross_language_grip"]["profiles"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
    assert_eq!(
        json["bun_cross_language_grip"]["profiles"][1]["rust_seam"]["owner"],
        "copy_to_unshared"
    );
    assert_eq!(
        json["bun_cross_language_grip"]["profiles"][0]["placement"]["reason"],
        "existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer"
    );
    assert!(json["bun_cross_language_grip"]["profiles"][1]["placement"].is_null());
    Ok(())
}

#[test]
fn typescript_preview_card_projects_missing_external_oracle_grip() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::Unknown, OracleStrength::Unknown);
    finding.evidence = vec![
        "owner: Blob::from_js_without_defer_gc".to_string(),
        "gap_state: static_limitation".to_string(),
        "actionability_category: cross_language_oracle_visibility_unresolved".to_string(),
        "why_not_actionable: configured Bun Blob TypeScript preview facts include a partial external observer path, but the Blob callsite or stable-byte oracle edge is incomplete".to_string(),
        "repair_route: analysis/cross-language-oracle-visibility".to_string(),
        "missing_actionability_fields: external_oracle_path, verify_command, receipt_command, allowed_edit_surface, raw_evidence_refs".to_string(),
        "missing_graph_legs: external_oracle:stable_byte_copy".to_string(),
        "unlock_condition: Connect the partial Blob observer evidence to a stable byte oracle before crediting the Rust seam or suggesting placement.".to_string(),
        "evidence_needed_to_promote: Blob input, stable-byte observer, binding or FFI route, verify command, receipt command, raw evidence refs, and edit constraints".to_string(),
        "raw_evidence_ref: leg=rust_seam;file=src/jsc/Blob.rs;line=42;kind=rust_boundary;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=array_buffer.shared || array_buffer.resizable".to_string(),
        "raw_evidence_ref: leg=binding_edge;file=src/jsc/Blob.rs;line=42;kind=configured_bridge;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=configured Bun Blob bridge to test/js/web/fetch/blob.test.ts".to_string(),
        "raw_evidence_ref: leg=boundary_discriminator;file=test/js/web/fetch/blob.test.ts;line=12;kind=shared_array_buffer;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const shared = new SharedArrayBuffer(4)".to_string(),
        "raw_evidence_ref: leg=external_callsite;file=test/js/web/fetch/blob.test.ts;line=14;kind=view_backed_blob_input;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const blob = new Blob([new Uint8Array(shared)])".to_string(),
        "typescript_bun_ub_bridge_hint: confidence=configured_hint rust_file=src/jsc/Blob.rs rust_owner=Blob::from_js_without_defer_gc rust_boundary=\"array_buffer.shared || array_buffer.resizable\" ts_test_file=test/js/web/fetch/blob.test.ts".to_string(),
        "typescript_bun_ub_bridge_verdict: ts_missing_external_oracle missing_discriminators=none action=route_cross_language_oracle_visibility_limitation suggested_test_file=not_applicable repair_packet_ready=false".to_string(),
        "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_missing_external_oracle rust_grip=ungripped ts_verdict=ts_missing_external_oracle action=route_cross_language_oracle_visibility_limitation authority=preview_advisory_only suggested_test_file=not_applicable repair_packet_ready=false".to_string(),
    ];

    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    let grip = card
        .bun_cross_language_grip
        .as_ref()
        .ok_or_else(|| "expected Bun cross-language grip".to_string())?;

    assert_eq!(grip.state, "rust_ungripped_ts_missing_external_oracle");
    assert_eq!(grip.ts_verdict, "ts_missing_external_oracle");
    assert_eq!(
        grip.missing_graph_legs,
        vec!["external_oracle:stable_byte_copy"]
    );
    assert_eq!(grip.suggested_test_file, "not_applicable");
    assert!(grip.placement.is_none());
    assert!(!grip.repair_packet_ready);
    assert!(
        !grip
            .raw_evidence_refs
            .iter()
            .any(|raw_ref| raw_ref.leg.as_deref() == Some("external_oracle"))
    );

    let json = typescript_preview_card_json_value(&card);
    let projected = &json["bun_cross_language_grip"];
    assert_eq!(
        projected["state"],
        "rust_ungripped_ts_missing_external_oracle"
    );
    assert_eq!(
        projected["missing_graph_legs"][0],
        "external_oracle:stable_byte_copy"
    );
    assert_eq!(projected["repair_packet_ready"], false);
    Ok(())
}

#[test]
fn typescript_preview_card_projects_bridge_unknown_without_binding_ref() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::ExactValue, OracleStrength::Strong);
    finding.evidence = vec![
        "owner: Blob::from_js_without_defer_gc".to_string(),
        "gap_state: static_limitation".to_string(),
        "actionability_category: cross_language_oracle_visibility_unresolved".to_string(),
        "why_not_actionable: TypeScript discriminators are present, but the Rust bridge is unknown and must not be reported as no_static_path".to_string(),
        "repair_route: analysis/cross-language-oracle-visibility".to_string(),
        "missing_actionability_fields: bridge_hint, raw_evidence_refs".to_string(),
        "missing_graph_legs: binding_or_ffi_edge".to_string(),
        "unlock_condition: name the binding or FFI edge from the Rust seam to the external test before crediting external discriminators".to_string(),
        "evidence_needed_to_promote: configured bridge hint or generated bridge fact plus raw evidence refs".to_string(),
        "raw_evidence_ref: leg=rust_seam;file=src/jsc/Blob.rs;line=42;kind=rust_boundary;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=array_buffer.shared || array_buffer.resizable".to_string(),
        "raw_evidence_ref: leg=boundary_discriminator;file=test/js/web/fetch/blob.test.ts;line=12;kind=shared_array_buffer;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const shared = new SharedArrayBuffer(4)".to_string(),
        "raw_evidence_ref: leg=boundary_discriminator;file=test/js/web/fetch/blob.test.ts;line=13;kind=resizable_array_buffer;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const growable = new ArrayBuffer(4, { maxByteLength: 8 })".to_string(),
        "raw_evidence_ref: leg=external_callsite;file=test/js/web/fetch/blob.test.ts;line=14;kind=view_backed_blob_input;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)])".to_string(),
        "raw_evidence_ref: leg=external_oracle;file=test/js/web/fetch/blob.test.ts;line=16;kind=stable_byte_copy_oracle;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=expect([...copied]).toEqual([0, 0, 0, 0])".to_string(),
        "typescript_bun_ub_bridge_hint: confidence=unknown rust_file=src/jsc/Blob.rs rust_owner=Blob::from_js_without_defer_gc rust_boundary=\"array_buffer.shared || array_buffer.resizable\" ts_test_file=test/js/web/fetch/blob.test.ts".to_string(),
        "typescript_bun_ub_bridge_verdict: bridge_unknown missing_discriminators=none action=report_bridge_unknown_not_no_static_path suggested_test_file=not_applicable repair_packet_ready=false".to_string(),
        "typescript_bun_ub_cross_language_grip: state=bridge_unknown rust_grip=ungripped ts_verdict=bridge_unknown action=report_bridge_unknown_not_no_static_path authority=preview_advisory_only suggested_test_file=not_applicable repair_packet_ready=false".to_string(),
    ];

    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    let grip = card
        .bun_cross_language_grip
        .as_ref()
        .ok_or_else(|| "expected Bun cross-language grip".to_string())?;

    assert_eq!(grip.state, "bridge_unknown");
    assert_eq!(grip.bridge_confidence, "unknown");
    assert_eq!(grip.missing_graph_legs, vec!["binding_or_ffi_edge"]);
    assert_eq!(grip.suggested_test_file, "not_applicable");
    assert!(grip.placement.is_none());
    assert!(
        !grip
            .raw_evidence_refs
            .iter()
            .any(|raw_ref| raw_ref.leg.as_deref() == Some("binding_edge"))
    );

    let json = typescript_preview_card_json_value(&card);
    let projected = &json["bun_cross_language_grip"];
    assert_eq!(projected["state"], "bridge_unknown");
    assert_eq!(projected["missing_graph_legs"][0], "binding_or_ffi_edge");
    assert!(
        projected["raw_evidence_refs"]
            .as_array()
            .ok_or_else(|| "expected raw refs array".to_string())?
            .iter()
            .all(|raw_ref| raw_ref["leg"] != "binding_edge")
    );
    assert_eq!(projected["repair_packet_ready"], false);
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn bun_cross_language_agent_packet_projects_bridge_unknown_stop_condition() -> Result<(), String> {
    let card = typescript_preview_card(&sample_bun_bridge_unknown_finding()?)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;
    let json = typescript_preview_card_json_value(&card);
    let packet = &json["bun_cross_language_grip"]["advisory_packet"];

    assert_eq!(packet["cross_language_state"], "bridge_unknown");
    assert_eq!(packet["ts_test_file"], serde_json::Value::Null);
    assert_eq!(packet["bridge_confidence"], "unknown");
    assert_eq!(packet["missing_graph_legs"][0], "binding_or_ffi_edge");
    assert_eq!(packet["proof_mode"]["mode"], "bridge_unknown");
    assert!(
        packet["proof_mode"]["reason"]
            .as_str()
            .ok_or_else(|| "expected proof mode reason".to_string())?
            .contains("binding or FFI edge")
    );
    assert_eq!(packet["proof_mode"]["runtime_execution"], false);
    assert_eq!(packet["next_action"], "inspect_or_add_bridge_evidence");
    assert!(
        packet["suggested_shape"]
            .as_str()
            .ok_or_else(|| "expected suggested shape".to_string())?
            .contains("binding/FFI edge evidence")
    );
    assert!(
        packet["stop_condition"]
            .as_str()
            .ok_or_else(|| "expected stop condition".to_string())?
            .contains("missing binding_or_ffi_edge")
    );
    assert!(
        !packet["suggested_shape"]
            .as_str()
            .ok_or_else(|| "expected suggested shape".to_string())?
            .contains("Add new ArrayBuffer")
    );
    assert_eq!(packet["repair_packet_ready"], false);
    assert_eq!(packet["public_repair_packet"], false);
    assert!(
        packet["raw_evidence_refs"]
            .as_array()
            .ok_or_else(|| "expected raw refs array".to_string())?
            .iter()
            .all(|raw_ref| raw_ref["leg"] != "binding_edge")
    );
    Ok(())
}

#[test]
fn bun_cross_language_agent_packet_covers_non_edit_states() {
    let discriminated = bun_cross_language_advisory_packet(&packet_grip(
        "rust_ungripped_ts_discriminated",
        Vec::new(),
        Vec::new(),
        None,
    ));
    assert_eq!(
        discriminated.ts_test_file.as_deref(),
        Some("test/js/web/fetch/blob.test.ts")
    );
    assert_eq!(
        discriminated.next_action,
        "continue_manual_review_no_missing_bridge_discriminator"
    );
    assert!(
        discriminated
            .suggested_shape
            .contains("No missing bridge discriminator")
    );
    assert!(discriminated.stop_condition.contains("reviewed Bun change"));

    let mention = bun_cross_language_advisory_packet(&packet_grip(
        "ts_mention_not_observer",
        Vec::new(),
        Vec::new(),
        None,
    ));
    assert_eq!(mention.ts_test_file, None);
    assert_eq!(
        mention.next_action,
        "replace_mention_with_observer_before_credit"
    );
    assert!(mention.suggested_shape.contains("token mention"));
    assert!(mention.stop_condition.contains("token-only evidence"));

    let missing_external = bun_cross_language_advisory_packet(&packet_grip(
        "rust_ungripped_ts_missing_external_oracle",
        Vec::new(),
        vec!["external_oracle:stable_byte_copy".to_string()],
        None,
    ));
    assert_eq!(
        missing_external.next_action,
        "connect_external_oracle_before_test_placement"
    );
    assert!(
        missing_external
            .suggested_shape
            .contains("external callsite")
    );
    assert!(
        missing_external
            .stop_condition
            .contains("external stable-byte oracle")
    );
}

#[test]
fn bun_cross_language_agent_packet_covers_missing_discriminator_shapes() {
    let shared = bun_cross_language_advisory_packet(&packet_grip(
        "rust_ungripped_ts_missing_discriminator",
        vec!["shared_array_buffer".to_string()],
        vec!["boundary_discriminator:shared_array_buffer".to_string()],
        Some(packet_placement()),
    ));
    assert!(
        shared
            .suggested_shape
            .contains("new SharedArrayBuffer(...)")
    );
    assert_eq!(
        shared.next_action,
        "add_typescript_discriminator_in_suggested_file"
    );

    let both = bun_cross_language_advisory_packet(&packet_grip(
        "rust_ungripped_ts_missing_discriminator",
        vec![
            "shared_array_buffer".to_string(),
            "resizable_array_buffer".to_string(),
        ],
        vec![
            "boundary_discriminator:shared_array_buffer".to_string(),
            "boundary_discriminator:resizable_array_buffer".to_string(),
        ],
        Some(packet_placement()),
    ));
    assert!(both.suggested_shape.contains("SharedArrayBuffer"));
    assert!(both.suggested_shape.contains("resizable ArrayBuffer"));

    let generic_without_placement = bun_cross_language_advisory_packet(&packet_grip(
        "rust_ungripped_ts_missing_discriminator",
        vec!["custom_discriminator".to_string()],
        vec!["boundary_discriminator:custom_discriminator".to_string()],
        None,
    ));
    assert_eq!(generic_without_placement.ts_test_file, None);
    assert_eq!(
        generic_without_placement.next_action,
        "inspect_typescript_placement_evidence"
    );
    assert!(
        generic_without_placement
            .suggested_shape
            .contains("custom_discriminator")
    );
    assert!(
        generic_without_placement
            .stop_condition
            .contains("placement evidence is credited")
    );

    let named_limitation = bun_cross_language_advisory_packet(&packet_grip(
        "named_static_limitation",
        Vec::new(),
        Vec::new(),
        None,
    ));
    assert_eq!(
        named_limitation.next_action,
        "inspect_named_static_limitation"
    );
    assert!(
        named_limitation
            .suggested_shape
            .contains("named static limitation")
    );
    assert!(
        named_limitation
            .stop_condition
            .contains("public repair packets")
    );
}

#[test]
fn stable_byte_proof_mode_is_advisory() {
    let discriminated = stable_byte_proof_mode(&packet_grip(
        "rust_ungripped_ts_discriminated",
        Vec::new(),
        Vec::new(),
        None,
    ));
    assert_eq!(discriminated.mode, "observable_red_green");
    assert!(discriminated.reason.contains("stable-byte evidence"));
    assert_eq!(discriminated.authority_boundary, "preview_advisory_only");
    assert!(!discriminated.runtime_execution);
    assert!(!discriminated.mutation_execution);
    assert!(!discriminated.miri_execution);
    assert!(!discriminated.proof_claim);

    let missing_with_placement = stable_byte_proof_mode(&packet_grip(
        "rust_ungripped_ts_missing_discriminator",
        vec!["resizable_array_buffer".to_string()],
        vec!["boundary_discriminator:resizable_array_buffer".to_string()],
        Some(packet_placement()),
    ));
    assert_eq!(missing_with_placement.mode, "observable_red_green");
    assert!(
        missing_with_placement
            .reason
            .contains("missing TypeScript discriminator")
    );

    let bridge_unknown = stable_byte_proof_mode(&packet_grip(
        "bridge_unknown",
        Vec::new(),
        vec!["binding_or_ffi_edge".to_string()],
        None,
    ));
    assert_eq!(bridge_unknown.mode, "bridge_unknown");
    assert!(bridge_unknown.reason.contains("binding or FFI edge"));

    let mention = stable_byte_proof_mode(&packet_grip(
        "ts_mention_not_observer",
        Vec::new(),
        vec![
            "external_callsite:view_backed_blob_input".to_string(),
            "external_oracle:stable_byte_copy".to_string(),
        ],
        None,
    ));
    assert_eq!(mention.mode, "static_limitation");
    assert!(mention.reason.contains("Token evidence"));

    let missing_external = stable_byte_proof_mode(&packet_grip(
        "rust_ungripped_ts_missing_external_oracle",
        Vec::new(),
        vec!["external_oracle:stable_byte_copy".to_string()],
        None,
    ));
    assert_eq!(missing_external.mode, "static_limitation");
    assert!(
        missing_external
            .reason
            .contains("lacks a credited observer")
    );

    let helper_gated = stable_byte_proof_mode(&packet_grip(
        "rust_ungripped_ts_helper_gated",
        Vec::new(),
        vec!["helper:bun_write_fixture_helper".to_string()],
        None,
    ));
    assert_eq!(helper_gated.mode, "helper_gated");
    assert!(helper_gated.reason.contains("blocked on a helper"));

    let mutation_plus_miri = stable_byte_proof_mode(&packet_grip(
        "rust_ungripped_ts_mutation_plus_miri",
        Vec::new(),
        vec!["miri_model".to_string()],
        None,
    ));
    assert_eq!(mutation_plus_miri.mode, "mutation_plus_miri");
    assert!(
        mutation_plus_miri
            .reason
            .contains("mutation plus Miri or model proof")
    );

    let named_limitation = stable_byte_proof_mode(&packet_grip(
        "named_static_limitation",
        Vec::new(),
        Vec::new(),
        None,
    ));
    assert_eq!(named_limitation.mode, "static_limitation");
    assert!(named_limitation.reason.contains("safe action leg"));
}

#[test]
fn typescript_preview_card_keeps_mock_payload_advisory() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::MockExpectation, OracleStrength::Medium);
    finding.related_tests[0].oracle =
        Some("expect(sink.record).toHaveBeenCalledWith(\"ready\")".to_string());

    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;

    assert!(!card.repair_packet_ready);
    assert!(
        card.suggested_assertion_shape
            .contains("bounded mock interaction evidence advisory")
    );
    assert!(
        card.limits
            .iter()
            .any(|limit| limit.contains("gate authority"))
    );
    Ok(())
}

#[test]
fn typescript_preview_card_projects_evidence_only_static_limit() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::ExactValue, OracleStrength::Strong);
    finding
        .evidence
        .push("static_limit typescript_owner_extraction_partial: enum member".to_string());

    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;

    assert_eq!(
        card.static_limits,
        vec!["typescript_owner_extraction_partial"]
    );
    assert!(card.suggested_assertion_shape.contains("static limitation"));
    Ok(())
}

#[test]
fn typescript_preview_card_names_static_limit() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::ExactValue, OracleStrength::Strong);
    finding.static_limit_kind = Some(StaticLimitKind::MockedModule);

    let card = typescript_preview_card(&finding)
        .ok_or_else(|| "expected TypeScript preview card".to_string())?;

    assert_eq!(card.static_limits, vec!["mocked_module"]);
    assert!(card.suggested_assertion_shape.contains("static limitation"));
    assert_eq!(card.verify_command, None);
    Ok(())
}

#[cfg(feature = "lang-typescript")]
fn sample_bun_missing_resizable_finding() -> Result<Finding, String> {
    use crate::analysis::language::{
        BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE, TypeScriptBunBridgeHint,
        build_registered_edge_evidence_line_for_profile,
    };
    let mut finding = sample_finding(OracleKind::ExactValue, OracleStrength::Strong);
    finding.evidence = vec![
        "owner: Blob::from_js_without_defer_gc".to_string(),
        "gap_state: static_limitation".to_string(),
        "actionability_category: cross_language_oracle_visibility_unresolved".to_string(),
        "why_not_actionable: configured Bun Blob TypeScript preview evidence is missing external discriminator(s): resizable_array_buffer; placement can name the existing TypeScript Blob test file, but RIPR cannot emit a public repair packet without verification, receipt, and edit-surface evidence".to_string(),
        "repair_route: analysis/cross-language-oracle-visibility".to_string(),
        "missing_actionability_fields: verify_command, receipt_command, must_not_change, allowed_edit_surface".to_string(),
        "missing_graph_legs: boundary_discriminator:resizable_array_buffer".to_string(),
        "unlock_condition: add or inspect the missing external TypeScript discriminator(s) in test/js/web/fetch/blob.test.ts and keep repair-packet projection blocked until verify, receipt, and edit-surface evidence exists".to_string(),
        "evidence_needed_to_promote: the missing TypeScript discriminator in the configured Blob test file plus verify command, receipt command, and edit constraints before repair-packet projection".to_string(),
        "raw_evidence_ref: leg=rust_seam;file=src/jsc/Blob.rs;line=42;kind=rust_boundary;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=array_buffer.shared || array_buffer.resizable".to_string(),
        "raw_evidence_ref: leg=binding_edge;file=src/jsc/Blob.rs;line=42;kind=configured_bridge;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=configured Bun Blob bridge to test/js/web/fetch/blob.test.ts".to_string(),
        "raw_evidence_ref: leg=boundary_discriminator;file=test/js/web/fetch/blob.test.ts;line=12;kind=shared_array_buffer;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const shared = new SharedArrayBuffer(4)".to_string(),
        "raw_evidence_ref: leg=external_callsite;file=test/js/web/fetch/blob.test.ts;line=13;kind=view_backed_blob_input;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const blob = new Blob([new Uint8Array(shared)])".to_string(),
        "raw_evidence_ref: leg=external_oracle;file=test/js/web/fetch/blob.test.ts;line=15;kind=stable_byte_copy_oracle;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=expect([...copied]).toEqual([0, 0, 0, 0])".to_string(),
        build_registered_edge_evidence_line_for_profile(
            BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE,
            r#"
test("blob copies shared buffers", async () => {
  const shared = new SharedArrayBuffer(4);
  const blob = new Blob([new Uint8Array(shared)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#,
            42,
            "array_buffer.shared || array_buffer.resizable",
            None,
        )?,
        "typescript_bun_ub_test_placement: rank=1 suggested_test_file=test/js/web/fetch/blob.test.ts reason=\"existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer\" basis=configured_bridge_suggested_test_file,same_js_surface,same_boundary_vocabulary authority=preview_advisory_only repair_packet_ready=false".to_string(),
        TypeScriptBunBridgeHint::bridge_boundary_evidence_line().to_string(),
    ];
    Ok(finding)
}

#[cfg(feature = "lang-typescript")]
fn sample_bun_multiple_profile_finding() -> Result<Finding, String> {
    use crate::analysis::language::{
        BUN_ARRAY_BUFFER_COPY_TO_UNSHARED_BRIDGE_PROFILE,
        build_registered_edge_evidence_line_for_profile,
    };

    let mut finding = sample_bun_missing_resizable_finding()?;
    let copy_source = r#"
test("blob copies shared and resizable buffers through copy path", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;
    finding
        .evidence
        .push(build_registered_edge_evidence_line_for_profile(
            BUN_ARRAY_BUFFER_COPY_TO_UNSHARED_BRIDGE_PROFILE,
            copy_source,
            341,
            "pub fn copy_to_unshared(buffer: JSValue) -> JSValue {",
            None,
        )?);
    Ok(finding)
}

/// #18019: the verify command is rooted only at a plain relative package
/// directory. A root that climbs out of, or is not relative to, the selected
/// root never becomes a `cd` target, on the card or in its JSON.
#[test]
fn nested_verify_cwd_roots_only_at_a_plain_relative_package_directory() -> Result<(), String> {
    for (package_root, expected) in [
        ("packages/app", Some("packages/app")),
        (".", None),
        ("../outside", None),
        ("packages/../../outside", None),
        ("/srv/outside", None),
    ] {
        let mut finding = sample_finding(OracleKind::SmokeOnly, OracleStrength::Smoke);
        finding
            .evidence
            .push(format!("typescript_package_root: {package_root}"));
        finding
            .evidence
            .push("typescript_verify_command: npx vitest run".to_string());
        assert_eq!(
            super::typescript_nested_verify_cwd(&finding).as_deref(),
            expected,
            "{package_root}"
        );
        let card = typescript_preview_card(&finding)
            .ok_or_else(|| format!("expected a preview card for {package_root}"))?;
        assert_eq!(card.verify_cwd.as_deref(), expected, "{package_root}");
        let json = typescript_preview_card_json_value(&card);
        assert_eq!(
            json["verify"]["command"], "npx vitest run",
            "{package_root}"
        );
        assert_eq!(
            json["verify"]
                .get("cwd")
                .and_then(serde_json::Value::as_str),
            expected,
            "{package_root}"
        );
    }
    Ok(())
}

/// #22346: a Vitest dependency hint with a Node `typescript_verify_command`
/// evidence line still renders that command on the card and in JSON.
#[test]
fn vitest_hint_with_node_verify_command_renders_on_card_and_json() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::ExactValue, OracleStrength::Strong);
    finding.evidence.extend([
        "typescript_framework_hint: vitest".to_string(),
        "typescript_verify_command: node --test test/s.test.js".to_string(),
        "typescript_package_root: .".to_string(),
    ]);
    let card = typescript_preview_card(&finding).ok_or("expected preview card")?;
    assert_eq!(
        card.verify_command.as_deref(),
        Some("node --test test/s.test.js")
    );
    let json = typescript_preview_card_json_value(&card);
    assert_eq!(json["verify"]["command"], "node --test test/s.test.js");
    Ok(())
}

/// #22346: sibling integration packages keep the nested verify `cwd` on card
/// and JSON when the evidence names a package-relative Node command.
#[test]
fn node_verify_command_carries_sibling_package_cwd_on_card_and_json() -> Result<(), String> {
    let mut finding = sample_finding(OracleKind::ExactValue, OracleStrength::Strong);
    finding.evidence.extend([
        "typescript_framework_hint: vitest".to_string(),
        "typescript_package_root: packages/integration".to_string(),
        "typescript_verify_command: node --test test/s.test.js".to_string(),
    ]);
    let card = typescript_preview_card(&finding).ok_or("expected preview card")?;
    assert_eq!(card.verify_cwd.as_deref(), Some("packages/integration"));
    let json = typescript_preview_card_json_value(&card);
    assert_eq!(json["verify"]["command"], "node --test test/s.test.js");
    assert_eq!(json["verify"]["cwd"], "packages/integration");
    Ok(())
}

#[cfg(feature = "lang-typescript")]
fn sample_bun_bridge_unknown_finding() -> Result<Finding, String> {
    use crate::analysis::language::{
        BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE, TypeScriptBunBridgeConfidence,
        build_registered_edge_evidence_line_for_profile,
    };

    let mut finding = sample_finding(OracleKind::ExactValue, OracleStrength::Strong);
    finding.evidence = vec![
        "owner: Blob::from_js_without_defer_gc".to_string(),
        "gap_state: static_limitation".to_string(),
        "actionability_category: cross_language_oracle_visibility_unresolved".to_string(),
        "why_not_actionable: TypeScript discriminators are present, but the Rust bridge is unknown and must not be reported as no_static_path".to_string(),
        "repair_route: analysis/cross-language-oracle-visibility".to_string(),
        "missing_actionability_fields: bridge_hint, raw_evidence_refs".to_string(),
        "missing_graph_legs: binding_or_ffi_edge".to_string(),
        "unlock_condition: name the binding or FFI edge from the Rust seam to the external test before crediting external discriminators".to_string(),
        "evidence_needed_to_promote: configured bridge hint or generated bridge fact plus raw evidence refs".to_string(),
        "raw_evidence_ref: leg=rust_seam;file=src/jsc/Blob.rs;line=42;kind=rust_boundary;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=array_buffer.shared || array_buffer.resizable".to_string(),
        "raw_evidence_ref: leg=boundary_discriminator;file=test/js/web/fetch/blob.test.ts;line=12;kind=shared_array_buffer;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const shared = new SharedArrayBuffer(4)".to_string(),
        "raw_evidence_ref: leg=boundary_discriminator;file=test/js/web/fetch/blob.test.ts;line=13;kind=resizable_array_buffer;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const growable = new ArrayBuffer(4, { maxByteLength: 8 })".to_string(),
        "raw_evidence_ref: leg=external_callsite;file=test/js/web/fetch/blob.test.ts;line=14;kind=view_backed_blob_input;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)])".to_string(),
        "raw_evidence_ref: leg=external_oracle;file=test/js/web/fetch/blob.test.ts;line=16;kind=stable_byte_copy_oracle;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=expect([...copied]).toEqual([0, 0, 0, 0])".to_string(),
        build_registered_edge_evidence_line_for_profile(
            BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE,
            r#"
test("blob copies shared and resizable buffers", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#,
            42,
            "array_buffer.shared || array_buffer.resizable",
            Some(TypeScriptBunBridgeConfidence::Unknown),
        )?,
    ];
    Ok(finding)
}

fn packet_grip(
    state: &str,
    missing_discriminators: Vec<String>,
    missing_graph_legs: Vec<String>,
    placement: Option<TypeScriptBunTestPlacement>,
) -> TypeScriptBunCrossLanguageGrip {
    TypeScriptBunCrossLanguageGrip {
        state: state.to_string(),
        rust_file: "src/jsc/Blob.rs".to_string(),
        rust_owner: "Blob::from_js_without_defer_gc".to_string(),
        rust_boundary: "array_buffer.shared || array_buffer.resizable".to_string(),
        ts_test_file: "test/js/web/fetch/blob.test.ts".to_string(),
        ts_verdict: state.to_string(),
        bridge_confidence: "configured_hint".to_string(),
        missing_discriminators,
        limitation_category: "cross_language_oracle_visibility_unresolved".to_string(),
        repair_route: "analysis/cross-language-oracle-visibility".to_string(),
        missing_graph_legs,
        unlock_condition: None,
        raw_evidence_refs: Vec::new(),
        action: "route_cross_language_oracle_visibility_limitation".to_string(),
        suggested_test_file: "not_applicable".to_string(),
        placement,
        authority_boundary: "preview_advisory_only".to_string(),
        repair_packet_ready: false,
    }
}

fn packet_placement() -> TypeScriptBunTestPlacement {
    TypeScriptBunTestPlacement {
        rank: 1,
        suggested_test_file: "test/js/web/fetch/blob.test.ts".to_string(),
        reason: "existing Blob + ArrayBuffer integration tests live there".to_string(),
        basis: vec!["configured_bridge_suggested_test_file".to_string()],
        authority_boundary: "preview_advisory_only".to_string(),
        repair_packet_ready: false,
    }
}

fn sample_finding(oracle_kind: OracleKind, oracle_strength: OracleStrength) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_pricing.ts:2:typescript_preview".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_pricing.ts:2:typescript_preview".to_string()),
            location: SourceLocation::new("src/pricing.ts", 2, 1),
            owner: Some(crate::domain::SymbolId(
                "typescript:src/pricing.ts::discountedTotal".to_string(),
            )),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("if (amount >= threshold) {".to_string()),
            expression: "if (amount >= threshold) {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: stage(StageState::Yes),
            infect: stage(StageState::Unknown),
            propagate: stage(StageState::Unknown),
            reveal: RevealEvidence {
                observe: stage(StageState::Weak),
                discriminate: stage(StageState::Weak),
            },
        },
        confidence: 0.4,
        evidence: vec![
            "owner: discountedTotal".to_string(),
            "gap_state: unknown".to_string(),
            "actionability_category: incomplete_repair_packet".to_string(),
            "why_not_actionable: TypeScript preview lacks a complete repair packet contract"
                .to_string(),
            "repair_route: project canonical TypeScript repair packet fields later"
                .to_string(),
            "missing_actionability_fields: canonical_gap_id, verify_command".to_string(),
            "evidence_needed_to_promote: canonical gap identity and verify command"
                .to_string(),
            "raw_evidence_ref: file=src/pricing.ts;line=2;kind=typescript_preview_probe;source_id=probe:src_pricing.ts:2:typescript_preview;owner=discountedTotal".to_string(),
        ],
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: "discount smoke".to_string(),
            file: PathBuf::from("tests/pricing.test.ts"),
            line: 7,
            oracle: Some("expect(discountedTotal(10)).toBeTruthy()".to_string()),
            oracle_kind,
            oracle_strength,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: None,
        language: Some(LanguageId::TypeScript),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: Some(OwnerKind::Function),
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Low, "stage")
}

/// #17796: a TypeScript preview finding's content-addressed gap id is named on
/// every check surface that names gap ids: check JSON, human-full, GitHub and
/// SARIF all read `finding_canonical_gap_id`, so none drops it silently. A
/// base-side control (no preview card) names it nowhere.
#[test]
fn typescript_preview_gap_id_is_named_on_json_human_github_and_sarif() -> Result<(), String> {
    use crate::output::format::OutputFormat;
    use crate::output::render::render_check_with_config;
    let mut finding = sample_finding(OracleKind::SmokeOnly, OracleStrength::Smoke);
    finding.id = "probe:src_pricing.ts:typescript_preview:1a2b3c4d".to_string();
    finding.probe.id = ProbeId(finding.id.clone());
    assert!(
        typescript_preview_card(&finding).is_some(),
        "fixture subject"
    );
    let expected = "gap:typescript:typescript_preview:1a2b3c4d";
    assert_eq!(
        crate::output::typescript_packet_projection::finding_canonical_gap_id(&finding).as_deref(),
        Some(expected)
    );
    let mut base_side = finding.clone();
    base_side.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    assert_eq!(
        crate::output::typescript_packet_projection::finding_canonical_gap_id(&base_side),
        None
    );

    let output = crate::app::CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: crate::app::Mode::Draft,
        root: PathBuf::from("."),
        base: Some("origin/main".to_string()),
        summary: crate::domain::Summary::default(),
        findings: vec![finding],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
        file_fact_cache: None,
        analyzed_revisions: None,
    };
    let config = crate::config::RiprConfig::default();
    let json: serde_json::Value = serde_json::from_str(&render_check_with_config(
        &output,
        &OutputFormat::Json,
        &config,
    )?)
    .map_err(|error| error.to_string())?;
    assert_eq!(json["findings"][0]["canonical_gap_id"], expected, "{json}");
    let human = render_check_with_config(&output, &OutputFormat::HumanFull, &config)?;
    assert!(
        human.contains(&format!("gap id (for scripts): {expected}")),
        "{human}"
    );
    let github = render_check_with_config(&output, &OutputFormat::Github, &config)?;
    assert!(
        github.contains(&format!("Canonical gap: `{expected}`")),
        "{github}"
    );
    let sarif: serde_json::Value = serde_json::from_str(&render_check_with_config(
        &output,
        &OutputFormat::Sarif,
        &config,
    )?)
    .map_err(|error| error.to_string())?;
    assert_eq!(
        sarif["runs"][0]["results"][0]["properties"]["canonical_gap_id"], expected,
        "{sarif}"
    );
    Ok(())
}

/// One registered-edge row exactly as the Bun bridge producer wrote it for
/// `sample_bun_missing_resizable_finding`. It is frozen so that a build
/// without the TypeScript adapter, which cannot run the producer, still reads
/// a real row: a finding can reach the card from JSON in any build.
const FROZEN_REGISTERED_EDGE_ROW: &str = r#"cross_language_registered_edge_v1: {"edge_id":"bun:36:typescript.bun.configured_preview.v1|17:configured_bridge|sha256:ee03a7553aa91956fb5f8b008d32ece927a245b41e790c9c483656d78e6a83ec:36:typescript.bun.configured_preview.v1|17:configured_bridge|sha256:ee03a7553aa91956fb5f8b008d32ece927a245b41e790c9c483656d78e6a83ec:src/jsc/Blob.rs:Blob::from_js_without_defer_gc:42","source":{"language":"rust","subject_id":"src/jsc/Blob.rs:42:Blob::from_js_without_defer_gc:array_buffer.shared || array_buffer.resizable","subject_body_digest":"sha256:a5a2b531142fbf63208de941c4efb5b347a0ca0cfeca14570df99193a541aa7b","display_name":"src/jsc/Blob.rs","project":{"project_id":"typescript.bun.configured_preview.v1","package_id":"configured_bridge","config_digest":"sha256:ee03a7553aa91956fb5f8b008d32ece927a245b41e790c9c483656d78e6a83ec"}},"target":{"language":"typescript","subject_id":"test/js/web/fetch/blob.test.ts#sha256:acea7441b7aba38239cc17cf510468bd0125c4c38d16df444c5c4f806befe17e","subject_body_digest":"sha256:1fa9628d7d6e2e753244b2474d65e71b7be1e3d50eff9c6bb87d5fceee884696","display_name":"test/js/web/fetch/blob.test.ts","project":{"project_id":"typescript.bun.configured_preview.v1","package_id":"configured_bridge","config_digest":"sha256:ee03a7553aa91956fb5f8b008d32ece927a245b41e790c9c483656d78e6a83ec"}},"direction":"source_to_target","boundary_family":"manual_registered_bridge","producer_id":"typescript.bun.configured_bridge","producer_basis":"registered_producer_fact","exactness":"partial","declared_strength":"unsupported","effective_strength":"unsupported","propagation_ceiling":"unsupported","generated_artifacts":[],"obligations":[],"first_unresolved_leg":"partial_facts","currentness":"partial_facts","disposition":"unresolved_leg","limitations":[{"limitation_id":"preview_advisory_only","category":"ts_missing_resizable","message":"route_cross_language_oracle_visibility_limitation"},{"limitation_id":"partial_facts","category":"missing_graph_leg","message":"rust_ungripped_ts_missing_discriminator"},{"limitation_id":"boundary_discriminator:resizable_array_buffer","category":"missing_graph_leg","message":"rust_ungripped_ts_missing_discriminator"}],"non_claims":[{"claim":"runtime_execution","reason":"preview_advisory_only"},{"claim":"repair_packet_ready","reason":"preview_advisory_only"},{"claim":"support_promotion","reason":"preview_advisory_only"}]}"#;

const LEGACY_SHARED_BRIDGE_ROWS: [&str; 3] = [
    "typescript_bun_ub_bridge_hint: confidence=configured_hint rust_file=src/jsc/array_buffer.rs rust_owner=copy_to_unshared rust_boundary=\"array_buffer.shared || array_buffer.resizable\" ts_test_file=test/js/web/fetch/blob.test.ts",
    "typescript_bun_ub_bridge_verdict: ts_missing_shared missing_discriminators=shared_array_buffer action=route_cross_language_oracle_visibility_limitation suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false",
    "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_missing_discriminator rust_grip=ungripped ts_verdict=ts_missing_shared action=route_cross_language_oracle_visibility_limitation authority=preview_advisory_only suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false",
];

fn finding_with_bridge_rows(rows: &[&str]) -> Finding {
    let mut finding = sample_finding(OracleKind::ExactValue, OracleStrength::Strong);
    // The rows `sample_bun_missing_resizable_finding` carries around its
    // bridge rows, so the card is built the same way.
    finding.evidence = vec![
        "owner: Blob::from_js_without_defer_gc".to_string(),
        "gap_state: static_limitation".to_string(),
        "actionability_category: cross_language_oracle_visibility_unresolved".to_string(),
        "why_not_actionable: configured Bun Blob TypeScript preview evidence is missing external discriminator(s): resizable_array_buffer; placement can name the existing TypeScript Blob test file, but RIPR cannot emit a public repair packet without verification, receipt, and edit-surface evidence".to_string(),
        "repair_route: analysis/cross-language-oracle-visibility".to_string(),
        "missing_actionability_fields: verify_command, receipt_command, must_not_change, allowed_edit_surface".to_string(),
        "missing_graph_legs: boundary_discriminator:resizable_array_buffer".to_string(),
        "unlock_condition: add or inspect the missing external TypeScript discriminator(s) in test/js/web/fetch/blob.test.ts and keep repair-packet projection blocked until verify, receipt, and edit-surface evidence exists".to_string(),
        "evidence_needed_to_promote: the missing TypeScript discriminator in the configured Blob test file plus verify command, receipt command, and edit constraints before repair-packet projection".to_string(),
        "raw_evidence_ref: leg=rust_seam;file=src/jsc/Blob.rs;line=42;kind=rust_boundary;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=array_buffer.shared || array_buffer.resizable".to_string(),
        "raw_evidence_ref: leg=binding_edge;file=src/jsc/Blob.rs;line=42;kind=configured_bridge;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=configured Bun Blob bridge to test/js/web/fetch/blob.test.ts".to_string(),
        "raw_evidence_ref: leg=boundary_discriminator;file=test/js/web/fetch/blob.test.ts;line=12;kind=shared_array_buffer;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const shared = new SharedArrayBuffer(4)".to_string(),
        "raw_evidence_ref: leg=external_callsite;file=test/js/web/fetch/blob.test.ts;line=13;kind=view_backed_blob_input;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=const blob = new Blob([new Uint8Array(shared)])".to_string(),
        "raw_evidence_ref: leg=external_oracle;file=test/js/web/fetch/blob.test.ts;line=15;kind=stable_byte_copy_oracle;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=expect([...copied]).toEqual([0, 0, 0, 0])".to_string(),
        "typescript_bun_ub_test_placement: rank=1 suggested_test_file=test/js/web/fetch/blob.test.ts reason=\"existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer\" basis=configured_bridge_suggested_test_file,same_js_surface,same_boundary_vocabulary authority=preview_advisory_only repair_packet_ready=false".to_string(),
        "typescript_bun_ub_bridge_boundary: preview_advisory_only no_source_edits no_generated_tests no_runtime_bun_execution no_mutation_execution no_default_gates no_badge_baseline_zero_or_support_tier_authority".to_string(),
    ];
    finding
        .evidence
        .extend(rows.iter().map(|row| (*row).to_string()));
    finding
}

fn bridge_grip(rows: &[&str]) -> Option<TypeScriptBunCrossLanguageGrip> {
    typescript_preview_card(&finding_with_bridge_rows(rows))
        .and_then(|card| card.bun_cross_language_grip)
}

/// Runs in every build, the Rust-only one included: a finding that carries
/// only a registered-edge row, as one read back from JSON can, still gets
/// its grip.
#[test]
fn registered_edge_row_alone_gives_the_grip_in_every_build() -> Result<(), String> {
    let grip = bridge_grip(&[FROZEN_REGISTERED_EDGE_ROW])
        .ok_or_else(|| "a registered-edge row alone gave no grip".to_string())?;
    assert_eq!(grip.state, "rust_ungripped_ts_missing_discriminator");
    assert_eq!(grip.rust_file, "src/jsc/Blob.rs");
    assert_eq!(grip.rust_owner, "Blob::from_js_without_defer_gc");
    assert_eq!(
        grip.rust_boundary,
        "array_buffer.shared || array_buffer.resizable"
    );
    assert_eq!(grip.ts_test_file, "test/js/web/fetch/blob.test.ts");
    assert_eq!(grip.ts_verdict, "ts_missing_resizable");
    assert_eq!(grip.bridge_confidence, "configured_hint");
    assert_eq!(grip.missing_discriminators, vec!["resizable_array_buffer"]);
    assert!(!grip.repair_packet_ready);
    Ok(())
}

/// The registered row wins over legacy rows beside it, and the legacy rows
/// alone still give their own grip.
#[test]
fn registered_edge_row_is_read_before_legacy_rows() -> Result<(), String> {
    let mut rows = LEGACY_SHARED_BRIDGE_ROWS.to_vec();
    let legacy = bridge_grip(&rows).ok_or_else(|| "legacy rows gave no grip".to_string())?;
    assert_eq!(legacy.ts_verdict, "ts_missing_shared");
    assert_eq!(legacy.rust_file, "src/jsc/array_buffer.rs");

    rows.push(FROZEN_REGISTERED_EDGE_ROW);
    let registered =
        bridge_grip(&rows).ok_or_else(|| "registered and legacy rows gave no grip".to_string())?;
    assert_eq!(registered.ts_verdict, "ts_missing_resizable");
    assert_eq!(registered.rust_file, "src/jsc/Blob.rs");
    Ok(())
}

/// A registered-edge row that does not parse is not a registered edge: alone
/// it gives no grip, and beside legacy rows the legacy grip stands.
#[test]
fn malformed_registered_edge_row_gives_no_grip_of_its_own() -> Result<(), String> {
    let cut = FROZEN_REGISTERED_EDGE_ROW
        .get(..FROZEN_REGISTERED_EDGE_ROW.len() / 2)
        .ok_or_else(|| "the frozen row could not be cut in half".to_string())?;
    let unknown_family = FROZEN_REGISTERED_EDGE_ROW.replace(
        "\"boundary_family\":\"manual_registered_bridge\"",
        "\"boundary_family\":\"not_a_family\"",
    );
    assert_ne!(unknown_family, FROZEN_REGISTERED_EDGE_ROW);
    for malformed in [cut, unknown_family.as_str()] {
        assert_eq!(bridge_grip(&[malformed]), None, "{malformed}");
        let mut rows = LEGACY_SHARED_BRIDGE_ROWS.to_vec();
        rows.push(malformed);
        let legacy = bridge_grip(&rows)
            .ok_or_else(|| "legacy rows beside a malformed row gave no grip".to_string())?;
        assert_eq!(legacy.ts_verdict, "ts_missing_shared");
    }
    Ok(())
}

/// The frozen row is the producer's current output, so the every-build tests
/// above read what the adapter really writes.
#[cfg(feature = "lang-typescript")]
#[test]
fn frozen_registered_edge_row_is_what_the_producer_writes() -> Result<(), String> {
    let finding = sample_bun_missing_resizable_finding()?;
    assert!(
        finding
            .evidence
            .iter()
            .any(|row| row == FROZEN_REGISTERED_EDGE_ROW),
        "{:#?}",
        finding.evidence
    );
    Ok(())
}
