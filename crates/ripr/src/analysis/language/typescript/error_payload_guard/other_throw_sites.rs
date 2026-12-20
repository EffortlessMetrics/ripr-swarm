//! #18868: the owner's other throw and reject sites, read so that a pinned
//! error message credits a message change only when no other site of the
//! owner can throw that same message.
//!
//! `assert.throws(() => parse(''), { message: 'invalid media type' })` pins
//! the old message of an edited `throw`. When another, unchanged `throw` in
//! `parse` throws the same message, the test can pass on both versions by
//! reaching that other site instead of the edited one. The same holds when
//! the duplicate is reached through a helper call such as
//! `fail('invalid media type')` (#18995).

use super::*;

/// The source text of every `throw` statement and `reject` call in the
/// owner except one changed site: the first statement that holds a line
/// equal to `changed_line`. `None` when the owner source is unread, ripr
/// cannot map its masked text back to the source, or the owner rebinds a
/// built-in error class name (a parameter or declaration named `Error`), so
/// `new Error('x')` there need not carry `'x'`.
pub(super) fn other_throw_sites(
    owner_source: &str,
    owner_params: &[String],
    changed_line: &str,
) -> Option<Vec<String>> {
    let masked = ts_mask_literals_and_comments(owner_source);
    if masked.len() != owner_source.len() || rebinds_builtin_error_class(&masked, owner_params) {
        return None;
    }
    let changed = changed_line.trim();
    let mut skipped_changed = false;
    let mut sites = Vec::new();
    for start in keyword_starts(&masked, "throw")
        .into_iter()
        .chain(keyword_starts(&masked, "reject"))
    {
        let mut end = statement_end(&masked, start);
        // A line break ends a statement only when the next line cannot
        // continue it: `throw 'invalid '` followed by `+ kind` is one throw.
        let mut joined = false;
        while let Some(resume) = continuation_start(&masked, end) {
            end = statement_end(&masked, resume);
            joined = true;
        }
        let text = owner_source.get(start..end)?;
        // The tokenizer stops at a `//`, so a comment before a joined line
        // would hide the continuation (`throw 'invalid ' // note` then
        // `+ kind`). Such a site is kept as a bare `throw`, which may carry
        // any message.
        let text = if joined && (text.contains("//") || text.contains("/*")) {
            "throw"
        } else {
            text
        };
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
    sites.extend(other_may_throw_call_sites(
        owner_source,
        owner_params,
        changed_line,
        &masked,
    ));
    Some(sites)
}

/// Calls in the owner that may throw, when ripr cannot read a local callee
/// definition: a literal argument may carry the pinned message (#18995).
fn other_may_throw_call_sites(
    owner_source: &str,
    owner_params: &[String],
    changed_line: &str,
    masked: &str,
) -> Vec<String> {
    let body = masked.find('{').map_or(masked, |at| &masked[at..]);
    let body_offset = masked.len() - body.len();
    let body_chars: Vec<char> = body.chars().collect();
    let changed = changed_line.trim();
    let mut sites = Vec::new();
    for (rel_at, ch) in body_chars.iter().enumerate() {
        if *ch != '(' {
            continue;
        }
        if !super::masked_invocation_may_throw(body, &body_chars, rel_at, owner_params, true) {
            continue;
        }
        // Throw helpers are usually bare calls such as `fail(msg)`. Member
        // calls (`.includes`, `.push`, library helpers) have their own error
        // shapes and must not count as duplicate message carries (#18995).
        if callee_word(&body_chars, rel_at).is_none_or(|word| word.contains('.') || word.is_empty())
        {
            continue;
        }
        let Some((rel_start, rel_end)) = call_expression_byte_span(body, &body_chars, rel_at)
        else {
            continue;
        };
        let start = body_offset + rel_start;
        let end = body_offset + rel_end;
        let Some(text) = owner_source.get(start..end) else {
            continue;
        };
        let line_start = owner_source[..start].rfind('\n').map_or(0, |at| at + 1);
        let line_end = owner_source[end..]
            .find('\n')
            .map_or(owner_source.len(), |at| end + at);
        if owner_source[line_start..line_end]
            .lines()
            .any(|line| line.trim() == changed)
        {
            continue;
        }
        sites.push(text.to_string());
    }
    sites
}

/// The callee name immediately before `(` at `open_paren` in `body_chars`.
fn callee_word(body_chars: &[char], open_paren: usize) -> Option<String> {
    let mut end = open_paren;
    while end > 0 && body_chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0
        && (body_chars[start - 1].is_alphanumeric()
            || matches!(body_chars[start - 1], '_' | '$' | '.'))
    {
        start -= 1;
    }
    let word: String = body_chars[start..end].iter().collect();
    (!word.is_empty()).then_some(word)
}

/// Byte span of one `callee(...)` whose argument list opens at the
/// parenthesis's character index in `body`.
fn call_expression_byte_span(
    body: &str,
    body_chars: &[char],
    open_paren: usize,
) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut close = None;
    for (index, ch) in body_chars.iter().enumerate().skip(open_paren) {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let mut end = open_paren;
    while end > 0 && body_chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0
        && (body_chars[start - 1].is_alphanumeric()
            || matches!(body_chars[start - 1], '_' | '$' | '.'))
    {
        start -= 1;
    }
    let byte_start = body.char_indices().nth(start)?.0;
    let (byte_end, ch) = body.char_indices().nth(close)?;
    Some((byte_start, byte_end + ch.len_utf8()))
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
    let arguments = error_arguments(&tokens).or_else(|| call_arguments(&tokens));
    let Some(arguments) = arguments else {
        return true;
    };
    arguments
        .split(|token| is_punctuation(token, ","))
        .any(|argument| argument_may_be(argument, message))
}

/// Flat arguments of a plain `callee(...)` call when ripr can read every
/// argument token.
fn call_arguments(tokens: &[LineToken]) -> Option<&[LineToken]> {
    let open = tokens
        .iter()
        .position(|token| matches!(token, LineToken::Other(text) if text == "("))?;
    let close = tokens
        .iter()
        .rposition(|token| matches!(token, LineToken::Other(text) if text == ")"))?;
    if open == 0 || open >= close {
        return None;
    }
    let arguments = &tokens[open + 1..close];
    let flat = arguments.iter().all(|token| match token {
        LineToken::Other(text) => is_word(text) || text == "+" || text == ",",
        LineToken::Literal(_) | LineToken::Template { .. } => true,
    });
    flat.then_some(arguments)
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
        // Only plain decimal digits spell their own message: `0x10` is
        // "16", `1e3` and `1_000` are "1000", `1.0` is "1".
        [LineToken::Other(number)] if is_plain_decimal(number) => number == message,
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

/// Digits only, with no leading zero (a legacy octal) unless it is `0`.
fn is_plain_decimal(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| c.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'))
}

/// Whether the owner binds a built-in error class name itself: a parameter,
/// a `class` / `function` / `const` / `let` / `var` / `import` of that name,
/// or the name inside a destructuring or parameter list. The class then is
/// whatever the owner was handed or declared.
fn rebinds_builtin_error_class(masked: &str, owner_params: &[String]) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    BUILTIN_ERROR_CLASSES.iter().any(|class| {
        owner_params.iter().any(|param| param == class)
            || keyword_starts(masked, class).into_iter().any(|at| {
                let before = masked[..at].trim_end();
                let declared = ["class", "function", "const", "let", "var", "import"]
                    .iter()
                    .any(|keyword| {
                        before
                            .strip_suffix(keyword)
                            .is_some_and(|head| !head.ends_with(is_word))
                    });
                let after = masked[at + class.len()..].trim_start();
                let listed = (before.ends_with('{') || before.ends_with(','))
                    && (after.starts_with('}') || after.starts_with(',') || after.starts_with('='));
                declared || listed
            })
    })
}

/// Where a statement that stopped at the line break `end` resumes: just
/// past the start of the next line when it can only continue an expression
/// (an operator, a member access, a call or an index, or one of the word
/// operators `instanceof`, `in`, `as` and `satisfies`).
fn continuation_start(masked: &str, end: usize) -> Option<usize> {
    if !masked[end..].starts_with('\n') {
        return None;
    }
    let rest = &masked[end..];
    let offset = rest.find(|c: char| !c.is_whitespace())?;
    let line = &rest[offset..];
    let next = line.chars().next()?;
    if "+-*/%&|^?:.([,=<>`".contains(next) {
        return Some(end + offset + next.len_utf8());
    }
    // `throw new Error('a')` then `instanceof Error && supplied` throws
    // `supplied`: the word only starts the continuation.
    ["instanceof", "in", "as", "satisfies"]
        .iter()
        .find(|word| {
            line.strip_prefix(**word).is_some_and(|after| {
                !after.starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '$')
            })
        })
        .map(|word| end + offset + word.len())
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
