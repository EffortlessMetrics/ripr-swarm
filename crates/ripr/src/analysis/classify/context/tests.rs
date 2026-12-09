#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::context"))]
use super::*;
use crate::domain::{DeltaKind, ProbeFamily, ProbeId, SourceLocation};
use std::path::PathBuf;

#[test]
fn probe_context_carries_probe_owner_and_related_tests() {
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:test".to_string()),
        location: SourceLocation::new(PathBuf::from("src/lib.rs"), 1, 1),
        owner: None,
        family: ProbeFamily::StaticUnknown,
        delta: DeltaKind::Unknown,
        before: None,
        after: Some("let value = total;".to_string()),
        expression: "let value = total;".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };

    let index = RustIndex::default();
    let context = ProbeContext::new(&probe, None, Vec::new(), false, &index, false);

    assert_eq!(context.probe.id.0, "probe:test");
    assert!(context.owner_fn.is_none());
    assert!(context.related_tests.is_empty());
}

/// #8664: a context built without a run-scoped scan (as the repo-seam arm
/// readings build one per seam) still scans each test file once per index,
/// not once per question.
#[test]
fn contexts_without_a_run_scan_share_the_index_scan() {
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:test".to_string()),
        location: SourceLocation::new(PathBuf::from("src/lib.rs"), 1, 1),
        owner: None,
        family: ProbeFamily::StaticUnknown,
        delta: DeltaKind::Unknown,
        before: None,
        after: Some("let value = total;".to_string()),
        expression: "let value = total;".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let test_file = PathBuf::from("tests/score.rs");
    let source = "use mycrate::score;\n#[test]\nfn scores() {\n    assert_eq!(score(2), 4);\n}\n";
    let mut index = RustIndex::default();
    // The owner's own crate, so `use mycrate::score;` is a local import.
    index.package_names.insert("mycrate".to_string());
    index.insert_file_only(
        test_file.clone(),
        crate::analysis::rust_index::summarize_file(test_file.clone(), source.to_string()),
    );
    super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
    for _ in 0..2 {
        let context = ProbeContext::new(&probe, None, Vec::new(), false, &index, false);
        for _ in 0..2 {
            assert!(
                !context.test_file_imports_foreign_callee_name(&test_file, source, "score"),
                "a crate-local import and no macro leave the bare call bound"
            );
        }
    }
    let scans = super::super::macro_item_names::SCAN_COUNT.with(|count| count.get());
    assert_eq!(scans, 1, "four questions over one index scan the file once");
}
