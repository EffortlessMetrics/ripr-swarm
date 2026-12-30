//! Bounded literal-driven `match` transfer (#3296, the match-arm arm
//! of the #3215 helper-evidence slice).
//!
//! A match helper has the exact shape the corpus pins:
//!
//! ```text
//! match <exact scrutinee> {
//!     "literal" => "value",
//!     _ => "value",
//! }
//! ```
//!
//! as the whole helper body (a tail expression). When the scrutinee
//! resolves exactly (#3295 facts) to a string or a char and every
//! arm's pattern is `_` or one or more `|`-joined literals of that same
//! type (an escape decodes through the shared #3295 literal parser) and
//! every arm's value is a plain string literal or one nested direct
//! call to a unique helper, the evaluator returns the first arm whose
//! literal equals the scrutinee — source order is authoritative,
//! exactly like the Rust match. A
//! nested call resolves through the shared bounded context (the
//! #3296 recursive row): distinct `(helper, bound inputs)` states
//! unroll within the explicit hop bound, while a repeated state (a
//! true cycle) or the bound itself refuses. An arm may carry a `if
//! <expr>` guard: exactly resolvable guards (one comparison over the
//! shared #3295 operands) are evaluated over the exact inputs and the
//! arm is selected only when the comparison holds. Anything else — an
//! unevaluable guard (chained, method-call or otherwise non-comparison
//! shape), a computed value, a bare-identifier pattern, a range or path
//! pattern, a pattern whose type differs from the scrutinee's, any
//! statement after the closing brace — refuses the whole shape and
//! returns `None`; the caller's
//! existing limitation wording stays the disclosure.

use super::helper_transfer::HelperEval;
use super::value_transfer::{EvalOutcome, ExactInputs, TypedValue, evaluate_initializer};
use crate::analysis::language::mask_rust_comments_and_strings;

/// The parsed match body: the exact scrutinee expression and the
/// literal arms in source order.
struct MatchShape {
    scrutinee: String,
    arms: Vec<MatchArm>,
}

/// An arm's value: a plain string literal, or one nested direct call
/// to a unique helper (`label_of("a")`) resolved through the shared
/// bounded context (#3296 recursive row).
enum MatchValue {
    Literal(String),
    Call(String),
}

struct MatchArm {
    /// `None` is the `_` wildcard arm; `Some(literals)` is one literal
    /// pattern or the `|`-joined alternatives, each an exact string or
    /// char. A wildcard still respects source order.
    pattern: Option<Vec<TypedValue>>,
    /// A `if <expr>` guard: the arm is selected only when the pattern
    /// matches AND the guard evaluates to `true` over the exact inputs.
    /// `None` is an unguarded arm.
    guard: Option<String>,
    /// A bare lowercase binding pattern (`other => ..`), read as a
    /// catch-all only when the file shows the name is not a constant, a
    /// static or another item (#10680, RIPR-SPEC-0164#4). `pattern` is
    /// `None` for it.
    binding: Option<String>,
    value: MatchValue,
}

/// Evaluate a match helper's return over its exact inputs, when the
/// helper body is one literal `match` tail expression.
pub(crate) fn match_return_value(
    helper: &crate::analysis::facts::FunctionSummary,
    inputs: &ExactInputs,
    eval: &HelperEval<'_>,
) -> Option<TypedValue> {
    let shape = MatchShape::parse(&helper.body)?;
    let subject = match evaluate_initializer(&shape.scrutinee, inputs) {
        EvalOutcome::Exact {
            value: value @ (TypedValue::Str(_) | TypedValue::Char(_)),
            ..
        } => value,
        _ => return None,
    };
    for arm in &shape.arms {
        let selected = match &arm.pattern {
            None => {
                // A binding that may be a constant or another item could
                // select only some scrutinees: refuse the whole match.
                if arm
                    .binding
                    .as_deref()
                    .is_some_and(|name| binding_may_name_item(name, helper, eval))
                {
                    return None;
                }
                true
            }
            Some(literals) => {
                // A literal of the other type would not compile against
                // this scrutinee; refuse rather than guess a mismatch.
                if literals.iter().any(|literal| {
                    std::mem::discriminant(literal) != std::mem::discriminant(&subject)
                }) {
                    return None;
                }
                literals.contains(&subject)
            }
        };
        if !selected {
            continue;
        }
        // A guard must evaluate exactly: an unresolvable guard could
        // select a different arm, so the whole match refuses rather
        // than guess (the all-or-nothing Required shape).
        if let Some(guard) = &arm.guard {
            match evaluate_guard(guard, inputs) {
                Some(true) => {}
                Some(false) => continue,
                None => return None,
            }
        }
        return match &arm.value {
            MatchValue::Literal(value) => Some(TypedValue::Str(value.clone())),
            MatchValue::Call(call) => super::helper_transfer::nested_call_value(call, inputs, eval),
        };
    }
    // No arm matched and no wildcard was reached.
    None
}

