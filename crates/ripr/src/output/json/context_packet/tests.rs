#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{render_context_packet, render_context_packet_dto, render_selected_context_packet};
use crate::domain::context_packet::ContextPacket;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, DiagnosticConfidence, DiagnosticWitness,
    DiscriminatorShape, ExposureClass, Finding, FindingCanonicalGap, MissingDiscriminatorFact,
    OracleKind, OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence,
    RiprEvidence, SourceLocation, StageEvidence, StageState, SymbolId, ValueContext, ValueFact,
};
use std::path::{Path, PathBuf};

#[test]
fn context_packet_states_verdict_fields_for_packet_consumers() {
    // #8743: the packet must state the verdict itself; the five stage
    // states are documented as underdetermined, so consumers cannot
    // derive the class from them.
    let finding = sample_finding();

    let packet = render_context_packet(&finding, 5, &test_config(), Path::new("."));

    assert!(packet.contains("\"version\": \"1.1\""));
    assert!(packet.contains("\"classification\": \"weakly_exposed\""));
    assert!(packet.contains("\"severity\": \"warning\""));
    assert!(packet.contains("\"confidence\": 0.5"));
}

#[test]
fn context_packet_severity_follows_caller_config_override() {
    // #8743: the packet resolves severity through the caller's config so
    // it stays wire-identical to the `ripr check --json` finding even
    // when the user overrides the class default.
    let finding = sample_finding();
    let mut config = test_config();
    config.severity.findings.weakly_exposed = crate::config::ConfigSeverity::Note;

    let packet = render_context_packet(&finding, 5, &config, Path::new("."));

    assert!(packet.contains("\"severity\": \"note\""));
    assert!(packet.contains("\"classification\": \"weakly_exposed\""));
}

#[test]
fn context_packet_limits_related_tests_to_max() {
    let mut finding = sample_finding();
    finding.related_tests = vec![related("t1"), related("t2"), related("t3")];

    let packet = render_context_packet(&finding, 2, &test_config(), Path::new("."));

    assert!(packet.contains("\"name\": \"t1\""));
    assert!(packet.contains("\"name\": \"t2\""));
    assert!(!packet.contains("\"name\": \"t3\""));
}

#[test]
fn context_packet_escapes_observed_values_and_discriminator_reasons() {
    let mut finding = sample_finding();
    finding.activation.observed_values.push(ValueFact {
        line: 11,
        text: "assert!(x)".to_string(),
        value: "line \"a\"\nnext".to_string(),
        context: ValueContext::AssertionArgument,
    });
    finding
        .activation
        .missing_discriminators
        .push(MissingDiscriminatorFact {
            value: "v == \"boundary\"".to_string(),
            reason: "No test checks \"boundary\"\ncase".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        });

    let packet = render_context_packet(&finding, 5, &test_config(), Path::new("."));

    assert!(packet.contains("line \\\"a\\\"\\nnext"));
    assert!(packet.contains("No test checks \\\"boundary\\\"\\ncase"));
}

/// The packet's observed values come from every matched related test, not
/// only the displayed window, so a same-file match over a large test module
/// carried hundreds of unrelated literals (243 values, 16 KB of a 20 KB packet
/// on strsim). The packet renders the same bounded projection as check JSON
/// and SARIF and discloses the pre-cap count; under the cap nothing changes.
#[test]
fn context_packet_caps_observed_values_and_discloses_the_total() -> Result<(), String> {
    let cap = crate::output::observed_values::MAX_OBSERVED_VALUES_PER_FINDING;
    let value = |line: usize, context: ValueContext| ValueFact {
        line,
        text: format!("assert_eq!(v{line}, f())"),
        value: format!("v{line}"),
        context,
    };
    let mut finding = sample_finding();
    // One call argument after `cap` assertion arguments: the bounded
    // projection keeps input-shaped values ahead of bare assertion arguments.
    finding.activation.observed_values = (1..=cap + 8)
        .map(|line| value(line, ValueContext::AssertionArgument))
        .chain(std::iter::once(value(900, ValueContext::FunctionArgument)))
        .collect();

    let packet = render_context_packet(&finding, 5, &test_config(), Path::new("."));
    let json: serde_json::Value =
        serde_json::from_str(&packet).map_err(|error| format!("{error}: {packet}"))?;

    let rendered = json["observed_values"]
        .as_array()
        .ok_or_else(|| format!("observed_values array: {packet}"))?;
    assert_eq!(rendered.len(), cap, "{packet}");
    assert_eq!(
        json["observed_values_total"],
        serde_json::json!(cap + 9),
        "{packet}"
    );
    assert!(
        rendered.iter().any(|row| row["value"] == "v900"),
        "the call argument outranks dropped assertion arguments: {packet}"
    );
    assert!(
        !rendered
            .iter()
            .any(|row| row["value"] == format!("v{}", cap + 8)),
        "the last assertion argument is the one dropped: {packet}"
    );

    finding.activation.observed_values.truncate(cap);
    let under_cap = render_context_packet(&finding, 5, &test_config(), Path::new("."));
    let json: serde_json::Value =
        serde_json::from_str(&under_cap).map_err(|error| format!("{error}: {under_cap}"))?;
    assert_eq!(
        json["observed_values"].as_array().map(Vec::len),
        Some(cap),
        "{under_cap}"
    );
    assert!(json.get("observed_values_total").is_none(), "{under_cap}");
    Ok(())
}

