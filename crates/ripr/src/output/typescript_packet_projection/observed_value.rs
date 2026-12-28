//! The asserted value a TypeScript repair shape may be built from (#16502).
//!
//! A weakly exposed packet borrows the observed text of a related assertion
//! to make its shape concrete. When that text compares, transforms or
//! comments around the owner call (`discount(100) > 0`,
//! `discount(50) /* discount(100) */ + 40`), copying it hands an agent an
//! assertion that cannot discriminate the changed behavior. This module reads
//! the observed text once and returns either the text the shape may use or a
//! refusal:
//!
//! - comments are removed, so no comment is ever copied into a shape;
//! - text that is the owner call, or a value-preserving form of it
//!   (parentheses, `await`, a thunk, `!`, `as T`, `satisfies T`), or that
//!   does not call the owner (`result`), is kept as written;
//! - text where the owner call is one operand of an operator
//!   (`discount(100) > 0`, `!discount(100)`) gives that operand, so the shape
//!   asserts the owner result itself;
//! - any other text that calls the owner (a member read, a template, two
//!   owner calls, or a comment beside a `/` the scan cannot read) is refused.

use super::{call_callee_is_owner, parse_static_call_expression, wrapped_owner_call_argument};

/// What the shape may be built from.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum ObservedOwnerValue {
    /// Use this text, comment-free, on the existing shape path.
    Text(String),
    /// The observed value is not the owner call's own value; offer no
    /// concrete shape built from it.
    NotWholeOwnerCall,
}

pub(super) fn observed_owner_value(observed: &str, owner_name: Option<&str>) -> ObservedOwnerValue {
    let owner = owner_name.map(str::trim).filter(|owner| !owner.is_empty());
    let Some(clean) = without_comments(observed) else {
        return ObservedOwnerValue::NotWholeOwnerCall;
    };
    let Some(owner) = owner else {
        return ObservedOwnerValue::Text(clean);
    };
    if !mentions_owner_call(&clean, owner) {
        return ObservedOwnerValue::Text(clean);
    }
    let Some(core) = value_preserving_core(&clean) else {
        // A block thunk body is kept on the existing path.
        return ObservedOwnerValue::Text(clean);
    };
    if is_owner_call(core, owner) {
        return ObservedOwnerValue::Text(clean);
    }
    // Past this point only one owner call is read out of a larger value, so
    // a second owner call is never discarded: the value is refused.
    if owner_call_mentions(&clean, owner) != 1 {
        return ObservedOwnerValue::NotWholeOwnerCall;
    }
    // #16458: a non-owner call wrapping the owner call
    // (`Math.max(owner(100), 100)`) gives that owner call.
    if let Some(call) = wrapped_owner_call_argument(&clean, Some(owner)) {
        return ObservedOwnerValue::Text(call);
    }
    // An operand is read only from the value as written. Under `await` or a
    // thunk, the bare call would assert a promise or throw before the
    // matcher runs, so a layered value is refused.
    if core.len() != clean.trim().len() {
        return ObservedOwnerValue::NotWholeOwnerCall;
    }
    let Some(operands) = top_level_operands(core) else {
        return ObservedOwnerValue::NotWholeOwnerCall;
    };
    let mut calling = operands
        .into_iter()
        .filter(|operand| mentions_owner_call(operand, owner));
    let (Some(operand), None) = (calling.next(), calling.next()) else {
        return ObservedOwnerValue::NotWholeOwnerCall;
    };
    // The operand must be the bare call, so the boundary-reach verdict reads
    // its arguments. A wrapped operand (`(owner(50))`, `owner(50) as T`) is
    // refused rather than shown unchecked.
    let call = without_unary_prefix(operand);
    if !is_owner_call(call, owner) {
        return ObservedOwnerValue::NotWholeOwnerCall;
    }
    ObservedOwnerValue::Text(call.to_string())
}

