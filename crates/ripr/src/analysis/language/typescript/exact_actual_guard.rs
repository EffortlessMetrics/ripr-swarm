//! #18185: an exact assertion earns no exact credit for the owner's value when
//! every place its actual expression names the owner projects that value
//! through an operation that commonly maps the old and the new result to the
//! same answer.
//!
//! `assert.strictEqual(score(1) > 0, true)`, `Math.sign(score(1))` and
//! `String(score(1)).length` all name the owner call, but each is true (or 1)
//! for both `n + 1` and `n + 2`, so the test passes on both versions. The
//! guard is a list of such collapsing projections: an ordering comparison,
//! `%`, boolean coercion (`!`, a ternary condition, the left side of `&&`,
//! `Boolean(...)`, a predicate such as `.includes(...)` or `Array.isArray`),
//! `typeof`, `Math.sign`, and the length or a character of a stringified
//! value. Everything else keeps the reading it had before this guard: a
//! lossless projection (`String(f(1))`, `f(1) === 2`, `f(1) * 10`, a member
//! or index read) still distinguishes the versions, and an expression with at
//! least one value-bearing occurrence of the owner (`typeof f === 'function'
//! ? f(1) : 0`) is judged by that occurrence.

use super::classifier::ts_mask_literals_and_comments;

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

/// What the changed line says about the values the owner moves between.
/// `ChangeFacts::default()` (both `false`) means unknown, which keeps the
/// prior reading for the two projections that depend on it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ChangeFacts {
    /// The edit may keep the value's length, so `.length` / `.size` of it is
    /// no witness. A stringified value's length is always judged collapsing.
    pub(super) length_may_be_kept: bool,
    /// The values may be other than booleans, so a boolean coercion (`!`, a
    /// ternary condition, the left side of `&&`, `Boolean(...)`) can map
    /// both to the same answer. On a boolean it is lossless.
    pub(super) coercion_may_collapse: bool,
}

/// [`ChangeFacts`] for the changed line.
pub(super) fn change_facts(
    line_text: &str,
    changed_fields: &[super::probe_shape::TypeScriptChangedField],
) -> ChangeFacts {
    ChangeFacts {
        length_may_be_kept: length_may_be_kept(line_text, changed_fields),
        coercion_may_collapse: !values_are_boolean(line_text, changed_fields),
    }
}

/// Some changed field's old and new values are boolean literals (the
/// coercion may read that field, `!f().verbose`), or the returned expression is a boolean literal, a negation or a plain
/// comparison (no `?`, `&&`, `||`, `??` that could return an operand).
fn values_are_boolean(
    line_text: &str,
    changed_fields: &[super::probe_shape::TypeScriptChangedField],
) -> bool {
    let is_bool = |text: &str| matches!(text.trim(), "true" | "false");
    if !changed_fields.is_empty() {
        return changed_fields
            .iter()
            .any(|field| is_bool(&field.value) && is_bool(&field.old_value));
    }
    let masked = ts_mask_literals_and_comments(returned_expression(line_text));
    let expression = masked.trim();
    if is_bool(expression) || expression.starts_with('!') {
        return true;
    }
    if ["?", "&&", "||"].iter().any(|op| expression.contains(op)) {
        return false;
    }
    [
        "===",
        "!==",
        "==",
        "!=",
        "<=",
        ">=",
        " < ",
        " > ",
        " instanceof ",
    ]
    .iter()
    .any(|op| expression.contains(op))
}

/// The expression after `return` (or the whole line), without a trailing
/// `;` or `,`.
fn returned_expression(line_text: &str) -> &str {
    let expression = line_text.trim();
    expression
        .strip_prefix("return")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .unwrap_or(expression)
        .trim()
        .trim_end_matches([';', ','])
        .trim_end()
}

