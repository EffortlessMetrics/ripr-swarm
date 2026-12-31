//! A test that imports the type by name from a workspace member's library
//! builds that member's type (#23399).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const CAP: &str = "pub struct Cap {\n    limit: u32,\n}\n\nimpl Cap {\n    pub fn new(limit: u32) -> Self {\n        Self { limit }\n    }\n\n    pub fn over(&self, n: u32) -> bool {\n        n >= self.limit\n    }\n}\n";
const LINE: usize = 11;
/// The same names in a crate that the workspace leaves out.
const TWIN: &str = "pub struct Cap;\nimpl Cap {\n    pub fn new(_limit: u32) -> Self {\n        Cap\n    }\n    pub fn over(&self, n: u32) -> bool {\n        n == 6\n    }\n}\n";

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
        "{import}\n\n#[test]\nfn over_the_limit() {{\n    let cap = Cap::new(5);\n    assert!(!cap.over(5));\n    assert!(cap.over(6));\n}}\n"
    )
}

/// The readings of the edit `n > self.limit` in `crates/gauge/src/lib.rs`.
fn readings(gauge: &str, files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-member-type-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let diff = format!(
        "--- a/crates/gauge/src/lib.rs\n+++ b/crates/gauge/src/lib.rs\n@@ -{LINE} +{LINE} @@\n-        n > self.limit\n+        n >= self.limit\n"
    );
    let shared = [
        (
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\nexclude = [\"twin\"]\n",
        ),
        ("crates/gauge/Cargo.toml", gauge),
        ("crates/gauge/src/lib.rs", CAP),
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

#[test]
fn a_member_type_imported_by_name_is_credited() -> Result<(), String> {
    let gauge = package("gauge", "");
    let renamed = package("gauge", "[lib]\nname = \"dial\"\n");
    let user = package(
        "user",
        "[dev-dependencies]\nmeter = { path = \"../gauge\", package = \"gauge\" }\n",
    );
    let mut lost = Vec::new();
    for (case, manifest, test_file, import, other) in [
        (
            "own library",
            &gauge,
            "crates/gauge/tests/cap.rs",
            "use gauge::Cap;",
            None,
        ),
        (
            "library with a name of its own",
            &renamed,
            "crates/gauge/tests/cap.rs",
            "use dial::Cap;",
            None,
        ),
        (
            "renamed dependency of another member",
            &gauge,
            "crates/user/tests/cap.rs",
            "use meter::Cap;",
            Some(user.as_str()),
        ),
    ] {
        let test = test_with(import);
        let mut files = vec![(test_file, test.as_str())];
        if let Some(other) = other {
            files.push(("crates/user/Cargo.toml", other));
            files.push(("crates/user/src/lib.rs", ""));
        }
        let readings = readings(manifest, &files)?;
        if !is_exposed(&readings) {
            lost.push((case, readings));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
    Ok(())
}

#[test]
fn another_crates_type_or_a_test_off_the_boundary_is_not_credited() -> Result<(), String> {
    let gauge = package(
        "gauge",
        "[dev-dependencies]\ntwin = { path = \"../../twin\" }\n",
    );
    let user = package(
        "user",
        "[dev-dependencies]\ngauge = { path = \"../../twin\", package = \"twin\" }\n",
    );
    let twin = package("twin", "");
    let named = test_with("use twin::Cap;");
    let through_the_name = test_with("use gauge::Cap;");
    let off = test_with("use gauge::Cap;").replace("over(5)", "over(4)");
    let mut credited = Vec::new();
    for (case, files) in [
        (
            "another crate's type",
            vec![("crates/gauge/tests/cap.rs", named.as_str())],
        ),
        (
            "another crate under the member's name",
            vec![
                ("crates/user/Cargo.toml", user.as_str()),
                ("crates/user/src/lib.rs", ""),
                ("crates/user/tests/cap.rs", through_the_name.as_str()),
            ],
        ),
        (
            "inputs beside the boundary",
            vec![("crates/gauge/tests/cap.rs", off.as_str())],
        ),
    ] {
        let mut files = files;
        files.push(("twin/Cargo.toml", twin.as_str()));
        files.push(("twin/src/lib.rs", TWIN));
        let readings = readings(&gauge, &files)?;
        if is_exposed(&readings) {
            credited.push((case, readings));
        }
    }
    assert!(credited.is_empty(), "{credited:#?}");
    Ok(())
}
