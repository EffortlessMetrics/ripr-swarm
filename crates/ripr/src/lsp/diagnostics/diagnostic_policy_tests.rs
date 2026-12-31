#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::analysis_outcome::{
    AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
    AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::domain::DiscriminatorShape;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, LanguageStatus,
    MissingDiscriminatorFact, OracleKind, OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest,
    RevealEvidence, RiprEvidence, SourceLocation, StageEvidence, StageState, StaticLimitKind,
};
use crate::output::gap_decision_ledger::{GapAnchor, GapRepairRoute, ProjectionEligibility};

#[test]
fn withheld_static_limit_keeps_the_run_limited() -> Result<(), String> {
    let mut limited = policy_finding();
    limited.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
    let withheld = vec![limited];
    let projected: Vec<Finding> = Vec::new();
    let none: Vec<Finding> = Vec::new();
    let borrowed = run_status_findings(&projected, &none);
    let widened = run_status_findings(&projected, &withheld);
    let status = |findings: &[Finding]| {
        derive_run_status_with_outcome(findings, &[], &[], false, false, &[], None)
    };
    if status(&borrowed) != "full" {
        return Err(format!("control run is not full: {}", status(&borrowed)));
    }
    if status(&widened) != "limited" {
        return Err(format!(
            "withheld static limit did not limit the run: {}",
            status(&widened)
        ));
    }
    Ok(())
}

pub(super) fn policy_finding() -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:pricing:42:predicate".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:pricing:42:predicate".to_string()),
            location: SourceLocation {
                file: std::path::PathBuf::from("src/pricing.rs"),
                line: 42,
                column: 1,
            },
            owner: None,
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "amount >= threshold".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::High, "reached"),
            infect: StageEvidence::new(StageState::Yes, Confidence::High, "infected"),
            propagate: StageEvidence::new(StageState::Yes, Confidence::Medium, "propagated"),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Weak, Confidence::Medium, "observed"),
                discriminate: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Medium,
                    "weak discriminator",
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

fn typed_outcome(kind: AnalysisOutcomeKind) -> Result<AnalysisOutcome, String> {
    let limitations = if kind.is_complete() {
        Vec::new()
    } else {
        vec![
            AnalysisLimitation::new(
                AnalysisLimitationKind::UnresolvedConflictMarkers,
                AnalysisStage::DiffParse,
                AnalysisRecovery::new(
                    AnalysisRecoveryKind::ResolveConflicts,
                    "resolve conflict markers before retrying analysis",
                )?,
            )
            .with_path("src/lib.rs")?
            .with_affected_items(1)?,
        ]
    };
    AnalysisOutcome::new(
        kind,
        AnalysisIdentity {
            input_identity: Some("sha256:lsp-fixture".to_string()),
            ..AnalysisIdentity::default()
        },
        AnalysisOutcomeCounts {
            changed_line_count: u64::from(kind.is_complete()),
            candidate_line_count: u64::from(kind.is_complete()),
            ..AnalysisOutcomeCounts::default()
        },
        limitations,
    )
}

#[test]
fn typed_incomplete_outcome_never_projects_as_full() -> Result<(), String> {
    let complete = typed_outcome(AnalysisOutcomeKind::CompleteNoFindings)?;
    let unsupported = typed_outcome(AnalysisOutcomeKind::UnsupportedInput)?;

    assert_eq!(
        derive_run_status_with_outcome(&[], &[], &[], false, false, &[], Some(&complete)),
        "full"
    );
    assert_eq!(
        derive_run_status_with_outcome(&[], &[], &[], false, false, &[], Some(&unsupported)),
        "limited_incomplete_input"
    );
    assert_eq!(
        derive_run_status_with_outcome(
            &[],
            &[GapArtifactRejection::StaleArtifact],
            &[],
            false,
            false,
            &[],
            Some(&unsupported)
        ),
        "stale"
    );
    assert_eq!(
        derive_run_status_with_outcome(&[], &[], &[], false, true, &[], Some(&unsupported)),
        "limited_partial_scope"
    );
    Ok(())
}

fn complete_gap_record() -> GapRecord {
    let mut projection_eligibility = BTreeMap::new();
    projection_eligibility.insert(
        "lsp_diagnostic".to_string(),
        ProjectionEligibility {
            eligible: true,
            reason: "local_file_scope".to_string(),
        },
    );
    GapRecord {
        source_currentness: Some("candidate_current".to_string()),
        gap_id: "gap:pr:pricing:policy-test".to_string(),
        canonical_gap_id: "gap:rust:pricing:policy-test".to_string(),
        seam_id: None,
        kind: "MissingBoundaryAssertion".to_string(),
        language: "rust".to_string(),
        language_status: "stable".to_string(),
        scope: "pr_local".to_string(),
        evidence_class: "predicate_boundary".to_string(),
        gap_state: "actionable".to_string(),
        policy_state: "new".to_string(),
        repairability: "repairable".to_string(),
        repair_route: Some(GapRepairRoute {
            route_kind: "AddBoundaryAssertion".to_string(),
            target_file: Some("tests/pricing.rs".to_string()),
            target_line: Some(33),
            related_test: Some("tests/pricing.rs::discount_threshold".to_string()),
            assertion_shape: Some("assert_eq!(price(threshold), expected)".to_string()),
            missing_discriminator: None,
            changed_behavior: Some("amount >= threshold".to_string()),
            inspection_command: None,
            proposed_target: None,
            stop_conditions: Vec::new(),
        }),
        static_limit_kind: None,
        static_limit_detail: None,
        static_limits: Vec::new(),
        anchor: Some(GapAnchor {
            file: Some("src/pricing.rs".to_string()),
            line: Some(42),
            owner: Some("pricing::discounted_total".to_string()),
            dedupe_fingerprint: Some("gap:rust:pricing:policy-test".to_string()),
            changed_expression: None,
        }),
        evidence_ids: Vec::new(),
        projection_eligibility,
        verification_commands: vec!["cargo xtask fixtures boundary_gap".to_string()],
        command_specs: None,
        receipt_command: Some(
            "ripr outcome --before before.json --after after.json --out receipt.json".to_string(),
        ),
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: "advisory".to_string(),
        typescript_package_root: None,
        verify_cwd: None,
        project_verify: None,
        finding_summary: None,
    }
}

#[test]
fn actionable_profile_suppresses_non_actionable_findings() -> Result<(), String> {
    let mut finding = policy_finding();
    finding.class = ExposureClass::Exposed;
    let grouped = finding_diagnostics_by_uri_with_profile(
        Path::new("/workspace"),
        &[finding],
        &SeverityConfig::default(),
        true,
        FindingDiagnosticProjection::new(
            LspDiagnosticProfile::Actionable,
            &PositionEncodingKind::UTF16,
            &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
        ),
    )?;
    if !grouped.is_empty() {
        return Err("actionable profile published an exposed finding".to_string());
    }

    let mut unknown = policy_finding();
    unknown.class = ExposureClass::StaticUnknown;
    let grouped = finding_diagnostics_by_uri_with_profile(
        Path::new("/workspace"),
        &[unknown],
        &SeverityConfig::default(),
        true,
        FindingDiagnosticProjection::new(
            LspDiagnosticProfile::Actionable,
            &PositionEncodingKind::UTF16,
            &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
        ),
    )?;
    if !grouped.is_empty() {
        return Err("actionable profile published a static unknown".to_string());
    }
    Ok(())
}

#[test]
fn an_unentered_guard_reads_as_a_missing_input_not_an_assertion() {
    let mut finding = policy_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.recommended_next_step = None;
    finding.language_status = None;
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "if x > 10".to_string(),
        reason: format!(
            "{} `if x > 10`; observed `x` values: `4`",
            crate::domain::GUARD_UNENTERED_REASON_PREFIX
        ),
        flow_sink: None,
        shape: DiscriminatorShape::GuardDomain,
        drafted_boundary: None,
    }];
    let message = lsp_message(&finding);
    assert!(
        message.starts_with("No related test input enters `if x > 10`;"),
        "{message}"
    );
    assert!(!message.contains("is not observed"), "{message}");
}

#[test]
fn generic_next_step_names_the_missing_check_when_the_witness_has_one() {
    let mut finding = policy_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.language_status = None;
    finding.recommended_next_step =
        Some("Add boundary tests for the changed threshold.".to_string());
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "age == 18".to_string(),
        reason: "no test uses 18".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    let message = lsp_message(&finding);
    assert_eq!(
        message,
        "Missing check: `age == 18`. Add boundary tests for the changed threshold."
    );

    // A step that already quotes the value is not repeated.
    finding.recommended_next_step = Some("Test `age == 18` exactly.".to_string());
    assert_eq!(lsp_message(&finding), "Test `age == 18` exactly.");

    // No missing discriminator, no suffix.
    finding.recommended_next_step = Some("Add a test.".to_string());
    finding.activation.missing_discriminators.clear();
    assert_eq!(lsp_message(&finding), "Add a test.");

    let with_value = |finding: &mut Finding, value: String| {
        finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value,
            reason: "no test uses it".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }];
        lsp_message(finding)
    };
    // Whitespace-only values add nothing; padding is trimmed.
    assert_eq!(with_value(&mut finding, "   ".to_string()), "Add a test.");
    assert_eq!(
        with_value(&mut finding, " age == 18 ".to_string()),
        "Missing check: `age == 18`. Add a test."
    );
    // The 80-character limit counts characters, not bytes.
    assert_eq!(
        with_value(&mut finding, "x".repeat(81)),
        "Add a test.",
        "81 characters is over the limit"
    );
    assert_eq!(
        with_value(&mut finding, "x".repeat(80)),
        format!("Missing check: `{}`. Add a test.", "x".repeat(80))
    );
    assert_eq!(
        with_value(&mut finding, "é".repeat(40)),
        format!("Missing check: `{}`. Add a test.", "é".repeat(40))
    );
    // Values that would break the Markdown code span are left out.
    assert_eq!(with_value(&mut finding, "a`b".to_string()), "Add a test.");
    assert_eq!(with_value(&mut finding, "a\nb".to_string()), "Add a test.");

    // Preview findings keep their own wording.
    finding.language_status = Some(LanguageStatus::Preview);
    let preview = with_value(&mut finding, "age == 18".to_string());
    assert!(
        !preview.contains("Missing check"),
        "preview findings must not gain the suffix: {preview}"
    );
}

