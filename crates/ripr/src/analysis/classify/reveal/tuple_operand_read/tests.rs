use super::*;

const BEFORE: &str = "Size(n * 1024, n)";
const AFTER: &str = "Size(n * 1024, n + 1)";

fn changed(before: &str, after: &str) -> Option<Vec<usize>> {
    changed_operands_of(before, after, "Size").map(|operands| operands.changed)
}

fn second_changed() -> ChangedTupleOperands {
    ChangedTupleOperands { changed: vec![1] }
}

#[test]
fn names_only_the_changed_operand_position() {
    assert_eq!(changed(BEFORE, AFTER), Some(vec![1]));
    assert_eq!(
        changed("Size(n * 1024, n)", "Size(n * 1000, n)"),
        Some(vec![0])
    );
    assert_eq!(
        changed("return Self(a, b, c);", "return Self(a, b + 1, c);"),
        Some(vec![1])
    );
}

#[test]
fn respacing_is_not_a_change_but_a_string_spacing_is() {
    assert_eq!(
        changed("Size(n*1024, n)", "Size(n * 1024, n + 1)"),
        Some(vec![1])
    );
    assert_eq!(changed(r#"Size("a b", n)"#, r#"Size("ab", n + 1)"#), None);
}

#[test]
fn other_shapes_name_nothing() {
    // Every operand changed: no unchanged position to read.
    assert_eq!(changed("Size(a, b)", "Size(c, d)"), None);
    // One operand: the existing single-field route owns it.
    assert_eq!(changed("Size(a)", "Size(a + 1)"), None);
    // A different constructor or arity.
    assert_eq!(changed("Size(a, b)", "Other(a, b + 1)"), None);
    assert_eq!(changed("Size(a, b)", "Size(a, b, 1)"), None);
    // Not the owner's own type, a lowercase call, an element of a list.
    assert_eq!(
        changed_operands_of("Pair(a, b)", "Pair(a, b + 1)", "Size"),
        None
    );
    assert_eq!(
        changed_operands_of("make(a, b)", "make(a, b + 1)", "make"),
        None
    );
    assert_eq!(changed("Size(a, b),", "Size(a, b + 1),"), None);
    // More than the call.
    assert_eq!(changed("Size(a, b).flip()", "Size(a, b + 1).flip()"), None);
}

#[test]
fn a_read_of_only_unchanged_operands_is_recognized() {
    let operands = second_changed();
    for assertion in [
        "assert_eq!(Size::kb(2).0, 2048);",
        "assert_eq!(2048, Size::kb(2).0, \"bytes\");",
        "assert!(Size::kb(2).0 == 2048);",
        "assert_eq!(s.kb(2).0, Size::kb(3).0);",
    ] {
        assert!(
            reads_only_unchanged_operands(assertion, "kb", &operands),
            "{assertion}"
        );
    }
}

#[test]
fn any_other_use_of_the_owner_result_keeps_the_reading() {
    let operands = second_changed();
    for assertion in [
        // The changed operand itself.
        "assert_eq!(Size::kb(2).1, 2);",
        // One unchanged read beside a changed one.
        "assert_eq!(Size::kb(2).0, Size::kb(2).1 * 1024);",
        // The whole result.
        "assert_eq!(Size::kb(2), Size(2048, 2));",
        // A method on the result, or the result passed on.
        "assert_eq!(Size::kb(2).total(), 2050);",
        "assert_eq!(total(Size::kb(2)), 2050);",
        // A bound result: not followed here.
        "assert_eq!(s.0, 2048);",
        // No owner call at all.
        "assert_eq!(other(2).0, 2048);",
    ] {
        assert!(
            !reads_only_unchanged_operands(assertion, "kb", &operands),
            "{assertion}"
        );
    }
}
