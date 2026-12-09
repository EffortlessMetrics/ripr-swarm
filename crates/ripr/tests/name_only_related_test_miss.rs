//! #18012: in a crate whose tests live only in `tests/`, a related test linked
//! to the changed owner by a name token or file proximity alone never reads as
//! "has no assertion" (the row to inspect) beside reach text that says no test
//! is seen calling the owner. Its miss is the reach statement itself:
//! `no_call_path`, rendered "no established call path ...; linked by name
//! only". A test with an established call path keeps its own miss unchanged.

use ripr::domain::{RelatedTestMiss, RelationReason};
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn numeric_identifier(s: &str) -> Option<u64> {
    if s.len() > 2 && s.starts_with('0') {
        return None;
    }
    s.parse().ok()
}
";

const DIFF: &str = "diff --git a/src/parse.rs b/src/parse.rs
index 1111111..2222222 100644
--- a/src/parse.rs
+++ b/src/parse.rs
@@ -1,5 +1,5 @@
 pub fn numeric_identifier(s: &str) -> Option<u64> {
-    if s.len() > 1 && s.starts_with('0') {
+    if s.len() > 2 && s.starts_with('0') {
         return None;
     }
     s.parse().ok()
";

fn finding_with_test(test_file: &str, test_source: &str) -> Result<Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-name-only-related-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"semverlike\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("src/lib.rs"),
            "mod parse;\npub use parse::numeric_identifier;\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(root.join("src/parse.rs"), OWNER).map_err(|e| e.to_string())?;
        std::fs::write(root.join(test_file), test_source).map_err(|e| e.to_string())?;
        std::fs::write(root.join("diff.patch"), DIFF).map_err(|e| e.to_string())?;
        let output = check_workspace(CheckInput {
            root: root.clone(),
            base: None,
            diff_file: Some(root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut on_line = output
            .findings
            .into_iter()
            .filter(|finding| finding.probe.location.line == 2);
        match (on_line.next(), on_line.next()) {
            (Some(finding), None) => Ok(finding),
            _ => Err("premise: exactly one finding on line 2".to_string()),
        }
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn a_name_token_only_assertion_free_test_reports_no_call_path_not_no_assertion()
-> Result<(), String> {
    let finding = finding_with_test(
        "tests/test_parse.rs",
        "#[test]\nfn test_numeric_leading_digit() {\n    let _x = 1;\n}\n",
    )?;
    let row = finding
        .related_tests
        .iter()
        .find(|test| test.name == "test_numeric_leading_digit")
        .ok_or("premise: the name-token test is a related row")?;
    assert_eq!(
        row.relation_reason,
        Some(RelationReason::WeakTokenSubstring)
    );
    assert_eq!(row.miss, Some(RelatedTestMiss::NoCallPath));
    Ok(())
}

#[test]
fn a_test_with_an_established_call_path_keeps_its_own_miss() -> Result<(), String> {
    let finding = finding_with_test(
        "tests/test_parse.rs",
        "use semverlike::numeric_identifier;\n#[test]\nfn test_numeric_leading_digit() {\n    let _ = numeric_identifier(\"01\");\n}\n",
    )?;
    let row = finding
        .related_tests
        .iter()
        .find(|test| test.name == "test_numeric_leading_digit")
        .ok_or("premise: the calling test is a related row")?;
    assert_eq!(row.relation_reason, Some(RelationReason::DirectOwnerCall));
    assert_eq!(row.miss, Some(RelatedTestMiss::NoAssertion));
    Ok(())
}
