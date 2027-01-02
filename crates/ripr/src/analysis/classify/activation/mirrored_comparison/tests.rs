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
    for text in [
        "input > 10",
        "10 < 20",
        "a < b",
        "limit() < input",
        "x",
        // #20862 review: a shift's `<` or `>` is no comparison.
        "1 << n",
        "1 >> n",
        "1 << n > limit",
        "8 >> shift == 0",
        "1 <<= n",
        // #21954: the right operand of a compound condition is unknown here.
        "10 <= v && on",
        "10 <= v || on",
    ] {
        assert_eq!(literal_on_the_right(text), text, "{text}");
    }
}
