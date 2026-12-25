#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::owners_tests::extract_tests;
use super::super::related_tests::PythonRelatedCandidate;
use super::*;
use crate::analysis::diff::ChangedLine;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::thread::ThreadId;

fn tests_of(count: usize) -> Vec<PythonTest> {
    let source: String = (0..count)
        .map(|index| format!("def test_{index}():\n    assert price({index}) == {index}\n\n\n"))
        .collect();
    extract_tests(Path::new("tests/test_pricing.py"), &source)
}

fn changed(count: usize) -> Vec<ChangedFile> {
    (0..count)
        .map(|index| ChangedFile {
            path: PathBuf::from(format!("module_{index}.py")),
            added_lines: vec![ChangedLine {
                line: index + 1,
                new_side_line: index + 1,
                text: format!("LIMIT = {index}"),
            }],
            removed_lines: Vec::new(),
        })
        .collect()
}

/// Each file's path and the thread that classified it.
fn classified(files: usize, tests: usize) -> Vec<(PathBuf, ThreadId)> {
    let tests = tests_of(tests);
    let files = changed(files);
    let files: Vec<&ChangedFile> = files.iter().collect();
    classify_each(&files, &tests, |file, _| {
        (file.path.clone(), std::thread::current().id())
    })
}

/// A large run leaves the calling thread and still answers in diff order, so
/// the findings read as the serial run wrote them.
#[test]
fn a_large_run_classifies_on_the_workers_in_diff_order() {
    let answers = classified(24, PARALLEL_RELATION_MIN_TESTS);
    let paths: Vec<PathBuf> = answers.iter().map(|(path, _)| path.clone()).collect();
    let expected: Vec<PathBuf> = changed(24).into_iter().map(|file| file.path).collect();
    assert_eq!(paths, expected);
    let here = std::thread::current().id();
    assert!(answers.iter().all(|(_, thread)| *thread != here));
}

#[test]
fn a_small_run_and_a_single_file_stay_on_the_calling_thread() {
    let here = std::thread::current().id();
    for (files, tests) in [
        (24, PARALLEL_RELATION_MIN_TESTS - 1),
        (1, PARALLEL_RELATION_MIN_TESTS),
    ] {
        let threads: BTreeSet<bool> = classified(files, tests)
            .into_iter()
            .map(|(_, thread)| thread == here)
            .collect();
        assert_eq!(
            threads,
            BTreeSet::from([true]),
            "{files} files, {tests} tests"
        );
    }
}

/// The worker sees the run's cancellation: a cancelled run must stop inside a
/// file as the serial loop did.
#[test]
fn a_worker_reads_the_runs_cancellation_token() {
    let tests = tests_of(PARALLEL_RELATION_MIN_TESTS);
    let files = changed(4);
    let files: Vec<&ChangedFile> = files.iter().collect();
    let token = cancellation::AnalysisCancellationToken::new();
    let seen = cancellation::with_optional_token(Some(&token), || {
        classify_each(&files, &tests, |_, _| {
            cancellation::current_token().is_some()
        })
    });
    assert_eq!(seen, vec![true; 4]);
}

/// The memo a worker gets answers what one built from the tests answers.
#[test]
fn a_shared_index_memo_answers_like_a_fresh_one() -> Result<(), String> {
    let tests = tests_of(8);
    let source = "def price(value):\n    return value\n";
    let owners = super::super::owners_tests::extract_owners(Path::new("pricing.py"), source);
    let owner = owners.first().ok_or("the fixture defines one owner")?;
    let indexes = SharedTestIndexes::new(&tests);
    let named = |candidates: Vec<PythonRelatedCandidate<'_>>| {
        candidates
            .into_iter()
            .map(|candidate| candidate.test.qualified_name.clone())
            .collect::<Vec<_>>()
    };
    let shared = named(indexes.memo().candidates(owner, &tests));
    assert_eq!(shared.len(), 8);
    assert_eq!(
        shared,
        named(RelatedCandidateMemo::default().candidates(owner, &tests))
    );
    Ok(())
}
