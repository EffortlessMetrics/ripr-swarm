//! Bounded literal-driven scanner transitions (#3296, the scanner arm
//! of the #3215 helper-evidence slice).
//!
//! A scanner helper has the exact shape the corpus pins:
//!
//! ```text
//! let mut state = <exact initial state>;
//! for symbol in <exact input>.chars() {
//!     state = match (state, symbol) { <literal arms> };
//! }
//! state
//! ```
//!
//! When the loop's input string and the initial state are both exact
//! (#3295 facts) and every arm's next state is a bare state token — an
//! identifier path (`Scan::Word`) or a plain string literal
//! (`"text"`) — the evaluator unrolls at most [`MAX_SCANNER_STEPS`]
//! transitions and returns the final state as an exact value. Anything
//! else — a data-dependent input, a non-literal arm, a body that
//! mutates other locals, a bound exceeded — stops and returns `None`;
//! the caller's existing limitation wording stays the disclosure.

use super::value_transfer::{ExactInputs, TypedValue};
use crate::analysis::language::{changed_let_binding, mask_rust_comments_and_strings};

/// The configured step bound. A scanner whose exact input exceeds it is
/// a named limitation, never a silently truncated evaluation.
pub(crate) const MAX_SCANNER_STEPS: usize = 32;

/// Evaluate a scanner helper's final state over its exact inputs, when
/// the helper body has the pinned scanner shape.
pub(crate) fn scanner_return_value(
    helper: &crate::analysis::facts::FunctionSummary,
    inputs: &ExactInputs,
) -> Option<TypedValue> {
    let shape = ScannerShape::parse(&helper.body)?;
    let initial = resolve_state(&shape.initial, inputs)?;
    let symbols = resolve_symbols(&shape.iterable, inputs)?;
    let mut state = initial;
    for (step, symbol) in symbols.iter().enumerate() {
        if step >= MAX_SCANNER_STEPS {
            return None;
        }
        state = transition(&shape.arms, &state, *symbol)?;
    }
    Some(TypedValue::Str(state))
}

/// The parsed scanner body: initial state, exact iterable expression,
/// and the literal transition arms.
struct ScannerShape {
    initial: String,
    iterable: String,
    arms: Vec<TransitionArm>,
}

struct TransitionArm {
    /// `None` is the bare `_` state pattern, the catch-all Rust needs for
    /// an exhaustive match over `&str` states. A quoted `"_"` is a literal
    /// state and stays `Some`.
    state: Option<String>,
    /// `None` is the `_` wildcard arm; `Some(ch)` is an exact char
    /// literal. A quoted `'_'` is a literal underscore, never the
    /// wildcard.
    symbol: Option<char>,
    next: String,
}

impl ScannerShape {
    /// Parse the scanner shape from raw function-body text. Returns
    /// `None` for any other body — including let-chains with extra
    /// mutations, nested loops, or `while` — so the non-scanner helper
    /// evaluator keeps its own authority.
    fn parse(body: &str) -> Option<ScannerShape> {
        let masked = mask_rust_comments_and_strings(body);
        let raw_lines: Vec<&str> = body.lines().collect();
        let masked_lines: Vec<&str> = masked.lines().collect();
        if raw_lines.len() != masked_lines.len() {
            return None;
        }
        let mut initial: Option<String> = None;
        let mut iterable: Option<String> = None;
        let mut arms: Vec<TransitionArm> = Vec::new();
        let mut saw_state_tail = false;
        let mut saw_loop_close = false;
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
            if !saw_state_tail && initial.is_none() {
                // `let mut state = <init>;` — the shape check uses the
                // masked line, the initializer raw text (masking erases
                // string literals, and string states are supported).
                if !trimmed.starts_with("let mut state ") {
                    return None;
                }
                let (binding, init) = changed_let_binding(raw)?;
                if binding != "state" {
                    return None;
                }
                initial = Some(init.to_string());
                continue;
            }
            if iterable.is_none() {
                // `for symbol in <iterable> {` — same masked/raw split.
                let rest = raw.strip_prefix("for symbol in ")?;
                let rest = rest.strip_suffix('{')?;
                iterable = Some(rest.trim().to_string());
                continue;
            }
            if !saw_loop_close && trimmed == "}" {
                saw_loop_close = true;
                continue;
            }
            if saw_state_tail {
                // Only the function's closing brace may follow the tail.
                if trimmed != "}" {
                    return None;
                }
                continue;
            }
            if saw_loop_close {
                if trimmed != "state" {
                    return None;
                }
                saw_state_tail = true;
                continue;
            }
            // Inside the loop: `state = match (state, symbol) {` on one
            // line, then literal arms, then `};`.
            if arms.is_empty() && trimmed.starts_with("state = match (state, symbol) {") {
                continue;
            }
            if trimmed == "};" {
                continue;
            }
            if let Some(arm) = parse_arm(raw) {
                arms.push(arm);
                continue;
            }
            // Any other line inside the loop is an unsupported edge.
            return None;
        }
        if !saw_state_tail || !saw_loop_close {
            return None;
        }
        if arms.is_empty() {
            return None;
        }
        Some(ScannerShape {
            initial: initial?,
            iterable: iterable?,
            arms,
        })
    }
}

