#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::*;
use proptest::prelude::*;

#[test]
fn parses_added_lines() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-a\n+b\n c\n";
    let files = parse_unified_diff(diff);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, PathBuf::from("src/lib.rs"));
    assert_eq!(files[0].added_lines[0].line, 1);
    assert_eq!(files[0].added_lines[0].text, "b");
}

#[test]
fn parses_removed_and_context_lines_across_multiple_hunks() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,3 +3,3 @@\n old_keep\n-old_remove\n+new_add\n next_keep\n@@ -10,2 +10,3 @@\n-old_again\n+new_again\n+new_tail\n unchanged\n";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    let file = &files[0];
    assert_eq!(file.path, PathBuf::from("src/lib.rs"));
    assert_eq!(file.removed_lines.len(), 2);
    assert_eq!(file.removed_lines[0].line, 4);
    assert_eq!(file.removed_lines[0].text, "old_remove");
    assert_eq!(file.removed_lines[1].line, 10);
    assert_eq!(file.removed_lines[1].text, "old_again");

    assert_eq!(file.added_lines.len(), 3);
    assert_eq!(file.added_lines[0].line, 4);
    assert_eq!(file.added_lines[0].text, "new_add");
    assert_eq!(file.added_lines[1].line, 10);
    assert_eq!(file.added_lines[1].text, "new_again");
    assert_eq!(file.added_lines[2].line, 11);
    assert_eq!(file.added_lines[2].text, "new_tail");
}

#[test]
fn ignores_headers_without_valid_hunk_coordinates() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ malformed header @@\n-removed\n+added\n";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    let file = &files[0];
    assert!(file.removed_lines.is_empty());
    assert!(file.added_lines.is_empty());
}

#[test]
fn tracks_multiple_files_in_single_diff() {
    let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,1 +1,1 @@\n-a\n+b\ndiff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -5,1 +5,2 @@\n-old\n+new\n+extra\n";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path, PathBuf::from("src/a.rs"));
    assert_eq!(files[0].added_lines.len(), 1);
    assert_eq!(files[1].path, PathBuf::from("src/b.rs"));
    assert_eq!(files[1].added_lines.len(), 2);
}

#[test]
fn ignores_diff_metadata_lines_that_start_with_pluses_or_dashes() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,1 @@\n-legacy\n+current\n";

    let files = parse_unified_diff(diff);
    assert_eq!(files.len(), 1);
    assert_eq!(
        files[0].added_lines,
        vec![ChangedLine {
            line: 1,
            new_side_line: 1,
            text: "current".to_string()
        }]
    );
    assert_eq!(
        files[0].removed_lines,
        vec![ChangedLine {
            line: 1,
            new_side_line: 1,
            text: "legacy".to_string()
        }]
    );
}

#[test]
fn parses_new_file_diff_with_dev_null_source() {
    let diff = "diff --git a/src/new.rs b/src/new.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/new.rs\n@@ -0,0 +1,2 @@\n+pub fn answer() -> u32 {\n+    42\n";

    let files = parse_unified_diff(diff);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, PathBuf::from("src/new.rs"));
    assert_eq!(files[0].removed_lines.len(), 0);
    assert_eq!(files[0].added_lines.len(), 2);
    assert_eq!(files[0].added_lines[0].line, 1);
    assert_eq!(files[0].added_lines[1].line, 2);
}

#[test]
fn parses_git_quoted_new_paths_with_spaces() {
    let diff = "diff --git \"a/src/price rules.rs\" \"b/src/price rules.rs\"\n--- \"a/src/price rules.rs\"\n+++ \"b/src/price rules.rs\"\n@@ -7,1 +7,1 @@\n-old\n+new\n";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, PathBuf::from("src/price rules.rs"));
    assert_eq!(files[0].removed_lines[0].line, 7);
    assert_eq!(files[0].removed_lines[0].text, "old");
    assert_eq!(files[0].added_lines[0].line, 7);
    assert_eq!(files[0].added_lines[0].text, "new");
}

#[test]
fn parses_git_quoted_new_paths_with_escaped_characters() {
    let diff = "diff --git \"a/src/tab\\tquote\\\".rs\" \"b/src/tab\\tquote\\\".rs\"\n--- \"a/src/tab\\tquote\\\".rs\"\n+++ \"b/src/tab\\tquote\\\".rs\"\n@@ -1,1 +1,1 @@\n-old\n+new\n";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, PathBuf::from("src/tab\tquote\".rs"));
    assert_eq!(files[0].added_lines[0].line, 1);
}

#[test]
fn parses_git_quoted_new_paths_with_octal_escapes() {
    let diff = "diff --git \"a/src/price\\040rules.rs\" \"b/src/price\\040rules.rs\"\n--- \"a/src/price\\040rules.rs\"\n+++ \"b/src/price\\040rules.rs\"\n@@ -1,1 +1,1 @@\n-old\n+new\n";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, PathBuf::from("src/price rules.rs"));
    assert_eq!(files[0].added_lines[0].line, 1);
}

#[test]
fn ignores_unclosed_quoted_new_path_marker() {
    let diff = "diff --git \"a/src/lib.rs\" \"b/src/lib.rs\"\n--- \"a/src/lib.rs\"\n+++ \"b/src/lib.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n";

    let files = parse_unified_diff(diff);

    assert!(files.is_empty());
}

#[test]
fn parses_unquoted_new_paths_with_tab_metadata() {
    let diff =
        "--- src/lib.rs\t2026-01-01\n+++ src/lib.rs\t2026-01-02\n@@ -2,1 +2,1 @@\n-old\n+new\n";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, PathBuf::from("src/lib.rs"));
    assert_eq!(files[0].added_lines[0].line, 2);
}

#[test]
fn keeps_payload_that_looks_like_file_markers_in_current_hunk() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n old\n--- removed payload not a file marker\n+++ added payload not a file marker\n";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, PathBuf::from("src/lib.rs"));
    assert_eq!(files[0].removed_lines.len(), 1);
    assert_eq!(files[0].removed_lines[0].line, 2);
    assert_eq!(
        files[0].removed_lines[0].text,
        "-- removed payload not a file marker"
    );
    assert_eq!(files[0].added_lines.len(), 1);
    assert_eq!(files[0].added_lines[0].line, 2);
    assert_eq!(
        files[0].added_lines[0].text,
        "++ added payload not a file marker"
    );
}

#[test]
fn malformed_hunk_header_resets_hunk_state() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,1 +1,1 @@
-old
+new
@@ malformed header @@
--- metadata should be ignored
+++ metadata should be ignored
+line should be ignored
-dropped should be ignored
";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    assert_eq!(files[0].added_lines.len(), 1);
    assert_eq!(files[0].removed_lines.len(), 1);
}

#[test]
fn malformed_hunk_header_allows_following_plain_file_section() {
    let diff = "--- src/a.rs
+++ src/a.rs
@@ -1,1 +1,1 @@
-old a
+new a
@@ malformed header @@
--- metadata should be ignored
+++ metadata should be ignored
--- src/b.rs
+++ src/b.rs
@@ -5,1 +5,1 @@
-old b
+new b
";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path, PathBuf::from("src/a.rs"));
    assert_eq!(files[0].added_lines.len(), 1);
    assert_eq!(files[0].removed_lines.len(), 1);
    assert_eq!(files[1].path, PathBuf::from("src/b.rs"));
    assert_eq!(files[1].added_lines[0].line, 5);
    assert_eq!(files[1].added_lines[0].text, "new b");
    assert_eq!(files[1].removed_lines[0].line, 5);
    assert_eq!(files[1].removed_lines[0].text, "old b");
}

#[test]
fn valid_hunk_after_malformed_hunk_still_parses() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ malformed header @@
+ignored
-dropped
@@ -4,1 +4,1 @@
-old
+new
";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    assert_eq!(
        files[0].removed_lines,
        vec![ChangedLine {
            line: 4,
            new_side_line: 4,
            text: "old".to_string()
        }]
    );
    assert_eq!(
        files[0].added_lines,
        vec![ChangedLine {
            line: 4,
            new_side_line: 4,
            text: "new".to_string()
        }]
    );
}

#[test]
fn ignores_deleted_file_hunks_without_new_path_marker() {
    let diff = "diff --git a/src/old.rs b/src/old.rs
deleted file mode 100644
--- a/src/old.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-old
-lines
";

    let files = parse_unified_diff(diff);
    assert!(files.is_empty());
}

#[test]
fn metadata_counts_deleted_file_sections_without_registering_new_files() {
    let deleted = "diff --git a/src/old.rs b/src/old.rs
deleted file mode 100644
--- a/src/old.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-old
-lines
";
    let parsed = parse_unified_diff_with_metadata(deleted);
    assert!(parsed.changed_files.is_empty());
    assert_eq!(parsed.deleted_file_count, 1);
    assert_eq!(parsed.deleted_paths, vec![PathBuf::from("src/old.rs")]);

    let empty = "diff --git a/src/empty.rs b/src/empty.rs\ndeleted file mode 100644\n";
    let parsed = parse_unified_diff_with_metadata(empty);
    assert!(parsed.changed_files.is_empty());
    assert_eq!(parsed.deleted_file_count, 1);

    let binary = "diff --git a/src/blob.bin b/src/blob.bin\nBinary files a/src/blob.bin and /dev/null differ\n";
    let parsed = parse_unified_diff_with_metadata(binary);
    assert!(parsed.changed_files.is_empty());
    assert_eq!(parsed.deleted_file_count, 1);
    assert_eq!(parsed.deleted_paths, vec![PathBuf::from("src/blob.bin")]);

    let changed = parse_unified_diff_with_metadata(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n",
    );
    assert_eq!(changed.deleted_file_count, 0);
    assert!(changed.deleted_paths.is_empty());
    assert_eq!(changed.changed_files.len(), 1);
}

