//! #10761: a module-level Hypothesis state-machine registration
//! (`TestCounter = CounterMachine.TestCase`) whose machine class calls the
//! changed owner is read through the real `check` path, including the
//! persisted file facts on a second run. The owner reads `static_unknown`
//! with the `property_based_test` limit, never a confident `no_static_path`.
//! The control drops the registration line, so pytest collects nothing from
//! the machine and `no_static_path` stays.

#![cfg(feature = "lang-python")]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const OWNER_OLD: &str = "def increment(value):\n    return value + 1\n";
const MACHINE: &str = "from hypothesis.stateful import RuleBasedStateMachine, invariant, rule\nfrom fx.core import increment\n\n\nclass CounterMachine(RuleBasedStateMachine):\n    def __init__(self):\n        super().__init__()\n        self.actual = 0\n\n    @rule()\n    def advance(self):\n        self.actual = increment(self.actual)\n\n    @invariant()\n    def agrees(self):\n        assert self.actual >= 0\n";
const REGISTER: &str = "\n\nTestCounter = CounterMachine.TestCase\n";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

impl Repo {
    fn create(old: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-python-state-machine-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self(root);
        repo.write(".gitignore", "__pycache__/\ntarget/\n")?;
        repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
        repo.write(
            "pyproject.toml",
            "[project]\nname = \"fx\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
        )?;
        repo.write("src/fx/__init__.py", "")?;
        repo.write("src/fx/core.py", old)?;
        repo.write("tests/test_t.py", test)?;
        let root = &repo.0;
        fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
        fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
        fixture_git_ok(root, &["config", "user.name", "fixture"])?;
        fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
        fixture_git_ok(root, &["add", "-A"])?;
        fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
        repo.write("src/fx/core.py", &old.replace("value + 1", "value + 2"))?;
        fixture_git_ok(root, &["commit", "-q", "-am", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())
    }

    /// The one finding's class and its named static limit, if any.
    fn reading(&self) -> Result<(String, Option<String>), String> {
        let output: Output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--base", "HEAD~1", "--format", "json"])
            .output()
            .map_err(|error| error.to_string())?;
        let value: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
        let findings = value
            .get("findings")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "check json must carry findings".to_string())?;
        let [finding] = findings.as_slice() else {
            return Err(format!("exactly one finding expected: {findings:?}"));
        };
        let class = finding
            .get("classification")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("finding must carry a classification: {finding}"))?;
        let limit = finding
            .get("static_limit_kind")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        Ok((class, limit))
    }
}

#[test]
fn registered_state_machine_reads_static_unknown_cold_and_from_stored_facts() -> Result<(), String>
{
    let repo = Repo::create(OWNER_OLD, &format!("{MACHINE}{REGISTER}"))?;
    for run in ["first", "second"] {
        let (class, limit) = repo.reading()?;
        if class != "static_unknown" || limit.as_deref() != Some("property_based_test") {
            return Err(format!(
                "{run} run: the registered machine calls increment, so the reading must be static_unknown with property_based_test; got {class} {limit:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn unregistered_state_machine_keeps_no_static_path() -> Result<(), String> {
    let repo = Repo::create(OWNER_OLD, MACHINE)?;
    let (class, limit) = repo.reading()?;
    if class != "no_static_path" || limit.is_some() {
        return Err(format!(
            "without the registration pytest collects nothing from the machine, so no_static_path stays; got {class} {limit:?}"
        ));
    }
    Ok(())
}
