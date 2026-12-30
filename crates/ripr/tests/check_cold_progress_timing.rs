//! Cold-run progress and verbose timing for large workspace preparation (#21570).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const MANIFEST: &str = "[package]\nname = \"many\"\nversion = \"0.0.0\"\nedition = \"2021\"\n";
const LIB_HEADER: &str = "pub fn marker() -> i32 { 0 }\n";
const CHANGE_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub fn marker() -> i32 { 0 }\n+pub fn marker() -> i32 { 1 }\n";

fn completed_after_line_count(stderr: &str) -> usize {
    stderr
        .lines()
        .filter(|line| line.contains(" completed after ") && line.starts_with("ripr: timing ["))
        .count()
}

fn timing_phase_sum_ms(stderr: &str) -> Result<(u64, u64), String> {
    let mut phase_sum = 0u64;
    let mut completed_total = None;
    for line in stderr.lines() {
        if !line.starts_with("ripr: timing [") {
            continue;
        }
        if let Some(marker) = line.find(" took ") {
            let suffix = &line[marker + " took ".len()..];
            let ms_text = suffix
                .strip_suffix(" ms")
                .ok_or_else(|| format!("parse phase duration: {line}"))?;
            phase_sum = phase_sum.saturating_add(
                ms_text
                    .parse::<u64>()
                    .map_err(|error| format!("parse phase ms: {line}: {error}"))?,
            );
        } else if let Some(marker) = line.find(" completed after ") {
            let suffix = &line[marker + " completed after ".len()..];
            let ms_text = suffix
                .strip_suffix(" ms total")
                .ok_or_else(|| format!("parse completed total: {line}"))?;
            completed_total = Some(
                ms_text
                    .parse::<u64>()
                    .map_err(|error| format!("parse completed ms: {line}: {error}"))?,
            );
        }
    }
    let Some(total_ms) = completed_total else {
        return Err("missing completed-after timing line".to_string());
    };
    if phase_sum > total_ms {
        return Err(format!(
            "phase sum {phase_sum} ms exceeds completed total {total_ms} ms"
        ));
    }
    Ok((phase_sum, total_ms))
}

fn write_many_crate(root: &Path, file_count: usize) -> Result<(), String> {
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(root.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    fs::write(root.join("src/lib.rs"), LIB_HEADER).map_err(|error| error.to_string())?;
    for index in 0..file_count {
        let path = root.join(format!("src/file_{index:04}.rs"));
        fs::write(path, format!("pub fn f_{index}() -> i32 {{ {index} }}\n"))
            .map_err(|error| error.to_string())?;
    }
    fs::write(root.join("change.diff"), CHANGE_DIFF).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn verbose_json_enables_workspace_prep_progress_without_stdout_noise() -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-check-cold-progress-{nonce}-{}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    write_many_crate(&root, 600)?;
    let cache = root.join("cache");
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "check",
            "--root",
            root.to_str().ok_or("root path")?,
            "--diff",
            root.join("change.diff").to_str().ok_or("diff path")?,
            "--format",
            "json",
            "--verbose",
        ])
        .env("RIPR_CACHE_DIR", &cache)
        .output()
        .map_err(|error| format!("run check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!("check failed: {}\n{stderr}", output.status));
    }
    assert!(
        stderr.contains("ripr progress: preparing_workspace"),
        "expected preparing_workspace progress on stderr: {stderr}"
    );
    assert!(
        stderr.contains("processed_"),
        "expected indexed-file units on stderr: {stderr}"
    );
    assert!(
        stderr.contains("ripr: timing [diff] preparing_workspace took "),
        "expected preparing_workspace timing: {stderr}"
    );
    assert!(
        stderr.contains("ripr: timing [diff] completed after "),
        "expected completed timing: {stderr}"
    );
    let (phase_sum, completed_total) = timing_phase_sum_ms(&stderr)?;
    assert_eq!(
        completed_after_line_count(&stderr),
        1,
        "expected exactly one completed-after line: {stderr}"
    );
    assert!(
        phase_sum > 0 && completed_total >= phase_sum,
        "timed phases must sum within completed total (sum={phase_sum}, total={completed_total})"
    );
    assert!(
        output.stdout.starts_with(b"{"),
        "stdout must remain JSON only: {:?}",
        String::from_utf8_lossy(&output.stdout)
    );
    Ok(())
}

