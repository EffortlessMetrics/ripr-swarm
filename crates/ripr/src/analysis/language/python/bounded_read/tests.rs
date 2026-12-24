#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-py-bounded-read-{label}-{}-{stamp}",
            std::process::id()
        ));
        let created = fs::create_dir_all(&root);
        assert!(
            created.is_ok(),
            "create temp dir {}: {:?}",
            root.display(),
            created.err()
        );
        Self(root)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let written = fs::write(self.0.join(name), bytes);
        assert!(
            written.is_ok(),
            "write temp file {name}: {:?}",
            written.err()
        );
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn no_follow_open_rejects_symlink_and_accepts_regular_file() -> Result<(), String> {
    let dir = TempDir::new("no-follow-open");
    dir.write("real.py", b"def run():\n    return 1\n");
    // A regular file opens cleanly through the guarded helper.
    let regular = open_source_read_no_follow(&dir.0.join("real.py"));
    assert!(
        regular.is_ok(),
        "regular file must open, got {:?}",
        regular.err()
    );
    // A symlink must not be followed even when the pre-open path check
    // raced (review: nonblocking, no-follow open flags). The symlink
    // scenario is unix-only, so its bindings live inside the cfg block
    // and do not trip unused-variable clippy on Windows hosts.
    #[cfg(unix)]
    {
        let link_target = dir.0.join("real.py");
        let link = dir.0.join("linked.py");
        let created = std::os::unix::fs::symlink(&link_target, &link);
        assert!(created.is_ok(), "create symlink: {:?}", created.err());
        let outcome = open_source_read_no_follow(&link);
        let Err(err) = &outcome else {
            return Err(format!("symlink open must fail, got {outcome:?}"));
        };
        assert!(
            err.reason().contains("not a regular file") || err.reason().contains("open"),
            "symlink refusal must name the cause: {}",
            err.reason()
        );
    }
    Ok(())
}

#[test]
fn over_limit_file_is_rejected_with_named_reason() -> Result<(), String> {
    let dir = TempDir::new("over-limit");
    dir.write("big.py", &[b'a'; 100]);
    let outcome = read_source_capped(&dir.0.join("big.py"), 50, None);
    let Err(err) = &outcome else {
        return Err(format!("over-limit read must fail, got {outcome:?}"));
    };
    assert_eq!(err, &CappedReadError::OverFileLimit { limit: 50 });
    assert!(err.reason().contains("file_read_capped"));
    assert!(err.reason().contains("50"));
    assert!(err.reason().contains(PYTHON_MAX_FILE_READ_BYTES_ENV));
    Ok(())
}

#[test]
fn under_limit_file_reads_and_reports_budget() {
    let dir = TempDir::new("under-limit");
    dir.write("ok.py", b"def run():\n    return 1\n");
    let mut remaining = 100u64;
    let outcome = read_source_capped(&dir.0.join("ok.py"), 1024, Some(&mut remaining));
    assert!(outcome.is_ok(), "under-limit read must succeed");
    let text = outcome.unwrap_or_default();
    assert!(text.contains("return 1"));
    assert_eq!(remaining, 100 - text.len() as u64);
}

#[test]
fn non_utf8_file_is_an_io_failure_not_a_size_limit() -> Result<(), String> {
    let dir = TempDir::new("decode-failure");
    dir.write("bad.py", &[0xff, 0xfe, 0xfd]);
    let outcome = read_source_capped(&dir.0.join("bad.py"), 1024, None);
    let Err(err) = &outcome else {
        return Err(format!("decode failure must fail, got {outcome:?}"));
    };
    assert!(
        matches!(
            err,
            CappedReadError::Read(SourceReadFailure::Encoding { declared: None, .. })
        ),
        "got {err:?}"
    );
    assert!(err.reason().contains("decode"));
    Ok(())
}

