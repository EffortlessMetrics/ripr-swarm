//! `ripr check --root <package>` inside a larger Cargo workspace (#20826). The
//! tests of the other packages were not read, so the run must not say there
//! are none, and must say which root reads them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const MEMBER: &str = "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n";
const NOT_A_MEMBER: &str = "[workspace]\nmembers = [\"crates/e2e\"]\nresolver = \"2\"\n";
const FIRST_TEST: &str = "write a first Rust test for `fee`";
const NO_TESTS: &str = "ripr found no Rust tests";

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{parent:?}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("{path:?}: {error}"))
}

/// `crates/core` holds `fee`, edited in the worktree; the only test that calls
/// it is in `crates/e2e`.
fn workspace(manifest: &str) -> Result<Workspace, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-member-root-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let workspace = Workspace(root.clone());
    let core = "[package]\nname = \"core-x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    let e2e = "[package]\nname = \"e2e-x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\ncore-x = { path = \"../core\" }\n";
    let fee = "pub fn fee(t: u32) -> u32 {\n    if t > 100 { 0 } else { 5 }\n}\n";
    write(&root, "Cargo.toml", manifest)?;
    write(&root, ".gitignore", "target/\n")?;
    write(&root, "crates/core/Cargo.toml", core)?;
    write(&root, "crates/core/src/lib.rs", fee)?;
    write(&root, "crates/e2e/Cargo.toml", e2e)?;
    write(&root, "crates/e2e/src/lib.rs", "")?;
    write(
        &root,
        "crates/e2e/tests/t.rs",
        "#[test]\nfn t() {\n    assert_eq!(core_x::fee(500), 0);\n}\n",
    )?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(
        &root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-qm",
            "base",
        ],
    )?;
    write(
        &root,
        "crates/core/src/lib.rs",
        &fee.replace("> 100", ">= 100"),
    )?;
    Ok(workspace)
}

/// Stdout of a successful `ripr check`, with wrapped lines joined.
fn check(workspace: &Workspace, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&workspace.0)
        .arg("check")
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr check {args:?}: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(format!(
            "check {args:?}: {:?}\n{stdout}\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(stdout.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[test]
fn a_member_root_names_the_workspace_instead_of_asking_for_a_first_test() -> Result<(), String> {
    let workspace = workspace(MEMBER)?;
    let human = check(&workspace, &["--root", "crates/core"])?;
    assert!(!human.contains(NO_TESTS), "{human}");
    assert!(!human.contains(FIRST_TEST), "{human}");
    let next = "Next step: ripr read only this package, and no test in it reaches this change.";
    assert!(human.contains(next), "{human}");
    // The closing note names the root to pass; following it finds the test.
    let named = human
        .split_once("rerun with `--root ")
        .filter(|(before, _)| before.ends_with("to read them all, "))
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(named, _)| named.trim_matches(['\'', '"']))
        .ok_or_else(|| format!("no workspace named: {human}"))?;
    let resolved = |path: &Path| std::fs::canonicalize(path).map_err(|error| error.to_string());
    assert_eq!(resolved(Path::new(named))?, resolved(&workspace.0)?);
    let whole = check(&workspace, &["--root", named])?;
    assert!(whole.contains("crates/e2e/tests/t.rs"), "{whole}");
    assert!(!whole.contains("read one package"), "{whole}");
    // Readers of the JSON get the same next step.
    let json = check(&workspace, &["--root", "crates/core", "--format", "json"])?;
    assert!(json.contains("ripr read only this package"), "{json}");
    Ok(())
}

#[test]
fn a_package_the_workspace_does_not_list_still_gets_a_first_test() -> Result<(), String> {
    let workspace = workspace(NOT_A_MEMBER)?;
    let human = check(&workspace, &["--root", "crates/core"])?;
    assert!(human.contains(NO_TESTS), "{human}");
    assert!(human.contains(FIRST_TEST), "{human}");
    assert!(!human.contains("read one package"), "{human}");
    Ok(())
}
