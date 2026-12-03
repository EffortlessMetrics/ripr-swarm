//! Delimiter balancing shared by the oracle line scanner and the reveal
//! classifier (#7860). Both used to carry their own walker, and the scan
//! copy skipped braces, so the two could split on the same text.
//!
//! The walk counts depth across `(`, `[` and `{` without matching kinds,
//! and reads bytes as given: callers mask strings and comments first when
//! a delimiter inside a literal must not count.

/// The byte index of the delimiter closing the first group opened at or
/// after `open` (callers pass the opener's own index), or `None` when it
/// never closes or a closer appears before any opener.
pub(crate) fn group_end(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether every closer in `text` has an earlier opener and every opener
/// closes.
pub(crate) fn delimiters_balance(text: &str) -> bool {
    let mut depth = 0_usize;
    for byte in text.bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

#[cfg(test)]
mod tests;