impl MatchShape {
    /// Parse the match shape from raw function-body text. Returns
    /// `None` for any other body — including let-chains, statements
    /// after the match, or a match that is not the tail expression —
    /// so the other helper evaluators keep their own authority.
    fn parse(body: &str) -> Option<MatchShape> {
        let masked = mask_rust_comments_and_strings(body);
        let raw_lines: Vec<&str> = body.lines().collect();
        let masked_lines: Vec<&str> = masked.lines().collect();
        if raw_lines.len() != masked_lines.len() {
            return None;
        }
        let mut scrutinee: Option<String> = None;
        let mut arms: Vec<MatchArm> = Vec::new();
        let mut saw_match_close = false;
        for (raw_line, masked_line) in raw_lines.iter().zip(masked_lines.iter()) {
            let raw = raw_line.trim();
            let trimmed = masked_line.trim();
            if trimmed.starts_with('#')
                || trimmed.starts_with("pub ")
                || trimmed.starts_with("pub(")
                || trimmed.starts_with("fn ")
                || trimmed.starts_with("async ")
                || trimmed.starts_with("const ")
                || trimmed.starts_with("unsafe ")
                || trimmed.is_empty()
            {
                continue;
            }
            if saw_match_close {
                // Only the function's closing brace may follow the
                // match; the match is the tail expression.
                if trimmed != "}" {
                    return None;
                }
                continue;
            }
            if scrutinee.is_none() {
                // `match <scrutinee> {` — the structure check uses the
                // masked line, the scrutinee text the raw line
                // (masking erases string literals, and a literal or
                // family scrutinee is supported through #3295).
                if !trimmed.starts_with("match ") || !trimmed.ends_with('{') {
                    return None;
                }
                let rest = raw.strip_prefix("match ")?.strip_suffix('{')?;
                scrutinee = Some(rest.trim().to_string());
                continue;
            }
            if trimmed == "}" {
                saw_match_close = true;
                continue;
            }
            if let Some(arm) = parse_arm(raw) {
                arms.push(arm);
                continue;
            }
            // Any other line inside the match is an unsupported edge.
            return None;
        }
        if !saw_match_close || arms.is_empty() {
            return None;
        }
        Some(MatchShape {
            scrutinee: scrutinee?,
            arms,
        })
    }
}

/// `"literal" => "value",` — the pattern is `_` or `|`-joined string or
/// char literals, optionally with an `if <expr>` guard; the value is a
/// plain string literal or one nested direct call (`label_of("a")`) to
/// a unique helper with literal or bound-parameter arguments. Guards,
/// bindings, ranges and paths refuse the arm (and with it the whole
/// helper) unless the guard evaluates exactly over the bound inputs: an
/// unresolved pattern could match anything, and any other value shape
/// is not an exact return the shared authorities can evaluate.
fn parse_arm(line: &str) -> Option<MatchArm> {
    let trimmed = line.trim().trim_end_matches(',').trim();
    let (pattern, value) = trimmed.split_once(" => ")?;
    let (pattern, guard) = split_guard(pattern)?;
    let binding = bare_binding(pattern);
    let pattern = if pattern == "_" || binding.is_some() {
        None
    } else {
        Some(literal_alternatives(pattern)?)
    };
    // The binding holds the scrutinee, so a guard or a value that names it
    // would need that value: only an unguarded arm whose value never
    // mentions the name is read.
    if let Some(name) = &binding
        && (guard.is_some() || mentions_word(value, name))
    {
        return None;
    }
    let value = if let Some(literal) = literal_string(value) {
        MatchValue::Literal(literal)
    } else {
        direct_call(value)?;
        MatchValue::Call(value.to_string())
    };
    Some(MatchArm {
        pattern,
        guard,
        binding,
        value,
    })
}

