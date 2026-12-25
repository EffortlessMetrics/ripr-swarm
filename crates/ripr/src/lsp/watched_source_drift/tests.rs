#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::lsp::uri::{file_uri_for_path, file_uris_match};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _removed = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_root(name: &str) -> Result<TempRoot, String> {
    let path = std::env::temp_dir().join(format!(
        "ripr-watched-drift-{name}-{}-{}",
        std::process::id(),
        NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(path.join("src")).map_err(|err| format!("create root: {err}"))?;
    // Resolve the temp alias once so root-relative keys are stable.
    let path = std::fs::canonicalize(&path).map_err(|err| format!("canonicalize: {err}"))?;
    // Windows canonicalize returns a verbatim `\\?\` spelling, which the
    // URI encoder refuses; keep the resolved path in its plain spelling.
    let path = match path.to_string_lossy().strip_prefix(r"\\?\") {
        Some(plain) => PathBuf::from(plain),
        None => path,
    };
    Ok(TempRoot(path))
}

fn write(root: &Path, relative: &str, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(root.join(relative), bytes).map_err(|err| format!("write {relative}: {err}"))
}

fn event(root: &Path, relative: &str, typ: FileChangeType) -> Result<FileEvent, String> {
    Ok(FileEvent {
        uri: file_uri_for_path(&root.join(relative))?,
        typ,
    })
}

fn consumed(entries: &[(&str, &[u8])]) -> ConsumedRustSources {
    let mut sources = ConsumedRustSources::default();
    for (relative, bytes) in entries {
        sources.record(Path::new(relative), Some(bytes));
    }
    sources
}

fn drifts(
    root: &Path,
    consumed: &ConsumedRustSources,
    diagnostic_uris: &[Uri],
    changes: &[FileEvent],
    open: &[Uri],
) -> bool {
    drifts_with_tests(root, consumed, diagnostic_uris, &[], changes, open)
}

fn drifts_with_tests(
    root: &Path,
    consumed: &ConsumedRustSources,
    diagnostic_uris: &[Uri],
    related_tests: &[&str],
    changes: &[FileEvent],
    open: &[Uri],
) -> bool {
    let committed = CommittedSources {
        root,
        consumed,
        diagnostic_uris: diagnostic_uris.iter().collect(),
        related_test_files: related_tests.iter().map(PathBuf::from).collect(),
        languages: &crate::config::LanguagesConfig::default(),
    };
    events_drift_committed_sources(&committed, changes, &|uri| {
        open.iter().any(|open| file_uris_match(open, uri))
    })
}

fn drifts_with_languages(
    root: &Path,
    consumed: &ConsumedRustSources,
    languages: &crate::config::LanguagesConfig,
    changes: &[FileEvent],
    open: &[Uri],
) -> bool {
    let committed = CommittedSources {
        root,
        consumed,
        diagnostic_uris: Vec::new(),
        related_test_files: BTreeSet::new(),
        languages,
    };
    events_drift_committed_sources(&committed, changes, &|uri| {
        open.iter().any(|open| file_uris_match(open, uri))
    })
}

fn python_enabled_languages() -> crate::config::LanguagesConfig {
    let mut languages = crate::config::LanguagesConfig::default();
    languages.enabled.push(crate::domain::LanguageId::Python);
    languages
}

fn drifts_with_tests_on(
    root: &Path,
    consumed: &ConsumedRustSources,
    related_test_files: BTreeSet<PathBuf>,
    changes: &[FileEvent],
    case_insensitive: bool,
) -> bool {
    let committed = CommittedSources {
        root,
        consumed,
        diagnostic_uris: Vec::new(),
        related_test_files,
        languages: &crate::config::LanguagesConfig::default(),
    };
    events_drift_committed_sources_on(&committed, changes, &|_| false, case_insensitive)
}

#[test]
fn rewritten_committed_source_drifts_and_an_unchanged_one_does_not() -> Result<(), String> {
    let root = temp_root("rewrite")?;
    let analyzed = b"pub fn f() -> bool { true }\n";
    write(&root.0, "src/lib.rs", analyzed)?;
    let sources = consumed(&[("src/lib.rs", analyzed)]);
    let changed = [event(&root.0, "src/lib.rs", FileChangeType::CHANGED)?];

    // A `touch` or a save echo: same bytes, nothing to refresh.
    assert!(!drifts(&root.0, &sources, &[], &changed, &[]));

    write(&root.0, "src/lib.rs", b"pub fn f() -> bool { false }\n")?;
    assert!(drifts(&root.0, &sources, &[], &changed, &[]));
    Ok(())
}

#[test]
fn deleted_committed_source_drifts() -> Result<(), String> {
    let root = temp_root("delete")?;
    let analyzed = b"pub fn f() {}\n";
    let sources = consumed(&[("src/lib.rs", analyzed)]);
    let deleted = [event(&root.0, "src/lib.rs", FileChangeType::DELETED)?];

    // The file was never written: the committed bytes are unreadable.
    assert!(drifts(&root.0, &sources, &[], &deleted, &[]));

    // A delete event for a file that is back with the analyzed bytes
    // (delete-and-recreate by an atomic save) is not drift.
    write(&root.0, "src/lib.rs", analyzed)?;
    assert!(!drifts(&root.0, &sources, &[], &deleted, &[]));
    Ok(())
}

#[test]
fn open_documents_are_left_to_sync_and_recreated_sources_compare_bytes() -> Result<(), String> {
    let root = temp_root("owners")?;
    write(&root.0, "src/lib.rs", b"rewritten\n")?;
    let sources = consumed(&[("src/lib.rs", b"analyzed\n")]);
    let changed = event(&root.0, "src/lib.rs", FileChangeType::CHANGED)?;

    // Control: the same event drifts while the document is closed.
    assert!(drifts(
        &root.0,
        &sources,
        &[],
        std::slice::from_ref(&changed),
        &[]
    ));
    // Open: document sync owns the buffer and its saves.
    assert!(!drifts(
        &root.0,
        &sources,
        &[],
        std::slice::from_ref(&changed),
        std::slice::from_ref(&changed.uri),
    ));
    // Created over a captured path: compared like a change, so a recreation
    // with other bytes drifts and an atomic save of the analyzed bytes does not.
    let created = [event(&root.0, "src/lib.rs", FileChangeType::CREATED)?];
    assert!(drifts(&root.0, &sources, &[], &created, &[]));
    assert!(!drifts(
        &root.0,
        &sources,
        &[],
        &created,
        std::slice::from_ref(&created[0].uri),
    ));
    write(&root.0, "src/lib.rs", b"analyzed\n")?;
    assert!(!drifts(&root.0, &sources, &[], &created, &[]));
    Ok(())
}

/// #20452: a client sends no `didClose` for an open file deleted outside the
/// editor, so a deletion that left no file drifts although the file is open.
#[test]
fn a_confirmed_deletion_of_an_open_document_drifts() -> Result<(), String> {
    let root = temp_root("open-deleted")?;
    let sources = consumed(&[("src/lib.rs", b"analyzed\n")]);
    for (relative, listed_with_diagnostics) in [
        ("src/lib.rs", false),
        ("src/plain.rs", true),
        ("tests/test_a.py", false),
    ] {
        write(&root.0, relative, b"analyzed\n")?;
        let deleted = [event(&root.0, relative, FileChangeType::DELETED)?];
        let open = std::slice::from_ref(&deleted[0].uri);
        let diagnostics = if listed_with_diagnostics { open } else { &[] };
        // The file is back (an atomic save): document sync still owns it.
        write(&root.0, relative, b"saved by the editor\n")?;
        assert!(
            !drifts(&root.0, &sources, diagnostics, &deleted, open),
            "{relative}: a deletion whose file is present belongs to document sync"
        );
        std::fs::remove_file(root.0.join(relative)).map_err(|error| error.to_string())?;
        assert!(
            drifts(&root.0, &sources, diagnostics, &deleted, open),
            "{relative}: a confirmed deletion of an open document must drift"
        );
    }
    // An open file the committed snapshot knows nothing about stays quiet.
    let unknown = [event(&root.0, "notes.md", FileChangeType::DELETED)?];
    let open = std::slice::from_ref(&unknown[0].uri);
    assert!(!drifts(&root.0, &sources, &[], &unknown, open));
    Ok(())
}

/// A test file written outside the editor (an agent, a terminal, `git stash
/// pop`) can add the discriminator a committed gap says is missing, and no
/// document sync reports it. Before this rule the editor kept "Missing check"
/// until an unrelated save, while a fresh server showed the gap closed.
#[test]
fn created_source_file_drifts_when_the_analysis_would_read_it() -> Result<(), String> {
    let root = temp_root("created-source")?;
    let sources = consumed(&[("src/lib.rs", b"pub fn f() {}\n")]);
    for relative in [
        "tests/boundary.rs",
        "src/nested/extra.rs",
        "tests/test_pricing.py",
    ] {
        if let Some(parent) = root.0.join(relative).parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create dir: {err}"))?;
        }
        let created = [event(&root.0, relative, FileChangeType::CREATED)?];
        // The event raced a removal: nothing to read, nothing to refresh.
        assert!(
            !drifts(&root.0, &sources, &[], &created, &[]),
            "a creation of {relative} that is already gone is not drift"
        );
        write(&root.0, relative, b"#[test] fn b() {}\n")?;
        assert!(
            drifts(&root.0, &sources, &[], &created, &[]),
            "a new {relative} must schedule a refresh"
        );
        // Open: document sync owns it.
        assert!(!drifts(
            &root.0,
            &sources,
            &[],
            &created,
            std::slice::from_ref(&created[0].uri),
        ));
    }

    // Build and dependency output is never read by the analysis.
    for relative in ["target/debug/build/out.rs", "node_modules/pkg/index.ts"] {
        if let Some(parent) = root.0.join(relative).parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create dir: {err}"))?;
        }
        write(&root.0, relative, b"x\n")?;
        let created = [event(&root.0, relative, FileChangeType::CREATED)?];
        assert!(
            !drifts(&root.0, &sources, &[], &created, &[]),
            "a new {relative} is outside the analysis"
        );
    }

    // A file no adapter routes, and a created directory, are not sources.
    write(&root.0, "src/notes.txt", b"x\n")?;
    let text = [event(&root.0, "src/notes.txt", FileChangeType::CREATED)?];
    assert!(!drifts(&root.0, &sources, &[], &text, &[]));
    std::fs::create_dir_all(root.0.join("src/dir.rs")).map_err(|err| format!("mkdir: {err}"))?;
    let directory = [event(&root.0, "src/dir.rs", FileChangeType::CREATED)?];
    assert!(!drifts(&root.0, &sources, &[], &directory, &[]));
    Ok(())
}

