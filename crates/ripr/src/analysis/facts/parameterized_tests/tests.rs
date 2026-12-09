#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::facts"))]
use super::FunctionSourceRole;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_dir(name: &str) -> Result<TempDir, Box<dyn Error>> {
    let stamp = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-{name}-{stamp}"));
    fs::create_dir_all(&root)?;
    Ok(TempDir(root))
}

#[test]
fn explicit_test_case_attributes_feed_the_ordinary_rust_index() -> Result<(), Box<dyn Error>> {
    let root = temp_dir("test-case-attributes")?;
    fs::create_dir_all(root.0.join("tests"))?;
    fs::write(
        root.0.join("Cargo.toml"),
        "[package]\nname='test-case-fixture'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    fs::write(
        root.0.join("tests/parameterized.rs"),
        r#"
fn helper(value: i32) -> i32 {
    value * 2
}

#[rstest]
#[case(1, 2)]
fn rstest_case(input: i32, expected: i32) {
    assert_eq!(helper(input), expected);
}

#[test_case(2, 4)]
fn test_case_case(input: i32, expected: i32) {
    assert_eq!(helper(input), expected);
}

#[test_case::test_case(3, 6)]
fn qualified_test_case(input: i32, expected: i32) {
    assert_eq!(helper(input), expected);
}

#[test_case(9)]
fn assertion_text_is_not_an_assertion(value: i32) {
    // assert_eq!(value, 9)
    let text = "assert_eq!(value, 9)";
    let _ = (value, text);
}

#[case(7)]
fn orphan_case(input: i32) {
    assert_eq!(helper(input), input);
}

#[test]
fn ordinary_test() {
    assert_eq!(helper(4), 8);
}
"#,
    )?;

    let index =
        crate::analysis::facts::build_index(&root.0, &[PathBuf::from("tests/parameterized.rs")])?;
    let test_names = index
        .tests()
        .iter()
        .map(|test| test.name.as_str())
        .collect::<Vec<_>>();

    assert_eq!(index.functions().len(), 7);
    assert_eq!(
        test_names,
        vec![
            "rstest_case",
            "test_case_case",
            "qualified_test_case",
            "assertion_text_is_not_an_assertion",
            "ordinary_test"
        ]
    );
    assert!(
        index
            .functions()
            .iter()
            .find(|function| function.name == "helper")
            .is_some_and(|function| function.source_role == FunctionSourceRole::Production),
        "unannotated helper must remain production role"
    );
    assert!(
        index
            .functions()
            .iter()
            .find(|function| function.name == "orphan_case")
            .is_some_and(|function| function.source_role == FunctionSourceRole::Production),
        "a case row without an explicit test harness must not be promoted"
    );

    let test_case = index
        .tests()
        .iter()
        .find(|test| test.name == "test_case_case")
        .ok_or("missing unqualified test-case fact")?;
    assert!(
        test_case
            .attrs
            .iter()
            .any(|attribute| attribute.contains("test_case"))
    );
    assert!(!test_case.assertions.is_empty());
    assert_eq!(
        test_case
            .literals
            .iter()
            .map(|literal| literal.value.as_str())
            .collect::<Vec<_>>(),
        vec!["2", "4"]
    );

    let qualified = index
        .tests()
        .iter()
        .find(|test| test.name == "qualified_test_case")
        .ok_or("missing qualified test-case fact")?;
    assert_eq!(
        qualified
            .literals
            .iter()
            .map(|literal| literal.value.as_str())
            .collect::<Vec<_>>(),
        vec!["3", "6"]
    );

    let false_positive = index
        .tests()
        .iter()
        .find(|test| test.name == "assertion_text_is_not_an_assertion")
        .ok_or("missing comment/string test-case fact")?;
    assert!(
        false_positive.assertions.is_empty(),
        "comments and strings must not be promoted as parser-backed assertions"
    );

    let file = index
        .files()
        .get(Path::new("tests/parameterized.rs"))
        .ok_or("missing file facts")?;
    assert_eq!(
        file.tests
            .iter()
            .map(|test| test.name.as_str())
            .collect::<Vec<_>>(),
        test_names
    );
    Ok(())
}

#[test]
fn cached_index_also_promotes_explicit_test_case_functions() -> Result<(), Box<dyn Error>> {
    let root = temp_dir("cached-test-case-attributes")?;
    let file = PathBuf::from("tests/cached_parameterized.rs");
    let source = br#"
#[test_case(1)]
#[test_case(2)]
fn stacked_test_case(value: i32) {
    assert_eq!(value, value);
}
"#
    .to_vec();
    let files = [(file.clone(), source)];

    let cold = crate::analysis::facts::build_index_from_loaded_files_with_cache_and_test_harnesses(
        &root.0,
        &files,
        &[],
    )?;
    let warm = crate::analysis::facts::build_index_from_loaded_files_with_cache_and_test_harnesses(
        &root.0,
        &files,
        &[],
    )?;

    for index in [&cold.index, &warm.index] {
        assert_eq!(
            index
                .tests()
                .iter()
                .filter(|test| test.name == "stacked_test_case")
                .count(),
            1
        );
        assert_eq!(
            index.files().get(&file).map(|facts| {
                facts
                    .tests
                    .iter()
                    .filter(|test| test.name == "stacked_test_case")
                    .count()
            }),
            Some(1)
        );
    }
    assert_eq!(cold.file_fact_cache.hits, 0);
    assert_eq!(warm.file_fact_cache.hits, 1);
    Ok(())
}
