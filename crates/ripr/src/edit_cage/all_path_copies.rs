//! The copies of many paths from one set of Git reads (#22092).
//!
//! [`path_copies`] runs five Git commands for a path, and the guard reads
//! before each make that about 19 processes. A commit step names every changed
//! file, so a check with 150 of them started 2,800. The same Git commands take
//! a list of paths, and each answer names the path it is for.

use super::{
    EntryFacts, PathCopies, committed_copy, copies_from_rows, core_filemode,
    entry_facts_from_status, git_bytes, git_text, path_copies,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Path text one Git command carries. Windows caps a whole command line at
/// 32,767 UTF-16 units.
const PATH_BYTES_PER_COMMAND: usize = 16 * 1024;

/// [`path_copies`] with its entry facts for each of `paths`, in order.
pub(super) fn read(root: &Path, head: &str, paths: &[String]) -> Vec<Option<PathCopies>> {
    groups(paths)
        .into_iter()
        .flat_map(|group| read_group(root, head, group))
        .collect()
}

/// A group whose answer cannot be matched to its paths is halved until the
/// path at fault is read alone, so one such path does not slow the others.
fn read_group(root: &Path, head: &str, paths: &[String]) -> Vec<Option<PathCopies>> {
    if let [path] = paths {
        return vec![path_copies(root, head, path, true)];
    }
    together(root, head, paths).unwrap_or_else(|| {
        let (left, right) = paths.split_at(paths.len() / 2);
        let mut copies = read_group(root, head, left);
        copies.extend(read_group(root, head, right));
        copies
    })
}

/// `paths` cut into runs that fit one command line each.
fn groups(paths: &[String]) -> Vec<&[String]> {
    let mut groups = Vec::new();
    let mut start = 0;
    let mut bytes = 0;
    for (at, path) in paths.iter().enumerate() {
        if at > start && bytes + path.len() > PATH_BYTES_PER_COMMAND {
            groups.push(&paths[start..at]);
            start = at;
            bytes = 0;
        }
        bytes += path.len() + 1;
    }
    if start < paths.len() {
        groups.push(&paths[start..]);
    }
    groups
}

/// Every path of one group from one run of each Git command. `None` when a
/// command fails or answers about anything other than exactly these paths (a
/// directory's children, an unknown record), or when one path is a directory
/// of another: asked about both, `ls-tree` leaves the directory out.
fn together(root: &Path, head: &str, paths: &[String]) -> Option<Vec<Option<PathCopies>>> {
    let asked: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    if asked.iter().any(|path| {
        Path::new(path)
            .ancestors()
            .skip(1)
            .filter_map(Path::to_str)
            .any(|directory| asked.contains(directory))
    }) {
        return None;
    }
    let run = |command: &[&str]| {
        let args: Vec<&str> = command
            .iter()
            .copied()
            .chain(["--"])
            .chain(asked.iter().copied())
            .collect();
        String::from_utf8(git_bytes(root, &args).ok()?).ok()
    };
    let tree = run(&["--literal-pathspecs", "ls-tree", "-z", head])?;
    let tree = first_rows(&asked, tree.split('\0'), |row| row.split_once('\t'))?;
    let index = run(&["--literal-pathspecs", "ls-files", "--stage", "-v", "-z"])?;
    let index = first_rows(&asked, index.split('\0'), |row| row.split_once('\t'))?;
    // `--no-renames`: asked about one path, status has no pair to report as a
    // rename. Asked about both ends, it would print one record for the two.
    let status = run(&[
        "--no-optional-locks",
        "--literal-pathspecs",
        "status",
        "--porcelain=v2",
        "-z",
        "--no-show-stash",
        "--no-renames",
        "--untracked-files=all",
        "--ignored=no",
    ])?;
    let status = first_rows(&asked, status.split('\0'), status_record)?;
    let filemode = core_filemode(root).ok()?;

    let mut committed = BTreeMap::new();
    let mut present = Vec::new();
    for path in &asked {
        let Some(copy) = committed_copy(tree.get(path).copied().unwrap_or_default()) else {
            continue;
        };
        match std::fs::symlink_metadata(root.join(path)) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => continue,
            Ok(_) => present.push(*path),
        }
        committed.insert(*path, copy);
    }
    let worktree = if present.is_empty() {
        BTreeMap::new()
    } else {
        let args: Vec<&str> = ["hash-object", "--"]
            .into_iter()
            .chain(present.iter().copied())
            .collect();
        let blobs = git_text(root, &args).ok()?;
        let blobs: Vec<String> = blobs.lines().map(str::to_string).collect();
        if blobs.len() != present.len() {
            return None;
        }
        present.into_iter().zip(blobs).collect()
    };

    Some(
        paths
            .iter()
            .map(|path| {
                let path = path.as_str();
                let mut copies = copies_from_rows(
                    committed.get(path)?.clone(),
                    worktree.get(path).cloned(),
                    Ok(index.get(path).copied().unwrap_or_default().to_string()),
                );
                if let Ok(EntryFacts {
                    committed_mode,
                    index_mode,
                    skip_worktree,
                    ..
                }) = copies.entry
                {
                    copies.entry = entry_facts_from_status(
                        &filemode,
                        status.get(path).copied(),
                        committed_mode,
                        index_mode,
                        skip_worktree,
                    );
                }
                Some(copies)
            })
            .collect(),
    )
}

/// The first row for each path (an unmerged path has several), or `None` when
/// a row has no path or names one that was not asked about.
fn first_rows<'rows>(
    asked: &BTreeSet<&str>,
    rows: impl Iterator<Item = &'rows str>,
    split: impl Fn(&'rows str) -> Option<(&'rows str, &'rows str)>,
) -> Option<BTreeMap<&'rows str, &'rows str>> {
    let mut first = BTreeMap::new();
    for row in rows.filter(|row| !row.is_empty()) {
        let (facts, path) = split(row)?;
        if !asked.contains(path) {
            return None;
        }
        first.entry(path).or_insert(facts);
    }
    Some(first)
}

/// A porcelain v2 record and the path that ends it. The record keeps its path:
/// the reader counts fields from the front.
fn status_record(record: &str) -> Option<(&str, &str)> {
    let fields_before_path = match record.split(' ').next()? {
        "?" => 1,
        "1" => 8,
        "u" => 10,
        _ => return None,
    };
    Some((record, record.splitn(fields_before_path + 1, ' ').last()?))
}

#[cfg(test)]
mod tests;
