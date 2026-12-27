//! #21828: `ripr check --committed` reads an `include!`d file that is not
//! `.rs` at `HEAD`, so an uncommitted edit to it leaves the verdict alone.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const LIB_OLD: &str = "pub fn scale(n: u32) -> u32 { n * 3 }\n";
const LIB_NEW: &str = "pub fn scale(n: u32) -> u32 { n * 5 }\n";
const PINNED: &str =
    "include!(\"tw.in\");\n#[test]\nfn pins_scale() { assert_eq!(fx::scale(2), 10); }\n";
const THROUGH_FRAGMENT: &str =
    "include!(\"tw.in\");\nuse fx::*;\n#[test]\nfn scale_works() { assert_eq!(helper(), 10); }\n";
const INERT: &str = "pub fn helper() -> u32 { 1 }\n";
const CALLS_OWNER: &str = "pub fn helper() -> u32 { fx::scale(2) }\n";
/// The fragment replaces the test's `assert_eq!` with nothing.
const SHADOWS_ASSERT: &str = "macro_rules! assert_eq { ($($t:tt)*) => {}; }\n";

struct Repo(PathBuf);

impl Repo {
    /// `test` in `tests/t.rs` and `fragment` in `tests/tw.in` are committed
    /// first; the last commit changes the owner.
    fn create(test: &str, fragment: &str) -> Result<Self, String> {
        Self::create_beside("", test, fragment)
    }

