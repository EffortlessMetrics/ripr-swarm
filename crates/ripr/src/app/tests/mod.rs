#![cfg(not(ripr_lib_test_skip = "app"))]
use super::{
    CHECK_OUTPUT_SCHEMA_VERSION, CheckOutput, Mode, OutputFormat, render_check,
    render_check_with_config, selector::selector_matches_location,
};
use crate::domain::{
    ActivationEvidence, Confidence, ExposureClass, Finding, OracleStrength, Probe, ProbeFamily,
    ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation, StageEvidence, StageState,
    StopReason, Summary,
};
use std::path::PathBuf;

mod absorbing_tail_pipeline;
mod badge_rendering;
mod handwritten_recovery;
mod mode_and_selector;
mod preview_analyzed_outcome;
mod python_test_note;
// Drives the Python adapter end to end through `check_workspace_with_config`.
#[cfg(feature = "lang-python")]
mod python_exception_variant;
#[cfg(feature = "lang-python")]
mod python_family_selection_packets;
#[cfg(feature = "lang-python")]
mod python_module_reader_packets;
#[cfg(feature = "lang-python")]
mod python_packet_eligibility;
#[cfg(feature = "lang-python")]
mod python_project_venv_verify_route;
#[cfg(feature = "lang-python")]
mod python_repo_mode_repair_failclosed;
#[cfg(feature = "lang-python")]
mod python_start_here_def_line;
#[cfg(feature = "lang-python")]
mod python_test_style_matrix;
mod rendering_contracts;
#[cfg(feature = "lang-typescript")]
mod typescript_clause_single_token_packets;
#[cfg(feature = "lang-typescript")]
mod typescript_error_variant_packets;
#[cfg(feature = "lang-typescript")]
mod typescript_family_selection_packets;
#[cfg(feature = "lang-typescript")]
mod typescript_literal_container_packets;
#[cfg(feature = "lang-typescript")]
mod typescript_no_path_repair_start;
#[cfg(feature = "lang-typescript")]
mod typescript_repo_mode_repair_failclosed;
#[cfg(feature = "lang-typescript")]
mod typescript_table_row_packets;

pub(super) fn sample_finding(file: &str, line: usize) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_lib_rs:42:error_path".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:42:error_path".to_string()),
            family: ProbeFamily::ErrorPath,
            location: SourceLocation::new(file, line, 1),
            owner: None,
            delta: crate::domain::DeltaKind::Control,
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
            propagate: StageEvidence::new(StageState::No, Confidence::Medium, "not propagated"),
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
        evidence: vec!["changed test".to_string()],
        missing: vec!["strong oracle".to_string()],
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: vec![StopReason::NoChangedRustLine],
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: "sample_test".to_string(),
            file: "tests/sample.rs".into(),
            line: 10,
            oracle: None,
            oracle_kind: crate::domain::OracleKind::Unknown,
            oracle_strength: OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: Some("add stronger assertion".to_string()),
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

pub(crate) fn check_output_with(findings: Vec<Finding>) -> CheckOutput {
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("."),
        base: Some("origin/main".to_string()),
        summary: Summary::default(),
        findings,
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    }
}

fn check_output_with_temp_seam_workspace(findings: Vec<Finding>) -> Result<CheckOutput, String> {
    let stamp = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-app-repo-badge-{stamp}"));
    std::fs::create_dir_all(root.join("src"))
        .map_err(|err| format!("create temp src dir: {err}"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname=\"ripr-app-repo-badge\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    )
    .map_err(|err| format!("write temp Cargo.toml: {err}"))?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn over_threshold(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}\n",
    )
    .map_err(|err| format!("write temp src/lib.rs: {err}"))?;

    let mut output = check_output_with(findings);
    output.root = root;
    Ok(output)
}

/// #4736 review: the 0.10 id is derived (a source read) only when some
/// `finding_id` selector matches no current finding.
#[test]
fn suppression_candidates_derive_the_0_10_id_only_for_an_unmatched_selector() -> Result<(), String>
{
    let root = std::env::temp_dir().join(format!("ripr-legacy-candidates-{}", std::process::id()));
    let file = root.join("src").join("lib.rs");
    let written = std::fs::create_dir_all(root.join("src")).and_then(|()| {
        std::fs::write(
            &file,
            "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n",
        )
    });
    let mut finding = sample_finding(&file.display().to_string(), 2);
    finding.id = "probe:src_lib.rs:predicate:c80557eb".to_string();
    finding.probe.id = ProbeId(finding.id.clone());
    finding.probe.family = ProbeFamily::Predicate;
    finding.probe.owner = Some(crate::domain::SymbolId(
        "src/lib.rs::discounted_total".to_string(),
    ));
    let policy = |finding_id: &str| {
        crate::output::suppressions::parse_suppressions_manifest(&format!(
            "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"{finding_id}\"\nreason = \"covered\"\nowner = \"team\"\n"
        ))
        .0
    };
    let candidates = |entries: &[crate::output::suppressions::SuppressionEntry]| {
        crate::output::suppressions::CheckSuppressionCandidate::for_findings(
            &root,
            [&finding],
            entries,
        )
    };
    let current_selector = candidates(&policy("probe:src_lib.rs:predicate:c80557eb"));
    let stale_selector = candidates(&policy("probe:src_lib.rs:predicate:8390dd91"));
    let _ = std::fs::remove_dir_all(&root);
    written.map_err(|e| format!("write fixture failed: {e}"))?;

    assert_eq!(current_selector.len(), 1);
    assert_eq!(current_selector[0].legacy_finding_id, None);
    assert_eq!(
        stale_selector[0].legacy_finding_id.as_deref(),
        Some("probe:src_lib.rs:predicate:8390dd91")
    );
    Ok(())
}
