#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::unscoped_diff_note;
use super::unscoped_subject::REFUSAL_SPOTS as SPOTS;

#[test]
fn unreadable_diff_says_no_base_could_be_found() {
    let note = unscoped_diff_note(None, None, SPOTS).unwrap_or_default();
    assert!(note.contains("could not tell which lines you changed"));
    assert!(note.contains("no base to compare against could be found"));
    assert!(note.contains("--base <ref>"));
}

#[test]
fn an_explicit_base_is_named_when_its_diff_cannot_be_read() {
    let unreadable = unscoped_diff_note(None, Some("no-such-ref"), SPOTS).unwrap_or_default();
    assert!(unreadable.contains("could not read a diff against `no-such-ref`"));
    assert!(!unreadable.contains("no base to compare against could be found"));
    let empty = unscoped_diff_note(Some(&[]), Some("main"), SPOTS).unwrap_or_default();
    assert!(empty.contains("nothing differs from `main`"));
}

#[test]
fn empty_diff_says_nothing_differs_from_the_base() {
    let note = unscoped_diff_note(Some(&[]), None, SPOTS).unwrap_or_default();
    assert!(note.contains("could not tell which lines you changed"));
    assert!(note.contains("nothing differs from the base"));
}

#[test]
fn a_readable_nonempty_diff_adds_no_note() {
    let files = crate::analysis::parse_unified_diff(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-a\n+b\n",
    );
    assert!(!files.is_empty(), "fixture must parse to a changed file");
    assert_eq!(unscoped_diff_note(Some(&files), None, SPOTS), None);
    assert_eq!(unscoped_diff_note(Some(&files), Some("main"), SPOTS), None);
}

/// #13701: a readable diff that changes no Rust production line says so
/// in its own words, not as an unreadable change.
#[test]
fn a_diff_with_no_rust_production_line_says_it_touches_none() {
    let files = crate::analysis::parse_unified_diff(
        "diff --git a/tests/t.rs b/tests/t.rs\n--- a/tests/t.rs\n+++ b/tests/t.rs\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-a\n+b\n",
    );
    assert_eq!(files.len(), 2, "fixture must parse to two changed files");
    let note = unscoped_diff_note(Some(&files), None, SPOTS).unwrap_or_default();
    assert!(note.contains("touches no Rust production code"), "{note}");
    assert!(
        note.contains("the spots below are not narrowed to it"),
        "{note}"
    );
    assert!(
        !note.contains("could not tell which lines you changed"),
        "{note}"
    );
}
