#![cfg(feature = "lang-rust")]
//! A boundary constant is read only when it is the binding the changed
//! function sees: declared in that function's own module or body, or imported
//! by its one plain path from a module beside it (#20577).
//! A constant of the same name that the file declares in another module is
//! not the one an owner importing `limits::LIMIT` compares against, so a
//! test at that other value earns no credit. The same-module rows keep it.

use ripr::app::{CheckInput, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// The classes of the changed predicate and return value for `lib`, whose
/// one line holding ` >= ` read ` > ` before the edit, under `test`.
fn classes(lib: &str, test: &str) -> Result<(String, String), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-owner-module-constant-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let fixture = Fixture(root);
    let (at, new_line) = lib
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(" >= "))
        .ok_or("the library must hold one `>=` line")?;
    let old_line = new_line.replace(" >= ", " > ");
    let line = at + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old_line}\n+{new_line}\n"
    );
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"k\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n",
        ),
        ("src/limits.rs", "pub const LIMIT: u32 = 100;\n"),
        ("src/lib.rs", lib),
        ("tests/t.rs", test),
        ("diff.patch", diff.as_str()),
    ] {
        let path = fixture.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let raw = render_check(&output, &OutputFormat::Json)?;
    let report: serde_json::Value =
        serde_json::from_str(&raw).map_err(|error| error.to_string())?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    let class_of = |family: &str| -> Result<String, String> {
        let finding = findings
            .iter()
            .find(|finding| finding["probe"]["family"] == family)
            .ok_or(format!("missing {family} finding"))?;
        if !finding["related_tests"]
            .as_array()
            .is_some_and(|related| related.iter().any(|test| test["name"] == "pins"))
        {
            return Err(format!("the test must be related: {finding}"));
        }
        Ok(finding["classification"]
            .as_str()
            .ok_or("missing classification")?
            .to_string())
    };
    Ok((class_of("predicate")?, class_of("return_value")?))
}

/// Passes on `>` and on `>=` when the owner compares against 100.
const FAR_TEST: &str = "#[test]\nfn pins() {\n    assert_eq!(k::over(9), false);\n    assert_eq!(k::over(10), false);\n}\n";

/// Fails on `>=` when the owner compares against 10.
const BOUNDARY_TEST: &str = "#[test]\nfn pins() {\n    assert_eq!(k::over(10), false);\n    assert_eq!(k::over(11), true);\n}\n";

const IMPORTS: [&str; 3] = [
    "use limits::LIMIT;",
    "use limits::{\n    LIMIT,\n};",
    "use limits::*;",
];

#[test]
fn a_constant_in_another_module_lends_no_boundary_to_a_direct_operand() -> Result<(), String> {
    for import in IMPORTS {
        let lib = format!(
            "mod limits;\n{import}\npub fn over(x: u32) -> bool {{\n    x >= LIMIT\n}}\nmod other {{\n    #[doc(hidden)]\n    pub const LIMIT: u32 = 10;\n}}\n"
        );
        let (predicate, returned) = classes(&lib, FAR_TEST)?;
        assert_ne!(predicate, "exposed", "{import}");
        assert_ne!(returned, "exposed", "{import}");
    }
    Ok(())
}

#[test]
fn a_constant_in_another_module_lends_no_boundary_through_a_local() -> Result<(), String> {
    for import in IMPORTS {
        let lib = format!(
            "mod limits;\n{import}\npub fn over(x: u32) -> bool {{\n    let cap = LIMIT;\n    x >= cap\n}}\nmod other {{\n    #[doc(hidden)]\n    pub const LIMIT: u32 = 10;\n}}\n"
        );
        let (predicate, returned) = classes(&lib, FAR_TEST)?;
        assert_ne!(predicate, "exposed", "{import}");
        assert_ne!(returned, "exposed", "{import}");
    }
    Ok(())
}

/// The one declaration in the file is private to its module, so the glob does
/// not bring it in and the owner reads the other module's.
#[test]
fn a_glob_brings_in_no_private_constant() -> Result<(), String> {
    let lib = "mod limits;\nuse limits::*;\nuse other::*;\npub fn over(x: u32) -> bool {\n    x >= LIMIT\n}\nmod other {\n    const LIMIT: u32 = 10;\n    pub const LOW: u32 = LIMIT;\n}\n";
    assert_ne!(classes(lib, FAR_TEST)?.0, "exposed");
    Ok(())
}

