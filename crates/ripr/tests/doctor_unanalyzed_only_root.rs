//! `ripr doctor` on a root that holds only source ripr does not analyze (a
//! Go module) must not demand `cargo init` or claim no check can run: the
//! Rust checks do not apply there, and no command is recommended (#17269).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A source extension no adapter in this build reads, and its language name:
/// Go, or Java when `lang-go` reads Go.
const UNREAD_LANGUAGE: (&str, &str) = if cfg!(feature = "lang-go") {
    ("java", "Java")
} else {
    ("go", "Go")
};

const ONLY_UNANALYZED_MARK: &str = "it holds only source ripr does not analyze";

fn unread_file() -> String {
    format!("demo.{}", UNREAD_LANGUAGE.0)
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    fs::write(path, text).map_err(|err| err.to_string())
}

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

/// Removes the fixture directory when dropped, so a failed setup step or
/// assertion does not leave it behind.
struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn plain_dir(name: &str, files: &[(&str, &str)]) -> Result<Fixture, String> {
    let dir =
        Fixture(std::env::temp_dir().join(format!("ripr-doctor-{name}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&dir.0);
    for (relative, text) in files {
        write(&dir.0, relative, text)?;
    }
    Ok(dir)
}

fn committed_repo(name: &str, files: &[(&str, &str)]) -> Result<Fixture, String> {
    let dir = plain_dir(name, files)?;
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"][..],
        &["commit", "-q", "-m", "init"][..],
    ] {
        let (code, _) = run("git", &dir.0, args)?;
        if code != 0 {
            return Err(format!("git {args:?} exited {code}"));
        }
    }
    Ok(dir)
}

#[test]
fn doctor_on_a_go_only_root_skips_rust_checks_and_recommends_no_command() -> Result<(), String> {
    let dir = committed_repo(
        "go-only",
        &[
            ("go.mod", "module example.com/demo\n\ngo 1.22\n"),
            (
                &unread_file(),
                "package demo\n\nfunc Max(a, b int) int {\n\tif a > b {\n\t\treturn a\n\t}\n\treturn b\n}\n",
            ),
        ],
    )?;
    let (code, stdout) = run(env!("CARGO_BIN_EXE_ripr"), &dir.0, &["doctor"])?;
    assert_eq!(code, 0, "doctor must not fail on a Go-only root:\n{stdout}");
    assert!(
        !stdout.contains("cargo init") && !stdout.contains("no Cargo.toml found"),
        "a Go root is not a Rust project missing its manifest:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "{ONLY_UNANALYZED_MARK}: {} (1 file(s))",
            UNREAD_LANGUAGE.1
        )),
        "the skip reason must name the unanalyzed source:\n{stdout}"
    );
    assert!(
        stdout.contains("- Recommended first command: none for this root;"),
        "no command can analyze this root:\n{stdout}"
    );
    assert!(
        !stdout.contains("no check command can run"),
        "`ripr check` does run here:\n{stdout}"
    );

    // The verbose start-here block must not tell the reader to run a first
    // command that the recommendation says does not exist.
    let (_, verbose) = run(env!("CARGO_BIN_EXE_ripr"), &dir.0, &["doctor", "-v"])?;
    assert!(
        verbose.contains("- Safe next action: none at this root;")
            && !verbose.contains("run the recommended first command below"),
        "the safe next action must not send the reader to a command that does not exist:\n{verbose}"
    );

    // Discriminating control: a root with no source at all is still treated
    // as a Rust root missing its manifest.
    let empty = committed_repo("no-source", &[("README.md", "# demo\n")])?;
    let (code, stdout) = run(env!("CARGO_BIN_EXE_ripr"), &empty.0, &["doctor"])?;
    assert_ne!(
        code, 0,
        "an empty root keeps the Cargo.toml failure:\n{stdout}"
    );
    assert!(stdout.contains("no Cargo.toml found"), "{stdout}");
    Ok(())
}

const GO_SOURCE: &str =
    "package demo\n\nfunc Max(a, b int) int {\n\tif a > b {\n\t\treturn a\n\t}\n\treturn b\n}\n";

#[test]
fn doctor_keeps_rust_checks_when_rust_source_sits_below_the_shallow_markers() -> Result<(), String>
{
    // Shallow detection misses `services/api/src/lib.rs`, but ripr analyzes
    // it, so the root is not "only unanalyzed source".
    let dir = committed_repo(
        "go-and-deep-rust",
        &[
            ("go.mod", "module example.com/demo\n"),
            (&unread_file(), GO_SOURCE),
            (
                "services/api/src/lib.rs",
                "pub fn max(a: i32, b: i32) -> i32 {\n    if a > b { a } else { b }\n}\n",
            ),
        ],
    )?;
    let (_, stdout) = run(env!("CARGO_BIN_EXE_ripr"), &dir.0, &["doctor"])?;
    assert!(
        !stdout.contains(ONLY_UNANALYZED_MARK) && !stdout.contains("none for this root"),
        "Rust source below the root keeps Rust in scope:\n{stdout}"
    );
    Ok(())
}

#[test]
fn doctor_keeps_the_cargo_requirement_when_ripr_toml_enables_rust() -> Result<(), String> {
    // An explicit `[languages] enabled` naming Rust is the user's stated
    // intent: the missing manifest stays a failure, as before #17269.
    let dir = committed_repo(
        "go-with-explicit-rust",
        &[
            ("go.mod", "module example.com/demo\n"),
            (&unread_file(), GO_SOURCE),
            ("ripr.toml", "[languages]\nenabled = [\"rust\"]\n"),
        ],
    )?;
    let (code, stdout) = run(env!("CARGO_BIN_EXE_ripr"), &dir.0, &["doctor"])?;
    assert_ne!(
        code, 0,
        "explicit Rust keeps the Cargo.toml failure:\n{stdout}"
    );
    assert!(stdout.contains("no Cargo.toml found"), "{stdout}");
    assert!(!stdout.contains(ONLY_UNANALYZED_MARK), "{stdout}");
    Ok(())
}
