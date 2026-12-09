#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "config"))]
use super::*;
use crate::config::{TestHarnessAdapter, TestHarnessKind, TestHarnessRegistration};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn sample_registration(id: &str) -> TestHarnessRegistration {
    TestHarnessRegistration {
        registration_id: id.to_string(),
        target: PathBuf::from("tests/mimic.rs"),
        kind: TestHarnessKind::CustomHarnessTarget,
        adapter: TestHarnessAdapter::LibtestMimicV1,
        marker: "libtest_mimic".to_string(),
    }
}

fn sample_input(config: &RiprConfig) -> VerificationContractCompileInput<'_> {
    VerificationContractCompileInput {
        repository_root: Path::new("."),
        ripr_toml_path: Some(Path::new("ripr.toml")),
        ripr_toml_content_digest: Some(digest_text("[[analysis.test_harnesses]]\n")),
        config,
    }
}

#[test]
fn compiles_harness_registration_with_identity_preserving_digest() {
    let mut config = RiprConfig::default();
    config
        .analysis
        .test_harnesses
        .push(sample_registration("mimic-suite"));
    let first = compile_repository_verification_contract(sample_input(&config));
    let second = compile_repository_verification_contract(sample_input(&config));
    assert_eq!(
        first.contract.semantic_digest,
        second.contract.semantic_digest
    );
    assert_eq!(first.contract.declarations.len(), 1);
    assert_eq!(
        first.contract.declarations[0].declaration_id,
        "harness:mimic-suite"
    );
    assert_eq!(
        first.contract.declarations[0].semantic_fields_digest,
        harness_declaration_digest(&sample_registration("mimic-suite"))
    );
    assert_eq!(
        first.contract.declarations[0].exact_location,
        "analysis.test_harnesses[0]"
    );
    assert_eq!(first.state, VerificationContractDecisionState::Partial);
    assert!(
        first
            .contract
            .missing_registrations
            .iter()
            .any(|row| row.contains("Cargo manifest")),
        "expected VP29A partial decision to name not-yet-consumed sources"
    );
}

#[test]
fn duplicate_registration_ids_surface_as_conflicts() {
    let mut config = RiprConfig::default();
    config
        .analysis
        .test_harnesses
        .push(sample_registration("dup"));
    config
        .analysis
        .test_harnesses
        .push(sample_registration("dup"));
    let decision = compile_repository_verification_contract(sample_input(&config));
    assert_eq!(
        decision.state,
        VerificationContractDecisionState::Conflicting
    );
    assert!(
        decision
            .contract
            .conflicts
            .iter()
            .any(|conflict| conflict.code == "duplicate_declaration_id"),
        "duplicate semantic IDs must fail closed with both locations"
    );
}

#[test]
fn inventory_covers_builtin_and_tracked_sources_in_contract() {
    let default_config = RiprConfig::default();
    let decision = compile_repository_verification_contract(sample_input(&default_config));
    let classes = decision
        .contract
        .sources
        .iter()
        .map(|source| source.class)
        .collect::<BTreeSet<_>>();
    assert!(classes.contains(&VerificationContractSourceClass::RiprBuiltinPolicy));
    assert!(classes.contains(&VerificationContractSourceClass::TrackedRiprConfiguration));
    assert!(classes.contains(&VerificationContractSourceClass::RegisteredHarnessManifest));
}

#[test]
fn pipe_containing_registration_fields_have_distinct_digests() {
    let first = TestHarnessRegistration {
        registration_id: "a|b".to_string(),
        target: PathBuf::from("c"),
        kind: TestHarnessKind::CustomHarnessTarget,
        adapter: TestHarnessAdapter::LibtestMimicV1,
        marker: "libtest_mimic".to_string(),
    };
    let second = TestHarnessRegistration {
        registration_id: "a".to_string(),
        target: PathBuf::from("b|c"),
        kind: TestHarnessKind::CustomHarnessTarget,
        adapter: TestHarnessAdapter::LibtestMimicV1,
        marker: "libtest_mimic".to_string(),
    };
    assert_ne!(
        harness_declaration_digest(&first),
        harness_declaration_digest(&second)
    );
}

#[test]
fn tracked_configuration_location_is_repository_relative() -> Result<(), String> {
    let parent = std::env::current_dir().map_err(|error| error.to_string())?;
    let root = parent.join("work/project");
    assert!(root.is_absolute());
    assert_eq!(
        workspace_relative_location(&root, &root.join("ripr.toml")).as_deref(),
        Some("ripr.toml")
    );
    assert_eq!(
        workspace_relative_location(&root, Path::new("config/ripr.toml")).as_deref(),
        Some("config/ripr.toml")
    );
    assert!(workspace_relative_location(&root, &parent.join("outside/ripr.toml")).is_none());
    Ok(())
}
