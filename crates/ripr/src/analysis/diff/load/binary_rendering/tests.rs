#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::{BinarySourceSection, binary_source_sections, take_text_sections, text_pathspecs};

const TEXT_LIB: &[u8] =
    b"diff --git a/src/lib.rs b/src/lib.rs\nindex 1..2 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-a\n+b\n";
const BINARY_LIB: &[u8] =
    b"diff --git a/src/lib.rs b/src/lib.rs\nindex 1..2 100644\nBinary files a/src/lib.rs and b/src/lib.rs differ\n";
const BINARY_LOGO: &[u8] =
    b"diff --git a/logo.png b/logo.png\nindex 3..4 100644\nBinary files a/logo.png and b/logo.png differ\n";
const BINARY_RENAME: &[u8] = b"diff --git a/src/one.rs b/src/uno.rs\nsimilarity index 90%\nrename from src/one.rs\nrename to src/uno.rs\nindex 5..6 100644\nBinary files a/src/one.rs and b/src/uno.rs differ\n";
const TEXT_RENAME: &[u8] = b"diff --git a/src/one.rs b/src/uno.rs\nsimilarity index 90%\nrename from src/one.rs\nrename to src/uno.rs\nindex 5..6 100644\n--- a/src/one.rs\n+++ b/src/uno.rs\n@@ -7 +7 @@\n-c\n+d\n";

fn patch(sections: &[&[u8]]) -> Vec<u8> {
    sections.concat()
}

fn paths(patch: &[u8]) -> Vec<Vec<String>> {
    binary_source_sections(patch)
        .into_iter()
        .map(|section| section.paths)
        .collect()
}

#[test]
fn only_a_binary_rendered_source_section_is_read_again() {
    let patch = patch(&[BINARY_LOGO, BINARY_LIB, TEXT_LIB, BINARY_RENAME]);
    let sections = binary_source_sections(&patch);
    assert_eq!(
        sections,
        [
            BinarySourceSection {
                bytes: BINARY_LOGO.len()..BINARY_LOGO.len() + BINARY_LIB.len(),
                paths: vec!["src/lib.rs".to_string()],
            },
            BinarySourceSection {
                bytes: patch.len() - BINARY_RENAME.len()..patch.len(),
                paths: vec!["src/one.rs".to_string(), "src/uno.rs".to_string()],
            },
        ]
    );
}

#[test]
fn a_binary_patch_payload_an_added_file_and_a_deletion_are_read_again() {
    let payload = b"diff --git a/src/lib.rs b/src/lib.rs\nindex 1..2 100644\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2D\n\nliteral 3\nKcmZQzWC8#H2LJ>B\n\n";
    assert_eq!(paths(payload), [["src/lib.rs"]]);
    let quoted = b"diff --git \"a/src/caf\\303\\251.rs\" \"b/src/caf\\303\\251.rs\"\nindex 1..2 100644\nBinary files \"a/src/caf\\303\\251.rs\" and \"b/src/caf\\303\\251.rs\" differ\n";
    assert_eq!(paths(quoted), [["src/caf\u{e9}.rs"]]);
    let added = b"diff --git a/src/new.rs b/src/new.rs\nnew file mode 100644\nindex 0..2\nBinary files /dev/null and b/src/new.rs differ\n";
    assert_eq!(paths(added), [["src/new.rs"]]);
    let deleted = b"diff --git a/src/old.rs b/src/old.rs\ndeleted file mode 100644\nindex 1..0\nBinary files a/src/old.rs and /dev/null differ\n";
    assert_eq!(paths(deleted), [["src/old.rs"]]);
    // A body line that quotes git's sentinel is not a rendering.
    let quoting = b"diff --git a/src/lib.rs b/src/lib.rs\nindex 1..2 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-x\n+Binary files a and b differ\n";
    assert!(paths(quoting).is_empty());
}

#[test]
fn an_unquoted_path_that_holds_a_side_prefix_is_read_whole() {
    let spaced = b"diff --git a/src/feature b/logic.rs b/src/feature b/logic.rs\nindex 1..2 100644\nBinary files a/src/feature b/logic.rs and b/src/feature b/logic.rs differ\n";
    assert_eq!(paths(spaced), [["src/feature b/logic.rs"]]);
}

