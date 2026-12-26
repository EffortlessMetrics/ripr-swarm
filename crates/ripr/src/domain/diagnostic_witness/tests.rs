#![cfg(not(ripr_lib_test_skip = "domain"))]
use super::*;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, DiscriminatorShape, FindingCanonicalGap,
    FlowSinkFact, FlowSinkKind, OracleKind, OracleStrength, Probe, ProbeFamily, ProbeId,
    RelatedTestMiss, RevealEvidence, RiprEvidence, SourceLocation, StageEvidence, StageState,
    SymbolId, ValueContext, ValueFact,
};
use std::path::PathBuf;

#[test]
fn witness_preserves_exact_facts_and_named_missing_assertion_limitations() -> Result<(), String> {
    let mut finding = sample_finding();
    finding.canonical_gap = Some(FindingCanonicalGap {
        id: "gap:rust:pricing:error_path:error_variant:amount".to_string(),
        language: "rust".to_string(),
        file: "src/pricing.rs".to_string(),
        owner: "pricing::discount".to_string(),
        behavior_kind: "error_path".to_string(),
        probe_kind: "error_path".to_string(),
        normalized_discriminator: "PricingError::Boundary".to_string(),
    });
    finding.probe.family = ProbeFamily::ErrorPath;
    finding.probe.before = Some("Err(PricingError::Old)".to_string());
    finding.probe.after = Some("Err(PricingError::Boundary)".to_string());
    finding.probe.expected_sinks = vec!["error_variant".to_string()];
    finding.flow_sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::ErrorVariant,
        text: "PricingError::Boundary".to_string(),
        line: 88,
        owner: Some(SymbolId("pricing::discount".to_string())),
    }];
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "PricingError::Boundary".to_string(),
        reason: "the broad error oracle does not distinguish the variant".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    finding.activation.observed_values = vec![ValueFact {
        line: 12,
        text: "assert!(result.is_err())".to_string(),
        value: "result.is_err()".to_string(),
        context: ValueContext::AssertionArgument,
    }];
    finding.related_tests = vec![
        RelatedTest {
            name: "rejects_boundary".to_string(),
            file: PathBuf::from("tests/pricing.rs"),
            line: 10,
            oracle: Some("assert!(result.is_err())".to_string()),
            oracle_kind: OracleKind::BroadError,
            oracle_strength: OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        },
        RelatedTest {
            name: "rejects_boundary_in_other_fixture".to_string(),
            file: PathBuf::from("tests/other_pricing.rs"),
            line: 22,
            oracle: Some("assert!(result.is_err())".to_string()),
            oracle_kind: OracleKind::BroadError,
            oracle_strength: OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        },
    ];

    let witness = DiagnosticWitness::from_finding(&finding)
        .ok_or_else(|| "expected weak finding witness".to_string())?;
    assert_eq!(witness.kind, "static_discriminator_gap");
    assert_eq!(witness.expected_sink.as_deref(), Some("error_variant"));
    assert_eq!(
        witness.missing_discriminators[0].value,
        "PricingError::Boundary"
    );
    // Equally ranked rows resolve to the earliest listed (#5354).
    assert_eq!(witness.fix_site.as_ref().map(|site| site.line), Some(10));
    assert!(
        witness
            .fix_site
            .as_ref()
            .is_some_and(|site| site.oracle_location.is_none())
    );
    assert!(
        witness
            .limitations
            .iter()
            .any(|item| item.kind == "oracle_source_location_unavailable")
    );
    assert!(witness.suggested_assertion.is_none());
    assert!(
        witness
            .limitations
            .iter()
            .any(|item| item.kind == "suggested_assertion_unavailable")
    );
    Ok(())
}

