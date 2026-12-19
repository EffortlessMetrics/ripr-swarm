#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
use super::FunctionHeaders;

const BASE: &str = "pub fn scaled<T>(value: T) -> u64\nwhere\n    T: Into<u64>,\n{\n    let v: u64 = value.into();\n    v * 2\n}\n";

const EXTRACTED: &str = "pub fn scaled<T>(value: T) -> u64\nwhere\n    T: Into<u64>,\n{\n    scaled_by(value, 2)\n}\n\npub fn scaled_by<T>(value: T, factor: u64) -> u64\nwhere\n    T: Into<u64>,\n{\n    let v: u64 = value.into();\n    v * factor\n}\n";

#[test]
fn extracted_helper_reads_unchanged_and_new_headers() {
    let headers = FunctionHeaders::of(Some(EXTRACTED), Some(BASE));
    for line in 1..=4 {
        assert!(headers.is_unchanged_header_line(line), "line {line}");
        assert!(!headers.is_header_of_function_absent_at_base(line));
    }
    for line in 8..=11 {
        assert!(
            headers.is_header_of_function_absent_at_base(line),
            "line {line}"
        );
        assert!(!headers.is_unchanged_header_line(line));
    }
    for line in [5, 6, 7, 12, 13, 14] {
        assert!(!headers.is_unchanged_header_line(line), "body line {line}");
        assert!(!headers.is_header_of_function_absent_at_base(line));
    }
}

#[test]
fn changed_bound_or_signature_is_not_unchanged() {
    for changed in [
        BASE.replace("T: Into<u64>,", "T: Into<u64> + Copy,"),
        BASE.replace("(value: T)", "(value: T, _extra: u8)"),
        BASE.replace("-> u64\n", "-> u128\n"),
        BASE.replace("pub fn", "pub(crate) fn"),
        BASE.replace("pub fn", "pub async fn"),
    ] {
        let headers = FunctionHeaders::of(Some(&changed), Some(BASE));
        for line in 1..=4 {
            assert!(!headers.is_unchanged_header_line(line), "{changed}");
            assert!(!headers.is_header_of_function_absent_at_base(line));
        }
    }
}

#[test]
fn ambiguous_or_unreadable_sides_judge_nothing() {
    let twice = format!("{BASE}mod inner {{\n{BASE}}}\n");
    let unparsable = format!("{EXTRACTED}fn broken( {{\n");
    for (new, old) in [
        (twice.as_str(), BASE),
        (EXTRACTED, twice.as_str()),
        (unparsable.as_str(), BASE),
        (EXTRACTED, unparsable.as_str()),
    ] {
        let headers = FunctionHeaders::of(Some(new), Some(old));
        for line in 1..=20 {
            assert!(!headers.is_unchanged_header_line(line), "{new}");
            assert!(
                !headers.is_header_of_function_absent_at_base(line) || new == EXTRACTED,
                "{new}"
            );
        }
    }
    let none = FunctionHeaders::of(Some(EXTRACTED), None);
    assert!(!none.is_unchanged_header_line(2));
    assert!(!none.is_header_of_function_absent_at_base(8));
}

#[test]
fn a_removed_header_line_for_an_unchanged_function_is_a_move_not_a_rename() {
    let headers = FunctionHeaders::of(Some(EXTRACTED), Some(BASE));
    assert!(headers.removed_line_is_moved_header("pub fn scaled<T>(value: T) -> u64"));
    assert!(
        !headers.removed_line_is_moved_header("pub fn scaled_by<T>(value: T, factor: u64) -> u64")
    );
    assert!(!headers.removed_line_is_moved_header("    v * 2"));
    let renamed = BASE.replace("pub fn scaled<", "pub fn rescaled<");
    let headers = FunctionHeaders::of(Some(&renamed), Some(BASE));
    assert!(!headers.removed_line_is_moved_header("pub fn scaled<T>(value: T) -> u64"));
}

#[test]
fn a_line_shared_with_body_code_or_another_item_is_not_a_header_line() {
    let base = "fn f(x: u8) -> u8 { x }\n";
    let new = "fn f(x: u8) -> u8 { x + 1 }\n";
    let headers = FunctionHeaders::of(Some(new), Some(base));
    assert!(!headers.is_unchanged_header_line(1));
    let base = "#[inline] fn g(x: u8) -> u8 {\n    x\n}\n";
    let new = "#[inline(always)] fn g(x: u8) -> u8 {\n    x\n}\n";
    let headers = FunctionHeaders::of(Some(new), Some(base));
    assert!(!headers.is_unchanged_header_line(1));
}

#[test]
fn removed_lines_that_only_embed_fn_as_a_token_are_not_moved_headers() {
    let headers = FunctionHeaders::of(Some(EXTRACTED), Some(BASE));
    assert!(!headers.removed_line_is_moved_header("let x = fnv_hash(value);"));
    assert!(!headers.removed_line_is_moved_header("// fn scaled helper"));
}