    /// [`Self::create`] with `callers` beside the owner in `src/lib.rs`.
    fn create_beside(callers: &str, test: &str, fragment: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-committed-include-21828-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let repo = Self(root);
        repo.write("Cargo.toml", MANIFEST)?;
        repo.write("README.md", "fx\n")?;
        repo.write("src/lib.rs", &format!("{LIB_OLD}{callers}"))?;
        repo.write("tests/t.rs", test)?;
        repo.write("tests/tw.in", fragment)?;
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["config", "core.autocrlf", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        repo.write("src/lib.rs", &format!("{LIB_NEW}{callers}"))?;
        repo.git(&["commit", "-qam", "scale"])?;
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

    /// The classification of the one finding.
    fn class(&self, source: &str) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", source, "--base", "HEAD~1", "--json"])
            .output()
            .map_err(|error| error.to_string())?;
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("{error}: {}", String::from_utf8_lossy(&output.stderr)))?;
        let classes: Vec<&str> = report["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|finding| finding["classification"].as_str())
            .collect();
        match classes.as_slice() {
            [class] => Ok((*class).to_string()),
            other => Err(format!("expected one finding, read {other:?}")),
        }
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn assert_class(repo: &Repo, source: &str, class: &str, case: &str) -> Result<(), String> {
    let read = repo.class(source)?;
    if read == class {
        Ok(())
    } else {
        Err(format!("{case}: expected {class}, read {read}"))
    }
}

#[test]
fn an_uncommitted_macro_in_a_fragment_does_not_take_the_committed_credit() -> Result<(), String> {
    let repo = Repo::create(PINNED, INERT)?;
    assert_class(&repo, "--committed", "exposed", "clean tree")?;
    repo.write("tests/tw.in", SHADOWS_ASSERT)?;
    assert_class(&repo, "--committed", "exposed", "edited fragment")?;
    // Control: the working tree's own reading does see the edit.
    assert_class(&repo, "--worktree", "weakly_exposed", "worktree reading")
}

#[test]
fn an_uncommitted_fragment_does_not_earn_credit_head_does_not_hold() -> Result<(), String> {
    let repo = Repo::create(PINNED, SHADOWS_ASSERT)?;
    assert_class(&repo, "--committed", "weakly_exposed", "clean tree")?;
    repo.write("tests/tw.in", INERT)?;
    assert_class(&repo, "--committed", "weakly_exposed", "edited fragment")?;
    repo.git(&["add", "tests/tw.in"])?;
    assert_class(&repo, "--committed", "weakly_exposed", "staged fragment")?;
    assert_class(&repo, "--worktree", "exposed", "worktree reading")
}

#[test]
fn a_call_the_committed_fragment_makes_is_still_seen() -> Result<(), String> {
    let repo = Repo::create(THROUGH_FRAGMENT, CALLS_OWNER)?;
    assert_class(&repo, "--committed", "weakly_exposed", "clean tree")?;
    repo.write("tests/tw.in", INERT)?;
    assert_class(&repo, "--committed", "weakly_exposed", "edited fragment")?;

    let repo = Repo::create(THROUGH_FRAGMENT, INERT)?;
    assert_class(
        &repo,
        "--committed",
        "no_static_path",
        "clean inert fragment",
    )?;
    repo.write("tests/tw.in", CALLS_OWNER)?;
    assert_class(
        &repo,
        "--committed",
        "no_static_path",
        "edited inert fragment",
    )
}

#[test]
fn an_untracked_fragment_is_refused_not_read() -> Result<(), String> {
    for test in [PINNED, THROUGH_FRAGMENT] {
        let repo = Repo::create(test, INERT)?;
        repo.git(&["rm", "-q", "--cached", "tests/tw.in"])?;
        repo.git(&[
            "commit",
            "-q",
            "--amend",
            "-m",
            "scale without the fragment",
        ])?;
        // `HEAD` names a file it does not hold: neither credit nor a definite
        // absence of a path follows from the untracked text.
        assert_class(&repo, "--committed", "weakly_exposed", "untracked fragment")?;
    }
    Ok(())
}

/// #21356 reads an owner whose callers no test runs as having no path.
/// A refused fragment may be what runs such a caller.
#[test]
fn a_refused_fragment_may_run_the_only_caller() -> Result<(), String> {
    let caller = "pub fn twice(n: u32) -> u32 { scale(n) * 2 }\n";
    let repo = Repo::create_beside(caller, THROUGH_FRAGMENT, INERT)?;
    assert_class(&repo, "--committed", "no_static_path", "committed fragment")?;
    repo.git(&["rm", "-q", "--cached", "tests/tw.in"])?;
    repo.git(&["commit", "-q", "--amend", "-m", "scale, no fragment"])?;
    assert_class(&repo, "--committed", "weakly_exposed", "refused fragment")
}

#[test]
fn a_fragment_in_an_inline_module_is_read_at_head_too() -> Result<(), String> {
    let test = "#[macro_use]\nmod common { include!(\"tw.in\"); }\n#[test]\nfn pins_scale() { \
                assert_eq!(fx::scale(2), 10); }\n";
    let repo = Repo::create(test, SHADOWS_ASSERT)?;
    let clean = repo.class("--committed")?;
    if clean == "exposed" {
        return Err("a shadowed assertion must not credit the owner".to_string());
    }
    repo.write("tests/tw.in", INERT)?;
    assert_class(&repo, "--committed", &clean, "edited nested fragment")?;
    let repo = Repo::create(test, INERT)?;
    assert_class(&repo, "--committed", "exposed", "clean nested fragment")?;
    repo.write("tests/tw.in", SHADOWS_ASSERT)?;
    assert_class(
        &repo,
        "--committed",
        "exposed",
        "edited inert nested fragment",
    )
}

#[cfg(unix)]
#[test]
fn a_fragment_behind_a_link_is_read_at_head() -> Result<(), String> {
    let repo = Repo::create(PINNED, INERT)?;
    std::fs::remove_file(repo.0.join("tests/tw.in")).map_err(|error| error.to_string())?;
    repo.write("shared/tw.in", SHADOWS_ASSERT)?;
    std::os::unix::fs::symlink("../shared/tw.in", repo.0.join("tests/tw.in"))
        .map_err(|error| error.to_string())?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--amend", "-m", "scale and link"])?;
    let clean = repo.class("--committed")?;
    if clean == "exposed" {
        return Err("a shadowed assertion must not credit the owner".to_string());
    }
    repo.write("shared/tw.in", INERT)?;
    assert_class(&repo, "--committed", &clean, "edited link target")
}

#[test]
fn an_edited_document_changes_nothing() -> Result<(), String> {
    let repo = Repo::create(PINNED, INERT)?;
    repo.write("README.md", "edited\n")?;
    repo.write("notes.txt", "untracked\n")?;
    assert_class(&repo, "--committed", "exposed", "edited README")
}