#[test]
fn verbose_diff_emits_one_completed_total_line() -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-check-verbose-single-total-{nonce}-{}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    write_many_crate(&root, 8)?;
    let cache = root.join("cache");
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "check",
            "--root",
            root.to_str().ok_or("root path")?,
            "--diff",
            root.join("change.diff").to_str().ok_or("diff path")?,
            "--verbose",
        ])
        .env("RIPR_CACHE_DIR", &cache)
        .output()
        .map_err(|error| format!("run check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!("check failed: {}\n{stderr}", output.status));
    }
    assert_eq!(
        completed_after_line_count(&stderr),
        1,
        "expected exactly one completed-after line: {stderr}"
    );
    timing_phase_sum_ms(&stderr)?;
    Ok(())
}

#[test]
fn small_workspace_stays_quiet_without_verbose_or_progress() -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-check-small-quiet-{nonce}-{}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    write_many_crate(&root, 3)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "check",
            "--root",
            root.to_str().ok_or("root path")?,
            "--diff",
            root.join("change.diff").to_str().ok_or("diff path")?,
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| format!("run check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!("check failed: {}\n{stderr}", output.status));
    }
    assert!(
        !stderr.contains("ripr progress:"),
        "small json run should stay quiet: {stderr}"
    );
    assert!(
        !stderr.contains("ripr: timing"),
        "small json run should not print timing without -v: {stderr}"
    );
    Ok(())
}

#[test]
fn large_json_without_verbose_discloses_workspace_index_on_stderr() -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-check-large-json-quiet-{nonce}-{}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    write_many_crate(&root, 600)?;
    let cache = root.join("cache");
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "check",
            "--root",
            root.to_str().ok_or("root path")?,
            "--diff",
            root.join("change.diff").to_str().ok_or("diff path")?,
            "--format",
            "json",
        ])
        .env("RIPR_CACHE_DIR", &cache)
        .output()
        .map_err(|error| format!("run check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!("check failed: {}\n{stderr}", output.status));
    }
    assert!(
        stderr.contains("ripr: preparing workspace index"),
        "large cold json run should disclose indexing on stderr: {stderr}"
    );
    assert!(
        output.stdout.starts_with(b"{"),
        "stdout must remain JSON only"
    );
    Ok(())
}

#[test]
fn large_json_with_quiet_suppresses_workspace_index_disclosure() -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-check-large-json-flag-quiet-{nonce}-{}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    write_many_crate(&root, 600)?;
    let cache = root.join("cache");
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "check",
            "--root",
            root.to_str().ok_or("root path")?,
            "--diff",
            root.join("change.diff").to_str().ok_or("diff path")?,
            "--format",
            "json",
            "--quiet",
        ])
        .env("RIPR_CACHE_DIR", &cache)
        .output()
        .map_err(|error| format!("run check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!("check failed: {}\n{stderr}", output.status));
    }
    assert!(
        !stderr.contains("ripr: preparing workspace index"),
        "--quiet should suppress voluntary index disclosure: {stderr}"
    );
    assert!(
        !stderr.contains("ripr progress:"),
        "--quiet should suppress progress lines: {stderr}"
    );
    Ok(())
}

