//! Other-clause check for the TypeScript predicate-boundary witness (#19510).
//!
//! When the changed comparison is one clause of a larger condition, an input
//! at the clause's boundary only discriminates the edit when the other clauses
//! let the clause decide: under `&&` every other clause must hold at the call,
//! under `||` every other clause must fail. `x >= 5 && enabled` returns the
//! same value before and after the edit for `pick(5, false)`.
//!
//! Credit is withheld unless the other clauses are statically known from the
//! call's own literal arguments (RIPR-SPEC-0027). A condition with no
//! top-level `&&` / `||` is a single clause and is never touched here.

/// Whether the other clauses of the changed condition on `source_line` let the
/// changed comparison (`left` / `right` operand text) decide at a call with
/// `arguments`. `true` for a single-clause condition. `params` is the owner's
/// positional parameter list and `owner_source` its text (writes to a
/// parameter make its argument no longer the value the condition reads).
pub(super) fn other_clauses_permit(
    source_line: &str,
    left: &str,
    right: &str,
    arguments: &[String],
    params: &[String],
    owner_source: Option<&str>,
) -> bool {
    let inputs = CallFacts {
        arguments,
        params,
        owner_source,
        whole_inputs: false,
    };
    clauses_permit(source_line, left, right, &inputs)
}

/// [`other_clauses_permit`] for `arguments` that hold every parameter's value
/// as the body reads it (an omitted argument is `undefined`, a default is
/// applied), so a clause may also test such a value for truth (#20481).
pub(super) fn other_clauses_permit_inputs(
    source_line: &str,
    left: &str,
    right: &str,
    arguments: &[String],
    params: &[String],
    owner_source: Option<&str>,
) -> bool {
    let inputs = CallFacts {
        arguments,
        params,
        owner_source,
        whole_inputs: true,
    };
    clauses_permit(source_line, left, right, &inputs)
}

/// Whether some other clause of the changed line is known to decide the whole
/// condition at these inputs, so that the changed comparison does not.
pub(super) fn another_clause_decides(
    source_line: &str,
    left: &str,
    right: &str,
    arguments: &[String],
    params: &[String],
    owner_source: Option<&str>,
) -> bool {
    let facts = CallFacts {
        arguments,
        params,
        owner_source,
        whole_inputs: true,
    };
    let Some(mut split) = extract_condition(source_line).and_then(split_top_level) else {
        return false;
    };
    for clause in &mut split.clauses {
        *clause = strip_group(clause);
    }
    let Some(changed) = unique_changed_clause(&split.clauses, left, right) else {
        return false;
    };
    split.clauses.iter().enumerate().any(|(index, clause)| {
        index != changed && facts.evaluate(clause) == Some(!split.and_joined)
    })
}

/// The truth of a whole condition at the values of a strictness edit's
/// parameters, or `None` when it is not known.
pub(super) fn condition_value(
    condition: &str,
    values: &[String],
    params: &[String],
    owner_source: &str,
) -> Option<bool> {
    let facts = CallFacts {
        arguments: values,
        params,
        owner_source: Some(owner_source),
        whole_inputs: true,
    };
    let condition = strip_group(condition);
    if !has_logical_operator(condition) {
        return facts.evaluate(condition);
    }
    let split = split_top_level(condition)?;
    let clauses: Vec<Option<bool>> = split
        .clauses
        .iter()
        .map(|clause| facts.evaluate(strip_group(clause)))
        .collect();
    if clauses.contains(&Some(!split.and_joined)) {
        return Some(!split.and_joined);
    }
    (!clauses.contains(&None)).then_some(split.and_joined)
}

fn clauses_permit(source_line: &str, left: &str, right: &str, facts: &CallFacts<'_>) -> bool {
    let owner_source = facts.owner_source;
    let Some(condition) = extract_condition(source_line) else {
        return !has_logical_operator(source_line)
            && !joined_across_lines(source_line, owner_source);
    };
    if !has_logical_operator(condition) {
        return !joined_across_lines(source_line, owner_source);
    }
    let Some(mut split) = split_top_level(condition) else {
        return false;
    };
    for clause in &mut split.clauses {
        *clause = strip_group(clause);
    }
    let Some(changed) = unique_changed_clause(&split.clauses, left, right) else {
        return false;
    };
    split
        .clauses
        .iter()
        .enumerate()
        .all(|(index, clause)| index == changed || facts.evaluate(clause) == Some(split.and_joined))
}

