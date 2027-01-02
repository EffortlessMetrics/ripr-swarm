#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use std::cell::Cell;
use std::path::{Path, PathBuf};

use super::{ParsedDiff, parse_bounded_lines, parse_bounded_lines_scoped, parse_unbounded};
use crate::analysis_outcome::AnalysisLimitationKind;
use crate::diff_scope_guard::DiffScopeOversized;

const FIRST_FILE: &str =
    "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-old\n+new\n";

fn assert_stops_at_header(prefix: &str, limit: usize, observed: usize) -> Result<(), String> {
    let prefix_reads = Cell::new(0);
    let tail_reads = Cell::new(0);
    let header = prefix.lines().inspect(|_| {
        prefix_reads.set(prefix_reads.get() + 1);
    });
    let tail = std::iter::once("@@ -0,0 +1,10000 @@")
        .chain(std::iter::repeat_n("+unread body", 10_000))
        .inspect(|_| {
            tail_reads.set(tail_reads.get() + 1);
        });

    let Err(error) = parse_bounded_lines(header.chain(tail), limit) else {
        return Err("over-limit scope returned a partial successful parse".to_string());
    };
    if error.diff_scope_oversized()
        != Some(&DiffScopeOversized::parser_at_least_changed_files(
            limit, observed,
        ))
    {
        return Err(format!("incorrect parser file-budget facts: {error:?}"));
    }
    assert_eq!(prefix_reads.get(), prefix.lines().count());
    assert_eq!(
        tail_reads.get(),
        0,
        "the oversized file body must stay unread"
    );
    assert!(error.to_string().starts_with(&format!(
        "diff_scope_oversized: at least {observed} changed files"
    )));
    assert!(error.to_string().contains(&format!("limit ({limit})")));
    Ok(())
}

fn assert_matches_unbounded(input: &str, actual: &ParsedDiff) {
    let expected = parse_unbounded(input);
    assert_eq!(actual.changed_files.len(), expected.changed_files.len());
    for (actual, expected) in actual.changed_files.iter().zip(&expected.changed_files) {
        assert_eq!(actual.path, expected.path);
        assert_eq!(actual.added_lines, expected.added_lines);
        assert_eq!(actual.removed_lines, expected.removed_lines);
    }
    assert_eq!(actual.deleted_file_count, expected.deleted_file_count);
    assert_eq!(actual.submodule_file_count, expected.submodule_file_count);
    assert_eq!(actual.renamed_file_count, expected.renamed_file_count);
    assert_eq!(
        actual.pure_rename_file_count,
        expected.pure_rename_file_count
    );
    assert_eq!(actual.pure_rename_paths, expected.pure_rename_paths);
    assert_eq!(actual.limitations, expected.limitations);
}

#[test]
fn oversized_git_diff_stops_before_the_next_hunk_or_long_tail() -> Result<(), String> {
    let prefix =
        format!("{FIRST_FILE}diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n");
    assert_stops_at_header(&prefix, 1, 2)
}

#[test]
fn oversized_plain_diff_stops_after_marker_lookahead() -> Result<(), String> {
    let prefix =
        "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-old\n+new\n--- a/src/b.rs\n+++ b/src/b.rs\n";
    assert_stops_at_header(prefix, 1, 2)
}

#[test]
fn oversized_pure_rename_stops_without_waiting_for_path_markers() -> Result<(), String> {
    let prefix = format!(
        "{FIRST_FILE}diff --git a/src/old.rs b/src/new.rs\nsimilarity index 100%\nrename from src/old.rs\nrename to src/new.rs\n"
    );
    assert_stops_at_header(&prefix, 1, 2)
}

#[test]
fn exact_limit_preserves_plain_boundaries_and_old_new_coordinates() -> Result<(), String> {
    let input = "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1,3 @@\n-old\n+one\n+two\n+three\n@@ -5 +7 @@\n-before\n+after\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -2 +2 @@\n-left\n+right\n";
    let parsed = parse_bounded_lines(input.lines(), 2)?;
    assert_eq!(parsed.changed_files.len(), 2);
    let a = &parsed.changed_files[0];
    let b = &parsed.changed_files[1];
    assert_eq!(a.path, PathBuf::from("src/a.rs"));
    assert_eq!(a.added_lines.len(), 4);
    assert_eq!(a.removed_lines.len(), 2);
    assert_eq!(a.removed_lines[1].line, 5);
    assert_eq!(a.removed_lines[1].new_side_line, 7);
    assert_eq!(a.added_lines[3].line, 7);
    assert_eq!(a.added_lines[3].text, "after");
    assert_eq!(b.path, PathBuf::from("src/b.rs"));
    assert_eq!(b.added_lines.len(), 1);
    assert_eq!(b.removed_lines.len(), 1);
    assert_eq!(b.added_lines[0].text, "right");
    assert_eq!(b.added_lines[0].line, 2);
    assert_matches_unbounded(input, &parsed);
    Ok(())
}

