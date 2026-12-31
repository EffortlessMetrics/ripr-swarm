use crate::domain::{
    ActivationEvidence, AnalysisScope, Confidence, DeltaKind, ExposureClass, Finding,
    FindingCanonicalGap, MissingDiscriminatorFact, OracleKind, OracleStrength, Probe, ProbeFamily,
    ProbeId, RelatedTest, RelationReason, RevealEvidence, RiprEvidence, SourceCurrentness,
    SourceLocation, StageEvidence, StageState, StaticLimitKind, StopReason, SymbolId,
};
use std::path::PathBuf;

fn stage() -> StageEvidence {
    StageEvidence::new(StageState::Unknown, Confidence::Unknown, "fixture")
}

fn ripr_evidence() -> RiprEvidence {
    RiprEvidence {
        reach: stage(),
        infect: stage(),
        propagate: stage(),
        reveal: RevealEvidence {
            observe: stage(),
            discriminate: stage(),
        },
    }
}

fn related_test(
    name: &str,
    file: &str,
    line: usize,
    oracle_kind: OracleKind,
    oracle_strength: OracleStrength,
    relation_reason: Option<RelationReason>,
) -> RelatedTest {
    related_test_with_oracle(
        name,
        file,
        line,
        oracle_kind,
        oracle_strength,
        relation_reason,
        None,
    )
}

fn related_test_with_oracle(
    name: &str,
    file: &str,
    line: usize,
    oracle_kind: OracleKind,
    oracle_strength: OracleStrength,
    relation_reason: Option<RelationReason>,
    oracle: Option<&str>,
) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from(file),
        line,
        oracle: oracle.map(str::to_string),
        oracle_kind,
        oracle_strength,
        relation_confidence: relation_reason.map(RelationReason::confidence),
        relation_reason,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

fn finding(
    canonical_gap_id: Option<&str>,
    related_tests: Vec<RelatedTest>,
    missing_discriminators: &[&str],
) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "finding:raw".to_string(),
        canonical_gap: canonical_gap_id.map(|id| FindingCanonicalGap {
            id: id.to_string(),
            language: "rust".to_string(),
            file: "src/pricing.rs".to_string(),
            owner: "pricing::discounted_total".to_string(),
            behavior_kind: "predicate_boundary".to_string(),
            probe_kind: "predicate".to_string(),
            normalized_discriminator: "amount == threshold".to_string(),
        }),
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:pricing".to_string()),
            location: SourceLocation::new("src/pricing.rs", 12, 5),
            owner: None,
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: Some("amount > threshold".to_string()),
            after: Some("amount >= threshold".to_string()),
            expression: "amount >= threshold".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: ripr_evidence(),
        confidence: 0.5,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence {
            observed_values: Vec::new(),
            missing_discriminators: missing_discriminators
                .iter()
                .map(|value| {
                    MissingDiscriminatorFact::equality_spelled(
                        (*value).to_string(),
                        "fixture".to_string(),
                        None,
                    )
                })
                .collect(),
        },
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests,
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
        source_currentness: SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

#[test]
fn finding_projection_prefers_canonical_identity_and_does_not_invent_targets() {
    let finding = finding(
        Some("gap:pricing:boundary"),
        vec![
            related_test(
                "broad_case",
                "./tests\\pricing.rs",
                9,
                OracleKind::BroadError,
                OracleStrength::Weak,
                None,
            ),
            related_test(
                "exact_case",
                "tests\\pricing.rs",
                12,
                OracleKind::ExactValue,
                OracleStrength::Strong,
                Some(RelationReason::DirectOwnerCall),
            ),
        ],
        &[" amount   == threshold ", "amount == threshold"],
    );

    let summary = finding.test_evidence_summary();

    assert_eq!(summary.seam_id, "gap:pricing:boundary");
    assert_eq!(summary.strongest_oracle, "strong");
    assert_eq!(summary.missing_discriminator_count, 1);
    assert_eq!(summary.related_tests.len(), 2);
    assert_eq!(summary.related_tests[0].test_name, "exact_case");
    assert_eq!(summary.related_tests[0].file, "tests/pricing.rs");
    assert_eq!(
        summary.related_tests[0].relation_reason,
        "direct_owner_call"
    );
    assert_eq!(summary.related_tests[1].relation_reason, "unknown");
    assert!(
        summary
            .related_tests
            .iter()
            .all(|entry| !entry.has_test_target),
        "diff findings must not manufacture producer-owned test targets"
    );
    assert!(
        summary.fingerprint.ends_with("missing:amount == threshold"),
        "normalized missing-discriminator identity must enter movement"
    );
}

#[test]
fn finding_projection_falls_back_to_raw_identity_without_a_canonical_gap() {
    let summary = finding(None, Vec::new(), &[]).test_evidence_summary();

    assert_eq!(summary.seam_id, "finding:raw");
    assert!(summary.related_tests.is_empty());
    assert_eq!(summary.missing_discriminator_count, 0);
    assert_eq!(summary.strongest_oracle, "none");
    assert_eq!(summary.fingerprint, "fp:");
}

