//! #20309: a module whose file a `cfg_attr` chooses
//! (`#[cfg_attr(windows, path = "windows.rs")] mod imp;`) names the files it
//! may load, so it does not make every undeclared file of the crate a possible
//! module. A test in a file no declaration names never runs and is not
//! credited.
//!
//! `cargo test` ran every layout on both versions when the table was written:
//! the `NeverCompiled` tests are not built, the `Runs` tests fail after the
//! edit, and `Open` names its file through a macro.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// No build compiles the file that holds the test.
    NeverCompiled,
    /// This build runs the test and it tells the versions apart.
    Runs,
    /// The declaration does not say which file it loads.
    Open,
}
use Reading::{NeverCompiled, Open, Runs};

const BY_PLATFORM: &str = "#[cfg_attr(windows, path = \"windows.rs\")]\n#[cfg_attr(not(windows), path = \"other.rs\")]\nmod imp;";
const FOR_DOCS: &str = "#[cfg_attr(docsrs, path = \"docs.rs\")]\nmod guide;";

/// What a layout proves, the module declaration, the source file holding the
/// test, and the files without one.
const LAYOUTS: &[(Reading, &str, &str, &[&str])] = &[
    (
        NeverCompiled,
        BY_PLATFORM,
        "orphan.rs",
        &["windows.rs", "other.rs"],
    ),
    (
        NeverCompiled,
        FOR_DOCS,
        "orphan.rs",
        &["guide.rs", "docs.rs"],
    ),
    (
        NeverCompiled,
        "#[cfg_attr(any(), path = \"never.rs\")]\nmod imp;",
        "never.rs",
        &["imp.rs"],
    ),
    (Runs, BY_PLATFORM, "other.rs", &["windows.rs"]),
    (Runs, FOR_DOCS, "guide.rs", &["docs.rs"]),
    (
        Open,
        "#[cfg_attr(docsrs, path = concat!(\"or\", \"phan.rs\"))]\nmod guide;",
        "orphan.rs",
        &["guide.rs"],
    ),
];

const TEST_FILE: &str = "use crate::Limit;\n\n#[test]\nfn ten_is_within_the_limit() {\n    assert_eq!(Limit::over(10), false);\n}\n";

fn library(comparison: &str, declaration: &str) -> String {
    format!(
        "pub struct Limit;\n\nimpl Limit {{\n    pub fn over(quantity: u32) -> bool {{\n        quantity {comparison} 10\n    }}\n}}\n\n{declaration}\n"
    )
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The classes `ripr check` gives the changed comparison in one layout.
fn classes(
    root: &Path,
    declaration: &str,
    test_file: &str,
    others: &[&str],
) -> Result<Vec<String>, String> {
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), &library(">=", declaration))?;
    write(&root.join("src").join(test_file), TEST_FILE)?;
    for other in others {
        write(
            &root.join("src").join(other),
            "pub fn separator() -> char {\n    '/'\n}\n",
        )?;
    }
    write(
        &root.join("change.patch"),
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5 +5 @@\n-        quantity > 10\n+        quantity >= 10\n",
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.patch"))
        .args(["--format", "json"])
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "parse check report: {error}: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("report has no findings")?;
    Ok(findings
        .iter()
        .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
        .map(str::to_string)
        .collect())
}

#[test]
fn a_test_file_no_declaration_can_load_is_not_credited() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (index, (reading, declaration, test_file, others)) in LAYOUTS.iter().enumerate() {
        let root = std::env::temp_dir().join(format!(
            "ripr-cfg-attr-path-20309-{}-{index}",
            std::process::id()
        ));
        let classes = classes(&root, declaration, test_file, others);
        let _ = std::fs::remove_dir_all(&root);
        let classes = classes?;
        let as_expected = match reading {
            NeverCompiled => {
                !classes.is_empty() && classes.iter().all(|class| class == "no_static_path")
            }
            Runs | Open => classes.iter().any(|class| class == "exposed"),
        };
        if !as_expected {
            wrong.push(format!(
                "{reading:?} {test_file} under {declaration}: {classes:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
