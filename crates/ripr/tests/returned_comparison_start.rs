//! #23030: `s.len() >= 8` as the returned value gave `ripr pilot` a repair
//! start that any exact check of the result closed, also one far from the
//! limit that passes before and after the change. The returned value is now
//! no start: the limit is what the test must pin.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Repo(PathBuf);

impl Repo {
    /// `old` committed, then changed to `new`, with one test in the file.
    fn create(old: &str, new: &str, assertion: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-returned-comparison-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        let repo = Self(root);
        repo.write(".gitignore", "/target/\nCargo.lock\n")?;
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )?;
        repo.write("src/lib.rs", &library(old, assertion))?;
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        repo.write("src/lib.rs", &library(new, assertion))?;
        repo.git(&["commit", "-qam", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    }

    /// Whether the command succeeded, and what it printed.
    fn ripr(&self, args: &[&str]) -> Result<(bool, String), String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok((output.status.success(), text))
    }

    /// Pilot's screen and the rows of its JSON summary.
    fn pilot(&self) -> Result<(String, Vec<serde_json::Value>), String> {
        let (_, screen) = self.ripr(&["pilot", "--root", "."])?;
        let path = self.0.join("target/ripr/pilot/pilot-summary.json");
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{e}: {screen}"))?;
        let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let rows = json["top_actionable_seams"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        Ok((screen, rows))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn library(code: &str, assertion: &str) -> String {
    format!(
        "{code}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn it_works() {{\n        {assertion};\n    }}\n}}\n"
    )
}

fn row_of<'a>(rows: &'a [serde_json::Value], kind: &str) -> Option<&'a serde_json::Value> {
    rows.iter().find(|row| row["kind"].as_str() == Some(kind))
}

#[test]
fn pilot_starts_no_repair_that_a_test_far_from_the_limit_closes() -> Result<(), String> {
    for (old, new, assertion) in [
        (
            "pub fn long(s: &str) -> bool {\n    s.len() > 8\n}",
            "pub fn long(s: &str) -> bool {\n    s.len() >= 8\n}",
            "assert!(long(\"abcdefghijk\"))",
        ),
        (
            "pub struct Tank { pub level: u32 }\nimpl Tank {\n    pub fn low(&self) -> bool {\n        return self.level < 5;\n    }\n}",
            "pub struct Tank { pub level: u32 }\nimpl Tank {\n    pub fn low(&self) -> bool {\n        return self.level <= 5;\n    }\n}",
            "assert!(Tank { level: 1 }.low())",
        ),
    ] {
        let repo = Repo::create(old, new, assertion)?;
        let (screen, rows) = repo.pilot()?;
        let row = row_of(&rows, "return_value")
            .ok_or_else(|| format!("no return_value row in {rows:?}\n{screen}"))?;
        assert_eq!(row["repair_eligible"], false, "{row}");
        assert_eq!(
            row["repair_ineligibility"],
            serde_json::json!({
                "reason": "route_not_ready",
                "missing_evidence": ["producer-owned missing discriminator fact: boundary_value"],
            }),
            "{row}"
        );
        assert!(!screen.contains("--phase before"), "{screen}");
        assert!(
            screen.contains("a test assertion that pins the boundary value exactly"),
            "{screen}"
        );

        // The start refuses the same spot when its id is given by hand.
        let id = row["seam_id"].as_str().ok_or("the row has no seam_id")?;
        let (started, answer) = repo.ripr(&[
            "agent",
            "repair",
            "--root",
            ".",
            "--seam-id",
            id,
            "--phase",
            "before",
        ])?;
        assert!(!started, "{answer}");
        assert!(answer.contains("disposition=not_started"), "{answer}");
    }
    Ok(())
}

#[test]
fn a_limit_ripr_can_name_and_other_returned_values_keep_their_start() -> Result<(), String> {
    for (old, new, assertion, kind) in [
        (
            "pub fn positive(a: i32) -> bool {\n    a >= 0\n}",
            "pub fn positive(a: i32) -> bool {\n    a > 0\n}",
            "assert!(positive(5))",
            "predicate_boundary",
        ),
        (
            "pub fn fee(a: u32) -> u32 {\n    a + 5\n}",
            "pub fn fee(a: u32) -> u32 {\n    a + 7\n}",
            "assert!(fee(1) > 0)",
            "return_value",
        ),
        // No test calls it yet: the first one is a repair of its own.
        (
            "pub fn one() -> u32 {\n    1\n}\npub fn long(s: &str) -> bool {\n    s.len() > 8\n}",
            "pub fn one() -> u32 {\n    1\n}\npub fn long(s: &str) -> bool {\n    s.len() >= 8\n}",
            "assert_eq!(one(), 1)",
            "return_value",
        ),
    ] {
        let repo = Repo::create(old, new, assertion)?;
        let (screen, rows) = repo.pilot()?;
        let row =
            row_of(&rows, kind).ok_or_else(|| format!("no {kind} row in {rows:?}\n{screen}"))?;
        assert_eq!(row["repair_eligible"], true, "{row}\n{screen}");
        assert!(screen.contains("--phase before"), "{screen}");
    }
    Ok(())
}
