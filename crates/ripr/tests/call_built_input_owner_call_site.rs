//! The call-built boundary input reading locates the owner call by parsed
//! identifier boundary and argument position, not a substring (#18005). Each
//! case changes `amount >= 999` to `amount > 999` in `Scorer::score` and reads
//! the finding through `check_workspace` (the production path): a related test
//! that feeds `amount` the result of a call leaves the boundary unresolved,
//! while a different call that merely contains the owner name, or a different
//! argument slot, must not.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-call-built-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(path.join("tests")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const LIB: &str = "pub struct Scorer;\n\nimpl Scorer {\n    pub fn score(&self, amount: u64) -> u64 {\n        if amount > 999 { 25 } else { 0 }\n    }\n\n    pub fn rescore(&self, amount: u64) -> u64 {\n        amount\n    }\n}\n";
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,1 +5,1 @@\n-        if amount >= 999 { 25 } else { 0 }\n+        if amount > 999 { 25 } else { 0 }\n";
const BOUNDARY_REASON: &str = "passes `amount` the result of a call";

/// Findings for the changed predicate, with the test body as `body`.
fn predicate_finding(body: &str) -> Result<Value, String> {
    predicate_finding_with(LIB, body)
}

fn predicate_finding_with(lib: &str, body: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let write = |path: &str, text: &str| {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())
    };
    write("Cargo.toml", MANIFEST)?;
    write("src/lib.rs", lib)?;
    write(
        "tests/api.rs",
        &format!(
            "use demo::Scorer;\n\nfn big() -> u64 {{ std::env::args().count() as u64 }}\n\n#[test]\nfn score_case() {{\n    let scorer = Scorer;\n    let x = 7u64;\n{body}\n}}\n"
        ),
    )?;
    write("change.diff", DIFF)?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .and_then(|findings| {
            findings
                .iter()
                .find(|finding| finding["probe"]["family"] == "predicate")
        })
        .cloned()
        .ok_or_else(|| format!("no predicate finding: {json}"))
}

fn names_call_built_input(finding: &Value) -> bool {
    finding.to_string().contains(BOUNDARY_REASON)
}

fn assert_call_built(body: &str, built: bool) -> Result<(), String> {
    assert_call_built_classification(body, built, None)
}

fn assert_call_built_classification(
    body: &str,
    built: bool,
    when_not_built: Option<&str>,
) -> Result<(), String> {
    let finding = predicate_finding(body)?;
    assert_eq!(names_call_built_input(&finding), built, "{body}: {finding}");
    let expected = if built {
        "infection_unknown"
    } else {
        when_not_built.unwrap_or("reachable_unrevealed")
    };
    assert_eq!(finding["classification"], expected, "{body}");
    Ok(())
}

#[test]
fn method_call_with_call_built_argument_keeps_its_reason() -> Result<(), String> {
    assert_call_built("    assert_eq!(scorer.score(big()), 25);", true)
}

#[test]
fn ufcs_call_reads_the_argument_after_the_receiver() -> Result<(), String> {
    // `big()` is argument 1 of `Scorer::score(&scorer, ..)`, the `amount`
    // slot; the receiver is argument 0.
    assert_call_built("    assert_eq!(Scorer::score(&scorer, big()), 25);", true)?;
    // Control: the call built sits in the receiver slot, `amount` is `x`.
    assert_call_built(
        "    assert_eq!(Scorer::score(&Scorer::default_for(big()), x), 25);",
        false,
    )?;
    // Control: a plain variable argument is not call-built.
    assert_call_built_classification(
        "    assert_eq!(Scorer::score(&scorer, x), 25);",
        false,
        Some("weakly_exposed"),
    )
}

#[test]
fn rescore_call_is_not_the_owner_call() -> Result<(), String> {
    // `rescore(big())` contains `score(`; the owner call is `score(x)`.
    assert_call_built_classification(
        "    assert_eq!(scorer.rescore(big()) + scorer.score(x), 25);",
        false,
        Some("weakly_exposed"),
    )?;
    // Control: the real owner call after `rescore` is still read.
    assert_call_built(
        "    assert_eq!(scorer.rescore(x) + scorer.score(big()), 25);",
        true,
    )
}

#[test]
fn unparsable_owner_call_stays_unresolved_not_call_built() -> Result<(), String> {
    // A bare same-named call is not the method, and an unclosed call cannot
    // be parsed: neither names a call-built input.
    assert_call_built("    assert_eq!(score(big()), 25);", false)?;
    assert_call_built("    assert_eq!(scorer.score(big(, 25);", false)
}

#[test]
fn lifetime_self_receiver_and_turbofish_controls() -> Result<(), String> {
    // `&'a self` still takes the receiver as UFCS argument 0, so a call-built
    // receiver alone is not the compared input.
    let lifetime = LIB.replace("pub fn score(&self,", "pub fn score<'a>(&'a self,");
    let finding = predicate_finding_with(
        &lifetime,
        "    assert_eq!(Scorer::score(&Scorer::default_for(big()), x), 25);",
    )?;
    assert!(!names_call_built_input(&finding), "{finding}");
    let finding = predicate_finding_with(
        &lifetime,
        "    assert_eq!(Scorer::score(&scorer, big()), 25);",
    )?;
    assert!(names_call_built_input(&finding), "{finding}");
    // A turbofish spelling is not located: unresolved, not call-built.
    assert_call_built_classification(
        "    assert_eq!(scorer.score::<>(big()), 25);",
        false,
        Some("weakly_exposed"),
    )
}
