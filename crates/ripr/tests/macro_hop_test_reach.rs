//! Public-API controls for a workspace `macro_rules!` body that names the
//! changed owner (#21005).
//!
//! `runs` calls the owner and asserts nothing. `other` asserts an exact value
//! of another function in the same file. The macro used to make every test in
//! the file a possible caller, so `other` supplied the oracle and the change
//! read `exposed` although nothing would notice it.

use ripr::domain::OracleStrength;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const NEW_LINE: &str = "    root(x, 2)";
const OLD_LINE: &str = "    root(x, 4)";

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The findings of the changed `half` line in a crate that adds `extra` to
/// the source and `asserting` to the tests.
fn findings(extra: &str, asserting: &str) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-macro-hop-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let repo = TempRepo(root.clone());
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(root.join(directory))
            .map_err(|error| format!("create {directory}: {error}"))?;
    }
    let source = format!(
        "pub fn root(x: i8, n: u32) -> i8 {{\n    if n >= 7 {{ 1 }} else {{ x / n as i8 }}\n}}\n\npub fn half(x: i8) -> i8 {{\n{NEW_LINE}\n}}\n\n{extra}"
    );
    let line = source
        .lines()
        .position(|line| line == NEW_LINE)
        .map(|index| index + 1)
        .ok_or("premise: the changed line is in the source")?;
    let diff = format!(
        "diff --git a/src/roots.rs b/src/roots.rs\nindex 1111111..2222222 100644\n--- a/src/roots.rs\n+++ b/src/roots.rs\n@@ -{line},1 +{line},1 @@\n-{OLD_LINE}\n+{NEW_LINE}\n"
    );
    let tests =
        format!("use roots::*;\n\n{asserting}\n#[test]\nfn runs() {{\n    let _ = half(4);\n}}\n");
    for (name, content) in [
        (
            "Cargo.toml",
            "[package]\nname = \"roots\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", "mod roots;\npub use roots::*;\n"),
        ("src/roots.rs", source.as_str()),
        ("tests/roots.rs", tests.as_str()),
        ("diff.patch", diff.as_str()),
    ] {
        std::fs::write(root.join(name), content)
            .map_err(|error| format!("write {name}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    drop(repo);
    let findings: Vec<Finding> = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    if findings.is_empty() {
        return Err("premise: the changed line yields a finding".to_string());
    }
    for finding in &findings {
        if !finding.related_tests.iter().any(|test| test.name == "runs") {
            return Err(format!("premise: runs reaches the owner: {finding:?}"));
        }
    }
    Ok(findings)
}

/// The test `through` on the macro's path stays a related test with its
/// strong oracle, and the finding stays linked to it. Its `exposed` used to
/// come only from the local `root` sharing the changed callee's name; the
/// same test with the local renamed read `weakly_exposed` (#22721).
fn through_keeps_its_oracle(extra: &str, asserting: &str) -> Result<bool, String> {
    Ok(findings(extra, asserting)?.iter().any(|finding| {
        matches!(
            finding.class,
            ExposureClass::Exposed | ExposureClass::WeaklyExposed
        ) && finding
            .related_tests
            .iter()
            .any(|test| test.name == "through" && test.oracle_strength == OracleStrength::Strong)
    }))
}

fn exposed(extra: &str, asserting: &str) -> Result<bool, String> {
    Ok(findings(extra, asserting)?
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed))
}

/// Asserts `root` only: it passes whatever `half` returns.
const OTHER: &str = "#[test]\nfn other() {\n    assert_eq!(root(127, 15), 1);\n}\n";

const THROUGH_SHOWN: &str =
    "#[test]\nfn through() {\n    let root = shown(8);\n    assert_eq!(root, 4);\n}\n";

const CALLS_HALF: &str = "#[macro_export]\nmacro_rules! imp {\n    ($x:expr) => {\n        $crate::half($x)\n    };\n}\n";

#[test]
fn a_macro_no_test_runs_lends_an_unrelated_assertion_no_credit() -> Result<(), String> {
    for (name, extra) in [
        ("no macro", ""),
        ("a macro that calls the owner", CALLS_HALF),
        (
            "a macro that declares a function of the owner's name",
            "#[allow(unused_macros)]\nmacro_rules! imp {\n    ($t:ident) => {\n        impl $t {\n            pub fn half(&self) -> i8 {\n                1\n            }\n        }\n    };\n}\n",
        ),
        (
            "a macro only another function uses",
            "macro_rules! imp {\n    ($x:expr) => {\n        half($x)\n    };\n}\n\npub fn quarter(x: i8) -> i8 {\n    root(imp!(x), 2)\n}\n",
        ),
    ] {
        if exposed(extra, OTHER)? {
            return Err(format!("{name}: an assertion on `root` earned exposed"));
        }
    }
    Ok(())
}

/// The macro hop the walk cannot see keeps the reading a test on it had.
#[test]
fn a_test_whose_own_path_holds_the_macro_keeps_its_credit() -> Result<(), String> {
    for (name, extra, asserting) in [
        (
            "the test calls a function that invokes it",
            format!("{CALLS_HALF}\npub fn shown(x: i8) -> i8 {{\n    imp!(x)\n}}\n"),
            "#[test]\nfn through() {\n    let root = shown(8);\n    assert_eq!(root, 4);\n}\n",
        ),
        (
            "the macro is reached through another macro",
            format!(
                "{CALLS_HALF}\nmacro_rules! twice {{\n    ($x:expr) => {{\n        imp!($x)\n    }};\n}}\n\npub fn shown(x: i8) -> i8 {{\n    twice!(x)\n}}\n"
            ),
            "#[test]\nfn through() {\n    let root = shown(8);\n    assert_eq!(root, 4);\n}\n",
        ),
        (
            "the macro declares the function the test calls",
            "macro_rules! generate {\n    () => {\n        pub fn shown(x: i8) -> i8 {\n            half(x)\n        }\n    };\n}\ngenerate!();\n"
                .to_string(),
            "#[test]\nfn through() {\n    let root = shown(8);\n    assert_eq!(root, 4);\n}\n",
        ),
        (
            "the macro's caller names the function it declares",
            "macro_rules! generate {\n    ($name:ident) => {\n        pub fn $name(x: i8) -> i8 {\n            half(x)\n        }\n    };\n}\ngenerate!(shown);\n"
                .to_string(),
            "#[test]\nfn through() {\n    let root = shown(8);\n    assert_eq!(root, 4);\n}\n",
        ),
        (
            "the test has the name of the function it calls",
            format!("{CALLS_HALF}\npub fn through(x: i8) -> i8 {{\n    imp!(x)\n}}\n"),
            "#[test]\nfn through() {\n    let root = roots::through(8);\n    assert_eq!(root, 4);\n}\n",
        ),
        (
            "a function that invokes it is passed as a value",
            format!("{CALLS_HALF}\npub fn one(x: i8) -> i8 {{\n    imp!(x)\n}}\n\npub fn shown(x: i8) -> i8 {{\n    Some(x).map(one).unwrap_or(0)\n}}\n"),
            THROUGH_SHOWN,
        ),
        (
            "the test passes the function that invokes it",
            format!("{CALLS_HALF}\npub fn run(f: impl Fn(i8) -> i8) -> i8 {{\n    f(8)\n}}\n\npub fn one(x: i8) -> i8 {{\n    imp!(x)\n}}\n"),
            "#[test]\nfn through() {\n    let root = run(one);\n    assert_eq!(root, 4);\n}\n",
        ),
        (
            "a table holds the function that invokes it",
            format!("{CALLS_HALF}\nfn one(x: i8) -> i8 {{\n    imp!(x)\n}}\n\npub const TABLE: [fn(i8) -> i8; 1] = [one];\n"),
            "#[test]\nfn through() {\n    let root = TABLE[0](8);\n    assert_eq!(root, 4);\n}\n",
        ),
        (
            "the macro's caller names the constant it declares",
            "macro_rules! generate {\n    ($name:ident) => {\n        pub const $name: fn(i8) -> i8 = half;\n    };\n}\ngenerate!(SHOWN);\n"
                .to_string(),
            "#[test]\nfn through() {\n    let root = SHOWN(8);\n    assert_eq!(root, 4);\n}\n",
        ),
        (
            "the macro is used under another name",
            format!("{CALLS_HALF}\nmod inner {{\n    use crate::imp as other;\n    pub fn shown(x: i8) -> i8 {{\n        other!(x)\n    }}\n}}\npub use inner::shown;\n"),
            THROUGH_SHOWN,
        ),
        (
            "std runs the trait method that invokes it",
            format!("{CALLS_HALF}\npub struct Parsed(pub i8);\nimpl std::str::FromStr for Parsed {{\n    type Err = ();\n    fn from_str(text: &str) -> Result<Parsed, ()> {{\n        Ok(Parsed(imp!(text.len() as i8)))\n    }}\n}}\n\npub fn open(text: &str) -> i8 {{\n    text.parse::<Parsed>().map(|parsed| parsed.0).unwrap_or(0)\n}}\n"),
            "#[test]\nfn through() {\n    let root = open(\"12345678\");\n    assert_eq!(root, 4);\n}\n",
        ),
        (
            "a function the macro declares is passed as a value",
            "macro_rules! generate {\n    () => {\n        pub fn one(x: i8) -> i8 {\n            half(x)\n        }\n    };\n}\ngenerate!();\n\npub fn shown(x: i8) -> i8 {\n    Some(x).map(one).unwrap_or(0)\n}\n"
                .to_string(),
            THROUGH_SHOWN,
        ),
        (
            "std runs the trait method the macro declares",
            "macro_rules! generate {\n    ($t:ident) => {\n        impl std::str::FromStr for $t {\n            type Err = ();\n            fn from_str(text: &str) -> Result<$t, ()> {\n                Ok($t(half(text.len() as i8)))\n            }\n        }\n    };\n}\npub struct Parsed(pub i8);\ngenerate!(Parsed);\n\npub fn open(text: &str) -> i8 {\n    text.parse::<Parsed>().map(|parsed| parsed.0).unwrap_or(0)\n}\n"
                .to_string(),
            "#[test]\nfn through() {\n    let root = open(\"12345678\");\n    assert_eq!(root, 4);\n}\n",
        ),
    ] {
        if !through_keeps_its_oracle(&extra, asserting)? {
            return Err(format!("{name}: the test on the macro's path lost its credit"));
        }
    }
    Ok(())
}
