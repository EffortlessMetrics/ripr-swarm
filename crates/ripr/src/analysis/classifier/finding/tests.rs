#![cfg(not(ripr_lib_test_skip = "analysis::classifier"))]
use super::{
    ActivationEvidence, Unconfirmed, annotate_related_test_misses,
    bound_identifiers_from_owner_calls, closure_parameter_at, exact_oracle_aligns_with_sink,
    mark_ok_only_pins_not_observing, occurrence_in_arm_body, oracle_binds_sink_identity,
    oracle_text_aligns_with_sink, sink_kind_corresponds, strong_assertion_observes_owner_result,
    swaps_one_error_variant_for_another,
};
use crate::analysis::classifier::evidence::ClassifiedProbeEvidence;
use crate::analysis::rust_index::TestSummary;
use crate::domain::{
    Confidence, DeltaKind, FlowSinkFact, FlowSinkKind, OracleKind, OracleStrength, Probe,
    ProbeFamily, ProbeId, RelatedTest, RelationReason, RevealEvidence, RiprEvidence,
    SourceLocation, StageEvidence, StageState, SymbolId,
};
use std::path::PathBuf;

fn matched_row(name: &str, strength: OracleStrength) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/effects.rs"),
        line: 4,
        oracle: Some(format!("{name}_assertion")),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: strength,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

#[test]
fn exposed_marks_proximity_only_oracle_rows_as_no_call_path() {
    // #7642: on an exposed finding a matched oracle row linked by
    // proximity only never invokes the owner, so it must not render as
    // an unqualified oracle row next to the reaching test.
    let row = |name: &str, reason: Option<RelationReason>| RelatedTest {
        relation_reason: reason,
        ..matched_row(name, OracleStrength::Strong)
    };
    let mut rows = vec![
        row("reaches_owner", Some(RelationReason::DirectOwnerCall)),
        row(
            "sibling_asserts_elsewhere",
            Some(RelationReason::SameTestFile),
        ),
        row("named_after_owner", Some(RelationReason::OwnerNamedTest)),
        row(
            "assertion_target",
            Some(RelationReason::AssertionTargetAffinity),
        ),
        row("no_relation_recorded", None),
    ];
    annotate_related_test_misses(
        &mut rows,
        &crate::domain::ExposureClass::Exposed,
        true,
        &ProbeFamily::MatchArm,
        &ActivationEvidence::default(),
        Unconfirmed::Confirmed,
        &Default::default(),
    );
    assert_eq!(
        rows.iter().map(|row| row.miss).collect::<Vec<_>>(),
        vec![
            None,
            Some(crate::domain::RelatedTestMiss::NoCallPath),
            Some(crate::domain::RelatedTestMiss::NoCallPath),
            Some(crate::domain::RelatedTestMiss::NoCallPath),
            None,
        ]
    );
    // For an owner without a function, assertion-target affinity is how
    // the owner is observed, so that row keeps no miss; file proximity
    // still does not call the owner.
    let mut module_rows = vec![
        row(
            "sibling_asserts_elsewhere",
            Some(RelationReason::SameTestFile),
        ),
        row(
            "assertion_target",
            Some(RelationReason::AssertionTargetAffinity),
        ),
    ];
    annotate_related_test_misses(
        &mut module_rows,
        &crate::domain::ExposureClass::Exposed,
        false,
        &ProbeFamily::MatchArm,
        &ActivationEvidence::default(),
        Unconfirmed::Confirmed,
        &Default::default(),
    );
    assert_eq!(
        module_rows.iter().map(|row| row.miss).collect::<Vec<_>>(),
        vec![Some(crate::domain::RelatedTestMiss::NoCallPath), None,]
    );
}

#[test]
fn exposed_keeps_unmatched_and_oracle_free_rows_unannotated() {
    // Rows reveal already annotated, and rows with no matched oracle,
    // keep their existing state: the pass annotates matched oracle rows
    // only.
    let mut rows = vec![
        RelatedTest {
            miss: Some(crate::domain::RelatedTestMiss::AssertionNotObserving),
            miss_support: None,
            role: crate::domain::RelatedTestRole::ExaminedOnly,
            relation_reason: Some(RelationReason::SameTestFile),
            ..matched_row("examined_only", OracleStrength::None)
        },
        RelatedTest {
            oracle: None,
            relation_reason: Some(RelationReason::SameTestFile),
            ..matched_row("no_oracle_row", OracleStrength::None)
        },
    ];
    annotate_related_test_misses(
        &mut rows,
        &crate::domain::ExposureClass::StaticUnknown,
        true,
        &ProbeFamily::MatchArm,
        &ActivationEvidence::default(),
        Unconfirmed::Confirmed,
        &Default::default(),
    );
    assert_eq!(
        rows.iter().map(|row| row.miss).collect::<Vec<_>>(),
        vec![
            Some(crate::domain::RelatedTestMiss::AssertionNotObserving),
            None,
        ]
    );
}

#[test]
fn build_finding_mixed_confirmation_requires_a_complete_related_test_window() {
    use crate::analysis::classify::ProbeContext;
    use crate::analysis::rust_index::RustIndex;
    use crate::domain::{ExposureClass, RelatedTestMiss};

    let probe = probe(ProbeFamily::CallDeletion, "notify()");
    let index = RustIndex::default();
    let context = ProbeContext::new(&probe, None, Vec::new(), false, &index, false);
    // RIPR-SPEC-0224: a row-local miss must be established, never inferred
    // from an incomplete window's strongest listed rank (#5463).
    for strongest_first in [false, true] {
        for (truncated, omitted_strong) in [(false, false), (true, true), (true, false)] {
            let medium = related(
                "confirming_medium",
                "assert_eq!(calls, 1)",
                OracleStrength::Medium,
            );
            let strong = related(
                "unconfirmed_strong",
                "assert_eq!(other, 2)",
                OracleStrength::Strong,
            );
            let mut rows = if omitted_strong {
                // The stronger unconfirmed row was omitted. The remaining
                // medium row confirms; it must not inherit that miss.
                vec![medium]
            } else if strongest_first {
                vec![strong, medium]
            } else {
                vec![medium, strong]
            };
            let mut annotated = related(
                "already_annotated",
                "assert_eq!(unrelated, 3)",
                OracleStrength::Strong,
            );
            annotated.miss = Some(RelatedTestMiss::AssertionNotObserving);
            annotated.role = crate::domain::RelatedTestRole::ExaminedOnly;
            rows.push(annotated);
            let mut unmatched = related("unmatched", "unused", OracleStrength::Strong);
            unmatched.oracle = None;
            rows.push(unmatched);
            let listed = rows.len();
            let mut evidence = evidence(Vec::new(), rows);
            let discriminate = StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "(oracle_confirmation_mixed)",
            );
            evidence.ripr.reveal.discriminate = discriminate.clone();
            evidence.discriminate = discriminate;
            // Even if only an unmatched row was omitted, the total does
            // not establish which rank was dropped. Withholding is accepted.
            evidence.related_tests_matched_total = listed + usize::from(truncated);
            let finding = super::build_finding(&context, ExposureClass::WeaklyExposed, evidence);
            assert_eq!(finding.related_tests.len(), listed);
            assert_eq!(
                finding.related_tests_matched_total,
                Some(listed + usize::from(truncated))
            );
            for row in &finding.related_tests {
                let expected = match row.name.as_str() {
                    "unconfirmed_strong" if !truncated => {
                        Some(RelatedTestMiss::ObservationUnconfirmed)
                    }
                    "already_annotated" => Some(RelatedTestMiss::AssertionNotObserving),
                    _ => None,
                };
                assert_eq!(
                    row.miss, expected,
                    "row {} (truncated={truncated}, omitted_strong={omitted_strong}, strongest_first={strongest_first})",
                    row.name
                );
            }
        }
    }
}

