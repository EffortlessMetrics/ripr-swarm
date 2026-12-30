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
//!   different live checkout (a registered worktree or a separate clone).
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

/// Worktree paths from `git worktree list --porcelain`. Bare entries have no
/// working tree and prunable entries name a checkout that is gone, so neither
/// can own a build directory.
pub(crate) fn parse_worktrees(text: &str) -> Vec<PathBuf> {
    text.split("\n\n")
        .filter_map(|block| {
            let mut path = None;
            let mut skip = false;
            for line in block.lines() {
                if let Some(rest) = line.strip_prefix("worktree ") {
                    path = Some(PathBuf::from(rest));
                } else if line == "bare" || line == "prunable" || line.starts_with("prunable ") {
                    skip = true;
                }
            }
            path.filter(|_| !skip)
        })
        .collect()
}

fn read_marker(dir: &Path) -> Option<PathBuf> {
    read_marker_file(&dir.join(OWNER_MARKER))
}

fn read_marker_file(path: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(path).ok()?;
    let first = text.lines().next()?.trim();
    (!first.is_empty()).then(|| PathBuf::from(first))
}

/// How a directory's ownership marker relates to this worktree.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MarkerState {
    /// No marker, or one with no owner line.
    Absent,
    /// The marker names this worktree.
    Own,
    /// The marker names a directory that is gone or is no longer a Git
    /// checkout, so no live proof can be using the claim.
    Stale(PathBuf),
    /// The marker names another live checkout: a registered worktree, or a
    /// separate clone this checkout's `git worktree list` cannot see.
    Foreign(PathBuf),
}

pub(crate) fn marker_state(
    marker: &Option<PathBuf>,
    root: &Path,
    worktrees: &[PathBuf],
) -> MarkerState {
    marker_state_within(marker, root, worktrees, None)
}

/// `marker_state`, looking for a checkout only at or below `ceiling` when one
/// is given (tests run inside this repository's checkout, so they set one).
pub(crate) fn marker_state_within(
    marker: &Option<PathBuf>,
    root: &Path,
    worktrees: &[PathBuf],
    ceiling: Option<&Path>,
) -> MarkerState {
    let Some(raw) = marker else {
        return MarkerState::Absent;
    };
    let owner = canonical(raw);
    if owner == root {
        MarkerState::Own
    } else if owner.exists() && is_inside_checkout(&owner, worktrees, ceiling) {
        MarkerState::Foreign(owner)
    } else {
        MarkerState::Stale(owner)
    }
}

/// Whether `owner` (a recorded `workspace_root`, which may be a subdirectory
/// of its checkout) lies in a registered worktree or any Git checkout.
fn is_inside_checkout(owner: &Path, worktrees: &[PathBuf], ceiling: Option<&Path>) -> bool {
    owner
        .ancestors()
        .take_while(|dir| ceiling.is_none_or(|ceiling| dir.starts_with(ceiling)))
        .any(|dir| worktrees.iter().any(|worktree| worktree == dir) || dir.join(".git").exists())
}

/// What claiming one directory did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Claim {
    Claimed,
    AlreadyOwn,
    Reclaimed(PathBuf),
}

/// Claim `dir` for `root`, re-judging a marker another worktree may have
/// written first.
///
/// The marker is written to a private temporary file and hard-linked into
/// place, so it appears complete or not at all and only one claimant's link
/// succeeds. A stale marker is first renamed to a private name (only one
/// claimant's rename succeeds) and re-read there; if it turns out to be a live
/// claim written after this claimant judged it, it is linked back and the
/// claim is refused.
pub(crate) fn claim_dir(dir: &Path, root: &Path, worktrees: &[PathBuf]) -> Result<Claim, String> {
    fs::create_dir_all(dir)
        .map_err(|err| format!("create build directory {}: {err}", dir.display()))?;
    let path = dir.join(OWNER_MARKER);
    let pending = dir.join(format!("{OWNER_MARKER}.{}.claim", std::process::id()));
    fs::write(&pending, format!("{}\n", root.display()))
        .map_err(|err| format!("claim build directory {}: {err}", dir.display()))?;
    let outcome = claim_with(dir, &path, &pending, root, worktrees);
    let _ = fs::remove_file(&pending);
    outcome
}

