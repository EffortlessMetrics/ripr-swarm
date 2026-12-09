#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;

/// The std-process imports are a property of the file. Reading them per
/// function walked the whole tree once per test, so a file of many tests
/// cost the product of its test count and its size.
#[test]
fn a_file_of_many_tests_reads_its_process_imports_once() {
    let mut source = String::from("use std::process as p;\n");
    for index in 0..40 {
        source.push_str(&format!(
            "#[test]\nfn t{index}() {{\n    assert_eq!(f({index}), {index});\n}}\n"
        ));
    }
    STD_PROCESS_NAME_SCANS.with(|count| count.set(0));
    let pins = owner_pin_assertions(&source, TRUSTED_MACRO_NAMES);
    assert!(pins.parsed);
    assert_eq!(STD_PROCESS_NAME_SCANS.with(std::cell::Cell::get), 1);
}

/// The per-file read must still see a renamed `std::process` for every
/// test: a root `p::exit(0)` ends the test before a later assertion.
#[test]
fn a_renamed_process_import_still_ends_each_test_before_its_assertions() {
    let source = "use std::process as p;\n#[test]\nfn a() {\n    p::exit(0);\n    assert_eq!(f(1), 1);\n}\n#[test]\nfn b() {\n    assert_eq!(f(2), 2);\n}\n";
    let pins = owner_pin_assertions(source, TRUSTED_MACRO_NAMES);
    let admitted = |name: &str| {
        pins.functions
            .iter()
            .find(|(key, _)| key.2 == name)
            .map(|(_, function)| function.assertions.values().filter(|v| v.is_ok()).count())
    };
    assert_eq!(admitted("a"), Some(0), "{:?}", pins.functions.keys());
    assert_eq!(admitted("b"), Some(1), "{:?}", pins.functions.keys());
}