/// Whether a copy of `source_line` in the owner text continues a condition
/// from the line above (which ends in `&&` / `||`) or into the line below
/// (which starts with one): the line is then one clause of a condition this
/// module cannot read whole, so the witness is withheld.
fn joined_across_lines(source_line: &str, owner_source: Option<&str>) -> bool {
    let Some(source) = owner_source else {
        return false;
    };
    let wanted = source_line.trim();
    if wanted.is_empty() {
        return false;
    }
    // Two readings of the neighbouring code lines, and a join seen by either
    // one withholds. The whole-text reading blanks strings, templates, regex
    // literals and comments across lines (a `//` in a URL, a `/* .. */` line
    // between the clauses); each line read alone does not depend on an earlier
    // line the scan may have misread (JSX text), and is read only when the
    // whole-text scan lost track: alone, the inside of a multi-line template or
    // comment would read as code.
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let (whole, closed) = lex_code(source);
    let whole_lines: Vec<&str> = whole.lines().map(str::trim).collect();
    let alone: Vec<String> = source
        .lines()
        .map(|line| code_only(line).trim().to_string())
        .collect();
    let alone_lines: Vec<&str> = alone.iter().map(String::as_str).collect();
    lines.iter().enumerate().any(|(index, line)| {
        if *line != wanted {
            return false;
        }
        let mut readings = Vec::new();
        if whole_lines.len() == lines.len() {
            readings.push(&whole_lines);
        }
        // The changed line is code: when the whole-text scan reads it
        // otherwise (a misread backtick opened a "template" above it), that
        // scan is wrong about the lines around it too.
        let changed_line_misread = whole_lines.get(index) != alone_lines.get(index);
        if !closed || readings.is_empty() || changed_line_misread {
            readings.push(&alone_lines);
        }
        readings
            .iter()
            .any(|code_lines| neighbour_carries_join(code_lines, index))
    })
}

/// Whether the nearest non-blank code line above `index` ends in `&&` / `||`
/// (after an opening `(`), or the nearest one below starts with one (after a
/// closing `)`).
fn neighbour_carries_join(code_lines: &[&str], index: usize) -> bool {
    let above = code_lines
        .get(..index)
        .and_then(|head| head.iter().rev().find(|line| !line.is_empty()));
    let below = code_lines
        .get(index + 1..)
        .and_then(|tail| tail.iter().find(|line| !line.is_empty()));
    above.is_some_and(|line| {
        let line = line.trim_end_matches('(').trim_end();
        line.ends_with("&&") || line.ends_with("||")
    }) || below.is_some_and(|line| {
        let line = line.trim_start_matches(')').trim_start();
        line.starts_with("&&") || line.starts_with("||")
    })
}

/// `text` with every byte of a string, template, comment or regex literal
/// (delimiters included) replaced by a space; line breaks are kept. Byte
/// offsets and line numbers are unchanged, so a position or line found in the
/// result indexes `text`.
fn code_only(text: &str) -> String {
    lex_code(text).0
}

/// [`code_only`] text, and whether the scan ended in code: `false` when a
/// string, template, `${` substitution or block comment is still open at the
/// end of `text`, which means the scan lost track of what is code.
fn lex_code(text: &str) -> (String, bool) {
    let bytes = text.as_bytes();
    let blank = |byte: u8| if byte == b'\n' { b'\n' } else { b' ' };
    let mut out = Vec::with_capacity(bytes.len());
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    // Inside a regex character class (`[/]`), where `/` does not close.
    let mut in_class = false;
    // The last two code bytes that are not spaces: a `/` after an operator or
    // an opening bracket starts a regex literal, not a division, unless the
    // operator is a postfix `++` / `--`.
    let mut previous: Option<u8> = None;
    let mut before_previous: Option<u8> = None;
    // Brace depth in code, and the depth at each open template `${`.
    let mut depth = 0usize;
    let mut substitutions: Vec<usize> = Vec::new();
    let mut open_comment = false;
    // A string or regex literal that reaches a line break: no such literal
    // spans lines, so the scan guessed wrong about what is code (JSX text
    // such as `<p>don't</p>`, or a division read as a regex).
    let mut lost = false;
    let mut at = 0usize;
    while let Some(&byte) = bytes.get(at) {
        let next = bytes.get(at + 1).copied();
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if open == b'`' && byte == b'$' && next == Some(b'{') {
                substitutions.push(depth);
                depth += 1;
                quote = None;
                out.extend_from_slice(b"  ");
                before_previous = None;
                previous = Some(b'{');
                at += 2;
                continue;
            } else if open == b'/' && byte == b'[' {
                in_class = true;
            } else if open == b'/' && byte == b']' {
                in_class = false;
            } else if byte == b'\n' && open != b'`' {
                lost = true;
                quote = None;
                in_class = false;
            } else if byte == open && !(open == b'/' && in_class) {
                quote = None;
                in_class = false;
                // A closed literal is a value: a `/` after it divides.
                before_previous = previous;
                previous = Some(byte);
            }
            out.push(blank(byte));
            at += 1;
            continue;
        }
        if byte == b'/' && next == Some(b'*') {
            let end = match text.get(at + 2..).and_then(|rest| rest.find("*/")) {
                Some(close) => at + close + 4,
                None => {
                    open_comment = true;
                    bytes.len()
                }
            };
            for &skipped in bytes.get(at..end).unwrap_or_default() {
                out.push(blank(skipped));
            }
            at = end;
            continue;
        }
        if byte == b'/' && next == Some(b'/') {
            let end = text
                .get(at..)
                .and_then(|rest| rest.find('\n'))
                .map_or(bytes.len(), |line_end| at + line_end);
            out.resize(end, b' ');
            at = end;
            continue;
        }
        if byte == b'}' && !substitutions.is_empty() {
            depth = depth.saturating_sub(1);
            if substitutions.last() == Some(&depth) {
                substitutions.pop();
                quote = Some(b'`');
                out.push(b' ');
                at += 1;
                continue;
            }
            depth += 1;
        }
        // A blank outside ASCII (a non-breaking space) is a blank like any other.
        if let Some(wide) = text
            .get(at..)
            .and_then(|rest| rest.chars().next())
            .filter(|ch| !ch.is_ascii() && ch.is_whitespace())
        {
            at += wide.len_utf8();
            out.resize(at, b' ');
            continue;
        }
        let postfix = matches!(
            (before_previous, previous),
            (Some(b'+'), Some(b'+')) | (Some(b'-'), Some(b'-'))
        );
        // `value! / 2`: a non-null assertion after a value is not a prefix `!`.
        let non_null = previous == Some(b'!')
            && before_previous.is_some_and(|before| {
                before.is_ascii_alphanumeric() || !before.is_ascii() || b"_$)]".contains(&before)
            })
            && !out
                .iter()
                .rposition(|byte| *byte == b'!')
                .and_then(|bang| out.get(..bang))
                .is_some_and(ends_in_operator_word);
        // `</p>`: a JSX closing tag, never a comparison with a regex.
        // `<Foo a={1} />`: the `/>` after an attribute value ends a JSX tag
        // (after a name or a quote, `/` already divides).
        let closing_tag = (previous == Some(b'<') && out.last() == Some(&b'<'))
            || (next == Some(b'>') && previous == Some(b'}'));
        // `<Foo of/>` and `return />/` look alike: a keyword before `/>`
        // could end a tag or start a regex, so the scan cannot tell.
        if byte == b'/' && next == Some(b'>') && ends_in_operator_word(&out) {
            lost = true;
        }
        let opens_regex = byte == b'/'
            && !postfix
            && !closing_tag
            && !non_null
            && (previous.is_none_or(|before| b"(,=:[!&|?{};<>+-*%~^".contains(&before))
                || ends_in_operator_word(&out));
        if matches!(byte, b'"' | b'\'' | b'`') || opens_regex {
            quote = Some(byte);
            out.push(b' ');
        } else {
            match byte {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            out.push(byte);
            if !byte.is_ascii_whitespace() {
                before_previous = previous;
                previous = Some(byte);
            }
        }
        at += 1;
    }
    let closed = quote.is_none() && substitutions.is_empty() && !open_comment && !lost;
    let code = String::from_utf8(out).unwrap_or_else(|_| " ".repeat(bytes.len()));
    (code, closed)
}

