//! #18872: RIPR-SPEC-0248 rule 1 credits an added or dropped additive term
//! only when the changed sum is the value an observed call returns.
//!
//! A non-zero term changes the sum, but the sum must also reach the asserted
//! result. `const unused = a + b + b;` stores it and drops it,
//! `return (s + c + c).slice(0, 1)` keeps only part of it, and a `return`
//! inside `if (a > 3)` runs only for some calls. This module reads the
//! expression side: the term must sit in the returned expression where
//! nothing after it can fold the sum away. Only credit is withdrawn here.

use super::*;

/// `true` when the span one of `old_expression` / `new_expression` adds to
/// the other is an operand of a sum whose value is the whole returned value:
/// every bracket around it is a grouping `( )`, an array element `[ ]` or an
/// object property value `{ k: }`, with no call, member, index or spread
/// applied to it, and no operator binding looser than `+` (comparison,
/// logical, conditional, bitwise, assignment, comma, `in`, `typeof`) beside
/// the sum. Outer levels also may not scale the group (`*`, `/`, `%`).
/// Anything unread is `false`.
pub(crate) fn ts_term_span_reaches_value(old_expression: &str, new_expression: &str) -> bool {
    let (old, new) = (old_expression.trim(), new_expression.trim());
    let (long, short) = if old.chars().count() > new.chars().count() {
        (old, new)
    } else {
        (new, old)
    };
    let chars: Vec<char> = long.chars().collect();
    let masked: Vec<char> = ts_mask_literals_and_comments(long).chars().collect();
    let short_chars: Vec<char> = short.chars().collect();
    if masked.len() != chars.len() || short_chars.len() >= chars.len() {
        return false;
    }
    let prefix = chars
        .iter()
        .zip(&short_chars)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = chars[prefix..]
        .iter()
        .rev()
        .zip(short_chars[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    if prefix + suffix != short_chars.len() {
        return false;
    }
    let (start, end) = (prefix, chars.len() - suffix);
    // The span must be code, not text inside a string or template literal.
    let Some(first) = (start..end).find(|&at| !chars[at].is_whitespace()) else {
        return false;
    };
    if masked[first] != chars[first] {
        return false;
    }
    let Some(enclosing) = enclosing_brackets(&masked, start, end) else {
        return false;
    };
    // Innermost level first, then outward; the whole expression is last.
    let mut levels: Vec<Option<(usize, usize)>> = enclosing.into_iter().rev().map(Some).collect();
    levels.push(None);
    let mut inner = (start, end);
    for (depth, level) in levels.into_iter().enumerate() {
        let scales_forbidden = depth > 0;
        let (open, close) = match level {
            Some((open, close)) => (open + 1, close),
            None => (0, masked.len()),
        };
        if let Some((open_at, close_at)) = level
            && !bracket_keeps_value(&masked, open_at, close_at)
        {
            return false;
        }
        let bracket = level.map(|(open_at, _)| masked[open_at]);
        if !segment_is_plain_sum(&masked, open, close, inner, bracket, scales_forbidden) {
            return false;
        }
        if let Some((open_at, close_at)) = level {
            inner = (open_at, close_at + 1);
        }
    }
    true
}

/// The `(open, close)` bracket pairs around `start..end`, outermost first,
/// or `None` when the text is unbalanced.
fn enclosing_brackets(masked: &[char], start: usize, end: usize) -> Option<Vec<(usize, usize)>> {
    let mut stack: Vec<usize> = Vec::new();
    for (at, c) in masked.iter().enumerate().take(start) {
        match c {
            '(' | '[' | '{' => stack.push(at),
            ')' | ']' | '}' => {
                stack.pop()?;
            }
            _ => {}
        }
    }
    let mut pairs = Vec::with_capacity(stack.len());
    let mut depth = 0usize;
    let mut open = stack.clone();
    for (at, c) in masked.iter().enumerate().skip(end) {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth > 0 => depth -= 1,
            ')' | ']' | '}' => {
                let opened = open.pop()?;
                if closing(masked[opened]) != *c {
                    return None;
                }
                pairs.push((opened, at));
            }
            _ => {}
        }
    }
    if !open.is_empty() || depth != 0 {
        return None;
    }
    pairs.reverse();
    Some(pairs)
}

fn closing(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        _ => '}',
    }
}

/// `true` when the bracket pair passes its content through as a value: a
/// grouping or array literal not opened by a call or index, an object
/// literal not opened as a block, with nothing applied after the close.
fn bracket_keeps_value(masked: &[char], open: usize, close: usize) -> bool {
    let before = masked[..open].iter().rev().find(|c| !c.is_whitespace());
    let after = masked[close + 1..].iter().find(|c| !c.is_whitespace());
    let opened_by_value = |c: Option<&char>| {
        c.is_some_and(|c| {
            crate::analysis::is_name_letter(c)
                || matches!(c, '_' | '$' | ')' | ']' | '}' | '.' | '>' | '?' | '!')
        })
    };
    if opened_by_value(before) {
        return false;
    }
    !after.is_some_and(|c| matches!(c, '.' | '[' | '(' | '?' | '!' | '`'))
}