/// #14454: a strong row that cannot observe the change (an `Ok`-only pin
/// on a changed error variant) is never the fix site over a weaker row
/// that does; without that miss, oracle strength still leads.
#[test]
fn fix_site_skips_a_strong_row_that_cannot_observe_the_change() {
    let related = |name: &str, strength: OracleStrength, miss: RelatedTestMiss| RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/existing.rs"),
        line: 4,
        oracle: Some(format!("{name}_assertion")),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: strength,
        relation_reason: None,
        relation_confidence: None,
        miss: Some(miss),
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    };
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.related_tests = vec![
        related(
            "accepts_short_names",
            OracleStrength::Strong,
            RelatedTestMiss::AssertionNotObserving,
        ),
        related(
            "rejects_long_names",
            OracleStrength::Weak,
            RelatedTestMiss::WeakAssertion,
        ),
    ];
    let fix_test = |finding: &Finding| {
        DiagnosticWitness::from_finding(finding)
            .and_then(|witness| witness.fix_site)
            .map(|site| site.test_name)
    };
    assert_eq!(fix_test(&finding).as_deref(), Some("rejects_long_names"));
    // A strong row with no call path to the change ranks below the
    // Ok-only direct caller, never above it.
    let mut no_call = finding.clone();
    no_call.related_tests[1] = related(
        "checks_other",
        OracleStrength::Strong,
        RelatedTestMiss::NoCallPath,
    );
    assert_eq!(fix_test(&no_call).as_deref(), Some("accepts_short_names"));
    // Reach leads (#5335): a direct caller whose assertion pins only the
    // success arm still outranks an observing row that is linked only by
    // the owner's name, because that row may never run the change.
    let mut reach = finding.clone();
    reach.related_tests[0].relation_reason = Some(crate::domain::RelationReason::DirectOwnerCall);
    reach.related_tests[1].relation_reason = Some(crate::domain::RelationReason::OwnerNamedTest);
    assert_eq!(fix_test(&reach).as_deref(), Some("accepts_short_names"));
    finding.related_tests[0].miss = Some(RelatedTestMiss::MissingExactAssertion);
    assert_eq!(fix_test(&finding).as_deref(), Some("accepts_short_names"));
}

/// RC walk (py-pricing): `check` and the repair card named
/// `test_discount_far_above_threshold` while the context witness named the
/// first strong related test. The suggested repair test is the fix site
/// when it is one of the related tests; otherwise the ranking decides.
#[test]
fn fix_site_follows_the_suggested_repair_test() {
    let related = |name: &str, line: usize| RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/test_pricing.py"),
        line,
        oracle: Some(format!("assert {name}()")),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    };
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount == DISCOUNT_THRESHOLD".to_string(),
        reason: "no related input at the boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    finding.related_tests = vec![
        related("test_no_discount_below_threshold", 4),
        related("test_discount_far_above_threshold", 8),
    ];
    let fix_test = |finding: &Finding| {
        DiagnosticWitness::from_finding(finding)
            .and_then(|witness| witness.fix_site)
            .map(|site| site.test_name)
    };
    let ranked = fix_test(&finding);

    finding.evidence = vec!["suggested_test_name: test_discount_far_above_threshold".to_string()];
    assert_eq!(
        fix_test(&finding).as_deref(),
        Some("test_discount_far_above_threshold")
    );
    finding.evidence = vec!["suggested_test_name: test_no_discount_below_threshold".to_string()];
    assert_eq!(
        fix_test(&finding).as_deref(),
        Some("test_no_discount_below_threshold")
    );
    // A suggestion that names no related test falls back to the ranking.
    finding.evidence = vec!["suggested_test_name: test_new_boundary".to_string()];
    assert_eq!(fix_test(&finding), ranked);
}

fn rust_related(
    name: &str,
    line: usize,
    reason: crate::domain::RelationReason,
    oracle_strength: OracleStrength,
    miss: crate::domain::RelatedTestMiss,
) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        line,
        oracle: (oracle_strength != OracleStrength::None)
            .then(|| "assert!(discount(200, true) < 200)".to_string()),
        oracle_kind: OracleKind::Unknown,
        oracle_strength,
        relation_reason: Some(reason),
        relation_confidence: Some(reason.confidence()),
        miss: Some(miss),
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

