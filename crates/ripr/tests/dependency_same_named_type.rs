//! A method keeps the credit its own crate's tests give it when a dependency
//! of that crate declares a type of the same name (#23404; RIPR-SPEC-0171).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const TYPE: &str = "#[derive(Default)]\npub struct S { pub v: u32 }\nimpl S {\n    pub fn new() -> Self { S { v: 0 } }\n    pub fn f(&self, n: u32) -> u32 {\n        n + 2\n    }\n}\n";
const TEST: &str = "use b::S;\n#[test]\nfn t() {\n    assert_eq!(S::new().f(1), 3);\n}\n";
const CHANGE_B: &str = "diff --git a/b/src/lib.rs b/b/src/lib.rs\n--- a/b/src/lib.rs\n+++ b/b/src/lib.rs\n@@ -6 +6 @@\n-        n + 1\n+        n + 2\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn manifest(name: &str, rest: &str) -> String {
    format!("[package]\nname = '{name}'\nversion = '0.0.0'\nedition = '2021'\n{rest}")
}

/// The class of every finding in `b/src/lib.rs`. `files` completes the crates
/// `a` and `b`; `b` depends on `a`, and both declare `S`.
fn classes(files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-type-beside-dependency-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let (a, b) = (
        manifest("a", ""),
        manifest("b", "[dependencies]\na = { path = '../a' }\n"),
    );
    let library_a =
        format!("{TYPE}pub fn one() -> u32 {{ 1 }}\npub mod parts {{ pub use crate::S; }}\n");
    // Both crates change, so the index holds both types.
    let change = format!("{}{CHANGE_B}", CHANGE_B.replace("/b/", "/a/"));
    let shared = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['a', 'b']\nresolver = '2'\n",
        ),
        ("a/Cargo.toml", a.as_str()),
        ("b/Cargo.toml", b.as_str()),
        ("a/src/lib.rs", library_a.as_str()),
        ("b/src/lib.rs", TYPE),
        ("change.diff", change.as_str()),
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
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    Ok(json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|finding| {
            finding["probe"]["file"]
                .as_str()
                .is_some_and(|file| file.ends_with("b/src/lib.rs"))
        })
        .filter_map(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .collect())
}

#[test]
fn a_crates_own_type_keeps_its_tests_beside_its_dependencys() -> Result<(), String> {
    let another_item = "use a::one;\n#[test]\nfn one_is_one() {\n    assert_eq!(one(), 1);\n}\n";
    let unit = format!(
        "{TYPE}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{ assert_eq!(S::new().f(1), 3); }}\n}}\n"
    );
    let own_path = format!("{TYPE}pub fn fresh() -> S {{\n    crate::S::new()\n}}\n");
    for (label, files) in [
        ("an integration test", vec![("b/tests/t.rs", TEST)]),
        ("a unit test", vec![("b/src/lib.rs", unit.as_str())]),
        (
            "another item of the dependency in use",
            vec![("b/tests/t.rs", TEST), ("b/tests/other.rs", another_item)],
        ),
        (
            "a path to the crate's own type",
            vec![("b/src/lib.rs", own_path.as_str()), ("b/tests/t.rs", TEST)],
        ),
    ] {
        assert_eq!(classes(&files)?, ["exposed"], "{label}");
    }
    Ok(())
}

#[test]
fn a_test_of_the_dependencys_type_gives_no_credit() -> Result<(), String> {
    let test = |import: &str, ty: &str| TEST.replace("use b::S;", import).replace("S::new", ty);
    for (label, source) in [
        ("by name", test("use a::S;", "S::new")),
        ("in a list", test("use a::{one, S};", "S::new")),
        ("by a glob", test("use a::*;", "S::new")),
        ("by its path", test("", "a::S::new")),
        (
            "under another crate name",
            test("use a as base;", "base::S::new"),
        ),
        ("through a module", test("use a::parts;", "parts::S::new")),
        (
            "through an extern crate",
            test("extern crate a as base;", "base::S::new"),
        ),
    ] {
        let found = classes(&[("b/tests/t.rs", &source)])?;
        assert_eq!(found.len(), 1, "{label}");
        assert_ne!(found, ["exposed"], "{label}");
    }
    let handed_on = [
        ("b/tests/common/mod.rs", "pub use a::S;\n"),
        (
            "b/tests/t.rs",
            "mod common;\nuse common::S;\n#[test]\nfn t() {\n    assert_eq!(S::new().f(1), 3);\n}\n",
        ),
    ];
    assert_ne!(classes(&handed_on)?, ["exposed"]);
    Ok(())
}
