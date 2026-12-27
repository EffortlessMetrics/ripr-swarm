//! #19913: helper-chain reach must not follow a bare call that names a local
//! closure instead of the workspace callee.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-helper-chain-closure-19913-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        std::fs::create_dir(path.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir(path.join("tests")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str = "[package]\nname = \"clash\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n[[test]]\nname = \"api\"\npath = \"tests/api.rs\"\n";

const LIB: &str = "fn score(x: i32) -> i32 {\n    x + 100\n}\n\npub fn entry(x: i32) -> i32 {\n    score(x)\n}\n\npub fn total(x: i32) -> i32 {\n    let score = |n: i32| n + 7;\n    score(x)\n}\n";

const API_TEST: &str = "use clash::total;\n\nfn score_h(x: i32) -> i32 { x }\n\n#[test]\nfn total_adds_seven() {\n    assert_eq!(total(score_h(11)), 18);\n}\n";

const SCORE_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n fn score(x: i32) -> i32 {\n-    x + 100\n+    x + 101\n }\n";

fn score_finding(lib: &str, diff: &str, api: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("tests/api.rs"), api).map_err(|error| error.to_string())?;
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| {
            finding["source_currentness"] == "candidate_current"
                && finding["probe"]["file"]
                    .as_str()
                    .is_some_and(|file| file.ends_with("src/lib.rs"))
                && finding["probe"]["line"].as_u64() == Some(2)
        })
        .cloned()
        .ok_or_else(|| format!("no candidate score-line finding: {json}"))
}

fn related_test_names(finding: &Value) -> Vec<String> {
    let mut names: Vec<String> = finding["related_tests"]
        .as_array()
        .map(|tests| {
            tests
                .iter()
                .filter_map(|test| test["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    names.sort_unstable();
    names
}

#[test]
fn a_closure_shadowed_wrapper_does_not_relate_its_test_to_score() -> Result<(), String> {
    let finding = score_finding(LIB, SCORE_DIFF, API_TEST)?;
    assert!(
        !related_test_names(&finding)
            .iter()
            .any(|name| name == "total_adds_seven"),
        "total_adds_seven must not relate to score: {finding}"
    );
    Ok(())
}

#[test]
fn a_direct_wrapper_still_relates_its_test_to_score() -> Result<(), String> {
    const API: &str =
        "use clash::entry;\n\n#[test]\nfn entry_forwards() {\n    assert_eq!(entry(1), 101);\n}\n";
    let finding = score_finding(LIB, SCORE_DIFF, API)?;
    assert!(
        related_test_names(&finding)
            .iter()
            .any(|name| name == "entry_forwards"),
        "entry_forwards should relate to score: {finding}"
    );
    Ok(())
}
