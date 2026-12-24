//! `ripr agent` commands given an input that is not there name that input in
//! plain words, keep their exit codes, and never print the host's
//! `(os error N)` token (#15255).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(program: &str, root: &Path, args: &[&str]) -> Result<Run, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .output()
        .map_err(|err| err.to_string())?;
    Ok(Run {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn ripr(root: &Path, args: &[&str]) -> Result<Run, String> {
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

fn committed_repo(name: &str) -> Result<Fixture, String> {
    let dir = Fixture(
        std::env::temp_dir().join(format!("ripr-agent-input-{name}-{}", std::process::id())),
    );
    let _ = fs::remove_dir_all(&dir.0);
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (".gitignore", "/target\n"),
        ("src/lib.rs", "pub fn f(a: u32) -> bool {\n    a > 3\n}\n"),
        (
            "tests/t.rs",
            "#[test]\nfn a() {\n    assert!(fixture::f(4));\n}\n",
        ),
        ("packet.json", "{}\n"),
    ] {
        let path = dir.0.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(path, text).map_err(|err| err.to_string())?;
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"][..],
        &["commit", "-q", "-m", "init"][..],
    ] {
        let git = run("git", &dir.0, args)?;
        if git.code != 0 {
            return Err(format!("git {args:?} exited {}: {}", git.code, git.stderr));
        }
    }
    Ok(dir)
}

/// The exit code holds, every `expected` fragment is on the stream the
/// command reports on, and neither stream carries the errno token.
fn assert_named(run: &Run, code: i32, message: &str, expected: &[&str]) -> Result<(), String> {
    let both = format!("stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    if run.code != code {
        return Err(format!("expected exit {code}, got {}\n{both}", run.code));
    }
    if both.contains("os error") {
        return Err(format!("raw OS error in:\n{both}"));
    }
    for fragment in expected {
        if !message.contains(fragment) {
            return Err(format!("missing {fragment:?} in:\n{both}"));
        }
    }
    Ok(())
}

#[test]
fn agent_brief_names_a_missing_diff() -> Result<(), String> {
    let dir = committed_repo("brief-diff")?;
    let run = ripr(
        &dir.0,
        &[
            "agent",
            "brief",
            "--root",
            ".",
            "--diff",
            "nope.diff",
            "--json",
        ],
    )?;
    assert_named(
        &run,
        2,
        &run.stderr,
        &[
            "agent brief --diff file nope.diff: not found",
            "pass the path of an existing unified diff file",
        ],
    )
}

#[test]
fn agent_verify_blames_a_bad_root_and_not_a_snapshot() -> Result<(), String> {
    let dir = committed_repo("verify-root")?;
    for root in ["nope", "packet.json"] {
        let run = ripr(
            &dir.0,
            &[
                "agent", "verify", "--root", root, "--before", "a.json", "--after", "b.json",
                "--json",
            ],
        )?;
        let refusal = format!("agent verify root {root} is not a directory");
        assert_named(
            &run,
            2,
            &run.stderr,
            &[&refusal, "pass the directory that contains the workspace"],
        )?;
        // Stdout is the verify artifact, so a refusal leaves it empty.
        if !run.stdout.is_empty() {
            return Err(format!("refusal wrote stdout: {}", run.stdout));
        }
    }
    Ok(())
}

#[test]
fn agent_verify_execute_names_a_missing_packet_or_result_directory() -> Result<(), String> {
    let dir = committed_repo("verify-execute")?;
    for (packet, result, expected) in [
        (
            "nope.json",
            "result.json",
            "--packet nope.json does not exist; pass an existing file under --root",
        ),
        (
            "packet.json",
            "nope/result.json",
            "--result-json nope/result.json: its parent directory does not exist; create it",
        ),
    ] {
        let run = ripr(
            &dir.0,
            &[
                "agent",
                "verify-execute",
                "--root",
                ".",
                "--packet",
                packet,
                "--result-json",
                result,
                "--authorize",
                "--json",
            ],
        )?;
        // The typed disposition document on stdout carries the reason.
        assert_named(&run, 3, &run.stdout, &[expected])?;
    }
    Ok(())
}

#[test]
fn agent_repair_after_names_a_missing_focused_test_result() -> Result<(), String> {
    let dir = committed_repo("test-result")?;
    let exposure = ripr(
        &dir.0,
        &["check", "--root", ".", "--format", "repo-exposure-json"],
    )?;
    let seam = exposure
        .stdout
        .split_once("\"seam_id\":")
        .and_then(|(_, rest)| rest.split('"').nth(1))
        .ok_or_else(|| format!("no seam_id: {}", exposure.stderr))?;
    let before = ripr(
        &dir.0,
        &[
            "agent",
            "repair",
            "--root",
            ".",
            "--seam-id",
            seam,
            "--phase",
            "before",
        ],
    )?;
    let attempt = fs::read_dir(dir.0.join("target/ripr/repair-attempts"))
        .map_err(|err| format!("no attempt store: {err}\n{}", before.stderr))?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|name| name.starts_with("repair-attempt-"))
        .ok_or_else(|| format!("no attempt: {}", before.stderr))?;
    // Outside the checkout, where a focused test result has to live.
    let missing = dir.0.with_extension("missing-result.json");
    let missing = missing.to_string_lossy();
    let run = ripr(
        &dir.0,
        &[
            "agent",
            "repair",
            "--root",
            ".",
            "--attempt",
            &attempt,
            "--phase",
            "after",
            "--test-result",
            &missing,
        ],
    )?;
    assert_named(
        &run,
        3,
        &run.stderr,
        &["missing-result.json failed: not found", "to recover: rerun"],
    )
}
