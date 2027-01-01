//! #19663: a `match` whose scrutinee dereferences or borrows a parameter.
//!
//! Two closed forms read the parameter's call argument like a plain
//! `match param`:
//!
//! - `match *p { .. }` where `p` is a non-`mut` parameter declared `&T`
//!   (exactly one `&`, an optional lifetime, never `&mut`): a call must pass
//!   exactly `&<expr>`, and `<expr>` is the input. Any other argument (a
//!   variable, `&&x`, `&mut x`, a call) is unreadable.
//! - `match &p { .. }` where `p` is a by-value parameter, only while no arm
//!   pattern of the match can bind or match through the borrow (`&` or
//!   `ref`), so the arms see `p`'s own variants by default binding modes.
//!
//! Every other deref, borrow or reference-typed scrutinee stays unread.

use super::{is_identifier, is_variant_name, whole_word_offsets};

/// How the scrutinee reaches the parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReferenceForm {
    /// `*p` with `p: &T`.
    Deref,
    /// `&p` with `p: T`.
    Borrow,
}

/// `*name` or `&name`: a plain lowercase parameter name behind one `*` or
/// one `&` (`&mut p`, `**p`, `*self` and `&self` are not read).
pub(super) fn scrutinee_reference(scrutinee: &str) -> Option<(ReferenceForm, &str)> {
    let scrutinee = scrutinee.trim();
    let (form, rest) = match scrutinee.chars().next()? {
        '*' => (ReferenceForm::Deref, &scrutinee[1..]),
        '&' => (ReferenceForm::Borrow, &scrutinee[1..]),
        _ => return None,
    };
    let name = rest.trim_start();
    (is_identifier(name) && !is_variant_name(name) && name != "self").then_some((form, name))
}

/// Whether a declared parameter type is exactly one shared reference:
/// `&T` or `&'a T`, not `&mut T`, `&&T` or `&'a mut T`.
pub(super) fn is_shared_reference_type(ty: &str) -> bool {
    let Some(rest) = ty.trim().strip_prefix('&') else {
        return false;
    };
    let mut rest = rest.trim_start();
    if let Some(lifetime) = rest.strip_prefix('\'') {
        rest = lifetime
            .trim_start_matches(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
            .trim_start();
    }
    let mutable = rest.strip_prefix("mut").is_some_and(|after| {
        !after.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
    });
    !rest.is_empty() && !rest.starts_with('&') && !mutable
}

/// Whether a declared parameter type is taken by value (does not start with
/// `&`).
pub(super) fn is_by_value_type(ty: &str) -> bool {
    let ty = ty.trim();
    !ty.is_empty() && !ty.starts_with('&')
}

/// The expression of a call argument that is exactly `&<expr>`: one leading
/// `&`, not `&mut`, not `&&`. Anything else is unreadable.
pub(super) fn borrowed_argument(argument: &str) -> Option<&str> {
    let rest = argument.trim().strip_prefix('&')?.trim_start();
    let mutable = rest.strip_prefix("mut").is_some_and(|after| {
        !after.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
    });
    (!rest.is_empty() && !rest.starts_with('&') && !mutable).then_some(rest)
}

/// The owner's masked body with the `&` of each `match &name {` scrutinee
/// blanked, so `parameter_may_change` does not read it as a borrow of the
/// parameter that could change it.
pub(super) fn blank_borrow_scrutinee(body: &str, name: &str) -> String {
    let mut blanked = body.to_string();
    for keyword in whole_word_offsets(body, "match") {
        let after = &body[keyword + "match".len()..];
        let trimmed = after.trim_start();
        let Some(rest) = trimmed.strip_prefix('&') else {
            continue;
        };
        let Some(tail) = rest.trim_start().strip_prefix(name) else {
            continue;
        };
        if tail.trim_start().starts_with('{') {
            let at = keyword + "match".len() + (after.len() - trimmed.len());
            blanked.replace_range(at..=at, " ");
        }
    }
    blanked
}

/// Whether no arm pattern can see through the borrow of a `match &p`: none
/// contains `&` (a reference pattern or a guard comparing through one) or
/// the word `ref`.
pub(super) fn patterns_ignore_borrow<'a>(patterns: impl IntoIterator<Item = &'a str>) -> bool {
    patterns
        .into_iter()
        .all(|pattern| !pattern.contains('&') && whole_word_offsets(pattern, "ref").is_empty())
}