#[test]
fn binary_sections_record_their_own_decoded_path() {
    // #15324: the path comes from the section's header or rename/copy
    // metadata, through the same quoting and side-prefix rules as every
    // other section; a deleted binary file is a deletion instead.
    let diff = concat!(
        "diff --git a/src/tax.rs b/src/tax.rs\nindex 1..2 100644\n",
        "Binary files a/src/tax.rs and b/src/tax.rs differ\n",
        "diff --git a/src/new.rs b/src/new.rs\nnew file mode 100644\nindex 0..2\n",
        "Binary files /dev/null and b/src/new.rs differ\n",
        "diff --git a/src/gone.rs b/src/gone.rs\ndeleted file mode 100644\nindex 2..0\n",
        "Binary files a/src/gone.rs and /dev/null differ\n",
        "diff --git \"a/src/caf\\303\\251.rs\" \"b/src/caf\\303\\251.rs\"\nindex 1..2 100644\n",
        "Binary files \"a/src/caf\\303\\251.rs\" and \"b/src/caf\\303\\251.rs\" differ\n",
        "diff --git a/src/old.rs b/src/two.rs\nsimilarity index 80%\n",
        "rename from src/old.rs\nrename to src/two.rs\nindex 1..2 100644\n",
        "Binary files a/src/old.rs and b/src/two.rs differ\n",
        "diff --git i/src/m.rs w/src/m.rs\nindex 1..2 100644\n",
        "Binary files i/src/m.rs and w/src/m.rs differ\n",
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n",
        "@@ -1 +1 @@\n-old\n+new\n",
    );
    let parsed = parse_unified_diff_with_metadata(diff);
    assert_eq!(
        parsed.binary_paths,
        [
            "src/tax.rs",
            "src/new.rs",
            "src/café.rs",
            "src/two.rs",
            "src/m.rs"
        ]
        .map(PathBuf::from)
        .to_vec()
    );
    assert_eq!(parsed.deleted_paths, vec![PathBuf::from("src/gone.rs")]);
    assert!(
        !parsed.binary_paths.contains(&PathBuf::from("src/lib.rs")),
        "a text section is not binary"
    );
}

#[test]
fn metadata_does_not_count_null_or_traversal_old_paths_as_deletions() {
    let new_file = "diff --git a/src/new.rs b/src/new.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/new.rs\n";
    assert_eq!(
        parse_unified_diff_with_metadata(new_file).deleted_file_count,
        0
    );

    let traversal = "diff --git a/src/../escape.rs b/src/../escape.rs\ndeleted file mode 100644\n--- a/../../../etc/passwd\n+++ /dev/null\n";
    assert_eq!(
        parse_unified_diff_with_metadata(traversal).deleted_file_count,
        0
    );
    assert!(
        parse_unified_diff_with_metadata(traversal)
            .deleted_paths
            .is_empty()
    );
}

#[test]
fn metadata_counts_textual_headers_and_parsed_hunks_for_truncated_streams() {
    // #4375: the truncated-stream evidence. The issue repro — a valid
    // header block plus a valid `@@` hunk header, then EOF before any
    // hunk body line — must count as one truncated file section so the
    // pipeline can distinguish it from an empty input and from garbage.
    // A hunk header alone is not a parsed hunk.
    let truncated = "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,7 +1,7 @@\n";
    let parsed = parse_unified_diff_with_metadata(truncated);
    assert_eq!(parsed.truncated_file_sections, 1);
    assert_eq!(parsed.changed_files.len(), 1);
    assert!(parsed.changed_files[0].added_lines.is_empty());
    assert!(parsed.changed_files[0].removed_lines.is_empty());

    // The same header truncated before any `@@` header at all.
    let header_only = "diff --git a/x b/x\n--- a/x\n+++ b/x\n";
    let parsed = parse_unified_diff_with_metadata(header_only);
    assert_eq!(parsed.truncated_file_sections, 1);

    // The complete counterpart parses its hunk body.
    let complete = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n";
    let parsed = parse_unified_diff_with_metadata(complete);
    assert_eq!(parsed.truncated_file_sections, 0);

    // Two files, two hunks.
    let two = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,1 +1,1 @@\n-a\n+b\ndiff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -5,1 +5,2 @@\n-old\n+new\n+extra\n";
    let parsed = parse_unified_diff_with_metadata(two);
    assert_eq!(parsed.truncated_file_sections, 0);

    // Garbage and empty inputs carry no header evidence, so the existing
    // malformed_diff and no_scope arms stay authoritative for them.
    let parsed = parse_unified_diff_with_metadata("this is not a diff\n");
    assert_eq!(parsed.truncated_file_sections, 0);
    let parsed = parse_unified_diff_with_metadata("");
    assert_eq!(parsed.truncated_file_sections, 0);
}

#[test]
fn dirty_submodule_without_mode_header_counts_as_a_submodule() -> Result<(), String> {
    // A dirty submodule diffs with no `160000` header, only the
    // `Subproject commit <sha>-dirty` hunk body.
    let sha = "d218730df2a5e1b323f294571b25575a6afbfe86";
    let dirty = format!(
        "diff --git a/vendor/dep b/vendor/dep\n--- a/vendor/dep\n+++ b/vendor/dep\n@@ -1 +1 @@\n-Subproject commit {sha}\n+Subproject commit {sha}-dirty\n"
    );
    let parsed = parse_unified_diff_with_metadata(&dirty);
    assert_eq!(parsed.submodule_file_count, 1);

    // A dirty submodule the operator's scope excluded is not disclosed.
    let scoped = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-a\n+b\n{dirty}"
    );
    let parsed = parse_unified_diff_bounded_scoped(&scoped, |path| !path.starts_with("vendor"))?;
    assert_eq!(parsed.submodule_file_count, 0);
    assert_eq!(parsed.changed_files.len(), 1);
    let parsed = parse_unified_diff_bounded_scoped(&scoped, |_| true)?;
    assert_eq!(parsed.submodule_file_count, 1);

    // A regular file that quotes a full commit line is not a gitlink,
    // with or without a mode header.
    let quoted = format!(
        "diff --git a/docs/e.md b/docs/e.md\nindex 1111111..2222222 100644\n--- a/docs/e.md\n+++ b/docs/e.md\n@@ -1 +1 @@\n-Subproject commit {sha}\n+Subproject commit {sha}-dirty\n"
    );
    assert_eq!(
        parse_unified_diff_with_metadata(&quoted).submodule_file_count,
        0
    );
    let lone = format!(
        "diff --git a/docs/e.md b/docs/e.md\n--- a/docs/e.md\n+++ b/docs/e.md\n@@ -1 +1 @@\n-old\n+Subproject commit {sha}\n"
    );
    assert_eq!(
        parse_unified_diff_with_metadata(&lone).submodule_file_count,
        0
    );

    // Prose that merely starts the same way is not a gitlink.
    let prose = "diff --git a/notes.md b/notes.md\n--- a/notes.md\n+++ b/notes.md\n@@ -1 +1 @@\n-Subproject commit soon\n+Subproject commit later\n";
    let parsed = parse_unified_diff_with_metadata(prose);
    assert_eq!(parsed.submodule_file_count, 0);
    Ok(())
}

#[test]
fn metadata_counts_a_truncated_section_after_a_complete_hunk() {
    // #4375 review finding: per-section accounting. A complete hunk in
    // one file must not mask a later section whose stream ends right
    // after its `+++ ` header; global header/hunk counts would read the
    // mixed diff as complete.
    let mixed = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,1 +1,1 @@\n-old\n+new\ndiff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n";
    let parsed = parse_unified_diff_with_metadata(mixed);
    assert_eq!(parsed.truncated_file_sections, 1);
    assert_eq!(parsed.changed_files.len(), 2);
}

#[test]
fn metadata_counts_a_truncated_source_section_after_a_gitlink_section() {
    // #4375 review finding: the hunkless gitlink exemption must stay
    // scoped to the gitlink section. A valid hunkless gitlink followed
    // by a truncated source header must still count the truncated
    // source section; a global submodule exclusion would suppress
    // truncation detection for the whole diff.
    let mixed = "diff --git a/vendor/new b/vendor/new\nnew file mode 160000\nindex 0000000..2222222\n--- /dev/null\n+++ b/vendor/new\ndiff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,7 +1,7 @@\n";
    let parsed = parse_unified_diff_with_metadata(mixed);
    assert_eq!(parsed.submodule_file_count, 1);
    assert_eq!(parsed.truncated_file_sections, 1);
}

