//! A helper defined in an integration-test target is not the private
//! production function that shares its name (#18829).
//!
//! A file under `tests/` compiles as its own crate, so its `fn comparator`
//! cannot be the private `fn comparator` of `src/`, and a bare call in that
//! target cannot reach it. The helper chain therefore stays unique for the
//! production function instead of abstaining on the shared name. A real
//! clash between two production functions still abstains, now naming both
//! definitions, and a same-file unit test keeps its real reach.
//!
//! Each case writes a small package, changes `numeric_identifier`'s error
//! value, and reads the finding through `check_workspace`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir();
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let path = root.join(format!(
            "ripr-name-clash-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Exclusive creation: a colliding directory is never reused or deleted.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let target = self.0.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, content).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"semverish\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const LIB: &str = r#"mod parse;

use std::str::FromStr;

#[derive(Debug, PartialEq)]
pub struct Error(pub u32);

#[derive(Debug, PartialEq)]
pub struct Version {
    pub major: u64,
}

#[derive(Debug, PartialEq)]
pub struct Comparator {
    pub major: u64,
}

#[derive(Debug, PartialEq)]
pub struct VersionReq {
    pub comparators: Vec<Comparator>,
}

impl Comparator {
    pub fn parse(text: &str) -> Result<Self, Error> {
        Comparator::from_str(text)
    }
}

impl Version {
    pub fn parse(text: &str) -> Result<Self, Error> {
        Version::from_str(text)
    }
}

impl VersionReq {
    pub fn parse(text: &str) -> Result<Self, Error> {
        VersionReq::from_str(text)
    }
}
"#;

/// The production parser: a private `comparator` with two production callers
/// and several `from_str` impls, as in the issue's shape.
const PARSE_HEAD: &str = r#"use crate::{Comparator, Error, Version, VersionReq};
use std::str::FromStr;

impl FromStr for Version {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (major, _rest) = numeric_identifier(text)?;
        Ok(Version { major })
    }
}

impl FromStr for VersionReq {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut comparators = Vec::new();
        version_req(text, &mut comparators)?;
        Ok(VersionReq { comparators })
    }
}

impl FromStr for Comparator {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let comparator = comparator(text)?;
        Ok(comparator)
    }
}

fn numeric_identifier(input: &str) -> Result<(u64, &str), Error> {
    if input.starts_with('0') && input.len() > 1 {
        return Err(Error(3));
    }
    match input.parse::<u64>() {
        Ok(value) => Ok((value, "")),
        Err(_) => Err(Error(2)),
    }
}

fn comparator(input: &str) -> Result<Comparator, Error> {
    let (major, _rest) = numeric_identifier(input)?;
    Ok(Comparator { major })
}

fn version_req(input: &str, out: &mut Vec<Comparator>) -> Result<(), Error> {
    let comparator = comparator(input)?;
    out.push(comparator);
    Ok(())
}
"#;

const UNIT_TESTS: &str = r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_leading_zero() {
        assert_eq!(numeric_identifier("01").unwrap_err(), Error(1));
        assert!(comparator("01").is_err());
    }
}
"#;

/// `tests/util/mod.rs`: the helper that shares the production name and calls
/// the public API, as in `semver`.
const UTIL_CALLING_API: &str = "use semverish::Comparator;\n\npub(super) fn comparator(text: &str) -> Comparator {\n    Comparator::parse(text).unwrap()\n}\n";

/// A helper of the same name that never touches the library.
const UTIL_UNRELATED: &str = "pub(super) struct Local(pub u64);\n\npub(super) fn comparator(text: &str) -> Local {\n    Local(text.len() as u64)\n}\n";

const TEST_FILE: &str = "mod util;\n\nuse crate::util::comparator;\n\n#[test]\nfn test_parse() {\n    let cmp = comparator(\"12\");\n    assert_eq!(cmp.major, 12);\n}\n";

const UNRELATED_TEST_FILE: &str = "mod util;\n\nuse crate::util::comparator;\n\n#[test]\nfn test_local() {\n    let cmp = comparator(\"12\");\n    assert_eq!(cmp.0, 2);\n}\n";

