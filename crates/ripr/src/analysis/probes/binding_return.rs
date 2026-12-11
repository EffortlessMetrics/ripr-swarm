//! Changed `let` binding to returned-expression relation (RIPR-SPEC-0357).
//!
//! A rewrite of `let end = sku.find('-').unwrap_or(sku.len());` is not a
//! predicate and not the returned expression, so the changed line has no
//! probe family of its own. When the binding reaches the function's tail
//! expression unchanged, this relation names that flow so the finding can say
//! what the unresolved edge is. It never retargets the probe and never adds
//! credit: the probe stays on the changed line and keeps its
//! `static_unknown` reading.
//!
//! Fail-closed shape: the changed `let` and the tail both sit directly in the
//! function body block, no statement between them mentions the binding, and
//! none returns early or uses `?`. Any doubt yields `None`.

use crate::analysis::language::mask_rust_comments_and_strings;

use super::binding_predicate::{masked_brace_delta, masked_paren_delta};

/// How the binding reaches the returned expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReturnFlowKind {
    /// The tail is the binding itself.
    Whole,
    /// The tail slices a value with the binding as a range bound
    /// (`&text[..end]`, `text.get_unchecked(..end)`).
    RangeBound,
    /// The tail is a tuple literal and the binding is exactly one of its
    /// elements, which no other element mentions (#17430): `(high, low)`.
    TupleElement,
}

impl ReturnFlowKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Whole => "whole binding",
            Self::RangeBound => "range bound",
            Self::TupleElement => "tuple element",
        }
    }
}

/// One `changed_binding -> returned_expression` flow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangedBindingReturnFlow {
    pub(crate) binding: String,
    /// The changed initializer text (the `…` of `let ident = …;`).
    pub(crate) initializer: String,
    /// The trimmed tail expression text.
    pub(crate) return_expression: String,
    /// Absolute (new-file) line of the tail expression.
    pub(crate) return_line: usize,
    pub(crate) kind: ReturnFlowKind,
}

/// Resolve the return flow for a changed `let` line against its owning
/// function body. `body_start_line` is the function's absolute start line and
/// `changed_line` the changed declaration's absolute line.
pub(crate) fn resolve_changed_binding_return(
    binding: &str,
    initializer: &str,
    body: &str,
    body_start_line: usize,
    changed_line: usize,
) -> Option<ChangedBindingReturnFlow> {
    let changed_offset = changed_line.checked_sub(body_start_line)?;
    let masked = mask_rust_comments_and_strings(body);
    let lines: Vec<&str> = masked.lines().collect();
    if changed_offset >= lines.len() {
        return None;
    }
    let changed_text = lines.get(changed_offset)?.trim_start();
    if !changed_text.starts_with("let ") || !contains_token(changed_text, binding) {
        return None;
    }
    // The signature may span lines; the body block is the first brace the
    // scan opens, and the changed `let` must sit directly inside it.
    let mut depth = 0isize;
    let mut body_depth_before_let = None;
    for (offset, line) in lines.iter().enumerate() {
        if offset == changed_offset {
            body_depth_before_let = Some(depth);
        }
        if masked_paren_delta(line) != 0 && offset > changed_offset {
            // A statement running over several lines is not modeled.
            return None;
        }
        depth = depth.saturating_add(masked_brace_delta(line));
    }
    // After the whole body the depth is back to zero; the let is directly in
    // the function block when exactly one brace (the function's) is open.
    if body_depth_before_let != Some(1) || depth != 0 {
        return None;
    }
    let mut running = 1isize;
    let mut statements: Vec<(usize, &str)> = Vec::new();
    for (offset, line) in lines.iter().enumerate().skip(changed_offset + 1) {
        let trimmed = line.trim();
        let before = running;
        running = running.saturating_add(masked_brace_delta(line));
        if trimmed.is_empty() {
            continue;
        }
        if before == 1 && running == 0 && trimmed == "}" {
            break;
        }
        if mentions_early_exit(trimmed) {
            return None;
        }
        statements.push((offset, trimmed));
    }
    let (tail_offset, tail_text) = statements.last().copied()?;
    // A tail that continues an unterminated line is a different expression.
    let previous = statements
        .len()
        .checked_sub(2)
        .and_then(|at| statements.get(at))
        .map(|(_, line)| *line);
    if let Some(previous) = previous
        && !(previous.ends_with(';') || previous.ends_with('{') || previous.ends_with('}'))
    {
        return None;
    }
    if previous.is_none() {
        let before_tail = lines.get(changed_offset)?.trim_end();
        if !before_tail.ends_with(';') {
            return None;
        }
    }
    let flow_kind = tail_flow(tail_text, binding)?;
    // No statement between the let and the tail mentions the binding, which
    // also rules out a shadow, a reassignment, a borrow and a capture.
    if statements
        .iter()
        .take(statements.len().saturating_sub(1))
        .any(|(_, line)| contains_token(line, binding))
    {
        return None;
    }
    Some(ChangedBindingReturnFlow {
        binding: binding.to_string(),
        initializer: initializer.to_string(),
        return_expression: tail_text.to_string(),
        return_line: body_start_line + tail_offset,
        kind: flow_kind,
    })
}

