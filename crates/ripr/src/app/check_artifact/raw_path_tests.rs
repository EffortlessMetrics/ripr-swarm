use super::*;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, FlowSinkKind, OracleKind,
    OracleStrength, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence,
    SourceCurrentness, StageEvidence, StageState, StopReason,
};
use crate::domain::{Probe, SourceLocation};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

fn raw_byte_finding() -> Finding {
    let raw = PathBuf::from(OsStr::from_bytes(b"pricing_\xff.rs"));
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:pricing:1:error_path".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:pricing:1:error_path".to_string()),
            family: ProbeFamily::ErrorPath,
            location: SourceLocation::new(raw.clone(), 1, 1),
            owner: None,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "sample_expr".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::Medium, "reached"),
            infect: StageEvidence::new(StageState::Weak, Confidence::Low, "infected"),
            propagate: StageEvidence::new(StageState::No, Confidence::Medium, "none"),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Weak, Confidence::Low, "observed"),
                discriminate: StageEvidence::new(
                    StageState::No,
                    Confidence::Medium,
                    "no discriminator",
                ),
            },
        },
        confidence: 0.5,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: vec![StopReason::NoChangedRustLine],
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: "nearby".to_string(),
            file: raw,
            line: 2,
            oracle: None,
            oracle_kind: OracleKind::Unknown,
            oracle_strength: OracleStrength::Weak,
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
        source_currentness: SourceCurrentness::CandidateCurrent,
        base_line: None,
    }
}

#[test]
fn raw_byte_finding_paths_render_through_stable_text() -> Result<(), String> {
    let finding = raw_byte_finding();
    // Sanity: the fixture really carries a non-UTF-8 path, the shape
    // that motivated the rewrite.
    assert!(finding.probe.location.file.to_str().is_none());
    let rewritten = rewrite_non_utf8_finding_paths(&[finding]);
    assert_eq!(
        rewritten[0].probe.location.file,
        PathBuf::from("pricing_%FF.rs")
    );
    assert_eq!(
        rewritten[0].related_tests[0].file,
        PathBuf::from("pricing_%FF.rs")
    );
    // The rewritten artifact serializes without the JSON
    // invalid-UTF-8 rejection that motivated the rewrite.
    let serialized = serde_json::to_string(&rewritten)
        .map_err(|error| format!("artifact serializes: {error}"))?;
    assert!(serialized.contains("pricing_%FF.rs"));
    let _ = FlowSinkKind::ReturnValue;
    Ok(())
}

#[test]
fn valid_utf8_paths_stay_untouched() {
    let mut finding = raw_byte_finding();
    finding.probe.location.file = PathBuf::from("src/pricing.rs");
    finding.related_tests[0].file = PathBuf::from("tests/pricing_test.rs");
    let rewritten = rewrite_non_utf8_finding_paths(&[finding]);
    assert_eq!(
        rewritten[0].probe.location.file,
        PathBuf::from("src/pricing.rs")
    );
    assert_eq!(
        rewritten[0].related_tests[0].file,
        PathBuf::from("tests/pricing_test.rs")
    );
}
