#![cfg(not(ripr_lib_test_skip = "analysis::diff_intake_disclosure"))]
use super::{
    binary_rendered_source_paths, binary_source_detail, deleted_files_disclosure,
    deletion_only_scope_sentence, is_any_lfs_pointer_line, is_lfs_pointer_line,
    is_lfs_pointer_source, metadata_line_names_routed_path,
};
use std::path::{Path, PathBuf};

#[test]
fn a_deletion_beside_other_changes_names_the_file_and_the_narrower_scope() -> Result<(), String> {
    let message = deleted_files_disclosure(&[PathBuf::from("src/pricing.rs")], true)
        .ok_or_else(|| "a deleted file must produce a disclosure".to_string())?;
    assert_eq!(
        message,
        "ripr: diff deleted 1 file(s) (src/pricing.rs); deleted files produce no probes \
             (deleted behavior has no new-side code to analyze), so this result covers only \
             the other changed files."
    );
    Ok(())
}

#[test]
fn a_deletion_only_diff_keeps_its_wording_and_names_the_files() -> Result<(), String> {
    let paths = ["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs"].map(PathBuf::from);
    let message = deleted_files_disclosure(&paths, false)
        .ok_or_else(|| "deleted files must produce a disclosure".to_string())?;
    assert_eq!(
        message,
        "ripr: diff deleted 4 file(s) (src/a.rs, src/b.rs, src/c.rs and 1 more); \
             deletion-only diffs produce no probes (deleted behavior has no new-side code to \
             analyze)."
    );
    assert_eq!(deleted_files_disclosure(&[], false), None);
    assert_eq!(deleted_files_disclosure(&[], true), None);
    Ok(())
}

/// #16977: the MCP empty-scope cause for a deletion-only diff names the
/// base it was analyzed against and the same deletion fact the stderr line
/// carries, and says a different base does not help.
#[test]
fn a_deletion_only_scope_sentence_names_the_base_and_the_deleted_files() -> Result<(), String> {
    let named = deletion_only_scope_sentence(Some("main"), &["calc.py".to_string()])
        .ok_or_else(|| "a deleted file must produce a cause".to_string())?;
    assert_eq!(
        named,
        "the committed diff against requested base `main` only deleted files: diff deleted 1 \
             file(s) (calc.py); deletion-only diffs produce no probes (deleted behavior has no \
             new-side code to analyze), so a different base does not make them analyzable. This \
             is not an all-clear for the deleted behavior or the tests it held"
    );
    let stderr = deleted_files_disclosure(&[PathBuf::from("calc.py")], false)
        .ok_or_else(|| "a deleted file must produce a disclosure".to_string())?;
    let fact = stderr
        .strip_prefix("ripr: ")
        .and_then(|rest| rest.strip_suffix('.'))
        .ok_or_else(|| format!("stderr shape changed: {stderr}"))?;
    assert!(named.contains(fact), "{named} / {fact}");
    let default = deletion_only_scope_sentence(None, &["calc.py".to_string()])
        .ok_or_else(|| "a deleted file must produce a cause".to_string())?;
    assert!(
        default.starts_with("the committed diff against the default base only deleted files"),
        "{default}"
    );
    assert_eq!(deletion_only_scope_sentence(Some("main"), &[]), None);
    Ok(())
}

#[test]
fn a_control_character_in_a_deleted_path_is_written_escaped() -> Result<(), String> {
    let message = deleted_files_disclosure(&[PathBuf::from("src/\u{1b}[2Jx.rs")], true)
        .ok_or_else(|| "a deleted file must produce a disclosure".to_string())?;
    assert!(!message.contains('\u{1b}'), "{message}");
    assert!(message.contains("src/\\u{1b}[2Jx.rs"), "{message}");
    Ok(())
}

#[test]
fn only_unread_routed_sources_are_named() {
    let paths = [
        "src/tax.rs",
        "logo.png",
        "app/x and y.py",
        "src/copied.rs",
        "src/café.rs",
    ]
    .map(PathBuf::from);
    let named = binary_rendered_source_paths(&paths, |path| path == Path::new("src/copied.rs"));
    assert_eq!(
        named,
        vec![
            "src/tax.rs".to_string(),
            "app/x and y.py".to_string(),
            "src/café.rs".to_string(),
        ]
    );
    assert!(binary_rendered_source_paths(&[], |_| false).is_empty());
}

#[test]
fn hostile_names_keep_the_detail_inside_the_limitation_cap() {
    let name = format!("src/{}.rs", "\u{1b}".repeat(400));
    let detail = binary_source_detail(&[name.clone(), name.clone(), name]);
    assert!(
        detail.chars().count() <= crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
        "{detail}"
    );
    assert!(!detail.contains('\u{1b}'));
}

#[test]
fn the_binary_source_detail_counts_and_escapes_the_paths() {
    let detail = binary_source_detail(&["src/\u{1b}x.rs".to_string()]);
    assert_eq!(
        detail,
        "1 changed source file(s) were rendered by git as binary, so their changes were not \
             analyzed: src/\\u{1b}x.rs"
    );
}