#[test]
fn normalized_duplicates_and_edited_rename_share_one_file_slot() -> Result<(), String> {
    let input = format!(
        "{FIRST_FILE}diff --git a/src/a.rs b/src/a.rs\n--- a/./src/a.rs\n+++ b/./src/a.rs\n@@ -2 +2 @@\n-before\n+after\ndiff --git a/src/old.rs b/src/a.rs\nsimilarity index 80%\nrename from src/old.rs\nrename to src/a.rs\n--- a/src/old.rs\n+++ b/src/a.rs\n@@ -3 +3 @@\n-previous\n+current\n"
    );
    let parsed = parse_bounded_lines(input.lines(), 1)?;
    assert_eq!(parsed.changed_files.len(), 1);
    assert_eq!(parsed.changed_files[0].path, PathBuf::from("src/a.rs"));
    assert_eq!(parsed.changed_files[0].added_lines.len(), 3);
    assert_eq!(parsed.changed_files[0].removed_lines.len(), 3);
    assert_eq!(parsed.changed_files[0].added_lines[2].text, "current");
    assert_eq!(parsed.renamed_file_count, 1);
    assert_eq!(parsed.pure_rename_file_count, 0);
    assert_matches_unbounded(&input, &parsed);
    Ok(())
}

#[test]
fn exact_limit_preserves_rename_deletion_binary_and_submodule_metadata() -> Result<(), String> {
    let input = concat!(
        "diff --git a/src/old.rs b/src/new.rs\nsimilarity index 100%\nrename from src/old.rs\nrename to src/new.rs\n",
        "diff --git a/src/gone.rs b/src/gone.rs\ndeleted file mode 100644\n--- a/src/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n",
        "diff --git a/src/blob.bin b/src/blob.bin\nBinary files a/src/blob.bin and /dev/null differ\n",
        "diff --git a/vendor/lib b/vendor/lib\nindex 1111111..2222222 160000\n--- a/vendor/lib\n+++ b/vendor/lib\n@@ -1 +1 @@\n-Subproject commit 1111111\n+Subproject commit 2222222\n",
    );
    let parsed = parse_bounded_lines(input.lines(), 2)?;
    assert_eq!(parsed.changed_files.len(), 2);
    assert_eq!(parsed.deleted_file_count, 2);
    assert_eq!(parsed.submodule_file_count, 1);
    assert_eq!(parsed.renamed_file_count, 1);
    assert_eq!(parsed.pure_rename_file_count, 1);
    assert_eq!(parsed.pure_rename_paths, vec![PathBuf::from("src/new.rs")]);
    assert!(parsed.changed_files[0].added_lines.is_empty());
    assert!(parsed.changed_files[0].removed_lines.is_empty());
    assert_eq!(parsed.changed_files[1].path, PathBuf::from("vendor/lib"));
    assert_eq!(parsed.changed_files[1].added_lines.len(), 1);
    assert_matches_unbounded(input, &parsed);
    Ok(())
}

#[test]
fn bounded_quarantines_preserve_limitations_and_coordinates() -> Result<(), String> {
    let input = concat!(
        "diff --cc src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@@ -1 -1 +1 @@@\n++hidden\n",
        "--- a/src/b.rs\n+++ b/src/b.rs\n@@ -0,0 +1,4 @@\n+<<<<<<< ours\n+hidden\n+>>>>>>> theirs\n+visible\n",
    );
    let parsed = parse_bounded_lines(input.lines(), 2)?;
    assert_eq!(parsed.changed_files.len(), 2);
    assert!(parsed.changed_files[0].added_lines.is_empty());
    assert!(parsed.changed_files[0].removed_lines.is_empty());
    assert_eq!(parsed.changed_files[1].path, PathBuf::from("src/b.rs"));
    assert_eq!(parsed.changed_files[1].added_lines.len(), 1);
    assert_eq!(parsed.changed_files[1].added_lines[0].text, "visible");
    assert_eq!(parsed.changed_files[1].added_lines[0].line, 4);
    assert_eq!(parsed.limitations.len(), 2);
    assert_eq!(
        parsed.limitations[0].kind,
        AnalysisLimitationKind::CombinedHunkUnsupported
    );
    assert_eq!(
        parsed.limitations[1].kind,
        AnalysisLimitationKind::UnresolvedConflictMarkers
    );
    assert_matches_unbounded(input, &parsed);
    Ok(())
}

#[test]
fn zero_limit_counts_only_accepted_paths_and_keeps_deletion_metadata() -> Result<(), String> {
    assert!(parse_bounded_lines("".lines(), 0)?.changed_files.is_empty());
    let input = concat!(
        "diff --git a/src/gone.rs b/src/gone.rs\ndeleted file mode 100644\n--- a/src/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n",
        "diff --git a/../escape.rs b/../escape.rs\n--- a/../escape.rs\n+++ b/../escape.rs\n@@ -1 +1 @@\n-old\n+new\n",
    );
    let parsed = parse_bounded_lines(input.lines(), 0)?;
    assert!(parsed.changed_files.is_empty());
    assert_eq!(parsed.deleted_file_count, 1);
    assert_matches_unbounded(input, &parsed);
    assert_stops_at_header("--- /dev/null\n+++ b/src/new.rs\n", 0, 1)
}