/// A lone lowercase identifier pattern: `other`, `_rest`. Not `_`, a
/// keyword literal, a path, a `ref`/`mut` binding or a capitalized name
/// (a unit variant or constant by convention).
fn bare_binding(pattern: &str) -> Option<String> {
    let name = pattern.trim();
    let mut characters = name.chars();
    let first = characters.next()?;
    (name != "_"
        && (crate::analysis::starts_value_name(first) || first == '_')
        && name.chars().all(|ch| {
            crate::analysis::name_letter::is_settled_name_letter(ch) && !ch.is_uppercase()
                || ch == '_'
        })
        && !matches!(
            name,
            "true" | "false" | "self" | "ref" | "mut" | "box" | "r#"
        ))
    .then(|| name.to_string())
}

fn mentions_word(text: &str, word: &str) -> bool {
    let masked = mask_rust_comments_and_strings(text);
    masked.match_indices(word).any(|(at, _)| {
        let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
        !masked[..at].chars().next_back().is_some_and(is_word)
            && !masked[at + word.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
    })
}

/// `source` with every inline `#[cfg(test)] mod name { .. }` body blanked
/// (newlines and byte offsets kept), so its imports and items are not read as the helper's
/// scope. Unparseable source is returned as it is.
fn without_test_modules(source: &str) -> String {
    use ra_ap_syntax::AstNode;
    use ra_ap_syntax::ast::{self, HasAttrs};
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return source.to_string();
    };
    let mut blanked = source.to_string();
    for module in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
    {
        let gated = module.attrs().any(|attr| {
            crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(
                &attr.syntax().text().to_string(),
            )
        });
        let Some(body) = module.item_list().filter(|_| gated) else {
            continue;
        };
        let range = body.syntax().text_range();
        let (start, end) = (usize::from(range.start()), usize::from(range.end()));
        if let Some(text) = source.get(start..end) {
            let spaces: String = text
                .chars()
                .flat_map(|ch| {
                    // Keep every byte offset: later ranges index the original.
                    let fill = if ch == '\n' { '\n' } else { ' ' };
                    std::iter::repeat_n(fill, ch.len_utf8())
                })
                .collect();
            blanked.replace_range(start..end, &spaces);
        }
    }
    blanked
}

/// Whether a bare pattern name may be something other than a fresh
/// binding where `helper` is defined: a `const`/`static` of that name or an
/// import that brings it in (including a module glob) in the file or in the
/// helper's own body, a unit struct, enum, function, type or module of that
/// name, or no file text to read. Fails closed.
fn binding_may_name_item(
    name: &str,
    helper: &crate::analysis::facts::FunctionSummary,
    eval: &HelperEval<'_>,
) -> bool {
    use super::arm_selection::may_name_constant;
    let Some(source) = eval.source_of(helper) else {
        return true;
    };
    // A `#[cfg(test)] mod tests { use super::*; }` glob imports into the
    // test module only, never into the helper's scope.
    let source = without_test_modules(&source);
    if may_name_constant(&source, name) || may_name_constant(&helper.body, name) {
        return true;
    }
    let masked = mask_rust_comments_and_strings(&source);
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    // `include!` and item-level macro invocations (a line starting at
    // column 0 with `name!`) can declare a constant this text never shows.
    let item_macro = masked.lines().any(|line| {
        let head = line
            .split(['(', '{', '['])
            .next()
            .unwrap_or_default()
            .trim_end();
        head.ends_with('!')
            && !head.starts_with(char::is_whitespace)
            && head[..head.len() - 1]
                .chars()
                .all(|ch| is_word(ch) || ch == ':')
    });
    if item_macro || masked.contains("include!") || masked.contains("macro_rules!") {
        return true;
    }
    masked.match_indices(name).any(|(at, _)| {
        if masked[..at].chars().next_back().is_some_and(is_word)
            || masked[at + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
        {
            return false;
        }
        let before = masked[..at].trim_end();
        [
            "struct",
            "enum",
            "fn",
            "type",
            "mod",
            "union",
            "trait",
            "macro_rules!",
        ]
        .iter()
        .any(|keyword| {
            before.ends_with(keyword)
                && !before[..before.len() - keyword.len()]
                    .chars()
                    .next_back()
                    .is_some_and(is_word)
        })
    })
}

/// Split an arm's pattern section into the pattern and an optional
/// `if <expr>` guard, honoring quotes: ` if ` inside a string or char
/// literal is content, not a guard introducer. An unterminated literal
/// refuses the arm.
fn split_guard(pattern: &str) -> Option<(&str, Option<String>)> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in pattern.char_indices() {
        match quote {
            Some(open) => {
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == open {
                    quote = None;
                }
            }
            None => match character {
                '"' | '\'' => quote = Some(character),
                // An ` if ` at this space, outside any literal,
                // introduces the guard.
                ' ' if pattern[index..].starts_with(" if ") => {
                    let guard = pattern[index + 4..].trim();
                    if guard.is_empty() {
                        return None;
                    }
                    return Some((pattern[..index].trim(), Some(guard.to_string())));
                }
                ' ' => {}
                _ => {}
            },
        }
    }
    if quote.is_some() {
        return None;
    }
    Some((pattern.trim(), None))
}