#[test]
fn uncommitted_paths_drift_only_when_they_carry_diagnostics() -> Result<(), String> {
    let root = temp_root("uncommitted")?;
    // Not a source of any analyzed language: nothing routes these files,
    // so the committed diagnostics are the only reason to refresh.
    write(&root.0, "src/app.txt", b"x = 1\n")?;
    write(&root.0, "src/other.txt", b"y = 1\n")?;
    let sources = ConsumedRustSources::default();
    let carried = [file_uri_for_path(&root.0.join("src/app.txt"))?];

    let changed_carrier = [event(&root.0, "src/app.txt", FileChangeType::CHANGED)?];
    let changed_other = [event(&root.0, "src/other.txt", FileChangeType::CHANGED)?];
    assert!(drifts(&root.0, &sources, &carried, &changed_carrier, &[]));
    assert!(!drifts(&root.0, &sources, &carried, &changed_other, &[]));

    // A delete event is confirmed against the filesystem.
    let deleted_carrier = [event(&root.0, "src/app.txt", FileChangeType::DELETED)?];
    assert!(!drifts(&root.0, &sources, &carried, &deleted_carrier, &[]));
    std::fs::remove_file(root.0.join("src/app.txt")).map_err(|err| format!("remove: {err}"))?;
    assert!(drifts(&root.0, &sources, &carried, &deleted_carrier, &[]));
    Ok(())
}

