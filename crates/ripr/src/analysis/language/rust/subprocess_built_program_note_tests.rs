#![cfg(not(ripr_lib_test_skip = "analysis::language::rust"))]
//! #21526: integration tests that spawn the built binary must surface
//! `rust_subprocess_binary_reach_unresolved` even when unrelated test names
//! share a method token or the changed owner is not in `src/main.rs`.

use super::{
    apply_rust_no_static_path_limit, find_subprocess_binary_test,
    oracles::PropertyMacroMentionIndex,
};
use crate::analysis::classify::{self, find_related_tests};
use crate::analysis::facts::member_crates::MemberCrates;
use crate::analysis::facts::{RustIndex, SharedFactSlice, TestFact, build_index};
use crate::domain::{
    ActivationEvidence, AnalysisScope, Confidence, DeltaKind, ExposureClass, Finding, OracleKind,
    OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RelatedTestRole, RelationReason,
    RevealEvidence, RiprEvidence, SourceCurrentness, SourceLocation, StageEvidence, StageState,
    StaticLimitKind, SymbolId,
};
use std::path::{Path, PathBuf};

const SUBPROCESS_EVIDENCE: &str = "An integration test invokes a Cargo-built binary, but ripr cannot yet map that binary back to the changed owner; no subprocess reach or receipt claim is made.";

fn write(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    std::fs::write(path, contents).map_err(|err| err.to_string())
}

fn temp_root(label: &str) -> Result<PathBuf, String> {
    let stamp = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-subprocess-note-{label}-{stamp}"));
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    Ok(root)
}

fn wire_workspace(index: &mut RustIndex, root: &Path) {
    index.member_crates = MemberCrates::new(root);
}

fn push_integration_test(index: &mut RustIndex, name: &str, body: &str) {
    index.push_test(TestFact {
        name: name.to_string(),
        file: PathBuf::from("tests/integration.rs"),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.into(),
        calls: SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: SharedFactSlice::empty(),
        attrs: SharedFactSlice::empty(),
        nested_fn_names: SharedFactSlice::empty(),
        let_bindings: SharedFactSlice::empty(),
        generated: None,
    });
}

fn empty_finding_shell(class: ExposureClass, probe: Probe) -> Finding {
    let stage = |state| StageEvidence::new(state, Confidence::Low, "stage");
    Finding {
        analysis_scope: AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: probe.id.0.clone(),
        canonical_gap: None,
        probe,
        class,
        ripr: RiprEvidence {
            reach: stage(StageState::Weak),
            infect: stage(StageState::Unknown),
            propagate: stage(StageState::Yes),
            reveal: RevealEvidence {
                observe: stage(StageState::No),
                discriminate: stage(StageState::No),
            },
        },
        confidence: 0.48,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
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
        source_currentness: SourceCurrentness::CandidateCurrent,
        base_line: None,
    }
}

fn probe_at(file: &str, line: usize, owner: Option<SymbolId>) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId(format!("probe:{file}:{line}")),
        location: SourceLocation::new(file, line, 1),
        owner,
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: None,
        after: None,
        expression: "1".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