/// `true` when the exact assertion's `actual` expression names the owner and
/// every occurrence sits in a collapsing projection (module docs), judged
/// with the changed line's [`ChangeFacts`]. An expression that does not name
/// the owner is left to the other guards.
pub(super) fn exact_actual_is_lossy_around_owner(
    actual: &str,
    owner_names: &[&str],
    facts: ChangeFacts,
) -> bool {
    let masked = ts_mask_literals_and_comments(actual);
    let mut names_owner = false;
    for name in owner_names {
        for at in occurrences(&masked, name) {
            names_owner = true;
            if !occurrence_collapses(masked.as_bytes(), at, at + name.len(), facts) {
                return false;
            }
        }
    }
    names_owner
}

/// Whether the edit on `line_text` can leave the returned value's length
/// unchanged, so `.length` / `.size` of it is no witness: the changed line
/// returns a string or array literal (`"ab"` to `"cd"`) or pads to a width.
/// A line that computes a length (`id.slice(1)`), a changed field named
/// `length` or `size`, and any other expression keep the prior reading.
fn length_may_be_kept(
    line_text: &str,
    changed_fields: &[super::probe_shape::TypeScriptChangedField],
) -> bool {
    if changed_fields
        .iter()
        .any(|field| matches!(field.key.as_str(), "length" | "size"))
        || line_computes_a_length(line_text)
    {
        return false;
    }
    let masked = ts_mask_literals_and_comments(line_text);
    if masked.contains(".padStart(") || masked.contains(".padEnd(") {
        return true;
    }
    let expression = returned_expression(line_text);
    let literal =
        |open: char, close: char| expression.starts_with(open) && expression.ends_with(close);
    literal('"', '"') || literal('\'', '\'') || literal('`', '`') || literal('[', ']')
}

/// The changed line calls a method whose result length is the point of the
/// call (`id.slice(1)`).
fn line_computes_a_length(line_text: &str) -> bool {
    let masked = ts_mask_literals_and_comments(line_text);
    [
        ".slice(",
        ".substring(",
        ".substr(",
        ".splice(",
        ".concat(",
        ".repeat(",
        ".filter(",
    ]
    .iter()
    .any(|call| masked.contains(call))
}

/// A call whose result is a coarse fact about its argument.
const COLLAPSING_CALLEES: &[&str] = &[
    "Math.sign",
    "Boolean",
    "isNaN",
    "isFinite",
    "Number.isNaN",
    "Number.isFinite",
    "Number.isInteger",
    "Number.isSafeInteger",
    "Array.isArray",
];

/// A method whose result is a yes/no fact about its receiver or argument.
const PREDICATE_METHODS: &[&str] = &[
    "includes",
    "has",
    "startsWith",
    "endsWith",
    "some",
    "every",
    "test",
];

/// Separators that bound an operand of the owner inside one bracket group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sep {
    /// `,`
    Comma,
    /// `<`, `>`, `<=`, `>=`, `instanceof`, `in`
    Ordering,
    /// a `?` that opens a ternary
    Ternary,
    /// `&&`
    And,
    /// `||`, `??`, `===`, `!==`, `==`, `!=`, `:`, `=`, `=>`, `;`
    Neutral,
}

