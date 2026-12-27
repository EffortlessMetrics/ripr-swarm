//! #16396: an exact-path entry must be spelled as the on-disk directory
//! entries are spelled. On a case-insensitive filesystem (default macOS and
//! Windows) `tests/Support.rs` resolves to `tests/support.rs`, but analysis
//! matches configured paths against Git spellings case-sensitively, so the
//! entry would match nothing on Linux CI.

use std::fs;
use std::path::Path;

/// The real spelling of `declared` when it differs from the entries `listing`
/// reports, as a `/`-joined relative path. `listing` returns the entry names
/// of the directory reached by the given already-resolved component prefix,
/// or `None` when it cannot be listed. `None` is returned when every
/// component is spelled exactly, or when a component has no entry (or only an
/// ambiguous case-folded one), so a wrong spelling is never guessed.
pub(super) fn real_spelling(
    declared: &[String],
    listing: &mut dyn FnMut(&[String]) -> Option<Vec<String>>,
) -> Option<String> {
    let mut real: Vec<String> = Vec::new();
    for component in declared {
        let entries = listing(&real)?;
        if entries.iter().any(|entry| entry == component) {
            real.push(component.clone());
            continue;
        }
        let folded = component.to_lowercase();
        let mut matches = entries
            .iter()
            .filter(|entry| entry.to_lowercase() == folded);
        let only = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        real.push(only.clone());
    }
    (real.as_slice() != declared).then(|| real.join("/"))
}

/// The real spelling of the declared relative `path` under `root` when it
/// differs from the directory entries on disk; `None` when spelled exactly or
/// not inspectable. Only normal components are compared.
pub(super) fn disk_spelling(root: &Path, path: &str) -> Option<String> {
    // `\` separates components only on Windows; on Unix it is a name character.
    #[cfg(windows)]
    let separators: &[char] = &['/', '\\'];
    #[cfg(not(windows))]
    let separators: &[char] = &['/'];
    let declared: Vec<String> = path
        .split(separators)
        .filter(|part| !part.is_empty() && *part != ".")
        .map(str::to_string)
        .collect();
    let mut listing = |prefix: &[String]| -> Option<Vec<String>> {
        let mut dir = root.to_path_buf();
        dir.extend(prefix);
        // Skip entries that error or are not UTF-8; only an unreadable
        // directory fails the listing.
        Some(
            fs::read_dir(dir)
                .ok()?
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .collect(),
        )
    };
    real_spelling(&declared, &mut listing)
}

#[cfg(test)]
#[path = "spelling_tests.rs"]
mod spelling_tests;
