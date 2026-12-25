//! Header normalization for a frame whose boundary is intact (#20778).
//!
//! tower-lsp-server 0.23's codec matches header names case-sensitively,
//! accepts a `Content-Type` charset only when it is spelled exactly `utf-8`
//! or `utf8` (and refuses a `Content-Type` with no charset), and has room
//! for two header lines. Each of those refusals ended the whole session on
//! a frame the LSP base protocol allows: header names are case-insensitive,
//! `utf-8` is the default charset, and a server should ignore headers it
//! does not know. The transport already reads `Content-Length` this way
//! (`transport_bounds::declared_content_length`), so a frame it has
//! delimited is handed to the codec with that one header only.
//!
//! The rewrite is narrow. A conformant header block (`Content-Length` only,
//! the codec's own spelling) stays byte for byte. A block with a line that
//! is not `name: value`, a non-UTF-8 line, or a `Content-Type` naming a
//! charset other than UTF-8 keeps its original bytes, so the codec refuses
//! it exactly as before.

/// The header block the codec reads for a frame of `length` body bytes, or
/// `None` when `block` (the header lines, without the blank-line
/// terminator) must reach the codec unchanged.
pub(super) fn normalized_header(block: &[u8], length: usize) -> Option<Vec<u8>> {
    let canonical = format!("Content-Length: {length}");
    if block == canonical.as_bytes() {
        return None;
    }
    for line in block.split(|byte| *byte == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let line = std::str::from_utf8(line).ok()?;
        let (name, value) = line.split_once(':')?;
        let name = name.trim();
        if name.is_empty() || name.contains(char::is_whitespace) {
            return None;
        }
        if name.eq_ignore_ascii_case("content-type") && !utf8_charset(value) {
            return None;
        }
    }
    Some(format!("{canonical}\r\n\r\n").into_bytes())
}

/// Whether a `Content-Type` value's charset is UTF-8: absent (the protocol
/// default) or `utf-8`/`utf8` in any case, optionally quoted.
fn utf8_charset(value: &str) -> bool {
    let mut charset = None;
    for parameter in value.split(';').skip(1) {
        let Some((key, raw)) = parameter.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("charset") {
            charset = Some(raw.trim().trim_matches('"').to_string());
        }
    }
    charset.is_none_or(|charset| {
        charset.eq_ignore_ascii_case("utf-8") || charset.eq_ignore_ascii_case("utf8")
    })
}

#[cfg(test)]
mod tests;
