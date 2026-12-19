//! #13761: nested Python packages surface consistently in JSON, agent, pilot
//! routing and (via unit tests) LSP notices.

#![cfg(feature = "lang-python")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    top: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.top);
    }
}

impl Fixture {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let top = std::env::temp_dir().join(format!(
            "ripr-py-nested-parity-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let fixture = Self { top };
        for (path, text) in [
            (
                "libs/a/pyproject.toml",
                "[project]\nname = \"liba\"\nversion = \"0.0.0\"\n",
            ),
            ("libs/a/liba/__init__.py", ""),
            (
                "libs/a/liba/mathx.py",
                "def is_adult(age):\n    return age >= 18\n",
            ),
            (
                "libs/b/pyproject.toml",
                "[project]\nname = \"libb\"\nversion = \"0.0.0\"\n",
            ),
            ("libs/b/libb/__init__.py", ""),
            (
                "libs/b/libb/ship.py",
                "def heavy(weight):\n    return weight > 10\n",
            ),
        ] {
            fixture.write(path, text)?;
        }
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["commit", "-q", "-m", "init"],
        ] {
            fixture.git(args)?;
        }
        Ok(fixture)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let path = self.top.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let status = Command::new("git")
            .args(["-c", "user.email=a@b.c", "-c", "user.name=a"])
            .args(args)
            .current_dir(&self.top)
            .status()
            .map_err(|e| e.to_string())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| format!("git {args:?} failed"))
    }

    fn ripr(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(args)
            .current_dir(&self.top)
            .env("NO_COLOR", "1")
            .output()
            .map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

#[test]
fn json_agent_and_pilot_agree_on_single_nested_package_root() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.write(
        "libs/b/libb/ship.py",
        "def heavy(weight):\n    return weight > 12\n",
    )?;

    let json = fixture.ripr(&[
        "check",
        "--root",
        ".",
        "--worktree",
        "--base",
        "HEAD",
        "--format",
        "json",
    ])?;
    let report: serde_json::Value =
        serde_json::from_str(&json).map_err(|err| format!("json parse: {err}"))?;
    let row = &report["preview_languages"][0];
    assert_eq!(row["language"], "python");
    assert_eq!(
        row["nested_packages"],
        serde_json::json!(["libs/a", "libs/b"])
    );
    assert_eq!(
        row["nested_packages_with_changes"],
        serde_json::json!(["libs/b"])
    );
    let suggested = row["suggested_check_root"]
        .as_str()
        .ok_or("missing suggested_check_root")?;
    assert!(
        suggested.ends_with("/libs/b") || suggested.ends_with("\\libs\\b"),
        "got {suggested}"
    );

    let agent = fixture.ripr(&[
        "check",
        "--root",
        ".",
        "--worktree",
        "--base",
        "HEAD",
        "--format",
        "agent",
    ])?;
    assert!(agent.contains("preview_python_nested_packages=libs/a,libs/b\n"));
    assert!(agent.contains("preview_python_nested_changed=libs/b\n"));
    assert!(agent.contains("preview_python_check_root="));

    let pilot = fixture.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("libs/b") && pilot.contains("ripr check --root"),
        "pilot should route Python check to the nested package; got:\n{pilot}"
    );
    Ok(())
}

#[test]
fn multi_package_changes_omit_suggested_root_in_json_and_agent() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.write(
        "libs/a/liba/mathx.py",
        "def is_adult(age):\n    return age > 18\n",
    )?;
    fixture.write(
        "libs/b/libb/ship.py",
        "def heavy(weight):\n    return weight > 12\n",
    )?;

    let json = fixture.ripr(&[
        "check",
        "--root",
        ".",
        "--worktree",
        "--base",
        "HEAD",
        "--format",
        "json",
    ])?;
    let report: serde_json::Value =
        serde_json::from_str(&json).map_err(|err| format!("json parse: {err}"))?;
    let row = &report["preview_languages"][0];
    assert_eq!(
        row["nested_packages_with_changes"],
        serde_json::json!(["libs/a", "libs/b"])
    );
    assert!(row.get("suggested_check_root").is_none());

    let agent = fixture.ripr(&[
        "check",
        "--root",
        ".",
        "--worktree",
        "--base",
        "HEAD",
        "--format",
        "agent",
    ])?;
    assert!(agent.contains("preview_python_nested_changed=libs/a,libs/b\n"));
    assert!(!agent.contains("preview_python_check_root="));
    Ok(())
}
