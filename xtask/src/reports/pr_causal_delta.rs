//! Producer-owned base/head comparison for PR evidence.
//!
//! This module materializes each revision once, reads the canonical repo
//! exposure snapshot produced by the same ripr binary, and then delegates
//! attribution rules to ripr::domain::compare_fixture_delta. Renderers and
//! gate policy must consume the resulting artifact rather than infer
//! causality from paths or line proximity.

use super::pr_evidence::{phase_observation, relay_analysis_trace, timed_phase};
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

pub(crate) fn write_canonical_delta(
    repo: &Path,
    base: &str,
    head: &str,
    changed_files: &[String],
    root: &str,
    binary: Result<&str, &str>,
    child_env: &[(&str, &str)],
) -> Result<(), String> {
    let mut artifact =
        build_canonical_delta(repo, base, head, changed_files, root, binary, child_env);
    record_resolved_commits(
        &mut artifact,
        resolve_commit(repo, base),
        resolve_commit(repo, head),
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

/// `<rev>^{commit}` resolved the way the consuming run receipt resolves it.
fn resolve_commit(repo: &Path, revision: &str) -> Option<String> {
    let args = vec![
        "-C".to_string(),
        repo.display().to_string(),
        "rev-parse".to_string(),
        "--verify".to_string(),
        "--quiet".to_string(),
        format!("{revision}^{{commit}}"),
    ];
    run_output_owned("git", &args)
        .ok()
        .map(|stdout| stdout.trim().to_string())
        .filter(|commit| commit.len() >= 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn build_canonical_delta(
    repo: &Path,
    base: &str,
    head: &str,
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
            observed_snapshot(repo, base, "base", binary, root, child_env),
            observed_snapshot(repo, head, "head", binary, root, child_env),
        ),
        Err(err) => (
            Snapshot::unavailable(format!("RIPR binary unavailable: {err}")),
            Snapshot::unavailable(format!("RIPR binary unavailable: {err}")),
        ),
    };

    let start = std::time::Instant::now();
    let comparison = compare_snapshots(base, head, &base_snapshot, &head_snapshot, &changed_files);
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
            snapshot_root(&worktree, root),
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
                return Err(format!(
                    "{label} snapshot failed\nstdout:\n{}\nstderr:\n{}",
                    output.stdout.trim(),
                    output.stderr.trim()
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

fn snapshot_root(worktree: &Path, root: &str) -> String {
    let root_path = Path::new(root);
    if root_path.is_absolute() {
        root.to_string()
    } else {
        worktree.join(root_path).display().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_commit_refuses_a_revision_that_does_not_name_a_commit() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(
            resolve_commit(repo, "refs/heads/ripr-18061-no-such-branch"),
            None
        );
    }

    #[test]
    fn snapshot_root_preserves_relative_and_absolute_scope() {
        let worktree = Path::new("snapshot-worktree");
        assert_eq!(
            snapshot_root(worktree, "crates/ripr"),
            worktree.join("crates/ripr").display().to_string()
        );
        let absolute = std::env::temp_dir().join("snapshot-workspace/crates/ripr");
        let absolute_string = absolute.display().to_string();
        assert_eq!(snapshot_root(worktree, &absolute_string), absolute_string);
    }
}
