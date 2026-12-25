//! #18305: a UTF-8 byte-order mark on a Python source file is encoding
//! metadata, not source. The diff parser already drops it from line-1 changed
//! text, but the Python source reader kept it, so a line-1 statement read as
//! `\u{feff}NAME = ...`: a changed line-1 constant lost its finding entirely,
//! and a changed `.get()` default whose table sits on line 1 lost the
//! table-key downgrade and read a false `exposed`. Each case runs the same
//! change with and without a BOM on every Python file and requires the same
//! findings.

#![cfg(feature = "lang-python")]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const BOM: &str = "\u{feff}";

/// Only the present key "silver" is read, so the changed default is never
/// returned: the change is reached under an exact-value check that cannot see it.
const TABLE_OLD: &str = "RATE_TABLE = {\"gold\": 10, \"silver\": 5}\n\n\ndef lookup(tier):\n    return RATE_TABLE.get(tier, 0)\n";
const TABLE_NEW: &str = "RATE_TABLE = {\"gold\": 10, \"silver\": 5}\n\n\ndef lookup(tier):\n    return RATE_TABLE.get(tier, 1)\n";
const TABLE_TEST: &str = "from fx.rates import lookup\n\n\ndef test_lookup_silver():\n    assert lookup(\"silver\") == 5\n";

/// The changed statement is line 1 itself.
const LIMIT_OLD: &str = "LIMIT = 10\n\n\ndef over_limit(n):\n    return n > LIMIT\n";
const LIMIT_NEW: &str = "LIMIT = 12\n\n\ndef over_limit(n):\n    return n > LIMIT\n";
const LIMIT_TEST: &str = "from fx.rates import over_limit\n\n\ndef test_over_limit():\n    assert over_limit(11)\n    assert not over_limit(5)\n";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

impl Repo {
    fn create(old: &str, new: &str, test: &str, bom: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-python-bom-source-{}-{}",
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
        repo.write("src/fx/__init__.py", bom)?;
        repo.write("src/fx/rates.py", &format!("{bom}{old}"))?;
        repo.write("tests/test_rates.py", &format!("{bom}{test}"))?;
        let root = &repo.0;
        fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
        fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
        fixture_git_ok(root, &["config", "user.name", "fixture"])?;
        fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
        fixture_git_ok(root, &["add", "-A"])?;
        fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
        repo.write("src/fx/rates.py", &format!("{bom}{new}"))?;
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

    /// `ripr check --base HEAD~1 --format json`, optionally under an
    /// aggregate Python read budget of `budget` bytes.
    fn check(&self, budget: Option<u64>) -> Result<Output, String> {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
        command
            .current_dir(&self.0)
            .args(["check", "--base", "HEAD~1", "--format", "json"]);
        if let Some(budget) = budget {
            command.env("RIPR_PYTHON_MAX_WORKSPACE_READ_BYTES", budget.to_string());
        }
        command.output().map_err(|error| error.to_string())
    }

    /// Whether `ripr check` reports the workspace read budget exhausted when
    /// the aggregate budget is `budget` bytes.
    fn budget_exhausted(&self, budget: u64) -> Result<bool, String> {
        let output = self.check(Some(budget))?;
        Ok(String::from_utf8_lossy(&output.stdout).contains("workspace_read_budget_exhausted"))
    }

    /// The smallest aggregate budget that reads the whole workspace.
    fn smallest_full_budget(&self) -> Result<u64, String> {
        let (mut low, mut high) = (1_u64, 1 << 16);
        if self.budget_exhausted(high)? {
            return Err(format!(
                "premise: {high} bytes must read the whole workspace"
            ));
        }
        if !self.budget_exhausted(low)? {
            return Err("premise: a one-byte budget must be exhausted".to_string());
        }
        while high - low > 1 {
            let mid = low + (high - low) / 2;
            if self.budget_exhausted(mid)? {
                low = mid;
            } else {
                high = mid;
            }
        }
        Ok(high)
    }

    /// `(canonical_gap_id, classification)` of every finding, sorted.
    fn findings(&self) -> Result<Vec<(String, String)>, String> {
        let output = self.check(None)?;
        let value: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
        let findings = value
            .get("findings")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "check json must carry findings".to_string())?;
        let mut rows = findings
            .iter()
            .map(|finding| {
                let field = |name: &str| {
                    finding
                        .get(name)
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                        .ok_or_else(|| format!("finding must carry {name}: {finding}"))
                };
                Ok((field("canonical_gap_id")?, field("classification")?))
            })
            .collect::<Result<Vec<_>, String>>()?;
        rows.sort();
        Ok(rows)
    }
}

/// Run the change without and with a BOM; both must report `expected` for the
/// one gap on the changed line.
fn assert_bom_parity(
    old: &str,
    new: &str,
    test: &str,
    gap_fragment: &str,
    expected: &str,
) -> Result<(), String> {
    let plain = Repo::create(old, new, test, "")?.findings()?;
    let with_bom = Repo::create(old, new, test, BOM)?.findings()?;
    let gap = plain
        .iter()
        .find(|(id, _)| id.contains(gap_fragment))
        .ok_or_else(|| format!("premise: no {gap_fragment} gap without a BOM: {plain:?}"))?;
    if gap.1 != expected {
        return Err(format!(
            "premise: {gap_fragment} must read {expected} without a BOM: {plain:?}"
        ));
    }
    if with_bom != plain {
        return Err(format!(
            "a BOM must not change the findings\nwithout: {plain:?}\nwith:    {with_bom:?}"
        ));
    }
    Ok(())
}

#[test]
fn bom_on_line_one_table_keeps_the_unread_default_weak() -> Result<(), String> {
    assert_bom_parity(
        TABLE_OLD,
        TABLE_NEW,
        TABLE_TEST,
        ":lookup:return_value:",
        "weakly_exposed",
    )
}

#[test]
fn bom_on_a_changed_line_one_constant_keeps_its_finding() -> Result<(), String> {
    assert_bom_parity(
        LIMIT_OLD,
        LIMIT_NEW,
        LIMIT_TEST,
        ":<module>:predicate_boundary:",
        "exposed",
    )
}

#[test]
fn a_bom_counts_against_the_workspace_read_budget() -> Result<(), String> {
    // The budget bounds physical bytes read, so each BOM-prefixed file must
    // cost its three BOM bytes too (#18311 review). Three Python files carry a
    // BOM here and each is read at least once.
    let plain = Repo::create(LIMIT_OLD, LIMIT_NEW, LIMIT_TEST, "")?.smallest_full_budget()?;
    let with_bom = Repo::create(LIMIT_OLD, LIMIT_NEW, LIMIT_TEST, BOM)?.smallest_full_budget()?;
    let bom_files = 3;
    if with_bom < plain + bom_files * BOM.len() as u64 {
        return Err(format!(
            "each BOM must be debited: plain needs {plain} bytes, with a BOM {with_bom}"
        ));
    }
    Ok(())
}
