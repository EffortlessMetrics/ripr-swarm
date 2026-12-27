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
    let scaled_header = "pub fn scaled<T>(value: T) -> u64";
    assert!(headers.removed_line_is_moved_header(scaled_header, true));
    assert!(
        !headers.removed_line_is_moved_header(
            "pub fn scaled_by<T>(value: T, factor: u64) -> u64",
            false
        )
    );
    assert!(!headers.removed_line_is_moved_header("    v * 2", false));
    let renamed = BASE.replace("pub fn scaled<", "pub fn rescaled<");
    let headers = FunctionHeaders::of(Some(&renamed), Some(BASE));
    assert!(!headers.removed_line_is_moved_header(scaled_header, false));
}

#[test]
fn a_signature_line_attribute_edit_is_not_a_moved_header() {
    const BASE: &str = "pub fn f(a: i32, t: i32) -> i32 {\n    a + t\n}\n";
    for (added_signature, label) in [
        ("#[must_use] pub fn f(a: i32, t: i32) -> i32 {", "must_use"),
        (
            "#[cfg(feature = \"x\")] pub fn f(a: i32, t: i32) -> i32 {",
            "cfg",
        ),
    ] {
        let changed = BASE.replacen("pub fn f(a: i32, t: i32) -> i32 {", added_signature, 1);
        let headers = FunctionHeaders::of(Some(&changed), Some(BASE));
        assert!(
            !headers.removed_line_is_moved_header("pub fn f(a: i32, t: i32) -> i32 {", false),
            "{label}"
        );
    }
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
    assert!(!headers.removed_line_is_moved_header("let x = fnv_hash(value);", false));
    assert!(!headers.removed_line_is_moved_header("// fn scaled helper", false));
}

#[test]
fn a_header_changed_only_in_lifetimes_or_a_trailing_comma_is_signature_only() {
    let base = "fn first(x: &str, y: &str) -> &str {\n    x\n}\n";
    for changed in [
        "fn first<'a>(x: &'a str, y: &str) -> &'a str {\n    x\n}\n",
        "fn first<'a, 'b: 'a>(x: &'a str, y: &'b str) -> &'a str {\n    x\n}\n",
        "fn first(x: &str, y: &str,) -> &str {\n    x\n}\n",
    ] {
        let headers = FunctionHeaders::of(Some(changed), Some(base));
        assert!(headers.is_signature_only_header_line(1), "{changed}");
        assert!(
            headers.visibility_only_header_name(1).is_none(),
            "{changed}"
        );
        assert!(!headers.is_unchanged_header_line(1), "{changed}");
        assert!(!headers.is_signature_only_header_line(2), "{changed}");
        assert!(
            headers.removed_line_is_signature_only_header(
                "fn first(x: &str, y: &str) -> &str {",
                |_| true
            )
        );
    }
}

#[test]
fn a_visibility_change_is_set_aside_only_when_no_other_file_spells_the_name() {
    let base = "fn first(x: &str, y: &str) -> &str {\n    x\n}\n";
    for changed in [
        "pub(crate) fn first(x: &str, y: &str) -> &str {\n    x\n}\n",
        "pub fn first<'a>(x: &'a str, y: &str) -> &'a str {\n    x\n}\n",
    ] {
        let headers = FunctionHeaders::of(Some(changed), Some(base));
        assert!(!headers.is_signature_only_header_line(1), "{changed}");
        assert_eq!(
            headers.visibility_only_header_name(1),
            Some("first"),
            "{changed}"
        );
        let removed = "fn first(x: &str, y: &str) -> &str {";
        assert!(headers.removed_line_is_signature_only_header(removed, |_| false));
        assert!(!headers.removed_line_is_signature_only_header(removed, |_| true));
    }
    // In an inline module a sibling module of the same file can glob-import
    // it, so the change keeps its probe.
    let base = "mod a {\n    fn drop<T>(_x: T) -> u8 {\n        1\n    }\n}\n";
    let changed = "mod a {\n    pub(crate) fn drop<T>(_x: T) -> u8 {\n        1\n    }\n}\n";
    let headers = FunctionHeaders::of(Some(changed), Some(base));
    assert!(headers.visibility_only_header_name(2).is_none());
    assert!(!headers.is_signature_only_header_line(2));
}

#[test]
fn spells_word_matches_whole_words_only() {
    assert!(super::spells_word("use a::*;\nlet x = drop(1);", "drop"));
    assert!(!super::spells_word("let x = dropped(1); undrop();", "drop"));
}

#[test]
fn bounds_types_qualifiers_and_parameters_are_not_signature_only() {
    let base = "pub fn show<T: std::fmt::Display>(x: T) -> String {\n    x.to_string()\n}\n";
    for changed in [
        base.replace("Display", "Debug"),
        base.replace("<T: std::fmt::Display>", "<T: std::fmt::Display + Clone>"),
        base.replace("pub fn", "pub async fn"),
        base.replace("pub fn", "pub const fn"),
        base.replace("(x: T)", "(x: T, _y: u8)"),
        base.replace("-> String", "-> Box<str>"),
        base.replace(") -> String {", ") -> String\nwhere\n    T: Clone,\n{"),
    ] {
        let headers = FunctionHeaders::of(Some(&changed), Some(base));
        for line in 1..=4 {
            assert!(!headers.is_signature_only_header_line(line), "{changed}");
        }
        assert!(!headers.removed_line_is_signature_only_header(
            "pub fn show<T: std::fmt::Display>(x: T) -> String {",
            |_| false
        ));
        for line in 1..=4 {
            assert!(
                headers.visibility_only_header_name(line).is_none(),
                "{changed}"
            );
        }
    }
}
