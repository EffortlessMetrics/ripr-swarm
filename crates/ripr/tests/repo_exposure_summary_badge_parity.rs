//! #18294: on one tree, `repo-exposure-summary-json`'s
//! `metrics.unsuppressed_exposure_gaps` must equal `repo-badge-json`'s
//! `counts.unsuppressed_exposure_gaps` and the number of unique actionable
//! canonical gaps in `repo-exposure-json`. The summary used to read the
//! compact inventory, which carries no evidence, so it counted zero where the
//! other two counted one.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

struct Repo(PathBuf);

impl Repo {
    /// A fresh git repository holding a copy of `fixtures/<name>/input`.
    fn from_fixture(name: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-summary-parity-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self(root);
        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name)
            .join("input");
        copy_dir(&input, &repo.0)?;
        repo.git(&["init", "-q"])?;
        repo.git(&["add", "."])?;
        repo.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
            "fixture",
        ])?;
        Ok(repo)
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.0)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn check_json(&self, format: &str) -> Result<Value, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--root"])
            .arg(&self.0)
            .args(["--format", format])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "ripr check --format {format} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        serde_json::from_slice(&output.stdout).map_err(|e| format!("{format} is not JSON: {e}"))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let target = to.join(entry.file_name());
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// The three counts of one tree: summary, badge, unique actionable canonical
/// gaps in the full document.
fn counts(fixture: &str) -> Result<(u64, u64, usize), String> {
    let repo = Repo::from_fixture(fixture)?;
    let summary = repo.check_json("repo-exposure-summary-json")?;
    let badge = repo.check_json("repo-badge-json")?;
    let exposure = repo.check_json("repo-exposure-json")?;
    let summary_count = summary["metrics"]["unsuppressed_exposure_gaps"]
        .as_u64()
        .ok_or("summary lacks metrics.unsuppressed_exposure_gaps")?;
    let badge_count = badge["counts"]["unsuppressed_exposure_gaps"]
        .as_u64()
        .ok_or("badge lacks counts.unsuppressed_exposure_gaps")?;
    let seams = exposure["seams"].as_array().ok_or("exposure lacks seams")?;
    let gaps: BTreeSet<&str> = seams
        .iter()
        .map(|seam| &seam["evidence_record"]["canonical_item"])
        .filter(|item| item["gap_state"] == "actionable")
        .filter_map(|item| item["canonical_gap_id"].as_str())
        .collect();
    Ok((summary_count, badge_count, gaps.len()))
}

#[test]
fn summary_counts_the_actionable_gap_the_badge_and_exposure_count() -> Result<(), String> {
    let (summary, badge, exposure) = counts("proximity_name_oracle_not_credited")?;
    assert_eq!(exposure, 1, "fixture must carry one actionable gap");
    assert_eq!(badge, 1, "badge must count the actionable gap");
    assert_eq!(summary, 1, "summary must count the same actionable gap");
    Ok(())
}

#[test]
fn summary_counts_zero_where_badge_and_exposure_count_zero() -> Result<(), String> {
    let (summary, badge, exposure) = counts("call_wrapped_clamp_separating_input_exposed")?;
    assert_eq!((summary, badge, exposure as u64), (0, 0, 0));
    Ok(())
}
