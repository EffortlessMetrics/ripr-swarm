#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::diff"))]
use super::MnemonicSides;
use crate::analysis::diff::{parse_unified_diff, parse_unified_diff_bounded_with_metadata};

/// A plain section (no `diff --git` header) after a mnemonic section
/// names a real `w/` directory; it must not inherit the earlier section's
/// prefix reading.
#[test]
fn a_later_plain_section_keeps_its_real_directory() -> Result<(), String> {
    let input = "diff --git i/src/first.rs w/src/first.rs\n--- i/src/first.rs\n+++ w/src/first.rs\n@@ -1 +1 @@\n-old\n+new\n--- w/lib.rs\n+++ w/lib.rs\n@@ -2 +2 @@\n-before\n+after\n--- w/src/first.rs\n+++ w/src/first.rs\n@@ -3 +3 @@\n-x\n+y\n";
    let bounded = parse_unified_diff_bounded_with_metadata(input)?;
    for (route, files) in [
        ("unbounded", parse_unified_diff(input)),
        ("bounded", bounded.changed_files),
    ] {
        let seen: Vec<(String, Vec<usize>)> = files
            .iter()
            .map(|file| {
                (
                    file.path.to_string_lossy().replace('\\', "/"),
                    file.added_lines.iter().map(|line| line.line).collect(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("src/first.rs".to_string(), vec![1]),
                ("w/lib.rs".to_string(), vec![2]),
                ("w/src/first.rs".to_string(), vec![3]),
            ],
            "{route}"
        );
    }
    Ok(())
}

#[test]
fn mnemonic_pairs_over_one_path_are_respelled() {
    for (raw, canonical) in [
        (
            "diff --git i/src/lib.rs w/src/lib.rs",
            "diff --git a/src/lib.rs b/src/lib.rs",
        ),
        (
            "diff --git w/src/lib.rs c/src/lib.rs\r",
            "diff --git a/src/lib.rs b/src/lib.rs\r",
        ),
        (
            "diff --git c/my file.rs i/my file.rs",
            "diff --git a/my file.rs b/my file.rs",
        ),
        (
            "diff --git \"o/s\\303\\251.rs\" \"w/s\\303\\251.rs\"",
            "diff --git \"a/s\\303\\251.rs\" \"b/s\\303\\251.rs\"",
        ),
        ("diff --git i/é.rs w/é.rs", "diff --git a/é.rs b/é.rs"),
    ] {
        let sides = MnemonicSides::of_header(raw);
        assert_eq!(
            sides.as_ref().map(MnemonicSides::canonical_header),
            Some(canonical),
            "{raw}"
        );
        assert_eq!(sides.as_ref().map(MnemonicSides::raw_header), Some(raw));
    }
}

#[test]
fn other_headers_keep_their_reading() {
    for raw in [
        // Canonical and prefix-free patches.
        "diff --git a/src/lib.rs b/src/lib.rs",
        "diff --git src/lib.rs src/lib.rs",
        // A real `i/` directory under `--no-prefix`: one token twice.
        "diff --git i/lib.rs i/lib.rs",
        // Different paths: a rename or two real directories.
        "diff --git i/old.rs w/new.rs",
        "diff --git i/lib.rs w/lib.rs.bak",
        // Not a mnemonic pair.
        "diff --git w/lib.rs w/lib.rs",
        "diff --git x/lib.rs y/lib.rs",
        "diff --git 1/lib.rs 2/lib.rs",
        "diff --git old/lib.rs new/lib.rs",
        // Mixed quoting, an empty path, other header kinds.
        "diff --git \"i/lib.rs\" w/lib.rs",
        "diff --git i/ w/",
        "diff --cc i/lib.rs w/lib.rs",
        "--- i/lib.rs",
    ] {
        assert_eq!(MnemonicSides::of_header(raw), None, "{raw}");
    }
}

#[test]
fn only_this_sections_own_markers_are_respelled() -> Result<(), String> {
    let sides = MnemonicSides::of_header("diff --git i/src/lib.rs w/src/lib.rs")
        .ok_or("header not recognized")?;
    for (raw, canonical) in [
        ("--- i/src/lib.rs", "--- a/src/lib.rs"),
        ("+++ w/src/lib.rs", "+++ b/src/lib.rs"),
        (
            "+++ w/src/lib.rs\t2026-01-01",
            "+++ b/src/lib.rs\t2026-01-01",
        ),
        // The other side's letter, the null device and other lines stay.
        ("--- w/src/lib.rs", "--- w/src/lib.rs"),
        ("+++ i/src/lib.rs", "+++ i/src/lib.rs"),
        ("--- /dev/null", "--- /dev/null"),
        // Another path under the same letter is not this section's.
        ("--- i/lib.rs", "--- i/lib.rs"),
        ("+++ w/src/lib.rs.orig", "+++ w/src/lib.rs.orig"),
        ("+++ w/src/lib.rs\r", "+++ b/src/lib.rs\r"),
        ("+++ b/src/lib.rs", "+++ b/src/lib.rs"),
        ("rename from i/src/lib.rs", "rename from i/src/lib.rs"),
    ] {
        assert_eq!(sides.canonical_marker(raw), canonical, "{raw}");
    }
    // Git quotes a path the same way in the header and its markers.
    let quoted = MnemonicSides::of_header("diff --git \"i/s\\303\\251.rs\" \"w/s\\303\\251.rs\"")
        .ok_or("quoted header not recognized")?;
    assert_eq!(
        quoted.canonical_marker("+++ \"w/s\\303\\251.rs\""),
        "+++ \"b/s\\303\\251.rs\""
    );
    assert_eq!(
        quoted.canonical_marker("+++ w/s\\303\\251.rs"),
        "+++ w/s\\303\\251.rs"
    );
    Ok(())
}
