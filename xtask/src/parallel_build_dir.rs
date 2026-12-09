//! Guard for parallel local Cargo proofs (#18026).
//!
//! Two worktrees that compile into one effective Cargo output directory can
//! reuse each other's fresh rlibs and report phantom compile errors or stale
//! results (#16372). `cargo xtask check-parallel-build-dir` reads
//! `cargo metadata --format-version 1 --no-deps` (`workspace_root`,
//! `target_directory`, and `build_directory` when Cargo reports it) and
//! `git worktree list --porcelain`, then refuses when an effective directory
//!
//! - lies inside another registered worktree (including that worktree's
//!   default `target/`),
//! - contains any registered worktree (a shared parent such as `~/wt`), or
//! - sits outside every worktree but carries an ownership marker naming a
//!   different worktree.
//!
//! Every path is canonicalized first, so a symlink or junction that aliases
//! another worktree's directory is judged by its destination. A directory
//! outside every worktree that passes is claimed with a marker file so a later
//! worktree pointed at the same directory is refused.
//!
//! The command is an explicit operator helper. It is not part of `precommit`:
//! it spawns `cargo metadata` and `git`, and a clean single-worktree checkout
//! has nothing to guard. Native Windows (junction) behavior is not exercised
//! here; see `docs/agent-context/validation.md`.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::run::run_output;

/// Marker written into an externally allocated build directory.
const OWNER_MARKER: &str = ".ripr-build-dir-owner";

/// What the guard needs to judge the effective directories.
#[derive(Debug)]
pub(crate) struct BuildDirFacts {
    pub(crate) workspace_root: PathBuf,
    pub(crate) target_directory: PathBuf,
    pub(crate) build_directory: Option<PathBuf>,
    /// Every worktree `git worktree list --porcelain` registers.
    pub(crate) registered_worktrees: Vec<PathBuf>,
    /// Owner recorded in the target directory's marker, if any.
    pub(crate) target_marker: Option<PathBuf>,
    /// Owner recorded in the build directory's marker, if any.
    pub(crate) build_marker: Option<PathBuf>,
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    if let Some(arg) = args.first() {
        return Err(format!(
            "unknown check-parallel-build-dir argument `{arg}`; use `cargo xtask check-parallel-build-dir`"
        ));
    }
    let metadata = run_output(
        "cargo",
        &[
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ],
    )?;
    let worktrees = run_output("git", &["worktree", "list", "--porcelain"])?;
    let facts = facts_from(&metadata, &worktrees)?;
    judge(&facts, path_contains)?;
    claim_external_markers(&facts)?;
    println!(
        "check-parallel-build-dir: target {} is private to {}",
        facts.target_directory.display(),
        facts.workspace_root.display()
    );
    Ok(())
}

fn facts_from(metadata_json: &str, worktree_porcelain: &str) -> Result<BuildDirFacts, String> {
    let (workspace_root, target_directory, build_directory) = parse_metadata(metadata_json)?;
    let target_marker = read_marker(&target_directory);
    let build_marker = build_directory.as_deref().and_then(read_marker);
    Ok(BuildDirFacts {
        workspace_root,
        target_directory,
        build_directory,
        registered_worktrees: parse_worktrees(worktree_porcelain),
        target_marker,
        build_marker,
    })
}

/// `workspace_root`, `target_directory` and the optional `build_directory`.
pub(crate) fn parse_metadata(text: &str) -> Result<(PathBuf, PathBuf, Option<PathBuf>), String> {
    let value: Value =
        serde_json::from_str(text).map_err(|err| format!("cargo metadata is not JSON: {err}"))?;
    let field = |name: &str| value.get(name).and_then(Value::as_str).map(PathBuf::from);
    let workspace_root =
        field("workspace_root").ok_or("cargo metadata has no workspace_root".to_string())?;
    let target_directory =
        field("target_directory").ok_or("cargo metadata has no target_directory".to_string())?;
    Ok((workspace_root, target_directory, field("build_directory")))
}

/// Worktree paths from `git worktree list --porcelain`.
pub(crate) fn parse_worktrees(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(PathBuf::from)
        .collect()
}

fn read_marker(dir: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(dir.join(OWNER_MARKER)).ok()?;
    let first = text.lines().next()?.trim();
    (!first.is_empty()).then(|| PathBuf::from(first))
}

