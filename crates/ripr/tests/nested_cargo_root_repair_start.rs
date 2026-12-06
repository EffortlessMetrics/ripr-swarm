//! A Cargo project nested below the Git top-level of another Cargo project,
//! either a workspace member or a standalone package the enclosing manifest
//! does not claim. The repair attempt refuses every root that is not the
//! exact Git top-level, so `ripr check` under the nested root withholds the
//! start and names the top-level, and bare `ripr repair` refuses before it
//! writes anything (#16428, #16498). The top-level run is the positive
//! control: the same change there still prints a start.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

const WITHHELD: &str = "no repair start offered: this root is not the exact Git top-level";

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// Git top-level `outer/` (its own Cargo package, or a workspace claiming
/// `crate`) with the Cargo package `inner` under `outer/crate`. The head
/// commit moves `inner`'s boundary, which the weak related test does not
/// pin. Returns the guard, the top-level and the nested root.
fn nested(label: &str, outer_manifest: &str) -> Result<(TempDirGuard, PathBuf, PathBuf), String> {
    let launch = std::env::temp_dir().join(format!(
        "ripr-nested-cargo-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(launch.clone());
    let top = launch.join("outer");
    let inner = top.join("crate");
    write(&top.join("Cargo.toml"), outer_manifest)?;
    write(&top.join("src/lib.rs"), "pub fn outer() {}\n")?;
    write(&top.join(".gitignore"), "target/\n")?;
    write(
        &inner.join("Cargo.toml"),
        "[package]\nname = \"inner\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    let source = |op: &str| {
        format!(
            "pub fn discount(total: u32) -> u32 {{\n    if total {op} 100 {{ total - 10 }} else {{ total }}\n}}\n"
        )
    };
    write(&inner.join("src/lib.rs"), &source(">"))?;
    write(
        &inner.join("tests/t.rs"),
        "#[test]\nfn discounts() {\n    assert!(inner::discount(200) > 0);\n}\n",
    )?;
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "core.autocrlf", "false"],
        &["config", "commit.gpgsign", "false"],
        &["config", "user.name", "fixture"],
        &["config", "user.email", "fixture@example.invalid"],
        &["add", "-A"],
        &["commit", "-q", "-m", "base"],
    ] {
        fixture_git_ok(&top, args)?;
    }
    write(&inner.join("src/lib.rs"), &source(">="))?;
    fixture_git_ok(&top, &["commit", "-q", "-am", "head"])?;
    Ok((guard, top, inner))
}

const STANDALONE: &str = "[package]\nname = \"outer\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const WORKSPACE: &str = "[package]\nname = \"outer\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nmembers = [\"crate\"]\n";

fn ripr(cwd: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(cwd)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))
}

fn check(top: &Path, root: &Path) -> Result<String, String> {
    let output = ripr(
        top,
        &[
            "check",
            "--base",
            "HEAD~1",
            "--root",
            &root.to_string_lossy(),
        ],
    )?;
    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn printed_start(text: &str) -> bool {
    text.lines()
        .any(|line| line.trim_start().starts_with("ripr repair "))
}

/// Positive control: from the Git top-level the same change prints a start,
/// so the withheld start below is about the root, not the fixture.
#[test]
fn check_at_the_git_top_level_prints_the_nested_change_start() -> Result<(), String> {
    for (label, manifest) in [("top-standalone", STANDALONE), ("top-member", WORKSPACE)] {
        let (_guard, top, _inner) = nested(label, manifest)?;
        let text = check(&top, &top)?;
        if !printed_start(&text) || text.contains(WITHHELD) {
            return Err(format!("{label}: top-level check lost its start:\n{text}"));
        }
    }
    Ok(())
}

/// #16428 (standalone) and #16498 (workspace member): the nested root names
/// the top-level instead of printing a start the attempt would refuse.
#[test]
fn check_at_a_nested_cargo_root_withholds_the_start_and_names_the_top_level() -> Result<(), String>
{
    for (label, manifest) in [("standalone", STANDALONE), ("member", WORKSPACE)] {
        let (_guard, top, inner) = nested(label, manifest)?;
        let text = check(&top, &inner)?;
        if printed_start(&text) {
            return Err(format!(
                "{label}: nested check printed a start the attempt refuses:\n{text}"
            ));
        }
        let top = std::fs::canonicalize(&top).map_err(|error| format!("canonicalize: {error}"))?;
        let named = format!("{WITHHELD} ({})", top.display());
        if !text.contains(&named) {
            return Err(format!(
                "{label}: nested check must name the top-level `{named}`:\n{text}"
            ));
        }
    }
    Ok(())
}

/// Bare `ripr repair` under either nested root refuses with the typed
/// `subdirectory_root` code and writes nothing under that root.
#[test]
fn bare_repair_at_a_nested_cargo_root_refuses_before_writing() -> Result<(), String> {
    for (label, manifest) in [("bare-standalone", STANDALONE), ("bare-member", WORKSPACE)] {
        let (_guard, _top, inner) = nested(label, manifest)?;
        let output = ripr(
            &inner,
            &["repair", "--root", &inner.to_string_lossy(), "--json"],
        )?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if output.status.code() != Some(3) || !stdout.contains("\"code\": \"subdirectory_root\"") {
            return Err(format!(
                "{label}: expected exit 3 with subdirectory_root, got {:?}:\n{stdout}",
                output.status.code()
            ));
        }
        if inner.join("target").exists() {
            return Err(format!("{label}: the refusal wrote under the nested root"));
        }
    }
    Ok(())
}