/// Whether the code so far ends in a keyword an expression follows
/// (`return /re/`), so a `/` after it starts a regex literal.
fn ends_in_operator_word(code: &[u8]) -> bool {
    let end = code
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(0, |last| last + 1);
    let start = code
        .get(..end)
        .and_then(|head| {
            head.iter().rposition(|byte| {
                !((byte.is_ascii_alphanumeric() || !byte.is_ascii()) || matches!(byte, b'_' | b'$'))
            })
        })
        .map_or(0, |before| before + 1);
    // `o.of / 2` reads a property named like a keyword.
    let property = start
        .checked_sub(1)
        .and_then(|dot| code.get(dot))
        .is_some_and(|byte| *byte == b'.');
    !property
        && code.get(start..end).is_some_and(|word| {
            [
                "return", "typeof", "case", "in", "of", "void", "delete", "do", "else", "yield",
                "await", "throw", "new",
            ]
            .iter()
            .any(|keyword| keyword.as_bytes() == word)
        })
}

/// Whether `text` holds `&&` or `||` in code: outside string, template,
/// comment and regex literal text.
fn has_logical_operator(text: &str) -> bool {
    let code = code_only(text);
    code.contains("&&") || code.contains("||")
}

/// The condition text of a changed line: the parenthesized test of an
/// `if` / `while`, the value of a `return` or the body of an expression
/// arrow. `None` for any other shape.
fn extract_condition(line: &str) -> Option<&str> {
    let whole = whole_condition(line)?;
    let test = ternary_test(whole);
    // A join in the test of a conditional expression: the branches decide
    // too, and nothing here reads them.
    if test.len() != whole.len() && has_logical_operator(test) {
        return None;
    }
    Some(test)
}

