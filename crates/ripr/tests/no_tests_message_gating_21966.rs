//! #21966: the first-test advice stays off when ripr skipped tests the walk
//! did not index, and remains for a genuinely testless workspace.

#![cfg(all(feature = "lang-python", feature = "lang-typescript"))]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const NO_PYTHON: &str = "ripr found no Python tests in the analyzed workspace";
const NO_TYPESCRIPT: &str =
    "ripr found no TypeScript or JavaScript tests in the analyzed workspace";

const PYTHON_BASE: &[(&str, &str)] = &[
    (
        "pyproject.toml",
        "[project]\nname = \"app\"\nversion = \"0.1.0\"\n",
    ),
    ("app/__init__.py", ""),
    (
        "app/fee.py",
        "def fee(amount):\n    if amount > 100:\n        return amount / 20\n    return 5\n",
    ),
];

const TYPESCRIPT_BASE: &[(&str, &str)] = &[
    (
        "package.json",
        "{ \"name\": \"app\", \"type\": \"module\" }\n",
    ),
    (
        "src/fee.ts",
        "export function fee(amount: number): number {\n  if (amount > 100) {\n    return amount / 20;\n  }\n  return 5;\n}\n",
    ),
];

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn create(files: &[(&str, &str)], changed: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = Self(std::env::temp_dir().join(format!(
            "ripr-no-tests-gate-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )));
        for (name, text) in files {
            root.write(name, text)?;
        }
        fixture_git_ok(&root.0, &["init", "-q", "-b", "main"])?;
        fixture_git_ok(&root.0, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(&root.0, &["config", "commit.gpgsign", "false"])?;
        fixture_git_ok(&root.0, &["config", "user.name", "fixture"])?;
        fixture_git_ok(
            &root.0,
            &["config", "user.email", "fixture@example.invalid"],
        )?;
        fixture_git_ok(&root.0, &["add", "-A"])?;
        fixture_git_ok(&root.0, &["commit", "-q", "-m", "base"])?;
        let baseline = files
            .iter()
            .find(|(name, _)| *name == changed)
            .map(|(_, text)| *text)
            .ok_or_else(|| format!("{changed} missing from files"))?;
        root.write(changed, &baseline.replace("> 100", ">= 100"))?;
        Ok(root)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        std::fs::write(&path, text).map_err(|err| err.to_string())
    }

    fn report(&self) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .arg("check")
            .output()
            .map_err(|err| err.to_string())?;
        let text = String::from_utf8(output.stdout).map_err(|err| err.to_string())?;
        if !text.contains("Static exposure: no path") {
            return Err(format!("expected a no-path finding:\n{text}"));
        }
        Ok(text.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

fn holds(report: &str, wanted: &[&str], unwanted: &[&str]) -> Result<(), String> {
    for text in wanted {
        if !report.contains(text) {
            return Err(format!("missing `{text}` in:\n{report}"));
        }
    }
    for text in unwanted {
        if report.contains(text) {
            return Err(format!("unexpected `{text}` in:\n{report}"));
        }
    }
    Ok(())
}

#[test]
fn genuinely_testless_python_still_shows_no_tests_message() -> Result<(), String> {
    let report = Repo::create(PYTHON_BASE, "app/fee.py")?.report()?;
    holds(&report, &[NO_PYTHON], &["check the existing tests"])
}

#[test]
fn genuinely_testless_typescript_still_shows_no_tests_message() -> Result<(), String> {
    let report = Repo::create(TYPESCRIPT_BASE, "src/fee.ts")?.report()?;
    holds(&report, &[NO_TYPESCRIPT], &["inspect existing test calls"])
}

#[test]
fn unsigned_right_shift_does_not_suppress_no_tests_message() -> Result<(), String> {
    let mut files = TYPESCRIPT_BASE.to_vec();
    files[1] = (
        "src/fee.ts",
        "export function fee(amount: number): number {\n  if (amount > 100) {\n    return amount / 20;\n  }\n  return amount >>> 2;\n}\n",
    );
    let report = Repo::create(&files, "src/fee.ts")?.report()?;
    holds(&report, &[NO_TYPESCRIPT], &["inspect existing test calls"])
}

#[cfg(unix)]
#[test]
fn a_symlinked_python_tests_tree_keeps_ordinary_wording() -> Result<(), String> {
    let outside = tempfile::tempdir().map_err(|err| err.to_string())?;
    std::fs::create_dir_all(outside.path().join("cases")).map_err(|err| err.to_string())?;
    std::fs::write(
        outside.path().join("cases/test_fee.py"),
        "from app.fee import fee\n\n\ndef test_fee():\n    assert fee(50) == 5\n",
    )
    .map_err(|err| err.to_string())?;
    let repo = Repo::create(PYTHON_BASE, "app/fee.py")?;
    std::os::unix::fs::symlink(outside.path().join("cases"), repo.0.join("tests"))
        .map_err(|err| err.to_string())?;
    let report = repo.report()?;
    let _ = std::fs::remove_dir_all(outside.path());
    holds(&report, &["check the existing tests"], &[NO_PYTHON])
}

#[test]
fn excluded_test_patterns_keep_ordinary_wording() -> Result<(), String> {
    let mut python: Vec<(&str, &str)> = PYTHON_BASE.to_vec();
    python.push((
        "ripr.toml",
        "[languages.python]\nexcluded_file_patterns = [\"tests/**\"]\n",
    ));
    python.push((
        "tests/test_fee.py",
        "from app.fee import fee\n\n\ndef test_fee():\n    assert fee(50) == 5\n",
    ));
    let py = Repo::create(&python, "app/fee.py")?.report()?;
    holds(&py, &["check the existing tests"], &[NO_PYTHON])?;

    let mut ts: Vec<(&str, &str)> = TYPESCRIPT_BASE.to_vec();
    ts.push((
        "ripr.toml",
        "[languages.typescript]\nexcluded_file_patterns = [\"tests/**\"]\n",
    ));
    ts.push((
        "tests/fee.test.ts",
        "import { fee } from '../src/fee.js';\n\n\ntest('fee', () => { fee(50); });\n",
    ));
    let ts_report = Repo::create(&ts, "src/fee.ts")?.report()?;
    holds(
        &ts_report,
        &["inspect existing test calls"],
        &[NO_TYPESCRIPT],
    )
}

#[test]
fn tests_under_a_skipped_directory_keep_ordinary_wording() -> Result<(), String> {
    let mut python: Vec<(&str, &str)> = PYTHON_BASE.to_vec();
    python.push((
        "vendor/test_fee.py",
        "from app.fee import fee\n\n\ndef test_fee():\n    assert fee(50) == 5\n",
    ));
    let py = Repo::create(&python, "app/fee.py")?.report()?;
    holds(&py, &["check the existing tests"], &[NO_PYTHON])?;

    let mut ts: Vec<(&str, &str)> = TYPESCRIPT_BASE.to_vec();
    ts.push((
        "vendor/fee.test.ts",
        "import { fee } from '../src/fee.js';\n\n\ntest('fee', () => { fee(50); });\n",
    ));
    let ts_report = Repo::create(&ts, "src/fee.ts")?.report()?;
    holds(
        &ts_report,
        &["inspect existing test calls"],
        &[NO_TYPESCRIPT],
    )
}

#[test]
fn custom_pytest_collection_names_keep_ordinary_wording() -> Result<(), String> {
    let mut files: Vec<(&str, &str)> = PYTHON_BASE.to_vec();
    files.push(("pytest.ini", "[pytest]\npython_functions = check_*\n"));
    files.push((
        "checks/run.py",
        "from app.fee import fee\n\n\ndef check_fee():\n    assert fee(50) == 5\n",
    ));
    let report = Repo::create(&files, "app/fee.py")?.report()?;
    holds(&report, &["check the existing tests"], &[NO_PYTHON])
}

#[test]
fn doctest_markers_in_production_source_keep_ordinary_wording() -> Result<(), String> {
    let mut files: Vec<(&str, &str)> = PYTHON_BASE.to_vec();
    files[2] = (
        "app/fee.py",
        "def fee(amount):\n    \"\"\"\n    >>> fee(50)\n    5\n    \"\"\"\n    if amount > 100:\n        return amount / 20\n    return 5\n",
    );
    let report = Repo::create(&files, "app/fee.py")?.report()?;
    holds(&report, &["check the existing tests"], &[NO_PYTHON])
}
