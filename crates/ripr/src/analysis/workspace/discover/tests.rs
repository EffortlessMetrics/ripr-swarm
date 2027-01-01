#![cfg(not(ripr_lib_test_skip = "analysis::workspace"))]
use super::*;
use std::fs;

#[test]
fn inspectable_source_walk_admits_regular_files_in_any_read_language_only() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-inspectable-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let io = |error: std::io::Error| error.to_string();
    for (dir, file, expected) in [
        ("readme", "README.md", false),
        ("rust", "src/lib.rs", true),
        ("python", "app.py", true),
        ("go", "main.go", true),
        ("ignored", "node_modules/pkg/index.js", false),
        // #15283: an unanalyzed-language file inside a virtualenv is not
        // repository source, by name or by `pyvenv.cfg` marker; a Python
        // file there still routes, matching routed discovery.
        ("venv-script", ".venv/bin/activate.ps1", false),
        ("marked-venv", "env/pyvenv.cfg", false),
        ("venv-python", ".venv/lib/site.py", true),
    ] {
        let case = root.join(dir);
        let path = case.join(file);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(io)?;
        }
        fs::write(&path, "x\n").map_err(io)?;
        if dir == "marked-venv" {
            fs::write(case.join("env/run.sh"), "x\n").map_err(io)?;
        }
        assert_eq!(has_inspectable_source_file(&case), expected, "{dir}");
    }
    #[cfg(unix)]
    {
        let dangling = root.join("dangling");
        fs::create_dir_all(&dangling).map_err(io)?;
        std::os::unix::fs::symlink("missing-target", dangling.join("app.py")).map_err(io)?;
        std::os::unix::fs::symlink("missing-target", dangling.join("main.go")).map_err(io)?;
        assert!(
            !has_inspectable_source_file(&dangling),
            "a dangling link named like a source file is not a source"
        );
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn unread_side_prefix_echoes_only_a_short_plain_first_component() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-side-prefix-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let io = |error: std::io::Error| error.to_string();
    fs::create_dir_all(root.join("src")).map_err(io)?;
    fs::write(root.join("src/lib.rs"), "fn a() {}\n").map_err(io)?;
    let long = "p".repeat(33);
    for (path, expected) in [
        ("new/src/lib.rs".to_string(), Some(" (`new/`)".to_string())),
        (
            format!("{}/src/lib.rs", "q".repeat(32)),
            Some(format!(" (`{}/`)", "q".repeat(32))),
        ),
        (format!("{long}/src/lib.rs"), Some(String::new())),
        ("n`w/src/lib.rs".to_string(), Some(String::new())),
        ("new/src/missing.rs".to_string(), None),
        ("new/src".to_string(), None),
        ("lib.rs".to_string(), None),
        ("../src/lib.rs".to_string(), None),
    ] {
        assert_eq!(
            unread_side_prefix(&root, Path::new(&path)),
            expected,
            "{path}"
        );
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn split_unreadable_unchanged_files_separates_unopenable_and_keeps_changed() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-split-unread-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    fs::write(root.join("ok.rs"), "fn a() {}\n").map_err(|e| e.to_string())?;
    // A directory named like a source file opens on Unix but fails to
    // read; use a missing path as the root-independent unopenable file.
    let files = vec![
        PathBuf::from("ok.rs"),
        PathBuf::from("gone.rs"),
        PathBuf::from("changed_gone.rs"),
    ];
    let keep = std::collections::BTreeSet::from([PathBuf::from("changed_gone.rs")]);
    let (readable, unreadable) = split_unreadable_unchanged_files(&root, files, &keep);
    let _ = fs::remove_dir_all(&root);
    assert_eq!(
        readable,
        vec![PathBuf::from("ok.rs"), PathBuf::from("changed_gone.rs")]
    );
    assert_eq!(unreadable, vec![PathBuf::from("gone.rs")]);
    Ok(())
}

#[test]
fn unreadable_unchanged_path_limitations_name_each_path() -> Result<(), String> {
    let limitations = limitations_for_unreadable_unchanged_paths(&[
        PathBuf::from("src/locked"),
        PathBuf::from("src/locked.rs"),
    ])?;
    assert_eq!(limitations.len(), 2);
    assert_eq!(limitations[0].path.as_deref(), Some("src/locked"));
    assert_eq!(limitations[1].path.as_deref(), Some("src/locked.rs"));
    for limitation in &limitations {
        assert_eq!(
            limitation.kind,
            AnalysisLimitationKind::LanguageScopeUnsupported
        );
        assert_eq!(limitation.affected_items, Some(1));
    }
    assert!(limitations_for_unreadable_unchanged_paths(&[])?.is_empty());
    Ok(())
}

/// #14078: the human headline for an unchanged path the walk could not
/// read must not call it a changed file. The detail says "unchanged", so
/// a headline saying "changed" contradicts its own line.
#[test]
fn unreadable_unchanged_path_limitation_headline_does_not_call_it_changed() -> Result<(), String> {
    let limitations =
        limitations_for_unreadable_unchanged_paths(&[PathBuf::from("src/locked.rs")])?;
    let [limitation] = limitations.as_slice() else {
        return Err(format!("expected one limitation, got {limitations:?}"));
    };
    let headline = limitation.kind.plain_label();
    assert_eq!(headline, "some files were not fully analyzed");
    assert!(!headline.contains("changed"), "{headline}");
    assert!(
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("unchanged")),
        "{limitation:?}"
    );
    Ok(())
}

