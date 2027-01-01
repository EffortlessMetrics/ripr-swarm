//! Producer-owned base/head comparison for PR evidence.
//!
//! This module materializes each revision once, reads the canonical repo
//! exposure snapshot produced by the same ripr binary, and then delegates
//! attribution rules to ripr::domain::compare_fixture_delta. Renderers and
//! gate policy must consume the resulting artifact rather than infer
//! causality from paths or line proximity.

use super::pr_evidence::{
    phase_observation, relay_analysis_trace, timed_phase, without_analyzer_trace,
};
use super::write_parented_file;
use crate::run::{capture_output_with_timeout, run_output_owned};
// Use the product comparison without exporting an implementation-only Rust API.
#[path = "../../../crates/ripr/src/app/pr_causal_delta/mod.rs"]
mod comparison;
use comparison::{Snapshot, compare_snapshots, parse_snapshot, record_resolved_commits};
use ripr::domain;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) const CANONICAL_DELTA_JSON: &str = "target/ripr/pr/canonical-delta.json";
const SNAPSHOT_TIMEOUT: Duration = Duration::from_mins(2);

/// One side of the comparison: the revision as the caller spelled it, and the
/// commit it was pinned to before any stage ran.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CanonicalDeltaSide<'a> {
    spelled: &'a str,
    commit: &'a str,
}

impl<'a> CanonicalDeltaSide<'a> {
    pub(crate) fn new(spelled: &'a str, commit: &'a str) -> Self {
        Self { spelled, commit }
    }
}

pub(crate) fn write_canonical_delta(
    repo: &Path,
    base: CanonicalDeltaSide<'_>,
    head: CanonicalDeltaSide<'_>,
    changed_files: &[String],
    root: &str,
    binary: Result<&str, &str>,
    child_env: &[(&str, &str)],
) -> Result<(), String> {
    let mut artifact =
        build_canonical_delta(repo, base, head, changed_files, root, binary, child_env);
    // Record the pinned commits the snapshots compared, never a fresh
    // resolution: a spelling can move while the snapshots run (#18061).
    record_resolved_commits(
        &mut artifact,
        Some(base.commit.to_string()),
        Some(head.commit.to_string()),
    );
    let rendered = serde_json::to_string_pretty(&artifact)
        .map_err(|err| format!("serialize canonical delta: {err}"))?;
    timed_phase("canonical_write", || {
        write_parented_file(
            &repo.join(CANONICAL_DELTA_JSON),
            CANONICAL_DELTA_JSON,
            format!("{rendered}\n"),
        )
    })?;
    println!("Wrote {CANONICAL_DELTA_JSON}");
    Ok(())
}

fn build_canonical_delta(
    repo: &Path,
    base: CanonicalDeltaSide<'_>,
    head: CanonicalDeltaSide<'_>,
    changed_files: &[String],
    root: &str,
    binary: Result<&str, &str>,
    child_env: &[(&str, &str)],
) -> Value {
    let changed_files = changed_files
        .iter()
        .map(|path| path.replace('\\', "/"))
        .collect::<BTreeSet<_>>();

    let (base_snapshot, head_snapshot) = match binary {
        Ok(binary) => (
            observed_snapshot(repo, base.commit, "base", binary, root, child_env),
            observed_snapshot(repo, head.commit, "head", binary, root, child_env),
        ),
        Err(err) => (
            Snapshot::unavailable(format!("RIPR binary unavailable: {err}")),
            Snapshot::unavailable(format!("RIPR binary unavailable: {err}")),
        ),
    };

    let start = std::time::Instant::now();
    let comparison = compare_snapshots(
        base.spelled,
        head.spelled,
        &base_snapshot,
        &head_snapshot,
        &changed_files,
    );
    eprintln!(
        "{}",
        phase_observation("canonical_compare", start.elapsed(), true)
    );
    comparison
}

fn observed_snapshot(
    repo: &Path,
    revision: &str,
    label: &str,
    binary: &str,
    root: &str,
    child_env: &[(&str, &str)],
) -> Snapshot {
    let start = std::time::Instant::now();
    let snapshot = materialize_snapshot(repo, revision, label, binary, root, child_env);
    eprintln!(
        "{}",
        json!({"pr_evidence_phase": format!("canonical_{label}_snapshot"),
        "elapsed_ms": start.elapsed().as_millis(), "revision": revision,
        "available": snapshot.available, "status": snapshot.status, "items": snapshot.items.len(),
        "unknown_items": snapshot.unknown_items, "limitations_count": snapshot.limitations.len(),
        "limitations": snapshot.limitations.iter().take(3).map(|reason| reason.chars().take(256).collect::<String>()).collect::<Vec<_>>()})
    );
    snapshot
}