#[test]
fn metadata_does_not_count_an_unprefixed_line_as_hunk_body_evidence() {
    // #4375 review finding: only validated body forms (`+`/`-`/
    // context/empty, or quarantined conflict markers) answer a section's
    // hunk debt. An unprefixed malformed line after an `@@` header is
    // silently ignored, so it must not read as a parsed hunk.
    let malformed = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\nnot-a-hunk-line\n";
    let parsed = parse_unified_diff_with_metadata(malformed);
    assert_eq!(parsed.truncated_file_sections, 1);
    assert!(parsed.changed_files[0].added_lines.is_empty());
    assert!(parsed.changed_files[0].removed_lines.is_empty());

    // The no-newline escape after a real body line stays body evidence
    // for the section (the `-old` line already answered the debt).
    let no_newline = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n";
    let parsed = parse_unified_diff_with_metadata(no_newline);
    assert_eq!(parsed.truncated_file_sections, 0);
}

#[test]
fn metadata_counts_conflict_quarantine_as_body_evidence() {
    // #4375: quarantined conflict markers are validated hunk content the
    // parser deliberately refused to read as source, and they carry their
    // own typed limitation. They answer the section's hunk debt: the
    // stream was not truncated, it was refused on purpose.
    let conflicted = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n<<<<<<< ours\n-old\n+new\n>>>>>>> theirs\n";
    let parsed = parse_unified_diff_with_metadata(conflicted);
    assert_eq!(parsed.truncated_file_sections, 0);
    assert_eq!(parsed.changed_files.len(), 1);
}

#[test]
fn metadata_counts_combined_quarantine_as_body_evidence() {
    // #4375: a combined diff section does carry `--- `/`+++ ` markers,
    // and its `@@@` hunk body is deliberately unread with its own typed
    // limitation. The quarantine answers the section's hunk debt, so a
    // complete combined section is never also claimed as truncated.
    let combined = "diff --cc src/lib.rs\nindex 1111111,2222222..3333333\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@@ -1,1 -1,1 +1,1 @@@\n-old\n+new\n";
    let parsed = parse_unified_diff_with_metadata(combined);
    assert_eq!(parsed.truncated_file_sections, 0);
    assert_eq!(parsed.changed_files.len(), 1);
}

#[test]
fn metadata_keeps_hunkless_git_sections_out_of_truncation_evidence() {
    // #4375 controls: valid git sections that legitimately carry no hunk
    // must not read as truncated evidence. A pure rename registers the
    // new path without any textual `+++ ` marker; a submodule gitlink
    // addition registers through one but is a submodule section, which
    // owes no hunk body; a binary sentinel answers its section the same
    // way.
    let pure_rename = "diff --git a/src/old.rs b/src/new.rs\nsimilarity index 100%\nrename from src/old.rs\nrename to src/new.rs\n";
    let parsed = parse_unified_diff_with_metadata(pure_rename);
    assert_eq!(parsed.truncated_file_sections, 0);
    assert_eq!(parsed.pure_rename_file_count, 1);

    let gitlink = "diff --git a/vendor/new b/vendor/new\nnew file mode 160000\nindex 0000000..2222222\n--- /dev/null\n+++ b/vendor/new\n";
    let parsed = parse_unified_diff_with_metadata(gitlink);
    assert_eq!(parsed.submodule_file_count, 1);
    assert_eq!(parsed.truncated_file_sections, 0);

    let binary = "diff --git a/logo.png b/logo.png\nindex 1111111..2222222 100644\nBinary files a/logo.png and b/logo.png differ\n";
    let parsed = parse_unified_diff_with_metadata(binary);
    assert_eq!(parsed.truncated_file_sections, 0);
}

#[test]
fn metadata_counts_confined_submodule_pointer_changes() {
    let submodule = "diff --git a/vendor/lib b/vendor/lib\nindex 1111111..2222222 160000\n--- a/vendor/lib\n+++ b/vendor/lib\n@@ -1 +1 @@\n-Subproject commit 1111111\n+Subproject commit 2222222\n";
    let parsed = parse_unified_diff_with_metadata(submodule);

    assert_eq!(parsed.submodule_file_count, 1);
    assert_eq!(parsed.changed_files.len(), 1);
    assert_eq!(parsed.changed_files[0].path, PathBuf::from("vendor/lib"));
}

#[test]
fn metadata_counts_gitlink_additions_and_deletions() {
    let addition = "diff --git a/vendor/new b/vendor/new\nnew file mode 160000\nindex 0000000..2222222\n--- /dev/null\n+++ b/vendor/new\n";
    let parsed = parse_unified_diff_with_metadata(addition);
    assert_eq!(parsed.submodule_file_count, 1);
    assert_eq!(parsed.changed_files[0].path, PathBuf::from("vendor/new"));

    let deletion = "diff --git a/vendor/old b/vendor/old\ndeleted file mode 160000\nindex 1111111..0000000\n--- a/vendor/old\n+++ /dev/null\n";
    let parsed = parse_unified_diff_with_metadata(deletion);
    assert_eq!(parsed.submodule_file_count, 1);
    assert!(parsed.changed_files.is_empty());
}