#[test]
fn a_constant_in_the_owners_module_keeps_its_boundary() -> Result<(), String> {
    let direct = "const LIMIT: u32 = 10;\n/// Whether `x` is over the limit.\n#[inline]\npub fn over(x: u32) -> bool {\n    x >= LIMIT\n}\n";
    assert_eq!(
        classes(direct, BOUNDARY_TEST)?,
        ("exposed".to_string(), "exposed".to_string())
    );
    let through_a_local = "const LIMIT: u32 = 10;\npub fn over(x: u32) -> bool {\n    let cap = LIMIT;\n    x >= cap\n}\n";
    assert_eq!(classes(through_a_local, BOUNDARY_TEST)?.0, "exposed");
    let imported_by_name = "pub mod config {\n    pub const LIMIT: u32 = 10;\n}\nuse config::LIMIT;\npub fn over(x: u32) -> bool {\n    x >= LIMIT\n}\n";
    assert_eq!(classes(imported_by_name, BOUNDARY_TEST)?.0, "exposed");
    for import in ["use config::*;", "use self::config::{*};"] {
        let by_glob = format!(
            "pub mod config {{\n    pub const LIMIT: u32 = 10;\n}}\n{import}\npub fn over(x: u32) -> bool {{\n    x >= LIMIT\n}}\n"
        );
        assert_eq!(classes(&by_glob, BOUNDARY_TEST)?.0, "exposed", "{import}");
    }
    for import in ["use super::LIMIT;", "use super::*;"] {
        let from_parent = format!(
            "const LIMIT: u32 = 10;\nmod inner {{\n    {import}\n    pub fn over(x: u32) -> bool {{\n        x >= LIMIT\n    }}\n}}\npub use inner::over;\n"
        );
        assert_eq!(
            classes(&from_parent, BOUNDARY_TEST)?.0,
            "exposed",
            "{import}"
        );
    }
    let declared_after =
        "pub fn over(x: u32) -> bool {\n    x >= LIMIT\n}\npub const LIMIT: u32 = 10;\n";
    assert_eq!(classes(declared_after, BOUNDARY_TEST)?.0, "exposed");
    Ok(())
}

/// A method's own constant is read, so its boundary is known.
#[test]
fn an_associated_constant_is_a_known_boundary_through_self() -> Result<(), String> {
    let test = BOUNDARY_TEST.replace("k::over", "k::S::over");
    let class = |body: &str| -> Result<String, String> {
        let lib = format!(
            "pub struct S;\nimpl S {{\n    const LIMIT: u32 = 10;\n    pub fn over(x: u32) -> bool {{\n        {body}\n    }}\n}}\n"
        );
        Ok(classes(&lib, &test)?.0)
    };
    assert_eq!(class("x >= Self::LIMIT")?, "exposed");
    assert_eq!(class("x >= LIMIT")?, "infection_unknown");
    Ok(())
}

/// Each of these fails on the changed code under `cargo test`.
#[test]
fn an_imported_constant_of_the_same_file_keeps_its_boundary() -> Result<(), String> {
    let config = "mod config {\n    pub const LIMIT: u32 = 10;\n}\n";
    let inner = |before: &str, import: &str| {
        format!(
            "{before}mod inner {{\n    {import}\n    pub fn over(x: u32) -> bool {{\n        x >= LIMIT\n    }}\n}}\npub use inner::over;\n"
        )
    };
    let top = "pub const LIMIT: u32 = 10;\n";
    for lib in [
        inner(top, "use crate::LIMIT;"),
        inner(top, "use crate::*;"),
        inner(config, "use super::config::LIMIT;"),
        format!(
            "{config}use crate::config::LIMIT;\npub fn over(x: u32) -> bool {{\n    x >= LIMIT\n}}\n"
        ),
        format!(
            "{config}pub fn over(x: u32) -> bool {{\n    use config::LIMIT;\n    x >= LIMIT\n}}\n"
        ),
    ] {
        let found = classes(&lib, BOUNDARY_TEST)?;
        assert_eq!(
            found,
            ("exposed".to_string(), "exposed".to_string()),
            "{lib}"
        );
    }
    // The body's own import wins over the constant beside the function.
    let lib = "mod limits;\nmod other {\n    pub const LIMIT: u32 = 10;\n}\npub fn over(x: u32) -> bool {\n    use limits::LIMIT;\n    x >= LIMIT\n}\n";
    assert_ne!(classes(lib, FAR_TEST)?.0, "exposed");
    Ok(())
}
