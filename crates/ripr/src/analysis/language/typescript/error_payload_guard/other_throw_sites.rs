//! #18868: the owner's other throw and reject sites, read so that a pinned
//! error message credits a message change only when no other site of the
//! owner can throw that same message.
//!
//! `assert.throws(() => parse(''), { message: 'invalid media type' })` pins
//! the old message of an edited `throw`. When another, unchanged `throw` in
//! `parse` throws the same message, the test can pass on both versions by
//! reaching that other site instead of the edited one.

use super::*;

/// The source text of every `throw` statement and `reject` call or reference in the
/// owner except one changed site: the first statement that holds a line
/// equal to `changed_line`. `None` when the owner source is unread or ripr
/// cannot map its masked text back to the source.
pub(super) fn other_throw_sites(owner_source: &str, changed_line: &str) -> Option<Vec<String>> {
    let masked = ts_mask_literals_and_comments(owner_source);
    if masked.len() != owner_source.len() {
        return None;
    }
    let changed = changed_line.trim();
    let mut skipped_changed = false;
    let mut sites = Vec::new();
    for start in keyword_starts(&masked, "throw")
        .into_iter()
        .chain(reject_site_starts(&masked))
    {
        let end = statement_end(&masked, start);
        let text = owner_source.get(start..end)?;
        // A statement holds the changed line when one of the source lines
        // it touches is that line.
        let line_start = owner_source[..start].rfind('\n').map_or(0, |at| at + 1);
        let line_end = owner_source[end..]
            .find('\n')
            .map_or(owner_source.len(), |at| end + at);
        let holds_changed = owner_source[line_start..line_end]
            .lines()
            .any(|line| line.trim() == changed);
        if holds_changed && !skipped_changed {
            skipped_changed = true;
            continue;
        }
        sites.push(text.to_string());
    }
    Some(sites)
}

/// Whether a thrown or rejected site may carry `message`: it holds that
/// literal, a template or `+` concatenation that might build it, or no
/// literal at all (a forwarded error or a message read from a variable),
/// so ripr cannot tell what it throws.
pub(super) fn site_may_carry(site: &str, message: &str) -> bool {
    let Some(tokens) = tokenize(site) else {
        return true;
    };
    let mut any_literal = false;
    let concatenates = tokens
        .iter()
        .any(|token| matches!(token, LineToken::Other(op) if op == "+"));
    for token in &tokens {
        match token {
            LineToken::Literal(value) => {
                any_literal = true;
                if value == message || (concatenates && message.contains(value.as_str())) {
                    return true;
                }
            }
            LineToken::Template { .. } => return true,
            LineToken::Other(_) => {}
        }
    }
    !any_literal
}

/// Byte offsets where `word` starts as a whole word in masked code.
fn keyword_starts(masked: &str, word: &str) -> Vec<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    masked
        .match_indices(word)
        .filter(|(at, _)| {
            let before = masked[..*at].chars().next_back();
            let after = masked[at + word.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
        .map(|(at, _)| at)
        .collect()
}

/// Byte offsets where `reject` is a site: every whole-word `reject` except
/// a parameter declaration (#19416). The executor parameter in
/// `new Promise((resolve, reject) => ...)` rejects nothing by itself. A call
/// `reject(err)` and a reference handed on, such as `.catch(reject)`, stay
/// sites: the reference forwards an error ripr cannot read, like `throw err`.
fn reject_site_starts(masked: &str) -> Vec<usize> {
    keyword_starts(masked, "reject")
        .into_iter()
        .filter(|at| !is_parameter_declaration(masked, *at))
        .collect()
}

/// Whether the name at `at` sits directly in a parameter list: the
/// enclosing `( ... )` is followed by `=>` or by a function body `{`.
fn is_parameter_declaration(masked: &str, at: usize) -> bool {
    let mut depth = 0usize;
    let mut open = None;
    for (offset, ch) in masked[..at].char_indices().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '(' => {
                open = Some(offset);
                break;
            }
            // Inside a destructuring pattern or a block, not a plain list.
            '[' | '{' => return false,
            _ => {}
        }
    }
    let Some(open) = open else {
        return false;
    };
    let mut depth = 0usize;
    for (offset, ch) in masked[open..].char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    let after = masked[open + offset + 1..].trim_start();
                    return after.starts_with("=>") || after.starts_with('{');
                }
            }
            _ => {}
        }
    }
    false
}

/// The end of the statement starting at `start`: a `;` or line break at
/// bracket depth 0, or a closing bracket that leaves the enclosing block.
fn statement_end(masked: &str, start: usize) -> usize {
    let mut depth = 0usize;
    for (offset, ch) in masked[start..].char_indices() {
        let at = start + offset;
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth == 0 {
                    return at;
                }
                depth -= 1;
                if depth == 0 && masked[start..at].trim_start().starts_with("reject") {
                    return at + 1;
                }
            }
            ';' | '\n' if depth == 0 => return at,
            _ => {}
        }
    }
    masked.len()
}

#[cfg(test)]
mod tests;
