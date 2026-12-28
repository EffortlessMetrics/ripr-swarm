//! Authority for runner configs read above a submodule's own Git worktree.

use super::{
    SNAPSHOT_PARENT_LIMIT, git_bytes, hidden_index_snapshot_configs, normalized_key,
    parse_ls_tree_z, status_records,
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// A child commit cannot identify an enclosing revision. Use the checked-out
/// superproject's HEAD only when its gitlink records this exact child HEAD.
pub(super) fn unverified(root: &Path, prefix: &str, deadline: Option<Duration>) -> bool {
    let depth = Path::new(prefix).components().count();
    // Git reports the prefix of the physical directory even for "." or a
    // symlink to a nested package. Follow the same path as the config reader.
    // The boundary check also needs a named directory at every depth: "." has
    // no name to look up in an enclosing index, so a plain linked worktree
    // would read as a submodule.
    let Ok(canonical) = root.canonicalize() else {
        return true;
    };
    let Some(top) = canonical.ancestors().nth(depth) else {
        return true;
    };
    let mut checkout = top.to_path_buf();
    let mut remaining = SNAPSHOT_PARENT_LIMIT.saturating_sub(depth);
    // The config reader decides which checkouts belong to a superproject: a
    // `.git` pointer file. A submodule that keeps a `.git` directory reads as
    // its own repository top and is not checked here (#19253).
    while checkout.join(".git").exists()
        && !crate::analysis::language::snapshot_repository_boundary(&checkout)
    {
        let Some((parent, steps)) = verified_parent(&checkout, deadline) else {
            return true;
        };
        let Some(next) = remaining.checked_sub(steps) else {
            return true;
        };
        remaining = next;
        checkout = parent;
    }
    false
}

fn verified_parent(child: &Path, deadline: Option<Duration>) -> Option<(PathBuf, usize)> {
    // A selector inherited from a child checkout can redirect the parent
    // status call back to the child's index or worktree.
    if [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ]
    .iter()
    .any(|key| std::env::var_os(key).is_some())
    {
        return None;
    }
    let child = child.canonicalize().ok()?;
    let location = git_bytes(
        &child,
        &["rev-parse", "--show-superproject-working-tree"],
        deadline,
    )
    .ok()?;
    let location = std::str::from_utf8(&location).ok()?.strip_suffix('\n')?;
    // On Unix a trailing carriage return can be part of the directory name.
    #[cfg(windows)]
    let location = location.strip_suffix('\r').unwrap_or(location);
    let parent = Path::new(location).canonicalize().ok()?;
    let relative = child.strip_prefix(&parent).ok()?;
    let key = normalized_key(relative)?;
    let head = git_bytes(&child, &["rev-parse", "--verify", "HEAD"], deadline).ok()?;
    let head = std::str::from_utf8(&head).ok()?.trim_end();
    let tree = git_bytes(
        &parent,
        &["--literal-pathspecs", "ls-tree", "-z", "HEAD", "--", &key],
        deadline,
    )
    .ok()?;
    let entries = parse_ls_tree_z(&tree).ok()?;
    if !matches!(entries.as_slice(), [(name, entry)] if name == &key && entry.mode == "160000" && entry.object == head)
    {
        return None;
    }
    // Run in the containing directory so Git supplies its literal prefix.
    // The child's own Git commands cannot inspect these superproject paths.
    let directory = relative.parent()?;
    let child_parent = child.parent()?;
    let directory_prefix = directory.to_str()?;
    let records = status_records(child_parent, directory_prefix, false, deadline).ok()?;
    let changed = records.snapshot_inputs.iter().any(|name| {
        !name.ends_with(".snap")
            && Path::new(name)
                .parent()
                .is_some_and(|dir| directory.starts_with(dir))
    });
    if changed
        || hidden_index_snapshot_configs(child_parent, directory_prefix, true, deadline)
            .ok()
            .is_some_and(|paths| !paths.is_empty())
    {
        return None;
    }
    Some((parent, relative.components().count()))
}
