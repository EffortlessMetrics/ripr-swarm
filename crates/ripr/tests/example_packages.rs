//! A demo program that is a package of its own under `examples/` is example
//! code, as `examples/<name>.rs` is, unless a test or another package uses it
//! (#23450).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const DEMO: &str =
    "fn main() {\n    println!(\"{}\", over(6));\n}\n\nfn over(n: u32) -> bool {\n    n >= 5\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The report on the edit from `n > 5` to `n >= 5` in `owner`, the file of a
/// package in `package`, with a library `crates/gauge` beside it and `more`
/// other files.
fn report(package: &str, owner: &str, more: &[(&str, &str)]) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-example-packages-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let line = DEMO
        .lines()
        .position(|line| line.contains(">="))
        .ok_or("a changed line")?
        + 1;
    let diff =
        format!("--- a/{owner}\n+++ b/{owner}\n@@ -{line} +{line} @@\n-    n > 5\n+    n >= 5\n");
    let manifest = |name: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
    };
    let demo_manifest = format!("{package}/Cargo.toml");
    let mut files = vec![
        (
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\", \"examples/*\"]\n".to_string(),
        ),
        ("crates/gauge/Cargo.toml", manifest("gauge")),
        ("crates/gauge/src/lib.rs", "pub fn one() {}\n".to_string()),
        (demo_manifest.as_str(), manifest("demo")),
        (owner, DEMO.to_string()),
        ("change.diff", diff),
    ];
    files.extend(more.iter().map(|(name, text)| (*name, text.to_string())));
    for (name, text) in files {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())
}

fn findings(package: &str, owner: &str, more: &[(&str, &str)]) -> Result<usize, String> {
    let report = report(package, owner, more)?;
    Ok(report["findings"]
        .as_array()
        .ok_or("no findings list")?
        .len())
}

#[test]
fn a_demo_package_gives_no_finding() -> Result<(), String> {
    for (package, owner) in [
        ("examples/demo", "examples/demo/src/main.rs"),
        ("examples/demo", "examples/demo/src/screens/list.rs"),
        ("examples/web/demo", "examples/web/demo/src/main.rs"),
        ("examples", "examples/src/bin/client.rs"),
        (
            "crates/gauge/examples/demo",
            "crates/gauge/examples/demo/src/main.rs",
        ),
    ] {
        let more: &[(&str, &str)] = if owner.ends_with("list.rs") {
            &[
                ("examples/demo/src/main.rs", "mod screens;\nfn main() {}\n"),
                ("examples/demo/src/screens/mod.rs", "pub mod list;\n"),
            ]
        } else {
            &[]
        };
        assert_eq!(findings(package, owner, more)?, 0, "{owner}");
    }
    Ok(())
}

#[test]
fn a_demo_that_something_tests_or_uses_keeps_its_findings() -> Result<(), String> {
    let (package, owner) = ("examples/demo", "examples/demo/src/main.rs");
    let cases: [(&str, &[(&str, &str)]); 8] = [
        (
            "a unit test",
            &[(
                "examples/demo/src/list.rs",
                "#[test]\nfn one() {\n    assert_eq!(1, 1);\n}\n",
            )],
        ),
        (
            "a tests folder",
            &[("examples/demo/tests/run.rs", "fn helper() {}\n")],
        ),
        (
            "a package that depends on it",
            &[(
                "crates/gauge/Cargo.toml",
                "[package]\nname = \"gauge\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dev-dependencies]\ndemo = { path = \"../../examples/demo\" }\n",
            )],
        ),
        (
            "a demo with a test that depends on it",
            &[
                (
                    "examples/e2e/Cargo.toml",
                    "[package]\nname = \"e2e\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\ndemo = { path = \"../demo\" }\n",
                ),
                (
                    "examples/e2e/src/lib.rs",
                    "#[test]\nfn one() {\n    assert_eq!(1, 1);\n}\n",
                ),
            ],
        ),
        (
            "a test elsewhere that mounts its file",
            &[(
                "crates/gauge/tests/demo.rs",
                "#[path = \"../../../examples/demo/src/main.rs\"]\nmod demo;\n",
            )],
        ),
        (
            "a test target without a harness",
            &[
                (
                    "examples/demo/Cargo.toml",
                    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[[test]]\nname = \"run\"\npath = \"checks/run.rs\"\nharness = false\n",
                ),
                ("examples/demo/checks/run.rs", "fn main() {}\n"),
            ],
        ),
        (
            "a manifest that does not parse",
            &[("crates/broken/Cargo.toml", "[package\n")],
        ),
        (
            "a doc example",
            &[(
                "examples/demo/src/list.rs",
                "fn a() {}\n/// ```\n/// a();\n/// ```\nfn b() {}\n",
            )],
        ),
    ];
    for (name, more) in cases {
        assert!(findings(package, owner, more)? > 0, "{name}");
    }
    Ok(())
}

#[test]
fn a_package_elsewhere_keeps_its_findings() -> Result<(), String> {
    for package in ["crates/examples-kit", "tools/demo"] {
        let owner = format!("{package}/src/main.rs");
        assert!(findings(package, &owner, &[])? > 0, "{package}");
    }
    Ok(())
}