#[test]
fn workspace_budget_exhaustion_is_distinguishable() -> Result<(), String> {
    let dir = TempDir::new("budget");
    dir.write("a.py", &[b'a'; 40]);
    dir.write("b.py", &[b'b'; 40]);
    let mut remaining = 50u64;
    let first_outcome = read_source_capped(&dir.0.join("a.py"), 1024, Some(&mut remaining));
    assert!(first_outcome.is_ok(), "first read must succeed");
    let first = first_outcome.unwrap_or_default();
    assert_eq!(remaining, 50 - first.len() as u64);
    let outcome = read_source_capped(&dir.0.join("b.py"), 1024, Some(&mut remaining));
    let Err(err) = &outcome else {
        return Err(format!("budget-exhausting read must fail, got {outcome:?}"));
    };
    assert!(matches!(err, CappedReadError::OverWorkspaceBudget { .. }));
    assert!(err.reason().contains("workspace_read_budget_exhausted"));
    Ok(())
}

#[test]
fn capped_workspace_read_collects_limit_once_per_trigger() {
    let dir = TempDir::new("workspace");
    dir.write("small.py", b"def a():\n    return 1\n");
    dir.write("big.py", &[b'x'; 200]);
    dir.write("also_big.py", &[b'y'; 200]);
    let files = vec![
        PathBuf::from("small.py"),
        PathBuf::from("big.py"),
        PathBuf::from("also_big.py"),
    ];
    let outcome = read_workspace_sources_capped(&dir.0, &files, 100, 1024);
    assert_eq!(outcome.sources.len(), 1, "only the small file is cached");
    assert_eq!(outcome.limits.len(), 2, "one entry per over-limit file");
    assert!(
        outcome
            .limits
            .iter()
            .all(|(_, err)| matches!(err, CappedReadError::OverFileLimit { .. }))
    );
    assert!(outcome.io_failures.is_empty());
}

#[test]
fn capped_workspace_read_reports_every_budget_refusal() {
    let dir = TempDir::new("workspace-budget");
    dir.write("a.py", &[b'a'; 60]);
    dir.write("b.py", &[b'b'; 60]);
    dir.write("c.py", &[b'c'; 60]);
    let files = vec![
        PathBuf::from("a.py"),
        PathBuf::from("b.py"),
        PathBuf::from("c.py"),
    ];
    let outcome = read_workspace_sources_capped(&dir.0, &files, 1024, 100);
    assert_eq!(outcome.sources.len(), 1);
    assert_eq!(
        outcome.limits.len(),
        2,
        "every refused file is named, not just the first"
    );
    assert_eq!(outcome.limits[0].0, PathBuf::from("b.py"));
    assert_eq!(outcome.limits[1].0, PathBuf::from("c.py"));
    assert!(
        outcome
            .limits
            .iter()
            .all(|(_, err)| matches!(err, CappedReadError::OverWorkspaceBudget { .. })),
        "expected budget errors, got {:?}",
        outcome.limits
    );
}

#[test]
fn capped_workspace_read_collects_io_failures_separately() {
    let dir = TempDir::new("workspace-io");
    dir.write("ok.py", b"def a():\n    return 1\n");
    dir.write("bad.py", &[0xff, 0xfe]);
    let files = vec![PathBuf::from("ok.py"), PathBuf::from("bad.py")];
    let outcome = read_workspace_sources_capped(&dir.0, &files, 1024, 4096);
    assert_eq!(outcome.sources.len(), 1);
    assert!(outcome.limits.is_empty(), "IO failures are not size limits");
    assert_eq!(outcome.io_failures.len(), 1);
    assert_eq!(outcome.io_failures[0].0, PathBuf::from("bad.py"));
}

#[test]
fn byte_limit_env_parsing_matches_repo_conventions() {
    assert_eq!(
        python_byte_limit_from_env("RIPR_TEST_X", 16, Err(std::env::VarError::NotPresent)),
        Ok(16)
    );
    assert_eq!(
        python_byte_limit_from_env("RIPR_TEST_X", 16, Ok(" 64 ".to_string())),
        Ok(64)
    );
    assert!(
        python_byte_limit_from_env("RIPR_TEST_X", 16, Ok("0".to_string())).is_err(),
        "zero limit must be rejected"
    );
    assert!(
        python_byte_limit_from_env("RIPR_TEST_X", 16, Ok("nope".to_string())).is_err(),
        "non-numeric limit must be rejected"
    );
}

