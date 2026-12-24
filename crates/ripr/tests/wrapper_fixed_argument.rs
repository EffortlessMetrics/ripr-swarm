//! Public-API controls for the equal-value reading (#8659, #15034) when the
//! tests reach the changed owner only through wrappers (#20135).
//!
//! The owner is `fn weight(count: u32) -> u32 { 3 * count }`, changed from
//! `2 * count`. A wrapper that hands it `0` gives both versions one answer, so
//! no assertion on the wrapper can notice the change and the finding must not
//! read `exposed`. A wrapper that hands it `7` keeps `exposed`. Every case
//! writes a small crate and reads the finding through `check_workspace`.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-wrapper-fixed-argument-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn return_value_finding(
    integer: &str,
    owner: [&str; 2],
    wrappers: &str,
    assertions: &str,
) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let [before, after] = owner;
    let lib = format!(
        "pub fn weight(count: {integer}) -> {integer} {{\n    {after}\n}}\n\n{wrappers}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        {assertions}\n    }}\n}}\n"
    );
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    {before}\n+    {after}\n"
    );
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "return_value")
        .cloned()
        .ok_or_else(|| format!("no return_value finding: {json}"))
}

const TRIPLED: [&str; 2] = ["2 * count", "3 * count"];

/// The finding's class, and its infection summary.
fn reading(owner: [&str; 2], wrappers: &str, assertions: &str) -> Result<(String, String), String> {
    reading_of("u32", owner, wrappers, assertions)
}

/// [`reading`] for an owner that takes and returns `integer`.
fn reading_of(
    integer: &str,
    owner: [&str; 2],
    wrappers: &str,
    assertions: &str,
) -> Result<(String, String), String> {
    let finding = return_value_finding(integer, owner, wrappers, assertions)?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    Ok((
        text(&finding["classification"]),
        text(&finding["ripr"]["infect"]["summary"]),
    ))
}

#[test]
fn a_wrapper_that_hands_the_owner_an_agreeing_input_is_not_exposed() -> Result<(), String> {
    for (wrappers, assertions) in [
        (
            "pub fn heavy(count: u32) -> u32 { weight(0) }",
            "assert_eq!(heavy(5), 0);",
        ),
        (
            "pub fn heavy() -> u32 { weight(0) }",
            "assert_eq!(heavy(), 0);",
        ),
        (
            "pub fn heavy(label: &str) -> u32 { weight(0) }",
            "assert_eq!(heavy(\"x\"), 0);",
        ),
        (
            "pub fn heavy(count: u32) -> u32 { weight(count - count) }",
            "assert_eq!(heavy(5), 0);",
        ),
        (
            "pub fn heavy(count: u32) -> u32 { weight(count * 0) }",
            "assert_eq!(heavy(5), 0);",
        ),
        (
            "pub fn heavy(a: u32, b: u32) -> u32 { weight(b) }",
            "assert_eq!(heavy(9, 0), 0);",
        ),
        // Two and three wrappers deep.
        (
            "pub fn heavy(count: u32) -> u32 { mid(count) }\npub fn mid(n: u32) -> u32 { weight(n) }",
            "assert_eq!(heavy(0), 0);",
        ),
        (
            "pub fn heavy(count: u32) -> u32 { mid(0) }\npub fn mid(n: u32) -> u32 { weight(n) }",
            "assert_eq!(heavy(5), 0);",
        ),
        (
            "pub fn heavy(count: u32) -> u32 { mid(count) }\npub fn mid(n: u32) -> u32 { weight(0) }",
            "assert_eq!(heavy(5), 0);",
        ),
        (
            "pub fn heavy(count: u32) -> u32 { top(count) }\npub fn top(n: u32) -> u32 { mid(n) }\npub fn mid(n: u32) -> u32 { weight(n - n) }",
            "assert_eq!(heavy(5), 0);",
        ),
    ] {
        let (class, summary) = reading(TRIPLED, wrappers, assertions)?;
        assert_eq!(class, "weakly_exposed", "{wrappers}: {summary}");
        assert!(
            summary.ends_with("no test input reaches a difference"),
            "{wrappers}: {summary}"
        );
    }
    Ok(())
}

#[test]
fn the_summary_names_the_call_with_fixed_arguments() -> Result<(), String> {
    let (_, summary) = reading(
        TRIPLED,
        "pub fn heavy(count: u32) -> u32 { mid(0) }\npub fn mid(n: u32) -> u32 { weight(n) }",
        "assert_eq!(heavy(5), 0);",
    )?;
    assert!(
        summary.contains("through `heavy`, which always calls `mid(0)`"),
        "{summary}"
    );
    Ok(())
}

