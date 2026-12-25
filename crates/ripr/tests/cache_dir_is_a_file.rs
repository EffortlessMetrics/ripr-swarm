//! `RIPR_CACHE_DIR` naming a file is said once, in words (#20604). The run
//! used to advise git-ignoring a dozen paths under the file, then print three
//! lines, the clearest of which ended in `Not a directory (os error 20)`.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

struct ScratchDir(PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

const DIFF: &str = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn f(a: i32) -> i32 {\n-    a + 2\n+    a + 1\n }\n";

/// A one-file Rust package in a fresh git repository, with a regular file
/// `cachefile` at its root and a diff next to it.
fn project(name: &str) -> Result<(ScratchDir, PathBuf), String> {
    let dir = std::env::temp_dir().join(format!("ripr-cache-file-{}-{name}", std::process::id()));
    let guard = ScratchDir(dir.clone());
    std::fs::create_dir_all(dir.join("src")).map_err(|error| format!("create dir: {error}"))?;
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"c3\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("src/lib.rs", "pub fn f(a: i32) -> i32 {\n    a + 1\n}\n"),
        ("cachefile", "not a directory\n"),
        ("change.diff", DIFF),
    ] {
        std::fs::write(dir.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let init = Command::new("git")
        .current_dir(&dir)
        .args(["init", "-q", "."])
        .output()
        .map_err(|error| format!("spawn git: {error}"))?;
    if !init.status.success() {
        return Err(String::from_utf8_lossy(&init.stderr).into_owned());
    }
    Ok((guard, dir))
}

fn ripr(dir: &PathBuf, args: &[&str]) -> Result<(Option<i32>, String, String), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(dir)
        .env("RIPR_CACHE_DIR", dir.join("cachefile"))
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

#[test]
fn check_says_once_that_the_cache_location_is_a_file() -> Result<(), String> {
    let (_guard, dir) = project("check")?;
    let (code, stdout, stderr) = ripr(&dir, &["check", "--root", ".", "--diff", "change.diff"])?;
    assert_eq!(
        code,
        Some(0),
        "the result is still produced; stderr {stderr}"
    );
    assert!(!stdout.is_empty(), "stderr {stderr}");
    assert_eq!(
        stderr
            .matches("is a file, not a directory, so nothing was cached")
            .count(),
        1,
        "stderr {stderr}"
    );
    assert!(
        stderr.contains("Point RIPR_CACHE_DIR at a directory"),
        "stderr {stderr}"
    );
    // No git-ignore advice for paths that can never exist under a file.
    assert!(!stderr.contains("cachefile/repo-"), "stderr {stderr}");
    assert!(!stderr.contains("os error"), "stderr {stderr}");
    // The per-layer "ignored" reason is not repeated by each cache layer.
    assert!(
        stderr.matches("cache dir is not a directory").count() <= 1,
        "stderr {stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("cachefile"))
            .ok()
            .as_deref(),
        Some("not a directory\n"),
        "the file is left alone"
    );
    Ok(())
}

#[test]
fn doctor_does_not_advise_ignoring_paths_under_the_file() -> Result<(), String> {
    let (_guard, dir) = project("doctor")?;
    let (_code, stdout, stderr) = ripr(&dir, &["doctor", "--root", "."])?;
    let all = format!("{stdout}{stderr}");
    assert!(!all.contains("cachefile/repo-"), "{all}");
    assert!(all.contains("is not a directory"), "{all}");
    Ok(())
}
