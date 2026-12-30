//! How path text is spelled for a person to read or paste. A leaf module, so
//! analysis can name a directory without importing the output layer;
//! `output::path` re-exports it.

use std::path::Path;

/// Render a path for human CLI display (`ripr init`, `ripr doctor`) with one
/// separator convention on the running host (#4378). See
/// [`human_path_text`].
pub(crate) fn human_path(path: &Path) -> String {
    human_path_text(&path.to_string_lossy(), cfg!(windows))
}

/// Human display rule for path text, pure over the host so both answers are
/// testable anywhere (#4378).
///
/// On Windows `\` is a separator: every `\` renders as `/` and a verbatim
/// prefix renders as its plain spelling, so a forward-slash argv prefix and a
/// joined suffix never mix separators in one path. Both reducible verbatim
/// forms fold here at the shared owner (#8754): `\\?\` before `<drive>:` and
/// `\\?\UNC\server\share`, whose plain spellings (`C:...` and
/// `\\server\share`) every shell accepts. Other verbatim forms
/// (`\\?\Volume{..}`, unknown device prefixes) have no plain spelling, so
/// they render exactly as given — one disclosed exception owned here, not a
/// per-call-site policy. On Unix `\` is an ordinary filename character, so
/// the text is returned unchanged; rewriting it would name a different file.
pub(crate) fn human_path_text(text: &str, windows: bool) -> String {
    if !windows {
        return text.to_string();
    }
    let unified = text.replace('\\', "/");
    match strip_windows_verbatim_prefix(&unified) {
        Some(plain) => plain,
        // A verbatim form with no plain spelling renders exactly as given.
        None if unified.starts_with("//?/") => text.to_string(),
        None => unified,
    }
}

/// Reduce a verbatim prefix to its plain form: `//?/X:` becomes `X:`,
/// `//?/UNC/server/share` becomes `//server/share`. Any other `//?/` form
/// (and non-verbatim text) is returned unchanged.
pub(crate) fn strip_windows_verbatim_prefix(unified: &str) -> Option<String> {
    let rest = unified.strip_prefix("//?/")?;
    let bytes = rest.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(rest.to_string());
    }
    // Byte-level compare: `rest[..4]` could split a UTF-8 sequence. A
    // successful match means the first four bytes are ASCII, so `rest[4..]`
    // is a char boundary.
    if bytes.len() > 4 && bytes[..4].eq_ignore_ascii_case(b"UNC/") {
        return Some(format!("//{}", &rest[4..]));
    }
    None
}
