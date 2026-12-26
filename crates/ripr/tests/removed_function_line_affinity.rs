//! End-to-end pin: a removed line that sat inside a function body and has no
//! owner in the current tree is not related through an assertion that only
//! spells one of its tokens (#20220).
//!
//! The function was removed, whole or around a kept line. An ownerless probe is how a
//! module-level item (a struct field, a constant's row) is read, and for
//! those an assertion naming the item is how it is observed
//! (`assertion_target_affinity` establishes reach). A line of a removed
//! function was function-bodied: a test whose assertion calls a method of
//! the same name (`"3".parse()`) never ran it.
//!
//! Recorded limit: a removed override of a trait's default method, pinned by
//! a test that spells the override's expression, now reads as unreached. The
//! token match was the only evidence, and it cannot tell that test from one
//! that never ran the function. A module-level row loses the relation too
//! when it shares a line with a function, or when a removed function line
//! of the same hunk has the same text.
//!
//! Seen on real mutants: a whole-body replacement of semver's `Deserialize`
//! impls removed a local visitor's `string.parse().map_err(Error::custom)`,
//! which read `exposed` through 123 tests that call `.parse()`.

#![cfg(feature = "lang-rust")]

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n[workspace]\n";

/// `decode` after its body, with the nested `visit`, was replaced.
const NESTED_LIB: &str = r#"use std::str::FromStr;

#[derive(Debug, PartialEq, Default)]
pub struct Version {
    pub major: u32,
}

impl FromStr for Version {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let major = text.parse::<u32>().map_err(|_| ())?;
        Ok(Version { major })
    }
}

pub fn decode(input: &[u8]) -> Result<Version, ()> {
    Ok(Default::default())
}
"#;

const NESTED_DIFF: &str = r#"diff --git a/src/lib.rs b/src/lib.rs
index 99badb1..fccc20e 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -18,6 +18 @@ pub fn decode(input: &[u8]) -> Result<Version, ()> {
-    fn visit(string: &str) -> Result<Version, ()> {
-        string.parse().map_err(drop)
-    }
-
-    let text = std::str::from_utf8(input).map_err(drop)?;
-    visit(text)
+    Ok(Default::default())
"#;

/// `decode` after the top-level helper `visit` was removed whole.
const TOP_LEVEL_LIB: &str = r#"use std::str::FromStr;

#[derive(Debug, PartialEq, Default)]
pub struct Version {
    pub major: u32,
}

impl FromStr for Version {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let major = text.parse::<u32>().map_err(|_| ())?;
        Ok(Version { major })
    }
}

pub fn decode(input: &[u8]) -> Result<Version, ()> {
    let _ = input;
    Ok(Default::default())
}
"#;