#[test]
fn predicate_boundary_message_names_the_boundary_input_not_a_sibling_check() {
    let mut finding = policy_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.language_status = None;
    finding.recommended_next_step =
        Some("Add boundary tests for below, equal, and above the changed threshold.".to_string());
    assert!(
        matches!(finding.probe.family, ProbeFamily::Predicate),
        "fixture must be a predicate probe"
    );
    let fact = |value: &str, shape: crate::domain::DiscriminatorShape| MissingDiscriminatorFact {
        value: value.to_string(),
        reason: "no test uses it".to_string(),
        flow_sink: None,
        shape,
        drafted_boundary: None,
    };
    finding.activation.missing_discriminators = vec![
        fact(
            "PriceError::Negative",
            crate::domain::DiscriminatorShape::Other,
        ),
        fact("n == 0", crate::domain::DiscriminatorShape::Boundary),
    ];
    assert_eq!(
        lsp_message(&finding),
        "Missing check: `n == 0`. \
             Add boundary tests for below, equal, and above the changed threshold."
    );

    // Without a boundary input the first check is still named.
    finding.activation.missing_discriminators = vec![fact(
        "PriceError::Negative",
        crate::domain::DiscriminatorShape::Other,
    )];
    assert!(
        lsp_message(&finding).starts_with("Missing check: `PriceError::Negative`. "),
        "{}",
        lsp_message(&finding)
    );

    // A non-predicate probe keeps its first check even when a later one
    // is spelled as an equality.
    finding.probe.family = ProbeFamily::ErrorPath;
    finding.activation.missing_discriminators = vec![
        fact(
            "PriceError::Negative",
            crate::domain::DiscriminatorShape::Other,
        ),
        fact("n == 0", crate::domain::DiscriminatorShape::Boundary),
    ];
    assert!(
        lsp_message(&finding).starts_with("Missing check: `PriceError::Negative`. "),
        "{}",
        lsp_message(&finding)
    );
}

#[test]
fn witness_with_producer_oracle_names_the_oracle_kind_in_lsp_message() {
    let mut finding = policy_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.recommended_next_step = None;
    finding.language_status = None;
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "Price::Boundary".to_string(),
        reason: "exact boundary is not observed".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    finding.related_tests.push(RelatedTest {
        name: "checks_boundary".to_string(),
        file: std::path::PathBuf::from("tests/pricing.rs"),
        line: 12,
        oracle: Some("assert!(result.is_ok())".to_string()),
        oracle_kind: OracleKind::BroadError,
        oracle_strength: OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    });

    let message = lsp_message(&finding);
    assert!(
        message.contains("`checks_boundary` only has oracle kind `broad_error`"),
        "{message}"
    );
    assert!(
        !message.contains("only has broad_error oracle"),
        "stale wording regressed: {message}"
    );
}

#[test]
fn actionable_profile_keeps_a_producer_backed_fix_route() -> Result<(), String> {
    let mut finding = policy_finding();
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "Price::Boundary".to_string(),
        reason: "exact boundary is not observed".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    finding.related_tests.push(RelatedTest {
        name: "checks_boundary".to_string(),
        file: std::path::PathBuf::from("tests/pricing.rs"),
        line: 12,
        oracle: Some("assert_eq!(price, expected)".to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    });

    let grouped = finding_diagnostics_by_uri_with_profile(
        Path::new("/workspace"),
        &[finding],
        &SeverityConfig::default(),
        true,
        FindingDiagnosticProjection::new(
            LspDiagnosticProfile::Actionable,
            &PositionEncodingKind::UTF16,
            &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
        ),
    )?;
    if grouped.values().flatten().count() != 1 {
        return Err("actionable profile dropped a concrete producer-backed route".to_string());
    }
    let items = crate::lsp::diagnostic_budget::build_budget_items_from_diagnostics(&grouped)
        .map_err(|err| format!("build ordinary finding budget item: {err}"))?;
    if items.len() != 1
        || items[0].eligibility
            != crate::lsp::diagnostic_budget::DiagnosticBudgetEligibility::Actionable
    {
        return Err(format!(
            "profile-admitted ordinary finding was not eligible for delivery: {items:?}"
        ));
    }
    Ok(())
}

/// #10714: the actionable profile predicate is one language-neutral rule. A weak
/// finding is published only when the shared witness names a missing
/// discriminator and a fix-site test; without a related test it is
/// route-less and hidden. Rust and Python must get the same disposition
/// in both shapes, so no language looks more "alive" in the editor.
#[test]
fn actionable_profile_predicate_is_language_neutral_for_gap_classes() -> Result<(), String> {
    let weak_test = || RelatedTest {
        name: "checks_boundary".to_string(),
        file: std::path::PathBuf::from("tests/pricing"),
        line: 12,
        oracle: Some("assert discount(2, 10) is not None".to_string()),
        oracle_kind: OracleKind::SmokeOnly,
        oracle_strength: OracleStrength::Smoke,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    };
    // The three gap classes `hidden_gaps` covers: a class-specific
    // language branch would diverge in exactly one of them.
    for class in [
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
    ] {
        let mut dispositions = Vec::new();
        for language in [LanguageId::Rust, LanguageId::Python] {
            for with_fix_site in [false, true] {
                let mut finding = policy_finding();
                finding.class = class.clone();
                finding.language = Some(language);
                finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
                    value: "amount == threshold".to_string(),
                    reason: "exact boundary is not observed".to_string(),
                    flow_sink: None,
                    shape: DiscriminatorShape::Boundary,
                    drafted_boundary: None,
                }];
                if with_fix_site {
                    finding.related_tests.push(weak_test());
                }
                let visible =
                    finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, &finding);
                if visible != with_fix_site {
                    return Err(format!(
                        "{class:?}/{language:?} (fix site: {with_fix_site}) disposition was visible={visible}"
                    ));
                }
                if !finding_is_visible_in_profile(LspDiagnosticProfile::Full, &finding) {
                    return Err(format!(
                        "full profile dropped a {class:?}/{language:?} finding"
                    ));
                }
                dispositions.push((with_fix_site, visible));
            }
        }
        if dispositions[..2] != dispositions[2..] {
            return Err(format!("{class:?}: languages diverged: {dispositions:?}"));
        }
    }
    Ok(())
}

/// #10714: the predicate is neutral but its fix-site input is not. A
/// Python finding that declares a suggested test (`suggested_test_file:`
/// evidence) resolves its fix site only through that declaration, with no
/// fallback to the best related test (`python_suggested_related_test`);
/// an unmatched declaration therefore leaves the finding route-less and
/// hidden, while the same Rust shape falls back to the related test and
/// is published. This pins current behavior, not a ruling that it is
/// right.
#[test]
fn unmatched_suggested_test_declaration_hides_python_but_not_rust() {
    let visible = |language| {
        let mut finding = policy_finding();
        finding.class = ExposureClass::WeaklyExposed;
        finding.language = Some(language);
        finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "amount == threshold".to_string(),
            reason: "exact boundary is not observed".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        }];
        finding.evidence = vec![
            "suggested_test_file: tests/other_test".to_string(),
            "suggested_test_name: test_other".to_string(),
        ];
        finding.related_tests.push(RelatedTest {
            name: "checks_boundary".to_string(),
            file: std::path::PathBuf::from("tests/pricing"),
            line: 12,
            oracle: Some("assert discount(2, 10) is not None".to_string()),
            oracle_kind: OracleKind::SmokeOnly,
            oracle_strength: OracleStrength::Smoke,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });
        finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, &finding)
    };
    assert!(
        visible(LanguageId::Rust),
        "Rust falls back to the related test"
    );
    assert!(
        !visible(LanguageId::Python),
        "Python has no fallback past an unmatched declaration"
    );
}

#[test]
fn actionable_profile_excludes_base_side_evidence() {
    // RIPR-SPEC-0152: the actionable profile is an obligation surface;
    // the full profile keeps base-side evidence visible as history.
    // Both findings carry the same witness-enriched shape; only the
    // currentness differs.
    let witness = || {
        let mut finding = policy_finding();
        finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "Price::Boundary".to_string(),
            reason: "exact boundary is not observed".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }];
        finding.related_tests.push(RelatedTest {
            name: "checks_boundary".to_string(),
            file: std::path::PathBuf::from("tests/pricing.rs"),
            line: 12,
            oracle: Some("assert_eq!(price, expected)".to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });
        finding
    };
    let mut deleted = witness();
    deleted.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    assert!(
        !finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, &deleted),
        "base-deleted evidence is not an actionable diagnostic"
    );
    assert!(
        finding_is_visible_in_profile(LspDiagnosticProfile::Full, &deleted),
        "the full profile keeps base-side evidence visible"
    );
    let mut current = witness();
    current.source_currentness = crate::domain::SourceCurrentness::CandidateCurrent;
    assert!(
        finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, &current),
        "the candidate-current twin keeps its actionable diagnostic"
    );
}

#[test]
fn profile_admitted_findings_stamp_delivery_eligibility() -> Result<(), String> {
    let mut finding = policy_finding();
    finding.class = ExposureClass::Exposed;
    let grouped = finding_diagnostics_by_uri_with_profile(
        Path::new("/workspace"),
        &[finding],
        &SeverityConfig::default(),
        true,
        FindingDiagnosticProjection::new(
            LspDiagnosticProfile::Full,
            &PositionEncodingKind::UTF16,
            &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
        ),
    )?;
    let diagnostic = grouped
        .values()
        .flatten()
        .next()
        .ok_or_else(|| "full profile dropped an ordinary finding".to_string())?;
    if diagnostic
        .data
        .as_ref()
        .and_then(|data| data.get("delivery_eligible"))
        != Some(&serde_json::Value::Bool(true))
    {
        return Err(format!(
            "profile-admitted finding did not carry delivery eligibility: {:?}",
            diagnostic.data
        ));
    }
    Ok(())
}

/// #11296: Python and TypeScript preview findings reach the editor as
/// INFORMATION diagnostics under the full profile, and the actionable
/// profile keeps withholding the same finding (no promotion).
#[test]
fn preview_findings_publish_as_information_only_under_full_profile() -> Result<(), String> {
    for (language, file) in [
        (crate::domain::LanguageId::Python, "src/click/core.py"),
        (crate::domain::LanguageId::TypeScript, "src/v4/core/util.ts"),
    ] {
        let mut finding = policy_finding();
        finding.class = ExposureClass::WeaklyExposed;
        finding.probe.location.file = std::path::PathBuf::from(file);
        finding.language = Some(language);
        finding.language_status = Some(LanguageStatus::Preview);
        let project = |profile| {
            finding_diagnostics_by_uri_with_profile(
                Path::new("/workspace"),
                std::slice::from_ref(&finding),
                &SeverityConfig::default(),
                true,
                FindingDiagnosticProjection::new(
                    profile,
                    &PositionEncodingKind::UTF16,
                    &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
                ),
            )
        };
        let full = project(LspDiagnosticProfile::Full)?;
        let diagnostic = full
            .values()
            .flatten()
            .next()
            .ok_or_else(|| format!("{file}: full profile dropped the preview finding"))?;
        if diagnostic.severity != Some(DiagnosticSeverity::INFORMATION) {
            return Err(format!(
                "{file}: preview severity must clamp to INFORMATION: {:?}",
                diagnostic.severity
            ));
        }
        let actionable = project(LspDiagnosticProfile::Actionable)?;
        if actionable.values().any(|list| !list.is_empty()) {
            return Err(format!(
                "{file}: actionable profile must keep withholding a preview finding without a fix route"
            ));
        }
    }
    Ok(())
}

fn withheld_preview_config(profile: LspDiagnosticProfile) -> LspAnalysisConfig {
    LspAnalysisConfig {
        diagnostic_profile: profile,
        ..LspAnalysisConfig::default()
    }
}

