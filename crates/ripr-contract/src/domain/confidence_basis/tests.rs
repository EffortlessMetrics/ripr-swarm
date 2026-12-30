use super::*;

fn inputs(related: bool, strong: bool, boundary: bool) -> ConfidenceBasisInputs {
    ConfidenceBasisInputs {
        has_related_test: related,
        has_heuristic_related_test: false,
        strong_oracle_present: strong,
        boundary_input_matched: boundary,
    }
}

#[test]
fn distinct_evidence_gets_distinct_basis_for_the_same_class() {
    let weak =
        ConfidenceCap::for_preview(&ExposureClass::WeaklyExposed, &inputs(true, false, true));
    let off_boundary =
        ConfidenceCap::for_preview(&ExposureClass::WeaklyExposed, &inputs(true, true, false));
    assert_ne!(weak, off_boundary);
    assert!(weak.contains(&ConfidenceCap::OracleBelowStrong));
    assert!(off_boundary.contains(&ConfidenceCap::BoundaryInputNotMatched));
}

#[test]
fn exposed_with_exact_oracle_carries_only_the_adapter_caps() {
    let caps = ConfidenceCap::for_preview(&ExposureClass::Exposed, &inputs(true, true, true));
    assert_eq!(
        caps,
        vec![
            ConfidenceCap::PreviewStagesNotModeled,
            ConfidenceCap::SyntaxFirstNoTypeResolution
        ]
    );
}

#[test]
fn line_names_language_and_denies_rust_comparability() {
    let caps =
        ConfidenceCap::for_preview(&ExposureClass::NoStaticPath, &inputs(false, false, true));
    let line = why_capped_line(&caps, Some(LanguageId::TypeScript)).unwrap_or_default();
    assert!(
        line.contains("infection/propagation not modeled (TypeScript)"),
        "{line}"
    );
    assert!(line.contains("no related test"), "{line}");
    assert!(line.contains("not on the same scale as Rust"), "{line}");
    assert!(why_capped_line(&[], None).is_none());
}

#[test]
fn exposed_without_a_strong_oracle_is_capped_on_the_oracle() {
    let caps = ConfidenceCap::for_preview(&ExposureClass::Exposed, &inputs(true, false, true));
    assert!(caps.contains(&ConfidenceCap::OracleBelowStrong), "{caps:?}");
    let strong = ConfidenceCap::for_preview(&ExposureClass::Exposed, &inputs(true, true, true));
    assert_ne!(caps, strong);
}

#[test]
fn remaining_arms_name_their_own_reason() {
    let unknown =
        ConfidenceCap::for_preview(&ExposureClass::StaticUnknown, &inputs(true, true, true));
    assert_eq!(
        unknown.last(),
        Some(&ConfidenceCap::DiscriminatorNotEstablished)
    );
    let none =
        ConfidenceCap::for_preview(&ExposureClass::WeaklyExposed, &inputs(false, false, true));
    assert_eq!(none.last(), Some(&ConfidenceCap::NoRelatedTest));
    let observed =
        ConfidenceCap::for_preview(&ExposureClass::WeaklyExposed, &inputs(true, true, true));
    assert_eq!(
        observed.last(),
        Some(&ConfidenceCap::ObservationNotConfirmed)
    );
    for cap in unknown.iter().chain(&none).chain(&observed) {
        assert!(!cap.as_str().is_empty() && !cap.summary(None).is_empty());
    }
}

#[test]
fn stage_named_caps_map_to_their_ripr_stage_key() {
    // RIPR-SPEC-0429: only the caps whose plain meaning names exactly one
    // stage map to a stage row; the closed set must stay exhaustive.
    let cases = [
        (ConfidenceCap::NoRelatedTest, Some("reach")),
        (ConfidenceCap::HeuristicRelatedTestOnly, Some("reach")),
        (ConfidenceCap::InfectionNotEstablished, Some("infect")),
        (ConfidenceCap::PropagationNotEstablished, Some("propagate")),
        (ConfidenceCap::ObservationNotConfirmed, Some("observe")),
        (
            ConfidenceCap::DiscriminatorNotEstablished,
            Some("discriminate"),
        ),
    ];
    for (cap, stage) in cases {
        assert_eq!(cap.capped_stage(), stage, "{cap:?}");
        // The mapping must agree with the cap's own plain wording.
        assert!(
            cap.summary(None).contains("establish")
                || cap.summary(None).contains("reaches")
                || cap.summary(None).contains("confirmed")
                || cap.summary(None).contains("heuristic")
        );
    }
    for cap in [
        ConfidenceCap::PreviewStagesNotModeled,
        ConfidenceCap::SyntaxFirstNoTypeResolution,
        ConfidenceCap::OracleBelowStrong,
        ConfidenceCap::BoundaryInputNotMatched,
        ConfidenceCap::BoundaryInputNotEstablished,
    ] {
        assert_eq!(cap.capped_stage(), None, "{cap:?}");
    }
}

