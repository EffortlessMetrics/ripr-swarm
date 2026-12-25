//! #19481: a returned comparison spelled with its literal on the left
//! (`10 < input`) is the same comparison as `input > 10`.
//!
//! The returned-comparison view keys its readings on the left operand, so a
//! mirrored spelling left the edit `input >= 10` -> `10 < input` without the
//! view. The `return_value` finding then skipped the far-input pairing gate
//! (#16114, #19147) and read `exposed` from `assert_eq!(gate(100), true)`,
//! which returns `true` under both versions. Mirroring the comparison back
//! puts every reading on one spelling.

use super::{clean_operand, moved_threshold::plain_integer};

/// `expression` with a plain integer literal moved from the left operand to
/// the right (`10 < input` -> `input > 10`, `0 == n` -> `n == 0`). Any other
/// text, including a comparison with literals on both sides, comes back
/// unchanged.
pub(super) fn literal_on_the_right(expression: &str) -> String {
    for (operator, mirrored) in [
        (">=", "<="),
        ("<=", ">="),
        ("==", "=="),
        ("!=", "!="),
        (">", "<"),
        ("<", ">"),
    ] {
        if let Some((left, right)) = expression.split_once(operator) {
            let (left, right) = (clean_operand(left), clean_operand(right));
            if plain_integer(&left).is_some()
                && !right.is_empty()
                && plain_integer(&right).is_none()
            {
                return format!("{right} {mirrored} {left}");
            }
            return expression.to_string();
        }
    }
    expression.to_string()
}

#[cfg(test)]
mod tests {
    use super::literal_on_the_right;

    #[test]
    fn a_literal_on_the_left_moves_to_the_right() {
        for (text, expected) in [
            ("10 < input", "input > 10"),
            ("10 <= input", "input >= 10"),
            ("10 > input", "input < 10"),
            ("10 >= input", "input <= 10"),
            ("0 == n", "n == 0"),
            ("-5 != n", "n != -5"),
        ] {
            assert_eq!(literal_on_the_right(text), expected, "{text}");
        }
    }

    #[test]
    fn other_comparisons_stay_as_written() {
        for text in ["input > 10", "10 < 20", "a < b", "limit() < input", "x"] {
            assert_eq!(literal_on_the_right(text), text, "{text}");
        }
    }
}
