//! #20828: a repository whose Python packages all sit in subfolders
//! (`libs/*/pyproject.toml`, as in langgraph) has nothing at the top that
//! names Python. `ripr check` there used to report no findings and ask for a
//! `ripr.toml`. It now reads the packages together, so a test in one package
//! counts for code in another. A root that Rust or TypeScript claims, and an
//! explicit language list, keep their own reading.

#![cfg(feature = "lang-python")]

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const RULE: &str = "def is_adult(age):\n    return age >= 18\n";
const RULE_CHANGED: &str = "def is_adult(age):\n    return age > 18\n";
const SIBLING_TEST: &str =
    "from liba.rules import is_adult\n\n\ndef test_adult():\n    assert is_adult(18) is True\n";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    /// `libs/a` holds the changed function; its only test is in `libs/b`.
    fn with(extra: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let repo = Self(std::env::temp_dir().join(format!(
            "ripr-py-nested-default-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )));
        let project = "[project]\nname = \"lib\"\nversion = \"0.0.0\"\n";
        for (path, text) in [
            ("libs/a/pyproject.toml", project),
            ("libs/a/liba/__init__.py", ""),
            ("libs/a/liba/rules.py", RULE),
            ("libs/b/pyproject.toml", project),
            ("libs/b/tests/test_rules.py", SIBLING_TEST),
        ]
        .iter()
        .chain(extra)
        {
            repo.write(path, text)?;
        }
        repo.git(&["init", "-q", "-b", "main"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "-m", "init"])?;
        repo.write("libs/a/liba/rules.py", RULE_CHANGED)?;
        Ok(repo)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let status = Command::new("git")
            .args(["-c", "user.email=a@b.c", "-c", "user.name=a"])
            .args(["-c", "commit.gpgSign=false"])
            .args(args)
            .current_dir(&self.0)
            .status()
            .map_err(|e| e.to_string())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| format!("git {args:?} failed"))
    }

    fn check(&self) -> Result<Value, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--root", ".", "--worktree", "--base", "HEAD"])
            .args(["--format", "json"])
            .current_dir(&self.0)
            .output()
            .map_err(|e| e.to_string())?;
        serde_json::from_slice(&output.stdout)
            .map_err(|e| format!("{e}: {}", String::from_utf8_lossy(&output.stderr)))
    }
}

fn python_findings(report: &Value) -> usize {
    report["findings"].as_array().map_or(0, |findings| {
        findings
            .iter()
            .filter(|finding| finding["probe"]["file"] == "libs/a/liba/rules.py")
            .count()
    })
}

#[test]
fn packages_below_a_bare_root_are_read_together() -> Result<(), String> {
    let report = Repo::with(&[("README.md", "docs\n")])?.check()?;
    assert_eq!(python_findings(&report), 1, "{report:#}");
    assert_eq!(report["preview_languages"][0]["enabled"], true);
    let tests = &report["findings"][0]["related_tests"];
    assert_eq!(
        tests[0]["file"], "libs/b/tests/test_rules.py",
        "the sibling package's test must count: {tests:#}"
    );
    Ok(())
}

#[test]
fn a_claimed_root_or_an_explicit_list_keeps_python_off() -> Result<(), String> {
    for (path, text) in [
        ("ripr.toml", "[languages]\nenabled = [\"rust\"]\n"),
        (
            "Cargo.toml",
            "[package]\nname = \"host\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("tsconfig.json", "{}\n"),
    ] {
        let report = Repo::with(&[(path, text)])?.check()?;
        assert_eq!(python_findings(&report), 0, "{path}: {report:#}");
        assert_eq!(
            report["preview_languages"][0]["enabled"], false,
            "{path} must still say Python was not read"
        );
    }
    Ok(())
}