fn preview_policy_finding(language: LanguageId, file: &str, line: usize, id: &str) -> Finding {
    let mut finding = policy_finding();
    finding.id = id.to_string();
    finding.class = ExposureClass::WeaklyExposed;
    finding.probe.location.file = std::path::PathBuf::from(file);
    finding.probe.location.line = line;
    finding.language = Some(language);
    finding.language_status = Some(LanguageStatus::Preview);
    finding
}

fn withheld_markers(
    profile: LspDiagnosticProfile,
    findings: &[Finding],
) -> BTreeMap<Uri, Vec<Diagnostic>> {
    let mut grouped = BTreeMap::new();
    append_withheld_preview_diagnostics(
        Path::new("/workspace"),
        findings,
        &withheld_preview_config(profile),
        &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
        None,
        &mut grouped,
    );
    grouped
}

/// #11296: a file whose Python/TypeScript preview findings the actionable
/// profile withheld carries exactly one passive Hint, anchored on the
/// first withheld finding, with no repair or actionability data.
#[test]
fn withheld_preview_findings_publish_one_passive_hint_per_file() -> Result<(), String> {
    for (language, file, name) in [
        (LanguageId::Python, "src/click/core.py", "python"),
        (LanguageId::TypeScript, "src/v4/core/util.ts", "typescript"),
    ] {
        let late = preview_policy_finding(language, file, 40, "probe:late");
        let first = preview_policy_finding(language, file, 7, "probe:first");
        // Fixture check: the actionable profile really withholds both.
        for finding in [&late, &first] {
            if finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, finding) {
                return Err(format!("{file}: fixture must be withheld"));
            }
        }
        let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &[late, first]);
        let all = grouped
            .values()
            .flatten()
            .filter(|diagnostic| {
                diagnostic
                    .data
                    .as_ref()
                    .and_then(|data| data.get("kind"))
                    .and_then(|kind| kind.as_str())
                    == Some("preview_findings_withheld")
            })
            .collect::<Vec<_>>();
        let [marker] = all.as_slice() else {
            return Err(format!("{file}: exactly one marker expected: {all:?}"));
        };
        if grouped.len() != 1 {
            return Err(format!("{file}: one file expected: {:?}", grouped.keys()));
        }
        if marker.severity != Some(DiagnosticSeverity::HINT)
            || marker.range.start.line != 6
            || marker.code
                != Some(NumberOrString::String(
                    super::super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE.to_string(),
                ))
            || !marker.message.starts_with("preview: 2 preview ")
            || !marker.message.contains(name)
            || !marker.message.contains("set diagnosticProfile to full")
            || !marker.message.contains("`ripr.diagnosticProfile`")
            || !marker.message.contains("ripr check")
        {
            return Err(format!("{file}: marker shape wrong: {marker:?}"));
        }
        let data = marker.data.as_ref().ok_or("marker carries data")?;
        for forbidden in [
            "delivery_eligible",
            "finding_id",
            "canonical_gap_id",
            "headline_eligible",
            "preview_actionability",
            "witness",
            "verification_commands",
            "receipt_command",
        ] {
            if data.get(forbidden).is_some() {
                return Err(format!("{file}: marker must not carry {forbidden}: {data}"));
            }
        }
    }
    Ok(())
}

/// #11296 negative controls: the full profile publishes the real
/// finding diagnostics instead of a duplicate marker, and a non-preview
/// hidden gap or a non-current finding gets no marker. Preview
/// `*_unknown` and static-limited findings still get the passive marker.
#[test]
fn withheld_preview_marker_stays_silent_for_every_other_case() {
    let preview = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:p");
    assert!(
        withheld_markers(LspDiagnosticProfile::Full, std::slice::from_ref(&preview)).is_empty(),
        "full profile must not duplicate the real diagnostic with a marker"
    );

    let mut unknown = preview.clone();
    unknown.class = ExposureClass::StaticUnknown;
    assert_eq!(
        withheld_markers(LspDiagnosticProfile::Actionable, &[unknown])
            .values()
            .flatten()
            .count(),
        1,
        "*_unknown preview findings must disclose on the pull channel"
    );

    let mut limited = preview.clone();
    limited.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
    assert_eq!(
        withheld_markers(LspDiagnosticProfile::Actionable, &[limited])
            .values()
            .flatten()
            .count(),
        1,
        "static-limited preview findings must disclose on the pull channel"
    );

    // Positive control for the same input, so the silences above are not
    // a vacuous fixture.
    assert_eq!(
        withheld_markers(
            LspDiagnosticProfile::Actionable,
            std::slice::from_ref(&preview)
        )
        .values()
        .flatten()
        .count(),
        1,
        "one file marker with its only line row folded in (#15315)"
    );

    let mut stale = preview;
    stale.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    assert!(
        withheld_markers(LspDiagnosticProfile::Actionable, &[stale]).is_empty(),
        "non-current preview findings stay silent"
    );
}

/// #11296: the exempt marker is bounded by the producer, per snapshot, in
/// path order; the cap neither drops the first files nor hides the
/// status counts of the files beyond it.
#[test]
fn withheld_preview_markers_are_capped_per_snapshot() -> Result<(), String> {
    let total = MAX_WITHHELD_PREVIEW_MARKERS + 5;
    let findings = (0..total)
        .map(|index| {
            preview_policy_finding(
                LanguageId::Python,
                &format!("src/m{index:03}.py"),
                3,
                &format!("probe:{index:03}"),
            )
        })
        .collect::<Vec<_>>();
    let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
    if grouped.len() != MAX_WITHHELD_PREVIEW_MARKERS {
        return Err(format!("cap not applied: {} markers", grouped.len()));
    }
    let uris = grouped
        .keys()
        .map(|uri| uri.as_str().to_string())
        .collect::<Vec<_>>();
    if !uris[0].ends_with("src/m000.py") || !uris[uris.len() - 1].ends_with("src/m049.py") {
        return Err(format!(
            "the first files in path order must keep markers: {uris:?}"
        ));
    }
    // The disclosure counts still cover every withheld finding.
    let withheld = withheld_preview_gap_findings(LspDiagnosticProfile::Actionable, &findings);
    if withheld.len() != total {
        return Err(format!("counts must stay uncapped: {}", withheld.len()));
    }
    // Below the cap nothing is dropped.
    let few = withheld_markers(LspDiagnosticProfile::Actionable, &findings[..3]);
    if few.len() != 3 {
        return Err(format!(
            "below the cap every file keeps a marker: {}",
            few.len()
        ));
    }
    Ok(())
}

fn row_diagnostics(grouped: &BTreeMap<Uri, Vec<Diagnostic>>) -> Vec<&Diagnostic> {
    grouped
        .values()
        .flatten()
        .filter(|diagnostic| {
            diagnostic
                .data
                .as_ref()
                .and_then(|data| data.get("kind"))
                .and_then(|kind| kind.as_str())
                == Some("preview_finding_withheld")
        })
        .collect()
}

/// #13442: each withheld Python/TypeScript preview change gets a passive
/// per-line row naming the changed line, never a gap.
#[test]
fn withheld_preview_findings_publish_passive_rows_at_changed_lines() -> Result<(), String> {
    for (language, file) in [
        (LanguageId::Python, "src/click/core.py"),
        (LanguageId::TypeScript, "src/v4/core/util.ts"),
    ] {
        let mut late = preview_policy_finding(language, file, 40, "probe:late");
        late.class = ExposureClass::NoStaticPath;
        let first = preview_policy_finding(language, file, 7, "probe:first");
        let duplicate_line = preview_policy_finding(language, file, 7, "probe:dup");
        let grouped = withheld_markers(
            LspDiagnosticProfile::Actionable,
            &[late, first, duplicate_line],
        );
        let rows = row_diagnostics(&grouped);
        let lines = rows
            .iter()
            .map(|row| row.range.start.line)
            .collect::<Vec<_>>();
        // The anchor line (6) folds into the file marker (#15315); only
        // the later line keeps its own row.
        if lines != vec![39] {
            return Err(format!("{file}: one row per distinct line: {lines:?}"));
        }
        for row in rows {
            if row.severity != Some(DiagnosticSeverity::HINT)
                || !row.message.starts_with("preview ")
                || !row.message.ends_with("not an actionable gap")
                || !row.message.contains("`")
            {
                return Err(format!("{file}: row shape wrong: {row:?}"));
            }
            let data = row.data.as_ref().ok_or("row must carry data")?;
            for forbidden in [
                "delivery_eligible",
                "finding_id",
                "canonical_gap_id",
                "headline_eligible",
                "preview_actionability",
                "witness",
                "repair",
                "verification_commands",
                "receipt_command",
                "id",
            ] {
                if data.get(forbidden).is_some() {
                    return Err(format!("{file}: row must not carry {forbidden}: {data}"));
                }
            }
        }
        let late_row = row_diagnostics(&grouped)
            .into_iter()
            .find(|row| row.range.start.line == 39)
            .ok_or("late row")?;
        // #19689: the class is named in plain words; the token stays in data.
        if !late_row.message.contains("no static test path found")
            || late_row.message.contains("no_static_path")
            || late_row.data.as_ref().and_then(|data| data.get("class"))
                != Some(&serde_json::json!("no_static_path"))
        {
            return Err(format!(
                "{file}: class must be named in plain words: {late_row:?}"
            ));
        }
        let markers = grouped
            .values()
            .flatten()
            .filter(|diagnostic| {
                diagnostic.data.as_ref().and_then(|data| data.get("kind"))
                    == Some(&serde_json::json!("preview_findings_withheld"))
            })
            .collect::<Vec<_>>();
        let [marker] = markers.as_slice() else {
            return Err(format!("{file}: one file marker expected: {markers:?}"));
        };
        let line = marker
            .data
            .as_ref()
            .and_then(|data| data.get("line"))
            .ok_or("the folded marker must carry the anchor line summary")?;
        if marker.range.start.line != 6
            || !marker.message.starts_with("preview: 3 preview ")
            || !marker
                .message
                .contains("This line: weak static evidence for ")
            || marker.message.contains("weakly_exposed")
            || !marker.message.contains("(2 changes on this line)")
            || !marker.message.ends_with("not an actionable gap")
            || line["count"] != 2
        {
            return Err(format!(
                "{file}: anchor row must fold into the marker: {marker:?}"
            ));
        }
    }
    Ok(())
}

/// #19689: a withheld preview row names the function, not the qualified
/// `<language>:<path>::<name>` owner id, and the class in plain words.
#[test]
fn withheld_preview_row_names_the_function_in_plain_words() {
    let mut finding = preview_policy_finding(
        LanguageId::TypeScript,
        "source/utils/normalize.ts",
        7,
        "probe:ts",
    );
    finding.class = ExposureClass::NoStaticPath;
    finding.probe.owner = Some(crate::domain::SymbolId(
        "typescript:source/utils/normalize.ts::normalizeRequestMethod".to_string(),
    ));
    let row =
        withheld_preview_row_diagnostic(Range::default(), &[&finding], "source/utils/normalize.ts");
    assert_eq!(
        row.message,
        "preview typescript: no static test path found for `normalizeRequestMethod`, \
         not an actionable gap"
    );
    let mut weak = finding.clone();
    weak.class = ExposureClass::WeaklyExposed;
    let mixed = withheld_preview_row_diagnostic(
        Range::default(),
        &[&finding, &weak],
        "source/utils/normalize.ts",
    );
    assert_eq!(
        mixed.message,
        "preview typescript: no static test path found or weak static evidence for \
         `normalizeRequestMethod` (2 changes on this line), not an actionable gap"
    );
    assert_eq!(
        mixed.data.as_ref().and_then(|data| data.get("classes")),
        Some(&serde_json::json!(["no_static_path", "weakly_exposed"]))
    );
}

