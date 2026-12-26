//! `ripr config validate` without `--root` validates the `ripr.toml` that
//! `ripr check` and `ripr config show` load from the same directory
//! (#20508). From a workspace subdirectory that is the workspace root's
//! file, not a closer one analysis skips. A typed `--root` is kept as given.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct ScratchDir(PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn ripr(dir: &Path, args: &[&str]) -> Result<Run, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))?;
    Ok(Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A one-package Cargo workspace with a `src/` member directory.
fn workspace(tag: &str) -> Result<(ScratchDir, PathBuf), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-config-validate-root-{tag}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = ScratchDir(root.clone());
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create src: {error}"))?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), "pub fn f() {}\n")?;
    Ok((guard, root))
}

#[test]
fn validate_from_a_subdirectory_checks_the_file_analysis_loads() -> Result<(), String> {
    let (_guard, root) = workspace("valid")?;
    write(&root.join("ripr.toml"), "[analysis]\nmode = \"ready\"\n")?;
    write(&root.join("src/ripr.toml"), "[analysis]\nmode = \"fast\"\n")?;
    let src = root.join("src");

    let validate = ripr(&src, &["config", "validate"])?;
    assert_eq!(validate.code, Some(0), "{}", validate.stderr);
    let show = ripr(&src, &["config", "show", "--json"])?;
    assert_eq!(show.code, Some(0), "{}", show.stderr);
    let doc: serde_json::Value =
        serde_json::from_str(&show.stdout).map_err(|error| format!("show json: {error}"))?;
    let loaded = doc["source"]["path"]
        .as_str()
        .ok_or_else(|| format!("config show names no source file: {doc}"))?;
    assert_eq!(doc["analysis"]["mode"], "ready", "{doc}");
    assert_eq!(
        validate.stdout.trim_end(),
        format!("✓ ripr.toml valid ({loaded})"),
        "validate must name the file config show loads"
    );
    // The same disclosure config show and check print.
    assert!(
        validate.stderr.contains("resolved workspace root"),
        "{}",
        validate.stderr
    );
    Ok(())
}

#[test]
fn a_broken_closer_file_analysis_skips_does_not_fail_validate() -> Result<(), String> {
    let (_guard, root) = workspace("closer-broken")?;
    write(&root.join("src/ripr.toml"), "bogus = [\n")?;
    let src = root.join("src");

    let validate = ripr(&src, &["config", "validate"])?;
    assert_eq!(validate.code, Some(0), "{}", validate.stderr);
    assert!(
        validate.stdout.contains("no ripr.toml found"),
        "{}",
        validate.stdout
    );
    // The skipped closer file is named, so it is not validated in silence.
    assert!(validate.stderr.contains("ripr.toml"), "{}", validate.stderr);
    Ok(())
}

#[test]
fn a_broken_workspace_root_file_fails_validate_from_a_subdirectory() -> Result<(), String> {
    let (_guard, root) = workspace("root-broken")?;
    write(
        &root.join("ripr.toml"),
        "[analysis]\nmode = \"not-a-mode\"\n",
    )?;
    write(&root.join("src/ripr.toml"), "[analysis]\nmode = \"fast\"\n")?;

    let validate = ripr(&root.join("src"), &["config", "validate"])?;
    assert_eq!(validate.code, Some(2), "{}", validate.stdout);
    assert!(
        validate.stderr.contains("not-a-mode"),
        "{}",
        validate.stderr
    );
    Ok(())
}

#[test]
fn a_typed_root_is_validated_as_given() -> Result<(), String> {
    let (_guard, root) = workspace("typed")?;
    write(&root.join("ripr.toml"), "[analysis]\nmode = \"ready\"\n")?;
    write(
        &root.join("src/ripr.toml"),
        "[analysis]\nmode = \"not-a-mode\"\n",
    )?;

    let validate = ripr(&root.join("src"), &["config", "validate", "--root", "."])?;
    assert_eq!(validate.code, Some(2), "{}", validate.stdout);
    assert!(
        validate.stderr.contains("not-a-mode"),
        "{}",
        validate.stderr
    );
    assert!(
        !validate.stderr.contains("resolved workspace root"),
        "{}",
        validate.stderr
    );
    Ok(())
}
