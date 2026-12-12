//! #18868: the owner's other throw and reject sites, read so that a pinned
//! error message credits a message change only when no other site of the
//! owner can throw that same message.
//!
//! `assert.throws(() => parse(''), { message: 'invalid media type' })` pins
//! the old message of an edited `throw`. When another, unchanged `throw` in
//! `parse` throws the same message, the test can pass on both versions by
//! reaching that other site instead of the edited one.

use super::*;

/// The source text of every `throw` statement and `reject` call in the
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
        .chain(keyword_starts(&masked, "reject"))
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

/// Whether a thrown or rejected site may carry `message`. A site is ruled
/// out only when it throws a primitive or a built-in error class and ripr
/// reads every argument: each one a
/// literal, a number, or a flat `+` chain that holds a literal `message`
/// does not contain. Anything else may carry it: a forwarded error, a
/// message read from a variable, a template, and an argument that picks
/// between alternatives (`cond ? supplied : 'fallback'`,
/// `supplied || 'fallback'`, `format('fallback', supplied)`), where an
/// unrelated literal says nothing about the other alternative.
pub(super) fn site_may_carry(site: &str, message: &str) -> bool {
    let Some(tokens) = tokenize(site) else {
        return true;
    };
    let Some(arguments) = error_arguments(&tokens) else {
        return true;
    };
    arguments
        .split(|token| is_punctuation(token, ","))
        .any(|argument| argument_may_be(argument, message))
}

/// The argument tokens of the error a site throws or rejects:
/// `throw new E(<arguments>)`, `reject(new E(<arguments>))`, `throw E(..)`
/// for a built-in error class `E`, or the operand of a primitive
/// `throw <operand>`. `None` when the site has another shape, constructs
/// anything else, or an argument holds a bracket, so a nested call, array
/// or object is never read as a flat argument.
fn error_arguments(tokens: &[LineToken]) -> Option<&[LineToken]> {
    let (mut rest, wrapped) = match tokens {
        [LineToken::Other(word), rest @ ..] if word == "throw" => (rest, false),
        [LineToken::Other(word), LineToken::Other(open), rest @ ..]
            if word == "reject" && open == "(" =>
        {
            (rest, true)
        }
        _ => return None,
    };
    while let [rest_but_last @ .., last] = rest
        && is_punctuation(last, ";")
    {
        rest = rest_but_last;
    }
    if wrapped {
        let [inner @ .., close] = rest else {
            return None;
        };
        if !is_punctuation(close, ")") {
            return None;
        }
        rest = inner;
    }
    if let [LineToken::Other(word), after @ ..] = rest
        && word == "new"
    {
        rest = after;
    }
    let arguments = match rest {
        [
            LineToken::Other(callee),
            LineToken::Other(open),
            arguments @ ..,
            LineToken::Other(close),
        ] if is_word(callee) && open == "(" && close == ")" => {
            // Only a built-in error class is known to carry its argument
            // as the message: a user class or factory may build any
            // message from a literal (`super("invalid media " + kind)`).
            if !BUILTIN_ERROR_CLASSES.contains(&callee.as_str()) {
                return None;
            }
            arguments
        }
        operand => operand,
    };
    let flat = arguments.iter().all(|token| match token {
        LineToken::Other(text) => is_word(text) || text == "+" || text == ",",
        LineToken::Literal(_) | LineToken::Template { .. } => true,
    });
    flat.then_some(arguments)
}

/// Whether one flat argument may evaluate to `message`. A lone literal is
/// that literal and a lone number is that number. A `+` chain may build
/// `message` unless one of its literals does not occur in it. Every other
/// argument, such as a lone variable or a template, may be anything.
fn argument_may_be(argument: &[LineToken], message: &str) -> bool {
    match argument {
        [LineToken::Literal(value)] => value == message,
        [LineToken::Other(number)] if number.starts_with(|c: char| c.is_ascii_digit()) => {
            number == message
        }
        _ => {
            let operands: Vec<&[LineToken]> =
                argument.split(|token| is_punctuation(token, "+")).collect();
            let chain_of_single_operands =
                operands.len() > 1 && operands.iter().all(|operand| operand.len() == 1);
            if !chain_of_single_operands {
                return true;
            }
            let mut literals = argument.iter().filter_map(literal_value).peekable();
            literals.peek().is_none() || literals.all(|value| message.contains(value))
        }
    }
}

fn is_punctuation(token: &LineToken, punctuation: &str) -> bool {
    matches!(token, LineToken::Other(text) if text == punctuation)
}

/// Whether an `Other` token is a name, a member path or a number rather
/// than one punctuation character.
fn is_word(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '.')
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