/// A clean Python or TypeScript file carries no diagnostics and has no
/// captured bytes, so the snapshot cannot tell that a rewrite outside the
/// editor left it unchanged. It must refresh, as a Rust rewrite does.
#[test]
fn rewritten_script_source_without_diagnostics_drifts() -> Result<(), String> {
    let root = temp_root("script-source")?;
    let sources = consumed(&[("src/lib.rs", b"pub fn f() {}\n")]);
    for relative in [
        "src/pricing.py",
        "src/pricing.ts",
        "src/pricing.tsx",
        "src/pricing.js",
        "lib/Pricing.pm",
    ] {
        if let Some(parent) = root.0.join(relative).parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create dir: {err}"))?;
        }
        write(&root.0, relative, b"rewritten\n")?;
        let changed = event(&root.0, relative, FileChangeType::CHANGED)?;
        assert!(
            drifts(&root.0, &sources, &[], std::slice::from_ref(&changed), &[]),
            "a rewrite of {relative} must schedule a refresh"
        );
        // Open: document sync owns the buffer and its saves.
        assert!(
            !drifts(
                &root.0,
                &sources,
                &[],
                std::slice::from_ref(&changed),
                std::slice::from_ref(&changed.uri),
            ),
            "an open {relative} is left to document sync"
        );
        // Created: a script source the analysis reads, so it drifts too.
        let created = [event(&root.0, relative, FileChangeType::CREATED)?];
        assert!(drifts(&root.0, &sources, &[], &created, &[]));
        // Deleted: only once the file is actually gone.
        let deleted = [event(&root.0, relative, FileChangeType::DELETED)?];
        assert!(!drifts(&root.0, &sources, &[], &deleted, &[]));
        std::fs::remove_file(root.0.join(relative)).map_err(|err| format!("remove: {err}"))?;
        assert!(drifts(&root.0, &sources, &[], &deleted, &[]));
    }
    Ok(())
}

