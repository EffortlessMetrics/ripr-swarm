#![cfg(not(ripr_lib_test_skip = "output"))]
use super::evidence_path_values;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, OracleKind, OracleStrength,
    Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation,
    StageEvidence, StageState, SymbolId,
};
use std::path::PathBuf;

#[test]
fn finding_serde_skips_an_empty_confidence_basis_and_round_trips_a_set_one() -> Result<(), String> {
    let mut finding = finding_with_related("src/lib.rs");
    let empty = serde_json::to_value(&finding).map_err(|e| e.to_string())?;
    assert!(empty.get("confidence_basis").is_none());
    finding.confidence_basis = vec![crate::domain::ConfidenceCap::NoRelatedTest];
    let set = serde_json::to_value(&finding).map_err(|e| e.to_string())?;
    assert_eq!(set["confidence_basis"][0], "no_related_test");
    let back: Finding = serde_json::from_value(set).map_err(|e| e.to_string())?;
    assert_eq!(back.confidence_basis, finding.confidence_basis);
    Ok(())
}

fn finding_with_related(file: &str) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_lib_rs:9:error_path".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:9:error_path".to_string()),
            location: SourceLocation::new("src/lib.rs", 9, 1),
            owner: Some(SymbolId("crate::sample".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "x >= 0".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::Medium, "reach"),
            infect: StageEvidence::new(StageState::Yes, Confidence::Medium, "infect"),
            propagate: StageEvidence::new(StageState::Yes, Confidence::Medium, "propagate"),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Yes, Confidence::Medium, "observe"),
                discriminate: StageEvidence::new(
                    StageState::Yes,
                    Confidence::Medium,
                    "discriminate",
                ),
            },
        },
        confidence: 0.5,
        evidence: vec![],
        missing: vec![],
        flow_sinks: vec![],
        activation: ActivationEvidence::default(),
        stop_reasons: vec![],
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: "applies the discount".to_string(),
            file: PathBuf::from(file),
            line: 4,
            oracle: None,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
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

fn related_line(file: &str) -> Result<String, String> {
    evidence_path_values(&finding_with_related(file))
        .into_iter()
        .find(|line| line.starts_with("related test "))
        .ok_or_else(|| format!("missing related-test evidence for {file}"))
}

#[test]
fn related_test_paths_use_stable_slashes() -> Result<(), String> {
    let windows = related_line("tests\\discount.test.ts")?;
    if windows.contains('\\') {
        return Err(format!("evidence_path kept a backslash: {windows}"));
    }
    // On Unix a backslash is a file-name byte, spelled `%5C` (#15908).
    let expected = if cfg!(unix) {
        "related test tests%5Cdiscount.test.ts:4 applies the discount uses strong exact value oracle"
    } else {
        "related test tests/discount.test.ts:4 applies the discount uses strong exact value oracle"
    };
    if windows != expected {
        return Err(format!("unexpected evidence_path line: {windows}"));
    }
    let posix = related_line("tests/discount.test.ts")?;
    if posix
        != "related test tests/discount.test.ts:4 applies the discount uses strong exact value oracle"
    {
        return Err(format!("posix path must stay slash-separated: {posix}"));
    }
    Ok(())
}

#[test]
fn unknown_sink_text_restating_label_renders_once() -> Result<(), String> {
    let mut finding = finding_with_related("src/lib.rs");
    finding.flow_sinks = vec![crate::domain::FlowSinkFact {
        kind: crate::domain::FlowSinkKind::Unknown,
        text: "unknown sink".to_string(),
        line: 3,
        owner: None,
    }];
    let line = evidence_path_values(&finding)
        .into_iter()
        .find(|line| line.starts_with("local flow reaches "))
        .ok_or_else(|| "missing flow-sink evidence line".to_string())?;
    if line.contains("unknown sink: unknown sink") {
        return Err(format!(
            "evidence_path rendered the sink tautologically: {line}"
        ));
    }
    if line != "local flow reaches unknown sink (line 3)" {
        return Err(format!("unexpected flow-sink evidence line: {line}"));
    }
    Ok(())
}
