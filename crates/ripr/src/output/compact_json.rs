//! Whitespace-only presentation of the existing check JSON document (#13103).
//!
//! This is not another report producer or a JSON validator. The callers supply
//! their already-rendered document after bounding findings, stamping source
//! subjects and (where available) attaching the canonical next action.

use super::format::OutputFormat;

pub(crate) fn finish(rendered: String, format: &OutputFormat) -> String {
    if matches!(format, OutputFormat::JsonCompact) {
        compact(rendered)
    } else {
        rendered
    }
}

/// Remove only JSON's four insignificant whitespace characters outside strings.
/// Work in the existing allocation and retain every other character verbatim:
/// parsing into a Value and serializing it again could reorder object members,
/// normalize numbers or rewrite string escapes. Keep one final line terminator.
fn compact(mut rendered: String) -> String {
    let mut in_string = false;
    let mut escaped = false;
    rendered.retain(|character| {
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            true
        } else if character == '"' {
            in_string = true;
            true
        } else {
            !matches!(character, ' ' | '\t' | '\n' | '\r')
        }
    });
    rendered.push('\n');
    rendered
}

#[cfg(test)]
mod tests;
