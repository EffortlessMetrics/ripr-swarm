//! A returned comparison and the value it returns are one edit, so a test that
//! settles the comparison settles the value (#23575).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const PARAMETER: &str = "pub fn over(n: u32, limit: u32) -> bool {\n    @\n}\n";
const FIELD: &str = "pub struct Cap {\n    limit: u32,\n}\n\nimpl Cap {\n    pub fn new(limit: u32) -> Self {\n        Self { limit }\n    }\n\n    pub fn over(&self, n: u32) -> bool {\n        @\n    }\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The classes of the `predicate` and the `return_value` finding for the edit
/// of the `@` line of `owner` from `before` to `after`, with `body` as the test.
fn classes(owner: &str, before: &str, after: &str, body: &str) -> Result<[String; 2], String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-returned-comparison-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let line = owner
        .lines()
        .position(|line| line.contains('@'))
        .ok_or("no changed line")?;
    let changed = owner.lines().nth(line).ok_or("no changed line")?;
    let diff = format!(
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{0} +{0} @@\n-{1}\n+{2}\n",
        line + 1,
        changed.replace('@', before),
        changed.replace('@', after)
    );
    let source = owner.replace('@', after);
    let test = format!("use gate::*;\n\n#[test]\nfn at_the_limit() {{\n{body}}}\n");
    for (name, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"gate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("src/lib.rs", source.as_str()),
        ("tests/gate.rs", test.as_str()),
        ("change.diff", diff.as_str()),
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
    let findings = json["findings"].as_array().ok_or("no findings")?;
    let class = |family: &str| -> Result<String, String> {
        findings
            .iter()
            .find(|finding| finding["probe"]["family"] == family)
            .and_then(|finding| finding["classification"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| format!("no {family} finding in {text}"))
    };
    Ok([class("predicate")?, class("return_value")?])
}

#[test]
fn a_settled_comparison_settles_the_value_it_returns() -> Result<(), String> {
    for (name, owner, before, after, body) in [
        (
            "parameter",
            PARAMETER,
            "n > limit",
            "n >= limit",
            "    assert!(over(5, 5));\n    assert!(!over(4, 5));\n",
        ),
        (
            "equality",
            PARAMETER,
            "n == limit",
            "n != limit",
            "    assert!(over(1, 5));\n    assert!(!over(5, 5));\n",
        ),
        (
            "field",
            FIELD,
            "n > self.limit",
            "n >= self.limit",
            "    let cap = Cap::new(5);\n    assert!(cap.over(5));\n    assert!(!cap.over(4));\n",
        ),
    ] {
        assert_eq!(
            classes(owner, before, after, body)?,
            ["exposed", "exposed"],
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn an_open_comparison_hands_nothing_to_its_value() -> Result<(), String> {
    for (name, before, after, body) in [
        (
            "far inputs agree on both versions",
            "n > limit",
            "n >= limit",
            "    assert!(over(9, 5));\n    assert!(!over(1, 5));\n",
        ),
        (
            "equal inputs agree on both versions",
            "n >= limit",
            "n <= limit",
            "    assert!(over(5, 5));\n",
        ),
        (
            "the result is dropped",
            "n > limit",
            "n >= limit",
            "    let _ = over(5, 5);\n    let _ = over(4, 5);\n",
        ),
        (
            "one half of a compound value",
            "n > limit && limit > 0",
            "n >= limit && limit > 0",
            "    assert!(!over(4, 5));\n    assert!(!over(5, 0));\n",
        ),
    ] {
        let [comparison, value] = classes(PARAMETER, before, after, body)?;
        assert_ne!(comparison, "exposed", "{name}");
        assert_ne!(value, "exposed", "{name}");
    }
    Ok(())
}
