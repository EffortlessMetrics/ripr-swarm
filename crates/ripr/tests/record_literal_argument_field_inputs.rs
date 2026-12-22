//! A record literal passed to the owner carries only the fields the owner
//! reads (#17961, case `rust/boundary-token-in-struct-literal-argument`).
//!
//! The owner is `pub fn adult(p: &P) -> bool { p.age > 18 }`, changed to
//! `p.age >= 18`. A test that calls `adult(&P { age: 40, score: 18 })` never
//! feeds the boundary to `age`: the `18` is `score`, which the owner never
//! reads, and the test passes for either version. The finding must not read
//! `exposed` from that literal. A test that does put `18` in `age` keeps
//! `exposed`. Every case writes a small crate and reads the finding through
//! `check_workspace`.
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
            "ripr-record-literal-argument-{}-{}",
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

/// The `return_value` finding for `owner` (the body of `adult`, changed from
/// `> 18` to `>= 18` on its line) and `body`, the whole body of the one test.
fn return_value_finding(owner: &str, before: &str, body: &str) -> Result<Value, String> {
    return_value_finding_in("adult(p: &P)", owner, before, body)
}

/// As [`return_value_finding`], with `signature` (the text after `pub fn `)
/// in place of `adult(p: &P)`.
fn return_value_finding_in(
    signature: &str,
    owner: &str,
    before: &str,
    body: &str,
) -> Result<Value, String> {
    let lib = format!(
        "pub struct P {{\n    pub age: u32,\n    pub score: u32,\n}}\n\nfn age_of(p: &P) -> u32 {{\n    p.age\n}}\n\npub fn {signature} -> bool {{\n    {owner}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n\npub struct W<'a> {{\n    pub p: &'a P,\n}}\n"
    );
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -11,1 +11,1 @@\n-    {before}\n+    {owner}\n"
    );
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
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

fn classification(finding: &Value) -> &str {
    finding["classification"].as_str().unwrap_or("")
}

const OWNER: &str = "p.age >= 18";
const BEFORE: &str = "p.age > 18";