/// #17383: only the exact LFS spec `version` line and a full lowercase
/// sha256 `oid` line count; source that merely mentions them does not.
#[test]
fn lfs_pointer_lines_are_recognized_exactly() {
    let oid = format!("oid sha256:{}", "a0".repeat(32));
    for line in [
        "version https://git-lfs.github.com/spec/v1",
        "version https://git-lfs.github.com/spec/v1\r",
        oid.as_str(),
    ] {
        assert!(is_lfs_pointer_line(line), "{line:?}");
    }
    for line in [
        "size 183",
        "// version https://git-lfs.github.com/spec/v1",
        "    oid sha256:a0a0",
        &format!("oid sha256:{}", "A0".repeat(32)),
        &format!("oid sha256:{}", "a0".repeat(31)),
        &format!("oid sha256:{}0", "a0".repeat(32)),
        &format!("let oid = \"oid sha256:{}\";", "a0".repeat(32)),
    ] {
        assert!(!is_lfs_pointer_line(line), "{line:?}");
    }
}

#[test]
fn only_routed_source_files_with_pointer_lines_are_lfs_pointer_sources() {
    use crate::analysis::diff::{ChangedFile, ChangedLine};
    let file = |path: &str, texts: &[&str]| ChangedFile {
        path: PathBuf::from(path),
        added_lines: texts
            .iter()
            .enumerate()
            .map(|(index, text)| ChangedLine {
                line: index + 1,
                text: (*text).to_string(),
                new_side_line: index + 1,
            })
            .collect(),
        removed_lines: Vec::new(),
    };
    let oid = format!("oid sha256:{}", "a0".repeat(32));
    let ext = format!("ext-0-foo sha256:{}", "b1".repeat(32));
    let whole = [
        "version https://git-lfs.github.com/spec/v1",
        ext.as_str(),
        oid.as_str(),
        "size 183",
    ];
    assert!(is_lfs_pointer_source(&file("src/lib.rs", &whole)));
    assert!(is_lfs_pointer_source(&file(
        "src/lib.rs",
        &[&oid, "size 12\r"]
    )));
    assert!(is_lfs_pointer_source(&file("pkg/mod.py", &[&oid])));
    assert!(!is_lfs_pointer_source(&file("model.bin", &[&oid])));
    assert!(!is_lfs_pointer_source(&file("src/lib.rs", &["    x + 1"])));
    // A size line alone is not a pointer change.
    assert!(!is_lfs_pointer_source(&file("src/lib.rs", &["size 183"])));
    // A source file that quotes a pointer in a raw string also changes code,
    // so it stays analyzed.
    assert!(!is_lfs_pointer_source(&file(
        "src/lfs_tests.rs",
        &["const POINTER: &str = r#\"", &oid, "\"#;"]
    )));
}

/// A file counts as an LFS pointer only when every changed line is one, so a
/// source line that merely starts like a pointer line must not pass.
#[test]
fn a_source_line_that_starts_like_a_pointer_line_is_not_one() {
    let hash = "0123456789abcdef".repeat(4);
    for line in [
        "size 1234",
        "size 1234\r",
        &format!("oid sha256:{hash}"),
        &format!("ext-0-lfs_filter2 sha256:{hash}"),
    ] {
        assert!(is_any_lfs_pointer_line(line), "{line:?}");
    }
    for line in [
        "size ",
        "size 12 bytes",
        "size of the buffer",
        "ext-0-filter = load()",
        &format!("ext-filter sha256:{hash}"),
        &format!("ext--filter sha256:{hash}"),
        &format!("ext-x-filter sha256:{hash}"),
        &format!("ext-0- sha256:{hash}"),
        &format!("ext-0-my filter sha256:{hash}"),
        &format!("ext-0-filter sha256:{}", &hash[1..]),
        &format!("ext-0-filter sha256:{}", hash.to_uppercase()),
    ] {
        assert!(!is_any_lfs_pointer_line(line), "{line:?}");
    }
}

#[test]
fn a_moved_asset_is_not_a_routed_source() {
    for line in ["rename from src/lib.rs", "copy to \"src/caf\\303\\251.rs\""] {
        assert!(metadata_line_names_routed_path(line), "{line}");
    }
    for line in [
        "rename from assets/logo.png",
        "copy to \"assets/logo.png\"",
        "similarity index 90%",
    ] {
        assert!(!metadata_line_names_routed_path(line), "{line}");
    }
}

/// The listing is one row of the report, whatever a deleted file is called.
#[test]
fn a_deleted_source_name_stays_on_one_line() {
    let detail = super::deleted_source_detail(&[PathBuf::from("src/a\nZZMARK x.rs")]);
    assert_eq!(
        detail,
        "deleted source not analyzed (1 file): src/a\\nZZMARK x.rs"
    );
}