#[test]
fn workspace_file_limit_env_parsing_matches_repo_conventions() {
    assert_eq!(
        python_workspace_file_limit_from_env(Err(std::env::VarError::NotPresent)),
        Ok(DEFAULT_PYTHON_MAX_WORKSPACE_FILES),
        "default admits a Django-sized workspace (#10441)"
    );
    assert_eq!(
        python_workspace_file_limit_from_env(Ok(" 1200 ".to_string())),
        Ok(1200)
    );
    assert!(
        python_workspace_file_limit_from_env(Ok("0".to_string())).is_err(),
        "zero limit must be rejected"
    );
    assert!(
        python_workspace_file_limit_from_env(Ok("many".to_string())).is_err(),
        "non-numeric limit must be rejected"
    );
}

fn select(
    files: &[PathBuf],
    max_files: usize,
    is_changed: impl Fn(&Path) -> bool,
) -> (Vec<PathBuf>, usize) {
    let mut selection = WorkspaceFileSelection::new(max_files, is_changed);
    for file in files {
        selection.push(file.clone());
    }
    selection.finish()
}

#[test]
fn workspace_file_selection_keeps_sorted_prefix_and_counts_refusals() {
    let files: Vec<PathBuf> = (0..5)
        .map(|index| PathBuf::from(format!("f{index}.py")))
        .collect();
    let unchanged = |_: &Path| false;
    let (kept, refused) = select(&files, 3, unchanged);
    assert_eq!(kept, files[..3], "sorted prefix is retained");
    assert_eq!(refused, 2, "refused count is disclosed");

    let (kept, refused) = select(&files, 5, unchanged);
    assert_eq!(kept, files, "at-cap list is untouched");
    assert_eq!(refused, 0);

    let (kept, refused) = select(&[], 3, unchanged);
    assert!(kept.is_empty());
    assert_eq!(refused, 0);
}

#[test]
fn workspace_file_selection_always_keeps_changed_files() {
    let files: Vec<PathBuf> = (0..5)
        .map(|index| PathBuf::from(format!("f{index}.py")))
        .collect();
    let last = Path::new("f4.py");
    let (kept, refused) = select(&files, 3, |file| file == last);
    assert_eq!(
        kept,
        vec![files[0].clone(), files[1].clone(), files[4].clone()],
        "a late-sorting changed file displaces context, not itself"
    );
    assert_eq!(refused, 2, "refused count is disclosed");

    let (kept, refused) = select(&files, 1, |file| file == Path::new("f3.py") || file == last);
    assert_eq!(
        kept,
        vec![files[3].clone(), files[4].clone()],
        "changed files are kept even when they alone exceed the cap"
    );
    assert_eq!(refused, 3);
}

