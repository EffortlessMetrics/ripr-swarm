//! A test that imports the changed function from another workspace crate is
//! related to it although its own crate, or another dependency, declares the
//! same name (#22638; RIPR-SPEC-0172).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn f(n: u32) -> u32 {\n    n + 2\n}\n";
const RIVAL: &str = "pub fn f(n: u32) -> u32 { n }\n";
const DEPENDENT: &str = "[package]\nname = 'b'\nversion = '0.0.0'\nedition = '2021'\n[dependencies]\na = { path = '../a' }\nc = { path = '../c' }\n";
const TEST: &str = "use a::f;\n#[test]\nfn t() {\n    assert_eq!(f(1), 3);\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed `n + 2` of `a::f`. `files` completes the crates
/// `b`, which depends on `a` and `c`, and `c`.
fn class(files: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-import-names-dependency-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let shared = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['a', 'b', 'c']\nresolver = '2'\n",
        ),
        (
            "a/Cargo.toml",
            "[package]\nname = 'a'\nversion = '0.0.0'\nedition = '2021'\n",
        ),
        (
            "c/Cargo.toml",
            "[package]\nname = 'c'\nversion = '0.0.0'\nedition = '2021'\n",
        ),
        ("a/src/lib.rs", OWNER),
        ("b/src/lib.rs", "pub fn g() {}\n"),
        ("c/src/lib.rs", "pub fn h() {}\n"),
        ("b/Cargo.toml", DEPENDENT),
        (
            "change.diff",
            "diff --git a/a/src/lib.rs b/a/src/lib.rs\n--- a/a/src/lib.rs\n+++ b/a/src/lib.rs\n@@ -2 +2 @@\n-    n + 1\n+    n + 2\n",
        ),
    ];
    for (name, source) in shared.iter().chain(files) {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, source).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    match json["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding["classification"]
            .as_str()
            .unwrap_or_default()
            .to_string()),
        _ => Err(format!("expected one finding: {json}")),
    }
}

#[test]
fn an_import_from_the_dependency_outweighs_a_same_named_definition() -> Result<(), String> {
    let method = "pub struct Q;\nimpl Q { pub fn f(&self, n: u32) -> u32 { n } }\n";
    let unit = format!("pub mod k;\n#[cfg(test)]\nmod tests {{\n{TEST}}}\n");
    let path = TEST.replace("use a::f;\n", "").replace("f(1)", "a::f(1)");
    let inherited = "use a::f;\nmod inner {\n    use super::*;\n    #[test]\n    fn t() {\n        assert_eq!(f(1), 3);\n    }\n}\n";
    for (label, files) in [
        (
            "function in the test's crate",
            vec![("b/src/lib.rs", RIVAL), ("b/tests/t.rs", TEST)],
        ),
        (
            "method in the test's crate",
            vec![("b/src/lib.rs", method), ("b/tests/t.rs", TEST)],
        ),
        (
            "function in another dependency",
            vec![("c/src/lib.rs", RIVAL), ("b/tests/t.rs", TEST)],
        ),
        (
            "unit test beside the rival's module",
            vec![("b/src/lib.rs", unit.as_str()), ("b/src/k.rs", RIVAL)],
        ),
        (
            "crate path",
            vec![("b/src/lib.rs", RIVAL), ("b/tests/t.rs", path.as_str())],
        ),
        (
            "import of the enclosing file",
            vec![("b/src/lib.rs", RIVAL), ("b/tests/t.rs", inherited)],
        ),
    ] {
        assert_eq!(class(&files)?, "exposed", "{label}");
    }
    Ok(())
}

#[test]
fn a_call_that_may_mean_the_rival_stays_unrelated() -> Result<(), String> {
    let body = "    #[test]\n    fn t() {\n        assert_eq!(f(1), 3);\n    }\n";
    let nearer = format!("use a::f;\nmod inner {{\n    use b::f;\n{body}}}\n");
    let own = format!("use a::f;\nmod inner {{\n    fn f(n: u32) -> u32 {{ n + 2 }}\n{body}}}\n");
    let glob = format!("use a::f;\nmod inner {{\n    use super::*;\n    use b::*;\n{body}}}\n");
    let local_crate = "mod a { pub fn f(n: u32) -> u32 { n + 2 } }\n#[test]\nfn t() {\n    assert_eq!(a::f(1), 3);\n}\n";
    let block = "use a::f;\n#[test]\nfn t() {\n    use b::f;\n    assert_eq!(f(1), 3);\n}\n";
    let gated = TEST.replace(
        "use a::f;",
        "#[cfg(any())]\nuse a::f;\n#[cfg(not(any()))]\nuse b::f;",
    );
    for (label, test) in [
        ("rival's import", TEST.replace("a::f", "b::f")),
        ("nearer import of the rival", nearer),
        ("nearer function", own),
        ("nearer glob of the rival's crate", glob),
        ("local module named like the crate", local_crate.to_string()),
        ("import in the body", block.to_string()),
        ("gated import", gated),
        ("a call of the rival too", TEST.replace("3)", "b::f(3))")),
        (
            "glob imports only",
            TEST.replace("use a::f;", "use a::*;\nuse b::*;"),
        ),
    ] {
        let files = [("b/src/lib.rs", RIVAL), ("b/tests/t.rs", test.as_str())];
        let class = class(&files)?;
        assert_ne!(class, "exposed", "{label}");
    }
    Ok(())
}
