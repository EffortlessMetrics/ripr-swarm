#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::related_tests"))]
use super::*;

#[test]
fn given_annotations_when_reading_head_then_std_name_is_unqualified_only() {
    assert_eq!(
        annotation_head("Vec<(&'static str, TestFlags)>").as_deref(),
        Some("Vec")
    );
    assert_eq!(
        annotation_head("&mut HashSet<u8>").as_deref(),
        Some("HashSet")
    );
    assert_eq!(annotation_head("&'a String").as_deref(), Some("String"));
    assert_eq!(annotation_head("std::vec::Vec<u8>"), None);
    assert_eq!(annotation_head("impl Iterator<Item = u8>"), None);
    assert_eq!(annotation_head("(Vec<u8>, u8)"), None);
}

#[test]
fn given_masked_body_when_scanning_spellings_then_dotted_and_path_forms_differ() {
    assert_eq!(
        method_spellings("a.contains(x); b . contains (y);", "contains"),
        vec![true, true]
    );
    assert_eq!(
        method_spellings("case(T::contains); v.contains(x);", "contains"),
        vec![false, true]
    );
    assert!(method_spellings("not_contains(x); contains_all(y);", "contains").is_empty());
}

#[test]
fn given_reference_self_types_when_stripping_then_only_prefix_goes() {
    assert_eq!(strip_reference_prefix("&Vec<u32>"), "Vec<u32>");
    assert_eq!(strip_reference_prefix("& mut Vec<u32>"), "Vec<u32>");
    assert_eq!(strip_reference_prefix("&mut Vec<u32>"), "Vec<u32>");
    assert_eq!(strip_reference_prefix("other::Vec<u32>"), "other::Vec<u32>");
}

#[test]
fn given_impl_self_types_when_checking_reach_then_deref_and_blanket_block() {
    for reaches in [
        "[u8]",
        "&[T]",
        "&mut [u8; 4]",
        "str",
        "&str",
        "dyn Any",
        "T",
    ] {
        assert!(impl_self_reaches_std(reaches), "{reaches}");
    }
    for named in ["Unit", "Vec<u8>", "Wrapper<T>", "Tx"] {
        assert!(!impl_self_reaches_std(named), "{named}");
    }
}
