#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;

fn parse_uri(value: &str) -> Result<Uri, String> {
    value
        .parse()
        .map_err(|err| format!("failed to parse test URI {value}: {err}"))
}

#[test]
fn file_uri_for_path_percent_encodes_spaces_and_symbols() -> Result<(), String> {
    let uri = file_uri_for_path(Path::new("/tmp/ripr fixtures/a#b?.rs"))?;

    assert_eq!(uri.as_str(), "file:///tmp/ripr%20fixtures/a%23b%3F.rs");
    assert_eq!(
        path_from_file_uri(&uri).ok_or("expected decoded path")?,
        PathBuf::from("/tmp/ripr fixtures/a#b?.rs")
    );
    Ok(())
}

#[test]
fn file_uri_for_path_percent_encodes_unicode_relative_paths() -> Result<(), String> {
    let uri = file_uri_for_path(Path::new("workspace/ripr/src/cafe_menu.rs"))?;
    assert_eq!(uri.as_str(), "file:///workspace/ripr/src/cafe_menu.rs");

    let uri = file_uri_for_path(Path::new("workspace/ripr/src/café.rs"))?;
    assert_eq!(uri.as_str(), "file:///workspace/ripr/src/caf%C3%A9.rs");
    Ok(())
}

#[test]
fn invalid_percent_encoding_is_not_a_file_path() -> Result<(), String> {
    // Valid percent-encoding of non-UTF-8 bytes: an exact byte path on
    // Unix (round-trip), unsupported on Windows.
    let uri = parse_uri("file:///tmp/%FF.rs")?;
    if cfg!(unix) {
        assert!(path_from_file_uri(&uri).is_some());
        assert!(file_uris_match(&uri, &uri));
    } else {
        assert_eq!(path_from_file_uri(&uri), None);
    }
    Ok(())
}

#[test]
fn path_from_file_uri_rejects_non_file_scheme() -> Result<(), String> {
    let uri = parse_uri("https://example.test/src.rs")?;

    assert_eq!(path_from_file_uri(&uri), None);
    assert!(!file_uris_match(&uri, &uri));
    Ok(())
}

#[test]
fn file_uris_match_normalizes_percent_encoded_separators() -> Result<(), String> {
    let encoded_separator = parse_uri("file:///workspace/ripr/src%2Flib.rs")?;
    let literal_separator = parse_uri("file:///workspace/ripr/src/lib.rs")?;

    assert!(file_uris_match(&encoded_separator, &literal_separator));
    Ok(())
}

#[test]
fn windows_drive_file_uris_match_case_insensitively() -> Result<(), String> {
    let upper = parse_uri("file:///C:/Work/Ripr/src/lib.rs")?;
    let lower = parse_uri("file:///c:/Work/Ripr/src/lib.rs")?;

    assert!(file_uris_match(&upper, &lower));
    Ok(())
}

#[test]
fn file_uris_match_keeps_non_windows_paths_case_sensitive() -> Result<(), String> {
    let upper = parse_uri("file:///workspace/ripr/src/Lib.rs")?;
    let lower = parse_uri("file:///workspace/ripr/src/lib.rs")?;

    assert!(!file_uris_match_on(&upper, &lower, false));
    Ok(())
}

#[test]
fn file_uris_match_folds_posix_paths_on_case_insensitive_hosts() -> Result<(), String> {
    let upper = parse_uri("file:///workspace/ripr/src/Lib.rs")?;
    let lower = parse_uri("file:///workspace/ripr/src/lib.rs")?;
    let other = parse_uri("file:///workspace/ripr/src/main.rs")?;

    assert!(file_uris_match_on(&upper, &lower, true));
    assert!(!file_uris_match_on(&upper, &other, true));
    Ok(())
}

#[test]
fn root_containment_follows_explicit_host_case_rule() {
    let root = Path::new("/Workspace/Ripr");
    let candidate = Path::new("/workspace/ripr/src/lib.rs");
    assert!(paths_equal_or_below_on(root, candidate, true));
    assert!(!paths_equal_or_below_on(root, candidate, false));
    assert!(!paths_equal_or_below_on(
        root,
        Path::new("/workspace/other/lib.rs"),
        true
    ));
    assert!(paths_equal_or_below_on(
        root,
        Path::new("/Workspace/Ripr/a.rs"),
        false
    ));
}

#[test]
fn path_is_within_root_rejects_traversal_and_foreign_absolute_paths() {
    let root = Path::new("/workspace/ripr");
    assert!(path_is_within_root(root, Path::new("src/lib.rs")));
    assert!(path_is_within_root(
        root,
        Path::new("/workspace/ripr/src/lib.rs")
    ));
    assert!(!path_is_within_root(root, Path::new("../outside.rs")));
    assert!(!path_is_within_root(root, Path::new("/workspace/other.rs")));
}

