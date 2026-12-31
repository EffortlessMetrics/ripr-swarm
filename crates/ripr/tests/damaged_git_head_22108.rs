//! #22108: damaged `.git` metadata must not read as "outside Git" on the public check path.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_parent_outside_any_work_tree() -> Result<PathBuf, String> {
    let inside_repository = |dir: &Path| {
        Command::new("git")
            .current_dir(dir)
            .args(["rev-parse", "--is-inside-work-tree"])
            .output()
            .is_ok_and(|output| output.status.success())
    };
    for candidate in [
        Some(std::env::temp_dir()),
        std::env::var_os("RUNNER_TEMP").map(PathBuf::from),
        std::env::var_os("LOCALAPPDATA").map(|local| PathBuf::from(local).join("Temp")),
        Some(PathBuf::from("/tmp")),
    ]
    .into_iter()
    .flatten()
    {
        if candidate.is_dir() && !inside_repository(&candidate) {
            return Ok(candidate);
        }
    }
    Err("no temp directory outside a Git work tree".to_string())
}

fn scratch(label: &str) -> Result<Scratch, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = temp_parent_outside_any_work_tree()?.join(format!(
        "ripr-damaged-git-22108-{label}-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(Scratch(root))
}

fn write_minimal_crate(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"damaged-git-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "pub const X: u32 = 1;\n")
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn refuse_message(root: &Path) -> Result<String, String> {
    match check_workspace(CheckInput {
        root: root.to_path_buf(),
        base: Some("HEAD".to_string()),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        ..CheckInput::default()
    }) {
        Err(message) => Ok(message),
        Ok(_) => Err("expected check_workspace to refuse".to_string()),
    }
}

#[test]
fn plain_directory_outside_git_names_work_tree_not_damaged_marker() -> Result<(), String> {
    let scratch = scratch("outside")?;
    write_minimal_crate(scratch.0.as_path())?;
    let message = refuse_message(scratch.0.as_path())?;
    assert!(message.contains("not inside a Git work tree"), "{message}");
    assert!(
        !message.contains("repository marker is present"),
        "{message}"
    );
    Ok(())
}

#[test]
fn damaged_head_names_unreadable_repository_not_outside_git() -> Result<(), String> {
    let scratch = scratch("damaged-head")?;
    write_minimal_crate(scratch.0.as_path())?;
    let root = scratch.0.as_path();
    fixture_git_ok(root, &["init", "-q"])?;
    fixture_git_ok(root, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    std::fs::write(root.join(".git/HEAD"), "garbage\n").map_err(|e| e.to_string())?;
    let message = refuse_message(root)?;
    assert!(
        message.contains("repository marker is present"),
        "{message}"
    );
    assert!(!message.contains("not inside a Git work tree"), "{message}");
    Ok(())
}

#[test]
fn dangling_gitfile_names_gitdir_not_outside_git() -> Result<(), String> {
    let scratch = scratch("gitfile")?;
    write_minimal_crate(scratch.0.as_path())?;
    let root = scratch.0.as_path();
    std::fs::write(root.join(".git"), "gitdir: /no/such/worktree-admin\n")
        .map_err(|e| e.to_string())?;
    let message = refuse_message(root)?;
    assert!(message.contains("gitdir"), "{message}");
    assert!(!message.contains("not inside a Git work tree"), "{message}");
    Ok(())
}

#[test]
fn healthy_repository_check_succeeds() -> Result<(), String> {
    let scratch = scratch("healthy")?;
    write_minimal_crate(scratch.0.as_path())?;
    let root = scratch.0.as_path();
    fixture_git_ok(root, &["init", "-q"])?;
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=RIPR Test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "base",
        ],
    )?;
    check_workspace(CheckInput {
        root: root.to_path_buf(),
        base: Some("HEAD".to_string()),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    Ok(())
}
