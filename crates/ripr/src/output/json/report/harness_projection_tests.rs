#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::analysis::harness_projection::{
    HarnessLimitationFact, HarnessSelectorCapability, HarnessSubjectClaim, HarnessSubjectFact,
    TestHarnessProjection,
};
use crate::app::Mode;
use crate::domain::Summary;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn output_with(projections: Vec<TestHarnessProjection>) -> CheckOutput {
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: projections,
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: std::path::PathBuf::from("repo"),
        base: Some("origin/main".to_string()),
        analysis_outcome: None,
        summary: Summary::default(),
        findings: Vec::new(),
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
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),
        analyzed_revisions: None,
    }
}

fn subject(name: &str) -> HarnessSubjectFact {
    HarnessSubjectFact {
        registration_id: "mimic-suite".to_string(),
        harness_kind: "custom_harness".to_string(),
        adapter: "libtest_mimic_v1".to_string(),
        marker: "libtest_mimic".to_string(),
        name: name.to_string(),
        file: std::path::PathBuf::from("tests/price_mimic.rs"),
        start_line: 9,
        end_line: 9,
        body: "Trial::test(...)".to_string(),
        calls: Vec::new(),
        assertions: Vec::new(),
        literals: Vec::new(),
        selector: HarnessSelectorCapability::NamedUnexecuted,
        claim: HarnessSubjectClaim::NamedInvocation,
        provenance: "ripr.toml [analysis.test_harnesses]".to_string(),
    }
}

fn parse(rendered: &str) -> Result<serde_json::Value, serde_json::Error> {
    serde_json::from_str(rendered)
}

/// RIPR-SPEC-0255 (#7536): a loaded `ripr.toml` is named by the
/// top-level `config_path`; built-in defaults omit the member entirely.
#[test]
fn config_path_names_the_loaded_file_and_defaults_omit_it() -> TestResult {
    let output = output_with(Vec::new());
    let defaults = parse(&render_with_config(&output, &RiprConfig::default(), None))?;
    assert!(defaults.get("config_path").is_none());

    let loaded = RiprConfig {
        source_path: Some(std::path::PathBuf::from("repo/ripr.toml")),
        ..RiprConfig::default()
    };
    let rendered = parse(&render_with_config(&output, &loaded, None))?;
    assert_eq!(
        rendered.get("config_path").and_then(|value| value.as_str()),
        Some("repo/ripr.toml")
    );

    // The machine field keeps the lossless envelope encoding (like
    // `root`): a literal percent in the directory name is escaped, so
    // distinct files stay distinct.
    let percent = RiprConfig {
        source_path: Some(std::path::PathBuf::from("repo/100%/ripr.toml")),
        ..RiprConfig::default()
    };
    let rendered = parse(&render_with_config(&output, &percent, None))?;
    assert_eq!(
        rendered.get("config_path").and_then(|value| value.as_str()),
        Some("repo/100%25/ripr.toml")
    );
    Ok(())
}

#[test]
fn absent_without_registrations() -> TestResult {
    let rendered = render_with_config(&output_with(Vec::new()), &RiprConfig::default(), None);
    let value = parse(&rendered)?;
    assert!(value.get("test_harnesses").is_none());
    Ok(())
}

#[test]
fn present_with_kind_provenance_subject_and_selector() -> TestResult {
    let projection = TestHarnessProjection {
        registration_id: "mimic-suite".to_string(),
        harness_kind: "custom_harness".to_string(),
        adapter: "libtest_mimic_v1".to_string(),
        marker: "libtest_mimic".to_string(),
        target: std::path::PathBuf::from("tests/price_mimic.rs"),
        provenance: "ripr.toml [analysis.test_harnesses]".to_string(),
        subjects: vec![subject("alpha_parses")],
        limitations: vec![HarnessLimitationFact {
            registration_id: "mimic-suite".to_string(),
            code: "dynamic_trial_name".to_string(),
            file: std::path::PathBuf::from("tests/price_mimic.rs"),
            line: 17,
            detail: "trial name is not a simple string literal".to_string(),
        }],
    };
    let rendered = render_with_config(&output_with(vec![projection]), &RiprConfig::default(), None);
    let value = parse(&rendered)?;
    let harness = value
        .get("test_harnesses")
        .and_then(|entry| entry.as_array())
        .ok_or("test_harnesses array missing")?;
    assert_eq!(harness.len(), 1);
    let entry = &harness[0];
    assert_eq!(entry["registration_id"], "mimic-suite");
    assert_eq!(entry["harness_kind"], "custom_harness");
    assert_eq!(entry["adapter"], "libtest_mimic_v1");
    assert_eq!(entry["marker"], "libtest_mimic");
    assert_eq!(entry["target"], "tests/price_mimic.rs");
    assert_eq!(entry["provenance"], "ripr.toml [analysis.test_harnesses]");
    let subjects = entry["subjects"]
        .as_array()
        .ok_or("subjects array missing")?;
    assert_eq!(subjects.len(), 1);
    assert_eq!(subjects[0]["name"], "alpha_parses");
    assert_eq!(subjects[0]["selector"], "named_unexecuted");
    assert_eq!(subjects[0]["claim"], "named_invocation");
    let limitations = entry["limitations"]
        .as_array()
        .ok_or("limitations array missing")?;
    assert_eq!(limitations[0]["code"], "dynamic_trial_name");
    assert_eq!(limitations[0]["line"], 17);
    Ok(())
}
