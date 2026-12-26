//! `ripr check --committed` answers for the commit, so an uncommitted edit to
//! a configuration file must not move its findings (#21936). Each edit below
//! does move the working-tree reading, which shows that the file matters.

#[path = "common/fixture_git.rs"]
mod fixture_git;

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The part of a finding this contract compares.
type Verdict = (String, serde_json::Value);

impl TempRepo {
    /// `files` committed, then `changed` committed on top.
    fn create(files: &[(&str, &str)], changed: (&str, &str)) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let repo = Self {
            root: std::env::temp_dir().join(format!(
                "ripr-committed-config-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            )),
        };
        for (path, text) in files {
            repo.write(path, text)?;
        }
        repo.git(&["init", "-q"])?;
        repo.git(&["config", "core.autocrlf", "false"])?;
        repo.git(&["add", "-A", "-f"])?;
        repo.git(&["commit", "-q", "-m", "before"])?;
        repo.write(changed.0, changed.1)?;
        repo.git(&["commit", "-q", "-a", "-m", "after"])?;
        Ok(repo)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let mut full = vec![
            "-c",
            "user.name=ripr",
            "-c",
            "user.email=ripr@example.invalid",
        ];
        full.extend_from_slice(args);
        fixture_git::fixture_git_ok(&self.root, &full)
    }

    /// The findings of one `ripr check` in `mode`, run from the root.
    fn findings(&self, mode: &str) -> Result<Vec<Verdict>, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", mode, "--base", "HEAD~1", "--json"])
            .current_dir(&self.root)
            .output()
            .map_err(|error| format!("run ripr check {mode}: {error}"))?;
        let report: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|error| {
                format!(
                    "ripr check {mode} JSON: {error}; stderr: {}",
                    String::from_utf8_lossy(&output.stderr)
                )
            })?;
        // A warm run must not answer from a cache the other mode wrote.
        let _ = std::fs::remove_dir_all(self.root.join("target"));
        report["findings"]
            .as_array()
            .ok_or_else(|| format!("ripr check {mode} has no findings array"))?
            .iter()
            .map(|finding| {
                finding["classification"]
                    .as_str()
                    .map(|class| (class.to_string(), finding.clone()))
                    .ok_or_else(|| "finding has no classification".to_string())
            })
            .collect()
    }

    /// Make each uncommitted edit in turn. The committed reading must stay
    /// what the clean tree gave, and the working-tree reading must move.
    fn assert_edits_stay_out(&self, class: &str, edits: &[(&str, &str)]) -> Result<(), String> {
        let clean = self.findings("--committed")?;
        assert!(
            !clean.is_empty() && clean.iter().all(|(found, _)| found == class),
            "the clean commit reads {class}: {clean:#?}"
        );
        for (path, text) in edits {
            let full = self.root.join(path);
            let before = std::fs::read(&full).ok();
            self.write(path, text)?;
            assert_eq!(
                self.findings("--committed")?,
                clean,
                "an uncommitted {path} moved the committed reading"
            );
            assert_ne!(
                self.findings("--worktree")?,
                clean,
                "{path} should move the working-tree reading"
            );
            match before {
                Some(bytes) => std::fs::write(&full, bytes).map_err(|error| error.to_string())?,
                None => std::fs::remove_file(&full).map_err(|error| error.to_string())?,
            }
        }
        Ok(())
    }
}

#[test]
#[cfg(feature = "lang-python")]
fn uncommitted_python_test_configuration_stays_out_of_a_committed_check() -> Result<(), String> {
    let repo = TempRepo::create(
        &[
            ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
            (
                "pyproject.toml",
                "[project]\nname = \"fees\"\nversion = \"0\"\n",
            ),
            ("src/fees.py", "def fee(amount):\n    return amount + 1\n"),
            (
                "tests/test_fees.py",
                "from src.fees import fee\n\n\ndef test_fee():\n    assert fee(3) == 5\n",
            ),
        ],
        ("src/fees.py", "def fee(amount):\n    return amount + 2\n"),
    )?;
    repo.assert_edits_stay_out(
        "exposed",
        &[
            (
                "pyproject.toml",
                "[project]\nname = \"fees\"\nversion = \"0\"\n\n[tool.pytest.ini_options]\npython_functions = \"check_*\"\n",
            ),
            ("pytest.ini", "[pytest]\npython_functions = check_*\n"),
            ("tests/pytest.ini", "[pytest]\npython_functions = check_*\n"),
            ("setup.cfg", "[tool:pytest]\npython_functions = check_*\n"),
            ("tox.ini", "[pytest]\npython_functions = check_*\n"),
            ("conftest.py", "collect_ignore_glob = [\"*\"]\n"),
        ],
    )
}

#[test]
fn uncommitted_cargo_configuration_stays_out_of_a_committed_check() -> Result<(), String> {
    const MANIFEST: &str =
        "[package]\nname = \"degrees\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";
    let source = |offset: &str| {
        format!(
            "pub struct Celsius(pub i32);\n\n#[derive(Debug, PartialEq)]\npub struct Fahrenheit(pub i32);\n\n\
             impl From<Celsius> for Fahrenheit {{\n    fn from(c: Celsius) -> Self {{\n        Fahrenheit(c.0 * 9 / 5 + {offset})\n    }}\n}}\n\n\
             #[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn boiling_converts() {{\n        let f: Fahrenheit = Celsius(100).into();\n        assert_eq!(f, Fahrenheit(212));\n    }}\n}}\n"
        )
    };
    let repo = TempRepo::create(
        &[("Cargo.toml", MANIFEST), ("src/lib.rs", &source("30"))],
        ("src/lib.rs", &source("32")),
    )?;
    repo.assert_edits_stay_out(
        "exposed",
        &[
            (
                "Cargo.toml",
                &format!("{MANIFEST}\n[dependencies]\nserde = \"1\"\n"),
            ),
            (
                ".cargo/config.toml",
                "[build]\nrustflags = [\"--cfg\", \"slow\"]\n",
            ),
        ],
    )?;
    // An untracked source file is absent from both readings of the diff, but
    // only the working tree holds it.
    let clean = repo.findings("--committed")?;
    for path in ["build.rs", "src/draft.rs"] {
        repo.write(path, "fn main() {}\n")?;
        assert_eq!(
            repo.findings("--committed")?,
            clean,
            "an untracked {path} moved the committed reading"
        );
        std::fs::remove_file(repo.root.join(path)).map_err(|error| error.to_string())?;
    }
    Ok(())
}