#[test]
fn workspace_file_selection_is_order_independent_and_holds_at_most_the_cap() {
    // #10594: discovery order is directory iteration order, so the
    // selection must not depend on it, and must not buffer every path.
    let sorted: Vec<PathBuf> = (0..2000)
        .map(|index| PathBuf::from(format!("pkg{:02}/m{index:04}.py", index % 37)))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    // The first and the last path in sorted order are the changed ones,
    // so the late-sorting one must survive a cap it sorts far past.
    let first = sorted[0].clone();
    let last = sorted[sorted.len() - 1].clone();
    let changed = |file: &Path| file == first || file == last;
    let expected = {
        let mut kept: Vec<PathBuf> = sorted
            .iter()
            .filter(|file| !changed(file))
            .take(3)
            .cloned()
            .collect();
        kept.extend(sorted.iter().filter(|file| changed(file)).cloned());
        kept.sort();
        kept
    };
    // A deterministic shuffle: stride through the list by a step coprime
    // to its length.
    let shuffled: Vec<PathBuf> = (0..sorted.len())
        .map(|index| sorted[(index * 7919) % sorted.len()].clone())
        .collect();
    for order in [&sorted, &shuffled] {
        let mut selection = WorkspaceFileSelection::new(5, changed);
        for file in order.iter() {
            selection.push(file.clone());
        }
        assert!(
            selection.peak_context <= 5,
            "context buffer grew past the cap: {}",
            selection.peak_context
        );
        let (kept, refused) = selection.finish();
        assert_eq!(kept, expected, "same subset whatever the discovery order");
        assert_eq!(refused, sorted.len() - 5);
    }

    // More changed files than the cap: every changed file, no context.
    let (kept, refused) = select(&shuffled, 1, |file| file.starts_with("pkg01"));
    let changed_count = sorted
        .iter()
        .filter(|file| file.starts_with("pkg01"))
        .count();
    assert_eq!(kept.len(), changed_count);
    assert!(kept.iter().all(|file| file.starts_with("pkg01")));
    assert!(
        kept.windows(2).all(|pair| pair[0] < pair[1]),
        "kept stays sorted"
    );
    assert_eq!(refused, sorted.len() - changed_count);
}

#[test]
fn committed_history_overlay_supplies_head_bytes_under_the_same_caps() {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    let dir = TempDir::new("committed-overlay");
    dir.write("dirty.py", b"worktree bytes\n");
    dir.write("staged.py", b"staged only\n");
    dir.write("clean.py", b"clean bytes\n");
    dir.write("grown.py", b"small\n");
    let overlay = CommittedSourceOverlay::from_entries(
        &dir.0,
        [
            ("dirty.py", Some(&b"committed bytes\n"[..])),
            ("staged.py", None),
            ("grown.py", Some(&[b'g'; 200][..])),
        ],
    );
    let files = vec![
        PathBuf::from("dirty.py"),
        PathBuf::from("staged.py"),
        PathBuf::from("clean.py"),
        PathBuf::from("grown.py"),
    ];
    let outcome = with_overlay(Some(std::sync::Arc::new(overlay)), || {
        read_workspace_sources_capped(&dir.0, &files, 100, 1024)
    });
    assert_eq!(
        outcome
            .sources
            .get(&PathBuf::from("dirty.py"))
            .map(String::as_str),
        Some("committed bytes\n"),
        "a dirty python file reads its committed bytes"
    );
    assert!(
        !outcome.sources.contains_key(&PathBuf::from("staged.py")),
        "a path absent at HEAD is not committed source"
    );
    assert_eq!(
        outcome
            .sources
            .get(&PathBuf::from("clean.py"))
            .map(String::as_str),
        Some("clean bytes\n")
    );
    assert!(
        outcome
            .limits
            .iter()
            .any(|(path, err)| path == &PathBuf::from("grown.py")
                && matches!(err, CappedReadError::OverFileLimit { .. })),
        "committed bytes obey the per-file cap: {:?}",
        outcome.limits
    );
    assert!(outcome.io_failures.is_empty(), "{:?}", outcome.io_failures);
}

