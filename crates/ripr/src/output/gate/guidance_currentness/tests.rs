#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{is_commit_id, merges};

#[test]
fn only_a_merged_in_parent_counts_as_the_same_change() {
    let merge = "tree t\nparent base\nparent pr\nauthor a\n\nparent message\n";
    assert!(merges(merge, "pr"));
    assert!(!merges(merge, "base"));
    assert!(!merges(merge, "message"));
    assert!(!merges("tree t\nparent pr\nauthor a\n\nfix\n", "pr"));
}

#[test]
fn a_revision_name_is_not_a_commit_id() {
    assert!(is_commit_id(&"a1".repeat(20)));
    assert!(!is_commit_id("HEAD"));
    assert!(!is_commit_id(&"z1".repeat(20)));
}
