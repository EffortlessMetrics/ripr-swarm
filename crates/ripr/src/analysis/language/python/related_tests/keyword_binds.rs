//! Whether a keyword statement binds a name in a text: `def name`,
//! `class name`, `for name`, `as name`, `import name`, `nonlocal name`,
//! `global name`, `del name` or `type name`.
//!
//! A keyword such as `as` or `for` is spelled far more often than any one
//! name, so the scan starts from the spellings of the name and looks back for
//! a keyword, instead of searching the text once per keyword and looking
//! forward for the name (#20592: nine searches of each test body
//! were 8% of a warm check on a large Python repository).

use super::super::python_callee_start_has_boundary;
use super::{next_char_is_identifier, python_text_hides_code, skip_blank_forward};

const BINDING_KEYWORDS: [&str; 9] = [
    "def", "class", "for", "as", "import", "nonlocal", "global", "del", "type",
];

/// Whether `body` holds `<keyword><blanks><name>` for a binding keyword,
/// with the keyword and the name each ending at an identifier boundary and
/// the keyword outside strings and comments. Blanks are what
/// [`skip_blank_forward`] skips within a line: spaces, tabs and
/// backslash-newline continuations, at least one of them. An `as` or
/// `import` on an import line counts only when `import_as_binds`.
pub(super) fn keyword_binds_name(body: &str, name: &str, import_as_binds: bool) -> bool {
    let bytes = body.as_bytes();
    let mut from = 0;
    while let Some(found) = body.get(from..).and_then(|rest| rest.find(name)) {
        let name_at = from + found;
        if !next_char_is_identifier(body, name_at + name.len())
            && keyword_ends_before(body, bytes, name, name_at, import_as_binds)
        {
            return true;
        }
        // Step one character, not one name: spellings of a name may overlap.
        let Some(step) = body[name_at..].chars().next().map(char::len_utf8) else {
            return false;
        };
        from = name_at + step;
    }
    false
}

/// Whether a binding keyword ends at some offset before `name_at` from which
/// the blanks run exactly to `name_at`. Every byte a blank run can hold is
/// one of space, tab, backslash, `\r` and `\n`, so the candidates are the
/// offsets reached by walking back over those bytes; the forward skip then
/// decides each candidate as the per-keyword search did.
fn keyword_ends_before(
    body: &str,
    bytes: &[u8],
    name: &str,
    name_at: usize,
    import_as_binds: bool,
) -> bool {
    let mut end = name_at;
    while end > 0
        && bytes
            .get(end - 1)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\\' | b'\r' | b'\n'))
    {
        end -= 1;
        let head = &body[..end];
        for keyword in BINDING_KEYWORDS {
            if !head.ends_with(keyword) {
                continue;
            }
            let idx = end - keyword.len();
            let rest = skip_blank_forward(&body[end..], false);
            if body.len() - rest.len() != name_at
                || !rest.starts_with(name)
                || !python_callee_start_has_boundary(body, idx)
                || python_text_hides_code(body, idx)
            {
                continue;
            }
            if import_as_binds || !matches!(keyword, "as" | "import") {
                return true;
            }
            let line_start = body[..idx].rfind('\n').map_or(0, |offset| offset + 1);
            let line = body[line_start..].trim_start();
            if !(line.starts_with("import ") || line.starts_with("from ")) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests;
