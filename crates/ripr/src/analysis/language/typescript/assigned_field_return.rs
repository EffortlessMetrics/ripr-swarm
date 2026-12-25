//! A changed write to a parameter's field that the owner's return never
//! carries (#17555).
//!
//! ```ts
//! export function addItem(cart: Cart, item: string): number {
//!   cart.items.push(item);
//!   cart.dirty = true; // changed, or deleted
//!   return cart.items.length;
//! }
//! ```
//!
//! The write lands on the caller's object, not in the returned value, so an
//! exact assertion on `addItem(...)` passes on both versions. Only a test
//! that reads the object afterwards can see it.
//!
//! The reading is narrow and syntax-only. It holds when the changed line is
//! a plain `param.a.b = value` statement on a recorded parameter, every
//! later mention of that parameter in the body reads a member (never the
//! whole object, which a call or the return could carry), the written field
//! is not named again after the line, and the body returns something. The
//! classifier then also requires that every strong assertion observes the
//! owner call itself, so a test reading `cart.dirty` keeps its credit.

use super::mock_payload_guard::{identifier_offsets, owner_body_from_mask};
use super::*;

mod loop_local_write;

pub(crate) use loop_local_write::{LoopLocalWrite, loop_local_write, loop_local_write_witnessed};

/// The parameter and field a changed `param.….field = value` line writes,
/// when the owner's return cannot carry the write (see the module notes).
pub(crate) fn assigned_parameter_field_unreturned(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
) -> Option<(String, String)> {
    let (root, intermediates, field) = parameter_field_write(line_text)?;
    if !owner.params.iter().any(|param| param == root) {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let masked = ts_mask_literals_and_comments(source);
    let body = owner_body_from_mask(&masked)?;
    let body_start = masked.len().checked_sub(body.len())?;
    let line_index = line.checked_sub(owner.source_start_line())?;
    let line_start = if line_index == 0 {
        0
    } else {
        masked
            .match_indices('\n')
            .nth(line_index - 1)
            .map(|(offset, _)| offset + 1)?
    };
    let line_end = masked
        .get(line_start..)?
        .find('\n')
        .map_or(masked.len(), |offset| line_start + offset);
    if line_start < body_start {
        return None;
    }
    if identifier_offsets(&body, "return").is_empty() {
        return None;
    }
    // Every mention of the parameter in the body reads one of its members.
    let whole_object_escapes = identifier_offsets(&body, root).iter().any(|at| {
        let rest = body[at + root.len()..].trim_start();
        !(rest.starts_with('.') || rest.starts_with("?.") || rest.starts_with("!."))
    });
    // `identifier_offsets` skips a name after `.`, so a spread (`...cart`)
    // is checked on its own: it copies the whole object out.
    if whole_object_escapes || spreads_identifier(&body, root) {
        return None;
    }
    // The written field is not named again after the changed line, and no
    // later statement calls a method on the parameter or one of its members:
    // `cart.total()` runs with the whole object as `this` and can read the
    // write (graphite review on #17679).
    let after = masked.get(line_end..)?;
    if ts_references_identifier(after, field) || member_call_after(after, root) {
        return None;
    }
    // A nested write (`cart.meta.dirty = v`) lands on `cart.meta`, which the
    // body could return, spread or pass whole (`return cart.meta;`) or have
    // aliased earlier (`const m = cart.meta;`). Every intermediate member
    // is therefore named on the changed line only (graphite review on
    // #17679).
    let before = masked.get(body_start..line_start)?;
    if intermediates.iter().any(|member| {
        ts_references_identifier(before, member) || ts_references_identifier(after, member)
    }) {
        return None;
    }
    Some((root.to_string(), field.to_string()))
}

/// Whether `text` spreads `root` or a member chain rooted at it
/// (`...root`, `... root.a`). A spread of a member is refused too: it is
/// cheaper than telling which members the write can reach.
fn spreads_identifier(text: &str, root: &str) -> bool {
    text.match_indices("...").any(|(at, _)| {
        let rest = text[at + 3..].trim_start();
        rest.strip_prefix(root).is_some_and(|after| {
            !after.starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '$')
        })
    })
}