/// `true` when the operand list around `inner` inside `open..close` is a plain
/// sum: between the nearest separators no operator binds looser than `+`.
/// `bracket` is the level's opening bracket, `None` for the whole expression.
fn segment_is_plain_sum(
    masked: &[char],
    open: usize,
    close: usize,
    inner: (usize, usize),
    bracket: Option<char>,
    scales_forbidden: bool,
) -> bool {
    // Characters at this level only (nested brackets skipped).
    let mut level: Vec<(usize, char)> = Vec::new();
    let mut depth = 0usize;
    for (at, &c) in masked.iter().enumerate().take(close).skip(open) {
        if at >= inner.0 && at < inner.1 {
            continue;
        }
        match c {
            '(' | '[' | '{' => {
                if depth == 0 {
                    level.push((at, c));
                }
                depth += 1;
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    level.push((at, c));
                }
            }
            _ if depth == 0 => level.push((at, c)),
            _ => {}
        }
    }
    let separator = |c: char| c == ',' || c == ';';
    let mut segment: Vec<(usize, char)> = level
        .iter()
        .copied()
        .filter(|&(at, _)| {
            let between = |from: usize, to: usize| {
                level
                    .iter()
                    .any(|&(other, c)| other >= from && other < to && separator(c))
            };
            if at < inner.0 {
                !between(at, inner.0)
            } else {
                !between(inner.1, at + 1)
            }
        })
        .filter(|&(_, c)| !separator(c))
        .collect();
    if bracket == Some('{') {
        // A property value: the term follows the key's `:`.
        let Some(colon) = segment.iter().position(|&(at, c)| c == ':' && at < inner.0) else {
            return false;
        };
        segment.drain(..=colon);
    } else if bracket != Some('[') && level.iter().any(|&(_, c)| separator(c)) {
        // Outside an array literal a comma is the comma operator.
        return false;
    }
    let text: String = segment.iter().map(|&(_, c)| c).collect();
    if text.trim_start().starts_with("...") {
        return false;
    }
    if text
        .chars()
        .any(|c| matches!(c, '?' | ':' | '<' | '>' | '=' | '!' | '&' | '|' | '^' | '~'))
        || (scales_forbidden && text.chars().any(|c| matches!(c, '*' | '/' | '%')))
    {
        return false;
    }
    !text
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .any(|word| {
            matches!(
                word,
                "in" | "instanceof" | "typeof" | "void" | "delete" | "await" | "yield"
            )
        })
}

/// The returned expression of a one-line owner
/// `function f(a) { return <expression>; }` whose body is that one `return`:
/// nothing before it can branch or return early, and the owner is neither
/// `async` nor a generator. The multi-line form is
/// `changed_return_runs_unconditionally`.
pub(crate) fn ts_one_line_returned_expression(line_text: &str) -> Option<String> {
    let chars: Vec<char> = line_text.chars().collect();
    let masked: Vec<char> = ts_mask_literals_and_comments(line_text).chars().collect();
    if masked.len() != chars.len() {
        return None;
    }
    let open = masked.iter().position(|&c| c == '{')?;
    let signature: String = masked[..open].iter().collect();
    let words = |text: &str| {
        text.split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    if words(&signature).iter().any(|word| word == "async") || signature.contains('*') {
        return None;
    }
    let body: String = masked[open + 1..].iter().collect();
    let start = open + 1 + body.chars().take_while(|c| c.is_whitespace()).count();
    let rest: String = masked[start..].iter().collect();
    let after = rest.strip_prefix("return")?;
    if !after.starts_with(|c: char| c.is_whitespace() || c == '(') {
        return None;
    }
    // The body's closing brace is the last one, and it closes `open`.
    let close = masked.iter().rposition(|&c| c == '}')?;
    let mut depth = 0usize;
    for (at, &c) in masked.iter().enumerate().skip(open) {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 && at != close {
                    return None;
                }
            }
            ';' if depth == 1
                && at + 1 < close
                && masked[at + 1..close].iter().any(|c| !c.is_whitespace()) =>
            {
                return None; // a second statement after the return
            }
            _ => {}
        }
    }
    let expression: String = chars[start + "return".len()..close].iter().collect();
    let expression = expression.trim();
    let expression = expression.strip_suffix(';').unwrap_or(expression).trim();
    (!expression.is_empty()).then(|| expression.to_string())
}
