//! #13723: a changed literal fallback in `os.environ.get` read through the
//! built binary. The related pytest test's own `monkeypatch.delenv` or
//! `monkeypatch.setenv` must not make its file count as a writer of the
//! owner module's attributes, or the reading never fires outside the unit
//! harness. Any other dynamic writer in the workspace keeps the abstention.

#![cfg(feature = "lang-python")]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const OWNER_OLD: &str =
    "import os\n\n\ndef cache_dir():\n    return os.environ.get(\"CACHE_DIR\", \"/tmp/cache\")\n";
const OLD_DEFAULT: &str = "\"/tmp/cache\")";
const NEW_DEFAULT: &str = "\"/var/cache\")";

const ABSENT_TEST: &str = "from idioms.env_fallback import cache_dir\n\n\ndef test_cache_dir(monkeypatch):\n    monkeypatch.delenv(\"CACHE_DIR\", raising=False)\n    assert cache_dir() == \"/tmp/cache\"\n";
const SUPPLIED_TEST: &str = "from idioms.env_fallback import cache_dir\n\n\ndef test_cache_dir(monkeypatch):\n    monkeypatch.setenv(\"CACHE_DIR\", \"/tmp/cache\")\n    assert cache_dir() == \"/tmp/cache\"\n";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

impl Repo {
    /// `extra` are further workspace files committed in the base.
    fn create(test: &str, extra: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-python-env-default-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self(root);
        repo.write(".gitignore", "__pycache__/\ntarget/\n")?;
        repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
        repo.write("idioms/__init__.py", "")?;
        repo.write("idioms/env_fallback.py", OWNER_OLD)?;
        repo.write("tests/test_env_fallback.py", test)?;
        for (name, text) in extra {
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
        if !OWNER_OLD.contains(OLD_DEFAULT) {
            return Err("the owner fixture must carry the old fallback".to_string());
        }
        repo.write(
            "idioms/env_fallback.py",
            &OWNER_OLD.replace(OLD_DEFAULT, NEW_DEFAULT),
        )?;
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

    /// The one finding's classification and its full JSON text.
    fn finding(&self) -> Result<(String, String), String> {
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
        let text = finding.to_string();
        if !text.contains("idioms/env_fallback.py::cache_dir") {
            return Err(format!("the finding must be owned by `cache_dir`: {text}"));
        }
        let class = finding
            .get("classification")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("finding must carry a classification: {text}"))?;
        Ok((class, text))
    }
}

#[test]
fn deleted_key_with_exact_pin_reads_exposed_through_the_cli() -> Result<(), String> {
    let (class, text) = Repo::create(ABSENT_TEST, &[])?.finding()?;
    if class != "exposed" || !text.contains("environment_default: `CACHE_DIR`") {
        return Err(format!(
            "with the key deleted the pin fails on the new fallback; got {class}: {text}"
        ));
    }
    Ok(())
}

#[test]
fn supplied_key_reads_weakly_exposed_with_the_absent_key_discriminator() -> Result<(), String> {
    let (class, text) = Repo::create(SUPPLIED_TEST, &[])?.finding()?;
    if class != "weakly_exposed" || !text.contains("environment key `CACHE_DIR` absent") {
        return Err(format!(
            "the supplied value hides the fallback on both versions; got {class}: {text}"
        ));
    }
    Ok(())
}

/// Another test of the same file replaces the owner with `monkeypatch.setattr`:
/// that file is a real attribute writer, so its words keep counting.
#[test]
fn setattr_beside_the_related_test_keeps_the_abstention() -> Result<(), String> {
    let test = format!(
        "{ABSENT_TEST}\n\ndef test_other(monkeypatch):\n    monkeypatch.setattr(\"idioms.env_fallback.cache_dir\", lambda: \"/tmp/cache\")\n"
    );
    let (class, text) = Repo::create(&test, &[])?.finding()?;
    if class == "exposed" || text.contains("environment_default:") {
        return Err(format!(
            "a setattr writer must keep the limit; got {class}: {text}"
        ));
    }
    Ok(())
}

/// A test-side helper that receives the fixture can do anything with it.
#[test]
fn fixture_passed_to_a_writing_helper_keeps_the_abstention() -> Result<(), String> {
    let helper = (
        "tests/helpers.py",
        "from idioms import env_fallback\n\n\ndef pin(mp):\n    mp.setattr(env_fallback, \"cache_dir\", lambda: \"/tmp/cache\")\n",
    );
    let (class, text) = Repo::create(ABSENT_TEST, &[helper])?.finding()?;
    if class == "exposed" || text.contains("environment_default:") {
        return Err(format!(
            "a writing helper must keep the limit; got {class}: {text}"
        ));
    }
    Ok(())
}

/// A plain attribute assignment in a file that also sets environment keys
/// still counts as a write of the owner's name.
#[test]
fn attribute_assignment_in_an_environment_only_file_keeps_the_abstention() -> Result<(), String> {
    let other = (
        "tests/test_more.py",
        "from idioms import env_fallback\n\n\ndef test_y(monkeypatch):\n    monkeypatch.setenv(\"CACHE_DIR\", \"x\")\n    env_fallback.cache_dir = lambda: \"/tmp/cache\"\n",
    );
    let (class, text) = Repo::create(ABSENT_TEST, &[other])?.finding()?;
    if class == "exposed" || text.contains("environment_default:") {
        return Err(format!(
            "an attribute write must keep the limit; got {class}: {text}"
        ));
    }
    Ok(())
}