#[test]
fn unreadable_unchanged_path_limitation_survives_a_refused_name() -> Result<(), String> {
    let limitations = limitations_for_unreadable_unchanged_paths(&[PathBuf::from("C:locked.rs")])?;
    assert_eq!(limitations.len(), 1);
    assert_eq!(limitations[0].path, None);
    assert_eq!(
        limitations[0].kind,
        AnalysisLimitationKind::LanguageScopeUnsupported
    );
    Ok(())
}

#[test]
fn unreadable_paths_partial_reason_names_and_bounds_the_paths() {
    assert_eq!(unreadable_paths_partial_reason(&[]), None);
    let one = unreadable_paths_partial_reason(&[PathBuf::from("src/locked")]).unwrap_or_default();
    assert!(one.starts_with("1 Rust path(s) could not be read"), "{one}");
    assert!(one.contains("src/locked"), "{one}");
    let many = (0..5)
        .map(|i| PathBuf::from(format!("d{i}")))
        .collect::<Vec<_>>();
    let many = unreadable_paths_partial_reason(&many).unwrap_or_default();
    assert!(many.contains("d0, d1, d2 and 2 more"), "{many}");
    assert!(!many.contains("d3"), "{many}");
    // The listing is bounded to 200 characters with an ellipsis.
    let long = (0..3)
        .map(|i| PathBuf::from(format!("{i}{}", "x".repeat(100))))
        .collect::<Vec<_>>();
    let truncated = unreadable_paths_partial_reason(&long).unwrap_or_default();
    assert!(truncated.contains("…; restore read access"), "{truncated}");
    assert!(
        !truncated.contains(&"x".repeat(100)[..99].repeat(2)),
        "{truncated}"
    );
}

#[test]
fn merge_unreadable_paths_sorts_and_dedups_dirs_and_files() {
    let merged = merge_unreadable_paths(
        vec![
            (PathBuf::from("b"), "x".to_string()),
            (PathBuf::from("a"), "x".to_string()),
        ],
        vec![PathBuf::from("b"), PathBuf::from("c.rs")],
    );
    assert_eq!(
        merged,
        vec![
            PathBuf::from("a"),
            PathBuf::from("b"),
            PathBuf::from("c.rs")
        ]
    );
}

