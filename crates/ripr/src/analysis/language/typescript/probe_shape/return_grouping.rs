//! Grouping for the expression a TypeScript return-value discriminator names
//! after `return value == ` (#18993).
//!
//! The discriminator reads as a TypeScript comparison, so a returned
//! expression whose top-level operator binds looser than (or as loosely as)
//! `==` would read as a different expression: `return value == minimum <=
//! value && value <= maximum` groups as `(return value == minimum <= value)
//! && ...`. Such an expression is wrapped in one pair of parentheses.
//! Arithmetic, calls, member reads and literals bind tighter and stay bare.

use std::borrow::Cow;

/// `expression`, wrapped in parentheses when a top-level operator would
/// regroup it against the leading `return value ==`.
pub(crate) fn grouped_return_expression(expression: &str) -> Cow<'_, str> {
    // The first line of a multi-line return (`typeof input !== "f" &&`,
    // `(x) => {`, `[`) is a fragment, not an expression; parentheses around
    // it would read as a complete group, so it keeps its text.
    let fragment = expression.trim_end().ends_with([
        '&', '|', '?', ',', ':', '=', '<', '>', '+', '-', '*', '/', '%', '^', '(', '{', '[',
    ]);
    if !fragment && has_top_level_loose_operator(expression) {
        Cow::Owned(format!("({expression})"))
    } else {
        Cow::Borrowed(expression)
    }
}

/// The expression without the one pair of parentheses that wraps all of it,
/// as [`grouped_return_expression`] adds; any other text is returned as is.
pub(crate) fn ungrouped_return_expression(text: &str) -> &str {
    let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return text;
    };
    // `(a) + (b)` starts and ends with a parenthesis, but the first group
    // closes before the end; only a group that spans the whole text unwraps.
    let mut open = 0usize;
    let mut closes_early = false;
    scan_top_level(inner, |ch, _, _| match ch {
        '(' => open += 1,
        ')' if open == 0 => closes_early = true,
        ')' => open -= 1,
        _ => {}
    });
    if closes_early || open != 0 {
        text
    } else {
        inner
    }
}

/// Whether `expression` has, outside brackets and string or template
/// literals, an operator that binds no tighter than `==`: comparison,
/// equality, bitwise, logical, nullish, conditional, assignment, arrow,
/// comma, `in` or `instanceof`. A `<` of a type argument also counts, which
/// only adds parentheses that were not needed.
fn has_top_level_loose_operator(expression: &str) -> bool {
    let bytes = expression.as_bytes();
    let mut found = false;
    scan_top_level(expression, |ch, at, level| {
        if level != 0 || found {
            return;
        }
        found = match ch {
            '=' | '<' | '>' | '&' | '|' | '^' | ',' => true,
            // `?.` is optional chaining; `??` and `? :` are not.
            '?' => bytes.get(at + 1) != Some(&b'.'),
            _ => false,
        };
    });
    found || has_top_level_keyword(expression)
}

fn has_top_level_keyword(expression: &str) -> bool {
    let mut found = false;
    let bytes = expression.as_bytes();
    scan_top_level(expression, |_, at, level| {
        if level != 0 || found {
            return;
        }
        let preceded_by_space = at > 0 && bytes[at - 1] == b' ';
        if !preceded_by_space {
            return;
        }
        let rest = &expression[at..];
        found = ["in ", "instanceof "]
            .iter()
            .any(|keyword| rest.starts_with(keyword));
    });
    found
}

/// Call `visit(ch, byte_offset, depth)` for every character outside string
/// and template literals, with the bracket depth before an opening bracket
/// and after a closing one, so a bracket and its partner report one depth.
fn scan_top_level(text: &str, mut visit: impl FnMut(char, usize, usize)) {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (at, ch) in text.char_indices() {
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
            '\'' | '"' | '`' => quote = Some(ch),
            '(' | '[' | '{' => {
                visit(ch, at, depth);
                depth += 1;
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                visit(ch, at, depth);
            }
            _ => visit(ch, at, depth),
        }
    }
}

#[cfg(test)]
mod tests;
