mod context_packet;
mod finding_alignment;
pub(crate) mod findings_priority;
mod formatter;
mod report;
mod terse;

pub(crate) use context_packet::CONTEXT_PACKET_VERSION_CONTRACT;
pub use context_packet::render_context_packet;
pub(crate) use context_packet::{
    render_context_packet_with_explain_command, render_selected_context_packet,
};
// Test-only since #5994: production surfaces render through
// `render_context_packet_with_explain_command`; the raw-DTO render is the
// parity oracle for the LSP packet tests.
#[cfg(test)]
pub(crate) use context_packet::render_context_packet_dto;
#[cfg(test)]
pub(crate) use report::FindingsBudgetSource;
pub use report::render;
pub(crate) use report::{
    CHECK_FINDINGS_BYTES_ENV, FINDINGS_BOUND_RUN_STATUS, check_findings_byte_budget,
    render_with_config,
};
pub(crate) use terse::render_terse;
#[cfg(test)]
pub(crate) use terse::restore_related_test_rows;

pub(crate) use formatter::{array_field, escape, escape_into, field, float_field, number_field};

/// Renders a serializable JSON value with the repository's pretty-printing
/// convention and a consistent contextual error message.
pub(crate) fn render_pretty<T>(value: &T, context: &str) -> Result<String, String>
where
    T: serde::Serialize + ?Sized,
{
    serde_json::to_string_pretty(value)
        .map_err(|err| format!("failed to render {context} JSON: {err}"))
}

/// Renders pretty JSON and appends the trailing newline expected by artifact
/// writers that are consumed as line-oriented files.
pub(crate) fn render_pretty_with_newline<T>(value: &T, context: &str) -> Result<String, String>
where
    T: serde::Serialize + ?Sized,
{
    render_pretty(value, context).map(|mut rendered| {
        rendered.push('\n');
        rendered
    })
}