#[test]
fn discover_readable_rust_files_keeps_an_unreadable_root_an_error() {
    let root = std::env::temp_dir().join(format!("ripr-readable-noroot-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let refused = discover_readable_rust_files(&root, &Default::default()).err();
    assert!(refused.is_some(), "an absent root must stay an error");
}

/// A mode-000 directory is still readable by root, so the case is skipped
/// there (the pattern of the black-box `unreadable_unchanged_rust_*` tests).
#[cfg(unix)]
#[test]
fn discover_readable_rust_files_skips_a_locked_directory_and_discloses_it() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("ripr-readable-locked-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let io = |error: std::io::Error| error.to_string();
    fs::create_dir_all(root.join("src/locked")).map_err(io)?;
    fs::write(root.join("src/lib.rs"), "pub fn a() {}\n").map_err(io)?;
    fs::write(root.join("src/locked/inner.rs"), "pub fn b() {}\n").map_err(io)?;
    let locked = root.join("src/locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).map_err(io)?;
    let result = if fs::read_dir(&locked).is_ok() {
        eprintln!("permission control unavailable: this user can read a mode-000 path");
        Ok(())
    } else {
        discover_readable_rust_files(&root, &Default::default()).and_then(|(files, skipped)| {
            if files != vec![PathBuf::from("src/lib.rs")]
                || skipped != vec![PathBuf::from("src/locked")]
            {
                return Err(format!("files {files:?} skipped {skipped:?}"));
            }
            // The strict walk still refuses, and the verdict helper
            // does not read an unreadable-only tree as "no Rust".
            if discover_rust_files(&root).is_ok() {
                return Err("strict walk must still refuse".to_string());
            }
            Ok(())
        })
    };
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).map_err(io)?;
    let _ = fs::remove_dir_all(&root);
    result
}

/// A changed file under an unreadable directory is hidden evidence, so
/// the strict error stands (root can read mode-000, so it skips there).
#[cfg(unix)]
#[test]
fn discover_readable_rust_files_refuses_a_changed_file_under_a_locked_directory()
-> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("ripr-readable-changed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let io = |error: std::io::Error| error.to_string();
    fs::create_dir_all(root.join("src/locked")).map_err(io)?;
    fs::write(root.join("src/lib.rs"), "pub fn a() {}\n").map_err(io)?;
    fs::write(root.join("src/locked/inner.rs"), "pub fn b() {}\n").map_err(io)?;
    let locked = root.join("src/locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).map_err(io)?;
    let result = if fs::read_dir(&locked).is_ok() {
        eprintln!("permission control unavailable: this user can read a mode-000 path");
        Ok(())
    } else {
        let keep = std::collections::BTreeSet::from([PathBuf::from("src/locked/inner.rs")]);
        match discover_readable_rust_files(&root, &keep) {
            Err(message) if message.contains("failed to read") => {
                // Unchanged stays tolerant.
                discover_readable_rust_files(&root, &Default::default()).map(|_| ())
            }
            other => Err(format!("expected strict error, got {other:?}")),
        }
    };
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).map_err(io)?;
    let _ = fs::remove_dir_all(&root);
    result
}

#[test]
fn supplement_absent_file_limitations_keeps_canonical_per_file_disclosure() -> Result<(), String> {
    let limitations = supplement_absent_file_limitations(
        Path::new("/nonexistent-ripr-root"),
        &[PathBuf::from("src/z_hidden.rs")],
    )?;
    assert_eq!(limitations.len(), 1);
    assert_eq!(limitations[0].path.as_deref(), Some("src/z_hidden.rs"));
    assert_eq!(
        limitations[0].kind,
        AnalysisLimitationKind::ChangedFileAbsentFromWorktree
    );
    assert_eq!(limitations[0].affected_items, Some(1));
    Ok(())
}

#[test]
fn supplement_absent_file_limitations_degrades_refused_name_to_bounded_disclosure()
-> Result<(), String> {
    // A drive-like name is a legal repository-relative Unix filename, but
    // the portable limitation path refuses it; the supplement must keep
    // running instead of failing, so the refused disclosure degrades to
    // one bounded, path-less stand-in naming the refusal (#6976).
    let absent = [PathBuf::from("src/kept.rs"), PathBuf::from("C:missing.rs")];
    let limitations =
        supplement_absent_file_limitations(Path::new("/nonexistent-ripr-root"), &absent)?;
    assert_eq!(limitations.len(), 1, "one bounded stand-in, not an error");
    let fallback = &limitations[0];
    assert_eq!(fallback.path, None, "the refused name cannot be a path");
    assert_eq!(fallback.affected_items, Some(2));
    let detail = fallback
        .bounded_detail
        .as_deref()
        .ok_or("the stand-in must carry detail")?;
    assert!(detail.contains("withheld"), "{detail}");
    assert!(detail.contains("C:missing.rs"), "{detail}");
    Ok(())
}

#[test]
fn supplement_absent_file_limitations_names_nothing_when_no_file_is_absent() -> Result<(), String> {
    let limitations = supplement_absent_file_limitations(Path::new("/nonexistent-ripr-root"), &[])?;
    assert!(limitations.is_empty());
    Ok(())
}

#[test]
fn python_test_path_predicate_is_discriminating() {
    for yes in [
        "tests/test_x.py",
        "pkg/test_y.py",
        "pkg/y_test.py",
        "tests/helpers/conftest.py",
        "test/util.py",
        "tests.py",
        "blog/tests.py",
        "test.py",
    ] {
        assert!(is_python_test_path(Path::new(yes)), "{yes}");
    }
    for no in [
        "src/lib.rs",
        "python/pkg/mod.py",
        "tests/test_x.rs",
        "contest/mod.py",
        "pkg/latest.py",
    ] {
        assert!(!is_python_test_path(Path::new(no)), "{no}");
    }
}

#[test]
fn discover_python_test_files_reports_cancellation_instead_of_a_partial_count()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-pytest-cancel-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("tests"))?;
    fs::write(dir.join("tests/test_a.py"), "")?;
    let token = cancellation::AnalysisCancellationToken::new();
    assert!(token.cancel(cancellation::AnalysisAbortKind::Superseded));
    let result = cancellation::with_token(&token, || discover_python_test_files(&dir));
    let _ = fs::remove_dir_all(&dir);
    let error = result.err().ok_or("a cancelled walk must be an error")?;
    assert!(cancellation::is_cancellation_error(&error), "{error}");
    Ok(())
}

