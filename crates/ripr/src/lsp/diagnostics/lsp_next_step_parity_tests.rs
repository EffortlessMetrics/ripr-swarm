#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::lsp_message;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, DiscriminatorShape, ExposureClass, Finding,
    LanguageId, LanguageStatus, MissingDiscriminatorFact, OracleKind, OracleStrength, OwnerKind,
    Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation,
    StageEvidence, StageState, SymbolId,
};
use std::path::PathBuf;

fn complete_ts_finding() -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_discount.ts:typescript_preview:2396aec1".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_discount.ts:typescript_preview:2396aec1".to_string()),
            location: SourceLocation::new("src/discount.ts", 2, 1),
            owner: Some(SymbolId(
                "typescript:src/discount.ts::applyDiscount".to_string(),
            )),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("if (amount >= threshold) {".to_string()),
            expression: "if (amount >= threshold) {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::Low, "1 related test"),
            infect: StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                "TypeScript preview adapter does not yet model infection.",
            ),
            propagate: StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                "TypeScript preview adapter does not yet model propagation.",
            ),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Weak, Confidence::Low, "weak oracle"),
                discriminate: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Low,
                    "weak discriminator",
                ),
            },
        },
        confidence: 0.4,
        evidence: vec![
            "owner: applyDiscount".to_string(),
            "gap_state: unknown".to_string(),
            "actionability_category: incomplete_repair_packet".to_string(),
            "why_not_actionable: TypeScript preview has owner, related-test, oracle, and probe evidence but lacks a complete repair packet contract".to_string(),
            "repair_route: project canonical TypeScript repair packet fields only after verify, receipt, evidence refs, and edit boundaries are available".to_string(),
            "evidence_needed_to_promote: canonical gap identity, repair kind, target test shape, related observer, verify command, receipt command, raw evidence refs, and edit constraints".to_string(),
            "raw_evidence_ref: leg=rust_seam;file=src/discount.ts;line=2;kind=typescript_preview_probe;source_id=probe:src_discount.ts:typescript_preview:2396aec1;owner=applyDiscount".to_string(),
            "typescript_package_root: .".to_string(),
            "typescript_workspace_root: .".to_string(),
            "typescript_framework_hint: jest".to_string(),
            "typescript_runner_hint: npm".to_string(),
            "typescript_package_confidence: high".to_string(),
            "typescript_verify_command: jest tests/discount.test.ts".to_string(),
            "typescript_oracle_observed: applyDiscount(100, 100)".to_string(),
            "typescript_repair_witness: applyDiscount = applyDiscount(100, 100)".to_string(),
            "typescript_oracle_expected: 50".to_string(),
            "typescript_oracle_confidence: high".to_string(),
            "typescript_oracle_evidence_ref: tests/discount.test.ts:3".to_string(),
            "missing_discriminator: amount == threshold".to_string(),
            "typescript_boundary_parameters: parameter=amount;index=0;operand=threshold;operand_index=1".to_string(),
        ],
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence {
            observed_values: Vec::new(),
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "amount == threshold".to_string(),
                reason: "changed TypeScript equality-boundary at line 2 lacks a concrete preview discriminator".to_string(),
                flow_sink: None,
                                shape: DiscriminatorShape::Boundary,
                                drafted_boundary: None,
}],
        },
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: "applyDiscount applies discount when amount meets threshold".to_string(),
            file: PathBuf::from("tests/discount.test.ts"),
            line: 3,
            oracle_strength: OracleStrength::Weak,
            oracle_kind: OracleKind::RelationalCheck,
            oracle: Some("expect(result).toBeGreaterThan(50)".to_string()),
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: Some(
            "TypeScript preview advisory: add or strengthen a focused assertion for the missing check `amount == threshold`; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available.".to_string(),
        ),
        language: Some(LanguageId::TypeScript),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: Some(OwnerKind::Function),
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

fn incomplete_ts_finding() -> Finding {
    let mut f = complete_ts_finding();
    f.evidence
        .retain(|l| !l.starts_with("typescript_verify_command:"));
    f.recommended_next_step = Some(
        "TypeScript preview advisory: add or strengthen a focused assertion; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available.".to_string(),
    );
    f
}

#[test]
fn unwitnessed_finding_fallback_explains_class_and_inspection() -> Result<(), String> {
    let mut finding = complete_ts_finding();
    finding.class = crate::domain::ExposureClass::NoStaticPath;
    finding.recommended_next_step = None;
    finding.language = None;
    finding.language_status = None;
    finding.activation.missing_discriminators.clear();
    finding.related_tests.clear();
    let diagnostic = super::diagnostic_for_finding(std::path::Path::new("/repo"), &finding);
    assert_eq!(
        diagnostic.message,
        "No static test path to this change was found. Hover the highlighted code to inspect the static evidence."
    );
    let hover = crate::lsp::hover::finding_hover_response(&finding, &diagnostic);
    let tower_lsp_server::ls_types::HoverContents::Markup(content) = hover.contents else {
        return Err("expected rendered finding hover".to_string());
    };
    assert!(content.value.contains(&finding.id));
    // The hover header leads with the plain class word (#9367); the raw
    // schema token stays on `Diagnostic.code` for the Problems panel.
    assert!(content.value.contains("no path"));
    assert!(!content.value.contains("no_static_path"));
    assert_eq!(hover.range, Some(diagnostic.range));
    let params = tower_lsp_server::ls_types::CodeActionParams {
        text_document: tower_lsp_server::ls_types::TextDocumentIdentifier {
            uri: "file:///repo/src/discount.ts"
                .parse::<tower_lsp_server::ls_types::Uri>()
                .map_err(|error| error.to_string())?,
        },
        range: diagnostic.range,
        context: tower_lsp_server::ls_types::CodeActionContext {
            diagnostics: vec![diagnostic],
            only: None,
            trigger_kind: None,
        },
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
    };
    let actions = crate::lsp::actions::code_action_response(
        &params,
        None,
        &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
    );
    assert_eq!(
        actions.len(),
        1,
        "standard clients cannot run the copy-context action"
    );
    Ok(())
}

