//! `receipt write` and `feedback record` write under `target/ripr/{receipts,
//! feedback}`, never the cache, so an explicit `RIPR_CACHE_DIR` must not waive
//! the escaping-link check, and `receipt write` must be guarded without
//! `--root` (#11477). `pilot`'s default report directory `target/ripr/pilot`
//! follows the same rule (#9365).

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
        Self::linking(label, Some(&format!("target/ripr/{linked_child}")))
    }

    /// A workspace whose `link` (root-relative), when given, is a symlink to
    /// the empty `victim` directory outside it.
    fn linking(label: &str, link: Option<&str>) -> Result<Self, String> {
        let base = std::env::temp_dir().join(format!(
            "ripr-link-containment-{label}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let victim = base.join("victim");
        let cache = base.join("cache");
        fs::create_dir_all(&repo).map_err(|e| e.to_string())?;
        fs::create_dir_all(&victim).map_err(|e| e.to_string())?;
        fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        // Without `--root`, the command resolves the workspace root by walking
        // up from the current directory, as `ripr check` does (#17768). Make
        // the fixture its own workspace so that walk stops here and never
        // reaches an enclosing checkout (TMPDIR may sit inside one).
        fs::write(repo.join("Cargo.toml"), "[workspace]\nmembers = []\n")
            .map_err(|e| e.to_string())?;
        if let Some(link) = link {
            let link = repo.join(link);
            if let Some(parent) = link.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::os::unix::fs::symlink(&victim, link).map_err(|e| e.to_string())?;
        }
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

/// A one-function package, so `pilot` has something to inventory.
fn pilot_fixture(label: &str, link: Option<&str>) -> Result<Fixture, String> {
    let fixture = Fixture::linking(label, link)?;
    fs::write(
        fixture.repo.join("Cargo.toml"),
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    fs::create_dir_all(fixture.repo.join("src")).map_err(|e| e.to_string())?;
    fs::write(
        fixture.repo.join("src/lib.rs"),
        "pub fn over(n: u32) -> bool {\n    n > 10\n}\n",
    )
    .map_err(|e| e.to_string())?;
    Ok(fixture)
}

#[cfg(feature = "lang-rust")]
#[test]
fn pilot_default_out_refuses_escaping_parents_even_with_cache_dir_set() -> Result<(), String> {
    for (label, link) in [
        ("pilot-target", "target"),
        ("pilot-ripr", "target/ripr"),
        ("pilot-out", "target/ripr/pilot"),
    ] {
        for root_args in [&[][..], &["--root", "."][..]] {
            let fixture = pilot_fixture(label, Some(link))?;
            let mut args = vec!["pilot"];
            args.extend_from_slice(root_args);
            let output = fixture.run(&args)?;
            fixture
                .assert_refused_and_untouched(&output)
                .map_err(|e| format!("{link} {root_args:?}: {e}"))?;
        }
    }
    Ok(())
}

#[cfg(feature = "lang-rust")]
#[test]
fn pilot_with_cache_dir_set_writes_reports_when_no_report_path_is_linked() -> Result<(), String> {
    // A plain `target`, and an explicit `--out` elsewhere while `target` is
    // linked: the variable still waives the cache check for the latter.
    for (label, link, out) in [
        ("pilot-plain", None, None),
        ("pilot-explicit-out", Some("target"), Some("reports")),
    ] {
        let fixture = pilot_fixture(label, link)?;
        let mut args = vec!["pilot"];
        if let Some(out) = out {
            args.extend_from_slice(&["--out", out]);
        }
        let output = fixture.run(&args)?;
        let summary = fixture
            .repo
            .join(out.unwrap_or("target/ripr/pilot"))
            .join("pilot-summary.json");
        if !output.status.success() || !summary.is_file() {
            return Err(format!(
                "{label}: expected a written summary, got {:?}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let leaked = count_files(&fixture.victim);
        if leaked != 0 {
            return Err(format!(
                "{label}: {leaked} file(s) written through the link"
            ));
        }
    }
    Ok(())
}
