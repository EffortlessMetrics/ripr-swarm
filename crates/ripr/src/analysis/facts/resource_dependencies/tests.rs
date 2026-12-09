#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::facts"))]
use super::*;
use crate::analysis::facts::RustIndex;
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use crate::analysis::verification_plan::resources::{ResourceChangeKindV1, project_resource_plan};
use crate::domain::RelationReason;
use std::collections::BTreeSet;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

fn manual_index(root: &Path, sources: &[(&str, &str)]) -> Result<RustIndex, String> {
    let adapter = RaRustSyntaxAdapter;
    let mut index = RustIndex::default();
    for (relative, source) in sources {
        let path = PathBuf::from(relative);
        // A file the parser rejects is indexed as source text only, the way a
        // lexical fallback would hold it, so the collector sees it.
        let facts = if relative.ends_with(".rs") && !relative.contains("broken") {
            adapter.summarize_file(&path, source)?
        } else {
            use crate::analysis::facts::FileFacts;
            use std::sync::Arc;
            FileFacts {
                path: path.clone(),
                source: Arc::from(*source),
                // Production indexes a parse failure through the lexical
                // fallback; hold the fixture to the same state.
                used_lexical_fallback: relative.ends_with(".rs"),
                ..FileFacts::default()
            }
        };
        index.insert_file(path, facts, true);
    }
    index.finalize()?;
    let _ = root;
    Ok(index)
}

fn shadow_fixture(
    sources: &[(&str, &str)],
) -> Result<(ResourceDependencyFacts, PathBuf), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-resource-shadow-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("crates/a/fixtures"))?;
    fs::create_dir_all(root.join("crates/b/fixtures"))?;
    fs::write(root.join("crates/a/fixtures/data.json"), "{}\n")?;
    fs::write(root.join("crates/b/fixtures/data.json"), "{}\n")?;
    let index = manual_index(&root, sources)?;
    Ok((collect_resource_dependency_edges(&root, &index), root))
}

const EMBED: &str = "const D: &str = include_str!(\"../fixtures/data.json\");\n";

