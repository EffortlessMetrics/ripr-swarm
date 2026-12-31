#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]
use super::{calls_name, calls_owner, names_only_as_call_head, names_owner_outside_its_calls};

#[test]
fn the_head_of_an_owner_call_is_not_a_mention() {
    for text in [
        "assert_eq!(max(&[3, 9]), 9);",
        "assert_eq!(count::<u8>(&[]), 0);",
        "assert_eq!(crate::sum(&[]), 0);",
        "assert_eq!(max (&[1]), 1, \"max of one\");",
        "assert_eq!(count::<Vec<u8>>(&[]), 0);",
    ] {
        assert!(
            !names_owner_outside_its_calls(text, text_owner(text)),
            "{text}"
        );
    }
}

#[test]
fn a_method_a_name_or_a_path_segment_still_mentions_the_owner() {
    for (text, owner) in [
        (
            "assert_eq!(max(&a), a.iter().copied().max().unwrap());",
            "max",
        ),
        ("assert_eq!(v.iter().sum::<u32>(), 3);", "sum"),
        ("assert_eq!(count, 3);", "count"),
        ("assert_eq!(count::LIMIT, 3);", "count"),
    ] {
        assert!(names_owner_outside_its_calls(text, owner), "{text}");
    }
}

#[test]
fn a_longer_word_containing_the_owner_is_not_a_mention() {
    assert!(!names_owner_outside_its_calls(
        "assert_eq!(maximum(&[3]), 3);",
        "max"
    ));
}

#[test]
fn a_changed_expression_that_recurses_calls_its_owner() {
    assert!(calls_owner("n + cut(n - 1)", "cut"));
    assert!(calls_owner("3 * self::cut(n - 2)", "cut"));
    assert!(!calls_owner("a.iter().copied().max().unwrap_or(1)", "max"));
    assert!(!calls_owner("cutoff(n)", "cut"));
    assert!(!calls_owner("// cut(1)\nn", "cut"));
}

#[test]
fn a_changed_call_names_its_callee_only_as_a_call_head() {
    for text in [
        "store(&mut self.rows, key, value + 1)",
        "self.rows.store(key, value)",
        "store::<u32>(rows, 1)",
        "store!(rows, 1)",
        "store(a) + store (b)",
    ] {
        assert!(names_only_as_call_head(text, "store"), "{text}");
    }
    for text in [
        "store.insert(key, value)",
        "store(a) + store",
        "Store::store",
        "storage(a)",
        "\"store(\"",
        "",
    ] {
        assert!(!names_only_as_call_head(text, "store"), "{text}");
    }
}

#[test]
fn a_local_named_like_the_callee_does_not_call_it() {
    assert!(!calls_name("assert_eq!(store.len(), 1);", "store"));
    assert!(!calls_name(
        "assert_eq!(store.get(\"a\"), Some(1));",
        "store"
    ));
    assert!(!calls_name(
        "assert_eq!(restore(1), 1); // store(1)",
        "store"
    ));
    assert!(calls_name(
        "assert_eq!({ store(&mut rows, \"a\", 1); rows.len() }, 1);",
        "store"
    ));
    assert!(calls_name("assert_eq!(cache.store(1), ());", "store"));
}

fn text_owner(text: &str) -> &'static str {
    ["max", "count", "sum"]
        .into_iter()
        .find(|owner| text.contains(owner))
        .unwrap_or("max")
}
