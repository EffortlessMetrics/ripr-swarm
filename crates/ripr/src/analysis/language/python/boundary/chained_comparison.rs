//! Shared ordering-literal checks for Python comparison boundaries.
//!
//! Chained range ends (#21999) and lone relational comparisons (#22186) only
//! credit equal operands as a discriminating boundary when Python can compare
//! them with `<`, `<=`, `>`, or `>=`. Both versions of `None < None` raise
//! `TypeError`, so equality at that point proves nothing.

use super::{bool_as_decimal, canonical_decimal};
use crate::analysis::language::python::discriminators::python_string_literal_value;

/// Whether ordering operators are defined for this scalar literal spelling.
pub(super) fn has_an_order(literal: &str) -> bool {
    canonical_decimal(literal).is_some()
        || bool_as_decimal(literal).is_some()
        || python_string_literal_value(literal).is_some()
}

#[cfg(test)]
mod tests;
