//! #18185: an exact assertion earns exact credit for the owner's value only
//! when its actual expression IS that value.
//!
//! `assert.strictEqual(score(1) > 0, true)`, `Math.sign(score(1))` and
//! `String(score(1)).length` all name the owner call, but each projects it to
//! a value several results share, so the test passes on the old and the new
//! behavior. The credit is a whitelist: the owner call itself, behind
//! value-preserving wrappers (`await`, parentheses, a non-null `!`, `as T`,
//! `satisfies T`), a receiver chain (`ns.score(1)`, `new Calc().total(1)`)
//! and a plain property read (`score(1).retries`). Any other expression
//! around the owner reads a relation, not the value.

use super::classifier::{balanced_close_offset, ts_mask_literals_and_comments};

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// `true` when the exact assertion's `actual` expression names the owner but
/// is not the owner value under the whitelist above. An expression that does
/// not name the owner is left to the other guards (`false`).
pub(super) fn exact_actual_is_lossy_around_owner(actual: &str, owner_names: &[&str]) -> bool {
    let masked = ts_mask_literals_and_comments(actual);
    let core = strip_value_preserving(masked.trim());
    let mut names_owner = false;
    for name in owner_names {
        for at in occurrences(core, name) {
            names_owner = true;
            if owner_reference_is_whole(core, at, name.len()) {
                return false;
            }
        }
    }
    names_owner
}

/// The same judgment for a one-line local initializer. A statement the line
/// split cut mid-expression (unbalanced brackets) is not judged here.
pub(super) fn initializer_is_lossy_around_owner(rhs: &str, owner_names: &[&str]) -> bool {
    let masked = ts_mask_literals_and_comments(rhs);
    let mut depth = 0i32;
    for c in masked.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return false;
        }
    }
    depth == 0 && exact_actual_is_lossy_around_owner(rhs, owner_names)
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
/// only a plain property chain after it.
fn owner_reference_is_whole(core: &str, at: usize, len: usize) -> bool {
    let (Some(prefix), Some(rest)) = (core.get(..at), core.get(at + len..)) else {
        return false;
    };
    receiver_chain_only(prefix) && property_chain_only(skip_call(rest))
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

/// After the owner call: nothing, a non-null `!`, or `.name` reads of a plain
/// property (`.length` included: whether it collapses the old and new value
/// is the #17980 literal-collapse guard's judgment).
fn property_chain_only(suffix: &str) -> bool {
    let mut rest = suffix.trim();
    loop {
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
        if name.is_empty() {
            return false;
        }
        rest = after[end..].trim_start();
        // A call or index on the property is a projection, not a read.
        if rest.starts_with('(') || rest.starts_with('[') {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::exact_actual_is_lossy_around_owner as lossy;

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
            "score(1)?.a.b",
            "score(1).length",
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
        ] {
            assert!(lossy(actual, &["score"]), "{actual}");
        }
    }

    #[test]
    fn an_initializer_is_judged_only_when_balanced() {
        use super::initializer_is_lossy_around_owner as init;
        assert!(init(" score(1) > 0", &["score"]));
        assert!(!init(" await score(1)", &["score"]));
        assert!(!init(" score(", &["score"]));
    }

    #[test]
    fn an_expression_without_the_owner_is_left_to_other_guards() {
        assert!(!lossy("other(1) > 0", &["score"]));
        assert!(!lossy("'score(1) > 0'", &["score"]));
    }
}