#[test]
fn discover_python_test_files_counts_and_skips_ignored_dirs()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-pytest-discover-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("tests"))?;
    fs::create_dir_all(dir.join("src"))?;
    fs::create_dir_all(dir.join("target"))?;
    fs::create_dir_all(dir.join(".venv/lib/site-packages/pkg/tests"))?;
    fs::write(
        dir.join(".venv/lib/site-packages/pkg/tests/test_vendor.py"),
        "",
    )?;
    fs::write(dir.join("src/lib.rs"), "")?;
    fs::write(dir.join("tests/test_b.py"), "")?;
    fs::write(dir.join("tests/test_a.py"), "")?;
    fs::write(dir.join("tests/__init__.py"), "")?;
    fs::write(dir.join("target/test_ignored.py"), "")?;
    let found = discover_python_test_files(&dir)?;
    assert_eq!(
        found,
        Some(UnlinkedPythonTests {
            // `tests/__init__.py` is not a test file.
            count: 2,
            example: PathBuf::from("tests/test_a.py"),
            at_least: false,
        })
    );
    fs::remove_file(dir.join("tests/test_a.py"))?;
    fs::remove_file(dir.join("tests/test_b.py"))?;
    // With no file named as a test, every `.py` below `tests/` still counts.
    assert_eq!(
        discover_python_test_files(&dir)?,
        Some(UnlinkedPythonTests {
            count: 1,
            example: PathBuf::from("tests/__init__.py"),
            at_least: false,
        })
    );
    fs::remove_file(dir.join("tests/__init__.py"))?;
    assert_eq!(discover_python_test_files(&dir)?, None);
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

/// #22546: a corpus of `.py` data files below `tests/` is not a set of tests, and
/// a Django `tests.py` module is one.
#[test]
fn discover_python_test_files_does_not_count_a_corpus_below_tests()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-pytest-corpus-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("tests/benchmarks/corpus"))?;
    fs::create_dir_all(dir.join("blog"))?;
    for index in 0..5 {
        fs::write(
            dir.join(format!("tests/benchmarks/corpus/model_{index}.py")),
            "",
        )?;
    }
    fs::write(dir.join("tests/conftest.py"), "")?;
    fs::write(dir.join("tests/test_fields.py"), "")?;
    fs::write(dir.join("blog/tests.py"), "")?;
    let found = discover_python_test_files(&dir);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        found?,
        Some(UnlinkedPythonTests {
            count: 2,
            example: PathBuf::from("blog/tests.py"),
            at_least: false,
        })
    );
    Ok(())
}