#[test]
fn a_type_change_takes_the_section_with_the_same_mode_and_blob_lines() {
    // A symlink replaced by a regular file: one `diff --git` line, twice.
    let link_gone = b"diff --git a/src/link.rs b/src/link.rs\ndeleted file mode 120000\nindex 32bc..0000\n--- a/src/link.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-lib.rs\n\\ No newline at end of file\n";
    let file_binary = b"diff --git a/src/link.rs b/src/link.rs\nnew file mode 100644\nindex 0000..de82\nBinary files /dev/null and b/src/link.rs differ\n";
    let file_text = b"diff --git a/src/link.rs b/src/link.rs\nnew file mode 100644\nindex 0000..de82\n--- /dev/null\n+++ b/src/link.rs\n@@ -0,0 +1 @@\n+pub fn link() {}\n";
    let first = patch(&[link_gone, file_binary]);
    let sections = binary_source_sections(&first);
    assert_eq!(sections.len(), 1);
    assert_eq!(
        take_text_sections(first.clone(), &sections, &patch(&[link_gone, file_text])),
        patch(&[link_gone, file_text])
    );
    // A second read that holds only the other half is not taken.
    assert_eq!(
        take_text_sections(first.clone(), &sections, link_gone),
        first
    );
}

#[test]
fn pathspecs_are_literal_and_anchored_where_git_spells_the_paths() {
    let sections = binary_source_sections(&patch(&[BINARY_LIB, BINARY_RENAME]));
    assert_eq!(
        text_pathspecs(&sections, true),
        [
            ":(literal)src/lib.rs",
            ":(literal)src/one.rs",
            ":(literal)src/uno.rs"
        ]
    );
    assert_eq!(
        text_pathspecs(&sections[..1], false),
        [":(top,literal)src/lib.rs"]
    );
    let many: Vec<u8> = (0..200)
        .flat_map(|n| {
            format!(
                "diff --git a/src/f{n}.rs b/src/f{n}.rs\nBinary files a/src/f{n}.rs and b/src/f{n}.rs differ\n"
            )
            .into_bytes()
        })
        .collect();
    let many = binary_source_sections(&many);
    assert_eq!(many.len(), 200);
    assert!(text_pathspecs(&many, true).is_empty());
}

#[test]
fn a_text_section_replaces_the_binary_one_and_nothing_else_moves() {
    let first = patch(&[BINARY_LOGO, BINARY_LIB, BINARY_RENAME, BINARY_LOGO]);
    let sections = binary_source_sections(&first);
    // The second read is ordered differently and holds a section the first
    // did not ask for.
    let second = patch(&[TEXT_RENAME, BINARY_LOGO, TEXT_LIB]);
    assert_eq!(
        take_text_sections(first, &sections, &second),
        patch(&[BINARY_LOGO, TEXT_LIB, TEXT_RENAME, BINARY_LOGO])
    );
}

#[test]
fn a_section_that_is_not_text_stays_binary() {
    let first = patch(&[BINARY_LIB, BINARY_RENAME]);
    let sections = binary_source_sections(&first);
    let nul = b"diff --git a/src/lib.rs b/src/lib.rs\nindex 1..2 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-a\0\n+b\0\n";
    for second in [
        &nul[..],
        // Git answered binary again, or did not answer for the path.
        BINARY_LIB,
        b"",
    ] {
        assert_eq!(
            take_text_sections(first.clone(), &sections, second),
            first,
            "{:?}",
            String::from_utf8_lossy(second)
        );
    }
    // Bytes that are not UTF-8 are text to git, so they are taken.
    let latin1 = b"diff --git a/src/lib.rs b/src/lib.rs\nindex 1..2 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-// caf\xe9\n+// th\xe9\n";
    assert_eq!(
        take_text_sections(first.clone(), &sections, latin1),
        patch(&[latin1, BINARY_RENAME])
    );
    // One section taken, the other left.
    assert_eq!(
        take_text_sections(first.clone(), &sections, &patch(&[nul, TEXT_RENAME])),
        patch(&[BINARY_LIB, TEXT_RENAME])
    );
}

/// Two sections under one header cannot be told apart, so one text answer
/// replaces only the first, and a path is asked for once.
#[test]
fn one_text_section_answers_one_binary_section() {
    let first = patch(&[BINARY_LIB, BINARY_LIB]);
    let sections = binary_source_sections(&first);
    assert_eq!(text_pathspecs(&sections, true), [":(literal)src/lib.rs"]);
    assert_eq!(
        take_text_sections(first, &sections, TEXT_LIB),
        patch(&[TEXT_LIB, BINARY_LIB])
    );
}

#[test]
fn pathspecs_are_named_up_to_the_limit() {
    let section = |n: usize| BinarySourceSection {
        bytes: 0..0,
        paths: vec![format!("src/f{n}.rs")],
    };
    for (count, named) in [(128, 128), (129, 0)] {
        let sections: Vec<_> = (0..count).map(section).collect();
        assert_eq!(text_pathspecs(&sections, true).len(), named, "{count}");
    }
}
