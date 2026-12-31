#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]
use super::{is_another_local, names_field, only_reads_field};

fn reads(line: &str) -> bool {
    only_reads_field([line].into_iter(), "size")
}

#[test]
fn a_line_that_reads_the_field_is_told_from_one_that_sets_it() {
    for line in [
        "self.size + self.cap",
        "self . size == other.size",
        "a.size <= 3",
        "self.size.min(3)",
    ] {
        assert!(reads(line), "{line}");
    }
    for line in [
        "self.size = 3",
        "self.size += 3",
        "self.size <<= 1",
        "Item { size: self.size + 1 }",
        "self.size()",
        "size + 1",
        "0..size",
        "\"self.size\"",
        "self.sizes",
    ] {
        assert!(!reads(line), "{line}");
    }
}

#[test]
fn a_line_that_set_the_field_before_the_change_still_counts_as_setting_it() {
    assert!(!only_reads_field(
        ["log(self.size)", "self.size = 3"].into_iter(),
        "size"
    ));
}

#[test]
fn a_local_that_holds_something_else_is_a_namesake() {
    for body in [
        "let size = item.total().to_string().len();",
        "let size = 2;",
        "let mut size: usize = items.len();",
        "let size = item.total() / 100;",
        "let size = 1 + item.total();",
        "let size = item.total();\nlet size = 2;",
        "let size = { item.total(); 2 };",
    ] {
        assert!(is_another_local(body, "size", Some("total")), "{body}");
    }
    for body in [
        "let size = item.total();",
        "let size = Item { size: 9, cap: 5 }.total();",
        "let size = total(&item)?;",
        "let size = item.total().unwrap();",
        "let size = item.total().expect(\"a total\");",
        "let size = made.size;",
        "let total = item.total();",
        "outlet size = 2;",
        "let resize = 2;",
    ] {
        assert!(!is_another_local(body, "size", Some("total")), "{body}");
    }
}

#[test]
fn the_value_the_owner_is_called_on_does_not_name_the_field() {
    for text in [
        "assert_eq!(Item { size: 9, cap: 5 }.total().to_string().len(), 2);",
        "assert_eq!(Item { size: 9, cap: 5 }.clone().total(), 45);",
        "assert_eq!(total(&Item { size: 9, cap: 5 }), 45);",
        "assert_eq!(total(item.size), 45);",
        "assert_eq!(Item { size: 9, cap: 5 }.total(), 45, \"size\");",
    ] {
        assert!(!names_field(text, "size", Some("total"), false), "{text}");
    }
    for text in [
        "assert_eq!(item.size, 9);",
        "assert_eq!(item.doubled(), Item { size: 18, cap: 5 });",
        "assert_eq!(item.doubled(), Item { size: 18, cap: 5 }.into());",
        "assert_eq!(size, 9);",
        "assert_eq!(item.to_string(), \"size 9\");",
    ] {
        assert!(names_field(text, "size", Some("total"), false), "{text}");
    }
}

#[test]
fn a_namesake_local_counts_only_where_the_field_is_named() {
    assert!(!names_field(
        "assert_eq!(size, 2);",
        "size",
        Some("total"),
        true
    ));
    assert!(names_field(
        "assert_eq!(item.size, size);",
        "size",
        Some("total"),
        true
    ));
}
