use super::BranchAgreement;
use crate::analysis::facts::{FunctionSourceRole, FunctionSummary, SharedFactSlice};
use crate::domain::SymbolId;
use std::path::PathBuf;

fn owner(body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId("src/lib.rs::cap".to_string()),
        name: "cap".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.into(),
        calls: SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: SharedFactSlice::empty(),
        let_bindings: SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

#[test]
fn a_guard_whose_return_equals_the_tail_agrees_at_that_input_only() {
    let guard = owner(
        "pub fn cap(n: u32) -> u32 {\n    if n >= 12 {\n        return 10;\n    }\n    n\n}\n",
    );
    let read = BranchAgreement::read(&guard, 2, "n");
    assert!(read.as_ref().is_some_and(|read| read.agrees_at(10)));
    assert!(read.as_ref().is_some_and(|read| !read.agrees_at(11)));
    let tail = owner("pub fn cap(n: u32) -> u32 {\n    if n > 150 { 100 } else { n }\n}\n");
    let read = BranchAgreement::read(&tail, 2, "n");
    assert!(read.as_ref().is_some_and(|read| read.agrees_at(100)));
    assert!(read.as_ref().is_some_and(|read| !read.agrees_at(120)));
}

/// #22578: a negative branch value is read with its sign.
#[test]
fn a_negative_return_agrees_with_the_tail_at_that_input_only() {
    let guard = owner(
        "pub fn cap(n: i32) -> i32 {\n    if n >= -9 {\n        return -10;\n    }\n    n\n}\n",
    );
    let read = BranchAgreement::read(&guard, 2, "n");
    assert!(read.as_ref().is_some_and(|read| read.agrees_at(-10)));
    assert!(read.as_ref().is_some_and(|read| !read.agrees_at(10)));
    assert!(read.as_ref().is_some_and(|read| !read.agrees_at(-11)));
}

#[test]
fn other_shapes_are_not_read() {
    for body in [
        // A statement between the guard and the tail.
        "pub fn cap(n: u32) -> u32 {\n    if n >= 12 {\n        return 10;\n    }\n    let m = n;\n    m\n}\n",
        // A computed branch value.
        "pub fn cap(n: u32) -> u32 {\n    if n >= 12 {\n        return n - 2;\n    }\n    n\n}\n",
        // A negated parameter, and a second sign.
        "pub fn cap(n: i32) -> i32 {\n    if n >= 12 {\n        return -n;\n    }\n    n\n}\n",
        "pub fn cap(n: i32) -> i32 {\n    if n >= 12 {\n        return --10;\n    }\n    n\n}\n",
        // Another parameter.
        "pub fn cap(n: u32, k: u32) -> u32 {\n    if n >= 12 {\n        return k;\n    }\n    n\n}\n",
        // An `else if` chain.
        "pub fn cap(n: u32) -> u32 {\n    if n > 150 { 100 } else if n > 9 { 9 } else { n }\n}\n",
    ] {
        assert!(
            BranchAgreement::read(&owner(body), 2, "n").is_none(),
            "{body}"
        );
    }
}

#[test]
fn the_function_is_found_by_its_line_in_the_file() {
    let source = "fn first(n: u32) -> u32 {\n    if n >= 3 { 3 } else { n }\n}\n\nmod inner {\n    /// Caps.\n    pub fn cap(n: u32) -> u32 {\n        if n >= 12 {\n            return 10;\n        }\n        n\n    }\n}\n";
    let first = BranchAgreement::read_in_file(source, 2, "n");
    assert!(first.as_ref().is_some_and(|read| read.agrees_at(3)));
    assert!(first.as_ref().is_some_and(|read| !read.agrees_at(10)));
    let second = BranchAgreement::read_in_file(source, 8, "n");
    assert!(second.as_ref().is_some_and(|read| read.agrees_at(10)));
    assert!(second.as_ref().is_some_and(|read| !read.agrees_at(3)));
    // No function holds the line, or no such line.
    assert!(BranchAgreement::read_in_file(source, 4, "n").is_none());
    assert!(BranchAgreement::read_in_file(source, 99, "n").is_none());
}