#[test]
fn symlink_sections_record_no_changed_source_lines() {
    // #4577: git renders a symlink (mode 120000) as a one-line blob whose
    // content is the link target. That line is a path, not source, and
    // must not become a changed line at the symlink's `.rs` path. The
    // sections below are verbatim git output for an added link, a
    // retargeted link, and a type change in each direction.
    let added = "diff --git a/src/link.rs b/src/link.rs\nnew file mode 120000\nindex 0000000..32bcc48\n--- /dev/null\n+++ b/src/link.rs\n@@ -0,0 +1 @@\n+lib.rs\n\\ No newline at end of file\n";
    assert!(parse_unified_diff(added).is_empty());

    let retargeted = "diff --git a/src/lnk2.rs b/src/lnk2.rs\nindex 1541615..32bcc48 120000\n--- a/src/lnk2.rs\n+++ b/src/lnk2.rs\n@@ -1 +1 @@\n-b.rs\n\\ No newline at end of file\n+lib.rs\n\\ No newline at end of file\n";
    assert!(parse_unified_diff(retargeted).is_empty());

    // File -> symlink at src/b.rs, then symlink -> file at src/link.rs.
    // The regular-file halves keep their lines, so the flag is scoped to
    // its own section and resets at the next boundary.
    let type_changes = "diff --git a/src/b.rs b/src/b.rs\ndeleted file mode 100644\nindex 7d37b56..0000000\n--- a/src/b.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-pub fn b() -> u32 { 2 }\ndiff --git a/src/b.rs b/src/b.rs\nnew file mode 120000\nindex 0000000..32bcc48\n--- /dev/null\n+++ b/src/b.rs\n@@ -0,0 +1 @@\n+lib.rs\n\\ No newline at end of file\ndiff --git a/src/link.rs b/src/link.rs\ndeleted file mode 120000\nindex 32bcc48..0000000\n--- a/src/link.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-lib.rs\n\\ No newline at end of file\ndiff --git a/src/link.rs b/src/link.rs\nnew file mode 100644\nindex 0000000..ebd9dfb\n--- /dev/null\n+++ b/src/link.rs\n@@ -0,0 +1 @@\n+pub fn c(x: u32) -> bool { x > 3 }\n";
    let parsed = parse_unified_diff_with_metadata(type_changes);
    assert_eq!(parsed.deleted_file_count, 2);
    // #13659: each symlink half is counted once even though both its
    // mode and index headers say 120000.
    assert_eq!(parsed.symlink_file_count, 2);
    assert!(
        parsed
            .changed_files
            .iter()
            .all(|file| file.path != std::path::Path::new("src/b.rs")),
        "the symlink half of a type change must not register: {:?}",
        parsed.changed_files
    );
    let link = parsed
        .changed_files
        .iter()
        .find(|file| file.path == std::path::Path::new("src/link.rs"));
    let added: Vec<&str> = link
        .map(|file| {
            file.added_lines
                .iter()
                .map(|line| line.text.as_str())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(added, vec!["pub fn c(x: u32) -> bool { x > 3 }"]);
}

#[test]
fn plain_file_boundary_after_symlink_section_keeps_source_lines() {
    // #4594 review: a plain `---`/`+++` boundary after a symlink hunk
    // starts an ordinary file whose lines must survive.
    let diff = "diff --git a/src/link.rs b/src/link.rs\nnew file mode 120000\n--- /dev/null\n+++ b/src/link.rs\n@@ -0,0 +1 @@\n+lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n";
    let parsed = parse_unified_diff(diff);
    assert_eq!(parsed.len(), 1, "{parsed:?}");
    assert_eq!(parsed[0].path, PathBuf::from("src/lib.rs"));
    assert_eq!(parsed[0].added_lines.len(), 1);
    assert_eq!(parsed[0].removed_lines.len(), 1);
}

#[test]
fn metadata_does_not_count_non_gitlink_or_unconfined_submodule_markers() {
    let regular = "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n";
    assert_eq!(
        parse_unified_diff_with_metadata(regular).submodule_file_count,
        0
    );

    let traversal = "diff --git a/../escape b/../escape\nindex 1111111..2222222 160000\n--- a/../escape\n+++ b/../escape\n";
    let parsed = parse_unified_diff_with_metadata(traversal);
    assert_eq!(parsed.submodule_file_count, 0);
    assert!(parsed.changed_files.is_empty());
}

#[test]
fn metadata_registers_pure_rename_under_new_path() {
    let pure = "diff --git a/src/old.rs b/src/new.rs\nsimilarity index 100%\nrename from src/old.rs\nrename to src/new.rs\n";
    let parsed = parse_unified_diff_with_metadata(pure);

    assert_eq!(parsed.renamed_file_count, 1);
    assert_eq!(parsed.pure_rename_file_count, 1);
    assert_eq!(parsed.changed_files.len(), 1);
    assert_eq!(parsed.changed_files[0].path, PathBuf::from("src/new.rs"));
    assert!(parsed.changed_files[0].added_lines.is_empty());
    assert!(parsed.changed_files[0].removed_lines.is_empty());

    let spaced = "diff --git a/src/old file.rs b/src/new file.rs\nsimilarity index 100%\nrename from src/old file.rs\nrename to src/new file.rs\n";
    let parsed = parse_unified_diff_with_metadata(spaced);
    assert_eq!(parsed.renamed_file_count, 1);
    assert_eq!(parsed.pure_rename_file_count, 1);
    assert_eq!(
        parsed.changed_files[0].path,
        PathBuf::from("src/new file.rs")
    );
}

/// #18014: the old path is read from a stated rename only. Two differing path
/// markers, a copy, a rename its header contradicts, and two sections that
/// name different old paths for one file all leave it unnamed.
#[test]
fn only_a_stated_rename_names_the_old_path() {
    let old_of_new = |diff: &str| {
        super::stated_old_paths(&parse_unified_diff_with_metadata(diff).renames)
            .get(std::path::Path::new("src/new.rs"))
            .cloned()
    };
    let hunk = "--- a/src/old.rs\n+++ b/src/new.rs\n@@ -1 +1 @@\n-old\n+new\n";
    let head = "diff --git a/src/old.rs b/src/new.rs\n";
    let stated =
        format!("{head}similarity index 80%\nrename from src/old.rs\nrename to src/new.rs\n{hunk}");
    assert_eq!(old_of_new(&stated), Some(PathBuf::from("src/old.rs")));

    assert_eq!(old_of_new(&format!("{head}{hunk}")), None);
    assert_eq!(old_of_new(hunk), None);
    assert_eq!(
        old_of_new(&format!(
            "{head}similarity index 80%\ncopy from src/old.rs\ncopy to src/new.rs\n{hunk}"
        )),
        None
    );
    assert_eq!(
        old_of_new(&format!(
            "{head}similarity index 80%\nrename from src/other.rs\nrename to src/new.rs\n{hunk}"
        )),
        None
    );
    assert_eq!(
        old_of_new(&format!(
            "{stated}{}",
            stated.replace("src/old.rs", "src/older.rs")
        )),
        None
    );
}

#[test]
fn metadata_registers_edited_rename_and_rejects_unconfined_paths() {
    let edited = "diff --git a/src/old.rs b/src/new.rs\nsimilarity index 80%\nrename from src/old.rs\nrename to src/new.rs\n--- a/src/old.rs\n+++ b/src/new.rs\n@@ -1 +1 @@\n-old\n+new\n";
    let parsed = parse_unified_diff_with_metadata(edited);
    assert_eq!(parsed.renamed_file_count, 1);
    assert_eq!(parsed.pure_rename_file_count, 0);
    assert_eq!(parsed.changed_files.len(), 1);
    assert_eq!(parsed.changed_files[0].path, PathBuf::from("src/new.rs"));
    assert_eq!(parsed.changed_files[0].added_lines.len(), 1);

    let spaced = "diff --git a/src/old file.rs b/src/new file.rs\nsimilarity index 80%\nrename from src/old file.rs\nrename to src/new file.rs\n--- \"a/src/old file.rs\"\n+++ \"b/src/new file.rs\"\n@@ -1 +1 @@\n-old\n+new\n";
    let parsed = parse_unified_diff_with_metadata(spaced);
    assert_eq!(parsed.renamed_file_count, 1);
    assert_eq!(parsed.pure_rename_file_count, 0);
    assert_eq!(parsed.changed_files.len(), 1);
    assert_eq!(
        parsed.changed_files[0].path,
        PathBuf::from("src/new file.rs")
    );
    assert_eq!(parsed.changed_files[0].added_lines.len(), 1);

    let traversal = "diff --git a/../old.rs b/src/new.rs\nsimilarity index 100%\nrename from ../old.rs\nrename to src/new.rs\n";
    let parsed = parse_unified_diff_with_metadata(traversal);
    assert_eq!(parsed.renamed_file_count, 0);
    assert_eq!(parsed.pure_rename_file_count, 0);
    assert!(parsed.changed_files.is_empty());
}

#[test]
fn metadata_registers_mixed_quote_pure_rename_under_new_path() {
    // #7795: git quotes only the destination of an ASCII -> Unicode
    // rename (`a/src/lib.rs "b/src/日本語.rs"`). The independently quoted
    // boundary must not drop the old path: without it the rename pair is
    // invalid, the new path never registers, and a parseable neighbor
    // section can mask the missing scope entirely.
    let pure = "diff --git a/src/lib.rs \"b/src/\\346\\227\\245\\346\\234\\254\\350\\252\\236.rs\"\nsimilarity index 100%\nrename from src/lib.rs\nrename to \"src/\\346\\227\\245\\346\\234\\254\\350\\252\\236.rs\"\n";
    let parsed = parse_unified_diff_with_metadata(pure);

    assert!(parsed.limitations.is_empty(), "{:?}", parsed.limitations);
    assert_eq!(parsed.truncated_file_sections, 0);
    assert_eq!(parsed.renamed_file_count, 1);
    assert_eq!(parsed.pure_rename_file_count, 1);
    assert_eq!(
        parsed.pure_rename_paths,
        vec![PathBuf::from("src/日本語.rs")]
    );
    assert_eq!(parsed.changed_files.len(), 1);
    assert_eq!(parsed.changed_files[0].path, PathBuf::from("src/日本語.rs"));
    assert!(parsed.changed_files[0].added_lines.is_empty());
    assert!(parsed.changed_files[0].removed_lines.is_empty());
}

#[test]
fn metadata_registers_mixed_quote_edited_rename_under_new_path() {
    // #7795 edited form (R095-class): the rename count and the changed
    // lines both stay under the decoded new path.
    let edited = "diff --git a/src/lib.rs \"b/src/\\346\\227\\245\\346\\234\\254\\350\\252\\236.rs\"\nsimilarity index 95%\nrename from src/lib.rs\nrename to \"src/\\346\\227\\245\\346\\234\\254\\350\\252\\236.rs\"\n--- a/src/lib.rs\n+++ \"b/src/\\346\\227\\245\\346\\234\\254\\350\\252\\236.rs\"\n@@ -2 +2 @@\n-    amount >= threshold\n+    amount > threshold\n";
    let parsed = parse_unified_diff_with_metadata(edited);

    assert!(parsed.limitations.is_empty(), "{:?}", parsed.limitations);
    assert_eq!(parsed.truncated_file_sections, 0);
    assert_eq!(parsed.renamed_file_count, 1);
    assert_eq!(parsed.pure_rename_file_count, 0);
    assert_eq!(parsed.changed_files.len(), 1);
    assert_eq!(parsed.changed_files[0].path, PathBuf::from("src/日本語.rs"));
    assert_eq!(parsed.changed_files[0].removed_lines.len(), 1);
    assert_eq!(parsed.changed_files[0].added_lines.len(), 1);
    assert_eq!(parsed.changed_files[0].removed_lines[0].line, 2);
    assert_eq!(parsed.changed_files[0].added_lines[0].line, 2);
    assert_eq!(
        parsed.changed_files[0].added_lines[0].text,
        "    amount > threshold"
    );
}

#[test]
fn ignores_file_sections_without_plus_plus_plus_b_header() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
@@ -1,1 +1,1 @@
-old
+new
";

    let files = parse_unified_diff(diff);

    assert!(files.is_empty());
}

// RANK-1 regression test (#1222): when an earlier hunk has a non-zero net
// line delta, the old-side line counter and the new-side line counter
// diverge.  A removed line in the later hunk must record the CORRECT
// new-side coordinate in `new_side_line`, not just the old-side counter.
#[test]
fn removed_line_new_side_line_correct_after_net_delta_in_earlier_hunk() {
    // Hunk 1: replaces one line with three lines (net +2).
    // Hunk 2: changes a line in a different function.
    //   Old-side starts at line 5, new-side starts at line 7.
    //   Context ` pub fn two...` advances both to old=6, new=8.
    //   The removed `-    if x > 0 {` is at old-side 6, new-side 8.
    let diff = concat!(
        "diff --git a/src/lib.rs b/src/lib.rs\n",
        "--- a/src/lib.rs\n",
        "+++ b/src/lib.rs\n",
        "@@ -1,4 +1,6 @@\n",
        " pub fn one(x: i32) -> i32 {\n",
        "-    x + 1\n",
        "+    let y = x + 1;\n",
        "+    let z = y * 2;\n",
        "+    z\n",
        " }\n",
        "@@ -5,4 +7,4 @@\n",
        " pub fn two(x: i32) -> bool {\n",
        "-    if x > 0 {\n",
        "+    if x >= 0 {\n",
        "     true\n",
        " } else {\n",
    );

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    let file = &files[0];

    // The removed line `if x > 0 {` is at OLD-side line 6, but the
    // corresponding new-side position is 8 (shifted by +2 from hunk 1).
    let removed = file
        .removed_lines
        .iter()
        .find(|l| l.text == "    if x > 0 {");
    assert!(
        removed.is_some(),
        "should have the removed predicate line; got: {:?}",
        file.removed_lines
    );
    if let Some(removed) = removed {
        assert_eq!(removed.line, 6, "old-side line must be 6");
        assert_eq!(
            removed.new_side_line, 8,
            "new_side_line must be 8 (shifted +2 by hunk 1); \
                 using old-side 6 would point at the wrong location in the new file"
        );
    }
}

// RANK-2 regression test (#1222): a plain unified diff (no `diff --git`
// headers) whose second file section opens while the first hunk is still
// open must be recognized as a file-section boundary, not treated as a
// removed hunk-body line.
#[test]
fn plain_diff_two_file_sections_while_in_hunk_recognized_as_boundary() {
    let diff = concat!(
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
        "@@ -5,4 +5,4 @@\n",
        " pub fn beta(x: i32) -> bool {\n",
        "-    if x > 0 {\n",
        "+    if x >= 0 {\n",
        "     true\n",
        " } else {\n",
        "--- a/src/b.rs\n",
        "+++ b/src/b.rs\n",
        "@@ -5,4 +5,4 @@\n",
        " pub fn delta(x: i32) -> bool {\n",
        "-    if x > 0 {\n",
        "+    if x >= 0 {\n",
        "     true\n",
        " } else {\n",
    );

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 2, "both file sections must be parsed");
    let a = files
        .iter()
        .find(|f| f.path == std::path::Path::new("src/a.rs"));
    let b = files
        .iter()
        .find(|f| f.path == std::path::Path::new("src/b.rs"));

    assert!(a.is_some(), "src/a.rs must be present");
    assert!(b.is_some(), "src/b.rs must be present");

    if let (Some(a), Some(b)) = (a, b) {
        // src/a.rs changes
        assert_eq!(a.added_lines.len(), 1);
        assert_eq!(a.removed_lines.len(), 1);
        assert_eq!(a.removed_lines[0].text, "    if x > 0 {");
        assert_eq!(a.added_lines[0].text, "    if x >= 0 {");

        // src/b.rs changes — must NOT be attributed to a.rs
        assert_eq!(b.added_lines.len(), 1);
        assert_eq!(b.removed_lines.len(), 1);
        assert_eq!(b.removed_lines[0].text, "    if x > 0 {");
        assert_eq!(b.added_lines[0].text, "    if x >= 0 {");

        // No phantom path-marker text in any added or removed line
        let phantom = a
            .added_lines
            .iter()
            .chain(a.removed_lines.iter())
            .find(|l| l.text.contains("src/b.rs") || l.text.contains("++ b/"));
        assert!(
            phantom.is_none(),
            "no probe should contain path-marker text, got: {phantom:?}"
        );
    } // end if let (Some(a), Some(b))
}

