#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::{expand_copy_destinations, expand_within, whole_file_as_added};
use crate::analysis::diff::{ChangedFile, parse_unified_diff_with_metadata};
use crate::diff_scope_guard::DiffScopeOversized;
use std::path::PathBuf;

fn unique_temp_dir(label: &str) -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock failed: {error}"))?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ripr-copy-section-test-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(dir.join("src"))
        .map_err(|error| format!("mkdir {}: {error}", dir.display()))?;
    Ok(dir)
}

fn write(path: PathBuf, text: &str) -> Result<(), String> {
    std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// One file's path, added lines and removed-line count.
type FileShape = (PathBuf, Vec<(usize, usize, String)>, usize);

fn shape(files: &[ChangedFile]) -> Vec<FileShape> {
    files
        .iter()
        .map(|file| {
            (
                file.path.clone(),
                file.added_lines
                    .iter()
                    .map(|line| (line.line, line.new_side_line, line.text.clone()))
                    .collect(),
                file.removed_lines.len(),
            )
        })
        .collect()
}

const SOURCE: &str = "pub fn fee(amount: i64) -> i64 {\n    amount + 1\n}\n";

fn added_file_patch(path: &str, source: &str) -> String {
    let body = source
        .lines()
        .map(|line| format!("+{line}\n"))
        .collect::<String>();
    format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n{body}",
        source.lines().count()
    )
}

