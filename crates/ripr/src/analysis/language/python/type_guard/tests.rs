#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;

#[test]
fn guard_removal_needs_the_exact_one_line_shape() {
    let old = "        return isinstance(other, Money) and self.cents == other.cents";
    let new = "        return self.cents == other.cents";
    assert_eq!(
        removed_guard_remainder(old, new, "Money"),
        Some("self.cents == other.cents")
    );
    assert_eq!(removed_guard_remainder(old, new, "Cash"), None);
    assert_eq!(
        removed_guard_remainder(old, "        return self.cents == 1", "Money"),
        None
    );
}

#[test]
fn only_a_plain_stored_attribute_comparison_counts() {
    let source = "class Money:\n    def __init__(self, cents):\n        self.cents = cents\n        self.count = cents\n        self.real = cents\n";
    assert!(reads_only_custom_attributes(
        "self.cents == other.cents",
        source
    ));
    // Attributes `int` or `str` literals also carry would not raise.
    for name in ["count", "real", "__hash__"] {
        assert!(
            !reads_only_custom_attributes(&format!("self.cents == other.{name}"), source),
            "{name}"
        );
    }
    // A name the class never stores on its instances (a property, a method).
    assert!(!reads_only_custom_attributes(
        "self.cents == other.total",
        source
    ));
    // Anything beyond the one comparison could skip or satisfy the read.
    for expression in [
        "False and other.cents",
        "self.cents == other.cents and other.cents",
        "self.cents == other.cents.upper()",
        "self.cents == (other.cents if self else 0)",
        "self.cents == getattr(other, 'cents')",
        "self.cents == 1",
        "other.cents == other",
    ] {
        assert!(
            !reads_only_custom_attributes(expression, source),
            "{expression}"
        );
    }
}

#[test]
fn foreign_literal_comparisons_are_recognized_in_both_orders() {
    for text in [
        "assert Money(1) != 1",
        "assert 1 != Money(1)",
        "assert Money(1) != 'x'",
        "assert Money(1) != None",
        "assert not Money(1) == 1.5",
    ] {
        assert!(compares_with_foreign_literal(text, "Money"), "{text}");
    }
    for text in [
        "assert Money(1) == 1",
        "assert Money(1) != Money(2)",
        "assert Money(1) != [1]",
        "assert Money(1) != other",
        "assert Cash(1) != 1",
        "assert Money(1) != 1 != 2",
        "assert not Money(1) != 1",
    ] {
        assert!(!compares_with_foreign_literal(text, "Money"), "{text}");
    }
}