/// PARITY: complete packet → LSP diagnostic message must NOT contain the
/// blocked-state disclosure string (the contradiction that #1209 fixes).
#[test]
fn lsp_diagnostic_complete_packet_strips_blocked_tail() {
    let finding = complete_ts_finding();
    let message = lsp_message(&finding);
    assert!(
        message.contains("the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)"),
        "LSP diagnostic must contain reconciled next-step for complete packet; got: {message}"
    );
    assert!(
        !message.contains("no actionable repair packet is emitted until"),
        "LSP diagnostic must NOT contain blocked-case tail for complete packet; got: {message}"
    );
}

/// #10717: the diagnostic `data` carries the two-decimal contract value
/// that `ripr check` prints, not the widened `f32` (`0.4000000059604645`),
/// both for the finding and for its witness.
#[test]
fn lsp_diagnostic_data_confidence_uses_contract_precision() -> Result<(), String> {
    for (stored, printed) in [
        (0.4_f32, "0.4"),
        (0.92, "0.92"),
        (0.6, "0.6"),
        (0.75, "0.75"),
    ] {
        let mut finding = complete_ts_finding();
        finding.confidence = stored;
        let diagnostic =
            super::diagnostic_for_finding(std::path::Path::new("/workspace"), &finding);
        let data = diagnostic.data.ok_or("diagnostic must carry data")?;
        let top = serde_json::to_string(&data["confidence"]).map_err(|e| e.to_string())?;
        let witness = serde_json::to_string(&data["witness"]["confidence"]["value"])
            .map_err(|e| e.to_string())?;
        if top != printed || witness != printed {
            return Err(format!(
                "stored {stored}: data.confidence {top}, witness value {witness}; want {printed}"
            ));
        }
    }
    Ok(())
}

/// PARITY: blocked packet → LSP diagnostic message must STILL contain the
/// blocked-state disclosure (fail-closed: real disclosures must not be silenced).
#[test]
fn lsp_diagnostic_blocked_packet_preserves_disclosure() {
    let finding = incomplete_ts_finding();
    let message = lsp_message(&finding);
    assert!(
        message.contains("no actionable repair packet is emitted"),
        "LSP diagnostic must preserve blocked-case disclosure for incomplete packet; got: {message}"
    );
    assert!(
        !message.contains("the repair packet is complete (advisory"),
        "LSP diagnostic must NOT say actionable for blocked packet; got: {message}"
    );
}

/// #16708: the same complete evidence without the producer's declaration
/// witness, or with a witness for another call, is not a complete packet.
#[test]
fn lsp_diagnostic_withholds_complete_step_without_repair_witness() {
    for witness in [
        None,
        Some("typescript_repair_witness: applyDiscount = applyDiscount(90, 100)"),
    ] {
        let mut finding = complete_ts_finding();
        finding
            .evidence
            .retain(|line| !line.starts_with("typescript_repair_witness: "));
        finding.evidence.extend(witness.map(str::to_string));
        let message = lsp_message(&finding);
        assert!(
            !message.contains("the repair packet is complete (advisory"),
            "{witness:?}: {message}"
        );
        assert!(
            message.contains("no actionable repair packet is emitted"),
            "{witness:?}: {message}"
        );
    }
}

/// #18019: a nested package's verify command only works from its package
/// directory, so the hover spells it there; a root-level package's command
/// stays bare.
#[test]
fn ready_typescript_hover_roots_verify_at_the_package_directory() -> Result<(), String> {
    let rooted = if cfg!(windows) {
        "Verify: `jest tests/discount.test.ts`"
    } else {
        "Verify: `(cd -- packages/app && jest tests/discount.test.ts)`"
    };
    for (package_root, expected) in [
        (".", "Verify: `jest tests/discount.test.ts`"),
        ("packages/app", rooted),
    ] {
        let mut finding = complete_ts_finding();
        for line in &mut finding.evidence {
            if line.starts_with("typescript_package_root:") {
                *line = format!("typescript_package_root: {package_root}");
            }
        }
        let diagnostic = super::diagnostic_for_finding(std::path::Path::new("/repo"), &finding);
        let hover = crate::lsp::hover::finding_hover_response(&finding, &diagnostic);
        let tower_lsp_server::ls_types::HoverContents::Markup(content) = hover.contents else {
            return Err("expected rendered finding hover".to_string());
        };
        let verify: Vec<_> = content
            .value
            .lines()
            .filter(|line| line.starts_with("Verify: "))
            .collect();
        assert_eq!(verify, [expected], "{package_root}");
    }
    Ok(())
}