/// An initializer with no statement boundary: a `;` inside a literal or
/// comment is data, so the check reads the masked text.
pub(crate) fn is_single_statement(initializer: &str) -> bool {
    !mask_rust_comments_and_strings(initializer).contains(';')
}

fn mentions_early_exit(line: &str) -> bool {
    contains_token(line, "return") || line.contains('?') || contains_token(line, "break")
}

/// Classify a tail expression that is exactly one of the supported flows.
fn tail_flow(tail: &str, binding: &str) -> Option<ReturnFlowKind> {
    let tail = strip_unsafe_wrapper(tail.trim());
    if tail == binding {
        return Some(ReturnFlowKind::Whole);
    }
    let range_bounds = [format!("..{binding}"), format!("{binding}..")];
    if let Some(inner) = tail.strip_prefix('&')
        && let Some((base, rest)) = inner.split_once('[')
        && is_plain_path(base.trim())
        && let Some(range) = rest.strip_suffix(']')
        && range_bounds.iter().any(|bound| range.trim() == bound)
    {
        return Some(ReturnFlowKind::RangeBound);
    }
    if let Some(elements) = tuple_literal_elements(tail)
        && elements
            .iter()
            .filter(|element| **element == binding)
            .count()
            == 1
        && elements
            .iter()
            .all(|element| *element == binding || !contains_token(element, binding))
    {
        return Some(ReturnFlowKind::TupleElement);
    }
    for method in ["get_unchecked", "get"] {
        let marker = format!(".{method}(");
        if let Some((base, rest)) = tail.split_once(marker.as_str())
            && is_plain_path(base.trim())
            && let Some(range) = rest.strip_suffix(')')
            && range_bounds.iter().any(|bound| range.trim() == bound)
        {
            return Some(ReturnFlowKind::RangeBound);
        }
    }
    None
}

/// The trimmed top-level elements of a tuple literal `(a, b, ..)` with two or
/// more elements, read from masked text. A parenthesized single expression,
/// a call `f(a, b)` and an unbalanced group are not tuple literals.
pub(crate) fn tuple_literal_elements(text: &str) -> Option<Vec<&str>> {
    let inner = text.trim().strip_prefix('(')?.strip_suffix(')')?;
    let mut elements = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (at, ch) in inner.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                elements.push(inner.get(start..at)?.trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    let last = inner.get(start..)?.trim();
    if !last.is_empty() {
        elements.push(last);
    }
    (elements.len() >= 2 && elements.iter().all(|element| !element.is_empty())).then_some(elements)
}

fn strip_unsafe_wrapper(tail: &str) -> &str {
    tail.strip_prefix("unsafe")
        .map(str::trim_start)
        .and_then(|rest| rest.strip_prefix('{'))
        .and_then(|rest| rest.trim_end().strip_suffix('}'))
        .map_or(tail, str::trim)
}

fn is_plain_path(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
        && !text.starts_with('.')
        && !text.ends_with('.')
}

fn contains_token(text: &str, token: &str) -> bool {
    text.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .any(|part| part == token)
}

#[cfg(test)]
mod tests;