/// #15315 negative: only the preview marker absorbs a line row; the
/// static-gap marker never gains `This line:` text or `data.line`.
#[test]
fn withheld_static_gap_marker_never_absorbs_a_line_row() {
    let finding = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:p");
    let row = withheld_preview_row_diagnostic(Range::default(), &[&finding], "a.py");
    let mut gap_marker =
        withheld_static_gap_diagnostic(Range::default(), 1, &["no_static_path"], "recover", "a.py");
    let before = gap_marker.clone();
    assert!(!fold_withheld_preview_row_into_marker(
        &mut gap_marker,
        &row
    ));
    assert_eq!(gap_marker, before, "a gap marker must stay untouched");
    let mut preview_marker =
        withheld_preview_diagnostic(Range::default(), Some("python"), 1, "recover", "a.py");
    assert!(fold_withheld_preview_row_into_marker(
        &mut preview_marker,
        &row
    ));
    assert!(preview_marker.message.contains("This line: "));
}

/// #15315: the file marker is anchored on the first withheld finding, so
/// the row for that line used to stack a second Hint on the same range.
/// Every withheld-preview hint in a file must own a distinct range.
#[test]
fn withheld_preview_hints_never_share_a_range() -> Result<(), String> {
    for (language, file) in [
        (LanguageId::Python, "src/click/utils.py"),
        (LanguageId::TypeScript, "src/v4/core/util.ts"),
    ] {
        for findings in [
            vec![preview_policy_finding(language, file, 58, "probe:only")],
            vec![
                preview_policy_finding(language, file, 58, "probe:a"),
                preview_policy_finding(language, file, 58, "probe:b"),
                preview_policy_finding(language, file, 90, "probe:c"),
            ],
        ] {
            let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
            if grouped.is_empty() {
                return Err(format!("{file}: fixture must be withheld"));
            }
            for diagnostics in grouped.values() {
                let mut ranges = diagnostics
                    .iter()
                    .map(|diagnostic| {
                        (
                            diagnostic.range.start.line,
                            diagnostic.range.start.character,
                            diagnostic.range.end.line,
                            diagnostic.range.end.character,
                        )
                    })
                    .collect::<Vec<_>>();
                let total = ranges.len();
                ranges.sort_unstable();
                ranges.dedup();
                if ranges.len() != total {
                    return Err(format!(
                        "{file}: one hint per range expected: {diagnostics:?}"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// #13442: a leading-newline expression still names its first code line.
#[test]
fn withheld_preview_row_subject_skips_leading_whitespace() -> Result<(), String> {
    let mut finding = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:ws");
    finding.probe.owner = None;
    finding.probe.expression = "\n   if x > 1:\n    pass".to_string();
    let row = withheld_preview_row_diagnostic(Range::default(), &[&finding], "a.py");
    if !row.message.contains("`if x > 1:`") {
        return Err(format!("subject must be first code line: {row:?}"));
    }
    Ok(())
}

/// #13442 negatives: the full profile publishes no rows, a non-preview
/// withheld gap gets none, and rows respect the snapshot cap.
#[test]
fn withheld_preview_rows_stay_silent_and_bounded() -> Result<(), String> {
    let preview = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:p");
    if !row_diagnostics(&withheld_markers(
        LspDiagnosticProfile::Full,
        std::slice::from_ref(&preview),
    ))
    .is_empty()
    {
        return Err("full profile must not duplicate rows".to_string());
    }
    let rust = static_policy_finding("src/a.rs", 3, "probe:r", ExposureClass::NoStaticPath);
    let rust_grouped = withheld_markers(LspDiagnosticProfile::Actionable, &[rust]);
    if rust_grouped.values().flatten().count() != 1 || !row_diagnostics(&rust_grouped).is_empty() {
        return Err("Rust withheld gap keeps its single marker, no rows".to_string());
    }
    let findings = (0..MAX_WITHHELD_PREVIEW_MARKERS + 20)
        .map(|index| {
            preview_policy_finding(
                LanguageId::TypeScript,
                "src/many.ts",
                index + 1,
                &format!("probe:{index:03}"),
            )
        })
        .collect::<Vec<_>>();
    let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
    let total = grouped.values().flatten().count();
    if total != MAX_WITHHELD_PREVIEW_MARKERS {
        return Err(format!("single file markers+rows must be capped: {total}"));
    }
    let many_files = (0..MAX_WITHHELD_PREVIEW_MARKERS + 20)
        .map(|index| {
            preview_policy_finding(
                LanguageId::TypeScript,
                &format!("src/f{index:03}.ts"),
                1,
                &format!("probe:f{index:03}"),
            )
        })
        .collect::<Vec<_>>();
    let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &many_files);
    let total = grouped.values().flatten().count();
    if total != MAX_WITHHELD_PREVIEW_MARKERS {
        return Err(format!("mixed-file markers+rows must be capped: {total}"));
    }
    let mut mixed = (0..10)
        .map(|index| {
            preview_policy_finding(
                LanguageId::TypeScript,
                &format!("src/m{index:03}.ts"),
                1,
                &format!("probe:m{index:03}"),
            )
        })
        .collect::<Vec<_>>();
    mixed.extend((0..80).map(|index| {
        preview_policy_finding(
            LanguageId::TypeScript,
            "src/z.ts",
            index + 1,
            &format!("probe:z{index:03}"),
        )
    }));
    let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &mixed);
    let total = grouped.values().flatten().count();
    if total != MAX_WITHHELD_PREVIEW_MARKERS || grouped.len() != 11 {
        return Err(format!("mixed markers+rows bound: {total}"));
    }
    Ok(())
}

fn row_message_for(findings: &[Finding]) -> String {
    let refs = findings.iter().collect::<Vec<_>>();
    withheld_preview_row_diagnostic(Range::default(), &refs, "a.py").message
}

/// #13442: more than three distinct subjects on a line name three and
/// count the rest.
#[test]
fn withheld_preview_row_truncates_beyond_three_subjects() -> Result<(), String> {
    let findings = (0..5)
        .map(|index| {
            let mut finding =
                preview_policy_finding(LanguageId::Python, "a.py", 5, &format!("probe:{index}"));
            finding.probe.owner = Some(crate::domain::SymbolId(format!("fn_{index}")));
            finding
        })
        .collect::<Vec<_>>();
    let message = row_message_for(&findings);
    if !message.contains("`fn_0`, `fn_1`, `fn_2`, +2 more")
        || message.contains("fn_3")
        || !message.contains("(5 changes on this line)")
    {
        return Err(format!("truncation wrong: {message}"));
    }
    Ok(())
}

/// #13442: an unowned expression is clipped to 60 characters (counted as
/// chars, so multibyte text never splits) and an empty one falls back.
#[test]
fn withheld_preview_row_clips_expression_and_falls_back_when_empty() -> Result<(), String> {
    let mut long = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:long");
    long.probe.owner = None;
    long.probe.expression = "x".repeat(100);
    let message = row_message_for(&[long]);
    if !message.contains(&format!("`{}`", "x".repeat(60))) || message.contains(&"x".repeat(61)) {
        return Err(format!("60-char clip wrong: {message}"));
    }
    let mut multibyte = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:mb");
    multibyte.probe.owner = None;
    multibyte.probe.expression = "é".repeat(100);
    let message = row_message_for(&[multibyte]);
    if !message.contains(&format!("`{}`", "é".repeat(60))) || message.contains(&"é".repeat(61)) {
        return Err(format!("multibyte clip wrong: {message}"));
    }
    for blank in ["", "   \n  "] {
        let mut empty = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:empty");
        empty.probe.owner = None;
        empty.probe.expression = blank.to_string();
        let message = row_message_for(&[empty]);
        if !message.contains("for this changed line,") || message.contains("``") {
            return Err(format!("empty fallback wrong: {message}"));
        }
    }
    Ok(())
}

/// #13442: a Rust withheld file reserves a marker slot even though it
/// gets no rows, so a preview file's rows only spend the remainder.
#[test]
fn withheld_preview_rust_file_reserves_a_marker_slot() -> Result<(), String> {
    let mut findings = vec![static_policy_finding(
        "src/a.rs",
        3,
        "probe:r",
        ExposureClass::NoStaticPath,
    )];
    findings.extend((0..80).map(|index| {
        preview_policy_finding(
            LanguageId::Python,
            "src/z.py",
            index + 1,
            &format!("probe:z{index:03}"),
        )
    }));
    let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
    let total = grouped.values().flatten().count();
    let rows = row_diagnostics(&grouped).len();
    if grouped.len() != 2
        || total != MAX_WITHHELD_PREVIEW_MARKERS
        || rows != MAX_WITHHELD_PREVIEW_MARKERS - 2
    {
        return Err(format!(
            "Rust marker must reserve a slot: files={} total={total} rows={rows}",
            grouped.len()
        ));
    }
    Ok(())
}

/// #13442: distinct findings on one line are aggregated, not dropped.
#[test]
fn withheld_preview_same_line_findings_aggregate_into_one_row() -> Result<(), String> {
    let mut a = preview_policy_finding(LanguageId::Python, "a.py", 5, "probe:a");
    a.class = ExposureClass::NoStaticPath;
    a.probe.location.column = 2;
    let mut b = preview_policy_finding(LanguageId::Python, "a.py", 5, "probe:b");
    b.class = ExposureClass::WeaklyExposed;
    b.probe.location.column = 20;
    a.probe.owner = Some(crate::domain::SymbolId("alpha_fn".to_string()));
    b.probe.owner = Some(crate::domain::SymbolId("beta_fn".to_string()));
    // An earlier anchor finding keeps the file marker off line 5, so the
    // aggregated line keeps its own row rather than folding (#15315).
    let anchor = preview_policy_finding(LanguageId::Python, "a.py", 2, "probe:anchor");
    let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &[anchor, a, b]);
    let rows = row_diagnostics(&grouped);
    let [row] = rows.as_slice() else {
        return Err(format!("one aggregated row expected: {rows:?}"));
    };
    if !row.message.contains("2 changes on this line")
        || !row
            .message
            .contains("no static test path found or weak static evidence")
        || row.message.contains("no_static_path")
        || row.message.contains("weakly_exposed")
        || !row.message.contains("`alpha_fn`")
        || !row.message.contains("`beta_fn`")
    {
        return Err(format!("row must name count and classes: {row:?}"));
    }
    Ok(())
}

fn static_policy_finding(file: &str, line: usize, id: &str, class: ExposureClass) -> Finding {
    let mut finding = policy_finding();
    finding.id = id.to_string();
    finding.class = class;
    finding.probe.location.file = std::path::PathBuf::from(file);
    finding.probe.location.line = line;
    finding.language = Some(LanguageId::Rust);
    finding.language_status = None;
    finding.source_currentness = crate::domain::SourceCurrentness::CandidateCurrent;
    finding
}

fn owned_rust_finding(id: &str, line: usize, class: ExposureClass, owner: &str) -> Finding {
    let file = "src/lib.rs";
    let mut finding = static_policy_finding(file, line, id, class);
    finding.probe.owner = Some(crate::domain::SymbolId(format!("{file}::{owner}")));
    finding
}

/// #21967 / #19572: a closed prefix `let`, an `exposed` field that reads it,
/// and a second function's unknown — the shape `ripr check` ranks with line 11
/// leading because the field decides the prefix `let`.
fn prefix_let_exposed_field_and_other_unknown() -> Vec<Finding> {
    let mut prefix_unknown = owned_rust_finding(
        "probe:prefix-let",
        3,
        ExposureClass::StaticUnknown,
        "version",
    );
    prefix_unknown.probe.expression = "let k = a + 2;".to_string();
    prefix_unknown.probe.before = Some("let k = a + 1;".to_string());
    prefix_unknown.probe.after = Some("let k = a + 2;".to_string());
    let mut exposed =
        owned_rust_finding("probe:field-exposed", 5, ExposureClass::Exposed, "version");
    exposed.probe.family = ProbeFamily::FieldConstruction;
    exposed.probe.expression = "k: k + 1".to_string();
    let mut other_unknown = owned_rust_finding(
        "probe:other-fn",
        11,
        ExposureClass::StaticUnknown,
        "other_fn",
    );
    other_unknown.probe.expression = "let mut b = a + 2;".to_string();
    vec![prefix_unknown, exposed, other_unknown]
}

fn withheld_marker_lead_line(findings: &[Finding]) -> Result<usize, String> {
    let grouped = withheld_markers(LspDiagnosticProfile::Actionable, findings);
    let markers: Vec<_> = grouped
        .values()
        .flatten()
        .filter(|diagnostic| {
            diagnostic
                .data
                .as_ref()
                .and_then(|data| data.get("kind"))
                .and_then(|kind| kind.as_str())
                .is_some_and(|kind| kind.ends_with("_withheld"))
        })
        .collect();
    let [marker] = markers.as_slice() else {
        return Err(format!("expected one withheld marker: {markers:?}"));
    };
    usize::try_from(marker.range.start.line.saturating_add(1))
        .map_err(|err| format!("marker line out of range: {err}"))
}

/// #11798: a Rust file whose gap findings the actionable profile
/// withheld (a changed function no test calls) carries exactly one
/// passive Hint under the same governed code, in static vocabulary, with
/// the count and the `full` escape hatch and no finding identity.
#[test]
fn withheld_static_gap_findings_publish_one_passive_hint_per_file() -> Result<(), String> {
    // #21212: the marker sits on the finding `Start here` leads with, which is
    // the line no test path reaches, not the first line of the file.
    let lead = static_policy_finding("src/lib.rs", 40, "probe:lead", ExposureClass::NoStaticPath);
    let first = static_policy_finding("src/lib.rs", 7, "probe:first", ExposureClass::WeaklyExposed);
    for finding in [&lead, &first] {
        if finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, finding) {
            return Err("fixture must be withheld".to_string());
        }
    }
    let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &[lead, first]);
    let all = grouped.values().flatten().collect::<Vec<_>>();
    let [marker] = all.as_slice() else {
        return Err(format!("exactly one marker expected: {all:?}"));
    };
    if marker.severity != Some(DiagnosticSeverity::HINT)
        || marker.range.start.line != 39
        || marker.code
            != Some(NumberOrString::String(
                super::super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE.to_string(),
            ))
        || !marker
            .message
            .starts_with("ripr: 2 changed-behavior finding(s)")
        || !marker.message.contains("no static test path found")
        || !marker.message.contains("set diagnosticProfile to full")
        || !marker.message.contains("`ripr.diagnosticProfile`")
        || !marker.message.contains("ripr check")
        || marker.message.contains("preview")
    {
        return Err(format!("marker shape wrong: {marker:?}"));
    }
    let data = marker.data.as_ref().ok_or("marker carries data")?;
    if data["classes"] != serde_json::json!(["no_static_path", "weakly_exposed"])
        || data["withheld_count"] != 2
    {
        return Err(format!("marker data wrong: {data}"));
    }
    for forbidden in [
        "delivery_eligible",
        "finding_id",
        "canonical_gap_id",
        "headline_eligible",
        "preview_actionability",
        "witness",
        "verification_commands",
        "receipt_command",
    ] {
        if data.get(forbidden).is_some() {
            return Err(format!("marker must not carry {forbidden}: {data}"));
        }
    }
    Ok(())
}

/// #11798 negative controls: the full profile publishes the real
/// diagnostics (no duplicate marker), a finding that is already published
/// gets no marker, and neither does a non-current one; an `*_unknown` one
/// gets the unknown-share marker (#17414).
#[test]
fn withheld_static_gap_marker_stays_silent_for_every_other_case() {
    let withheld = static_policy_finding("src/lib.rs", 3, "probe:w", ExposureClass::NoStaticPath);
    assert!(
        withheld_markers(LspDiagnosticProfile::Full, std::slice::from_ref(&withheld)).is_empty(),
        "full profile must not duplicate the real diagnostic with a marker"
    );

    let mut published =
        static_policy_finding("src/lib.rs", 9, "probe:p", ExposureClass::WeaklyExposed);
    published.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "Price::Boundary".to_string(),
        reason: "exact boundary is not observed".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    published.related_tests.push(RelatedTest {
        name: "checks_boundary".to_string(),
        file: std::path::PathBuf::from("tests/pricing.rs"),
        line: 12,
        oracle: Some("assert_eq!(price, expected)".to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    });
    assert!(
        finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, &published),
        "fixture must be a published finding"
    );
    assert!(
        withheld_markers(LspDiagnosticProfile::Actionable, &[published]).is_empty(),
        "a finding already published gets no marker"
    );

    // #17414: a withheld `*_unknown` finding now gets the passive marker too
    // (a file whose only change ripr could not classify must not read clean),
    // with its own typed kind and wording, never the static-gap claim.
    let mut unknown = withheld.clone();
    unknown.class = ExposureClass::StaticUnknown;
    let unknown_markers = withheld_markers(LspDiagnosticProfile::Actionable, &[unknown]);
    let unknown_markers = unknown_markers.values().flatten().collect::<Vec<_>>();
    assert_eq!(unknown_markers.len(), 1, "one marker for the unknown share");
    assert!(
        unknown_markers.iter().all(|marker| {
            marker.data.as_ref().is_some_and(|data| {
                data["kind"] == "unknown_findings_withheld"
                    && data["classes"] == serde_json::json!(["static_unknown"])
            }) && marker
                .message
                .contains("could not tell from reading the code")
                && !marker.message.contains("no static test path")
        }),
        "unknown marker shape: {unknown_markers:?}"
    );

    let mut stale = withheld.clone();
    stale.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    assert!(
        withheld_markers(LspDiagnosticProfile::Actionable, &[stale]).is_empty(),
        "a non-current finding is not a live obligation"
    );

    // Positive control for the same input, so the silences above are not
    // a vacuous fixture.
    assert_eq!(
        withheld_markers(LspDiagnosticProfile::Actionable, &[withheld])
            .values()
            .flatten()
            .count(),
        1
    );
}

/// #11798: the shared per-snapshot cap bounds the static-gap markers too,
/// while the disclosure counts stay uncapped.
#[test]
fn withheld_static_gap_markers_share_the_snapshot_cap() -> Result<(), String> {
    let total = MAX_WITHHELD_PREVIEW_MARKERS + 5;
    let findings = (0..total)
        .map(|index| {
            static_policy_finding(
                &format!("src/m{index:03}.rs"),
                3,
                &format!("probe:{index:03}"),
                ExposureClass::NoStaticPath,
            )
        })
        .collect::<Vec<_>>();
    let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
    if grouped.len() != MAX_WITHHELD_PREVIEW_MARKERS {
        return Err(format!("cap not applied: {} markers", grouped.len()));
    }
    let withheld = withheld_gap_findings(LspDiagnosticProfile::Actionable, &findings);
    if withheld.len() != total {
        return Err(format!("counts must stay uncapped: {}", withheld.len()));
    }
    Ok(())
}

/// #21967: the withheld marker leads with the finding `ripr check` would,
/// using visible decisive findings for shadowing even though they are not
/// hidden candidates.
#[test]
fn withheld_marker_leads_with_unhidden_exposed_decisive_verdict() -> Result<(), String> {
    let findings = prefix_let_exposed_field_and_other_unknown();
    let exposed = &findings[1];
    if finding_is_withheld_unknown(exposed) || finding_is_withheld_gap(exposed) {
        return Err("fixture exposed finding must never feed the withheld marker".to_string());
    }
    for finding in [&findings[0], &findings[2]] {
        if finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, finding) {
            return Err("fixture unknown findings must be withheld".to_string());
        }
    }
    let lead_line = withheld_marker_lead_line(&findings)?;
    if lead_line != 11 {
        return Err(format!(
            "withheld marker must anchor on line 11, not shadowed line 3: got {lead_line}"
        ));
    }
    let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
    let message = grouped
        .values()
        .flatten()
        .next()
        .map(|marker| marker.message.as_str())
        .ok_or("marker message")?;
    if !message.ends_with(super::WITHHELD_LEAD_LINE_NOTE) {
        return Err(format!(
            "marker must name the lead line among withheld: {message}"
        ));
    }
    Ok(())
}

/// #21967 control: without a decisive sibling, the earliest withheld unknown
/// still leads the marker.
#[test]
fn withheld_marker_keeps_earliest_unknown_without_decisive_shadow() -> Result<(), String> {
    let mut findings = prefix_let_exposed_field_and_other_unknown();
    findings.remove(1);
    let lead_line = withheld_marker_lead_line(&findings)?;
    if lead_line != 3 {
        return Err(format!(
            "without shadowing, line 3 must lead: got {lead_line}"
        ));
    }
    Ok(())
}

/// #21967 control: a decisive verdict on another owner does not demote the
/// prefix `let` unknown among the withheld findings.
#[test]
fn withheld_marker_keeps_prefix_unknown_when_exposed_is_different_owner() -> Result<(), String> {
    let mut findings = prefix_let_exposed_field_and_other_unknown();
    let other = owned_rust_finding(
        "probe:other-exposed",
        9,
        ExposureClass::Exposed,
        "unrelated",
    );
    findings[1] = other;
    let lead_line = withheld_marker_lead_line(&findings)?;
    if lead_line != 3 {
        return Err(format!(
            "unrelated owner must not shadow prefix let: got {lead_line}"
        ));
    }
    Ok(())
}

/// #21967 control: when every withheld unknown is shadowed, the marker still
/// names the best remaining withheld candidate (here the other function).
#[test]
fn withheld_marker_skips_fully_shadowed_unknowns() -> Result<(), String> {
    let findings = prefix_let_exposed_field_and_other_unknown();
    let withheld: Vec<&Finding> = findings
        .iter()
        .filter(|finding| !finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, finding))
        .collect();
    let ranking: Vec<&Finding> = findings.iter().collect();
    let lead = crate::output::human::lead_finding_with_ranking_context(
        &withheld,
        &ranking,
        Path::new("/workspace"),
        &crate::config::RiprConfig::default(),
    )
    .ok_or("expected a lead among withheld findings")?;
    if lead.id != "probe:other-fn" {
        return Err(format!("expected the other function unknown: {}", lead.id));
    }
    Ok(())
}