/// The test of a depth-0 conditional expression (`test ? a : b`), or all of
/// `value` when it has none. The branches are not part of the condition.
fn ternary_test(value: &str) -> &str {
    let code = code_only(value);
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut at = 0usize;
    while let Some(&byte) = bytes.get(at) {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == open {
                quote = None;
            }
            at += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' | b'`' => quote = Some(byte),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'?' if depth == 0 => {
                if matches!(bytes.get(at + 1), Some(b'?' | b'.')) {
                    at += 2;
                    continue;
                }
                return value.get(..at).map_or(value, str::trim);
            }
            _ => {}
        }
        at += 1;
    }
    value
}

fn whole_condition(line: &str) -> Option<&str> {
    let mut text = line.trim();
    text = text.strip_prefix('}').map_or(text, str::trim_start);
    text = text.strip_prefix("else").map_or(text, |rest| {
        if rest.starts_with(|ch: char| ch.is_whitespace()) {
            rest.trim_start()
        } else {
            text
        }
    });
    for keyword in ["if", "while"] {
        if let Some(rest) = text.strip_prefix(keyword) {
            let rest = rest.trim_start();
            if rest.starts_with('(') {
                return balanced_group(rest);
            }
        }
    }
    if let Some(rest) = text.strip_prefix("return")
        && rest.starts_with(|ch: char| ch.is_whitespace() || ch == '(')
    {
        return value_until_end(rest.trim_start());
    }
    let arrow = line.find("=>")?;
    let body = line.get(arrow + 2..)?.trim_start();
    if body.starts_with('{') || body.contains("=>") {
        return None;
    }
    value_until_end(body)
}

/// The text inside the leading `(`...`)` of `text`.
fn balanced_group(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let code = code_only(text);
    for (at, ch) in code.char_indices() {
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
            '"' | '\'' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return text.get(1..at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The expression at the start of `text`, up to a depth-0 `;` or closing
/// brace, with trailing `;` / `,` removed. `None` when it is not terminated
/// by a recognizable end.
fn value_until_end(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut end = text.len();
    let code = code_only(text);
    for (at, ch) in code.char_indices() {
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
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => {
                    end = at;
                    break;
                }
            },
            ';' if depth == 0 => {
                end = at;
                break;
            }
            _ => {}
        }
    }
    let value = text.get(..end)?.trim().trim_end_matches(',').trim();
    (!value.is_empty()).then_some(value)
}

struct Split<'a> {
    clauses: Vec<&'a str>,
    and_joined: bool,
}

/// Split a condition at its depth-0 `&&` or `||`. `None` when the joins are
/// mixed, when a ternary, nullish coalescing, comment, template literal or
/// bracket imbalance makes the clauses unreadable, or when the logical
/// operator sits only inside a group.
fn split_top_level(condition: &str) -> Option<Split<'_>> {
    let bytes = condition.as_bytes();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut clauses = Vec::new();
    let mut start = 0usize;
    let mut join: Option<bool> = None;
    let mut at = 0usize;
    while let Some(&byte) = bytes.get(at) {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == open {
                quote = None;
            }
            at += 1;
            continue;
        }
        let next = bytes.get(at + 1).copied();
        match byte {
            b'"' | b'\'' => quote = Some(byte),
            b'`' => return None,
            b'/' if matches!(next, Some(b'/' | b'*')) => return None,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b'?' if depth == 0 && next != Some(b'.') => return None,
            b'&' | b'|' if depth == 0 && next == Some(byte) => {
                if bytes.get(at + 2) == Some(&b'=') {
                    return None;
                }
                let and = byte == b'&';
                if join.is_some_and(|seen| seen != and) {
                    return None;
                }
                join = Some(and);
                clauses.push(condition.get(start..at)?.trim());
                at += 2;
                start = at;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    if depth != 0 || quote.is_some() {
        return None;
    }
    clauses.push(condition.get(start..)?.trim());
    let and_joined = join?;
    if clauses.iter().any(|clause| clause.is_empty()) {
        return None;
    }
    Some(Split {
        clauses,
        and_joined,
    })
}

/// `clause` without parentheses that wrap all of it: `(total >= 100)` is the
/// comparison. A group around other clauses stays, and reads as unknown.
fn strip_group(clause: &str) -> &str {
    let mut clause = clause.trim();
    while clause.starts_with('(')
        && balanced_group(clause).is_some_and(|inner| inner.len() + 2 == clause.len())
    {
        let Some(inner) = balanced_group(clause) else {
            break;
        };
        clause = inner.trim();
    }
    clause
}

const COMPARISONS: [&str; 8] = ["===", "!==", "==", "!=", ">=", "<=", ">", "<"];

/// The index of the one clause that is exactly the changed comparison
/// `left <operator> right`.
fn unique_changed_clause(clauses: &[&str], left: &str, right: &str) -> Option<usize> {
    let squash = |text: &str| -> String { text.split_whitespace().collect() };
    let (left, right) = (squash(left), squash(right));
    let mut found = None;
    for (index, clause) in clauses.iter().enumerate() {
        let clause = squash(clause);
        let is_changed = !has_logical_operator(&clause)
            && clause
                .strip_prefix(left.as_str())
                .and_then(|rest| rest.strip_suffix(right.as_str()))
                .is_some_and(|middle| COMPARISONS.contains(&middle));
        if is_changed {
            if found.is_some() {
                return None;
            }
            found = Some(index);
        }
    }
    found
}

struct CallFacts<'a> {
    arguments: &'a [String],
    params: &'a [String],
    owner_source: Option<&'a str>,
    /// `arguments` are the values the body reads, not the call's own text.
    whole_inputs: bool,
}

/// A plain literal argument.
enum Literal {
    Bool(bool),
    Number(f64),
    Text(String),
    Null,
    Undefined,
}

impl Literal {
    fn is_truthy(&self) -> bool {
        match self {
            Self::Bool(value) => *value,
            Self::Number(value) => *value != 0.0,
            Self::Text(text) => !text.is_empty(),
            Self::Null | Self::Undefined => false,
        }
    }

    fn is_nullish(&self) -> bool {
        matches!(self, Self::Null | Self::Undefined)
    }
}

impl CallFacts<'_> {
    /// Whether `clause` is true (`Some(true)`) or false (`Some(false)`) at the
    /// call, or `None` when it is not statically known.
    fn evaluate(&self, clause: &str) -> Option<bool> {
        let clause = clause.trim();
        let negations = clause.chars().take_while(|ch| *ch == '!').count();
        let rest = clause.get(negations..)?.trim();
        if is_identifier(rest) {
            let value = match self.argument_for(rest)? {
                Literal::Bool(value) => value,
                literal if self.whole_inputs => literal.is_truthy(),
                _ => return None,
            };
            return Some(value ^ (negations % 2 == 1));
        }
        if let Some(literal) = self.field(rest) {
            return Some(literal.is_truthy() ^ (negations % 2 == 1));
        }
        if let Some(value) = self.number_predicate(rest) {
            return Some(value ^ (negations % 2 == 1));
        }
        if negations != 0 {
            return None;
        }
        let at = rest.find(['=', '!', '<', '>'])?;
        let tail = rest.get(at..)?;
        let operator = COMPARISONS
            .iter()
            .find(|operator| tail.starts_with(**operator))?;
        let literal = parse_literal(tail.get(operator.len()..)?.trim())
            .filter(|literal| self.whole_inputs || !literal.is_nullish())?;
        let argument = self.read_operand(rest.get(..at)?.trim())?;
        compare(&argument, operator, &literal)
    }

    /// `Number.isInteger(name)` and its siblings at a parameter's literal
    /// argument. None of them coerces, so a string or boolean argument is
    /// `false`. `None` when the owner text may rebind `Number`.
    fn number_predicate(&self, clause: &str) -> Option<bool> {
        let call = clause.strip_prefix("Number.")?;
        let (function, argument) = call.strip_suffix(')')?.split_once('(')?;
        let argument = argument.trim();
        if !is_identifier(argument) {
            return None;
        }
        let source = self.owner_source?;
        let (code, closed) = lex_code(source);
        if !closed || name_written(&code, "Number", false) {
            return None;
        }
        let Literal::Number(value) = self.argument_for(argument)? else {
            return matches!(
                function,
                "isInteger" | "isSafeInteger" | "isFinite" | "isNaN"
            )
            .then_some(false);
        };
        // Literal arguments are finite (`parse_literal`).
        const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
        match function {
            "isInteger" => Some(value.fract() == 0.0),
            "isSafeInteger" => Some(value.fract() == 0.0 && value.abs() <= MAX_SAFE),
            "isFinite" => Some(true),
            "isNaN" => Some(false),
            _ => None,
        }
    }

    /// The value of a clause operand at the call: a parameter's literal
    /// argument, its `typeof` kind, or the UTF-16 length of a string argument.
    fn read_operand(&self, operand: &str) -> Option<Literal> {
        if is_identifier(operand) {
            return self.argument_for(operand);
        }
        if let Some(name) = operand.strip_prefix("typeof ") {
            let name = name.trim();
            let kind = match self.argument_for(name).or_else(|| self.field(name))? {
                Literal::Bool(_) => "boolean",
                Literal::Number(_) => "number",
                Literal::Text(_) => "string",
                Literal::Null => "object",
                Literal::Undefined => "undefined",
            };
            return Some(Literal::Text(kind.to_string()));
        }
        if let Some(literal) = self.field(operand) {
            return Some(literal);
        }
        let name = operand.strip_suffix(".length")?;
        if !is_identifier(name) {
            return None;
        }
        match self.argument_for(name)? {
            Literal::Text(text) => Some(Literal::Number(text.encode_utf16().count() as f64)),
            _ => None,
        }
    }

    /// The literal a call's object holds in the field `operand` reads
    /// (`o.kind`), for the values of a strictness edit, when the owner writes
    /// no field of that object and hands it to no one.
    fn field(&self, operand: &str) -> Option<Literal> {
        if !self.whole_inputs {
            return None;
        }
        let (base, field) = operand.split_once('.')?;
        let index = self.params.iter().position(|param| param == base)?;
        if held_value(self.owner_source?, base, Some(field)) != HeldValue::Kept {
            return None;
        }
        let value = super::strictness_edit::field_value(self.arguments.get(index)?, field)?;
        parse_literal(value.trim())
    }

    /// The literal argument the call passes for owner parameter `name`.
    fn argument_for(&self, name: &str) -> Option<Literal> {
        let index = self.params.iter().position(|param| param == name)?;
        if self
            .arguments
            .iter()
            .any(|argument| argument.trim_start().starts_with("..."))
        {
            return None;
        }
        if self.owner_source.is_none_or(|source| {
            let (code, closed) = lex_code(source);
            !closed || name_written(&code, name, true)
        }) {
            return None;
        }
        let argument = self.arguments.get(index)?.trim();
        parse_literal(argument)
            // Only a strictness edit's values say what `null` and an omitted
            // argument become in the body.
            .filter(|literal| self.whole_inputs || !literal.is_nullish())
            .or_else(|| super::string_argument::literal_string_value(argument).map(Literal::Text))
    }
}

