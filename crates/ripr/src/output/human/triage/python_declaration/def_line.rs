//! When a `def` / `async def` finding line itself holds the changed behavior.

#[cfg(feature = "lang-python")]
use crate::analysis::language::def_line_has_parameter_default;

fn line_has_parameter_default(line: &str) -> bool {
    #[cfg(feature = "lang-python")]
    {
        def_line_has_parameter_default(line)
    }
    #[cfg(not(feature = "lang-python"))]
    {
        let _ = line;
        false
    }
}

/// The suite text after the header's closing `:`, if the header ends on this
/// line. `Some("")` when only a comment follows. `None` when the header
/// continues on a later line.
fn header_inline_suite(line: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (at, ch) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
            }
            ':' if depth == 0 => {
                let suite = line[at + 1..].trim();
                return Some(if suite.starts_with('#') { "" } else { suite });
            }
            '#' => return None,
            _ => {}
        }
    }
    None
}

/// A complete `def` / `async def` header with no default argument and no
/// one-line body — declaration-only for Start here (#22106).
pub(super) fn is_plain_python_def_header(line: &str) -> bool {
    let trimmed = line.trim_start();
    if !(trimmed.starts_with("def ") || trimmed.starts_with("async def ")) {
        return false;
    }
    if line_has_parameter_default(line) {
        return false;
    }
    header_inline_suite(line).is_none_or(|suite| suite.is_empty())
}