#[test]
fn script_sources_in_dependency_and_build_directories_do_not_drift() -> Result<(), String> {
    let root = temp_root("script-ignored")?;
    let sources = ConsumedRustSources::default();
    for relative in [
        "node_modules/pkg/index.js",
        "web/node_modules/pkg/index.ts",
        ".venv/lib/site.py",
        "venv/lib/site.py",
        "target/debug/build/gen.py",
        ".git/hooks/pre-commit.py",
        "pkg/__pycache__/cached.py",
    ] {
        if let Some(parent) = root.0.join(relative).parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create dir: {err}"))?;
        }
        write(&root.0, relative, b"rewritten\n")?;
        let changed = [event(&root.0, relative, FileChangeType::CHANGED)?];
        assert!(
            !drifts(&root.0, &sources, &[], &changed, &[]),
            "{relative} is not a workspace source and must schedule nothing"
        );
    }
    // Control: the same file name outside those directories drifts.
    write(&root.0, "src/index.js", b"rewritten\n")?;
    let changed = [event(&root.0, "src/index.js", FileChangeType::CHANGED)?];
    assert!(drifts(&root.0, &sources, &[], &changed, &[]));
    Ok(())
}

/// Each language is held to its own walk rule. `env` is a Python
/// environment name and an ordinary TypeScript directory; `out` is
/// TypeScript build output and an ordinary Python package name.
#[test]
fn script_exclusions_follow_the_language_of_the_file() -> Result<(), String> {
    let root = temp_root("script-language-rules")?;
    let sources = ConsumedRustSources::default();
    for (relative, expected) in [
        ("src/env/pricing.ts", true),
        ("env/lib/site.py", false),
        ("out/bundle.js", false),
        ("dist/index.ts", false),
        ("out/report.py", true),
        ("app.psgi", true),
    ] {
        if let Some(parent) = root.0.join(relative).parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create dir: {err}"))?;
        }
        write(&root.0, relative, b"rewritten\n")?;
        let changed = [event(&root.0, relative, FileChangeType::CHANGED)?];
        assert_eq!(
            drifts(&root.0, &sources, &[], &changed, &[]),
            expected,
            "{relative}"
        );
    }
    Ok(())
}

/// The adapters' configuration decides the rule, as it does for analysis.
/// A file declared handwritten refreshes although its directory is
/// excluded; a file matched by a configured exclusion glob does not,
/// although its directory is ordinary. Undeclared neighbors keep the
/// built-in answer.
#[test]
fn declared_handwritten_and_excluded_script_paths_follow_configuration() -> Result<(), String> {
    let root = temp_root("script-configured")?;
    let sources = ConsumedRustSources::default();
    let mut languages = crate::config::LanguagesConfig::default();
    languages.typescript.handwritten_files = vec!["dist/handwritten.ts".to_string()];
    languages.typescript.excluded_file_patterns = vec!["src/legacy/**".to_string()];
    languages.python.handwritten_files = vec!["build/tool.py".to_string()];
    languages.python.excluded_file_patterns = vec!["scripts/old_*.py".to_string()];
    let cases = [
        ("dist/handwritten.ts", true, false),
        ("dist/bundle.ts", false, false),
        ("src/legacy/pricing.ts", false, true),
        ("src/pricing.ts", true, true),
        ("build/tool.py", true, false),
        ("build/other.py", false, false),
        ("scripts/old_job.py", false, true),
        ("scripts/job.py", true, true),
    ];
    for (relative, configured, built_in) in cases {
        if let Some(parent) = root.0.join(relative).parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create dir: {err}"))?;
        }
        write(&root.0, relative, b"rewritten\n")?;
        let changed = [event(&root.0, relative, FileChangeType::CHANGED)?];
        for (languages, expected, label) in [
            (&languages, configured, "configured"),
            (
                &crate::config::LanguagesConfig::default(),
                built_in,
                "default configuration",
            ),
        ] {
            let committed = CommittedSources {
                root: &root.0,
                consumed: &sources,
                diagnostic_uris: Vec::new(),
                related_test_files: BTreeSet::new(),
                languages,
            };
            assert_eq!(
                events_drift_committed_sources(&committed, &changed, &|_| false),
                expected,
                "{relative} under the {label}"
            );
        }
    }
    Ok(())
}