/// Whether the owner reference at `start..end` of `code` (masked) collapses:
/// widen it over its receiver chain, postfix reads and value-preserving
/// wrappers, then read the operator or call around it.
fn occurrence_collapses(code: &[u8], start: usize, end: usize, facts: ChangeFacts) -> bool {
    let coercion = facts.coercion_may_collapse;
    let mut s = extend_receiver_left(code, start);
    let mut e = end;
    let mut stringified = false;
    loop {
        match extend_postfix(code, e, &mut stringified, facts.length_may_be_kept) {
            Ok(next) => e = next,
            Err(Collapsed) => return true,
        }
        // Prefix operators.
        if let Some(p) = prev_non_ws(code, s) {
            if code[p] == b'%' || (code[p] == b'!' && coercion) {
                return true;
            }
            if is_ident_byte(code[p]) {
                let word_start = word_start_before(code, p + 1);
                match &code[word_start..=p] {
                    b"typeof" | b"void" => return true,
                    b"await" => {
                        s = word_start;
                        continue;
                    }
                    _ => {}
                }
            }
        }
        // `as T` / `satisfies T` after the operand.
        if let Some(after_type) = skip_type_assertion(code, e) {
            e = after_type;
            continue;
        }
        if next_non_ws(code, e).is_some_and(|p| code[p] == b'%') {
            return true;
        }
        let Some((lo, hi, open)) = enclosing_group(code, s) else {
            return false;
        };
        let left = last_sep(code, lo, s);
        let right = first_sep(code, e, hi);
        if right == Some(Sep::Ordering)
            || left == Some(Sep::Ordering)
            || (coercion && matches!(right, Some(Sep::Ternary | Sep::And)))
        {
            return true;
        }
        let fills_group = left.is_none() && right.is_none();
        let argument = (left.is_none() || left == Some(Sep::Comma))
            && (right.is_none() || right == Some(Sep::Comma));
        let Some(open) = open.filter(|&open| code[open] == b'(') else {
            return false;
        };
        let callee_start = callee_start_before(code, open);
        let callee = std::str::from_utf8(&code[callee_start..open])
            .unwrap_or_default()
            .trim();
        let callee_compact: String = callee.chars().filter(|c| !c.is_whitespace()).collect();
        let method = callee_compact
            .rsplit(['.'])
            .next()
            .unwrap_or_default()
            .trim_start_matches('?');
        if argument
            && ((COLLAPSING_CALLEES.contains(&callee_compact.as_str())
                && (coercion || callee_compact != "Boolean"))
                || (callee_compact.contains('.') && PREDICATE_METHODS.contains(&method)))
        {
            return true;
        }
        if !fills_group {
            return false;
        }
        let close = hi;
        match callee_compact.as_str() {
            "" => {}
            "String" | "JSON.stringify" => stringified = true,
            "Number" | "Array.from" => {}
            _ => return false,
        }
        s = if callee_compact.is_empty() {
            open
        } else {
            callee_start
        };
        e = close + 1;
    }
}

fn prev_non_ws(code: &[u8], before: usize) -> Option<usize> {
    code[..before]
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
}

fn next_non_ws(code: &[u8], from: usize) -> Option<usize> {
    code.get(from..)?
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|offset| from + offset)
}

fn word_start_before(code: &[u8], end: usize) -> usize {
    let mut i = end;
    while i > 0 && is_ident_byte(code[i - 1]) {
        i -= 1;
    }
    i
}