fn is_identifier(text: &str) -> bool {
    oxc_syntax::identifier::is_identifier_name(text)
        && !matches!(text, "true" | "false" | "null" | "undefined")
}

fn parse_literal(text: &str) -> Option<Literal> {
    match text {
        "true" => return Some(Literal::Bool(true)),
        "false" => return Some(Literal::Bool(false)),
        "null" => return Some(Literal::Null),
        "undefined" => return Some(Literal::Undefined),
        _ => {}
    }
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    if digits.starts_with(|ch: char| ch.is_ascii_digit())
        && digits.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
        && digits.matches('.').count() <= 1
        && !digits.ends_with('.')
    {
        let value: f64 = text.strip_prefix('+').unwrap_or(text).parse().ok()?;
        return value.is_finite().then_some(Literal::Number(value));
    }
    let quote = text.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
    let body = text.strip_prefix(quote)?.strip_suffix(quote)?;
    (!body.contains([quote, '\\', '\n', '\r'])).then(|| Literal::Text(body.to_string()))
}

/// Compare an argument with a clause literal. Mixed kinds are unknown (loose
/// equality coerces them), and so are ordering comparisons of strings. `null`
/// and `undefined` are the exception: they loosely equal only each other.
fn compare(argument: &Literal, operator: &str, literal: &Literal) -> Option<bool> {
    if argument.is_nullish() || literal.is_nullish() {
        let loosely = argument.is_nullish() && literal.is_nullish();
        let strictly = matches!(
            (argument, literal),
            (Literal::Null, Literal::Null) | (Literal::Undefined, Literal::Undefined)
        );
        return match operator {
            "===" => Some(strictly),
            "!==" => Some(!strictly),
            "==" => Some(loosely),
            "!=" => Some(!loosely),
            _ => None,
        };
    }
    match (argument, literal) {
        (Literal::Number(left), Literal::Number(right)) => {
            let order = left.partial_cmp(right)?;
            Some(match operator {
                "===" | "==" => order.is_eq(),
                "!==" | "!=" => order.is_ne(),
                ">=" => order.is_ge(),
                "<=" => order.is_le(),
                ">" => order.is_gt(),
                "<" => order.is_lt(),
                _ => return None,
            })
        }
        (Literal::Text(left), Literal::Text(right)) => match operator {
            "===" | "==" => Some(left == right),
            "!==" | "!=" => Some(left != right),
            _ => None,
        },
        (Literal::Bool(left), Literal::Bool(right)) => match operator {
            "===" | "==" => Some(left == right),
            "!==" | "!=" => Some(left != right),
            _ => None,
        },
        _ => None,
    }
}