/// A guard comparison operator.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GuardCmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Evaluate a match guard over the exact bound inputs. Fail-closed: a
/// single comparison whose operands each evaluate exactly — through
/// the shared #3295 evaluator, or `str::len()` (bytes, as Rust defines
/// it) on an exact string — against a same-typed operand. Anything
/// else (boolean combinators, method calls beyond `len()`, ordering
/// comparisons on strings or chars, mixed types) refuses the whole
/// match rather than guessing.
fn evaluate_guard(guard: &str, inputs: &ExactInputs) -> Option<bool> {
    let guard = strip_outer_parens(guard);
    let (operator, lhs, rhs) = split_comparison(guard)?;
    let lhs = guard_operand(lhs, inputs)?;
    let rhs = guard_operand(rhs, inputs)?;
    compare_guard_operands(&lhs, operator, &rhs)
}

/// Strip balanced parentheses that wrap the whole expression, repeatedly
/// (Rust permits `if (kind.len() > 2)` and doubly wrapped forms). Quotes
/// are honored so a literal `(` stays content. Input whose outer parens
/// do not balance around the whole expression, or whose quotes never
/// close, is returned unchanged so the evaluators refuse it fail-closed.
pub(super) fn strip_outer_parens(text: &str) -> &str {
    let mut text = text.trim();
    loop {
        if !text.starts_with('(') || !text.ends_with(')') {
            return text;
        }
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        let mut escaped = false;
        let mut wraps_whole = false;
        for (index, character) in text.char_indices() {
            match quote {
                Some(open) => {
                    if escaped {
                        escaped = false;
                    } else if character == '\\' {
                        escaped = true;
                    } else if character == open {
                        quote = None;
                    }
                }
                None => match character {
                    '"' | '\'' => quote = Some(character),
                    '(' => depth += 1,
                    ')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            wraps_whole = index == text.len() - 1;
                            break;
                        }
                    }
                    _ => {}
                },
            }
        }
        if !wraps_whole || quote.is_some() {
            return text;
        }
        text = text[1..text.len() - 1].trim();
    }
}

/// Split `<lhs> <op> <rhs>` outside quotes, two-character operators
/// first. Anything but exactly one comparison refuses.
fn split_comparison(guard: &str) -> Option<(GuardCmp, &str, &str)> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let characters: Vec<(usize, char)> = guard.char_indices().collect();
    let mut position = 0;
    while position < characters.len() {
        let (index, character) = characters[position];
        match quote {
            Some(open) => {
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == open {
                    quote = None;
                }
            }
            None => match character {
                '"' | '\'' => quote = Some(character),
                '=' if guard[index..].starts_with("==") => {
                    return Some((GuardCmp::Eq, &guard[..index], &guard[index + 2..]));
                }
                '!' if guard[index..].starts_with("!=") => {
                    return Some((GuardCmp::Ne, &guard[..index], &guard[index + 2..]));
                }
                '<' => {
                    if guard[index..].starts_with("<=") {
                        return Some((GuardCmp::Le, &guard[..index], &guard[index + 2..]));
                    }
                    return Some((GuardCmp::Lt, &guard[..index], &guard[index + 1..]));
                }
                '>' => {
                    if guard[index..].starts_with(">=") {
                        return Some((GuardCmp::Ge, &guard[..index], &guard[index + 2..]));
                    }
                    return Some((GuardCmp::Gt, &guard[..index], &guard[index + 1..]));
                }
                _ => {}
            },
        }
        position += 1;
    }
    None
}

