#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "config"))]
use super::*;

#[test]
fn syntax_highlighted_fixture_path_is_probable_fixture() {
    assert!(is_probable_fixture_or_data_path(Path::new(
        "tests/syntax-tests/highlighted/Python/battest.py"
    )));
}

#[test]
fn ordinary_src_path_is_not_probable_fixture() {
    assert!(!is_probable_fixture_or_data_path(Path::new("src/app.py")));
}

#[test]
fn excluded_pattern_matches_repository_relative_globs() {
    let patterns = vec!["tests/syntax-tests/**".to_string()];
    assert!(path_matches_preview_excluded_patterns(
        &patterns,
        Path::new("tests/syntax-tests/highlighted/x.py")
    ));
    assert!(!path_matches_preview_excluded_patterns(
        &patterns,
        Path::new("src/app.py")
    ));
}