/// A source declaration admits just the module and its own children, never a
/// dependency, fixture copy, unreferenced test, or Cargo output beside them.
#[test]
fn discovery_reads_only_declared_modules_in_skipped_directories()
-> Result<(), Box<dyn std::error::Error>> {
    for name in ["fixtures", "node_modules", "target"] {
        let root = tempfile::tempdir()?;
        let root = root.path();
        let dir = root.join("src").join(name);
        fs::create_dir_all(dir.join("package/copy/src"))?;
        fs::create_dir_all(dir.join("debug/build/demo/out"))?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        fs::write(dir.join("mod.rs"), "mod item;\n")?;
        fs::write(dir.join("item.rs"), "pub fn value() -> u8 { 1 }\n")?;
        fs::write(dir.join("package/copy/src/lib.rs"), "mod item;")?;
        fs::write(dir.join("debug/build/demo/out/generated.rs"), "")?;
        fs::write(dir.join("unrelated.rs"), "#[test] fn extra() {}")?;
        if name == "target" {
            fs::write(dir.join("CACHEDIR.TAG"), "")?;
        }
        let library = root.join("src/lib.rs");
        for gate in ["", "#[cfg(test)]\n", "#[cfg(any())]\n"] {
            fs::write(&library, format!("{gate}mod {name};\n"))?;
            let mut expected = vec![PathBuf::from("src/lib.rs")];
            if gate != "#[cfg(any())]\n" {
                expected.push(PathBuf::from(format!("src/{name}/mod.rs")));
                expected.push(PathBuf::from(format!("src/{name}/item.rs")));
            }
            expected.sort();
            assert_eq!(discover_rust_files(root)?, expected, "{gate}mod {name}");
        }
        fs::write(&library, format!("// mod {name};\n"))?;
        assert_eq!(discover_rust_files(root)?, [PathBuf::from("src/lib.rs")]);
    }
    Ok(())
}

#[test]
fn a_local_file_replacing_a_directory_does_not_hide_committed_modules()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    let scratch = tempfile::tempdir()?;
    let root = scratch.path();
    fs::create_dir_all(root.join("src/a"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname=\"demo\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
    )?;
    fs::write(root.join("src/lib.rs"), "pub mod a;")?;
    fs::write(root.join("src/a/mod.rs"), "pub mod fixtures;")?;
    fs::write(root.join("src/a/fixtures"), "not a directory")?;
    let relative = Path::new("src/a/fixtures/x.rs");
    assert!(!walk_enters(root, relative));
    let overlay = CommittedSourceOverlay::from_entries(
        root,
        [
            ("src/a/fixtures/mod.rs", Some(b"pub mod x;".as_slice())),
            ("src/a/fixtures/x.rs", Some(b"pub fn x() {}".as_slice())),
        ],
    );
    with_overlay(Some(std::sync::Arc::new(overlay)), || {
        assert!(walk_enters(root, relative));
    });
    assert!(!walk_enters(root, relative));
    Ok(())
}

#[test]
fn legacy_binary_presence_uses_the_default_roots_committed_view() {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    let root = Path::new(".");
    for alternate in [false, true] {
        let overlay = CommittedSourceOverlay::from_entries(root, [
            ("Cargo.toml", Some(b"[package]\nname='demo'\nversion='0.1.0'\nautobins=false\n[[bin]]\nname='extra'\n".as_slice())),
            ("src/Cargo.toml", None),
            ("src/lib.rs", None),
            ("src/main.rs", Some(b"pub mod fixtures; fn main() {}".as_slice())),
            ("src/bin/extra.rs", alternate.then_some(b"fn main() {}".as_slice())),
            ("src/bin/extra/main.rs", None),
            ("src/extra.rs", None),
            ("src/fixtures.rs", None),
            ("src/fixtures/mod.rs", Some(b"pub fn rate() {}".as_slice())),
        ]);
        with_overlay(Some(std::sync::Arc::new(overlay)), || {
            assert_eq!(
                walk_enters(root, Path::new("src/fixtures/mod.rs")),
                !alternate
            );
        });
    }
}

