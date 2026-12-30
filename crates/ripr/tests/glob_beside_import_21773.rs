//! #21773: `use super::*;` brings the changed function into the test module,
//! whatever other glob import stands beside it.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TEST: &str = "#[test]\nfn weighs() {\n    assert_eq!(weight(4), 12);\n}\n";

/// Whether `input * 2` to `input * 3` in `weight`, declared by `head`, reads
/// exposed when `rest` follows it in the file and `tests/t.rs` is `integration`.
fn exposed(head: &str, rest: &str, integration: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-second-glob-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let source = format!("{head}(input: i32) -> i32 {{\n    input * 3\n}}\n{rest}\n");
    let line = 1 + head.matches('\n').count() + 1;
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nproptest = \"1\"\n\n[workspace]\n".to_string(),
        ),
        ("src/lib.rs", source),
        ("tests/t.rs", integration.to_string()),
        (
            "diff.patch",
            format!("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-    input * 2\n+    input * 3\n"),
        ),
    ] {
        let path = fixture.0.join(relative);
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| format!("write {relative}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if output.findings.is_empty() {
        return Err(format!("no finding for {head} {rest} {integration}"));
    }
    Ok(output
        .findings
        .iter()
        .all(|finding| finding.class == ExposureClass::Exposed))
}

fn module(uses: &str) -> String {
    format!("#[cfg(test)]\nmod tests {{\n{uses}\n{TEST}}}\n")
}

#[test]
fn a_glob_beside_the_one_that_brings_the_function_in_changes_nothing() -> Result<(), String> {
    for uses in [
        "use super::*;",
        "use super::*;\nuse std::collections::*;",
        "use proptest::prelude::*;\nuse super::*;",
        "#[warn(unused_imports)]\nuse super::*;\nuse proptest::prelude::*;",
    ] {
        for head in ["pub fn weight", "fn weight"] {
            assert!(exposed(head, &module(uses), "")?, "{head} {uses}");
        }
    }
    let inner = "pub mod prelude {\n    pub use crate::weight;\n}\n";
    for (rest, uses) in [
        ("", "use app::*;\nuse proptest::prelude::*;\n"),
        (inner, "use app::prelude::*;\nuse proptest::prelude::*;\n"),
    ] {
        let test = format!("{uses}{TEST}");
        assert!(exposed("pub fn weight", rest, &test)?, "{uses}");
    }
    // The function of the module itself hides every glob.
    assert!(exposed("use proptest::prelude::*;\nfn weight", TEST, "")?);
    Ok(())
}

#[test]
fn a_glob_that_may_not_bring_the_function_in_leaves_the_call_open() -> Result<(), String> {
    for (head, rest) in [
        // One of the two is left out, and nothing says which.
        (
            "fn weight",
            module(
                "#[cfg(feature = \"own\")]\nuse super::*;\n#[cfg(not(feature = \"own\"))]\nuse proptest::prelude::*;",
            ),
        ),
        (
            "#[cfg(feature = \"own\")]\nfn weight",
            module("use super::*;\nuse proptest::prelude::*;"),
        ),
        (
            "use proptest::prelude::*;\n#[cfg(feature = \"own\")]\nfn weight",
            TEST.to_string(),
        ),
        // The call may compile and mean either.
        (
            "#![allow(ambiguous_glob_imports)]\nfn weight",
            module("use proptest::prelude::*;\nuse super::*;"),
        ),
        // Neither glob is of the function's module.
        (
            "fn weight",
            module("use std::collections::*;\nuse proptest::prelude::*;"),
        ),
    ] {
        assert!(!exposed(head, &rest, "")?, "{head} {rest}");
    }
    // A private function is not brought in, without a word from rustc.
    let private = "pub fn other() {}\n";
    let test = format!("use app::*;\nuse proptest::prelude::*;\n{TEST}");
    assert!(!exposed("fn weight", private, &test)?, "private");
    let nested = "}\n#[cfg(test)]\nmod tests {\nuse crate::scale::*;\nuse proptest::prelude::*;\n#[test]\nfn weighs() {\n    assert_eq!(weight(4), 12);\n}\n}\n";
    for (head, expected) in [
        ("pub mod scale {\npub fn weight", true),
        ("pub mod scale {\nfn weight", false),
    ] {
        assert_eq!(exposed(head, nested, "")?, expected, "{head}");
    }
    Ok(())
}