fn materialize_snapshot(
    repo: &Path,
    revision: &str,
    label: &str,
    binary: &str,
    root: &str,
    child_env: &[(&str, &str)],
) -> Snapshot {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let snapshot_dir = repo
        .join("target/ripr/pr/canonical-snapshots")
        .join(format!("{label}-{}-{nonce}", std::process::id()));
    let output_dir = snapshot_dir.join("output");
    let worktree = snapshot_dir.join("worktree");
    let worktree_args = vec![
        "-C".to_string(),
        repo.display().to_string(),
        "worktree".to_string(),
        "add".to_string(),
        "--detach".to_string(),
        worktree.display().to_string(),
        revision.to_string(),
    ];

    let result = (|| {
        timed_phase(&format!("canonical_{label}_materialize"), || {
            run_output_owned("git", &worktree_args)
                .map_err(|err| format!("materialize {label} revision {revision}: {err}"))
        })?;
        let args = vec![
            "pilot".to_string(),
            "--root".to_string(),
            snapshot_root(repo, &worktree, root)?,
            "--out".to_string(),
            output_dir.display().to_string(),
            "--mode".to_string(),
            "ready".to_string(),
            "--max-seams".to_string(),
            "2000".to_string(),
            "--timeout-ms".to_string(),
            SNAPSHOT_TIMEOUT.as_millis().to_string(),
        ];
        let mut snapshot_env = child_env.to_vec();
        snapshot_env.extend([
            ("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "0"),
            ("RIPR_PILOT_SEAM_BUDGET", "0"),
        ]);
        timed_phase(&format!("canonical_{label}_analysis"), || {
            let output = capture_output_with_timeout(
                binary,
                &args,
                &snapshot_env,
                SNAPSHOT_TIMEOUT,
                "canonical repo exposure snapshot",
            )?;
            relay_analysis_trace(&output.stderr);
            if output.timed_out {
                return Err(format!("{label} snapshot timed out"));
            }
            if output.status.is_none_or(|status| !status.success()) {
                if let Some(notice) = snapshot_not_run(label, &output.stderr) {
                    println!("{notice}");
                    return Err(notice);
                }
                return Err(snapshot_failure_reason(
                    label,
                    &output.stdout,
                    &output.stderr,
                ));
            }
            Ok(())
        })?;
        timed_phase(&format!("canonical_{label}_read_and_parse"), || {
            let path = output_dir.join("repo-exposure.json");
            let text = fs::read_to_string(&path)
                .map_err(|err| format!("read {label} snapshot {}: {err}", path.display()))?;
            parse_snapshot(&text, label)
        })
    })();

    let cleanup = timed_phase(&format!("canonical_{label}_cleanup"), || {
        run_output_owned(
            "git",
            &[
                "-C".to_string(),
                repo.display().to_string(),
                "worktree".to_string(),
                "remove".to_string(),
                "--force".to_string(),
                worktree.display().to_string(),
            ],
        )
    });
    let _ = fs::remove_dir_all(&snapshot_dir);

    match (result, cleanup) {
        (Ok(snapshot), Ok(_)) => snapshot,
        (Ok(_), Err(err)) => Snapshot::unavailable(format!("cleanup {label} snapshot: {err}")),
        (Err(err), _) => Snapshot::unavailable(err),
    }
}

/// What to say when the producer refused the tree for its size instead of
/// analyzing it. Latency tracing may surround the refusal with hundreds of
/// lines, so the last line is read after the trace is dropped. Any other
/// failure is not a skipped run.
fn snapshot_not_run(label: &str, stderr: &str) -> Option<String> {
    let stderr = without_analyzer_trace(stderr);
    let reason = stderr
        .lines()
        .last()?
        .strip_prefix("ripr: pilot_cold_inventory_refused: ")?;
    Some(format!("{label} snapshot not run: {reason}"))
}

/// A failed snapshot's reason without analyzer trace lines, which stay in the
/// phase log and would otherwise push the error out of the bounded reason.
fn snapshot_failure_reason(label: &str, stdout: &str, stderr: &str) -> String {
    format!(
        "{label} snapshot failed\nstdout:\n{}\nstderr:\n{}",
        stdout.trim(),
        without_analyzer_trace(stderr).trim()
    )
}

/// The analysis root inside the detached worktree of one revision. An
/// absolute root is mapped to its place under `repo` so the snapshot still
/// reads the pinned commit; analyzing the live checkout instead would record
/// commits the evidence did not come from (#18061). A root outside `repo`
/// cannot be pinned, so the side is refused.
fn snapshot_root(repo: &Path, worktree: &Path, root: &str) -> Result<String, String> {
    let root_path = Path::new(root);
    if !root_path.is_absolute() {
        return Ok(worktree.join(root_path).display().to_string());
    }
    let canonical = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let relative = canonical(root_path)
        .strip_prefix(canonical(repo))
        .map(Path::to_path_buf)
        .map_err(|err| {
            format!(
                "root {root} is outside the repository {}, so its snapshot cannot be pinned to a commit: {err}",
                repo.display()
            )
        })?;
    Ok(worktree.join(relative).display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_failure_reason_carries_no_analyzer_trace() {
        let mut stderr =
            "ripr_repo_exposure_latency phase=index status=ok duration_ms=1\n".repeat(14);
        stderr.push_str("ripr_resource_cost_receipt token=t {}\nripr: boom\n");
        assert_eq!(snapshot_not_run("base", &stderr), None);
        assert_eq!(
            snapshot_failure_reason("base", "", &stderr),
            "base snapshot failed\nstdout:\n\nstderr:\nripr: boom"
        );
    }

    #[test]
    fn a_tree_refused_for_its_size_is_reported_as_not_run() {
        let refusal = "ripr: pilot_cold_inventory_refused: 6900 selected Rust files exceed the cold inventory limit of 5000";
        assert_eq!(
            snapshot_not_run("base", &format!("trace\n{refusal}\n")).as_deref(),
            Some(
                "base snapshot not run: 6900 selected Rust files exceed the cold inventory limit of 5000"
            )
        );
        // The resource receipt and latency lines that tracing writes after the
        // refusal do not hide it.
        let traced = format!(
            "ripr_repo_exposure_latency phase=index status=ok duration_ms=1\n{refusal}\nripr_resource_cost_receipt token=t {{}}\n"
        );
        assert_eq!(
            snapshot_not_run("head", &traced).as_deref(),
            Some(
                "head snapshot not run: 6900 selected Rust files exceed the cold inventory limit of 5000"
            )
        );
        // The analysis ran and failed, whatever was said before that.
        assert_eq!(
            snapshot_not_run("head", &format!("{refusal}\nripr: parse failed\n")),
            None
        );
        assert_eq!(snapshot_not_run("head", ""), None);
    }

    #[test]
    fn snapshot_root_pins_relative_and_absolute_scope_to_the_worktree() -> Result<(), String> {
        let repo = std::env::temp_dir().join(format!(
            "ripr-snapshot-root-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|err| err.to_string())?
                .as_nanos()
        ));
        let scoped = repo.join("crates/ripr");
        fs::create_dir_all(&scoped).map_err(|err| err.to_string())?;
        let worktree = Path::new("snapshot-worktree");
        // Compare as paths: on Windows the relative spelling keeps its `/`
        // while the canonical absolute route yields `\`, and both name the
        // same directory (#19665).
        let expected = worktree.join("crates").join("ripr");
        let relative = snapshot_root(&repo, worktree, "crates/ripr");
        // #18061: an absolute root inside the repository reads the pinned
        // worktree, the same as its relative spelling, never the live checkout.
        let absolute = snapshot_root(&repo, worktree, &scoped.display().to_string());
        let outside = std::env::temp_dir().join("ripr-snapshot-root-outside");
        let refused = snapshot_root(&repo, worktree, &outside.display().to_string());
        fs::remove_dir_all(&repo).map_err(|err| err.to_string())?;
        assert_eq!(relative.map(std::path::PathBuf::from), Ok(expected.clone()));
        assert_eq!(absolute.map(std::path::PathBuf::from), Ok(expected));
        match refused {
            Err(reason) if reason.contains("cannot be pinned") => Ok(()),
            other => Err(format!(
                "a root outside the repository must be refused: {other:?}"
            )),
        }
    }
}