/// A drift rule only matters for a path the client is asked to report:
/// every extension the router sends to an adapter is in the change glob.
#[test]
fn change_registration_covers_every_routed_extension() -> Result<(), String> {
    let watchers = committed_source_watchers(None, "/workspace");
    let change_glob = watchers
        .iter()
        .find(|watcher| {
            watcher.get("kind") == Some(&serde_json::json!(WATCH_CREATE | WATCH_CHANGE))
        })
        .and_then(|watcher| watcher.get("globPattern"))
        .and_then(|glob| glob.as_str())
        .ok_or_else(|| format!("no change registration in {watchers:?}"))?;
    let listed = change_glob
        .rsplit_once('{')
        .and_then(|(_, tail)| tail.strip_suffix('}'))
        .ok_or_else(|| format!("change glob lists no extensions: {change_glob}"))?
        .split(',')
        .collect::<Vec<_>>();
    for extension in ["rs", "py", "ts", "tsx", "js", "pm", "pl", "t", "psgi"] {
        let routed = crate::analysis::route(Path::new(&format!("file.{extension}")));
        assert!(routed.is_some(), "fixture: .{extension} must be routed");
        assert!(
            listed.contains(&extension),
            ".{extension} is routed to an adapter but missing from the change glob {change_glob}"
        );
    }
    Ok(())
}

/// The rule is for languages without captured bytes. A Rust file the
/// snapshot did not capture keeps the earlier answer, and a captured one
/// is still compared by digest, so a `touch` schedules nothing.
#[test]
fn rust_sources_keep_the_captured_bytes_rule() -> Result<(), String> {
    let root = temp_root("script-rust-control")?;
    let analyzed = b"pub fn f() {}\n";
    write(&root.0, "src/lib.rs", analyzed)?;
    write(&root.0, "src/uncaptured.rs", b"pub fn g() {}\n")?;
    let sources = consumed(&[("src/lib.rs", analyzed)]);
    let touched = [event(&root.0, "src/lib.rs", FileChangeType::CHANGED)?];
    assert!(!drifts(&root.0, &sources, &[], &touched, &[]));
    let uncaptured = [event(
        &root.0,
        "src/uncaptured.rs",
        FileChangeType::CHANGED,
    )?];
    assert!(!drifts(&root.0, &sources, &[], &uncaptured, &[]));
    // A file read only for its gates (#15037) follows the same rule.
    for (read, drifted) in [(&b"pub fn g() {}\n"[..], false), (b"pub fn h() {}\n", true)] {
        let mut gated = sources.clone();
        gated.record_gate_read(Path::new("src/uncaptured.rs"), Some(read));
        assert_eq!(drifts(&root.0, &gated, &[], &uncaptured, &[]), drifted);
    }
    Ok(())
}

#[test]
fn deleted_directory_drifts_only_when_it_covered_a_committed_source() -> Result<(), String> {
    let root = temp_root("directory")?;
    let sources = consumed(&[("src/nested/a.rs", b"pub fn a() {}\n")]);
    let carried = [file_uri_for_path(&root.0.join("pkg/app.py"))?];

    // Gone directories covering a committed source or a diagnostics URI.
    let nested = [event(&root.0, "src/nested", FileChangeType::DELETED)?];
    let pkg = [event(&root.0, "pkg", FileChangeType::DELETED)?];
    assert!(drifts(&root.0, &sources, &[], &nested, &[]));
    assert!(drifts(&root.0, &sources, &carried, &pkg, &[]));

    // A gone directory covering neither, and a sibling whose name merely
    // shares the prefix (`src/nest` vs `src/nested`).
    let unrelated = [event(&root.0, "docs", FileChangeType::DELETED)?];
    let prefix = [event(&root.0, "src/nest", FileChangeType::DELETED)?];
    assert!(!drifts(&root.0, &sources, &carried, &unrelated, &[]));
    assert!(!drifts(&root.0, &sources, &carried, &prefix, &[]));

    // A directory that still exists is not a deletion.
    std::fs::create_dir_all(root.0.join("src/nested")).map_err(|err| format!("mkdir: {err}"))?;
    std::fs::create_dir_all(root.0.join("pkg")).map_err(|err| format!("mkdir: {err}"))?;
    assert!(!drifts(&root.0, &sources, &carried, &pkg, &[]));
    Ok(())
}

