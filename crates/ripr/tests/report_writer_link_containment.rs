//! `receipt write` and `feedback record` write under `target/ripr/{receipts,
//! feedback}`, never the cache, so an explicit `RIPR_CACHE_DIR` must not waive
//! the escaping-link check, and `receipt write` must be guarded without
//! `--root` (#11477). The other report writers and `ripr init` refuse the same
//! way for each directory they write by default (#17514).

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    base: PathBuf,
    repo: PathBuf,
    victim: PathBuf,
    cache: PathBuf,
}

impl Fixture {
    fn new(label: &str, linked_child: &str) -> Result<Self, String> {
        Self::linked(label, &format!("target/ripr/{linked_child}"))
    }

    /// `linked`, relative to the repository, is a link to the victim.
    fn linked(label: &str, linked: &str) -> Result<Self, String> {
        let base = std::env::temp_dir().join(format!(
            "ripr-link-containment-{label}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let victim = base.join("victim");
        let cache = base.join("cache");
        let link = repo.join(linked);
        let parent = link.parent().ok_or("the link needs a parent")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        fs::create_dir_all(&victim).map_err(|e| e.to_string())?;
        fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        // Without `--root`, the command resolves the workspace root by walking
        // up from the current directory, as `ripr check` does (#17768). Make
        // the fixture its own workspace so that walk stops here and never
        // reaches an enclosing checkout (TMPDIR may sit inside one).
        // An empty Git directory does the same for `init --ci`, which accepts
        // only a repository's own root.
        for directory in ["objects", "refs"] {
            fs::create_dir_all(repo.join(".git").join(directory)).map_err(|e| e.to_string())?;
        }
        fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").map_err(|e| e.to_string())?;
        fs::write(repo.join("Cargo.toml"), "[workspace]\nmembers = []\n")
            .map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink(&victim, &link).map_err(|e| e.to_string())?;
        Ok(Self {
            base,
            repo,
            victim,
            cache,
        })
    }

    fn run(&self, args: &[&str]) -> Result<std::process::Output, String> {
        Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(args)
            .current_dir(&self.repo)
            .env("RIPR_CACHE_DIR", &self.cache)
            .output()
            .map_err(|e| format!("run ripr {args:?}: {e}"))
    }

    fn assert_refused_and_untouched(&self, output: &std::process::Output) -> Result<(), String> {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.success() || !stderr.contains("resolves outside the workspace") {
            return Err(format!(
                "expected escaping-link refusal, got {:?}: {stderr}",
                output.status
            ));
        }
        let leaked = count_files(&self.victim);
        if leaked != 0 {
            return Err(format!("{leaked} file(s) written through the link"));
        }
        Ok(())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn count_files(dir: &Path) -> usize {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| {
                    let path = entry.path();
                    if path.is_dir() { count_files(&path) } else { 1 }
                })
                .sum()
        })
        .unwrap_or(0)
}

#[test]
fn receipt_write_refuses_escaping_receipts_link_even_with_cache_dir_set() -> Result<(), String> {
    let fixture = Fixture::new("receipt", "receipts")?;
    let output = fixture.run(&[
        "receipt",
        "write",
        "--gap",
        "g",
        "--verify-command",
        "c",
        "--status",
        "passed",
    ])?;
    fixture.assert_refused_and_untouched(&output)
}

#[test]
fn feedback_record_refuses_escaping_feedback_link_even_with_cache_dir_set() -> Result<(), String> {
    let fixture = Fixture::new("feedback", "feedback")?;
    let output = fixture.run(&[
        "feedback",
        "record",
        "--snapshot",
        "snap",
        "--reason",
        "useful_actionable",
        "--root",
        ".",
    ])?;
    fixture.assert_refused_and_untouched(&output)
}

/// Every directory these commands write by default, linked out of the
/// checkout at each level a repository can commit.
#[test]
fn default_output_directories_refuse_an_escaping_link() -> Result<(), String> {
    let cases: &[(&str, &[&str])] = &[
        ("target", &["first-pr", "--base", "HEAD"]),
        ("target/ripr/reports", &["start-here", "--base", "HEAD"]),
        ("target/ripr/pr", &["pr-evidence", "--base", "HEAD"]),
        ("target/ripr/pr", &["pr-summary"]),
        ("target/ripr/reports", &["pr-summary"]),
        ("target/ripr/review", &["annotations"]),
        ("target/xtask", &["impacted-evidence"]),
        ("target/xtask/impacted-evidence", &["impacted-evidence"]),
        (".github", &["init", "--ci", "github"]),
        (".github/workflows", &["init", "--ci", "github"]),
        (".cursor", &["init", "--mcp", "--agents", "cursor"]),
    ];
    for (index, (linked, args)) in cases.iter().enumerate() {
        let fixture = Fixture::linked(&format!("default-{index}"), linked)?;
        // Files `impacted-evidence` would treat as its own stale outputs.
        for stale in ["latest.json", "impacted-evidence/latest.json"] {
            let stale = fixture.victim.join(stale);
            fs::create_dir_all(stale.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
            fs::write(&stale, "keep").map_err(|e| e.to_string())?;
        }
        let output = fixture.run(args)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.success() || !stderr.contains("resolves outside the workspace") {
            return Err(format!("{linked} {args:?}: not refused: {stderr}"));
        }
        let left = count_files(&fixture.victim);
        if left != 2 {
            return Err(format!("{linked} {args:?}: {left} files, expected 2"));
        }
        if fixture.repo.join("ripr.toml").exists() {
            return Err(format!("{linked} {args:?}: init wrote before refusing"));
        }
    }
    Ok(())
}

/// Controls: a link that stays inside the checkout is followed, and an
/// unrelated escaping link does not block an output directory the caller chose.
#[test]
fn contained_links_and_chosen_directories_still_write() -> Result<(), String> {
    let fixture = Fixture::linked("control", "target")?;
    let output = fixture.run(&["first-pr", "--base", "HEAD", "--output-dir", "packets"])?;
    if !fixture.repo.join("packets/start-here.json").is_file() {
        return Err(format!("chosen directory was not written: {output:?}"));
    }
    fs::remove_file(fixture.repo.join("target")).map_err(|e| e.to_string())?;
    fs::create_dir_all(fixture.repo.join("build")).map_err(|e| e.to_string())?;
    fs::create_dir_all(fixture.repo.join("ci")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink("build", fixture.repo.join("target")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink("ci", fixture.repo.join(".github")).map_err(|e| e.to_string())?;
    let output = fixture.run(&["pr-summary"])?;
    if !fixture.repo.join("build/ripr/pr/summary.md").is_file() {
        return Err(format!("contained target link was refused: {output:?}"));
    }
    let output = fixture.run(&["init", "--ci", "github"])?;
    if !fixture.repo.join("ci/workflows/ripr.yml").is_file() {
        return Err(format!("contained .github link was refused: {output:?}"));
    }
    if count_files(&fixture.victim) != 0 {
        return Err("a control wrote through the escaping link".to_string());
    }
    Ok(())
}
