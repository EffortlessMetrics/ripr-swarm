//! The first `ripr doctor` screen says only true, readable things (#20301):
//! a failed check does not end in `ripr progress: failed`, a two-line base
//! message is not escaped onto the row as `\u{0a}`, a package with no
//! dependencies is not told to install them, and a JavaScript-only project
//! gets one Node row, not a second one named `typescript`.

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
        .env_remove("RIPR_QUIET")
        .env_remove("RIPR_PROGRESS")
        .output()
        .map_err(|err| format!("spawn {program}: {err}"))?;
    Ok(Run {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Removes the fixture directory when dropped, so a failed setup step or
/// assertion does not leave it behind.
struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn committed_repo(name: &str, files: &[(&str, &str)]) -> Result<Fixture, String> {
    let dir = Fixture(std::env::temp_dir().join(format!(
        "ripr-doctor-first-run-{name}-{}",
        std::process::id()
    )));
    let _ = fs::remove_dir_all(&dir.0);
    for (relative, text) in files {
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

fn doctor(root: &Path) -> Result<Run, String> {
    run(env!("CARGO_BIN_EXE_ripr"), root, &["doctor"])
}

/// Doctor on exactly this directory: an explicit root is not widened to the
/// enclosing repository top.
fn doctor_at(root: &Path) -> Result<Run, String> {
    run(env!("CARGO_BIN_EXE_ripr"), root, &["doctor", "--root", "."])
}

const RUST_CRATE: [(&str, &str); 2] = [
    (
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    ),
    ("src/lib.rs", "pub fn one() -> u32 {\n    1\n}\n"),
];

const NODE_TEST_SOURCE: [(&str, &str); 2] = [
    (
        "index.js",
        "function one() {\n  return 1;\n}\nmodule.exports = { one };\n",
    ),
    (
        "test.js",
        "const test = require(\"node:test\");\nconst assert = require(\"node:assert\");\nconst { one } = require(\"./index\");\n\ntest(\"one\", () => {\n  assert.strictEqual(one(), 1);\n});\n",
    ),
];

fn javascript_project(name: &str, package_json: &str) -> Result<Fixture, String> {
    let mut files = vec![("package.json", package_json)];
    files.extend(NODE_TEST_SOURCE);
    committed_repo(name, &files)
}

#[test]
fn a_failed_doctor_check_does_not_end_in_a_failed_progress_line() -> Result<(), String> {
    let mut files = RUST_CRATE.to_vec();
    files.push(("ripr.toml", "this is not toml\n"));
    let dir = committed_repo("invalid-config", &files)?;
    let report = doctor(&dir.0)?;
    assert_eq!(report.code, 3, "{}\n{}", report.stdout, report.stderr);
    assert!(
        report.stdout.contains("! Config: invalid ripr.toml"),
        "the fixture must fail on its config check: {}",
        report.stdout
    );
    assert!(
        report.stderr.contains("doctor found issues"),
        "{}",
        report.stderr
    );
    assert!(
        !report.stderr.contains("ripr progress:"),
        "a completed diagnosis must not project a progress terminal: {}",
        report.stderr
    );
    Ok(())
}

#[test]
fn a_passing_doctor_stays_silent_on_stderr() -> Result<(), String> {
    let dir = committed_repo("passing", &RUST_CRATE)?;
    let report = doctor(&dir.0)?;
    assert_eq!(report.code, 0, "{}\n{}", report.stdout, report.stderr);
    assert!(
        !report.stderr.contains("ripr progress: failed"),
        "{}",
        report.stderr
    );
    Ok(())
}

#[test]
fn an_unusable_config_base_message_stays_on_one_readable_row() -> Result<(), String> {
    let mut files = RUST_CRATE.to_vec();
    files.push(("ripr.toml", "this is not toml\n"));
    let dir = committed_repo("base-message", &files)?;
    let report = doctor(&dir.0)?;
    let row = report
        .stdout
        .lines()
        .find(|line| line.contains("`ripr check` has no default base here"))
        .ok_or_else(|| format!("no default-base row: {}", report.stdout))?;
    assert!(!row.contains("\\u{"), "{row}");
    assert!(
        row.contains("invalid ripr.toml. Run `ripr config validate`"),
        "both sentences of the base message stay on the row: {row}"
    );
    Ok(())
}

#[test]
fn a_package_with_no_dependencies_is_not_told_to_install_them() -> Result<(), String> {
    let dir = javascript_project(
        "no-deps",
        "{\"name\":\"demo\",\"version\":\"1.0.0\",\"scripts\":{\"test\":\"node --test\"}}\n",
    )?;
    let report = doctor(&dir.0)?;
    assert_eq!(report.code, 0, "{}\n{}", report.stdout, report.stderr);
    assert!(
        report
            .stdout
            .contains("no dependencies declared in package.json, so there is nothing to install"),
        "{}",
        report.stdout
    );
    assert!(!report.stdout.contains("npm install"), "{}", report.stdout);
    Ok(())
}

#[test]
fn a_package_with_declared_dependencies_keeps_the_install_advice() -> Result<(), String> {
    for (name, package_json) in [
        (
            "dev-deps",
            "{\"name\":\"demo\",\"version\":\"1.0.0\",\"devDependencies\":{\"jest\":\"^29.0.0\"}}\n",
        ),
        (
            "workspace-root",
            "{\"name\":\"demo\",\"version\":\"1.0.0\",\"workspaces\":[\"packages/*\"]}\n",
        ),
        ("malformed", "{\"name\":\"demo\",\n"),
    ] {
        let dir = javascript_project(name, package_json)?;
        let report = doctor(&dir.0)?;
        assert!(
            report
                .stdout
                .contains("node_modules not found at the package root"),
            "{name}: {}",
            report.stdout
        );
        assert!(
            report
                .stdout
                .contains("install dependencies with `npm install`"),
            "{name}: {}",
            report.stdout
        );
        assert!(
            !report.stdout.contains("nothing to install"),
            "{name}: {}",
            report.stdout
        );
    }
    Ok(())
}

#[test]
fn a_pnpm_workspace_root_keeps_the_install_advice() -> Result<(), String> {
    let mut files = vec![
        ("package.json", "{\"name\":\"top\",\"version\":\"1.0.0\"}\n"),
        ("pnpm-workspace.yaml", "packages:\n  - \"packages/*\"\n"),
        ("pnpm-lock.yaml", "lockfileVersion: '9.0'\n"),
    ];
    files.extend(NODE_TEST_SOURCE);
    let dir = committed_repo("pnpm-workspace", &files)?;
    let report = doctor(&dir.0)?;
    assert!(
        report
            .stdout
            .contains("install dependencies with `pnpm install`"),
        "{}",
        report.stdout
    );
    assert!(
        !report.stdout.contains("nothing to install"),
        "{}",
        report.stdout
    );
    Ok(())
}

#[test]
fn a_member_package_under_a_parent_that_declares_dependencies_keeps_the_install_advice()
-> Result<(), String> {
    let dir = committed_repo(
        "member",
        &[
            (
                "package.json",
                "{\"name\":\"top\",\"version\":\"1.0.0\",\"devDependencies\":{\"jest\":\"^29.0.0\"}}\n",
            ),
            (
                "packages/app/package.json",
                "{\"name\":\"app\",\"version\":\"1.0.0\"}\n",
            ),
            ("packages/app/index.js", NODE_TEST_SOURCE[0].1),
            ("packages/app/test.js", NODE_TEST_SOURCE[1].1),
        ],
    )?;
    let report = doctor_at(&dir.0.join("packages/app"))?;
    assert!(
        report
            .stdout
            .contains("node_modules not found at the package root"),
        "{}",
        report.stdout
    );
    assert!(
        !report.stdout.contains("nothing to install"),
        "{}",
        report.stdout
    );
    Ok(())
}

#[test]
fn a_javascript_only_project_gets_one_node_row() -> Result<(), String> {
    let dir = javascript_project(
        "one-node-row",
        "{\"name\":\"demo\",\"version\":\"1.0.0\",\"scripts\":{\"test\":\"node --test\"}}\n",
    )?;
    let report = doctor(&dir.0)?;
    assert!(
        report
            .stdout
            .contains("Detected languages: javascript (preview)"),
        "the fixture must read as JavaScript: {}",
        report.stdout
    );
    assert!(
        report.stdout.contains(" javascript verify-route runtime: "),
        "{}",
        report.stdout
    );
    assert!(
        !report.stdout.contains(" typescript verify-route runtime: "),
        "{}",
        report.stdout
    );
    Ok(())
}