#[test]
fn related_test_without_a_commitment_drifts_on_change_and_confirmed_delete() -> Result<(), String> {
    let root = temp_root("related-test")?;
    std::fs::create_dir_all(root.0.join("tests")).map_err(|err| format!("mkdir: {err}"))?;
    write(&root.0, "tests/end_to_end.rs", b"#[test] fn t() {}\n")?;
    write(&root.0, "tests/other.rs", b"#[test] fn o() {}\n")?;
    let sources = consumed(&[("src/lib.rs", b"pub fn f() {}\n")]);
    let related = ["tests/end_to_end.rs"];
    let changed = [event(
        &root.0,
        "tests/end_to_end.rs",
        FileChangeType::CHANGED,
    )?];
    let unrelated = [event(&root.0, "tests/other.rs", FileChangeType::CHANGED)?];

    // The snapshot captured no bytes for the test, so a change cannot be
    // compared and refreshes; the same event for a test no committed
    // finding lists does not. A creation drifts as any new source does.
    assert!(drifts_with_tests(
        &root.0,
        &sources,
        &[],
        &related,
        &changed,
        &[]
    ));
    assert!(!drifts_with_tests(
        &root.0,
        &sources,
        &[],
        &related,
        &unrelated,
        &[]
    ));
    // A related test recorded with an internal dot segment or a repeated
    // separator names the same file as the watch event's spelling.
    for dotted in ["tests/./end_to_end.rs", "tests//end_to_end.rs"] {
        assert!(
            drifts_with_tests(&root.0, &sources, &[], &[dotted], &changed, &[]),
            "{dotted}"
        );
    }
    assert!(!drifts_with_tests(
        &root.0,
        &sources,
        &[],
        &[],
        &changed,
        &[]
    ));
    let created = [event(
        &root.0,
        "tests/end_to_end.rs",
        FileChangeType::CREATED,
    )?];
    assert!(drifts_with_tests(
        &root.0,
        &sources,
        &[],
        &related,
        &created,
        &[]
    ));
    // An open document stays with document sync.
    assert!(!drifts_with_tests(
        &root.0,
        &sources,
        &[],
        &related,
        &changed,
        std::slice::from_ref(&changed[0].uri),
    ));

    // Differently cased root and test path (#14729): the analyzer recorded
    // the test under an upper-cased root, the editor reports the real
    // spelling. On a case-insensitive host they are the same file.
    let cased_root = PathBuf::from(root.0.to_string_lossy().to_uppercase());
    let cased_files = related_test_files_on(
        &cased_root,
        [cased_root.join("TESTS/END_TO_END.RS").as_path()],
        true,
    );
    assert!(drifts_with_tests_on(
        &root.0,
        &sources,
        cased_files.clone(),
        &changed,
        true
    ));
    // Case-sensitive control: the same differently cased path does not drift.
    assert!(!drifts_with_tests_on(
        &root.0,
        &sources,
        cased_files.clone(),
        &changed,
        false
    ));

    // A delete event is confirmed against the filesystem, and a deleted
    // folder covers the related tests below it.
    let deleted = [event(
        &root.0,
        "tests/end_to_end.rs",
        FileChangeType::DELETED,
    )?];
    let folder = [event(&root.0, "tests", FileChangeType::DELETED)?];
    assert!(!drifts_with_tests(
        &root.0,
        &sources,
        &[],
        &related,
        &deleted,
        &[]
    ));
    std::fs::remove_dir_all(root.0.join("tests")).map_err(|err| format!("remove: {err}"))?;
    assert!(drifts_with_tests(
        &root.0,
        &sources,
        &[],
        &related,
        &deleted,
        &[]
    ));
    assert!(drifts_with_tests(
        &root.0,
        &sources,
        &[],
        &related,
        &folder,
        &[]
    ));
    assert!(!drifts_with_tests(
        &root.0,
        &sources,
        &[],
        &[],
        &folder,
        &[]
    ));
    // Differently cased test path: a confirmed delete and a deleted
    // folder both drift on a case-insensitive host, neither does when
    // case sensitivity is on.
    let cased_folder = [event(&root.0, "TESTS", FileChangeType::DELETED)?];
    assert!(drifts_with_tests_on(
        &root.0,
        &sources,
        cased_files.clone(),
        &deleted,
        true
    ));
    assert!(drifts_with_tests_on(
        &root.0,
        &sources,
        cased_files.clone(),
        &folder,
        true
    ));
    assert!(drifts_with_tests_on(
        &root.0,
        &sources,
        cased_files.clone(),
        &cased_folder,
        true
    ));
    assert!(!drifts_with_tests_on(
        &root.0,
        &sources,
        cased_files.clone(),
        &deleted,
        false
    ));
    assert!(!drifts_with_tests_on(
        &root.0,
        &sources,
        cased_files,
        &folder,
        false
    ));
    Ok(())
}

