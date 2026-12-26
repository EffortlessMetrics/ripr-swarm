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
        base_file: None,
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
fn raw_path_observer_survives_artifact_replay() -> Result<(), String> {
    let mut finding = raw_byte_finding();
    let observed = finding.related_tests[0].clone();
    let mut decoy = observed.clone();
    decoy.name = "decoy".to_string();
    decoy.file = PathBuf::from("tests/decoy.rs");
    finding.related_tests.insert(0, decoy);
    finding.evidence.push(observed.headline_observer_evidence());
    let selected = |f: &Finding| f.headline_related_test().map(|row| row.name.clone());
    assert_eq!(selected(&finding), Some(observed.name.clone()));
    let rewritten = rewrite_non_utf8_finding_paths(&[finding]);
    let encoded = serde_json::to_vec(&rewritten).map_err(|e| e.to_string())?;
    let replay: Vec<Finding> = serde_json::from_slice(&encoded).map_err(|e| e.to_string())?;
    assert_eq!(selected(&replay[0]), Some(observed.name));
    Ok(())
}

#[test]
fn ambiguous_raw_observer_stays_unselected_after_replay() -> Result<(), String> {
    use std::os::unix::ffi::OsStringExt;
    let mut finding = raw_byte_finding();
    let mut rival = finding.related_tests[0].clone();
    rival.name = "rival".to_string();
    let mut bytes = rival.file.clone().into_os_string().into_vec();
    let invalid = bytes
        .iter_mut()
        .find(|byte| **byte == 0xff)
        .ok_or("fixture needs an invalid byte")?;
    *invalid = 0xfe;
    rival.file = PathBuf::from(std::ffi::OsString::from_vec(bytes));
    let reference = finding.related_tests[0].headline_observer_evidence();
    assert_eq!(rival.headline_observer_evidence(), reference);
    finding.evidence.push(reference);
    finding.related_tests.push(rival);
    assert!(finding.headline_related_test().is_none());
    let rewritten = rewrite_non_utf8_finding_paths(&[finding]);
    assert!(rewritten[0].headline_related_test().is_none());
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