#[test]
fn bounded_malformed_hunk_does_not_hide_a_later_valid_hunk() -> Result<(), String> {
    let input = "--- a/src/a.rs\n+++ b/src/a.rs\n@@ malformed @@\n-ignored\n+ignored\n@@ -4 +8 @@\n-old\n+new\n";
    let parsed = parse_bounded_lines(input.lines(), 1)?;
    assert_eq!(parsed.changed_files.len(), 1);
    assert_eq!(parsed.changed_files[0].added_lines.len(), 1);
    assert_eq!(parsed.changed_files[0].removed_lines.len(), 1);
    assert_eq!(parsed.changed_files[0].removed_lines[0].line, 4);
    assert_eq!(parsed.changed_files[0].removed_lines[0].new_side_line, 8);
    assert_eq!(parsed.changed_files[0].added_lines[0].line, 8);
    assert_matches_unbounded(input, &parsed);
    Ok(())
}

fn check_declared_hunk_status(input: &str, malformed: bool) -> Result<(), String> {
    for parsed in [
        parse_unbounded(input),
        parse_bounded_lines(input.lines(), 8)?,
    ] {
        if parsed.changed_files.is_empty() {
            return Err("declared-hunk control did not admit a source file".to_string());
        }
        let observed = parsed
            .limitations
            .iter()
            .any(|item| item.kind == AnalysisLimitationKind::MalformedDiff);
        if observed != malformed {
            return Err(format!(
                "expected malformed={malformed}, observed {observed} for {input:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn unfinished_declared_hunks_are_malformed_at_eof_and_boundaries() -> Result<(), String> {
    let prefix = "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n";
    for suffix in [
        "",
        "@@ -4 +4 @@\n-next\n+next_new\n",
        "diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -1 +1 @@\n-before\n+after\n",
        "@@ -4,invalid +4,1 @@\n",
        "@@ -4,999999999999999999999999999999999999999999 +4,1 @@\n",
        "@@@ -4 -4 +4 @@@\n++hidden\n",
    ] {
        let input = format!("{prefix}{suffix}");
        check_declared_hunk_status(&input, true)?;
        let parsed = parse_bounded_lines(input.lines(), 8)?;
        let file = parsed
            .changed_files
            .iter()
            .find(|file| file.path == Path::new("src/a.rs"))
            .ok_or_else(|| "unfinished hunk lost its advisory source file".to_string())?;
        if !file.added_lines.iter().any(|line| line.text == "new")
            || !file.removed_lines.iter().any(|line| line.text == "old")
        {
            return Err("unfinished hunk lost its earlier advisory changed lines".to_string());
        }
    }
    check_declared_hunk_status("--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,7 +1,7 @@\n", true)
}

#[test]
fn declared_hunk_counts_reject_excess_body_and_invalid_numbers() -> Result<(), String> {
    for body in [
        "@@ -1 +1 @@\n-old\n+new\n+excess\n",
        "@@ -1,invalid +1,1 @@\n-old\n+new\n",
        "@@ -1,999999999999999999999999999999999999999999 +1,1 @@\n-old\n+new\n",
    ] {
        check_declared_hunk_status(&format!("--- a/src/a.rs\n+++ b/src/a.rs\n{body}"), true)?;
    }
    let marker_body =
        parse_unbounded("--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n--- a/name\n+++ b/name\n");
    let file = marker_body
        .changed_files
        .first()
        .ok_or_else(|| "marker-body file missing".to_string())?;
    if marker_body.changed_files.len() != 1
        || file.path != Path::new("src/a.rs")
        || !file
            .removed_lines
            .iter()
            .any(|line| line.text == "-- a/name")
        || !file.added_lines.iter().any(|line| line.text == "++ b/name")
    {
        return Err("valid body marker pair was mistaken for a file section".to_string());
    }
    Ok(())
}

#[test]
fn declared_ranges_reject_line_zero_and_unusable_end_coordinates() -> Result<(), String> {
    let last_usable = usize::MAX - 1;
    let mut failures = Vec::new();
    for body in [
        "@@ -0,1 +1,1 @@\n-old\n+new\n".to_string(),
        "@@ -1,1 +0,1 @@\n-old\n+new\n".to_string(),
        format!("@@ -0,0 +{last_usable},2 @@\n+first\n+last\n"),
        format!("@@ -{last_usable},2 +0,0 @@\n-first\n-last\n"),
    ] {
        let input = format!("--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-old\n+new\n{body}");
        if let Err(error) = check_declared_hunk_status(&input, true) {
            failures.push(error);
        }
        let parsed = parse_unbounded(&input);
        let file = parsed
            .changed_files
            .first()
            .ok_or_else(|| "range control lost its file".to_string())?;
        if !file.added_lines.iter().any(|line| line.text == "new")
            || !file.removed_lines.iter().any(|line| line.text == "old")
        {
            failures.push("invalid range lost earlier advisory changes".to_string());
        }
    }
    for body in [
        "@@ -0,0 +1,1 @@\n+new\n".to_string(),
        "@@ -1,1 +0,0 @@\n-old\n".to_string(),
        "@@ -0,0 +0,0 @@\n".to_string(),
        format!("@@ -0,0 +{last_usable},1 @@\n+last\n"),
        format!("@@ -{last_usable},1 +0,0 @@\n-last\n"),
    ] {
        if let Err(error) =
            check_declared_hunk_status(&format!("--- a/src/a.rs\n+++ b/src/a.rs\n{body}"), false)
        {
            failures.push(error);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn signed_declared_hunk_numbers_are_malformed() -> Result<(), String> {
    let mut failures = Vec::new();
    for body in [
        "@@ -+1 +1 @@\n-old\n+new\n",
        "@@ -1 ++1 @@\n-old\n+new\n",
        "@@ -1,+1 +1,1 @@\n-old\n+new\n",
        "@@ -1,1 +1,+1 @@\n-old\n+new\n",
        "@@ -+0,0 +1,1 @@\n+new\n",
        "@@ -0,+0 +1,1 @@\n+new\n",
    ] {
        let input = format!("{FIRST_FILE}--- a/src/b.rs\n+++ b/src/b.rs\n{body}");
        if let Err(error) = check_declared_hunk_status(&input, true) {
            failures.push(error);
        }
        let parsed = parse_unbounded(&input);
        let first = parsed
            .changed_files
            .iter()
            .find(|file| file.path == Path::new("src/a.rs"))
            .ok_or_else(|| "signed range lost earlier valid file".to_string())?;
        if !first.added_lines.iter().any(|line| line.text == "new") {
            failures.push("signed range lost earlier advisory source".to_string());
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn excess_zero_count_sides_never_emit_line_zero() -> Result<(), String> {
    for body in [
        "@@ -0,0 +1,1 @@\n-unexpected\n+expected\n",
        "@@ -1,1 +0,0 @@\n+unexpected\n-expected\n",
    ] {
        let input = format!("{FIRST_FILE}--- a/src/b.rs\n+++ b/src/b.rs\n{body}");
        check_declared_hunk_status(&input, true)?;
        for parsed in [
            parse_unbounded(&input),
            parse_bounded_lines(input.lines(), 8)?,
        ] {
            if parsed
                .changed_files
                .iter()
                .flat_map(|file| file.added_lines.iter().chain(&file.removed_lines))
                .any(|line| line.line == 0)
            {
                return Err(format!(
                    "malformed excess published nonexistent coordinate zero: {parsed:?}"
                ));
            }
            let first = parsed
                .changed_files
                .iter()
                .find(|file| file.path == Path::new("src/a.rs"))
                .ok_or_else(|| "zero-side excess lost earlier valid file".to_string())?;
            if !first.added_lines.iter().any(|line| line.text == "new")
                || !parsed.limitations.iter().any(|item| {
                    item.kind == AnalysisLimitationKind::MalformedDiff
                        && item.affected_items == Some(1)
                })
            {
                return Err(
                    "zero-side excess lost valid advisory source or its single limitation".into(),
                );
            }
        }
        if crate::analysis::diff::parse_unified_diff(&input)
            .iter()
            .flat_map(|file| file.added_lines.iter().chain(&file.removed_lines))
            .any(|line| line.line == 0)
        {
            return Err("legacy Vec API exposed nonexistent coordinate zero".into());
        }
    }
    Ok(())
}

#[test]
fn excess_body_counter_overflow_keeps_only_usable_advisory_coordinates() -> Result<(), String> {
    let start = usize::MAX - 2;
    for (added, body) in [
        (
            true,
            format!("@@ -0,0 +{start},2 @@\n+first\n+second\n+third\n+fourth\n"),
        ),
        (
            false,
            format!("@@ -{start},2 +0,0 @@\n-first\n-second\n-third\n-fourth\n"),
        ),
    ] {
        let input = format!("--- a/src/a.rs\n+++ b/src/a.rs\n{body}");
        for parsed in [
            parse_unbounded(&input),
            parse_bounded_lines(input.lines(), 8)?,
        ] {
            let file = parsed
                .changed_files
                .first()
                .ok_or_else(|| "counter control lost its source file".to_string())?;
            let lines = if added {
                &file.added_lines
            } else {
                &file.removed_lines
            };
            if lines.len() != 2
                || !lines
                    .iter()
                    .any(|line| line.line == start && line.text == "first")
                || !lines
                    .iter()
                    .any(|line| line.line == start + 1 && line.text == "second")
                || !parsed.limitations.iter().any(|item| {
                    item.kind == AnalysisLimitationKind::MalformedDiff
                        && item.affected_items == Some(1)
                })
            {
                return Err(format!(
                    "excess body must retain only usable advisory coordinates: {parsed:?}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn malformed_hunk_counts_are_not_duplicated_by_later_boundaries() -> Result<(), String> {
    let prefix = "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n";
    for (next, expected) in [
        ("@@ -4 +4 @@\n-before\n+after\n", 1),
        ("@@ -4,invalid +4 @@\n", 2),
    ] {
        let input = format!(
            "{prefix}{next}diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -1 +1 @@\n-before\n+after\n"
        );
        for parsed in [
            parse_unbounded(&input),
            parse_bounded_lines(input.lines(), 8)?,
        ] {
            let limitation = parsed
                .limitations
                .iter()
                .find(|item| {
                    item.kind == AnalysisLimitationKind::MalformedDiff
                        && item.path.as_deref() == Some("src/a.rs")
                })
                .ok_or_else(|| "boundary control lost its malformed-hunk limitation".to_string())?;
            if limitation.affected_items != Some(expected) {
                return Err(format!(
                    "expected {expected} distinct malformed hunks, got {limitation:?}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn complete_declared_hunks_preserve_ordinary_and_quarantined_controls() -> Result<(), String> {
    for body in [
        "@@ -1 +1 @@\n-old\n+new\n",
        "@@ -0,0 +1,1 @@\n+new\n",
        "@@ -1,1 +0,0 @@\n-old\n",
        "@@ -1,0 +1,0 @@\n",
        "@@ -1,2 +1,2 @@\n-old\n+new\n context\n",
        "@@ -1 +1 @@\n--- a/name\n+++ b/name\n",
        "@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n",
        "@@ -1 +1 @@\n-old\n+new\n@@ -4 +4 @@\n-next\n+next_new\n",
        "@@ -0,0 +1,4 @@\n+<<<<<<< ours\n+hidden\n+>>>>>>> theirs\n+visible\n",
        "@@@ -1 -1 +1 @@@\n++hidden\n",
    ] {
        let input = format!("--- a/src/a.rs\n+++ b/src/a.rs\n{body}");
        check_declared_hunk_status(&input, false)?;
        check_declared_hunk_status(&input.replace('\n', "\r\n"), false)?;
    }
    for metadata in [
        "diff --git a/src/a.rs b/src/a.rs\nold mode 100644\nnew mode 100755\n",
        "diff --git a/src/a.rs b/src/b.rs\nsimilarity index 100%\nrename from src/a.rs\nrename to src/b.rs\n",
        "diff --git a/src/a.rs b/src/a.rs\nBinary files a/src/a.rs and b/src/a.rs differ\n",
    ] {
        let parsed = parse_bounded_lines(metadata.lines(), 8)?;
        if parsed
            .limitations
            .iter()
            .any(|item| item.kind == AnalysisLimitationKind::MalformedDiff)
        {
            return Err(format!("valid metadata became malformed: {metadata:?}"));
        }
    }
    Ok(())
}

fn deep_path_diff(depth: usize) -> String {
    let path = format!("{}x.rs", "a/".repeat(depth));
    format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-a\n+b\n")
}

#[test]
fn over_deep_path_header_is_refused_explicitly_before_resolution() -> Result<(), String> {
    // Far above the bound: refused by the cheap header scan, so the cost is
    // linear in the line and no ancestor walk can start.
    let input = deep_path_diff(super::MAX_DIFF_PATH_COMPONENTS * 100);
    let Err(error) = parse_bounded_lines(input.lines(), 10) else {
        return Err("over-deep path header must not parse successfully".to_string());
    };
    assert!(
        error.to_string().starts_with("diff_path_too_deep: "),
        "{error}"
    );
    Ok(())
}

#[test]
fn unbounded_parse_never_registers_an_over_deep_path() {
    let parsed = parse_unbounded(&deep_path_diff(super::MAX_DIFF_PATH_COMPONENTS + 1));
    assert!(parsed.changed_files.is_empty());
}

#[test]
fn path_at_the_depth_bound_still_parses() -> Result<(), String> {
    // Components: (bound - 1) directories plus the file name.
    let depth = super::MAX_DIFF_PATH_COMPONENTS - 1;
    let input = deep_path_diff(depth);
    let parsed = parse_bounded_lines(input.lines(), 10)?;
    assert_eq!(parsed.changed_files.len(), 1);
    let path = format!("{}x.rs", "a/".repeat(depth));
    let header = format!("diff --git a/{path} b/{path}\n{input}");
    let parsed = parse_bounded_lines(header.lines(), 10)?;
    assert_eq!(parsed.changed_files.len(), 1);
    Ok(())
}

// #2398: the language-neutral changed-line budget.

const FILE_LIMIT: usize = 100;

fn parse_with_line_limit<'a>(
    lines: impl Iterator<Item = &'a str>,
    line_limit: usize,
) -> Result<ParsedDiff, crate::core_error::CoreError> {
    parse_bounded_lines_scoped(lines, FILE_LIMIT, line_limit, |_| true)
}

fn one_file_header(path: &str, added: usize) -> String {
    format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -0,0 +1,{added} @@\n")
}

#[test]
fn oversized_single_file_stops_at_the_first_line_past_the_ceiling_in_every_language()
-> Result<(), String> {
    for path in ["src/a.rs", "web/a.ts", "pkg/a.py", "lib/a.pl", "web/a.js"] {
        let header = one_file_header(path, 10_000);
        let tail_reads = Cell::new(0usize);
        let body = std::iter::repeat_n("+line", 10_000).inspect(|_| {
            tail_reads.set(tail_reads.get() + 1);
        });
        let result = parse_with_line_limit(header.lines().chain(body), 5);
        let Err(error) = result else {
            return Err(format!(
                "{path}: over-limit input returned a partial successful parse"
            ));
        };
        assert!(
            error
                .to_string()
                .starts_with("diff_scope_oversized: at least 6 changed lines"),
            "{path}: {error}"
        );
        assert!(
            error
                .to_string()
                .contains("RIPR_MAX_DIFF_CHANGED_LINES limit (5)"),
            "{error}"
        );
        if error.diff_scope_oversized()
            != Some(&DiffScopeOversized::parser_at_least_changed_lines(5, 6))
        {
            return Err(format!("incorrect parser line-budget facts: {error:?}"));
        }
        // The sixth payload line is the last one read; the tail stays unread.
        assert_eq!(tail_reads.get(), 6, "{path}: the oversized tail was read");
    }
    Ok(())
}

/// #23517: lines of files ripr does not analyze have a ceiling of their own,
/// ten times the limit, and take nothing from the source files beside them.
#[test]
fn files_ripr_does_not_analyze_do_not_use_up_the_source_line_budget() -> Result<(), String> {
    let file = |path: &str, lines: usize| one_file_header(path, lines) + &"+line\n".repeat(lines);
    let data = file("web/de.json", 30) + &file("Cargo.lock", 19);
    let kept = parse_with_line_limit((data.clone() + &file("src/a.rs", 5)).lines(), 5)?;
    let mut lines: Vec<_> = kept
        .changed_files
        .iter()
        .map(|file| (file.path.display().to_string(), file.added_lines.len()))
        .collect();
    lines.sort();
    let expected = [("Cargo.lock", 19), ("src/a.rs", 5), ("web/de.json", 30)];
    assert_eq!(
        lines,
        expected.map(|(path, count)| (path.to_string(), count))
    );

    let refusal = |input: String| {
        let refused = parse_with_line_limit(input.lines(), 5).err();
        refused.and_then(|error| error.diff_scope_oversized().cloned())
    };
    assert_eq!(
        refusal(data.clone() + &file("src/a.rs", 6)),
        Some(DiffScopeOversized::parser_at_least_changed_lines(5, 6)),
        "the source files keep their limit"
    );
    assert_eq!(
        refusal(data + &file("web/fr.json", 2)),
        Some(DiffScopeOversized::at_least_other_changed_lines(50, 51)),
        "the other files together have ten times the limit"
    );
    Ok(())
}

#[test]
fn exact_limit_single_file_succeeds_with_exact_coordinates() -> Result<(), String> {
    let input = format!(
        "{}-gone\n+one\n+two\n+three\n",
        one_file_header("web/a.ts", 3)
    );
    let input = input.replace("@@ -0,0 +1,3 @@", "@@ -4,1 +4,3 @@");
    let parsed = parse_with_line_limit(input.lines(), 4)?;
    let file = &parsed.changed_files[0];
    assert_eq!(file.added_lines.len(), 3);
    assert_eq!(file.removed_lines.len(), 1);
    assert_eq!(file.removed_lines[0].line, 4);
    assert_eq!(file.added_lines[2].line, 6);
    assert_eq!(file.added_lines[2].text, "three");
    // One line fewer of headroom fails: the boundary is exact.
    let Err(error) = parse_with_line_limit(input.lines(), 3) else {
        return Err("one line over the ceiling must fail".to_string());
    };
    assert!(
        error
            .to_string()
            .starts_with("diff_scope_oversized: at least 4 changed lines"),
        "{error}"
    );
    Ok(())
}

#[test]
fn many_tiny_files_still_trip_the_file_count_guard_not_the_line_guard() -> Result<(), String> {
    let input = format!(
        "{FIRST_FILE}diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -1 +1 @@\n-x\n+y\n"
    );
    let Err(error) = parse_bounded_lines_scoped(input.lines(), 1, 1_000, |_| true) else {
        return Err("two files must exceed a one-file limit".to_string());
    };
    assert!(
        error
            .to_string()
            .contains("changed files exceed the RIPR_MAX_DIFF_INDEX_FILES"),
        "{error}"
    );
    Ok(())
}

#[test]
fn quarantined_conflict_and_context_lines_do_not_consume_the_budget() -> Result<(), String> {
    let input = concat!(
        "--- a/src/b.rs\n+++ b/src/b.rs\n@@ -1,3 +1,6 @@\n context\n context\n",
        "+<<<<<<< ours\n+hidden\n+hidden\n+>>>>>>> theirs\n+visible\n",
    );
    let parsed = parse_with_line_limit(input.lines(), 1)?;
    assert_eq!(parsed.changed_files[0].added_lines.len(), 1);
    assert_eq!(parsed.changed_files[0].added_lines[0].text, "visible");
    Ok(())
}

#[test]
fn deleted_file_body_retains_no_payloads_so_it_never_consumes_the_budget() -> Result<(), String> {
    let input = "diff --git a/src/gone.rs b/src/gone.rs\ndeleted file mode 100644\n--- a/src/gone.rs\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a\n-b\n";
    // The parser registers no file for a deleted path, so its body lines are
    // never retained as `ChangedLine` payloads and never count (#2398).
    let parsed = parse_with_line_limit(input.lines(), 1)?;
    assert_eq!(parsed.deleted_file_count, 1);
    assert!(
        parsed
            .changed_files
            .iter()
            .all(|f| f.removed_lines.is_empty())
    );
    Ok(())
}

#[test]
fn scope_dropped_sections_never_consume_the_budget() -> Result<(), String> {
    let input = format!(
        "{}+a\n+b\n+c\n{}+keep\n",
        one_file_header("docs/skip.rs", 3),
        one_file_header("src/keep.rs", 1)
    );
    let parsed =
        parse_bounded_lines_scoped(input.lines(), FILE_LIMIT, 1, |path| path.starts_with("src"))?;
    assert_eq!(parsed.changed_files.len(), 1);
    assert_eq!(parsed.out_of_scope_file_count, 1);
    Ok(())
}

#[test]
fn changed_line_limit_env_fails_closed_instead_of_disabling_the_bound() {
    use crate::analysis::language::with_forced_diff_limit_env;
    let name = super::DIFF_CHANGED_LINE_LIMIT_ENV;
    assert_eq!(
        super::super::diff_changed_line_limit_from_env(),
        Ok(super::DEFAULT_DIFF_CHANGED_LINE_LIMIT)
    );
    for bad in ["0", "abc", "-1", ""] {
        let result = with_forced_diff_limit_env(&[(name, bad)], || {
            super::super::diff_changed_line_limit_from_env()
        });
        assert!(
            result.as_ref().is_err_and(|e| e.contains(name)),
            "{bad:?} must fail closed, got {result:?}"
        );
    }
    let result = with_forced_diff_limit_env(&[(name, "7")], || {
        super::super::diff_changed_line_limit_from_env()
    });
    assert_eq!(result, Ok(7));
}

#[test]
fn non_unicode_changed_line_limit_env_fails_closed() {
    let name = super::DIFF_CHANGED_LINE_LIMIT_ENV;
    let result = crate::analysis::language::positive_limit_from_env(
        name,
        super::DEFAULT_DIFF_CHANGED_LINE_LIMIT,
        Err(std::env::VarError::NotUnicode(std::ffi::OsString::new())),
    );
    assert!(
        result.as_ref().is_err_and(|e| e.contains(name)),
        "got {result:?}"
    );
}

/// #14072: what follows a complete hunk is not its body. A valid diff saved
/// with trailing blank lines, and `git format-patch` mail output, parsed as
/// malformed and recorded mail text as changed source.
const COMPLETE_PATCH: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n keep\n";

fn changed_texts(parsed: &ParsedDiff) -> Vec<(PathBuf, Vec<String>, Vec<String>)> {
    let texts = |lines: &[crate::analysis::diff::ChangedLine]| {
        lines.iter().map(|line| line.text.clone()).collect()
    };
    parsed
        .changed_files
        .iter()
        .map(|file| {
            (
                file.path.clone(),
                texts(&file.removed_lines),
                texts(&file.added_lines),
            )
        })
        .collect()
}

fn assert_parses_like_the_bare_patch(input: &str) -> Result<(), String> {
    let bare = parse_unbounded(COMPLETE_PATCH);
    if changed_texts(&bare)
        != vec![(
            PathBuf::from("src/a.rs"),
            vec!["old".to_string()],
            vec!["new".to_string()],
        )]
    {
        return Err(format!("bare control parsed unexpectedly: {bare:?}"));
    }
    for parsed in [
        parse_unbounded(input),
        parse_bounded_lines(input.lines(), 8)?,
    ] {
        if !parsed.limitations.is_empty() || parsed.truncated_file_sections != 0 {
            return Err(format!("valid patch was limited for {input:?}: {parsed:?}"));
        }
        if changed_texts(&parsed) != changed_texts(&bare) {
            return Err(format!(
                "text after a complete hunk changed the parse of {input:?}: {parsed:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn blank_lines_after_a_complete_hunk_are_not_body() -> Result<(), String> {
    for tail in ["\n", "\n\n\n", "\r\n\r\n"] {
        assert_parses_like_the_bare_patch(&format!("{COMPLETE_PATCH}{tail}"))?;
    }
    // Padding between complete sections leaves both sections intact.
    let two = format!(
        "{COMPLETE_PATCH}\n\ndiff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -3 +3 @@\n-before\n+after\n\n"
    );
    let parsed = parse_unbounded(&two);
    if !parsed.limitations.is_empty()
        || changed_texts(&parsed)
            != vec![
                (
                    PathBuf::from("src/a.rs"),
                    vec!["old".to_string()],
                    vec!["new".to_string()],
                ),
                (
                    PathBuf::from("src/b.rs"),
                    vec!["before".to_string()],
                    vec!["after".to_string()],
                ),
            ]
    {
        return Err(format!("padded sections parsed unexpectedly: {parsed:?}"));
    }
    Ok(())
}

#[test]
fn format_patch_mail_text_after_a_complete_hunk_is_not_body() -> Result<(), String> {
    let id = "0123456789abcdef0123456789abcdef01234567";
    let head = format!(
        "From {id} Mon Sep 17 00:00:00 2001\nFrom: A U Thor <author@example.invalid>\nSubject: [PATCH 1/2] first\n\n- a bullet in the message\n---\n src/a.rs | 2 +-\n 1 file changed, 1 insertion(+), 1 deletion(-)\n\n"
    );
    let signature = "-- \n2.43.0\n\n";
    // One message, with and without the signature trailer.
    assert_parses_like_the_bare_patch(&format!("{head}{COMPLETE_PATCH}{signature}"))?;
    assert_parses_like_the_bare_patch(&format!("{head}{COMPLETE_PATCH}"))?;
    // A series: the second message's headers, bullet, `---` separator and
    // diffstat follow the first patch's last hunk directly.
    let second = "diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -3 +3 @@\n-before\n+after\n";
    for separator in [signature, ""] {
        let series = format!("{head}{COMPLETE_PATCH}{separator}{head}{second}{separator}");
        let parsed = parse_unbounded(&series);
        if !parsed.limitations.is_empty()
            || changed_texts(&parsed)
                != vec![
                    (
                        PathBuf::from("src/a.rs"),
                        vec!["old".to_string()],
                        vec!["new".to_string()],
                    ),
                    (
                        PathBuf::from("src/b.rs"),
                        vec!["before".to_string()],
                        vec!["after".to_string()],
                    ),
                ]
        {
            return Err(format!("series parsed unexpectedly: {parsed:?}"));
        }
    }
    // A 64-hex object id (SHA-256 repositories) separates messages the same way.
    let long_id = id.repeat(2)[..64].to_string();
    assert_parses_like_the_bare_patch(&format!(
        "{COMPLETE_PATCH}From {long_id} Mon Sep 17 00:00:00 2001\nSubject: next\n\n- bullet\n"
    ))
}

#[test]
fn excess_body_after_a_complete_hunk_stays_malformed() -> Result<(), String> {
    for tail in [
        // A blank line does not launder the excess line behind it.
        "\n+excess\n",
        "\n-excess\n",
        "\n context\n",
        // Near-misses of the mail separators are still body.
        "--\n",
        "--  \n",
        "-- x\n",
        "-From 0123456789abcdef0123456789abcdef01234567 Mon Sep 17 00:00:00 2001\n",
        "From: someone\n+excess\n",
        "From 0123 Mon Sep 17 00:00:00 2001\n+excess\n",
        "From 0123456789abcdef0123456789abcdef0123456g Mon Sep 17 00:00:00 2001\n+excess\n",
    ] {
        check_declared_hunk_status(&format!("{COMPLETE_PATCH}{tail}"), true)?;
    }
    Ok(())
}

#[test]
fn an_incomplete_hunk_still_reads_blank_and_signature_lines_as_body() -> Result<(), String> {
    // The header still owes one old and one new line: the empty line is the
    // stripped-space context line and `-- ` removes a line whose text is `- `.
    let blank_context =
        parse_unbounded("--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n\n");
    if !blank_context.limitations.is_empty() {
        return Err(format!("owed blank context was refused: {blank_context:?}"));
    }
    let after_blank =
        parse_unbounded("--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,3 +1,3 @@\n-old\n+new\n\n-x\n+y\n");
    let file = after_blank
        .changed_files
        .first()
        .ok_or_else(|| "blank-context control lost its file".to_string())?;
    if !after_blank.limitations.is_empty()
        || file
            .removed_lines
            .iter()
            .map(|l| l.line)
            .collect::<Vec<_>>()
            != [1, 3]
        || file.added_lines.iter().map(|l| l.line).collect::<Vec<_>>() != [1, 3]
    {
        return Err(format!(
            "owed blank context did not advance: {after_blank:?}"
        ));
    }
    let signature_shaped =
        parse_unbounded("--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1 @@\n-old\n-- \n+new\n");
    let file = signature_shaped
        .changed_files
        .first()
        .ok_or_else(|| "signature-shaped control lost its file".to_string())?;
    if !signature_shaped.limitations.is_empty()
        || changed_texts(&signature_shaped)
            != vec![(
                PathBuf::from("src/a.rs"),
                vec!["old".to_string(), "- ".to_string()],
                vec!["new".to_string()],
            )]
        || file.removed_lines.len() != 2
    {
        return Err(format!(
            "owed `-- ` removal was mistaken for a signature: {signature_shaped:?}"
        ));
    }
    Ok(())
}