#[test]
fn parser_is_robust_against_fuzz_like_inputs() {
    let mut seed = 0xC0FFEE_u64;

    for case in 0..4_096 {
        let text = if case % 2 == 0 {
            fuzz_case_as_raw_bytes(&mut seed)
        } else {
            fuzz_case_as_diff_like_lines(&mut seed)
        };
        assert_parser_invariants(&text);
    }
}

#[test]
fn parser_is_robust_against_adversarial_diff_corpus() {
    let mut seed = 0xDEADBEEF_u64;
    for _ in 0..512 {
        let text = fuzz_case_as_adversarial_diff(&mut seed);
        assert_parser_invariants(&text);
    }
}

#[test]
fn byte_order_mark_is_dropped_only_from_line_one() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-\u{feff}pub fn b(x: u32) -> bool { x > 5 }\n-\u{feff}// kept\n+\u{feff}pub fn b(x: u32) -> bool { x >= 5 }\n+\u{feff}// kept\n";

    let files = parse_unified_diff(diff);

    assert_eq!(files.len(), 1);
    let texts = |lines: &[ChangedLine]| {
        lines
            .iter()
            .map(|line| (line.line, line.text.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        texts(&files[0].removed_lines),
        vec![
            (1, "pub fn b(x: u32) -> bool { x > 5 }".to_string()),
            (2, "\u{feff}// kept".to_string()),
        ]
    );
    assert_eq!(
        texts(&files[0].added_lines),
        vec![
            (1, "pub fn b(x: u32) -> bool { x >= 5 }".to_string()),
            (2, "\u{feff}// kept".to_string()),
        ]
    );
}

// #4959: the parser records which paths had a UTF-8 BOM on raw line-1
// diff text, on either side — the stripped stored texts cannot express
// it, and the eol-only churn discrimination needs it.
#[test]
fn line_one_bom_presence_is_recorded_per_path() {
    let header = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,1 @@\n";
    let lib = PathBuf::from("src/lib.rs");
    // BOM on the removed side only.
    let removed = parse_unified_diff_with_metadata(&format!(
        "{header}-\u{feff}pub fn f() -> u8 {{ 1 }}\n+pub fn f() -> u8 {{ 1 }}\n"
    ));
    assert_eq!(removed.raw_line1_bom_paths, vec![lib.clone()]);
    // BOM on the added side only.
    let added = parse_unified_diff_with_metadata(&format!(
        "{header}-pub fn f() -> u8 {{ 1 }}\n+\u{feff}pub fn f() -> u8 {{ 1 }}\n"
    ));
    assert_eq!(added.raw_line1_bom_paths, vec![lib.clone()]);
    // A BOM on line 2 is source-positioned, not a file marker: the
    // parser keeps it in the stored text and records nothing.
    let second_line = parse_unified_diff_with_metadata(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-pub fn f() -> u8 { 1 }\n-\u{feff}// kept\n+pub fn f() -> u8 { 1 }\n+\u{feff}// kept\n",
    );
    assert!(second_line.raw_line1_bom_paths.is_empty());
    // No BOM anywhere records nothing.
    let plain = parse_unified_diff_with_metadata(&format!("{header}-a\n+b\n"));
    assert!(plain.raw_line1_bom_paths.is_empty());
}

#[test]
fn parser_preserves_invariants_for_structured_adversarial_regressions() {
    for text in structured_adversarial_diff_regressions() {
        assert_parser_invariants(&text);
    }
}

fn fuzz_case_as_raw_bytes(seed: &mut u64) -> String {
    let len = (next_u64(seed) % 768) as usize;
    let mut bytes = Vec::with_capacity(len);
    for _ in 0..len {
        bytes.push((next_u64(seed) & 0xFF) as u8);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn fuzz_case_as_diff_like_lines(seed: &mut u64) -> String {
    const PREFIXES: &[&str] = &[
        "diff --git a/src/lib.rs b/src/lib.rs",
        "--- a/src/lib.rs",
        "+++ b/src/lib.rs",
        "@@ -1,2 +1,2 @@",
        "@@ malformed @@",
        "+",
        "-",
        " ",
        "",
        "Binary files a/a and b/a differ",
    ];

    let line_count = (next_u64(seed) % 96 + 1) as usize;
    let mut out = String::new();
    for _ in 0..line_count {
        let prefix = PREFIXES[(next_u64(seed) % PREFIXES.len() as u64) as usize];
        out.push_str(prefix);
        let tail_len = (next_u64(seed) % 48) as usize;
        for _ in 0..tail_len {
            let ch = (next_u64(seed) & 0x7f) as u8;
            if ch != b'\n' {
                out.push(ch as char);
            }
        }
        out.push('\n');
    }
    out
}

fn fuzz_case_as_adversarial_diff(seed: &mut u64) -> String {
    const FILE_PATHS: &[&str] = &[
        "src/lib.rs",
        "src/mod.rs",
        "src/nested/deep/file.rs",
        "src/unicode_named.rs",
        "src/contains spaces.rs",
    ];
    const HUNK_HEADERS: &[&str] = &[
        "@@ -1,1 +1,1 @@",
        "@@ -0,0 +1,99999999 @@",
        "@@ -99999999,1 +0,0 @@",
        "@@ -18446744073709551615,2 +18446744073709551615,2 @@",
        "@@ malformed @@",
        "@@ -x,y +q,z @@",
    ];
    const CONTENT_PREFIXES: &[&str] = &["+ ", "- ", "  ", "", "\\ No newline at end of file"];

    let file_count = (next_u64(seed) % 6 + 1) as usize;
    let mut out = String::new();
    for _ in 0..file_count {
        let path = FILE_PATHS[(next_u64(seed) % FILE_PATHS.len() as u64) as usize];
        out.push_str(&format!("diff --git a/{path} b/{path}\n"));
        out.push_str(&format!("--- a/{path}\n"));
        out.push_str(&format!("+++ b/{path}\n"));

        let hunk_count = (next_u64(seed) % 4 + 1) as usize;
        for _ in 0..hunk_count {
            let header = HUNK_HEADERS[(next_u64(seed) % HUNK_HEADERS.len() as u64) as usize];
            out.push_str(header);
            out.push('\n');

            let line_count = (next_u64(seed) % 20 + 1) as usize;
            for _ in 0..line_count {
                let prefix =
                    CONTENT_PREFIXES[(next_u64(seed) % CONTENT_PREFIXES.len() as u64) as usize];
                out.push_str(prefix);
                let tail_len = (next_u64(seed) % 40) as usize;
                for _ in 0..tail_len {
                    let byte = (next_u64(seed) & 0xFF) as u8;
                    if byte != b'\n' {
                        out.push(byte as char);
                    }
                }
                out.push('\n');
            }
        }
    }
    out
}

fn structured_adversarial_diff_regressions() -> Vec<String> {
    vec![
        format!(
            "diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n@@ -1,1 +1,1 @@\n-{removed}\n+{added}\n",
            name = "src/".to_string() + &"a".repeat(512) + ".rs",
            removed = "x".repeat(4096),
            added = "y".repeat(4096)
        ),
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n-a\r\n+b\r\n c\r\n".to_string(),
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,4 +1,4 @@\n-diff --git not a real header\n+@@ -999,999 +999,999 @@\n-+++ should stay payload\n+--- should stay payload\n".to_string(),
        "diff --git a/src/a.rs b/src/z.rs\nsimilarity index 80%\nrename from src/a.rs\nrename to src/z.rs\n--- a/src/a.rs\n+++ b/src/z.rs\n@@ malformed @@\n+line\n-dropped\ndiff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -0,0 +1,1 @@\n+new\n".to_string(),
    ]
}

fn assert_parser_invariants(text: &str) {
    let files = parse_unified_diff(text);
    for file in files {
        assert!(!file.path.as_os_str().is_empty());
        assert!(
            file.added_lines
                .iter()
                .all(|line| !line.text.contains('\n'))
        );
        assert!(
            file.removed_lines
                .iter()
                .all(|line| !line.text.contains('\n'))
        );
    }
}

#[test]
fn parser_handles_hunk_line_numbers_at_usize_max() {
    // A hunk header whose start coordinate is usize::MAX cannot produce
    // any honest line number: usize::MAX is never a real source line,
    // and the counter cannot advance. The parser refuses to enter the
    // hunk at all, so NO changed line is recorded — not even the first.
    // This is stricter than the earlier fail-closed variant (which
    // recorded the first line at usize::MAX and then closed); the
    // stricter behaviour avoids emitting a probe at usize::MAX that
    // downstream consumers (classifier, probe generator) would trust
    // unconditionally. See the post-merge review of #2050.
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -18446744073709551615,2 +18446744073709551615,2 @@\n+a\n-b\n c\n";
    let files = parse_unified_diff(diff);
    assert_eq!(files.len(), 1);
    let file = &files[0];
    // The entire hunk is dropped: no added, no removed lines.
    assert_eq!(file.added_lines.len(), 0);
    assert_eq!(file.removed_lines.len(), 0);
}

#[test]
fn parser_treats_diff_cc_combined_diff_header_as_boundary() {
    // `diff --cc` is the combined diff git emits for merge commits. Before
    // the boundary recognition fix, the `diff ` prefix matched no handler,
    // the following `--- a/...`/`+++ b/...` markers were mis-attributed to
    // the previous file's still-open hunk, and the parser produced probes
    // against the wrong file (or zero probes for the merge). We now treat
    // `diff --cc` exactly like `diff --git`: it closes any open file/hunk
    // and resets context so the next `--- `/`+++ ` pair opens a fresh
    // section.
    let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,1 +1,1 @@\n-old\n+new\ndiff --cc a/src/merged.rs b/src/merged.rs\n--- a/src/merged.rs\n+++ b/src/merged.rs\n@@@ -1,1 -1,1 +1,1 @@@\n-old\n+new\n";
    let files = parse_unified_diff(diff);
    // The first file's textual hunk is parsed normally. The `diff --cc`
    // file's combined hunk header (`@@@ ... @@@`) is not a `@@` prefix, so
    // it produces no line probes — but the boundary close means the
    // following `--- a/src/merged.rs`/`+++ b/src/merged.rs` markers are
    // not mis-attributed to `src/a.rs`.
    let a = files
        .iter()
        .find(|f| f.path == std::path::Path::new("src/a.rs"));
    let merged = files
        .iter()
        .find(|f| f.path == std::path::Path::new("src/merged.rs"));
    assert!(a.is_some(), "src/a.rs registered: {files:?}");
    assert!(merged.is_some(), "src/merged.rs registered: {files:?}");
    if let (Some(a), Some(merged)) = (a, merged) {
        // The merged.rs path is registered via its `+++` marker (so it
        // appears in the file list) but carries no analyzable changed
        // lines.
        assert!(merged.added_lines.is_empty());
        assert!(merged.removed_lines.is_empty());
        // The a.rs hunk is intact.
        assert_eq!(a.added_lines.len(), 1);
        assert_eq!(a.removed_lines.len(), 1);
    }
}

#[test]
fn parser_treats_diff_combined_explicit_header_as_boundary() {
    // `diff --combined` is the explicit form of `diff --cc`. Same boundary
    // treatment.
    let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,1 +1,1 @@\n-old\n+new\ndiff --combined a/src/merged.rs\n--- a/src/merged.rs\n+++ b/src/merged.rs\n";
    let files = parse_unified_diff(diff);
    assert!(
        files
            .iter()
            .any(|f| f.path == std::path::Path::new("src/a.rs"))
    );
    assert!(
        files
            .iter()
            .any(|f| f.path == std::path::Path::new("src/merged.rs"))
    );
}

#[test]
fn parser_handles_binary_files_sentinel_and_closes_open_hunk() {
    // git emits `Binary files a/x and b/x differ` in place of a textual
    // hunk when a file's bytes differ. ripr cannot extract line probes
    // from a binary blob, so the file is correctly recorded with zero
    // changed lines. We must also ensure the sentinel closes any open hunk
    // so a following textual file is not mis-attributed.
    let diff = "diff --git a/binary.dat b/binary.dat\nBinary files a/binary.dat and b/binary.dat differ\ndiff --git a/src/text.rs b/src/text.rs\n--- a/src/text.rs\n+++ b/src/text.rs\n@@ -3,1 +3,1 @@\n-old\n+new\n";
    let files = parse_unified_diff(diff);
    // binary.dat is not registered: the `Binary files` line is consumed as
    // a sentinel and produces no `+++ b/binary.dat` marker that would
    // create a ChangedFile. (Even if git emitted a path marker, the file
    // would correctly carry no analyzable lines.)
    assert!(
        !files
            .iter()
            .any(|f| f.path == std::path::Path::new("binary.dat")),
        "binary sentinel must not register a textual ChangedFile: {files:?}"
    );
    // The following textual file is parsed normally — the sentinel closed
    // any open state from the previous file.
    let text = files
        .iter()
        .find(|f| f.path == std::path::Path::new("src/text.rs"));
    assert!(text.is_some(), "src/text.rs registered: {files:?}");
    if let Some(text) = text {
        assert_eq!(text.added_lines.len(), 1);
        assert_eq!(text.added_lines[0].line, 3);
        assert_eq!(text.removed_lines.len(), 1);
        assert_eq!(text.removed_lines[0].line, 3);
    }
}

#[test]
fn parser_handles_binary_files_sentinel_with_dev_null() {
    // `/dev/null` variants: a newly-added or removed binary file.
    let diff = "diff --git a/new_blob.dat b/new_blob.dat\nnew file mode 100644\nBinary files /dev/null and b/new_blob.dat differ\ndiff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n";
    let files = parse_unified_diff(diff);
    let lib = files
        .iter()
        .find(|f| f.path == std::path::Path::new("src/lib.rs"));
    assert!(lib.is_some(), "src/lib.rs registered: {files:?}");
    if let Some(lib) = lib {
        assert_eq!(lib.added_lines.len(), 1);
    }
}

#[test]
fn parser_rejects_hunk_whose_declared_range_overflows() -> Result<(), String> {
    // Reject the declared range before emitting a usize::MAX coordinate.
    // The former secondary-overflow expectation called that coordinate
    // valid, contradicting the existing primary start-coordinate guard.
    let start = usize::MAX - 2;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{start},5 +{start},5 @@\n+first\n+second\n+third\n fourth\n-fifth\n"
    );
    let parsed = parse_unified_diff_with_metadata(&diff);
    let file = parsed
        .changed_files
        .first()
        .ok_or_else(|| "overflow control lost its admitted file".to_string())?;
    if parsed.changed_files.len() != 1
        || !file.added_lines.is_empty()
        || !file.removed_lines.is_empty()
        || !parsed
            .limitations
            .iter()
            .any(|item| item.kind == AnalysisLimitationKind::MalformedDiff)
    {
        return Err(
            "overflowing declared range must be rejected with a typed limitation".to_string(),
        );
    }
    if parse_unified_diff(&diff)
        .iter()
        .any(|file| !file.added_lines.is_empty() || !file.removed_lines.is_empty())
    {
        return Err("legacy inventory must not emit lines from an invalid range".to_string());
    }
    Ok(())
}

#[test]
fn rejects_new_path_marker_with_parent_dir_traversal() {
    assert_eq!(parse_new_path_marker("+++ b/../../../etc/passwd"), None);
}

#[test]
fn rejects_new_path_marker_with_embedded_parent_dir() {
    assert_eq!(parse_new_path_marker("+++ b/src/../../../etc/passwd"), None);
}

#[test]
fn rejects_new_path_marker_with_absolute_path() {
    assert_eq!(parse_new_path_marker("+++ b//etc/passwd"), None);
    assert_eq!(parse_new_path_marker("+++ /etc/passwd"), None);
}

#[test]
fn old_path_marker_accepts_traversal_as_boundary_signal() {
    // #2402: parse_old_path_marker is a boundary detector, not a path
    // validator. It must accept traversal paths so the parser recognizes
    // the `---` line as a file-section boundary and clears the current
    // file (preventing payload mis-attribution, #2099). The path itself
    // is confined separately by parse_old_path_for_confinement.
    assert!(parse_old_path_marker("--- a/../../../etc/passwd"));
}

#[test]
fn old_path_for_confinement_rejects_traversal() {
    // #2402: the confined old-path extractor rejects traversal paths
    // symmetrically with parse_new_path_marker.
    use super::super::path::parse_old_path_for_confinement;
    assert_eq!(
        parse_old_path_for_confinement("--- a/../../../etc/passwd"),
        None
    );
    assert_eq!(parse_old_path_for_confinement("--- /etc/passwd"), None);
}

#[test]
fn old_path_for_confinement_accepts_normal_path() {
    use super::super::path::parse_old_path_for_confinement;
    assert_eq!(
        parse_old_path_for_confinement("--- a/src/lib.rs"),
        Some(PathBuf::from("src/lib.rs"))
    );
}

#[test]
fn normalizes_new_path_marker_with_cur_dir_components() {
    assert_eq!(
        parse_new_path_marker("+++ b/./src/lib.rs"),
        Some(PathBuf::from("src/lib.rs"))
    );
}

#[test]
fn diff_with_traversal_path_registers_no_file() {
    // A crafted diff whose `+++` marker escapes the workspace must not
    // register a ChangedFile at all: rejection is treated like
    // `/dev/null`, so no SourceLocation can escape the root (#2099).
    let diff = "diff --git a/../../../etc/passwd b/../../../etc/passwd\n--- a/../../../etc/passwd\n+++ b/../../../etc/passwd\n@@ -1,1 +1,1 @@\n-root\n+root\n";
    let files = parse_unified_diff(diff);
    assert!(files.is_empty());
}

#[test]
fn plain_diff_rejected_traversal_marker_does_not_corrupt_previous_file() {
    // Plain unified diff (no `diff --git` separators): the RANK-2
    // boundary detector must treat a confinement-rejected `+++` marker as
    // a file-section boundary, and the parser must clear the current
    // file — otherwise the crafted marker, hunk header, and payload lines
    // are consumed as changes to the previous in-workspace file (#2099
    // review).
    let diff = "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n--- a/../../../etc/passwd\n+++ b/../../../etc/passwd\n@@ -1,1 +1,1 @@\n-root\n+root\n";
    let files = parse_unified_diff(diff);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, PathBuf::from("src/a.rs"));
    assert_eq!(files[0].added_lines.len(), 1);
    assert_eq!(files[0].added_lines[0].text, "new");
    assert_eq!(files[0].removed_lines.len(), 1);
    assert_eq!(files[0].removed_lines[0].text, "old");
}

#[test]
fn hunk_payload_resembling_markers_with_spaces_stays_payload() {
    // A removed line whose text is `-- token` followed by an added line
    // whose text is `++ token with spaces` must not be misread as a
    // file-section boundary: an unquoted marker path with whitespace is
    // implausible, so the hunk stays open and both lines attach to the
    // current file (#2099 review).
    let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,3 +1,3 @@\n ctx\n--- token\n+++ token with spaces\n ctx2\n";
    let files = parse_unified_diff(diff);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, PathBuf::from("src/a.rs"));
    assert_eq!(files[0].removed_lines.len(), 1);
    assert_eq!(files[0].removed_lines[0].text, "-- token");
    assert_eq!(files[0].added_lines.len(), 1);
    assert_eq!(files[0].added_lines[0].text, "++ token with spaces");
}