#[test]
fn a_wrapper_that_hands_the_owner_a_separating_input_stays_exposed() -> Result<(), String> {
    for (wrappers, assertions) in [
        (
            "pub fn heavy(count: u32) -> u32 { weight(7) }",
            "assert_eq!(heavy(5), 21);",
        ),
        (
            "pub fn heavy() -> u32 { weight(7) }",
            "assert_eq!(heavy(), 21);",
        ),
        (
            "pub fn heavy(label: &str) -> u32 { weight(7) }",
            "assert_eq!(heavy(\"x\"), 21);",
        ),
        (
            "pub fn heavy(count: u32) -> u32 { weight(count - 4) }",
            "assert_eq!(heavy(5), 3);",
        ),
        (
            "pub fn heavy(a: u32, b: u32) -> u32 { weight(b) }",
            "assert_eq!(heavy(0, 5), 15);",
        ),
        (
            "pub fn heavy(count: u32) -> u32 { mid(count) }\npub fn mid(n: u32) -> u32 { weight(n) }",
            "assert_eq!(heavy(5), 15);",
        ),
        (
            "pub fn heavy(count: u32) -> u32 { mid(7) }\npub fn mid(n: u32) -> u32 { weight(n) }",
            "assert_eq!(heavy(5), 21);",
        ),
        // Another call in the same test reaches a separating input.
        (
            "pub fn heavy(count: u32) -> u32 { weight(0) }",
            "assert_eq!(heavy(5), 0);\n        assert_eq!(weight(5), 15);",
        ),
        (
            "pub fn heavy(count: u32) -> u32 { mid(0) }\npub fn mid(n: u32) -> u32 { weight(n) }",
            "assert_eq!(heavy(5), 0);\n        assert_eq!(mid(5), 15);",
        ),
        (
            "pub fn heavy(count: u32) -> u32 { mid(count) }\npub fn mid(n: u32) -> u32 { weight(n) }",
            "assert_eq!(heavy(0), 0);\n        assert_eq!(mid(5), 15);",
        ),
    ] {
        let (class, summary) = reading(TRIPLED, wrappers, assertions)?;
        assert_eq!(class, "exposed", "{wrappers} / {assertions}: {summary}");
    }
    Ok(())
}

/// No input separates an equivalent rewrite, so there is no missing input to
/// report behind a wrapper either (#8659).
/// The wrapper readings also fold an owner that calls a local helper (#18353)
/// or spells a byte literal (#19705): the owner here gives both versions 0 at
/// 100, or at `b'0'`, and different values elsewhere.
#[test]
fn a_wrapper_is_read_through_the_owners_helper_and_byte_literals() -> Result<(), String> {
    let helper = ["inv(count) * 10", "inv(count) * 11"];
    let byte = ["(count - b'0') * 2", "(count - b'0') * 3"];
    let inv = "fn inv(x: u32) -> u32 { 100 - x }\n";
    for (integer, owner, wrappers, agreeing, separating) in [
        (
            "u32",
            helper,
            format!("{inv}pub fn heavy(count: u32) -> u32 {{ weight(INPUT) }}"),
            ("100", "heavy(5), 0"),
            ("10", "heavy(5), 990"),
        ),
        (
            "u32",
            helper,
            format!(
                "{inv}pub fn heavy(count: u32) -> u32 {{ mid(count) }}\npub fn mid(n: u32) -> u32 {{ weight(n) }}"
            ),
            ("", "heavy(100), 0"),
            ("", "heavy(10), 990"),
        ),
        (
            "u32",
            helper,
            format!("{inv}pub fn heavy(count: u32) -> u32 {{ weight(count - count + INPUT) }}"),
            ("100", "heavy(5), 0"),
            ("10", "heavy(5), 990"),
        ),
        (
            "u8",
            byte,
            "pub fn heavy(count: u8) -> u8 { weight(INPUT) }".to_string(),
            ("48", "heavy(5), 0"),
            ("49", "heavy(5), 3"),
        ),
        (
            "u8",
            byte,
            "pub fn heavy(count: u8) -> u8 { weight(count) }".to_string(),
            ("", "heavy(b'0'), 0"),
            ("", "heavy(b'1'), 3"),
        ),
    ] {
        for ((input, call), expected) in [(agreeing, "weakly_exposed"), (separating, "exposed")] {
            let (class, summary) = reading_of(
                integer,
                owner,
                &wrappers.replace("INPUT", input),
                &format!("assert_eq!({call});"),
            )?;
            assert_eq!(class, expected, "{wrappers} at {call}: {summary}");
        }
    }
    Ok(())
}

#[test]
fn an_equivalent_rewrite_behind_a_fixed_argument_keeps_its_reading() -> Result<(), String> {
    let (class, summary) = reading(
        ["count * 3", "3 * count"],
        "pub fn heavy(count: u32) -> u32 { weight(0) }",
        "assert_eq!(heavy(5), 0);",
    )?;
    assert_eq!(class, "exposed", "{summary}");
    Ok(())
}

/// The owner's own small inputs do not separate `count / 70000` from
/// `count / 80000`, but the wrapper's scaled inputs do.
#[test]
fn a_difference_only_the_wrapper_reaches_is_still_a_missing_input() -> Result<(), String> {
    let (class, summary) = reading(
        ["count / 70000", "count / 80000"],
        "pub fn heavy(count: u32) -> u32 { weight(count * 1000) }",
        "assert_eq!(heavy(5), 0);",
    )?;
    assert_eq!(class, "weakly_exposed", "{summary}");
    Ok(())
}