#[cfg(windows)]
#[test]
fn windows_drive_root_containment_uses_path_components() {
    let separator = std::path::MAIN_SEPARATOR;
    let root = PathBuf::from(format!("C:{separator}"));
    let lower_case_child = PathBuf::from(format!("c:{separator}workspace{separator}src.rs"));
    let workspace = PathBuf::from(format!("C:{separator}workspace"));
    let workspace_sibling =
        PathBuf::from(format!("C:{separator}workspace-sibling{separator}src.rs"));
    assert!(paths_equal_or_below(&root, &lower_case_child));
    let c_child = PathBuf::from(format!(
        "C:{separator}workspace{separator}src{separator}lib.rs"
    ));
    let d_child = PathBuf::from(format!(
        "D:{separator}workspace{separator}src{separator}lib.rs"
    ));
    assert!(paths_equal_or_below(&root, &c_child));
    assert!(paths_equal_or_below(&root, &root));
    assert!(!paths_equal_or_below(&workspace, &workspace_sibling));
    assert!(!paths_equal_or_below(&root, &d_child));
}

#[test]
fn path_is_within_root_rejects_missing_leaf_under_symlink_ancestor() -> Result<(), String> {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-uri-root-{suffix}"));
    let outside = std::env::temp_dir().join(format!("ripr-uri-outside-{suffix}"));
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|err| err.to_string())?;
    let link = root.join("linked");

    #[cfg(unix)]
    let link_result = std::os::unix::fs::symlink(&outside, &link);
    #[cfg(windows)]
    let link_result = std::os::windows::fs::symlink_dir(&outside, &link);
    if let Err(err) = link_result {
        eprintln!("skipping symlink containment test: {err}");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
        return Ok(());
    }

    assert!(!path_is_within_root(&root, Path::new("linked/missing.rs")));
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
    std::fs::remove_dir_all(&outside).map_err(|err| err.to_string())?;
    Ok(())
}

fn symlink_dir(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let result = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let result = std::os::windows::fs::symlink_dir(target, link);
    result
}

/// A missing-tail candidate with a `..` segment still canonicalizes through
/// its existing ancestors, so it matches a root reached through a symlink.
/// Before the retry it fell back to the uncanonicalized lexical form and was
/// dropped as outside the workspace; on Windows the same mismatch is the
/// `\\?\` verbatim prefix on every canonical root.
#[test]
fn missing_tail_with_parent_segment_matches_a_canonical_root() -> Result<(), String> {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let real = std::env::temp_dir().join(format!("ripr-uri-dotdot-real-{suffix}"));
    let alias = std::env::temp_dir().join(format!("ripr-uri-dotdot-alias-{suffix}"));
    std::fs::create_dir_all(&real).map_err(|err| err.to_string())?;
    if let Err(err) = symlink_dir(&real, &alias) {
        eprintln!("skipping symlinked-root containment test: {err}");
        let _ = std::fs::remove_dir_all(&real);
        return Ok(());
    }

    let dotted = alias.join("src").join("nested").join("..").join("app.py");
    let within = path_is_within_root(&alias, &dotted);
    let escaped = path_is_within_root(
        &alias,
        &alias.join("src").join("..").join("..").join("outside.py"),
    );
    let _ = std::fs::remove_file(&alias).or_else(|_| std::fs::remove_dir(&alias));
    std::fs::remove_dir_all(&real).map_err(|err| err.to_string())?;
    assert!(
        within,
        "src/nested/../app.py under a symlinked root was dropped"
    );
    assert!(
        !escaped,
        "a lexical escape above the root must stay outside"
    );
    Ok(())
}

/// The lexical fallback must not let `..` hide a symlinked ancestor:
/// `linked/missing/../x.rs` resolves through `linked`, which points outside.
#[test]
fn parent_segment_cannot_hide_a_symlink_escape() -> Result<(), String> {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-uri-dotdot-root-{suffix}"));
    let outside = std::env::temp_dir().join(format!("ripr-uri-dotdot-outside-{suffix}"));
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|err| err.to_string())?;
    if let Err(err) = symlink_dir(&outside, &root.join("linked")) {
        eprintln!("skipping symlink escape test: {err}");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
        return Ok(());
    }

    let contained = path_is_within_root(&root, Path::new("linked/missing/../x.rs"));
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
    std::fs::remove_dir_all(&outside).map_err(|err| err.to_string())?;
    assert!(
        !contained,
        "linked/missing/../x.rs escapes through the symlink"
    );
    Ok(())
}

