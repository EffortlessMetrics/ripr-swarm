//! `ripr doctor` on a root that holds only source ripr does not analyze (a
//! Go module) must not demand `cargo init` or claim no check can run: the
//! Rust checks do not apply there, and no command is recommended (#17269).

use std::fs;
use std::path::Path;
use std::process::Command;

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

fn committed_repo(name: &str, files: &[(&str, &str)]) -> Result<std::path::PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("ripr-doctor-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for (relative, text) in files {
        write(&dir, relative, text)?;
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"][..],
        &["commit", "-q", "-m", "init"][..],
    ] {
        let (code, _) = run("git", &dir, args)?;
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
                "demo.go",
                "package demo\n\nfunc Max(a, b int) int {\n\tif a > b {\n\t\treturn a\n\t}\n\treturn b\n}\n",
            ),
        ],
    )?;
    let (code, stdout) = run(env!("CARGO_BIN_EXE_ripr"), &dir, &["doctor"])?;
    assert_eq!(code, 0, "doctor must not fail on a Go-only root:\n{stdout}");
    assert!(
        !stdout.contains("cargo init") && !stdout.contains("no Cargo.toml found"),
        "a Go root is not a Rust project missing its manifest:\n{stdout}"
    );
    assert!(
        stdout.contains("it holds only source ripr does not analyze: Go (1 file(s))"),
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
    let _ = fs::remove_dir_all(&dir);

    // Discriminating control: a root with no source at all is still treated
    // as a Rust root missing its manifest.
    let empty = committed_repo("no-source", &[("README.md", "# demo\n")])?;
    let (code, stdout) = run(env!("CARGO_BIN_EXE_ripr"), &empty, &["doctor"])?;
    assert_ne!(
        code, 0,
        "an empty root keeps the Cargo.toml failure:\n{stdout}"
    );
    assert!(stdout.contains("no Cargo.toml found"), "{stdout}");
    let _ = fs::remove_dir_all(&empty);
    Ok(())
}
