//! #22981: `total >= 100` moved to `total >= 200` differs on the inputs 100
//! to 199, so `ripr check` asks for `total == 100`. `ripr repair` reads only
//! the new line and asks for 200, where both versions give the same result.
//! A test written from that start would not notice the change, so check does
//! not offer it.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Repo(PathBuf);

impl Repo {
    /// `if <old>` committed, then changed to `if <new>`, with one test.
    fn create(old: &str, new: &str, assertion: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-moved-limit-start-{}-{}",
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

    fn ripr(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        String::from_utf8(output.stdout).map_err(|e| e.to_string())
    }

    /// The check screen and the spot id of the start in the JSON, if any.
    fn check(&self) -> Result<(String, Option<String>), String> {
        let screen = self.ripr(&["check", "--root", ".", "--base", "HEAD~1"])?;
        let json = self.ripr(&["check", "--root", ".", "--base", "HEAD~1", "--json"])?;
        let json: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        let findings = json["findings"].as_array().map_or(0, Vec::len);
        if findings == 0 {
            return Err(format!("the change has no finding: {screen}"));
        }
        let start = json["finding_routes"]
            .as_array()
            .and_then(|routes| {
                routes
                    .iter()
                    .find_map(|route| route["repair"]["seam_id"].as_str())
            })
            .map(str::to_string);
        Ok((screen, start))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `if n >= <limit> { return 10; } n`: both branches return 10 for 10.
fn capped(limit: u32, assertion: &str) -> String {
    format!(
        "pub fn cap(n: u32) -> u32 {{\n    if n >= {limit} {{\n        return 10;\n    }}\n    n\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::cap;\n\n    #[test]\n    fn large_values_are_capped() {{\n        {assertion};\n    }}\n}}\n"
    )
}

#[test]
fn an_input_with_the_same_result_in_both_versions_is_never_recommended() -> Result<(), String> {
    for (limit, assertion, next) in [
        (
            11,
            "assert_eq!(cap(50), 10)",
            "the function returns the same result with the old and the new limit for every input",
        ),
        (12, "assert!(cap(11) > 0)", "write the test with 11 instead"),
        (
            12,
            "assert_eq!(cap(50), 10)",
            "write the test with 11 instead",
        ),
    ] {
        let repo = Repo::create("total > 1", "total > 2", FAR)?;
        repo.write("src/lib.rs", &capped(10, assertion))?;
        repo.git(&["commit", "-qam", "cap"])?;
        repo.write("src/lib.rs", &capped(limit, assertion))?;
        repo.git(&["commit", "-qam", "move the limit"])?;
        let (screen, start) = repo.check()?;
        let case = format!("{limit}, {assertion}: {screen}");
        assert_eq!(start, None, "{case}");
        assert!(!offers_start(&screen), "{case}");
        assert!(screen.contains(next), "{case}");
        assert!(!screen.contains("write the test with 10 "), "{case}");
    }
    Ok(())
}

fn library(condition: &str, assertion: &str) -> String {
    format!(
        "pub fn discount(total: u32) -> u32 {{\n    if {condition} {{\n        total - 10\n    }} else {{\n        total\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::discount;\n\n    #[test]\n    fn large_totals_are_discounted() {{\n        {assertion};\n    }}\n}}\n"
    )
}

const FAR: &str = "assert_eq!(discount(500), 490)";

fn offers_start(screen: &str) -> bool {
    screen
        .lines()
        .any(|line| line.trim_start().starts_with("ripr repair "))
}

#[test]
fn a_moved_limit_is_offered_no_start_for_the_new_limit() -> Result<(), String> {
    for (old, new, asked, new_limit) in [
        ("total >= 100", "total >= 200", 100, 200),
        // Operator and limit both edited.
        ("total > 100", "total >= 200", 101, 200),
        // Lowered: the versions differ at the old limit only.
        ("total > 100", "total > 99", 100, 99),
    ] {
        let repo = Repo::create(old, new, FAR)?;
        let (screen, start) = repo.check()?;
        let case = format!("{old} -> {new}: {screen}");
        assert!(
            screen.contains(&format!("Missing check: total == {asked}")),
            "{case}"
        );
        assert_eq!(start, None, "{case}");
        assert!(!offers_start(&screen), "{case}");
        assert!(
            screen.contains(&format!(
                "it would ask for a test at {new_limit}, which does not tell the old line from the new one; write the test with {asked} instead"
            )),
            "{case}"
        );
        // The stub start stays. It may name another input between the limits.
        assert!(screen.contains("ripr agent stub "), "{case}");
        assert!(!screen.contains(&format!("total = {new_limit}")), "{case}");
    }
    Ok(())
}

#[test]
fn a_start_whose_value_tells_the_versions_apart_stays() -> Result<(), String> {
    for (old, new) in [
        // The operator alone changed: both versions differ at the limit.
        ("total > 100", "total >= 100"),
        ("total >= 100", "total > 100"),
        // The new limit is itself the input the check asks for.
        ("total >= 200", "total >= 100"),
        // The check asks for the old limit, and the new one works as well.
        ("total >= 100", "total > 200"),
    ] {
        let repo = Repo::create(old, new, FAR)?;
        let (screen, start) = repo.check()?;
        let case = format!("{old} -> {new}: {screen}");
        assert!(screen.contains("Missing check: total == 100"), "{case}");
        let start = start.ok_or_else(|| format!("no start for {case}"))?;
        assert!(offers_start(&screen), "{case}");
        let repair = repo.ripr(&["repair", &start, "--root", "."])?;
        assert!(
            repair.contains(&format!(
                "missing discriminator: {} (equality boundary)",
                if new.ends_with("200") { 200 } else { 100 }
            )),
            "{case}\n{repair}"
        );
    }
    Ok(())
}