#[test]
fn mixed_confirmation_marks_only_the_strongest_rows_unconfirmed() {
    // A strong unconfirmed oracle beside a medium mock that confirms:
    // only the strong row is established as unconfirmed.
    let mut rows = vec![
        matched_row("strong_exact", OracleStrength::Strong),
        matched_row("medium_mock", OracleStrength::Medium),
    ];
    annotate_related_test_misses(
        &mut rows,
        &crate::domain::ExposureClass::WeaklyExposed,
        true,
        &ProbeFamily::CallDeletion,
        &ActivationEvidence::default(),
        Unconfirmed::StrongestRank,
        &Default::default(),
    );
    assert_eq!(
        rows.iter().map(|row| row.miss).collect::<Vec<_>>(),
        vec![
            Some(crate::domain::RelatedTestMiss::ObservationUnconfirmed),
            None
        ]
    );
}

#[test]
fn no_static_path_reports_the_missing_call_before_an_assertion_reason() {
    let row = |name: &str, reason: RelationReason, miss| RelatedTest {
        relation_reason: Some(reason),
        miss,
        // The reveal producer pairs examined-only rows with this miss.
        role: if miss == Some(crate::domain::RelatedTestMiss::AssertionNotObserving) {
            crate::domain::RelatedTestRole::ExaminedOnly
        } else {
            crate::domain::RelatedTestRole::Contributing
        },
        ..matched_row(name, OracleStrength::None)
    };
    let mut rows = vec![
        row(
            "same_file_refused",
            RelationReason::SameTestFile,
            Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
        ),
        row(
            "same_module_no_assertion",
            RelationReason::SameModule,
            Some(crate::domain::RelatedTestMiss::NoAssertion),
        ),
        row(
            "same_file_unmatched",
            RelationReason::SameTestFile,
            Some(crate::domain::RelatedTestMiss::AssertionNotObserving),
        ),
        row(
            "seam_callee_refused",
            RelationReason::SeamCalleeCall,
            Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
        ),
        row(
            "direct_call_refused",
            RelationReason::DirectOwnerCall,
            Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
        ),
        row(
            "owner_named_refused",
            RelationReason::OwnerNamedTest,
            Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
        ),
        row(
            "assertion_target_refused",
            RelationReason::AssertionTargetAffinity,
            Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
        ),
    ];
    let mut module_owner_rows = rows.clone();
    annotate_related_test_misses(
        &mut rows,
        &crate::domain::ExposureClass::NoStaticPath,
        true,
        &ProbeFamily::ReturnValue,
        &ActivationEvidence::default(),
        Unconfirmed::Confirmed,
        &Default::default(),
    );
    assert_eq!(
        rows.iter().map(|row| row.miss).collect::<Vec<_>>(),
        vec![
            Some(crate::domain::RelatedTestMiss::NoCallPath),
            Some(crate::domain::RelatedTestMiss::NoCallPath),
            Some(crate::domain::RelatedTestMiss::AssertionNotObserving),
            Some(crate::domain::RelatedTestMiss::NoCallPath),
            Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
            // #7531: a test named after a function owner, or asserting
            // a token it names, never has to run it (#5335).
            Some(crate::domain::RelatedTestMiss::NoCallPath),
            Some(crate::domain::RelatedTestMiss::NoCallPath),
        ]
    );
    // For an owner without a function, the assertion-target affinity is
    // how the owner is observed, so that row keeps reveal's reason.
    annotate_related_test_misses(
        &mut module_owner_rows,
        &crate::domain::ExposureClass::NoStaticPath,
        false,
        &ProbeFamily::ReturnValue,
        &ActivationEvidence::default(),
        Unconfirmed::Confirmed,
        &Default::default(),
    );
    assert_eq!(
        module_owner_rows.last().and_then(|row| row.miss),
        Some(crate::domain::RelatedTestMiss::AssertionNotCredited)
    );

    let mut gap = vec![row(
        "same_file_refused",
        RelationReason::SameTestFile,
        Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
    )];
    annotate_related_test_misses(
        &mut gap,
        &crate::domain::ExposureClass::WeaklyExposed,
        true,
        &ProbeFamily::ReturnValue,
        &ActivationEvidence::default(),
        Unconfirmed::Confirmed,
        &Default::default(),
    );
    assert_eq!(
        gap[0].miss,
        Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
        "only no_static_path rewrites a recorded miss"
    );
}

