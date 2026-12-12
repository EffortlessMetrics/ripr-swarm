//! #15121: a `copy from`/`copy to` section creates a file whose copied lines
//! the patch does not carry. A rename moves code; a copy leaves its source in
//! place, so every line of the destination is new code in the candidate. The
//! diff intake therefore reads each copy destination from the working tree as
//! an added file, the same changed lines the patch would name without copy
//! detection (`git diff --no-renames`).

use super::model::{ChangedFile, ChangedLine};
use super::parse::{DIFF_CHANGED_LINE_LIMIT_ENV, diff_changed_line_limit_from_env_core};
use std::path::{Path, PathBuf};

/// Replace the changed lines of every copy destination with the whole file
/// as added lines, and report whether any destination was read that way. A
/// destination that is not a regular file reached through real directories
/// below `root`, has no content in the analyzed snapshot, or is not UTF-8
/// text, keeps the lines its section carried: the absent-file disclosure,
/// not this reader, owns a missing file. The parser's changed-line ceiling
/// stays in force over the expanded total.
pub(crate) fn expand_copy_destinations(
    changed_files: &mut [ChangedFile],
    copy_destinations: &[PathBuf],
    root: &Path,
) -> Result<bool, String> {
    if copy_destinations.is_empty() {
        return Ok(false);
    }
    let limit = diff_changed_line_limit_from_env_core().map_err(String::from)?;
    expand_within(changed_files, copy_destinations, root, limit)
}

/// [`expand_copy_destinations`] under an explicit changed-line ceiling. The
/// ceiling bounds the retained `ChangedLine` payloads as it does in the
/// parser: each destination collects at most the remaining allowance plus
/// one line, and the first destination past it refuses the run before any
/// later one is read.
fn expand_within(
    changed_files: &mut [ChangedFile],
    copy_destinations: &[PathBuf],
    root: &Path,
    limit: usize,
) -> Result<bool, String> {
    let payload = |file: &ChangedFile| file.added_lines.len() + file.removed_lines.len();
    let mut total = changed_files.iter().map(payload).sum::<usize>();
    let mut expanded = false;
    for file in changed_files.iter_mut() {
        if !copy_destinations.contains(&file.path) {
            continue;
        }
        // The same read the adapters make: committed bytes for a dirty path
        // under a committed-history overlay, the working tree otherwise.
        let Some(source) =
            crate::analysis::workspace::worktree_regular_source_file(root, &file.path)
                .and_then(|on_disk| {
                    let relative = on_disk.strip_prefix(root).ok()?;
                    crate::analysis::committed_source::read_source_bytes(root, relative).ok()?
                })
                .and_then(|bytes| String::from_utf8(bytes).ok())
        else {
            continue;
        };
        let others = total.saturating_sub(payload(file));
        let allowance = limit.saturating_sub(others);
        let added = whole_file_as_added(&source, allowance.saturating_add(1));
        if added.len() > allowance {
            let count = others.saturating_add(added.len());
            return Err(format!(
                "diff_scope_oversized: at least {count} changed lines, counting every line of \
                 the files the diff creates by copy, exceed the {DIFF_CHANGED_LINE_LIMIT_ENV} \
                 limit ({limit}); reading stopped before the remaining copied lines and \
                 analysis was not run. Repair route: reduce the diff scope, run a narrower \
                 diff, or raise the limit via {DIFF_CHANGED_LINE_LIMIT_ENV}=<number>."
            ));
        }
        total = others + added.len();
        expanded |= !added.is_empty();
        file.removed_lines.clear();
        file.added_lines = added;
    }
    Ok(expanded)
}

/// The first `max` lines of `source` as added lines, numbered and spelled the
/// way the parser records a new file's hunk: no line ending, no line-1
/// byte-order mark.
fn whole_file_as_added(source: &str, max: usize) -> Vec<ChangedLine> {
    source
        .strip_prefix('\u{feff}')
        .unwrap_or(source)
        .lines()
        .take(max)
        .enumerate()
        .map(|(index, text)| ChangedLine {
            line: index + 1,
            text: text.to_string(),
            new_side_line: index + 1,
        })
        .collect()
}

#[cfg(test)]
mod tests;
