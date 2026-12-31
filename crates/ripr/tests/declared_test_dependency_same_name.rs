//! A method keeps the credit its own package's tests give it when a package
//! that depends on it, or one changed beside it, declares a type of the same
//! name (#21625; RIPR-SPEC-0172).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const TYPE: &str = "#[derive(Default)]\npub struct S { pub v: u32 }\nimpl S {\n    pub fn new() -> Self { S { v: 0 } }\n    pub fn f(&self, n: u32) -> u32 {\n        n + 2\n    }\n}\n";
const TEST: &str = "use a::S;\n#[test]\nfn t() {\n    assert_eq!(S::new().f(1), 3);\n}\n";
const CHANGE_A: &str = "diff --git a/a/src/lib.rs b/a/src/lib.rs\n--- a/a/src/lib.rs\n+++ b/a/src/lib.rs\n@@ -6 +6 @@\n-        n + 1\n+        n + 2\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn manifest(name: &str, rest: &str) -> String {
    format!("[package]\nname = '{name}'\nversion = '0.0.0'\nedition = '2021'\n{rest}")
}

/// The class of every finding, in order. `files` completes the crates `a` and
/// `b`; unless one of them says otherwise, `b` depends on `a`.
fn classes(mode: &Mode, files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-same-named-type-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let (a, b) = (
        manifest("a", ""),
        manifest("b", "[dependencies]\na = { path = '../a' }\n"),
    );
    let shared = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['a', 'b']\nresolver = '2'\n",
        ),
        ("a/Cargo.toml", a.as_str()),
        ("b/Cargo.toml", b.as_str()),
        ("a/src/lib.rs", TYPE),
        ("change.diff", CHANGE_A),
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
        mode: mode.clone(),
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
        .filter_map(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .collect())
}

#[test]
fn a_dependents_type_of_the_same_name_takes_no_credit() -> Result<(), String> {
    let twin = TYPE.replace("n + 2", "n");
    let plain = "pub struct S { pub v: u32 }\n";
    let default = TEST.replace("S::new()", "S::default()");
    let path = TEST
        .replace("use a::S;\n", "")
        .replace("S::new()", "a::S::new()");
    let unit = format!(
        "{TYPE}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{ assert_eq!(S::new().f(1), 3); }}\n}}\n"
    );
    for (label, files) in [
        (
            "same methods",
            vec![("b/src/lib.rs", twin.as_str()), ("a/tests/t.rs", TEST)],
        ),
        (
            "derived default",
            vec![("b/src/lib.rs", plain), ("a/tests/t.rs", &default)],
        ),
        (
            "crate path",
            vec![("b/src/lib.rs", plain), ("a/tests/t.rs", &path)],
        ),
        (
            "unit test",
            vec![("b/src/lib.rs", twin.as_str()), ("a/src/lib.rs", &unit)],
        ),
    ] {
        for mode in [Mode::Draft, Mode::Ready] {
            assert_eq!(classes(&mode, &files)?, ["exposed"], "{label}, {mode:?}");
        }
    }
    Ok(())
}

#[test]
fn a_method_changed_in_two_crates_keeps_the_answer_each_gets_alone() -> Result<(), String> {
    let both = format!(
        "{CHANGE_A}{}",
        CHANGE_A
            .replace("a/src", "b/src")
            .replace("a/a/", "a/b/")
            .replace("b/a/", "b/b/")
    );
    let independent = manifest("b", "");
    let test_b = TEST.replace("a::S", "b::S");
    let files = [
        ("b/Cargo.toml", independent.as_str()),
        ("b/src/lib.rs", TYPE),
        ("change.diff", both.as_str()),
        ("a/tests/t.rs", TEST),
    ];
    let mut tested = files.to_vec();
    tested.push(("b/tests/t.rs", test_b.as_str()));
    assert_eq!(classes(&Mode::Draft, &tested)?, ["exposed", "exposed"]);
    let one = classes(&Mode::Draft, &files)?;
    assert_eq!(one.len(), 2);
    assert_eq!(one[0], "exposed");
    assert_ne!(one[1], "exposed", "only a's method is tested");
    Ok(())
}

#[test]
fn a_test_of_the_other_type_gives_no_credit() -> Result<(), String> {
    let twin = TYPE.replace("n + 2", "n * 3");
    let of_b = TEST.replace("a::S", "b::S");
    let cyclic = manifest("a", "[dev-dependencies]\nb = { path = '../b' }\n");
    let glob = TEST.replace("use a::S;", "use b::*;");
    let common = TEST.replace("use a::S;", "mod common;\nuse common::*;");
    let third = TEST.replace("use a::S;", "use c::*;");
    let three = "[workspace]\nmembers = ['a', 'b', 'c']\nresolver = '2'\n";
    let through = manifest("a", "[dev-dependencies]\nc = { path = '../c' }\n");
    let hands_on = manifest("c", "[dependencies]\nb = { path = '../b' }\n");
    let weak = TEST.replace("assert_eq!(S::new().f(1), 3)", "S::new().f(1)");
    for (label, files) in [
        (
            "b's own test",
            vec![("b/src/lib.rs", twin.as_str()), ("b/tests/t.rs", &of_b)],
        ),
        (
            "a's test of b's type",
            vec![
                ("a/Cargo.toml", cyclic.as_str()),
                ("b/src/lib.rs", &twin),
                ("a/tests/t.rs", &of_b),
            ],
        ),
        (
            "a's test of b's type through a glob",
            vec![
                ("a/Cargo.toml", cyclic.as_str()),
                ("b/src/lib.rs", &twin),
                ("a/tests/t.rs", &glob),
            ],
        ),
        (
            "a's test of b's type through a shared test module",
            vec![
                ("a/Cargo.toml", cyclic.as_str()),
                ("b/src/lib.rs", &twin),
                ("a/tests/common/mod.rs", "pub use b::S;\n"),
                ("a/tests/t.rs", &common),
            ],
        ),
        (
            "a's test of b's type through a third crate",
            vec![
                ("Cargo.toml", three),
                ("a/Cargo.toml", through.as_str()),
                ("c/Cargo.toml", &hands_on),
                ("c/src/lib.rs", "pub use b::S;\n"),
                ("b/src/lib.rs", &twin),
                ("a/tests/t.rs", &third),
            ],
        ),
        (
            "no assertion",
            vec![("b/src/lib.rs", twin.as_str()), ("a/tests/t.rs", &weak)],
        ),
    ] {
        for mode in [Mode::Draft, Mode::Ready] {
            let found = classes(&mode, &files)?;
            assert_eq!(found.len(), 1, "{label}");
            assert_ne!(found, ["exposed"], "{label}, {mode:?}");
        }
    }
    Ok(())
}
