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
/// owner except the changed site. When `changed_file_line` and
/// `owner_source_start_line` are set, the changed site is the sole throw
/// whose span covers that 1-based file line; when several throws share
/// that line, ripr refuses the owner (fail closed). Otherwise the changed
/// site is the first statement that holds a source line equal to
/// `changed_line`. `None` when the owner source is unread, ripr cannot map
/// its masked text back to the source, the owner rebinds a built-in error
/// class name (a parameter or declaration named `Error`), so
/// `new Error('x')` there need not carry `'x'`, or several throws share
/// the changed line.
pub(super) fn other_throw_sites(
    owner_source: &str,
    owner_params: &[String],
    changed_line: &str,
    changed_file_line: Option<usize>,
    owner_source_start_line: Option<usize>,
) -> Option<Vec<String>> {
    let masked = ts_mask_literals_and_comments(owner_source);
    if masked.len() != owner_source.len() || rebinds_builtin_error_class(&masked, owner_params) {
        return None;
    }
    let starts = keyword_starts(&masked, "throw")
        .into_iter()
        .chain(keyword_starts(&masked, "reject"))
        .collect::<Vec<_>>();
    let skip = changed_site_skip(
        owner_source,
        &masked,
        changed_line,
        changed_file_line,
        owner_source_start_line,
        &starts,
    )?;
    let changed = changed_line.trim();
    let mut skipped_changed = false;
    let mut sites = Vec::new();
    for start in starts {
        let (end, text) = throw_site_text(owner_source, &masked, start)?;
        let skip_this = match skip {
            ChangedSiteSkip::ByOffset(changed_start) => start == changed_start,
            ChangedSiteSkip::ByText => {
                let line_start = owner_source[..start].rfind('\n').map_or(0, |at| at + 1);
                let line_end = owner_source[end..]
                    .find('\n')
                    .map_or(owner_source.len(), |at| end + at);
                owner_source[line_start..line_end]
                    .lines()
                    .any(|line| line.trim() == changed)
            }
        };
        if skip_this && !skipped_changed {
            skipped_changed = true;
            continue;
        }
        sites.push(text);
    }
    Some(sites)
}

enum ChangedSiteSkip {
    ByOffset(usize),
    ByText,
}

/// Which changed throw to leave out, or `None` when the owner is unread.
fn changed_site_skip(
    owner_source: &str,
    masked: &str,
    _changed_line: &str,
    changed_file_line: Option<usize>,
    owner_source_start_line: Option<usize>,
    starts: &[usize],
) -> Option<ChangedSiteSkip> {
    let (Some(target_line), Some(origin_line)) = (changed_file_line, owner_source_start_line)
    else {
        return Some(ChangedSiteSkip::ByText);
    };
    let matching = starts
        .iter()
        .filter(|&&start| {
            throw_site_span(owner_source, masked, start).is_some_and(|(_, end, _)| {
                throw_span_covers_file_line(owner_source, origin_line, start, end, target_line)
            })
        })
        .copied()
        .collect::<Vec<_>>();
    match matching.len() {
        0 => Some(ChangedSiteSkip::ByText),
        1 => throw_site_span(owner_source, masked, matching[0]).and_then(|(start, end, _)| {
            let (_, last_line) = throw_file_line_range(owner_source, origin_line, start, end);
            // A throw that continues past the changed line can pass on both versions
            // without reaching the edited literal; the owner is unread for this guard.
            (last_line <= target_line).then_some(ChangedSiteSkip::ByOffset(start))
        }),
        _ => None,
    }
}

/// 1-based first and last file lines a throw span covers.
fn throw_file_line_range(
    owner_source: &str,
    origin_line: usize,
    start: usize,
    end: usize,
) -> (usize, usize) {
    let first_line = origin_line + owner_source[..start].matches('\n').count();
    let stmt = owner_source.get(start..end).unwrap_or("");
    let mut extra_lines = stmt.matches('\n').count();
    if stmt.ends_with('\n') {
        extra_lines = extra_lines.saturating_sub(1);
    }
    (first_line, first_line + extra_lines)
}

fn throw_site_text(owner_source: &str, masked: &str, start: usize) -> Option<(usize, String)> {
    let (_, end, text) = throw_site_span(owner_source, masked, start)?;
    Some((end, text))
}

fn throw_site_span(
    owner_source: &str,
    masked: &str,
    start: usize,
) -> Option<(usize, usize, String)> {
    let mut end = statement_end(masked, start);
    let mut joined = false;
    while let Some(resume) = continuation_start(masked, end) {
        end = statement_end(masked, resume);
        joined = true;
    }
    let text = owner_source.get(start..end)?;
    let text = if joined && (text.contains("//") || text.contains("/*")) {
        "throw".to_string()
    } else {
        text.to_string()
    };
    Some((start, end, text))
}

fn throw_span_covers_file_line(
    owner_source: &str,
    origin_line: usize,
    start: usize,
    end: usize,
    target_line: usize,
) -> bool {
    let (first_line, last_line) = throw_file_line_range(owner_source, origin_line, start, end);
    first_line <= target_line && target_line <= last_line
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
