use super::binding_returned_in_tuple;

#[test]
fn a_binding_returned_once_in_the_tail_tuple_is_its_value() {
    assert!(binding_returned_in_tuple(";\n    (0, hi)\n}", "hi"));
    assert!(binding_returned_in_tuple(";\n    (low, hi)\n}", "hi"));
    assert!(binding_returned_in_tuple("; (hi, \"x\", true) }", "hi"));
}

#[test]
fn a_consumed_or_moved_binding_is_not_returned_in_the_tuple() {
    // A computed component may read or consume the binding.
    assert!(!binding_returned_in_tuple(
        ";\n    (hi.is_some(), hi)\n}",
        "hi"
    ));
    assert!(!binding_returned_in_tuple(";\n    (f(hi), 0)\n}", "hi"));
    // The binding appears twice, or not at all.
    assert!(!binding_returned_in_tuple(";\n    (hi, hi)\n}", "hi"));
    assert!(!binding_returned_in_tuple(";\n    (0, low)\n}", "hi"));
    // A statement between the match and the tail may rebind it.
    assert!(!binding_returned_in_tuple(
        ";\n    let hi = None;\n    (0, hi)\n}",
        "hi"
    ));
    // A parenthesized value or a one-tuple is not a tuple of components.
    assert!(!binding_returned_in_tuple(";\n    (hi)\n}", "hi"));
    assert!(!binding_returned_in_tuple(";\n    (hi,)\n}", "hi"));
    // A wrapped tuple is another value.
    assert!(!binding_returned_in_tuple(";\n    Some((0, hi))\n}", "hi"));
}
