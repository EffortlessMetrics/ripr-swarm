#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::diff"))]
use super::strip_hunk_section_headings;

fn stripped(patch: &[u8]) -> Vec<u8> {
    let mut patch = patch.to_vec();
    strip_hunk_section_headings(&mut patch);
    patch
}

#[test]
fn a_heading_is_removed_and_the_ranges_are_kept() {
    assert_eq!(
        stripped(b"@@ -3,2 +3 @@ fn price() {\n-a\n+b\n@@ -9 +8,0 @@ impl Fee\n-c\n"),
        b"@@ -3,2 +3 @@\n-a\n+b\n@@ -9 +8,0 @@\n-c\n"
    );
}

#[test]
fn a_patch_without_headings_is_unchanged() {
    for patch in [
        &b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n"[..],
        b"@@ -1 +1 @@",
        b"@@ -1 +1 @@\r\n-a\r\n",
        b"",
        b"\n\n",
    ] {
        assert_eq!(
            stripped(patch),
            patch,
            "{:?}",
            String::from_utf8_lossy(patch)
        );
    }
}

#[test]
fn only_a_line_that_starts_as_a_hunk_header_is_cut() {
    // Body lines carry their marker first, so header-shaped content stays.
    // A header git did not write (no ranges, a combined `@@@`) stays too.
    for patch in [
        &b"+@@ -1 +1 @@ kept\n"[..],
        b"-@@ -1 +1 @@ kept\n",
        b" @@ -1 +1 @@ kept\n",
        b"@@ malformed header @@ kept\n",
        b"@@@ -1 -1 +1 @@@ kept\n",
        b"@@ -1, +1 @@ kept\n",
        b"@@ -1 +1 @@kept\n",
    ] {
        assert_eq!(
            stripped(patch),
            patch,
            "{:?}",
            String::from_utf8_lossy(patch)
        );
    }
}

#[test]
fn a_final_header_without_a_newline_and_non_utf8_headings_are_cut() {
    assert_eq!(stripped(b"@@ -1 +1 @@ tail"), b"@@ -1 +1 @@");
    assert_eq!(stripped(b"@@ -1 +1 @@ caf\xe9\n+x\n"), b"@@ -1 +1 @@\n+x\n");
}

#[test]
fn a_crlf_header_keeps_its_carriage_return() {
    assert_eq!(
        stripped(b"@@ -3,2 +3 @@ fn price() {\r\n-a\r\n+b\r\n"),
        b"@@ -3,2 +3 @@\r\n-a\r\n+b\r\n"
    );
    assert_eq!(stripped(b"@@ -1 +1 @@ tail\r"), b"@@ -1 +1 @@\r");
}
