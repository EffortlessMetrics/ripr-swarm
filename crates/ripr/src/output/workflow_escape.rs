//! GitHub workflow-command escaping authority (#4065).
//!
//! GitHub's command parser decodes two different escape sets: message
//! *data* (after `::`) decodes percent, CR, and LF only, while *property*
//! values (`file=`, `title=`) additionally decode comma and colon. Encoding
//! comma/colon in data leaves visible `%2C`/`%3A` scars; leaving them raw
//! in properties splits values into metadata. Every workflow-command
//! emitter (raw-check renderer, binary annotations adapter, and any future
//! consumer) must route through these three functions — never a local
//! `escape_cmd` fork — so the wire contract has exactly one owner.
//!
//! Percent handling differs by input kind, and the distinction is load
//! bearing: [`escape_property`] takes raw text and encodes `%` itself,
//! while [`escape_property_pre_encoded`] takes stable path text (which
//! already encodes every literal `%` as `%25` and every non-UTF-8 byte as
//! `%XX`, keeping distinct names distinct) and must NOT encode `%` again —
//! double-encoding yields `%2525`. Unicode passes through raw in all three:
//! the escape map has no UTF-8 branch.

use crate::agent::loop_commands::needs_terminal_escape;
use crate::terminal_text::terminal_safe_inline;

/// True when a repository path holds a control or bidi character that no
/// workflow-command property can carry faithfully. GitHub decodes only
/// `%25 %0D %0A %3A %2C` in property values, so `%1B` (or any other escape)
/// stays literal text and the annotation would name a file that does not
/// exist. Such paths omit `file=`/`line=` and name the escaped location in
/// the message instead (#6309). `\r` and `\n` stay placeable: they encode as
/// `%0D`/`%0A`.
pub(crate) fn path_is_unplaceable(path: &str) -> bool {
    path.chars().any(|c| c != '\r' && needs_terminal_escape(c))
}

/// Message prefix naming the location of an annotation that could not be
/// placed on its file. `line` is the display text of the line number; an empty
/// or `0` line names the file alone. The path is shown as given: stable path
/// text from the check renderer keeps its `%XX` notation, which is what keeps
/// distinct names distinct; raw `comments.json` paths show as written.
pub(crate) fn unplaced_location_prefix(path: &str, line: &str) -> String {
    let location = if line.is_empty() || line == "0" {
        path.to_string()
    } else {
        format!("{path}:{line}")
    };
    format!(
        "Location (file name has control characters, so not placed): {}. ",
        terminal_safe_inline(location)
    )
}

/// True when stable path text carries a `%XX` marker for a non-UTF-8 byte
/// (any uppercase `%XX` other than the literal-percent `%25` and the literal
/// Unix backslash `%5C`, #15908, which a property carries raw). A property
/// cannot carry it: GitHub's runner decodes only `%25 %0D %0A %3A %2C`, so
/// `file=a_%FF.rs` would name a different file than the one on disk (#13961).
pub(crate) fn stable_path_has_non_utf8_marker(stable: &str) -> bool {
    let bytes = stable.as_bytes();
    bytes.windows(3).any(|w| {
        w[0] == b'%'
            && (w[1].is_ascii_digit() || (b'A'..=b'F').contains(&w[1]))
            && (w[2].is_ascii_digit() || (b'A'..=b'F').contains(&w[2]))
            && &w[1..] != b"25"
            && &w[1..] != b"5C"
    })
}

/// Message prefix for an annotation whose path holds non-UTF-8 bytes. The
/// path keeps its `%XX` notation, which keeps distinct names distinct.
pub(crate) fn unplaced_non_utf8_location_prefix(path: &str, line: &str) -> String {
    let location = if line.is_empty() || line == "0" {
        path.to_string()
    } else {
        format!("{path}:{line}")
    };
    format!(
        "Location (file name is not valid UTF-8, so not placed): {}. ",
        terminal_safe_inline(location)
    )
}

/// Escape workflow-command *data* (the message after `::`).
///
/// Control and bidi characters other than the ones GitHub decodes print as
/// `\u{XX}` (see `terminal_text::terminal_safe_inline`), so a hostile path or
/// message cannot drive the terminal or a log viewer.
///
/// Single pass: each input char is visited once, so the `%` introduced by
/// an insertion is never rescanned — literal `%0A` sequences survive one
/// decode as `%250A` instead of becoming a newline. Never blanket-decode
/// the input to "repair" this.
pub(crate) fn escape_data(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '%' => escaped.push_str("%25"),
            '\r' => escaped.push_str("%0D"),
            '\n' => escaped.push_str("%0A"),
            _ => escaped.push(c),
        }
    }
    terminal_safe_inline(escaped)
}

/// Escape a workflow-command *property* value from raw text.
///
/// Use for values that did not pass through stable path encoding
/// (annotation titles, comments.json placement paths).
pub(crate) fn escape_property(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '%' => escaped.push_str("%25"),
            '\r' => escaped.push_str("%0D"),
            '\n' => escaped.push_str("%0A"),
            ',' => escaped.push_str("%2C"),
            ':' => escaped.push_str("%3A"),
            _ => escaped.push(c),
        }
    }
    terminal_safe_inline(escaped)
}

/// Escape a workflow-command *property* value from stable path text.
///
/// Use only for values produced by stable path normalization, where `%`
/// is already encoded. Encoding `%` again double-encodes (`%2525`). A `%5C`
/// marker is a literal Unix backslash (#15908); the runner does not decode it,
/// so it is written back as the `\` that names the file on disk. Every `%` in
/// stable text starts a marker, so `%255C` (a literal `%5C`) is never read as
/// one.
pub(crate) fn escape_property_pre_encoded(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(c) = rest.chars().next() {
        if let Some(tail) = rest.strip_prefix("%5C") {
            escaped.push('\\');
            rest = tail;
            continue;
        }
        rest = &rest[c.len_utf8()..];
        match c {
            '\r' => escaped.push_str("%0D"),
            '\n' => escaped.push_str("%0A"),
            ',' => escaped.push_str("%2C"),
            ':' => escaped.push_str("%3A"),
            _ => escaped.push(c),
        }
    }
    terminal_safe_inline(escaped)
}

#[cfg(test)]
mod tests;