/// #1893: with neither a canonical gap nor a probe owner the summary names no
/// owner and says so; the probe expression is not an owner symbol.
#[test]
fn finding_projection_leaves_an_unresolved_owner_empty_and_named() {
    let unresolved = finding(None, Vec::new(), &[]).test_evidence_summary();
    assert_eq!(unresolved.owner, "");
    assert_eq!(unresolved.limitations, ["unresolved_owner"]);

    let mut owned = finding(None, Vec::new(), &[]);
    owned.probe.owner = Some(SymbolId("pricing::discounted_total".to_string()));
    let owned = owned.test_evidence_summary();
    assert_eq!(owned.owner, "pricing::discounted_total");
    assert!(owned.limitations.is_empty(), "{:?}", owned.limitations);

    let canonical = finding(Some("gap:pricing:boundary"), Vec::new(), &[]).test_evidence_summary();
    assert_eq!(canonical.owner, "pricing::discounted_total");
    assert!(
        canonical.limitations.is_empty(),
        "{:?}",
        canonical.limitations
    );
}

#[test]
fn finding_projection_fingerprint_ignores_names_paths_lines_and_input_order() {
    let first = finding(
        None,
        vec![
            related_test(
                "exact_a",
                "tests/a.rs",
                10,
                OracleKind::ExactValue,
                OracleStrength::Strong,
                Some(RelationReason::DirectOwnerCall),
            ),
            related_test(
                "broad_a",
                "tests/b.rs",
                20,
                OracleKind::BroadError,
                OracleStrength::Weak,
                Some(RelationReason::SameTestFile),
            ),
        ],
        &[],
    )
    .test_evidence_summary();
    let second = finding(
        None,
        vec![
            related_test(
                "renamed_broad",
                "./different\\b.rs",
                200,
                OracleKind::BroadError,
                OracleStrength::Weak,
                Some(RelationReason::SameTestFile),
            ),
            related_test(
                "renamed_exact",
                "different/a.rs",
                100,
                OracleKind::ExactValue,
                OracleStrength::Strong,
                Some(RelationReason::DirectOwnerCall),
            ),
        ],
        &[],
    )
    .test_evidence_summary();

    assert_eq!(first.fingerprint, second.fingerprint);
}

#[test]
fn exact_assertion_text_omits_synthetic_guarded_match_oracle() {
    let finding = finding(
        None,
        vec![
            related_test_with_oracle(
                "guarded",
                "tests/mod.rs",
                10,
                OracleKind::GuardedResultMatch,
                OracleStrength::Strong,
                None,
                Some("match callee(..) { Ok(..) => .., Err(e) => .. }"),
            ),
            related_test_with_oracle(
                "verbatim",
                "tests/mod.rs",
                12,
                OracleKind::ExactValue,
                OracleStrength::Strong,
                None,
                Some("assert_eq!(result, 42)"),
            ),
        ],
        &[],
    );
    let summary = finding.test_evidence_summary();
    let guarded: Vec<_> = summary
        .related_tests
        .iter()
        .filter(|entry| entry.test_name == "guarded")
        .collect();
    let verbatim: Vec<_> = summary
        .related_tests
        .iter()
        .filter(|entry| entry.test_name == "verbatim")
        .collect();
    assert_eq!(guarded.len(), 1, "guarded test entry");
    assert_eq!(verbatim.len(), 1, "verbatim test entry");
    assert_eq!(guarded[0].exact_assertion_text, None);
    assert_eq!(
        verbatim[0].exact_assertion_text.as_deref(),
        Some("assert_eq!(result, 42)")
    );
}

#[test]
fn exact_assertion_text_omits_err_return_guard_template_even_for_exact_value_kind() {
    let finding = finding(
        None,
        vec![related_test_with_oracle(
            "err_guard",
            "tests/mod.rs",
            14,
            OracleKind::ExactValue,
            OracleStrength::Strong,
            None,
            Some("if got != 3 { return Err(..) }"),
        )],
        &[],
    );
    let entries = finding.test_evidence_summary().related_tests;
    assert_eq!(entries.len(), 1, "err guard test entry");
    assert_eq!(entries[0].exact_assertion_text, None);
}

#[test]
fn finding_projection_retains_static_limit_kind_with_stop_reasons() {
    let mut finding = finding(None, Vec::new(), &[]);
    finding.probe.owner = Some(SymbolId("pricing::discounted_total".to_string()));
    finding.static_limit_kind = Some(StaticLimitKind::RustAssertionContextUnresolved);
    finding.stop_reasons = vec![StopReason::GapEvidenceUnresolved];

    let summary = finding.test_evidence_summary();

    assert_eq!(
        summary.limitations,
        [
            "gap_evidence_unresolved",
            "rust_assertion_context_unresolved"
        ]
    );
}

#[test]
fn diff_scoped_finding_matches_repo_seam_subject_set_vocabulary() {
    let summary = finding(None, Vec::new(), &[]).test_evidence_summary();
    assert_eq!(summary.input_subject_set, "diff_only_subject_set");
}

#[test]
fn repo_scoped_finding_does_not_claim_workspace_complete_input() {
    let mut finding = finding(None, Vec::new(), &[]);
    finding.analysis_scope = AnalysisScope::Repo;

    let summary = finding.test_evidence_summary();

    assert_eq!(summary.input_subject_set, "");
}

#[test]
fn transport_path_normalization_is_separator_and_prefix_only() {
    use crate::domain::normalize_transport_path;
    assert_eq!(
        normalize_transport_path("tests\\pricing.rs"),
        "tests/pricing.rs"
    );
    assert_eq!(
        normalize_transport_path("././tests/pricing.rs"),
        "tests/pricing.rs"
    );
    assert_eq!(
        normalize_transport_path("../tests/pricing.rs"),
        "../tests/pricing.rs"
    );
}