#[test]
fn unrelated_owner_named_test_on_proximity_finding_still_gets_subprocess_limit()
-> Result<(), String> {
    let root = temp_root("name-token")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root.join("src/main.rs"), "fn main() {}\n")?;
    write(&root.join("src/metrics.rs"), "pub fn record() { 1 }\n")?;
    write(&root.join("tests/integration.rs"), "")?;

    let paths = ["src/main.rs", "src/metrics.rs", "tests/integration.rs"].map(PathBuf::from);
    let mut index = RustIndex::default();
    index.workspace_authority = Some(
        crate::analysis::facts::WorkspaceRootAuthority::from_sources(
            &root,
            paths.iter().map(|path| (path, "")),
        ),
    );
    wire_workspace(&mut index, &root);
    push_integration_test(
        &mut index,
        "a_case_of_a_shapefile_renders_only_its_record",
        r#"Command::new(env!("CARGO_BIN_EXE_svc")).output().unwrap();"#,
    );

    let mentions = PropertyMacroMentionIndex::new(&index, &root);
    let probe = probe_at(
        "src/metrics.rs",
        1,
        Some(SymbolId("src/metrics.rs::record".to_string())),
    );
    let mut finding = empty_finding_shell(ExposureClass::ReachableUnrevealed, probe.clone());
    finding.related_tests.push(RelatedTest {
        name: "a_case_of_a_shapefile_renders_only_its_record".to_string(),
        file: PathBuf::from("tests/unrelated.rs"),
        line: 1,
        oracle: None,
        oracle_kind: OracleKind::Unknown,
        oracle_strength: OracleStrength::None,
        relation_reason: Some(RelationReason::OwnerNamedTest),
        relation_confidence: None,
        miss: None,
        role: RelatedTestRole::Contributing,
        miss_support: None,
    });
    let reach = classify::TransitiveReachIndex::new(&index);
    apply_rust_no_static_path_limit(&mut finding, &probe, &index, &mentions, &reach, None);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::RustSubprocessBinaryReachUnresolved)
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == SUBPROCESS_EVIDENCE),
        "{:?}",
        finding.evidence
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn changed_const_in_library_source_gets_subprocess_limit_when_binary_spawns() -> Result<(), String>
{
    let root = temp_root("const-lib")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/main.rs"),
        "const X: i32 = 0;\nfn main() {}\n",
    )?;
    write(
        &root.join("src/config.rs"),
        "pub const ROUTE: &str = \"/_/metrics\";\n",
    )?;
    write(&root.join("tests/integration.rs"), "")?;

    let paths = ["src/main.rs", "src/config.rs", "tests/integration.rs"].map(PathBuf::from);
    let mut index = RustIndex::default();
    index.workspace_authority = Some(
        crate::analysis::facts::WorkspaceRootAuthority::from_sources(
            &root,
            paths.iter().map(|path| (path, "")),
        ),
    );
    wire_workspace(&mut index, &root);
    push_integration_test(
        &mut index,
        "cli_metrics",
        r#"Command::new(env!("CARGO_BIN_EXE_svc")).output().unwrap();"#,
    );

    let mentions = PropertyMacroMentionIndex::new(&index, &root);
    let probe = probe_at("src/config.rs", 1, None);
    let mut finding = empty_finding_shell(ExposureClass::StaticUnknown, probe.clone());
    let reach = classify::TransitiveReachIndex::new(&index);
    apply_rust_no_static_path_limit(&mut finding, &probe, &index, &mentions, &reach, None);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::RustSubprocessBinaryReachUnresolved)
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn inherent_method_call_on_another_type_does_not_count_as_related() -> Result<(), String> {
    let root = temp_root("wrong-type-record")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct HttpMetrics;
impl HttpMetrics {
    pub fn record(&self) {}
}
pub struct Other;
impl Other {
    pub fn record(&self) {}
}
"#,
    )?;
    write(
        &root.join("src/tui/tests.rs"),
        r#"use crate::Other;
#[test]
fn updates_panel() {
    let o = Other;
    o.record();
}
"#,
    )?;
    let index = build_index(
        &root,
        &[
            PathBuf::from("src/lib.rs"),
            PathBuf::from("src/tui/tests.rs"),
        ],
    )?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.id.0.contains("HttpMetrics"))
        .ok_or("fixture did not index HttpMetrics::record")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
    assert!(
        related.iter().all(|(test, _)| test.name != "updates_panel"),
        "Other::record must not relate HttpMetrics::record: {related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn direct_same_type_test_call_still_relates() -> Result<(), String> {
    let root = temp_root("direct-record")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct HttpMetrics;
impl HttpMetrics {
    pub fn record(&self) { let _ = 1; }
}
#[cfg(test)]
mod tests {
    use super::HttpMetrics;
    #[test]
    fn pins_record() {
        let m = HttpMetrics;
        m.record();
        assert_eq!(2, 2);
    }
}"#,
    )?;
    let index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.id.0.contains("HttpMetrics"))
        .ok_or("fixture did not index record")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
    assert!(
        related.iter().any(|(test, reason)| {
            test.name == "pins_record" && *reason == RelationReason::DirectOwnerCall
        }),
        "{related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn find_subprocess_accepts_library_owner_in_binary_package() -> Result<(), String> {
    let root = temp_root("lib-owner")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"worker\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root.join("src/main.rs"), "fn main() {}\n")?;
    let paths = ["src/main.rs", "src/lib.rs", "tests/cli.rs"].map(PathBuf::from);
    let mut index = RustIndex::default();
    index.workspace_authority = Some(
        crate::analysis::facts::WorkspaceRootAuthority::from_sources(
            &root,
            paths.iter().map(|path| (path, "")),
        ),
    );
    wire_workspace(&mut index, &root);
    push_integration_test(
        &mut index,
        "cli_receipt",
        r#"Command::new(env!("CARGO_BIN_EXE_worker")).output().unwrap();"#,
    );
    let mentions = PropertyMacroMentionIndex::new(&index, &root);
    let limit = find_subprocess_binary_test(
        &index,
        Path::new("src/lib.rs"),
        mentions.subprocess_package_filter(Path::new("src/lib.rs")),
        || mentions.always_built(&index),
    );
    assert!(limit.is_some());
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn substring_test_names_no_longer_match_short_owner_names() -> Result<(), String> {
    let root = temp_root("newest")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root.join("src/lib.rs"), "pub fn new() -> i32 { 0 }\n")?;
    write(
        &root.join("tests/names.rs"),
        "#[test]\nfn scrolling_the_log_stops_short_of_the_newest_line() {\n    assert_eq!(2, 2);\n}\n",
    )?;
    let index = build_index(
        &root,
        &[PathBuf::from("src/lib.rs"), PathBuf::from("tests/names.rs")],
    )?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "new")
        .ok_or("fixture did not index new")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
    assert!(
        related.is_empty(),
        "newest in the test name must not relate `new`: {related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn exposed_findings_with_strong_reach_do_not_get_subprocess_limit() -> Result<(), String> {
    let root = temp_root("exposed-no-subprocess")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root.join("src/main.rs"), "fn main() {}\n")?;
    write(&root.join("src/lib.rs"), "pub fn score() -> i32 { 1 }\n")?;
    write(&root.join("tests/integration.rs"), "")?;

    let paths = ["src/main.rs", "src/lib.rs", "tests/integration.rs"].map(PathBuf::from);
    let mut index = RustIndex::default();
    index.workspace_authority = Some(
        crate::analysis::facts::WorkspaceRootAuthority::from_sources(
            &root,
            paths.iter().map(|path| (path, "")),
        ),
    );
    wire_workspace(&mut index, &root);
    push_integration_test(
        &mut index,
        "cli_smoke",
        r#"Command::new(env!("CARGO_BIN_EXE_svc")).output().unwrap();"#,
    );

    let mentions = PropertyMacroMentionIndex::new(&index, &root);
    let probe = probe_at(
        "src/lib.rs",
        1,
        Some(SymbolId("src/lib.rs::score".to_string())),
    );
    let mut finding = empty_finding_shell(ExposureClass::Exposed, probe.clone());
    finding.ripr.reach = StageEvidence::new(StageState::Yes, Confidence::High, "stage");
    finding.related_tests.push(RelatedTest {
        name: "unit_pins_score".to_string(),
        file: PathBuf::from("src/lib.rs"),
        line: 10,
        oracle: Some("assert_eq!(score(), 1);".to_string()),
        oracle_kind: OracleKind::RelationalCheck,
        oracle_strength: OracleStrength::Strong,
        relation_reason: Some(RelationReason::DirectOwnerCall),
        relation_confidence: None,
        miss: None,
        role: RelatedTestRole::Contributing,
        miss_support: None,
    });

    let reach = classify::TransitiveReachIndex::new(&index);
    apply_rust_no_static_path_limit(&mut finding, &probe, &index, &mentions, &reach, None);
    assert_eq!(finding.static_limit_kind, None);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn find_subprocess_accepts_src_bin_autodiscovered_binary() -> Result<(), String> {
    let root = temp_root("src-bin-only")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"worker\"\nversion = \"0.1.0\"\nedition = \"2024\"\nautobins = false\n[[bin]]\nname = \"worker\"\npath = \"src/bin/worker.rs\"\n",
    )?;
    write(&root.join("src/lib.rs"), "pub fn run() {}\n")?;
    write(&root.join("src/bin/worker.rs"), "fn main() {}\n")?;
    write(&root.join("tests/cli.rs"), "")?;

    let paths = [
        "src/lib.rs",
        "src/bin/worker.rs",
        "tests/cli.rs",
        "Cargo.toml",
    ]
    .map(PathBuf::from);
    let mut index = RustIndex::default();
    index.workspace_authority = Some(
        crate::analysis::facts::WorkspaceRootAuthority::from_sources(
            &root,
            paths.iter().map(|path| (path, "")),
        ),
    );
    wire_workspace(&mut index, &root);
    push_integration_test(
        &mut index,
        "cli_receipt",
        r#"Command::new(env!("CARGO_BIN_EXE_worker")).output().unwrap();"#,
    );

    let mentions = PropertyMacroMentionIndex::new(&index, &root);
    assert!(
        index
            .member_crates
            .package_has_invocable_binary(Path::new("src/lib.rs")),
        "src/bin autodiscovered binary should qualify the package"
    );
    let limit = find_subprocess_binary_test(
        &index,
        Path::new("src/lib.rs"),
        mentions.subprocess_package_filter(Path::new("src/lib.rs")),
        || mentions.always_built(&index),
    );
    assert!(limit.is_some());
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn library_only_member_does_not_inherit_sibling_cli_subprocess_limit() -> Result<(), String> {
    let root = temp_root("lib-only-workspace")?;
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"libcrate\", \"app\"]\nresolver = \"2\"\n",
    )?;
    write(
        &root.join("libcrate/Cargo.toml"),
        "[package]\nname = \"libcrate\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("libcrate/src/lib.rs"),
        "pub fn work() -> i32 { 0 }\n",
    )?;
    write(&root.join("app/src/main.rs"), "fn main() {}\n")?;
    write(&root.join("app/tests/cli.rs"), "")?;

    let paths = [
        "libcrate/src/lib.rs",
        "app/src/main.rs",
        "app/tests/cli.rs",
        "libcrate/Cargo.toml",
        "app/Cargo.toml",
    ]
    .map(PathBuf::from);
    let mut index = RustIndex::default();
    index.workspace_authority = Some(
        crate::analysis::facts::WorkspaceRootAuthority::from_sources(
            &root,
            paths.iter().map(|path| (path, "")),
        ),
    );
    wire_workspace(&mut index, &root);
    index.push_test(TestFact {
        name: "cli_smoke".to_string(),
        file: PathBuf::from("app/tests/cli.rs"),
        start_line: 1,
        end_line: 1,
        body: r#"Command::new(env!("CARGO_BIN_EXE_app")).output().unwrap();"#.into(),
        calls: SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: SharedFactSlice::empty(),
        attrs: SharedFactSlice::empty(),
        nested_fn_names: SharedFactSlice::empty(),
        let_bindings: SharedFactSlice::empty(),
        generated: None,
    });

    assert!(
        !index
            .member_crates
            .package_has_invocable_binary(Path::new("libcrate/src/lib.rs")),
        "library-only member must not claim a default main.rs binary"
    );
    let mentions = PropertyMacroMentionIndex::new(&index, &root);
    let limit = find_subprocess_binary_test(
        &index,
        Path::new("libcrate/src/lib.rs"),
        mentions.subprocess_package_filter(Path::new("libcrate/src/lib.rs")),
        || mentions.always_built(&index),
    );
    assert!(limit.is_none());
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

