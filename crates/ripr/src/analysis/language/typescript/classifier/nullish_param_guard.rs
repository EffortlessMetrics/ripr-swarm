//! RIPR-SPEC-0243 rule 18 over a leading nullish parameter guard (#18981).
//!
//! An optional parameter is often defaulted by an opening guard,
//! `if (maximum == null) { maximum = minimum; minimum = 0; }`. Rule 18 refuses
//! any owner that writes a parameter, so a changed `return` in such an owner
//! kept its strong-oracle `exposed` reading even when no asserted input
//! separates the old and new expression. A call whose argument for the
//! guarded parameter is a non-nullish literal never enters the guard, so the
//! returned expression reads exactly the call's arguments and rule 18 can
//! judge it. Any other call keeps the existing verdict.

use super::{
    Path, TypeScriptOwner, identifier_written_in, nested_method_head, owner_source_lines,
    returned_line_expression, ts_mask_literals_and_comments,
};

/// The old and new expression of a changed one-line `return <expression>;`
/// whose owner writes parameters only inside leading nullish guards, plus the
/// positions of the guarded parameters. `None` when there is no such guard
/// (the ordinary rule 18 reading applies) or anything else refuses.
pub(super) fn guarded_one_line_return(
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<(String, String, Vec<usize>)> {
    let (Some(old_line_text), Some(_)) = (old_line_text, workspace_root) else {
        return None;
    };
    let old_expression = returned_line_expression(old_line_text)?;
    let new_expression = returned_line_expression(line_text)?;
    if owner.arity.is_none() || owner.params.is_empty() {
        return None;
    }
    let lines = owner_source_lines(owner, workspace_root)?;
    let changed = line.checked_sub(owner.start_line)?;
    let before_return = lines.get(..changed)?.join("\n");
    let (_signature, body) = before_return.split_once('{')?;
    let masked = ts_mask_literals_and_comments(body);
    let (rest, guards) = strip_leading_nullish_guards(&masked, &owner.params)?;
    if guards.is_empty() {
        return None;
    }
    let after_return = lines.get(changed + 1..)?.join("\n");
    let unguarded = format!("{rest}\n{after_return}");
    if owner
        .params
        .iter()
        .any(|param| identifier_written_in(&unguarded, param))
    {
        return None;
    }
    // Same nested-function refusal as the ordinary reading: a nested
    // function's parameters can shadow the owner's.
    if rest.contains("=>") || rest.contains("function") || rest.lines().any(nested_method_head) {
        return None;
    }
    Some((
        old_expression.to_string(),
        new_expression.to_string(),
        guards,
    ))
}

/// Whether every guarded parameter receives a non-nullish literal (a number,
/// a quoted string, `true` or `false`), so the call skips every guard.
pub(super) fn arguments_skip_guards(arguments: &[String], guards: &[usize]) -> bool {
    guards.iter().all(|index| {
        arguments
            .get(*index)
            .is_some_and(|argument| is_non_nullish_literal(argument.trim()))
    })
}

fn is_non_nullish_literal(argument: &str) -> bool {
    let quoted = |quote: char| {
        argument.len() >= 2
            && argument.starts_with(quote)
            && argument.ends_with(quote)
            && !argument[1..argument.len() - 1].contains(quote)
    };
    matches!(argument, "true" | "false")
        || quoted('"')
        || quoted('\'')
        || argument
            .strip_prefix('-')
            .unwrap_or(argument)
            .parse::<f64>()
            .is_ok_and(f64::is_finite)
}

/// Strip each opening `if (<param> == null) { ... }` (also `===`, and
/// `undefined` for `null`) from the masked body text, returning the rest and
/// the guarded parameter positions. `None` when a guard has an `else`, or an
/// unbalanced block. Text that is not a guard ends the scan.
fn strip_leading_nullish_guards(masked: &str, params: &[String]) -> Option<(String, Vec<usize>)> {
    let mut rest = masked;
    let mut guards = Vec::new();
    while let Some((param, after)) = nullish_guard_head(rest) {
        let index = params.iter().position(|name| name == param)?;
        let close = matching_brace(after)?;
        let tail = &after[close + 1..];
        if tail.trim_start().starts_with("else") {
            return None;
        }
        if !guards.contains(&index) {
            guards.push(index);
        }
        rest = tail;
    }
    Some((rest.to_string(), guards))
}

/// `if (<name> ==[=] null|undefined) {` at the start of `text` (after
/// whitespace): the guarded name and the text right after the `{`.
fn nullish_guard_head(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start().strip_prefix("if")?.trim_start();
    let text = text.strip_prefix('(')?.trim_start();
    let name_end = text
        .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .unwrap_or(text.len());
    let (name, text) = text.split_at(name_end);
    if name.is_empty() {
        return None;
    }
    let text = text.trim_start();
    let text = text
        .strip_prefix("===")
        .or_else(|| text.strip_prefix("=="))?
        .trim_start();
    let text = text
        .strip_prefix("null")
        .or_else(|| text.strip_prefix("undefined"))?;
    let text = text.trim_start().strip_prefix(')')?.trim_start();
    let text = text.strip_prefix('{')?;
    Some((name, text))
}

/// Byte offset of the `}` closing a block whose `{` was just consumed.
fn matching_brace(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' if depth == 0 => return Some(at),
            b'}' => depth -= 1,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;