#[test]
fn related_test_files_are_root_relative_and_drop_escaping_paths() {
    let root = Path::new("/work/repo");
    let listed = [
        "tests/a.rs",
        "/work/repo/tests/b.rs",
        "../c.rs",
        "/else/d.rs",
    ];
    let files = related_test_files(root, listed.iter().map(Path::new));
    let files: Vec<_> = files.iter().map(|file| file.to_string_lossy()).collect();
    assert_eq!(files, ["tests/a.rs", "tests/b.rs"]);

    // Differently cased root (#14729): on a case-insensitive host the
    // absolute file still strips, keeping its own spelling below the root.
    let cased_root = Path::new("/WORK/REPO");
    let cased = related_test_files_on(
        cased_root,
        [Path::new("/work/repo/Tests/B.rs"), Path::new("/else/d.rs")],
        true,
    );
    let cased: Vec<_> = cased
        .iter()
        .map(|file| file.to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(cased, ["Tests/B.rs"]);
    // Case-sensitive control: the differently cased absolute path is not
    // under the root, so it is dropped like any escaping path.
    let sensitive = related_test_files_on(cased_root, [Path::new("/work/repo/Tests/B.rs")], false);
    assert!(sensitive.is_empty());
}

#[cfg(unix)]
#[test]
fn committed_source_replaced_by_an_outside_link_drifts() -> Result<(), String> {
    let root = temp_root("retarget")?;
    let outside = temp_root("retarget-outside")?;
    let analyzed = b"pub fn f() {}\n";
    write(&outside.0, "src/other.rs", analyzed)?;
    let sources = consumed(&[("src/lib.rs", analyzed)]);
    let changed = [event(&root.0, "src/lib.rs", FileChangeType::CHANGED)?];
    let uncommitted = [event(&root.0, "src/extra.rs", FileChangeType::CHANGED)?];
    let link = |name: &str| {
        std::os::unix::fs::symlink(outside.0.join("src/other.rs"), root.0.join(name))
            .map_err(|err| format!("symlink {name}: {err}"))
    };
    link("src/lib.rs")?;
    link("src/extra.rs")?;

    // Same bytes behind the link, but the committed entry left the root.
    assert!(drifts(&root.0, &sources, &[], &changed, &[]));
    // An outside link at a path with no commitment stays excluded.
    assert!(!drifts(&root.0, &sources, &[], &uncommitted, &[]));
    Ok(())
}

#[test]
fn source_watcher_reports_changes_and_deletions_under_the_root_only() -> Result<(), String> {
    let root = std::env::temp_dir().join("ripr-watched-drift-watcher-root");
    let base = file_uri_for_path(&root)?;
    let anchored = committed_source_watchers(Some(&base), "/unused");
    assert_eq!(anchored.len(), 3);
    assert_eq!(anchored[0]["kind"], serde_json::json!(3));
    assert_eq!(
        anchored[0]["globPattern"]["baseUri"],
        serde_json::json!(base.as_str())
    );
    let pattern = anchored[0]["globPattern"]["pattern"]
        .as_str()
        .ok_or("anchored pattern must be a string")?;
    assert!(pattern.starts_with("**/*.{rs,py,pm,pl,t"), "{pattern}");

    // Deletions are watched on every path under the root, so a folder
    // deleted as one entry is reported (#14099). Nothing is watched twice
    // for the same kind of event.
    assert_eq!(anchored[1]["kind"], serde_json::json!(4));
    assert_eq!(
        anchored[1]["globPattern"]["baseUri"],
        serde_json::json!(base.as_str())
    );
    assert_eq!(
        anchored[1]["globPattern"]["pattern"],
        serde_json::json!("**/*")
    );

    let plain = committed_source_watchers(None, "/work/repo");
    assert_eq!(plain.len(), 3);
    assert_eq!(plain[0]["kind"], serde_json::json!(3));
    assert_eq!(
        plain[0]["globPattern"],
        serde_json::json!(format!("/work/repo/{pattern}"))
    );
    assert_eq!(plain[1]["kind"], serde_json::json!(4));
    assert_eq!(
        plain[1]["globPattern"],
        serde_json::json!("/work/repo/**/*")
    );
    // Pytest configuration files: created and changed (deletion rides the
    // root-wide delete watcher).
    let pytest =
        "**/{pytest.toml,.pytest.toml,pytest.ini,.pytest.ini,pyproject.toml,tox.ini,setup.cfg}";
    assert_eq!(anchored[2]["kind"], serde_json::json!(3));
    assert_eq!(
        anchored[2]["globPattern"]["pattern"],
        serde_json::json!(pytest)
    );
    assert_eq!(plain[2]["kind"], serde_json::json!(3));
    assert_eq!(
        plain[2]["globPattern"],
        serde_json::json!(format!("/work/repo/{pytest}"))
    );
    Ok(())
}

#[test]
fn events_outside_the_root_or_without_a_file_path_are_ignored() -> Result<(), String> {
    let root = temp_root("outside")?;
    let outside = temp_root("outside-sibling")?;
    let sources = consumed(&[("src/lib.rs", b"analyzed\n")]);
    let foreign = [event(&outside.0, "src/lib.rs", FileChangeType::DELETED)?];
    assert!(!drifts(&root.0, &sources, &[], &foreign, &[]));

    let not_a_file = [FileEvent {
        uri: "untitled:Untitled-1"
            .parse()
            .map_err(|err| format!("parse uri: {err:?}"))?,
        typ: FileChangeType::DELETED,
    }];
    assert!(!drifts(&root.0, &sources, &[], &not_a_file, &[]));
    Ok(())
}

/// Pytest settings (`testpaths`, `python_files`, `addopts`) decide which
/// tests are collected, so an edit to their file moves a Python finding with
/// no source change. Before this rule the editor kept `weakly_exposed` after
/// `testpaths` stopped naming the test directory, while a fresh run read
/// `static_unknown`.
#[test]
fn pytest_config_files_drift_on_any_event_outside_excluded_directories() -> Result<(), String> {
    let root = temp_root("pytest-config")?;
    let sources = consumed(&[("src/lib.rs", b"pub fn f() {}\n")]);
    let python = python_enabled_languages();
    let rust_only = crate::config::LanguagesConfig::default();
    for relative in [
        "pyproject.toml",
        "pytest.ini",
        "tests/pytest.toml",
        "pkg/.pytest.ini",
        "tox.ini",
        "setup.cfg",
        ".pytest.toml",
    ] {
        if let Some(parent) = root.0.join(relative).parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create dir: {err}"))?;
        }
        write(&root.0, relative, b"[pytest]\n")?;
        for typ in [FileChangeType::CHANGED, FileChangeType::CREATED] {
            let event = event(&root.0, relative, typ)?;
            assert!(
                drifts_with_languages(
                    &root.0,
                    &sources,
                    &python,
                    std::slice::from_ref(&event),
                    &[]
                ),
                "{relative} {typ:?} must schedule a refresh"
            );
            // Open in the editor: a save still changes what pytest collects,
            // and document sync runs no analysis for it.
            assert!(
                drifts_with_languages(
                    &root.0,
                    &sources,
                    &python,
                    std::slice::from_ref(&event),
                    std::slice::from_ref(&event.uri),
                ),
                "an open {relative} still refreshes on {typ:?}"
            );
            // Rust-only session (no `python` in the enabled languages, as in
            // a binary built without `lang-python`): no collection pass reads
            // the file, so editing it for other tooling schedules nothing.
            assert!(
                !drifts_with_languages(
                    &root.0,
                    &sources,
                    &rust_only,
                    std::slice::from_ref(&event),
                    &[],
                ),
                "{relative} {typ:?} must not refresh a Rust-only session"
            );
        }
        let deleted = [event(&root.0, relative, FileChangeType::DELETED)?];
        assert!(!drifts_with_languages(
            &root.0,
            &sources,
            &python,
            &deleted,
            &[]
        ));
        std::fs::remove_file(root.0.join(relative)).map_err(|err| format!("remove: {err}"))?;
        assert!(drifts_with_languages(
            &root.0,
            &sources,
            &python,
            &deleted,
            &[]
        ));
        assert!(!drifts_with_languages(
            &root.0,
            &sources,
            &rust_only,
            &deleted,
            &[]
        ));
    }

    // Environment and build directories, and a name pytest does not read.
    for relative in [
        ".venv/lib/pyproject.toml",
        "node_modules/pkg/setup.cfg",
        "target/pytest.ini",
        "pytest.cfg",
    ] {
        if let Some(parent) = root.0.join(relative).parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create dir: {err}"))?;
        }
        write(&root.0, relative, b"[pytest]\n")?;
        let changed = [event(&root.0, relative, FileChangeType::CHANGED)?];
        assert!(
            !drifts_with_languages(&root.0, &sources, &python, &changed, &[]),
            "{relative} is outside the collection pass"
        );
    }
    Ok(())
}