#[test]
fn a_copy_destination_reads_as_the_added_file_the_plain_patch_names() -> Result<(), String> {
    let root = unique_temp_dir("expand")?;
    // CRLF on disk and a byte-order mark: the patch spelling has neither.
    let on_disk = format!("\u{feff}{}", SOURCE.replace('\n', "\r\n"));
    write(root.join("src/fee.rs"), &on_disk)?;

    let pure = "diff --git a/src/price.rs b/src/fee.rs\nsimilarity index 100%\ncopy from src/price.rs\ncopy to src/fee.rs\n";
    let edited = "diff --git a/src/price.rs b/src/fee.rs\nsimilarity index 80%\ncopy from src/price.rs\ncopy to src/fee.rs\n--- a/src/price.rs\n+++ b/src/fee.rs\n@@ -2 +2 @@\n-    amount - 1\n+    amount + 1\n";
    let plain = parse_unified_diff_with_metadata(&added_file_patch("src/fee.rs", SOURCE));
    for patch in [pure, edited] {
        let mut parsed = parse_unified_diff_with_metadata(patch);
        assert_eq!(
            parsed.copy_destination_paths,
            vec![PathBuf::from("src/fee.rs")],
            "{patch}"
        );
        assert_eq!(parsed.renamed_file_count, 0, "{patch}");
        expand_copy_destinations(
            &mut parsed.changed_files,
            &parsed.copy_destination_paths,
            &root,
        )?;
        assert_eq!(
            shape(&parsed.changed_files),
            shape(&plain.changed_files),
            "{patch}"
        );
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn only_a_verified_copy_destination_on_disk_is_expanded() -> Result<(), String> {
    let root = unique_temp_dir("verified")?;
    write(root.join("src/fee.rs"), SOURCE)?;
    write(root.join("src/new.rs"), SOURCE)?;

    // A rename with an edit keeps its hunk lines: its other lines moved.
    let rename = "diff --git a/src/old.rs b/src/new.rs\nsimilarity index 80%\nrename from src/old.rs\nrename to src/new.rs\n--- a/src/old.rs\n+++ b/src/new.rs\n@@ -2 +2 @@\n-    amount - 1\n+    amount + 1\n";
    // `copy to` naming a path the header does not, no `similarity index`,
    // and `copy from` naming another source: none is a copy destination.
    let foreign = "diff --git a/src/price.rs b/src/other.rs\nsimilarity index 100%\ncopy from src/price.rs\ncopy to src/fee.rs\n";
    let bare =
        "diff --git a/src/price.rs b/src/fee.rs\ncopy from src/price.rs\ncopy to src/fee.rs\n";
    let other_source = "diff --git a/src/price.rs b/src/fee.rs\nsimilarity index 100%\ncopy from src/lib.rs\ncopy to src/fee.rs\n";
    for patch in [rename, foreign, bare, other_source] {
        let mut parsed = parse_unified_diff_with_metadata(patch);
        assert!(parsed.copy_destination_paths.is_empty(), "{patch}");
        let before = shape(&parsed.changed_files);
        expand_copy_destinations(
            &mut parsed.changed_files,
            &parsed.copy_destination_paths,
            &root,
        )?;
        assert_eq!(shape(&parsed.changed_files), before, "{patch}");
    }

    // A verified destination that is absent, or reached through a
    // symlink, stays registered with the lines its section carried.
    let absent = "diff --git a/src/price.rs b/src/gone.rs\nsimilarity index 100%\ncopy from src/price.rs\ncopy to src/gone.rs\n";
    let mut parsed = parse_unified_diff_with_metadata(absent);
    assert_eq!(
        parsed.copy_destination_paths,
        vec![PathBuf::from("src/gone.rs")]
    );
    expand_copy_destinations(
        &mut parsed.changed_files,
        &parsed.copy_destination_paths,
        &root,
    )?;
    assert_eq!(
        shape(&parsed.changed_files),
        vec![(PathBuf::from("src/gone.rs"), Vec::new(), 0)]
    );
    #[cfg(unix)]
    {
        let outside = unique_temp_dir("outside")?;
        write(outside.join("secret.rs"), SOURCE)?;
        std::os::unix::fs::symlink(outside.join("secret.rs"), root.join("src/gone.rs"))
            .map_err(|error| error.to_string())?;
        let mut parsed = parse_unified_diff_with_metadata(absent);
        expand_copy_destinations(
            &mut parsed.changed_files,
            &parsed.copy_destination_paths,
            &root,
        )?;
        assert!(
            parsed
                .changed_files
                .iter()
                .all(|file| file.added_lines.is_empty())
        );
        std::fs::remove_dir_all(&outside).map_err(|error| error.to_string())?;
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

/// #23517: a copied source file is counted apart from the data files beside
/// it, and a copied data file against their higher ceiling.
#[test]
fn copied_files_count_against_the_ceiling_of_their_kind() -> Result<(), String> {
    let root = unique_temp_dir("kinds")?;
    write(root.join("src").join("a.rs"), SOURCE)?;
    write(root.join("src").join("b.json"), &"1\n".repeat(31))?;
    let copy = |name: &str| {
        format!("diff --git a/old b/{name}\nsimilarity index 100%\ncopy from old\ncopy to {name}\n")
    };
    let expand = |names: &[&str], limit: usize| {
        let diff: String = names.iter().map(|name| copy(name)).collect();
        let mut parsed = parse_unified_diff_with_metadata(&diff);
        let copies = parsed.copy_destination_paths.clone();
        expand_within(&mut parsed.changed_files, &copies, &root, limit)
            .map_err(|error| error.diff_scope_oversized().cloned())
    };
    // Three source lines and 31 data lines.
    assert_eq!(expand(&["src/a.rs", "src/b.json"], 4), Ok(true));
    assert_eq!(
        expand(&["src/a.rs", "src/b.json"], 3),
        Err(Some(DiffScopeOversized::at_least_other_changed_lines(
            30, 31
        )))
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn the_changed_line_ceiling_stops_the_first_copy_past_it() -> Result<(), String> {
    let root = unique_temp_dir("ceiling")?;
    // Three lines per file.
    for name in ["a.rs", "b.rs", "c.rs"] {
        write(root.join("src").join(name), SOURCE)?;
    }
    let copies = ["a.rs", "b.rs", "c.rs"]
        .iter()
        .map(|name| {
            format!(
                "diff --git a/src/price.rs b/src/{name}\nsimilarity index 100%\ncopy from src/price.rs\ncopy to src/{name}\n"
            )
        })
        .collect::<String>();
    let parse = || parse_unified_diff_with_metadata(&copies);

    // Nine lines fit a ceiling of nine.
    let mut parsed = parse();
    assert!(expand_within(
        &mut parsed.changed_files,
        &parsed.copy_destination_paths,
        &root,
        9
    )?);
    assert_eq!(
        shape(&parsed.changed_files)
            .iter()
            .map(|(_, added, _)| added.len())
            .collect::<Vec<_>>(),
        vec![3, 3, 3]
    );

    // A ceiling of four admits the first file; the second is refused
    // and the third is never read.
    let mut parsed = parse();
    let refusal = expand_within(
        &mut parsed.changed_files,
        &parsed.copy_destination_paths,
        &root,
        4,
    );
    assert_eq!(
        refusal
            .as_ref()
            .err()
            .and_then(|error| error.diff_scope_oversized()),
        Some(&DiffScopeOversized::copied_at_least_changed_lines(4, 5)),
        "{refusal:?}"
    );
    assert_eq!(
        shape(&parsed.changed_files)
            .iter()
            .map(|(_, added, _)| added.len())
            .collect::<Vec<_>>(),
        vec![3, 0, 0]
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn whole_file_lines_are_numbered_from_one_without_endings() {
    let lines = whole_file_as_added("a\r\n\r\nb", usize::MAX);
    let seen = lines
        .iter()
        .map(|line| (line.line, line.new_side_line, line.text.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(seen, vec![(1, 1, "a"), (2, 2, ""), (3, 3, "b")]);
    assert!(whole_file_as_added("", usize::MAX).is_empty());
    assert_eq!(whole_file_as_added("a\nb\nc\n", 2).len(), 2);
}

/// Only the copied file is new code. A file edited in the same diff keeps
/// its own changed lines, whatever else it holds on disk.
#[test]
fn an_edited_file_beside_a_copy_keeps_its_own_lines() -> Result<(), String> {
    let root = unique_temp_dir("beside")?;
    write(root.join("src/fee.rs"), SOURCE)?;
    write(root.join("src/lib.rs"), SOURCE)?;
    let edit = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    amount - 1\n+    amount + 1\n";
    let copy = "diff --git a/src/price.rs b/src/fee.rs\nsimilarity index 100%\ncopy from src/price.rs\ncopy to src/fee.rs\n";
    let mut parsed = parse_unified_diff_with_metadata(&format!("{copy}{edit}"));
    let expanded = expand_copy_destinations(
        &mut parsed.changed_files,
        &parsed.copy_destination_paths,
        &root,
    )?;
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert!(expanded);
    let sizes: Vec<_> = parsed
        .changed_files
        .iter()
        .map(|file| {
            (
                file.path.clone(),
                file.added_lines.len(),
                file.removed_lines.len(),
            )
        })
        .collect();
    assert_eq!(
        sizes,
        [
            (PathBuf::from("src/fee.rs"), 3, 0),
            (PathBuf::from("src/lib.rs"), 1, 1),
        ]
    );
    Ok(())
}
