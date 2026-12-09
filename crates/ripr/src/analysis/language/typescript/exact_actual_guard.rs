//! #18185: an exact assertion earns exact credit for the owner's value only
//! when its actual expression IS that value.
//!
//! `assert.strictEqual(score(1) > 0, true)`, `Math.sign(score(1))` and
//! `String(score(1)).length` all name the owner call, but each projects it to
//! a value several results share, so the test passes on the old and the new
//! behavior. The credit is a whitelist: the owner call itself, behind
//! value-preserving wrappers (`await`, parentheses, a non-null `!`, `as T`,
//! `satisfies T`), a receiver chain (`ns.score(1)`, `new Calc().total(1)`)
//! and a read of the changed field (`score(1).retries`). Any other expression
//! around the owner reads a relation, not the value.

use super::classifier::{balanced_close_offset, ts_mask_literals_and_comments};

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// `true` when the exact assertion's `actual` expression names the owner but
/// is not the owner value under the whitelist above. An expression that does
/// not name the owner is left to the other guards (`false`).
pub(super) fn exact_actual_is_lossy_around_owner(
    actual: &str,
    owner_names: &[&str],
    changed_keys: &[&str],
) -> bool {
    let masked = ts_mask_literals_and_comments(actual);
    let core = strip_value_preserving(masked.trim());
    let mut names_owner = false;
    for name in owner_names {
        for at in occurrences(core, name) {
            names_owner = true;
            if owner_reference_is_whole(core, at, name.len(), changed_keys) {
                return false;
            }
        }
    }
    names_owner
}

/// Property names the changed line can move: the changed fields when the
/// shape is known, else the keys of an object literal on the line
/// (`{ retries: n + 1 }`, shorthand `{ retries }`). `length` is also a name the
/// edit can move when the line computes its value (`return id.slice(1)`), but
/// not when it swaps one string or array literal for another (`return "ab"` to
/// `return "cd"`), which commonly keeps the length; whether such a swap keeps
/// it is the literal-collapse guard's judgment (#17980), so here it is no
/// witness.
pub(super) fn changed_property_names(
    line_text: &str,
    changed_fields: &[super::probe_shape::TypeScriptChangedField],
) -> Vec<String> {
    let mut keys: Vec<String> = if changed_fields.is_empty() {
        literal_keys(line_text)
    } else {
        changed_fields.iter().map(|f| f.key.clone()).collect()
    };
    if line_computes_a_length(line_text) {
        keys.push("length".to_string());
    }
    if constructs_an_instance(line_text) {
        keys.push(ANY_FIELD.to_string());
    }
    keys
}

/// Marker key: the changed line builds a class instance, whose constructor
/// parameters become fields this reader does not resolve, so a read of any
/// field but a size-like one is credited (`new Temperature(x).celsius`).
const ANY_FIELD: &str = "*";

/// `new Temperature(...)` on the changed line.
fn constructs_an_instance(line_text: &str) -> bool {
    let masked = ts_mask_literals_and_comments(line_text);
    masked.match_indices("new ").any(|(at, _)| {
        let before = masked.get(..at).and_then(|s| s.chars().next_back());
        !before.is_some_and(is_ident_char)
            && masked[at + 4..]
                .trim_start()
                .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
    })
}

/// The changed line calls a method whose result length is the point of the
/// call (`id.slice(1)`). Anything else (a literal swap, `padStart`, a ternary)
/// may keep the length, so `.length` is no witness there (fail closed).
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

fn literal_keys(line_text: &str) -> Vec<String> {
    let masked = ts_mask_literals_and_comments(line_text);
    let Some(open) = masked.find('{') else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    let mut word = String::new();
    let mut flush = |word: &mut String, next: char| {
        if !word.is_empty() && matches!(next, ':' | ',' | '}') {
            keys.push(std::mem::take(word));
        } else {
            word.clear();
        }
    };
    let rest = &masked[open + 1..];
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if is_ident_char(c) {
            word.push(c);
        } else if c.is_whitespace() {
            if let Some(&next) = chars.peek()
                && !next.is_whitespace()
            {
                flush(&mut word, next);
            }
        } else {
            flush(&mut word, c);
        }
    }
    keys
}

/// The statement a local initializer spans, read from the text after its `=`:
/// to a `;` or an unbracketed newline that does not continue the expression
/// (a trailing or leading operator, `.`, `,`, `?`, `:`). `complete` is `false`
/// when the text ends inside open brackets or the masking could not be
/// aligned to the source, so the caller fails closed.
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

