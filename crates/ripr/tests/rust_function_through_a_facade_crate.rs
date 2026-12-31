//! A test that calls a function through a workspace crate in front of the one
//! that declares it (`pub use gauge::*;` in `front`) calls it (#23667).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const CHECK: &str = "pub fn check(n: u32) -> Result<u32, String> {\n    if n >= 7 {\n        return Err(String::from(\"too big\"));\n    }\n    Ok(n)\n}\n";
const LINE: usize = 2;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn package(name: &str, rest: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{rest}")
}

fn test_with(import: &str) -> String {
    format!(
        "{import}\n\n#[test]\nfn check_reads_the_bound() {{\n    assert_eq!(check(7), Ok(7));\n    assert_eq!(check(8), Err(String::from(\"too big\")));\n}}\n"
    )
}

/// The readings of the edit `if n > 7 {` in `crates/gauge/src/lib.rs`.
fn readings(files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-handed-on-function-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let diff = format!(
        "--- a/crates/gauge/src/lib.rs\n+++ b/crates/gauge/src/lib.rs\n@@ -{LINE} +{LINE} @@\n-    if n > 7 {{\n+    if n >= 7 {{\n"
    );
    let gauge = package("gauge", "");
    let shared = [
        (
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n",
        ),
        ("crates/gauge/Cargo.toml", gauge.as_str()),
        ("crates/gauge/src/lib.rs", CHECK),
        ("change.diff", diff.as_str()),
    ];
    for (name, text) in shared.iter().chain(files) {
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
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    Ok(json["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings in {text}"))?
        .iter()
        .filter_map(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .collect())
}

fn is_exposed(readings: &[String]) -> bool {
    readings.iter().any(|reading| reading == "exposed")
}

/// Whether the edit reads `exposed` with `root` as the crate root of `front`
/// and a test there that imports `check` by `import`.
fn credited(root: &str, import: &str) -> Result<bool, String> {
    let front = package(
        "front",
        "[features]\ndefault = [\"cap\"]\ncap = [\"dep:meter\"]\n[dependencies]\ngauge = { path = \"../gauge\" }\nmeter = { path = \"../gauge\", package = \"gauge\", optional = true }\nmiddle = { path = \"../middle\" }\nfast = \"1\"\n",
    );
    let middle = package(
        "middle",
        "[dependencies]\ngauge = { path = \"../gauge\" }\n",
    );
    let test = test_with(import);
    let readings = readings(&[
        ("crates/front/Cargo.toml", front.as_str()),
        ("crates/front/src/lib.rs", root),
        ("crates/front/tests/cap.rs", test.as_str()),
        ("crates/middle/Cargo.toml", middle.as_str()),
        ("crates/middle/src/lib.rs", "pub use gauge::*;\n"),
    ])?;
    Ok(is_exposed(&readings))
}

#[test]
fn a_function_a_second_workspace_crate_hands_on_is_credited() -> Result<(), String> {
    let mut lost = Vec::new();
    for (root, import) in [
        ("pub use gauge::check;\n", "use front::check;"),
        ("pub use gauge::*;\n", "use front::check;"),
        ("pub use gauge as cap;\n", "use front::cap::check;"),
        (
            "pub mod cap {\n    pub use gauge::*;\n}\n",
            "use front::cap::check;",
        ),
        (
            "#[cfg(feature = \"cap\")]\npub use gauge as cap;\n",
            "use front::cap::check;",
        ),
        ("pub use middle::*;\n", "use front::check;"),
        ("pub use gauge::*;\npub use fast;\n", "use front::check;"),
        (
            "use fast::*;\npub use gauge::check;\npub fn five() -> bool { check(1).is_ok() }\n",
            "use front::check;",
        ),
    ] {
        if !credited(root, import)? {
            lost.push((root, import));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
    Ok(())
}

#[test]
fn a_crate_that_may_hand_on_another_function_gives_no_credit() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (root, import) in [
        (
            "pub use gauge::*;\npub use fast::check;\n",
            "use front::check;",
        ),
        ("pub use gauge::*;\npub use fast::*;\n", "use front::check;"),
        (
            "pub use gauge;\npub use fast as cap;\n",
            "use front::cap::check;",
        ),
        (
            "pub use gauge;\npub use fast::cap;\n",
            "use front::cap::check;",
        ),
        (
            "pub use gauge;\npub mod cap {\n    pub use fast::*;\n}\n",
            "use front::cap::check;",
        ),
        (
            "pub use gauge;\npub extern crate fast as cap;\n",
            "use front::cap::check;",
        ),
        (
            "pub use gauge::*;\npub use fast::lid as check;\n",
            "use front::check;",
        ),
        (
            "pub use gauge::*;\npub fn check(n: u32) -> u32 { n }\n",
            "use front::check;",
        ),
        (
            "pub use gauge::*;\npub const check: fn(u32) -> u32 = fast::lid;\n",
            "use front::check;",
        ),
        (
            "pub use gauge::*;\nfast::make!(check);\n",
            "use front::check;",
        ),
        ("pub fn nothing_handed_on() {}\n", "use front::check;"),
        ("pub use gauge::*;\n", "use fast::check;"),
    ] {
        if credited(root, import)? {
            wrong.push((root, import));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}
