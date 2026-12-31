use super::wrapped_identifier_write;

#[test]
fn destructuring_array_with_parenthesized_target_is_a_write() {
    assert!(wrapped_identifier_write("[(", ")] = [9];"));
    assert!(wrapped_identifier_write("[(", " as number)] = [9];"));
    // Inside a function body, not only at the start of the text.
    assert!(wrapped_identifier_write("f(d) {\n  ([(", ")] = [9]);"));
    assert!(wrapped_identifier_write("f(d) {\n  [a, (", ")] = [1, 9];"));
}

#[test]
fn parenthesized_identifier_in_array_literal_is_not_a_write() {
    assert!(!wrapped_identifier_write("[(", ")];"));
}

#[test]
fn condition_parens_do_not_bind_following_updates() {
    assert!(!wrapped_identifier_write("if (", ") ++count;"));
    assert!(!wrapped_identifier_write("while (", ") --n;"));
    assert!(!wrapped_identifier_write("(", ") ++count;"));
    assert!(wrapped_identifier_write("(", ")++;"));
    assert!(wrapped_identifier_write("(<any>", ")++;"));
}

#[test]
fn indexed_assignment_does_not_write_the_index_operand() {
    assert!(!wrapped_identifier_write("arr[", "] = 9;"));
    assert!(!wrapped_identifier_write("obj[", "] = 9;"));
    assert!(!wrapped_identifier_write("map[", "] = x;"));
    assert!(!wrapped_identifier_write("arr[compute(", "d)] = 1;"));
    assert!(!wrapped_identifier_write("obj[(", ")] = 1;"));
    assert!(!wrapped_identifier_write("rows[0][(", ")] = 1;"));
    assert!(!wrapped_identifier_write("at()[(", ")] = 1;"));
}