/// A finding without a language labels the marker `preview-language`, not
/// "preview preview-language".
#[test]
fn withheld_preview_marker_language_fallback_has_no_doubled_preview() {
    let unlabeled = withheld_preview_diagnostic(Range::default(), None, 2, "recover", "src/a.py");
    assert_eq!(
        unlabeled.message,
        "preview: 2 preview-language finding(s) not shown in the editor; recover"
    );
    let labeled =
        withheld_preview_diagnostic(Range::default(), Some("python"), 2, "recover", "src/a.py");
    assert_eq!(
        labeled.message,
        "preview: 2 preview python finding(s) not shown in the editor; recover"
    );
}

#[test]
fn finding_span_width_uses_negotiated_encoding_end_to_end() -> Result<(), String> {
    // "café" is 4 UTF-16 code units, 4 UTF-32 scalars, and 5 UTF-8 bytes.
    let mut finding = policy_finding();
    finding.probe.expression = "café".to_string();
    finding.probe.location.column = 1;

    let width_for = |encoding: &PositionEncodingKind| -> Result<u32, String> {
        let grouped = finding_diagnostics_by_uri_with_profile(
            Path::new("/workspace"),
            std::slice::from_ref(&finding),
            &SeverityConfig::default(),
            true,
            FindingDiagnosticProjection::new(
                LspDiagnosticProfile::Full,
                encoding,
                &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
            ),
        )?;
        let diagnostic = grouped
            .values()
            .flatten()
            .next()
            .ok_or_else(|| "expected a finding diagnostic".to_string())?;
        Ok(diagnostic.range.end.character - diagnostic.range.start.character)
    };

    if width_for(&PositionEncodingKind::UTF8)? != 5 {
        return Err("UTF-8 client did not receive a byte-width finding span".to_string());
    }
    if width_for(&PositionEncodingKind::UTF16)? != 4 {
        return Err("UTF-16 finding span width regressed".to_string());
    }
    if width_for(&PositionEncodingKind::UTF32)? != 4 {
        return Err("UTF-32 client did not receive a scalar-width finding span".to_string());
    }
    Ok(())
}