#[test]
fn discover_rust_files_is_callable() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-discover-test-{:?}",
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    fs::create_dir(dir.join("src"))?;
    fs::write(dir.join("src/lib.rs"), "")?;

    let result = discover_rust_files(&dir)?;
    assert!(result.iter().any(|p| p.ends_with("src/lib.rs")));

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

/// A cloned repository can commit `src/zero.rs -> /dev/zero`; reading it
/// as source exhausted memory. Symlinked `.rs` entries are not sources.
#[cfg(unix)]
#[test]
fn discover_rust_files_skips_symlinked_sources() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-discover-symlink-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src"))?;
    fs::write(dir.join("src/lib.rs"), "pub fn one() -> i32 { 1 }")?;
    std::os::unix::fs::symlink("/dev/zero", dir.join("src/zero.rs"))?;
    std::os::unix::fs::symlink(dir.join("src/lib.rs"), dir.join("src/alias.rs"))?;
    let result = discover_rust_files(&dir);
    let _ = fs::remove_dir_all(&dir);
    let result = result?;
    assert!(result.iter().any(|p| p.ends_with("src/lib.rs")));
    assert!(
        !result
            .iter()
            .any(|p| p.ends_with("src/zero.rs") || p.ends_with("src/alias.rs")),
        "symlinked sources must not be discovered: {result:?}"
    );
    Ok(())
}