#[test]
fn cross_file_macro_rules_shadow_produces_no_exact_edge() -> Result<(), Box<dyn std::error::Error>>
{
    let root = std::env::temp_dir().join(format!(
        "ripr-resource-deps-macro-shadow-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("fixtures"))?;
    fs::create_dir_all(root.join("src"))?;
    fs::write(root.join("fixtures/data.json"), "{}\n")?;
    let macros = "macro_rules! include_str {\n    ($path:literal) => { \"fixed\" };\n}\n";
    fs::write(root.join("src/macros.rs"), macros)?;
    let lib = "const DATA: &str = include_str!(\"../fixtures/data.json\");\n";
    fs::write(root.join("src/lib.rs"), lib)?;
    let sources = [("src/macros.rs", macros), ("src/lib.rs", lib)];
    let index = manual_index(&root, &sources)?;
    let facts = collect_resource_dependency_edges(&root, &index);
    assert!(
        facts.edges.is_empty(),
        "unqualified include_str! shadowed crate-wide must not yield an exact edge: {:?}",
        facts.edges
    );
    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn cross_file_macro_shadow_in_the_package_withholds_the_exact_edge()
-> Result<(), Box<dyn std::error::Error>> {
    // The consumer and the shadowing macro live in different files of
    // one package; the old same-file check missed this.
    let (facts, root) = shadow_fixture(&[
        ("crates/a/src/lib.rs", EMBED),
        (
            "crates/a/src/macros.rs",
            "macro_rules! include_str { ($p:literal) => { \"fixed\" }; }\n",
        ),
    ])?;
    assert!(facts.edges.is_empty(), "{:?}", facts.edges);
    assert!(
        facts
            .limitations
            .iter()
            .any(|l| l.reason_code == "rust_resource_macro_shadowed"
                && l.consumer_file == Path::new("crates/a/src/lib.rs")),
        "{:?}",
        facts.limitations
    );
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn unparseable_sibling_that_mentions_the_macro_withholds_the_exact_edge()
-> Result<(), Box<dyn std::error::Error>> {
    // A sibling file the parser cannot read might define the shadowing
    // macro; the package fails closed on it, and a package that does not
    // mention the name keeps its edge.
    let (facts, root) = shadow_fixture(&[
        ("crates/a/src/lib.rs", EMBED),
        ("crates/a/src/broken.rs", "fn ( ??? include_str ???"),
        ("crates/b/src/lib.rs", EMBED),
        ("crates/b/src/broken.rs", "fn ( ??? nothing here ???"),
    ])?;
    let consumers: Vec<&Path> = facts
        .edges
        .iter()
        .map(|edge| edge.consumer_file.as_path())
        .collect();
    assert_eq!(
        consumers,
        vec![Path::new("crates/b/src/lib.rs")],
        "{facts:?}"
    );
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn use_imported_shadow_withholds_the_exact_edge() -> Result<(), Box<dyn std::error::Error>> {
    let (facts, root) = shadow_fixture(&[
        (
            "crates/a/src/lib.rs",
            "use crate::macros::include_str;\nconst D: &str = include_str!(\"../fixtures/data.json\");\n",
        ),
        ("crates/a/src/macros.rs", "pub fn unrelated() {}\n"),
    ])?;
    assert!(facts.edges.is_empty(), "{:?}", facts.edges);
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn shadow_in_another_package_and_other_macro_name_leave_the_exact_edge()
-> Result<(), Box<dyn std::error::Error>> {
    // Controls: a shadow of include_str in crate b does not touch crate
    // a, and a shadow of include_bytes does not touch an include_str call.
    let (facts, root) = shadow_fixture(&[
        ("crates/a/src/lib.rs", EMBED),
        (
            "crates/a/src/bytes.rs",
            "macro_rules! include_bytes { () => {}; }\n",
        ),
        (
            "crates/b/src/macros.rs",
            "macro_rules! include_str { () => {}; }\n",
        ),
    ])?;
    assert_eq!(facts.edges.len(), 1, "{:?}", facts);
    assert_eq!(
        facts.edges[0].consumer_file,
        PathBuf::from("crates/a/src/lib.rs")
    );
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn include_str_literal_produces_exact_resource_edge() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-resource-deps-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("fixtures"))?;
    fs::create_dir_all(root.join("src"))?;
    fs::write(root.join("fixtures/data.json"), "{}\n")?;
    fs::write(
        root.join("src/lib.rs"),
        "const DATA: &str = include_str!(\"../fixtures/data.json\");\n",
    )?;
    let sources = [
        ("fixtures/data.json", "{}\n"),
        (
            "src/lib.rs",
            "const DATA: &str = include_str!(\"../fixtures/data.json\");\n",
        ),
    ];
    let index = manual_index(&root, &sources)?;
    let facts = collect_resource_dependency_edges(&root, &index);
    assert_eq!(facts.edges.len(), 1, "{:?}", facts);
    assert_eq!(
        facts.edges[0].resource_path,
        PathBuf::from("fixtures/data.json")
    );
    assert_eq!(
        facts.edges[0].access_kind,
        ResourceAccessKindV1::ExactLiteralRepositoryPath
    );
    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn comment_and_string_mentions_do_not_create_edges() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-resource-deps-comments-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("src"))?;
    let source = r#"
// include_str!("ghost.json");
const NOTE: &str = "include_str!(\"ghost.json\")";
fn production() {}
"#;
    fs::write(root.join("src/lib.rs"), source)?;
    let index = manual_index(&root, &[("src/lib.rs", source)])?;
    let facts = collect_resource_dependency_edges(&root, &index);
    assert!(facts.edges.is_empty(), "{:?}", facts.edges);
    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn dynamic_embed_widens_plan_without_exact_consumer() {
    let mut edge = ResourceDependencyEdgeV1 {
        edge_id: "id".to_string(),
        semantic_digest: "digest".to_string(),
        resource_kind: ResourceKindV1::OpaqueOrDynamicResource,
        resource_path: PathBuf::from("generated/out.txt"),
        content_identity: "content:unresolved".to_string(),
        consumer_id: SymbolId("src/lib.rs::file_scope".to_string()),
        consumer_file: PathBuf::from("src/lib.rs"),
        consumer_line: 1,
        access_kind: ResourceAccessKindV1::DynamicOrUnresolved,
        resolution_basis: "dynamic".to_string(),
        base_presence: ResourcePresenceV1::Unknown,
        head_presence: ResourcePresenceV1::Unknown,
        completeness_class: ResourceCompletenessClassV1::Opaque,
        first_unresolved_edge: Some("dynamic".to_string()),
        limitations: vec!["dynamic".to_string()],
        non_claims: vec!["widen_fallback".to_string()],
    };
    let digest = ResourceDependencyEdgeV1::mint_semantic_digest(
        edge.resource_kind,
        &edge.resource_path,
        &edge.consumer_id,
        edge.access_kind,
        edge.completeness_class,
    );
    edge.semantic_digest = digest.clone();
    edge.edge_id = ResourceDependencyEdgeV1::mint_edge_id(&digest);
    let mut changed = BTreeSet::new();
    changed.insert(PathBuf::from("generated/out.txt"));
    let projection = project_resource_plan(
        &[edge],
        &changed,
        &BTreeSet::new(),
        &BTreeSet::new(),
        |_| Some("pkg-a".to_string()),
    );
    assert!(projection.impacted_consumers.is_empty());
    assert!(
        projection
            .limitations
            .iter()
            .any(|item| item.contains("resource_plan_empty_with_opaque_boundary"))
    );
    assert_eq!(projection.widened_packages.len(), 1);
}

#[test]
fn several_embeds_in_one_file_each_pick_their_own_consumer()
-> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-resource-deps-multi-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("fixtures"))?;
    fs::create_dir_all(root.join("src"))?;
    fs::write(root.join("fixtures/a.txt"), "a\n")?;
    fs::write(root.join("fixtures/b.txt"), "b\n")?;
    fs::write(root.join("fixtures/c.txt"), "c\n")?;
    let source = r#"
const TOP: &str = include_str!("../fixtures/c.txt");
fn first() -> &'static str {
    include_str!("../fixtures/a.txt")
}
fn second() -> &'static str {
    include_str!("../fixtures/b.txt")
}
"#;
    fs::write(root.join("src/lib.rs"), source)?;
    let index = manual_index(&root, &[("src/lib.rs", source)])?;
    let facts = collect_resource_dependency_edges(&root, &index);
    let consumer = |name: &str| {
        facts
            .edges
            .iter()
            .find(|edge| edge.resource_path.ends_with(name))
            .map(|edge| edge.consumer_id.0.clone())
    };
    assert_eq!(facts.edges.len(), 3);
    assert!(consumer("a.txt").is_some_and(|id| id.contains("first")));
    assert!(consumer("b.txt").is_some_and(|id| id.contains("second")));
    assert!(consumer("c.txt").is_some_and(|id| id.ends_with("::file_scope")));
    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn consumer_spans_build_the_function_table_once_across_many_lookups()
-> Result<(), Box<dyn std::error::Error>> {
    let source = "fn a() {\n    let _ = 1;\n}\nfn b() {\n    let _ = 2;\n}\n";
    let root = std::env::temp_dir();
    let index = manual_index(&root, &[("src/lib.rs", source)])?;
    let spans = ConsumerSpans::new(&index);
    assert_eq!(spans.builds.get(), 0, "table is built lazily");
    let file = Path::new("src/lib.rs");
    for line in [2, 5, 1, 4, 99] {
        let _ = spans.consumer_for_line(file, line);
    }
    assert_eq!(spans.builds.get(), 1, "one build for five lookups");
    assert_eq!(spans.consumer_for_line(file, 2).0, "src/lib.rs::a");
    assert_eq!(spans.consumer_for_line(file, 5).0, "src/lib.rs::b");
    assert!(
        spans
            .consumer_for_line(file, 99)
            .0
            .ends_with("::file_scope")
    );
    Ok(())
}

#[test]
fn nested_function_embed_selects_innermost_consumer() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-resource-deps-nested-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("fixtures"))?;
    fs::create_dir_all(root.join("src"))?;
    fs::write(root.join("fixtures/x.txt"), "x\n")?;
    let source = r#"
fn outer() {
    fn inner() {
        let _ = include_str!("../fixtures/x.txt");
    }
    let _ = inner();
}
"#;
    fs::write(root.join("src/lib.rs"), source)?;
    let index = manual_index(&root, &[("src/lib.rs", source)])?;
    let facts = collect_resource_dependency_edges(&root, &index);
    assert_eq!(facts.edges.len(), 1);
    assert!(
        facts.edges[0].consumer_id.0.contains("inner"),
        "{:?}",
        facts.edges[0].consumer_id
    );
    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn content_identity_reads_fixture_bytes_from_disk() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-resource-deps-bytes-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("fixtures"))?;
    fs::create_dir_all(root.join("src"))?;
    fs::write(root.join("fixtures/data.json"), "{}\n")?;
    let lib = "const DATA: &str = include_str!(\"../fixtures/data.json\");\n";
    fs::write(root.join("src/lib.rs"), lib)?;
    let index = manual_index(&root, &[("src/lib.rs", lib)])?;
    let first = collect_resource_dependency_edges(&root, &index);
    assert_eq!(first.edges.len(), 1);
    assert!(
        first.edges[0].content_identity.starts_with("bytes:sha256:"),
        "{}",
        first.edges[0].content_identity
    );
    fs::write(root.join("fixtures/data.json"), "{\"ok\":true}\n")?;
    let second = collect_resource_dependency_edges(&root, &index);
    assert_ne!(
        first.edges[0].content_identity, second.edges[0].content_identity,
        "fixture edit should change disk-backed content identity"
    );
    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn dynamic_include_bytes_producer_widens_package_on_resource_change()
-> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-resource-deps-dynamic-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("src"))?;
    let source = r#"fn read() { let _ = include_bytes!(concat!(env!("OUT_DIR"), "/x.bin")); }"#;
    fs::write(root.join("src/lib.rs"), source)?;
    let index = manual_index(&root, &[("src/lib.rs", source)])?;
    let facts = collect_resource_dependency_edges(&root, &index);
    assert_eq!(facts.edges.len(), 1);
    assert_eq!(
        facts.edges[0].resource_kind,
        ResourceKindV1::OpaqueOrDynamicResource
    );
    let mut changed = BTreeSet::new();
    changed.insert(PathBuf::from("generated/out.bin"));
    let projection = project_resource_plan(
        &facts.edges,
        &changed,
        &BTreeSet::new(),
        &BTreeSet::new(),
        |_| Some("pkg-a".to_string()),
    );
    assert_eq!(projection.widened_packages.len(), 1);
    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn fixture_owner_affinity_is_not_resource_authority() {
    assert_ne!(
        RelationReason::FixtureOwnerAffinity.as_str(),
        ResourceAccessKindV1::ExactLiteralRepositoryPath.as_str()
    );
    assert!(!RelationReason::FixtureOwnerAffinity.establishes_reach(true));
}

#[test]
fn resource_only_change_projects_to_validation_obligation() {
    let resource_path = PathBuf::from("fixtures/data.json");
    let consumer_id = SymbolId("tests/it.rs::reads_fixture".to_string());
    let digest = ResourceDependencyEdgeV1::mint_semantic_digest(
        ResourceKindV1::CompileTimeEmbedded,
        &resource_path,
        &consumer_id,
        ResourceAccessKindV1::ExactLiteralRepositoryPath,
        ResourceCompletenessClassV1::Exact,
    );
    let edge = ResourceDependencyEdgeV1 {
        edge_id: ResourceDependencyEdgeV1::mint_edge_id(&digest),
        semantic_digest: digest,
        resource_kind: ResourceKindV1::CompileTimeEmbedded,
        resource_path: resource_path.clone(),
        content_identity: "source:abc".to_string(),
        consumer_id,
        consumer_file: PathBuf::from("tests/it.rs"),
        consumer_line: 2,
        access_kind: ResourceAccessKindV1::ExactLiteralRepositoryPath,
        resolution_basis: "include_str_literal".to_string(),
        base_presence: ResourcePresenceV1::Present,
        head_presence: ResourcePresenceV1::Present,
        completeness_class: ResourceCompletenessClassV1::Exact,
        first_unresolved_edge: None,
        limitations: Vec::new(),
        non_claims: Vec::new(),
    };
    let mut changed = BTreeSet::new();
    changed.insert(resource_path);
    let projection = project_resource_plan(
        &[edge],
        &changed,
        &BTreeSet::new(),
        &BTreeSet::new(),
        |_| Some("pkg-a".to_string()),
    );
    assert_eq!(projection.validation_obligations.len(), 1);
    assert_eq!(
        projection.validation_obligations[0].change_kind,
        ResourceChangeKindV1::Modified
    );
}
