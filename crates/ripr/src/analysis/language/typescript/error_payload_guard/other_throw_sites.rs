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

/// The source text of every `throw` statement and `reject` call or
/// reference in the owner except the changed site. When `changed_file_line` and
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
    let masked = super::super::tests_extract::byte_preserving_code_mask(owner_source)?;
    if rebinds_builtin_error_class(&masked, owner_params) {
        return None;
    }
    let starts = keyword_starts(&masked, "throw")
        .into_iter()
        .chain(reject_site_starts(&masked))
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
    sites.extend(other_may_throw_call_sites(
        owner_source,
        owner_params,
        changed_line,
        &masked,
    ));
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

/// Calls in the owner that may throw, when ripr cannot read a local callee
/// definition: a literal argument may carry the pinned message (#18995).
fn other_may_throw_call_sites(
    owner_source: &str,
    owner_params: &[String],
    changed_line: &str,
    masked: &str,
) -> Vec<String> {
    let owner_body = owner_source
        .find('{')
        .map_or(owner_source, |at| &owner_source[at..]);
    let masked_body = masked.find('{').map_or(masked, |at| &masked[at..]);
    let body_offset = owner_source.len() - owner_body.len();
    let masked_body_chars: Vec<char> = masked_body.chars().collect();
    let changed = changed_line.trim();
    let mut control_arms = BracedControlArms::new(&masked_body_chars);
    let mut sites = Vec::new();
    for (rel_at, ch) in masked_body_chars.iter().enumerate() {
        if *ch != '(' {
            continue;
        }
        if !super::masked_invocation_may_throw(
            masked_body,
            &masked_body_chars,
            rel_at,
            owner_params,
            true,
        ) {
            continue;
        }
        // Throw helpers are usually bare calls such as `fail(msg)`. Member
        // calls (`.includes`, `.push`, library helpers) have their own error
        // shapes and must not count as duplicate message carries (#18995).
        if callee_word(&masked_body_chars, rel_at)
            .is_none_or(|word| word.contains('.') || word.is_empty())
        {
            continue;
        }
        if !control_header_shares_call_line(&masked_body_chars, rel_at)
            && !control_arms.enclose(rel_at)
        {
            continue;
        }
        let Some((rel_start, rel_end)) =
            call_expression_byte_span(masked_body, &masked_body_chars, rel_at)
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

/// Whether a control header (`if`/`else`/`while`/`for`) on the call's own line
/// covers it. Such a bare call, or one inside a control arm's `{ ... }` block
/// ([`BracedControlArms`]), may be a throw helper (#18995). Plain body
/// statements such as `instanceofCheck(a)` after an `if (a) throw` are not
/// counted.
fn control_header_shares_call_line(body_chars: &[char], open_paren: usize) -> bool {
    let line_start = body_chars[..open_paren]
        .iter()
        .rposition(|c| *c == '\n')
        .map_or(0, |at| at + 1);
    let line_end = body_chars[open_paren..]
        .iter()
        .position(|c| *c == '\n')
        .map_or(body_chars.len(), |at| open_paren + at);
    let line = &body_chars[line_start..line_end];
    for keyword in ["if", "else", "while", "for", "do"] {
        let mut search = 0usize;
        while search < line.len() {
            let Some(kw_at) = find_word_start(line, keyword, search) else {
                break;
            };
            let abs_kw = line_start + kw_at;
            let after_kw = skip_ws(body_chars, abs_kw + keyword.len());
            if matches!(keyword, "else" | "do") {
                let arm_start = if keyword == "else"
                    && word_at(body_chars, after_kw, "if")
                    && body_chars.get(skip_ws(body_chars, after_kw + 2)) == Some(&'(')
                {
                    let if_open = skip_ws(body_chars, after_kw + 2);
                    let Some(if_close) = matching_close_paren(body_chars, if_open) else {
                        break;
                    };
                    skip_ws(body_chars, if_close + 1)
                } else {
                    after_kw
                };
                if open_paren > arm_start && body_chars.get(arm_start) != Some(&'{') {
                    return true;
                }
                search = kw_at + keyword.len();
                continue;
            }
            let header_open = after_kw;
            if body_chars.get(header_open) != Some(&'(') {
                search = kw_at + keyword.len();
                continue;
            }
            let Some(header_close) = matching_close_paren(body_chars, header_open) else {
                break;
            };
            if open_paren > header_close {
                return true;
            }
            search = kw_at + keyword.len();
        }
    }
    false
}

fn word_at(chars: &[char], at: usize, word: &str) -> bool {
    let end = (at + word.len()).min(chars.len());
    // The character after the word decides its boundary.
    let window = &chars[..(end + 1).min(chars.len())];
    find_word_start(window, word, at) == Some(at)
}

/// The control arms open at a position, read front to back: a body with many
/// calls is walked once, not once per call.
struct BracedControlArms<'a> {
    body_chars: &'a [char],
    read: usize,
    depth: i32,
    control_depths: Vec<i32>,
}

impl<'a> BracedControlArms<'a> {
    fn new(body_chars: &'a [char]) -> Self {
        Self {
            body_chars,
            read: 0,
            depth: 0,
            control_depths: Vec::new(),
        }
    }

    /// Whether a control arm's `{ ... }` block encloses `at`. Callers ask with
    /// positions that never go back.
    fn enclose(&mut self, at: usize) -> bool {
        while self.read < at {
            match self.body_chars[self.read] {
                '{' => {
                    self.depth += 1;
                    if brace_opens_control_arm(self.body_chars, self.read) {
                        self.control_depths.push(self.depth);
                    }
                }
                '}' => {
                    if self.control_depths.last() == Some(&self.depth) {
                        self.control_depths.pop();
                    }
                    self.depth -= 1;
                }
                _ => {}
            }
            self.read += 1;
        }
        !self.control_depths.is_empty()
    }
}

fn brace_opens_control_arm(body_chars: &[char], brace_at: usize) -> bool {
    let mut index = brace_at;
    while index > 0 && body_chars[index - 1].is_whitespace() {
        index -= 1;
    }
    if let Some(start) = suffix_word(body_chars, index, "else") {
        return word_boundary_before(body_chars, start);
    }
    if let Some(start) = suffix_word(body_chars, index, "do") {
        return word_boundary_before(body_chars, start);
    }
    let Some(header_close) = index.checked_sub(1) else {
        return false;
    };
    if body_chars.get(header_close) != Some(&')') {
        return false;
    }
    let Some(header_open) = matching_open_paren(body_chars, header_close) else {
        return false;
    };
    let mut kw_end = header_open;
    while kw_end > 0 && body_chars[kw_end - 1].is_whitespace() {
        kw_end -= 1;
    }
    let mut kw_start = kw_end;
    while kw_start > 0
        && (crate::analysis::is_name_letter(body_chars[kw_start - 1])
            || matches!(body_chars[kw_start - 1], '_' | '$'))
    {
        kw_start -= 1;
    }
    let keyword: String = body_chars[kw_start..kw_end].iter().collect();
    matches!(keyword.as_str(), "if" | "while" | "for" | "catch")
        && word_boundary_before(body_chars, kw_start)
}

fn suffix_word(chars: &[char], end: usize, word: &str) -> Option<usize> {
    let word_chars: Vec<char> = word.chars().collect();
    let start = end.checked_sub(word_chars.len())?;
    if chars[start..end].iter().eq(word_chars.iter()) {
        word_boundary_before(chars, start).then_some(start)
    } else {
        None
    }
}

fn matching_close_paren(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, ch) in chars.iter().enumerate().skip(open) {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn matching_open_paren(chars: &[char], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, ch) in chars.iter().enumerate().take(close + 1).rev() {
        match ch {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn skip_ws(chars: &[char], mut at: usize) -> usize {
    while at < chars.len() && chars[at].is_whitespace() {
        at += 1;
    }
    at
}

fn word_boundary_before(chars: &[char], at: usize) -> bool {
    !chars[..at]
        .iter()
        .next_back()
        .is_some_and(|c| crate::analysis::is_name_letter(c) || *c == '_' || *c == '$')
}

fn find_word_start(haystack: &[char], word: &str, from: usize) -> Option<usize> {
    let word_chars: Vec<char> = word.chars().collect();
    if word_chars.is_empty() || from >= haystack.len() {
        return None;
    }
    let limit = haystack.len().saturating_sub(word_chars.len());
    for at in from..=limit {
        if haystack[at..]
            .iter()
            .take(word_chars.len())
            .eq(word_chars.iter())
        {
            let before = at.checked_sub(1).and_then(|idx| haystack.get(idx));
            let after = haystack.get(at + word_chars.len());
            let boundary = !before
                .is_some_and(|c| crate::analysis::is_name_letter(c) || *c == '_' || *c == '$')
                && !after
                    .is_some_and(|c| crate::analysis::is_name_letter(c) || *c == '_' || *c == '$');
            if boundary {
                return Some(at);
            }
        }
    }
    None
}

/// The callee name immediately before `(` at `open_paren` in `body_chars`.
fn callee_word(body_chars: &[char], open_paren: usize) -> Option<String> {
    let mut end = open_paren;
    while end > 0 && body_chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0
        && (crate::analysis::is_name_letter(body_chars[start - 1])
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
        && (crate::analysis::is_name_letter(body_chars[start - 1])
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

/// Flat arguments of a standalone `callee(...)` call when ripr can read every
/// argument token. A `throw`/`reject`/`new` site or a factory call nested
/// inside one is not a plain call and must not be read here (#19902).
fn call_arguments(tokens: &[LineToken]) -> Option<&[LineToken]> {
    if tokens.len() < 3 {
        return None;
    }
    let open = 1usize;
    let close = tokens.len() - 1;
    if !matches!(tokens.get(open), Some(LineToken::Other(text)) if text == "(")
        || !matches!(tokens.get(close), Some(LineToken::Other(text)) if text == ")")
    {
        return None;
    }
    let LineToken::Other(callee) = &tokens[0] else {
        return None;
    };
    if !is_word(callee) || matches!(callee.as_str(), "throw" | "reject" | "new") {
        return None;
    }
    let arguments = &tokens[open + 1..close];
    if arguments.is_empty() {
        return None;
    }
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
    let is_word = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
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
                !after.starts_with(|c: char| {
                    crate::analysis::is_name_letter(c) || c == '_' || c == '$'
                })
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
        .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$' || c == '.')
}

/// Byte offsets where `word` starts as a whole word in masked code.
fn keyword_starts(masked: &str, word: &str) -> Vec<usize> {
    let is_word = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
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
/// enclosing `( ... )` follows `function` or `function name`, or is followed
/// on the same line by `=>` or by a function body `{`.
fn is_parameter_declaration(masked: &str, at: usize) -> bool {
    // A default value (`(resolve, fail = reject) => ...`) hands the
    // reference on, so only a name at the start of a parameter counts.
    if !masked[..at].trim_end().ends_with(['(', ',']) {
        return false;
    }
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
    if follows_function_keyword(masked[..open].trim_end()) {
        return true;
    }
    let mut depth = 0usize;
    for (offset, ch) in masked[open..].char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    // Only on the same line: `g(reject)` followed by a
                    // block statement on the next line is a call.
                    let after = masked[open + offset + 1..].trim_start_matches([' ', '\t']);
                    return after.starts_with("=>") || after.starts_with('{');
                }
            }
            _ => {}
        }
    }
    false
}

/// `before` without a list of type parameters at its end: `function run<T>`.
fn before_type_parameters(before: &str) -> &str {
    if !before.ends_with('>') {
        return before;
    }
    let mut depth = 0usize;
    for (at, ch) in before.char_indices().rev() {
        match ch {
            // The arrow of a function type.
            '>' if before[..at].ends_with('=') => {}
            '>' => depth += 1,
            '<' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return before[..at].trim_end();
                }
            }
            _ => {}
        }
    }
    before
}

/// Whether `before` ends in `function`, `function*`, `function name` or
/// `function name<T>`: its parameter list comes next, wherever the body's
/// brace stands.
fn follows_function_keyword(before: &str) -> bool {
    let before = before_type_parameters(before);
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let keyword = |text: &str| {
        let text = text.strip_suffix('*').map_or(text, str::trim_end);
        text.strip_suffix("function")
            .is_some_and(|head| !head.ends_with(is_word) && !head.trim_end().ends_with(['.', '#']))
    };
    keyword(before) || {
        let head = before.trim_end_matches(is_word);
        head.len() < before.len() && keyword(head.trim_end())
    }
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
