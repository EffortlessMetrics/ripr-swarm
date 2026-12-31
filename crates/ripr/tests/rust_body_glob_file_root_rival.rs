//! End-to-end witness for #22064: a body-local `use dep::*` in an integration
//! test shadows a file-root decoy function and credits the library owner.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const LIB_AFTER: &str = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\n\npub mod unrelated {\n    pub fn other() {}\n}\n";

fn write_repo(root: &std::path::Path, tests: &str) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| format!("tests dir: {error}"))?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"lib_proptest\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", LIB_AFTER)?;
    write("tests/boundary.rs", tests)?;
    write(
        "diff.patch",
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n-    if amount > threshold { amount - 10 } else { amount }\n+    if amount >= threshold { amount - 10 } else { amount }\n }\n",
    )?;
    Ok(())
}

fn predicate_finding(tests: &str) -> Result<ripr_contract::domain::probe::Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-body-glob-file-root-{}-{sequence}",
            std::process::id()
        )),
    };
    write_repo(&repo.root, tests)?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    let count = output.findings.len();
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.family.as_str() == "predicate")
        .ok_or_else(|| format!("missing predicate finding (saw {count} findings)"))
}

fn related_tests(tests: &str) -> Result<Vec<String>, String> {
    let finding = predicate_finding(tests)?;
    let mut names = finding
        .related_tests
        .iter()
        .filter(|test| {
            test.relation_reason
                .is_some_and(|reason| reason.as_str() == "direct_owner_call")
        })
        .map(|test| test.name.clone())
        .collect::<Vec<_>>();
    names.sort();
    Ok(names)
}

#[test]
fn a_body_glob_credits_the_owner_beside_a_file_root_decoy() -> Result<(), String> {
    let tests = "fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }\n\n#[test]\nfn eq_boundary() {\n    use lib_proptest::*;\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
    assert_eq!(
        related_tests(tests)?,
        vec!["eq_boundary".to_string()],
        "body glob must credit the library owner"
    );
    Ok(())
}

#[test]
fn a_nested_module_super_import_still_reaches_the_file_root_decoy() -> Result<(), String> {
    let tests = "fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }\n\nmod tests {\n    use super::*;\n\n    #[test]\n    fn nested() {\n        assert_eq!(discounted_total(100, 100), 777);\n    }\n}\n";
    assert!(
        related_tests(tests)?.is_empty(),
        "#20795: nested `use super::*` must not credit the production owner"
    );
    Ok(())
}

#[test]
fn a_body_glob_over_a_module_without_the_name_does_not_credit_the_owner() -> Result<(), String> {
    let tests = "fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }\n\n#[test]\nfn wrong_module() {\n    use lib_proptest::unrelated::*;\n    assert_eq!(discounted_total(100, 100), 777);\n}\n";
    assert_ne!(
        predicate_finding(tests)?.class.as_str(),
        "exposed",
        "a body glob over a submodule that does not export the owner must not credit production"
    );
    Ok(())
}

#[test]
fn two_body_globs_do_not_credit_the_owner() -> Result<(), String> {
    let tests = "fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }\n\nmod rival {\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 1 }\n}\n\n#[test]\nfn ambiguous() {\n    use lib_proptest::*;\n    use rival::*;\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
    assert_eq!(
        predicate_finding(tests)?.class.as_str(),
        "infection_unknown",
        "two body globs that could both supply the name keep the unsettled reading"
    );
    Ok(())
}

/// A glob written in braces brings in the same names.
#[test]
fn a_braced_body_glob_credits_the_owner_like_a_plain_one() -> Result<(), String> {
    for import in ["use lib_proptest::{*};", "use lib_proptest::{self, *};"] {
        let tests = format!(
            "fn discounted_total(_amount: i32, _threshold: i32) -> i32 {{ 777 }}\n\n#[test]\nfn boundary() {{\n    {import}\n    assert_eq!(discounted_total(100, 100), 90);\n}}\n"
        );
        let finding = predicate_finding(&tests)?;
        assert_eq!(finding.class.as_str(), "exposed", "{import}");
    }
    // Control: braces around a module that does not export the owner.
    let other = "fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }\n\n#[test]\nfn boundary() {\n    use lib_proptest::unrelated::{*};\n    assert_eq!(discounted_total(100, 100), 777);\n}\n";
    assert_ne!(predicate_finding(other)?.class.as_str(), "exposed");
    Ok(())
}

/// An explicit import binds the name whatever a glob beside it brings in, so
/// the glob must not set the test aside.
#[test]
fn an_explicit_import_beside_a_body_glob_still_reaches_the_owner() -> Result<(), String> {
    for imports in [
        "use std::collections::*;\n    use lib_proptest::discounted_total;",
        "use lib_proptest::discounted_total;\n    use std::collections::*;",
        "use lib_proptest::unrelated::*;\n    use lib_proptest::{discounted_total, unrelated};",
        "use lib_proptest::*;\n    use lib_proptest::discounted_total;",
    ] {
        let tests = format!(
            "fn discounted_total(_amount: i32, _threshold: i32) -> i32 {{ 777 }}\n\n#[test]\nfn boundary() {{\n    {imports}\n    assert_eq!(discounted_total(100, 100), 90);\n}}\n"
        );
        let finding = predicate_finding(&tests)?;
        assert_eq!(finding.class.as_str(), "exposed", "{imports}");
    }
    Ok(())
}