#[test]
fn file_uri_is_within_root_rejects_non_file_and_foreign_uris() -> Result<(), String> {
    let root = Path::new("/workspace/ripr");
    let inside = parse_uri("file:///workspace/ripr/src/lib.rs")?;
    let outside = parse_uri("file:///workspace/other/src/lib.rs")?;
    let foreign = parse_uri("https://example.test/src/lib.rs")?;
    assert!(file_uri_is_within_root(root, &inside));
    assert!(!file_uri_is_within_root(root, &outside));
    assert!(!file_uri_is_within_root(root, &foreign));
    Ok(())
}

#[test]
fn read_artifact_capped_reads_small_file_and_reports_missing() -> Result<(), String> {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ripr-uri-capped-read-{suffix}"));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let path = dir.join("artifact.json");
    std::fs::write(&path, "{\"records\":[]}").map_err(|err| err.to_string())?;

    assert_eq!(
        read_artifact_capped(&path),
        CappedArtifactRead::Contents("{\"records\":[]}".to_string())
    );
    assert_eq!(
        read_artifact_capped(&dir.join("absent.json")),
        CappedArtifactRead::Missing
    );

    std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())?;
    Ok(())
}

#[test]
fn read_artifact_capped_with_limit_rejects_oversize_and_non_utf8() -> Result<(), String> {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ripr-uri-capped-limit-{suffix}"));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let path = dir.join("artifact.json");
    std::fs::write(&path, "abcd").map_err(|err| err.to_string())?;

    // Four bytes is under any real cap but over a 3-byte test limit.
    assert_eq!(
        read_artifact_capped_with_limit(&path, 3),
        CappedArtifactRead::Unusable
    );
    assert_eq!(
        read_artifact_capped_with_limit(&path, 4),
        CappedArtifactRead::Contents("abcd".to_string())
    );

    let binary_path = dir.join("artifact.bin");
    std::fs::write(&binary_path, [0xff, 0xfe, 0xfd]).map_err(|err| err.to_string())?;
    assert_eq!(
        read_artifact_capped_with_limit(&binary_path, 1024),
        CappedArtifactRead::Unusable
    );

    std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())?;
    Ok(())
}

/// A checkout can supply `target/ripr/reports/*` as a FIFO or a link to
/// `/dev/zero`; the capped read must refuse both without blocking (#15275).
#[cfg(unix)]
#[test]
fn read_artifact_capped_refuses_fifo_and_device_links_without_blocking() -> Result<(), String> {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ripr-uri-capped-nonregular-{suffix}"));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let fifo = dir.join("fifo.json");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .map_err(|err| format!("mkfifo: {err}"))?;
    assert!(made.success(), "mkfifo failed");
    let link = dir.join("zero.json");
    std::os::unix::fs::symlink("/dev/zero", &link).map_err(|err| err.to_string())?;
    let (tx, rx) = std::sync::mpsc::channel();
    let probes = [fifo, link];
    std::thread::spawn(move || {
        let outcomes = probes
            .iter()
            .map(|probe| read_artifact_capped(probe))
            .collect::<Vec<_>>();
        let _ = tx.send(outcomes);
    });
    let outcomes = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|err| format!("a non-regular artifact read blocked: {err}"))?;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        outcomes,
        vec![CappedArtifactRead::Unusable, CappedArtifactRead::Unusable]
    );
    Ok(())
}

#[test]
fn local_file_uri_forms_share_path_and_identity() -> Result<(), String> {
    let canonical = parse_uri("file:///workspace/ripr/caf%C3%A9.rs")?;
    for value in [
        "file:/workspace/ripr/caf%C3%A9.rs",
        "file:///workspace/ripr/caf%C3%A9.rs",
        "file://localhost/workspace/ripr/caf%C3%A9.rs",
        "FiLe://LOCALHOST/workspace/ripr/caf%C3%A9.rs",
    ] {
        let uri = parse_uri(value)?;
        assert_eq!(
            path_from_file_uri(&uri),
            Some(PathBuf::from("/workspace/ripr/café.rs")),
            "{value}"
        );
        assert!(file_uris_match(&canonical, &uri), "{value}");
        assert!(file_uris_match(&uri, &canonical), "{value}");
    }
    Ok(())
}

#[test]
fn local_file_uri_forms_preserve_windows_drive_paths() -> Result<(), String> {
    let canonical = parse_uri("file:///c:/Work/Ripr/src/lib.rs")?;
    for value in [
        "file:/C:/Work/Ripr/src/lib.rs",
        "file://localhost/C:/Work/Ripr/src/lib.rs",
        "FILE://LOCALHOST/C%3A/Work/Ripr/src/lib.rs",
    ] {
        let uri = parse_uri(value)?;
        assert_eq!(
            path_from_file_uri(&uri),
            Some(PathBuf::from(
                ["C:", "Work", "Ripr", "src", "lib.rs"].join("/")
            )),
            "{value}"
        );
        assert!(file_uris_match(&canonical, &uri), "{value}");
        assert!(file_uris_match(&uri, &canonical), "{value}");
    }
    Ok(())
}

