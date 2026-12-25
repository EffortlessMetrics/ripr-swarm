#![cfg(not(ripr_lib_test_skip = "analysis::body_memo"))]
use super::*;
use std::cell::Cell;

#[test]
fn answers_are_read_once_per_body_and_name() {
    let memo = BodyMemo::new();
    let reads = Cell::new(0);
    let ask = |body: &str, name: &str| {
        memo.get_or_read(body, name, || {
            reads.set(reads.get() + 1);
            format!("{body}/{name}")
        })
    };
    assert_eq!(ask("a", "x"), "a/x");
    assert_eq!(ask("a", "x"), "a/x");
    assert_eq!(reads.get(), 1);
    // Another name or another body is another question.
    assert_eq!(ask("a", "y"), "a/y");
    assert_eq!(ask("b", "x"), "b/x");
    assert_eq!(reads.get(), 3);
}

#[test]
fn the_oldest_answer_is_dropped_and_read_again() {
    let memo = BodyMemo::new();
    let reads = Cell::new(0);
    for name in ["a", "b", "c", "d", "e", "a"] {
        let answer = memo.get_or_read("body", name, || {
            reads.set(reads.get() + 1);
            name.to_string()
        });
        assert_eq!(answer, name);
    }
    assert_eq!(reads.get(), 6);
}