/// How many owner calls `text` spells.
fn owner_call_mentions(text: &str, owner: &str) -> usize {
    text.match_indices(owner)
        .filter(|(start, _)| is_owner_call_at(text, *start, owner))
        .count()
}

fn is_owner_call(text: &str, owner: &str) -> bool {
    parse_static_call_expression(text)
        .is_some_and(|call| call_callee_is_owner(&call.callee, Some(owner)))
}

/// `observed` with every `//` and `/* */` comment removed, or `None` when it
/// holds a comment beside another `/` (a regex or a division) that this scan
/// cannot tell from a comment opener. Text without a comment is returned
/// unchanged.
fn without_comments(observed: &str) -> Option<String> {
    let chars: Vec<char> = observed.chars().collect();
    let mut out = String::with_capacity(observed.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut saw_comment = false;
    let mut saw_other_slash = false;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            out.push(ch);
            i += 1;
            continue;
        }
        match (ch, chars.get(i + 1)) {
            // Outside strings a backslash escapes a regex character (`\/`).
            ('\\', Some(&next)) => {
                out.push(ch);
                out.push(next);
                i += 2;
            }
            ('\'' | '"' | '`', _) => {
                quote = Some(ch);
                out.push(ch);
                i += 1;
            }
            ('/', Some('*')) => {
                saw_comment = true;
                let close = (i + 2..chars.len().saturating_sub(1))
                    .find(|&j| chars[j] == '*' && chars[j + 1] == '/')?;
                // A line break inside the comment still ends a statement.
                out.push(if chars[i..close].contains(&'\n') {
                    '\n'
                } else {
                    ' '
                });
                i = close + 2;
            }
            ('/', Some('/')) => {
                saw_comment = true;
                // The line break that ends the comment is kept.
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            ('/', _) => {
                saw_other_slash = true;
                out.push(ch);
                i += 1;
            }
            _ => {
                out.push(ch);
                i += 1;
            }
        }
    }
    if !saw_comment {
        return Some(observed.to_string());
    }
    if saw_other_slash || quote.is_some() {
        return None;
    }
    Some(tidy_whitespace(&out))
}

/// Collapse each whitespace run outside strings to one space, or to one
/// line break when the run holds one (a line break can end a statement), and
/// drop a run next to a bracket or before a comma.
fn tidy_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut pending: Option<char> = None;
    for ch in text.trim().chars() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            out.push(ch);
            continue;
        }
        if ch.is_whitespace() {
            pending = Some(if ch == '\n' || pending == Some('\n') {
                '\n'
            } else {
                ' '
            });
            continue;
        }
        if let Some(space) = pending.take()
            && !matches!(ch, ')' | ']' | ',')
            && !out.ends_with(['(', '['])
        {
            out.push(space);
        }
        if matches!(ch, '\'' | '"' | '`') {
            quote = Some(ch);
        }
        out.push(ch);
    }
    out
}

/// Whether `text` spells a call of `owner` (`owner(`, `ns.owner (`).
fn mentions_owner_call(text: &str, owner: &str) -> bool {
    owner_call_mentions(text, owner) > 0
}

fn is_owner_call_at(text: &str, start: usize, owner: &str) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[start + owner.len()..].trim_start();
    !before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$')) && after.starts_with('(')
}

/// `text` without the value-preserving layers around it: parentheses,
/// `await`, an expression thunk, a non-null `!`, and an `as` or `satisfies`
/// suffix with a plain type. `None` for a block-bodied thunk.
pub(super) fn value_preserving_core(text: &str) -> Option<&str> {
    let mut value = text.trim();
    loop {
        if let Some(inner) = whole_parenthesized_inner(value) {
            value = inner.trim();
            continue;
        }
        if let Some(rest) = value
            .strip_prefix("await")
            .filter(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '('))
        {
            value = rest.trim();
            continue;
        }
        if let Some(body) = thunk_body(value) {
            if body.starts_with('{') {
                return None;
            }
            value = body;
            continue;
        }
        if let Some(inner) = value
            .strip_suffix('!')
            .filter(|inner| !inner.ends_with(['!', '=']))
        {
            value = inner.trim();
            continue;
        }
        if let Some(inner) = type_suffix_removed(value) {
            value = inner.trim();
            continue;
        }
        return Some(value);
    }
}