#[test]
fn a_boundary_literal_on_another_field_is_no_boundary_input() -> Result<(), String> {
    let cases = [
        // The issue's row: `18` is `score`, `age` is 40.
        "assert_eq!(adult(&P { age: 40, score: 18 }), true);",
        // Field order does not matter.
        "assert_eq!(adult(&P { score: 18, age: 40 }), true);",
        // The bare `assert!` spelling.
        "assert!(adult(&P { age: 40, score: 18 }));",
    ];
    for body in cases {
        let finding = return_value_finding(OWNER, BEFORE, body)?;
        let class = classification(&finding);
        if class == "exposed" {
            return Err(format!(
                "a boundary literal on an unread field read exposed: {body}"
            ));
        }
        if class != "weakly_exposed" {
            return Err(format!(
                "expected weakly_exposed for {body}, found {class}: {finding}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_boundary_literal_on_the_read_field_stays_exposed() -> Result<(), String> {
    let cases = [
        "assert_eq!(adult(&P { age: 18, score: 7 }), false);",
        "assert_eq!(adult(&P { score: 7, age: 18 }), false);",
    ];
    for body in cases {
        let finding = return_value_finding(OWNER, BEFORE, body)?;
        let class = classification(&finding);
        if class != "exposed" {
            return Err(format!(
                "expected exposed for {body}, found {class}: {finding}"
            ));
        }
    }
    Ok(())
}

#[test]
fn an_owner_that_passes_the_record_on_keeps_its_reading() -> Result<(), String> {
    // The owner reads `p` through a helper, so which fields reach the
    // comparison is not read; the argument keeps all its values, as before.
    let body = "assert_eq!(adult(&P { age: 40, score: 18 }), true);";
    let finding = return_value_finding("age_of(p) >= 18", "age_of(p) > 18", body)?;
    match classification(&finding) {
        "exposed" => Err(format!("a helper-read record read exposed: {finding}")),
        _ => Ok(()),
    }
}

#[test]
fn a_spread_base_record_keeps_the_whole_argument() -> Result<(), String> {
    // `age` comes from the `..B` base, whose `40` (and its `18` on `score`)
    // this argument text does not show field by field. The argument keeps
    // its whole reading, as before #17961: the boundary literal `18` must
    // not newly read exposed through an empty field split.
    let cases = [
        "const B: P = P { age: 40, score: 18 }; assert!(adult(&P { score: 3, ..B }));",
        "const B: P = P { age: 40, score: 7 }; assert!(adult(&P { score: 3, ..B }));",
    ];
    for body in cases {
        let finding = return_value_finding(OWNER, BEFORE, body)?;
        if classification(&finding) == "exposed" {
            return Err(format!(
                "a spread-base record read exposed: {body}: {finding}"
            ));
        }
    }
    Ok(())
}

#[test]
fn an_owner_with_no_field_read_keeps_the_whole_argument() -> Result<(), String> {
    // A destructured parameter has no `p.field` read at all, and `W { p }`
    // passes the record on whole. Neither may drop the `18` on `age`, which
    // reaches the changed comparison in both owners: the activation inputs
    // keep it, as they did before #17961.
    let body = "assert_eq!(adult(&P { age: 18, score: 7 }), false);";
    let rows = [
        ("adult(P { age, .. }: &P)", "*age >= 18", "*age > 18"),
        (
            "adult(p: &P)",
            "p.score < 100 && W { p }.p.age >= 18",
            "p.score < 100 && W { p }.p.age > 18",
        ),
    ];
    for (signature, owner, before) in rows {
        let finding = return_value_finding_in(signature, owner, before, body)?;
        let keeps_boundary = finding["activation"]["observed_values"]
            .as_array()
            .ok_or("missing observed_values")?
            .iter()
            .any(|value| {
                value["context"] == "function_argument"
                    && value["value"]
                        .as_str()
                        .is_some_and(|text| text.ends_with("= 18"))
            });
        if !keeps_boundary {
            return Err(format!(
                "{signature} {{ {owner} }} dropped the 18 on age: {finding}"
            ));
        }
    }
    // The pass-on owner keeps the boundary input. Its class stays weak on this
    // composed tree, whose return pin does not follow a conjunction over a
    // record argument (under-credit tracked in #17712; `exposed` without it).
    let finding = return_value_finding_in("adult(p: &P)", rows[1].1, rows[1].2, body)?;
    match classification(&finding) {
        "weakly_exposed" => Ok(()),
        class => Err(format!("W {{ p }} owner read {class}: {finding}")),
    }
}

/// #16114 review: an owner that writes the compared field before the
/// comparison never sees the literal's value, so `age: 18` is no boundary
/// input and the whole-return pin is no discriminator: both versions return
/// `true`. Covers assignment, a `&mut self` method on the field and a
/// parenthesized `&mut` loan. The test sits in `tests/`, where the pin is
/// read as the owner's.
#[test]
fn an_owner_that_overwrites_the_read_field_is_no_boundary_input() -> Result<(), String> {
    let writes = [
        "p.age = 30;",
        "std::ops::AddAssign::add_assign(&mut p.age, 12);",
        "p.age.add_assign(12);",
        "let r = &mut (p.age); *r = 30;",
    ];
    for write in writes {
        let class = overwritten_field_classes(write)?;
        if class.iter().any(|class| class == "exposed") {
            return Err(format!(
                "expected no exposed for `{write}`, found {class:?}"
            ));
        }
    }
    Ok(())
}

fn overwritten_field_classes(write: &str) -> Result<Vec<String>, String> {
    let scratch = Scratch::create()?;
    let write_file = |path: &str, text: &str| {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())
    };
    std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
    write_file(
        "Cargo.toml",
        "[package]\nname = \"t\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n",
    )?;
    write_file(
        "src/lib.rs",
        &format!(
            "use std::ops::AddAssign;\npub struct P {{ pub age: u32, pub score: u32 }}\npub fn adult(p: &mut P) -> bool {{ {write} p.age >= 18 }}\n"
        ),
    )?;
    write_file(
        "tests/t.rs",
        "use t::*;\n#[test] fn a(){ assert!(adult(&mut P{age:18,score:7})); }\n",
    )?;
    write_file(
        "change.diff",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,1 +3,1 @@\n-pub fn adult(p: &mut P) -> bool {{ {write} p.age > 18 }}\n+pub fn adult(p: &mut P) -> bool {{ {write} p.age >= 18 }}\n"
        ),
    )?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    if findings.is_empty() {
        return Err(format!("no findings for `{write}`: {json}"));
    }
    Ok(findings
        .iter()
        .map(|finding| classification(finding).to_string())
        .collect())
}
