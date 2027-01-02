//! A method that shares its name with another type's method is still the one a
//! test calls on a value it builds (#23400).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const CAP: &str = "pub struct Cap {\n    limit: u32,\n}\n\nimpl Cap {\n    pub fn new(limit: u32) -> Self {\n        Self { limit }\n    }\n\n    pub fn over(&self, n: u32) -> bool {\n        n >= self.limit\n    }\n}\n";
const LINE: usize = 11;
const LID: &str = "pub struct Lid {\n    height: u32,\n}\n\nimpl Lid {\n    pub fn new(height: u32) -> Self {\n        Self { height }\n    }\n\n    pub fn over(&self, n: u32) -> bool {\n        n + 1 > self.height\n    }\n}\n";
/// `Cap::new(5).over(5)` runs this method: it takes the value itself.
const TRAIT: &str = "pub trait Over {\n    fn over(self, n: u32) -> bool;\n}\nimpl Over for Cap {\n    fn over(self, n: u32) -> bool {\n        n == 6\n    }\n}\n";
const TEST: &str = "#[test]\nfn over_the_limit() {\n    assert!(!Cap::new(5).over(5));\n    assert!(Cap::new(5).over(6));\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The readings of the edit `n > self.limit` in `src/lib.rs` of package
/// `gauge`, whose text is `CAP` and then `rest`. `other` is the library of a
/// member that the change does not touch.
fn readings(rest: &str, test: &str, other: &str) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-two-types-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    for (name, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"gauge\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\nmembers = [\"other\"]\n[dev-dependencies]\nother = { path = \"other\" }\n".to_string(),
        ),
        ("src/lib.rs", format!("{CAP}{rest}")),
        ("tests/cap.rs", test.to_string()),
        (
            "other/Cargo.toml",
            "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_string(),
        ),
        ("other/src/lib.rs", other.to_string()),
        (
            "change.diff",
            format!(
                "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{LINE} +{LINE} @@\n-        n > self.limit\n+        n >= self.limit\n"
            ),
        ),
    ] {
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

#[test]
fn a_method_of_another_type_leaves_the_credit() -> Result<(), String> {
    let named = format!("use gauge::Cap;\n\n{TEST}");
    let unit = format!("{LID}#[cfg(test)]\nmod tests {{\nuse super::*;\n{TEST}}}\n");
    let mut lost = Vec::new();
    for (case, rest, test, other) in [
        ("no other type", "", named.as_str(), ""),
        ("in the same file", LID, &named, ""),
        ("in a unit test", &unit, "", ""),
        ("in a member the change leaves alone", "", &named, LID),
    ] {
        let readings = readings(rest, test, other)?;
        if !is_exposed(&readings) {
            lost.push((case, readings));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
    Ok(())
}

#[test]
fn another_method_that_may_run_gives_no_credit() -> Result<(), String> {
    let named = format!("use gauge::Cap;\n\n{TEST}");
    let of_the_trait = format!("use gauge::{{Cap, Over}};\n\n{TEST}");
    let elsewhere = format!("use gauge::Cap;\nuse other::Over;\n\n{TEST}");
    let of_the_lid = format!("use gauge::Lid;\n\n{}", TEST.replace("Cap::", "Lid::"));
    let off = named.replace("over(5)", "over(4)");
    let glob_inside = named.replacen("() {\n", "() {\n    use other::*;\n", 1);
    let another_cap = "pub struct Cap;\nimpl Cap {\n    pub fn new(_limit: u32) -> Self {\n        Cap\n    }\n    pub fn over(&self, n: u32) -> bool {\n        n == 6\n    }\n}\n";
    let blanket = "pub trait Over: Sized {\n    fn over(self, n: u32) -> bool {\n        n == 6\n    }\n}\nimpl<T> Over for T {}\n";
    let mut credited = Vec::new();
    for (case, rest, test, other) in [
        ("a trait of the crate", TRAIT, of_the_trait.as_str(), ""),
        (
            "a trait of a member the change leaves alone",
            "",
            &elsewhere,
            blanket,
        ),
        (
            "another type of the name from a glob in the test",
            "",
            &glob_inside,
            another_cap,
        ),
        ("the other type's method", LID, &of_the_lid, ""),
        ("inputs beside the boundary", LID, &off, ""),
    ] {
        let readings = readings(rest, test, other)?;
        if is_exposed(&readings) {
            credited.push((case, readings));
        }
    }
    assert!(credited.is_empty(), "{credited:#?}");
    Ok(())
}