/// #5354: a call-bearing test with no assertion beats a proximity-only
/// test whose oracle belongs to a different function.
#[test]
fn fix_site_prefers_a_call_bearing_test_over_a_proximity_only_oracle() -> Result<(), String> {
    use crate::domain::{RelatedTestMiss, RelationReason};
    let mut finding = sample_finding();
    finding.class = ExposureClass::ReachableUnrevealed;
    finding.related_tests = vec![
        rust_related(
            "member_gets_discount",
            17,
            RelationReason::SameTestFile,
            OracleStrength::Weak,
            RelatedTestMiss::NoCallPath,
        ),
        rust_related(
            "shipping_runs",
            19,
            RelationReason::DirectOwnerCall,
            OracleStrength::None,
            RelatedTestMiss::NoAssertion,
        ),
    ];
    let witness = DiagnosticWitness::from_finding(&finding)
        .ok_or("a reachable_unrevealed finding builds a witness")?;
    let fix_site = witness
        .fix_site
        .ok_or("a call-bearing test is the fix site")?;
    assert_eq!(fix_site.test_name, "shipping_runs");
    assert_eq!(fix_site.line, 19);
    assert_eq!(fix_site.current_oracle, None);
    Ok(())
}

/// #5354: a test that only carries the owner's name, with a strong
/// oracle on other code, ranks after a weaker test that calls the owner.
#[test]
fn fix_site_prefers_a_calling_test_over_a_stronger_name_only_test() -> Result<(), String> {
    use crate::domain::{RelatedTestMiss, RelationReason};
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.related_tests = vec![
        rust_related(
            "discount_named_elsewhere",
            9,
            RelationReason::OwnerNamedTest,
            OracleStrength::Strong,
            RelatedTestMiss::NoCallPath,
        ),
        rust_related(
            "checkout_applies_discount",
            21,
            RelationReason::DirectOwnerCall,
            OracleStrength::Weak,
            RelatedTestMiss::WeakAssertion,
        ),
    ];
    let witness = DiagnosticWitness::from_finding(&finding)
        .ok_or("a weakly_exposed finding builds a witness")?;
    let fix_site = witness.fix_site.ok_or("the calling test is the fix site")?;
    assert_eq!(fix_site.test_name, "checkout_applies_discount");
    assert_eq!(fix_site.line, 21);

    // With no calling test the name-matched one is still offered.
    finding.related_tests.truncate(1);
    let witness = DiagnosticWitness::from_finding(&finding)
        .ok_or("a weakly_exposed finding builds a witness")?;
    let fix_site = witness
        .fix_site
        .ok_or("a name-matched test remains a fallback fix site")?;
    assert_eq!(fix_site.test_name, "discount_named_elsewhere");
    Ok(())
}

/// #5354: a producer-named suggested test that is linked only by
/// proximity does not override the calling test.
#[test]
fn a_suggested_proximity_only_test_is_not_the_fix_site() -> Result<(), String> {
    use crate::domain::{RelatedTestMiss, RelationReason};
    let mut finding = sample_finding();
    finding.class = ExposureClass::ReachableUnrevealed;
    finding.evidence = vec!["suggested_test_name: member_gets_discount".to_string()];
    finding.related_tests = vec![
        rust_related(
            "member_gets_discount",
            17,
            RelationReason::SameTestFile,
            OracleStrength::Weak,
            RelatedTestMiss::NoCallPath,
        ),
        rust_related(
            "shipping_runs",
            19,
            RelationReason::DirectOwnerCall,
            OracleStrength::None,
            RelatedTestMiss::NoAssertion,
        ),
    ];
    let witness = DiagnosticWitness::from_finding(&finding)
        .ok_or("a reachable_unrevealed finding builds a witness")?;
    let fix_site = witness.fix_site.ok_or("the calling test is the fix site")?;
    assert_eq!(fix_site.test_name, "shipping_runs");
    Ok(())
}

