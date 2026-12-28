//! Whether an identifier is written through parentheses, a cast, `!`, or
//! similar wrappers between the name and the assignment or update.

/// `true` when the identifier ending just before `before` / at the start of
/// `rest` is written through grouping or a TypeScript wrapper: `(name) = x`,
/// `(name)++`, `++(name)`, `name! = x`, `(name as T) = x`, `(name satisfies T)
/// = x`, `[(name)] = xs`, and `for ((name) of xs)`. Fail-closed: the identifier
/// counts as written
/// when closing parentheses, a non-null `!` or an `as`/`satisfies` clause (its
/// own parentheses balanced) stand between it and an assignment operator,
/// update or loop keyword.
pub(super) fn wrapped_identifier_write(before: &str, rest: &str) -> bool {
    if before.ends_with('(') {
        let lead = before.trim_end_matches(|ch: char| ch == '(' || ch.is_whitespace());
        if lead.ends_with("++") || lead.ends_with("--") {
            return true;
        }
    }
    let mut rest = rest;
    let mut wrapped = false;
    loop {
        let trimmed = rest.trim_start();
        if let Some(after) = trimmed.strip_prefix(')') {
            rest = after;
        } else if trimmed.starts_with('!') && !trimmed.starts_with("!=") {
            rest = &trimmed[1..];
        } else if ["as", "satisfies"].iter().any(|keyword| {
            trimmed
                .strip_prefix(keyword)
                .is_some_and(|tail| tail.starts_with(|ch: char| ch.is_whitespace() || ch == '('))
        }) {
            let mut depth = 0usize;
            let mut close = None;
            for (offset, ch) in trimmed.char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' if depth == 0 => {
                        close = Some(offset);
                        break;
                    }
                    ')' => depth -= 1,
                    _ => {}
                }
            }
            match close {
                Some(close) => rest = &trimmed[close..],
                None => return false,
            }
        } else if matches!(trimmed.as_bytes().first(), Some(b']' | b'}')) {
            rest = &trimmed[1..];
        } else {
            break;
        }
        wrapped = true;
    }
    if !wrapped {
        return false;
    }
    let rest = rest.trim_start();
    if rest.starts_with("++") || rest.starts_with("--") {
        return true;
    }
    let operator_end = rest
        .find(|ch: char| {
            !matches!(
                ch,
                '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^' | '?' | '<' | '>'
            )
        })
        .unwrap_or(rest.len());
    let after_operator = &rest[operator_end..];
    if after_operator.starts_with('=')
        && !after_operator[1..].starts_with(['=', '>'])
        && !matches!(&rest[..operator_end], "<" | ">" | "!")
    {
        return true;
    }
    ["of", "in"].iter().any(|keyword| {
        rest.strip_prefix(keyword).is_some_and(|tail| {
            !tail.starts_with(|ch: char| {
                crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::wrapped_identifier_write;

    #[test]
    fn destructuring_array_with_parenthesized_target_is_a_write() {
        assert!(wrapped_identifier_write("[(", ")] = [9];"));
        assert!(wrapped_identifier_write("[(", " as number)] = [9];"));
    }

    #[test]
    fn parenthesized_identifier_in_array_literal_is_not_a_write() {
        assert!(!wrapped_identifier_write("[(", ")];"));
    }
}
