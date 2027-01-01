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
        if let Some(dir) = std::path::Path::new(path).parent() {
            std::fs::create_dir_all(scratch.0.join(dir)).map_err(|error| error.to_string())?;
        }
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

/// #20056: a test-side constant spelled as a raw identifier (`const r#Beta`,
/// at the file root or in the test body) binds `Beta` too and shadows the
/// glob-imported variant.
/// The control spells `r#Beta` only as a struct field, which
/// leaves the test's `Beta` the variant, so the changed arm stays `exposed`.
#[test]
fn a_raw_identifier_test_side_constant_is_not_read_as_the_variant() -> Result<(), String> {
    for (prelude, body) in [
        (
            "#[allow(non_upper_case_globals)]\nconst r#Beta: Kind = Kind::Alpha;\n",
            "assert_eq!(pick(Beta), 1);",
        ),
        (
            "",
            "#[allow(non_upper_case_globals)]\n    const r#Beta: Kind = Kind::Alpha;\n    assert_eq!(pick(Beta), 1);",
        ),
    ] {
        let test = kind_test(prelude, body);
        let classes = changed_arm_classes(KIND_LIB, KIND_DIFF, 9, &test)?;
        if classes.iter().any(|class| class == "exposed") {
            return Err(format!("pick(Beta) credited the changed arm:\n{test}"));
        }
    }
    let control = kind_test(
        "#[allow(non_snake_case)]\nstruct Holder {\n    r#Beta: u32,\n}\n",
        "assert_eq!(pick(Beta), 7);",
    );
    let classes = changed_arm_classes(KIND_LIB, KIND_DIFF, 9, &control)?;
    if !classes.iter().any(|class| class == "exposed") {
        return Err(format!(
            "a raw field name dropped the variant reading: {classes:?}"
        ));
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

// ---- #19659: a constant the parent module imports, reached by `use super::*`.

/// A one-file library whose `Kind::Beta => 7` arm changed from `6`, with
/// `items` placed between the enum and the owner. Returns the library text,
/// the diff and the changed arm's line.
fn parent_lib(items: &str) -> (String, String, u64) {
    let mut lines: Vec<String> = vec![
        "pub enum Kind {".into(),
        "    Alpha,".into(),
        "    Beta,".into(),
        "}".into(),
    ];
    lines.extend(items.lines().map(str::to_string));
    lines.extend(
        [
            "pub fn pick(k: Kind) -> u32 {",
            "    match k {",
            "        Kind::Alpha => 1,",
            "        Kind::Beta => 7,",
            "    }",
            "}",
            "#[cfg(test)]",
            "mod tests;",
        ]
        .map(str::to_string),
    );
    let at = lines
        .iter()
        .position(|l| l.contains("Kind::Beta => 7"))
        .unwrap_or(0);
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{0} +1,{0} @@\n",
        lines.len()
    );
    for (index, line) in lines.iter().enumerate() {
        if index == at {
            diff.push_str("-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n");
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    (text, diff, at as u64 + 1)
}

const CONSTS_MOD: &str = "pub mod consts;\n";

/// `src/consts.rs`: the constant lives outside the owner's file.
const CONSTS_FILE: &str = "use super::Kind;\n#[allow(non_upper_case_globals)]\npub const Beta: Kind = Kind::Alpha;\n#[allow(non_upper_case_globals)]\npub const Zed: Kind = Kind::Alpha;\n";

/// The changed arm's classes when `src/tests.rs` calls `pick(Beta)` after
/// `use super::*;` and the parent library holds `items`.
fn parent_classes(items: &str, expected: u32) -> Result<Vec<String>, String> {
    let (lib, diff, line) = parent_lib(items);
    let tests = format!(
        "use super::*;\n\n#[test]\nfn picks() {{\n    assert_eq!(pick(Beta), {expected});\n}}\n"
    );
    changed_arm_classes_with(
        &lib,
        &diff,
        line,
        "",
        &[("src/tests.rs", &tests), ("src/consts.rs", CONSTS_FILE)],
    )
}

fn assert_not_exposed(label: &str, classes: &[String]) -> Result<(), String> {
    if classes.iter().any(|class| class == "exposed") {
        return Err(format!("{label} read {classes:?}; Beta is the constant"));
    }
    Ok(())
}

fn assert_exposed(label: &str, classes: &[String]) -> Result<(), String> {
    if classes.iter().any(|class| class != "exposed") {
        return Err(format!("{label} read {classes:?}; want exposed"));
    }
    Ok(())
}

/// The issue's shape: the parent imports the constant explicitly.
#[test]
fn a_constant_imported_by_the_parent_is_not_read_as_the_variant() -> Result<(), String> {
    for (label, import) in [
        ("explicit", "use consts::Beta;"),
        ("pub use", "pub use consts::Beta;"),
        ("pub(crate) use", "pub(crate) use consts::Beta;"),
        ("crate path", "use crate::consts::Beta;"),
        ("brace list", "use consts::{Beta};"),
        ("alias", "use consts::Beta as Beta;"),
    ] {
        let items = format!("{CONSTS_MOD}{import}\n");
        assert_not_exposed(label, &parent_classes(&items, 1)?)?;
    }
    Ok(())
}

/// An alias binding the input's name, and a module glob of the constants.
#[test]
fn an_aliased_or_glob_imported_parent_constant_is_not_read_as_the_variant() -> Result<(), String> {
    let alias = "pub mod consts;\nuse consts::Zed as Beta;\n";
    assert_not_exposed("alias of another name", &parent_classes(alias, 1)?)?;
    let glob = format!("{CONSTS_MOD}use consts::*;\n");
    assert_not_exposed("module glob", &parent_classes(&glob, 1)?)
}

/// The import sits in a non-root module whose `tests` file is mounted there.
#[test]
fn a_constant_imported_by_a_non_root_parent_is_not_read_as_the_variant() -> Result<(), String> {
    let lib = "pub mod consts {\n    use super::kind::Kind;\n    #[allow(non_upper_case_globals)]\n    pub const Beta: Kind = Kind::Alpha;\n}\npub mod kind;\n";
    let kind = "use crate::consts::Beta;\n\npub enum Kind {\n    Alpha,\n    Beta,\n}\n\npub fn pick(k: Kind) -> u32 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 7,\n    }\n}\n#[cfg(test)]\nmod tests;\n";
    let kind_diff = "diff --git a/src/kind.rs b/src/kind.rs\n--- a/src/kind.rs\n+++ b/src/kind.rs\n@@ -9,5 +9,5 @@\n     match k {\n         Kind::Alpha => 1,\n-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n     }\n }\n";
    let tests = "use super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 1);\n}\n";
    let classes = changed_arm_classes_with(
        lib,
        kind_diff,
        11,
        "",
        &[("src/kind.rs", kind), ("src/kind/tests.rs", tests)],
    )?;
    assert_not_exposed("non-root parent", &classes)
}

/// `pub use consts::Beta` in a parent that is not the owner's file.
#[test]
fn a_constant_re_exported_by_a_foreign_parent_is_not_read_as_the_variant() -> Result<(), String> {
    let lib = "pub mod consts {\n    use super::kind::Kind;\n    #[allow(non_upper_case_globals)]\n    pub const Beta: Kind = Kind::Alpha;\n}\npub mod outer;\n";
    let outer = "pub use crate::consts::Beta;\npub mod kind;\n";
    let kind = "pub enum Kind {\n    Alpha,\n    Beta,\n}\n\npub fn pick(k: Kind) -> u32 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 7,\n    }\n}\n#[cfg(test)]\nmod tests;\n";
    let diff = "diff --git a/src/outer/kind.rs b/src/outer/kind.rs\n--- a/src/outer/kind.rs\n+++ b/src/outer/kind.rs\n@@ -7,5 +7,5 @@\n     match k {\n         Kind::Alpha => 1,\n-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n     }\n }\n";
    // `tests` here globs `outer::kind`'s parent through `super::super::*`.
    let tests = "use super::super::*;\nuse super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 1);\n}\n";
    let classes = changed_arm_classes_with(
        lib,
        diff,
        9,
        "",
        &[
            ("src/outer.rs", outer),
            ("src/outer/kind.rs", kind),
            ("src/outer/kind/tests.rs", tests),
        ],
    )?;
    assert_not_exposed("foreign parent re-export", &classes)
}

/// An inline `mod tests { use super::*; }` reads the module holding it.
#[test]
fn an_inline_test_module_sees_its_parents_constant_import() -> Result<(), String> {
    let (lib, diff, line) = parent_lib(&format!("{CONSTS_MOD}use consts::Beta;\n"));
    let lib = lib.replace(
        "#[cfg(test)]\nmod tests;\n",
        "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn picks() {\n        assert_eq!(pick(Beta), 1);\n    }\n}\n",
    );
    let diff = diff.replace(
        " #[cfg(test)]\n mod tests;\n",
        " #[cfg(test)]\n mod tests {\n     use super::*;\n \n     #[test]\n     fn picks() {\n         assert_eq!(pick(Beta), 1);\n     }\n }\n",
    );
    // The hunk counts the longer file.
    let total = lib.lines().count();
    let diff = diff.replacen(
        &diff[diff.find("@@").unwrap_or(0)..diff.find(" @@").map_or(0, |at| at + 3)],
        &format!("@@ -1,{total} +1,{total} @@"),
        1,
    );
    let classes =
        changed_arm_classes_with(&lib, &diff, line, "", &[("src/consts.rs", CONSTS_FILE)])?;
    assert_not_exposed("inline tests", &classes)
}

/// Controls: a discriminating test keeps `exposed` when the parent brings the
/// variant in, or a constant of that name sits where `super::*` cannot see it.
#[test]
fn a_parent_that_imports_the_variant_keeps_its_reading() -> Result<(), String> {
    for (label, import) in [
        ("enum glob", "use Kind::*;"),
        ("self enum glob", "use self::Kind::*;"),
        ("pub use brace list", "pub use self::Kind::{Alpha, Beta};"),
        ("explicit variant", "use Kind::Beta;"),
    ] {
        let items = format!("{CONSTS_MOD}{import}\n");
        assert_exposed(label, &parent_classes(&items, 7)?)?;
    }
    // The constants module is declared but never imported.
    assert_exposed(
        "sibling constant not imported",
        &parent_classes(&format!("{CONSTS_MOD}use Kind::*;\n"), 7)?,
    )?;
    assert_exposed(
        "no import at all",
        &parent_classes(&format!("{CONSTS_MOD}use Kind::Beta;\n"), 7)?,
    )
}

/// The follow-up shape: a variant glob in a sibling scope is not in scope for
/// the test, so it must not exempt `use demo::consts::*`.
#[test]
fn a_variant_glob_in_a_sibling_scope_does_not_exempt_a_constant_glob() -> Result<(), String> {
    let lib = format!(
        "pub use inner::Kind;\npub mod inner {{\n    pub enum Kind {{\n        Alpha,\n        Beta,\n    }}\n}}\n{CONSTS_MOD_PUB}pub fn pick(k: Kind) -> u32 {{\n    match k {{\n        Kind::Alpha => 1,\n        Kind::Beta => 7,\n    }}\n}}\n"
    );
    let at = lib
        .lines()
        .position(|l| l.contains("Kind::Beta => 7"))
        .unwrap_or(0);
    let total = lib.lines().count();
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{total} +1,{total} @@\n"
    );
    for (index, line) in lib.lines().enumerate() {
        if index == at {
            diff.push_str("-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n");
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    let line = at as u64 + 1;
    let sibling = "use demo::pick;\nuse demo::consts::*;\nmod m {\n    use demo::Kind::*;\n}\n\n#[test]\nfn a() {\n    assert_eq!(pick(Beta), 1);\n}\n";
    assert_not_exposed(
        "sibling-scope glob",
        &changed_arm_classes(&lib, &diff, line, sibling)?,
    )?;
    // The same glob in the test's own scope still exempts the constant glob
    // (both globs naming `Beta` would not compile, so `Beta` is the variant).
    let own = "use demo::pick;\nuse demo::consts::*;\nuse demo::Kind::*;\n\n#[test]\nfn a() {\n    assert_eq!(pick(Beta), 7);\n}\n";
    assert_exposed(
        "own-scope glob",
        &changed_arm_classes(&lib, &diff, line, own)?,
    )
}

const CONSTS_MOD_PUB: &str = "pub mod consts {\n    use super::Kind;\n    #[allow(non_upper_case_globals)]\n    pub const Beta: Kind = Kind::Alpha;\n}\n";

/// A constant the mounting parent declares itself (not the owner's test file).
#[test]
fn a_constant_declared_by_the_parent_is_not_read_as_the_variant() -> Result<(), String> {
    let items = "#[allow(non_upper_case_globals)]\nconst Beta: Kind = Kind::Alpha;\n";
    assert_not_exposed("parent const", &parent_classes(items, 1)?)
}

/// #19659 review: a standard-library glob in the mounted parent
/// (`use std::collections::*;`) cannot rebind a variant's name, so a variant
/// that reaches the tests through the parent's own `use super::*` keeps its
/// reading.
#[test]
fn a_standard_library_glob_in_the_parent_keeps_the_variant_reading() -> Result<(), String> {
    let lib = "use Kind::*;\n\npub enum Kind {\n    Alpha,\n    Beta,\n}\n\npub fn pick(k: Kind) -> u32 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 7,\n    }\n}\nmod a;\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -9,5 +9,5 @@\n     match k {\n         Kind::Alpha => 1,\n-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n     }\n }\n";
    let a = "use std::collections::*;\nuse super::*;\n#[cfg(test)]\nmod tests;\n";
    let tests = "use super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 7);\n}\n";
    let classes = changed_arm_classes_with(
        lib,
        diff,
        11,
        "",
        &[("src/a.rs", a), ("src/a/tests.rs", tests)],
    )?;
    if classes.iter().any(|class| class != "exposed") {
        return Err(format!(
            "std glob in the parent read {classes:?} (want exposed)"
        ));
    }
    Ok(())
}

/// #19659 review: `r#Beta` binds the same name as `Beta`, in an import, a
/// rename and a declaration alike.
#[test]
fn a_raw_identifier_in_the_parent_binds_the_same_name() -> Result<(), String> {
    for (label, items) in [
        (
            "raw rename",
            format!("{CONSTS_MOD}use consts::Zed as r#Beta;\n"),
        ),
        ("raw import", format!("{CONSTS_MOD}use consts::r#Beta;\n")),
        (
            "raw const",
            "#[allow(non_upper_case_globals)]\nconst r#Beta: Kind = Kind::Alpha;\n".to_string(),
        ),
    ] {
        assert_not_exposed(label, &parent_classes(&items, 1)?)?;
    }
    Ok(())
}

/// #19659 review: a parent that declares its own `mod std;` (or renames a
/// module to `alloc`) makes `use std::*;` a workspace glob, which can bring a
/// constant of the variant's name.
#[test]
fn a_workspace_module_named_like_the_standard_library_is_not_exempt() -> Result<(), String> {
    let lib = "pub enum Kind {\n    Alpha,\n    Beta,\n}\n\npub fn pick(k: Kind) -> u32 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 7,\n    }\n}\nmod a;\npub mod consts;\npub mod h;\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,5 +7,5 @@\n     match k {\n         Kind::Alpha => 1,\n-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n     }\n }\n";
    let tests = "use super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 1);\n}\n";
    let local =
        "#[allow(non_upper_case_globals)]\npub const Beta: crate::Kind = crate::Kind::Alpha;\n";
    for (label, a) in [
        (
            "mod std",
            "use crate::{pick, Kind};\nmod std;\nuse std::*;\n#[cfg(test)]\nmod tests;\n",
        ),
        (
            "self import of a module named alloc",
            "use crate::{pick, Kind};\nuse crate::h::alloc::{self};\nuse alloc::*;\n#[cfg(test)]\nmod tests;\n",
        ),
        (
            "renamed to alloc",
            "use crate::{pick, Kind};\nuse crate::consts as alloc;\nuse alloc::*;\n#[cfg(test)]\nmod tests;\n",
        ),
    ] {
        let classes = changed_arm_classes_with(
            lib,
            diff,
            9,
            "",
            &[
                ("src/a.rs", a),
                ("src/a/std.rs", local),
                ("src/a/tests.rs", tests),
                ("src/consts.rs", CONSTS_FILE),
                ("src/h.rs", "pub mod alloc;\n"),
                ("src/h/alloc.rs", local),
            ],
        )?;
        assert_not_exposed(label, &classes)?;
    }
    Ok(())
}

/// The same inline parent in a file that is no crate root (`src/feature.rs`):
/// its `mod outer { mod tests; }` mounts `src/feature/outer/tests.rs`, below the
/// file's own stem directory, not `src/outer/tests.rs`.
fn stem_file_inline_parent_classes(import: &str, expected: u32) -> Result<Vec<String>, String> {
    let lib = "pub mod consts;\npub mod feature;\n";
    let consts = "use crate::feature::outer::Kind;\n#[allow(non_upper_case_globals)]\npub const Beta: Kind = Kind::Alpha;\n";
    let owner = |value: u32| {
        format!(
            "pub mod outer {{\n    {import}\n    pub enum Kind {{\n        Alpha,\n        Beta,\n    }}\n    pub fn pick(k: Kind) -> u32 {{\n        match k {{\n            Kind::Alpha => 1,\n            Kind::Beta => {value},\n        }}\n    }}\n    #[cfg(test)]\n    mod tests;\n}}\n"
        )
    };
    let feature = owner(7);
    let changed = "            Kind::Beta => 7,";
    let line = feature
        .lines()
        .position(|text| text == changed)
        .ok_or("the changed arm is not in the source")? as u64
        + 1;
    let diff = format!(
        "diff --git a/src/feature.rs b/src/feature.rs\n--- a/src/feature.rs\n+++ b/src/feature.rs\n@@ -{line},1 +{line},1 @@\n-            Kind::Beta => 6,\n+{changed}\n"
    );
    let tests = format!(
        "use super::*;\n\n#[test]\nfn picks() {{\n    assert_eq!(pick(Beta), {expected});\n}}\n"
    );
    changed_arm_classes_with(
        lib,
        &diff,
        line,
        "",
        &[
            ("src/consts.rs", consts),
            ("src/feature.rs", &feature),
            ("src/feature/outer/tests.rs", &tests),
        ],
    )
}

#[test]
fn a_constant_imported_by_an_inline_parent_of_a_stem_file_is_not_read_as_the_variant()
-> Result<(), String> {
    assert_not_exposed(
        "inline parent in a stem file",
        &stem_file_inline_parent_classes("use crate::consts::Beta;", 1)?,
    )
}

#[test]
fn a_variant_imported_by_an_inline_parent_of_a_stem_file_keeps_its_reading() -> Result<(), String> {
    assert_exposed(
        "inline parent variant in a stem file",
        &stem_file_inline_parent_classes("use self::Kind::*;", 7)?,
    )
}

/// Blocker on #20055: the parent module is inline in the owner's file
/// (`pub mod outer { ... }` in `src/lib.rs`), so the file root does not hold
/// its `use crate::consts::Beta;`. The mounted test file's `super::*` names
/// `outer`, whose constant import must not be read as the variant.
fn inline_parent_classes(import: &str, expected: u32) -> Result<Vec<String>, String> {
    let import_line = format!("    {import}");
    let lines = [
        "pub mod consts;",
        "pub mod outer {",
        import_line.as_str(),
        "    pub enum Kind {",
        "        Alpha,",
        "        Beta,",
        "    }",
        "    pub fn pick(k: Kind) -> u32 {",
        "        match k {",
        "            Kind::Alpha => 1,",
        "            Kind::Beta => 7,",
        "        }",
        "    }",
        "    #[cfg(test)]",
        "    mod tests;",
        "}",
    ];
    let lib = lines.join("\n") + "\n";
    let at = lines
        .iter()
        .position(|line| line.contains("Kind::Beta => 7"))
        .unwrap_or(0);
    let total = lines.len();
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{total} +1,{total} @@\n"
    );
    for (index, line) in lines.iter().enumerate() {
        if index == at {
            diff.push_str("-            Kind::Beta => 6,\n+            Kind::Beta => 7,\n");
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    let consts = "use super::outer::Kind;\n#[allow(non_upper_case_globals)]\npub const Beta: Kind = Kind::Alpha;\n";
    let tests = format!(
        "use super::*;\n\n#[test]\nfn picks() {{\n    assert_eq!(pick(Beta), {expected});\n}}\n"
    );
    changed_arm_classes_with(
        &lib,
        &diff,
        at as u64 + 1,
        "",
        &[("src/consts.rs", consts), ("src/outer/tests.rs", &tests)],
    )
}

#[test]
fn a_constant_imported_by_an_inline_parent_is_not_read_as_the_variant() -> Result<(), String> {
    assert_not_exposed(
        "inline parent",
        &inline_parent_classes("use crate::consts::Beta;", 1)?,
    )
}

#[test]
fn a_variant_imported_by_an_inline_parent_keeps_its_reading() -> Result<(), String> {
    assert_exposed(
        "inline parent variant",
        &inline_parent_classes("use self::Kind::*;", 7)?,
    )
}

/// One inline `outer` module text holding `import`, its own `Kind`/`pick`
/// and a mounted `mod tests;`, as a crate-root body.
fn inline_outer_root(import: &str) -> String {
    format!(
        "pub mod consts;\npub mod outer {{\n    {import}\n    pub enum Kind {{\n        Alpha,\n        Beta,\n    }}\n    pub fn pick(k: Kind) -> u32 {{\n        match k {{\n            Kind::Alpha => 1,\n            Kind::Beta => 7,\n        }}\n    }}\n    #[cfg(test)]\n    mod tests;\n}}\n"
    )
}

/// The changed arm's classes when both `src/lib.rs` and `src/main.rs`
/// declare the inline `outer` layout above (so both name
/// `src/outer/tests.rs`), with the given import in each root's `outer`.
fn duplicate_inline_parent_classes(
    lib_import: &str,
    main_import: &str,
    expected: u32,
) -> Result<Vec<String>, String> {
    let lib = inline_outer_root(lib_import);
    let at = lib
        .lines()
        .position(|line| line.contains("Kind::Beta => 7"))
        .unwrap_or(0);
    let total = lib.lines().count();
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{total} +1,{total} @@\n"
    );
    for (index, line) in lib.lines().enumerate() {
        if index == at {
            diff.push_str("-            Kind::Beta => 6,\n+            Kind::Beta => 7,\n");
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    // The other root declares the same layout and a binding for the name,
    // but no second `pick`: the changed owner lives only in the library.
    let main_kind = if main_import.contains("Kind") {
        "    pub enum Kind {\n        Alpha,\n        Beta,\n    }\n"
    } else {
        ""
    };
    let main = format!(
        "pub mod consts;\npub mod outer {{\n    {main_import}\n{main_kind}    #[cfg(test)]\n    mod tests;\n}}\nfn main() {{}}\n"
    );
    let consts = "use super::outer::Kind;\n#[allow(non_upper_case_globals)]\npub const Beta: Kind = Kind::Alpha;\n";
    let tests = format!(
        "use super::*;\n\n#[test]\nfn picks() {{\n    assert_eq!(pick(Beta), {expected});\n}}\n"
    );
    changed_arm_classes_with(
        &lib,
        &diff,
        at as u64 + 1,
        "",
        &[
            ("src/consts.rs", consts),
            ("src/main.rs", &main),
            ("src/outer/tests.rs", &tests),
        ],
    )
}

/// #20074: the same inline layout under both the `lib.rs` and `main.rs`
/// roots, with differing parent scopes, establishes no single parent.
/// A parent-bound constant in the library root must not read `exposed`
/// through the other root's layout, and a constant in the other root
/// must not be credited against a variant test in the library either:
/// ambiguous duplicate layouts do not credit the bare input as the
/// variant. On the base both shapes read `exposed`.
#[test]
fn a_duplicate_lib_main_inline_layout_does_not_credit_the_variant() -> Result<(), String> {
    assert_not_exposed(
        "duplicate lib/main, library parent binds the constant",
        &duplicate_inline_parent_classes("use crate::consts::Beta;", "use self::Kind::*;", 1)?,
    )?;
    assert_not_exposed(
        "duplicate lib/main, other root binds the constant",
        &duplicate_inline_parent_classes("use self::Kind::*;", "use crate::consts::Beta;", 7)?,
    )
}

/// #20074 control: the same duplicate layout whose immediate parent
/// scopes agree keeps that parent's reading, and a single-root layout
/// keeps `exposed` for a variant input (the existing inline-parent
/// variant test covers the single-root case too).
#[test]
fn an_agreeing_duplicate_lib_main_inline_layout_keeps_its_reading() -> Result<(), String> {
    assert_exposed(
        "agreeing duplicate lib/main, variant parent",
        &duplicate_inline_parent_classes("use self::Kind::*;", "use self::Kind::*;", 7)?,
    )?;
    assert_not_exposed(
        "agreeing duplicate lib/main, constant parent",
        &duplicate_inline_parent_classes(
            "use crate::consts::Beta;",
            "use crate::consts::Beta;",
            1,
        )?,
    )
}

/// #20074 review probe: duplicate roots whose immediate `outer` scopes
/// agree but whose crate-root scopes differ. `outer` globs `super::*`, so
/// the root scope is on the binding chain; only the binary root binds
/// `Beta` there. No single parent chain is established, so the bare input
/// must not be credited as the variant.
#[test]
fn a_duplicate_layout_with_differing_ancestor_scopes_does_not_credit() -> Result<(), String> {
    let outer = "    use super::*;\n    pub enum Kind {\n        Alpha,\n        Beta,\n    }\n";
    let lib = format!(
        "pub mod consts;\npub mod outer {{\n{outer}    pub fn pick(k: Kind) -> u32 {{\n        match k {{\n            Kind::Alpha => 1,\n            Kind::Beta => 7,\n        }}\n    }}\n    #[cfg(test)]\n    mod tests;\n}}\n"
    );
    let at = lib
        .lines()
        .position(|line| line.contains("Kind::Beta => 7"))
        .unwrap_or(0);
    let total = lib.lines().count();
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{total} +1,{total} @@\n"
    );
    for (index, line) in lib.lines().enumerate() {
        if index == at {
            diff.push_str("-            Kind::Beta => 6,\n+            Kind::Beta => 7,\n");
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    let main = format!(
        "use crate::consts::Beta;\npub mod consts;\npub mod outer {{\n{outer}    #[cfg(test)]\n    mod tests;\n}}\nfn main() {{}}\n"
    );
    let consts = "use super::outer::Kind;\n#[allow(non_upper_case_globals)]\npub const Beta: Kind = Kind::Alpha;\n";
    let tests = "use super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 1);\n}\n";
    let classes = changed_arm_classes_with(
        &lib,
        &diff,
        at as u64 + 1,
        "",
        &[
            ("src/consts.rs", consts),
            ("src/main.rs", &main),
            ("src/outer/tests.rs", tests),
        ],
    )?;
    assert_not_exposed("duplicate layout, differing ancestor scopes", &classes)
}

/// #20074: an inline parent whose mounted declaration is spelled in a way
/// the old text scan missed. `decl` replaces the `mod tests;` line inside
/// `pub mod outer`, and the test file is written at `test_path`.
fn inline_mounted_classes(
    decl: &[&str],
    test_path: &str,
    import: &str,
    expected: u32,
) -> Result<Vec<String>, String> {
    let mut lines: Vec<String> = vec![
        "pub mod consts;".into(),
        "pub mod outer {".into(),
        format!("    {import}"),
        "    pub enum Kind {".into(),
        "        Alpha,".into(),
        "        Beta,".into(),
        "    }".into(),
        "    pub fn pick(k: Kind) -> u32 {".into(),
        "        match k {".into(),
        "            Kind::Alpha => 1,".into(),
        "            Kind::Beta => 7,".into(),
        "        }".into(),
        "    }".into(),
        "    #[cfg(test)]".into(),
    ];
    lines.extend(decl.iter().map(|line| format!("    {line}")));
    lines.push("}".into());
    let lib = lines.join("\n") + "\n";
    let at = lines
        .iter()
        .position(|line| line.contains("Kind::Beta => 7"))
        .unwrap_or(0);
    let total = lines.len();
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{total} +1,{total} @@\n"
    );
    for (index, line) in lines.iter().enumerate() {
        if index == at {
            diff.push_str("-            Kind::Beta => 6,\n+            Kind::Beta => 7,\n");
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    let consts = "use super::outer::Kind;\n#[allow(non_upper_case_globals)]\npub const Beta: Kind = Kind::Alpha;\n";
    let tests = format!(
        "use super::*;\n\n#[test]\nfn picks() {{\n    assert_eq!(pick(Beta), {expected});\n}}\n"
    );
    changed_arm_classes_with(
        &lib,
        &diff,
        at as u64 + 1,
        "",
        &[("src/consts.rs", consts), (test_path, &tests)],
    )
}

#[test]
fn a_doc_comment_mentioning_path_does_not_hide_an_inline_parent() -> Result<(), String> {
    assert_not_exposed(
        "doc-comment path mention",
        &inline_mounted_classes(
            &["/// Mounted via #[path = \"zz.rs\"] in docs.", "mod tests;"],
            "src/outer/tests.rs",
            "use crate::consts::Beta;",
            1,
        )?,
    )
}

#[test]
fn a_path_remapped_inline_parent_is_found_by_its_declaration_name() -> Result<(), String> {
    assert_not_exposed(
        "path-remapped tests file",
        &inline_mounted_classes(
            &["#[path = \"tz.rs\"] mod tests;"],
            "src/outer/tz.rs",
            "use crate::consts::Beta;",
            1,
        )?,
    )?;
    // Control: the same remap with a variant import keeps `exposed`.
    assert_exposed(
        "path-remapped variant control",
        &inline_mounted_classes(
            &["#[path = \"tz.rs\"] mod tests;"],
            "src/outer/tz.rs",
            "use self::Kind::*;",
            7,
        )?,
    )
}

#[test]
fn a_raw_named_inline_parent_declaration_is_found() -> Result<(), String> {
    assert_not_exposed(
        "raw-named tests declaration",
        &inline_mounted_classes(
            &["mod r#tests;"],
            "src/outer/tests.rs",
            "use crate::consts::Beta;",
            1,
        )?,
    )
}

#[test]
fn a_raw_string_path_inline_parent_is_found() -> Result<(), String> {
    assert_not_exposed(
        "raw-string path remap",
        &inline_mounted_classes(
            &["#[path = r\"tz.rs\"] mod tests;"],
            "src/outer/tz.rs",
            "use crate::consts::Beta;",
            1,
        )?,
    )
}

#[test]
fn an_other_name_path_decoy_does_not_hide_the_own_parent() -> Result<(), String> {
    // The real mount is `mod tests;` inside `outer`; an unrelated
    // `#[path]` declaration of another name whose literal would name the
    // same file from the declaring file's parent must not make it
    // ambiguous.
    let lib = "pub mod consts;\npub mod outer {\n    use crate::consts::Beta;\n    pub enum Kind {\n        Alpha,\n        Beta,\n    }\n    pub fn pick(k: Kind) -> u32 {\n        match k {\n            Kind::Alpha => 1,\n            Kind::Beta => 7,\n        }\n    }\n    #[cfg(test)]\n    mod tests;\n}\nmod other {\n    #[path = \"outer/tests.rs\"]\n    mod helper;\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -9,5 +9,5 @@\n         match k {\n            Kind::Alpha => 1,\n-            Kind::Beta => 6,\n+            Kind::Beta => 7,\n        }\n    }\n";
    let consts = "use super::outer::Kind;\n#[allow(non_upper_case_globals)]\npub const Beta: Kind = Kind::Alpha;\n";
    let tests = "use super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 1);\n}\n";
    let classes = changed_arm_classes_with(
        lib,
        diff,
        11,
        "",
        &[
            ("src/consts.rs", consts),
            ("src/outer/tests.rs", tests),
            ("src/other/outer/tests.rs", "pub fn h() {}\n"),
        ],
    )?;
    assert_not_exposed("other-name path decoy", &classes)
}

/// #20074: the inline parent lives in a binary crate root
/// (`src/bin/tool.rs`). Rust resolves its inline modules from `src/bin/`,
/// not from a `tool/` stem directory, so the mounted test file is
/// `src/bin/outer/tests.rs` and its `super::*` names `outer` there.
fn bin_inline_parent_classes(
    import: &str,
    expected: u32,
    decoy: Option<&str>,
) -> Result<Vec<String>, String> {
    let import_line = format!("    {import}");
    let tool_lines = [
        "pub mod outer {",
        import_line.as_str(),
        "    pub enum Kind {",
        "        Alpha,",
        "        Beta,",
        "    }",
        "    pub fn pick(k: Kind) -> u32 {",
        "        match k {",
        "            Kind::Alpha => 1,",
        "            Kind::Beta => 7,",
        "        }",
        "    }",
        "    #[cfg(test)]",
        "    mod tests;",
        "}",
        "pub mod consts;",
        "fn main() {}",
    ];
    let tool_refs: Vec<&str> = tool_lines.to_vec();
    let tool = tool_refs.join("\n") + "\n";
    let at = tool_refs
        .iter()
        .position(|line| line.contains("Kind::Beta => 7"))
        .unwrap_or(0);
    let total = tool_refs.len();
    let mut diff = format!(
        "diff --git a/src/bin/tool.rs b/src/bin/tool.rs\n--- a/src/bin/tool.rs\n+++ b/src/bin/tool.rs\n@@ -1,{total} +1,{total} @@\n"
    );
    for (index, line) in tool_refs.iter().enumerate() {
        if index == at {
            diff.push_str("-            Kind::Beta => 6,\n+            Kind::Beta => 7,\n");
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    let consts = "use crate::outer::Kind;\n#[allow(non_upper_case_globals)]\npub const Beta: Kind = Kind::Alpha;\n";
    let tests = format!(
        "use super::*;\n\n#[test]\nfn picks() {{\n    assert_eq!(pick(Beta), {expected});\n}}\n"
    );
    let mut extra: Vec<(&str, &str)> = vec![
        ("src/bin/tool.rs", &tool),
        ("src/bin/consts.rs", consts),
        ("src/bin/outer/tests.rs", &tests),
    ];
    if let Some(decoy_source) = decoy {
        extra.push(("src/bin/other.rs", decoy_source));
    }
    changed_arm_classes_with("pub fn unused() {}\n", &diff, at as u64 + 1, "", &extra)
}

#[test]
fn a_constant_imported_by_a_bin_root_inline_parent_is_not_read_as_the_variant() -> Result<(), String>
{
    assert_not_exposed(
        "bin root inline parent",
        &bin_inline_parent_classes("use crate::consts::Beta;", 1, None)?,
    )
}

#[test]
fn a_variant_imported_by_a_bin_root_inline_parent_keeps_its_reading() -> Result<(), String> {
    assert_exposed(
        "bin root inline parent variant",
        &bin_inline_parent_classes("use self::Kind::*;", 7, None)?,
    )
}

/// Two binary roots in the same `src/bin/` directory declare the same inline
/// layout, so the search cannot tell which root's `outer` the shared test
/// file names. As for `lib.rs` and `main.rs`, differing parent scopes do not
/// credit the bare input as the variant, and agreeing ones keep the reading.
#[test]
fn a_second_bin_root_with_the_same_inline_layout_follows_the_duplicate_rule() -> Result<(), String>
{
    let other_root = |import: &str| {
        format!(
            "pub mod outer {{\n    {import}\n    pub enum Kind {{\n        Alpha,\n        Beta,\n    }}\n    #[cfg(test)]\n    mod tests;\n}}\npub mod consts;\nfn main() {{}}\n"
        )
    };
    assert_not_exposed(
        "second bin root, differing parent scopes",
        &bin_inline_parent_classes(
            "use self::Kind::*;",
            7,
            Some(&other_root("use crate::consts::Beta;")),
        )?,
    )?;
    assert_exposed(
        "second bin root, agreeing parent scopes",
        &bin_inline_parent_classes(
            "use self::Kind::*;",
            7,
            Some(&other_root("use self::Kind::*;")),
        )?,
    )
}

/// #19659 review: importing the library root itself (`use ::core;`) does not
/// rebind it, so a glob rooted there stays exempt.
#[test]
fn importing_the_library_root_itself_keeps_the_exemption() -> Result<(), String> {
    let lib = "use Kind::*;\n\npub enum Kind {\n    Alpha,\n    Beta,\n}\n\npub fn pick(k: Kind) -> u32 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 7,\n    }\n}\nmod a;\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -9,5 +9,5 @@\n     match k {\n         Kind::Alpha => 1,\n-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n     }\n }\n";
    let a = "use ::core;\nuse core::fmt::*;\nuse super::*;\n#[cfg(test)]\nmod tests;\n";
    let tests = "use super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 7);\n}\n";
    let classes = changed_arm_classes_with(
        lib,
        diff,
        11,
        "",
        &[("src/a.rs", a), ("src/a/tests.rs", tests)],
    )?;
    assert_exposed("library root import", &classes)
}

/// #20056 item 3: a macro the established parent (`src/a.rs`, neither the owner's
/// file nor the test file) defines and invokes at module level may
/// generate the constant, or the import of it, so the bare input is not read
/// as the variant. A macro that is only defined, or a different macro that
/// is invoked instead, keeps the reading.
#[test]
fn a_macro_generated_parent_binding_is_not_read_as_the_variant() -> Result<(), String> {
    let lib = "use Kind::*;\n\npub enum Kind {\n    Alpha,\n    Beta,\n}\n\npub fn pick(k: Kind) -> u32 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 7,\n    }\n}\nmod a;\npub mod consts;\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -9,5 +9,5 @@\n     match k {\n         Kind::Alpha => 1,\n-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n     }\n }\n";
    let constant_test =
        "use super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 1);\n}\n";
    for (label, a) in [
        (
            "macro generates the constant",
            "use super::*;\nmacro_rules! d {\n    () => {\n        #[allow(non_upper_case_globals)]\n        pub const Beta: Kind = Kind::Alpha;\n    };\n}\nd!();\n#[cfg(test)]\nmod tests;\n",
        ),
        (
            "macro generates the import",
            "use super::*;\nmacro_rules! d {\n    () => {\n        pub use super::consts::Beta;\n    };\n}\nd!();\n#[cfg(test)]\nmod tests;\n",
        ),
        (
            "macro invoked through a path",
            "use super::*;\nmacro_rules! d {\n    () => {\n        #[allow(non_upper_case_globals)]\n        pub const Beta: Kind = Kind::Alpha;\n    };\n}\nself::d!();\n#[cfg(test)]\nmod tests;\n",
        ),
    ] {
        let classes = changed_arm_classes_with(
            lib,
            diff,
            11,
            "",
            &[
                ("src/a.rs", a),
                ("src/a/tests.rs", constant_test),
                ("src/consts.rs", CONSTS_FILE),
            ],
        )?;
        assert_not_exposed(label, &classes)?;
    }
    // Control: the same macro, defined in the parent but never invoked,
    // generates nothing, so the variant input keeps its reading.
    let defined_only = "use super::*;\nmacro_rules! d {\n    () => {\n        #[allow(non_upper_case_globals)]\n        pub const Beta: Kind = Kind::Alpha;\n    };\n}\n#[cfg(test)]\nmod tests;\n";
    let variant_test =
        "use super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 7);\n}\n";
    let classes = changed_arm_classes_with(
        lib,
        diff,
        11,
        "",
        &[
            ("src/a.rs", defined_only),
            ("src/a/tests.rs", variant_test),
            ("src/consts.rs", CONSTS_FILE),
        ],
    )?;
    assert_exposed("defined but uninvoked macro", &classes)?;
    // Control: the parent defines `d` but invokes a different macro, so the
    // defined macro expands nothing here and the reading also stands.
    let other_invoked = "use super::*;\nmacro_rules! d {\n    () => {\n        #[allow(non_upper_case_globals)]\n        pub const Beta: Kind = Kind::Alpha;\n    };\n}\nother!();\n#[cfg(test)]\nmod tests;\n";
    let classes = changed_arm_classes_with(
        lib,
        diff,
        11,
        "",
        &[
            ("src/a.rs", other_invoked),
            ("src/a/tests.rs", variant_test),
            ("src/consts.rs", CONSTS_FILE),
        ],
    )?;
    assert_exposed("defined macro, different macro invoked", &classes)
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

/// #19663 review: a test file that declares its own `Kind` (here a struct
/// with an associated constant) may bind `Kind::Beta` to that constant, so
/// a qualified tuple component input keeps no credit there - the same
/// rebinding distrust a plain scrutinee applies (#7620). The genuine
/// controls above keep `exposed`.
#[test]
fn a_shadow_type_named_like_the_component_type_is_not_exposed() -> Result<(), String> {
    let test = "use demo::f;\nstruct Kind;\nimpl Kind {\n    const Beta: demo::Kind = demo::Kind::Alpha;\n}\n#[test]\nfn picks() {\n    assert_eq!(f(Kind::Beta, 0), 1);\n}\n";
    let classes = changed_arm_classes(TUPLE_KIND_LIB, TUPLE_KIND_DIFF, 10, test)?;
    if classes.iter().any(|class| class == "exposed") {
        return Err(format!(
            "a shadowed Kind::Beta credited the changed tuple arm: {classes:?}"
        ));
    }
    Ok(())
}

/// #19663 review: a component parameter whose type is written qualified
/// (`k: remote::Kind`) records no component type, as a plain scrutinee of
/// that type does, so a qualified input at that position keeps the
/// untyped reading even when the owner file declares a same-named enum.
const QUALIFIED_COMPONENT_LIB: &str = "pub mod remote {\n    pub enum Kind {\n        Alpha,\n        Beta,\n    }\n}\npub enum Kind {\n    Alpha,\n    Beta,\n}\npub fn f(k: remote::Kind, n: u32) -> u32 {\n    match (k, n) {\n        (remote::Kind::Alpha, _) => 1,\n        (remote::Kind::Beta, _) => 7,\n        _ => 3,\n    }\n}\n";
const QUALIFIED_COMPONENT_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -11,7 +11,7 @@\n pub fn f(k: remote::Kind, n: u32) -> u32 {\n     match (k, n) {\n         (remote::Kind::Alpha, _) => 1,\n-        (remote::Kind::Beta, _) => 6,\n+        (remote::Kind::Beta, _) => 7,\n         _ => 3,\n     }\n }\n";

#[test]
fn a_qualified_component_type_keeps_the_untyped_reading() -> Result<(), String> {
    for test in [
        "use demo::f;\n#[test]\nfn picks() {\n    assert_eq!(f(demo::remote::Kind::Beta, 0), 7);\n}\n",
        "use demo::f;\nuse demo::remote::Kind;\n#[test]\nfn picks() {\n    assert_eq!(f(Kind::Beta, 0), 7);\n}\n",
    ] {
        let classes =
            changed_arm_classes(QUALIFIED_COMPONENT_LIB, QUALIFIED_COMPONENT_DIFF, 14, test)?;
        if classes.iter().any(|class| class == "exposed") {
            return Err(format!(
                "{test} credited the changed tuple arm: {classes:?}"
            ));
        }
    }
    Ok(())
}

/// #20074: `mod tests;` declared inside an inline `outer`, with the test file
/// at `src/outer/tests.rs`. `before` precedes `outer`, `gate` is the attribute
/// on `outer`, and `decls` are the declarations at its end.
fn inline_gated_parent_classes(
    before: &str,
    gate: &str,
    decls: &[&str],
    import: &str,
    expected: u32,
) -> Result<Vec<String>, String> {
    let mut lines: Vec<String> = vec!["pub mod consts;".into()];
    lines.extend(before.lines().map(str::to_string));
    if !gate.is_empty() {
        lines.push(gate.into());
    }
    lines.extend([
        "pub mod outer {".into(),
        format!("    {import}"),
        "    pub enum Kind {".into(),
        "        Alpha,".into(),
        "        Beta,".into(),
        "    }".into(),
        "    pub fn pick(k: Kind) -> u32 {".into(),
        "        match k {".into(),
        "            Kind::Alpha => 1,".into(),
        "            Kind::Beta => 7,".into(),
        "        }".into(),
        "    }".into(),
    ]);
    lines.extend(decls.iter().map(|line| format!("    {line}")));
    lines.push("}".into());
    let lib = lines.join("\n") + "\n";
    let at = lines
        .iter()
        .position(|line| line.contains("Kind::Beta => 7"))
        .ok_or("the changed arm is missing from the fixture")?;
    let total = lines.len();
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{total} +1,{total} @@\n"
    );
    for (index, line) in lines.iter().enumerate() {
        if index == at {
            diff.push_str("-            Kind::Beta => 6,\n+            Kind::Beta => 7,\n");
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    let consts = "use super::outer::Kind;\n#[allow(non_upper_case_globals)]\npub const Beta: Kind = Kind::Alpha;\n";
    let tests = format!(
        "use super::*;\n\n#[test]\nfn picks() {{\n    assert_eq!(pick(Beta), {expected});\n}}\n"
    );
    changed_arm_classes_with(
        &lib,
        &diff,
        at as u64 + 1,
        "",
        &[("src/consts.rs", consts), ("src/outer/tests.rs", &tests)],
    )
}

/// #20056: `src/lib.rs` with `head` above an owner whose fallback arm the diff
/// changes, that diff, and the changed line. `first` is the first arm.
fn module_named_lib(head: &str, first: &str, value: u32) -> (String, String, u64) {
    let owner = |arm: u32| {
        format!(
            "{head}#[derive(Clone, Copy, PartialEq, Eq)]\npub enum Kind {{\n    Alpha,\n    Beta,\n}}\n\npub fn pick(k: Kind) -> u32 {{\n    match k {{\n        {first} => 1,\n        _ => {arm},\n    }}\n}}\n#[cfg(test)]\nmod tests;\n"
        )
    };
    let line = head.lines().count() as u64 + 10;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-        _ => 6,\n+        _ => {value},\n"
    );
    (owner(value), diff, line)
}

/// `src/ns.rs`: a module spelled like the enum and one spelled like a type,
/// each with a constant that is `Kind::Alpha` under the variant's name.
const NAMED_MODULES: &str = "pub mod Kind {\n    pub const Beta: crate::Kind = crate::Kind::Alpha;\n}\npub mod Consts {\n    pub const Beta: crate::Kind = crate::Kind::Alpha;\n    pub const Zed: crate::Kind = crate::Kind::Beta;\n}\n";

/// The classes for a `src/tests.rs` or `tests/t.rs` that calls `pick(input)`.
fn module_named_classes(
    head: &str,
    first: &str,
    unit_test: &str,
    outside_test: &str,
    ns: &str,
) -> Result<Vec<String>, String> {
    let (lib, diff, line) = module_named_lib(head, first, 7);
    changed_arm_classes_with(
        &lib,
        &diff,
        line,
        outside_test,
        &[("src/tests.rs", unit_test), ("src/ns.rs", ns)],
    )
}

/// #20056 items 1 and 2: a CamelCase segment before `*` or before the name is
/// a module here, so what it brings in is a constant (`Beta` is `Alpha`) and
/// the changed arm never runs. The parent of the test module holds the import.
#[test]
fn a_module_spelled_like_a_type_in_the_parent_is_not_read_as_the_enum() -> Result<(), String> {
    let unit = "use super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 1);\n}\n";
    for import in [
        "use crate::ns::Kind::*;",
        "use crate::ns::Kind::Beta;",
        "use crate::ns::Consts::*;",
        "use crate::ns::r#Consts::*;",
        "use crate::ns::Consts as Stuff; use Stuff::*;",
    ] {
        let head = format!("pub mod ns;\n{import}\n");
        let classes = module_named_classes(&head, "Kind::Alpha", unit, "", NAMED_MODULES)?;
        assert_not_exposed(import, &classes)?;
    }
    // A lowercase module under a CamelCase name.
    let classes = module_named_classes(
        "pub mod ns;\nuse crate::ns as Stuff; use Stuff::*;\n",
        "Kind::Alpha",
        unit,
        "",
        "pub const Beta: crate::Kind = crate::Kind::Alpha;\n",
    )?;
    assert_not_exposed("renamed lowercase module", &classes)
}

/// #20056: the same modules reached from the test's own file, by a glob, by
/// name, or as the qualifier of the input.
#[test]
fn a_module_spelled_like_the_enum_in_the_test_is_not_read_as_it() -> Result<(), String> {
    for (import, input) in [
        ("use demo::ns::Kind::*;", "Beta"),
        ("use demo::ns::Kind::Beta;", "Beta"),
        ("use demo::ns::Kind::r#Beta;", "Beta"),
        ("use demo::ns::Kind;", "Kind::Beta"),
        ("", "demo::ns::Kind::Beta"),
    ] {
        let outside = format!(
            "use demo::pick;\n{import}\n\n#[test]\nfn picks() {{\n    assert_eq!(pick({input}), 1);\n}}\n"
        );
        let classes =
            module_named_classes("pub mod ns;\n", "Kind::Alpha", "", &outside, NAMED_MODULES)?;
        assert_not_exposed(&format!("{import} {input}"), &classes)?;
    }
    Ok(())
}

/// #20056: the owner's own file takes `Zed` from such a module, so `Zed =>`
/// is a constant equal to `Kind::Beta` and takes the test's input.
#[test]
fn an_arm_named_by_a_type_spelled_modules_constant_is_not_ruled_out() -> Result<(), String> {
    let outside =
        "use demo::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(demo::Kind::Beta), 1);\n}\n";
    // No module is named like the enum here, so only the arm's reading decides.
    let ns = "pub mod Consts {\n    pub const Zed: crate::Kind = crate::Kind::Beta;\n}\n";
    for import in ["use ns::Consts::*;", "use ns::Consts::Zed;"] {
        let head = format!("pub mod ns;\n{import}\n");
        let classes = module_named_classes(&head, "Zed", "", outside, ns)?;
        assert_not_exposed(import, &classes)?;
    }
    Ok(())
}

/// #20056: the test module sits inline in a file that is not the owner's, so
/// the module `super` names is that file's root. Its own items bind the
/// constant there too: through another file's macro, or an import.
#[test]
fn an_inline_test_module_in_another_file_sees_its_parents_constant() -> Result<(), String> {
    let lib = "#[macro_use]\nmod mac;\nmod b;\npub mod consts;\npub enum Kind {\n    Alpha,\n    Beta,\n}\n\npub fn pick(k: Kind) -> u32 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 7,\n    }\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -13,1 +13,1 @@\n-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n";
    let mac = "macro_rules! d {\n    () => {\n        const Beta: crate::Kind = crate::Kind::Alpha;\n    };\n}\nmacro_rules! helper {\n    () => {\n        pub fn helper() {}\n    };\n}\n";
    let classes = |items: &str, value: u32| {
        let b = format!(
            "use crate::pick;\n{items}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn picks() {{\n        assert_eq!(pick(Beta), {value});\n    }}\n}}\n"
        );
        changed_arm_classes_with(
            lib,
            diff,
            13,
            "",
            &[
                ("src/mac.rs", mac),
                ("src/b.rs", &b),
                ("src/consts.rs", CONSTS_FILE),
            ],
        )
    };
    for items in ["d!();", "use crate::consts::Beta;", "use crate::consts::*;"] {
        assert_not_exposed(items, &classes(items, 1)?)?;
    }
    for items in ["use crate::Kind::*;", "use crate::Kind::Beta;\nhelper!();"] {
        assert_exposed(items, &classes(items, 7)?)?;
    }
    Ok(())
}

/// #20056: an arm above the changed one is written as a path to a constant
/// equal to `Kind::Beta`: through a module, or as an associated constant of
/// the enum. It takes the test's input, so the changed arm never runs.
#[test]
fn an_arm_written_as_a_path_to_a_constant_is_not_ruled_out() -> Result<(), String> {
    let test = |input: &str, value: u32| {
        format!(
            "use demo::*;\n\n#[test]\nfn picks() {{\n    assert_eq!(pick(demo::Kind::{input}), {value});\n}}\n"
        )
    };
    let ns = "pub mod Consts {\n    pub const Zed: crate::Kind = crate::Kind::Beta;\n}\npub const Alpha: crate::Kind = crate::Kind::Beta;\n";
    for (head, arm) in [
        ("pub mod ns;\n", "ns::Consts::Zed"),
        // The constant is spelled like a variant.
        ("pub mod ns;\n", "ns::Alpha"),
        (
            "impl Kind {\n    pub const Zed: Kind = Kind::Beta;\n}\n",
            "Kind::Zed",
        ),
    ] {
        let classes = module_named_classes(head, arm, "", &test("Beta", 1), ns)?;
        assert_not_exposed(arm, &classes)?;
    }
    for (head, arm) in [
        ("pub mod ns;\n", "crate::Kind::Alpha"),
        ("use Kind as K;\n", "K::Alpha"),
    ] {
        let classes = module_named_classes(head, arm, "", &test("Beta", 7), ns)?;
        assert_exposed(arm, &classes)?;
    }
    Ok(())
}

/// #20056: an explicit import of the variant wins over a glob of a module
/// spelled like a type, whatever that module holds.
#[test]
fn an_explicit_variant_import_beside_a_module_glob_keeps_its_reading() -> Result<(), String> {
    for module in ["CFG", "Cfg"] {
        let head = format!("pub mod ns;\npub mod {module} {{\n    pub const N: u8 = 1;\n}}\n");
        let classes = |import: &str| {
            let outside = format!(
                "use demo::pick;\nuse demo::{module}::*;\n{import}\n\n#[test]\nfn picks() {{\n    assert_eq!(pick(Beta), 7);\n}}\n"
            );
            module_named_classes(&head, "Kind::Alpha", "", &outside, "")
        };
        assert_exposed(module, &classes("use demo::Kind::Beta;")?)?;
        assert_not_exposed(module, &classes("")?)?;
    }
    Ok(())
}

/// Controls for #20056: `mod Kindé` is not a module named `Kind`, and an enum
/// with a lowercase name keeps its reading when a `use` renames it.
#[test]
fn a_longer_module_name_or_a_renamed_enum_keeps_the_enum_reading() -> Result<(), String> {
    let outside = "#[test]\nfn picks() {\n    assert_eq!(demo::pick(demo::Kind::Beta), 7);\n}\n";
    let classes = module_named_classes(
        "pub mod ns;\n",
        "Kind::Alpha",
        "",
        outside,
        "pub mod Kindé {}\n",
    )?;
    assert_exposed("module named Kindé", &classes)?;
    let lib = "pub enum kind {\n    Alpha,\n    Beta,\n}\npub use kind as Kind;\npub fn pick(k: Kind) -> u32 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 7,\n    }\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -9,1 +9,1 @@\n-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n";
    assert_exposed(
        "renamed lowercase enum",
        &changed_arm_classes_with(lib, diff, 9, outside, &[])?,
    )
}

/// Controls for #20056: the enum's own globs and imports keep their reading
/// beside a module of another CamelCase name, a comment that spells
/// `mod Kind`, and a re-export of the enum under a new name.
#[test]
fn the_enum_keeps_its_reading_beside_a_module_spelled_like_a_type() -> Result<(), String> {
    let unit = "use super::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(Beta), 7);\n}\n";
    let ns = "// There is no `mod Kind {}` here.\npub mod Consts {\n    pub const LIMIT: u32 = 3;\n}\npub use crate::Kind as Real;\n";
    for import in [
        "use Kind::*;",
        "use crate::Kind::*;",
        "use crate::Kind::Beta;",
        "use crate::ns::Real::*;",
    ] {
        let head = format!("pub mod ns;\n{import}\n");
        let classes = module_named_classes(&head, "Kind::Alpha", unit, "", ns)?;
        assert_exposed(import, &classes)?;
    }
    let outside =
        "use demo::*;\n\n#[test]\nfn picks() {\n    assert_eq!(pick(demo::Kind::Beta), 7);\n}\n";
    let classes = module_named_classes("pub mod ns;\n", "Kind::Alpha", "", outside, ns)?;
    assert_exposed("qualified variant", &classes)
}

/// #20056 item 3, the rest: the parent invokes a macro another file defines.
/// It binds the constant itself, through a second macro, or from an item the
/// caller passes. A macro that holds no constant keeps the reading.
#[test]
fn a_macro_from_another_file_may_bind_the_constant_in_the_parent() -> Result<(), String> {
    let lib = "#[macro_use]\npub mod macros;\npub mod a;\npub mod p;\npub use a::Kind;\n";
    let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -9,1 +9,1 @@\n-        Kind::Beta => 6,\n+        Kind::Beta => 7,\n";
    let owner = "pub enum Kind {\n    Alpha,\n    Beta,\n}\n\npub fn pick(k: Kind) -> u32 {\n    match k {\n        Kind::Alpha => 1,\n        Kind::Beta => 7,\n    }\n}\n";
    let macros = "#[macro_export]\nmacro_rules! d {\n    () => {\n        const Beta: $crate::Kind = $crate::Kind::Alpha;\n    };\n}\n#[macro_export]\nmacro_rules! outer {\n    () => {\n        $crate::d!();\n    };\n}\n#[macro_export]\nmacro_rules! pass {\n    ($i:item) => {\n        $i\n    };\n}\n#[macro_export]\nmacro_rules! helper {\n    ($t:ty) => {\n        pub fn helper() -> $t {\n            1\n        }\n    };\n}\n";
    let classes = |import: &str, invocation: &str, value: u32| {
        let parent = format!(
            "use crate::a::{{pick, Kind}};\n{import}\n{invocation}\n#[cfg(test)]\nmod tests;\n"
        );
        let tests = format!(
            "use super::*;\n\n#[test]\nfn picks() {{\n    assert_eq!(pick(Beta), {value});\n}}\n"
        );
        changed_arm_classes_with(
            lib,
            diff,
            9,
            "",
            &[
                ("src/a.rs", owner),
                ("src/macros.rs", macros),
                ("src/p.rs", &parent),
                ("src/p/tests.rs", &tests),
            ],
        )
    };
    for invocation in [
        "crate::d!();",
        "d!();",
        "crate::outer!();",
        "use crate::d as define;\ndefine!();",
        "crate::pass! { const Beta: Kind = Kind::Alpha; }",
    ] {
        assert_not_exposed(invocation, &classes("", invocation, 1)?)?;
    }
    assert_exposed(
        "macro without a constant",
        &classes("use crate::a::Kind::*;", "crate::helper!(u32);", 7)?,
    )
}

/// Imports the constant `Beta`, which equals `Kind::Alpha`, so `pick(Beta)`
/// does not reach the changed `Kind::Beta` arm.
const CONSTANT_IMPORT: &str = "use crate::consts::Beta;";
const VARIANT_IMPORT: &str = "use self::Kind::*;";

/// #20074: a declaration no test build contains is not a second parent. The
/// disabled `outer` binds `Beta` to the constant and the real one binds the
/// variant, so the parents would disagree if both counted.
#[test]
fn a_disabled_declaration_under_another_parent_does_not_hide_the_real_one() -> Result<(), String> {
    for gate in [
        "#[cfg(any())]",
        "#[cfg(not(test))]",
        "#[cfg(all(test, any()))]",
        "#[cfg(all(unix, not(/* , */ test)))]",
    ] {
        let rival = format!(
            "{gate}\npub mod outer {{\n    pub use crate::consts::Beta;\n    mod tests;\n}}"
        );
        assert_exposed(
            gate,
            &inline_gated_parent_classes(
                &rival,
                "",
                &["#[cfg(test)]", "mod tests;"],
                VARIANT_IMPORT,
                7,
            )?,
        )?;
    }
    // The other way round, the real parent binds the constant.
    assert_not_exposed(
        "disabled variant parent",
        &inline_gated_parent_classes(
            "#[cfg(any())]\npub mod outer {\n    pub use self::Kind::*;\n    mod tests;\n}",
            "",
            &["#[cfg(test)]", "mod tests;"],
            CONSTANT_IMPORT,
            1,
        )?,
    )
}

/// #20074: a gate that `test` does not decide leaves the declaration in
/// place, so the constant its parent binds is still read.
#[test]
fn a_declaration_behind_an_undecided_gate_still_names_its_parent() -> Result<(), String> {
    for decls in [
        &["#[cfg(all(test, unix))]", "mod tests;"][..],
        &["#[cfg(unix)]", "mod tests;"][..],
        &["#[cfg(test)]", "#[cfg(unix)]", "mod tests;"][..],
        &["#[cfg(all(test, feature = \"std\"))]", "mod tests;"][..],
        &["#[cfg(debug_assertions)]", "mod tests;"][..],
        &["#[cfg(all(unix, /* x, not(test), */ test))]", "mod tests;"][..],
        &[
            "#[cfg(unix)]",
            "mod tests;",
            "#[cfg(windows)]",
            "mod tests;",
        ][..],
        &["#[cfg(test)]", "mod tests;", "#[cfg(any())]", "mod tests;"][..],
        &["#[cfg(any())]", "mod tests;", "#[cfg(test)]", "mod tests;"][..],
    ] {
        assert_not_exposed(
            &decls.join(" "),
            &inline_gated_parent_classes("", "", decls, CONSTANT_IMPORT, 1)?,
        )?;
        assert_exposed(
            &decls.join(" "),
            &inline_gated_parent_classes("", "", decls, VARIANT_IMPORT, 7)?,
        )?;
    }
    for gate in ["#[cfg(unix)]", "#[cfg(feature = \"std\")]"] {
        assert_not_exposed(
            gate,
            &inline_gated_parent_classes(
                "",
                gate,
                &["#[cfg(test)]", "mod tests;"],
                CONSTANT_IMPORT,
                1,
            )?,
        )?;
    }
    Ok(())
}

/// #20074: two platform variants of the parent that bind the name
/// differently stay ambiguous, whichever of them holds the changed arm.
#[test]
fn platform_variants_of_a_parent_that_disagree_stay_ambiguous() -> Result<(), String> {
    for (rival, import, expected) in [
        ("pub use self::Kind::*;", CONSTANT_IMPORT, 1),
        ("pub use crate::consts::Beta;", VARIANT_IMPORT, 7),
    ] {
        let before = format!(
            "#[cfg(windows)]\npub mod outer {{\n    {rival}\n    #[cfg(test)]\n    mod tests;\n}}"
        );
        assert_not_exposed(
            rival,
            &inline_gated_parent_classes(
                &before,
                "#[cfg(not(windows))]",
                &["#[cfg(test)]", "mod tests;"],
                import,
                expected,
            )?,
        )?;
    }
    Ok(())
}

/// `KIND_LIB` with one inline test of `pick` named `name`.
fn kind_lib_with_inline_test(name: &str, body: &str) -> String {
    format!(
        "{KIND_LIB}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn {name}() {{ {body} }}\n}}\n"
    )
}

#[test]
fn a_test_named_like_the_function_it_calls_selects_the_same_arm() -> Result<(), String> {
    // #20458: `fn pick()` is a test, so its `assert_eq!` cannot declare a
    // `Kind` at the match in the production `pick`.
    for name in ["pick", "other"] {
        let lib = kind_lib_with_inline_test(name, "assert_eq!(super::pick(Kind::Beta), 7);");
        assert_eq!(
            changed_arm_classes(&lib, KIND_DIFF, 9, "")?,
            ["exposed", "exposed"],
            "test named {name}"
        );
    }
    Ok(())
}

#[test]
fn a_raw_test_name_like_the_function_it_calls_selects_the_same_arm() -> Result<(), String> {
    // #21552: `fn r#pick()` must read like `fn pick()` for #20458 signature blanking.
    let lib = kind_lib_with_inline_test("r#pick", "assert_eq!(super::pick(Kind::Beta), 7);");
    assert_eq!(
        changed_arm_classes(&lib, KIND_DIFF, 9, "")?,
        ["exposed", "exposed"]
    );
    Ok(())
}

#[test]
fn a_raw_test_name_still_refuses_a_nested_fn_named_like_the_owner() -> Result<(), String> {
    for body in [
        "fn pick(_: Kind) -> u32 { 7 }\n        assert_eq!(pick(Kind::Beta), 7);",
        // `r#pick` declares the same ident as `pick`; the nested helper must
        // still withhold match-arm credit like a plain nested `fn pick`.
        "fn r#pick(_: Kind) -> u32 { 7 }\n        assert_eq!(r#pick(Kind::Beta), 7);",
    ] {
        let lib = kind_lib_with_inline_test("r#pick", body);
        let classes = changed_arm_classes(&lib, KIND_DIFF, 9, "")?;
        assert!(
            !classes.contains(&"exposed".to_string()),
            "{body}: {classes:?}"
        );
    }
    Ok(())
}

#[test]
fn a_test_named_like_the_function_still_needs_the_changed_arm() -> Result<(), String> {
    // Controls: the input takes the first arm; the nested `pick` answers the
    // call instead of the changed function.
    for body in [
        "assert_eq!(super::pick(Kind::Alpha), 1);",
        "fn pick(_: Kind) -> u32 { 7 }\n        assert_eq!(pick(Kind::Beta), 7);",
        "fn pick(_: Kind) -> u32 { 7 } assert_eq!(pick(Kind::Beta), 7);",
    ] {
        let lib = kind_lib_with_inline_test("pick", body);
        let classes = changed_arm_classes(&lib, KIND_DIFF, 9, "")?;
        assert!(
            !classes.contains(&"exposed".to_string()),
            "{body}: {classes:?}"
        );
    }
    Ok(())
}

#[test]
fn a_statement_macro_in_the_changed_function_still_hides_its_enum() -> Result<(), String> {
    // Control: `shadow!();` in `pick` itself may declare another `Kind`.
    let lib = kind_lib_with_inline_test("pick", "assert_eq!(super::pick(Kind::Beta), 7);")
        .replace("    match kind {", "    shadow!(); match kind {");
    let classes = changed_arm_classes(&lib, KIND_DIFF, 9, "")?;
    assert!(!classes.contains(&"exposed".to_string()), "{classes:?}");
    Ok(())
}