/// #5354: with only proximity-linked tests there is no fix site, and the
/// witness says so instead of naming a nearby test.
#[test]
fn proximity_only_related_tests_never_become_the_fix_site() -> Result<(), String> {
    use crate::domain::{RelatedTestMiss, RelationReason};
    let mut finding = sample_finding();
    finding.class = ExposureClass::ReachableUnrevealed;
    finding.related_tests = vec![
        rust_related(
            "member_gets_discount",
            17,
            RelationReason::SameTestFile,
            OracleStrength::Strong,
            RelatedTestMiss::NoCallPath,
        ),
        rust_related(
            "token_neighbour",
            30,
            RelationReason::WeakTokenSubstring,
            OracleStrength::Strong,
            RelatedTestMiss::WeakAssertion,
        ),
    ];
    let witness = DiagnosticWitness::from_finding(&finding)
        .ok_or("a reachable_unrevealed finding builds a witness")?;
    assert_eq!(witness.fix_site, None);
    assert!(
        witness
            .limitations
            .iter()
            .any(|limitation| limitation.kind == "fix_site_unavailable"),
        "{:?}",
        witness.limitations
    );
    Ok(())
}

/// #5344 review: a test listed only because ripr examined it (none of its
/// assertions matched the change) is not a fix site, even when it is the
/// only related test or the suggested one.
#[test]
fn an_examined_miss_is_never_the_fix_site() -> Result<(), String> {
    let miss = RelatedTest {
        name: "check_runs".to_string(),
        file: PathBuf::from("tests/run.rs"),
        line: 4,
        oracle: Some("assert_eq!(names.len(), 2);".to_string()),
        oracle_kind: OracleKind::Unknown,
        oracle_strength: OracleStrength::None,
        relation_reason: None,
        relation_confidence: None,
        miss: Some(crate::domain::RelatedTestMiss::AssertionNotObserving),
        miss_support: None,
        role: crate::domain::RelatedTestRole::ExaminedOnly,
    };
    let mut finding = sample_finding();
    finding.class = ExposureClass::ReachableUnrevealed;
    finding.related_tests = vec![miss];
    finding.evidence = vec!["suggested_test_name: check_runs".to_string()];
    let witness = DiagnosticWitness::from_finding(&finding)
        .ok_or("a reachable_unrevealed finding builds a witness")?;
    assert!(witness.fix_site.is_none(), "{:?}", witness.fix_site);
    assert!(
        witness
            .limitations
            .iter()
            .any(|limitation| limitation.kind == "fix_site_unavailable"),
        "{:?}",
        witness.limitations
    );
    Ok(())
}

#[test]
fn fix_site_matches_the_suggested_test_by_file_and_name() {
    let related = |file: &str, line: usize| RelatedTest {
        name: "test_boundary".to_string(),
        file: PathBuf::from(file),
        line,
        oracle: None,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    };
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount == DISCOUNT_THRESHOLD".to_string(),
        reason: "no related input at the boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    finding.related_tests = vec![related("tests/test_a.py", 4), related("tests/test_b.py", 8)];
    let fix_file = |finding: &Finding| {
        DiagnosticWitness::from_finding(finding)
            .and_then(|witness| witness.fix_site)
            .map(|site| site.file)
    };
    for file in ["tests/test_a.py", "tests/test_b.py"] {
        finding.evidence = vec![
            "suggested_test_name: test_boundary".to_string(),
            format!("suggested_test_file: {file}"),
        ];
        assert_eq!(fix_file(&finding).as_deref(), Some(file));
    }
}

#[test]
fn exposed_finding_without_missing_fact_does_not_become_a_gap_witness() {
    let finding = sample_finding();
    assert!(DiagnosticWitness::from_finding(&finding).is_none());
}

fn python_duplicate_finding() -> Finding {
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.language = Some(LanguageId::Python);
    finding.evidence = vec![
        "suggested_test_file: tests/test_mixed.v2.py".to_string(),
        "suggested_test_name: test_same".to_string(),
        "suggested_test_line: 7".to_string(),
    ];
    finding.related_tests = [
        (
            4,
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
            Some("assertTrue(value)"),
        ),
        (7, OracleKind::Unknown, OracleStrength::Unknown, None),
    ]
    .into_iter()
    .map(|(line, oracle_kind, oracle_strength, oracle)| RelatedTest {
        name: "test_same".to_string(),
        file: PathBuf::from("./tests/test_mixed.v2.py"),
        line,
        oracle: oracle.map(ToString::to_string),
        oracle_kind,
        oracle_strength,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    })
    .collect();
    finding
}