/// #10717: the witness `DiagnosticConfidence` serializes at the contract's
/// two decimals; computed `f32` noise is rounded, clean values are kept.
#[test]
fn witness_confidence_value_serializes_at_contract_precision() -> Result<(), String> {
    let noisy = 0.1_f32 + 0.6_f32;
    assert_ne!(noisy.to_string(), "0.7", "fixture must carry f32 noise");
    for (value, expected) in [(noisy, "0.7"), (0.4, "0.4"), (0.75, "0.75"), (0.0, "0.0")] {
        let confidence = DiagnosticConfidence {
            value: Some(value),
            basis: "b".to_string(),
        };
        let json = serde_json::to_value(&confidence).map_err(|e| e.to_string())?;
        assert_eq!(json["value"].to_string(), expected);
    }
    let none = DiagnosticConfidence {
        value: None,
        basis: "b".to_string(),
    };
    let json = serde_json::to_value(&none).map_err(|e| e.to_string())?;
    assert!(json.get("value").is_none());
    Ok(())
}

#[test]
fn context_packet_witness_nests_at_the_packet_indent() -> Result<(), String> {
    // The witness is a serde-owned DTO; it must expand at the
    // packet's two-space nesting like the hand-rendered fields
    // around it, not land as one compact line.
    let finding = sample_finding();
    let mut packet = ContextPacket::from_finding(&finding, 5, Vec::new(), Path::new("."));
    packet.witness = Some(DiagnosticWitness {
        kind: "static_discriminator_gap".to_string(),
        probe_family: "predicate".to_string(),
        changed_expression: "x >= 0".to_string(),
        before: None,
        before_condition: None,
        after: Some("x >= 0".to_string()),
        expected_sink: None,
        missing_discriminators: Vec::new(),
        fix_site: None,
        suggested_assertion: None,
        explain_command: "ripr explain probe:src_lib_rs:9:error_path".to_string(),
        confidence: DiagnosticConfidence {
            value: Some(0.5),
            basis: "static_only".to_string(),
        },
        limitations: Vec::new(),
    });

    let rendered = render_context_packet_dto(&packet);

    assert!(
        rendered.contains("\n    \"probe_family\": \"predicate\""),
        "witness fields must render one per line at the packet's indent:\n{rendered}"
    );
    assert!(
        !rendered.contains("\"witness\": {\"kind\""),
        "the witness must not render as a single compact line:\n{rendered}"
    );
    // Whitespace changed, the wire value must not: the packet still
    // parses and the witness round-trips.
    let parsed: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|err| err.to_string())?;
    assert_eq!(parsed["witness"]["kind"], "static_discriminator_gap");
    assert_eq!(
        parsed["witness"]["explain_command"],
        "ripr explain probe:src_lib_rs:9:error_path"
    );
    Ok(())
}

#[test]
fn context_packet_renders_owner_signature_when_source_names_the_call_shape() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-context-json-signature-{}",
        std::process::id()
    ));
    let src = root.join("src");
    std::fs::create_dir_all(&src).map_err(|err| err.to_string())?;
    std::fs::write(
        src.join("lib.rs"),
        "pub fn greet(name: &str) -> String {\n    format!(\"HELLO, {}!\", name.to_uppercase())\n}\n",
    )
    .map_err(|err| err.to_string())?;
    let mut finding = sample_finding();
    finding.probe.location = SourceLocation::new("src/lib.rs", 2, 1);

    let packet = render_context_packet(&finding, 5, &test_config(), &root);

    let _ = std::fs::remove_dir_all(&root);
    assert!(packet.contains("\"owner_signature\": \"greet(name: &str) -> String\""));
    Ok(())
}

#[test]
fn context_packet_omits_owner_signature_when_source_is_unavailable() {
    let mut finding = sample_finding();
    finding.probe.location = SourceLocation::new("src/missing.rs", 2, 1);

    let packet = render_context_packet(&finding, 5, &test_config(), Path::new("."));

    assert!(!packet.contains("owner_signature"));
}

