//! A test may build its object by a one-line helper of its own module, and name
//! the limit by a constant beside it (#23677, RIPR-SPEC-0158).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const CAP: &str = "pub struct Cap {\n    limit: u32,\n}\n\nimpl Cap {\n    pub fn new(limit: u32) -> Self {\n        Cap { limit }\n    }\n\n    pub fn over(&self, n: u32) -> bool {\n        n >= self.limit\n    }\n}\n";
const LINE: usize = 11;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the edit `n > self.limit` to `n >= self.limit` reads `exposed`.
fn exposed(lib: &str, test_file: Option<&str>) -> Result<bool, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-helper-built-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let write = |name: &str, text: &str| -> Result<(), String> {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"gauge\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write("src/lib.rs", lib)?;
    if let Some(text) = test_file {
        write("tests/cap.rs", text)?;
    }
    write(
        "change.diff",
        &format!(
            "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{LINE} +{LINE} @@\n-        n > self.limit\n+        n >= self.limit\n"
        ),
    )?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let findings = json["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings in {text}"))?;
    if findings.is_empty() {
        return Err(format!("no findings in {text}"));
    }
    Ok(findings
        .iter()
        .any(|finding| finding["classification"] == "exposed"))
}

/// The items beside the test, and the statements of the test.
type Case = (&'static str, &'static str, &'static str);

/// Whether the edit is noticed by the case's test in `tests/cap.rs`, and by the
/// same test in a module of the crate.
fn in_both_places((name, items, body): &Case) -> Result<[(String, bool); 2], String> {
    let test = format!("{items}\n#[test]\nfn reads_the_limit() {{\n    {body}\n}}\n");
    let file = exposed(CAP, Some(&format!("use gauge::Cap;\n\n{test}")))?;
    let unit = exposed(
        &format!("{CAP}\n#[cfg(test)]\nmod tests {{\nuse super::*;\n\n{test}}}\n"),
        None,
    )?;
    Ok([
        (format!("{name}, test file"), file),
        (format!("{name}, unit module"), unit),
    ])
}

fn wrong_ones(cases: &[Case], expected: bool) -> Result<Vec<String>, String> {
    let mut wrong = Vec::new();
    for case in cases {
        for (name, reading) in in_both_places(case)? {
            if reading != expected {
                wrong.push(name);
            }
        }
    }
    Ok(wrong)
}

const AT_LIMIT: &str = "assert_eq!(cap_of(5).over(5), false);";

#[test]
fn a_test_that_builds_its_object_by_a_helper_notices_the_limit() -> Result<(), String> {
    let wrong = wrong_ones(
        &[
            (
                "no parameter",
                "fn cap() -> Cap {\n    Cap::new(5)\n}\n",
                "assert_eq!(cap().over(5), false);",
            ),
            (
                "a parameter",
                "fn cap_of(limit: u32) -> Cap {\n    Cap::new(limit)\n}\n",
                AT_LIMIT,
            ),
            (
                "bound by let",
                "fn cap_of(limit: u32) -> Cap {\n    Cap::new(limit)\n}\n",
                "let made = cap_of(5);\n    assert_eq!(made.over(5), false);",
            ),
            (
                "a constant for both",
                "const LIMIT: u32 = 5;\n",
                "let cap = Cap::new(LIMIT);\n    assert_eq!(cap.over(LIMIT), false);",
            ),
            (
                "a constant beside a literal",
                "const LIMIT: u32 = 5;\n",
                "assert_eq!(Cap::new(5).over(LIMIT), false);",
            ),
            (
                "a constant through the helper",
                "const LIMIT: u32 = 5;\nfn cap_of(limit: u32) -> Cap {\n    Cap::new(limit)\n}\n",
                "assert_eq!(cap_of(LIMIT).over(LIMIT), false);",
            ),
        ],
        true,
    )?;
    assert_eq!(wrong, Vec::<String>::new());
    Ok(())
}

#[test]
fn a_helper_that_may_build_another_object_gives_no_credit() -> Result<(), String> {
    let wrong = wrong_ones(
        &[
            (
                "another value",
                "fn cap() -> Cap {\n    Cap::new(6)\n}\n",
                "assert_eq!(cap().over(5), false);",
            ),
            (
                "a changed parameter",
                "fn cap_of(limit: u32) -> Cap {\n    Cap::new(limit + 1)\n}\n",
                AT_LIMIT,
            ),
            (
                "a statement before the build",
                "fn cap_of(limit: u32) -> Cap {\n    let limit = limit + 1;\n    Cap::new(limit)\n}\n",
                AT_LIMIT,
            ),
            (
                "a branch",
                "fn cap_of(limit: u32) -> Cap {\n    if limit > 4 { Cap::new(9) } else { Cap::new(limit) }\n}\n",
                AT_LIMIT,
            ),
            (
                "two helpers of the name",
                "fn cap_of(limit: u32) -> Cap {\n    Cap::new(limit)\n}\nmod other {\n    #[allow(dead_code)]\n    pub fn cap_of() {}\n}\n",
                AT_LIMIT,
            ),
            (
                "a helper under a condition",
                "#[cfg(unix)]\nfn cap_of(limit: u32) -> Cap {\n    Cap::new(limit)\n}\n",
                AT_LIMIT,
            ),
            (
                "a closure of the name",
                "fn cap_of(limit: u32) -> Cap {\n    Cap::new(limit)\n}\n",
                "let cap_of = |limit: u32| Cap::new(limit + 1);\n    assert_eq!(cap_of(5).over(5), false);",
            ),
            (
                "a helper inside the test",
                "fn cap_of(limit: u32) -> Cap {\n    Cap::new(limit)\n}\n",
                "fn cap_of(limit: u32) -> Cap {\n        Cap::new(limit + 1)\n    }\n    assert_eq!(cap_of(5).over(5), false);",
            ),
            (
                "another constant",
                "const LIMIT: u32 = 6;\n",
                "assert_eq!(Cap::new(5).over(LIMIT), true);",
            ),
            (
                "a computed constant",
                "const LIMIT: u32 = 5 + 1;\n",
                "assert_eq!(Cap::new(5).over(LIMIT), true);",
            ),
            (
                "a constant bound again",
                "const LIMIT: u32 = 5;\n",
                "const LIMIT: u32 = 6;\n    assert_eq!(Cap::new(5).over(LIMIT), true);",
            ),
        ],
        false,
    )?;
    assert_eq!(wrong, Vec::<String>::new());
    Ok(())
}