/// #19221: a committed source is a file the checkout controls, so the drift
/// rule reads it only when it is a regular file. A FIFO planted at a captured
/// source must read as unreadable — the drift this rule already reports for a
/// captured path it cannot read — instead of blocking the editor session on
/// `open` forever.
#[cfg(unix)]
#[test]
fn a_fifo_at_a_committed_source_is_refused_instead_of_blocking() -> Result<(), String> {
    let root = temp_root("fifo-source")?;
    let analyzed = b"pub fn f() -> bool { true }\n";
    write(&root.0, "src/lib.rs", analyzed)?;
    let sources = consumed(&[("src/lib.rs", analyzed)]);
    let changed = [event(&root.0, "src/lib.rs", FileChangeType::CHANGED)?];
    std::fs::remove_file(root.0.join("src/lib.rs")).map_err(|err| format!("remove: {err}"))?;
    let fifo = root.0.join("src/lib.rs");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .map_err(|err| format!("mkfifo: {err}"))?;
    assert!(made.success(), "mkfifo failed");
    // Run on a thread so a regression fails instead of hanging the suite.
    let (tx, rx) = std::sync::mpsc::channel();
    let probe = root.0.clone();
    std::thread::spawn(move || {
        let _ = tx.send(drifts(&probe, &sources, &[], &changed, &[]));
    });
    let drifted = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .map_err(|err| format!("the committed-source read blocked on the FIFO: {err}"))?;
    assert!(drifted, "a FIFO at a committed source must read as drift");
    Ok(())
}
