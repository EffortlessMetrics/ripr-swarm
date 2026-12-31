//! A changed Rust file with a syntax error is fixed before a test is written
//! for it (#23085): `ripr check` and `ripr repair` both say so first.

use std::path::{Path, PathBuf};
use std::process::Command;

const CLEAN: &str = "pub fn cap(a: u32) -> u32 {
    if a > 10 { a + 1 } else { a }
}
pub fn next(b: u32) -> u32 {
    b + 2
}
#[test]
fn small() { assert_eq!(cap(1), 1); }
";

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("start git: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// A crate whose committed `src/lib.rs` is `CLEAN` and whose working tree
/// holds `edited`.
fn crate_with_edit(label: &str, edited: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!("ripr-23085-{label}-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"broken\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", CLEAN)?;
    git(&root, &["init", "-q", "-b", "main", "."])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    write("src/lib.rs", edited)?;
    Ok(root)
}

/// Standard output and error of one `ripr` run in `root`.
fn ripr(root: &Path, command: &str) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([command, "--root", "."])
        .current_dir(root)
        .output()
        .map_err(|error| format!("start ripr: {error}"))?;
    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn has_text(text: &str, wanted: &[&str], refused: &[&str]) -> Result<(), String> {
    for needle in wanted {
        if !text.contains(needle) {
            return Err(format!("expected `{needle}` in:\n{text}"));
        }
    }
    for needle in refused {
        if text.contains(needle) {
            return Err(format!("did not expect `{needle}` in:\n{text}"));
        }
    }
    Ok(())
}

#[test]
fn a_broken_file_is_fixed_before_a_test_is_written() -> Result<(), String> {
    let root = crate_with_edit("broken", &CLEAN.replace("b + 2", "b + "))?;
    has_text(
        &ripr(&root, "check")?,
        &[
            "Next step: run `cargo check`: ripr's parser reports a syntax error in\n    src/lib.rs. If `cargo check` shows it too, fix it first",
            "If it passes, ripr cannot read this file's Rust syntax yet",
        ],
        &["add a co-located test that reaches", "Safe next action:"],
    )?;
    has_text(
        &ripr(&root, "repair")?,
        &[
            "src/lib.rs does not parse, so ripr cannot read your changes in it",
            "Next: run `cargo check`. If it shows a syntax error, fix it first and rerun `ripr repair",
            "If it passes, ripr cannot read this Rust syntax yet",
        ],
        &["touch no code"],
    )?;
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}

/// `fn try()` compiles in edition 2015, and ripr's parser refuses it: the step
/// must not claim that `cargo check` shows an error.
#[test]
fn a_file_of_an_older_edition_is_not_called_broken() -> Result<(), String> {
    let edited = format!("{}\npub fn try() {{}}\n", CLEAN.replace("b + 2", "b + 3"));
    let root = crate_with_edit("edition", &edited)?;
    for command in ["check", "repair"] {
        has_text(
            &ripr(&root, command)?,
            &["run `cargo check`", "If it passes, ripr cannot read this"],
            &["(`cargo check` shows it)"],
        )?;
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}

#[test]
fn a_file_that_parses_keeps_its_own_step() -> Result<(), String> {
    let root = crate_with_edit("clean", &CLEAN.replace("b + 2", "b + 3"))?;
    for command in ["check", "repair"] {
        has_text(
            &ripr(&root, command)?,
            &["src/lib.rs"],
            &["syntax error", "does not parse"],
        )?;
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}