/// The same judgment for a local initializer read by [`initializer_extent`].
/// An initializer the reader could not close is not judged value-preserving.
/// A property read earns credit only through the field-credit rule, which
/// has the changed field; an alias carries no changed field, so none does.
pub(super) fn initializer_is_lossy_around_owner(
    rhs: &str,
    complete: bool,
    owner_names: &[&str],
) -> bool {
    if exact_actual_is_lossy_around_owner(rhs, owner_names, &[]) {
        return true;
    }
    if complete {
        return false;
    }
    let masked = ts_mask_literals_and_comments(rhs);
    owner_names
        .iter()
        .any(|name| !occurrences(&masked, name).is_empty())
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

/// Peel `await`, parentheses, a trailing non-null `!`, and a trailing
/// `as T` / `satisfies T` with a simple type, until none applies.
fn strip_value_preserving(text: &str) -> &str {
    let mut text = text.trim();
    loop {
        let next = strip_await(text)
            .or_else(|| strip_outer_parens(text))
            .or_else(|| strip_non_null(text))
            .or_else(|| strip_type_assertion(text))
            .or_else(|| strip_lossless_wrapper(text));
        match next {
            Some(rest) => text = rest.trim(),
            None => return text,
        }
    }
}

/// `[...x]`, `Array.from(x)` and `JSON.stringify(x)` keep every element or
/// field of `x`, so a whole-value comparison of them still reads the value.
fn strip_lossless_wrapper(text: &str) -> Option<&str> {
    if let Some(inner) = text.strip_prefix("[...").and_then(|r| r.strip_suffix(']')) {
        return Some(inner);
    }
    for callee in ["Array.from(", "JSON.stringify("] {
        if let Some(inner) = text.strip_prefix(callee) {
            let close = balanced_close_offset(inner)?;
            let args = &inner[..close];
            // One argument only: a replacer, a space or a map fn drops data.
            let one_argument = args_have_no_top_comma(args);
            if inner.get(close + 1..)?.trim().is_empty() && one_argument {
                return Some(args);
            }
        }
    }
    None
}

fn args_have_no_top_comma(args: &str) -> bool {
    let mut depth = 0usize;
    for c in args.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return false,
            _ => {}
        }
    }
    true
}

fn strip_await(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("await")?;
    rest.starts_with(char::is_whitespace).then_some(rest)
}

fn strip_outer_parens(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('(')?;
    let close = balanced_close_offset(inner)?;
    (inner.get(close + 1..)?.trim().is_empty()).then(|| &inner[..close])
}

fn strip_non_null(text: &str) -> Option<&str> {
    let rest = text.strip_suffix('!')?;
    // `a !== b` has no trailing `!`; a trailing `!` is a non-null assertion.
    Some(rest)
}

fn strip_type_assertion(text: &str) -> Option<&str> {
    for keyword in [" as ", " satisfies "] {
        if let Some(at) = text.rfind(keyword) {
            let ty = text[at + keyword.len()..].trim();
            if is_simple_type(ty) {
                return Some(&text[..at]);
            }
        }
    }
    None
}

/// `number`, `Foo.Bar`, `string[]`, `Array<number>`, `const`: no operators,
/// calls or spaces outside one balanced `<...>`.
fn is_simple_type(ty: &str) -> bool {
    let mut angle = 0usize;
    for c in ty.chars() {
        match c {
            '<' => angle += 1,
            '>' => {
                if angle == 0 {
                    return false;
                }
                angle -= 1;
            }
            '[' | ']' | '.' => {}
            ',' | ' ' if angle > 0 => {}
            c if is_ident_char(c) => {}
            _ => return false,
        }
    }
    angle == 0 && !ty.is_empty()
}

/// `true` when the owner reference at `at` (an identifier of `len` bytes) is,
/// with its call, the whole expression: only a receiver chain before it and
/// at most a read of the changed field after it.
fn owner_reference_is_whole(core: &str, at: usize, len: usize, changed_keys: &[&str]) -> bool {
    let (Some(prefix), Some(rest)) = (core.get(..at), core.get(at + len..)) else {
        return false;
    };
    receiver_chain_only(prefix) && property_chain_only(skip_call(rest), changed_keys)
}

