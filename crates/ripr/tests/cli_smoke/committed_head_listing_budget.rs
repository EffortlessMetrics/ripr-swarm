//! Per-change guard on committed-mode git work (#20414).
//!
//! Any ignored path, an empty `node_modules/` included, installs the
//! committed-source overlay. Name-only layout walks then ask about one path at
//! a time whether `HEAD` holds it, and each question was its own uncached
//! `git ls-tree`, plus the identity calls each git run makes: 1204 `ls-tree`
//! processes and 79 s on a 600-directory project. The number of git processes
//! must not follow the number of directories, so this counts them through
//! `GIT_TRACE` on the real `check --base` path instead of timing it.

use super::run_command_with_env;
use std::path::Path;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Workspace(std::path::PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.0);
    }
}

fn git(root: &Path, args: &[&str]) -> TestResult {
    let output = run_command_with_env("git", root, args, &[])?;
    if !output.status.success() {
        return Err(format!("git {args:?}: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    Ok(())
}

fn commit_all(root: &Path, message: &str) -> TestResult {
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "--no-gpg-sign", "-m", message])
}

/// A committed one-line change in a project with `directories` source folders.
fn project(directories: usize) -> TestResult<Workspace> {
    let workspace = Workspace(super::unique_temp_workspace("head-listing-budget"));
    let root = workspace.0.join("repo");
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join("package.json"), "{\"type\":\"module\"}\n")?;
    std::fs::write(root.join(".gitignore"), "node_modules\n")?;
    for index in 0..directories {
        let directory = root.join(format!("src/mod{index}"));
        std::fs::create_dir_all(&directory)?;
        std::fs::write(
            directory.join("index.ts"),
            format!("export function f{index}(a: number): number {{ return a + 1; }}\n"),
        )?;
    }
    git(&root, &["-c", "init.templateDir=", "init", "-q"])?;
    git(&root, &["config", "user.email", "t@example.com"])?;
    git(&root, &["config", "user.name", "t"])?;
    commit_all(&root, "base")?;
    std::fs::write(
        root.join("src/mod0/index.ts"),
        "export function f0(a: number): number { return a + 2; }\n",
    )?;
    commit_all(&root, "change")?;
    Ok(workspace)
}

/// The JSON report and the git command lines one `check --base` started.
fn check(workspace: &Workspace, label: &str) -> TestResult<(Vec<u8>, Vec<String>)> {
    let trace = workspace.0.join(format!("{label}.trace"));
    let cache = workspace.0.join(format!("{label}.cache"));
    let output = run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        &workspace.0.join("repo"),
        &["check", "--base", "HEAD~1", "--format", "json"],
        &[
            ("GIT_TRACE", &trace.to_string_lossy()),
            ("RIPR_CACHE_DIR", &cache.to_string_lossy()),
        ],
    )?;
    if !output.status.success() {
        return Err(format!("check: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    let commands = std::fs::read_to_string(&trace)?
        .lines()
        .filter_map(|line| line.split_once("trace: built-in: git "))
        .map(|(_, command)| command.to_string())
        .collect();
    Ok((output.stdout, commands))
}

#[test]
fn committed_check_git_processes_do_not_follow_the_directory_count() -> TestResult {
    let mut totals = Vec::new();
    for directories in [3, 12] {
        let workspace = project(directories)?;
        let (clean_report, _) = check(&workspace, "clean")?;
        std::fs::create_dir(workspace.0.join("repo/node_modules"))?;
        // An empty directory is invisible to git; a file makes it ignored.
        std::fs::write(workspace.0.join("repo/node_modules/dep.js"), "1;\n")?;
        let (report, commands) = check(&workspace, "ignored")?;

        let listings = commands
            .iter()
            .filter(|command| command.starts_with("ls-tree "))
            .count();
        // Zero would mean the overlay path or the trace was never exercised.
        assert_eq!(
            listings, 1,
            "{directories} directories: expected one `HEAD` listing, got {listings}: {commands:?}"
        );
        assert!(
            String::from_utf8_lossy(&clean_report).contains("src/mod0/index.ts"),
            "the changed line must be reported"
        );
        assert_eq!(
            String::from_utf8_lossy(&report),
            String::from_utf8_lossy(&clean_report),
            "an ignored dependency directory must not change the report"
        );
        totals.push(commands.len());
    }
    assert_eq!(
        totals.first(),
        totals.last(),
        "git processes grew with the directory count"
    );
    Ok(())
}
