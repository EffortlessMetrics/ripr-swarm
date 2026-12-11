//! Line endings of source text as the analyzers read it (#14230).
//!
//! A Windows checkout with `core.autocrlf` holds CRLF on disk while
//! `git diff` hands ripr LF lines. Every language reads a source file's
//! `\r\n` as `\n`, as rustc, Node and CPython do, so text compared with a
//! diff line, an offset computed from one read and applied to another, and
//! text copied into output mean the same thing on every checkout. A lone
//! `\r` is left as it is, so line numbers match the diff's `\n` count.
//!
//! The reading is for analysis only. Byte digests of on-disk files keep
//! hashing the bytes, and a writer that splices into the file maps an
//! offset in this reading back with [`raw_offset`].

use std::borrow::Cow;
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
use std::path::Path;

/// `text` with each `\r\n` read as `\n`; borrowed when there is none.
pub(crate) fn lf_cow(text: Cow<'_, str>) -> Cow<'_, str> {
    if text.contains("\r\n") {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        text
    }
}

/// Owned form of [`lf_cow`].
#[cfg(any(feature = "lang-python", feature = "lang-typescript", test))]
pub(crate) fn lf_string(text: String) -> String {
    if text.contains("\r\n") {
        text.replace("\r\n", "\n")
    } else {
        text
    }
}

/// [`std::fs::read_to_string`] in the analyzers' reading: the same errors
/// (including not-UTF-8), with `\r\n` read as `\n`.
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
pub(crate) fn read_lf(path: &Path) -> std::io::Result<String> {
    std::fs::read_to_string(path).map(lf_string)
}

/// [`crate::analysis::committed_source::read_source_bytes`] decoded as UTF-8
/// in the analyzers' reading; `None` when it is unreadable, absent at `HEAD`
/// or not UTF-8.
#[cfg(feature = "lang-typescript")]
pub(crate) fn read_committed_lf(root: &Path, relative: &Path) -> Option<String> {
    let bytes = crate::analysis::committed_source::read_source_bytes(root, relative).ok()??;
    String::from_utf8(bytes).ok().map(lf_string)
}

/// Byte offset in `raw` (the on-disk text) of `offset` in its reading, where
/// the reading dropped the first `skipped` bytes of `raw` (a byte-order mark)
/// and read each later `\r\n` as `\n`. An offset past the end maps past the
/// end by the same distance, so a caller's bounds check still refuses it.
pub(crate) fn raw_offset(raw: &[u8], skipped: usize, offset: usize) -> usize {
    let mut read = 0usize;
    let mut index = skipped.min(raw.len());
    while read < offset
        && let Some(&byte) = raw.get(index)
    {
        if byte == b'\r' && raw.get(index + 1) == Some(&b'\n') {
            index += 1;
        }
        index += 1;
        read += 1;
    }
    index + (offset - read)
}

#[cfg(test)]
mod tests;