// Test 1: WeaklyExposed + static_limit_kind=Some → advisory → INFORMATION (never WARNING).
#[test]
fn no_warning_for_finding_with_static_limit() -> Result<(), String> {
    let mut finding = policy_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.static_limit_kind = Some(StaticLimitKind::DynamicDispatch);

    if !finding_is_advisory(&finding) {
        return Err("expected finding_is_advisory=true for static_limit_kind".to_string());
    }

    // Simulate the workspace assembly policy: get base severity then clamp if advisory.
    let config = SeverityConfig::default();
    let base_severity = lsp_severity(config.for_exposure(&finding.class));
    // The base for WeaklyExposed is WARNING by default config.
    if base_severity != Some(DiagnosticSeverity::WARNING) {
        return Err(format!(
            "expected base severity to be WARNING (to validate the clamp), got {base_severity:?}"
        ));
    }
    // Policy clamp: advisory → INFORMATION.
    let clamped = if finding_is_advisory(&finding) {
        Some(DiagnosticSeverity::INFORMATION)
    } else {
        base_severity
    };
    if clamped != Some(DiagnosticSeverity::INFORMATION) {
        return Err(format!(
            "expected clamped severity=INFORMATION, got {clamped:?}"
        ));
    }
    Ok(())
}

// Test 2: WeaklyExposed + language_status=Preview → advisory → INFORMATION (never WARNING).
#[test]
fn no_warning_for_preview_finding() -> Result<(), String> {
    let mut finding = policy_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.language_status = Some(LanguageStatus::Preview);

    if !finding_is_advisory(&finding) {
        return Err("expected finding_is_advisory=true for preview language_status".to_string());
    }

    let config = SeverityConfig::default();
    let base_severity = lsp_severity(config.for_exposure(&finding.class));
    let clamped = if finding_is_advisory(&finding) {
        Some(DiagnosticSeverity::INFORMATION)
    } else {
        base_severity
    };
    if clamped != Some(DiagnosticSeverity::INFORMATION) {
        return Err(format!(
            "expected INFORMATION for preview finding, got {clamped:?}"
        ));
    }
    Ok(())
}

// Test 3: complete packet (repairable + verification_commands + receipt_command) → WARNING;
//         missing verify or receipt → INFORMATION.
#[test]
fn warning_only_when_gap_record_has_complete_packet() -> Result<(), String> {
    // Complete packet → WARNING.
    let complete = complete_gap_record();
    let severity = gap_record_diagnostic_severity(&complete);
    if severity != DiagnosticSeverity::WARNING {
        return Err(format!(
            "expected WARNING for complete packet, got {severity:?}"
        ));
    }

    // Missing verification_commands → INFORMATION.
    let mut no_verify = complete.clone();
    no_verify.verification_commands = Vec::new();
    let severity = gap_record_diagnostic_severity(&no_verify);
    if severity != DiagnosticSeverity::INFORMATION {
        return Err(format!(
            "expected INFORMATION when verification_commands empty, got {severity:?}"
        ));
    }

    for invalid_commands in [
        vec![" \t ".to_string()],
        vec!["cargo test".to_string(), "  ".to_string()],
    ] {
        let mut blank_verify = complete.clone();
        blank_verify.verification_commands = invalid_commands;
        let severity = gap_record_diagnostic_severity(&blank_verify);
        if severity != DiagnosticSeverity::INFORMATION {
            return Err(format!(
                "expected INFORMATION for blank verification display, got {severity:?}"
            ));
        }
    }

    // Missing receipt_command → INFORMATION.
    let mut no_receipt = complete.clone();
    no_receipt.receipt_command = None;
    let severity = gap_record_diagnostic_severity(&no_receipt);
    if severity != DiagnosticSeverity::INFORMATION {
        return Err(format!(
            "expected INFORMATION when receipt_command missing, got {severity:?}"
        ));
    }

    let mut blank_receipt = complete.clone();
    blank_receipt.receipt_command = Some(" \t ".to_string());
    let severity = gap_record_diagnostic_severity(&blank_receipt);
    if severity != DiagnosticSeverity::INFORMATION {
        return Err(format!(
            "expected INFORMATION for blank receipt display, got {severity:?}"
        ));
    }

    // Not repairable → INFORMATION.
    let mut not_repairable = complete.clone();
    not_repairable.repairability = "inspect_only".to_string();
    let severity = gap_record_diagnostic_severity(&not_repairable);
    if severity != DiagnosticSeverity::INFORMATION {
        return Err(format!(
            "expected INFORMATION when not repairable, got {severity:?}"
        ));
    }

    Ok(())
}

// Test 4: complete packet but language_status="preview" → advisory → INFORMATION.
#[test]
fn no_warning_for_preview_gap_record() -> Result<(), String> {
    let mut record = complete_gap_record();
    record.language_status = "preview".to_string();

    if !gap_record_is_advisory(&record) {
        return Err("expected gap_record_is_advisory=true for language_status=preview".to_string());
    }
    let severity = gap_record_diagnostic_severity(&record);
    if severity != DiagnosticSeverity::INFORMATION {
        return Err(format!(
            "expected INFORMATION for preview gap record, got {severity:?}"
        ));
    }
    Ok(())
}

// Test 5: complete packet but static_limit_kind=Some → advisory → INFORMATION.
#[test]
fn no_warning_for_static_limit_gap_record() -> Result<(), String> {
    let mut record = complete_gap_record();
    record.static_limit_kind = Some("dynamic_dispatch".to_string());

    if !gap_record_is_advisory(&record) {
        return Err(
            "expected gap_record_is_advisory=true for static_limit_kind present".to_string(),
        );
    }
    let severity = gap_record_diagnostic_severity(&record);
    if severity != DiagnosticSeverity::INFORMATION {
        return Err(format!(
            "expected INFORMATION for static-limit gap record, got {severity:?}"
        ));
    }
    Ok(())
}

// Test 6: snapshot with static_limit finding (run_status != "full") → finding WARNING
//         would be downgraded to INFORMATION.
//
// Asserts: snapshot_run_status returns "limited" when a finding carries
// static_limit_kind, and the workspace assembly downgrades WARNING→INFORMATION.
// The assembly logic is: if !is_full_run && severity==WARNING → INFORMATION.
#[test]
fn limited_run_downgrades_finding_warnings() -> Result<(), String> {
    let mut finding = policy_finding();
    finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);

    // Confirm run status is "limited" when finding has a static limit.
    let run_status = derive_run_status(&[finding.clone()], &[], &[], false, false, &[]);
    if run_status != "limited" {
        return Err(format!(
            "expected run_status=limited for finding with static_limit_kind, got {run_status}"
        ));
    }

    let is_full_run = run_status == "full";

    // Simulate the workspace assembly downgrade: get base severity, apply
    // limited-run downgrade.
    let config = SeverityConfig::default();
    // Use a non-advisory finding to isolate the limited-run downgrade from
    // the advisory clamp. Remove static_limit_kind for the severity check.
    let mut non_advisory = policy_finding();
    non_advisory.class = ExposureClass::WeaklyExposed;
    let base_severity = lsp_severity(config.for_exposure(&non_advisory.class));
    if base_severity != Some(DiagnosticSeverity::WARNING) {
        return Err(format!(
            "expected base severity WARNING for WeaklyExposed (to prove downgrade), got {base_severity:?}"
        ));
    }
    let final_severity = if !is_full_run && base_severity == Some(DiagnosticSeverity::WARNING) {
        Some(DiagnosticSeverity::INFORMATION)
    } else {
        base_severity
    };
    if final_severity != Some(DiagnosticSeverity::INFORMATION) {
        return Err(format!(
            "expected INFORMATION after limited-run downgrade, got {final_severity:?}"
        ));
    }
    Ok(())
}

#[test]
fn limited_preview_run_projects_preview_gap_records() -> Result<(), String> {
    let mut finding = policy_finding();
    finding.language_status = Some(LanguageStatus::Preview);
    finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
    let mut record = complete_gap_record();
    record.language_status = "preview".to_string();
    record.language = "typescript".to_string();

    let run_status = derive_run_status(&[finding.clone()], &[], &[], false, false, &[]);
    if run_status != "limited" {
        return Err(format!(
            "expected preview static limitation to produce limited status, got {run_status}"
        ));
    }
    if !should_project_gap_records(
        run_status,
        &[finding],
        &[],
        &[ComponentOutcome::complete(AnalysisComponent::Diff)],
        Some(std::slice::from_ref(&record)),
    ) {
        return Err(
            "preview gap records should remain visible in a limited preview run".to_string(),
        );
    }
    Ok(())
}