/// The text after an optional `<T>` argument list and one `(...)` call.
fn skip_call(rest: &str) -> &str {
    let mut rest = rest.trim_start();
    if let Some(after_lt) = rest.strip_prefix('<') {
        let mut depth = 1usize;
        let mut end = None;
        for (offset, c) in after_lt.char_indices() {
            match c {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        match end {
            Some(end) if after_lt[end + 1..].trim_start().starts_with('(') => {
                rest = after_lt[end + 1..].trim_start();
            }
            // `score < limit` is a comparison, not type arguments.
            _ => return rest,
        }
    }
    match rest.strip_prefix('(') {
        Some(inner) => balanced_close_offset(inner)
            .and_then(|close| inner.get(close + 1..))
            .unwrap_or("!unbalanced"),
        None => rest,
    }
}

/// Before the owner: nothing, or `a.b(...).new C(...).` style receivers.
fn receiver_chain_only(prefix: &str) -> bool {
    let prefix = prefix.trim();
    if prefix.is_empty() {
        return true;
    }
    // Remove balanced `(...)` groups (constructor or call arguments).
    let mut flat = String::new();
    let mut rest = prefix;
    while let Some(open) = rest.find('(') {
        flat.push_str(&rest[..open]);
        let inner = &rest[open + 1..];
        let Some(close) = balanced_close_offset(inner) else {
            return false;
        };
        rest = &inner[close + 1..];
    }
    flat.push_str(rest);
    let Some(chain) = flat.trim_end().strip_suffix('.') else {
        return false;
    };
    let chain = chain.trim_end().trim_end_matches(['?', '!']);
    chain.split('.').all(|segment| {
        let segment = segment.trim().trim_end_matches(['?', '!']).trim();
        let segment = segment
            .strip_prefix("new")
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map_or(segment, str::trim);
        !segment.is_empty() && segment.chars().all(is_ident_char) && !is_operator_word(segment)
    })
}

fn is_operator_word(word: &str) -> bool {
    matches!(
        word,
        "typeof" | "void" | "delete" | "in" | "of" | "instanceof" | "return" | "yield"
    )
}

/// After the owner call: nothing, a non-null `!`, or one `.name` read of the
/// changed field of the returned literal (`score(1).retries` while the edit
/// moves `retries`). Any other property read (`.length` of a string or array
/// whose length the edit keeps) or a deeper chain reads a projection.
fn property_chain_only(suffix: &str, changed_keys: &[&str]) -> bool {
    let rest = suffix.trim();
    if rest.is_empty() {
        return true;
    }
    let Some(after) = rest
        .strip_prefix("?.")
        .or_else(|| rest.strip_prefix("!."))
        .or_else(|| rest.strip_prefix('.'))
    else {
        return false;
    };
    let after = after.trim_start();
    let end = after
        .find(|c: char| !is_ident_char(c))
        .unwrap_or(after.len());
    let name = &after[..end];
    let credited = changed_keys.contains(&name)
        || (changed_keys.contains(&ANY_FIELD) && !matches!(name, "length" | "size"));
    !name.is_empty() && credited && after[end..].trim().is_empty()
}

#[cfg(test)]
mod tests {
    fn lossy(actual: &str, owners: &[&str]) -> bool {
        super::exact_actual_is_lossy_around_owner(actual, owners, &["retries"])
    }

    #[test]
    fn whitelisted_value_forms_are_not_lossy() {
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
            "score",
            "score(h(1) > 2)",
            "[...score(1)]",
            "Array.from(score(1))",
            "JSON.stringify(score(1))",
        ] {
            assert!(!lossy(actual, &["score"]), "{actual}");
        }
    }

    #[test]
    fn lossy_projections_around_the_owner_are_lossy() {
        for actual in [
            "score(1) > 0",
            "score(1) === 2",
            "Math.sign(score(1))",
            "String(score(1)).length",
            "Number(score(1))",
            "typeof score(1)",
            "typeof score",
            "!score(1)",
            "-score(1)",
            "score(1) % 2",
            "score(1) ? 1 : 0",
            "score(1)[0]",
            "score(1).toString()",
            "score(1) as number > 0",
            "[1, 2].includes(score(1))",
            "score(1) + score(2)",
            "JSON.stringify(score(1), null, 2).length",
            "Array.from(score(1), (x) => x > 0)",
            "score(1).length",
            "score(1)?.length",
            "score(1)!.length",
            "score(1).other",
            "score(1).retries.length",
        ] {
            assert!(lossy(actual, &["score"]), "{actual}");
        }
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
        assert!(lossy_init(" foo(score(1),\n 2); expect(ok)"));
        assert!(lossy_init(" score(1).length;"));
        assert!(lossy_init(" score(1\n"));
        assert!(!lossy_init(" await score(1)\n expect(ok)"));
        assert!(!lossy_init(" score(1);"));
        assert_eq!(extent(" 1\n expect(a)").0, " 1");
    }

    #[test]
    fn length_is_a_changed_name_only_for_a_computed_return() {
        let names = |line: &str| super::changed_property_names(line, &[]);
        assert!(names("  return id.slice(1)").contains(&"length".to_string()));
        assert!(!names("  return \"cd\";").contains(&"length".to_string()));
        assert!(!names("  return [3, 4];").contains(&"length".to_string()));
        assert!(!names("  return String(n + 1).padStart(2);").contains(&"length".to_string()));
        assert!(!names("  return n > 0 ? a : b;").contains(&"length".to_string()));
        assert!(names("  return { retries: 2, v }").contains(&"retries".to_string()));
        assert!(names("  return new Temperature(f / 10);").contains(&"*".to_string()));
        assert!(!names("  return n + 2;").contains(&"*".to_string()));
    }

    #[test]
    fn an_expression_without_the_owner_is_left_to_other_guards() {
        assert!(!lossy("other(1) > 0", &["score"]));
        assert!(!lossy("'score(1) > 0'", &["score"]));
    }
}
