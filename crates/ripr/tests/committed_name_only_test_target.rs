//! #16054: `ripr check --committed` must keep a name-only `[[test]]` target
//! credited when `cargo metadata` drops it because a worktree-only alternate
//! layout exists.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const WORKSPACE_TOML: &str = "[workspace]\nmembers = [\"pkg\"]\nresolver = \"2\"\n";
const PKG_TOML: &str = "[package]
name = \"pkg\"
version = \"0.1.0\"
edition = \"2021\"
autotests = false

[[test]]
name = \"smoke\"
";
const LIB_OLD: &str = "pub fn bulk(price: u32) -> u32 {
    if price > 100 {
        price - 10
    } else {
        price
    }
}
";
const LIB_NEW: &str = "pub fn bulk(price: u32) -> u32 {
    if price >= 100 {
        price - 10
    } else {
        price
    }
}
";
const SMOKE_TEST: &str = "use pkg::bulk;

#[test]
fn smoke() {
    assert_eq!(bulk(100), 90);
}
";

const NO_PATH: &str = "1 no test path";
const NOTICED: &str = "1 appear noticed by tests";

struct Repo(PathBuf);

/// The worktree-only `tests/smoke/main.rs` that makes `cargo metadata` drop
/// the committed `smoke` target.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Alternate {
    None,
    Staged,
    Untracked,
}

impl Repo {
    fn create(alternate_layout: Alternate) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-committed-name-only-16054-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let repo = Self(root);
        repo.write(".gitignore", "/target/\n")?;
        repo.write("Cargo.toml", WORKSPACE_TOML)?;
        repo.write("pkg/Cargo.toml", PKG_TOML)?;
        repo.write("pkg/src/lib.rs", LIB_OLD)?;
        repo.write("pkg/tests/smoke.rs", SMOKE_TEST)?;
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        repo.write("pkg/src/lib.rs", LIB_NEW)?;
        repo.git(&["commit", "-qam", "predicate"])?;
        if alternate_layout != Alternate::None {
            repo.write(
                "pkg/tests/smoke/main.rs",
                "use pkg::bulk;\n\n#[test]\nfn smoke_dir() {\n    assert_eq!(bulk(100), 90);\n}\n",
            )?;
        }
        if alternate_layout == Alternate::Staged {
            repo.git(&["add", "pkg/tests/smoke/main.rs"])?;
        }
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn committed_check(&self) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--committed", "--base", "HEAD~1"])
            .output()
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn committed_check_credits_smoke_when_alternate_layout_is_staged() -> Result<(), String> {
    let repo = Repo::create(Alternate::Staged)?;
    let check = repo.committed_check()?;
    if check.contains(NO_PATH) {
        return Err(format!(
            "staged tests/smoke/main.rs must not drop the committed smoke target:\n{check}"
        ));
    }
    if !check.contains(NOTICED) {
        return Err(format!(
            "smoke must notice the bulk predicate change:\n{check}"
        ));
    }
    Ok(())
}

#[test]
fn committed_check_credits_smoke_when_alternate_layout_is_untracked() -> Result<(), String> {
    let repo = Repo::create(Alternate::Untracked)?;
    let check = repo.committed_check()?;
    if check.contains(NO_PATH) || !check.contains(NOTICED) {
        return Err(format!(
            "untracked tests/smoke/main.rs must not drop the committed smoke target:\n{check}"
        ));
    }
    Ok(())
}

#[test]
fn committed_check_control_without_staged_alternate_layout() -> Result<(), String> {
    let repo = Repo::create(Alternate::None)?;
    let check = repo.committed_check()?;
    if check.contains(NO_PATH) {
        return Err(format!("control must keep a test path:\n{check}"));
    }
    if !check.contains(NOTICED) {
        return Err(format!(
            "control must notice the predicate change:\n{check}"
        ));
    }
    Ok(())
}