/// Whether `text`, inside any parentheses, is a thunk.
pub(super) fn is_thunk(text: &str) -> bool {
    let mut value = text.trim();
    while let Some(inner) = whole_parenthesized_inner(value) {
        value = inner.trim();
    }
    thunk_body(value).is_some()
}

/// Whether `text`, inside any parentheses, starts with `await`.
pub(super) fn holds_awaited_value(text: &str) -> bool {
    text.trim_start_matches(|c: char| c == '(' || c.is_whitespace())
        .strip_prefix("await")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '('))
}

/// The body of `() => body` or `async () => body`.
fn thunk_body(value: &str) -> Option<&str> {
    let value = value
        .strip_prefix("async")
        .filter(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '('))
        .map_or(value, str::trim_start);
    let rest = value.strip_prefix('(')?.trim_start().strip_prefix(')')?;
    Some(rest.trim_start().strip_prefix("=>")?.trim())
}

/// `value` without an `as T` or `satisfies T` suffix whose `T` is one plain
/// type. A `>` that closes no `<` ends the type (`x as number > 0`).
fn type_suffix_removed(value: &str) -> Option<&str> {
    ["as", "satisfies"].into_iter().find_map(|keyword| {
        let (inner, ty) = value.rsplit_once(&format!(" {keyword} "))?;
        let ty = ty.trim();
        let mut angle = 0usize;
        for c in ty.chars() {
            match c {
                '<' => angle += 1,
                '>' => angle = angle.checked_sub(1)?,
                ',' if angle == 0 => return None,
                c if c.is_ascii_alphanumeric()
                    || matches!(c, '_' | '$' | '.' | '[' | ']' | '|' | '&' | ' ' | ',') => {}
                _ => return None,
            }
        }
        (!ty.is_empty() && angle == 0 && balanced(inner)).then_some(inner)
    })
}

fn balanced(text: &str) -> bool {
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

/// The text inside `( ... )` when those parentheses enclose all of `value`.
fn whole_parenthesized_inner(value: &str) -> Option<&str> {
    let inner = value.strip_prefix('(')?;
    let close = top_level_close(inner)?;
    inner[close + 1..]
        .trim()
        .is_empty()
        .then(|| &inner[..close])
}

/// The offset of the `)` that closes a `(` just consumed, outside strings.
fn top_level_close(after_open: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, c) in after_open.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (c == ')').then_some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// The operands of the operators at the top level of `text`, outside every
/// bracket and string. Optional chaining (`?.`) is a member read, not an
/// operator. `None` when the brackets do not close.
fn top_level_operands(text: &str) -> Option<Vec<&str>> {
    let mut operands = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((offset, c)) = chars.next() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            '?' if chars.peek().is_some_and(|(_, next)| *next == '.') => {}
            '+' | '-' | '*' | '/' | '%' | '<' | '>' | '=' | '!' | '&' | '|' | '^' | '?' | ':'
            | '~' | ','
                if depth == 0 =>
            {
                operands.push(text[start..offset].trim());
                start = offset + c.len_utf8();
            }
            _ => {}
        }
    }
    if depth != 0 || quote.is_some() {
        return None;
    }
    operands.push(text[start..].trim());
    Some(
        operands
            .into_iter()
            .filter(|operand| !operand.is_empty())
            .collect(),
    )
}

/// `operand` without a leading `typeof` or `void` keyword.
fn without_unary_prefix(operand: &str) -> &str {
    let mut value = operand.trim();
    for keyword in ["typeof", "void"] {
        if let Some(rest) = value
            .strip_prefix(keyword)
            .filter(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '('))
        {
            value = rest.trim_start();
        }
    }
    value
}

#[cfg(test)]
#[path = "observed_value_tests.rs"]
mod tests;
