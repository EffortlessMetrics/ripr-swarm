//! #17419 (3): a `let name = match .. { .. };` whose binding the owner
//! returns as one component of its tail tuple (`(0, hi)`).
//!
//! The tuple holds the arm's value unchanged in one position, so an exact
//! assertion on the whole returned tuple compares that value as it stands:
//! changing the arm changes the tuple. Only a tail written as `;` and then a
//! tuple of two or more components follows the match, the binding is exactly
//! one component, and every other component is a plain name or a literal, so
//! nothing between the match and the return can read or move the binding.

use super::super::reveal::split_top_level_arguments;
use super::{is_identifier, literal_value};

/// Whether the text after a `let name = match .. {..}` is `;` and then a
/// tail tuple that holds the bare `name` once, beside plain names and
/// literals only.
pub(super) fn binding_returned_in_tuple(rest: &str, name: &str) -> bool {
    let Some(tail) = rest
        .trim_start()
        .strip_prefix(';')
        .map(str::trim)
        .and_then(|tail| tail.strip_suffix('}'))
        .map(str::trim)
    else {
        return false;
    };
    let Some(components) = tail
        .strip_prefix('(')
        .and_then(|tail| tail.strip_suffix(')'))
        .and_then(split_top_level_arguments)
    else {
        return false;
    };
    components.len() >= 2
        && components
            .iter()
            .filter(|component| **component == name)
            .count()
            == 1
        && components.iter().all(|component| {
            *component == name
                || (is_identifier(component) && *component != "self")
                || literal_value(component).is_some()
        })
}

#[cfg(test)]
mod tests;