/// Whether `text` calls a member chain rooted at `root` (`root.m(`,
/// `root.a.m(`, `root?.m(`, `root.m?.(`).
fn member_call_after(text: &str, root: &str) -> bool {
    identifier_offsets(text, root).iter().any(|at| {
        let mut rest = &text[at + root.len()..];
        loop {
            let trimmed = rest.trim_start();
            let Some(after_dot) = trimmed
                .strip_prefix("?.")
                .or_else(|| trimmed.strip_prefix("!."))
                .or_else(|| trimmed.strip_prefix('.'))
            else {
                return trimmed.starts_with('(');
            };
            let after_dot = after_dot.trim_start();
            if after_dot.starts_with('(') {
                // `root.m?.(`: an optional call.
                return true;
            }
            let name_len = after_dot
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                .unwrap_or(after_dot.len());
            if name_len == 0 {
                return false;
            }
            rest = &after_dot[name_len..];
        }
    })
}

/// `root.a.b = value;` split into `root`, the intermediate members (`a`)
/// and `b`. Compound assignments, comparisons, computed members, `this` and
/// optional chains are refused.
fn parameter_field_write(line_text: &str) -> Option<(&str, Vec<&str>, &str)> {
    let statement = line_text
        .trim()
        .strip_suffix(';')
        .unwrap_or(line_text.trim());
    let eq = statement.find('=')?;
    let (target, value) = (statement[..eq].trim_end(), &statement[eq + 1..]);
    if value.starts_with('=') || value.starts_with('>') || value.trim().is_empty() {
        return None;
    }
    let mut segments = target.split('.');
    let root = segments.next()?;
    let members: Vec<&str> = segments.collect();
    let field = *members.last()?;
    let is_identifier = |text: &str| {
        text.chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
            && text
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
    };
    if root == "this" || !is_identifier(root) || !members.iter().all(|m| is_identifier(m)) {
        return None;
    }
    let intermediates = members[..members.len() - 1].to_vec();
    Some((root, intermediates, field))
}

/// Whether the masked observed expression is exactly one call of `owner`,
/// optionally followed by plain property reads of its result
/// (`addItem(cart, "x")`, `addItem(cart, "x").length`). Anything after the
/// call's closing parenthesis other than `.name` reads, such as
/// `addItem(cart, "x") > 0 && cart.dirty`, reads more than the owner's
/// return, so it does not count (#17679 review).
pub(crate) fn observes_only_owner_call(masked: &str, owner: &str) -> bool {
    let Some(rest) = masked
        .strip_prefix(owner)
        .and_then(|rest| rest.strip_prefix('('))
    else {
        return false;
    };
    let mut depth = 0usize;
    let mut close = None;
    for (index, ch) in rest.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => {
                close = Some(index);
                break;
            }
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    let Some(close) = close else {
        return false;
    };
    let mut tail = rest[close + 1..].trim();
    while !tail.is_empty() {
        let Some(after_dot) = tail.strip_prefix('.') else {
            return false;
        };
        let after_dot = after_dot.trim_start();
        let name_len = after_dot
            .char_indices()
            .find(|(_, c)| !(c.is_alphanumeric() || *c == '_' || *c == '$'))
            .map_or(after_dot.len(), |(index, _)| index);
        if name_len == 0 {
            return false;
        }
        tail = after_dot[name_len..].trim_start();
    }
    true
}

/// Whether every strong assertion in the oracle-using related tests observes
/// a call of the owner itself, and at least one does. A test that reads the
/// written object (`expect(cart.dirty)`) or anything else keeps the
/// classifier's own reading.
pub(crate) fn strong_assertions_observe_only_owner_calls(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
) -> bool {
    let mut seen = false;
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        for assertion in &candidate.test.assertions {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                continue;
            }
            let Some(observed) = assertion.observed_expression.as_deref() else {
                return false;
            };
            let masked = ts_mask_literals_and_comments(observed);
            let masked = masked.trim_start();
            let masked = masked.strip_prefix("await ").unwrap_or(masked).trim_start();
            if !observes_only_owner_call(masked, &owner.name) {
                return false;
            }
            seen = true;
        }
    }
    seen
}