const TOP_LEVEL_DIFF: &str = r#"diff --git a/src/lib.rs b/src/lib.rs
index 26aefdb..2379023 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -17,4 +16,0 @@ impl FromStr for Version {
-fn visit(string: &str) -> Result<Version, ()> {
-    string.parse().map_err(drop)
-}
-
@@ -22,2 +18,2 @@ pub fn decode(input: &[u8]) -> Result<Version, ()> {
-    let text = std::str::from_utf8(input).map_err(drop)?;
-    visit(text)
+    let _ = input;
+    Ok(Default::default())
"#;

/// `visit` replaced by two items while its blank line stays as context, so
/// its removed lines form two runs and the function is not removed whole.
const SPLIT_LIB: &str = r#"use std::str::FromStr;

#[derive(Debug, PartialEq, Default)]
pub struct Version {
    pub major: u32,
}

impl FromStr for Version {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let major = text.parse::<u32>().map_err(|_| ())?;
        Ok(Version { major })
    }
}

pub fn keep_a() {}

pub struct Marker;

pub struct Other;

pub fn keep_b() {}
"#;

const SPLIT_DIFF: &str = r#"diff --git a/src/lib.rs b/src/lib.rs
index f7fe225..6a96274 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -19,2 +19 @@ pub fn keep_a() {}
-fn visit(string: &str) -> Result<Version, ()> {
-    let _n = 1;
+pub struct Marker;
@@ -22,2 +21 @@ fn visit(string: &str) -> Result<Version, ()> {
-    string.parse().map_err(drop)
-}
+pub struct Other;
"#;

const PARSE_TEST: &str = r#"use demo::Version;

#[test]
fn parses_major() {
    let version: Version = "3".parse().unwrap();
    assert_eq!(version, Version { major: 3 });
}
"#;

/// Control: a struct field and its row in a constant, removed at module
/// level, where no function ever owned the lines.
const FIELD_LIB: &str = r#"#[derive(Debug, PartialEq, Default)]
pub struct Limits {
    pub retries: u32,
}

pub const DEFAULT_LIMITS: Limits = Limits {
    retries: 3,
};
"#;

const FIELD_DIFF: &str = r#"diff --git a/src/lib.rs b/src/lib.rs
index 1df0098..191f96c 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -4 +3,0 @@ pub struct Limits {
-    pub backoff_millis: u32,
@@ -9 +7,0 @@ pub const DEFAULT_LIMITS: Limits = Limits {
-    backoff_millis: 250,
"#;

const FIELD_TEST: &str = r#"use demo::DEFAULT_LIMITS;

#[test]
fn default_backoff() {
    assert_eq!(DEFAULT_LIMITS.backoff_millis, 250);
}
"#;

/// Control: a constant's row that ends in a trailing comment, directly above
/// a documented function. The parser attaches that comment to the function.
const COMMENT_ROW_LIB: &str = r#"#[derive(Debug, PartialEq)]
pub struct Limits {
    pub retries: u32,
    pub backoff_millis: u32,
}

pub const DEFAULT: Limits = Limits {
    retries: 3,
    ..ZERO };
/// Keeps.
pub fn keep() -> u32 {
    1
}
"#;

const COMMENT_ROW_DIFF: &str = r#"diff --git a/src/lib.rs b/src/lib.rs
index e1974e5..5df1cbd 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -9 +9 @@ pub const DEFAULT: Limits = Limits {
-    backoff_millis: 250 }; // ms
+    ..ZERO };
"#;

const COMMENT_ROW_TEST: &str = r#"use demo::DEFAULT;
#[test]
fn backoff() { assert_eq!(DEFAULT.backoff_millis, 250); }
"#;

struct Fixture(PathBuf);

impl Fixture {
    fn create(lib: &str, test: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-removed-function-line-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        let fixture = Self(root);
        fixture.write("Cargo.toml", MANIFEST)?;
        fixture.write("src/lib.rs", lib)?;
        fixture.write("tests/suite.rs", test)?;
        fixture.write("change.diff", diff)?;
        Ok(fixture)
    }

    fn write(&self, relative: &str, contents: &str) -> Result<(), String> {
        std::fs::write(self.0.join(relative), contents)
            .map_err(|error| format!("write {relative}: {error}"))
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("change.diff")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dump(findings: &[Finding]) -> String {
    findings
        .iter()
        .map(|finding| {
            format!(
                "{} `{}` {:?}",
                finding.class.as_str(),
                finding.probe.expression,
                finding
                    .related_tests
                    .iter()
                    .map(|test| (test.name.clone(), test.relation_reason))
                    .collect::<Vec<_>>()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every finding on the removed `string.parse()` line: none is credited and
/// none relates `parses_major` through assertion affinity.
fn removed_parse_line_is_not_credited(lib: &str, diff: &str) -> Result<(), String> {
    let fixture = Fixture::create(lib, PARSE_TEST, diff)?;
    let findings = fixture.findings()?;
    let on_line: Vec<&Finding> = findings
        .iter()
        .filter(|finding| finding.probe.expression == "string.parse().map_err(drop)")
        .collect();
    if on_line.is_empty() {
        return Err(format!(
            "setup: no finding on the removed call\n{}",
            dump(&findings)
        ));
    }
    for finding in &findings {
        let affinity = finding
            .related_tests
            .iter()
            .any(|test| test.relation_reason == Some(RelationReason::AssertionTargetAffinity));
        if affinity
            || matches!(
                finding.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            )
        {
            return Err(format!(
                "a line of the removed function is read through a test that never ran it\n{}",
                dump(&findings)
            ));
        }
    }
    Ok(())
}

#[test]
fn a_removed_nested_function_line_is_not_related_by_a_shared_method_name() -> Result<(), String> {
    removed_parse_line_is_not_credited(NESTED_LIB, NESTED_DIFF)
}

#[test]
fn a_removed_top_level_function_line_is_not_related_by_a_shared_method_name() -> Result<(), String>
{
    removed_parse_line_is_not_credited(TOP_LEVEL_LIB, TOP_LEVEL_DIFF)
}

#[test]
fn a_removed_function_split_by_a_kept_line_is_not_related_by_a_shared_method_name()
-> Result<(), String> {
    removed_parse_line_is_not_credited(SPLIT_LIB, SPLIT_DIFF)
}

#[test]
fn a_removed_module_level_row_keeps_its_assertion_affinity() -> Result<(), String> {
    let fixture = Fixture::create(FIELD_LIB, FIELD_TEST, FIELD_DIFF)?;
    let findings = fixture.findings()?;
    let row = findings
        .iter()
        .find(|finding| finding.probe.expression == "backoff_millis: 250,")
        .ok_or_else(|| format!("setup: no finding on the removed row\n{}", dump(&findings)))?;
    let related = row.related_tests.iter().any(|test| {
        test.name == "default_backoff"
            && test.relation_reason == Some(RelationReason::AssertionTargetAffinity)
    });
    if related && row.class == ExposureClass::WeaklyExposed {
        Ok(())
    } else {
        Err(format!(
            "the removed constant row lost its reading\n{}",
            dump(&findings)
        ))
    }
}

#[test]
fn a_removed_row_with_a_trailing_comment_above_a_function_keeps_its_affinity() -> Result<(), String>
{
    let fixture = Fixture::create(COMMENT_ROW_LIB, COMMENT_ROW_TEST, COMMENT_ROW_DIFF)?;
    let findings = fixture.findings()?;
    let row = findings
        .iter()
        .find(|finding| finding.probe.expression == "backoff_millis: 250 }; // ms")
        .ok_or_else(|| format!("setup: no finding on the removed row\n{}", dump(&findings)))?;
    let related = row
        .related_tests
        .iter()
        .any(|test| test.relation_reason == Some(RelationReason::AssertionTargetAffinity));
    if related && row.class == ExposureClass::WeaklyExposed {
        Ok(())
    } else {
        Err(format!(
            "the removed constant row lost its reading\n{}",
            dump(&findings)
        ))
    }
}
