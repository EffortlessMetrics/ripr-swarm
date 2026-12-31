//! The last step before human text about a repository is printed (#17514).
//!
//! A refusal, status page or repair handoff is composed from many fragments
//! that quote file names. Rather than each fragment spelling its own path,
//! the finished text respells every name in the work tree that holds a line
//! break, so a fragment added later is covered too.
//!
//! A file name is chosen by whoever wrote the repository and can spell ripr's
//! own wording across two rows, so this is deliberately narrow: only a
//! spelling that ends in a file extension, and only where it stands as a name
//! ([`NameSites`]).

use std::path::Path;
use std::time::{Duration, Instant};

use crate::output::path::NameSites;

/// Bounds on the whole step: the one file listing it takes and the pass over
/// the listed names share the deadline.
const DEADLINE: Duration = Duration::from_secs(20);
const LISTING_MAX_BYTES: usize = 16 * 1024 * 1024;
/// Listed names between two looks at the clock.
const NAMES_PER_CLOCK_CHECK: usize = 256;

/// `text` with each work-tree name that holds a line break kept on one line.
///
/// Pass only human prose, chosen by the caller's output mode: a
/// pretty-printed JSON document has real newlines between its tokens, which a
/// file name can match. Printed commands quote such a name as an escape, so
/// they do not change.
///
/// The work is bounded. The text is left as composed when Git cannot list the
/// work tree: no repository, a failure, the deadline, or a listing over the
/// byte cap. When the deadline passes while the names are read, the names
/// read so far are respelled and the rest are left as composed.
pub(crate) fn keep_listed_names_on_one_line(root: &Path, text: String) -> String {
    if !text.contains(['\n', '\r']) {
        return text;
    }
    let started = Instant::now();
    let mut sites = NameSites::in_text(&text);
    if !sites.any() {
        return text;
    }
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
        DEADLINE,
        LISTING_MAX_BYTES,
    ) else {
        return text;
    };
    if !output.status.success() {
        return text;
    }
    note_listed_names(&mut sites, &output.stdout, || started.elapsed() >= DEADLINE);
    sites.kept_on_one_line()
}

/// Notes each NUL-separated name of a Git listing until `out_of_time` says so.
fn note_listed_names(sites: &mut NameSites<'_>, listing: &[u8], out_of_time: impl Fn() -> bool) {
    let listing = String::from_utf8_lossy(listing);
    for (count, listed) in listing.split('\0').enumerate() {
        if count % NAMES_PER_CLOCK_CHECK == 0 && out_of_time() {
            return;
        }
        sites.note_path(listed);
    }
}

#[cfg(test)]
mod tests;
