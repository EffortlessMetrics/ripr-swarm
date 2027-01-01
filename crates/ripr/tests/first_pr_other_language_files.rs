//! #20297: a pull request that changes Rust and also a Go or JavaScript file. The Rust
//! analysis finished, so its review cards stand and `ripr first-pr` starts
//! from them. It used to refuse the cards as `incomplete` and ask for a
//! regeneration that gave the same report again.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const OWNER: &str = "pub fn shipping(total: u32) -> u32 {\n    if total > 50 {\n        0\n    } else {\n        5\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn free_shipping_for_large_orders() {\n        assert_eq!(shipping(100), 0);\n        assert_eq!(shipping(10), 5);\n    }\n}\n";
/// A file in a language RIPR has no reader for, and one whose reader is off.
const GO: (&str, &str) = (
    "infra/port.go",
    "package infra\n\nfunc Port() int {\n\treturn 80\n}\n",
);
const JAVASCRIPT: (&str, &str) = ("web/port.js", "export function port() {\n  return 80;\n}\n");

/// The Rust-only build does not know JavaScript, so it has no reader to
/// report as switched off (#20634).
const OTHERS: &[(&str, &str)] = if cfg!(feature = "lang-typescript") {
    &[GO, JAVASCRIPT]
} else {
    &[GO]
};

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

impl Repo {
    fn create(owner: &str, (other, text): (&str, &str)) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let repo = Self(std::env::temp_dir().join(format!(
            "ripr-first-pr-other-language-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )));
        repo.write(".gitignore", "target/\n")?;
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        repo.write("src/lib.rs", owner)?;
        repo.write(other, text)?;
        let root = &repo.0;
        fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
        fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
        fixture_git_ok(root, &["config", "user.name", "fixture"])?;
        fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
        fixture_git_ok(root, &["add", "-A"])?;
        fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
        fixture_git_ok(root, &["checkout", "-q", "-b", "feature"])?;
        repo.write("src/lib.rs", &owner.replace("total > 50", "total >= 50"))?;
        repo.write(other, &text.replace("80", "81"))?;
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

    fn ripr(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "{args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8(output.stdout).map_err(|error| error.to_string())
    }

    /// The Start Here packet the generated workflow would write.
    fn start_here(&self) -> Result<String, String> {
        let check = self.ripr(&["check", "--base", "main", "--format", "json"])?;
        self.write("target/ripr/pr/check.json", &check)?;
        self.ripr(&[
            "review-comments",
            "--base",
            "main",
            "--head",
            "HEAD",
            "--check-output",
            "target/ripr/pr/check.json",
            "--out",
            "target/ripr/review/comments.json",
        ])?;
        let report = std::fs::read_to_string(self.0.join("target/ripr/review/comments.json"))
            .map_err(|error| error.to_string())?;
        let report: serde_json::Value =
            serde_json::from_str(&report).map_err(|error| error.to_string())?;
        if report["status"] != "incomplete" {
            return Err(format!(
                "the unread file must leave the report incomplete, got {}",
                report["status"]
            ));
        }
        let exposure = self.ripr(&[
            "check",
            "--mode",
            "instant",
            "--format",
            "repo-exposure-json",
        ])?;
        self.write("target/ripr/reports/repo-exposure.json", &exposure)?;
        self.ripr(&[
            "reports",
            "gap-ledger",
            "--repo-exposure",
            "target/ripr/reports/repo-exposure.json",
            "--out",
            "target/ripr/reports/gap-decision-ledger.json",
            "--out-md",
            "target/ripr/reports/gap-decision-ledger.md",
        ])?;
        self.ripr(&["first-pr", "--base", "main", "--head", "HEAD"])
    }
}

#[test]
fn an_unread_file_beside_a_rust_gap_does_not_block_the_repair_start() -> Result<(), String> {
    for &other in OTHERS {
        let text = Repo::create(OWNER, other)?.start_here()?;
        if !text.contains("State: top gap") || !text.contains("Start repair: `ripr repair ") {
            return Err(format!("{}: expected the repair start:\n{text}", other.0));
        }
    }
    Ok(())
}

/// With no Rust gap left, the unread file still keeps the packet from
/// saying there is nothing to do.
#[test]
fn an_unread_file_is_never_covered_by_a_clean_rust_result() -> Result<(), String> {
    let tested = OWNER.replace("shipping(100), 0", "shipping(50), 0");
    for &other in OTHERS {
        let text = Repo::create(&tested, other)?.start_here()?;
        if text.contains("State: no actionable gap") || !text.contains("State: blocked artifact") {
            return Err(format!("{}: expected a blocked packet:\n{text}", other.0));
        }
    }
    Ok(())
}
