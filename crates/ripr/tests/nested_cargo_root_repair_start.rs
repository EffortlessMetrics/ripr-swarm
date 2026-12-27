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

/// The top-level path the withheld-start advisory names in parentheses.
/// The parenthetical closes at the advisory clause that follows it, not at
/// the first `)`, so a fixture temp path containing `)` is parsed whole.
fn named_top_level(text: &str) -> Option<&str> {
    const AFTER: &str = "), and a repair attempt starts only there";
    let marker = format!("{WITHHELD} (");
    let start = text.find(&marker)? + marker.len();
    let rest = &text[start..];
    let end = rest.find(AFTER)?;
    Some(&rest[..end])
}

/// The documented rendering of the canonicalized fixture top-level on
/// Windows: `root_path_display` spells `\` as `/` and folds a reducible
/// verbatim drive root (the `\\?\` prefix plus a drive letter, colon and
/// native separators) to the plain drive-letter slash spelling. The fixture
/// lives under the host temp dir, a local drive path, so `canonicalize` hands
/// back that verbatim drive form; any other shape is refused instead of
/// guessed at.
fn documented_windows_top_level(canonical_top: &Path) -> Result<String, String> {
    let raw = canonical_top.to_string_lossy();
    let Some(rest) = raw.strip_prefix(r"\\?\") else {
        return Err(format!(
            "canonicalized Windows top-level `{raw}` has no verbatim prefix; cannot assert the documented fold"
        ));
    };
    let bytes = rest.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return Err(format!(
            "canonicalized Windows top-level `{raw}` is not a reducible drive root; cannot assert the documented fold"
        ));
    }
    let expected = rest.replace('\\', "/");
    if expected.starts_with("//?/") || expected.starts_with("//./") || expected.contains('\\') {
        return Err(format!(
            "documented Windows top-level `{expected}` still carries a verbatim or native prefix"
        ));
    }
    Ok(expected)
}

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
        let inner =
            std::fs::canonicalize(&inner).map_err(|error| format!("canonicalize: {error}"))?;
        let shown = named_top_level(&text)
            .ok_or_else(|| format!("{label}: withheld start names no top-level:\n{text}"))?;
        let inner_name = inner
            .file_name()
            .ok_or_else(|| format!("{label}: nested root has no file name: {}", inner.display()))?
            .to_string_lossy()
            .into_owned();
        // `root_path_display` documents the shape: Unix keeps the selected
        // path's characters exactly; Windows folds a reducible verbatim prefix
        // and spells `\` as `/`. Assert the documented rendering of this
        // fixture's real top-level on each host, rather than a loose suffix
        // that could match another path or a verbatim spelling.
        if cfg!(windows) {
            if shown.contains('\\') || shown.starts_with("//?/") || shown.starts_with("//./") {
                return Err(format!(
                    "{label}: named top-level keeps a native or verbatim spelling `{shown}`:\n{text}"
                ));
            }
            let expected = documented_windows_top_level(&top)?;
            if shown != expected {
                return Err(format!(
                    "{label}: named top-level `{shown}` is not the documented folded fixture top-level `{expected}`:\n{text}"
                ));
            }
        } else if shown != top.display().to_string() {
            return Err(format!(
                "{label}: named top-level `{shown}` is not the Git top-level `{}`:\n{text}",
                top.display()
            ));
        }
        // Negative control: the advisory must name the Git top-level, never
        // the nested Cargo root the check ran from, so this cannot pass on a
        // message that merely contains some path.
        let inner_native = inner.to_string_lossy();
        let inner_portable = inner_native.replace('\\', "/");
        if shown.ends_with(&format!("/{inner_name}"))
            || shown == inner_native
            || shown == inner_portable
        {
            return Err(format!(
                "{label}: withheld start names the nested root `{shown}`, not the top-level:\n{text}"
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