#[test]
fn file_uri_rejects_nonlocal_authorities_before_containment() -> Result<(), String> {
    let root = std::env::temp_dir().join("ripr-uri-authority-root");
    for value in [
        "file://remote.example/src/lib.rs",
        "file://localhost.example/src/lib.rs",
        "file://127.0.0.1/src/lib.rs",
        "file://[::1]/src/lib.rs",
        "file://user@localhost/src/lib.rs",
        "file://localhost:80/src/lib.rs",
        "file://local%68ost/src/lib.rs",
    ] {
        let uri = parse_uri(value)?;
        assert_eq!(path_from_file_uri(&uri), None, "{value}");
        assert!(!file_uris_match(&uri, &uri), "{value}");
        assert!(!file_uri_is_within_root(&root, &uri), "{value}");
    }
    Ok(())
}

#[test]
fn file_uri_rejects_network_share_paths_with_local_authority() -> Result<(), String> {
    let root = std::env::temp_dir().join("ripr-uri-network-share-root");
    for value in [
        "file:////remote.example/share/lib.rs",
        "file://localhost//remote.example/share/lib.rs",
        "file:///%2Fremote.example/share/lib.rs",
        "file:/%2F/remote.example/share/lib.rs",
    ] {
        let uri = parse_uri(value)?;
        assert_eq!(path_from_file_uri(&uri), None, "{value}");
        assert!(!file_uris_match(&uri, &uri), "{value}");
        assert!(!file_uri_is_within_root(&root, &uri), "{value}");
    }
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn unix_backslash_filename_does_not_alias_a_directory_separator() -> Result<(), String> {
    let backslash = parse_uri("file:///w/a%5Cb.rs")?;
    let nested = parse_uri("file:///w/a/b.rs")?;
    // Negative experiment: rewriting `\` on every host makes these equal.
    assert!(!file_uris_match_on(&backslash, &nested, false));
    assert!(!file_uris_match_on(&backslash, &nested, true));
    assert_eq!(
        path_from_file_uri(&backslash),
        Some(PathBuf::from("/w/a\\b.rs"))
    );
    assert_eq!(
        path_from_file_uri(&nested),
        Some(PathBuf::from("/w/a/b.rs"))
    );
    // The encoder represents the file and round-trips it.
    let emitted = file_uri_for_path(Path::new("/w/a\\b.rs"))?;
    assert_eq!(emitted.as_str(), "file:///w/a%5Cb.rs");
    assert!(file_uris_match_on(&emitted, &backslash, false));
    // A traversal-looking backslash run is one literal filename on Unix.
    let literal = parse_uri("file:///a/..%5c..%5cetc/passwd")?;
    assert_eq!(
        path_from_file_uri(&literal),
        Some(PathBuf::from("/a/..\\..\\etc/passwd"))
    );
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn unix_unc_and_cross_host_backslash_spellings_stay_refused_or_literal() -> Result<(), String> {
    // A UNC spelling is refused at emission on every host.
    if let Ok(uri) = file_uri_for_path(Path::new("\\\\srv\\a")) {
        return Err(format!("UNC path must be refused, got {}", uri.as_str()));
    }
    // `%5C%5C` is a literal two-byte filename prefix on Unix, not a UNC
    // share: it is admitted as a relative-looking literal segment and
    // never equals the `//` network-share spelling or `/srv/a`.
    let literal = parse_uri("file:///%5C%5Csrv%5Ca")?;
    assert_eq!(
        path_from_file_uri(&literal),
        Some(PathBuf::from("/\\\\srv\\a"))
    );
    let slash = parse_uri("file:///srv/a")?;
    assert!(!file_uris_match_on(&literal, &slash, false));
    assert_eq!(path_from_file_uri(&parse_uri("file:////srv/a")?), None);
    // A percent-encoded `..` segment is still a traversal and is refused.
    assert!(path_from_file_uri(&parse_uri("file:///a/%2e%2e/b")?).is_none());
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn unix_drive_shaped_backslash_spelling_does_not_alias_slash_form() -> Result<(), String> {
    let literal = ["C:", "a", "b.rs"].join("\\");
    let slash = ["C:", "a", "b.rs"].join("/");
    // Negative experiment: rewriting `\` for drive-shaped text gives both
    // the same URI and the same decoded path.
    assert_ne!(
        crate::output::path::path_identity_key(Path::new(&literal)),
        crate::output::path::path_identity_key(Path::new(&slash))
    );
    if let Ok(uri) = file_uri_for_path(Path::new(&literal)) {
        return Err(format!("expected refusal, got {}", uri.as_str()));
    }
    let emitted = file_uri_for_path(Path::new(&slash))?;
    assert_eq!(emitted.as_str(), "file:///C:/a/b.rs");
    let encoded = parse_uri("file:///C:/a%5Cb.rs")?;
    assert!(!file_uris_match_on(&encoded, &emitted, false));
    assert_ne!(path_from_file_uri(&encoded), path_from_file_uri(&emitted));
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_drive_backslash_spelling_separates_on_windows() -> Result<(), String> {
    let slash = parse_uri("file:///C:/a/b.rs")?;
    let backslash = parse_uri("file:///C:/a%5Cb.rs")?;
    assert!(file_uris_match_on(&slash, &backslash, false));
    let emitted = file_uri_for_path(Path::new(["C:", "a", "b.rs"].join("\\").as_str()))?;
    assert!(file_uris_match_on(&emitted, &slash, false));
    Ok(())
}

#[cfg(unix)]
#[test]
fn non_utf8_drive_forms_follow_the_utf8_admission_rules() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let bytes = |value: &[u8]| PathBuf::from(OsStr::from_bytes(value));
    // Built at runtime so the source has no local Windows path token.
    let drive = "C";
    let expected = [drive.as_bytes(), b":/a", &[0xff]].concat();
    // Absolute drive parity with the UTF-8 route: leading slash dropped,
    // exact payload bytes kept, for every local authority spelling.
    for prefix in ["file:///", "file://localhost/", "file:/"] {
        let uri = parse_uri(&format!("{prefix}{drive}:/a%FF"))?;
        assert_eq!(path_from_file_uri(&uri), Some(bytes(&expected)), "{prefix}");
    }
    assert_eq!(
        path_from_file_uri(&parse_uri(&format!("file:///{drive}:/a"))?),
        Some(PathBuf::from(format!("{drive}:/a")))
    );
    // Drive-relative shapes are refused like `file:///C:x`.
    assert_eq!(path_from_file_uri(&parse_uri("file:///C:x")?), None);
    for refused in ["file:///C:x%FF", "file://localhost/C:x%FF", "file:/C:%FF"] {
        assert_eq!(path_from_file_uri(&parse_uri(refused)?), None, "{refused}");
    }
    // Distinct payloads and no case fold, even on a case-insensitive host.
    let ff = parse_uri(&format!("file:///{drive}:/a%FF"))?;
    let fe = parse_uri(&format!("file:///{drive}:/a%FE"))?;
    let upper = parse_uri(&format!("file:///{drive}:/A%FF"))?;
    assert!(!file_uris_match_on(&ff, &fe, true));
    assert!(!file_uris_match_on(&ff, &upper, true));
    assert!(file_uris_match_on(&ff, &ff, true));
    Ok(())
}

#[cfg(unix)]
#[test]
fn legitimate_drive_shaped_unix_names_round_trip() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    // Negative experiment: an emission-only repair (or none) leaves the
    // decoder refusing `/a:b\c.rs` as a drive-relative path.
    for (path, wire) in [
        ("/a:b\\c.rs", "file:///./a:b%5Cc.rs"),
        ("a:b\\c.rs", "file:///./a:b%5Cc.rs"),
        ("/z:", "file:///./z:"),
    ] {
        let uri = file_uri_for_path(Path::new(path))?;
        assert_eq!(uri.as_str(), wire, "{path}");
        assert_eq!(
            path_from_file_uri(&uri),
            Some(PathBuf::from(format!("/{}", path.trim_start_matches('/')))),
            "{path}"
        );
    }
    let raw = Path::new(OsStr::from_bytes(b"/a:b\xFF"));
    let uri = file_uri_for_path(raw)?;
    assert_eq!(uri.as_str(), "file:///./a:b%FF");
    assert_eq!(path_from_file_uri(&uri).as_deref(), Some(raw));
    // Real drive-relative and foreign spellings stay refused or unaliased.
    assert_eq!(path_from_file_uri(&parse_uri("file:///a:b%5Cc.rs")?), None);
    assert_eq!(path_from_file_uri(&parse_uri("file:///C:x")?), None);
    let foreign = ["C:", "a", "b.rs"].join("\\");
    if let Ok(uri) = file_uri_for_path(Path::new(&foreign)) {
        return Err(format!(
            "foreign spelling must be refused: {}",
            uri.as_str()
        ));
    }
    let slash = file_uri_for_path(Path::new(&["C:", "a", "b.rs"].join("/")))?;
    assert_eq!(
        slash.as_str(),
        format!("file:///{}", ["C:", "a", "b.rs"].join("/"))
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn distinct_non_utf8_paths_keep_distinct_file_uris() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let first = Path::new(OsStr::from_bytes(b"/w/a\xFF.rs"));
    let second = Path::new(OsStr::from_bytes(b"/w/a\xFE.rs"));
    let first_uri = file_uri_for_path(first)?;
    let second_uri = file_uri_for_path(second)?;
    // Negative experiment: `to_string_lossy` maps both to `a\u{FFFD}.rs`.
    assert_ne!(first_uri.as_str(), second_uri.as_str());
    assert_eq!(first_uri.as_str(), "file:///w/a%FF.rs");
    assert_eq!(second_uri.as_str(), "file:///w/a%FE.rs");
    assert!(!file_uris_match_on(&first_uri, &second_uri, false));
    assert!(!file_uris_match_on(&first_uri, &second_uri, true));
    // Emitted URIs decode back to the exact byte paths (round trip).
    assert_eq!(path_from_file_uri(&first_uri).as_deref(), Some(first));
    assert_eq!(path_from_file_uri(&second_uri).as_deref(), Some(second));
    assert!(file_uris_match_on(&first_uri, &first_uri, false));
    // A byte path never matches a UTF-8 path, and a `\` byte stays literal.
    let utf8 = file_uri_for_path(Path::new("/w/a.rs"))?;
    assert!(!file_uris_match_on(&first_uri, &utf8, false));
    let backslash = parse_uri("file:///w/a%5C%FF.rs")?;
    assert_eq!(
        path_from_file_uri(&backslash).as_deref(),
        Some(Path::new(OsStr::from_bytes(b"/w/a\\\xFF.rs")))
    );
    // The admission rules hold for byte paths too.
    for refused in [
        "file:///w/%2e%2e/a%FF",
        "file:///w/a%FF%00",
        "file://remote/w/a%FF",
        "file:////w/a%FF",
    ] {
        assert_eq!(path_from_file_uri(&parse_uri(refused)?), None, "{refused}");
    }
    // A non-UTF-8 path with a parent segment cannot be collapsed.
    if let Ok(uri) = file_uri_for_path(Path::new(OsStr::from_bytes(b"/w/../a\xFF"))) {
        return Err(format!(
            "parent segment must be refused, got {}",
            uri.as_str()
        ));
    }
    Ok(())
}

#[test]
fn file_uri_rejects_parent_directory_segments() -> Result<(), String> {
    let root = std::env::temp_dir().join("ripr-uri-parent-segment-root");
    for value in [
        "file:///a/../../etc/passwd",
        "file:///tmp/../etc/passwd",
        "file://localhost/a/../../etc/passwd",
        "file:/a/../../etc/passwd",
        "file:///a/%2e%2e/etc/passwd",
        "file:///a/%2E%2E/%2e%2e/etc/passwd",
        "file:///a/..%2f..%2fetc/passwd",
        "file:///workspace/src/../lib.rs",
        "file:///C:/Windows/../system.ini",
        "file:///C:/Windows/%2e%2e/system.ini",
        "file://localhost/C:/Windows/../system.ini",
    ] {
        let uri = parse_uri(value)?;
        assert_eq!(path_from_file_uri(&uri), None, "{value}");
        assert!(!file_uris_match(&uri, &uri), "{value}");
        assert!(!file_uri_is_within_root(&root, &uri), "{value}");
    }
    // Two dots inside a filename, a dotfile, and a `.` segment are not
    // parent-directory traversal. Removing the exact-segment check and
    // rejecting every `..` substring would fail these.
    for (value, path) in [
        ("file:///workspace/foo..bar.rs", "/workspace/foo..bar.rs"),
        ("file:///workspace/..hidden.rs", "/workspace/..hidden.rs"),
        ("file:///workspace/./lib.rs", "/workspace/./lib.rs"),
        ("file:///workspace/.../lib.rs", "/workspace/.../lib.rs"),
    ] {
        let uri = parse_uri(value)?;
        assert_eq!(
            path_from_file_uri(&uri),
            Some(PathBuf::from(path)),
            "{value}"
        );
    }
    // Windows hosts also read `%5C` as a separator, so these are traversal
    // there; on Unix they are literal filenames (see the Unix test).
    if cfg!(windows) {
        for value in [
            "file:///C:/a/..%5c..%5cetc/passwd",
            "file:///a/..%5c..%5cetc/passwd",
        ] {
            assert_eq!(path_from_file_uri(&parse_uri(value)?), None, "{value}");
        }
    }
    let drive = ["C:", "Windows", "..", "system.ini"].join("/");
    // Built at runtime so the source does not contain a local absolute
    // Windows path token. The backslash spelling is normalized before
    // the parent segment is collapsed.
    let drive_backslash = ["C:", "Windows", "..", "system.ini"].join(r"\");
    let drive_collapsed = ["C:", "system.ini"].join("/");
    if cfg!(windows) {
        let uri = file_uri_for_path(Path::new(&drive_backslash))?;
        assert_eq!(
            path_from_file_uri(&uri),
            Some(PathBuf::from(&drive_collapsed))
        );
    } else if file_uri_for_path(Path::new(&drive_backslash)).is_ok() {
        return Err("drive-shaped backslash text must be refused on Unix".to_string());
    }
    for (path, decoded) in [
        ("/a/../../etc/passwd", "/etc/passwd"),
        ("foo/../bar", "/bar"),
        (
            "/work/repo/crates/ripr/../../fixtures/boundary_gap/input/src/lib.rs",
            "/work/repo/fixtures/boundary_gap/input/src/lib.rs",
        ),
        (drive.as_str(), drive_collapsed.as_str()),
    ] {
        let uri = file_uri_for_path(Path::new(path))
            .map_err(|err| format!("server-built parent segment must collapse: {path}: {err}"))?;
        assert_eq!(
            path_from_file_uri(&uri),
            Some(PathBuf::from(decoded)),
            "{path}"
        );
    }
    for path in ["../outside.rs", "foo/../../outside.rs"] {
        assert!(
            file_uri_for_path(Path::new(path)).is_err(),
            "a relative path that escapes its prefix must not be emitted: {path}"
        );
    }
    let lookalike = file_uri_for_path(Path::new("/workspace/foo..bar.rs"))
        .map_err(|err| format!("lookalike filename must still encode: {err}"))?;
    assert_eq!(
        path_from_file_uri(&lookalike),
        Some(PathBuf::from("/workspace/foo..bar.rs"))
    );
    Ok(())
}

#[test]
fn file_uri_for_path_round_trips_local_paths_and_refuses_network_shares() -> Result<(), String> {
    // The no-network-share policy is enforced at emission too: a doubled
    // leading separator has no admitted local `file:` form, so the encoder
    // must refuse it instead of emitting a URI the shared decoder rejects.
    for path in [
        r"\\remote.example\share\src\lib.rs",
        r"//remote.example/share/src/lib.rs",
        r"\\?\UNC\remote.example\share\src\lib.rs",
        r"\\.\UNC\remote.example\share\src\lib.rs",
    ] {
        assert!(
            file_uri_for_path(Path::new(path)).is_err(),
            "network-share path must be refused, not encoded: {path}"
        );
    }
    // Every local path the encoder accepts must still decode through the
    // shared authority, on drive-absolute, rooted, and relative spellings.
    let drive_absolute = ["C:", "workspace", "ripr", "src", "lib.rs"].join("/");
    let drive_absolute_lower = drive_absolute.to_ascii_lowercase();
    for path in [
        "/workspace/ripr/src/lib.rs",
        drive_absolute.as_str(),
        drive_absolute_lower.as_str(),
        "workspace/ripr/src/lib.rs",
        "/workspace/ripr fixtures/a#b?.rs",
    ] {
        let uri = file_uri_for_path(Path::new(path))
            .map_err(|err| format!("expected a local file URI for {path}: {err}"))?;
        assert!(
            path_from_file_uri(&uri).is_some(),
            "encoder emitted a URI the shared decoder rejects: {path} -> {}",
            uri.as_str()
        );
    }
    Ok(())
}

#[test]
fn path_is_within_root_refuses_relative_uri_text_fallbacks() {
    let root = Path::new("/workspace/ripr");
    for fallback in [
        "file://remote.example/workspace/ripr/src/lib.rs",
        "FILE://LOCALHOST/workspace/ripr/src/lib.rs?revision=1",
        "file:/workspace/ripr/src/lib.rs#symbol",
        "file:////remote.example/share/lib.rs",
    ] {
        let path = Path::new(fallback);
        assert!(
            path.is_relative(),
            "expected a relative fallback: {fallback}"
        );
        assert!(
            !path_is_within_root(root, path),
            "rejected-URI fallback must not read as contained: {fallback}"
        );
    }
    // A genuine workspace-relative source path still resolves under the root.
    assert!(path_is_within_root(root, Path::new("src/lib.rs")));
}

#[test]
fn file_uri_rejects_missing_and_drive_relative_paths() -> Result<(), String> {
    for value in [
        "file:",
        "file://",
        "file://localhost",
        "file:src/lib.rs",
        "file:///C:",
        "file:///C:src/lib.rs",
        "file:/C:src/lib.rs",
    ] {
        let uri = parse_uri(value)?;
        assert_eq!(path_from_file_uri(&uri), None, "{value}");
        assert!(!file_uris_match(&uri, &uri), "{value}");
    }
    assert_eq!(
        path_from_file_uri(&parse_uri("file://localhost/")?),
        Some(PathBuf::from("/"))
    );
    assert_eq!(
        path_from_file_uri(&parse_uri("file://localhost/C:/")?),
        Some(PathBuf::from(["C:", ""].join("/")))
    );
    Ok(())
}

#[test]
fn file_uri_rejects_query_fragment_and_nul_paths() -> Result<(), String> {
    for value in [
        "file:///workspace/lib.rs?revision=1",
        "file:///workspace/lib.rs#symbol",
        "file:///workspace/lib.rs?",
        "file:///workspace/lib.rs#",
        "file:///workspace/lib%00.rs",
        "file://localhost/workspace/lib.rs?revision=1",
    ] {
        let uri = parse_uri(value)?;
        assert_eq!(path_from_file_uri(&uri), None, "{value}");
        assert!(!file_uris_match(&uri, &uri), "{value}");
    }
    Ok(())
}

#[test]
fn local_file_uri_preserves_encoded_filename_delimiters() -> Result<(), String> {
    let uri = parse_uri("file://localhost/workspace/a%23b%3F%252F%20caf%C3%A9.rs")?;
    let path = PathBuf::from("/workspace/a#b?%2F café.rs");
    assert_eq!(path_from_file_uri(&uri), Some(path.clone()));
    assert!(file_uris_match(&uri, &file_uri_for_path(&path)?));
    Ok(())
}

#[test]
fn local_authority_containment_uses_the_absolute_path() -> Result<(), String> {
    let root = std::env::temp_dir().join("ripr-uri-local-root");
    let inside = file_uri_for_path(&root.join("src/lib.rs"))?;
    let outside = file_uri_for_path(&root.with_file_name("ripr-uri-other").join("lib.rs"))?;
    let local_inside = parse_uri(&inside.as_str().replacen("file://", "file://localhost", 1))?;
    let local_outside = parse_uri(&outside.as_str().replacen("file://", "file://localhost", 1))?;

    assert!(file_uri_is_within_root(&root, &inside));
    assert!(file_uri_is_within_root(&root, &local_inside));
    assert!(!file_uri_is_within_root(&root, &outside));
    assert!(!file_uri_is_within_root(&root, &local_outside));
    Ok(())
}

#[test]
fn workspace_root_selection_uses_local_uri_authority() -> Result<(), String> {
    use crate::lsp::capabilities::{WorkspaceRootResolution, root_from_initialize_params};
    use tower_lsp_server::ls_types::{InitializeParams, WorkspaceFolder};

    let root = std::env::temp_dir().join("ripr-uri-initialize-root");
    let canonical = file_uri_for_path(&root)?;
    for authority in ["", "localhost", "LOCALHOST"] {
        let uri = parse_uri(&canonical.as_str().replacen(
            "file://",
            &format!("file://{authority}"),
            1,
        ))?;
        let params = InitializeParams {
            workspace_folders: Some(vec![WorkspaceFolder {
                uri,
                name: "workspace".to_string(),
            }]),
            ..InitializeParams::default()
        };
        assert_eq!(
            root_from_initialize_params(&params),
            WorkspaceRootResolution::Selected(root.clone()),
            "{authority}"
        );
    }
    let params = InitializeParams {
        workspace_folders: Some(vec![WorkspaceFolder {
            uri: parse_uri("file://remote.example/workspace/ripr")?,
            name: "workspace".to_string(),
        }]),
        ..InitializeParams::default()
    };
    assert!(matches!(
        root_from_initialize_params(&params),
        WorkspaceRootResolution::Unavailable(_)
    ));
    Ok(())
}

/// `normalize_path` keeps a relative leading `..` chain and never climbs past
/// a root (#19173).
#[test]
fn normalize_path_keeps_a_leading_parent_chain() {
    assert_eq!(normalize_path(Path::new("../..")), Path::new("../.."));
    assert_eq!(normalize_path(Path::new("../../x")), Path::new("../../x"));
    assert_eq!(normalize_path(Path::new("a/../..")), Path::new(".."));
    assert_eq!(normalize_path(Path::new("a/b/..")), Path::new("a"));
    assert_eq!(normalize_path(Path::new("/..")), Path::new("/"));
}