/// What the owner text up to some point does to the value a call passed in
/// `name`, or in the field `name.field`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HeldValue {
    Kept,
    /// Written on the way, so the call's own value may never arrive.
    Written,
    /// Another field is written, or the object is handed on, so a clause or a
    /// write elsewhere may not see what the call passed.
    Shared,
}

/// Owner source text strictly above the changed line: the first
/// `lines_from_start` lines of `source`, matching [`line_start_in`] in
/// `strictness_edit`.
pub(super) fn source_before_line(source: &str, lines_from_start: usize) -> &str {
    let end = source
        .split_inclusive('\n')
        .take(lines_from_start)
        .map(str::len)
        .sum::<usize>();
    source.get(..end).unwrap_or("")
}

/// Whether no line above `line_index` is seen to write an owner-parameter
/// operand of the changed comparison.
pub(super) fn operands_kept_above_line(
    source: &str,
    line_index: usize,
    left: &str,
    right: &str,
    params: &[String],
) -> bool {
    [left, right]
        .iter()
        .all(|operand| parameter_operand_kept_above_line(source, line_index, operand, params))
}

fn parameter_operand_kept_above_line(
    source: &str,
    line_index: usize,
    operand: &str,
    params: &[String],
) -> bool {
    let base = operand.split_once('.').map_or(operand, |(base, _)| base);
    if !params.iter().any(|param| param == base) {
        return true;
    }
    let field = operand.split_once('.').map(|(_, field)| field);
    // A bare use (`for (const c of s)`, `s.trim()`) may share the value, which
    // is no write: the readers below decide what they make of it.
    held_value(source_before_line(source, line_index), base, field) != HeldValue::Written
}

