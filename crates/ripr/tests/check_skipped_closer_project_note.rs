//! #17531: an implicit `ripr check` run from inside a Python package below a
//! Cargo workspace analyzes the workspace root. When Python is not enabled
//! there, as for a sample package in `examples/`, stderr names the package and
//! the `--root` spelling that analyzes it. The note stays quiet when the root
//! analyzes Python, which it does by itself for a package outside sample, test
//! and documentation directories (#22769), and when `--root` is explicit.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

/// A Cargo workspace with `py/pkg` as a Python package, committed, plus a
/// working-tree edit of the package's source.
fn materialize(extra: &[(&str, &str)]) -> Result<(TempDirGuard, PathBuf), String> {
    materialize_below("py", extra)
}

/// The same repository with the Python package at `<dir>/pkg`.
fn materialize_below(dir: &str, extra: &[(&str, &str)]) -> Result<(TempDirGuard, PathBuf), String> {
    let launch = std::env::temp_dir().join(format!(
        "ripr-closer-project-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(launch.clone());
    let root = launch.join("repo");
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n",
    )?;
    write(
        &root,
        "crates/core/Cargo.toml",
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(
        &root,
        "crates/core/src/lib.rs",
        "pub fn one() -> i32 {\n    1\n}\n",
    )?;
    write(
        &root,
        &format!("{dir}/pkg/pyproject.toml"),
        "[project]\nname = \"pkg\"\nversion = \"0.1.0\"\n",
    )?;
    write(&root, &format!("{dir}/pkg/src/pkg/__init__.py"), "")?;
    write(
        &root,
        &format!("{dir}/pkg/src/pkg/ship.py"),
        "def heavy(weight):\n    return weight > 10\n",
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
    write(
        &root,
        &format!("{dir}/pkg/src/pkg/ship.py"),
        "def heavy(weight):\n    return weight >= 10\n",
    )?;
    Ok((guard, root))
}

fn check_stderr(cwd: &Path, extra_args: &[&str]) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(cwd)
        .args(["check", "--base", "HEAD", "--format", "agent"])
        .args(extra_args)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stderr).into_owned())
}

const NOTE: &str = "is a Python project (pyproject.toml)";

#[cfg(feature = "lang-python")]
#[test]
fn a_run_inside_a_sample_python_package_below_a_rust_root_names_the_package() -> Result<(), String>
{
    let (_guard, root) = materialize_below("examples", &[])?;
    let stderr = check_stderr(&root.join("examples/pkg/src/pkg"), &[])?;
    assert!(stderr.contains("resolved workspace root to"), "{stderr}");
    assert!(stderr.contains(NOTE), "{stderr}");
    assert!(stderr.contains("Pass `--root ../..`"), "{stderr}");
    let stderr = check_stderr(&root.join("examples/pkg"), &[])?;
    assert!(stderr.contains("Pass `--root .`"), "{stderr}");
    Ok(())
}

#[test]
fn the_note_stays_quiet_when_the_root_analyzes_python_or_root_is_explicit() -> Result<(), String> {
    let (_guard, root) = materialize(&[(
        "ripr.toml",
        "[languages]\nenabled = [\"rust\", \"python\"]\n",
    )])?;
    let stderr = check_stderr(&root.join("py/pkg"), &[])?;
    assert!(stderr.contains("resolved workspace root to"), "{stderr}");
    assert!(!stderr.contains(NOTE), "{stderr}");

    // With no list, the package itself turns Python on (#22769).
    if cfg!(feature = "lang-python") {
        let (_guard, root) = materialize(&[])?;
        let stderr = check_stderr(&root.join("py/pkg"), &[])?;
        assert!(stderr.contains("resolved workspace root to"), "{stderr}");
        assert!(!stderr.contains(NOTE), "{stderr}");
    }

    let (_guard, root) = materialize_below("examples", &[])?;
    let stderr = check_stderr(&root.join("examples/pkg"), &["--root", ".."])?;
    assert!(!stderr.contains(NOTE), "{stderr}");
    Ok(())
}

/// #17722 review: `--root` moves the analysis root but keeps `ripr.toml`
/// discovery, so a package that inherits a Rust-only language list is not
/// offered as `--root .`; the note names the language list instead.
#[test]
fn an_inherited_rust_only_language_list_is_named_instead_of_a_root() -> Result<(), String> {
    let (_guard, root) = materialize(&[("ripr.toml", "[languages]\nenabled = [\"rust\"]\n")])?;
    let stderr = check_stderr(&root.join("py/pkg"), &[])?;
    assert!(stderr.contains(NOTE), "{stderr}");
    if cfg!(not(feature = "lang-python")) {
        return assert_names_missing_feature(&stderr, "lang-python");
    }
    assert!(!stderr.contains("Pass `--root"), "{stderr}");
    assert!(stderr.contains("`[languages] enabled`"), "{stderr}");
    Ok(())
}

/// #17722 review: a pnpm workspace whose members live outside the directories
/// JavaScript detection reads is not offered; the package itself is.
#[cfg(feature = "lang-typescript")]
#[test]
fn a_pnpm_workspace_detection_skips_offers_the_package_instead() -> Result<(), String> {
    let (_guard, root) = materialize(&[
        ("web/pnpm-workspace.yaml", "packages:\n  - 'clients/*'\n"),
        (
            "web/clients/shop/package.json",
            "{\"name\": \"shop\", \"version\": \"0.1.0\"}\n",
        ),
        (
            "web/clients/shop/src/cart.js",
            "export function total(n) {\n  return n > 1;\n}\n",
        ),
    ])?;
    let stderr = check_stderr(&root.join("web/clients/shop"), &[])?;
    assert!(stderr.contains("(pnpm-workspace.yaml)"), "{stderr}");
    assert!(stderr.contains("Pass `--root .` to analyze `"), "{stderr}");
    assert!(!stderr.contains("--root ../.."), "{stderr}");
    Ok(())
}

/// A build without a language's adapter cannot analyze it at any root, so the
/// note names the missing Cargo feature and offers neither a `--root` nor the
/// language list.
fn assert_names_missing_feature(stderr: &str, feature: &str) -> Result<(), String> {
    let named = stderr.contains(&format!("built without Cargo feature `{feature}`"));
    let misdirected = stderr.contains("Pass `--root") || stderr.contains("`[languages] enabled`");
    if named && !misdirected {
        Ok(())
    } else {
        Err(format!(
            "expected only the missing `{feature}`; got:\n{stderr}"
        ))
    }
}

#[cfg(not(feature = "lang-python"))]
#[test]
fn a_build_without_python_names_its_missing_feature() -> Result<(), String> {
    let (_guard, root) = materialize(&[])?;
    let stderr = check_stderr(&root.join("py/pkg/src/pkg"), &[])?;
    assert!(stderr.contains(NOTE), "{stderr}");
    assert_names_missing_feature(&stderr, "lang-python")
}