#[test]
fn python_source_encoding_follows_the_first_two_physical_lines() -> Result<(), String> {
    let cases: &[(&[u8], Option<&str>)] = &[
        (b"# -*- coding: latin-1 -*-\n# caf\xe9", Some("latin-1")),
        (
            b"#!/usr/bin/python\r\n # coding=iso-8859-1\r\n#\xff",
            Some("iso-8859-1"),
        ),
        (
            b"# caf\xe9\r# malformed coding: @ then coding: latin1\r#\xff",
            Some("latin1"),
        ),
        (b"# coding: utf-8\n# coding: latin-1\n#\xff", Some("utf-8")),
        (b"x = 1\n# coding: latin-1\n#\xff", None),
        (b"# first\n\n# coding: latin-1\n#\xff", None),
        (b"x = '# coding: latin-1'\n#\xff", None),
        (b"# CODING: latin-1\n#\xff", None),
    ];
    for (source, expected) in cases {
        let result = committed_source_capped(source.to_vec(), 256, 256);
        assert!(
            matches!(result, Err(CappedReadError::Read(SourceReadFailure::Encoding { ref declared, .. })) if declared.as_deref() == *expected),
            "{source:?}: {result:?}"
        );
    }
    let mut long_cookie = format!("# coding: {}\n#", "e".repeat(1024)).into_bytes();
    long_cookie.push(0xff);
    let long_error = committed_source_capped(long_cookie, 2048, 2048)
        .err()
        .ok_or_else(|| "expected a source encoding error".to_string())?;
    assert!(long_error.reason().len() < 512);
    // The same bytes C3 A9 produce two characters in Latin-1 and one in
    // UTF-8. Only the UTF-8 declaration can use the existing diff reader.
    let ambiguous = b"# coding: ISO_8859_1\ns = '\xc3\xa9'\n";
    let Err(_) = committed_source_capped(ambiguous.to_vec(), 256, 256) else {
        return Err("a Latin-1 declaration over non-ASCII bytes decoded".to_string());
    };
    // CPython reads each of these as Latin-1: its codec lookup treats `.`
    // like `_`, and its tokenizer accepts `iso-latin-1`.
    for name in [
        "iso.8859.1",
        "ISO.8859.1",
        "iso8859.1",
        "ISO8859.1",
        "iso.8859.1.1987",
        "iso.ir.100",
        "iso-latin-1",
        "ISO-LATIN-1",
    ] {
        let mut source = format!("# coding: {name}\ns = '").into_bytes();
        source.extend_from_slice(b"\xc3\xa9'\n");
        let Err(_) = committed_source_capped(source, 256, 256) else {
            return Err(format!("`{name}` over non-ASCII bytes decoded as UTF-8"));
        };
    }
    committed_source_capped(b"# coding: utf-8\ns = '\xc3\xa9'\n".to_vec(), 256, 256)
        .map_err(|error| format!("utf-8 declaration refused: {error:?}"))?;
    committed_source_capped(b"# coding: latin-1\ns = 2\n".to_vec(), 256, 256)
        .map_err(|error| format!("ASCII Latin-1 source refused: {error:?}"))?;
    Ok(())
}

#[test]
fn python_encoding_disclosure_bounds_samples_and_counts_other_skips() -> Result<(), String> {
    use crate::analysis::language::read_limit_disclosure::MAX_READ_LIMIT_SAMPLE_PATHS;
    let dir = TempDir::new("encoding-sample");
    let mut files = Vec::new();
    for index in 0..MAX_READ_LIMIT_SAMPLE_PATHS + 2 {
        let name = format!("test_{index:02}.py");
        dir.write(&name, b"# coding: latin-1\n# caf\xe9\n");
        files.push(PathBuf::from(name));
    }
    dir.write("anonymous.py", b"# \xff\xfe");
    files.push(PathBuf::from("anonymous.py"));
    files.push(PathBuf::from("missing.py"));
    let read = read_workspace_sources_capped(&dir.0, &files, 512, 4096);
    let limitations = read.read_failure_limitations(&[])?;
    assert_eq!(limitations.len(), MAX_READ_LIMIT_SAMPLE_PATHS + 2);
    assert_eq!(
        limitations.iter().filter(|row| row.path.is_some()).count(),
        MAX_READ_LIMIT_SAMPLE_PATHS
    );
    assert!(limitations.iter().any(|row| row.path.is_none()
        && row.affected_items == Some(3)
        && row.recovery.detail.contains("re-encode")));
    assert!(limitations.iter().any(|row| row.path.is_none()
        && row.affected_items == Some(1)
        && row.recovery.detail.contains("readable regular files")));
    Ok(())
}
