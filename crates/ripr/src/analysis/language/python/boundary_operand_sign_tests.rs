#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! The Python boundary discriminator keeps a negative literal's sign and
//! names no truncated operand of a computed comparison (#17329).

use super::python_boundary_discriminator;

#[test]
fn negative_literal_operands_keep_their_sign() {
    for (line, expected) in [
        ("    if n < -1:", "n == -1"),
        ("    if n <= - 1:", "n == -1"),
        ("    if -1 < n:", "-1 == n"),
        ("    while ready and -2.5 >= total:", "-2.5 == total"),
        ("    return n > -limit", "n == -limit"),
        ("    assert n > -1", "n == -1"),
    ] {
        assert_eq!(
            python_boundary_discriminator(line).as_deref(),
            Some(expected),
            "{line}"
        );
    }
}

#[test]
fn computed_operands_name_no_truncated_boundary() {
    for line in [
        "    if n < b - 1:",
        "    if b - 1 < n:",
        "    if 2 * n < 10:",
        "    if len(items) > 3:",
        "    if n < len(items):",
        "    if n < 2 ** k:",
        "    if items[i] < 3:",
        "    if n < x & mask:",
        "    if n < x >> 1:",
        "    if x | y < n:",
    ] {
        assert_eq!(python_boundary_discriminator(line), None, "{line}");
    }
    // Discriminating control: plain operands still name the boundary.
    assert_eq!(
        python_boundary_discriminator("    if amount >= threshold:").as_deref(),
        Some("amount == threshold")
    );
}

#[test]
fn several_comparisons_do_not_name_a_single_repair_boundary() {
    for line in [
        "if mask < 2 or mask > 32:",
        "if 2 <= mask < 32:",
        "if low <= value and value <= high:",
    ] {
        assert_eq!(python_boundary_discriminator(line), None, "{line}");
    }
    assert_eq!(
        python_boundary_discriminator("if amount >= threshold: # old bound < 1").as_deref(),
        Some("amount == threshold")
    );
}

/// Matrix multiplication computes an operand, and a string literal cut apart
/// by the delimiter scan names nothing; whole literals and plain operands
/// still name the boundary.
#[test]
fn matmul_and_cut_string_operands_name_no_boundary() {
    for line in [
        "    if n < a @ b:",
        "    if a @ b < n:",
        "    if n < \"a&&b\":",
        "    if \"a&&b\" < n:",
        "    if n < \"a b\":",
    ] {
        assert_eq!(python_boundary_discriminator(line), None, "{line}");
    }
    assert_eq!(
        python_boundary_discriminator("    if n < b:").as_deref(),
        Some("n == b")
    );
    assert_eq!(
        python_boundary_discriminator("    if n < -1:").as_deref(),
        Some("n == -1")
    );
}
