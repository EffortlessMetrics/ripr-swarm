#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{StageRow, evidence_stage_rows, stage_rows_agent_line, stage_rows_json};
use crate::domain::{
    ActivationEvidence, Confidence, ConfidenceCap, DeltaKind, ExposureClass, Finding, OracleKind,
    OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RelatedTestMiss, RelatedTestRole,
    RevealEvidence, RiprEvidence, SourceLocation, StageEvidence, StageState,
};
use std::path::PathBuf;

fn stage(state: StageState, confidence: Confidence) -> StageEvidence {
    StageEvidence::new(state, confidence, "fixture summary")
}

fn finding() -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_lib_rs:1:predicate".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:1:predicate".to_string()),
            family: ProbeFamily::Predicate,
            location: SourceLocation::new("src/lib.rs", 1, 1),
            owner: None,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "expr".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: stage(StageState::Yes, Confidence::Medium),
            infect: stage(StageState::Weak, Confidence::Medium),
            propagate: stage(StageState::Yes, Confidence::Medium),
            reveal: RevealEvidence {
                observe: stage(StageState::Yes, Confidence::Medium),
                discriminate: stage(StageState::Yes, Confidence::Medium),
            },
        },
        confidence: 0.5,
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

fn related(name: &str, miss: Option<RelatedTestMiss>, contributing: bool) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/pricing.rs"),
        line: 12,
        oracle: Some("assert_eq!(total, 90);".to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss,
        role: if contributing {
            RelatedTestRole::Contributing
        } else {
            RelatedTestRole::ExaminedOnly
        },
        miss_support: None,
    }
}

#[test]
fn rows_project_the_five_stages_in_evidence_order() {
    let mut finding = finding();
    finding.ripr = RiprEvidence {
        reach: stage(StageState::Yes, Confidence::Medium),
        infect: stage(StageState::Weak, Confidence::Medium),
        propagate: stage(StageState::Yes, Confidence::High),
        reveal: RevealEvidence {
            observe: stage(StageState::Yes, Confidence::Medium),
            discriminate: stage(StageState::No, Confidence::High),
        },
    };
    let rows = evidence_stage_rows(&finding);
    let names = rows.iter().map(|row| row.stage).collect::<Vec<_>>();
    assert_eq!(
        names,
        ["reach", "infect", "propagate", "observe", "discriminate"]
    );
    let states = rows.iter().map(|row| row.state).collect::<Vec<_>>();
    assert_eq!(states, ["yes", "weak", "yes", "yes", "no"]);
    let confidences = rows.iter().map(|row| row.confidence).collect::<Vec<_>>();
    assert_eq!(confidences, ["medium", "medium", "high", "medium", "high"]);
    // No confidence_basis on a Rust finding: no row claims a basis.
    assert!(rows.iter().all(|row: &StageRow| row.basis.is_empty()));
}

#[test]
fn stage_named_basis_entries_land_on_their_stage_row_only() -> Result<(), String> {
    let mut finding = finding();
    finding.confidence_basis = vec![
        ConfidenceCap::PreviewStagesNotModeled,
        ConfidenceCap::NoRelatedTest,
        ConfidenceCap::ObservationNotConfirmed,
        ConfidenceCap::BoundaryInputNotMatched,
    ];
    let rows = evidence_stage_rows(&finding);
    let reach = rows
        .iter()
        .find(|row| row.stage == "reach")
        .ok_or("reach row missing")?;
    assert_eq!(reach.basis.len(), 1);
    assert_eq!(reach.basis[0].code, "no_related_test");
    assert_eq!(
        reach.basis[0].summary,
        "no related test reaches the changed owner"
    );
    let observe = rows
        .iter()
        .find(|row| row.stage == "observe")
        .ok_or("observe row missing")?;
    assert_eq!(observe.basis.len(), 1);
    assert_eq!(observe.basis[0].code, "observation_not_confirmed");
    // Finding-level and oracle-level caps are claimed by no stage row.
    for name in ["infect", "propagate", "discriminate"] {
        let row = rows
            .iter()
            .find(|row| row.stage == name)
            .ok_or_else(|| format!("{name} row missing"))?;
        assert!(row.basis.is_empty(), "{name} claimed a finding-level cap");
    }
    Ok(())
}

#[test]
fn heuristic_related_test_only_cap_lands_on_reach_row() -> Result<(), String> {
    let mut finding = finding();
    finding.confidence_basis = vec![
        ConfidenceCap::PreviewStagesNotModeled,
        ConfidenceCap::SyntaxFirstNoTypeResolution,
        ConfidenceCap::HeuristicRelatedTestOnly,
    ];
    let rows = evidence_stage_rows(&finding);
    let reach = rows
        .iter()
        .find(|row| row.stage == "reach")
        .ok_or("reach row missing")?;
    assert_eq!(reach.basis.len(), 1);
    assert_eq!(reach.basis[0].code, "heuristic_related_test_only");
    assert_eq!(
        reach.basis[0].summary,
        "the related-test link is heuristic only"
    );
    Ok(())
}

/// #13453 negative control: the general related-test decision set is not
/// stage provenance, so no row — the discriminate row included — may
/// reference a related test, whatever its role or miss.
#[test]
fn no_row_claims_related_test_attribution() {
    let mut finding = finding();
    finding.related_tests = vec![
        related("contributing_a", None, true),
        related("examined_only_b", Some(RelatedTestMiss::NoAssertion), false),
        related(
            "contributing_no_call",
            Some(RelatedTestMiss::NoCallPath),
            true,
        ),
    ];
    let mut out = String::new();
    stage_rows_json(&mut out, 1, &finding, true);
    assert!(!out.contains("\"tests\""), "{out}");
    assert!(!out.contains("contributing_a"), "{out}");
    assert!(
        out.contains("{\"stage\":\"discriminate\",\"state\":\"yes\",\"confidence\":\"medium\"}"),
        "{out}"
    );
}

#[test]
fn agent_line_is_the_compact_stage_state_row() {
    let mut finding = finding();
    finding.ripr = RiprEvidence {
        reach: stage(StageState::Yes, Confidence::Medium),
        infect: stage(StageState::Weak, Confidence::Low),
        propagate: stage(StageState::Unknown, Confidence::Low),
        reveal: RevealEvidence {
            observe: stage(StageState::Yes, Confidence::Medium),
            discriminate: stage(StageState::No, Confidence::High),
        },
    };
    let line = stage_rows_agent_line(&evidence_stage_rows(&finding));
    assert_eq!(
        line,
        "stages=reach:yes,infect:weak,propagate:unknown,observe:yes,discriminate:no"
    );
}