#[test]
fn limited_stable_run_suppresses_gap_records() -> Result<(), String> {
    let mut finding = policy_finding();
    finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
    let record = complete_gap_record();
    let run_status = derive_run_status(&[finding.clone()], &[], &[], false, false, &[]);
    if should_project_gap_records(
        run_status,
        &[finding],
        &[],
        &[ComponentOutcome::complete(AnalysisComponent::Diff)],
        Some(std::slice::from_ref(&record)),
    ) {
        return Err("stable/static-limited gap records must remain suppressed".to_string());
    }
    Ok(())
}

#[test]
fn degraded_preview_run_suppresses_gap_records() -> Result<(), String> {
    let mut finding = policy_finding();
    finding.language_status = Some(LanguageStatus::Preview);
    finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
    let mut record = complete_gap_record();
    record.language_status = "preview".to_string();
    record.language = "typescript".to_string();
    let run_status = derive_run_status(&[finding.clone()], &[], &[], false, false, &[]);
    let degraded = ComponentOutcome::failed(
        AnalysisComponent::SeamInventory,
        "seam_inventory_failed",
        "test degradation",
        true,
        "retry ripr.refreshDiagnostics",
    );
    if should_project_gap_records(
        run_status,
        &[finding],
        &[],
        &[degraded],
        Some(std::slice::from_ref(&record)),
    ) {
        return Err("operationally degraded preview runs must suppress gap records".to_string());
    }
    Ok(())
}

#[test]
fn gap_projection_policy_is_fail_closed_for_missing_or_mixed_preview_evidence() -> Result<(), String>
{
    let complete = ComponentOutcome::complete(AnalysisComponent::Diff);
    let record = complete_gap_record();
    let preview_record = {
        let mut record = record.clone();
        record.language = "typescript".to_string();
        record.language_status = "preview".to_string();
        record
    };
    let mut preview_finding = policy_finding();
    preview_finding.language_status = Some(LanguageStatus::Preview);
    preview_finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);

    if should_project_gap_records("full", &[], &[], std::slice::from_ref(&complete), None)
        || should_project_gap_records("full", &[], &[], std::slice::from_ref(&complete), Some(&[]))
        || !should_project_gap_records(
            "full",
            &[],
            &[],
            std::slice::from_ref(&complete),
            Some(std::slice::from_ref(&record)),
        )
    {
        return Err("full-run projection must require a non-empty ledger".to_string());
    }
    if should_project_gap_records("stale", &[], &[], std::slice::from_ref(&complete), None)
        || should_project_gap_records("limited", &[], &[], std::slice::from_ref(&complete), None)
        || should_project_gap_records(
            "limited",
            &[preview_finding.clone()],
            &[],
            std::slice::from_ref(&complete),
            Some(&[]),
        )
        || should_project_gap_records(
            "limited",
            &[preview_finding.clone()],
            &[],
            std::slice::from_ref(&complete),
            Some(std::slice::from_ref(&record)),
        )
        || !should_project_gap_records(
            "limited",
            &[preview_finding.clone()],
            &[],
            std::slice::from_ref(&complete),
            Some(std::slice::from_ref(&preview_record)),
        )
    {
        return Err("limited projection must require preview-only, non-empty records".to_string());
    }

    let mut stable_finding = policy_finding();
    stable_finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
    if should_project_gap_records(
        "limited",
        &[preview_finding, stable_finding],
        &[],
        &[complete],
        Some(std::slice::from_ref(&preview_record)),
    ) {
        return Err("mixed preview and non-preview limitations must remain suppressed".to_string());
    }
    Ok(())
}

// Test 7: stale/limited snapshot → gap-record diagnostics suppressed entirely.
//
// Asserts: snapshot_run_status returns "stale" for a StaleArtifact rejection,
// and "cache_limited" for other rejections, both of which are not "full".
// When !is_full_run, the workspace assembly skips gap-record diagnostics.
#[test]
fn stale_run_suppresses_gap_record_diagnostics() -> Result<(), String> {
    // StaleArtifact rejection → run_status "stale" → not full → suppress gap records.
    let stale_rejections = vec![GapArtifactRejection::StaleArtifact];
    let run_status = derive_run_status(&[], &stale_rejections, &[], false, false, &[]);
    if run_status != "stale" {
        return Err(format!(
            "expected run_status=stale for StaleArtifact rejection, got {run_status}"
        ));
    }
    if run_status == "full" {
        return Err("stale run must not be treated as full".to_string());
    }

    // cache_limited rejection → also not full → suppress gap records.
    let cache_rejections = vec![GapArtifactRejection::WrongRoot("other-root".to_string())];
    let run_status = derive_run_status(&[], &cache_rejections, &[], false, false, &[]);
    if run_status != "cache_limited" {
        return Err(format!(
            "expected run_status=cache_limited for non-stale rejection, got {run_status}"
        ));
    }
    if run_status == "full" {
        return Err("cache_limited run must not be treated as full".to_string());
    }

    // Confirm the suppression decision: gap records are only emitted when is_full_run.
    // Here we verify the boolean gate directly.
    let would_emit = run_status == "full";
    if would_emit {
        return Err("gap records must not be emitted for non-full run".to_string());
    }
    Ok(())
}

// Test 8 (RIPR-PROP-0019, #1999): a `limited_partial_scope` snapshot is a
// limited-family run status, never "full" — finding WARNINGs downgrade and
// gap-record diagnostics suppress exactly like the other limited states.
// Stale/cache_limited rejections still dominate the partial state.
#[test]
fn partial_scope_run_status_is_limited_family_and_never_full() -> Result<(), String> {
    let run_status = derive_run_status(&[], &[], &[], false, true, &[]);
    if run_status != "limited_partial_scope" {
        return Err(format!(
            "expected run_status=limited_partial_scope for a partial partition, got {run_status}"
        ));
    }
    if run_status == "full" {
        return Err("partial run must not be treated as full".to_string());
    }

    // A partial scope also dominates per-finding static limitations in the
    // derivation, matching workspace-status precedence.
    let mut finding = policy_finding();
    finding.static_limit_kind = Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved);
    let run_status = derive_run_status(&[finding], &[], &[], false, true, &[]);
    if run_status != "limited_partial_scope" {
        return Err(format!(
            "partial scope must dominate per-finding static limitations, got {run_status}"
        ));
    }

    // Stale and cache_limited rejections still outrank the partial state.
    let stale = derive_run_status(
        &[],
        &[GapArtifactRejection::StaleArtifact],
        &[],
        false,
        true,
        &[],
    );
    if stale != "stale" {
        return Err(format!("stale must dominate partial scope, got {stale}"));
    }
    let cache_limited = derive_run_status(
        &[],
        &[GapArtifactRejection::WrongRoot("other-root".to_string())],
        &[],
        false,
        true,
        &[],
    );
    if cache_limited != "cache_limited" {
        return Err(format!(
            "cache_limited must dominate partial scope, got {cache_limited}"
        ));
    }

    // The suppression decision treats the partial run like the limited family.
    let would_emit_gap_records = run_status == "full";
    if would_emit_gap_records {
        return Err("gap records must not be emitted for a partial run".to_string());
    }
    Ok(())
}

#[test]
fn derive_run_status_marks_degraded_component_run_limited() -> Result<(), String> {
    // RIPR-SPEC-0141 (#1997): a degraded optional component makes the
    // shared run status `limited` — never a silent `full` — while the
    // existing precedence (stale, cache_limited, partial scope, static
    // limits) is unchanged.
    let degraded = vec![ComponentOutcome::failed(
        AnalysisComponent::SeamInventory,
        "seam_inventory_failed",
        "walk failed",
        true,
        "retry ripr.refreshDiagnostics",
    )];
    let run_status = derive_run_status(&[], &[], &[], false, false, &degraded);
    if run_status != "limited" {
        return Err(format!(
            "expected run_status=limited for a degraded component, got {run_status}"
        ));
    }
    // Degradation dominates the interactive deferral disclosure.
    let run_status = derive_run_status(&[], &[], &[], true, false, &degraded);
    if run_status != "limited" {
        return Err(format!(
            "degradation must dominate seams_deferred, got {run_status}"
        ));
    }
    // Stale and cache_limited rejections still outrank component state.
    let stale = derive_run_status(
        &[],
        &[GapArtifactRejection::StaleArtifact],
        &[],
        false,
        false,
        &degraded,
    );
    if stale != "stale" {
        return Err(format!("stale must dominate degradation, got {stale}"));
    }
    // Non-degraded disclosed states never limit the run.
    let disclosed = vec![
        ComponentOutcome::complete(AnalysisComponent::Diff),
        ComponentOutcome::deferred(
            AnalysisComponent::SeamInventory,
            "interactive_refresh_deferral",
            "run ripr.refreshDiagnostics for the full spot inventory",
        ),
        ComponentOutcome::unavailable_recoverable(
            AnalysisComponent::SeamInventory,
            "seam_diagnostics_not_enabled",
            "repo-wide spot diagnostics require the full diagnostic profile (current: actionable)",
            "set [lsp] diagnostic_profile = \"full\" in ripr.toml, then run `ripr: Refresh Full Analysis` (`ripr.refresh`)",
        ),
    ];
    let run_status = derive_run_status(&[], &[], &[], false, false, &disclosed);
    if run_status != "full" {
        return Err(format!(
            "complete/deferred/unavailable outcomes must keep a full run, got {run_status}"
        ));
    }
    let run_status = derive_run_status(&[], &[], &[], true, false, &disclosed);
    if run_status != "seams_deferred" {
        return Err(format!(
            "deferred seam inventory without degradation must stay seams_deferred, got {run_status}"
        ));
    }
    Ok(())
}

