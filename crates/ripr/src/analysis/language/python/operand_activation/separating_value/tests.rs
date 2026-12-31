use super::separating_number;

#[test]
fn a_separating_number_is_one_where_the_two_comparisons_differ() {
    for (old, new, expected) in [
        ("n > 100", "n >= 100", Some(("n", 100))),
        ("n > 100", "n > 120", Some(("n", 120))),
        ("n >= 100", "n >= 120", Some(("n", 119))),
        ("n > 5", "n < 5", Some(("n", 4))),
        ("n == 3", "n == 4", Some(("n", 4))),
        ("n == 3", "n != 3", Some(("n", 3))),
        ("n < - 1", "n <= - 1", Some(("n", -1))),
        ("n > 0", "n > - 5", Some(("n", -4))),
        ("n > - m", "n >= - m", None),
        ("n > 100", "m >= 100", None),
        ("n > low", "n >= low", None),
        ("n + 1 > 5", "n + 1 >= 5", None),
        ("0 < n", "0 <= n", None),
        ("n > 1.5", "n >= 1.5", None),
        ("True > 0", "True >= 0", None),
    ] {
        assert_eq!(separating_number(old, new), expected, "{old} -> {new}");
    }
}