fn claim_external_markers(facts: &BuildDirFacts) -> Result<(), String> {
    let root = canonical(&facts.workspace_root);
    let worktrees = canonical_worktrees(facts, &root);
    let dirs = [
        (&facts.target_directory, &facts.target_marker),
        (
            facts
                .build_directory
                .as_ref()
                .unwrap_or(&facts.target_directory),
            &facts.build_marker,
        ),
    ];
    for (dir, marker) in dirs {
        let dir = canonical(dir);
        if marker.is_none() && owner_of(&dir, &worktrees, path_contains).is_none() {
            fs::create_dir_all(&dir)
                .map_err(|err| format!("create build directory {}: {err}", dir.display()))?;
            fs::write(dir.join(OWNER_MARKER), format!("{}\n", root.display()))
                .map_err(|err| format!("claim build directory {}: {err}", dir.display()))?;
        }
    }
    Ok(())
}

/// Whether `parent` equals or contains `child`. This is the identity check;
/// the negative control replaces it with one that never matches.
pub(crate) fn path_contains(parent: &Path, child: &Path) -> bool {
    child.starts_with(parent)
}

/// Resolve symlinks of the deepest existing ancestor and append the rest, so
/// a not-yet-created directory still compares by its real destination.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    let mut probe = path.to_path_buf();
    loop {
        if let Ok(mut out) = fs::canonicalize(&probe) {
            for part in missing.iter().rev() {
                if part == ".." {
                    out.pop();
                } else if part != "." {
                    out.push(part);
                }
            }
            return out;
        }
        let name = match probe.components().next_back() {
            Some(Component::Normal(name)) => name.to_os_string(),
            Some(Component::ParentDir) => "..".into(),
            Some(Component::CurDir) => ".".into(),
            _ => return path.to_path_buf(),
        };
        missing.push(name);
        if !probe.pop() {
            return path.to_path_buf();
        }
    }
}

fn canonical_worktrees(facts: &BuildDirFacts, root: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = facts
        .registered_worktrees
        .iter()
        .map(|path| canonical(path))
        .collect();
    if !all.iter().any(|path| path == root) {
        all.push(root.to_path_buf());
    }
    all
}

/// The most deeply nested worktree that contains `dir`, if any.
fn owner_of(
    dir: &Path,
    worktrees: &[PathBuf],
    contains: fn(&Path, &Path) -> bool,
) -> Option<PathBuf> {
    worktrees
        .iter()
        .filter(|worktree| contains(worktree, dir))
        .max_by_key(|worktree| worktree.components().count())
        .cloned()
}

/// Refuse a target or build directory that is not private to this worktree.
pub(crate) fn judge(
    facts: &BuildDirFacts,
    contains: fn(&Path, &Path) -> bool,
) -> Result<(), String> {
    let root = canonical(&facts.workspace_root);
    let worktrees = canonical_worktrees(facts, &root);
    let build_dir = facts
        .build_directory
        .as_ref()
        .unwrap_or(&facts.target_directory);
    let checks = [
        (
            "target_directory",
            &facts.target_directory,
            &facts.target_marker,
        ),
        ("build_directory", build_dir, &facts.build_marker),
    ];
    for (label, raw, marker) in checks {
        let dir = canonical(raw);
        if let Some(inside) = worktrees.iter().find(|worktree| contains(&dir, worktree)) {
            return Err(format!(
                "{label} {} contains worktree {}; allocate one private directory per worktree",
                dir.display(),
                inside.display()
            ));
        }
        match owner_of(&dir, &worktrees, contains) {
            Some(owner) if owner != root => {
                return Err(format!(
                    "{label} {} (from {}) lies inside worktree {}, not this worktree {}; \
                     parallel proofs there would share one build directory",
                    dir.display(),
                    raw.display(),
                    owner.display(),
                    root.display()
                ));
            }
            Some(_) => {}
            None => {
                if let Some(owner) = marker.as_ref().map(|owner| canonical(owner))
                    && owner != root
                {
                    return Err(format!(
                        "{label} {} is already claimed by worktree {}, not this worktree {}",
                        dir.display(),
                        owner.display(),
                        root.display()
                    ));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