fn next_u64(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *seed
}

fn removal_new_side_lines(diff: &str) -> Result<Vec<(usize, usize)>, String> {
    let parsed = parse_unified_diff_bounded_with_metadata(diff)
        .map_err(|e| format!("diff should parse: {e}"))?;
    Ok(parsed
        .changed_files
        .iter()
        .flat_map(|file| file.removed_lines.iter())
        .map(|line| (line.line, line.new_side_line))
        .collect())
}

#[test]
fn pure_deletion_hunk_anchors_the_new_side_at_the_line_after_the_gap() -> Result<(), String> {
    // #13098: `+1,0` names the line *before* the gap, so the removed old
    // line 2 sits where new line 2 now begins, as in a context hunk.
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +1,0 @@ line_0\n-line_1\n";
    assert_eq!(removal_new_side_lines(diff)?, [(2, 2)]);
    // A multi-line deletion keeps every removal at the same gap.
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,2 +2,0 @@\n-a\n-b\n";
    assert_eq!(removal_new_side_lines(diff)?, [(3, 3), (4, 3)]);
    Ok(())
}

#[test]
fn pure_deletion_after_an_earlier_net_delta_uses_the_shifted_gap() -> Result<(), String> {
    // Hunk 1 adds two lines, so hunk 2 (`-10 +11,0`) sits two lines later
    // on the new side: the removed old line 10 anchors at new line 12.
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,0 +3,2 @@\n+x\n+y\n@@ -10 +11,0 @@\n-gone\n";
    assert_eq!(removal_new_side_lines(diff)?, [(10, 12)]);
    Ok(())
}

