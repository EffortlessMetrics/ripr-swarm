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
        if (lead.ends_with("++") || lead.ends_with("--")) && paren_groups_identifier_only(before) {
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
        } else if wrapped
            && matches!(trimmed.as_bytes().first(), Some(b']' | b'}'))
            && destructuring_lhs_allows_bracket_peel(before, trimmed.as_bytes()[0])
        {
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
    if is_postfix_update_on_wrapped_name(rest) {
        return postfix_update_targets_name(before);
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

/// The `(` immediately before the identifier wraps only that name, not `if (` /
/// `fn(` condition or call parentheses.
fn postfix_update_targets_name(head: &str) -> bool {
    let head = head.trim_end();
    if head.ends_with('>') {
        return true;
    }
    paren_groups_identifier_only(head)
}

/// `++`/`--` updates the wrapped name, not a prefix update on the next token.
fn is_postfix_update_on_wrapped_name(rest: &str) -> bool {
    let rest = rest.trim_start();
    let Some(after) = rest.strip_prefix("++").or_else(|| rest.strip_prefix("--")) else {
        return false;
    };
    let after = after.trim_start();
    after.is_empty()
        || after.starts_with([';', ',', ')', ']', '}', '.'])
        || !after
            .chars()
            .next()
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
}

/// Closing `]` / `}` after wrapper peeling applies only to destructuring
/// assignment targets (`[(d)] = …`), not index or call operands (`arr[f(d)] = …`).
fn destructuring_lhs_allows_bracket_peel(before: &str, close: u8) -> bool {
    let grouped = before.trim_end();
    let element = grouped.trim_end_matches(|ch: char| ch == '(' || ch.is_whitespace());
    if element.len() == grouped.len() {
        return false;
    }
    // A later element: `[a, (d)] = xs`.
    if close == b']' && element.ends_with(',') {
        return true;
    }
    let open = match close {
        b']' => '[',
        b'}' => '{',
        _ => return false,
    };
    // `arr[(d)]`, `at()[(d)]` and `rows[0][(d)]` index a value; a pattern starts
    // where no value ends.
    element.strip_suffix(open).is_some_and(|lead| {
        let lead = lead.trim_end();
        lead.is_empty() || lead.ends_with(['(', ',', ';', '{', '}', '[', '=', ':'])
    })
}

fn paren_groups_identifier_only(head: &str) -> bool {
    let head = head.trim_end();
    if !head.ends_with('(') {
        return false;
    }
    let before = head[..head.len().saturating_sub(1)].trim_end();
    if before.is_empty() {
        return true;
    }
    if before
        .chars()
        .last()
        .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::wrapped_identifier_write;

    #[test]
    fn destructuring_array_with_parenthesized_target_is_a_write() {
        assert!(wrapped_identifier_write("[(", ")] = [9];"));
        assert!(wrapped_identifier_write("[(", " as number)] = [9];"));
        // Inside a function body, not only at the start of the text.
        assert!(wrapped_identifier_write("f(d) {\n  ([(", ")] = [9]);"));
        assert!(wrapped_identifier_write("f(d) {\n  [a, (", ")] = [1, 9];"));
    }

    #[test]
    fn parenthesized_identifier_in_array_literal_is_not_a_write() {
        assert!(!wrapped_identifier_write("[(", ")];"));
    }

    #[test]
    fn condition_parens_do_not_bind_following_updates() {
        assert!(!wrapped_identifier_write("if (", ") ++count;"));
        assert!(!wrapped_identifier_write("while (", ") --n;"));
        assert!(!wrapped_identifier_write("(", ") ++count;"));
        assert!(wrapped_identifier_write("(", ")++;"));
        assert!(wrapped_identifier_write("(<any>", ")++;"));
    }

    #[test]
    fn indexed_assignment_does_not_write_the_index_operand() {
        assert!(!wrapped_identifier_write("arr[", "] = 9;"));
        assert!(!wrapped_identifier_write("obj[", "] = 9;"));
        assert!(!wrapped_identifier_write("map[", "] = x;"));
        assert!(!wrapped_identifier_write("arr[compute(", "d)] = 1;"));
        assert!(!wrapped_identifier_write("obj[(", ")] = 1;"));
        assert!(!wrapped_identifier_write("rows[0][(", ")] = 1;"));
        assert!(!wrapped_identifier_write("at()[(", ")] = 1;"));
    }
}
