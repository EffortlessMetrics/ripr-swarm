#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::*;
use crate::output::path::path_identity_key_with;

#[test]
fn nfc_diff_path_matches_nfd_walk_path_only_when_normalization_insensitive() {
    // #8419: Linux-runnable macOS rule. NFC git spelling vs NFD walk
    // spelling of café.rs share an identity key only when the fold is on.
    let nfc = Path::new("caf\u{e9}.rs");
    let nfd = Path::new("cafe\u{301}.rs");
    assert_eq!(
        path_identity_key_with(nfc, false, true, true),
        path_identity_key_with(nfd, false, true, true),
        "NFC and NFD café.rs must match when normalization is injected"
    );
    assert_eq!(
        diff_path_identity_key_with(nfc, false, true, true),
        diff_path_identity_key_with(nfd, false, true, true)
    );
    assert_ne!(
        path_identity_key_with(nfc, false, true, false),
        path_identity_key_with(nfd, false, true, false),
        "NFC and NFD café.rs must stay distinct when the fold is off"
    );
    assert_ne!(
        diff_path_identity_key_with(nfc, false, true, false),
        diff_path_identity_key_with(nfd, false, true, false)
    );
}

#[cfg(not(target_os = "macos"))]
#[test]
fn host_diff_path_identity_key_keeps_nfc_and_nfd_distinct_off_macos() {
    assert_ne!(
        diff_path_identity_key(Path::new("caf\u{e9}.rs")),
        diff_path_identity_key(Path::new("cafe\u{301}.rs")),
        "Linux/Windows host keys must not fold NFC/NFD (#8419)"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn host_diff_path_identity_key_folds_nfc_and_nfd_on_macos() {
    assert_eq!(
        diff_path_identity_key(Path::new("caf\u{e9}.rs")),
        diff_path_identity_key(Path::new("cafe\u{301}.rs")),
        "macOS host keys fold NFC/NFD café.rs (#8419)"
    );
}

#[test]
fn artifact_root_gitignore_entry_escapes_patterns_separately_from_paths() {
    assert_eq!(
        artifact_root_gitignore_entry(Path::new("target/ripr")),
        "/target/ripr/"
    );
    for (root, expected) in [
        ("build/cache*", r"/build/cache\*/"),
        ("build/cache?", r"/build/cache\?/"),
        ("build/cache[1]", r"/build/cache\[1\]/"),
        ("build/cache space", "/build/cache space/"),
    ] {
        assert_eq!(artifact_root_gitignore_entry(Path::new(root)), expected);
        assert_eq!(artifact_root_pathspec(Path::new(root)), root);
    }
    #[cfg(unix)]
    assert_eq!(
        artifact_root_gitignore_entry(Path::new(r"build/cache\one")),
        r"/build/cache\\one/"
    );
}

/// The default artifact-root list the pipeline builds when nothing is
/// relocated.
fn default_artifact_roots() -> Vec<PathBuf> {
    vec![PathBuf::from("target").join("ripr")]
}

#[test]
fn is_ripr_artifact_path_matches_the_artifact_root_only() {
    let roots = default_artifact_roots();
    assert!(is_ripr_artifact_path_under(
        Path::new("target/ripr/cache/x.json"),
        &roots
    ));
    assert!(is_ripr_artifact_path_under(
        Path::new("target/ripr/pilot/pilot-summary.md"),
        &roots
    ));
    assert!(is_ripr_artifact_path_under(
        Path::new("target/ripr"),
        &roots
    ));
    assert!(!is_ripr_artifact_path_under(
        Path::new("target/other/x.json"),
        &roots
    ));
    assert!(!is_ripr_artifact_path_under(
        Path::new("src/target/ripr/x.json"),
        &roots
    ));
    assert!(!is_ripr_artifact_path_under(Path::new("target.rs"), &roots));
    assert!(!is_ripr_artifact_path_under(
        Path::new("targeted/ripr/x.json"),
        &roots
    ));
}

#[cfg(windows)]
#[test]
fn is_ripr_artifact_path_matches_the_native_backslash_form() {
    // Windows components() splits on both separator families, so a
    // native backslash spelling from platform APIs matches there.
    assert!(is_ripr_artifact_path_under(
        Path::new("target\\ripr\\reports\\gap.json"),
        &default_artifact_roots()
    ));
}

#[cfg(unix)]
#[test]
fn is_ripr_artifact_path_keeps_a_literal_backslash_directory_name() {
    // Unix treats backslash as an ordinary filename character: a
    // directory literally named `target\ripr` is NOT ripr's artifact
    // root, and a hand-written file under it must not be classified as
    // a tool artifact (#8257 review).
    let roots = default_artifact_roots();
    assert!(!is_ripr_artifact_path_under(
        Path::new("target\\ripr/user.rs"),
        &roots
    ));
    assert!(!is_ripr_artifact_path_under(
        Path::new("target\\ripr"),
        &roots
    ));
}

#[test]
fn ripr_artifact_roots_default_is_the_artifact_root() {
    let root = std::env::temp_dir().join("ripr-artifact-roots-default");
    assert_eq!(
        ripr_artifact_roots(&root, &root.join("target/ripr/cache"), None),
        vec![PathBuf::from("target").join("ripr")]
    );
    // The default Perl facts dir lives under target/ripr: no second root.
    assert_eq!(
        ripr_artifact_roots(
            &root,
            &root.join("target/ripr/cache"),
            Some(Path::new("target/ripr/perl-facts")),
        ),
        vec![PathBuf::from("target").join("ripr")]
    );
}

#[test]
fn ripr_artifact_roots_adds_relocated_bases_inside_the_repo() {
    let root = std::env::temp_dir().join("ripr-artifact-roots-relocated");
    // An in-repo relocation (RIPR_CACHE_DIR=.ripr-cache) joins the roots
    // at recognized layer directories under the relocated base, including
    // retired families older builds may still have written (#19764).
    // (PR #8901 review, devin #3).
    let mut expected = vec![PathBuf::from("target").join("ripr")];
    expected.extend(
        crate::analysis::seam_cache::cache_layer_names()
            .iter()
            .map(|layer| PathBuf::from(".ripr-cache").join(layer)),
    );
    assert_eq!(
        ripr_artifact_roots(&root, &root.join(".ripr-cache"), None),
        expected
    );
    assert!(
        expected
            .iter()
            .any(|path| path == &PathBuf::from(".ripr-cache").join("repo-compact-classified-seams")),
        "retired compact layers remain ripr-owned under an in-repo cache dir (#19764)"
    );
    // A configured [perl].cache_dir leaving target/ripr joins too; the
    // Perl writer owns the whole configured directory.
    assert_eq!(
        ripr_artifact_roots(
            &root,
            &root.join("target/ripr/cache"),
            Some(Path::new("facts/perl"))
        ),
        vec![
            PathBuf::from("target").join("ripr"),
            PathBuf::from("facts").join("perl"),
        ]
    );
}

#[test]
fn ripr_artifact_roots_scopes_a_shared_cache_base_to_writer_layers() {
    // PR #8901 review (devin #3): RIPR_CACHE_DIR may name a directory
    // that also holds user content. Only the writer's layer directories
    // are artifact roots; the base itself and everything beside the
    // layers stay user scope.
    let root = std::env::temp_dir().join("ripr-artifact-roots-shared-base");
    let roots = ripr_artifact_roots(&root, &root.join("src"), None);
    assert!(
        !roots.iter().any(|root| root == Path::new("src")),
        "the shared base itself must not be an artifact root: {roots:?}"
    );
    assert!(is_ripr_artifact_path_under(
        Path::new("src/repo-seam-facts/1.0/key.json"),
        &roots
    ));
    assert!(!is_ripr_artifact_path_under(
        Path::new("src/lib.rs"),
        &roots
    ));
}

#[test]
fn ripr_artifact_roots_refuses_unanchorable_bases() {
    let root = std::env::temp_dir().join("ripr-artifact-roots-refused");
    // Outside the repository: nothing to exclude or probe.
    let outside = std::env::temp_dir().join("ripr-artifact-roots-outside");
    assert_eq!(
        ripr_artifact_roots(&root, &outside, None),
        vec![PathBuf::from("target").join("ripr")]
    );
    // Parent-traversing bases are refused as well.
    assert_eq!(
        ripr_artifact_roots(&root, &root.join("..").join("elsewhere"), None),
        vec![PathBuf::from("target").join("ripr")]
    );
    assert_eq!(
        ripr_artifact_roots(
            &root,
            &root.join("target/ripr/cache"),
            Some(Path::new("../facts"))
        ),
        vec![PathBuf::from("target").join("ripr")]
    );
}

#[test]
fn is_ripr_artifact_path_under_matches_relocated_roots() {
    let roots = vec![
        PathBuf::from("target").join("ripr"),
        PathBuf::from(".ripr-cache").join("repo-seam-facts"),
    ];
    assert!(is_ripr_artifact_path_under(
        Path::new(".ripr-cache/repo-seam-facts/1.0/x.json"),
        &roots
    ));
    assert!(is_ripr_artifact_path_under(
        Path::new(".ripr-cache/repo-seam-facts"),
        &roots
    ));
    assert!(is_ripr_artifact_path_under(
        Path::new("target/ripr/cache/x.json"),
        &roots
    ));
    // Other depths and lookalikes stay user scope.
    assert!(!is_ripr_artifact_path_under(
        Path::new("pkg/.ripr-cache/repo-seam-facts/x"),
        &roots
    ));
    assert!(!is_ripr_artifact_path_under(
        Path::new(".ripr-cache/repo-seam-facts-extra/x"),
        &roots
    ));
    assert!(!is_ripr_artifact_path_under(
        Path::new(".ripr-cache/repo-corpus-fingerprint/x"),
        &roots
    ));
    assert!(!is_ripr_artifact_path_under(
        Path::new("src/lib.rs"),
        &roots
    ));
}

#[test]
fn artifact_root_pathspec_uses_forward_slashes() {
    assert_eq!(
        artifact_root_pathspec(&PathBuf::from("target").join("ripr")),
        "target/ripr"
    );
    assert_eq!(
        artifact_root_pathspec(&PathBuf::from(".ripr-cache")),
        ".ripr-cache"
    );
}

#[test]
fn named_c_control_escapes_keep_native_path_identity() {
    for (escape, control) in [('a', '\x07'), ('b', '\x08'), ('v', '\x0b'), ('f', '\x0c')] {
        let expected = PathBuf::from(format!("src/byte{control}.rs"));
        let marker = format!("\"b/src/byte\\{escape}.rs\"");
        assert_eq!(
            parse_new_path_marker(&format!("+++ {marker}")),
            Some(expected.clone())
        );
        assert_eq!(
            parse_old_path_for_confinement(&format!("--- \"a/src/byte\\{escape}.rs\"")),
            Some(expected.clone())
        );
        assert_eq!(
            parse_rename_to_path(&format!("rename to \"src/byte\\{escape}.rs\"")),
            Some(expected.clone())
        );
        assert_ne!(expected, PathBuf::from(format!("src/byte{escape}.rs")));
        assert_ne!(
            parse_new_path_marker(&format!("+++ \"b/src/byte\\\\{escape}.rs\"")),
            Some(expected)
        );
    }
}

#[test]
fn quoted_whitespace_old_headers_keep_plain_file_sections_separate() -> Result<(), String> {
    use super::super::parse::{parse_unified_diff_with_limit, parse_unified_diff_with_metadata};

    for (escape, control) in [('n', '\n'), ('t', '\t'), ('v', '\x0b'), ('f', '\x0c')] {
        let input = format!(
            "--- a/src/first.rs\n+++ b/src/first.rs\n@@ -2 +2 @@\n-before first\n+after first\n\
                 --- \"a/src/byte\\{escape}.rs\"\n+++ \"b/src/byte\\{escape}.rs\"\n@@ -4 +4 @@\n-before second\n+after second\n"
        );
        let unbounded = parse_unified_diff_with_metadata(&input);
        assert!(
            unbounded.limitations.is_empty(),
            "{escape}: {:?}",
            unbounded.limitations
        );
        assert_eq!(unbounded.truncated_file_sections, 0);
        for files in [
            unbounded.changed_files,
            parse_unified_diff_with_limit(&input, 2)?,
        ] {
            assert_eq!(files.len(), 2, "{escape}: {files:?}");
            for (path, line, before, after) in [
                (
                    PathBuf::from("src/first.rs"),
                    2,
                    "before first",
                    "after first",
                ),
                (
                    PathBuf::from(format!("src/byte{control}.rs")),
                    4,
                    "before second",
                    "after second",
                ),
            ] {
                let file = files
                    .iter()
                    .find(|file| file.path == path)
                    .ok_or_else(|| format!("missing {path:?}: {files:?}"))?;
                assert_eq!(file.removed_lines.len(), 1);
                assert_eq!(file.added_lines.len(), 1);
                assert_eq!(
                    (
                        file.removed_lines[0].line,
                        file.removed_lines[0].text.as_str()
                    ),
                    (line, before)
                );
                assert_eq!(
                    (file.added_lines[0].line, file.added_lines[0].text.as_str()),
                    (line, after)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn quoted_control_header_pair_inside_declared_hunk_stays_source_payload() {
    use super::super::parse::parse_unified_diff_with_metadata;

    let input = "--- a/src/first.rs\n+++ b/src/first.rs\n@@ -2,2 +2,2 @@\n--- \"a/src/byte\\v.rs\"\n+++ \"b/src/byte\\v.rs\"\n-before second\n+after second\n";
    let parsed = parse_unified_diff_with_metadata(input);
    assert!(parsed.limitations.is_empty());
    assert_eq!(parsed.changed_files.len(), 1);
    let file = &parsed.changed_files[0];
    assert_eq!(file.path, PathBuf::from("src/first.rs"));
    assert_eq!(file.removed_lines.len(), 2);
    assert_eq!(file.added_lines.len(), 2);
    assert_eq!(file.removed_lines[0].text, "-- \"a/src/byte\\v.rs\"");
    assert_eq!(file.added_lines[0].text, "++ \"b/src/byte\\v.rs\"");
    assert_eq!(file.removed_lines[1].text, "before second");
    assert_eq!(file.added_lines[1].text, "after second");
}

#[test]
fn tab_delimited_plain_headers_keep_paths_and_line_coordinates() -> Result<(), String> {
    use super::super::parse::{parse_unified_diff_with_limit, parse_unified_diff_with_metadata};

    for metadata in ["", "2026-10-16 00:00:00 +0000"] {
        let input = format!(
            "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -2 +3 @@\n-before a\n+after a\n\
                 --- a/src/b space.rs\t{metadata}\n+++ b/src/b space.rs\t{metadata}\n@@ -5 +7 @@\n-before b\n+after b\n"
        );
        let parsed = parse_unified_diff_with_metadata(&input);
        assert!(parsed.limitations.is_empty(), "{:?}", parsed.limitations);
        assert_eq!(parsed.truncated_file_sections, 0);
        for files in [
            parsed.changed_files,
            parse_unified_diff_with_limit(&input, 2)?,
        ] {
            assert_eq!(files.len(), 2, "{files:?}");
            for (file, path, old, new, before, after) in [
                (&files[0], "src/a.rs", 2, 3, "before a", "after a"),
                (&files[1], "src/b space.rs", 5, 7, "before b", "after b"),
            ] {
                assert_eq!(file.path, Path::new(path));
                assert_eq!(file.removed_lines.len(), 1);
                assert_eq!(file.added_lines.len(), 1);
                assert_eq!(file.removed_lines[0].line, old);
                assert_eq!(file.removed_lines[0].new_side_line, new);
                assert_eq!(file.removed_lines[0].text, before);
                assert_eq!(file.added_lines[0].line, new);
                assert_eq!(file.added_lines[0].new_side_line, new);
                assert_eq!(file.added_lines[0].text, after);
            }
        }
    }
    Ok(())
}

#[test]
fn tab_delimited_header_pair_inside_declared_hunk_stays_source() {
    use super::super::parse::parse_unified_diff_with_metadata;

    let patch = "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -2,2 +3,2 @@\n--- a/src/b space.rs\t\n+++ b/src/b space.rs\t\n-before\n+after\n";
    let parsed = parse_unified_diff_with_metadata(patch);
    assert!(parsed.limitations.is_empty());
    let files = parsed.changed_files;
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, Path::new("src/a.rs"));
    assert_eq!(files[0].removed_lines.len(), 2);
    assert_eq!(files[0].added_lines.len(), 2);
    assert_eq!(files[0].removed_lines[0].text, "-- a/src/b space.rs\t");
    assert_eq!(files[0].added_lines[0].text, "++ b/src/b space.rs\t");
    assert_eq!(files[0].added_lines[1].line, 4);
}

#[test]
fn unquoted_path_tokens_preserve_trailing_whitespace() {
    for suffix in [" ", "  ", "\u{2003}"] {
        let path = format!("src/same.rs{suffix}");
        let expected = Some(PathBuf::from(&path));
        for metadata in ["", "2026-10-19 00:00:00 +0000"] {
            assert_eq!(
                parse_new_path_marker(&format!("+++ b/{path}\t{metadata}\r")),
                expected
            );
            assert_eq!(
                parse_old_path_for_confinement(&format!("--- a/{path}\t{metadata}\r")),
                expected
            );
        }
        assert_eq!(
            parse_rename_from_path(&format!("rename from {path}")),
            expected
        );
        assert_eq!(parse_rename_to_path(&format!("rename to {path}")), expected);
        assert_eq!(
            parse_git_old_path(&format!("diff --git a/{path} b/destination.rs")),
            expected
        );
        assert_eq!(
            parse_new_path_marker(&format!("+++ \"b/{path}\"")),
            expected
        );
        assert_ne!(expected, Some(PathBuf::from("src/same.rs")));
    }
}

#[test]
fn trailing_whitespace_file_sections_keep_distinct_paths_and_scope() -> Result<(), String> {
    use super::super::parse::{parse_unified_diff_with_limit, parse_unified_diff_with_metadata};

    for suffix in [" ", "  ", "\u{2003}"] {
        let path = format!("src/same.rs{suffix}");
        let patch = format!(
            "--- a/src/same.rs\t\n+++ b/src/same.rs\t\n@@ -2 +3 @@\n-before ordinary\n+after ordinary\n\
                 --- a/{path}\t\n+++ b/{path}\t\n@@ -5 +7 @@\n-before spaced\n+after spaced\n"
        );
        for input in [patch.clone(), patch.replace('\n', "\r\n")] {
            let parsed = parse_unified_diff_with_metadata(&input);
            assert!(parsed.limitations.is_empty(), "{:?}", parsed.limitations);
            assert_eq!(parsed.truncated_file_sections, 0);
            let Err(error) = parse_unified_diff_with_limit(&input, 1) else {
                return Err("distinct whitespace paths fit in one file slot".to_string());
            };
            assert!(error.starts_with("diff_scope_oversized: at least 2 changed files"));
            for files in [
                parsed.changed_files,
                parse_unified_diff_with_limit(&input, 2)?,
            ] {
                assert_eq!(files.len(), 2, "{files:?}");
                for (file, expected, old, new, before, after) in [
                    (
                        &files[0],
                        "src/same.rs",
                        2,
                        3,
                        "before ordinary",
                        "after ordinary",
                    ),
                    (
                        &files[1],
                        path.as_str(),
                        5,
                        7,
                        "before spaced",
                        "after spaced",
                    ),
                ] {
                    assert_eq!(file.path, Path::new(expected));
                    assert_eq!(file.removed_lines.len(), 1);
                    assert_eq!(file.added_lines.len(), 1);
                    assert_eq!(file.removed_lines[0].line, old);
                    assert_eq!(file.removed_lines[0].text, before);
                    assert_eq!(file.added_lines[0].line, new);
                    assert_eq!(file.added_lines[0].text, after);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn c_quoted_paths_reconstruct_utf8_names_and_keep_invalid_bytes_distinct() {
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;

    // Valid UTF-8 sequences decode at the byte level, restoring the
    // on-disk name (#3601 review): \303\251 is é, not Ã©.
    assert_eq!(
        parse_diff_path_token("\"caf\\303\\251.rs\""),
        Some(DecodedPath::Text("café.rs".to_string()))
    );
    // Bytes that are not valid UTF-8 stay native in the path type on
    // Unix (#3609); Windows keeps the disclosed octal-residue text.
    #[cfg(unix)]
    assert_eq!(
        parse_diff_path_token("\"pricing_\\377.rs\""),
        Some(DecodedPath::Raw(
            std::ffi::OsStr::from_bytes(b"pricing_\xff.rs").to_os_string()
        ))
    );
    #[cfg(not(unix))]
    assert_eq!(
        parse_diff_path_token("\"pricing_\\377.rs\""),
        Some(DecodedPath::Text("pricing_\\377.rs".to_string()))
    );
    #[cfg(unix)]
    assert_eq!(
        parse_diff_path_token("\"pricing_\\376.rs\""),
        Some(DecodedPath::Raw(
            std::ffi::OsStr::from_bytes(b"pricing_\xfe.rs").to_os_string()
        ))
    );
    #[cfg(not(unix))]
    assert_eq!(
        parse_diff_path_token("\"pricing_\\376.rs\""),
        Some(DecodedPath::Text("pricing_\\376.rs".to_string()))
    );
    // Escaped backslash and metacharacters decode as before.
    assert_eq!(
        parse_diff_path_token("\"a\\\\b\\tc.rs\""),
        Some(DecodedPath::Text("a\\b\tc.rs".to_string()))
    );
    // No closing quote stays malformed.
    assert_eq!(parse_diff_path_token("\"unclosed.rs"), None);
}

#[test]
fn quoted_utf8_names_keep_their_workspace_identity() {
    // \303\251 is é: the decoded path must equal the on-disk name's path
    // byte-for-byte, on every platform.
    let decoded = parse_new_path_marker("+++ \"b/caf\\303\\251.rs\"");
    assert_eq!(decoded, Some(PathBuf::from("café.rs")));
    assert_eq!(
        native_path_from_git_token("\"venv/caf\\303\\251.py\""),
        PathBuf::from("venv/café.py"),
        "numstat C-quoted tokens must decode to the same native identity"
    );
    assert_eq!(
        native_path_from_git_token("src/plain.py"),
        PathBuf::from("src/plain.py")
    );
}

#[cfg(unix)]
#[test]
fn decoded_raw_bytes_stay_native_so_a_valid_name_cannot_mimic_them() {
    use std::os::unix::ffi::OsStrExt;

    // #3609: the invalid-byte name and the valid-UTF-8 name that
    // literally spells the old octal-residue text (`pricing_\377.rs`)
    // are two distinct files. Decoding through the path type keeps
    // their identities injective: the raw byte stays a raw byte and
    // never collapses onto the residue text, so the two paths cannot
    // merge in the parser's path-keyed map.
    let raw_byte = parse_new_path_marker("+++ \"b/pricing_\\377.rs\"");
    let mimic = parse_new_path_marker("+++ \"b/pricing_\\\\377.rs\"");

    assert_eq!(
        raw_byte.as_deref().map(|path| path.as_os_str().as_bytes()),
        Some(b"pricing_\xff.rs".as_slice()),
        "the decoded path must carry the raw byte, not octal-residue text"
    );
    assert_eq!(
        mimic.as_deref().map(|path| path.as_os_str().as_bytes()),
        Some(b"pricing_\\377.rs".as_slice()),
        "the literal mimic keeps its own distinct text identity"
    );
    assert_ne!(
        raw_byte, mimic,
        "a valid-UTF-8 name must not decode onto an invalid-byte name's path (#3609)"
    );
}

#[cfg(unix)]
#[test]
fn raw_byte_paths_confine_like_text_paths() {
    // Confinement applies to byte-native forms unchanged: a parent
    // directory inside a quoted raw-byte token is still rejected.
    assert_eq!(parse_new_path_marker("+++ \"b/../pricing_\\377.rs\""), None);
}

#[test]
fn parse_new_path_marker_strips_b_prefix() {
    let path = parse_new_path_marker("+++ b/src/lib.rs");
    assert_eq!(path, Some(PathBuf::from("src/lib.rs")));
}

#[test]
fn parse_new_path_marker_accepts_no_prefix() {
    let path = parse_new_path_marker("+++ src/lib.rs");
    assert_eq!(path, Some(PathBuf::from("src/lib.rs")));
}

#[test]
fn parse_new_path_marker_returns_none_for_dev_null() {
    assert_eq!(parse_new_path_marker("+++ /dev/null"), None);
}

#[test]
fn prefixless_binary_sections_read_only_on_exact_agreement() {
    let read = |header: &str, sentinel: &str| parse_prefixless_binary_path(header, sentinel);
    assert_eq!(
        read(
            "diff --git src/tax.rs src/tax.rs",
            "Binary files src/tax.rs and src/tax.rs differ"
        ),
        Some(PathBuf::from("src/tax.rs"))
    );
    assert_eq!(
        read(
            "diff --git tax.rs tax.rs",
            "Binary files tax.rs and tax.rs differ"
        ),
        Some(PathBuf::from("tax.rs"))
    );
    assert_eq!(
        read(
            "diff --git \"src/caf\\303\\251.rs\" \"src/caf\\303\\251.rs\"",
            "Binary files \"src/caf\\303\\251.rs\" and \"src/caf\\303\\251.rs\" differ"
        ),
        Some(PathBuf::from("src/café.rs"))
    );
    // Prefixed sides, a rename, a deletion and traversal are not read.
    assert_eq!(
        read(
            "diff --git a/src/x.rs b/src/x.rs",
            "Binary files a/src/x.rs and b/src/x.rs differ"
        ),
        None
    );
    assert_eq!(
        read(
            "diff --git src/a.rs src/b.rs",
            "Binary files src/a.rs and src/b.rs differ"
        ),
        None
    );
    assert_eq!(
        read(
            "diff --git src/x.rs src/x.rs",
            "Binary files src/x.rs and /dev/null differ"
        ),
        None
    );
    assert_eq!(
        read(
            "diff --git ../x.rs ../x.rs",
            "Binary files ../x.rs and ../x.rs differ"
        ),
        None
    );
}

#[test]
fn parse_git_old_path_confines_the_section_identity() {
    assert_eq!(
        parse_git_old_path("diff --git a/src/old.rs b/src/old.rs"),
        Some(PathBuf::from("src/old.rs"))
    );
    assert_eq!(
        parse_git_old_path("diff --git a/../../../etc/passwd b/../../../etc/passwd"),
        None
    );
}

#[test]
fn parse_git_old_path_pairs_each_destination_quoting_layout() {
    // #7795: git quotes each `diff --git` path independently with
    // `core.quotePath=true`. The old-path reader must pair an unquoted
    // old path with an independently quoted destination instead of
    // assuming symmetric quoting; the new-path-only case lost the old
    // path entirely, which dropped the rename from scope.
    let unicode_octal = "\\346\\227\\245\\346\\234\\254\\350\\252\\236";
    // Both paths unquoted (spaces stay unquoted in git output).
    assert_eq!(
        parse_git_old_path("diff --git a/src/old name.rs b/src/new name.rs"),
        Some(PathBuf::from("src/old name.rs"))
    );
    // Old path quoted only.
    assert_eq!(
        parse_git_old_path(&format!(
            "diff --git \"a/src/{unicode_octal}.rs\" b/src/lib.rs"
        )),
        Some(PathBuf::from("src/日本語.rs"))
    );
    // New path quoted only: the #7795 witness (ASCII -> Unicode rename).
    assert_eq!(
        parse_git_old_path(&format!(
            "diff --git a/src/lib.rs \"b/src/{unicode_octal}.rs\""
        )),
        Some(PathBuf::from("src/lib.rs"))
    );
    // Both paths quoted.
    assert_eq!(
        parse_git_old_path(&format!(
            "diff --git \"a/src/lib.rs\" \"b/src/{unicode_octal}.rs\""
        )),
        Some(PathBuf::from("src/lib.rs"))
    );
    // Confinement is unchanged for the mixed layout: a traversal old
    // path paired with a quoted destination is still rejected.
    assert_eq!(
        parse_git_old_path(&format!(
            "diff --git a/../../../etc/passwd \"b/src/{unicode_octal}.rs\""
        )),
        None
    );
}

#[test]
fn parse_new_path_marker_rejects_traversal() {
    assert_eq!(parse_new_path_marker("+++ b/../escape.rs"), None);
    assert_eq!(parse_new_path_marker("+++ ../../../etc/passwd"), None);
}

#[test]
fn parse_new_path_marker_strips_curdir() {
    // A path like `./src/lib.rs` normalizes to `src/lib.rs`.
    let path = parse_new_path_marker("+++ b/./src/lib.rs");
    assert_eq!(path, Some(PathBuf::from("src/lib.rs")));
}

#[test]
fn parse_new_path_marker_parses_c_quoted_path() {
    let path = parse_new_path_marker("+++ \"b/src/my file.rs\"");
    assert_eq!(path, Some(PathBuf::from("src/my file.rs")));
}

#[test]
fn parse_new_path_marker_parses_octal_escape() {
    // \040 is the C-quoted form of a space.
    let path = parse_new_path_marker("+++ \"b/src/my\\040file.rs\"");
    assert_eq!(path, Some(PathBuf::from("src/my file.rs")));
}

#[test]
fn is_new_path_marker_recognizes_valid_markers() {
    assert!(is_new_path_marker("+++ b/src/lib.rs"));
    assert!(is_new_path_marker("+++ /dev/null"));
    assert!(is_new_path_marker("+++ \"b/src/file with space.rs\""));
}

#[test]
fn is_new_path_marker_rejects_non_markers() {
    assert!(!is_new_path_marker("--- a/src/lib.rs"));
    assert!(!is_new_path_marker("++ payload with spaces"));
    assert!(!is_new_path_marker("regular line"));
}

#[test]
fn parse_old_path_marker_recognizes_valid_markers() {
    assert!(parse_old_path_marker("--- a/src/lib.rs"));
    assert!(parse_old_path_marker("--- /dev/null"));
}

#[test]
fn parse_old_path_marker_rejects_non_markers() {
    assert!(!parse_old_path_marker("+++ b/src/lib.rs"));
    assert!(!parse_old_path_marker("regular line"));
}

/// #13949: on Windows `\` separates components and `C:` is a drive prefix,
/// so backslash traversal and drive-letter spellings must confine like
/// their `/` forms. Windows-only because `Path` on other hosts reads those
/// spellings as one literal file name.
#[cfg(windows)]
#[test]
fn windows_separator_and_drive_spellings_are_confined() {
    // The drive letter is assembled so the repository's local-path
    // scanner does not read the fixture as a machine path.
    let drive = "C";
    for marker in [
        "+++ b/..\\..\\evil.rs".to_string(),
        "+++ b/src\\..\\..\\evil.rs".to_string(),
        format!("+++ {drive}:/evil.rs"),
        format!("+++ {drive}:evil.rs"),
        format!("+++ b/{drive}:/evil.rs"),
        "+++ \\\\server\\share\\evil.rs".to_string(),
        "+++ \"b/..\\\\..\\\\evil.rs\"".to_string(),
    ] {
        let marker = marker.as_str();
        assert_eq!(parse_new_path_marker(marker), None, "{marker}");
        assert!(is_new_path_marker(marker), "{marker} must stay a boundary");
    }
    // `Path` equality compares components, so compare the stored spelling
    // as text: the confined path must keep git's `/`, not the native `\`.
    assert_eq!(
        parse_new_path_marker("+++ b/src\\a.rs")
            .as_deref()
            .and_then(Path::to_str),
        Some("src/a.rs")
    );
}

/// Quote `bytes` the way git does under `core.quotePath=true`: octal for
/// bytes at or above 0x80 and for control bytes, named escapes for the
/// C ones, and a backslash before `\` and `"`.
#[cfg(unix)]
fn git_c_quote(bytes: &[u8]) -> String {
    let mut quoted = String::from("\"");
    for &byte in bytes {
        match byte {
            0x07 => quoted.push_str("\\a"),
            0x08 => quoted.push_str("\\b"),
            b'\t' => quoted.push_str("\\t"),
            b'\n' => quoted.push_str("\\n"),
            0x0b => quoted.push_str("\\v"),
            0x0c => quoted.push_str("\\f"),
            b'\r' => quoted.push_str("\\r"),
            b'"' => quoted.push_str("\\\""),
            b'\\' => quoted.push_str("\\\\"),
            0x20..=0x7e => quoted.push(byte as char),
            other => quoted.push_str(&format!("\\{other:03o}")),
        }
    }
    quoted.push('"');
    quoted
}

/// What confinement must make of `bytes`, computed without the parser:
/// empty and `.` segments vanish, any `..` segment rejects, and nothing
/// left rejects.
#[cfg(unix)]
fn expected_confined(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut kept: Vec<&[u8]> = Vec::new();
    for segment in bytes.split(|byte| *byte == b'/') {
        match segment {
            b"" | b"." => {}
            b".." => return None,
            other => kept.push(other),
        }
    }
    (!kept.is_empty()).then(|| kept.join(&b'/'))
}

#[cfg(unix)]
proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config {
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(256),
        failure_persistence: None,
        ..proptest::test_runner::Config::default()
    })]

    /// #13949: a git C-quoted old-path marker (octal escapes, quotes,
    /// backslashes, non-UTF-8 bytes) confines to exactly the relative
    /// path an independent oracle predicts, and an accepted path never
    /// carries `..`, a root or a prefix.
    #[test]
    fn proptest_c_quoted_old_path_confines_like_the_oracle(
        segments in proptest::collection::vec(
            proptest::prop_oneof![
                2 => proptest::strategy::Just(b"..".to_vec()),
                2 => proptest::strategy::Just(b".".to_vec()),
                1 => proptest::strategy::Just(Vec::new()),
                6 => proptest::collection::vec(
                    proptest::prop_oneof![
                        4 => 0x20u8..=0x7e,
                        1 => 1u8..=0x1f,
                        2 => 0x80u8..=0xff,
                        1 => proptest::strategy::Just(b'.'),
                        1 => proptest::strategy::Just(b'"'),
                        1 => proptest::strategy::Just(b'\\'),
                    ],
                    0..6,
                ),
            ],
            0..6,
        ),
        leading_slash in proptest::bool::ANY,
    ) {
        use std::os::unix::ffi::OsStrExt;
        let mut bytes: Vec<u8> = segments.join(&b'/');
        if leading_slash {
            bytes.insert(0, b'/');
        }
        let marker = format!("--- {}", git_c_quote(&[b"a/".as_slice(), &bytes].concat()));
        let confined = parse_old_path_for_confinement(&marker);
        // `a//x` strips one side prefix and leaves the absolute `/x`.
        let expected = if bytes.first() == Some(&b'/') {
            None
        } else {
            expected_confined(&bytes)
        };
        proptest::prop_assert_eq!(
            confined.as_ref().map(|path| path.as_os_str().as_bytes().to_vec()),
            expected
        );
        if let Some(path) = confined {
            proptest::prop_assert!(path.is_relative());
            proptest::prop_assert!(
                path.components().all(|part| matches!(part, Component::Normal(_)))
            );
        }
    }

    /// #13949: the same oracle holds for the new-path marker when git
    /// C-quotes it, so the `+++` reader cannot drift from the `---` one.
    #[test]
    fn proptest_c_quoted_new_path_confines_like_the_oracle(
        segments in proptest::collection::vec(
            proptest::prop_oneof![
                2 => proptest::strategy::Just(b"..".to_vec()),
                2 => proptest::strategy::Just(b".".to_vec()),
                1 => proptest::strategy::Just(Vec::new()),
                6 => proptest::collection::vec(
                    proptest::prop_oneof![
                        4 => 0x20u8..=0x7e,
                        1 => 1u8..=0x1f,
                        2 => 0x80u8..=0xff,
                        1 => proptest::strategy::Just(b'.'),
                        1 => proptest::strategy::Just(b'"'),
                        1 => proptest::strategy::Just(b'\\'),
                    ],
                    0..6,
                ),
            ],
            0..6,
        ),
    ) {
        use std::os::unix::ffi::OsStrExt;
        let bytes: Vec<u8> = segments.join(&b'/');
        let marker = format!("+++ {}", git_c_quote(&[b"b/".as_slice(), &bytes].concat()));
        let confined = parse_new_path_marker(&marker);
        let expected = if bytes.first() == Some(&b'/') {
            None
        } else {
            expected_confined(&bytes)
        };
        proptest::prop_assert_eq!(
            confined.as_ref().map(|path| path.as_os_str().as_bytes().to_vec()),
            expected
        );
    }

    /// #13949: a non-quoted `+++` marker (git leaves ordinary names
    /// unquoted) confines like the oracle, strips exactly one `b/`, and is
    /// always recognized as a file-section boundary even when confinement
    /// rejects it (#2099): a rejected marker must not leave its hunk as
    /// payload of the previous file.
    #[test]
    fn proptest_unquoted_new_path_marker_confines_and_stays_a_boundary(
        segments in proptest::collection::vec(
            proptest::prop_oneof![
                2 => proptest::strategy::Just("..".to_string()),
                2 => proptest::strategy::Just(".".to_string()),
                1 => proptest::strategy::Just(String::new()),
                1 => proptest::strategy::Just("b".to_string()),
                6 => "[!#-\\[\\]-~]{1,6}",
            ],
            0..6,
        ),
        with_prefix in proptest::bool::ANY,
    ) {
        use std::os::unix::ffi::OsStrExt;
        let path = segments.join("/");
        let token = if with_prefix { format!("b/{path}") } else { path };
        let marker = format!("+++ {token}");
        // The oracle strips exactly one `b/` and then applies the shared
        // segment rules; a leading `/` is a root and rejects.
        let body = token.strip_prefix("b/").unwrap_or(&token);
        let expected = if body.starts_with('/') {
            None
        } else {
            expected_confined(body.as_bytes())
        };
        proptest::prop_assert_eq!(
            parse_new_path_marker(&marker)
                .as_ref()
                .map(|path| path.as_os_str().as_bytes().to_vec()),
            expected
        );
        if !token.is_empty() {
            proptest::prop_assert!(is_new_path_marker(&marker));
        }
    }
}

/// A retained leading `..` must survive the next `..` (#19173): `../..` once
/// folded to an empty path, which the anchoring check then read as the root.
#[test]
fn lexical_normalize_keeps_a_leading_parent_chain() {
    assert_eq!(lexical_normalize(Path::new("../..")), Path::new("../.."));
    assert_eq!(
        lexical_normalize(Path::new("../../x")),
        Path::new("../../x")
    );
    assert_eq!(lexical_normalize(Path::new("a/../..")), Path::new(".."));
    assert_eq!(lexical_normalize(Path::new("a/b/..")), Path::new("a"));
}

#[test]
fn a_rename_header_must_name_exactly_the_metadata_pair() {
    let matches = |header: &str, old: &str, new: &str| {
        super::git_header_matches_rename(header, Path::new(old), Path::new(new))
    };
    for (header, old, new) in [
        (
            "diff --git a/src/old.rs b/src/new.rs",
            "src/old.rs",
            "src/new.rs",
        ),
        (
            r#"diff --git "a/src/q\"x.rs" "b/src/n\"w.rs""#,
            "src/q\"x.rs",
            "src/n\"w.rs",
        ),
    ] {
        assert!(matches(header, old, new), "{header}");
    }
    for (header, old, new) in [
        // Another old file, quoted or not.
        (
            r#"diff --git "a/src/q\"x.rs" b/src/new.rs"#,
            "src/old.rs",
            "src/new.rs",
        ),
        (
            "diff --git a/src/other.rs b/src/new.rs",
            "src/old.rs",
            "src/new.rs",
        ),
        // A side without its prefix.
        (
            r#"diff --git "src/old.rs" b/src/new.rs"#,
            "src/old.rs",
            "src/new.rs",
        ),
        (
            "diff --git a/src/old.rs src/new.rs",
            "src/old.rs",
            "src/new.rs",
        ),
        (
            r#"diff --git a/src/old.rs "src/new.rs""#,
            "src/old.rs",
            "src/new.rs",
        ),
        // Text after the destination.
        (
            r#"diff --git a/src/old.rs "b/src/new.rs" more"#,
            "src/old.rs",
            "src/new.rs",
        ),
        (
            "diff --git a/src/old.rs b/src/new.rs\tmore",
            "src/old.rs",
            "src/new.rs",
        ),
    ] {
        assert!(!matches(header, old, new), "{header}");
    }
}

#[test]
fn relative_paths_in_diff_git_header_reads_quoted_binary_patch_paths() {
    let header = "diff --git \"a/src/blob.rs\" \"b/src/blob.rs\"";
    let (old, new) = relative_paths_in_diff_git_header(header).map_or_else(
        || {
            panic!("quoted diff --git header must decode both sides");
        },
        |paths| paths,
    );
    assert_eq!(old, Path::new("src/blob.rs"));
    assert_eq!(new, Path::new("src/blob.rs"));
}