#[test]
fn python_selected_line_preserves_unknown_row_over_stronger_duplicate() -> Result<(), String> {
    let mut finding = python_duplicate_finding();
    for reverse in [false, true] {
        if reverse {
            finding.related_tests.reverse();
            finding.evidence[0] = "suggested_test_file: .\\tests\\test_mixed.v2.py".to_string();
        }
        let site = DiagnosticWitness::from_finding(&finding)
            .and_then(|witness| witness.fix_site)
            .ok_or("selected Unknown row must remain a fix site")?;
        assert_eq!(site.line, 7);
        assert_eq!(site.test_name, "test_same");
        assert_eq!(site.oracle_strength, "unknown");
        assert_eq!(site.oracle_kind, "unknown");
        assert!(site.current_oracle.is_none());
    }
    Ok(())
}

#[test]
fn python_selected_identity_legacy_unique_and_absent_declaration_stay_distinct() {
    let mut finding = python_duplicate_finding();
    finding.evidence.pop();
    assert!(python_suggested_related_test(&finding).is_none());
    assert!(DiagnosticWitness::from_finding(&finding).is_some_and(|w| w.fix_site.is_none()));

    finding.related_tests.remove(0);
    assert_eq!(
        python_suggested_related_test(&finding).map(|test| test.line),
        Some(7)
    );
    assert_eq!(
        DiagnosticWitness::from_finding(&finding)
            .and_then(|w| w.fix_site)
            .map(|s| s.line),
        Some(7)
    );

    let mut finding = python_duplicate_finding();
    finding.evidence.clear();
    assert_eq!(
        DiagnosticWitness::from_finding(&finding)
            .and_then(|w| w.fix_site)
            .map(|s| s.line),
        Some(4)
    );
}

#[test]
fn python_declared_unusable_identity_never_borrows_a_competing_row() {
    let original = python_duplicate_finding();
    let mut variants = Vec::new();
    for bad_line in ["", "not-a-line", "0", "99"] {
        let mut finding = original.clone();
        finding.evidence[2] = format!("suggested_test_line: {bad_line}");
        variants.push(finding);
    }
    for index in [0, 1] {
        let mut finding = original.clone();
        finding.evidence.remove(index);
        variants.push(finding);
    }
    for (index, entry) in [
        (0, "suggested_test_file: tests/other.py"),
        (1, "suggested_test_name: test_other"),
    ] {
        let mut finding = original.clone();
        finding.evidence[index] = entry.to_string();
        variants.push(finding);
    }
    for entry in [
        "suggested_test_file: tests/other.py",
        "suggested_test_name: test_other",
        "suggested_test_line: 7",
    ] {
        let mut finding = original.clone();
        finding.evidence.push(entry.to_string());
        variants.push(finding);
    }
    let mut unmatched = original.clone();
    unmatched.related_tests[1].miss = Some(crate::domain::RelatedTestMiss::AssertionNotObserving);
    unmatched.related_tests[1].role = crate::domain::RelatedTestRole::ExaminedOnly;
    variants.push(unmatched);
    let mut duplicate = original.clone();
    duplicate
        .related_tests
        .push(duplicate.related_tests[1].clone());
    variants.push(duplicate);
    for finding in variants {
        assert!(
            python_suggested_related_test(&finding).is_none(),
            "{:?}",
            finding.evidence
        );
        assert!(
            DiagnosticWitness::from_finding(&finding).is_some_and(|w| w.fix_site.is_none()),
            "{:?}",
            finding.evidence
        );
    }
}

#[test]
fn explain_command_quotes_a_finding_id_that_embeds_a_hostile_path() -> Result<(), String> {
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.id = "probe:src_we ird_it's;x.rs:predicate:ec6d6f91".to_string();
    let witness = DiagnosticWitness::from_finding(&finding)
        .ok_or_else(|| "sample finding should produce a witness".to_string())?;
    // Host-aware quoting (#7729): bash single quotes off Windows, double
    // quotes on it.
    let expected = format!(
        "ripr explain --root . {}",
        crate::agent::loop_commands::shell_arg("probe:src_we ird_it's;x.rs:predicate:ec6d6f91")
    );
    assert_eq!(witness.explain_command, expected);
    Ok(())
}

