//! The last step before human text about a repository is printed (#17514).
//!
//! A refusal, status page or repair handoff is composed from many fragments
//! that quote file names. Rather than each fragment spelling its own path,
//! the finished text respells every name in the work tree that holds a line
//! break, so a fragment added later is covered too.
//!
//! A file name is chosen by whoever wrote the repository and can spell ripr's
//! own wording across two rows, so this is deliberately narrow: only a
//! spelling that ends in a file extension, and only where it stands as a name.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use crate::output::path::prose_path_text;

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
    // Longest first, so a whole path is respelled before its file name.
    let mut names: Vec<String> = listed_line_break_names(root).into_iter().collect();
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    names
        .iter()
        .fold(text, |text, name| respell_delimited(text, name))
}

/// `text` with `name` kept on one line wherever it is delimited like a name,
/// so that a match inside a word or a sentence is left alone.
fn respell_delimited(text: String, name: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut copied = 0;
    for (at, found) in text.match_indices(name) {
        let end = at + found.len();
        let opens = text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || "`'\"([=:/".contains(c));
        let closes = text[end..]
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || "`'\")],;:".contains(c));
        if opens && closes {
            kept.push_str(&text[copied..at]);
            kept.push_str(&prose_path_text(name));
            copied = end;
        }
    }
    kept.push_str(&text[copied..]);
    kept
}

fn listed_line_break_names(root: &Path) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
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

/// Adds `name` when it holds a line break and reads as a file: its last line
/// ends in an extension, and text precedes its first break. A spelling with
/// only whitespace before that break also matches the break between two of
/// ripr's own rows (a newline and `- x.rs`, say), so it is replaced only with
/// the directory in front of it; at the top level, the fragment that prints
/// it spells it.
fn add_distinct(names: &mut BTreeSet<String>, name: &str) {
    let mut lines = name.split(['\n', '\r']);
    let first = lines.next().unwrap_or_default();
    let Some(last) = lines.next_back() else {
        return;
    };
    let extension = last.rsplit_once('.').map(|(_, extension)| extension);
    let file_shaped = extension.is_some_and(|extension| {
        (1..=8).contains(&extension.len()) && extension.bytes().all(|b| b.is_ascii_alphanumeric())
    });
    if file_shaped && !first.trim().is_empty() {
        names.insert(name.to_string());
    }
}

#[cfg(test)]
mod tests;
