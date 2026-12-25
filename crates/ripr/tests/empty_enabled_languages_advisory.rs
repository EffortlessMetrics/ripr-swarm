//! A `ripr.toml` with `[languages] enabled = []` turns every adapter off, so
//! `ripr config validate` and `ripr doctor` must say so and name the fix
//! without failing (#17363).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ADVISORY: &str = "`[languages] enabled` is empty in ripr.toml, so `ripr check` analyzes no file; list the languages to analyze (for example `enabled = [\"rust\"]`) or remove the `enabled` line to get the built-in detection";
const EMPTY_MARK: &str = "`[languages] enabled` is empty";

fn run(program: &str, root: &Path, args: &[&str]) -> Result<(i32, String), String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .output()
        .map_err(|err| err.to_string())?;
    Ok((
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    ))
}

fn ripr(root: &Path, args: &[&str]) -> Result<(i32, String), String> {
    run(env!("CARGO_BIN_EXE_ripr"), root, args)
}

/// Removes the fixture directory when dropped, so a failed setup step or
/// assertion does not leave it behind.
struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A committed Rust crate, with `ripr.toml` when `config` is given.
fn rust_repo(name: &str, config: Option<&str>) -> Result<Fixture, String> {
    let dir = Fixture(
        std::env::temp_dir().join(format!("ripr-empty-enabled-{name}-{}", std::process::id())),
    );
    let _ = fs::remove_dir_all(&dir.0);
    fs::create_dir_all(dir.0.join("src")).map_err(|err| err.to_string())?;
    let mut files = vec![
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            "src/lib.rs",
            "pub fn over(x: i32) -> bool {\n    x > 1\n}\n",
        ),
    ];
    if let Some(config) = config {
        files.push(("ripr.toml", config));
    }
    for (relative, text) in files {
        fs::write(dir.0.join(relative), text).map_err(|err| err.to_string())?;
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"][..],
        &[
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-q",
            "-m",
            "init",
        ][..],
    ] {
        let (code, _) = run("git", &dir.0, args)?;
        if code != 0 {
            return Err(format!("git {args:?} exited {code}"));
        }
    }
    Ok(dir)
}

#[test]
fn config_validate_and_doctor_name_an_empty_enabled_list() -> Result<(), String> {
    let dir = rust_repo("empty", Some("[languages]\nenabled = []\n"))?;

    let (code, stdout) = ripr(&dir.0, &["config", "validate"])?;
    assert_eq!(code, 0, "the advisory must not fail validation:\n{stdout}");
    assert!(stdout.starts_with("✓ ripr.toml valid ("), "{stdout}");
    assert!(
        stdout.contains(&format!("\nwarning: {ADVISORY}")),
        "{stdout}"
    );

    for args in [&["doctor"][..], &["doctor", "-v"][..]] {
        let (code, stdout) = ripr(&dir.0, args)?;
        assert_eq!(code, 0, "the advisory must not fail doctor:\n{stdout}");
        assert!(
            stdout.contains(&format!("- Before that: {ADVISORY}")),
            "{args:?}:\n{stdout}"
        );
    }

    let (code, json) = ripr(&dir.0, &["doctor", "--json"])?;
    assert_eq!(code, 0, "{json}");
    assert!(json.contains(EMPTY_MARK), "{json}");
    Ok(())
}

#[test]
fn a_listed_language_or_no_config_gets_no_empty_list_advisory() -> Result<(), String> {
    for (name, config) in [
        ("listed", Some("[languages]\nenabled = [\"rust\"]\n")),
        ("no-config", None),
    ] {
        let dir = rust_repo(name, config)?;
        for args in [
            &["config", "validate"][..],
            &["doctor"][..],
            &["doctor", "-v"][..],
            &["doctor", "--json"][..],
        ] {
            let (code, stdout) = ripr(&dir.0, args)?;
            assert_eq!(code, 0, "{name} {args:?}:\n{stdout}");
            assert!(!stdout.contains(EMPTY_MARK), "{name} {args:?}:\n{stdout}");
        }
    }
    Ok(())
}
