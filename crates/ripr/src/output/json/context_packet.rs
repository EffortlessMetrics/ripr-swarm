use crate::analysis::owner_opt_out::OwnerOptOut;
use crate::domain::{Finding, MissingDiscriminatorFact, ValueFact, context_packet::ContextPacket};
use std::path::Path;

use super::{array_field, escape, field, float_field, number_field};
use crate::config::RiprConfig;
use crate::output::json::report::{flow_sink_json, related_test_json, stop_reason_values};
use crate::output::next_step::reconcile_next_step;
use crate::output::preview_actionability::projected_preview_actionability_missing;

// Keep the registered packet version literal in this renderer path so the
// output-contract check can verify the JSON surface while the DTO owns values.
// 1.1 (#8743): the packet now carries the finding's `classification`,
// `severity`, and `confidence`, mirroring the `ripr check --json` finding
// shape so packet consumers can state the verdict without a second command.
// Additive within 1.1 (#10516): each `missing_discriminators` entry carries
// `flow_sink` (`{kind,text,line}` or null), the field and shape the check
// finding's entries carry.
pub(crate) const CONTEXT_PACKET_VERSION_CONTRACT: &str = "1.1";

pub fn render_context_packet(
    finding: &Finding,
    max_related_tests: usize,
    config: &RiprConfig,
    root: &Path,
) -> String {
    render_context_packet_with_explain_command(finding, max_related_tests, config, None, root)
}

/// Render the packet with the witness's `explain_command` replaced by one
/// that replays the caller's input identity (#3952). The domain witness only
/// knows the finding, so its command drops `--base`, `--diff` and `--from`,
/// and `ripr explain` would then re-analyze a different diff than the one
/// that produced the finding.
pub(crate) fn render_context_packet_with_explain_command(
    finding: &Finding,
    max_related_tests: usize,
    config: &RiprConfig,
    explain_command: Option<String>,
    root: &Path,
) -> String {
    render_selected_context_packet(
        finding,
        max_related_tests,
        config,
        explain_command,
        root,
        None,
    )
}

/// Render the packet for a selected finding together with the producer's
/// owner opt-out decision for it (#14133), taken from the same run's
/// `CheckOutput::owner_opt_outs` or the artifact's recorded copy. A withheld
/// finding keeps its probe, stages and evidence, adds the decision's reason
/// to `stop_reasons` and offers no `recommended_next_step`, as the agent
/// explanation's `stop=` record does. `None` renders the ordinary packet.
pub(crate) fn render_selected_context_packet(
    finding: &Finding,
    max_related_tests: usize,
    config: &RiprConfig,
    explain_command: Option<String>,
    root: &Path,
    owner_opt_out: Option<&OwnerOptOut>,
) -> String {
    let mut stop_reasons = stop_reason_values(finding);
    if let Some(opt_out) = owner_opt_out {
        let reason = opt_out.reason.as_str();
        if !stop_reasons.iter().any(|existing| existing == reason) {
            stop_reasons.push(reason.to_string());
        }
    }
    let mut packet = ContextPacket::from_finding(finding, max_related_tests, stop_reasons, root);
    // #8743: resolve severity through the caller's config so the packet
    // matches `ripr check --json` exactly, including user overrides. The
    // DTO's `from_finding` seed is the class profile default for callers
    // that hold no config.
    packet.severity = config
        .severity_for_file(&finding.probe.location.file)
        .for_exposure(&finding.class)
        .as_str();
    // The DTO starts with raw analysis evidence; resolve the provisional preview
    // packet-availability message using the same validator-backed projection as
    // the check surface and next-step reconciliation. Keep real missing facts.
    packet.missing = projected_preview_actionability_missing(finding);
    if let (Some(witness), Some(command)) = (packet.witness.as_mut(), explain_command) {
        witness.explain_command = command;
    }
    // Reconcile the next step so the context packet does not diverge from the
    // human/JSON/SARIF surfaces. See #2597: every renderer MUST call
    // reconcile_next_step.
    // A withheld finding has no repair route on any surface (#14133).
    let reconciled = if owner_opt_out.is_some() {
        String::new()
    } else {
        reconcile_next_step(finding)
    };
    packet.recommended_next_step = if reconciled.is_empty() {
        None
    } else {
        Some(reconciled)
    };
    render_context_packet_dto(&packet)
}

