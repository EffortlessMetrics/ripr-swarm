//! Bounded reads for user-named CLI file and stdin inputs (#4480).
//!
//! The readers live in `ripr-contract` (ADR 0027), below the language
//! adapters that share them; this module keeps their crate-private path and
//! the one reader whose diagnostic uses the facade's path display.

use std::path::Path;

pub(crate) use ripr_contract::bounded_input::*;

/// Bounded read of a required user-named input with the shared
/// missing-input diagnostic (#9851): the message names the attempted read
/// and the path (display form, forward slashes), says `not found` in plain
/// words for a missing file, and appends `recovery` — the command that
/// produces the artifact, in the sibling commands' vocabulary — when one
/// exists.
///
/// The input is a file a command wrote and a user names, so it is read
/// through [`read_regular_artifact_text`]: a FIFO at that path would block
/// the read until some other process opened the write end (#19227).
pub(crate) fn read_required_input(
    attempted: &str,
    path: &Path,
    recovery: Option<&str>,
) -> Result<String, String> {
    read_regular_artifact_text(path).map_err(|err| {
        let mut message = format!(
            "{attempted} {} failed: {}",
            crate::output::path::display_path(path),
            read_failure_detail(&err)
        );
        if let Some(recovery) = recovery {
            message.push_str(". ");
            message.push_str(recovery);
        }
        message
    })
}

/// Open a working-tree file whose caller reads only a prefix of it.
///
/// Like [`read_repository_artifact`] it refuses anything that is not a regular
/// file (following links) before opening it: opening a FIFO waits for a writer
/// that never comes. Only the Python readers need it so far.
#[cfg(any(feature = "lang-python", test))]
pub(crate) fn open_repository_file(path: impl AsRef<Path>) -> std::io::Result<std::fs::File> {
    let path = path.as_ref();
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "is not a regular file; ripr reads repository files only from regular files",
        ));
    }
    std::fs::File::open(path)
}

#[cfg(test)]
mod tests;
