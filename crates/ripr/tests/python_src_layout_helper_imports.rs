//! #17317: follow local helper-module imports when deciding whether a `src/`
//! layout still needs the bare package on `sys.path`.

#![cfg(all(feature = "lang-python", not(windows)))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

const PRICE_BASE: &str =
    "def discount(price, qty):\n    if qty >= 10:\n        return price * 0.9\n    return price\n";
const PRICE_HEAD: &str =
    "def discount(price, qty):\n    if qty >= 5:\n        return price * 0.9\n    return price\n";
const PYPROJECT: &str = "[project]\nname = \"acme\"\nversion = \"0.0.0\"\n";
const CONFIG: &str = "[languages]\nenabled = [\"python\"]\n";
const CONFIDENCE: &str = "suggested_verify_command_confidence: ";
const PATH_SETUP: &str = "import sys\nsys.path.insert(0, 'src')\n";
const TEST_BODY: &str = "\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

fn materialize(extra: &[(&str, &str)]) -> Result<(TempDirGuard, PathBuf), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-src-layout-helper-imports-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(root.clone());
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    write(&root, ".gitignore", ".venv/\n")?;
    write(&root, "ripr.toml", CONFIG)?;
    write(&root, "pyproject.toml", PYPROJECT)?;
    write(&root, "src/acme/__init__.py", "")?;
    write(&root, "src/acme/price.py", PRICE_BASE)?;
    write(
        &root,
        "tests/test_price.py",
        "from acme.price import discount\n",
    )?;
    for (file, text) in extra {
        write(&root, file, text)?;
    }
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(&root, "src/acme/price.py", PRICE_HEAD)?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    Ok((guard, root))
}

fn confidence(root: &Path) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--base", "HEAD~1", "--format", "json"])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "check failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let document: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&output.stdout))
            .map_err(|error| format!("check JSON: {error}"))?;
    let finding = document["findings"]
        .as_array()
        .and_then(|findings| {
            findings.iter().find(|finding| {
                finding["classification"] == "weakly_exposed" && finding["language"] == "python"
            })
        })
        .ok_or_else(|| "missing weakly_exposed python finding".to_string())?;
    finding["evidence"]
        .as_array()
        .and_then(|lines| {
            lines
                .iter()
                .find_map(|line| line.as_str().and_then(|line| line.strip_prefix(CONFIDENCE)))
        })
        .map(str::to_string)
        .ok_or_else(|| "missing confidence line".to_string())
}

#[test]
fn helper_importing_only_through_src_reads_high_with_package_import() -> Result<(), String> {
    let (_guard, root) = materialize(&[
        ("tests/conftest.py", PATH_SETUP),
        ("tests/__init__.py", ""),
        ("tests/helpers.py", "from src.acme.price import discount\n"),
        (
            "tests/test_price.py",
            &format!("from tests.helpers import discount{TEST_BODY}"),
        ),
    ])?;
    assert_eq!(
        confidence(&root)?,
        "high",
        "tests.helpers re-exporting through src.*"
    );
    Ok(())
}

#[test]
fn helper_importing_only_through_src_reads_high_when_conftest_loads_helper() -> Result<(), String> {
    let (_guard, root) = materialize(&[
        (
            "tests/conftest.py",
            &format!("{PATH_SETUP}from tests.helpers import discount  # noqa: F401\n"),
        ),
        ("tests/__init__.py", ""),
        ("tests/helpers.py", "from src.acme.price import discount\n"),
        (
            "tests/test_price.py",
            &format!("from src.acme.price import discount{TEST_BODY}"),
        ),
    ])?;
    assert_eq!(
        confidence(&root)?,
        "high",
        "conftest loading tests.helpers that imports only via src.*"
    );
    Ok(())
}

#[test]
fn package_import_of_helper_submodule_with_bare_import_keeps_medium() -> Result<(), String> {
    let (_guard, root) = materialize(&[
        ("tests/conftest.py", PATH_SETUP),
        ("tests/__init__.py", ""),
        ("tests/helpers.py", "from acme.price import discount\n"),
        (
            "tests/test_price.py",
            &format!("from tests import helpers{TEST_BODY}"),
        ),
    ])?;
    assert_eq!(
        confidence(&root)?,
        "medium",
        "from tests import helpers must follow tests/helpers.py"
    );
    Ok(())
}

#[test]
fn helper_importing_bare_package_keeps_medium() -> Result<(), String> {
    let (_guard, root) = materialize(&[
        ("tests/conftest.py", PATH_SETUP),
        ("tests/__init__.py", ""),
        ("tests/helpers.py", "from acme.price import discount\n"),
        (
            "tests/test_price.py",
            &format!("from tests.helpers import discount{TEST_BODY}"),
        ),
    ])?;
    assert_eq!(
        confidence(&root)?,
        "medium",
        "bare package import inside a followed helper"
    );
    Ok(())
}

#[test]
fn nested_helpers_importing_only_through_src_read_high() -> Result<(), String> {
    let (_guard, root) = materialize(&[
        ("tests/conftest.py", PATH_SETUP),
        ("tests/__init__.py", ""),
        ("tests/inner.py", "from src.acme.price import discount\n"),
        ("tests/helpers.py", "from tests.inner import discount\n"),
        (
            "tests/test_price.py",
            &format!("from tests.helpers import discount{TEST_BODY}"),
        ),
    ])?;
    assert_eq!(
        confidence(&root)?,
        "high",
        "two-level helper chain via src.*"
    );
    Ok(())
}

#[test]
fn helper_import_cycle_keeps_medium() -> Result<(), String> {
    let (_guard, root) = materialize(&[
        ("tests/conftest.py", PATH_SETUP),
        ("tests/__init__.py", ""),
        ("tests/a.py", "from tests.b import discount\n"),
        ("tests/b.py", "from tests.a import discount\n"),
        (
            "tests/test_price.py",
            &format!("from tests.a import discount{TEST_BODY}"),
        ),
    ])?;
    assert_eq!(confidence(&root)?, "medium", "cyclic helper imports");
    Ok(())
}

#[test]
fn helper_chain_beyond_depth_bound_keeps_medium() -> Result<(), String> {
    let (_guard, root) = materialize(&[
        ("tests/conftest.py", PATH_SETUP),
        ("tests/__init__.py", ""),
        ("tests/h0.py", "from tests.h1 import discount\n"),
        ("tests/h1.py", "from tests.h2 import discount\n"),
        ("tests/h2.py", "from tests.h3 import discount\n"),
        ("tests/h3.py", "from tests.h4 import discount\n"),
        ("tests/h4.py", "from tests.h5 import discount\n"),
        ("tests/h5.py", "from src.acme.price import discount\n"),
        (
            "tests/test_price.py",
            &format!("from tests.h0 import discount{TEST_BODY}"),
        ),
    ])?;
    assert_eq!(
        confidence(&root)?,
        "medium",
        "helper chain longer than the follow bound"
    );
    Ok(())
}