fn claim_with(
    dir: &Path,
    path: &Path,
    pending: &Path,
    root: &Path,
    worktrees: &[PathBuf],
) -> Result<Claim, String> {
    let mut reclaimed = None;
    for _ in 0..3 {
        match link_marker(pending, path, &format!("{}", root.display())) {
            Ok(()) => {
                return Ok(match reclaimed {
                    Some(old) => Claim::Reclaimed(old),
                    None => Claim::Claimed,
                });
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                match marker_state(&read_marker(dir), root, worktrees) {
                    MarkerState::Own => return Ok(Claim::AlreadyOwn),
                    MarkerState::Foreign(owner) => return Err(foreign_message(dir, &owner, root)),
                    MarkerState::Stale(_) | MarkerState::Absent => {
                        if let Some(old) = retire_marker(dir, path, root, worktrees)? {
                            reclaimed = Some(old);
                        }
                    }
                }
            }
            Err(err) => {
                return Err(format!("claim build directory {}: {err}", dir.display()));
            }
        }
    }
    Err(format!(
        "build directory {} marker kept changing during the claim; retry",
        dir.display()
    ))
}

/// Put the complete marker at `path` only if none exists. Hard links make this
/// atomic; on a filesystem without them (FAT, some network mounts) fall back to
/// an exclusive create, whose content appears a moment after the file.
fn link_marker(pending: &Path, path: &Path, owner: &str) -> std::io::Result<()> {
    use std::io::Write;

    match fs::hard_link(pending, path) {
        Err(err) if err.kind() != std::io::ErrorKind::AlreadyExists => {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            writeln!(file, "{owner}")
        }
        other => other,
    }
}

/// Move a marker judged stale out of the way, returning its old owner. If the
/// moved marker is a live claim that replaced the stale one in the meantime,
/// put it back and refuse.
fn retire_marker(
    dir: &Path,
    path: &Path,
    root: &Path,
    worktrees: &[PathBuf],
) -> Result<Option<PathBuf>, String> {
    let retired = dir.join(format!("{OWNER_MARKER}.{}.stale", std::process::id()));
    match fs::rename(path, &retired) {
        Ok(()) => {}
        // Another claimant moved it first; retry the link.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(format!("reclaim build directory {}: {err}", dir.display()));
        }
    }
    let state = marker_state(&read_marker_file(&retired), root, worktrees);
    // Put a live marker back. If a third claimant linked its own marker in
    // the moment the live one was moved away, the moved claim cannot be put
    // back; say so rather than report a clean refusal.
    let restore = |retired: &Path| -> Result<(), String> {
        let owner = read_marker_file(retired)
            .map(|owner| owner.display().to_string())
            .unwrap_or_default();
        let linked = link_marker(retired, path, &owner);
        let _ = fs::remove_file(retired);
        linked.map_err(|err| {
            format!(
                "build directory {} was claimed by two worktrees at once ({err}); \
                 stop the other proofs using it and rerun",
                dir.display()
            )
        })
    };
    match state {
        // A marker this worktree wrote: if it cannot go back, the next link
        // attempt re-judges whatever is there now.
        MarkerState::Own => {
            let _ = restore(&retired);
            Ok(None)
        }
        MarkerState::Foreign(owner) => {
            restore(&retired)?;
            Err(foreign_message(dir, &owner, root))
        }
        MarkerState::Stale(owner) => {
            let _ = fs::remove_file(&retired);
            Ok(Some(owner))
        }
        MarkerState::Absent => {
            let _ = fs::remove_file(&retired);
            Ok(None)
        }
    }
}

fn foreign_message(dir: &Path, owner: &Path, root: &Path) -> String {
    format!(
        "{} is already claimed by live worktree {}, not this worktree {}; \
         use a different directory, or delete {} if that claim is wrong",
        dir.display(),
        owner.display(),
        root.display(),
        dir.join(OWNER_MARKER).display()
    )
}

fn claim_external_markers(facts: &BuildDirFacts) -> Result<(), String> {
    let root = canonical(&facts.workspace_root);
    let worktrees = canonical_worktrees(facts, &root);
    let mut seen: Vec<PathBuf> = Vec::new();
    for raw in [
        &facts.target_directory,
        facts
            .build_directory
            .as_ref()
            .unwrap_or(&facts.target_directory),
    ] {
        let dir = canonical(raw);
        if seen.contains(&dir) || owner_of(&dir, &worktrees, path_contains).is_some() {
            continue;
        }
        seen.push(dir.clone());
        if let Claim::Reclaimed(old) = claim_dir(&dir, &root, &worktrees)? {
            println!(
                "check-parallel-build-dir: reclaimed {} from stale owner {} (gone or no longer a Git checkout)",
                dir.display(),
                old.display()
            );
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
                if let MarkerState::Foreign(owner) = marker_state(marker, &root, &worktrees) {
                    return Err(format!("{label} {}", foreign_message(&dir, &owner, &root)));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
