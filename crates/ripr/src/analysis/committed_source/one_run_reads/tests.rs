#![cfg(not(ripr_lib_test_skip = "analysis::committed_source"))]
use super::*;
use crate::testing::fixture_git::fixture_git_ok;

fn repository() -> Result<tempfile::TempDir, String> {
    let dir = tempfile::tempdir().map_err(|err| format!("temp dir: {err}"))?;
    let root = dir.path();
    fixture_git_ok(root, &["init", "-q"])?;
    std::fs::write(root.join(".gitignore"), "ignored.rs\n").map_err(|err| err.to_string())?;
    std::fs::write(root.join("lib.rs"), "pub fn one() {}\n").map_err(|err| err.to_string())?;
    fixture_git_ok(root, &["add", "."])?;
    Ok(dir)
}

fn starts() -> usize {
    GIT_STARTS.with(std::cell::Cell::get)
}

fn status_text(root: &Path) -> Result<String, String> {
    let bytes = ignored_status(root, None).map_err(|err| err.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[test]
fn one_run_starts_git_once_for_the_ignored_status_and_once_for_the_prefix() -> Result<(), String> {
    let dir = repository()?;
    let root = dir.path();
    std::fs::write(root.join("ignored.rs"), "").map_err(|err| err.to_string())?;
    let before = starts();
    with_one_read_per_run(|| -> Result<(), String> {
        let first = status_text(root)?;
        assert!(first.contains("!! ignored.rs"), "{first:?}");
        // The fixture changes; the run keeps the answer it started with.
        std::fs::write(root.join("new.rs"), "").map_err(|err| err.to_string())?;
        assert_eq!(status_text(root)?, first);
        assert_eq!(starts() - before, 1);
        let prefix = show_prefix(root, None).map_err(|err| err.to_string())?;
        assert_eq!(
            show_prefix(root, None).map_err(|err| err.to_string())?,
            prefix
        );
        assert_eq!(starts() - before, 2);
        Ok(())
    })?;
    // The next run reads again and sees the new file.
    let after = with_one_read_per_run(|| status_text(root))?;
    assert!(after.contains("?? new.rs"), "{after:?}");
    assert_eq!(starts() - before, 3);
    Ok(())
}

#[test]
fn without_a_run_every_ask_starts_git() -> Result<(), String> {
    let dir = repository()?;
    let root = dir.path();
    let before = starts();
    let first = status_text(root)?;
    std::fs::write(root.join("new.rs"), "").map_err(|err| err.to_string())?;
    let second = status_text(root)?;
    assert_ne!(first, second);
    assert!(second.contains("?? new.rs"), "{second:?}");
    assert_eq!(starts() - before, 2);
    Ok(())
}

#[test]
fn two_roots_in_one_run_each_get_their_own_answer() -> Result<(), String> {
    let left = repository()?;
    let right = repository()?;
    std::fs::write(right.path().join("only_right.rs"), "").map_err(|err| err.to_string())?;
    with_one_read_per_run(|| -> Result<(), String> {
        assert!(!status_text(left.path())?.contains("only_right.rs"));
        assert!(status_text(right.path())?.contains("?? only_right.rs"));
        Ok(())
    })
}

#[test]
fn a_failed_read_is_not_kept() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|err| format!("temp dir: {err}"))?;
    let root = dir.path();
    let before = starts();
    with_one_read_per_run(|| -> Result<(), String> {
        assert!(ignored_status(root, None).is_err(), "no repository yet");
        fixture_git_ok(root, &["init", "-q"])?;
        std::fs::write(root.join("new.rs"), "").map_err(|err| err.to_string())?;
        assert!(status_text(root)?.contains("?? new.rs"));
        assert_eq!(starts() - before, 2);
        Ok(())
    })
}

#[test]
fn a_worker_thread_shares_the_answers_of_the_run_that_started_it() -> Result<(), String> {
    let dir = repository()?;
    let root = dir.path().to_path_buf();
    with_one_read_per_run(|| -> Result<(), String> {
        let first = status_text(&root)?;
        std::fs::write(root.join("new.rs"), "").map_err(|err| err.to_string())?;
        let scope = current_one_run_read_scope();
        let worker_root = root.clone();
        let (shared, worker_starts) = std::thread::spawn(move || {
            let shared = with_one_run_read_scope(&scope, || status_text(&worker_root));
            (shared, starts())
        })
        .join()
        .map_err(|_panic| "worker stopped".to_string())?;
        assert_eq!(shared?, first);
        assert_eq!(worker_starts, 0);
        Ok(())
    })
}
