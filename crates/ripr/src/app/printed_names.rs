//! The last step before human text about a repository is printed (#17514).
//!
//! A refusal, status page or repair handoff is composed from many fragments
//! that quote file names. Rather than each fragment spelling its own path,
//! the finished text respells every name in the work tree that holds a line
//! break, so a fragment added later is covered too.

use std::path::Path;
use std::time::Duration;

use crate::output::path::LineBreakNames;

/// Bound on the one file listing this takes.
const LISTING_DEADLINE: Duration = Duration::from_secs(20);

/// `text` with each work-tree name that holds a line break kept on one line.
/// Printed commands quote such a name as an escape and serialized JSON holds
/// no raw line break, so neither changes. A root whose files Git cannot list
/// leaves the text as composed.
pub(crate) fn keep_listed_names_on_one_line(root: &Path, text: String) -> String {
    if !text.contains(['\n', '\r']) {
        return text;
    }
    listed_line_break_names(root).keep_on_one_line(text)
}

fn listed_line_break_names(root: &Path) -> LineBreakNames {
    let mut names = LineBreakNames::default();
    let args = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let Ok(output) = crate::git::run_git_output_with_deadline(root, &args, Some(LISTING_DEADLINE))
    else {
        return names;
    };
    if !output.status.success() {
        return names;
    }
    for listed in String::from_utf8_lossy(&output.stdout).split('\0') {
        if !listed.contains(['\n', '\r']) {
            continue;
        }
        // The whole path, and each part of it that is printed on its own.
        names.add(listed);
        names.add(crate::analysis::stable_path_text(Path::new(listed)).as_ref());
        for part in listed.split('/') {
            names.add(part);
        }
    }
    names
}
