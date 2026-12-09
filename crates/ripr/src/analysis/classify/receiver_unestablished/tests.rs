#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::receiver_unestablished"))]
use super::is_test;
use crate::analysis::rust_index::summarize_file;
use std::path::PathBuf;

/// Two same-named tests in sibling modules share name and file; only the
/// start line says which one a related-test row is.
#[test]
fn a_related_row_names_one_of_two_same_named_tests_by_its_start_line() -> Result<(), String> {
    let file = PathBuf::from("src/lib.rs");
    let source =
        "mod first {\n#[test] fn checks() {}\n}\nmod second {\n#[test] fn checks() {}\n}\n";
    let facts = summarize_file(file.clone(), source.to_string());
    let [first, second] = facts.tests.as_slice() else {
        return Err(format!("premise: two tests, got {}", facts.tests.len()));
    };
    assert_eq!(first.name, second.name);
    assert_ne!(first.start_line, second.start_line);
    assert!(is_test("checks", &file, first.start_line, first));
    assert!(!is_test("checks", &file, first.start_line, second));
    assert!(!is_test("checks", &file, second.start_line, first));
    Ok(())
}
