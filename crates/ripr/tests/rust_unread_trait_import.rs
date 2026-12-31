//! A trait of a package the change leaves alone answers a method call only
//! where the test's file imports it (#23425).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const CAP: &str = "pub struct Cap {\n    limit: u32,\n}\n\nimpl Cap {\n    pub fn new(limit: u32) -> Self {\n        Self { limit }\n    }\n\n    pub fn over(&self, n: u32) -> bool {\n        n >= self.limit\n    }\n}\n";
const LINE: usize = 11;
/// A file that cannot be read for names: it hides a standard macro.
const UNREAD: &str = "macro_rules! vec {\n    () => {};\n}\n";
/// Where it is imported, `Cap::new(5).over(5)` runs this method: it takes the
/// value itself.
const TRAIT: &str = "pub trait Over: Sized {\n    fn over(self, n: u32) -> bool {\n        n == 6\n    }\n}\nimpl<T> Over for T {}\n";
const TEST: &str = "#[test]\nfn over_the_limit() {\n    assert!(!Cap::new(5).over(5));\n    assert!(Cap::new(5).over(6));\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The readings of the edit from `>` to `>=` in `src/lib.rs` of package
/// `gauge`, whose text is `CAP` and then `rest`. `other` is the library of a
/// member that the change does not touch.
fn readings(rest: &str, test: &str, other: &str) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-unread-trait-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let changed = CAP.lines().nth(LINE - 1).ok_or("a changed line")?;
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
                "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{LINE} +{LINE} @@\n-{}\n+{changed}\n",
                changed.replace(">=", ">")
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
fn a_test_that_imports_no_such_trait_keeps_the_credit() -> Result<(), String> {
    let named = format!("use gauge::Cap;\n\n{TEST}");
    let more = format!("use std::collections::*;\nuse gauge::{{Cap, one}};\n\n{TEST}");
    let unit = format!("#[cfg(test)]\nmod tests {{\nuse super::*;\n{TEST}}}\n");
    let unread = format!("{UNREAD}{TRAIT}");
    let one = "pub fn one() -> u32 {\n    1\n}\n";
    let mut lost = Vec::new();
    for (case, rest, test, other) in [
        ("nothing unread", "", named.as_str(), ""),
        ("one name imported", "", &named, unread.as_str()),
        ("a function and the standard library", one, &more, &unread),
        ("a unit test", &unit, "", &unread),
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
fn a_test_that_may_import_such_a_trait_gives_no_credit() -> Result<(), String> {
    let with = |line: &str| format!("use gauge::Cap;\n{line}\n\n{TEST}");
    let unread = format!("{UNREAD}{TRAIT}");
    let importer = format!(
        "{unread}#[macro_export]\nmacro_rules! prelude {{\n    () => {{\n        use $crate::Over;\n    }};\n}}\n"
    );
    let inner = with("").replace(
        "over_the_limit() {",
        "over_the_limit() {\n    use other::Over;",
    );
    let mut credited = Vec::new();
    for (case, rest, test, other) in [
        ("by name", "", with("use other::Over;"), &unread),
        ("without a name", "", with("use other::Over as _;"), &unread),
        ("by glob", "", with("use other::*;"), &unread),
        ("in the test", "", inner, &unread),
        (
            "through the crate",
            "pub use other::*;\n",
            with("use gauge::*;"),
            &unread,
        ),
        ("by a macro", "", with("other::prelude!();"), &importer),
    ] {
        let readings = readings(rest, &test, other)?;
        if is_exposed(&readings) {
            credited.push((case, readings));
        }
    }
    assert!(credited.is_empty(), "{credited:#?}");
    Ok(())
}
