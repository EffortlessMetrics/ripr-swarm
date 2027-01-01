//! #17873: a renamed variant or type builds values without its own head.
//!
//! The pattern rule credits a literal pattern on the owner's result only
//! when the owner's literal is the one `Last {` head production code
//! spells: any passing match then shows the owner's literal ran. A rename
//! breaks that reading. After `use DecodeError::InvalidChar as Bad;` a
//! helper can return `Bad { c, index: 3 }`, an `InvalidChar` value with no
//! `InvalidChar {` head, so a test that never reaches the owner's literal
//! still matches the pattern, on the code before and after the change.
//!
//! Each rename of the name is therefore counted like one more head, which
//! refuses the credit. The count reads text, not scopes: a rename in any
//! indexed file counts, as every other head does.

/// How many times `masked` renames `last`: the whole word `last` followed
/// by `as` and a new name (`use E::Last as Other;`, `pub use Last as _;`).
/// A cast of a unit value (`Last as u8`) reads the same way and is counted
/// too, which can only refuse credit.
pub(super) fn rename_sites(masked: &str, last: &str) -> usize {
    masked
        .match_indices(last)
        .filter(|(at, _)| {
            let before_ok = masked[..*at]
                .chars()
                .next_back()
                .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'));
            let after = &masked[at + last.len()..];
            let renamed = after.trim_start().strip_prefix("as").is_some_and(|rest| {
                after.starts_with(char::is_whitespace) && rest.starts_with(char::is_whitespace)
            });
            before_ok && renamed
        })
        .count()
}

#[cfg(test)]
mod tests;
