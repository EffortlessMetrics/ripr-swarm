//! #21945: the owner's own name on the asserted owner method call is not a
//! token of the changed expression.
//!
//! A method named like a callee in its changed return (`capacity` calling
//! `.capacity()` on fields) puts that name among the probe tokens. Every
//! direct assertion on the method spells `.capacity()` on the receiver under
//! test, so the token reading credited exact assertions as naming the changed
//! expression even when the test input cannot separate the two versions. The
//! owner's name counts where it is not spelled only as that asserted method
//! call (`.capacity(`), or where the other equality operand calls something
//! else (`assert_eq!(stack.len(), count_items(..))`, #5830).

use crate::analysis::extract::mask_comments_and_strings;

pub(super) type ExpectedOperandResolver<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// True when `text` names `owner` somewhere other than as a method call head
/// after a dot (`.owner(`). Comments and string contents are masked.
pub(super) fn names_owner_outside_asserted_method_calls(text: &str, owner: &str) -> bool {
    if owner.is_empty() || !text.contains(owner) {
        return false;
    }
    let masked = mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut from = 0;
    while let Some(found) = masked[from..].find(owner) {
        let start = from + found;
        let end = start + owner.len();
        from = end;
        let whole_word = (start == 0 || !is_word(bytes[start - 1]))
            && bytes.get(end).is_none_or(|byte| !is_word(*byte));
        if !whole_word {
            continue;
        }
        if !is_asserted_method_call_head(&masked, start, end) {
            return true;
        }
    }
    false
}

/// Whether `start..end` names `owner` as the head of a receiver method call
/// (`.owner(`, `.owner::<T>(`, `.r#owner(`).
fn is_asserted_method_call_head(masked: &str, start: usize, end: usize) -> bool {
    let after = masked[end..].trim_start();
    if !(after.starts_with('(') || after.starts_with("::")) {
        return false;
    }
    let before = masked[..start].trim_end();
    if before.ends_with('.') {
        return true;
    }
    before
        .strip_suffix("r#")
        .is_some_and(|prefix| prefix.trim_end().ends_with('.'))
}

fn other_operand_has_independent_call(other: &str, owner: &str) -> bool {
    super::called_names(other).iter().any(|name| name != owner)
}

/// Whether a method owner's bare name in an assertion can confirm a probe
/// token equal to that name.
pub(super) fn method_owner_name_confirms_probe(
    text: &str,
    owner: &str,
    resolve_expected_operand: Option<&ExpectedOperandResolver<'_>>,
) -> bool {
    if names_owner_outside_asserted_method_calls(text, owner) {
        return true;
    }
    let Some([left, right]) = super::equality_operands(text) else {
        return false;
    };
    let other = if super::calls_owner(&left, owner, false) {
        right.as_str()
    } else if super::calls_owner(&right, owner, false) {
        left.as_str()
    } else {
        return false;
    };
    if super::calls_owner(other, owner, false) {
        return false;
    }
    if other_operand_has_independent_call(other, owner) {
        return true;
    }
    let Some(resolve) = resolve_expected_operand else {
        return false;
    };
    let Some(resolved) = resolve(other.trim()) else {
        return false;
    };
    other_operand_has_independent_call(&resolved, owner)
}

#[cfg(test)]
mod tests;
