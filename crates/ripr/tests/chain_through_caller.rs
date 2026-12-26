//! A test that calls a function which calls the changed private one. Three
//! things beside the chain do not cut it: an unrelated `use crate::..` line
//! (#21285), a call written inside a test macro (#21286), and a package the
//! default mode does not index (#21287). What may name another function does.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const OLD: &str = "a.bytes().eq(b.bytes())";
const NEW: &str = "a.bytes().ne(b.bytes())";
const CHAIN: &str = "pub fn outer(p: &str, q: &str) -> bool {\n    inner(p, q)\n}\nfn inner(a: &str, b: &str) -> bool {\n    a.bytes().eq(b.bytes())\n}\n";
const CASES: &str = "    #[test]\n    fn same() {\n        assert_eq!(outer(\"ab\", \"ab\"), true);\n    }\n    #[test]\n    fn differs() {\n        assert_eq!(outer(\"ab\", \"cd\"), false);\n    }\n";
const ELSEWHERE: &str =
    "pub mod m {\n    pub fn other(_: &str, _: &str) -> bool {\n        true\n    }\n}\n";

fn package(name: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n")
}

fn library(top: &str, tests: &str) -> String {
    format!("{top}{CHAIN}#[cfg(test)]\nmod tests {{\n    use super::*;\n{tests}}}\n")
}

/// Whether the changed tail of `inner` in `file` reads `exposed`.
fn reads_exposed(name: &str, file: &str, files: &[(&str, String)]) -> Result<bool, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("chain_through_caller")
        .join(name);
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())
    };
    let mut diff = String::new();
    for (path, text) in files {
        if *path == file {
            let (at, line) = text
                .lines()
                .enumerate()
                .find(|(_, line)| line.contains(OLD))
                .ok_or("no changed line")?;
            let at = at + 1;
            diff = format!(
                "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{at},1 +{at},1 @@\n-{line}\n+{}\n",
                line.replace(OLD, NEW)
            );
            write(path, &text.replace(OLD, NEW))?;
        } else {
            write(path, text)?;
        }
    }
    write("diff.patch", &diff)?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if report.findings.is_empty() {
        return Err(format!("{name}: no finding on the changed line"));
    }
    Ok(report
        .findings
        .iter()
        .any(|finding| finding.class.as_str() == "exposed"))
}

fn one_package(name: &str, lib: String) -> Result<bool, String> {
    reads_exposed(
        name,
        "src/lib.rs",
        &[
            ("Cargo.toml", format!("{}[workspace]\n", package("subject"))),
            ("src/lib.rs", lib),
        ],
    )
}

#[test]
fn an_unrelated_crate_import_keeps_the_chain() -> Result<(), String> {
    assert!(one_package("plain", library("", CASES))?, "plain");
    let top = format!("use crate::m::other;\n{ELSEWHERE}");
    assert!(one_package("import", library(&top, CASES))?, "import");
    let nested = format!(
        "{ELSEWHERE}pub fn z() -> bool {{\n    use crate::m::other;\n    other(\"\", \"\")\n}}\n"
    );
    assert!(one_package("nested", library(&nested, CASES))?, "nested");
    Ok(())
}

#[test]
fn a_crate_import_that_binds_the_entry_name_cuts_the_chain() -> Result<(), String> {
    let renamed = CASES.replace(
        "        assert_eq!",
        "        use crate::m::other as outer;\n        assert_eq!",
    );
    assert!(
        !one_package("renamed", library(ELSEWHERE, &renamed))?,
        "the test calls `m::other`"
    );
    let exported = ELSEWHERE.replace(
        "pub mod m {\n",
        "pub mod m {\n    pub use self::other as outer;\n",
    );
    let globbed = library(&exported, CASES).replace("use super::*;", "use crate::m::*;");
    assert!(
        !one_package("globbed", globbed)?,
        "the glob brings in `m::other` as `outer`"
    );
    Ok(())
}

const CASE_MACRO: &str = "    macro_rules! case {\n        ($name:ident, $p:expr, $q:expr, $want:expr) => {\n            #[test]\n            fn $name() {\n                assert_eq!(outer($p, $q), $want);\n            }\n        };\n    }\n    case!(same, \"ab\", \"ab\", true);\n    case!(differs, \"ab\", \"cd\", false);\n";

#[test]
fn a_macro_written_test_reaches_through_the_caller() -> Result<(), String> {
    assert!(one_package("macro", library("", CASE_MACRO))?, "macro");
    let rebound = CASE_MACRO.replace(
        "                assert_eq!",
        "                use crate::m::other as outer;\n                assert_eq!",
    );
    assert!(
        !one_package("macro_rebound", library(ELSEWHERE, &rebound))?,
        "the macro's test calls `m::other`"
    );
    Ok(())
}

/// The chain's package beside `other`, a package nothing depends on.
fn beside(name: &str, other: &str) -> Result<bool, String> {
    reads_exposed(
        name,
        "subject/src/lib.rs",
        &[
            (
                "Cargo.toml",
                "[workspace]\nresolver = \"2\"\nmembers = [\"subject\", \"other\"]\n".to_string(),
            ),
            ("subject/Cargo.toml", package("subject")),
            ("subject/src/lib.rs", library("", CASES)),
            ("other/Cargo.toml", package("other")),
            ("other/src/lib.rs", other.to_string()),
        ],
    )
}

#[test]
fn a_package_left_out_of_the_index_keeps_the_chain() -> Result<(), String> {
    assert!(
        beside("beside", "pub fn unrelated() {}\n")?,
        "other package"
    );
    let example = reads_exposed(
        "example",
        "src/lib.rs",
        &[
            ("Cargo.toml", format!("{}[workspace]\n", package("subject"))),
            ("src/lib.rs", library("", CASES)),
            ("demo/a/src/main.rs", "fn main() {}\n".to_string()),
        ],
    )?;
    assert!(example, "a file of no package");
    Ok(())
}

#[test]
fn a_package_that_declares_a_name_of_the_chain_cuts_it() -> Result<(), String> {
    for (name, other) in [
        (
            "entry_name",
            "pub fn outer(_: &str, _: &str) -> bool {\n    true\n}\n",
        ),
        ("callee_name", "pub fn inner() {}\n"),
        ("raw_name", "pub fn r#outer() {}\n"),
        ("renamed_name", "pub fn a() {}\npub use a as outer;\n"),
        (
            "standard_macro",
            "#[macro_export]\nmacro_rules! assert_eq {\n    ($($t:tt)*) => {};\n}\n",
        ),
    ] {
        assert!(!beside(name, other)?, "{name}");
    }
    Ok(())
}
