#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]

use super::RefusalMemo;
use crate::analysis::classify::AssertionRefusal;
use crate::analysis::facts::{OracleFact, RustIndex, TestSummary};
use crate::analysis::rust_index::summarize_file;
use std::cell::Cell;
use std::path::PathBuf;

fn index_with_two_assertions() -> RustIndex {
    let source = "#[test]\nfn adds() {\n    assert_eq!(1 + 1, 2);\n    assert_eq!(2 + 2, 4);\n}\n";
    let path = PathBuf::from("tests/adds.rs");
    let facts = summarize_file(path.clone(), source.to_string());
    let mut index = RustIndex::default();
    index.extend_tests(facts.tests.iter().cloned());
    index.insert_file_only(path, facts);
    index
}

fn only_test(index: &RustIndex) -> Result<&TestSummary, String> {
    index
        .tests()
        .iter()
        .find(|test| test.name == "adds" && test.assertions.len() == 2)
        .ok_or_else(|| "a test with two assertions is indexed".to_string())
}

/// #19968: the probes of a run share one answer per assertion, and nothing
/// that is not that assertion of that index reads it.
#[test]
fn an_indexed_assertion_is_read_once_and_nothing_else_borrows_its_answer() -> Result<(), String> {
    let index = index_with_two_assertions();
    let test = only_test(&index)?;
    let memo = RefusalMemo::default();
    let reads = Cell::new(0usize);
    let ask = |test: &TestSummary, assertion: &OracleFact, index: &RustIndex, matches: bool| {
        let before = reads.get();
        let answer = memo.get_or_read(test, assertion, index, matches, || {
            reads.set(before + 1);
            Some(AssertionRefusal::UnresolvedModule(format!(
                "read {}",
                before + 1
            )))
        });
        (answer, reads.get() - before)
    };
    let (first, second) = (&test.assertions[0], &test.assertions[1]);

    let (held, paid) = ask(test, first, &index, false);
    assert_eq!(paid, 1, "the first question reads");
    assert_eq!(ask(test, first, &index, false), (held.clone(), 0));

    // Another assertion and the other macro policy have answers of their own.
    let (other, paid) = ask(test, second, &index, false);
    assert_eq!(paid, 1);
    assert_ne!(other, held);
    let (bounded, paid) = ask(test, first, &index, true);
    assert_eq!(paid, 1);
    assert_ne!(bounded, held);
    assert_eq!(ask(test, first, &index, true), (bounded, 0));

    // A view of the test is not the indexed test: its body may differ.
    let view = test.clone();
    for _ in 0..2 {
        assert_eq!(ask(&view, &view.assertions[0], &index, false).1, 1);
    }
    // Nor is an assertion the test does not hold.
    let borrowed = first.clone();
    for _ in 0..2 {
        assert_eq!(ask(test, &borrowed, &index, false).1, 1);
    }
    // The memo is bound to the first index it was asked about.
    let another = index_with_two_assertions();
    let twin = only_test(&another)?;
    for _ in 0..2 {
        assert_eq!(ask(twin, &twin.assertions[0], &another, false).1, 1);
    }
    assert_eq!(ask(test, first, &index, false), (held, 0));
    Ok(())
}
