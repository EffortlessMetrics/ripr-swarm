//! Hunk section headings are presentation, not input (#14230).
//!
//! After the second `@@` of a hunk header git prints the nearest preceding
//! line it takes for a function name. Which line that is depends on the
//! path's diff driver: a `diff=rust` attribute from a personal attributes
//! file, a `diff.<driver>.xfuncname` in user config, and the built-in
//! patterns of the installed git all move it. Git has no flag that turns the
//! heading off, and a driver name cannot be pinned from the command line, so
//! the loader removes the text. Nothing in ripr reads it: the parser takes
//! the two ranges and stops at the closing `@@`.

#[cfg(test)]
mod tests;

/// Remove the heading after each hunk header's closing `@@`, in place.
///
/// Only a line that begins `@@ -<range> +<range> @@` is a hunk header. A
/// hunk body line begins with a space, `+`, `-` or `\`, a file header with a
/// keyword, and a `--binary` payload line with a length letter, so none of
/// them can begin with `@`. The line ending is kept as git wrote it.
pub(super) fn strip_hunk_section_headings(patch: &mut Vec<u8>) {
    let mut read = 0;
    let mut write = 0;
    while read < patch.len() {
        let line_end = patch[read..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(patch.len(), |offset| read + offset);
        let next = (line_end + 1).min(patch.len());
        let line = &patch[read..line_end];
        let cut = hunk_header_len(line);
        // Git trims a heading and ends the header with a bare newline, but a
        // patch that passed through a CRLF conversion keeps its `\r`.
        let carriage_return = cut.is_some() && line.ends_with(b"\r");
        let keep = cut.unwrap_or(line.len());
        patch.copy_within(read..read + keep, write);
        write += keep;
        if carriage_return {
            patch[write] = b'\r';
            write += 1;
        }
        if line_end < patch.len() {
            patch[write] = b'\n';
            write += 1;
        }
        read = next;
    }
    patch.truncate(write);
}

/// The length of `@@ -<range> +<range> @@` when `line` starts with it and
/// carries a heading after it.
fn hunk_header_len(line: &[u8]) -> Option<usize> {
    let rest = line.strip_prefix(b"@@ -")?;
    let rest = &rest[range_len(rest)?..];
    let rest = rest.strip_prefix(b" +")?;
    let rest = &rest[range_len(rest)?..];
    let rest = rest.strip_prefix(b" @@")?;
    // A carriage return alone is the line ending of a CRLF patch, not a
    // heading.
    match rest {
        [] | [b'\r'] => None,
        [b' ', ..] => Some(line.len() - rest.len()),
        _ => None,
    }
}

/// The length of a leading `<start>` or `<start>,<count>`.
fn range_len(bytes: &[u8]) -> Option<usize> {
    let digits = |bytes: &[u8]| {
        bytes
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let start = digits(bytes);
    if start == 0 {
        return None;
    }
    match bytes.get(start) {
        Some(b',') => {
            let count = digits(&bytes[start + 1..]);
            (count > 0).then_some(start + 1 + count)
        }
        _ => Some(start),
    }
}