/// #15420: a predicate whose `before` is the whole old line carries the
/// old condition beside it, so the witness pairs both sides at one
/// granularity. `before` itself is unchanged.
#[test]
fn witness_names_the_old_condition_of_a_whole_old_line() -> Result<(), String> {
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.probe.before = Some("if total >= 100 { total - 10 } else { total }".to_string());
    finding.probe.after = Some("total > 200".to_string());
    finding.probe.before_condition = Some("total >= 100".to_string());
    let witness = DiagnosticWitness::from_finding(&finding)
        .ok_or_else(|| "a weak finding should produce a witness".to_string())?;
    assert_eq!(
        witness.before.as_deref(),
        Some("if total >= 100 { total - 10 } else { total }")
    );
    assert_eq!(witness.before_condition.as_deref(), Some("total >= 100"));
    assert_eq!(witness.after.as_deref(), Some("total > 200"));
    Ok(())
}

/// The field is absent when the producer carried no old condition (the
/// witness derives none from `before`), and a carried one is not shown
/// beside a cut `before`, a whole-line `after`, a preview language, or a
/// family whose `before` is not a condition.
#[test]
fn witness_omits_the_old_condition_when_it_is_not_established() -> Result<(), String> {
    let witness = |before: &str, after: &str, edit: fn(&mut Finding)| {
        let mut finding = sample_finding();
        finding.class = ExposureClass::WeaklyExposed;
        finding.probe.before = Some(before.to_string());
        finding.probe.after = Some(after.to_string());
        finding.probe.before_condition = Some("total >= 100".to_string());
        edit(&mut finding);
        DiagnosticWitness::from_finding(&finding)
            .ok_or_else(|| "a weak finding should produce a witness".to_string())
    };
    let whole = "if total >= 100 { total - 10 } else { total }";
    for (before, after, edit) in [
        ("total >= 100", "total > 200", (|_| {}) as fn(&mut Finding)),
        (whole, "total > 200", |finding| {
            finding.probe.before_condition = None;
        }),
        (
            whole,
            "if total > 200 { total - 25 } else { total }",
            |_| {},
        ),
        (whole, "total > 200", |finding| {
            finding.language = Some(LanguageId::TypeScript);
        }),
        (whole, "total > 200", |finding| {
            finding.probe.family = ProbeFamily::ReturnValue;
        }),
    ] {
        let witness = witness(before, after, edit)?;
        assert_eq!(witness.before_condition, None, "{before} -> {after}");
        assert_eq!(witness.before.as_deref(), Some(before));
    }
    Ok(())
}

#[test]
fn explain_command_leaves_a_plain_finding_id_bare() -> Result<(), String> {
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    let witness = DiagnosticWitness::from_finding(&finding)
        .ok_or_else(|| "sample finding should produce a witness".to_string())?;
    assert_eq!(
        witness.explain_command,
        "ripr explain --root . probe:pricing:88:error_path"
    );
    Ok(())
}

fn sample_finding() -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:pricing:88:error_path".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:pricing:88:error_path".to_string()),
            location: SourceLocation::new("src/pricing.rs", 88, 1),
            owner: Some(SymbolId("pricing::discount".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "amount >= threshold".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::Exposed,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::High, "reachable"),
            infect: StageEvidence::new(StageState::Yes, Confidence::High, "infectable"),
            propagate: StageEvidence::new(StageState::Yes, Confidence::Medium, "propagatable"),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Yes, Confidence::Medium, "observed"),
                discriminate: StageEvidence::new(
                    StageState::Yes,
                    Confidence::Medium,
                    "discriminated",
                ),
            },
        },
        confidence: 0.75,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: None,
        language: None,
        language_status: None,
        owner_kind: None,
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
