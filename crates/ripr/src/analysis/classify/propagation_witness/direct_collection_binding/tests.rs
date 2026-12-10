//! #18861: which test bodies lend the asserted collection mutably.

use super::*;

#[test]
fn a_body_that_lends_the_name_mutably_is_found() {
    for body in [
        "let mut v = Vec::new(); add(&mut v, 2); assert_eq!(v, vec![4]);",
        "let mut v = Vec::new(); add(& mut v, 2);",
        "let mut v = Vec::new(); add(&mut *v, 2);",
        "let mut v = Vec::new();\n    sink.add(1, &mut  v);",
        "let r = &mut v; add(r, 2);",
    ] {
        assert!(test_lends_collection_mutably(body, "v"), "{body}");
    }
}

#[test]
fn a_same_named_local_the_test_never_lends_is_not() {
    for body in [
        // The issue's shape: another local is lent, `v` is a fresh literal.
        "let mut w = Vec::new(); add(&mut w, 2); let v = vec![4]; assert_eq!(v, vec![4]);",
        // A shared borrow cannot be written through.
        "let v = vec![4]; show(&v);",
        // A longer name, a field of another binding, or a path segment.
        "add(&mut vs, 2); let v = vec![4];",
        "add(&mut v2, 2); let v = vec![4];",
        "add(&mut bag.v, 2); let v = vec![4];",
        // Only in a comment or a string.
        "// add(&mut v, 2)\n let v = vec![4];",
        "let text = \"&mut v\"; let v = vec![4];",
        // `mut` here is a binding mode, not a borrow.
        "let mut v = vec![4];",
        "",
    ] {
        assert!(!test_lends_collection_mutably(body, "v"), "{body}");
    }
    assert!(!test_lends_collection_mutably("add(&mut v.0, 2);", "v.0"));
}
