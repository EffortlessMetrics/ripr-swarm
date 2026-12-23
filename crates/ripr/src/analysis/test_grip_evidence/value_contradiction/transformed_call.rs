//! #17872: read an asserted owner call through the arithmetic around it.
//!
//! `assert_eq!(size(100).max(5), 5)` compares a value computed from the
//! owner's result, not the result itself. When `size(100)` is 1 on the
//! baseline and 2 on the change, both versions still give 5, so the test
//! passes on both and cannot show the difference. The equality-invisibility
//! fold read only a bare `owner(..)` operand and left every other shape
//! credited.
//!
//! This module rebuilds the operand as a function of the owner's value
//! (`fn(v: T) -> T { v.max(5) }`, `T` being the owner's declared primitive
//! integer return type) so the caller can fold it at each version's value.
//! Invisibility only: the caller withholds credit when both versions fold to
//! the same asserted value and keeps it whenever anything does not fold.

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast};

/// The parameter the rebuilt function reads the owner's value through.
const OWNER_VALUE: &str = "ripr_owner_call_value";

/// The owner call's arguments and the operand rebuilt as a function of the
/// call's value, when `operand` holds exactly one bare call of `owner_name`
/// with other code around it and `owner_text` declares a primitive integer
/// return type.
///
/// A receiver or path before the call (`a.size(1)`, `m::size(1)`) names
/// something the fold cannot resolve to the owner and refuses, as does an
/// operand that already spells the generated parameter name.
pub(super) fn transformed_owner_call(
    operand: &str,
    owner_name: &str,
    owner_text: &str,
) -> Option<(Vec<String>, String)> {
    let masked = mask_comments_and_strings(operand);
    if masked.contains(OWNER_VALUE) {
        return None;
    }
    let (name_start, open) = super::super::named_call_span(&masked, owner_name)?;
    let before = masked[..name_start].trim_end();
    if before.ends_with('.') || before.ends_with(':') {
        return None;
    }
    let mut depth = 0usize;
    let mut close = None;
    for (offset, byte) in masked.as_bytes()[open..].iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let around = format!("{}{}", &masked[..name_start], &masked[close + 1..]);
    // A bare call is the existing reading's, and a second call of the owner
    // is a second input this function does not model.
    if around.trim().is_empty() || super::count_name_tokens(&around, owner_name) != 0 {
        return None;
    }
    let return_type = declared_integer_return(owner_text)?;
    let arguments = super::super::split_top_level_commas(operand.get(open + 1..close)?);
    // #18183: a trailing integer sign test returns `bool`, not the owner's
    // integer type; declaring it as the integer type would leave the rebuilt
    // operand unfolded for `(owner(..) - 2).is_negative()`.
    let operand_return = if operand_is_integer_sign_test(operand) {
        "bool"
    } else {
        return_type.as_str()
    };
    let function = format!(
        "fn ripr_asserted_operand({OWNER_VALUE}: {return_type}) -> {operand_return} {{ {}{OWNER_VALUE}{} }}",
        &operand[..name_start],
        &operand[close + 1..],
    );
    Some((arguments, function))
}

/// Whether `operand`, ignoring outer parentheses, ends in an integer
/// `is_positive()` / `is_negative()` sign test (#18183).
pub(super) fn operand_is_integer_sign_test(operand: &str) -> bool {
    let mut text = operand.trim().trim_end_matches(';').trim();
    loop {
        if text.ends_with(".is_positive()") || text.ends_with(".is_negative()") {
            return true;
        }
        let Some(inner) = text
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
        else {
            return false;
        };
        // Only strip when the first `(` closes at the final `)`.
        let mut depth = 0usize;
        let mut wraps = true;
        for (index, ch) in text.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 && index + 1 != text.len() {
                        wraps = false;
                        break;
                    }
                }
                _ => {}
            }
        }
        if !wraps || depth != 0 {
            return false;
        }
        text = inner.trim();
    }
}

/// The owner's declared return type when it is one of the primitive integer
/// types whose width the fold checks.
fn declared_integer_return(owner_text: &str) -> Option<String> {
    let parse = parse_clean_source_file_memoized(owner_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let declared = function.ret_type()?.ty()?.syntax().text().to_string();
    let declared = declared.trim();
    super::declared_integer_range(declared).map(|_| declared.to_string())
}

#[cfg(test)]
mod tests;