#[test]
fn infection_and_propagation_unknown_name_their_own_reason() {
    let infection =
        ConfidenceCap::for_preview(&ExposureClass::InfectionUnknown, &inputs(true, true, true));
    assert_eq!(
        infection.last(),
        Some(&ConfidenceCap::InfectionNotEstablished)
    );
    let propagation = ConfidenceCap::for_preview(
        &ExposureClass::PropagationUnknown,
        &inputs(false, false, true),
    );
    assert_eq!(
        propagation.last(),
        Some(&ConfidenceCap::PropagationNotEstablished)
    );
}

#[test]
fn heuristic_only_related_test_caps_as_heuristic_not_no_related_test() {
    let heuristic_only = ConfidenceCap::for_preview(
        &ExposureClass::WeaklyExposed,
        &ConfidenceBasisInputs {
            has_related_test: false,
            has_heuristic_related_test: true,
            strong_oracle_present: false,
            boundary_input_matched: true,
        },
    );
    assert_eq!(
        heuristic_only.last(),
        Some(&ConfidenceCap::HeuristicRelatedTestOnly)
    );
    assert!(!heuristic_only.contains(&ConfidenceCap::NoRelatedTest));
    let line = why_capped_line(&heuristic_only, Some(LanguageId::TypeScript)).unwrap_or_default();
    assert!(
        line.contains("the related-test link is heuristic only"),
        "{line}"
    );
    assert!(
        !line.contains("no related test reaches the changed owner"),
        "{line}"
    );
}

#[test]
fn caps_serialize_as_their_wire_codes_with_their_summaries() {
    let expected = [
        (
            ConfidenceCap::PreviewStagesNotModeled,
            "preview_stages_not_modeled",
        ),
        (
            ConfidenceCap::SyntaxFirstNoTypeResolution,
            "syntax_first_no_type_resolution",
        ),
        (ConfidenceCap::NoRelatedTest, "no_related_test"),
        (
            ConfidenceCap::HeuristicRelatedTestOnly,
            "heuristic_related_test_only",
        ),
        (ConfidenceCap::OracleBelowStrong, "oracle_below_strong"),
        (
            ConfidenceCap::BoundaryInputNotMatched,
            "boundary_input_not_matched",
        ),
        (
            ConfidenceCap::BoundaryInputNotEstablished,
            "boundary_input_not_established",
        ),
        (
            ConfidenceCap::ObservationNotConfirmed,
            "observation_not_confirmed",
        ),
        (
            ConfidenceCap::DiscriminatorNotEstablished,
            "discriminator_not_established",
        ),
        (
            ConfidenceCap::InfectionNotEstablished,
            "infection_not_established",
        ),
        (
            ConfidenceCap::PropagationNotEstablished,
            "propagation_not_established",
        ),
    ];
    for (cap, code) in expected {
        assert_eq!(cap.as_str(), code, "{cap:?}");
    }
    let caps = [
        ConfidenceCap::NoRelatedTest,
        ConfidenceCap::OracleBelowStrong,
    ];
    let entries = basis_entries(&caps, Some(LanguageId::Python));
    let read: Vec<(&str, String)> = entries
        .iter()
        .map(|entry| (entry.code, entry.summary.clone()))
        .collect();
    assert_eq!(
        read,
        vec![
            (
                "no_related_test",
                ConfidenceCap::NoRelatedTest.summary(Some(LanguageId::Python))
            ),
            (
                "oracle_below_strong",
                ConfidenceCap::OracleBelowStrong.summary(Some(LanguageId::Python))
            ),
        ]
    );
    assert!(basis_entries(&[], None).is_empty());
}