#[test]
fn a_removal_beside_added_lines_keeps_the_next_new_line() -> Result<(), String> {
    // Control: a non-empty new side starts at its first covered line.
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-old\n+new\n";
    assert_eq!(removal_new_side_lines(diff)?, [(2, 2)]);
    Ok(())
}

#[test]
fn removing_the_first_line_anchors_the_new_side_at_line_one() -> Result<(), String> {
    // #11486: git heads a top-of-file deletion `+0,0`; no finding may be
    // located at `file:0`.
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +0,0 @@\n-pub fn gone() {}\n";
    let parsed = parse_unified_diff_bounded_with_metadata(diff)
        .map_err(|e| format!("diff should parse: {e}"))?;
    let removed = parsed
        .changed_files
        .first()
        .and_then(|file| file.removed_lines.first())
        .ok_or("expected one removed line")?;
    assert_eq!(removed.line, 1, "old-side coordinate is unchanged");
    assert_eq!(removed.new_side_line, 1);
    Ok(())
}

#[test]
fn bounded_parser_accepts_normal_diff() -> Result<(), String> {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n";
    let files = parse_unified_diff_bounded_with_metadata(diff)
        .map(|parsed| parsed.changed_files)
        .map_err(|e| format!("bounded parser should accept a normal diff: {e}"))?;
    assert_eq!(files.len(), 1);
    Ok(())
}

#[test]
fn bounded_parser_rejects_oversized_diff() -> Result<(), String> {
    // #2398: a diff with more files than the limit must fail closed
    // with the diff_scope_oversized prefix that is_diff_scope_oversized
    // matches.
    let mut diff = String::new();
    for i in 0..10 {
        diff.push_str(&format!(
            "diff --git a/src/file{i}.rs b/src/file{i}.rs\n--- a/src/file{i}.rs\n+++ b/src/file{i}.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n"
        ));
    }
    let result = parse_unified_diff_with_limit(&diff, 5);
    let Err(err) = result else {
        return Err("oversized diff should be rejected".to_string());
    };
    assert!(
        err.starts_with("diff_scope_oversized"),
        "error must use diff_scope_oversized prefix: {err}"
    );
    assert!(
        err.contains("at least 6 changed files"),
        "error must name the observed lower bound, not the unread total: {err}"
    );
    Ok(())
}

#[test]
fn bounded_parse_core_rejects_invalid_changed_line_limit_without_string_matching()
-> Result<(), String> {
    use crate::analysis::language::with_forced_diff_limit_env;
    let env_name = DIFF_CHANGED_LINE_LIMIT_ENV;
    let result = with_forced_diff_limit_env(&[(env_name, "not-a-number")], || {
        parse_unified_diff_bounded_with_metadata_core("--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n")
    });
    let Err(error) = result else {
        return Err("invalid env must fail closed".to_string());
    };
    assert!(
        matches!(error, CoreError::Message(_)),
        "env limit failures stay typed Message until a dedicated family exists"
    );
    assert!(
        error.to_string().contains(env_name),
        "Display must preserve the legacy env-limit wording: {error}"
    );
    Ok(())
}

// --- Property-based tests (#2751) ---
//
// These use `proptest` to generalize the hand-rolled LCG fuzz tests above.
// The hand-rolled tests stay as deterministic regression sets; these add
// automatic shrinking and broader input coverage.
//
// Convention: `Result<(), String>` bodies, no `unwrap`/`expect`, per the
// workspace lint posture.