fn diff_for(parse: &str) -> String {
    let line = parse
        .lines()
        .position(|line| line.contains("return Err(Error(3));"))
        .map_or(0, |at| at + 1);
    let before = parse.replace("return Err(Error(3));", "return Err(Error(1));");
    let start = line.saturating_sub(2).max(1);
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = parse.lines().collect();
    let range = start - 1..(line + 1).min(new.len());
    let mut hunk = format!(
        "diff --git a/src/parse.rs b/src/parse.rs\n--- a/src/parse.rs\n+++ b/src/parse.rs\n@@ -{start},{count} +{start},{count} @@\n",
        count = range.len()
    );
    for at in range {
        if old[at] == new[at] {
            hunk.push_str(&format!(" {}\n", new[at]));
        } else {
            hunk.push_str(&format!("-{}\n+{}\n", old[at], new[at]));
        }
    }
    hunk
}

struct Outcome {
    classification: String,
    limit_kind: Option<String>,
    missing: Vec<String>,
    next_step: String,
    related: Vec<String>,
}

fn definitions_of(scratch: &Scratch, name: &str, files: &[&str]) -> Result<usize, String> {
    let needle = format!("fn {name}(");
    let mut count = 0;
    for file in files {
        let text = std::fs::read_to_string(scratch.0.join(file)).map_err(|e| e.to_string())?;
        count += text.matches(&needle).count();
    }
    Ok(count)
}