pub(super) fn held_value(source: &str, name: &str, field: Option<&str>) -> HeldValue {
    let (code, closed) = lex_code(source);
    if !closed || name_written(&code, name, true) {
        return HeldValue::Written;
    }
    // `arguments[0] = 3` writes a parameter without its name.
    let mut shared = !super::mock_payload_guard::identifier_offsets(&code, "arguments").is_empty();
    let Some(field) = field else {
        return if shared {
            HeldValue::Shared
        } else {
            HeldValue::Kept
        };
    };
    // The first copy is the owner's own signature.
    for start in super::mock_payload_guard::identifier_offsets(&code, name)
        .into_iter()
        .skip(1)
    {
        let head = code[..start].trim_end();
        if head.ends_with('.') && !head.ends_with("...") {
            continue;
        }
        let mut rest = code[start + name.len()..].trim_start();
        let mut fields = Vec::new();
        while let Some(member) = rest.strip_prefix("?.").or_else(|| rest.strip_prefix('.')) {
            let member = member.trim_start();
            let end = member
                .find(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '$')))
                .unwrap_or(member.len());
            if end == 0 {
                break;
            }
            fields.push(&member[..end]);
            rest = member[end..].trim_start();
        }
        let written = starts_with_assignment(rest)
            || rest.starts_with("++")
            || rest.starts_with("--")
            || starts_with_word(rest, "of")
            || starts_with_word(rest, "in")
            || head.ends_with("++")
            || head.ends_with("--")
            || ends_with_word(head, "delete")
            // `[o.kind] = ..`, `(o.kind) = ..`, `o.kind! = ..`
            || rest
                .strip_prefix([']', '}', ')', '!'])
                .is_some_and(|tail| starts_with_assignment(tail.trim_start()))
            // `(o.kind as any) = ..`
            || (starts_with_word(rest, "as")
                && rest
                    .split_once(')')
                    .is_some_and(|(_, tail)| starts_with_assignment(tail.trim_start())));
        match fields.as_slice() {
            [first] if written && *first == field => return HeldValue::Written,
            // Another field: a clause may read it (`o.id = 1; if (o.id || ..)`).
            [_] if written => shared = true,
            // `o.save()` can write `o`; so can `o["kind"] = 3`.
            [] | [_] if rest.starts_with(['(', '[', '`']) => shared = true,
            // `const { kind } = o`, `!o`, `if (o)`, `o && ..`, `o == null`.
            [] => {
                let tested = head.ends_with('!')
                    || ends_with_word(head, "typeof")
                    || ["&&", "==", "!="].iter().any(|next| rest.starts_with(next))
                    || (rest.starts_with(')')
                        && head
                            .strip_suffix('(')
                            .is_some_and(|before| ends_with_word(before.trim_end(), "if")))
                    || head
                        .strip_suffix('=')
                        .is_some_and(|before| before.trim_end().ends_with('}'));
                shared |= !tested;
            }
            _ => {}
        }
    }
    if shared {
        HeldValue::Shared
    } else {
        HeldValue::Kept
    }
}

/// Whether the owner text may rebind `name` anywhere: an assignment of any
/// spelling (`=`, `+=`, `&&=`, `??=`), `++` / `--`, a `const` / `let` / `var`
/// / `function` / `catch` declaration of the same name, a loop head
/// (`name of`, `name in`), an arrow or typed parameter of an inner function,
/// or a destructuring pattern that names it (`[name] = ..`, `{ name } of ..`).
/// The owner's own signature (the first copy of the name) is not a rebinding.
/// Over-reports on a few reads (`name in table`), which only withholds credit.
/// `signature_first` skips the first copy (the owner's own parameter); a
/// global such as `Number` passes `false`, so every copy is read.
fn name_written(source: &str, name: &str, signature_first: bool) -> bool {
    // `d ?.kind` reads as an operand without a base name. An empty name is
    // found everywhere, and the search below would not move past it.
    if name.is_empty() {
        return true;
    }
    let bytes = source.as_bytes();
    let is_word = |at: usize| super::is_js_name_byte_at(bytes, at);
    let mut from = 0usize;
    let mut first = signature_first;
    while let Some(found) = source.get(from..).and_then(|rest| rest.find(name)) {
        let start = from + found;
        let end = start + name.len();
        from = end;
        if start.checked_sub(1).is_some_and(is_word) || is_word(end) {
            continue;
        }
        // The first copy in the owner text is the owner's own signature; a
        // default there (`flag = true`) does not change a passed argument.
        if first {
            first = false;
            continue;
        }
        let after = source.get(end..).unwrap_or("").trim_start();
        let head = source.get(..start).unwrap_or("").trim_end();
        // `this.name = name` writes a property, not the parameter.
        if head.ends_with('.') && !head.ends_with("...") {
            continue;
        }
        if starts_with_assignment(after)
            || after.starts_with("++")
            || after.starts_with("--")
            || starts_with_word(after, "of")
            || starts_with_word(after, "in")
            || head.ends_with("++")
            || head.ends_with("--")
            || rest_element_is_bound(head, after)
            || ["const", "let", "var", "function"]
                .iter()
                .any(|keyword| ends_with_word(head, keyword))
            || head
                .strip_suffix('(')
                .is_some_and(|rest| ends_with_word(rest.trim_end(), "catch"))
            || pattern_is_bound(head, after)
            || super::wrapped_identifier_write::wrapped_identifier_write(head, after)
        {
            return true;
        }
        // A parameter of an inner function: `name =>`, `(name, b) =>`,
        // `(name: T`.
        let annotated = (after.starts_with(':') || after.starts_with("?:"))
            && (head.ends_with('(') || head.ends_with(','));
        if after.starts_with("=>") || closes_arrow_parameters(after) || annotated {
            return true;
        }
    }
    false
}

