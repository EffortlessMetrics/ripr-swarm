use crate::analysis::classify::owner_pin::loop_range_bound::{
    LoopRangeBoundPin, pinned_run_discriminates,
};
use crate::analysis::facts::SourceText;
use crate::analysis::rust_index::TestSummary;
use crate::analysis::syntax::loop_accumulator::loop_range_bound_at;
use std::path::PathBuf;

fn empty_test() -> TestSummary {
    TestSummary {
        name: "t".to_string(),
        file: PathBuf::from("t.rs"),
        start_line: 1,
        end_line: 1,
        body: SourceText::owned(""),
        calls: Vec::new().into(),
        assertions: Vec::new(),
        literals: Vec::new().into(),
        attrs: Vec::new().into(),
        nested_fn_names: Vec::new().into(),
        let_bindings: Vec::new().into(),
        generated: None,
    }
}

const SUM_TO: &str = "fn sum_to(n: u32) -> u32 {
    let mut acc = 0;
    for i in 1..n {
        acc += i;
    }
    acc
}\n";

#[test]
fn wrong_expected_on_both_folds_does_not_discriminate() -> Result<(), String> {
    let changed_line = 2;
    let bound = loop_range_bound_at(SUM_TO, changed_line)
        .ok_or_else(|| "loop_range_bound_at(SUM_TO, 2) returned None".to_string())?;
    let pin = LoopRangeBoundPin {
        changed_line,
        owner_body: SUM_TO,
        old_owner_body: SUM_TO,
        bound: &bound,
        expected: "99",
        old_line: "    for i in 1..=n {",
        new_line: "    for i in 1..n {",
    };
    assert!(!pinned_run_discriminates(
        &empty_test(),
        None,
        "sum_to(5)",
        "sum_to",
        &pin,
    ));
    Ok(())
}

#[test]
fn expected_must_match_exactly_one_fold_total() -> Result<(), String> {
    let changed_line = 2;
    let bound = loop_range_bound_at(SUM_TO, changed_line)
        .ok_or_else(|| "loop_range_bound_at(SUM_TO, 2) returned None".to_string())?;
    let pin = LoopRangeBoundPin {
        changed_line,
        owner_body: SUM_TO,
        old_owner_body: SUM_TO,
        bound: &bound,
        expected: "10",
        old_line: "    for i in 1..n {",
        new_line: "    for i in 1..=n {",
    };
    assert!(pinned_run_discriminates(
        &empty_test(),
        None,
        "sum_to(5)",
        "sum_to",
        &pin,
    ));
    Ok(())
}