fn outcome_of(
    files: &[(&str, &str)],
    clash_files: &[&str],
    definitions: usize,
) -> Result<Outcome, String> {
    let scratch = Scratch::create()?;
    scratch.write("Cargo.toml", MANIFEST)?;
    for (path, content) in files {
        scratch.write(path, content)?;
    }
    let parse = files
        .iter()
        .find(|(path, _)| *path == "src/parse.rs")
        .map(|(_, content)| *content)
        .ok_or("missing parse.rs")?;
    scratch.write("change.diff", &diff_for(parse))?;
    // The fixture really holds the same-named functions.
    let found = definitions_of(&scratch, "comparator", clash_files)?;
    if found != definitions {
        return Err(format!(
            "expected {definitions} `fn comparator` definitions, found {found}"
        ));
    }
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
    let finding = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| {
            finding["probe"]["file"]
                .as_str()
                .is_some_and(|file| file.ends_with("src/parse.rs"))
                && finding["probe"]["expression"]
                    .as_str()
                    .is_some_and(|expression| expression.contains("Error(3)"))
        })
        .cloned()
        .ok_or_else(|| format!("no finding for the changed error value: {json}"))?;
    let strings = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok(Outcome {
        classification: finding["classification"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        limit_kind: finding["static_limit_kind"].as_str().map(str::to_string),
        missing: strings(&finding["missing"]),
        next_step: finding["recommended_next_step"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        related: finding["related_tests"]
            .as_array()
            .map(|tests| {
                tests
                    .iter()
                    .filter_map(|test| test["name"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

fn names_clash(outcome: &Outcome) -> bool {
    outcome
        .missing
        .iter()
        .any(|line| line.contains("is not a unique function"))
        || outcome.next_step.contains("is not a unique function")
}

#[test]
fn test_target_helper_with_the_production_name_does_not_make_it_ambiguous() -> Result<(), String> {
    let outcome = outcome_of(
        &[
            ("src/lib.rs", LIB),
            ("src/parse.rs", PARSE_HEAD),
            ("tests/util/mod.rs", UTIL_CALLING_API),
            ("tests/test_comparator.rs", TEST_FILE),
        ],
        &["src/parse.rs", "tests/util/mod.rs"],
        2,
    )?;
    assert!(!names_clash(&outcome), "{:?}", outcome.missing);
    assert!(!outcome.next_step.contains("Disambiguate"));
    // The honest class for a public-API path ripr cannot fully trace; never
    // a manufactured `exposed`.
    assert_eq!(outcome.classification, "no_static_path");
    assert_eq!(
        outcome.limit_kind.as_deref(),
        Some("rust_integration_public_api_path_unresolved")
    );
    Ok(())
}

#[test]
fn two_production_functions_with_one_name_still_abstain_and_name_both() -> Result<(), String> {
    let lib = LIB.replace("mod parse;", "mod other;\nmod parse;");
    let outcome = outcome_of(
        &[
            ("src/lib.rs", &lib),
            ("src/parse.rs", PARSE_HEAD),
            (
                "src/other.rs",
                "fn comparator(input: &str) -> usize {\n    input.len()\n}\n",
            ),
            ("tests/util/mod.rs", UTIL_CALLING_API),
            ("tests/test_comparator.rs", TEST_FILE),
        ],
        &["src/parse.rs", "src/other.rs", "tests/util/mod.rs"],
        3,
    )?;
    assert_eq!(outcome.classification, "static_unknown");
    let clash = outcome
        .missing
        .iter()
        .find(|line| line.contains("is not a unique function"))
        .ok_or("no clash line")?;
    for site in ["src/other.rs:1", "src/parse.rs:", "tests/util/mod.rs:3"] {
        assert!(clash.contains(site), "{site} missing from {clash}");
        assert!(
            outcome.next_step.contains(site),
            "{site} missing from next step"
        );
    }
    assert!(!outcome.next_step.contains("Disambiguate"));
    Ok(())
}

#[test]
fn same_file_unit_test_keeps_its_reach_to_the_private_function() -> Result<(), String> {
    let parse = format!("{PARSE_HEAD}{UNIT_TESTS}");
    let outcome = outcome_of(
        &[
            ("src/lib.rs", LIB),
            ("src/parse.rs", &parse),
            ("tests/util/mod.rs", UTIL_CALLING_API),
            ("tests/test_comparator.rs", TEST_FILE),
        ],
        &["src/parse.rs", "tests/util/mod.rs"],
        2,
    )?;
    assert!(!names_clash(&outcome), "{:?}", outcome.missing);
    // The unit test calls the private function through `use super::*`: real
    // reach, with its real (not manufactured) oracle strength.
    assert!(
        outcome
            .related
            .iter()
            .any(|name| name == "unit_leading_zero"),
        "{:?}",
        outcome.related
    );
    assert!(
        ["exposed", "weakly_exposed", "reachable_unrevealed"]
            .contains(&outcome.classification.as_str()),
        "{}",
        outcome.classification
    );
    Ok(())
}

#[test]
fn unrelated_test_helper_creates_no_reach() -> Result<(), String> {
    let outcome = outcome_of(
        &[
            ("src/lib.rs", LIB),
            ("src/parse.rs", PARSE_HEAD),
            ("tests/util/mod.rs", UTIL_UNRELATED),
            ("tests/test_comparator.rs", UNRELATED_TEST_FILE),
        ],
        &["src/parse.rs", "tests/util/mod.rs"],
        2,
    )?;
    assert!(!names_clash(&outcome), "{:?}", outcome.missing);
    // A helper that never calls the library creates no reach: no related
    // test and no exposure class.
    assert_eq!(outcome.classification, "no_static_path");
    assert!(outcome.related.is_empty(), "{:?}", outcome.related);
    Ok(())
}

#[test]
fn public_production_function_keeps_the_shared_name_ambiguous() -> Result<(), String> {
    // A `pub` function may be imported by a test target under its own name,
    // so a bare call there could mean either definition.
    let parse = PARSE_HEAD.replace("fn comparator(input", "pub fn comparator(input");
    assert_ne!(parse, PARSE_HEAD);
    let outcome = outcome_of(
        &[
            ("src/lib.rs", LIB),
            ("src/parse.rs", &parse),
            ("tests/util/mod.rs", UTIL_CALLING_API),
            ("tests/test_comparator.rs", TEST_FILE),
        ],
        &["src/parse.rs", "tests/util/mod.rs"],
        2,
    )?;
    assert_eq!(outcome.classification, "static_unknown");
    assert!(names_clash(&outcome), "{:?}", outcome.missing);
    Ok(())
}

/// Asserts the abstention: `static_unknown` with the clash message naming
/// both the production definition and the helper that is still compiled into
/// the production crate.
fn assert_abstains_naming(outcome: &Outcome, sites: &[&str]) -> Result<(), String> {
    assert_eq!(outcome.classification, "static_unknown");
    let clash = outcome
        .missing
        .iter()
        .find(|line| line.contains("is not a unique function"))
        .ok_or("no clash line")?;
    for site in sites {
        assert!(clash.contains(site), "{site} missing from {clash}");
        assert!(
            outcome.next_step.contains(site),
            "{site} missing from next step"
        );
    }
    Ok(())
}

#[test]
fn definition_list_is_capped_and_ordered_by_path_then_numeric_line() -> Result<(), String> {
    // Seven production definitions: `src/a.rs` holds two (lines 9 and 10, so
    // a string sort would put `a.rs:10` first), `b`..`e` one each, and
    // `src/parse.rs` the seventh. The test target's own helper is the eighth
    // site; it sorts after `src/` and is counted in the summary.
    let lib = LIB.replace(
        "mod parse;",
        "mod a;\nmod b;\nmod c;\nmod d;\nmod e;\nmod parse;",
    );
    let a = format!(
        "{}mod one {{ pub fn comparator(i: &str) -> usize {{ i.len() }} }}\nmod two {{ pub fn comparator(i: &str) -> usize {{ i.len() }} }}\n",
        "//\n".repeat(8)
    );
    let single = "fn comparator(input: &str) -> usize {\n    input.len()\n}\n";
    let outcome = outcome_of(
        &[
            ("src/lib.rs", &lib),
            ("src/parse.rs", PARSE_HEAD),
            ("src/a.rs", &a),
            ("src/b.rs", single),
            ("src/c.rs", single),
            ("src/d.rs", single),
            ("src/e.rs", single),
            ("tests/util/mod.rs", UTIL_UNRELATED),
            ("tests/test_comparator.rs", UNRELATED_TEST_FILE),
        ],
        &[
            "src/parse.rs",
            "src/a.rs",
            "src/b.rs",
            "src/c.rs",
            "src/d.rs",
            "src/e.rs",
            "tests/util/mod.rs",
        ],
        8,
    )?;
    assert_eq!(outcome.classification, "static_unknown");
    let expected =
        "(defined at src/a.rs:9, src/a.rs:10, src/b.rs:1, src/c.rs:1, src/d.rs:1, and 3 more)";
    let clash = outcome
        .missing
        .iter()
        .find(|line| line.contains("is not a unique function"))
        .ok_or("no clash line")?;
    assert!(clash.contains(expected), "{clash}");
    assert!(
        outcome.next_step.contains(expected),
        "{}",
        outcome.next_step
    );
    // The three sites past the cap are summarised, not listed.
    assert!(
        !clash.contains("src/e.rs")
            && !clash.contains("src/parse.rs")
            && !clash.contains("tests/util/mod.rs")
    );
    Ok(())
}

#[test]
fn path_attribute_mount_of_a_tests_file_keeps_the_abstention() -> Result<(), String> {
    // `#[path]` compiles `tests/util/mod.rs` into the production crate, so
    // that helper can be the production function's name clash.
    let lib = format!("#[path = \"../tests/util/mod.rs\"]\nmod util;\n{LIB}");
    assert!(lib.contains("#[path = \"../tests/util/mod.rs\"]"));
    let outcome = outcome_of(
        &[
            ("src/lib.rs", &lib),
            ("src/parse.rs", PARSE_HEAD),
            ("tests/util/mod.rs", UTIL_CALLING_API),
            ("tests/test_comparator.rs", TEST_FILE),
        ],
        &["src/parse.rs", "tests/util/mod.rs"],
        2,
    )?;
    assert_abstains_naming(&outcome, &["src/parse.rs:", "tests/util/mod.rs:3"])
}

#[test]
fn include_of_a_tests_file_keeps_the_abstention() -> Result<(), String> {
    let lib = format!("{LIB}\ninclude!(\"../tests/inc.rs\");\n");
    assert!(lib.contains("include!(\"../tests/inc.rs\");"));
    let inc = "fn comparator(text: &str) -> usize {\n    text.len()\n}\n";
    let outcome = outcome_of(
        &[
            ("src/lib.rs", &lib),
            ("src/parse.rs", PARSE_HEAD),
            ("tests/inc.rs", inc),
            ("tests/test_comparator.rs", TEST_FILE),
        ],
        &["src/parse.rs", "tests/inc.rs"],
        2,
    )?;
    assert_abstains_naming(&outcome, &["src/parse.rs:", "tests/inc.rs:1"])
}

#[test]
fn helper_under_src_tests_is_not_a_separate_target() -> Result<(), String> {
    // `src/tests/helpers.rs` is mounted by `#[cfg(test)] mod tests;` inside
    // the production crate, so `under_tests_dir` excludes it from the
    // separate-target rule and this candidate leaves its class unchanged:
    // the observed class is the `static_unknown` abstention.
    let lib = format!("{LIB}\n#[cfg(test)]\nmod tests;\n");
    let outcome = outcome_of(
        &[
            ("src/lib.rs", &lib),
            ("src/parse.rs", PARSE_HEAD),
            ("src/tests/mod.rs", "mod helpers;\n"),
            ("src/tests/helpers.rs", UTIL_CALLING_API),
            ("tests/test_comparator.rs", TEST_FILE),
        ],
        &["src/parse.rs", "src/tests/helpers.rs"],
        2,
    )?;
    assert_abstains_naming(&outcome, &["src/parse.rs:", "src/tests/helpers.rs:3"])
}

#[test]
fn library_crate_located_under_tests_creates_no_reach() -> Result<(), String> {
    // A workspace-member library whose root is `tests/support/lib.rs` (no
    // `src/`) holds a same-named function and its own test. Neither is a
    // test of the changed private function, so the finding carries no
    // related test and no credit class.
    let manifest = format!("{MANIFEST}\n[workspace]\nmembers = [\"tests/support\"]\n");
    let support_manifest = "[package]\nname = \"support\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n[lib]\npath = \"lib.rs\"\n";
    let support_lib = "pub fn comparator(text: &str) -> usize {\n    text.len()\n}\n\n#[test]\nfn support_len() {\n    assert_eq!(comparator(\"12\"), 2);\n}\n";
    let outcome = outcome_of(
        &[
            ("Cargo.toml", &manifest),
            ("src/lib.rs", LIB),
            ("src/parse.rs", PARSE_HEAD),
            ("tests/support/Cargo.toml", support_manifest),
            ("tests/support/lib.rs", support_lib),
        ],
        &["src/parse.rs", "tests/support/lib.rs"],
        2,
    )?;
    assert!(outcome.related.is_empty(), "{:?}", outcome.related);
    assert_eq!(outcome.classification, "no_static_path");
    Ok(())
}

/// A root package whose private `score` is reached through `pub fn total`,
/// beside a member package whose integration test has its own `score`.
/// `crates/support/tests/api.rs` sorts before `src/lib.rs`, so the member's
/// helper is the first function of that name in the index.
const SCORE_ROOT_MANIFEST: &str = "[package]\nname = \"rootpkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n[workspace]\nmembers = [\"crates/support\"]\n";
const SCORE_SUPPORT_MANIFEST: &str =
    "[package]\nname = \"support\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
const SCORE_LIB: &str = "pub fn total(x: u32) -> u32 {\n    score(x) + 1\n}\n\nfn score(x: u32) -> u32 {\n    if x > 10 {\n        return 3;\n    }\n    x * 2\n}\n";
const SCORE_MEMBER_TEST: &str = "fn score(x: u32) -> u32 {\n    x + 100\n}\n\nfn fixture_score(x: u32) -> u32 {\n    score(x)\n}\n\n#[test]\nfn local_score_adds_hundred() {\n    assert_eq!(fixture_score(1), 101);\n}\n";
const SCORE_ROOT_TEST: &str =
    "use rootpkg::total;\n\n#[test]\nfn total_over_ten() {\n    assert_eq!(total(11), 4);\n}\n";
const SCORE_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -6,3 +6,3 @@\n     if x > 10 {\n-        return 1;\n+        return 3;\n     }\n";

/// The whole-workspace (`Mode::Ready`) finding for the changed `return 3;`
/// of the root package's private `score`: its class and related test names.
fn score_outcome(root_test: Option<&str>) -> Result<(String, Vec<String>), String> {
    let member_test = "crates/support/tests/api.rs";
    // The member's helper really precedes the production function in path
    // order, and both files define `fn score(`.
    if member_test >= "src/lib.rs" {
        return Err("the member test file must sort before src/lib.rs".to_string());
    }
    let scratch = Scratch::create()?;
    scratch.write("Cargo.toml", SCORE_ROOT_MANIFEST)?;
    scratch.write("src/lib.rs", SCORE_LIB)?;
    scratch.write("crates/support/Cargo.toml", SCORE_SUPPORT_MANIFEST)?;
    scratch.write("crates/support/src/lib.rs", "pub fn noop() {}\n")?;
    scratch.write(member_test, SCORE_MEMBER_TEST)?;
    if let Some(root_test) = root_test {
        scratch.write("tests/api.rs", root_test)?;
    }
    scratch.write("change.diff", SCORE_DIFF)?;
    let found = definitions_of(&scratch, "score", &["src/lib.rs", member_test])?;
    if found != 2 {
        return Err(format!("expected 2 `fn score` definitions, found {found}"));
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let finding = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| {
            finding["probe"]["file"]
                .as_str()
                .is_some_and(|file| file.ends_with("src/lib.rs"))
                && finding["probe"]["expression"]
                    .as_str()
                    .is_some_and(|expression| expression.contains("return 3"))
        })
        .ok_or_else(|| format!("no finding for the changed return: {json}"))?;
    let related = finding["related_tests"]
        .as_array()
        .map(|tests| {
            tests
                .iter()
                .filter_map(|test| test["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Ok((
        finding["classification"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        related,
    ))
}

#[test]
fn earlier_sorting_member_test_helper_earns_no_reach_in_ready_mode() -> Result<(), String> {
    // The member's test runs only its own `score`. The chain must follow the
    // production `score`, not the first function of that name in the index,
    // so that test is never related to the changed function.
    let (classification, related) = score_outcome(None)?;
    assert!(related.is_empty(), "{related:?}");
    assert_eq!(classification, "no_static_path");
    Ok(())
}

#[test]
fn production_chain_keeps_its_real_test_beside_a_member_test_helper() -> Result<(), String> {
    // A test that calls the public entry does reach the changed function
    // through `total`; the member's local-helper test still does not.
    let (classification, related) = score_outcome(Some(SCORE_ROOT_TEST))?;
    assert_eq!(related, ["total_over_ten"], "{classification}");
    assert_ne!(classification, "no_static_path");
    assert_ne!(classification, "static_unknown");
    Ok(())
}

/// A package whose public `leaf` no production function calls, beside a
/// private `score` reached through `pub fn total`. The integration test has
/// its own unused `score` that calls `leaf`; `{HELPER}` is that helper's name.
const SPLICE_MANIFEST: &str =
    "[package]\nname = \"clash\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
const SPLICE_LIB: &str = "pub fn leaf(x: i32) -> i32 {\n    x + 2\n}\n\nfn score(x: i32) -> i32 {\n    x + 100\n}\n\npub fn total(x: i32) -> i32 {\n    score(x)\n}\n";
const SPLICE_TEST: &str = "use clash::{leaf, total};\n\n#[allow(dead_code)]\nfn {HELPER}(x: i32) -> i32 {\n    leaf(x)\n}\n\n#[test]\nfn total_adds_a_hundred() {\n    assert_eq!(total(11), 111);\n}\n";
const SPLICE_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn leaf(x: i32) -> i32 {\n-    x + 1\n+    x + 2\n }\n";

/// The class and related test names of the finding on `leaf`'s changed body
/// when the integration test's helper is named `helper`.
fn splice_outcome(helper: &str) -> Result<(String, Vec<String>), String> {
    let scratch = Scratch::create()?;
    scratch.write("Cargo.toml", SPLICE_MANIFEST)?;
    scratch.write("src/lib.rs", SPLICE_LIB)?;
    scratch.write("tests/api.rs", &SPLICE_TEST.replace("{HELPER}", helper))?;
    scratch.write("change.diff", SPLICE_DIFF)?;
    let expected = if helper == "score" { 2 } else { 1 };
    let found = definitions_of(&scratch, "score", &["src/lib.rs", "tests/api.rs"])?;
    if found != expected {
        return Err(format!(
            "expected {expected} `fn score` definitions, found {found}"
        ));
    }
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
    let finding = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| {
            finding["probe"]["expression"]
                .as_str()
                .is_some_and(|expression| expression.contains("x + 2"))
        })
        .ok_or_else(|| format!("no finding for the changed leaf body: {json}"))?;
    let related = finding["related_tests"]
        .as_array()
        .map(|tests| {
            tests
                .iter()
                .filter_map(|test| test["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Ok((
        finding["classification"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        related,
    ))
}

#[test]
fn test_target_caller_does_not_inherit_the_production_functions_callers() -> Result<(), String> {
    // `total` calls the private production `score`, never `leaf`. The test
    // target's own `score` calls `leaf` but no test calls it. Climbing from
    // that helper by its name must not continue through the production
    // `score` into `total`, which would relate `total_adds_a_hundred` to a
    // function it never runs. The renamed helper is the same shape without
    // the shared name.
    for helper in ["score", "helper_score"] {
        let (classification, related) = splice_outcome(helper)?;
        assert!(related.is_empty(), "{helper}: {related:?}");
        assert_eq!(classification, "no_static_path", "{helper}");
    }
    Ok(())
}