#[cfg(test)]
mod tests {
    use super::{context_packet::render_context_packet, render, report::finding_json};
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    use crate::app::{CheckOutput, Mode};
    use crate::domain::{
        ActivationEvidence, Confidence, ConfidenceCap, DeltaKind, DiscriminatorShape,
        ExposureClass, Finding, FindingCanonicalGap, FlowSinkFact, FlowSinkKind, LanguageId,
        LanguageStatus, MissingDiscriminatorFact, OracleKind, OracleStrength, OwnerKind, Probe,
        ProbeFamily, ProbeId, RelatedTest, RelatedTestMiss, RevealEvidence, RiprEvidence,
        SourceLocation, StageEvidence, StageState, StaticLimitKind, Summary, SymbolId,
        ValueContext, ValueFact,
    };
    use proptest::prelude::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn typed_incomplete_outcome_matches_human_and_json_projection() -> Result<(), String> {
        let limitation = AnalysisLimitation::new(
            AnalysisLimitationKind::CombinedHunkUnsupported,
            AnalysisStage::DiffParse,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::UseTwoWayDiff,
                "Re-run against a two-way diff of the merge result.",
            )?,
        )
        .with_path("src/lib.rs")?
        .with_affected_items(1)?
        .with_detail("the merge diff has three-way hunks.")?;
        let outcome = AnalysisOutcome::new(
            AnalysisOutcomeKind::UnsupportedInput,
            AnalysisIdentity {
                input_identity: Some("sha256:fixture".to_string()),
                ..AnalysisIdentity::default()
            },
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                ..AnalysisOutcomeCounts::default()
            },
            vec![limitation],
        )?;
        let output = CheckOutput {
            analysis_outcome: Some(outcome),
            ..sample_output(None)
        };

        let json = render(&output);
        let value: serde_json::Value =
            serde_json::from_str(&json).map_err(|error| format!("parse JSON output: {error}"))?;
        assert_eq!(value["analysis_outcome"]["analysis_complete"], false);
        assert_eq!(
            value["analysis_outcome"]["outcome"]["kind"],
            "unsupported_input"
        );
        assert_eq!(
            value["analysis_outcome"]["outcome"]["limitations"][0]["kind"],
            "combined_hunk_unsupported"
        );
        assert_eq!(
            value["analysis_outcome"]["outcome"]["limitations"][0]["recovery"]["kind"],
            "use_two_way_diff"
        );

        let human = crate::output::human::render(&output);
        assert!(
            human.contains("Analysis outcome: the input is not supported (analysis incomplete)")
        );
        assert!(!human.contains("unsupported_input"));
        assert!(human.contains("analysis incomplete"));
        // The sample output carries findings, so the zero-findings hedge is
        // replaced by the analyzed-scope caveat.
        assert_eq!(
            human.contains("Zero findings is not a clean result"),
            output.findings.is_empty()
        );
        assert!(output.findings.is_empty() || human.contains("finding(s) below cover only"));
        assert!(!human.contains("combined_hunk_unsupported"));
        assert!(human.contains("two-way diff"));
        // #14398: the producer's bounded cause reaches the human line, as it
        // does the JSON limitation, ahead of the recovery.
        assert_eq!(
            value["analysis_outcome"]["outcome"]["limitations"][0]["bounded_detail"],
            "the merge diff has three-way hunks."
        );
        assert!(
            human.contains("affected items: 1; the merge diff has three-way hunks; recovery: "),
            "{human}"
        );
        Ok(())
    }

    /// RIPR-SPEC-0429: the staged-evidence row form sits beside the `ripr`
    /// object — five rows in Evidence order with the stage tokens and wire
    /// values the typed stages hold. No row references a related test: the
    /// general decision-set role is not stage provenance (#13453).
    #[test]
    fn finding_json_emits_structured_stage_rows_without_test_attribution() -> Result<(), String> {
        let mut finding = unknown_finding();
        finding.ripr = RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::Medium, "reached"),
            infect: StageEvidence::new(StageState::Weak, Confidence::Low, "weak infection"),
            propagate: StageEvidence::new(StageState::Unknown, Confidence::Low, "unknown flow"),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Yes, Confidence::Medium, "observed"),
                discriminate: StageEvidence::new(StageState::No, Confidence::High, "no oracle"),
            },
        };
        finding.related_tests.push(RelatedTest {
            name: "below_threshold_has_no_discount".to_string(),
            file: PathBuf::from("tests/pricing.rs"),
            line: 4,
            oracle: Some("assert_eq!(discounted_total(50, 100), 50);".to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });
        finding.related_tests.push(RelatedTest {
            name: "examined_but_matched_nothing".to_string(),
            file: PathBuf::from("tests/other.rs"),
            line: 9,
            oracle: None,
            oracle_kind: OracleKind::Unknown,
            oracle_strength: OracleStrength::None,
            relation_reason: None,
            relation_confidence: None,
            miss: Some(RelatedTestMiss::NoAssertion),
            miss_support: None,
            role: crate::domain::RelatedTestRole::ExaminedOnly,
        });
        finding.confidence_basis = vec![
            ConfidenceCap::PreviewStagesNotModeled,
            ConfidenceCap::ObservationNotConfirmed,
            ConfidenceCap::BoundaryInputNotMatched,
        ];

        let mut out = String::new();
        finding_json(&mut out, &finding, 0);

        let stages_block = out
            .split("\"evidence_stages\": [\n")
            .nth(1)
            .and_then(|rest| rest.split("\n  ]").next())
            .ok_or("evidence_stages block missing")?;
        let expected = [
            "    {\"stage\":\"reach\",\"state\":\"yes\",\"confidence\":\"medium\"},",
            "    {\"stage\":\"infect\",\"state\":\"weak\",\"confidence\":\"low\"},",
            "    {\"stage\":\"propagate\",\"state\":\"unknown\",\"confidence\":\"low\"},",
            "    {\"stage\":\"observe\",\"state\":\"yes\",\"confidence\":\"medium\",\"basis\":[{\"code\":\"observation_not_confirmed\",\"summary\":\"the assertion is not confirmed to observe the changed value\"}]},",
            "    {\"stage\":\"discriminate\",\"state\":\"no\",\"confidence\":\"high\"}",
        ];
        let actual = stages_block.lines().collect::<Vec<_>>();
        assert_eq!(actual, expected, "{stages_block}");
        // The finding-level and oracle-level caps claim no row, and the
        // contributing related test is never attributed to a stage.
        assert!(
            !stages_block.contains("preview_stages_not_modeled")
                && !stages_block.contains("boundary_input_not_matched")
                && !stages_block.contains("\"tests\"")
                && !stages_block.contains("below_threshold_has_no_discount"),
            "{stages_block}"
        );
        Ok(())
    }

    #[test]
    fn finding_json_includes_effective_stop_reasons_for_unknowns() {
        let finding = unknown_finding();
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        assert!(out.contains("\"stop_reasons\": [\"static_probe_unknown\"]"));
    }

    #[test]
    fn finding_json_promotes_evidence_first_fields() {
        let mut finding = unknown_finding();
        finding.flow_sinks.push(FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: "total".to_string(),
            line: 7,
            owner: None,
        });
        finding.activation.observed_values.push(ValueFact {
            line: 12,
            text: "discounted_total(50, 100)".to_string(),
            value: "amount = 50".to_string(),
            context: ValueContext::FunctionArgument,
        });
        finding
            .activation
            .missing_discriminators
            .push(MissingDiscriminatorFact {
                value: "amount == discount_threshold".to_string(),
                reason: "No related test calls the boundary value".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Boundary,
                drafted_boundary: None,
            });
        finding.related_tests.push(RelatedTest {
            name: "below_threshold_has_no_discount".to_string(),
            file: PathBuf::from("tests/pricing.rs"),
            line: 12,
            oracle: Some("assert_eq!(discounted_total(50, 100), 50);".to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });

        let mut out = String::new();
        finding_json(&mut out, &finding, 0);

        assert!(out.contains("\"evidence_path\""));
        assert!(out.contains("\"flow_sinks\""));
        assert!(out.contains("\"observed_values\""));
        assert!(out.contains("\"missing_discriminators\""));
        assert!(out.contains("\"oracle_kind\": \"exact_value\""));
        assert!(out.contains("\"oracle_strength\": \"strong\""));
        assert!(out.contains("\"suggested_next_action\""));
    }

    #[test]
    fn context_packet_includes_effective_stop_reasons_for_unknowns() {
        let finding = unknown_finding();
        let packet = render_context_packet(
            &finding,
            5,
            &crate::config::RiprConfig::default(),
            Path::new("."),
        );

        assert!(packet.contains("\"stop_reasons\": [\"static_probe_unknown\"]"));
    }

    #[test]
    fn render_omits_base_when_not_set() {
        let output = sample_output(None);
        let rendered = render(&output);

        assert!(!rendered.contains("\"base\""));
    }

    #[test]
    fn render_includes_base_when_set() {
        let output = sample_output(Some("origin/main".to_string()));
        let rendered = render(&output);

        assert!(rendered.contains("\"base\": \"origin/main\""));
    }

    /// RIPR-SPEC-0051: the exhaustive text and JSON forms retain source details
    /// that a compact Markdown summary may normalize onto one line.
    #[test]
    fn given_source_controls_when_rendered_then_json_round_trips_and_text_spells_controls()
    -> Result<(), Box<dyn std::error::Error>> {
        let source = "`a``b``` | \\\"\n\t  next\r\n\u{0}\u{1b}\u{85}\u{202e}🦀";
        let mut output = sample_output(None);
        let finding = output
            .findings
            .first_mut()
            .ok_or("fixture needs a finding")?;
        finding.probe.expression = source.to_string();
        finding.probe.before = None;
        finding.probe.after = None;
        let text = crate::output::human::render_finding(finding);
        let changed = text
            .split_once("\nChanged\n")
            .and_then(|(_, tail)| tail.split_once("\nChange type\n"))
            .map(|(changed, _)| changed)
            .ok_or("full human report needs Changed and Change type sections")?;
        assert_eq!(
            changed,
            "  expr:   `a``b``` | \\\"\n\t  next\\u{0d}\n\\u{00}\\u{1b}\\u{85}\\u{202e}🦀\n"
        );
        let json: serde_json::Value = serde_json::from_str(&render(&output))?;
        assert_eq!(json["findings"][0]["probe"]["expression"], source);
        Ok(())
    }

    // --- Property-based tests (#2751) ---
    //
    // The JSON report is assembled by hand so that its field order stays
    // stable for review and golden artifacts. Arbitrary text must therefore
    // remain valid JSON after every manual escaping boundary.
    proptest! {
        #[test]
        fn proptest_render_preserves_top_level_text_and_emits_valid_json(
            schema_version in any::<String>(),
            tool in any::<String>(),
            base in prop::option::of(any::<String>()),
            expression in any::<String>(),
            recommended_next_step in prop::option::of(any::<String>()),
            missing in proptest::collection::vec(any::<String>(), 0..8),
        ) {
            let mut output = sample_output(base);
            output.schema_version = schema_version.clone();
            output.tool = tool.clone();
            let finding = match output.findings.first_mut() {
                Some(finding) => finding,
                None => {
                    prop_assert!(false, "the sample output must contain a finding");
                    return Ok(());
                }
            };
            finding.probe.expression = expression;
            finding.recommended_next_step = recommended_next_step;
            finding.missing = missing;

            let rendered = render(&output);
            let value = match serde_json::from_str::<serde_json::Value>(&rendered) {
                Ok(value) => value,
                Err(error) => {
                    prop_assert!(false, "rendered report must be valid JSON: {error}\n{rendered}");
                    return Ok(());
                }
            };

            prop_assert_eq!(&value["schema_version"], &serde_json::json!(schema_version));
            prop_assert_eq!(&value["tool"], &serde_json::json!(tool));
            prop_assert!(value["findings"].is_array());
        }

        #[test]
        fn proptest_finding_serde_round_trips_arbitrary_text(
            id in any::<String>(),
            expression in any::<String>(),
            recommended_next_step in prop::option::of(any::<String>()),
            missing in proptest::collection::vec(any::<String>(), 0..8),
        ) {
            let mut finding = unknown_finding();
            finding.id = id;
            finding.probe.expression = expression;
            finding.recommended_next_step = recommended_next_step;
            finding.missing = missing;

            let serialized = match serde_json::to_string(&finding) {
                Ok(serialized) => serialized,
                Err(error) => {
                    prop_assert!(false, "Finding must serialize to JSON: {error}");
                    return Ok(());
                }
            };
            let reparsed = match serde_json::from_str::<Finding>(&serialized) {
                Ok(reparsed) => reparsed,
                Err(error) => {
                    prop_assert!(false, "serialized Finding must deserialize: {error}");
                    return Ok(());
                }
            };

            prop_assert_eq!(reparsed, finding);
        }
    }

    fn partial_scope_fixture() -> crate::analysis::PartialDiffScope {
        crate::analysis::PartialDiffScope {
            run_status: crate::analysis::PartialDiffScope::RUN_STATUS.to_string(),
            diff_identity: "sha256:abc".to_string(),
            file_budget: 2,
            line_budget: 100,
            budget_disclosures: vec![
                "RIPR_PARTIAL_DIFF_LINE_BUDGET=2001 exceeds the effective analysis-cost limit (2000); clamped to 2000".to_string(),
            ],
            selected_files: vec!["src/a.rs".to_string()],
            unselected_files: vec!["src/b.rs".to_string()],
            selected_changed_lines: 60,
            uninspected_files_lower_bound: 2,
            uninspected_changed_lines_lower_bound: 120,
            stop_reason: crate::analysis::PartialDiffStopReason::LineBudget,
            next_file_changed_lines: Some(50),
            whole_diff_budgets: None,
            over_limit_files: Vec::new(),
            line_budget_limits: Vec::new(),
            partition_identity: "b".repeat(64),
        }
    }

    #[test]
    fn render_emits_analysis_scope_block_for_partial_scope_run() -> Result<(), String> {
        let output = CheckOutput {
            partial_scope: Some(partial_scope_fixture()),
            ..sample_output(None)
        };

        let rendered = render(&output);
        let value: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("check JSON should parse: {err}"))?;
        let scope = &value["analysis_scope"];

        let cases = [
            (&scope["scope"], serde_json::json!("diff"), "scope"),
            (
                &scope["run_status"],
                serde_json::json!("limited_partial_scope"),
                "run_status",
            ),
            (
                &scope["downstream_consumable"],
                serde_json::json!(false),
                "downstream_consumable",
            ),
            (
                &scope["gate_eligibility"],
                serde_json::json!("ineligible"),
                "gate_eligibility",
            ),
            (
                &scope["selection_version"],
                serde_json::json!(crate::analysis::PARTIAL_DIFF_SELECTION_VERSION),
                "selection_version",
            ),
            (
                &scope["language_tier_version"],
                serde_json::json!(crate::analysis::PARTIAL_DIFF_LANGUAGE_TIER_VERSION),
                "language_tier_version",
            ),
            (
                &scope["diff_identity"],
                serde_json::json!("sha256:abc"),
                "diff_identity",
            ),
            (
                &scope["partition_identity"],
                serde_json::json!("b".repeat(64)),
                "partition_identity",
            ),
            (&scope["file_budget"], serde_json::json!(2), "file_budget"),
            (&scope["line_budget"], serde_json::json!(100), "line_budget"),
            (
                &scope["stop_reason"],
                serde_json::json!("line_budget"),
                "stop_reason",
            ),
            (
                &scope["selected_files"],
                serde_json::json!(["src/a.rs"]),
                "selected_files",
            ),
            (
                &scope["selected_changed_lines"],
                serde_json::json!(60),
                "selected_changed_lines",
            ),
            (
                &scope["uninspected_files_lower_bound"],
                serde_json::json!(2),
                "uninspected_files_lower_bound",
            ),
            (
                &scope["uninspected_changed_lines_lower_bound"],
                serde_json::json!(120),
                "uninspected_changed_lines_lower_bound",
            ),
        ];
        for (actual, expected, label) in cases {
            assert_eq!(actual, &expected, "unexpected analysis_scope.{label}");
        }
        assert_eq!(
            scope["budget_disclosures"].as_array().map(Vec::len),
            Some(1)
        );
        assert_eq!(
            scope["continuation"].as_str(),
            Some(
                "partial result: raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 110, then re-run; \
                 named partition continuation is not available. The whole diff exceeds the \
                 current analysis-cost limits, so each raise selects only one more part of it: \
                 to analyze every changed file, narrow the diff with a PATH argument (`ripr \
                 check <path>...`) or a nearer `--base`"
            ),
            "continuation must lead with the budget that stopped selection and, with no \
             whole-diff budget (#15484), name the narrowing route: {scope}"
        );
        Ok(())
    }

    #[test]
    fn render_omits_analysis_scope_block_for_full_scope_run() {
        let rendered = render(&sample_output(None));

        assert!(!rendered.contains("\"analysis_scope\""));
        assert!(!rendered.contains("\"gate_eligibility\""));
    }

    // ── Findings-array byte budget (#5203) ──

    fn three_finding_output() -> CheckOutput {
        let mut output = sample_output(None);
        output.findings.push(finding_with_expression(
            "second",
            20,
            ExposureClass::Exposed,
            ProbeFamily::CallDeletion,
            "values.push(1)",
        ));
        output.findings.push(finding_with_expression(
            "third",
            30,
            ExposureClass::StaticUnknown,
            ProbeFamily::SideEffect,
            "values.len()",
        ));
        output.summary.findings = 3;
        output
    }

    #[test]
    fn findings_byte_budget_bounds_array_with_disclosed_totals() -> Result<(), String> {
        use super::report::{
            CHECK_FINDINGS_BYTES_ENV, FINDINGS_BOUND_BASIS, FINDINGS_BOUND_REPAIR_ROUTE,
            FINDINGS_BOUND_RUN_STATUS, FindingsBudgetSource,
        };
        use super::report::{check_findings_byte_budget_from_env, render_with_config};
        use crate::config::RiprConfig;

        let output = three_finding_output();
        let first_id = output.findings[0].id.clone();
        // Budget 1 is robust to pretty-print width: no real finding fits in
        // one byte, so exactly the deterministic first finding renders.
        let rendered = render_with_config(
            &output,
            &RiprConfig::default(),
            Some((1, FindingsBudgetSource::Configured)),
        );
        let value: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("bounded check JSON should parse: {err}"))?;

        let findings = value["findings"]
            .as_array()
            .ok_or("bounded run must carry a findings array")?;
        assert_eq!(findings.len(), 1, "budget 1 renders exactly one finding");
        assert_eq!(findings[0]["id"], first_id, "prefix is deterministic");
        assert_eq!(
            value["summary"]["findings"], 3,
            "summary keeps full analysis counts under a render bound"
        );
        let limitations = value["run_limitations"]
            .as_array()
            .ok_or("bounded run must disclose run_limitations")?;
        assert_eq!(limitations.len(), 1, "one bound, one entry");
        let entry = &limitations[0];
        assert_eq!(entry["run_status"], FINDINGS_BOUND_RUN_STATUS);
        assert_eq!(entry["category"], FINDINGS_BOUND_RUN_STATUS);
        assert_eq!(entry["basis"], FINDINGS_BOUND_BASIS);
        assert_eq!(entry["downstream_consumable"], false);
        assert_eq!(entry["repair_route"], FINDINGS_BOUND_REPAIR_ROUTE);
        let message = entry["message"].as_str().ok_or("entry needs a message")?;
        assert!(
            message.contains("1 of 3"),
            "message must reconcile rendered/total: {message}"
        );
        assert!(
            message.contains(CHECK_FINDINGS_BYTES_ENV),
            "message must name the applied limit: {message}"
        );

        // The parser behind the configured source: tested here through the
        // injectable reader (unit tests never touch process env).
        assert_eq!(
            check_findings_byte_budget_from_env(
                CHECK_FINDINGS_BYTES_ENV,
                999,
                Err(std::env::VarError::NotPresent),
            ),
            Ok(Some((999, FindingsBudgetSource::Default)))
        );
        Ok(())
    }

    #[test]
    fn bounded_findings_document_discloses_document_complete_in_analysis_outcome()
    -> Result<(), String> {
        use super::report::{FindingsBudgetSource, render_with_config};
        use crate::config::RiprConfig;
        // #9010: analysis_complete stays the analysis verdict; only a
        // budget-bounded document adds `document_complete: false` + counts.
        let outcome = AnalysisOutcome::new(
            AnalysisOutcomeKind::CompleteWithFindings,
            AnalysisIdentity::default(),
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 3,
                candidate_line_count: 3,
                probe_count: 3,
                finding_count: 3,
            },
            Vec::new(),
        )?;
        let mut output = three_finding_output();
        output.analysis_outcome = Some(outcome);
        let parse = |raw: &str| -> Result<serde_json::Value, String> {
            serde_json::from_str(raw).map_err(|error| error.to_string())
        };

        let bounded = parse(&render_with_config(
            &output,
            &RiprConfig::default(),
            Some((1, FindingsBudgetSource::Configured)),
        ))?;
        let envelope = &bounded["analysis_outcome"];
        assert_eq!(envelope["analysis_complete"], true);
        assert_eq!(envelope["outcome"]["kind"], "complete_with_findings");
        assert_eq!(envelope["document_complete"], false);
        assert_eq!(envelope["findings_rendered"], 1);
        assert_eq!(envelope["findings_total"], 3);
        assert_eq!(
            bounded["findings"].as_array().map(Vec::len),
            Some(1),
            "the disclosed rendered count matches the array"
        );

        let unbounded = parse(&render_with_config(&output, &RiprConfig::default(), None))?;
        assert!(unbounded["analysis_outcome"]["analysis_complete"] == true);
        assert!(
            unbounded["analysis_outcome"]
                .get("document_complete")
                .is_none(),
            "unbounded runs stay byte-identical: no document_complete member"
        );
        // A budget that does not engage is unbounded output too.
        let roomy = parse(&render_with_config(
            &output,
            &RiprConfig::default(),
            Some((usize::MAX / 2, FindingsBudgetSource::Configured)),
        ))?;
        assert!(roomy["analysis_outcome"].get("document_complete").is_none());
        Ok(())
    }

    #[test]
    fn check_findings_completeness_at_byte_boundary() -> Result<(), String> {
        use super::report::{FindingsBudgetSource, render_with_config};
        use crate::config::RiprConfig;
        let config = RiprConfig::default();
        let mut output = three_finding_output();
        for finding in &output.findings {
            output.summary.increment_exposure_class(&finding.class);
        }
        // The budget keeps the highest-priority finding first (#10093), so the
        // boundary is that finding's byte size, not the sort-order first.
        let lead_raw = render_with_config(
            &output,
            &config,
            Some((1, FindingsBudgetSource::Configured)),
        );
        let lead_value: serde_json::Value =
            serde_json::from_str(&lead_raw).map_err(|e| e.to_string())?;
        let lead_id = lead_value["findings"][0]["id"]
            .as_str()
            .ok_or("lead finding id")?
            .to_string();
        let lead = output
            .findings
            .iter()
            .find(|finding| finding.id == lead_id)
            .ok_or("lead finding must be one of the analyzed findings")?;
        let mut first = String::new();
        super::report::finding_json(&mut first, lead, 2);
        let exact = first.len();
        for (budget, expected) in [(exact - 1, 1usize), (exact, 2), (exact + 1, 2)] {
            let raw = render_with_config(
                &output,
                &config,
                Some((budget, FindingsBudgetSource::Configured)),
            );
            let value: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            let rows = value["findings"].as_array().ok_or("findings missing")?;
            assert_eq!(rows.len(), expected, "budget {budget}, first bytes {exact}");
            assert_eq!(value["summary"]["findings"], 3);
            assert_eq!(value["run_limitations"][0]["downstream_consumable"], false);
            assert!(
                value["run_limitations"][0]["message"]
                    .as_str()
                    .is_some_and(|m| m.contains(&format!("{expected} of 3")) && m.contains("=0"))
            );
            for actual in rows {
                let original = output
                    .findings
                    .iter()
                    .find(|finding| actual["id"] == finding.id.as_str())
                    .ok_or("rendered finding must be an analyzed finding")?;
                assert_eq!(actual["classification"], original.class.as_str());
            }
            println!(
                "BOUNDARY budget={budget} first_bytes={exact} rendered={expected} total=3 disclosed=true"
            );
        }
        let mut empty = output.clone();
        empty.findings.clear();
        empty.summary = Summary::default();
        let raw = render_with_config(&empty, &config, Some((1, FindingsBudgetSource::Configured)));
        let value: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        assert_eq!(value["findings"], serde_json::json!([]));
        assert_eq!(value["summary"]["findings"], 0);
        assert!(value.get("run_limitations").is_none());
        let tiny = render_with_config(
            &output,
            &config,
            Some((1, FindingsBudgetSource::Configured)),
        );
        let full = render_with_config(&output, &config, None);
        let tiny: serde_json::Value = serde_json::from_str(&tiny).map_err(|e| e.to_string())?;
        let full: serde_json::Value = serde_json::from_str(&full).map_err(|e| e.to_string())?;
        assert_eq!(tiny["summary"], full["summary"]);
        assert_eq!(full["findings"].as_array().map(Vec::len), Some(3));
        let mut severe = output.clone();
        severe.findings[2].class = ExposureClass::NoStaticPath;
        severe.summary.static_unknown -= 1;
        severe.summary.no_static_path = 1;
        let bounded = render_with_config(
            &severe,
            &config,
            Some((1, FindingsBudgetSource::Configured)),
        );
        let unbounded = render_with_config(&severe, &config, None);
        let bounded: serde_json::Value =
            serde_json::from_str(&bounded).map_err(|e| e.to_string())?;
        let unbounded: serde_json::Value =
            serde_json::from_str(&unbounded).map_err(|e| e.to_string())?;
        assert_eq!(bounded["summary"]["no_static_path"], 1);
        // #10093: the budget keeps the warning-severity gap instead of the
        // sort-order first note.
        assert_eq!(bounded["findings"][0]["severity"], "warning");
        assert_eq!(unbounded["findings"][2]["severity"], "warning");
        assert_eq!(unbounded["findings"][2]["id"], severe.findings[2].id);
        assert_eq!(bounded["findings"][0]["id"], severe.findings[2].id);
        assert_eq!(bounded["findings"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            bounded["run_limitations"][0]["downstream_consumable"],
            false
        );
        println!(
            "SEVERE kept warning identity={} preserved_total=1 disclosed=true recovered=true",
            severe.findings[2].id
        );
        println!(
            "EMPTY rendered=0 total=0 limited=false; FULL rendered=3 total=3; SUMMARY unchanged"
        );
        Ok(())
    }

    #[test]
    fn findings_byte_budget_keeps_actionable_findings_over_file_order() -> Result<(), String> {
        use super::report::{FindingsBudgetSource, render_with_config};
        use crate::config::RiprConfig;
        use crate::domain::SourceCurrentness;

        // Sort order is a.rs (exposed x2, unknown), then z.rs (weakly_exposed,
        // base-side reachable_unrevealed). A file-order prefix would keep only
        // a.rs; the priority order keeps the candidate-current gap in z.rs.
        let mut output = sample_output(None);
        output.findings = vec![
            finding_with_expression_in_file(
                "src/a.rs",
                "a1",
                10,
                ExposureClass::Exposed,
                ProbeFamily::CallDeletion,
                "values.push(1)",
                vec![],
            ),
            finding_with_expression_in_file(
                "src/a.rs",
                "a2",
                11,
                ExposureClass::Exposed,
                ProbeFamily::CallDeletion,
                "values.push(2)",
                vec![],
            ),
            finding_with_expression_in_file(
                "src/a.rs",
                "a3",
                12,
                ExposureClass::StaticUnknown,
                ProbeFamily::SideEffect,
                "values.len()",
                vec![],
            ),
            finding_with_expression_in_file(
                "src/z.rs",
                "z1",
                967,
                ExposureClass::WeaklyExposed,
                ProbeFamily::ReturnValue,
                "map.insert(key, value)",
                vec![],
            ),
            finding_with_expression_in_file(
                "src/z.rs",
                "z2",
                970,
                ExposureClass::ReachableUnrevealed,
                ProbeFamily::Predicate,
                "a > b",
                vec![],
            ),
        ];
        output.findings[4].source_currentness = SourceCurrentness::BaseDeleted;
        let config = RiprConfig::default();
        let ids = |value: &serde_json::Value| -> Result<Vec<String>, String> {
            value["findings"]
                .as_array()
                .ok_or("findings array")?
                .iter()
                .map(|row| {
                    row["id"]
                        .as_str()
                        .map(str::to_string)
                        .ok_or("finding id".to_string())
                })
                .collect()
        };
        let parse = |raw: &str| -> Result<serde_json::Value, String> {
            serde_json::from_str(raw).map_err(|error| error.to_string())
        };

        // Budget 1: only the top-priority finding, the candidate-current
        // weakly_exposed one in the LAST file, not the file-order first.
        let one = parse(&render_with_config(
            &output,
            &config,
            Some((1, FindingsBudgetSource::Configured)),
        ))?;
        assert_eq!(ids(&one)?, vec![output.findings[3].id.clone()]);
        let message = one["run_limitations"][0]["message"]
            .as_str()
            .ok_or("limitation message")?;
        assert!(message.contains("1 of 5"), "{message}");
        assert!(message.contains("omitted 4:"), "{message}");
        assert!(
            message.contains("exposed=2") && message.contains("static_unknown=1"),
            "per-class dropped counts: {message}"
        );
        assert!(
            message.contains("reachable_unrevealed=1"),
            "per-class dropped counts: {message}"
        );
        assert!(
            message.contains("src/a.rs=3") && message.contains("src/z.rs=1"),
            "per-file dropped counts: {message}"
        );
        assert!(
            message.contains("1 base-side or unresolved-currentness"),
            "{message}"
        );
        assert!(message.contains("=0 for the full set"), "{message}");
        assert_eq!(one["summary"]["findings"], output.summary.findings);

        // Budget between one and two payloads: two kept (weakly_exposed, then
        // the exposed/unknown tier per key), emitted in sort order, with the
        // alignment computed over exactly the kept findings.
        let mut lead = String::new();
        super::report::finding_json(&mut lead, &output.findings[3], 2);
        let two = parse(&render_with_config(
            &output,
            &config,
            Some((lead.len(), FindingsBudgetSource::Configured)),
        ))?;
        let two_ids = ids(&two)?;
        assert_eq!(two_ids.len(), 2, "{two_ids:?}");
        assert_eq!(
            two_ids[1], output.findings[3].id,
            "kept set is in sort order"
        );
        assert_eq!(
            two_ids[0], output.findings[2].id,
            "next by priority: unknown"
        );

        // Negative: a budget that does not engage keeps every finding in the
        // unchanged sort order.
        let all = parse(&render_with_config(
            &output,
            &config,
            Some((usize::MAX / 2, FindingsBudgetSource::Configured)),
        ))?;
        let expected: Vec<String> = output.findings.iter().map(|f| f.id.clone()).collect();
        assert_eq!(ids(&all)?, expected);
        assert!(all.get("run_limitations").is_none());
        Ok(())
    }

    #[test]
    fn findings_priority_next_step_breaks_class_ties_before_sort_order() -> Result<(), String> {
        use super::report::{FindingsBudgetSource, render_with_config};
        use crate::config::RiprConfig;

        // Same class, same currentness, same file: only the later finding in
        // sort order carries a recommended next step, so it is kept first.
        let mut output = sample_output(None);
        output.findings = ["early", "late"]
            .iter()
            .enumerate()
            .map(|(index, name)| {
                finding_with_expression_in_file(
                    "src/a.rs",
                    name,
                    10 + 10 * index,
                    ExposureClass::WeaklyExposed,
                    ProbeFamily::ReturnValue,
                    "value",
                    vec![],
                )
            })
            .collect();
        let kept_id = |output: &CheckOutput| -> Result<String, String> {
            let raw = render_with_config(
                output,
                &RiprConfig::default(),
                Some((1, FindingsBudgetSource::Configured)),
            );
            let value: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            value["findings"][0]["id"]
                .as_str()
                .map(str::to_string)
                .ok_or("kept finding id".to_string())
        };
        // Control: no next step on either, the sort order decides.
        assert_eq!(kept_id(&output)?, output.findings[0].id);
        output.findings[1].recommended_next_step =
            Some("Add an exact assertion for the boundary.".to_string());
        assert_eq!(
            kept_id(&output)?,
            output.findings[1].id,
            "a recommended next step outranks sort order within one class"
        );
        Ok(())
    }

    #[test]
    fn findings_priority_ties_keep_sort_order_and_name_extra_files() -> Result<(), String> {
        use super::report::{FindingsBudgetSource, render_with_config};
        use crate::config::RiprConfig;

        // Equal priority keys fall back to the deterministic sort order, so
        // the kept finding is the first one, never an arbitrary one. Seven
        // files exercise the bounded per-file listing.
        let mut output = sample_output(None);
        output.findings = (0..7)
            .map(|index| {
                finding_with_expression_in_file(
                    &format!("src/f{index}.rs"),
                    &format!("f{index}"),
                    10 + index,
                    ExposureClass::WeaklyExposed,
                    ProbeFamily::ReturnValue,
                    "value",
                    vec![],
                )
            })
            .collect();
        let raw = render_with_config(
            &output,
            &RiprConfig::default(),
            Some((1, FindingsBudgetSource::Configured)),
        );
        let value: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        assert_eq!(value["findings"][0]["id"], output.findings[0].id.as_str());
        let message = value["run_limitations"][0]["message"]
            .as_str()
            .ok_or("limitation message")?;
        assert!(message.contains("omitted 6:"), "{message}");
        assert!(message.contains("weakly_exposed=6"), "{message}");
        assert!(message.contains("(+1 more file(s))"), "{message}");
        assert!(!message.contains("base-side"), "{message}");
        Ok(())
    }

    #[test]
    fn findings_byte_budget_zero_renders_first_finding_only() -> Result<(), String> {
        use super::report::{FindingsBudgetSource, render_with_config};
        use crate::config::RiprConfig;

        // Degenerate explicit budget: first-always still holds, so a nonempty
        // analysis never yields an empty prefix.
        let output = three_finding_output();
        let rendered = render_with_config(
            &output,
            &RiprConfig::default(),
            Some((0, FindingsBudgetSource::Configured)),
        );
        let value: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("bounded check JSON should parse: {err}"))?;
        assert_eq!(value["findings"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            value["run_limitations"][0]["run_status"],
            super::report::FINDINGS_BOUND_RUN_STATUS
        );
        Ok(())
    }

    #[test]
    fn unbounded_and_huge_budget_renders_are_byte_identical() {
        use super::report::{FindingsBudgetSource, render_with_config};
        use crate::config::RiprConfig;

        let output = three_finding_output();
        let config = RiprConfig::default();
        let unbounded = render_with_config(&output, &config, None);
        let huge = render_with_config(
            &output,
            &config,
            Some((usize::MAX, FindingsBudgetSource::Default)),
        );
        assert_eq!(
            huge, unbounded,
            "an unengaged budget must not change one byte"
        );
        assert_eq!(
            render(&output),
            unbounded,
            "the default budget leaves small runs untouched"
        );
        assert!(!unbounded.contains("\"run_limitations\""));
    }

    #[test]
    fn findings_byte_budget_env_parser_fails_closed() -> Result<(), String> {
        use super::report::{
            CHECK_FINDINGS_BYTES_ENV, FindingsBudgetSource, check_findings_byte_budget_from_env,
        };

        assert_eq!(
            check_findings_byte_budget_from_env(
                CHECK_FINDINGS_BYTES_ENV,
                700,
                Ok("12".to_string())
            ),
            Ok(Some((12, FindingsBudgetSource::Configured)))
        );
        assert_eq!(
            check_findings_byte_budget_from_env(CHECK_FINDINGS_BYTES_ENV, 700, Ok("0".to_string())),
            Ok(None),
            "exact `0` is the unbounded opt-out"
        );
        // #4529: unparseable values are errors naming the variable, never the
        // opt-out; #4606: only the exact spelling `0` opts out.
        for value in ["-1", "not-a-number", "1k", "", "1.5", "+0", "00"] {
            let Err(error) = check_findings_byte_budget_from_env(
                CHECK_FINDINGS_BYTES_ENV,
                700,
                Ok(value.to_string()),
            ) else {
                return Err(format!(
                    "`{value}` must be refused, not a cap or the opt-out"
                ));
            };
            if !(error.starts_with("RIPR_CHECK_FINDINGS_BYTES `")
                && error.contains("or 0 to remove the cap"))
            {
                return Err(format!(
                    "error must name the variable and the repair: {error}"
                ));
            }
        }
        let Err(error) = check_findings_byte_budget_from_env(
            CHECK_FINDINGS_BYTES_ENV,
            700,
            Err(std::env::VarError::NotUnicode(std::ffi::OsString::new())),
        ) else {
            return Err("a non-UTF-8 value must be refused".to_string());
        };
        assert!(
            error.contains("is not valid UTF-8"),
            "non-UTF-8 refusal must say so: {error}"
        );
        Ok(())
    }

    #[test]
    fn bounded_alignment_covers_rendered_prefix_only() -> Result<(), String> {
        use super::report::{FindingsBudgetSource, render_with_config};
        use crate::config::RiprConfig;

        // Same aligning pair as the presentation-text projection test: the
        // declaration groups its adjacent literal when both render.
        let mut output = sample_output(None);
        output.findings = vec![
            finding_with_expression(
                "decl",
                46,
                ExposureClass::WeaklyExposed,
                ProbeFamily::FieldConstruction,
                "pub const APPLE_M3_AIR_DEVICE_LABELS_TEXT: &str =",
            ),
            finding_with_expression(
                "literal",
                47,
                ExposureClass::StaticUnknown,
                ProbeFamily::StaticUnknown,
                "\"apple-m3-air-cpu-neon = M3 MacBook Air Apple CPU/NEON lane\";",
            ),
        ];
        let config = RiprConfig::default();
        let full = render_with_config(&output, &config, None);
        let full_value: serde_json::Value = serde_json::from_str(&full)
            .map_err(|err| format!("full check JSON should parse: {err}"))?;
        assert_eq!(
            full_value["finding_alignment"]["summary"]["raw_signals"], 2,
            "control: the pair aligns when whole"
        );

        // Budget 1 renders the declaration only; alignment must cover the
        // rendered prefix (raw_signals 1, spans on line 46) so the document
        // never references the omitted finding.
        let bounded = render_with_config(
            &output,
            &config,
            Some((1, FindingsBudgetSource::Configured)),
        );
        let bounded_value: serde_json::Value = serde_json::from_str(&bounded)
            .map_err(|err| format!("bounded check JSON should parse: {err}"))?;
        assert_eq!(bounded_value["findings"].as_array().map(Vec::len), Some(1));
        let alignment = &bounded_value["finding_alignment"];
        assert!(
            alignment.is_object(),
            "the lone declaration still aligns: {bounded_value}"
        );
        assert_eq!(alignment["summary"]["raw_signals"], 1);
        assert_eq!(alignment["items"][0]["raw_group_size"], 1);
        assert_eq!(alignment["items"][0]["raw_spans"][0]["start_line"], 46);
        assert_eq!(alignment["items"][0]["raw_spans"][0]["end_line"], 46);
        assert_eq!(
            alignment["items"][0]["raw_spans"].as_array().map(Vec::len),
            Some(1),
            "no span may reference the omitted finding: {alignment}"
        );
        Ok(())
    }

    #[test]
    fn render_adds_presentation_text_finding_alignment_when_supported() -> Result<(), String> {
        let output = CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.2".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("."),
            base: None,
            summary: Summary::default(),
            findings: vec![
                finding_with_expression(
                    "decl",
                    46,
                    ExposureClass::Exposed,
                    ProbeFamily::FieldConstruction,
                    "pub const APPLE_M3_AIR_DEVICE_LABELS_TEXT: &str =",
                ),
                finding_with_expression(
                    "literal",
                    47,
                    ExposureClass::StaticUnknown,
                    ProbeFamily::StaticUnknown,
                    "\"apple-m3-air-cpu-neon = M3 MacBook Air Apple CPU/NEON lane\";",
                ),
            ],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        };

        let rendered = render(&output);
        let value: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("check JSON should parse: {err}"))?;
        let alignment = &value["finding_alignment"];

        assert_eq!(alignment["scope"], "supported_classes");
        assert_eq!(alignment["summary"]["raw_signals"], 2);
        assert_eq!(alignment["summary"]["canonical_items"], 1);
        assert_eq!(alignment["summary"]["aligned_raw_findings"], 2);
        assert_eq!(alignment["summary"]["static_limitations"], 1);
        assert_eq!(alignment["summary"]["repair_route_coverage"], 0);
        assert_eq!(
            alignment["summary"]["actionable_items_without_repair_route"],
            0
        );
        assert_eq!(alignment["summary"]["verify_command_coverage"], 0);
        assert_eq!(
            alignment["summary"]["actionable_items_without_verify_command"],
            0
        );
        assert_eq!(
            alignment["items"][0]["canonical_gap_id"],
            "presentation_text::APPLE_M3_AIR_DEVICE_LABELS_TEXT"
        );
        assert_eq!(
            alignment["items"][0]["group_reason"],
            "declaration_and_literal_same_text_constant"
        );
        assert_eq!(alignment["items"][0]["raw_group_size"], 2);
        assert_eq!(alignment["items"][0]["gap_state"], "static_limitation");
        assert_eq!(alignment["items"][0]["actionability"], "inspect_visibility");
        assert_eq!(alignment["items"][0]["primary_anchor"]["line"], 46);
        assert_eq!(
            alignment["items"][0]["primary_anchor"]["reason"],
            "declaration_line_for_grouped_constant"
        );
        assert_eq!(alignment["items"][0]["raw_spans"][0]["start_line"], 46);
        assert_eq!(alignment["items"][0]["raw_spans"][0]["end_line"], 46);
        assert_eq!(alignment["items"][0]["raw_spans"][1]["start_line"], 47);
        assert_eq!(alignment["items"][0]["raw_spans"][1]["end_line"], 47);
        assert!(alignment["items"][0]["repair_route"].is_null());
        assert_eq!(
            alignment["items"][0]["static_limitations"][0]["category"],
            "presentation_text_visibility_unknown"
        );
        assert_eq!(
            alignment["items"][0]["presentation_text"]["text_literal"],
            "apple-m3-air-cpu-neon = M3 MacBook Air Apple CPU/NEON lane"
        );
        assert!(
            !alignment["items"][0]["recommended_repair"]
                .as_str()
                .unwrap_or_default()
                .contains("mutation")
        );
        Ok(())
    }

    #[test]
    fn render_projects_presentation_text_visibility_and_observer_states() -> Result<(), String> {
        let golden = RelatedTest {
            name: "report_golden_observes_label".to_string(),
            file: PathBuf::from("tests/golden/report_output.rs"),
            line: 22,
            oracle: None,
            oracle_kind: OracleKind::Snapshot,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        };
        let output = CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.2".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("."),
            base: None,
            summary: Summary::default(),
            findings: vec![
                finding_with_expression_in_file(
                    "src/help.rs",
                    "help-decl",
                    18,
                    ExposureClass::Exposed,
                    ProbeFamily::FieldConstruction,
                    "pub const HELP_DEVICE_LABEL: &str =",
                    vec![],
                ),
                finding_with_expression_in_file(
                    "src/help.rs",
                    "help-literal",
                    19,
                    ExposureClass::WeaklyExposed,
                    ProbeFamily::StaticUnknown,
                    "\"Device label\";",
                    vec![],
                ),
                finding_with_expression_in_file(
                    "src/report.rs",
                    "report-decl",
                    27,
                    ExposureClass::Exposed,
                    ProbeFamily::FieldConstruction,
                    "pub const REPORT_DEVICE_LABEL: &str =",
                    vec![golden],
                ),
                finding_with_expression_in_file(
                    "src/report.rs",
                    "report-literal",
                    28,
                    ExposureClass::Exposed,
                    ProbeFamily::StaticUnknown,
                    "\"Report label\";",
                    vec![],
                ),
            ],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        };

        let rendered = render(&output);
        let value: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("check JSON should parse: {err}"))?;
        let alignment = &value["finding_alignment"];

        assert_eq!(alignment["summary"]["canonical_items"], 2);
        assert_eq!(alignment["summary"]["actionable_gaps"], 1);
        assert_eq!(alignment["summary"]["repair_route_coverage"], 1);
        assert_eq!(
            alignment["summary"]["actionable_items_without_repair_route"],
            0
        );
        assert_eq!(alignment["summary"]["verify_command_coverage"], 1);
        assert_eq!(
            alignment["summary"]["actionable_items_without_verify_command"],
            0
        );
        assert_eq!(alignment["summary"]["already_observed"], 1);
        assert_eq!(
            alignment["summary"]["presentation_text_actionable_output_repairs"],
            1
        );
        assert_eq!(alignment["items"][0]["gap_state"], "actionable");
        assert_eq!(
            alignment["items"][0]["presentation_text"]["recommended_observer"],
            "cli_help_output"
        );
        assert_eq!(
            alignment["items"][0]["presentation_text"]["repair_kind"],
            "output_observer"
        );
        assert_eq!(
            alignment["items"][0]["repair_route"]["repair_kind"],
            "output_observer"
        );
        assert_eq!(
            alignment["items"][0]["presentation_text"]["target_test_type"],
            "help_output_snapshot"
        );
        assert_eq!(
            alignment["items"][0]["repair_route"]["target_test_type"],
            "help_output_snapshot"
        );
        assert_eq!(
            alignment["items"][0]["presentation_text"]["suggested_assertion"],
            "Assert CLI help output includes the HELP_DEVICE_LABEL text."
        );
        assert_eq!(
            alignment["items"][0]["repair_route"]["suggested_assertion"],
            "Assert CLI help output includes the HELP_DEVICE_LABEL text."
        );
        assert_eq!(alignment["items"][1]["gap_state"], "already_observed");
        assert!(alignment["items"][1]["repair_route"].is_null());
        assert_eq!(
            alignment["items"][1]["presentation_text"]["observer"],
            "golden"
        );
        assert_eq!(
            alignment["items"][1]["presentation_text"]["repair_kind"],
            "no_action"
        );
        assert_eq!(
            alignment["items"][1]["related_test"]["name"],
            "report_golden_observes_label"
        );
        Ok(())
    }

    #[test]
    fn render_projects_config_policy_alignment_states() -> Result<(), String> {
        let golden = RelatedTest {
            name: "schema_render_golden_observes_field".to_string(),
            file: PathBuf::from("tests/golden/schema_output.rs"),
            line: 31,
            oracle: None,
            oracle_kind: OracleKind::Snapshot,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        };
        let output = CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.2".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("."),
            base: None,
            summary: Summary::default(),
            findings: vec![
                finding_with_expression_in_file(
                    "src/policy.rs",
                    "policy-decl",
                    14,
                    ExposureClass::Exposed,
                    ProbeFamily::FieldConstruction,
                    "pub const INTERNAL_POLICY_LABEL: &str =",
                    vec![],
                ),
                finding_with_expression_in_file(
                    "src/policy.rs",
                    "policy-literal",
                    15,
                    ExposureClass::StaticUnknown,
                    ProbeFamily::StaticUnknown,
                    "\"internal policy label\";",
                    vec![],
                ),
                finding_with_expression_in_file(
                    "src/report_config.rs",
                    "report-policy-decl",
                    22,
                    ExposureClass::Exposed,
                    ProbeFamily::FieldConstruction,
                    "pub const REPORT_POLICY_LABEL: &str =",
                    vec![],
                ),
                finding_with_expression_in_file(
                    "src/report_config.rs",
                    "report-policy-literal",
                    23,
                    ExposureClass::WeaklyExposed,
                    ProbeFamily::StaticUnknown,
                    "\"Policy label\";",
                    vec![],
                ),
                finding_with_expression_in_file(
                    "src/schema.rs",
                    "schema-decl",
                    31,
                    ExposureClass::Exposed,
                    ProbeFamily::FieldConstruction,
                    "pub const SCHEMA_POLICY_FIELD: &str =",
                    vec![golden],
                ),
                finding_with_expression_in_file(
                    "src/schema.rs",
                    "schema-literal",
                    32,
                    ExposureClass::Exposed,
                    ProbeFamily::StaticUnknown,
                    "\"policy\";",
                    vec![],
                ),
                finding_with_expression_in_file(
                    "src/config_registry.rs",
                    "opaque-decl",
                    58,
                    ExposureClass::Exposed,
                    ProbeFamily::FieldConstruction,
                    "pub const OPAQUE_CONFIG_LABEL: &str =",
                    vec![],
                ),
                finding_with_expression_in_file(
                    "src/config_registry.rs",
                    "opaque-literal",
                    59,
                    ExposureClass::StaticUnknown,
                    ProbeFamily::StaticUnknown,
                    "\"Opaque label\";",
                    vec![],
                ),
            ],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        };

        let rendered = render(&output);
        let value: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("check JSON should parse: {err}"))?;
        let alignment = &value["finding_alignment"];

        assert_eq!(
            alignment["supported_evidence_classes"][1],
            "config_or_policy_constant"
        );
        assert_eq!(alignment["summary"]["canonical_items"], 4);
        assert_eq!(alignment["summary"]["config_policy_constant_total"], 4);
        assert_eq!(alignment["summary"]["config_policy_internal_only"], 1);
        assert_eq!(
            alignment["summary"]["config_policy_actionable_output_observer"],
            1
        );
        assert_eq!(alignment["summary"]["repair_route_coverage"], 1);
        assert_eq!(
            alignment["summary"]["actionable_items_without_repair_route"],
            0
        );
        assert_eq!(alignment["summary"]["verify_command_coverage"], 1);
        assert_eq!(
            alignment["summary"]["actionable_items_without_verify_command"],
            0
        );
        assert_eq!(alignment["summary"]["config_policy_observed"], 1);
        assert_eq!(alignment["summary"]["config_policy_static_limitations"], 1);
        assert_eq!(alignment["items"][0]["gap_state"], "internal_only");
        assert_eq!(
            alignment["items"][0]["config_policy"]["role"],
            "internal_policy_metadata"
        );
        assert_eq!(alignment["items"][1]["gap_state"], "actionable");
        assert_eq!(
            alignment["items"][1]["config_policy"]["target_test_type"],
            "report_render_or_golden"
        );
        assert_eq!(
            alignment["items"][1]["repair_route"]["repair_kind"],
            "output_observer"
        );
        assert_eq!(
            alignment["items"][1]["repair_route"]["target_test_type"],
            "report_render_or_golden"
        );
        assert_eq!(alignment["items"][2]["gap_state"], "already_observed");
        assert!(alignment["items"][2]["repair_route"].is_null());
        assert_eq!(alignment["items"][2]["config_policy"]["observer"], "golden");
        assert_eq!(alignment["items"][3]["gap_state"], "static_limitation");
        assert_eq!(
            alignment["items"][3]["static_limitations"][0]["category"],
            "opaque_config_lookup"
        );
        assert!(alignment["items"][0]["presentation_text"].is_null());
        Ok(())
    }

    #[test]
    fn render_omits_finding_alignment_without_supported_items() -> Result<(), String> {
        let output = sample_output(None);
        let rendered = render(&output);
        let value: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("check JSON should parse: {err}"))?;

        assert!(value.get("finding_alignment").is_none());
        Ok(())
    }

    #[test]
    fn finding_json_uses_strongest_related_test_for_oracle_summary() {
        let mut finding = unknown_finding();
        finding.related_tests = vec![
            RelatedTest {
                name: "smoke_test".to_string(),
                file: PathBuf::from("tests/smoke.rs"),
                line: 10,
                oracle: Some("assert!(ok())".to_string()),
                oracle_kind: OracleKind::RelationalCheck,
                oracle_strength: OracleStrength::Weak,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            },
            RelatedTest {
                name: "strict_check".to_string(),
                file: PathBuf::from("tests/strict.rs"),
                line: 21,
                oracle: Some("assert_eq!(value, 42)".to_string()),
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            },
        ];

        let mut out = String::new();
        finding_json(&mut out, &finding, 0);

        assert!(out.contains("\"oracle_strength\": \"strong\""));
        assert!(out.contains("\"oracle_kind\": \"exact_value\""));
    }

    /// #11228: on an oracle-strength tie the JSON oracle summary describes the
    /// same row the shared selector (card, packet, headline) names: the first.
    #[test]
    fn finding_json_oracle_summary_and_shared_selector_agree_on_a_tie() {
        let row = |name: &str, line: usize, kind: OracleKind| RelatedTest {
            name: name.to_string(),
            file: PathBuf::from("tests/pricing.test.ts"),
            line,
            oracle: Some("expect(discount(200)).toBe(180)".to_string()),
            oracle_kind: kind,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        };
        let mut finding = unknown_finding();
        finding.language = Some(crate::domain::LanguageId::TypeScript);
        finding.related_tests = vec![
            row("big", 5, OracleKind::ExactValue),
            row("small", 6, OracleKind::ExactErrorVariant),
        ];
        let picked =
            crate::output::related_test_miss::strongest_related_test(&finding.related_tests)
                .map(|t| t.name.clone());
        assert_eq!(picked.as_deref(), Some("big"));

        let mut out = String::new();
        finding_json(&mut out, &finding, 0);
        // The finding emits one `oracle_kind` per related-test row and then
        // the summary. Two rows (exact_value, exact_error_variant) plus a
        // summary naming the first tied row gives two exact_value and one
        // exact_error_variant; a summary naming the last tied row flips the
        // counts.
        assert_eq!(
            out.matches("\"oracle_kind\": \"exact_value\"").count(),
            2,
            "{out}"
        );
        assert_eq!(
            out.matches("\"oracle_kind\": \"exact_error_variant\"")
                .count(),
            1,
            "{out}"
        );
    }

    #[test]
    fn finding_json_formats_observed_value_context_labels() {
        let mut finding = unknown_finding();
        finding.activation.observed_values.push(ValueFact {
            line: 33,
            text: "assert_eq!(actual, expected)".to_string(),
            value: "actual = 10".to_string(),
            context: ValueContext::AssertionArgument,
        });

        let mut out = String::new();
        finding_json(&mut out, &finding, 0);

        assert!(out.contains("source assertion argument value actual = 10 at line 33"));
    }

    #[test]
    fn finding_json_defaults_oracle_summary_when_related_tests_are_empty() {
        let finding = unknown_finding();
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        assert!(out.contains("\"oracle_kind\": \"unknown\""));
        assert!(out.contains("\"oracle_strength\": \"none\""));
    }

    #[test]
    fn finding_json_limits_evidence_path_related_tests_to_five_entries() {
        let mut finding = unknown_finding();
        finding.related_tests = (0..6)
            .map(|index| RelatedTest {
                name: format!("test_case_{index}"),
                file: PathBuf::from("tests/json_contract.rs"),
                line: 100 + index,
                oracle: Some(format!("assert_eq!(actual, {index});")),
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            })
            .collect();
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        assert!(out.contains("test_case_0 uses strong exact value oracle"));
        assert!(out.contains("test_case_4 uses strong exact value oracle"));
        assert!(!out.contains("test_case_5 uses strong exact value oracle"));
    }

    #[test]
    fn finding_json_emits_related_tests_total_and_caps_array_at_eight() {
        // Behavioral proof of the related_tests_total cap fix:
        //   - `related_tests_total` always reflects the PRE-cap count.
        //   - `related_tests` array is bounded to MAX_RELATED_TESTS_PER_FINDING_JSON (8).
        //   - Tests beyond the cap are elided from the serialized array (size fix).
        //   - Classification and finding count are untouched (fail-closed-safe).
        let mut finding = unknown_finding();
        finding.related_tests = (0..12)
            .map(|index| RelatedTest {
                name: format!("test_over_cap_{index}"),
                file: PathBuf::from("tests/big_suite.rs"),
                line: 200 + index,
                oracle: Some(format!("assert_eq!(val, {index});")),
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            })
            .collect();
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        // Total count must reflect all 12 (pre-cap).
        assert!(
            out.contains("\"related_tests_total\": 12"),
            "related_tests_total must be 12 (pre-cap): {out}"
        );
        // First 8 tests must be serialized (tests 0-7).
        assert!(
            out.contains("\"name\": \"test_over_cap_7\""),
            "test 7 must be present (within cap): {out}"
        );
        // Tests 8-11 must be elided (beyond cap).
        assert!(
            !out.contains("\"name\": \"test_over_cap_8\""),
            "test 8 must be elided (beyond cap=8): {out}"
        );
        assert!(
            !out.contains("\"name\": \"test_over_cap_11\""),
            "test 11 must be elided (beyond cap=8): {out}"
        );
        // Classification must be unaffected.
        assert!(
            out.contains("\"classification\": \"static_unknown\""),
            "classification must be unchanged: {out}"
        );
    }

    #[test]
    fn finding_json_emits_related_tests_total_zero_when_no_related_tests() {
        let finding = unknown_finding();
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        assert!(
            out.contains("\"related_tests_total\": 0"),
            "related_tests_total must be 0 when no related tests: {out}"
        );
        assert!(
            out.contains("\"related_tests\": ["),
            "related_tests array must still be present: {out}"
        );
    }

    #[test]
    fn finding_json_emits_related_tests_total_matching_count_when_under_cap() {
        let mut finding = unknown_finding();
        finding.related_tests = (0..3)
            .map(|index| RelatedTest {
                name: format!("small_suite_{index}"),
                file: PathBuf::from("tests/small.rs"),
                line: 10 + index,
                oracle: None,
                oracle_kind: OracleKind::SmokeOnly,
                oracle_strength: OracleStrength::Weak,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            })
            .collect();
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        // When under the cap, total == array length.
        assert!(
            out.contains("\"related_tests_total\": 3"),
            "related_tests_total must equal actual count when under cap: {out}"
        );
    }

    #[test]
    fn finding_matched_total_preserves_legacy_serde_and_retained_count_floor() -> Result<(), String>
    {
        let mut finding = unknown_finding();
        finding.related_tests = ["one", "two"]
            .into_iter()
            .map(|name| RelatedTest {
                name: name.to_string(),
                file: PathBuf::from("tests/retained.rs"),
                line: 1,
                oracle: None,
                oracle_kind: OracleKind::SmokeOnly,
                oracle_strength: OracleStrength::Weak,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            })
            .collect();
        assert_eq!(finding.related_tests_total(), 2);
        let legacy = serde_json::to_value(&finding).map_err(|error| error.to_string())?;
        assert!(legacy.get("related_tests_matched_total").is_none());
        let restored: Finding =
            serde_json::from_value(legacy).map_err(|error| error.to_string())?;
        assert_eq!(restored.related_tests_total(), 2);
        assert_eq!(restored.related_tests_matched_total, None);
        finding.related_tests_matched_total = Some(9);
        let bytes = serde_json::to_vec(&finding).map_err(|error| error.to_string())?;
        let restored: Finding =
            serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        assert_eq!(restored.related_tests_total(), 9);
        assert_eq!(restored.related_tests, finding.related_tests);
        finding.related_tests_matched_total = Some(0);
        assert_eq!(
            finding.related_tests_total(),
            2,
            "metadata cannot undercount retained rows"
        );
        finding.related_tests.clear();
        assert_eq!(
            finding.related_tests_total(),
            0,
            "explicit zero remains valid for empty evidence"
        );
        Ok(())
    }

    #[test]
    fn finding_json_and_human_preserve_prepack_total_for_bounded_metadata() -> Result<(), String> {
        for count in [6, 8, 9] {
            let mut finding = unknown_finding();
            finding.related_tests = (0..count.min(8))
                .map(|index| RelatedTest {
                    name: format!("matched_{index:02}"),
                    file: PathBuf::from("tests/matched.rs"),
                    line: 10 + index,
                    oracle: None,
                    oracle_kind: OracleKind::SmokeOnly,
                    oracle_strength: OracleStrength::Weak,
                    relation_reason: None,
                    relation_confidence: None,
                    miss: None,
                    miss_support: None,
                    role: crate::domain::RelatedTestRole::Contributing,
                })
                .collect();
            finding.related_tests_matched_total = Some(count);
            let retained = finding.related_tests.clone();
            let mut out = String::new();
            finding_json(&mut out, &finding, 0);
            let json: serde_json::Value =
                serde_json::from_str(&out).map_err(|error| error.to_string())?;
            assert_eq!(json["related_tests_total"], serde_json::json!(count));
            assert_eq!(
                json["related_tests"]
                    .as_array()
                    .ok_or("missing rows")?
                    .len(),
                count.min(8)
            );
            let human = crate::output::human::render_finding(&finding);
            assert!(human.contains(&format!("showing 5 of {count}")), "{human}");
            assert_eq!(
                finding.related_tests, retained,
                "renderers cannot add semantic evidence"
            );
        }
        Ok(())
    }

    #[test]
    fn finding_json_sparse_retained_rows_preserve_high_total_without_trailing_comma()
    -> Result<(), String> {
        let mut finding = unknown_finding();
        finding.related_tests = (0..2)
            .map(|index| RelatedTest {
                name: format!("retained_{index}"),
                file: PathBuf::from("tests/retained.rs"),
                line: index + 1,
                oracle: None,
                oracle_kind: OracleKind::SmokeOnly,
                oracle_strength: OracleStrength::Weak,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            })
            .collect();
        finding.related_tests_matched_total = Some(9);
        let serialized = serde_json::to_string(&finding).map_err(|error| error.to_string())?;
        let restored = serde_json::from_str(&serialized).map_err(|error| error.to_string())?;
        let mut out = String::new();
        finding_json(&mut out, &restored, 0);
        let json: serde_json::Value =
            serde_json::from_str(&out).map_err(|error| error.to_string())?;
        assert_eq!(json["related_tests_total"], serde_json::json!(9));
        assert_eq!(
            json["related_tests"]
                .as_array()
                .ok_or("missing rows")?
                .len(),
            2
        );
        let human = crate::output::human::render_finding(&restored);
        assert!(human.contains("showing 2 of 9"));
        assert!(!human.contains("more in --format json"));
        Ok(())
    }

    #[test]
    fn finding_json_escapes_special_characters_in_recommended_next_step() {
        let mut finding = unknown_finding();
        finding.recommended_next_step = Some("Verify \"quoted\" step\nthen patch".to_string());
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        assert!(
            out.contains("\"recommended_next_step\": \"Verify \\\"quoted\\\" step\\nthen patch\"")
        );
        assert!(
            out.contains("\"suggested_next_action\": \"Verify \\\"quoted\\\" step\\nthen patch\"")
        );
    }

    #[test]
    fn finding_json_emits_empty_next_step_fields_when_recommendation_is_missing() {
        let mut finding = unknown_finding();
        finding.recommended_next_step = None;
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        assert!(out.contains("\"recommended_next_step\": \"\""));
        assert!(out.contains("\"suggested_next_action\": \"\""));
    }

    #[test]
    fn finding_json_emits_static_limit_kind_only_when_present() {
        let mut finding = unknown_finding();
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        assert!(!out.contains("\"static_limit_kind\""));

        finding.static_limit_kind = Some(StaticLimitKind::MockedModule);
        out.clear();
        finding_json(&mut out, &finding, 0);

        assert!(out.contains("\"static_limit_kind\": \"mocked_module\""));
    }

    #[test]
    fn finding_json_emits_static_limitation_detail_when_complete() -> Result<(), String> {
        let mut finding = unknown_finding();
        finding.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
        finding.evidence = vec![
            "limitation_last_established_edge: test `test_outer` (tests/it.rs:4) -> entry `outer`"
                .to_string(),
            "limitation_first_unresolved_edge: entry `outer` -> owner `inner` through a transitive Rust helper path"
                .to_string(),
            "limitation_analyzer_route: analysis/rust-public-api-transitive-reach".to_string(),
            "limitation_non_claim: named limitation only; ripr cannot confirm or deny that this path observes the change"
                .to_string(),
        ];
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON should parse: {err}"))?;

        assert_eq!(
            value["static_limitation"]["kind"],
            "rust_transitive_reach_unresolved"
        );
        assert_eq!(
            value["static_limitation"]["last_established_edge"],
            "test `test_outer` (tests/it.rs:4) -> entry `outer`"
        );
        assert_eq!(
            value["static_limitation"]["first_unresolved_edge"],
            "entry `outer` -> owner `inner` through a transitive Rust helper path"
        );
        assert_eq!(
            value["static_limitation"]["analyzer_route"],
            "analysis/rust-public-api-transitive-reach"
        );
        assert_eq!(
            value["static_limitation"]["non_claim"],
            "named limitation only; ripr cannot confirm or deny that this path observes the change"
        );
        Ok(())
    }

    #[test]
    fn finding_json_omits_static_limitation_detail_when_incomplete() -> Result<(), String> {
        let mut finding = unknown_finding();
        finding.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
        finding.evidence = vec![
            "limitation_last_established_edge: test `test_outer` (tests/it.rs:4) -> entry `outer`"
                .to_string(),
        ];
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON should parse: {err}"))?;

        assert_eq!(
            value["static_limit_kind"],
            "rust_transitive_reach_unresolved"
        );
        assert!(value.get("static_limitation").is_none());
        Ok(())
    }

    #[test]
    fn finding_json_emits_owner_kind_only_when_present() {
        let mut finding = unknown_finding();
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        assert!(!out.contains("\"owner_kind\""));

        finding.owner_kind = Some(OwnerKind::Function);
        out.clear();
        finding_json(&mut out, &finding, 0);

        assert!(out.contains("\"owner_kind\": \"function\""));
    }

    #[test]
    fn finding_json_emits_probe_owner_only_when_present() -> Result<(), String> {
        let mut finding = unknown_finding();
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON should parse: {err}"))?;
        assert!(
            value["probe"].get("owner").is_none(),
            "probe.owner should be omitted when no owner is populated"
        );

        finding.probe.owner = Some(SymbolId("python:src/pricing.py::discount".to_string()));
        finding.language = Some(LanguageId::Python);
        finding.language_status = Some(LanguageStatus::Preview);
        out.clear();
        finding_json(&mut out, &finding, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON should parse: {err}"))?;

        assert_eq!(value["probe"]["owner"], "python:src/pricing.py::discount");
        Ok(())
    }

    #[test]
    fn finding_json_emits_canonical_gap_identity_when_present() -> Result<(), String> {
        let mut finding = unknown_finding();
        finding.canonical_gap = Some(FindingCanonicalGap {
            id: "gap:python:src/pricing.py:apply_discount:predicate_boundary:predicate:amount>=threshold"
                .to_string(),
            language: "python".to_string(),
            file: "src/pricing.py".to_string(),
            owner: "apply_discount".to_string(),
            behavior_kind: "predicate_boundary".to_string(),
            probe_kind: "predicate".to_string(),
            normalized_discriminator: "amount>=threshold".to_string(),
        });
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON should parse: {err}"))?;

        assert_eq!(
            value["canonical_gap_id"],
            "gap:python:src/pricing.py:apply_discount:predicate_boundary:predicate:amount>=threshold"
        );
        assert_eq!(value["canonical_gap_group_size"], 1);
        assert_eq!(value["canonical_gap"]["language"], "python");
        assert_eq!(value["canonical_gap"]["file"], "src/pricing.py");
        assert_eq!(value["canonical_gap"]["owner"], "apply_discount");
        assert_eq!(
            value["canonical_gap"]["behavior_kind"],
            "predicate_boundary"
        );
        assert_eq!(value["canonical_gap"]["probe_kind"], "predicate");
        assert_eq!(
            value["canonical_gap"]["normalized_discriminator"],
            "amount>=threshold"
        );
        Ok(())
    }

    #[test]
    fn finding_json_preserves_language_metadata_order_with_static_limit_kind() {
        let mut finding = unknown_finding();
        finding.language = Some(LanguageId::TypeScript);
        finding.language_status = Some(LanguageStatus::Preview);
        finding.owner_kind = Some(OwnerKind::Function);
        finding.static_limit_kind = Some(StaticLimitKind::MockedModule);
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);

        assert!(out.contains(
            "\"suggested_next_action\": \"Escalate to real mutation testing.\",\n  \
             \"language\": \"typescript\",\n  \
             \"language_status\": \"preview\",\n  \
             \"owner_kind\": \"function\",\n  \
             \"static_limit_kind\": \"mocked_module\""
        ));
    }

    #[test]
    fn finding_json_projects_typescript_preview_actionability() -> Result<(), String> {
        let mut finding = unknown_finding();
        add_typescript_preview_actionability(&mut finding);
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON parse failed: {err}"))?;

        let actionability = &value["preview_actionability"];
        assert_eq!(actionability["authority_boundary"], "preview_advisory_only");
        assert_eq!(actionability["repair_packet_ready"], false);
        assert_eq!(actionability["gap_state"], "unknown");
        assert_eq!(
            actionability["actionability_category"],
            "incomplete_repair_packet"
        );
        assert_eq!(
            actionability["missing_actionability_fields"][0],
            "canonical_gap_id"
        );
        assert_eq!(actionability["raw_evidence_refs"][0]["file"], "src/lib.ts");
        assert_eq!(actionability["raw_evidence_refs"][0]["line"], 2);
        assert!(value.get("repair_placement").is_none());
        assert!(value.get("python_repair_card").is_none());
        Ok(())
    }

    #[test]
    fn finding_json_states_typescript_preview_canonical_gap_id() -> Result<(), String> {
        let mut finding = unknown_finding();
        add_typescript_preview_actionability(&mut finding);
        finding.id = "probe:src_lib.ts:typescript_preview:1a2b3c4d".to_string();
        let mut out = String::new();
        finding_json(&mut out, &finding, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON parse failed: {err}"))?;
        assert_eq!(
            value["canonical_gap_id"],
            "gap:typescript:typescript_preview:1a2b3c4d"
        );

        // Negative: a finding without the TypeScript preview card, or whose id
        // is not a TypeScript preview probe id, states no gap id.
        let mut other_id = finding.clone();
        other_id.id = "probe:src_lib.ts:other:1a2b3c4d".to_string();
        let mut out = String::new();
        finding_json(&mut out, &other_id, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON parse failed: {err}"))?;
        assert!(value.get("canonical_gap_id").is_none());

        let mut not_ts = finding.clone();
        not_ts.language = None;
        let mut out = String::new();
        finding_json(&mut out, &not_ts, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON parse failed: {err}"))?;
        assert!(value.get("canonical_gap_id").is_none());

        // JavaScript shares the preview card and probe family but has no
        // TypeScript gap identity (#10709 review).
        let mut js = finding.clone();
        js.language = Some(LanguageId::JavaScript);
        let mut out = String::new();
        finding_json(&mut out, &js, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON parse failed: {err}"))?;
        assert!(value.get("canonical_gap_id").is_none());
        Ok(())
    }

    #[test]
    fn finding_json_projects_perl_preview_card_public_preview_scope() -> Result<(), String> {
        let mut finding = unknown_finding();
        add_perl_preview_card_inputs(&mut finding);
        let mut out = String::new();

        finding_json(&mut out, &finding, 0);
        let value: serde_json::Value = serde_json::from_str(&out)
            .map_err(|err| format!("finding JSON parse failed: {err}"))?;

        let card = &value["perl_preview_card"];
        let shared = crate::output::perl_preview_card::perl_preview_card_json(&finding)
            .ok_or_else(|| "expected shared perl_preview_card_json projection".to_string())?;
        assert_eq!(
            card, &shared,
            "check JSON must embed the shared perl_preview_card_json projection (#3225)"
        );
        assert_eq!(card["card_version"], "perl_preview_card.v1");
        assert_eq!(card["language"], "perl");
        assert_eq!(card["language_status"], "preview");
        assert_eq!(card["authority_boundary"], "preview_advisory_only");
        assert_eq!(
            card["surface_scope"],
            "check_json_human_sarif_github_gap_ledger_markdown"
        );
        assert_eq!(card["public_projection_ready"], true);
        assert_eq!(card["public_repair_packet"], false);
        assert_eq!(card["repair_packet_ready"], false);
        assert_eq!(card["agent_packet_ready"], false);
        assert_eq!(card["gate_candidate"], false);
        assert_eq!(card["badge_candidate"], false);
        assert_eq!(card["ripr_zero_candidate"], false);
        assert_eq!(card["verify"]["command"], "prove t/app.t");
        assert_eq!(card["verify"]["status"], "preview_fact_only_not_delegated");
        assert!(card["receipt"]["command"].is_null());
        assert_eq!(card["receipt"]["status"], "preview_available_not_delegated");
        assert_eq!(card["raw_evidence_refs"][0]["file"], "lib/My/App.pm");
        assert_eq!(card["raw_evidence_refs"][0]["line"], 8);
        assert!(card.get("allowed_edit_surface").is_none());
        assert!(card.get("forbidden_files").is_none());
        assert!(card.get("allowed_edit_boundaries").is_none());
        assert!(card.get("forbidden_edit_boundaries").is_none());
        assert!(card["receipt"].get("argv").is_none());
        assert!(!out.contains("perl_internal_agent_packet"));
        assert!(!out.contains("perl_repair_card"));
        Ok(())
    }

    fn add_typescript_preview_actionability(finding: &mut Finding) {
        finding.language = Some(LanguageId::TypeScript);
        finding.language_status = Some(LanguageStatus::Preview);
        finding.owner_kind = Some(OwnerKind::Function);
        finding.evidence = vec![
            "owner: discountedTotal".to_string(),
            "gap_state: unknown".to_string(),
            "actionability_category: incomplete_repair_packet".to_string(),
            "why_not_actionable: TypeScript preview has owner, related-test, oracle, and probe evidence but lacks a complete repair packet contract".to_string(),
            "repair_route: project canonical TypeScript repair packet fields only after verify, receipt, evidence refs, and edit boundaries are available".to_string(),
            "missing_actionability_fields: canonical_gap_id, verify_command".to_string(),
            "evidence_needed_to_promote: canonical gap identity and verify command".to_string(),
            "raw_evidence_ref: file=src/lib.ts;line=2;kind=typescript_preview_probe;source_id=probe:src_lib.ts:2:typescript_preview;owner=discountedTotal".to_string(),
        ];
    }

    fn add_perl_preview_card_inputs(finding: &mut Finding) {
        finding.id = "probe:lib_My_App_pm:8:perl_return".to_string();
        finding.canonical_gap = Some(FindingCanonicalGap {
            id: "gap:perl:lib/My/App.pm:My::App::discount:return_value:exact_return_assertion:return_value"
                .to_string(),
            language: "perl".to_string(),
            file: "lib/My/App.pm".to_string(),
            owner: "perl:lib/My/App.pm::My::App::discount".to_string(),
            behavior_kind: "return_value".to_string(),
            probe_kind: "exact_return_assertion".to_string(),
            normalized_discriminator: "return_value".to_string(),
        });
        finding.probe = Probe {
            before_condition: None,
            id: ProbeId("probe:lib_My_App_pm:8:perl_return".to_string()),
            location: SourceLocation::new("lib/My/App.pm", 8, 5),
            owner: Some(SymbolId(
                "perl:lib/My/App.pm::My::App::discount".to_string(),
            )),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: Some("return $price".to_string()),
            after: Some("return $discounted".to_string()),
            expression: "return $discounted".to_string(),
            expected_sinks: vec!["return_value".to_string()],
            required_oracles: vec!["exact_return_assertion".to_string()],
        };
        finding.class = ExposureClass::WeaklyExposed;
        finding.evidence = vec![
            "perl_packet_id: perl-preview:gap-return".to_string(),
            "perl_repair_kind: add_exact_return_assertion".to_string(),
            "perl_target_test_shape: Test::More exact_return_assertion".to_string(),
            "perl_suggested_test_location: t/app.t::discount_smoke".to_string(),
            "perl_suggested_assertion: assert the exact returned `return_value` value".to_string(),
            "perl_verify_command: prove t/app.t".to_string(),
            "perl_receipt_command: ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id perl-gap --json".to_string(),
            "perl_confidence: medium".to_string(),
            "perl_allowed_edit_boundary: t/app.t".to_string(),
            "perl_forbidden_edit_boundary: lib/My/App.pm, badges/ripr-plus.json".to_string(),
            "perl_stop_if: perl-lsp packet status changes".to_string(),
            "perl_must_not_change: do not edit Perl production code".to_string(),
            "raw_evidence_ref: leg=perl_change;file=lib/My/App.pm;line=8;kind=perl_change;source_id=change:lib/My/App.pm:8:return;owner=perl:lib/My/App.pm::My::App::discount;sample=return $discounted".to_string(),
            "raw_evidence_ref: leg=perl_oracle;file=t/app.t;line=7;kind=perl_oracle;source_id=oracle:t/app.t:7:is;owner=perl:lib/My/App.pm::My::App::discount;sample=is(discount(...), 90)".to_string(),
        ];
        finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "return_value".to_string(),
            reason: "Related Perl test reaches the owner but lacks an exact return discriminator"
                .to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }];
        finding.related_tests = vec![RelatedTest {
            name: "discount_smoke".to_string(),
            file: PathBuf::from("t/app.t"),
            line: 7,
            oracle: Some("ok(discount(...))".to_string()),
            oracle_kind: OracleKind::SmokeOnly,
            oracle_strength: OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }];
        finding.recommended_next_step = Some("Add a focused Perl assertion.".to_string());
        finding.language = Some(LanguageId::Perl);
        finding.language_status = Some(LanguageStatus::Preview);
    }

    /// #5531: the typed scope is omitted from a serialized diff `Finding`
    /// (byte-stable) and round-trips for a repo finding.
    #[test]
    fn analysis_scope_serializes_only_for_repo() -> Result<(), String> {
        let mut finding = unknown_finding();
        let diff = serde_json::to_value(&finding).map_err(|e| e.to_string())?;
        assert!(diff.get("analysis_scope").is_none());
        finding.mark_repo_scoped();
        let repo = serde_json::to_value(&finding).map_err(|e| e.to_string())?;
        assert_eq!(repo["analysis_scope"], serde_json::json!("repo"));
        let restored: Finding = serde_json::from_value(repo).map_err(|e| e.to_string())?;
        assert_eq!(restored, finding);
        Ok(())
    }

    fn unknown_finding() -> Finding {
        Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:src_lib_rs:1:static_unknown".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:src_lib_rs:1:static_unknown".to_string()),
                location: SourceLocation::new("src/lib.rs", 1, 1),
                owner: None,
                family: ProbeFamily::StaticUnknown,
                delta: DeltaKind::Unknown,
                before: None,
                after: None,
                expression: "unknown syntax".to_string(),
                expected_sinks: vec![],
                required_oracles: vec![],
            },
            class: ExposureClass::StaticUnknown,
            ripr: RiprEvidence {
                reach: stage("No stable syntax owner"),
                infect: stage("Changed syntax is not mapped to a probe"),
                propagate: stage("No propagation model is available"),
                reveal: RevealEvidence {
                    observe: stage("No observation model is available"),
                    discriminate: stage("No discriminator model is available"),
                },
            },
            confidence: 0.2,
            evidence: vec![],
            missing: vec![],
            flow_sinks: vec![],
            activation: ActivationEvidence::default(),
            stop_reasons: vec![],
            related_tests_matched_total: None,
            related_tests: vec![],
            recommended_next_step: Some("Escalate to real mutation testing.".to_string()),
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

    fn stage(summary: &str) -> StageEvidence {
        StageEvidence::new(StageState::Unknown, Confidence::Low, summary)
    }

    fn sample_output(base: Option<String>) -> CheckOutput {
        CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.2".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("."),
            base,
            summary: Summary::default(),
            findings: vec![unknown_finding()],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        }
    }

    // ── `--suppression-policy` JSON projection (#1441) ──

    #[test]
    fn render_omits_suppression_fields_without_a_policy() {
        let rendered = render(&sample_output(None));

        assert!(!rendered.contains("\"suppression_policy\""));
        assert!(!rendered.contains("\"suppressed\""));
        assert!(!rendered.contains("\"suppressed_by_policy\""));
    }

    #[test]
    fn render_marks_suppressed_findings_and_reports_policy_stats() {
        use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};
        let mut output = sample_output(None);
        let finding_id = output.findings[0].id.clone();
        output.suppression = Some(CheckSuppressionOutcome {
            policy_path: "policy/ripr-suppressions.toml".to_string(),
            suppressed: vec![SuppressedCheckFinding {
                finding_id,
                selector: "src/**".to_string(),
            }],
            warnings: vec![
                "expired exposure_gap suppression for `old/**` (expired on 2025-01-01)".to_string(),
            ],
        });

        let rendered = render(&output);

        assert!(rendered.contains("\"suppressed\": true"));
        assert!(rendered.contains("\"suppressed_by\": \"src/**\""));
        assert!(rendered.contains("\"suppressed_by_policy\":1"));
        assert!(rendered.contains("\"suppression_policy\": {"));
        assert!(rendered.contains("\"path\": \"policy/ripr-suppressions.toml\""));
        assert!(rendered.contains("\"suppressed\": 1"));
        assert!(rendered.contains("expired exposure_gap suppression"));
        assert!(
            serde_json::from_str::<serde_json::Value>(&rendered).is_ok(),
            "suppression fields must keep the check JSON parseable"
        );
    }

    #[test]
    fn render_reports_policy_block_even_when_nothing_matched() {
        use crate::output::suppressions::CheckSuppressionOutcome;
        let mut output = sample_output(None);
        output.suppression = Some(CheckSuppressionOutcome {
            policy_path: "policy/ripr-suppressions.toml".to_string(),
            suppressed: Vec::new(),
            warnings: Vec::new(),
        });

        let rendered = render(&output);

        assert!(rendered.contains("\"suppressed_by_policy\":0"));
        assert!(rendered.contains("\"suppression_policy\": {"));
        assert!(!rendered.contains("\"suppressed\": true"));
    }

    fn finding_with_expression(
        id_suffix: &str,
        line: usize,
        class: ExposureClass,
        family: ProbeFamily,
        expression: &str,
    ) -> Finding {
        finding_with_expression_in_file(
            "src/device_labels.rs",
            id_suffix,
            line,
            class,
            family,
            expression,
            vec![],
        )
    }

    fn finding_with_expression_in_file(
        file: &str,
        id_suffix: &str,
        line: usize,
        class: ExposureClass,
        family: ProbeFamily,
        expression: &str,
        related_tests: Vec<RelatedTest>,
    ) -> Finding {
        let mut finding = unknown_finding();
        let id = format!("probe:src_device_labels_rs:{line}:{id_suffix}");
        finding.id = id.clone();
        finding.probe.id = ProbeId(id);
        finding.probe.location = SourceLocation::new(file, line, 1);
        finding.probe.family = family;
        finding.probe.expression = expression.to_string();
        finding.class = class;
        finding.related_tests = related_tests;
        finding.recommended_next_step = None;
        finding
    }

    /// Schema 0.2 size-budget guard: 500 ValueFacts sharing the same line+text
    /// should produce a rendered JSON well under 500 KB.  Under the old schema
    /// (0.1) each object repeated the full assertion source text verbatim, so
    /// the same payload would have been ~50 MB+.
    #[test]
    fn json_size_budget_for_many_shared_line_text_value_facts() {
        let long_text = "a".repeat(100);
        let mut finding = unknown_finding();
        finding.activation.observed_values = (0..500)
            .map(|i| ValueFact {
                line: 42,
                text: long_text.clone(),
                value: format!("arg_{i} = {i}"),
                context: ValueContext::FunctionArgument,
            })
            .collect();

        let output = CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.2".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: std::path::PathBuf::from("."),
            base: None,
            summary: Summary::default(),
            findings: vec![finding],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        };

        let rendered = render(&output);
        // Each value entry is small (no text). The assertion_texts map has one
        // entry with 100 chars.  Total JSON must be well under 500 KB.
        assert!(
            rendered.len() < 500_000,
            "schema 0.2 output should be under 500 KB for 500 shared-line facts; got {} bytes",
            rendered.len()
        );
        // The text appears exactly once in the output (in assertion_texts), not 500 times.
        assert_eq!(
            rendered.matches(&long_text).count(),
            1,
            "long assertion text should appear exactly once in the output (in assertion_texts)"
        );
        // Each per-value object must not contain the text field.
        assert!(
            !rendered.contains("\"text\":"),
            "per-value objects must not contain a 'text' field in schema 0.2"
        );
        // assertion_texts map must be present.
        assert!(
            rendered.contains("\"assertion_texts\""),
            "schema 0.2 output must include the finding-level assertion_texts map"
        );
    }

    /// A finding that relates to thousands of tests carries one observed value
    /// per assertion argument on a distinct line. The report must render a
    /// bounded projection in both arrays and `assertion_texts`, disclose the
    /// pre-cap count, and leave the finding's full vector untouched.
    #[test]
    fn json_caps_observed_values_on_distinct_lines_and_discloses_the_total() -> Result<(), String> {
        use crate::output::observed_values::MAX_OBSERVED_VALUES_PER_FINDING;

        let mut finding = unknown_finding();
        finding.activation.observed_values = (1..=5_000)
            .map(|line| ValueFact {
                line,
                text: format!("assert!(rendered.contains(\"field_{line}\"));"),
                value: format!("\"field_{line}\""),
                context: ValueContext::AssertionArgument,
            })
            .collect();
        let output = single_finding_output(finding.clone());

        let rendered = render(&output);
        let json: serde_json::Value =
            serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
        let rendered_finding = &json["findings"][0];

        let array_len = |value: &serde_json::Value| value.as_array().map(Vec::len);
        assert_eq!(
            array_len(&rendered_finding["observed_values"]),
            Some(MAX_OBSERVED_VALUES_PER_FINDING)
        );
        assert_eq!(
            array_len(&rendered_finding["activation"]["observed_values"]),
            Some(MAX_OBSERVED_VALUES_PER_FINDING)
        );
        assert_eq!(
            rendered_finding["assertion_texts"]
                .as_object()
                .map(|map| map.len()),
            Some(MAX_OBSERVED_VALUES_PER_FINDING)
        );
        assert_eq!(rendered_finding["observed_values_total"], 5_000);
        // A dropped value's assertion text must not leak through the map.
        assert!(!rendered.contains("field_5000"));
        assert!(
            rendered.len() < 100_000,
            "capped finding should stay small; got {} bytes",
            rendered.len()
        );
        assert_eq!(finding.activation.observed_values.len(), 5_000);
        Ok(())
    }

    #[test]
    fn json_omits_observed_values_total_when_nothing_is_dropped() {
        let mut finding = unknown_finding();
        finding.activation.observed_values = vec![ValueFact {
            line: 12,
            text: "assert_eq!(discounted_total(50, 100), 50);".to_string(),
            value: "amount = 50".to_string(),
            context: ValueContext::FunctionArgument,
        }];

        let rendered = render(&single_finding_output(finding));

        assert!(rendered.contains("\"amount = 50\""));
        assert!(!rendered.contains("observed_values_total"));
    }

    fn single_finding_output(finding: Finding) -> CheckOutput {
        CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.2".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: std::path::PathBuf::from("."),
            base: None,
            summary: Summary::default(),
            findings: vec![finding],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        }
    }

    // RIPR-SPEC-0083 tests: no-scope JSON disclosure

    #[test]
    fn json_render_emits_scope_disclosures_when_no_scope_provided() {
        // When no_scope_provided=true the JSON output must include the
        // scope_disclosures additive field with scope_status=no_scope_provided.
        let output = CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.2".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("."),
            base: None,
            summary: Summary::default(),
            findings: vec![],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: true,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        };

        let rendered = render(&output);

        assert!(
            rendered.contains("\"scope_disclosures\""),
            "expected scope_disclosures field; got:\n{rendered}"
        );
        assert!(
            rendered.contains("\"no_scope_provided\""),
            "expected scope_status=no_scope_provided; got:\n{rendered}"
        );
        assert!(
            rendered.contains("\"no_scope_disclosure\""),
            "expected category=no_scope_disclosure; got:\n{rendered}"
        );
        assert!(
            rendered.contains("diff-first"),
            "expected diff-first guidance in why; got:\n{rendered}"
        );
        assert!(rendered.contains("--base BASE"));
        assert!(!rendered.contains("--base origin/main"));
        // Canonical whole-repo route (domain::next_action): the why field
        // must recommend pilot, not --mode fast (a speed tier, not a scope
        // provider) and not the repo-exposure check format.
        assert!(
            rendered.contains("ripr pilot --root ."),
            "json why must recommend pilot; got:\n{rendered}"
        );
        assert!(
            !rendered.contains("--mode fast"),
            "json why must NOT recommend --mode fast as a full-repo-scan command; got:\n{rendered}"
        );
        // Must still be valid JSON.
        let parse_result = serde_json::from_str::<serde_json::Value>(&rendered);
        assert!(
            parse_result.is_ok(),
            "JSON must be valid when scope_disclosures is present; got:\n{rendered}"
        );
    }

    #[test]
    fn json_render_omits_scope_disclosures_when_scope_provided() {
        // When no_scope_provided=false (scope was provided) the scope_disclosures
        // field must be absent — this is a real analyzed-empty result.
        let output = CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.2".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("."),
            base: None,
            summary: Summary::default(),
            findings: vec![],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        };

        let rendered = render(&output);

        assert!(
            !rendered.contains("\"scope_disclosures\""),
            "scope_disclosures must be absent when scope was provided; got:\n{rendered}"
        );
        // Still valid JSON.
        let parse_result = serde_json::from_str::<serde_json::Value>(&rendered);
        assert!(
            parse_result.is_ok(),
            "JSON must be valid when scope_disclosures is absent; got:\n{rendered}"
        );
    }

    #[test]
    fn json_guidance_recommends_pilot_not_mode_fast() {
        // Canonical whole-repo route (domain::next_action): the JSON why
        // string must recommend `ripr pilot --root .` and NOT --mode fast.
        // --mode is a speed tier; pilot is the whole-repository route.
        let output = CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.2".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("."),
            base: None,
            summary: Summary::default(),
            findings: vec![],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: true,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        };

        let rendered = render(&output);

        assert!(
            rendered.contains("ripr pilot --root ."),
            "json why must recommend pilot; got:\n{rendered}"
        );
        assert!(
            !rendered.contains("--mode fast"),
            "json why must NOT recommend --mode fast; got:\n{rendered}"
        );
    }

    /// #15325: `summary.changed_rust_files` counts Rust-adapter files only, so
    /// a JavaScript-only diff reports 0 there while the language-neutral
    /// `changed_files_by_language` carries the real count.
    #[test]
    fn non_rust_diff_pins_rust_only_count_next_to_language_counts() -> Result<(), String> {
        let mut output = sample_output(None);
        output.summary.changed_rust_files = 0;
        output.summary.changed_files_by_language = vec![
            crate::domain::LanguageFileCount {
                language: "javascript".to_string(),
                files: 1,
            },
            crate::domain::LanguageFileCount {
                language: "rust".to_string(),
                files: 0,
            },
        ];
        let rendered = render(&output);
        let value: serde_json::Value =
            serde_json::from_str(&rendered).map_err(|err| err.to_string())?;
        let summary = &value["summary"];
        assert_eq!(summary["changed_rust_files"], 0, "{rendered}");
        assert_eq!(
            summary["changed_files_by_language"],
            serde_json::json!([
                {"language": "javascript", "files": 1},
                {"language": "rust", "files": 0}
            ]),
            "{rendered}"
        );
        Ok(())
    }
}