/// #14454: on an `Err`-to-`Err` variant swap, a strong row whose only pin
/// is the `Ok` arm (`assert_eq!(f(..), Ok(..))`, a direct `.unwrap()` or
/// `.expect(..)`) cannot observe the change, so it is
/// `assertion_not_observing`, not `missing_exact_assertion`. Controls:
/// `assert_ne!`, an operand naming `Err`, and `.err().unwrap()` keep
/// `missing_exact_assertion`; a weak `is_err()` row stays
/// `weak_assertion`; a guard flip (an `Ok` pin can fail on the new code),
/// on its own or on the variant's line, an `Ok`-to-`Err` change, two
/// returns on one line, a new guarded branch, a match-arm probe, an
/// unknown base and a struct-field sink change nothing.
#[test]
fn an_ok_only_pin_does_not_observe_a_changed_error_variant() {
    use crate::domain::{
        DiscriminatorShape, FlowSinkFact, FlowSinkKind, MissingDiscriminatorFact, RelatedTestMiss,
    };
    let fact = |kind: FlowSinkKind| MissingDiscriminatorFact {
        value: "NameError::TooLong".to_string(),
        reason: "No exact error variant assertion for NameError::TooLong".to_string(),
        flow_sink: Some(FlowSinkFact {
            kind,
            text: "Result::Err(NameError::TooLong)".to_string(),
            line: 12,
            owner: None,
        }),
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    };
    let row = |name: &str, strength: OracleStrength, oracle: &str| RelatedTest {
        oracle: Some(oracle.to_string()),
        ..matched_row(name, strength)
    };
    let run = |kind: FlowSinkKind, changed: &Probe| {
        let mut rows = vec![
            row(
                "accepts_short_names",
                OracleStrength::Strong,
                "assert_eq!(parse_name(\"ada\"), Ok(\"ada\".to_string()));",
            ),
            row(
                "unwraps_short_names",
                OracleStrength::Strong,
                "assert_eq!(parse_name(\"ada\").unwrap(), \"ada\");",
            ),
            row(
                "expects_short_names",
                OracleStrength::Medium,
                "assert_eq!(parse_name(\"ada\").expect(\"valid\"), \"ada\");",
            ),
            row(
                "rejects_long_names",
                OracleStrength::Weak,
                "assert!(parse_name(\"abcdefghij\").is_err());",
            ),
            row(
                "not_an_ok",
                OracleStrength::Strong,
                "assert_ne!(parse_name(\"ada\"), Ok(String::new()));",
            ),
            row(
                "names_err",
                OracleStrength::Strong,
                "assert_eq!(parse_name(\"abcdefghij\"), Err(NameError::Empty));",
            ),
            row(
                "unwraps_the_error",
                OracleStrength::Strong,
                "assert_eq!(parse_name(\"abcdefghij\").err().unwrap(), Problem::TooLong);",
            ),
            row(
                "wraps_the_call",
                OracleStrength::Strong,
                "assert_eq!(Ok(parse_name(\"abcdefghij\")), expected);",
            ),
            row(
                "unwraps_the_expectation",
                OracleStrength::Strong,
                "assert_eq!(parse_name(\"abcdefghij\"), expected.unwrap());",
            ),
            row(
                "pins_a_bound_result",
                OracleStrength::Strong,
                "assert_eq!(Ok(7), result);",
            ),
            row(
                "pins_a_bound_string",
                OracleStrength::Strong,
                "assert_eq!(result, Ok(\"ada\".to_string()));",
            ),
            row(
                "unwraps_a_bound_result",
                OracleStrength::Strong,
                "assert_eq!(result.unwrap(), \"ada\".to_string());",
            ),
            row(
                "unwrapped_error",
                OracleStrength::Strong,
                "assert_eq!(parse_name(input).unwrap_err(), Problem::Empty);",
            ),
            row(
                "expected_error",
                OracleStrength::Strong,
                "assert_eq!(parse_name(input).expect_err(\"invalid\"), Problem::Empty);",
            ),
            row(
                "mapped_error",
                OracleStrength::Strong,
                "assert_eq!(parse_name(input).map_err(classify), Ok(name));",
            ),
            row(
                "reversed_ok",
                OracleStrength::Strong,
                "assert_eq!(Ok(name), parse_name());",
            ),
            row(
                "multiline_ok",
                OracleStrength::Strong,
                "assert_eq!(\n    parse_name(input),\n    Ok(name),\n);",
            ),
            RelatedTest {
                relation_reason: Some(RelationReason::DirectOwnerCall),
                ..row(
                    "matches_ok",
                    OracleStrength::Weak,
                    "assert!(matches!(parse_name(), Ok(_)));",
                )
            },
            RelatedTest {
                relation_reason: Some(RelationReason::DirectOwnerCall),
                ..row(
                    "matches_other",
                    OracleStrength::Weak,
                    "assert!(matches!(other(parse_name()), Ok(_)));",
                )
            },
            row(
                "debug_ok",
                OracleStrength::Strong,
                "debug_assert_eq!(parse_name(input), Ok(name));",
            ),
            row(
                "panic_checks_variant",
                OracleStrength::Strong,
                "assert_eq!(parse_name(input).unwrap(), name);",
            ),
            row(
                "pins_unit",
                OracleStrength::Strong,
                "assert_eq!(result, Ok(()));",
            ),
        ];
        let activation = ActivationEvidence {
            missing_discriminators: vec![fact(kind)],
            ..ActivationEvidence::default()
        };
        annotate_related_test_misses(
            &mut rows,
            &crate::domain::ExposureClass::WeaklyExposed,
            true,
            &changed.family,
            &activation,
            Unconfirmed::Confirmed,
            &Default::default(),
        );
        if swaps_one_error_variant_for_another(changed) {
            let mut panic = test_summary(
                "panic_checks_variant",
                "assert_eq!(parse_name(input).unwrap(), name);",
            );
            panic.attrs = vec![r#"#[should_panic(expected = "Empty")]"#.to_string()].into();
            panic.file = PathBuf::from("tests/effects.rs");
            panic.start_line = 4;
            mark_ok_only_pins_not_observing(
                &mut rows,
                &[(&panic, RelationReason::DirectOwnerCall)],
                Some("parse_name"),
            );
        }
        rows.into_iter()
            .map(|row| (row.name, row.miss))
            .collect::<Vec<_>>()
    };
    let changed = |family: ProbeFamily, before: Option<&str>, after: &str| Probe {
        before: before.map(str::to_string),
        ..probe(family, after)
    };
    let swap = changed(
        ProbeFamily::ErrorPath,
        Some("        return Err(NameError::Empty);"),
        "return Err(NameError::TooLong)",
    );
    let not_observing = Some(RelatedTestMiss::AssertionNotObserving);
    let exact = Some(RelatedTestMiss::MissingExactAssertion);
    let weak = Some(RelatedTestMiss::WeakAssertion);
    let unchanged = vec![
        ("accepts_short_names".to_string(), exact),
        ("unwraps_short_names".to_string(), exact),
        ("expects_short_names".to_string(), exact),
        ("rejects_long_names".to_string(), weak),
        ("not_an_ok".to_string(), exact),
        ("names_err".to_string(), exact),
        ("unwraps_the_error".to_string(), exact),
        ("wraps_the_call".to_string(), exact),
        ("unwraps_the_expectation".to_string(), exact),
        ("pins_a_bound_result".to_string(), exact),
        ("pins_a_bound_string".to_string(), exact),
        ("unwraps_a_bound_result".to_string(), exact),
        ("unwrapped_error".to_string(), exact),
        ("expected_error".to_string(), exact),
        ("mapped_error".to_string(), exact),
        ("reversed_ok".to_string(), exact),
        ("multiline_ok".to_string(), exact),
        ("matches_ok".to_string(), weak),
        ("matches_other".to_string(), weak),
        ("debug_ok".to_string(), exact),
        ("panic_checks_variant".to_string(), exact),
        ("pins_unit".to_string(), exact),
    ];
    let mut swapped = unchanged.clone();
    for row in &mut swapped[..3] {
        row.1 = not_observing;
    }
    // An `Ok` pin or unwrap of a bound result still pins the success arm,
    // in either operand order and with a no-argument or unit inner value.
    for row in &mut swapped {
        if [
            "matches_ok",
            "debug_ok",
            "reversed_ok",
            "multiline_ok",
            "pins_a_bound_result",
            "pins_a_bound_string",
            "unwraps_a_bound_result",
            "pins_unit",
        ]
        .contains(&row.0.as_str())
        {
            row.1 = not_observing;
        }
    }
    assert_eq!(run(FlowSinkKind::ErrorVariant, &swap), swapped);
    // The return_value probe on the same line gets the same rows.
    let return_value = Probe {
        family: ProbeFamily::ReturnValue,
        ..swap.clone()
    };
    assert_eq!(run(FlowSinkKind::ErrorVariant, &return_value), swapped);
    // A flipped guard keeps the same `Err` but sends `Ok` inputs to it,
    // so an `Ok` pin can fail on the new code: no rewrite.
    let guard_flip = changed(
        ProbeFamily::Predicate,
        Some("if name.is_empty() {"),
        "if !name.is_empty() {",
    );
    assert_eq!(run(FlowSinkKind::ErrorVariant, &guard_flip), unchanged);
    // `Ok` to `Err`: an `Ok` pin that reaches the line now fails.
    let ok_to_err = changed(
        ProbeFamily::ErrorPath,
        Some("return Ok(name);"),
        "return Err(NameError::TooLong);",
    );
    assert_eq!(run(FlowSinkKind::ErrorVariant, &ok_to_err), unchanged);
    // A guard flipped on the same line as the variant: not a swap.
    let same_line_guard = changed(
        ProbeFamily::ErrorPath,
        Some("if a.is_empty() { return Err(NameError::Empty); }"),
        "if !a.is_empty() { return Err(NameError::TooLong); }",
    );
    assert_eq!(run(FlowSinkKind::ErrorVariant, &same_line_guard), unchanged);
    // Two returns on one line, the first turned into `Ok`: not a swap.
    let two_returns = changed(
        ProbeFamily::ReturnValue,
        Some("if a { Err(NameError::Empty) } else { Err(NameError::TooLong) }"),
        "if a { Ok(1) } else { Err(NameError::TooLong) }",
    );
    assert_eq!(run(FlowSinkKind::ErrorVariant, &two_returns), unchanged);
    // A new guarded branch next to an unrelated removed `Err` line.
    let new_branch = changed(
        ProbeFamily::ErrorPath,
        Some("return Err(NameError::Empty);"),
        "if y { return Err(NameError::TooLong); }",
    );
    assert_eq!(run(FlowSinkKind::ErrorVariant, &new_branch), unchanged);
    // Match-arm probes are out of scope: the arm's pattern is part of
    // what changed.
    let arm = changed(
        ProbeFamily::MatchArm,
        Some("Kind::A => Err(NameError::Empty),"),
        "Kind::A => Err(NameError::TooLong),",
    );
    assert_eq!(run(FlowSinkKind::ErrorVariant, &arm), unchanged);
    // The explicit-Err comparison does not infer a swap from propagation.
    let ok_or = changed(
        ProbeFamily::ErrorPath,
        Some("let name = input.ok_or(NameError::Empty)?;"),
        "let name = input.ok_or(NameError::TooLong)?;",
    );
    assert_eq!(run(FlowSinkKind::ErrorVariant, &ok_or), unchanged);
    // Unknown base text fails closed.
    let no_base = changed(
        ProbeFamily::ErrorPath,
        None,
        "return Err(NameError::TooLong);",
    );
    assert_eq!(run(FlowSinkKind::ErrorVariant, &no_base), unchanged);
    // Struct-field control: a strong pin of another field of the same
    // value reaches the change; it stays `missing_exact_assertion`.
    let field = changed(
        ProbeFamily::FieldConstruction,
        Some("limit: 10,"),
        "limit: 20,",
    );
    assert_eq!(run(FlowSinkKind::StructField, &field), unchanged);
}

/// #5564: Rust assigns `missing_input` / `missing_exact_assertion` to
/// every eligible row from one finding-wide fact, so it attaches that
/// same typed fact to each row it assigns, and only to those rows. The
/// miss itself is unchanged by the support (control 9).
#[test]
fn rust_attaches_the_universal_fact_only_to_rows_it_assigns_the_miss() {
    use crate::domain::{
        DiscriminatorShape, MissingDiscriminatorFact, RelatedTestMiss, RelatedTestMissSupport,
    };
    let fact = |value: &str| MissingDiscriminatorFact {
        value: value.to_string(),
        reason: "no related test passes the boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    };
    let rows = || {
        vec![
            matched_row("strong_a", OracleStrength::Strong),
            matched_row("weak_b", OracleStrength::Weak),
            matched_row("strong_c", OracleStrength::Medium),
        ]
    };
    let run = |family: &ProbeFamily, facts: Vec<MissingDiscriminatorFact>| {
        let mut rows = rows();
        let activation = ActivationEvidence {
            missing_discriminators: facts,
            ..ActivationEvidence::default()
        };
        annotate_related_test_misses(
            &mut rows,
            &crate::domain::ExposureClass::WeaklyExposed,
            true,
            family,
            &activation,
            Unconfirmed::Confirmed,
            &Default::default(),
        );
        rows
    };
    let support = |value: &str| {
        Some(RelatedTestMissSupport {
            value: value.to_string(),
            flow_sink: None,
        })
    };

    let boundary = run(&ProbeFamily::Predicate, vec![fact("len == 0")]);
    assert_eq!(
        boundary.iter().map(|row| row.miss).collect::<Vec<_>>(),
        vec![
            Some(RelatedTestMiss::MissingInput),
            Some(RelatedTestMiss::WeakAssertion),
            Some(RelatedTestMiss::MissingInput),
        ]
    );
    assert_eq!(
        boundary
            .iter()
            .map(|row| row.miss_support.clone())
            .collect::<Vec<_>>(),
        vec![support("len == 0"), None, support("len == 0")]
    );

    let exact = run(&ProbeFamily::ErrorPath, vec![fact("CalcError::TooLarge")]);
    assert_eq!(exact[0].miss, Some(RelatedTestMiss::MissingExactAssertion));
    assert_eq!(exact[0].miss_support, support("CalcError::TooLarge"));
    // The weak row keeps its own reason and no support.
    assert_eq!(exact[1].miss_support, None);

    // No fact: the verdict-side miss assignment is the same shape as
    // before, with no support to carry.
    let none = run(&ProbeFamily::Predicate, Vec::new());
    assert!(none.iter().all(|row| row.miss_support.is_none()));
    assert_eq!(none[0].miss, None);
}

#[test]
fn unverified_observation_marks_every_matched_row_unconfirmed() {
    let mut rows = vec![
        matched_row("strong_exact", OracleStrength::Strong),
        matched_row("medium_mock", OracleStrength::Medium),
    ];
    annotate_related_test_misses(
        &mut rows,
        &crate::domain::ExposureClass::WeaklyExposed,
        true,
        &ProbeFamily::CallDeletion,
        &ActivationEvidence::default(),
        Unconfirmed::AllRows,
        &Default::default(),
    );
    assert!(
        rows.iter().all(|row| {
            row.miss == Some(crate::domain::RelatedTestMiss::ObservationUnconfirmed)
        })
    );
}

fn probe(family: ProbeFamily, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:test".to_string()),
        location: SourceLocation::new("src/lib.rs", 12, 2),
        owner: Some(SymbolId("owner:calculate".to_string())),
        family,
        delta: DeltaKind::Value,
        before: Some(expression.to_string()),
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn sink(kind: FlowSinkKind, text: &str) -> FlowSinkFact {
    FlowSinkFact {
        kind,
        text: text.to_string(),
        line: 12,
        owner: Some(SymbolId("owner:calculate".to_string())),
    }
}

fn related(name: &str, oracle: &str, strength: OracleStrength) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/errors.rs"),
        line: 4,
        oracle: Some(oracle.to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: strength,
        relation_reason: Some(RelationReason::DirectOwnerCall),
        relation_confidence: Some(crate::domain::RelationConfidence::High),
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

fn evidence(sinks: Vec<FlowSinkFact>, related_tests: Vec<RelatedTest>) -> ClassifiedProbeEvidence {
    let yes = StageEvidence::new(StageState::Yes, Confidence::Medium, "stage");
    ClassifiedProbeEvidence {
        ripr: RiprEvidence {
            reach: yes.clone(),
            infect: yes.clone(),
            propagate: StageEvidence::new(StageState::Weak, Confidence::Low, "propagation weak"),
            reveal: RevealEvidence {
                observe: yes.clone(),
                discriminate: yes.clone(),
            },
        },
        evidence: Vec::new(),
        flow_sinks: sinks,
        propagation_witness: None,
        activation: ActivationEvidence::default(),
        related_tests_matched_total: related_tests.len(),
        complete_proximity_oracles_only: false,
        direct_rows: Vec::new(),
        related_tests,
        reach: yes.clone(),
        infect: yes.clone(),
        propagate: StageEvidence::new(StageState::Weak, Confidence::Low, "propagation weak"),
        literal_fixture_receiver_pinned: false,
        owner_pin_credited: false,
        observe: yes.clone(),
        discriminate: yes,
        reach_ruled_out: true,
        proximity_reach_of_named_owner: false,
        assigned_field_weakly_read: false,
        assertion_refusal: None,
        refusals_are_analyzer_limits: false,
        mixed_refusal_is_analyzer_limit: false,
        implicit_dispatch_tests: Default::default(),
        debug_assert_eq_pins: Vec::new(),
        related_call_budget_saturated: false,
        observer_dispatch_refusals: Vec::new(),
    }
}

fn test_summary(name: &str, body: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/errors.rs"),
        start_line: 1,
        end_line: 6,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

fn alignment(
    family: ProbeFamily,
    expression: &str,
    sinks: Vec<FlowSinkFact>,
    related_tests: Vec<RelatedTest>,
    summaries: &[TestSummary],
) -> bool {
    let paired = summaries
        .iter()
        .map(|summary| (summary, RelationReason::DirectOwnerCall))
        .collect::<Vec<_>>();
    exact_oracle_aligns_with_sink(
        &probe(family, expression),
        Some("calculate"),
        false,
        &paired,
        &evidence(sinks, related_tests),
    )
}

#[test]
fn family_selects_corresponding_sink_and_rejects_siblings() {
    assert!(sink_kind_corresponds(
        &ProbeFamily::ReturnValue,
        &FlowSinkKind::ReturnValue
    ));
    // WCtF: a return-value companion probe on an `Err(...)` change observes
    // the error-variant sink.
    assert!(sink_kind_corresponds(
        &ProbeFamily::ReturnValue,
        &FlowSinkKind::ErrorVariant
    ));
    assert!(sink_kind_corresponds(
        &ProbeFamily::ErrorPath,
        &FlowSinkKind::ErrorVariant
    ));
    assert!(sink_kind_corresponds(
        &ProbeFamily::FieldConstruction,
        &FlowSinkKind::StructField
    ));
    assert!(!sink_kind_corresponds(
        &ProbeFamily::FieldConstruction,
        &FlowSinkKind::ReturnValue
    ));
    assert!(!sink_kind_corresponds(
        &ProbeFamily::ReturnValue,
        &FlowSinkKind::StructField
    ));
}

#[test]
fn error_variant_sink_accepts_return_value_probe_with_pinned_variant() {
    // WCtF: the companion return-value probe of an `Err(...)` change must
    // credit an exact-variant oracle instead of demanding a "broader"
    // assertion.
    assert!(alignment(
        ProbeFamily::ReturnValue,
        "return Err(ParseError::TooLong(name.len()))",
        vec![sink(
            FlowSinkKind::ErrorVariant,
            "Result::Err(ParseError::TooLong)"
        )],
        vec![related(
            "too_long_rejected",
            "assert_eq!(err, ParseError::TooLong(12));",
            OracleStrength::Strong,
        )],
        &[test_summary(
            "too_long_rejected",
            "let err = validate(\"aaaaaaaaaaaa\").unwrap_err();"
        )],
    ));
}

/// #9175: a demoted (name-only) row retained for display cannot align an
/// exact oracle while another related test reaches the owner, exactly
/// the rule the reveal pass applies to oracle credit.
#[test]
fn name_only_relation_cannot_align_an_exact_oracle_beside_a_reaching_test() {
    let probe = probe(ProbeFamily::ReturnValue, "amount");
    let evidence = evidence(
        vec![sink(FlowSinkKind::ReturnValue, "amount")],
        vec![related(
            "amount_pinned",
            "assert_eq!(amount, 3)",
            OracleStrength::Strong,
        )],
    );
    let pinned = test_summary("amount_pinned", "let amount = calculate(5);");
    let reaching = test_summary("reaches_owner", "calculate(1);");
    let aligns = |reason: RelationReason, with_reaching: bool| {
        let mut paired = vec![(&pinned, reason)];
        if with_reaching {
            paired.push((&reaching, RelationReason::DirectOwnerCall));
        }
        exact_oracle_aligns_with_sink(&probe, Some("calculate"), false, &paired, &evidence)
    };
    assert!(aligns(RelationReason::DirectOwnerCall, true), "setup");
    assert!(
        !aligns(RelationReason::WeakTokenSubstring, true),
        "a demoted row beside a reaching test must not align"
    );
    assert!(
        !aligns(RelationReason::WeakTokenSubstring, false),
        "a name-token row never aligns, even alone (#9169)"
    );
    assert!(
        !aligns(RelationReason::OwnerNamedTest, true),
        "an owner-named row beside a reaching test must not align"
    );
    assert!(
        aligns(RelationReason::OwnerNamedTest, false),
        "with no reaching test the owner-named credit rule is unchanged"
    );
}

#[test]
fn direct_value_and_field_alignment_rejects_embedded_tokens() {
    // An owner-bound assertion aligns the direct value sink.
    assert!(alignment(
        ProbeFamily::ReturnValue,
        "amount",
        vec![sink(FlowSinkKind::ReturnValue, "amount")],
        vec![related(
            "amount_pinned",
            "assert_eq!(amount, 3)",
            OracleStrength::Strong,
        )],
        &[test_summary("amount_pinned", "let amount = calculate(5);")],
    ));
    // An owner-bound field assertion aligns the field sink.
    assert!(alignment(
        ProbeFamily::FieldConstruction,
        "status: amount,",
        vec![sink(FlowSinkKind::StructField, "status: amount")],
        vec![related(
            "status_pinned",
            "assert_eq!(cfg.status, amount)",
            OracleStrength::Strong,
        )],
        &[test_summary("status_pinned", "let cfg = calculate(5);")],
    ));
    // Near-name tokens never align.
    assert!(!alignment(
        ProbeFamily::ReturnValue,
        "amount",
        vec![sink(FlowSinkKind::ReturnValue, "amount")],
        vec![related(
            "amount_total",
            "assert_eq!(amount_total, 3)",
            OracleStrength::Strong,
        )],
        &[test_summary("amount_total", "let amount = calculate(5);")],
    ));
    assert!(!alignment(
        ProbeFamily::FieldConstruction,
        "status: amount,",
        vec![sink(FlowSinkKind::StructField, "status: amount")],
        vec![related(
            "status_code",
            "assert_eq!(cfg.status_code, amount)",
            OracleStrength::Strong,
        )],
        &[test_summary("status_code", "let cfg = calculate(5);")],
    ));
}

#[test]
fn token_only_alignment_without_sink_identity_fails_closed() {
    // WCtH: `other` is a different value than the wrapped `Ok(amount)`
    // sink; the test body binds `other` from an unrelated source, so the
    // token overlap must not suppress repair guidance.
    assert!(!alignment(
        ProbeFamily::ReturnValue,
        "amount",
        vec![sink(FlowSinkKind::ReturnValue, "Ok(amount)")],
        vec![related(
            "wrapped_compare",
            "assert_eq!(other, Ok(amount))",
            OracleStrength::Strong,
        )],
        &[test_summary(
            "wrapped_compare",
            "let other = other_producer(); assert_eq!(other, Ok(amount));"
        )],
    ));
    // XQFW: `other.status` is not the constructed sink `status: amount`
    // unless `other` is bound from the changed owner.
    assert!(!alignment(
        ProbeFamily::FieldConstruction,
        "status: amount,",
        vec![sink(FlowSinkKind::StructField, "status: amount")],
        vec![related(
            "field_compare",
            "assert_eq!(other.status, amount)",
            OracleStrength::Strong,
        )],
        &[test_summary(
            "field_compare",
            "let other = unrelated_builder();"
        )],
    ));
}

#[test]
fn owner_bound_assertions_credit_sink_identity() {
    // The test body binds the asserted receiver from the owner call.
    assert!(alignment(
        ProbeFamily::ReturnValue,
        "amount",
        vec![sink(FlowSinkKind::ReturnValue, "Ok(amount)")],
        vec![related(
            "wrapped_compare",
            "assert_eq!(other, Ok(amount))",
            OracleStrength::Strong,
        )],
        &[test_summary(
            "wrapped_compare",
            "let other = calculate(5); assert_eq!(other, Ok(amount));"
        )],
    ));
    // The assertion itself calls the owner.
    assert!(alignment(
        ProbeFamily::ReturnValue,
        "amount",
        vec![sink(FlowSinkKind::ReturnValue, "Ok(amount)")],
        vec![related(
            "inline_call",
            "assert_eq!(calculate(5), Ok(amount))",
            OracleStrength::Strong,
        )],
        &[test_summary("inline_call", "let seed = 5;")],
    ));
}

#[test]
fn mixed_strength_oracles_require_one_aligned_exact_assertion() {
    // XNFm: a strong-but-unaligned assertion in one test must not be
    // combined with a weak assertion that happens to contain every sink
    // token in another; the repair guidance stays.
    let shared_sinks = vec![sink(FlowSinkKind::ReturnValue, "Ok(amount)")];
    let summaries = [test_summary("weak_token_match", "let seed = calculate(5);")];
    let mixed = vec![
        related(
            "strong_unaligned",
            "assert_eq!(score, 42);",
            OracleStrength::Strong,
        ),
        related(
            "weak_token_match",
            "assert_eq!(result, Ok(amount));",
            OracleStrength::Weak,
        ),
    ];
    assert!(!alignment(
        ProbeFamily::ReturnValue,
        "amount",
        shared_sinks.clone(),
        mixed,
        &summaries,
    ));
    // The same weak token-matcher plus an aligned strong assertion keeps
    // the suppression: one assertion carries both strength and alignment.
    let aligned_strong = vec![
        related(
            "weak_token_match",
            "assert_eq!(result, Ok(amount));",
            OracleStrength::Weak,
        ),
        related(
            "aligned_strong",
            "assert_eq!(other, Ok(amount))",
            OracleStrength::Strong,
        ),
    ];
    let bound_summaries = [
        test_summary("weak_token_match", "let seed = calculate(5);"),
        test_summary("aligned_strong", "let other = calculate(5);"),
    ];
    assert!(alignment(
        ProbeFamily::ReturnValue,
        "amount",
        shared_sinks,
        aligned_strong,
        &bound_summaries,
    ));
}

#[test]
fn alignment_fails_closed_without_test_body_or_owner() {
    // No matching test summary (body unavailable) → fail closed.
    assert!(!alignment(
        ProbeFamily::ReturnValue,
        "amount",
        vec![sink(FlowSinkKind::ReturnValue, "amount")],
        vec![related(
            "amount_pinned",
            "assert_eq!(amount, 3)",
            OracleStrength::Strong,
        )],
        &[test_summary("another_test", "let amount = calculate(5);")],
    ));
    // Token rule without an owner name cannot bind identity.
    assert!(!oracle_text_aligns_with_sink(
        "amount",
        &FlowSinkKind::ReturnValue,
        "amount",
        "assert_eq!(amount, 3)",
        None,
        "let amount = calculate(5);",
        false
    ));
}

#[test]
fn owner_binding_scan_handles_mut_and_fails_closed_on_patterns() {
    assert_eq!(
        bound_identifiers_from_owner_calls(
            "let mut result = calculate(5); let other = helper();",
            "calculate",
            false
        ),
        vec!["result".to_string()]
    );
    // `let Some(x) = calculate()` is a pattern: the bound name is not
    // textually derivable, so nothing is credited.
    assert!(
        bound_identifiers_from_owner_calls("let Some(x) = calculate();", "calculate", false)
            .is_empty()
    );
    // A longer identifier ending in the owner name is not an owner call.
    assert!(!oracle_binds_sink_identity(
        "assert_eq!(other, Ok(amount))",
        "let other = recalculate(5);",
        Some("calculate"),
        false
    ));
}

// #1726 review T2: the guard limitation needs a strong assertion
// observing an owner-bound result, not just any strong assertion
// in an owner-calling test.
#[test]
fn owner_result_observation_requires_bound_strong_assertion() {
    use crate::analysis::rust_index::OracleFact;

    fn summary(body: &str, assertions: Vec<OracleFact>) -> TestSummary {
        let mut test = test_summary("case", body);
        test.assertions = assertions;
        test
    }

    fn strong(text: &str) -> OracleFact {
        OracleFact {
            kind: OracleKind::ExactValue,
            strength: OracleStrength::Strong,
            line: 2,
            text: text.to_string(),
            observed_tokens: Vec::new(),
            ok_value_observed: None,
        }
    }

    fn paired(test: &TestSummary) -> Vec<(&TestSummary, RelationReason)> {
        vec![(test, RelationReason::DirectOwnerCall)]
    }

    // A strong assertion on the owner-bound result observes it.
    let bound = summary(
        "let err = calculate(true).expect_err(\"x\");",
        vec![strong("assert_eq!(err, cancelled_error());")],
    );
    assert!(strong_assertion_observes_owner_result(
        &paired(&bound),
        Some("calculate"),
        false
    ));
    // A strong assertion on an unrelated value does not, even
    // when the test calls the owner.
    let unbound = summary(
        "calculate(true);\nassert_eq!(other, 42);",
        vec![strong("assert_eq!(other, 42);")],
    );
    assert!(!strong_assertion_observes_owner_result(
        &paired(&unbound),
        Some("calculate"),
        false
    ));
    // A weak assertion on the bound result does not qualify.
    let mut weak_assertion = strong("assert_eq!(err, cancelled_error());");
    weak_assertion.strength = OracleStrength::Weak;
    let weak = summary(
        "let err = calculate(true).expect_err(\"x\");",
        vec![weak_assertion],
    );
    assert!(!strong_assertion_observes_owner_result(
        &paired(&weak),
        Some("calculate"),
        false
    ));
    // No owner means no binding to observe through.
    assert!(!strong_assertion_observes_owner_result(
        &paired(&bound),
        None,
        false
    ));
}

#[test]
fn owner_binding_scan_never_treats_a_wildcard_as_a_bound_name() {
    for body in ["let _ = tax(100);", "let _: i64 = tax(100);"] {
        assert!(bound_identifiers_from_owner_calls(body, "tax", false).is_empty());
        assert!(!oracle_binds_sink_identity(
            "assert!(matches!(Some(100), Some(_)))",
            body,
            Some("tax"),
            false
        ));
    }
    // Leading underscores are legal bindings, not wildcard patterns.
    for name in ["_amount", "__"] {
        let body = format!("let {name} = tax(100);");
        assert_eq!(
            bound_identifiers_from_owner_calls(&body, "tax", false),
            vec![name.to_string()]
        );
        assert!(oracle_binds_sink_identity(
            &format!("assert_eq!({name}, 8)"),
            &body,
            Some("tax"),
            false
        ));
    }
    // Discarding a separate call must not invalidate a real binding.
    assert_eq!(
        bound_identifiers_from_owner_calls(
            "let amount = tax(100); let _ = tax(200);",
            "tax",
            false
        ),
        vec!["amount".to_string()]
    );
    assert!(oracle_binds_sink_identity(
        "assert_eq!(tax(100), 8)",
        "let _ = tax(200);",
        Some("tax"),
        false
    ));
    // An outer-scope type alias can share the local's name. Its use in a
    // wildcard annotation must not create a false shadowing event.
    for discarded in [
        "let _: amount = tax(200);",
        "let _: amount = 0;",
        "let _: Option<amount> = Some(tax(200));",
        "let _: [amount; 2] = [tax(200), tax(300)];",
        "let _: Result<(), &mut amount> = Ok(());",
        "let _: Option<Box<dyn Iterator<Item = &mut amount>>> = None;",
        "let _: Result<fn() -> (), &mut amount> = Ok(|| ());",
        "let _: Result<[(); { 1 > 0 } as usize], &mut amount> = Ok([(); 1]);",
    ] {
        let body = format!("let amount = tax(100); {discarded}");
        assert_eq!(
            bound_identifiers_from_owner_calls(&body, "tax", false),
            vec!["amount".to_string()],
            "{discarded}"
        );
        assert!(oracle_binds_sink_identity(
            "assert_eq!(amount, 8)",
            &body,
            Some("tax"),
            false
        ));
    }
    // A real binding or an initializer-side write still changes the value.
    for body in [
        "let amount = tax(100); let amount: amount = 0;",
        "let mut amount = tax(100); let _: amount = { amount = 0; tax(200) };",
        "let mut amount = tax(100); let _: Option<Box<dyn Iterator<Item = &mut amount>>> = { amount = 0; None };",
    ] {
        assert!(bound_identifiers_from_owner_calls(body, "tax", false).is_empty());
    }
}

#[test]
fn owner_binding_scan_drops_a_name_rewritten_through_an_index() {
    // #17998: an index write rewrites the owner-bound value. Plain `=` is also
    // covered by the destructuring-assignment guard; the compound and
    // computed-index forms reach only the `name[..] <op>=` rule.
    let bound = |body: &str| bound_identifiers_from_owner_calls(body, "tax", false);
    assert_eq!(
        bound("let mut amount = tax(100); assert_eq!(amount[0], 90);"),
        vec!["amount".to_string()]
    );
    for body in [
        "let mut amount = tax(100); amount[0] += 1; assert_eq!(amount[0], 90);",
        "let mut amount = tax(100); amount[0] = 5; assert_eq!(amount[0], 5);",
        "let mut amount = tax(100); amount[1 - 1] = 5; assert_eq!(amount[0], 5);",
        "let mut amount = tax(100); amount[0] <<= 1; assert_eq!(amount[0], 90);",
    ] {
        assert!(bound(body).is_empty(), "{body}");
    }
}

#[test]
fn owner_binding_scan_drops_a_name_the_body_rebinds() {
    // #6973: the covered rebinding forms fail closed; controls keep the
    // owner binding when no covered form rebinds it.
    let bound = |body: &str| bound_identifiers_from_owner_calls(body, "tax", false);
    assert_eq!(
        bound("let amount = tax(100); assert_eq!(amount, 90);"),
        vec!["amount".to_string()]
    );
    for (label, body) in [
        (
            "shadowing let",
            "let amount = tax(100); let amount = 0; assert_eq!(amount, 0);",
        ),
        (
            "shadowing destructure",
            "let amount = tax(100); let (amount, _) = pair(); assert_eq!(amount, 0);",
        ),
        (
            "shadowing pattern",
            "let amount = tax(100); let Some(amount) = lookup() else { return }; assert_eq!(amount, 0);",
        ),
        (
            "reassignment",
            "let mut amount = tax(100); amount = 0; assert_eq!(amount, 0);",
        ),
        (
            "compound assignment",
            "let mut amount = tax(100); amount *= 0; assert_eq!(amount, 0);",
        ),
        (
            "shifted assignment",
            "let mut amount = tax(100); amount <<= 1; assert_eq!(amount, 0);",
        ),
        (
            "for variable",
            "let amount = tax(100); for amount in 0..3 { assert_eq!(amount, 0); }",
        ),
        (
            "reference type ascription",
            "let amount = tax(100); let &amount: &u32 = &0; assert_eq!(amount, 0);",
        ),
        (
            "type annotation containing semicolon",
            "let amount = tax(100); let amount: [u8; 3] = [0; 3]; assert_eq!(amount, 0);",
        ),
        (
            "lowercase path pattern",
            "let amount = tax(100); let wrap::W(amount) = w; assert_eq!(amount, 0);",
        ),
        (
            "block-tail reassignment",
            "let mut amount = tax(100); if flag { amount = 0 } record(tax(2)); assert_eq!(amount, 0);",
        ),
        (
            "match-arm reassignment",
            "let mut amount = tax(100); match x { A => amount = 0, B => {} } record(tax(2)); assert_eq!(amount, 0);",
        ),
        (
            "tuple field write",
            "let mut amount = tax(100); amount.0 = 5; assert_eq!(amount.0, 5);",
        ),
        (
            "mutable borrow",
            "let mut amount = tax(100); reset(&mut amount); assert_eq!(amount, 0);",
        ),
        (
            "compound field write",
            "let mut amount = tax(100); amount.0 += 1; assert_eq!(amount.0, 5);",
        ),
        (
            "nested field write",
            "let mut amount = tax(100); amount.a.b = 1; assert_eq!(amount.a.b, 1);",
        ),
        (
            "block with a leading discarded owner call",
            "let mut amount = tax(1); amount = { tax(2); 0 }; assert_eq!(amount, 0);",
        ),
        (
            "let block with a leading discarded owner call",
            "let amount = { tax(1); 0 }; assert_eq!(amount, 0);",
        ),
        (
            "block initializer discarding the owner call",
            "let mut amount = tax(1); amount = { let x = 0; tax(2); 0 }; assert_eq!(amount, 0);",
        ),
        (
            // #17998: a block initializer is no longer read as the owner's
            // result, even when its tail is the owner call; the missed credit
            // is deliberate (see `value_from_owner`).
            "block tail is the owner call",
            "let amount = { tax(100) }; assert_eq!(amount, 90);",
        ),
    ] {
        assert!(bound(body).is_empty(), "{label}: {body}");
    }
    // Rebinding from the owner again, comparisons and other names keep it.
    assert_eq!(
        bound("let mut amount = tax(1); amount = tax(2); assert_eq!(amount, 3);"),
        vec!["amount".to_string()]
    );
    assert_eq!(
        bound("let amount = tax(1); assert!(amount == 1); let other = 0;"),
        vec!["amount".to_string()]
    );
    assert_eq!(
        bound("let amount = tax(1); assert!(amount <= 1 && amount >= 0 && amount != 2);"),
        vec!["amount".to_string()]
    );
    // Only a real rebinding of the local counts: a field write, a quoted
    // or commented loop, a struct-pattern field label and a comparison
    // leave the owner binding in place.
    for (label, body) in [
        (
            "field write",
            "let amount = tax(100); other.amount = 0; assert_eq!(amount, 90);",
        ),
        (
            "nested field of another receiver",
            "let amount = tax(100); other.amount.value = 0; assert_eq!(amount, 90);",
        ),
        (
            "field comparison and method call on the local",
            "let amount = tax(100); assert!(amount.value <= 3 && amount.value == 1 && amount.len() > 0);",
        ),
        (
            "compound write on another receiver",
            "let amount = tax(100); other.amount += 1; assert_eq!(amount, 90);",
        ),
        (
            "quoted loop",
            "let amount = tax(100); let note = \"for amount in examples\"; assert_eq!(amount, 90);",
        ),
        (
            "commented loop",
            "let amount = tax(100); // for amount in examples\n assert_eq!(amount, 90);",
        ),
        (
            "struct field label",
            "let amount = tax(100); let Record { amount: other } = record; assert_eq!(amount, 90);",
        ),
    ] {
        assert_eq!(bound(body), vec!["amount".to_string()], "{label}: {body}");
    }
    // A label never hides a real binding of the same word, or of a word
    // that merely contains the label.
    for (label, body) in [
        (
            "label and binding share a name",
            "let amount = tax(100); let Record { amount: amount } = r; assert_eq!(amount, 0);",
        ),
        (
            "later binding of the label name",
            "let amount = tax(100); let Rec { amount: x, y: amount } = r; assert_eq!(amount, 0);",
        ),
        (
            "shorthand after a longer label",
            "let amount = tax(100); let Record { total_amount: x, amount } = r; assert_eq!(amount, 0);",
        ),
    ] {
        assert!(bound(body).is_empty(), "{label}: {body}");
    }
    // The shadowed test is not credited as observing the owner.
    assert!(!oracle_binds_sink_identity(
        "assert_eq!(amount, 0)",
        "let amount = tax(100); let amount = 0;",
        Some("tax"),
        false
    ));
    assert!(oracle_binds_sink_identity(
        "assert_eq!(amount, 90)",
        "let amount = tax(100);",
        Some("tax"),
        false
    ));
}

#[test]
fn owner_binding_scan_distinguishes_for_loop_field_labels_from_bindings() {
    let bound = |body: &str| bound_identifiers_from_owner_calls(body, "tax", false);
    assert!(
        bound("let amount = tax(100); for Record { amount: amount } in records { assert_eq!(amount, 0); }")
            .is_empty(),
        "a same-named field binding in a for-loop pattern rebinds the owner result"
    );
    assert_eq!(
        bound(
            "let amount = tax(100); for Record { amount: other } in records { assert_eq!(amount, 90); }"
        ),
        vec!["amount".to_string()],
        "a struct field label in a for-loop pattern does not rebind the owner result"
    );
}

#[test]
fn error_alignment_rejects_near_name_variant_tokens() {
    assert!(oracle_text_aligns_with_sink(
        "return Err(CalcError::TooLarge);",
        &FlowSinkKind::ErrorVariant,
        "Result::Err(CalcError::TooLarge)",
        "assert_eq!(err, CalcError::TooLarge)",
        Some("calculate"),
        "let err = calculate(5).unwrap_err();",
        false
    ));
    assert!(!oracle_text_aligns_with_sink(
        "return Err(CalcError::TooLarge);",
        &FlowSinkKind::ErrorVariant,
        "Result::Err(CalcError::TooLarge)",
        "assert_eq!(err, CalcError::TooLarger)",
        Some("calculate"),
        "let err = calculate(5).unwrap_err();",
        false
    ));
    // A sibling variant of the same enum does not align an error sink.
    assert!(!oracle_text_aligns_with_sink(
        "return Err(CalcError::TooLarge);",
        &FlowSinkKind::ErrorVariant,
        "Result::Err(CalcError::TooLarge)",
        "assert_eq!(err, CalcError::Negative)",
        Some("calculate"),
        "let err = calculate(5).unwrap_err();",
        false
    ));
}

#[test]
fn refused_assertion_next_step_offers_a_static_limit_only_for_a_limit_refusal() {
    use super::{AssertionRefusalNote, refused_assertion_next_step};
    let note = |calls_owner, is_analyzer_limit| AssertionRefusalNote {
        macro_name: "assert_eq".to_string(),
        location: "`assert_eq!` in t at tests/t.rs:3".to_string(),
        reason: "reason".to_string(),
        calls_owner,
        is_analyzer_limit,
        is_always_failing: false,
    };
    let limit = refused_assertion_next_step(
        Some(&note(true, true)),
        "assert_eq",
        "changed returned value",
    );
    assert!(
        limit.contains("this is a static limit, not a missing test"),
        "{limit}"
    );

    // #6903: an `#[ignore]`d, cfg-off, conditional or rebound assertion.
    let not_limit = refused_assertion_next_step(
        Some(&note(true, false)),
        "assert_eq",
        "changed returned value",
    );
    assert!(
        not_limit.contains("this is not a static limit"),
        "{not_limit}"
    );
    assert!(
        !not_limit.contains("static limit, not a missing test"),
        "{not_limit}"
    );
    let mut unidentified = note(true, false);
    unidentified.macro_name.clear();
    unidentified.location = "assertion in t at tests/t.rs:3".to_string();
    let generic = refused_assertion_next_step(Some(&unidentified), "assert_eq", "changed effect");
    assert!(
        generic.contains("as the intended standard assertion macro"),
        "{generic}"
    );
    assert!(!generic.contains("`!`"), "{generic}");

    for unrelated in [Some(note(false, true)), Some(note(false, false)), None] {
        assert!(
            refused_assertion_next_step(unrelated.as_ref(), "assert_eq", "changed returned value")
                .starts_with("Establish that the test is collected")
        );
    }
}

#[test]
fn refused_assertion_next_step_names_an_always_failing_statement_as_a_test_defect() {
    use super::{AssertionRefusalNote, refused_assertion_next_step};
    let note = AssertionRefusalNote {
        macro_name: "assert_eq".to_string(),
        location: "`assert_eq!` in t at tests/t.rs:3".to_string(),
        reason: "reason".to_string(),
        calls_owner: true,
        is_analyzer_limit: false,
        is_always_failing: true,
    };
    let step = refused_assertion_next_step(Some(&note), "assert_eq", "changed returned value");
    assert!(step.contains("Remove or fix the statement that fails on every run"));
    assert!(!step.contains("make the check run on every default test run"));
}

/// `|amount|` opens a closure parameter list only after an opener; `a | amount
/// | b` is a bitwise or and rebinds nothing (#17998).
#[test]
fn closure_parameter_at_rejects_bitwise_or_operands() {
    let locate = |text: &str| {
        text.find("amount")
            .is_some_and(|at| closure_parameter_at(text, at, at + "amount".len()))
    };
    assert!(locate("|amount| amount + 1"));
    assert!(locate("let f = |amount: i32| amount;"));
    assert!(locate("run(1, move |amount| amount)"));
    assert!(!locate("a | amount | b"));
    assert!(!locate("let x = a | amount | b;"));
    assert!(!locate("a || amount || b"));
}

#[test]
fn name_in_an_earlier_arm_body_is_not_a_match_arm_pattern() {
    let body_text = "match x {\n Some(_) => assert_eq!(amount, 90),\n None => {}\n}";
    let at = body_text.find("amount").unwrap_or(0);
    assert!(occurrence_in_arm_body(body_text, at));

    let block = "match x {\n Some(_) => {\n assert_eq!(amount, 90);\n }\n None => {}\n}";
    assert!(occurrence_in_arm_body(
        block,
        block.find("amount").unwrap_or(0)
    ));

    // Arm heads, including a name in a tuple after a comma, are not bodies.
    for head in [
        "match x {\n A => 1,\n Some(amount) => 2,\n}",
        "match x {\n A => 1,\n (Some(amount), other) => 2,\n}",
        "match x {\n A => 1,\n (other, Some(amount)) => 2,\n}",
        "match x {\n A => {}\n Some(amount) if amount > 1 => 2,\n}",
        "match x {\n Some(amount) => 2,\n}",
        // First arm head of a nested match inside an outer arm body.
        "match a { X => match b { Some(amount) => 1, _ => {} }, _ => {} }",
        "match a { X => {} Y => match b { (amount, y) => 1, _ => {} }, _ => {} }",
        "match a { X => f(|v| match v { Some(amount) => 1, _ => 2 }), _ => {} }",
        // A comment `=>` or a string bracket must not fake an arm boundary.
        "match x {\n A => 1, // x => y\n Some(amount) => 2,\n}",
        "match x {\n A => f(\"(\"),\n Some(amount) => 2,\n}",
    ] {
        let at = head.find("amount").unwrap_or(0);
        assert!(!occurrence_in_arm_body(head, at), "{head}");
    }
}