/// The open bracket matching the close at `close`, scanning back.
fn matching_open(code: &[u8], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for i in (0..=close).rev() {
        match code[i] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The close bracket matching the open at `open`, scanning forward.
fn matching_close(code: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, &b) in code.iter().enumerate().skip(open) {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Widen the owner reference left over `a.b(...).new C(...).` receivers.
fn extend_receiver_left(code: &[u8], start: usize) -> usize {
    let mut s = start;
    loop {
        let Some(mut p) = prev_non_ws(code, s) else {
            return s;
        };
        if code[p] != b'.' {
            return s;
        }
        if p > 0 && matches!(code[p - 1], b'?' | b'!') {
            p -= 1;
        }
        let Some(q) = prev_non_ws(code, p) else {
            return s;
        };
        let primary_end = q + 1;
        let mut primary_start = if matches!(code[q], b')' | b']') {
            match matching_open(code, q) {
                Some(open) => word_start_before(code, open),
                None => return s,
            }
        } else {
            word_start_before(code, primary_end)
        };
        if primary_start == primary_end {
            return s;
        }
        // `new C(...)` as a receiver.
        if let Some(n) = prev_non_ws(code, primary_start) {
            let w = word_start_before(code, n + 1);
            if &code[w..=n] == b"new" {
                primary_start = w;
            }
        }
        s = primary_start;
    }
}

/// A postfix read that collapses the value.
struct Collapsed;

/// Widen the operand right over type arguments, calls, index reads, member
/// reads and non-null `!`. `Err` when a postfix itself collapses the value:
/// a predicate method call, `.length` / `.size` of a value whose length the
/// edit may keep or of a stringified value, or a character of a stringified
/// value.
fn extend_postfix(
    code: &[u8],
    from: usize,
    stringified: &mut bool,
    length_kept: bool,
) -> Result<usize, Collapsed> {
    let mut e = from;
    let mut last_member: &[u8] = b"";
    loop {
        let Some(p) = next_non_ws(code, e) else {
            return Ok(e);
        };
        match code[p] {
            b'<' => match type_arguments_end(code, p) {
                Some(after) => e = after,
                None => return Ok(e),
            },
            b'(' => {
                // An unclosed call is read as the end of the operand.
                let Some(close) = matching_close(code, p) else {
                    return Ok(e);
                };
                if PREDICATE_METHODS
                    .iter()
                    .any(|m| m.as_bytes() == last_member)
                {
                    return Err(Collapsed);
                }
                if last_member == b"toString" {
                    *stringified = true;
                }
                last_member = b"";
                e = close + 1;
            }
            b'[' => {
                let Some(close) = matching_close(code, p) else {
                    return Ok(e);
                };
                if *stringified {
                    return Err(Collapsed);
                }
                last_member = b"";
                e = close + 1;
            }
            b'!' if code.get(p + 1) != Some(&b'=') && code.get(p + 1) != Some(&b'.') => {
                e = p + 1;
            }
            b'.' | b'?' | b'!' => {
                let dot = match (code[p], code.get(p + 1)) {
                    (b'.', _) => p,
                    (b'?' | b'!', Some(b'.')) => p + 1,
                    _ => return Ok(e),
                };
                if code.get(dot + 1).is_some_and(u8::is_ascii_digit) {
                    return Ok(e);
                }
                let name_start = next_non_ws(code, dot + 1).unwrap_or(code.len());
                let mut name_end = name_start;
                while name_end < code.len() && is_ident_byte(code[name_end]) {
                    name_end += 1;
                }
                if name_end == name_start {
                    return Ok(e);
                }
                let name = &code[name_start..name_end];
                if matches!(name, b"length" | b"size") && (length_kept || *stringified) {
                    return Err(Collapsed);
                }
                last_member = name;
                e = name_end;
            }
            _ => return Ok(e),
        }
    }
}

/// `<...>` at `open` followed by `(` is a type-argument list: the offset of
/// that `(`. `score < limit` is a comparison and yields `None`.
fn type_arguments_end(code: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, &b) in code.iter().enumerate().skip(open) {
        match b {
            b'<' => depth += 1,
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    let next = next_non_ws(code, i + 1)?;
                    return (code[next] == b'(').then_some(next);
                }
            }
            b';' | b'(' | b')' | b'&' | b'|' | b'=' => return None,
            _ => {}
        }
    }
    None
}

/// The end of a trailing `as T` / `satisfies T` with a simple type at `from`.
fn skip_type_assertion(code: &[u8], from: usize) -> Option<usize> {
    let p = next_non_ws(code, from)?;
    let mut w = p;
    while w < code.len() && is_ident_byte(code[w]) {
        w += 1;
    }
    if !matches!(&code[p..w], b"as" | b"satisfies") {
        return None;
    }
    let mut i = next_non_ws(code, w)?;
    let type_start = i;
    let mut angle = 0usize;
    while i < code.len() {
        match code[i] {
            b'<' => angle += 1,
            b'>' if angle > 0 => angle -= 1,
            b'[' if code.get(i + 1) == Some(&b']') => i += 1,
            b'.' => {}
            b',' | b' ' if angle > 0 => {}
            b if is_ident_byte(b) => {}
            _ => break,
        }
        i += 1;
    }
    (i > type_start && angle == 0).then_some(i)
}

