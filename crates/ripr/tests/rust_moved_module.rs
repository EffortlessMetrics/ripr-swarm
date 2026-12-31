//! `#[path = "file.rs"] mod name;` moves one file. The other files of the
//! package keep the module path their place gives them, and the moved file
//! takes the one its declaration gives it (#21838).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn value(n: u32) -> u32 {\n    if n >= 5 { 1 } else { 0 }\n}\n";
const OTHER: &str = "pub fn other(n: u32) -> u32 {\n    n + 1\n}\n";
const TESTS: &str = "#[cfg(test)]\nmod unit {\n    use super::*;\n\n    #[test]\n    fn at_and_below() {\n        assert_eq!(value(5), 1);\n        assert_eq!(value(4), 0);\n    }\n}\n";
const MOVED: &str = "#[cfg(test)]\n#[path = \"test_index.rs\"]\nmod tests;\n";
/// The moved test file: `use super::*` reads the module that declares it.
const MOVED_TESTS: &str = "use super::*;\n\n#[test]\nfn at_and_below() {\n    assert_eq!(value(5), 1);\n    assert_eq!(value(4), 0);\n}\n";

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-moved-module-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let full = self.0.join(relative);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&full, content).map_err(|error| format!("write {relative}: {error}"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the edit to `value` in `edited`, one of `files`.
fn class(edited: &str, files: &[(&str, String)]) -> Result<String, String> {
    let scratch = Scratch::create()?;
    scratch.write(
        "Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    )?;
    for (path, text) in files {
        scratch.write(path, text)?;
    }
    let line = files
        .iter()
        .find(|(path, _)| *path == edited)
        .and_then(|(_, text)| text.lines().position(|line| line.contains("n >= 5")))
        .ok_or("the edited file holds the boundary")?
        + 1;
    scratch.write(
        "change.diff",
        &format!(
            "diff --git a/{edited} b/{edited}\n--- a/{edited}\n+++ b/{edited}\n@@ -{line},1 +{line},1 @@\n-    if n > 5 {{ 1 }} else {{ 0 }}\n+    if n >= 5 {{ 1 }} else {{ 0 }}\n"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&output, &OutputFormat::Json)?;
    let report: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    report["findings"][0]["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class in {text}"))
}

#[test]
fn a_moved_module_leaves_the_rest_of_the_package_credited() -> Result<(), String> {
    let library = format!("mod index;\n{OWNER}{TESTS}");
    for (declaration, target) in [
        ("", "src/unused.rs"),
        (MOVED, "src/test_index.rs"),
        ("#[path = \"t/x.rs\"]\nmod helper;\n", "src/t/x.rs"),
    ] {
        let found = class(
            "src/lib.rs",
            &[
                ("src/lib.rs", library.clone()),
                ("src/index.rs", format!("{OTHER}{declaration}")),
                (target, "pub fn h() {}\n".to_string()),
            ],
        )?;
        assert_eq!(found, "exposed", "{declaration}");
    }
    Ok(())
}

#[test]
fn a_moved_test_file_reads_the_module_that_declares_it() -> Result<(), String> {
    let index = format!("{OWNER}{MOVED}");
    let files = |library: String| {
        [
            ("src/lib.rs", library),
            ("src/index.rs", index.clone()),
            ("src/test_index.rs", MOVED_TESTS.to_string()),
        ]
    };
    assert_eq!(
        class("src/index.rs", &files("mod index;\n".to_string()))?,
        "exposed"
    );
    // The place of `src/test_index.rs` would make `super` the crate root,
    // whose own `value` the test never calls.
    let library = format!("mod index;\n{OWNER}");
    assert_ne!(class("src/lib.rs", &files(library))?, "exposed");
    Ok(())
}

#[test]
fn a_move_that_does_not_settle_keeps_the_doubt() -> Result<(), String> {
    let library = format!("mod index;\n{OWNER}{TESTS}");
    for (library, declaration, extra) in [
        // The file is a module of its own too.
        (
            format!("mod test_index;\n{library}"),
            MOVED,
            "src/unused.rs",
        ),
        // Something sits at the module's default place.
        (library.clone(), MOVED, "src/index/tests.rs"),
        // The file is not there.
        (
            library,
            "#[path = \"gone.rs\"]\nmod helper;\n",
            "src/unused.rs",
        ),
    ] {
        let found = class(
            "src/lib.rs",
            &[
                ("src/lib.rs", library),
                ("src/index.rs", format!("{OTHER}{declaration}")),
                ("src/test_index.rs", "pub fn h() {}\n".to_string()),
                (extra, "pub fn e() {}\n".to_string()),
            ],
        )?;
        assert_ne!(found, "exposed", "{declaration} {extra}");
    }
    Ok(())
}

/// A moved `mod.rs` takes the modules of its folder along (#23212).
#[test]
fn a_moved_folder_keeps_its_modules_below_it() -> Result<(), String> {
    let index = "#[path = \"objects/mod.rs\"]\nmod moved;\n";
    let files = |library: String, folder: &str, tree: String, extra: &'static str| {
        vec![
            ("src/lib.rs", library),
            ("src/objects/mod.rs", folder.to_string()),
            ("src/objects/tree.rs", tree),
            (extra, "pub fn e() {}\n".to_string()),
        ]
    };
    let library = format!("{index}{OWNER}{TESTS}");
    let helper = "pub fn h() {}\n".to_string();
    // The rest of the package, and a test inside the folder.
    for (edited, files) in [
        (
            "src/lib.rs",
            files(
                library.clone(),
                "mod tree;\n",
                helper.clone(),
                "src/unused.rs",
            ),
        ),
        (
            "src/objects/tree.rs",
            files(
                index.to_string(),
                "mod tree;\n",
                format!("{OWNER}{TESTS}"),
                "src/unused.rs",
            ),
        ),
    ] {
        assert_eq!(class(edited, &files)?, "exposed", "{edited}");
    }
    // An inline module of the folder's name loads nothing from it.
    let inline = format!("{library}pub mod objects {{\n    pub fn o() {{}}\n}}\n");
    let settled = files(inline, "mod tree;\n", helper.clone(), "src/unused.rs");
    assert_eq!(class("src/lib.rs", &settled)?, "exposed");
    // A second move inside the folder, and a file at the declared place, do
    // not settle.
    for (folder, extra) in [
        ("#[path = \"tree.rs\"]\nmod other;\n", "src/unused.rs"),
        ("mod tree;\n", "src/moved/tree.rs"),
    ] {
        let files = files(library.clone(), folder, helper.clone(), extra);
        assert_ne!(class("src/lib.rs", &files)?, "exposed", "{folder} {extra}");
    }
    Ok(())
}

/// A moved file of another name keeps the doubt when it declares modules.
#[test]
fn a_moved_file_that_owns_no_folder_keeps_the_doubt() -> Result<(), String> {
    let files = [
        (
            "src/lib.rs",
            format!("#[path = \"objects/all.rs\"]\nmod moved;\n{OWNER}{TESTS}"),
        ),
        ("src/objects/all.rs", "mod tree;\n".to_string()),
        ("src/objects/tree.rs", "pub fn h() {}\n".to_string()),
    ];
    assert_ne!(class("src/lib.rs", &files)?, "exposed");
    Ok(())
}

/// Integration tests in directories share a helper of `tests/` (#23178), and
/// examples one of `benches/` (#23259).
#[test]
fn a_test_file_that_loads_a_shared_helper_takes_no_credit() -> Result<(), String> {
    let support = |path: &str| {
        format!("#[path = \"{path}\"]\nmod support;\n\n#[test]\nfn t() {{\n    support::h();\n}}\n")
    };
    for (test, path, helper, expected) in [
        (
            "tests/retry/main.rs",
            "../support.rs",
            "tests/support.rs",
            true,
        ),
        (
            "tests/a/b/main.rs",
            "../../common/s.rs",
            "tests/common/s.rs",
            true,
        ),
        (
            "examples/echo.rs",
            "../benches/support/mod.rs",
            "benches/support/mod.rs",
            true,
        ),
        // This helper is a file of the library too (#23334).
        ("examples/echo.rs", "../src/help.rs", "src/help.rs", true),
        (
            "tests/retry/main.rs",
            "../../src/help.rs",
            "src/help.rs",
            true,
        ),
        ("tests/retry.rs", "../help.rs", "help.rs", true),
        // ripr has not read a file outside the analyzed folder.
        ("tests/retry.rs", "../../help.rs", "src/help.rs", false),
    ] {
        let found = class(
            "src/lib.rs",
            &[
                ("src/lib.rs", format!("{OWNER}{TESTS}")),
                (test, support(path)),
                (helper, "pub fn h() {}\n".to_string()),
            ],
        )?;
        assert_eq!(found == "exposed", expected, "{path}: {found}");
    }
    Ok(())
}

/// Actix Web's `#[path = "../src/fixtures.rs"] mod fixtures;` (#23334).
#[test]
fn a_library_file_that_a_test_loads_too_keeps_its_own_doubt() -> Result<(), String> {
    let loads = |test: &str| format!("#[path = \"../src/help.rs\"]\nmod help;\n{test}");
    let files = |library: String, help: String, test: String| {
        [
            ("src/lib.rs", library),
            ("src/help.rs", help),
            ("tests/it.rs", test),
        ]
    };
    let library = format!("mod help;\n{OWNER}{TESTS}");
    for (help, expected) in [
        (
            "pub(crate) struct Entry;\nimpl Entry {\n    pub(crate) fn h(&self) {}\n}\n",
            true,
        ),
        (
            "pub fn h() {}\nmod tests {\n    use super::*;\n    fn t() {\n        h();\n    }\n}\n",
            true,
        ),
        (
            "mod inner {\n    pub fn h() -> u32 {\n        super::super::value(5)\n    }\n}\n",
            false,
        ),
        // These mean another module in the crate of the test.
        ("pub fn h() -> u32 {\n    crate::value(5)\n}\n", false),
        ("pub fn h() -> u32 {\n    super::value(5)\n}\n", false),
        ("mod inner;\n", false),
        ("include!(\"inner.rs\");\n", false),
        (
            "macro_rules! load {\n    ($n:ident) => {\n        mod $n;\n    };\n}\n",
            false,
        ),
    ] {
        let files = files(library.clone(), help.to_string(), loads(""));
        let found = class("src/lib.rs", &files)?;
        assert_eq!(found == "exposed", expected, "{help}: {found}");
    }
    // An owner in the loaded file has two module paths.
    let found = class(
        "src/help.rs",
        &files(
            "pub mod help;\n".to_string(),
            format!("{OWNER}{TESTS}"),
            loads(""),
        ),
    )?;
    assert_ne!(found, "exposed");
    // The test asks the function of the loaded file, not the changed one.
    for call in ["help::value(", "value("] {
        let checks = TESTS.replace("super::*", "crate::help::*");
        let checks = checks.replace("value(", call).replace(
            "use crate::help::*;",
            "use super::*;\n    use crate::help::*;",
        );
        let same = "pub fn value(n: u32) -> u32 {\n    if n == 5 { 1 } else { 0 }\n}\n";
        let files = files(
            format!("mod help;\n{OWNER}"),
            same.to_string(),
            loads(&checks),
        );
        assert_ne!(class("src/lib.rs", &files)?, "exposed", "{call}");
    }
    // Whether Cargo runs tests outside `src/` is a question about what loads
    // them, so they keep the doubt.
    let elsewhere = TESTS.replace("super::*", "a::*");
    for (checks, expected) in [("pub fn h() {}\n", true), (elsewhere.as_str(), false)] {
        let files = [
            ("src/lib.rs", format!("{OWNER}{TESTS}")),
            ("other/x.rs", checks.to_string()),
            (
                "tests/it.rs",
                "#[path = \"../other/x.rs\"]\nmod x;\n".to_string(),
            ),
        ];
        let found = class("src/lib.rs", &files)?;
        assert_eq!(found == "exposed", expected, "{checks}: {found}");
    }
    Ok(())
}
