//! #23045: a guided repair of `a * 2` changed to `a * 3` ended as `improved`
//! for `assert_eq!(f(0), 0)`, which passes before and after the change, while
//! `ripr check` still read the change as weak. The after phase now asks check
//! and says so beside the result.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Repo(PathBuf);

impl Repo {
    /// `old` committed, then changed to `new`, with one test in the file.
    fn create(old: &str, new: &str, assertion: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-after-asks-check-{}-{}",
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
        repo.git(&["branch", "-M", "main"])?;
        repo.git(&["checkout", "-q", "-b", "change"])?;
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

const WEAK: &str = "assert!(f(1) > 0)";

/// Starts the repair pilot offers for the change, adds `added` as a second
/// test, and returns what the after phase prints.
fn finish_with(repo: &Repo, code: &str, added: &str) -> Result<String, String> {
    let (_, pilot) = repo.ripr(&["pilot", "--root", "."])?;
    let id = pilot
        .split("--seam-id ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .ok_or_else(|| format!("pilot offers no start: {pilot}"))?
        .to_string();
    let phase = |phase: &str| {
        repo.ripr(&[
            "agent",
            "repair",
            "--root",
            ".",
            "--seam-id",
            &id,
            "--phase",
            phase,
        ])
    };
    let (started, before) = phase("before")?;
    if !started {
        return Err(before);
    }
    let edited = library(code, WEAK);
    let end = edited.trim_end().rfind('}').ok_or("no test module")?;
    repo.write(
        "src/lib.rs",
        &format!(
            "{}\n    #[test]\n    fn added() {{\n        {added};\n    }}\n}}\n",
            &edited[..end]
        ),
    )?;
    let (finished, after) = phase("after")?;
    if finished { Ok(after) } else { Err(after) }
}

const OLD: &str = "pub fn f(a: u32) -> u32 {\n    a * 2\n}";
const NEW: &str = "pub fn f(a: u32) -> u32 {\n    a * 3\n}";

#[test]
fn a_finish_says_when_check_still_reads_the_change_as_weak() -> Result<(), String> {
    let repo = Repo::create(OLD, NEW, WEAK)?;
    let after = finish_with(&repo, NEW, "assert_eq!(f(0), 0)")?;
    let lines: Vec<&str> = after.lines().collect();
    let result = lines
        .iter()
        .position(|line| line.starts_with("Result for gap "))
        .ok_or_else(|| format!("no result line: {after}"))?;
    // The movement stays what the receipt says; check's reading is right under it.
    assert!(lines[result].contains("improved"), "{after}");
    assert!(
        lines[result + 1].starts_with(
            "Not closed yet: `ripr check` still reads your change here as weak (weakly_exposed)."
        ),
        "{after}"
    );
    let (_, check) = repo.ripr(&["check", "--root", "."])?;
    assert!(check.contains("Static exposure: weak"), "{check}");
    Ok(())
}

#[test]
fn a_finish_adds_nothing_when_check_reads_the_change_as_covered() -> Result<(), String> {
    let repo = Repo::create(OLD, NEW, WEAK)?;
    let after = finish_with(&repo, NEW, "assert_eq!(f(2), 6)")?;
    assert!(after.contains("improved"), "{after}");
    for line in ["Not closed yet", "Not settled yet", "Not confirmed"] {
        assert!(!after.contains(line), "{after}");
    }
    Ok(())
}

/// Without an assertion to suggest, the brief says which input to look for.
#[test]
fn the_brief_asks_for_an_input_that_can_show_the_change() -> Result<(), String> {
    let repo = Repo::create(OLD, NEW, WEAK)?;
    let (started, brief) = repo.ripr(&["repair", "--root", "."])?;
    assert!(started, "{brief}");
    assert!(
        brief.contains(
            "Suggested assertion: none; ripr has no exact assertion to suggest for this gap. Choose an input whose result would be different if the changed code were wrong."
        ),
        "{brief}"
    );
    Ok(())
}