/// Evaluate one guard operand: the shared #3295 evaluator over strings,
/// chars, booleans and plain decimals, plus `str::len()` (Rust's byte
/// length) on an exact string. Every other shape refuses.
fn guard_operand(text: &str, inputs: &ExactInputs) -> Option<TypedValue> {
    let text = strip_outer_parens(text);
    if let Some(receiver) = text.strip_suffix(".len()") {
        return match evaluate_initializer(receiver.trim(), inputs) {
            EvalOutcome::Exact {
                value: TypedValue::Str(string),
                ..
            } => Some(TypedValue::Index(string.len())),
            _ => None,
        };
    }
    match evaluate_initializer(text, inputs) {
        EvalOutcome::Exact {
            value:
                value @ (TypedValue::Str(_)
                | TypedValue::Char(_)
                | TypedValue::Bool(_)
                | TypedValue::Index(_)),
            ..
        } => Some(value),
        _ => None,
    }
}

/// Compare two exactly-evaluated guard operands. Ordering comparisons
/// are exact only for indices; equality is exact for every scalar the
/// operands evaluate to. Mixed or wider types refuse.
fn compare_guard_operands(lhs: &TypedValue, operator: GuardCmp, rhs: &TypedValue) -> Option<bool> {
    use TypedValue::{Bool, Char, Index, Str};
    let equality_only = |equal: bool| -> Option<bool> {
        match operator {
            GuardCmp::Eq => Some(equal),
            GuardCmp::Ne => Some(!equal),
            _ => None,
        }
    };
    match (lhs, rhs) {
        (Index(a), Index(b)) => Some(match operator {
            GuardCmp::Eq => a == b,
            GuardCmp::Ne => a != b,
            GuardCmp::Lt => a < b,
            GuardCmp::Le => a <= b,
            GuardCmp::Gt => a > b,
            GuardCmp::Ge => a >= b,
        }),
        (Str(a), Str(b)) => equality_only(a == b),
        (Char(a), Char(b)) => equality_only(a == b),
        (Bool(a), Bool(b)) => equality_only(a == b),
        _ => None,
    }
}

/// A single direct-call shape: `name(args)` with an identifier callee
/// and a balanced argument list. Full resolution (uniqueness,
/// splittability, binding) happens in the shared nested-call
/// authority, which refuses anything unsupported.
fn direct_call(text: &str) -> Option<()> {
    let trimmed = text.trim();
    let name = trimmed.split('(').next()?;
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
        || !trimmed.contains('(')
        || !trimmed.ends_with(')')
    {
        return None;
    }
    Some(())
}

/// One literal pattern or `|`-joined alternatives, each evaluated
/// through the shared #3295 literal parser so an escape decodes exactly
/// as it does in the caller's argument. A guard, a binding, a range or
/// a path does not evaluate to a string or char and refuses the arm.
fn literal_alternatives(pattern: &str) -> Option<Vec<TypedValue>> {
    let mut literals = Vec::new();
    for alternative in split_alternatives(pattern)? {
        // The shared parser only strips the outer quotes, so `"a"..="z"`
        // must be rejected here as a range, not read as one string.
        if !is_single_literal(alternative) {
            return None;
        }
        match evaluate_initializer(alternative, &ExactInputs::new()) {
            EvalOutcome::Exact {
                value: value @ (TypedValue::Str(_) | TypedValue::Char(_)),
                ..
            } => literals.push(value),
            _ => return None,
        }
    }
    Some(literals)
}

/// True when `text` is exactly one quoted literal: the first unescaped
/// closing quote is the last character.
pub(super) fn is_single_literal(text: &str) -> bool {
    let mut characters = text.char_indices();
    let Some((_, open)) = characters.next() else {
        return false;
    };
    if open != '"' && open != '\'' {
        return false;
    }
    let mut escaped = false;
    for (index, character) in characters {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == open {
            return index + character.len_utf8() == text.len();
        }
    }
    false
}

/// Split a pattern on `|` outside string and char literals. An
/// unterminated literal refuses the pattern.
fn split_alternatives(pattern: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in pattern.char_indices() {
        match quote {
            Some(open) => {
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == open {
                    quote = None;
                }
            }
            None => match character {
                '"' | '\'' => quote = Some(character),
                '|' => {
                    parts.push(pattern[start..index].trim());
                    start = index + 1;
                }
                _ => {}
            },
        }
    }
    if quote.is_some() {
        return None;
    }
    parts.push(pattern[start..].trim());
    Some(parts)
}

/// A plain string literal: non-empty, no quote, backslash, apostrophe,
/// or newline inside — the same conservative literal rule the scanner
/// states use.
fn literal_string(text: &str) -> Option<String> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    if !inner.is_empty() && !inner.contains(['"', '\\', '\'', '\n']) {
        Some(inner.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
