use super::*;
use crate::analysis::language::{LanguageAdapter, RustAdapter};
use crate::analysis::{AnalysisMode, AnalysisOptions};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn receipt_requires_complete_matching_sources_and_live_authority() -> Result<(), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-owner-receipt-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir_all(fixture.0.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(fixture.0.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        fixture.0.join("Cargo.toml"),
        "[package]\nname=\"ar\"\nversion=\"0.1.0\"\nedition=\"2021\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let owner = "pub fn rate(kind: &str) -> u32 {\n    match kind {\n        \"gold\" => 10,\n        \"silver\" => 7,\n        _ => 0,\n    }\n}\n";
    let test = "use ar::rate;\n#[test]\nfn runs() {\n    let r = rate(\"silver\");\n    assert!(r < 100);\n}\n";
    std::fs::write(fixture.0.join("src/lib.rs"), owner).map_err(|e| e.to_string())?;
    std::fs::write(fixture.0.join("tests/t.rs"), test).map_err(|e| e.to_string())?;
    let options = AnalysisOptions {
        scip_index_path: None,
        scip_manifest_path: None,
        root: fixture.0.clone(),
        base: None,
        diff_file: None,
        mode: AnalysisMode::Deep,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
    };
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,7 +1,7 @@\n pub fn rate(kind: &str) -> u32 {\n     match kind {\n         \"gold\" => 10,\n-        \"silver\" => 5,\n+        \"silver\" => 7,\n         _ => 0,\n     }\n }\n";
    let changed = crate::analysis::diff::parse_unified_diff(diff);
    let result =
        RustAdapter.analyze_diff(&options, &crate::config::OraclePolicy::default(), &changed)?;
    let finding = result
        .findings
        .iter()
        .find(|f| f.probe.family == ProbeFamily::MatchArm && f.probe.location.line == 4)
        .ok_or("fixture must produce the changed match arm")?;
    let unbound = result
        .rust_match_arm_scope
        .clone()
        .ok_or("complete producer must publish scope")?;
    let scope = bind_input(
        unbound.clone(),
        Some("subject"),
        &result.rust_consumed_sources,
    )
    .ok_or("same producer sources must seal")?;
    let receipt_ref = receipt(&scope, finding, Some("subject"))
        .ok_or("actual-owner positive must be admitted")?;
    let paths = [PathBuf::from("src/lib.rs"), PathBuf::from("tests/t.rs")];
    let index = super::super::facts::build_index(&fixture.0, &paths)?;
    assert!(matches_index(receipt_ref, &index));
    assert!(receipt(&scope, finding, None).is_none());
    assert!(receipt(&scope, finding, Some("another-subject")).is_none());
    let mut other = finding.clone();
    other.probe.expression.push_str(" changed");
    assert!(receipt(&scope, &other, Some("subject")).is_none());
    assert!(
        from_index(
            &fixture.0,
            &index,
            false,
            &result.findings,
            &result.rust_consumed_sources
        )
        .is_none()
    );
    let mut moved = result.rust_consumed_sources.clone();
    moved.record(Path::new("src/lib.rs"), Some(b"different source"));
    assert!(bind_input(unbound, Some("subject"), &moved).is_none());
    std::fs::write(
        fixture.0.join("tests/t.rs"),
        format!("{test}// changed source\n"),
    )
    .map_err(|e| e.to_string())?;
    let changed_index = super::super::facts::build_index(&fixture.0, &paths)?;
    assert!(!matches_index(receipt_ref, &changed_index));

    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind,
    };
    let mut outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteWithFindings,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: 1,
            finding_count: 1,
        },
        Vec::new(),
    )?;
    assert!(outcome.rust_match_arm_scope.is_none());
    outcome.rust_match_arm_scope = Some(scope);
    let json = serde_json::to_value(&outcome).map_err(|e| e.to_string())?;
    assert!(json.get("rust_match_arm_scope").is_none());
    let restored: AnalysisOutcome = serde_json::from_value(json).map_err(|e| e.to_string())?;
    assert!(restored.rust_match_arm_scope.is_none());
    assert_eq!(restored.semantic_digest()?, outcome.semantic_digest()?);
    Ok(())
}
