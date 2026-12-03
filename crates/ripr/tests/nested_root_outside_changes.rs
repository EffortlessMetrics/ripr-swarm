//! #16956: `ripr check` run from a nested crate (its own `Cargo.toml`, not a
//! workspace member) has an empty diff at that root while the repository has
//! edits elsewhere. The next action must name the root-bound command that sees
//! them instead of telling the user to edit a tracked source file.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    top: PathBuf,
}

impl Fixture {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let top = std::env::temp_dir().join(format!(
            "ripr nested-root-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        for dir in ["src", "sub/src"] {
            std::fs::create_dir_all(top.join(dir)).map_err(|e| e.to_string())?;
        }
        let manifest = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n")
        };
        let write = |path: &str, text: String| {
            std::fs::write(top.join(path), text).map_err(|e| e.to_string())
        };
        write("Cargo.toml", manifest("outer"))?;
        write(
            "sub/Cargo.toml",
            format!("{}\n[workspace]\n", manifest("inner")),
        )?;
        write(
            "src/lib.rs",
            "pub fn f(x: i32) -> i32 {\n    x\n}\n".to_string(),
        )?;
        write("sub/src/lib.rs", "pub fn g() {}\n".to_string())?;
        let fixture = Self { top };
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["commit", "-q", "-m", "init"],
        ] {
            fixture.git(args)?;
        }
        Ok(fixture)
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let status = Command::new("git")
            .args(["-c", "user.email=a@b.c", "-c", "user.name=a"])
            .args(args)
            .current_dir(&self.top)
            .status()
            .map_err(|e| e.to_string())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| format!("git {args:?} failed"))
    }

    fn edit_outer(&self) -> Result<(), String> {
        std::fs::write(
            self.top.join("src/lib.rs"),
            "pub fn f(x: i32) -> i32 {\n    x + 1\n}\n",
        )
        .map_err(|e| e.to_string())
    }

    fn check_from(&self, dir: &Path, extra: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .arg("check")
            .args(extra)
            .current_dir(dir)
            .output()
            .map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.top);
    }
}

#[test]
fn worktree_edit_outside_nested_root_is_named_with_the_root_command() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.edit_outer()?;
    let stdout = fixture.check_from(&fixture.top.join("sub"), &[])?;
    assert!(stdout.contains("`src/lib.rs`"), "{stdout}");
    assert!(stdout.contains("ripr check --root "), "{stdout}");
    // The fixture path has a space, so the printed root must stay one
    // shell argument when pasted.
    if cfg!(unix) {
        let top = std::fs::canonicalize(&fixture.top).map_err(|e| e.to_string())?;
        let quoted = format!("ripr check --root '{}'", top.display());
        assert!(stdout.contains(&quoted), "expected {quoted} in: {stdout}");
    }
    assert!(!stdout.contains("edit a tracked source file"), "{stdout}");
    // The command it names does see the edit.
    let seen = fixture.check_from(&fixture.top, &[])?;
    assert!(!seen.contains("Nothing to check"), "{seen}");
    Ok(())
}

#[test]
fn committed_change_outside_nested_root_is_named_against_the_default_base() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.git(&["checkout", "-q", "-b", "feature"])?;
    fixture.edit_outer()?;
    fixture.git(&["commit", "-q", "-am", "change"])?;
    let stdout = fixture.check_from(&fixture.top.join("sub"), &[])?;
    assert!(stdout.contains("`src/lib.rs`"), "{stdout}");
    assert!(stdout.contains("ripr check --root "), "{stdout}");
    Ok(())
}

#[test]
fn clean_repository_keeps_the_original_next_action() -> Result<(), String> {
    let fixture = Fixture::create()?;
    let stdout = fixture.check_from(&fixture.top.join("sub"), &[])?;
    assert!(stdout.contains("edit a tracked source file"), "{stdout}");
    assert!(!stdout.contains("changed elsewhere"), "{stdout}");
    Ok(())
}

#[test]
fn committed_change_outside_nested_root_is_named_under_diff_relative_config() -> Result<(), String> {
    // A user's `diff.relative = true` would make `git diff --name-only` from
    // the nested root print root-relative paths and drop the outside change.
    let fixture = Fixture::create()?;
    fixture.git(&["config", "diff.relative", "true"])?;
    fixture.git(&["checkout", "-q", "-b", "feature"])?;
    fixture.edit_outer()?;
    fixture.git(&["commit", "-q", "-am", "change"])?;
    let stdout = fixture.check_from(&fixture.top.join("sub"), &[])?;
    assert!(stdout.contains("`src/lib.rs`"), "{stdout}");
    assert!(stdout.contains("ripr check --root "), "{stdout}");
    Ok(())
}
