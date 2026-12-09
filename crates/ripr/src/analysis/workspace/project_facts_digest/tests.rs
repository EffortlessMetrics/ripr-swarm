#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::workspace"))]
use super::*;
use crate::domain::CanonicalSourceRole;

fn sample_unit(path: &str, role: CanonicalSourceRole) -> SourceUnitFactV1 {
    SourceUnitFactV1 {
        path: path.to_string(),
        package_id: "pkg".to_string(),
        role,
        native_role: None,
        basis: "layout".to_string(),
        currentness: FactCurrentnessV1 {
            input_keys: BTreeSet::from(["workspace_manifests".to_string()]),
        },
        limitations: Vec::new(),
    }
}

#[test]
fn semantic_digest_ignores_host_specific_repository_root_cwd_when_identity_matches()
-> Result<(), String> {
    let mut left = ProjectFactsV1 {
        schema_version: PROJECT_FACTS_SCHEMA_VERSION.to_string(),
        language: "rust".to_string(),
        repository_identity: "layout:single-package".to_string(),
        repository_root_cwd: ".".to_string(),
        package_ids: vec!["pkg".to_string()],
        source_units: vec![sample_unit("src/lib.rs", CanonicalSourceRole::Production)],
        test_environments: Vec::new(),
        config_input_keys: BTreeSet::new(),
        currentness: FactCurrentnessV1 {
            input_keys: BTreeSet::from(["workspace_manifests".to_string()]),
        },
        limitations: Vec::new(),
        semantic_digest: String::new(),
    };
    left = seal_project_facts(left)?;
    let mut right = left.clone();
    right.repository_root_cwd = "nested/checkout/root".to_string();
    right.semantic_digest.clear();
    right = seal_project_facts(right)?;
    assert_eq!(left.semantic_digest, right.semantic_digest);
    Ok(())
}

#[test]
fn semantic_digest_changes_when_source_role_changes() -> Result<(), String> {
    let sealed = seal_project_facts(ProjectFactsV1 {
        schema_version: PROJECT_FACTS_SCHEMA_VERSION.to_string(),
        language: "rust".to_string(),
        repository_identity: "layout:single-package".to_string(),
        repository_root_cwd: ".".to_string(),
        package_ids: vec!["pkg".to_string()],
        source_units: vec![sample_unit("src/lib.rs", CanonicalSourceRole::Production)],
        test_environments: Vec::new(),
        config_input_keys: BTreeSet::new(),
        currentness: FactCurrentnessV1 {
            input_keys: BTreeSet::from(["workspace_manifests".to_string()]),
        },
        limitations: Vec::new(),
        semantic_digest: String::new(),
    })?;
    let mut wrong = sealed.clone();
    wrong.source_units[0].role = CanonicalSourceRole::Test;
    wrong.semantic_digest.clear();
    wrong = seal_project_facts(wrong)?;
    assert_ne!(sealed.semantic_digest, wrong.semantic_digest);
    Ok(())
}