pub(crate) fn render_context_packet_dto(packet: &ContextPacket) -> String {
    let _context_packet_version_contract = CONTEXT_PACKET_VERSION_CONTRACT;
    let mut out = String::new();
    out.push_str("{\n");
    field(&mut out, 1, "version", packet.version, true);
    field(&mut out, 1, "tool", packet.tool, true);
    if let Some(canonical_gap_id) = &packet.canonical_gap_id {
        field(&mut out, 1, "canonical_gap_id", canonical_gap_id, true);
    }
    // Which revision owns the packet's source (#3281): agent consumers
    // must not treat non-candidate-current packets as edit targets.
    field(
        &mut out,
        1,
        "source_currentness",
        packet.source_currentness,
        true,
    );
    // #8743: the headline verdict facts, wire-identical to the `ripr check
    // --json` finding fields of the same names. Consumers must not have to
    // reverse-engineer the class from the underdetermined stage states.
    field(&mut out, 1, "classification", packet.classification, true);
    field(&mut out, 1, "severity", packet.severity, true);
    float_field(&mut out, 1, "confidence", packet.confidence, true);
    super::formatter::confidence_basis_fields(
        &mut out,
        1,
        &packet.confidence_basis,
        packet.confidence_why_capped.as_deref(),
    );
    out.push_str("  \"probe\": {\n");
    field(&mut out, 2, "id", &packet.probe.id, true);
    field(&mut out, 2, "family", &packet.probe.family, true);
    field(&mut out, 2, "delta", &packet.probe.delta, true);
    field(
        &mut out,
        2,
        "file",
        &crate::output::path::display_path_text(&packet.probe.file),
        true,
    );
    number_field(&mut out, 2, "line", packet.probe.line, true);
    if let Some(signature) = &packet.probe.owner_signature {
        field(&mut out, 2, "owner_signature", signature, true);
    }
    field(
        &mut out,
        2,
        "changed_expression",
        &packet.probe.changed_expression,
        false,
    );
    out.push_str("  },\n");
    out.push_str("  \"ripr\": {\n");
    field(&mut out, 2, "reach", &packet.ripr.reach, true);
    field(&mut out, 2, "infect", &packet.ripr.infect, true);
    field(&mut out, 2, "propagate", &packet.ripr.propagate, true);
    field(&mut out, 2, "observe", &packet.ripr.observe, true);
    field(
        &mut out,
        2,
        "discriminate",
        &packet.ripr.discriminate,
        false,
    );
    out.push_str("  },\n");
    let related_test_count = packet.related_tests.len();
    number_field(
        &mut out,
        1,
        "related_tests_total",
        packet.related_tests_total,
        true,
    );
    // An unrecognized token falls back to `static_unknown`, whose rows keep
    // generic miss wording.
    let packet_family = &crate::domain::ProbeFamily::from_wire(&packet.probe.family)
        .unwrap_or(crate::domain::ProbeFamily::StaticUnknown);
    out.push_str("  \"related_tests\": [\n");
    for (idx, test) in packet.related_tests.iter().enumerate() {
        related_test_json(&mut out, test, packet_family, 2);
        if idx + 1 != related_test_count {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ],\n");
    value_array(&mut out, 1, "observed_values", &packet.observed_values);
    out.push_str(",\n");
    discriminator_array(
        &mut out,
        1,
        "missing_discriminators",
        &packet.missing_discriminators,
    );
    out.push_str(",\n");
    match &packet.witness {
        Some(witness) => {
            out.push_str("  \"witness\": ");
            // Pretty-print the serde-owned DTO and re-indent it to the
            // packet's two-space base so the field nests like the
            // hand-rendered fields around it; the compact form used to
            // land as one long line in an otherwise expanded packet.
            match serde_json::to_string_pretty(witness) {
                Ok(pretty) => {
                    let mut lines = pretty.lines();
                    if let Some(first) = lines.next() {
                        out.push_str(first);
                        for line in lines {
                            out.push_str("\n  ");
                            out.push_str(line);
                        }
                    }
                }
                Err(_) => out.push_str("null"),
            }
            out.push_str(",\n");
        }
        None => out.push_str("  \"witness\": null,\n"),
    }
    array_field(&mut out, 1, "missing", &packet.missing, true);
    array_field(&mut out, 1, "stop_reasons", &packet.stop_reasons, true);
    field(
        &mut out,
        1,
        "recommended_next_step",
        packet.recommended_next_step.as_deref().unwrap_or(""),
        false,
    );
    out.push_str("}\n");
    out
}

fn value_array(out: &mut String, indent: usize, name: &str, values: &[ValueFact]) {
    out.push_str(&format!("{}\"{name}\": [", "  ".repeat(indent)));
    for (idx, value) in values.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!(
            "{{\"value\":\"{}\",\"context\":\"{}\",\"line\":{}}}",
            escape(&value.value),
            value.context.as_str(),
            value.line
        ));
    }
    out.push(']');
}

fn discriminator_array(
    out: &mut String,
    indent: usize,
    name: &str,
    values: &[MissingDiscriminatorFact],
) {
    out.push_str(&format!("{}\"{name}\": [", "  ".repeat(indent)));
    for (idx, value) in values.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!(
            "{{\"value\":\"{}\",\"reason\":\"{}\",\"flow_sink\":",
            escape(&value.value),
            escape(&value.reason)
        ));
        match &value.flow_sink {
            Some(sink) => flow_sink_json(out, sink),
            None => out.push_str("null"),
        }
        out.push('}');
    }
    out.push(']');
}

#[cfg(test)]
mod tests {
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
    fn context_packet_renders_owner_signature_when_source_names_the_call_shape()
    -> Result<(), String> {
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
            render_selected_context_packet(
                &finding,
                5,
                &test_config(),
                None,
                Path::new("."),
                opt_out,
            )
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
}
