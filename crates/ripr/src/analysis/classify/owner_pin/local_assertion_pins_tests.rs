#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::{AssertionRefusal, LOCAL_PIN_READS};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter, run_memo};
use std::path::{Path, PathBuf};

/// Reading one test's in-file refusals reads every assertion of its file. A
/// file of many tests under one gated `mod` declaration asked again for each
/// test, so its cost was the product of its test count and its size.
#[test]
fn the_tests_of_a_file_share_one_reading_of_its_assertions() -> Result<(), String> {
    let mut source = String::from("fn f(n: u32) -> u32 { n }\n");
    for index in 0..12 {
        source.push_str(&format!(
            "#[test]\nfn t{index}() {{\n    if f(0) == 0 {{\n        assert_eq!(f(1), 1);\n    }}\n    assert_eq!(f({index}), {index});\n}}\n"
        ));
    }
    let path = Path::new("src/gated.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(path, &source)?;
    let mut index = RustIndex::default();
    index.insert_file(PathBuf::from(path), facts, true);
    let tests = index.tests();
    assert_eq!(tests.len(), 12, "premise: every test is read");

    let read_all = || {
        LOCAL_PIN_READS.with(|count| count.set(0));
        let refusals = tests
            .iter()
            .map(|test| AssertionRefusal::test_local_refusals(test, &index))
            .collect::<Vec<_>>();
        (refusals, LOCAL_PIN_READS.with(std::cell::Cell::get))
    };
    // Without a run scope nothing is kept: the control for both numbers.
    let (alone, alone_reads) = read_all();
    assert_eq!(alone_reads, 12);
    let _run = run_memo::enter();
    let (shared, shared_reads) = read_all();
    assert_eq!(shared_reads, 1);

    assert_eq!(format!("{shared:?}"), format!("{alone:?}"));
    // Each test still gets its own answer: one refused and one admitted.
    for refusals in shared {
        let refusals = refusals.ok_or("the file is indexed")?;
        assert_eq!(
            refusals.iter().map(Option::is_some).collect::<Vec<_>>(),
            [true, false]
        );
    }
    Ok(())
}