proptest::proptest! {
    /// The parser must be a total function: it never panics on arbitrary
    /// input, including malformed UTF-8 lossy strings, random bytes, and
    /// adversarial diff-like text.
    #[test]
    fn proptest_parser_never_panics_on_arbitrary_input(text in ".{0,500}") {
        // The parser must complete without panicking on any string.
        let _ = parse_unified_diff(&text);
    }

    /// The parser's structural invariants must hold for any generated
    /// diff-like text assembled from valid diff prefixes.
    #[test]
    fn proptest_invariants_hold_for_generated_diffs(
        lines in proptest::collection::vec(
            proptest::sample::select(DIFF_LINE_PREFIXES),
            0..100
        )
    ) {
        let text = lines.join("\n");
        let files = parse_unified_diff(&text);
        for file in &files {
            prop_assert!(
                !file.path.as_os_str().is_empty(),
                "path must not be empty for file in generated diff"
            );
            prop_assert!(
                file.added_lines.iter().all(|line| !line.text.contains('\n')),
                "added line text must not contain newlines"
            );
            prop_assert!(
                file.removed_lines.iter().all(|line| !line.text.contains('\n')),
                "removed line text must not contain newlines"
            );
        }
    }

    /// For generated diffs with hunk headers, every added line's
    /// `new_side_line` must be >= 1 (valid 1-based line number).
    /// Monotonicity is only guaranteed within a single hunk, not across
    /// hunks, so we do not assert cross-hunk ordering.
    #[test]
    fn proptest_added_line_numbers_are_valid(
        hunks in proptest::collection::vec(
            generated_hunk(),
            0..10
        )
    ) {
        let mut diff = String::from("diff --git a/src/gen.rs b/src/gen.rs\n--- a/src/gen.rs\n+++ b/src/gen.rs\n");
        for hunk in &hunks {
            diff.push_str(hunk);
        }
        let files = parse_unified_diff(&diff);
        for file in &files {
            for line in &file.added_lines {
                prop_assert!(
                    line.new_side_line >= 1,
                    "new_side_line must be >= 1, got {}",
                    line.new_side_line
                );
            }
        }
    }
}

/// Line prefixes for generating structured diff-like text.
const DIFF_LINE_PREFIXES: &[&str] = &[
    "diff --git a/src/lib.rs b/src/lib.rs",
    "--- a/src/lib.rs",
    "+++ b/src/lib.rs",
    "@@ -1,3 +1,3 @@",
    "@@ -10,5 +10,7 @@",
    "+added line",
    "-removed line",
    " context line",
    "",
    "Binary files a/x and b/x differ",
    "++ payload with spaces",
    "--- token",
];

/// Generate a well-formed hunk with bounded line counts.
fn generated_hunk() -> impl proptest::prelude::Strategy<Value = String> {
    use proptest::prelude::*;
    (1usize..20, 1usize..20).prop_map(|(old_start, new_start)| {
        let mut hunk = format!("@@ -{old_start},3 +{new_start},3 @@\n");
        hunk.push_str("-old\n");
        hunk.push_str(" context\n");
        hunk.push_str("+new\n");
        hunk
    })
}

/// #15268: a path edited before and after a commit boundary has no single
/// coordinate space and is dropped. Text that only starts like a boundary
/// must not drop the file's changes.
#[test]
fn only_a_real_commit_line_splits_a_file_into_two_versions() {
    let section = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n";
    let sha1 = "d218730df2a5e1b323f294571b25575a6afbfe86";
    let sha256 = format!("{sha1}{}", &sha1[..24]);
    let not_hex = "z".repeat(40);
    for (between, kept) in [
        (format!("commit {sha1}"), false),
        (format!("commit {sha256} (HEAD -> main)"), false),
        (format!("From {sha1} Mon Sep 17 00:00:00 2001"), false),
        ("commit d218730".to_string(), true),
        (format!("commit {not_hex}"), true),
        (format!("From {sha1} "), true),
        ("From d218730 Mon Sep 17".to_string(), true),
        (format!("From {not_hex} Mon Sep 17"), true),
    ] {
        let parsed = parse_unified_diff_with_metadata(&format!("{section}{between}\n{section}"));
        assert_eq!(parsed.changed_files.len(), usize::from(kept), "{between}");
    }
}

/// Two abbreviations of one blob id are the same version of the file,
/// whichever section spells it longer.
#[test]
fn a_shorter_blob_abbreviation_is_not_another_version() {
    let section = |old: &str| {
        format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex {old}..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n"
        )
    };
    for (first, second, kept) in [
        ("1111111aaa", "1111111", 1),
        ("1111111", "1111111aaa", 1),
        ("1111111", "3333333", 0),
    ] {
        let parsed =
            parse_unified_diff_with_metadata(&format!("{}{}", section(first), section(second)));
        assert_eq!(parsed.changed_files.len(), kept, "{first} then {second}");
    }
}

#[test]
fn rename_counts_need_a_valid_similarity_line_and_count_once() {
    let rename = |similarity: &str, tail: &str| {
        format!(
            "diff --git a/src/old.rs b/src/new.rs\n{similarity}rename from src/old.rs\nrename to src/new.rs\n{tail}"
        )
    };
    for (similarity, tail, count) in [
        ("similarity index 90%\n", "", 1),
        ("similarity index 90%\n", "rename to src/new.rs\n", 1),
        ("similarity index 101%\n", "", 0),
        ("", "", 0),
    ] {
        let parsed = parse_unified_diff_with_metadata(&rename(similarity, tail));
        assert_eq!(parsed.renamed_file_count, count, "{similarity:?} {tail:?}");
        assert_eq!(parsed.pure_rename_file_count, 0, "{similarity:?} {tail:?}");
    }
}

#[test]
fn unheadered_gitlinks_need_two_full_commit_lines_and_count_once() {
    let sha = "d218730df2a5e1b323f294571b25575a6afbfe86";
    let not_hex = "z".repeat(40);
    let pair = format!("-Subproject commit {sha}\n+Subproject commit {sha}-dirty\n");
    for (body, count) in [
        (pair.clone(), 1),
        (format!("{pair}{pair}"), 1),
        (format!("-Subproject commit {sha}\n+gone\n"), 0),
        (
            "-Subproject commit d218730\n+Subproject commit e218730\n".to_string(),
            0,
        ),
        (
            format!("-Subproject commit {not_hex}\n+Subproject commit {not_hex}\n"),
            0,
        ),
    ] {
        let lines = body.lines().count() / 2;
        let parsed = parse_unified_diff_with_metadata(&format!(
            "diff --git a/vendor/dep b/vendor/dep\n--- a/vendor/dep\n+++ b/vendor/dep\n@@ -1,{lines} +1,{lines} @@\n{body}"
        ));
        assert_eq!(parsed.submodule_file_count, count, "{body}");
    }
}

/// A refused new path is not `/dev/null`: the section must not read as a
/// deletion of the old file.
#[test]
fn a_refused_new_path_is_not_a_deletion() {
    let parsed = parse_unified_diff_with_metadata(
        "--- a/src/lib.rs\n+++ b/../outside.rs\n@@ -1 +1 @@\n-old\n+new\n",
    );
    assert!(parsed.changed_files.is_empty());
    assert_eq!(parsed.deleted_file_count, 0);
    assert!(parsed.deleted_paths.is_empty());
}

#[test]
fn a_deleted_regular_file_is_not_a_symlink() {
    let deletion = |mode: &str| {
        format!(
            "diff --git a/src/old.rs b/src/old.rs\ndeleted file mode {mode}\n--- a/src/old.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-old\n"
        )
    };
    for (mode, symlinks) in [("100644", 0), ("120000", 1)] {
        let parsed = parse_unified_diff_with_metadata(&deletion(mode));
        assert_eq!(parsed.deleted_file_count, 1, "{mode}");
        assert_eq!(parsed.symlink_file_count, symlinks, "{mode}");
    }
}

/// Every spelling git uses for a file section opens a new one.
#[test]
fn combined_diff_headers_open_their_own_section() {
    let edit = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-old\n+new\n";
    for header in [
        "diff --git a/src/b.rs b/src/b.rs",
        "diff --cc src/b.rs",
        "diff --combined src/b.rs",
    ] {
        let parsed = parse_unified_diff_with_metadata(&format!("{edit}{header}\n"));
        assert_eq!(parsed.non_deletion_section_count, 2, "{header}");
        assert_eq!(parsed.changed_files.len(), 1, "{header}");
    }
}

/// Conflict markers may carry no label, and only a closing marker on the side
/// that opened the region ends it.
#[test]
fn a_conflict_region_ends_at_its_own_sides_marker() {
    let parsed = parse_unified_diff_with_metadata(
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,5 @@\n+<<<<<<<\n->>>>>>>\n+inside();\n+=======\n+>>>>>>>\n+after();\n",
    );
    let added: Vec<_> = parsed.changed_files[0]
        .added_lines
        .iter()
        .map(|line| (line.line, line.text.as_str()))
        .collect();
    assert_eq!(added, [(5, "after();")]);
}
