//! The last step before human text about a repository is printed (#17514).
//!
//! A refusal, status page or repair handoff is composed from many fragments
//! that quote file names. Rather than each fragment spelling its own path,
//! the finished text respells every name in the work tree that holds a line
//! break, so a fragment added later is covered too.

use std::path::Path;
use std::time::Duration;

use crate::output::path::LineBreakNames;

/// Bounds on the one file listing this takes.
const LISTING_DEADLINE: Duration = Duration::from_secs(20);
const LISTING_MAX_BYTES: usize = 16 * 1024 * 1024;

/// `text` with each work-tree name that holds a line break kept on one line.
///
/// Pass only human prose, chosen by the caller's output mode: a
/// pretty-printed JSON document has real newlines between its tokens, which a
/// file name can match. Printed commands quote such a name as an escape, so
/// they do not change. The text is left as composed when Git cannot list the
/// work tree: no repository, a failure, the deadline, or the output cap.
pub(crate) fn keep_listed_names_on_one_line(root: &Path, text: String) -> String {
    if !text.contains(['\n', '\r']) {
        return text;
    }
    listed_line_break_names(root).keep_on_one_line(text)
}

fn listed_line_break_names(root: &Path) -> LineBreakNames {
    let mut names = LineBreakNames::default();
    // The whole work tree, with names from its top level, even when `root`
    // is a subdirectory.
    let args = [
        "ls-files",
        "-z",
        "--full-name",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        ":/",
    ];
    let Ok(output) = crate::git::run_git_output_with_deadline_and_limit(
        root,
        &args,
        LISTING_DEADLINE,
        LISTING_MAX_BYTES,
    ) else {
        return names;
    };
    if !output.status.success() {
        return names;
    }
    for listed in String::from_utf8_lossy(&output.stdout).split('\0') {
        if !listed.contains(['\n', '\r']) {
            continue;
        }
        // The path from the top level and from each directory below it, as a
        // nested root prints it, and each part that is printed on its own.
        let below = listed.match_indices('/').map(|(at, _)| &listed[at + 1..]);
        for path in std::iter::once(listed).chain(below) {
            add_distinct(&mut names, path);
            add_distinct(
                &mut names,
                crate::analysis::stable_path_text(Path::new(path)).as_ref(),
            );
        }
        for part in listed.split('/') {
            add_distinct(&mut names, part);
        }
    }
    names
}

/// Adds `name` unless only whitespace precedes its first line break. Such a
/// spelling also matches the break between two of ripr's own rows (a name
/// that is a newline and `- `, say), so it is replaced only with the
/// directory in front of it; at the top level, the fragment that prints it
/// spells it.
fn add_distinct(names: &mut LineBreakNames, name: &str) {
    let head = name.split(['\n', '\r']).next().unwrap_or_default();
    if !head.trim().is_empty() {
        names.add(name);
    }
}

#[cfg(all(test, unix))]
mod tests;
