//! #19656: a bare CamelCase test input (`reason(Zero)`) is a constant, not an
//! enum variant, when the scrutinee's type has no variant of that name or a
//! test-side `const`/`static` of that name is in scope. Rust compares such an
//! input by value, so match-arm selection must not read it as a variant that
//! rules out the arm it really takes and credit a later arm it never reaches.
//! Variant inputs (`None`, `Some(1)`, a glob-imported `Beta`) keep their
//! readings. Every case writes a small crate and reads the finding through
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
            "ripr-match-arm-bare-input-constant-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `reason` matches an `Option<u32>`; the diff changes its fallback arm
/// from `_ => 6` to `_ => 7` (line 4).
const OPTION_LIB: &str = "pub fn reason(value: Option<u32>) -> u32 {\n    match value {\n        Some(_) => 1,\n        _ => 7,\n    }\n}\n";

const OPTION_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,6 +1,6 @@\n pub fn reason(value: Option<u32>) -> u32 {\n     match value {\n         Some(_) => 1,\n-        _ => 6,\n+        _ => 7,\n     }\n }\n";

/// `pick` matches a `Kind` its file declares; the diff changes its fallback
/// arm from `_ => 6` to `_ => 7` (line 9).
const KIND_LIB: &str = "pub enum Kind {\n    Alpha,\n    Beta,\n}\n\npub fn pick(kind: Kind) -> u32 {\n    match kind {\n        Kind::Alpha => 1,\n        _ => 7,\n    }\n}\n";

const KIND_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -6,6 +6,6 @@\n pub fn pick(kind: Kind) -> u32 {\n     match kind {\n         Kind::Alpha => 1,\n-        _ => 6,\n+        _ => 7,\n     }\n }\n";

/// The classes of the `match_arm` findings on the changed fallback arm at
/// `line`, with `tests/t.rs` holding `test`.
fn changed_arm_classes(
    lib: &str,
    diff: &str,
    line: u64,
    test: &str,
) -> Result<Vec<String>, String> {
    changed_arm_classes_with(lib, diff, line, test, &[])
}