/// `text` starts with an assignment operator: `=` or a compound one, and not
/// a comparison (`==`, `<=`, `>=`, `!=`) or an arrow.
fn starts_with_assignment(text: &str) -> bool {
    let rest = [
        ">>>", "**", "||", "&&", "??", "<<", ">>", "+", "-", "*", "/", "%", "&", "|", "^",
    ]
    .iter()
    .find_map(|operator| text.strip_prefix(operator))
    .unwrap_or(text);
    rest.strip_prefix('=')
        .is_some_and(|tail| !tail.starts_with('=') && !tail.starts_with('>'))
}

fn starts_with_word(text: &str, word: &str) -> bool {
    text.strip_prefix(word).is_some_and(|rest| {
        !rest.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$'))
    })
}

fn ends_with_word(text: &str, word: &str) -> bool {
    text.strip_suffix(word).is_some_and(|rest| {
        !rest.ends_with(|ch: char| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$'))
    })
}

/// Whether a name in pattern position (after `[`, `{`, `,` or `:`) sits in a
/// destructuring pattern that is then assigned or iterated: the rest of its
/// statement closes a bracket right before `=`, `of` or `in`
/// (`, k = 1] = pair`, ` } of rows`). Over-reports on `[i, name]; o[k] = 1`
/// shapes, which only withholds credit.
fn pattern_is_bound(head: &str, after: &str) -> bool {
    if !head.ends_with(['[', '{', ',', ':']) {
        return false;
    }
    // Read at most `SCAN_LIMIT` bytes of the statement, so a long one-line
    // table of the name stays linear; a longer statement withholds.
    // Read the statement up to its `;`, and at most `SCAN_LIMIT` bytes, so a
    // long one-line table of the name stays linear. A window that closes no
    // bracket the name sits in (a pattern longer than the window) withholds.
    let window = after
        .char_indices()
        .take_while(|(at, _)| *at < SCAN_LIMIT)
        .last()
        .and_then(|(at, ch)| after.get(..at + ch.len_utf8()))
        .unwrap_or(after);
    let statement = window
        .find(';')
        .and_then(|end| window.get(..end))
        .unwrap_or(window);
    if window.len() < after.len() && !closes_enclosing_bracket(window) {
        return true;
    }
    statement.char_indices().any(|(at, ch)| {
        matches!(ch, ']' | '}')
            && statement.get(at + 1..).is_some_and(|rest| {
                let rest = rest.trim_start();
                starts_with_assignment(rest)
                    || starts_with_word(rest, "of")
                    || starts_with_word(rest, "in")
            })
    })
}

/// Whether a name after `...` is a rest element or a rest parameter, which
/// binds it, and not a spread, which only reads it. `[a, ...name] = xs`,
/// `(...name) => ..`, `(...name: T[])` and `({ a, ...name }) {` bind;
/// `[...name]`, `call(...name)` and `for (const c of [...name]) {` read.
fn rest_element_is_bound(head: &str, after: &str) -> bool {
    let Some(head) = head.strip_suffix("...") else {
        return false;
    };
    let head = head.trim_end();
    if head
        .strip_suffix('[')
        .is_some_and(|before| ends_with_word(before.trim_end(), "of"))
    {
        return false;
    }
    let past_pattern = after.trim_start_matches([']', '}']).trim_start();
    after.starts_with(':')
        || pattern_is_bound(head, after)
        || past_pattern.strip_prefix(')').is_some_and(|rest| {
            let rest = rest.trim_start();
            rest.starts_with(['{', ':']) || rest.starts_with("=>")
        })
}

/// Whether `text` closes a bracket it did not open: the `]`, `}` or `)` of
/// the group the text before it opened.
fn closes_enclosing_bracket(text: &str) -> bool {
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return true,
            },
            _ => {}
        }
    }
    false
}

/// How far past one copy of a parameter name the rebinding checks read.
const SCAN_LIMIT: usize = 2048;

/// Whether the text after a name runs through plain parameter text to the
/// `) =>` of an arrow: `) => ..`, `, other) => ..`, `: boolean) => ..`. Plain
/// text running past `SCAN_LIMIT` bytes withholds (`true`).
fn closes_arrow_parameters(after: &str) -> bool {
    for (at, ch) in after.char_indices() {
        if at >= SCAN_LIMIT {
            return true;
        }
        if ch == ')' {
            return after
                .get(at + 1..)
                .is_some_and(|rest| rest.trim_start().starts_with("=>"));
        }
        if !(ch.is_alphanumeric()
            || ch.is_whitespace()
            || matches!(ch, '_' | '$' | ',' | ':' | '?'))
        {
            return false;
        }
    }
    false
}
