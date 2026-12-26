//! #20297: in a Python or TypeScript project without tests, `ripr check` sent
//! a newcomer to "the existing tests" and asked them to look for a call ripr
//! does not trace. There was nothing to look at. The report now asks for a
//! first test, as it already did for Rust. The controls keep the ordinary
//! wording as soon as any file may hold a test.

#![cfg(all(feature = "lang-python", feature = "lang-typescript"))]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const PYTHON: &[(&str, &str)] = &[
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
const TYPESCRIPT: &[(&str, &str)] = &[
    (
        "package.json",
        "{ \"name\": \"app\", \"type\": \"module\" }\n",
    ),
    (
        "src/fee.ts",
        "export function fee(amount: number): number {\n  if (amount > 100) {\n    return amount / 20;\n  }\n  return 5;\n}\n",
    ),
];

const PYTHON_TEST: &str =
    "from app.fee import fee\n\n\ndef test_fee():\n    assert fee(100) == 5\n";
const TYPESCRIPT_TEST: &str = "import { expect, test } from 'vitest';\nimport { fee } from '../src/fee';\ntest('fee', () => { expect(fee(100)).toBe(5); });\n";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

impl Repo {
    /// Commits `files` and `extra`, then changes the boundary in `changed`.
    fn create(
        files: &[(&str, &str)],
        extra: &[(&str, &str)],
        changed: &str,
    ) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let repo = Self(std::env::temp_dir().join(format!(
            "ripr-first-test-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )));
        for (name, text) in files.iter().chain(extra) {
            repo.write(name, text)?;
        }
        let root = &repo.0;
        fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
        fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
        fixture_git_ok(root, &["config", "user.name", "fixture"])?;
        fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
        fixture_git_ok(root, &["add", "-A"])?;
        fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
        let old = files
            .iter()
            .find(|(name, _)| *name == changed)
            .map(|(_, text)| *text)
            .ok_or_else(|| format!("{changed} is not one of the files"))?;
        repo.write(changed, &old.replace("> 100", ">= 100"))?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())
    }

    /// The human report with its line wrapping undone.
    fn report(&self) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .arg("check")
            .output()
            .map_err(|error| error.to_string())?;
        let text = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
        if !text.contains("Static exposure: no path") {
            return Err(format!("the change must read as no path:\n{text}"));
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
fn a_python_project_without_tests_is_asked_for_a_first_test() -> Result<(), String> {
    let report = Repo::create(PYTHON, &[], "app/fee.py")?.report()?;
    holds(
        &report,
        &[
            "State: ripr found no Python tests in the analyzed workspace",
            "Safe next action: write a first Python test for `fee`",
            "so none calls `fee(`; add a test that calls the changed owner",
            "Case to include: `amount == 100`; there `>` and `>=` can differ",
        ],
        &["existing test", "A test may already exercise"],
    )
}

#[test]
fn a_typescript_project_without_tests_is_asked_for_a_first_test() -> Result<(), String> {
    let report = Repo::create(TYPESCRIPT, &[], "src/fee.ts")?.report()?;
    holds(
        &report,
        &[
            "State: ripr found no TypeScript or JavaScript tests in the analyzed workspace",
            "Safe next action: write a first TypeScript or JavaScript test for `fee`",
            "so none calls `fee(`; add a test that calls the changed owner",
            "Case to include: `amount == 100`; there `>` and `>=` can differ",
        ],
        &["existing test", "A test may already exercise"],
    )
}

/// One case per reason to look before writing a test: an indexed test of
/// something else, a file in a test directory ripr reads no test from, and a
/// suite under a name ripr does not index.
#[test]
fn a_project_that_may_hold_tests_keeps_the_ordinary_wording() -> Result<(), String> {
    let python: &[(&str, &str)] = &[
        (
            "tests/test_other.py",
            "def test_other():\n    assert 1 + 1 == 2\n",
        ),
        ("tests/run_checks.py", "print('checks')\n"),
        (
            "checks/fee_checks.py",
            "import unittest\n\n\nclass Checks(unittest.TestCase):\n    pass\n",
        ),
        (
            "checks/check_fee.py",
            "from app.fee import other\n\n\ndef test_other():\n    assert other() == 1\n",
        ),
        (
            "checks/fee_spec.py",
            "from nose.tools import eq_\n\n\ndef should_add():\n    eq_(1 + 1, 2)\n",
        ),
        ("app/build/test_fee.py", PYTHON_TEST),
        ("env/test_fee.py", PYTHON_TEST),
        (
            "app/other.py",
            "def other():\n    \"\"\"\n    >>> other()\n    1\n    \"\"\"\n    return 1\n",
        ),
    ];
    for extra in python {
        let report = Repo::create(PYTHON, std::slice::from_ref(extra), "app/fee.py")?.report()?;
        holds(
            &report,
            &["check the existing tests"],
            &["found no Python tests"],
        )
        .map_err(|error| format!("{}: {error}", extra.0))?;
    }
    let typescript: &[(&str, &str)] = &[
        (
            "src/other.test.ts",
            "import { expect, test } from 'vitest';\ntest('other', () => { expect(1 + 1).toBe(2); });\n",
        ),
        ("test/run.ts", "console.log('checks');\n"),
        (
            "checks/fee.ts",
            "import assert from 'node:assert';\nassert.ok(true);\n",
        ),
        (
            "checks/strict.ts",
            "import assert from 'assert/strict';\nassert.equal(1 + 1, 2);\n",
        ),
        (
            "checks/japa.ts",
            "import { test } from '@japa/runner';\ntest('other', ({ assert }) => { assert.equal(1 + 1, 2); });\n",
        ),
        ("src/build/fee.test.ts", TYPESCRIPT_TEST),
        ("vendor/fee.test.ts", TYPESCRIPT_TEST),
        (
            "checks/chai.ts",
            "import { expect } from \"chai\";\nexpect(1 + 1).to.equal(2);\n",
        ),
        (
            "checks/plain.ts",
            "import assert from \"assert\";\nassert.equal(1 + 1, 2);\n",
        ),
        (
            "checks/globals.ts",
            "describe('other', () => { it('adds', () => { expect(1 + 1).toBe(2); }); });\n",
        ),
        (
            "src/check.ts",
            "Deno.test('other', () => { if (1 + 1 !== 2) throw new Error('x'); });\n",
        ),
        (
            "check/index.js",
            "import test from 'tape';\ntest('other', (t) => { t.equal(1 + 1, 2); t.end(); });\n",
        ),
        (
            "check/uvu.js",
            "import { test } from \"uvu\";\ntest('other', () => {});\ntest.run();\n",
        ),
    ];
    for extra in typescript {
        let report =
            Repo::create(TYPESCRIPT, std::slice::from_ref(extra), "src/fee.ts")?.report()?;
        holds(
            &report,
            &["inspect existing test calls"],
            &["found no TypeScript or JavaScript tests"],
        )
        .map_err(|error| format!("{}: {error}", extra.0))?;
    }
    Ok(())
}

/// A test that `excluded_file_patterns` leaves out was passed over, not absent.
#[test]
fn a_test_the_configuration_excludes_keeps_the_ordinary_wording() -> Result<(), String> {
    let python = Repo::create(
        PYTHON,
        &[
            ("app/test_fee.py", PYTHON_TEST),
            (
                "ripr.toml",
                "[languages]\nenabled = [\"python\"]\n\n[languages.python]\nexcluded_file_patterns = [\"**/test_*.py\"]\n",
            ),
        ],
        "app/fee.py",
    )?;
    holds(
        &python.report()?,
        &["check the existing tests"],
        &["found no Python tests", "Case to include"],
    )?;
    let typescript = Repo::create(
        TYPESCRIPT,
        &[
            ("src/fee.test.ts", TYPESCRIPT_TEST),
            (
                "ripr.toml",
                "[languages]\nenabled = [\"typescript\"]\n\n[languages.typescript]\nexcluded_file_patterns = [\"**/*.test.ts\"]\n",
            ),
        ],
        "src/fee.ts",
    )?;
    holds(
        &typescript.report()?,
        &["inspect existing test calls"],
        &["found no TypeScript or JavaScript tests", "Case to include"],
    )
}

/// Folders a tool writes hold no test of the project, so they change nothing.
#[test]
fn folders_a_tool_writes_do_not_hide_the_first_test() -> Result<(), String> {
    let python = Repo::create(
        PYTHON,
        &[
            ("venv/pyvenv.cfg", "home = /usr/bin\n"),
            ("venv/lib/test_other.py", PYTHON_TEST),
            ("app/__pycache__/test_other.py", PYTHON_TEST),
        ],
        "app/fee.py",
    )?;
    holds(
        &python.report()?,
        &["Case to include: `amount == 100`"],
        &[],
    )?;
    let typescript = Repo::create(
        TYPESCRIPT,
        &[("node_modules/other/other.test.ts", TYPESCRIPT_TEST)],
        "src/fee.ts",
    )?;
    holds(
        &typescript.report()?,
        &["Case to include: `amount == 100`"],
        &[],
    )
}