/// The interior `[lo, hi)` of the innermost bracket group that opens before
/// `s`, with its open bracket (`hi` is the close bracket); the whole text when
/// none encloses it, and `None` when the group does not close.
fn enclosing_group(code: &[u8], s: usize) -> Option<(usize, usize, Option<usize>)> {
    let mut depth = 0usize;
    for i in (0..s).rev() {
        match code[i] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => {
                if depth == 0 {
                    let close = matching_close(code, i)?;
                    return Some((i + 1, close, Some(i)));
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    Some((0, code.len(), None))
}

/// The separator at depth 0 that starts at `i`, with its byte length.
fn sep_at(code: &[u8], i: usize) -> Option<(Sep, usize)> {
    let at = |k: usize| code.get(i + k).copied();
    let prev = i.checked_sub(1).map(|k| code[k]);
    Some(match code[i] {
        b',' => (Sep::Comma, 1),
        b';' | b':' => (Sep::Neutral, 1),
        b'?' => match at(1) {
            Some(b'?') => (Sep::Neutral, 2),
            Some(b'.') if !at(2).is_some_and(|b| b.is_ascii_digit()) => return None,
            _ => (Sep::Ternary, 1),
        },
        b'&' if at(1) == Some(b'&') => (Sep::And, 2),
        b'|' if at(1) == Some(b'|') => (Sep::Neutral, 2),
        b'=' => match (at(1), at(2)) {
            (Some(b'='), Some(b'=')) => (Sep::Neutral, 3),
            (Some(b'=' | b'>'), _) => (Sep::Neutral, 2),
            _ => (Sep::Neutral, 1),
        },
        b'!' if at(1) == Some(b'=') => (Sep::Neutral, if at(2) == Some(b'=') { 3 } else { 2 }),
        b'<' | b'>' => {
            // Shifts are arithmetic.
            if at(1) == Some(code[i]) || prev == Some(code[i]) {
                return None;
            }
            (Sep::Ordering, if at(1) == Some(b'=') { 2 } else { 1 })
        }
        b'i' if !prev.is_some_and(is_ident_byte) => {
            for word in [&b"instanceof"[..], b"in"] {
                if code[i..].starts_with(word)
                    && !code.get(i + word.len()).copied().is_some_and(is_ident_byte)
                {
                    return Some((Sep::Ordering, word.len()));
                }
            }
            return None;
        }
        _ => return None,
    })
}

/// Separators at depth 0 of `[from, to)`, in order.
fn seps(code: &[u8], from: usize, to: usize) -> Vec<Sep> {
    let mut found = Vec::new();
    let mut depth = 0usize;
    let mut i = from;
    while i < to {
        match code[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => {
                if let Some((sep, len)) = sep_at(code, i) {
                    found.push(sep);
                    i += len;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    found
}

fn last_sep(code: &[u8], from: usize, to: usize) -> Option<Sep> {
    seps(code, from, to).last().copied()
}

fn first_sep(code: &[u8], from: usize, to: usize) -> Option<Sep> {
    seps(code, from, to.min(code.len())).first().copied()
}

/// The start of a dotted callee (`Math.sign`, `xs.includes`, `[1, 2].includes`)
/// ending just before `open`.
fn callee_start_before(code: &[u8], open: usize) -> usize {
    let s = word_start_before(code, open);
    if s == open {
        return open;
    }
    extend_receiver_left(code, s)
}

/// The statement a local initializer spans, read from the text after its `=`:
/// to a `;` or an unbracketed newline that does not continue the expression
/// (a trailing or leading operator, `.`, `,`, `?`, `:`). `complete` is `false`
/// when the text ends inside open brackets or the masking could not be
/// aligned to the source; the caller then keeps its prior reading.
pub(super) fn initializer_extent(tail: &str) -> (&str, bool) {
    let masked = ts_mask_literals_and_comments(tail);
    if masked.len() != tail.len() {
        return (tail, false);
    }
    let bytes = masked.as_bytes();
    let mut depth = 0i32;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth < 0 {
                    return (&tail[..i], true);
                }
            }
            b';' if depth == 0 => return (&tail[..i], true),
            b'\n' if depth == 0 && !continues_across_newline(bytes, i) => {
                return (&tail[..i], true);
            }
            _ => {}
        }
    }
    (tail, depth == 0)
}

/// Whether the expression before the newline at `at` carries on after it.
fn continues_across_newline(bytes: &[u8], at: usize) -> bool {
    const OPERATORS: &[u8] = b"+-*/%&|^<>=!?:,.~";
    let prev = bytes[..at]
        .iter()
        .rev()
        .find(|b| !b.is_ascii_whitespace())
        .copied();
    let next = bytes[at..]
        .iter()
        .find(|b| !b.is_ascii_whitespace())
        .copied();
    // Nothing before it yet (`const x =` then the value on the next line).
    prev.is_none_or(|b| OPERATORS.contains(&b))
        || next.is_some_and(|b| OPERATORS.contains(&b) || b == b'(' || b == b'[' || b == b'`')
}

/// The same judgment for a local initializer read by [`initializer_extent`]
/// (`const ok = f(1) > 0`). An initializer the reader could not close keeps
/// the prior reading (the alias still holds the owner), since judging a
/// misread extent could demote a discriminating test. An alias carries no
/// changed-line context, so the context-dependent projections (`.length`, a
/// boolean coercion) keep the prior reading there.
pub(super) fn initializer_is_lossy_around_owner(
    rhs: &str,
    complete: bool,
    owner_names: &[&str],
) -> bool {
    complete && exact_actual_is_lossy_around_owner(rhs, owner_names, ChangeFacts::default())
}

/// Byte offsets of whole-identifier occurrences of `name` in `text`.
fn occurrences(text: &str, name: &str) -> Vec<usize> {
    if name.is_empty() {
        return Vec::new();
    }
    text.match_indices(name)
        .map(|(at, _)| at)
        .filter(|&at| {
            let before = text.get(..at).and_then(|s| s.chars().next_back());
            let after = text.get(at + name.len()..).and_then(|s| s.chars().next());
            !before.is_some_and(is_ident_char) && !after.is_some_and(is_ident_char)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::ChangeFacts;

    /// A numeric edit (`n + 1` to `n + 2`): coercions may collapse, the
    /// length moves.
    const NUMERIC: ChangeFacts = ChangeFacts {
        length_may_be_kept: false,
        coercion_may_collapse: true,
    };

    fn lossy(actual: &str, owners: &[&str]) -> bool {
        super::exact_actual_is_lossy_around_owner(actual, owners, NUMERIC)
    }

    /// Review of #18386: each of these distinguishes `n + 1` from `n + 2` (or
    /// is a member, index or mixed read some other guard owns), so it keeps
    /// the prior reading.
    #[test]
    fn value_bearing_forms_are_not_lossy() {
        for actual in [
            "score(1)",
            "await score(1)",
            "(score(1))",
            "score(1)!",
            "score(1) as number",
            "score(1) satisfies number",
            "score<number>(1)",
            "ns.score(1)",
            "new Calc(1, 2).score(3)",
            "score(1).retries",
            "score(1)?.retries",
            "score(1)[0]",
            "score(1).other",
            "score",
            "score(h(1) > 2)",
            "[...score(1)]",
            "Array.from(score(1))",
            "JSON.stringify(score(1))",
            "String(score(1))",
            "Number(score(1))",
            "score(1).toString()",
            "score(1) === 2",
            "score(1) !== 3",
            "score(1) * 10",
            "score(1) + 0",
            "-score(1)",
            "score(1) + score(2)",
            "score(1).length",
            "score(1) ?? 0",
            "score(1) || 0",
            "ok && score(1)",
            "cond ? score(1) : 0",
            "typeof score === 'function' ? score(150) : 0",
            "typeof ns.score === 'function' ? ns.score(150) : 0",
            "f().retries || score(1)",
            "`${score(1)}`",
            "score(1\n",
        ] {
            assert!(!lossy(actual, &["score"]), "{actual}");
        }
    }

    #[test]
    fn collapsing_projections_around_the_owner_are_lossy() {
        for actual in [
            "score(1) > 0",
            "score(1) >= 2",
            "0 < score(1)",
            "score(1) + 1 > 0",
            "(score(1) > 0)",
            "(await score(1)) > 0",
            "score(1) as number > 0",
            "Math.sign(score(1))",
            "Boolean(score(1))",
            "Number.isInteger(score(1))",
            "String(score(1)).length",
            "String(score(1))[0]",
            "score(1).toString().length",
            "typeof score(1)",
            "typeof score",
            "!score(1)",
            "!!score(1)",
            "score(1) % 2",
            "score(1) ? 1 : 0",
            "score(1) && true",
            "[1, 2].includes(score(1))",
            "xs.has(score(1))",
            "score(1).includes('a')",
            "score(1) instanceof Error",
            "score(1) > 0 && score(2) > 0",
        ] {
            assert!(lossy(actual, &["score"]), "{actual}");
        }
    }

    #[test]
    fn length_collapses_only_when_the_edit_may_keep_it() {
        let kept = ChangeFacts {
            length_may_be_kept: true,
            ..NUMERIC
        };
        let lossy_kept =
            |actual: &str| super::exact_actual_is_lossy_around_owner(actual, &["score"], kept);
        assert!(lossy_kept("score(1).length"));
        assert!(lossy_kept("score(1)?.length"));
        assert!(lossy_kept("score(1)!.length"));
        assert!(lossy_kept("score(1).size"));
        assert!(!lossy_kept("score(1)"));
        assert!(!lossy("score(1).length", &["score"]));
        assert!(!lossy("score(1).retries.length", &["score"]));
    }

    #[test]
    fn an_initializer_is_read_to_its_statement_end() {
        use super::{initializer_extent as extent, initializer_is_lossy_around_owner as init};
        let lossy_init = |tail: &str| {
            let (rhs, complete) = extent(tail);
            init(rhs, complete, &["score"])
        };
        assert!(lossy_init(" score(1) > 0; expect(ok)"));
        assert!(lossy_init(" score(1)\n    > 0; expect(ok)"));
        assert!(lossy_init(" (score(1)\n > 0);"));
        assert!(lossy_init(" Math.sign(score(1)); expect(s)"));
        assert!(!lossy_init(" foo(score(1),\n 2); expect(ok)"));
        assert!(!lossy_init(" score(1).length;"));
        assert!(!lossy_init(" score(1) === 2;"));
        assert!(!lossy_init(" score(1\n"));
        assert!(!lossy_init(" await score(1)\n expect(ok)"));
        assert!(!lossy_init(" score(1);"));
        assert_eq!(extent(" 1\n expect(a)").0, " 1");
    }

    #[test]
    fn a_boolean_coercion_of_a_boolean_value_is_lossless() {
        let boolean = ChangeFacts {
            coercion_may_collapse: false,
            ..NUMERIC
        };
        for actual in [
            "!score(1)",
            "!f().verbose",
            "score(1) ? 1 : 0",
            "Boolean(score(1))",
        ] {
            assert!(
                !super::exact_actual_is_lossy_around_owner(actual, &["score", "f"], boolean),
                "{actual}"
            );
        }
        assert!(super::exact_actual_is_lossy_around_owner(
            "typeof score(1)",
            &["score"],
            boolean
        ));
        let facts = |line: &str| super::change_facts(line, &[]).coercion_may_collapse;
        assert!(!facts("  return true;"));
        assert!(!facts("  return n > 1;"));
        assert!(!facts("  return !ready;"));
        assert!(facts("  return n > 1 ? a : b;"));
        assert!(facts("  return n + 2;"));
    }

    #[test]
    fn length_may_be_kept_by_a_literal_swap_or_padding() {
        let kept = |line: &str| super::length_may_be_kept(line, &[]);
        assert!(kept("  return \"cd\";"));
        assert!(kept("  return [3, 4];"));
        assert!(kept("  return String(n + 1).padStart(2);"));
        assert!(!kept("  return id.slice(1)"));
        assert!(!kept("  return person?.nick ?? person?.name;"));
        assert!(!kept("  return { retries: { n: 5 }, verbose: false };"));
        assert!(!kept("  return n + 2;"));
    }

    #[test]
    fn an_expression_without_the_owner_is_left_to_other_guards() {
        assert!(!lossy("other(1) > 0", &["score"]));
        assert!(!lossy("'score(1) > 0'", &["score"]));
    }
}