/// `("text", 'symbol') => "next",` or `(Scan::Text, 's') => Scan::Word,`
/// — the state patterns and next states are qualified paths or plain
/// string literals; the symbol is a char literal or `_`.
fn parse_arm(line: &str) -> Option<TransitionArm> {
    let trimmed = line.trim().trim_end_matches(',').trim();
    let stripped = trimmed.strip_prefix('(')?;
    let (patterns, next) = stripped.split_once(") => ")?;
    let mut parts = patterns.splitn(2, ',');
    let raw_state = parts.next()?.trim();
    // A bare `_` state pattern is the catch-all Rust requires for an
    // exhaustive match over `&str` states; it matches any current
    // state, in source order like every other arm.
    let state = if raw_state == "_" {
        None
    } else {
        Some(normalize_state_token(raw_state)?)
    };
    let raw_symbol = parts.next()?.trim();
    let symbol = if raw_symbol == "_" {
        None
    } else {
        // A plain one-character literal only: an escape sequence
        // (`'\n'`, `'\''`) fails closed instead of aliasing another
        // symbol, and a quoted `'_'` stays a literal underscore.
        let inner = raw_symbol.strip_prefix('\'')?.strip_suffix('\'')?;
        let mut chars = inner.chars();
        let ch = chars.next()?;
        if ch == '\\' || chars.next().is_some() {
            return None;
        }
        Some(ch)
    };
    let next = normalize_state_token(next)?;
    Some(TransitionArm {
        state,
        symbol,
        next,
    })
}

/// A state token: a plain string literal (`"text"`) or a
/// path-qualified identifier (`Scan::Word`). A bare single-segment
/// identifier is refused — in a pattern, value, or initializer
/// position it may be a variable or a binding, and treating its text
/// as a state would invent evidence (the token-coincidence family);
/// the initializer position resolves variables through the exact
/// inputs first instead.
fn normalize_state_token(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if let Some(inner) = trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        if !inner.is_empty() && !inner.contains(['"', '\\', '\'', '\n']) {
            return Some(inner.to_string());
        }
        return None;
    }
    if trimmed.contains("::")
        && trimmed.chars().all(|ch| {
            crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_' || ch == ':'
        })
    {
        return Some(trimmed.to_string());
    }
    None
}

/// Resolve the initial state. A bare identifier is a variable first
/// (Rust semantics: a bound input resolves before any literal reading
/// of the same text — the token-coincidence guard), then a state
/// token: a plain string literal or an identifier path. An evaluated
/// input must itself be a valid plain string state.
fn resolve_state(initial: &str, inputs: &ExactInputs) -> Option<String> {
    match super::value_transfer::evaluate_initializer(initial, inputs) {
        super::value_transfer::EvalOutcome::Exact { value, .. } => match value {
            TypedValue::Str(state) => normalize_state_token(&format!("\"{state}\"")),
            _ => None,
        },
        _ => normalize_state_token(initial),
    }
}

/// The iterable must reduce to an exact sequence of symbols: a #3295
/// char sequence (`<input>.chars()`) or string.
fn resolve_symbols(iterable: &str, inputs: &ExactInputs) -> Option<Vec<char>> {
    match super::value_transfer::evaluate_initializer(iterable, inputs) {
        super::value_transfer::EvalOutcome::Exact { value, .. } => match value {
            TypedValue::CharSeq(symbols) => Some(symbols),
            TypedValue::Str(symbols) => Some(symbols.chars().collect()),
            _ => None,
        },
        _ => None,
    }
}

/// One exact transition, first-match-wins exactly like the Rust match:
/// the first arm whose state pattern equals the current state and whose
/// symbol is the wildcard or the exact literal produces the next state.
/// `next` may be the state binding itself (already normalized away by
/// substituting the current state).
fn transition(arms: &[TransitionArm], state: &str, symbol: char) -> Option<String> {
    for arm in arms {
        if arm
            .state
            .as_deref()
            .is_some_and(|expected| expected != state)
        {
            continue;
        }
        if arm.symbol.is_none_or(|expected| expected == symbol) {
            return Some(arm.next.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod string_state_tests;