#[test]
fn context_packet_renders_canonical_gap_id_when_present() {
    let mut finding = sample_finding();
    finding.canonical_gap = Some(FindingCanonicalGap {
        id: "gap:python:src/pricing.py:discount:predicate_boundary:predicate:amount>=threshold"
            .to_string(),
        language: "python".to_string(),
        file: "src/pricing.py".to_string(),
        owner: "discount".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "amount>=threshold".to_string(),
    });

    let packet = render_context_packet(&finding, 5, &test_config(), Path::new("."));

    assert!(packet.contains(
        "\"canonical_gap_id\": \"gap:python:src/pricing.py:discount:predicate_boundary:predicate:amount>=threshold\""
    ));
}

/// #14133: a withheld finding's packet is the ordinary packet with the
/// opt-out reason appended to `stop_reasons` and an empty next step;
/// every other field, including the probe and evidence, is unchanged.
#[test]
fn withheld_packet_differs_from_the_ordinary_one_only_by_its_stop() -> Result<(), String> {
    use crate::analysis::owner_opt_out::{OwnerOptOut, OwnerOptOutReason, OwnerOptOutScope};
    let mut finding = sample_finding();
    // The ordinary packet must offer a step for the withheld one to drop.
    finding.recommended_next_step = Some("Add an equality-boundary assertion.".to_string());
    let opt_out = OwnerOptOut {
        finding_id: finding.id.clone(),
        owner: "sample".to_string(),
        reason: OwnerOptOutReason::MutantsSkip,
        scope: OwnerOptOutScope::Fn,
        scope_label: String::new(),
    };
    let render = |opt_out| {
        render_selected_context_packet(&finding, 5, &test_config(), None, Path::new("."), opt_out)
    };
    let parse = |text: &str| -> Result<serde_json::Value, String> {
        serde_json::from_str(text).map_err(|err| format!("{err}: {text}"))
    };
    let ordinary_text = render(None);
    assert_eq!(
        ordinary_text,
        render_context_packet(&finding, 5, &test_config(), Path::new(".")),
        "without a decision the packet is the existing render"
    );
    let mut ordinary = parse(&ordinary_text)?;
    let withheld = parse(&render(Some(&opt_out)))?;
    assert!(
        ordinary["recommended_next_step"]
            .as_str()
            .is_some_and(|step| !step.is_empty()),
        "premise: the ordinary packet offers a next step: {ordinary}"
    );
    let stops = ordinary["stop_reasons"]
        .as_array_mut()
        .ok_or("stop_reasons is an array")?;
    stops.push(serde_json::Value::from("owner_mutants_skip"));
    ordinary["recommended_next_step"] = serde_json::Value::from("");
    assert_eq!(withheld, ordinary);
    Ok(())
}

fn sample_finding() -> Finding {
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
            before: Some("x > 0".to_string()),
            after: Some("x >= 0".to_string()),
            expression: "x >= 0".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: stage("Reachable"),
            infect: stage("Possible infection"),
            propagate: stage("Possible propagation"),
            reveal: RevealEvidence {
                observe: stage("Observed"),
                discriminate: stage("Weak discriminator"),
            },
        },
        confidence: 0.5,
        evidence: vec![],
        missing: vec![],
        flow_sinks: vec![],
        activation: ActivationEvidence::default(),
        stop_reasons: vec![],
        related_tests_matched_total: None,
        related_tests: vec![],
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
    }
}

fn test_config() -> crate::config::RiprConfig {
    crate::config::RiprConfig::default()
}

fn related(name: &str) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/sample.rs"),
        line: 7,
        oracle: Some("assert_eq!(value, 1)".to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

fn stage(summary: &str) -> StageEvidence {
    StageEvidence::new(StageState::Yes, Confidence::Medium, summary)
}

#[test]
fn context_packet_severity_is_note_for_unconfirmed_reach() {
    // #17794: the packet carries the same effective severity as check JSON,
    // human, GitHub and SARIF: a configured `warning` on a weakly_exposed
    // finding whose reach is not established reads `note`.
    let mut finding = sample_finding();
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "fixture subject"
    );
    finding.ripr.reach = StageEvidence::new(
        StageState::Weak,
        Confidence::Low,
        "No test is seen calling sample; tests share only a name token",
    );

    let packet = render_context_packet(&finding, 5, &test_config(), Path::new("."));

    assert!(packet.contains("\"severity\": \"note\""), "{packet}");
    assert!(packet.contains("\"classification\": \"weakly_exposed\""));
}
