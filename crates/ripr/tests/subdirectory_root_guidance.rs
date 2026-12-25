//! #20825: a root inside a Cargo package analyzes nothing, so no message may
//! send the user there, and every command printed instead must analyze the
//! changed function when replayed.

use std::path::{Path, PathBuf};
use std::process::Command;

const RIPR: &str = env!("CARGO_BIN_EXE_ripr");

/// Run `program` in `dir`; returns stdout followed by stderr.
fn run(program: &str, dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "a")
        .env("GIT_AUTHOR_EMAIL", "a@b")
        .env("GIT_COMMITTER_NAME", "a")
        .env("GIT_COMMITTER_EMAIL", "a@b")
        .output()
        .map_err(|error| format!("spawn {program}: {error}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.success() {
        Ok(text)
    } else {
        Err(format!("{program} {args:?} failed:\n{text}"))
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<(), String> {
    let mut full = vec![
        "-c",
        "commit.gpgSign=false",
        "-c",
        "core.hooksPath=/dev/null",
    ];
    full.extend_from_slice(args);
    run("git", dir, &full).map(|_| ())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    let parent = path.parent().ok_or("fixture path has no parent")?;
    std::fs::create_dir_all(parent).map_err(|error| format!("create {parent:?}: {error}"))?;
    std::fs::write(path, text).map_err(|error| format!("write {path:?}: {error}"))
}

/// A committed repository with one changed predicate in `package`, which is
/// either the repository root or a member of a workspace at the root.
fn fixture(name: &str, package: &str) -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("subdirectory-root-guidance")
        .join(format!("{name}-{}", std::process::id()));
    if root.exists() {
        return Err(format!("stale fixture at {root:?}"));
    }
    let member = root.join(package);
    if !package.is_empty() {
        write(
            &root.join("Cargo.toml"),
            &format!("[workspace]\nmembers = [\"{package}\"]\nresolver = \"2\"\n"),
        )?;
    }
    write(
        &member.join("Cargo.toml"),
        "[package]\nname = \"fees\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    let source = "pub fn fee(t: u32) -> u32 {\n    if t > 100 { 0 } else { 5 }\n}\n";
    write(&member.join("src/lib.rs"), source)?;
    write(
        &member.join("tests/t.rs"),
        "#[test]\nfn t() {\n    assert_eq!(fees::fee(500), 0);\n}\n",
    )?;
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "init"])?;
    write(
        &member.join("src/lib.rs"),
        &source.replace("> 100", ">= 100"),
    )?;
    std::fs::canonicalize(&root).map_err(|error| format!("canonicalize {root:?}: {error}"))
}

fn shown(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| format!("non-UTF-8 {path:?}"))
}

/// Every `ripr check --root ...` or `ripr doctor --root ...` in `text`, from
/// backticked commands and doctor's recommendation line.
fn printed_commands(text: &str) -> Vec<String> {
    let backticked = text.split('`').skip(1).step_by(2);
    let recommended = text
        .lines()
        .filter_map(|line| line.strip_prefix("- Recommended first command: "));
    backticked
        .chain(recommended)
        .filter(|command| {
            command.starts_with("ripr check --root ") || command.starts_with("ripr doctor --root ")
        })
        .map(str::to_string)
        .collect()
}

/// No printed command selects `subdirectory`, every one selects `expected`,
/// and each check among them analyzes the change.
fn assert_commands(text: &str, subdirectory: &Path, expected: &Path) -> Result<(), String> {
    let commands = printed_commands(text);
    if !commands.iter().any(|c| c.starts_with("ripr check ")) {
        return Err(format!("no rooted check command in:\n{text}"));
    }
    let expected = shown(expected)?;
    for command in &commands {
        let words: Vec<&str> = command.split_whitespace().collect();
        if words.get(3) != Some(&expected) {
            return Err(format!(
                "`{command}` does not select {expected} (not {subdirectory:?}):\n{text}"
            ));
        }
        let arguments = words.get(1..).ok_or("empty command")?;
        let replay = run(RIPR, subdirectory, arguments)?;
        if words.get(1) == Some(&"check") {
            assert_analyzed(&replay)?;
        }
    }
    Ok(())
}

fn assert_analyzed(output: &str) -> Result<(), String> {
    if output.contains("Summary: ") && !output.contains("Summary: 0 ") {
        return Ok(());
    }
    Err(format!("the change was not analyzed:\n{output}"))
}

fn assert_contains(text: &str, needle: &str) -> Result<(), String> {
    if text.contains(needle) {
        return Ok(());
    }
    Err(format!("missing `{needle}` in:\n{text}"))
}

fn assert_absent(text: &str, needle: &str) -> Result<(), String> {
    if !text.contains(needle) {
        return Ok(());
    }
    Err(format!("unexpected `{needle}` in:\n{text}"))
}

/// The walk from the issue, for one package layout. `expected` is the root
/// that plain `ripr check` resolves from the subdirectory.
fn walk(name: &str, package: &str) -> Result<(), String> {
    let root = fixture(name, package)?;
    let member = if package.is_empty() {
        root.clone()
    } else {
        root.join(package)
    };
    let source = member.join("src");
    let named_package = format!("inside the Cargo package at `{}`", shown(&member)?);

    for selected in [".", shown(&source)?] {
        let check = run(RIPR, &source, &["check", "--root", selected])?;
        assert_contains(&check, &named_package)?;
        assert_absent(&check, "no local Cargo.toml manifest was found")?;
        assert_commands(&check, &source, &root)?;
        let json = run(RIPR, &source, &["check", "--root", selected, "--json"])?;
        assert_contains(&json, &format!("Run `ripr check --root {}`", shown(&root)?))?;
    }

    let doctor = run(RIPR, &source, &["doctor", "--root", shown(&source)?])?;
    assert_contains(
        &doctor,
        &format!("inside the Cargo package at {}", shown(&member)?),
    )?;
    assert_commands(&doctor, &source, &root)?;

    let init = run(RIPR, &source, &["init"])?;
    assert_contains(&init, &format!("the analysis root is `{}`", shown(&root)?))?;
    assert_absent(&init, "--root .`")?;
    assert_commands(&init, &source, &root)?;

    // The file init just wrote is now a closer config that plain check skips.
    let plain = run(RIPR, &source, &["check"])?;
    assert_contains(&plain, "it cannot be a `--root`")?;
    assert_absent(&plain, "Pass `--root .`")?;
    assert_analyzed(&plain)
}

#[test]
fn single_crate_subdirectory_is_sent_to_the_package_root() -> Result<(), String> {
    walk("single", "")
}

#[test]
fn workspace_member_subdirectory_is_sent_to_the_workspace_root() -> Result<(), String> {
    walk("member", "crates/fees")
}

#[test]
fn roots_with_their_own_manifest_are_unchanged() -> Result<(), String> {
    let root = fixture("control", "crates/fees")?;
    for selected in [root.clone(), root.join("crates/fees")] {
        let selected = shown(&selected)?;
        let doctor = run(RIPR, &root, &["doctor", "--root", selected])?;
        assert_contains(
            &doctor,
            &format!("Recommended first command: ripr check --root {selected}"),
        )?;
        assert_absent(&doctor, "inside the Cargo package")?;
        let check = run(RIPR, &root, &["check", "--root", selected])?;
        assert_absent(&check, "inside the Cargo package")?;
        assert_analyzed(&check)?;
        let init = run(RIPR, &root, &["init", "--root", selected, "--dry-run"])?;
        assert_absent(&init, "cannot be a `--root`")?;
    }
    Ok(())
}
