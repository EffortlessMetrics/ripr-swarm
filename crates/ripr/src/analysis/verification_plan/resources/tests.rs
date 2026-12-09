#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::verification_plan"))]
use super::*;
use crate::domain::{
    ResourceAccessKindV1, ResourceCompletenessClassV1, ResourceDependencyEdgeV1, ResourceKindV1,
    ResourcePresenceV1,
};

fn exact_edge(resource: &str, consumer: &str, file: &str) -> ResourceDependencyEdgeV1 {
    let resource_path = PathBuf::from(resource);
    let consumer_id = SymbolId(format!("{file}::{consumer}"));
    let digest = ResourceDependencyEdgeV1::mint_semantic_digest(
        ResourceKindV1::CompileTimeEmbedded,
        &resource_path,
        &consumer_id,
        ResourceAccessKindV1::ExactLiteralRepositoryPath,
        ResourceCompletenessClassV1::Exact,
    );
    ResourceDependencyEdgeV1 {
        edge_id: ResourceDependencyEdgeV1::mint_edge_id(&digest),
        semantic_digest: digest,
        resource_kind: ResourceKindV1::CompileTimeEmbedded,
        resource_path,
        content_identity: "content:unknown".to_string(),
        consumer_id,
        consumer_file: PathBuf::from(file),
        consumer_line: 1,
        access_kind: ResourceAccessKindV1::ExactLiteralRepositoryPath,
        resolution_basis: "include_str_literal".to_string(),
        base_presence: ResourcePresenceV1::Present,
        head_presence: ResourcePresenceV1::Present,
        completeness_class: ResourceCompletenessClassV1::Exact,
        first_unresolved_edge: None,
        limitations: Vec::new(),
        non_claims: vec!["no_test_adequacy".to_string()],
    }
}

#[test]
fn changed_embedded_resource_selects_exact_consumer() {
    let edges = vec![exact_edge(
        "fixtures/data.json",
        "reads_fixture",
        "tests/it.rs",
    )];
    let mut changed = BTreeSet::new();
    changed.insert(PathBuf::from("fixtures/data.json"));
    let projection =
        project_resource_plan(&edges, &changed, &BTreeSet::new(), &BTreeSet::new(), |_| {
            Some("pkg-a".to_string())
        });
    assert_eq!(projection.impacted_consumers.len(), 1);
    assert_eq!(projection.validation_obligations.len(), 1);
    assert_eq!(
        projection.validation_obligations[0].change_kind,
        ResourceChangeKindV1::Modified
    );
}

#[test]
fn deleted_resource_retains_base_consumer_obligation() {
    let mut edge = exact_edge("fixtures/old.json", "reads_old", "tests/it.rs");
    edge.head_presence = ResourcePresenceV1::Absent;
    let edges = vec![edge];
    let mut deleted = BTreeSet::new();
    deleted.insert(PathBuf::from("fixtures/old.json"));
    let projection =
        project_resource_plan(&edges, &BTreeSet::new(), &deleted, &BTreeSet::new(), |_| {
            Some("pkg-a".to_string())
        });
    assert_eq!(projection.validation_obligations.len(), 1);
    assert_eq!(
        projection.validation_obligations[0].change_kind,
        ResourceChangeKindV1::Deleted
    );
}

#[test]
fn empty_exact_consumers_with_opaque_boundary_records_fallback_limitation() {
    let mut edge = exact_edge("generated/out.txt", "dynamic", "src/lib.rs");
    edge.resource_kind = ResourceKindV1::OpaqueOrDynamicResource;
    edge.access_kind = ResourceAccessKindV1::DynamicOrUnresolved;
    edge.completeness_class = ResourceCompletenessClassV1::Opaque;
    let edges = vec![edge];
    let mut changed = BTreeSet::new();
    changed.insert(PathBuf::from("generated/out.txt"));
    let projection =
        project_resource_plan(&edges, &changed, &BTreeSet::new(), &BTreeSet::new(), |_| {
            Some("pkg-a".to_string())
        });
    assert!(projection.impacted_consumers.is_empty());
    assert!(
        projection
            .limitations
            .iter()
            .any(|limit| limit.contains("resource_plan_empty_with_opaque_boundary")),
        "{:?}",
        projection.limitations
    );
    assert_eq!(projection.widened_packages.len(), 1);
}
