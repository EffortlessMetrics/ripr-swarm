//! The default mode follows a test in a dependent crate when the workspace also
//! holds a crate that has nothing to do with the change (#23684).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const GAUGE: &str = "pub struct Cap;\n\nimpl Cap {\n    pub fn new() -> Self {\n        Cap\n    }\n\n    pub fn scale(&self, n: u32) -> u32 {\n        n * 3\n    }\n}\n\npub fn twice(n: u32) -> u32 {\n    n * 3\n}\n";
const RIVAL: &str = "pub mod other {\n    pub fn twice(n: u32) -> u32 {\n        n + n\n    }\n}\n";
const METHOD_LINE: usize = 9;
const FUNCTION_LINE: usize = 14;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn package(name: &str, dependencies: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{dependencies}"
    )
}

/// The classes of the edit `n * 2` to `n * 3` at `line` of `gauge`, with the
/// test file `test` in the crate `front`, which depends on `gauge` and on
/// `supplier`, whose library is `supplier`. `stranger` is a crate nobody uses.
fn classes(line: usize, test: &str, supplier: &str, mode: &Mode) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-dependent-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let files = [
        (
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n".to_string(),
        ),
        ("crates/gauge/Cargo.toml", package("gauge", "")),
        ("crates/gauge/src/lib.rs", GAUGE.to_string()),
        ("crates/supplier/Cargo.toml", package("supplier", "")),
        ("crates/supplier/src/lib.rs", supplier.to_string()),
        (
            "crates/front/Cargo.toml",
            package(
                "front",
                "gauge = { path = \"../gauge\" }\nsupplier = { path = \"../supplier\" }\n",
            ),
        ),
        ("crates/front/src/lib.rs", "pub fn mine() {}\n".to_string()),
        ("crates/front/tests/t.rs", test.to_string()),
        ("crates/stranger/Cargo.toml", package("stranger", "")),
        (
            "crates/stranger/src/lib.rs",
            "pub fn alone() {}\n".to_string(),
        ),
        (
            "change.diff",
            format!(
                "--- a/crates/gauge/src/lib.rs\n+++ b/crates/gauge/src/lib.rs\n@@ -{line} +{line} @@\n-{indent}n * 2\n+{indent}n * 3\n",
                indent = if line == METHOD_LINE {
                    "        "
                } else {
                    "    "
                }
            ),
        ),
    ];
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
        mode: mode.clone(),
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let classes: Vec<String> = json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .collect();
    if classes.is_empty() {
        return Err(format!("no findings in {text}"));
    }
    Ok(classes)
}

fn test_with(import: &str, assertion: &str) -> String {
    format!("{import}\n#[test]\nfn t() {{\n    {assertion}\n}}\n")
}

#[test]
fn a_dependent_test_counts_beside_an_unrelated_member() -> Result<(), String> {
    for (name, line, import, assertion) in [
        (
            "imported",
            FUNCTION_LINE,
            "use gauge::twice;\n",
            "assert_eq!(twice(2), 4);",
        ),
        (
            "by its path",
            FUNCTION_LINE,
            "",
            "assert_eq!(gauge::twice(2), 4);",
        ),
        (
            "a method",
            METHOD_LINE,
            "use gauge::Cap;\n",
            "assert_eq!(Cap::new().scale(2), 4);",
        ),
    ] {
        let test = test_with(import, assertion);
        for mode in [Mode::Draft, Mode::Ready] {
            assert_eq!(
                classes(line, &test, "pub fn halve() {}\n", &mode)?,
                ["exposed"],
                "{name}, {mode:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_function_of_the_name_in_another_dependency_gives_no_credit() -> Result<(), String> {
    for (import, assertion) in [
        ("use supplier::other::twice;\n", "assert_eq!(twice(2), 4);"),
        ("", "assert_eq!(supplier::other::twice(2), 4);"),
    ] {
        let test = test_with(import, assertion);
        for mode in [Mode::Draft, Mode::Ready] {
            let found = classes(FUNCTION_LINE, &test, RIVAL, &mode)?;
            assert!(
                found.iter().all(|class| class != "exposed"),
                "{import}{assertion}, {mode:?}: {found:?}"
            );
        }
    }
    Ok(())
}