#[test]
fn quiet_verbose_json_keeps_end_to_end_timing_without_progress_lines() -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-check-quiet-verbose-timing-{nonce}-{}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    write_many_crate(&root, 600)?;
    let cache = root.join("cache");
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "check",
            "--root",
            root.to_str().ok_or("root path")?,
            "--diff",
            root.join("change.diff").to_str().ok_or("diff path")?,
            "--format",
            "json",
            "--quiet",
            "--verbose",
        ])
        .env("RIPR_CACHE_DIR", &cache)
        .output()
        .map_err(|error| format!("run check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!("check failed: {}\n{stderr}", output.status));
    }
    assert!(
        !stderr.contains("ripr progress:"),
        "--quiet should suppress progress stream even with -v: {stderr}"
    );
    assert!(
        stderr.contains("ripr: timing [diff] completed after "),
        "expected end-to-end timing with --quiet -v: {stderr}"
    );
    timing_phase_sum_ms(&stderr)?;
    Ok(())
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new("git")
        .current_dir(root)
        .args(args)
        .status()
        .map_err(|error| format!("run git {args:?}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("git {args:?} exited with {status}"))
    }
}

fn init_two_commit_repo(root: &Path) -> Result<(), String> {
    write_many_crate(root, 8)?;
    git(root, &["init", "-b", "main"])?;
    git(root, &["config", "user.email", "t@example.com"])?;
    git(root, &["config", "user.name", "t"])?;
    git(root, &["add", "."])?;
    git(root, &["commit", "-m", "base"])?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn marker() -> i32 { 1 }\n",
    )
    .map_err(|error| error.to_string())?;
    git(root, &["add", "src/lib.rs"])?;
    git(root, &["commit", "-m", "change predicate"])?;
    Ok(())
}

#[test]
fn quiet_env_beats_piped_git_base_progress_on_json() -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-check-quiet-git-base-{nonce}-{}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    init_two_commit_repo(&root)?;
    let cache = root.join("cache");
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "check",
            "--root",
            root.to_str().ok_or("root path")?,
            "--base",
            "HEAD~1",
            "--format",
            "json",
            "--verbose",
        ])
        .env("RIPR_QUIET", "1")
        .env("RIPR_CACHE_DIR", &cache)
        .output()
        .map_err(|error| format!("run check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!("check failed: {}\n{stderr}", output.status));
    }
    assert!(
        !stderr.contains("ripr progress:"),
        "RIPR_QUIET must silence piped git-base progress: {stderr}"
    );
    Ok(())
}

#[test]
fn last_commit_fallback_verbose_emits_one_completed_total() -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-check-last-commit-timing-{nonce}-{}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    init_two_commit_repo(&root)?;
    let cache = root.join("cache");
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "check",
            "--root",
            root.to_str().ok_or("root path")?,
            "--verbose",
        ])
        .env("RIPR_CACHE_DIR", &cache)
        .output()
        .map_err(|error| format!("run check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!("check failed: {}\n{stderr}", output.status));
    }
    assert_eq!(
        completed_after_line_count(&stderr),
        1,
        "last-commit retry must leave one completed-after total: {stderr}"
    );
    timing_phase_sum_ms(&stderr)?;
    Ok(())
}

#[test]
fn repo_exposure_json_verbose_reports_completed_timing_total() -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-check-repo-exposure-timing-{nonce}-{}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    write_many_crate(&root, 12)?;
    let cache = root.join("cache");
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "check",
            "--root",
            root.to_str().ok_or("root path")?,
            "--format",
            "repo-exposure-json",
            "--verbose",
        ])
        .env("RIPR_PROGRESS", "1")
        .env("RIPR_CACHE_DIR", &cache)
        .output()
        .map_err(|error| format!("run check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!("check failed: {}\n{stderr}", output.status));
    }
    assert!(
        stderr.contains("ripr progress: completed [repo]"),
        "expected completed progress on repo exposure route: {stderr}"
    );
    assert!(
        stderr.contains("ripr: timing [repo] completed after "),
        "expected completed timing total on repo exposure route: {stderr}"
    );
    assert_eq!(
        completed_after_line_count(&stderr),
        1,
        "repo exposure route must emit one completed-after total: {stderr}"
    );
    Ok(())
}
