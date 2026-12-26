//! A flat-layout package of one project in a Python monorepo, imported by its
//! installed name from another project's test (#17534).
//!
//! `libs/a` is installed as `liba`; `libs/b/tests` imports `liba.mathx`. That
//! name is the owner's wherever the test lives, as a src-layout name is. A
//! module name both projects define (`common.util`) is the importing
//! project's own module, so its test is no related test of the other project.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

const PROJECT: &str = "[project]\nname = \"p\"\nversion = \"0.1.0\"\n";

fn workspace(label: &str, files: &[(&str, &str)]) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-py-installed-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    for (path, text) in files {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("mkdir {parent:?}: {error}"))?;
        }
        fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))?;
    }
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )
    .map_err(|error| format!("write ripr.toml: {error}"))?;
    Ok(root)
}

fn one_line_diff(path: &str, before: &str, after: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nindex 0000000..1111111 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,2 @@\n def f(x):\n-{before}\n+{after}\n"
    )
}

/// The classification of every finding in the JSON report.
fn classes(root: &Path, diff: &str) -> Result<Vec<String>, String> {
    fs::write(root.join("change.diff"), diff).map_err(|error| format!("write diff: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let report: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("parse check JSON: {error}\n{stdout}"))?;
    let found = report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .map(|findings| {
            findings
                .iter()
                .filter_map(|finding| finding.get("classification"))
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let _ = fs::remove_dir_all(root);
    if found.is_empty() {
        return Err(format!("no finding was produced:\n{stdout}"));
    }
    Ok(found)
}

const OWNER: &str = "def f(x):\n    return x >= 18\n";
const SIBLING_TEST: &str = "from liba.mathx import f\n\n\ndef test_f():\n    assert f(18) is True\n    assert f(17) is False\n";

fn installed_files(
    marker: &'static str,
    marker_text: &'static str,
) -> Vec<(&'static str, &'static str)> {
    vec![
        (marker, marker_text),
        ("libs/a/liba/__init__.py", ""),
        ("libs/a/liba/mathx.py", OWNER),
        ("libs/b/pyproject.toml", PROJECT),
        ("libs/b/tests/test_gate.py", SIBLING_TEST),
    ]
}

#[test]
fn a_sibling_project_test_of_an_installed_package_name_exposes_the_change() -> Result<(), String> {
    let root = workspace("credit", &installed_files("libs/a/pyproject.toml", PROJECT))?;
    let diff = one_line_diff(
        "libs/a/liba/mathx.py",
        "    return x > 18",
        "    return x >= 18",
    );
    let found = classes(&root, &diff)?;
    if found != ["exposed"] {
        return Err(format!("expected one exposed finding, got {found:?}"));
    }
    Ok(())
}

#[test]
fn a_package_of_a_test_only_project_keeps_its_name_scoped() -> Result<(), String> {
    // Control: nothing installs a directory that only holds `pytest.ini`.
    let root = workspace(
        "pytest-ini",
        &installed_files("libs/a/pytest.ini", "[pytest]\n"),
    )?;
    let diff = one_line_diff(
        "libs/a/liba/mathx.py",
        "    return x > 18",
        "    return x >= 18",
    );
    let found = classes(&root, &diff)?;
    if found.iter().any(|class| class == "exposed") {
        return Err(format!(
            "a test-only project's package name was credited: {found:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_test_of_its_own_projects_same_named_module_is_not_related() -> Result<(), String> {
    let files = [
        ("libs/a/pyproject.toml", PROJECT),
        ("libs/b/pyproject.toml", PROJECT),
        ("libs/a/common/__init__.py", ""),
        ("libs/b/common/__init__.py", ""),
        ("libs/a/common/util.py", "def f(x):\n    return x + 2\n"),
        ("libs/b/common/util.py", "def f(x):\n    return x + 100\n"),
        (
            "libs/b/tests/test_util.py",
            "from common.util import f\n\n\ndef test_f():\n    assert f(1) == 101\n",
        ),
    ];
    let root = workspace("collide", &files)?;
    let diff = one_line_diff(
        "libs/a/common/util.py",
        "    return x + 1",
        "    return x + 2",
    );
    let found = classes(&root, &diff)?;
    if found != ["no_static_path"] {
        return Err(format!("expected no_static_path, got {found:?}"));
    }
    Ok(())
}

#[test]
fn a_test_of_its_own_projects_differently_named_module_is_not_related() -> Result<(), String> {
    // #20822: the test imports its own project's `charges.f`, and the changed
    // `f` lives in the sibling project's `pricing`.
    let owner = "def f(x):\n    return x + 2\n";
    let rival = "def f(x):\n    return x + 100\n";
    let test = "from charges import f\n\n\ndef test_f():\n    assert f(1) == 101\n";
    for (charges, related) in [
        ("libs/b/charges.py", false),
        ("libs/b/src/charges.py", false),
        // Control: no directory above the test holds this one.
        ("libs/c/charges.py", true),
    ] {
        let files = [
            ("libs/a/pyproject.toml", PROJECT),
            ("libs/b/pyproject.toml", PROJECT),
            ("libs/a/pricing.py", owner),
            (charges, rival),
            ("libs/b/tests/test_charges.py", test),
        ];
        let root = workspace("own-module", &files)?;
        let diff = one_line_diff("libs/a/pricing.py", "    return x + 1", "    return x + 2");
        let found = classes(&root, &diff)?;
        if (found != ["no_static_path"]) != related {
            return Err(format!("{charges}: got {found:?}"));
        }
    }
    Ok(())
}
