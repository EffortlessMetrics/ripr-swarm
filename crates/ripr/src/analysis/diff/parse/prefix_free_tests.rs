#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
//! #20919: a patch written without side prefixes keeps a real `a/` or `b/`
//! directory. In its own file so appended parser tests elsewhere do not
//! collide with it.
use super::*;

/// One modified-line section; `header` is the `diff --git` line, if any.
fn one_edit(header: Option<&str>, old: &str, new: &str) -> String {
    let header = header.map_or_else(String::new, |names| format!("diff --git {names}\n"));
    format!("{header}--- {old}\n+++ {new}\n@@ -1 +1 @@\n-a\n+b\n")
}

fn changed_paths(diff: &str) -> Vec<String> {
    parse_unified_diff(diff)
        .iter()
        .map(|file| file.path.to_string_lossy().replace('\\', "/"))
        .collect()
}

#[test]
fn a_patch_without_prefixes_keeps_a_real_a_or_b_directory() {
    for path in ["a/src/lib.rs", "b/src/lib.rs", "b/a b.rs"] {
        let tab = if path.contains(' ') { "\t" } else { "" };
        let marker = format!("{path}{tab}");
        let git = one_edit(Some(&format!("{path} {path}")), &marker, &marker);
        assert_eq!(changed_paths(&git), [path], "{git}");
        let plain = one_edit(None, &marker, &marker);
        assert_eq!(changed_paths(&plain), [path], "{plain}");
    }
    let stamped = one_edit(
        None,
        "b/src/lib.rs\t2026-01-01 00:00:00",
        "b/src/lib.rs\t2026-01-02 00:00:00",
    );
    assert_eq!(changed_paths(&stamped), ["b/src/lib.rs"]);
    let quoted = "\"b/s\\303\\251.rs\"";
    let git = one_edit(Some(&format!("{quoted} {quoted}")), quoted, quoted);
    assert_eq!(changed_paths(&git), ["b/s\u{e9}.rs"]);
}

#[test]
fn a_prefixed_patch_still_strips_its_sides() {
    for path in ["src/lib.rs", "a/src/lib.rs", "b/src/lib.rs"] {
        let (old, new) = (format!("a/{path}"), format!("b/{path}"));
        let git = one_edit(Some(&format!("{old} {new}")), &old, &new);
        assert_eq!(changed_paths(&git), [path], "{git}");
        let plain = one_edit(None, &old, &new);
        assert_eq!(changed_paths(&plain), [path], "{plain}");
    }
    // `git diff -R` swaps the sides, so its names differ too.
    let reversed = one_edit(
        Some("b/src/lib.rs a/src/lib.rs"),
        "b/src/lib.rs",
        "a/src/lib.rs",
    );
    assert_eq!(changed_paths(&reversed), ["a/src/lib.rs"]);
}

#[test]
fn added_and_deleted_files_without_prefixes_keep_their_directory() {
    let added = "diff --git b/new.rs b/new.rs\nnew file mode 100644\n--- /dev/null\n+++ b/new.rs\n@@ -0,0 +1 @@\n+a\n";
    assert_eq!(changed_paths(added), ["b/new.rs"]);
    for path in ["a/old.rs", "b/old.rs"] {
        let deleted = format!(
            "diff --git {path} {path}\ndeleted file mode 100644\n--- {path}\n+++ /dev/null\n@@ -1 +0,0 @@\n-a\n"
        );
        let parsed = parse_unified_diff_with_metadata(&deleted);
        assert_eq!(parsed.deleted_paths, [PathBuf::from(path)]);
    }
    let binary = "diff --git b/x.png b/x.png\nBinary files b/x.png and b/x.png differ\n";
    let parsed = parse_unified_diff_with_metadata(binary);
    assert_eq!(parsed.binary_paths, [PathBuf::from("b/x.png")]);
}

#[test]
fn a_rename_without_prefixes_keeps_its_directory() {
    for (metadata, old, new) in [
        ("rename", "b/old.rs", "b/new.rs"),
        ("rename", "src/old.rs", "b/new.rs"),
        ("copy", "b/old.rs", "a/new.rs"),
    ] {
        let diff = format!(
            "diff --git {old} {new}\nsimilarity index 90%\n{metadata} from {old}\n{metadata} to {new}\n--- {old}\n+++ {new}\n@@ -1 +1 @@\n-a\n+b\n"
        );
        assert_eq!(changed_paths(&diff), [new], "{diff}");
    }
}

/// Nothing in these says whether `b/` is a prefix, so they read as before.
#[test]
fn a_patch_with_no_evidence_still_reads_b_as_a_prefix() {
    let added = "--- /dev/null\n+++ b/new.rs\n@@ -0,0 +1 @@\n+a\n";
    assert_eq!(changed_paths(added), ["new.rs"]);
    let renamed = one_edit(None, "a/old.rs", "b/new.rs");
    assert_eq!(changed_paths(&renamed), ["new.rs"]);
}