/// #17338: finding severity does not depend on the seam inventory. The same
/// finding must keep one severity on an interactive open/save (seam inventory
/// deferred) and after an explicit refresh (inventory complete, unavailable or
/// degraded), while every other limitation still downgrades it.
#[test]
fn finding_severity_ignores_seam_inventory_state() -> Result<(), String> {
    let diff = ComponentOutcome::complete(AnalysisComponent::Diff);
    let seam_states = [
        (
            "deferred",
            true,
            ComponentOutcome::deferred(
                AnalysisComponent::SeamInventory,
                "interactive_refresh_deferral",
                "run ripr.refreshDiagnostics for the full spot inventory",
            ),
        ),
        (
            "complete",
            false,
            ComponentOutcome::complete(AnalysisComponent::SeamInventory),
        ),
        (
            "failed",
            false,
            ComponentOutcome::failed(
                AnalysisComponent::SeamInventory,
                "seam_inventory_failed",
                "walk failed",
                true,
                "retry ripr.refreshDiagnostics",
            ),
        ),
    ];
    for (label, deferred, seam) in seam_states {
        let outcomes = vec![diff.clone(), seam];
        if !finding_severity_run_is_full(&[], &[], &[], false, &outcomes, None) {
            return Err(format!(
                "seam inventory {label} must not downgrade finding severity"
            ));
        }
        // The disclosed run status is unchanged: only finding severity
        // stops reading the seam component.
        let disclosed = derive_run_status(&[], &[], &[], deferred, false, &outcomes);
        if label != "complete" && disclosed == "full" {
            return Err(format!(
                "seam inventory {label} must still be disclosed as a non-full run"
            ));
        }
    }

    // Discriminating controls: limitations of the diff-scoped evidence still
    // downgrade finding severity.
    let mut limited = policy_finding();
    limited.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
    if finding_severity_run_is_full(
        &[limited],
        &[],
        &[],
        false,
        std::slice::from_ref(&diff),
        None,
    ) {
        return Err("a static-limit finding must keep the limited downgrade".to_string());
    }
    if finding_severity_run_is_full(&[], &[], &[], true, std::slice::from_ref(&diff), None) {
        return Err("a partial-scope run must keep the limited downgrade".to_string());
    }
    if finding_severity_run_is_full(
        &[],
        &[GapArtifactRejection::StaleArtifact],
        &[],
        false,
        std::slice::from_ref(&diff),
        None,
    ) {
        return Err("a stale gap artifact must keep the limited downgrade".to_string());
    }
    let ledger_failed = ComponentOutcome::failed(
        AnalysisComponent::GapLedger,
        "gap_ledger_unusable",
        "ledger failed",
        true,
        "run ripr check",
    );
    if finding_severity_run_is_full(&[], &[], &[], false, &[diff, ledger_failed], None) {
        return Err("a degraded non-seam component must keep the limited downgrade".to_string());
    }
    Ok(())
}

/// #13636: the snapshot's promise that a full refresh brings repair
/// spots back holds only where the full refresh builds the inventory.
#[test]
fn seam_inventory_on_full_refresh_follows_the_inventory_gate() {
    assert!(!seam_inventory_enabled(&LspAnalysisConfig::default()));
    let mut full = LspAnalysisConfig {
        diagnostic_profile: LspDiagnosticProfile::Full,
        ..LspAnalysisConfig::default()
    };
    full.repo_config.languages.enabled = vec![LanguageId::Rust];
    assert!(seam_inventory_enabled(&full));
    let mut seams_off = full.clone();
    seams_off.enable_seam_diagnostics = false;
    assert!(!seam_inventory_enabled(&seams_off));
    let mut rust_off = full.clone();
    rust_off.repo_config.languages.enabled = vec![LanguageId::TypeScript];
    assert!(!seam_inventory_enabled(&rust_off));
}

#[test]
fn seam_inventory_status_prose_uses_plain_words() -> Result<(), String> {
    let features = crate::lsp::client_features::ClientFeatureProfile::unsupported();
    let mut rust_off = LspAnalysisConfig {
        diagnostic_profile: LspDiagnosticProfile::Full,
        ..LspAnalysisConfig::default()
    };
    rust_off.repo_config.languages.enabled = vec![LanguageId::TypeScript];
    let configs = [
        LspAnalysisConfig::default(),
        LspAnalysisConfig {
            diagnostic_profile: LspDiagnosticProfile::Full,
            enable_seam_diagnostics: false,
            ..LspAnalysisConfig::default()
        },
        rust_off,
        LspAnalysisConfig {
            session_options: Some(serde_json::json!({ "diagnosticProfile": "actionable" })),
            ..LspAnalysisConfig::default()
        },
    ];
    let mut checked = 0;
    for config in &configs {
        let payload =
            seam_inventory_not_enabled_outcome(config).status_payload(Some("s:g"), &features);
        for field in ["message", "recovery"] {
            let text = payload[field].as_str().unwrap_or_default();
            if text.is_empty() {
                return Err(format!("status payload lost its {field}: {payload}"));
            }
            let hits = crate::lsp::tests::jargon_words(text);
            if !hits.is_empty() {
                return Err(format!("jargon {hits:?} in status {field}: {text}"));
            }
            checked += 1;
        }
    }
    // Positive control: the scanner flags prose but not the config key.
    assert_eq!(
        crate::lsp::tests::jargon_words("the seam is a Discriminator"),
        ["seam", "Discriminator"]
    );
    assert!(crate::lsp::tests::jargon_words("set seam_diagnostics = true").is_empty());
    assert_eq!(checked, 8);
    Ok(())
}

// Test 9 (#6001): the `seam_diagnostics_not_enabled` outcome must carry
// the concrete enable route on the wire. The default `actionable` profile
// makes this the default-session state, and a `recovery: null` gives an
// agent consumer no path to the switch.
#[test]
fn seam_not_enabled_outcome_names_the_enable_route() -> Result<(), String> {
    // Default profile: the recovery names the profile switch and the
    // message names the current profile, so the agent can see it is not
    // "full".
    let outcome = seam_inventory_not_enabled_outcome(&LspAnalysisConfig::default());
    let payload = outcome.status_payload(
        Some("snapshot:1"),
        &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
    );
    if payload["state"].as_str() != Some("unavailable")
        || payload["kind"].as_str() != Some("seam_diagnostics_not_enabled")
    {
        return Err(format!("unexpected seam payload: {payload}"));
    }
    let Some(recovery) = payload["recovery"].as_str() else {
        return Err(format!(
            "seam_diagnostics_not_enabled must carry a recovery route: {payload}"
        ));
    };
    if !recovery.contains("diagnostic_profile = \"full\"") || !recovery.contains("ripr.refresh") {
        return Err(format!(
            "default-profile recovery must name the enable route: {recovery}"
        ));
    }
    // #17338: the built-in default also names the VS Code setting, which is
    // where an editor user changes it.
    if !recovery.contains("VS Code setting ripr.diagnosticProfile") {
        return Err(format!(
            "default-profile recovery must name the VS Code setting: {recovery}"
        ));
    }
    // An explicit ripr.toml value is the controlling layer: name only it.
    let repo_profile = LspAnalysisConfig {
        repo_config: crate::config::tests_only_parse(
            "[lsp]\ndiagnostic_profile = \"actionable\"\n",
        )?,
        ..LspAnalysisConfig::default()
    };
    let repo_recovery = seam_inventory_not_enabled_outcome(&repo_profile).status_payload(
        Some("snapshot:1"),
        &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
    )["recovery"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if repo_recovery
        != "set [lsp] diagnostic_profile = \"full\" in ripr.toml, then run `ripr: Refresh Full Analysis` (`ripr.refresh`)"
    {
        return Err(format!(
            "a ripr.toml profile must route to ripr.toml only: {repo_recovery}"
        ));
    }
    if payload["message"].as_str()
        != Some(
            "repo-wide spot diagnostics require the full diagnostic profile (current: actionable)",
        )
    {
        return Err(format!(
            "message must name the current profile so the agent sees it is not full: {payload}"
        ));
    }
    if outcome.is_degraded() {
        return Err("a not-enabled seam inventory must stay non-degraded".to_string());
    }

    // Full profile with the flag explicitly off: the recovery names the
    // flag switch instead, not the profile.
    let config = LspAnalysisConfig {
        diagnostic_profile: LspDiagnosticProfile::Full,
        enable_seam_diagnostics: false,
        ..LspAnalysisConfig::default()
    };
    let payload = seam_inventory_not_enabled_outcome(&config).status_payload(
        Some("s:2"),
        &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
    );
    let recovery = payload["recovery"].as_str().unwrap_or_default();
    if !recovery.contains("seam_diagnostics = true") {
        return Err(format!(
            "flag-disabled recovery must name the flag switch: {recovery}"
        ));
    }

    // Full profile, flag on, Rust disabled: the recovery names the
    // language switch. (A change here must keep some recovery string on
    // the wire — every branch of this outcome is recoverable.)
    let mut config = LspAnalysisConfig {
        diagnostic_profile: LspDiagnosticProfile::Full,
        ..LspAnalysisConfig::default()
    };
    config.repo_config.languages.enabled = vec![LanguageId::TypeScript];
    let payload = seam_inventory_not_enabled_outcome(&config).status_payload(
        Some("s:3"),
        &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
    );
    let recovery = payload["recovery"].as_str().unwrap_or_default();
    if !recovery.contains("rust") {
        return Err(format!(
            "rust-disabled recovery must name the language switch: {recovery}"
        ));
    }

    // A session override (editor setting / initialization option) ranks
    // above ripr.toml, so the recovery must name the session route: a
    // repository edit could not lift the override (#6853 review).
    let config = LspAnalysisConfig {
        session_options: Some(serde_json::json!({ "diagnosticProfile": "actionable" })),
        ..LspAnalysisConfig::default()
    };
    let payload = seam_inventory_not_enabled_outcome(&config).status_payload(
        Some("s:4"),
        &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
    );
    let recovery = payload["recovery"].as_str().unwrap_or_default();
    if !recovery.contains("session setting") || !recovery.contains("ripr.diagnosticProfile") {
        return Err(format!(
            "session-override recovery must name the session route: {recovery}"
        ));
    }
    let Some(message) = payload["message"].as_str() else {
        return Err(format!(
            "message must name the blocking condition: {payload}"
        ));
    };
    if !message.contains("session setting") {
        return Err(format!(
            "message must attribute the override to the session layer: {message}"
        ));
    }

    // The flag has the same session layering: a session-disabled
    // seamDiagnostics under the full profile must route to the session
    // setting, not ripr.toml (#6853 review).
    let config = LspAnalysisConfig {
        diagnostic_profile: LspDiagnosticProfile::Full,
        enable_seam_diagnostics: false,
        session_options: Some(serde_json::json!({ "seamDiagnostics": false })),
        ..LspAnalysisConfig::default()
    };
    let payload = seam_inventory_not_enabled_outcome(&config).status_payload(
        Some("s:5"),
        &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
    );
    let recovery = payload["recovery"].as_str().unwrap_or_default();
    if !recovery.contains("session setting") || !recovery.contains("ripr.seamDiagnostics") {
        return Err(format!(
            "session seam override recovery must name the session route: {recovery}"
        ));
    }
    Ok(())
}

/// #17602: `exposed = "off"` publishes no diagnostic for an exposed finding
/// under the full profile; a diagnostic without a severity would read as an
/// error in editor clients. The default severity still publishes it.
#[test]
fn full_profile_omits_an_exposed_finding_configured_off() -> Result<(), String> {
    let mut finding = policy_finding();
    finding.class = ExposureClass::Exposed;
    let publish = |severity: &SeverityConfig| {
        finding_diagnostics_by_uri_with_profile(
            Path::new("/workspace"),
            std::slice::from_ref(&finding),
            severity,
            true,
            FindingDiagnosticProjection::new(
                LspDiagnosticProfile::Full,
                &PositionEncodingKind::UTF16,
                &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
            ),
        )
    };
    let default = publish(&SeverityConfig::default())?;
    let published = default.values().flatten().count();
    if published != 1 {
        return Err(format!(
            "control: default severity published {published} diagnostics"
        ));
    }
    let mut off = SeverityConfig::default();
    off.findings.exposed = crate::config::ConfigSeverity::Off;
    let grouped = publish(&off)?;
    if grouped.values().flatten().count() != 0 {
        return Err(format!(
            "exposed configured off still published: {grouped:?}"
        ));
    }
    Ok(())
}