/// #3235: the related-test package guard depends on file identities
/// staying repo-relative from discovery through classification. Discovery
/// is the authority that strips the workspace root (the RustAdapter
/// selects from these paths and passes them into the index unchanged), so
/// pin it here: every discovered identity is relative on every host.
#[test]
fn discover_rust_files_returns_repo_relative_identities() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = std::env::temp_dir().join(format!(
        "ripr-discover-relative-{:?}",
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src"))?;
    fs::write(dir.join("src/lib.rs"), "pub fn one() -> i32 { 1 }")?;
    fs::create_dir_all(dir.join("tests"))?;
    fs::write(
        dir.join("tests/it.rs"),
        "#[test] fn t() { assert_eq!(1, 1); }",
    )?;

    let result = discover_rust_files(&dir)?;
    assert!(
        result.iter().any(|p| p.ends_with("src/lib.rs")),
        "fixture must be discovered"
    );
    for path in &result {
        let text = path.to_string_lossy();
        assert!(
            !path.is_absolute(),
            "discovered identity must stay repo-relative: {text}"
        );
        assert!(
            !text.starts_with('/'),
            "discovered identity leaked a Unix root: {text}"
        );
        assert!(
            text.as_bytes().get(1) != Some(&b':'),
            "discovered identity leaked a drive prefix: {text}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn discover_skips_default_excluded_directories() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-discover-default-exclusions-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src"))?;
    fs::write(dir.join("src/lib.rs"), "")?;

    for ignored in DEFAULT_IGNORED_DIRS {
        let ignored_src = dir.join(ignored).join("src");
        fs::create_dir_all(&ignored_src)?;
        fs::write(ignored_src.join("lib.rs"), "")?;
    }

    let result = discover_rust_files(&dir)?;
    assert_eq!(result, vec![PathBuf::from("src/lib.rs")]);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn discover_preview_language_files_includes_perl_without_adapter()
-> Result<(), Box<dyn std::error::Error>> {
    let dir =
        std::env::temp_dir().join(format!("ripr-discover-perl-preview-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("lib/My"))?;
    fs::write(dir.join("lib/My/App.pm"), "sub value { return 1 }\n")?;

    let result = discover_preview_language_files(&dir);

    assert_eq!(
        result,
        vec![(LanguageId::Perl, PathBuf::from("lib/My/App.pm"))]
    );
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

/// #4586: a changed source path that is not a regular file on disk
/// is named; docs and a present sibling stay out of the list.
#[test]
fn absent_worktree_source_is_named_and_present_or_nonsource_paths_are_not()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("ripr-absent-worktree-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src"))?;
    fs::write(dir.join("src/lib.rs"), "pub fn one() -> i32 { 1 }\n")?;
    fs::write(dir.join("README.md"), "docs\n")?;

    let absent = changed_source_files_absent_from_worktree(
        &dir,
        [
            Path::new("src/lib.rs"),
            Path::new("src/missing.rs"),
            Path::new("README.md"),
        ],
    );
    assert_eq!(absent, vec![PathBuf::from("src/missing.rs")]);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

/// #4586: a repo-relative diff path against a crate subdirectory
/// root is the same on-disk file, not an absent worktree file.
/// A sibling crate prefix must not borrow this crate's `src/lib.rs`.
#[test]
fn repo_relative_diff_path_under_crate_root_is_present() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-absent-worktree-prefix-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let crate_root = dir.join("crates/ripr/examples/sample");
    fs::create_dir_all(crate_root.join("src"))?;
    fs::write(crate_root.join("src/lib.rs"), "pub fn one() -> i32 { 1 }\n")?;

    let absent = changed_source_files_absent_from_worktree(
        &crate_root,
        [
            Path::new("crates/ripr/examples/sample/src/lib.rs"),
            Path::new("crates/other/src/lib.rs"),
            Path::new("crates/ripr/examples/sample/src/missing.rs"),
        ],
    );
    assert_eq!(
        absent,
        vec![
            PathBuf::from("crates/other/src/lib.rs"),
            PathBuf::from("crates/ripr/examples/sample/src/missing.rs"),
        ]
    );

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

/// Both direct and validated repository-prefix paths use discovery's
/// no-follow boundary, while the selected root itself may be an alias.
#[cfg(unix)]
#[test]
fn source_admission_refuses_links_below_root_and_preserves_root_alias()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-source-admission-links-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let root = dir.join("crates/ripr/examples/sample");
    fs::create_dir_all(root.join("src"))?;
    let source = root.join("src/lib.rs");
    fs::write(&source, "pub fn one() -> i32 { 1 }\n")?;
    let alias = dir.join("alias/crates/ripr/examples/sample");
    fs::create_dir_all(alias.parent().ok_or("alias parent missing")?)?;
    std::os::unix::fs::symlink(&root, &alias)?;
    let paths = [
        Path::new("src/lib.rs"),
        Path::new("crates/ripr/examples/sample/src/lib.rs"),
    ];
    for selected in [&root, &alias] {
        assert!(changed_source_files_absent_from_worktree(selected, paths).is_empty());
    }

    let held_file = root.join("held-source.txt");
    fs::rename(&source, &held_file)?;
    std::os::unix::fs::symlink(&held_file, &source)?;
    for selected in [&root, &alias] {
        assert_eq!(
            changed_source_files_absent_from_worktree(selected, paths).len(),
            2
        );
    }
    fs::remove_file(&source)?;
    fs::rename(&held_file, &source)?;

    let held_dir = root.join("target/held-src");
    fs::create_dir_all(root.join("target"))?;
    fs::rename(root.join("src"), &held_dir)?;
    std::os::unix::fs::symlink(&held_dir, root.join("src"))?;
    for selected in [&root, &alias] {
        assert_eq!(
            changed_source_files_absent_from_worktree(selected, paths).len(),
            2
        );
    }
    fs::remove_file(root.join("src"))?;
    fs::rename(&held_dir, root.join("src"))?;
    for selected in [&root, &alias] {
        assert!(changed_source_files_absent_from_worktree(selected, paths).is_empty());
    }
    fs::remove_file(&alias)?;
    fs::remove_dir_all(&dir)?;
    Ok(())
}

/// #4586: a `--root` whose last component is `src` must not treat a
/// root-level `lib.rs` as the missing nested `src/lib.rs`.
#[test]
fn single_component_root_basename_does_not_mask_nested_absent_file()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-absent-worktree-src-root-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let crate_root = dir.join("src");
    fs::create_dir_all(&crate_root)?;
    fs::write(crate_root.join("lib.rs"), "pub fn one() -> i32 { 1 }\n")?;

    let absent = changed_source_files_absent_from_worktree(&crate_root, [Path::new("src/lib.rs")]);
    assert_eq!(absent, vec![PathBuf::from("src/lib.rs")]);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}
