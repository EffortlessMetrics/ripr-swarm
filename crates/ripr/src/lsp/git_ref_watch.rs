//! Git ref moves change the analyzed diff without changing any analysis input
//! (#16660, #18077): a commit on the current branch while the base is `HEAD`,
//! a checkout in a linked worktree, a fetch or rebase that moves the base, or
//! any write to a reftable stack. The root `.git/HEAD` watcher sees none of
//! these, and a root below the repository top has no root `.git` at all.
//!
//! The ref stores are located through Git, watched where they are, and an event
//! refreshes only when the resolved checkout identity moved.
//!
//! The checkout's Git index is watched with them (#20490): `git add` of a new
//! file, or `git rm --cached`, changes which files the diff covers and writes
//! nothing else.
use super::config::LspAnalysisConfig;
use std::path::{Path, PathBuf};

/// Every path below `<base>/refs`: loose branch, tag and remote-tracking refs.
pub(super) const LOOSE_REFS: &str = "refs/**";
pub(super) const REFTABLE_STACK: &str = "reftable/tables.list";

/// The checkout's own index, in its Git directory.
pub(super) const INDEX: &str = "index";

/// One watched ref-store location: the exact file `pattern` below `base`, or
/// for [`LOOSE_REFS`] every path below `base/refs`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RefWatchPath {
    pub(super) base: PathBuf,
    pub(super) pattern: &'static str,
}

#[derive(PartialEq)]
pub(super) struct Checkout {
    // Keep symbolic names as bytes: two branch names may resolve to one commit.
    head: Vec<u8>,
    base: (String, String),
}

/// Locate the ref stores of the checkout at `root`. `None` is inconclusive (a
/// spawn failure or deadline) and is retried; an empty list means there is
/// nothing to watch, for example a root outside any repository.
pub(super) async fn ref_watch_paths(
    root: &Path,
    config: &LspAnalysisConfig,
) -> Option<Vec<RefWatchPath>> {
    let root = root.to_owned();
    let timeout = Some(config.git_timeout);
    tokio::task::spawn_blocking(move || {
        let output = crate::git::run_git_output_with_deadline(
            &root,
            &["rev-parse", "--absolute-git-dir", "--git-common-dir"],
            timeout,
        )
        .ok()?;
        if !output.status.success() {
            return Some(Vec::new());
        }
        let stdout = String::from_utf8(output.stdout).ok()?;
        let mut lines = stdout.lines();
        let git_dir = lines.next().filter(|line| !line.is_empty())?;
        let common_dir = lines.next().filter(|line| !line.is_empty())?;
        let git_dir = PathBuf::from(git_dir);
        // `--git-common-dir` may be relative to the working directory, while
        // `--absolute-git-dir` is Git's resolved path. Outside a linked
        // worktree they name one directory: keep Git's spelling for both, so
        // a symlinked root neither reads as linked nor anchors two forms.
        let common_dir = super::uri::normalize_path(&root.join(common_dir));
        let common_dir = match (git_dir.canonicalize(), common_dir.canonicalize()) {
            (Ok(git), Ok(common)) if git == common => git_dir.clone(),
            _ => common_dir,
        };
        Some(ref_store_paths(&git_dir, &common_dir))
    })
    .await
    .ok()
    .flatten()
}

/// The files a ref move writes. A reftable repository writes its stack list;
/// a linked worktree keeps its own `HEAD` in a per-worktree stack. A files
/// repository writes the worktree's `HEAD`, a loose ref under the common
/// `refs/`, or the common `packed-refs`. Either format keeps one index per
/// worktree.
pub(super) fn ref_store_paths(git_dir: &Path, common_dir: &Path) -> Vec<RefWatchPath> {
    let at = |base: &Path, pattern| RefWatchPath {
        base: base.to_owned(),
        pattern,
    };
    let linked = git_dir != common_dir;
    if common_dir.join(REFTABLE_STACK).is_file() {
        let mut paths = vec![at(common_dir, REFTABLE_STACK)];
        if linked {
            paths.push(at(git_dir, REFTABLE_STACK));
        }
        paths.push(at(git_dir, INDEX));
        return paths;
    }
    vec![
        at(git_dir, "HEAD"),
        at(git_dir, INDEX),
        at(common_dir, "packed-refs"),
        at(common_dir, LOOSE_REFS),
    ]
}

pub(super) async fn checkout(root: PathBuf, config: LspAnalysisConfig) -> Option<Checkout> {
    tokio::task::spawn_blocking(move || {
        let timeout = Some(config.git_timeout);
        let head = crate::git::run_git_output_with_deadline(
            &root,
            &["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"],
            timeout,
        )
        .ok()?;
        if !head.status.success() {
            return None;
        }
        let base = match config.base_ref {
            Some(name) => {
                let commit = crate::analysis::resolve_base_commit(&root, Some(&name), timeout)?;
                (name, commit)
            }
            None => crate::analysis::resolve_default_base_commit(&root, timeout).ok()?,
        };
        Some(Checkout {
            head: head.stdout,
            base,
        })
    })
    .await
    .ok()
    .flatten()
}

/// How many files the watched index tracks, from its fixed 12-byte header:
/// `DIRC`, a version, then the entry count. `git status` and `git diff`
/// rewrite the index to refresh cached file times, so a write alone means
/// nothing; the count moves when a file becomes tracked or stops being
/// tracked. `None` when no index can be read, as in a repository before its
/// first `git add`.
pub(super) fn tracked_file_count(paths: &[RefWatchPath]) -> Option<u32> {
    use std::io::Read as _;
    let index = paths.iter().find(|watched| watched.pattern == INDEX)?;
    let mut header = [0u8; 12];
    std::fs::File::open(index.base.join(INDEX))
        .ok()?
        .read_exact(&mut header)
        .ok()?;
    let [b'D', b'I', b'R', b'C', _, _, _, _, count @ ..] = header else {
        return None;
    };
    Some(u32::from_be_bytes(count))
}
