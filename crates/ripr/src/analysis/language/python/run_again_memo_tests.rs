#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Work counts for the facts a file's changed lines share (#20592).

use super::classify::{PythonNoBehaviorContext, classify_change_with_value_origins};
use super::owners_tests::{extract_owners, extract_tests};
use super::related_tests::RelatedCandidateMemo;
use super::{Finding, run_again_memo, source_utils};
use std::path::Path;

/// `count` calls itself back through `label`, or does not. The functions
/// after them make the file long enough for its line index to be kept.
fn module(label: &str) -> String {
    let filler: String = (0..120)
        .map(|n| format!("def filler_{n}(value):\n    return value * {n} + {n}\n\n\n"))
        .collect();
    format!(
        "def count(n):\n    low = n + 1\n    high = n + 2\n    if n > 3:\n        return label(low)\n    return high\n\n\ndef label(n):\n    return {label}\n\n\n{filler}"
    )
}

const EDITS: [(usize, &str, &str); 3] = [
    (2, "    low = n + 1", "    low = n + 5"),
    (3, "    high = n + 2", "    high = n + 6"),
    (4, "    if n > 3:", "    if n > 7:"),
];

/// Every edit classified in order, with one memo for the run or with none.
fn classify(source: &str, shared: bool) -> Result<Vec<Finding>, String> {
    let file = Path::new("subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(
        Path::new("test_subject.py"),
        "from subject import count\n\n\ndef test_count():\n    assert count(1) == 3\n    assert count(5) == 6\n",
    );
    let mut memo = RelatedCandidateMemo::default();
    let mut origins = crate::value_origins::ValueOrigins::default();
    EDITS
        .iter()
        .map(|(line, new, old)| {
            classify_change_with_value_origins(
                file,
                *line,
                new,
                Some(old),
                &owners,
                &tests,
                PythonNoBehaviorContext::default(),
                Some(source),
                &mut origins,
                shared.then_some(&mut memo),
            )
            .ok_or_else(|| format!("line {line} should classify"))
        })
        .collect()
}

#[test]
fn a_function_is_asked_once_whether_it_runs_again() -> Result<(), String> {
    for label in ["n", "count(n - 5)"] {
        let source = module(label);
        let before = run_again_memo::reads();
        let shared = classify(&source, true)?;
        assert_eq!(
            run_again_memo::reads() - before,
            1,
            "three changed lines of one function, label returns {label}"
        );
        assert_eq!(shared, classify(&source, false)?, "label returns {label}");
    }
    Ok(())
}

#[test]
fn another_text_of_the_file_is_asked_again() -> Result<(), String> {
    let file = Path::new("subject.py");
    let mut memo = RelatedCandidateMemo::default();
    for (label, runs_again) in [("n", false), ("count(n - 5)", true), ("n", false)] {
        let source = module(label);
        let owners = extract_owners(file, &source);
        let count = owners
            .iter()
            .find(|owner| owner.name == "count")
            .ok_or("no function count")?;
        let marked = memo.marked_if_run_again(count, &owners, Some(&source));
        assert_eq!(marked.is_some(), runs_again, "label returns {label}");
        assert!(
            memo.marked_if_run_again(count, &owners, None).is_none(),
            "no source, no answer"
        );
    }
    Ok(())
}

#[test]
fn the_readers_of_a_changed_line_index_the_file_once() -> Result<(), String> {
    let source = module("n");
    let before = source_utils::indexed_bytes();
    classify(&source, true)?;
    let read = source_utils::indexed_bytes() - before;
    // The facts of the file index it once; three changed lines add only the
    // short texts around them.
    assert!(
        read < 2 * source.len(),
        "read {read} bytes for line indexes of a {} byte file",
        source.len()
    );
    Ok(())
}

#[test]
fn a_kept_line_index_answers_for_its_own_text_only() {
    let first = "a = 1\n".repeat(1000);
    let second = "bb = 22\n".repeat(1000);
    for (text, width) in [(&first, 6), (&second, 8), (&first, 6), (&first, 6)] {
        let index = source_utils::SourceText::new(text);
        assert_eq!(index.line_for_offset(0), 1);
        assert_eq!(index.line_for_offset(500 * width), 501);
        assert_eq!(index.line_for_offset(500 * width - 1), 500);
    }
}