fn record_owner_fixture(
    test_name: &str,
    test_body: &str,
) -> Result<(PathBuf, RustIndex, Probe), String> {
    let root = temp_root(&format!("record-{test_name}"))?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct M {
    n: i32,
}
impl M {
    pub fn new() -> Self {
        M { n: 0 }
    }
    pub fn record(&mut self, k: i32) -> i32 {
        self.n += k * 2;
        self.n
    }
}
"#,
    )?;
    let test_source = format!("#[test]\nfn {test_name}() {{\n    {test_body}\n}}\n");
    write(
        &root.join("tests").join(format!("{test_name}.rs")),
        test_source.as_str(),
    )?;
    let test_path = PathBuf::from("tests").join(format!("{test_name}.rs"));
    let index = build_index(&root, &[PathBuf::from("src/lib.rs"), test_path])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.file.ends_with("lib.rs"))
        .ok_or("fixture did not index M::record")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    Ok((root, index, probe))
}

#[test]
fn field_index_and_mutex_receivers_still_relate_record() -> Result<(), String> {
    let cases = [
        (
            "field_receiver",
            "struct W { m: M }\n    let mut w = W { m: M::new() };\n    w.m.record(2);",
        ),
        (
            "index_receiver",
            "let mut v = vec![M::new()];\n    v[0].record(2);",
        ),
        (
            "mutex_receiver",
            "use std::sync::Mutex;\n    if let Ok(mut guard) = Mutex::new(M::new()).lock() {\n        guard.record(2);\n    }",
        ),
    ];
    for (name, body) in cases {
        let (root, index, probe) = record_owner_fixture(name, body)?;
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "record" && function.file.ends_with("lib.rs"))
            .ok_or("missing owner")?;
        let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
        assert!(
            related.iter().any(|(test, _)| test.name == name),
            "{name}: untyped receiver must stay related: {related:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }
    Ok(())
}

#[test]
fn library_owner_property_macro_witness_before_subprocess_binary() -> Result<(), String> {
    let root = temp_root("proptest-before-subprocess")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root.join("src/main.rs"), "fn main() {}\n")?;
    write(
        &root.join("src/lib.rs"),
        "pub fn top(k: i32) -> i32 {\n    k * 2\n}\n",
    )?;
    write(
        &root.join("tests/prop.rs"),
        r#"proptest::proptest! {
    #[test]
    fn top_holds(k in 0..10i32) {
        proptest::prop_assert_eq!(svc::top(k), k * 2);
    }
}
"#,
    )?;
    write(
        &root.join("tests/integration.rs"),
        r#"#[test]
fn cli_smoke() {
    std::process::Command::new(env!("CARGO_BIN_EXE_svc")).output().unwrap();
}
"#,
    )?;
    let paths = [
        "src/main.rs",
        "src/lib.rs",
        "tests/prop.rs",
        "tests/integration.rs",
    ]
    .map(PathBuf::from);
    let mut index = build_index(&root, &paths)?;
    wire_workspace(&mut index, &root);
    let mentions = PropertyMacroMentionIndex::new(&index, &root);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "top")
        .ok_or("missing top")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let mut finding = empty_finding_shell(ExposureClass::NoStaticPath, probe.clone());
    let reach = classify::TransitiveReachIndex::new(&index);
    apply_rust_no_static_path_limit(&mut finding, &probe, &index, &mentions, &reach, None);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::RustMacroReachUnresolved),
        "property-macro witness must not be displaced by subprocess note: {:?}",
        finding.evidence
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn rival_bare_call_plus_test_helper_still_relates_owner() -> Result<(), String> {
    let root = temp_root("rival-plus-helper")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct Other;
impl Other {
    pub fn record(&self) {}
}
pub struct M {
    n: i32,
}
impl M {
    pub fn new() -> Self {
        M { n: 0 }
    }
    pub fn record(&mut self, k: i32) -> i32 {
        self.n += k * 2;
        self.n
    }
}
#[cfg(test)]
mod rival_helper_tests {
    use super::{M, Other};

    fn h() {
        let mut m = M::new();
        m.record(2);
    }

    #[test]
    fn other_plus_helper() {
        let o = Other;
        o.record();
        h();
    }
}
"#,
    )?;
    let mut index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    wire_workspace(&mut index, &root);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.id.0.contains("M"))
        .ok_or("missing M::record")?;
    let helper = index
        .functions()
        .iter()
        .find(|function| function.name == "h")
        .ok_or("missing helper h")?;
    let chain = crate::analysis::classify::HelperChain {
        hops: vec![crate::analysis::classify::HelperHop {
            caller: helper.clone(),
            call_text: "m.record(2)".to_string(),
            arguments: vec!["2".to_string()],
            receiver: None,
            through_macro: false,
            multi_site: false,
            module_qualified: false,
            crate_qualifier: None,
            transparent_macros_rebound: false,
            verified_macro_roots: Vec::new(),
            diverging_handlers: Vec::new(),
        }],
        stop_above: None,
    };
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, Some(&chain), None);
    assert!(
        related
            .iter()
            .any(|(test, reason)| test.name == "other_plus_helper"
                && *reason == RelationReason::HelperOwnerCall),
        "helper reach must survive a rival bare record call: {related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn rival_bare_call_plus_field_receiver_still_relates_owner() -> Result<(), String> {
    let root = temp_root("rival-plus-field")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct Other;
impl Other {
    pub fn record(&self) {}
}
pub struct M {
    n: i32,
}
impl M {
    pub fn new() -> Self {
        M { n: 0 }
    }
    pub fn record(&mut self, k: i32) -> i32 {
        self.n += k * 2;
        self.n
    }
}
pub struct W {
    pub m: M,
}
#[cfg(test)]
mod rival_field_tests {
    use super::{M, Other, W};

    fn h() -> W {
        W { m: M::new() }
    }

    #[test]
    fn rival_bare_plus_field_receiver() {
        let q = Other;
        q.record();
        let mut w = h();
        w.m.record(2);
    }
}
"#,
    )?;
    let mut index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    wire_workspace(&mut index, &root);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.id.0.contains("M"))
        .ok_or("missing M::record")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
    assert!(
        related.iter().any(|(test, reason)| {
            test.name == "rival_bare_plus_field_receiver"
                && matches!(
                    reason,
                    RelationReason::DirectOwnerCall | RelationReason::WeakTokenSubstring
                )
        }),
        "field receiver on M must relate despite rival bare binding: {related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn rival_only_bare_call_omits_related_test_row() -> Result<(), String> {
    let root = temp_root("rival-only")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct Other;
impl Other {
    pub fn record(&self) -> i32 {
        1
    }
}
pub struct M {
    n: i32,
}
impl M {
    pub fn record(&mut self, k: i32) -> i32 {
        self.n += k * 2;
        self.n
    }
}
#[cfg(test)]
mod rival_only {
    use super::Other;

    #[test]
    fn other_only() {
        let q = Other;
        assert_eq!(q.record(), 1);
    }
}
"#,
    )?;
    let mut index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    wire_workspace(&mut index, &root);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.id.0.contains("M"))
        .ok_or("missing M::record")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
    assert!(
        !related.iter().any(|(test, _)| test.name == "other_only"),
        "rival-only bare calls must not relate to M::record: {related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn rival_bare_plus_unresolved_index_receiver_keeps_related_test() -> Result<(), String> {
    let root = temp_root("rival-plus-index")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct Other;
impl Other {
    pub fn record(&self) {}
}
pub struct M {
    n: i32,
}
impl M {
    pub fn new() -> Self {
        M { n: 0 }
    }
    pub fn record(&mut self, k: i32) -> i32 {
        self.n += k * 2;
        self.n
    }
}
#[cfg(test)]
mod rival_index {
    use super::{M, Other};

    #[test]
    fn other_plus_vec_index() {
        let q = Other;
        q.record();
        let mut v = vec![M::new()];
        assert_eq!(v[0].record(2), 2);
    }
}
"#,
    )?;
    let mut index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    wire_workspace(&mut index, &root);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.id.0.contains("M"))
        .ok_or("missing M::record")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
    assert!(
        related
            .iter()
            .any(|(test, reason)| test.name == "other_plus_vec_index"
                && *reason == RelationReason::WeakTokenSubstring),
        "unresolved index receiver must keep weak name-only relation: {related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn rival_bare_plus_library_helper_call_keeps_related_test() -> Result<(), String> {
    let root = temp_root("rival-plus-total")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct Other;
impl Other {
    pub fn record(&self) {}
}
pub struct M {
    n: i32,
}
impl M {
    pub fn new() -> Self {
        M { n: 0 }
    }
    pub fn record(&mut self, k: i32) -> i32 {
        self.n += k * 2;
        self.n
    }
}
pub fn total(k: i32) -> i32 {
    M::new().record(k)
}
#[cfg(test)]
mod rival_total {
    use super::{Other, total};

    #[test]
    fn other_plus_total() {
        let q = Other;
        q.record();
        assert_eq!(total(2), 2);
    }
}
"#,
    )?;
    let paths = [PathBuf::from("src/lib.rs")];
    let mut index = build_index(&root, &paths)?;
    wire_workspace(&mut index, &root);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.id.0.contains("M"))
        .ok_or("missing M::record")?;
    let helper = index
        .functions()
        .iter()
        .find(|function| function.name == "total")
        .ok_or("missing total")?;
    let chain = crate::analysis::classify::HelperChain {
        hops: vec![crate::analysis::classify::HelperHop {
            caller: helper.clone(),
            call_text: "M::new().record(k)".to_string(),
            arguments: vec!["k".to_string()],
            receiver: None,
            through_macro: false,
            multi_site: false,
            module_qualified: false,
            crate_qualifier: None,
            transparent_macros_rebound: false,
            verified_macro_roots: Vec::new(),
            diverging_handlers: Vec::new(),
        }],
        stop_above: None,
    };
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, Some(&chain), None);
    assert!(
        related
            .iter()
            .any(|(test, reason)| test.name == "other_plus_total"
                && *reason == RelationReason::HelperOwnerCall),
        "library helper reach must survive rival bare call: {related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn rival_bare_plus_fn_item_to_owner_method_keeps_related_test() -> Result<(), String> {
    let root = temp_root("rival-plus-fn-item")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct Other;
impl Other {
    pub fn record(&self) {}
}
pub struct M {
    n: i32,
}
impl M {
    pub fn new() -> Self {
        M { n: 0 }
    }
    pub fn record(&mut self, k: i32) -> i32 {
        self.n += k * 2;
        self.n
    }
}
#[cfg(test)]
mod rival_fn_item {
    use super::{M, Other};

    #[test]
    fn other_plus_fn_item() {
        let q = Other;
        q.record();
        let f: fn(&mut M, i32) -> i32 = M::record;
        f(&mut M::new(), 2);
    }
}
"#,
    )?;
    let mut index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    wire_workspace(&mut index, &root);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.id.0.contains("M"))
        .ok_or("missing M::record")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
    assert!(
        related
            .iter()
            .any(|(test, _)| test.name == "other_plus_fn_item"),
        "fn item spelling M::record must keep related test: {related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn rival_bare_plus_total_without_helper_chain_keeps_related_test() -> Result<(), String> {
    let root = temp_root("rival-plus-total-no-chain")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct Other;
impl Other {
    pub fn record(&self) {}
}
pub struct M {
    n: i32,
}
impl M {
    pub fn new() -> Self {
        M { n: 0 }
    }
    pub fn record(&mut self, k: i32) -> i32 {
        self.n += k * 2;
        self.n
    }
}
pub fn total(k: i32) -> i32 {
    let mut m = M::new();
    m.record(k)
}
#[cfg(test)]
mod rival_total_no_chain {
    use super::{Other, total};

    #[test]
    fn other_plus_total_no_chain() {
        let q = Other;
        q.record();
        assert_eq!(total(2), 2);
    }
}
"#,
    )?;
    let mut index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    wire_workspace(&mut index, &root);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.id.0.contains("M"))
        .ok_or("missing M::record")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
    assert!(
        related
            .iter()
            .any(|(test, _)| test.name == "other_plus_total_no_chain"),
        "calling total(2) must keep related test for transitive reach: {related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn rival_bare_plus_sv_go_keeps_related_test() -> Result<(), String> {
    let root = temp_root("rival-plus-sv-go")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        r#"pub struct Other;
impl Other {
    pub fn record(&self) {}
}
pub struct M {
    n: i32,
}
impl M {
    pub fn new() -> Self {
        M { n: 0 }
    }
    pub fn record(&mut self, k: i32) -> i32 {
        self.n += k * 2;
        self.n
    }
}
pub struct Sv {
    m: M,
}
impl Sv {
    pub fn go(&self, k: i32) -> i32 {
        let mut m = self.m;
        m.record(k)
    }
}
#[cfg(test)]
mod rival_sv_go {
    use super::{Other, Sv, M};

    #[test]
    fn other_plus_sv_go() {
        let q = Other;
        q.record();
        assert_eq!(Sv { m: M::new() }.go(2), 2);
    }
}
"#,
    )?;
    let mut index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    wire_workspace(&mut index, &root);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record" && function.id.0.contains("M"))
        .ok_or("missing M::record")?;
    let probe = probe_at(
        owner.file.to_string_lossy().as_ref(),
        owner.start_line,
        Some(owner.id.clone()),
    );
    let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
    assert!(
        related
            .iter()
            .any(|(test, _)| test.name == "other_plus_sv_go"),
        "Sv::go reach must keep related test: {related:?}"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