/// [`changed_arm_classes`] with `extra` files (path, text) written too.
fn changed_arm_classes_with(
    lib: &str,
    diff: &str,
    line: u64,
    test: &str,
    extra: &[(&str, &str)],
) -> Result<Vec<String>, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("tests/t.rs"), test).map_err(|error| error.to_string())?;
    for (path, text) in extra {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())?;
    }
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
    let classes: Vec<String> = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|finding| {
            finding["probe"]["family"] == "match_arm" && finding["probe"]["line"] == line
        })
        .map(|finding| {
            finding["classification"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    if classes.is_empty() {
        return Err(format!("no match_arm finding on line {line}: {json}"));
    }
    Ok(classes)
}

fn option_test(prelude: &str, body: &str) -> String {
    format!("use demo::reason;\n{prelude}\n#[test]\nfn zero_reason() {{\n    {body}\n}}\n")
}

fn kind_test(prelude: &str, body: &str) -> String {
    format!(
        "use demo::pick;\nuse demo::Kind;\nuse demo::Kind::*;\n{prelude}\n#[test]\nfn picks() {{\n    {body}\n}}\n"
    )
}

/// #19656: a test-side `const Zero = Some(0)` takes `Some(_)`, so no test
/// runs the changed fallback arm.
#[test]
fn a_test_side_constant_input_is_not_read_as_a_variant() -> Result<(), String> {
    let test = option_test(
        "#[allow(non_upper_case_globals)]\nconst Zero: Option<u32> = Some(0);\n",
        "assert_eq!(reason(Zero), 1);",
    );
    let classes = changed_arm_classes(OPTION_LIB, OPTION_DIFF, 4, &test)?;
    if classes.iter().any(|class| class == "exposed") {
        return Err("reason(Zero) credited the arm `Zero` never takes".to_string());
    }
    Ok(())
}

/// #19656: a bare name the scrutinee's declared enum has no variant of is a
/// constant (`Zed = Kind::Alpha` takes `Kind::Alpha`), and so is a test-side
/// constant named like a real variant, which shadows the glob import.
#[test]
fn a_bare_input_that_is_no_variant_of_the_scrutinee_is_not_read_as_one() -> Result<(), String> {
    for (prelude, body) in [
        (
            "#[allow(non_upper_case_globals)]\nconst Zed: Kind = Kind::Alpha;\n",
            "assert_eq!(pick(Zed), 1);",
        ),
        (
            "#[allow(non_upper_case_globals)]\nconst Beta: Kind = Kind::Alpha;\n",
            "assert_eq!(pick(Beta), 1);",
        ),
    ] {
        let classes = changed_arm_classes(KIND_LIB, KIND_DIFF, 9, &kind_test(prelude, body))?;
        if classes.iter().any(|class| class == "exposed") {
            return Err(format!("{body} credited the changed arm:\n{prelude}"));
        }
    }
    Ok(())
}

/// Controls: a real variant input keeps its reading. `None` and a
/// glob-imported `Beta` select the changed arm and stay `exposed`;
/// `Some(0)` selects another arm and stays below it.
#[test]
fn a_variant_input_keeps_its_reading() -> Result<(), String> {
    let none = changed_arm_classes(
        OPTION_LIB,
        OPTION_DIFF,
        4,
        &option_test("", "assert_eq!(reason(None), 7);"),
    )?;
    let beta = changed_arm_classes(
        KIND_LIB,
        KIND_DIFF,
        9,
        &kind_test("", "assert_eq!(pick(Beta), 7);"),
    )?;
    let some = changed_arm_classes(
        OPTION_LIB,
        OPTION_DIFF,
        4,
        &option_test("", "assert_eq!(reason(Some(0)), 1);"),
    )?;
    let all_exposed = |classes: &[String]| classes.iter().all(|class| class == "exposed");
    if !all_exposed(&none) || !all_exposed(&beta) || some.iter().any(|class| class == "exposed") {
        return Err(format!(
            "None read {none:?}, Beta read {beta:?} (want exposed); Some(0) read {some:?}"
        ));
    }
    Ok(())
}

/// #19656 review: when the scrutinee's variants are unknown (an alias
/// `type Opt = Option<u32>`), a module glob in the test file may bring a
/// constant of the input's name from another file, so `reason(Zero)` with
/// `Zero` in `tests/common.rs` does not credit the changed arm.
#[test]
fn a_bare_input_under_a_module_glob_with_an_unknown_scrutinee_is_not_read() -> Result<(), String> {
    let lib = OPTION_LIB.replace(
        "pub fn reason(value: Option<u32>) -> u32 {",
        "pub type Opt = Option<u32>;\npub fn reason(value: Opt) -> u32 {",
    );
    let diff = OPTION_DIFF.replace(
        "@@ -1,6 +1,6 @@\n pub fn reason(value: Option<u32>) -> u32 {",
        "@@ -1,7 +1,7 @@\n pub type Opt = Option<u32>;\n pub fn reason(value: Opt) -> u32 {",
    );
    let test = option_test(
        "mod common;\nuse common::*;\n",
        "assert_eq!(reason(Zero), 1);",
    );
    let classes = changed_arm_classes_with(
        &lib,
        &diff,
        5,
        &test,
        &[(
            "tests/common.rs",
            "#[allow(non_upper_case_globals)]\npub const Zero: Option<u32> = Some(0);\n",
        )],
    )?;
    if classes.iter().any(|class| class == "exposed") {
        return Err("reason(Zero) under `use common::*` credited the changed arm".to_string());
    }
    Ok(())
}

/// #19656 review: a constant named like a real variant that reaches the
/// test only through a module glob (`use demo::consts::*` with `pub const
/// Beta: Kind = Kind::Alpha`) is not read as the variant; importing the
/// variant itself (`use demo::Kind::*`) keeps the reading.
#[test]
fn a_variant_named_input_under_a_module_glob_is_not_read_as_the_variant() -> Result<(), String> {
    let lib = format!(
        "{KIND_LIB}\npub mod consts {{\n    use super::Kind;\n    #[allow(non_upper_case_globals)]\n    pub const Beta: Kind = Kind::Alpha;\n}}\n"
    );
    let test = "use demo::pick;\nuse demo::consts::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 1);\n}\n";
    let classes = changed_arm_classes(&lib, KIND_DIFF, 9, test)?;
    if classes.iter().any(|class| class == "exposed") {
        return Err("pick(Beta) under `use demo::consts::*` credited the changed arm".to_string());
    }
    Ok(())
}

/// #19977 review: a tuple scrutinee records no component type, so the
/// unknown-variants rule above would refuse `Some(0)` and `None` under any
/// module glob. A prelude variant in a tuple input keeps the reading a plain
/// `Option` scrutinee gives it; a test-side constant of that position's
/// name is still refused.
#[test]
fn a_prelude_variant_in_a_tuple_input_keeps_its_reading_under_a_module_glob() -> Result<(), String>
{
    let lib = "pub fn reason(value: Option<u32>, count: u32) -> u32 {\n    match (value, count) {\n        (None, _) => 0,\n        (Some(0), 1) => 7,\n        (Some(_), _) => 3,\n    }\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,7 +1,7 @@\n pub fn reason(value: Option<u32>, count: u32) -> u32 {\n     match (value, count) {\n         (None, _) => 0,\n-        (Some(0), 1) => 6,\n+        (Some(0), 1) => 7,\n         (Some(_), _) => 3,\n     }\n }\n";
    let pinned = changed_arm_classes(
        lib,
        diff,
        4,
        "use demo::*;\n\n#[test]\nfn zero_reason() {\n    assert_eq!(reason(Some(0), 1), 7);\n}\n",
    )?;
    let constant = changed_arm_classes(
        lib,
        diff,
        4,
        "use demo::*;\n\n#[allow(non_upper_case_globals)]\nconst Zero: Option<u32> = None;\n\n#[test]\nfn zero_reason() {\n    assert_eq!(reason(Zero, 1), 0);\n}\n",
    )?;
    if pinned.iter().any(|class| class != "exposed")
        || constant.iter().any(|class| class == "exposed")
    {
        return Err(format!(
            "Some(0) under a glob read {pinned:?} (want exposed); a constant read {constant:?}"
        ));
    }
    Ok(())
}

/// #19663: tuple scrutinee `(k, n)` with a changed `(Kind::Beta, _) => 7`
/// arm (line 10). A test-side constant named like the variant, or a name
/// token in the other tuple position, must not credit that arm.
const TUPLE_KIND_LIB: &str = "pub enum Kind {\n    Alpha,\n    Beta,\n    Gamma,\n}\n\npub fn f(k: Kind, n: u32) -> u32 {\n    match (k, n) {\n        (Kind::Alpha, _) => 1,\n        (Kind::Beta, _) => 7,\n        _ => 3,\n    }\n}\n";
const TUPLE_KIND_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,7 +7,7 @@\n pub fn f(k: Kind, n: u32) -> u32 {\n     match (k, n) {\n         (Kind::Alpha, _) => 1,\n-        (Kind::Beta, _) => 6,\n+        (Kind::Beta, _) => 7,\n         _ => 3,\n     }\n }\n";

#[test]
fn a_constant_named_like_a_variant_in_a_tuple_scrutinee_is_not_exposed() -> Result<(), String> {
    for (prelude, body) in [
        (
            "#[allow(non_upper_case_globals)]\nconst Beta: Kind = Kind::Alpha;\n",
            "assert_eq!(f(Beta, 0), 1);",
        ),
        (
            "#[allow(non_upper_case_globals)]\nconst Zebra: Kind = Kind::Alpha;\n",
            "assert_eq!(f(Zebra, 0), 1);",
        ),
        ("", "assert_eq!(f(Kind::Alpha, 0), 1);"),
        (
            "",
            "let Beta = 5;\n    assert_eq!(f(Kind::Alpha, Beta), 1);",
        ),
    ] {
        let test = format!(
            "use demo::f;\nuse demo::Kind;\n{prelude}\n#[test]\nfn picks() {{\n    {body}\n}}\n"
        );
        let classes = changed_arm_classes(TUPLE_KIND_LIB, TUPLE_KIND_DIFF, 10, &test)?;
        if classes.iter().any(|class| class == "exposed") {
            return Err(format!(
                "{body} credited the changed tuple arm: {classes:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_variant_input_in_a_tuple_scrutinee_keeps_its_reading() -> Result<(), String> {
    for test in [
        "use demo::f;\nuse demo::Kind;\n#[test]\nfn picks() {\n    assert_eq!(f(Kind::Beta, 0), 7);\n}\n",
        "use demo::f;\nuse demo::Kind;\n#[test]\nfn picks() {\n    assert_eq!(f(demo::Kind::Beta, 0), 7);\n}\n",
        "use demo::f;\nuse demo::Kind::*;\n#[test]\nfn picks() {\n    assert_eq!(f(Beta, 0), 7);\n}\n",
    ] {
        let classes = changed_arm_classes(TUPLE_KIND_LIB, TUPLE_KIND_DIFF, 10, test)?;
        if classes.iter().any(|class| class != "exposed") {
            return Err(format!("{test} read {classes:?} (want exposed)"));
        }
    }
    Ok(())
}
