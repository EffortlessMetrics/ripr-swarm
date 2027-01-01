//! Per-change guard on Git processes and file reads (#21212).
//!
//! `check --base` on one changed line is meant to cost the same number of
//! Git processes in a small and a large repository, and to open each source
//! file a fixed number of times. A regression here is invisible on a small
//! fixture and slow on a real one, most of all on Windows, where starting a
//! process and opening a file cost the most. Wall time cannot be judged per
//! change, so this compares counts between two sizes of the same project:
//!
//! - more files in the repository, one of them changed: no more Git
//!   processes, and no file opened more often;
//! - more changed files in the same repository: no more Git processes;
//! - more uncommitted files beside a finding with a repair start, whose commit
//!   step names them all: no more Git processes (#22092);
//! - more branch functions in the file a repair start examines: no more
//!   whole-tree `ls-files` probes (#21874).
//!
//! Git processes are read from `GIT_TRACE` on every platform. File opens are
//! read from inotify, so only on Linux; Git's own opens are in the count.

use super::run_command_with_env;
use std::path::{Path, PathBuf};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.0);
    }
}

/// One language's project: a fixed set of files, and a source file with its
/// test for every index.
struct Language {
    name: &'static str,
    fixed: fn(usize) -> Vec<(String, String)>,
    source: fn(usize, &str) -> (String, String),
    test: fn(usize) -> (String, String),
}

#[cfg(feature = "lang-rust")]
const RUST: Language = Language {
    name: "rust",
    fixed: |files| {
        let modules: String = (0..files).map(|i| format!("pub mod m{i};\n")).collect();
        vec![
            (
                "Cargo.toml".to_string(),
                "[package]\nname = \"growth\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"
                    .to_string(),
            ),
            ("src/lib.rs".to_string(), modules),
        ]
    },
    source: |i, op| {
        (
            format!("src/m{i}.rs"),
            format!("pub fn f{i}(x: i32) -> i32 {{\n    if x {op} 3 {{ x }} else {{ 0 }}\n}}\n"),
        )
    },
    test: |i| {
        (
            format!("tests/t{i}.rs"),
            format!(
                "use growth::m{i}::f{i};\n\n#[test]\nfn t{i}() {{\n    assert_eq!(f{i}(5), 5);\n}}\n"
            ),
        )
    },
};

#[cfg(feature = "lang-typescript")]
const TYPESCRIPT: Language = Language {
    name: "typescript",
    fixed: |_| {
        vec![(
            "package.json".to_string(),
            "{\"name\":\"growth\",\"devDependencies\":{\"vitest\":\"1\"}}\n".to_string(),
        )]
    },
    source: |i, op| {
        (
            format!("src/m{i}.ts"),
            format!(
                "export function f{i}(x: number): number {{\n  if (x {op} 3) {{ return x; }}\n  return 0;\n}}\n"
            ),
        )
    },
    test: |i| {
        (
            format!("tests/m{i}.test.ts"),
            format!(
                "import {{ f{i} }} from \"../src/m{i}\";\ntest(\"t{i}\", () => {{ expect(f{i}(5)).toBe(5); }});\n"
            ),
        )
    },
};

#[cfg(feature = "lang-python")]
const PYTHON: Language = Language {
    name: "python",
    fixed: |_| {
        vec![
            (
                "pyproject.toml".to_string(),
                "[project]\nname = \"growth\"\nversion = \"0\"\n".to_string(),
            ),
            ("src/__init__.py".to_string(), String::new()),
        ]
    },
    source: |i, op| {
        (
            format!("src/m{i}.py"),
            format!("def f{i}(x):\n    if x {op} 3:\n        return x\n    return 0\n"),
        )
    },
    test: |i| {
        (
            format!("tests/test_m{i}.py"),
            format!("from src.m{i} import f{i}\n\n\ndef test_{i}():\n    assert f{i}(5) == 5\n"),
        )
    },
};

fn git(root: &Path, args: &[&str]) -> TestResult {
    let output = run_command_with_env("git", root, args, &[])?;
    if !output.status.success() {
        return Err(format!("git {args:?}: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    Ok(())
}

fn write(root: &Path, (path, text): (String, String)) -> TestResult {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

/// Writes a file that is already a minute old.
///
/// Git reads a tracked file again, in each command that compares the work
/// tree with the index, while the file is not older than the index file.
/// Whether a commit lands in the second of the write is chance, and it moved
/// one file's opens by five, one for each such command of the check: 17 or
/// 22 in either size of repository (#23739). A file a minute old is never
/// that new. Only for files whose next content differs in length, because
/// Git can take an equal length and time as unchanged.
fn write_settled(root: &Path, file: (String, String)) -> TestResult {
    let path = root.join(&file.0);
    write(root, file)?;
    let settled = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(60))
        .ok_or("the clock is within a minute of its origin")?;
    std::fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(settled)?;
    Ok(())
}

/// A project of `files` source files whose last commit changes one line in
/// each of the first `changed`.
fn project(language: &Language, files: usize, changed: usize) -> TestResult<Workspace> {
    let workspace = Workspace(super::unique_temp_workspace("repo-growth"));
    let root = workspace.0.join("repo");
    for file in (language.fixed)(files) {
        write_settled(&root, file)?;
    }
    write_settled(&root, (".gitignore".to_string(), "target\n".to_string()))?;
    for index in 0..files {
        write_settled(&root, (language.source)(index, ">"))?;
        write_settled(&root, (language.test)(index))?;
    }
    git(&root, &["-c", "init.templateDir=", "init", "-q"])?;
    git(&root, &["config", "user.email", "t@example.com"])?;
    git(&root, &["config", "user.name", "t"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
    for index in 0..changed {
        write_settled(&root, (language.source)(index, ">="))?;
    }
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "--no-gpg-sign", "-m", "change"])?;
    Ok(workspace)
}

/// What one cold `check --base HEAD~1` did.
#[derive(Debug)]
struct Work {
    git: Vec<String>,
    /// The most times one source or test file was opened, and which one.
    #[cfg(target_os = "linux")]
    most_opened: (usize, String),
}

fn work(language: &Language, files: usize, changed: usize) -> TestResult<Work> {
    let workspace = project(language, files, changed)?;
    let root = workspace.0.join("repo");
    let trace = workspace.0.join("git.trace");
    let cache = root.join("target/ripr/cache");
    #[cfg(target_os = "linux")]
    let opens = opens::watch(&[root.join("src"), root.join("tests")])?;
    let output = run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        &root,
        &["check", "--base", "HEAD~1", "--format", "json"],
        &[
            ("GIT_TRACE", &trace.to_string_lossy()),
            ("RIPR_CACHE_DIR", &cache.to_string_lossy()),
        ],
    )?;
    if !output.status.success() {
        return Err(format!("check: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    // A run that reported nothing did no work worth comparing.
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let findings = report["findings"].as_array().map_or(0, Vec::len);
    assert_eq!(
        findings, changed,
        "{}: one finding per changed file",
        language.name
    );
    let git: Vec<String> = std::fs::read_to_string(&trace)?
        .lines()
        .filter_map(|line| line.split_once("trace: built-in: git "))
        .map(|(_, command)| command.to_string())
        .collect();
    assert!(!git.is_empty(), "{}: the Git trace is empty", language.name);
    Ok(Work {
        git,
        #[cfg(target_os = "linux")]
        most_opened: opens::most_opened(&opens)?,
    })
}

const FEW: usize = 4;
const MANY: usize = 24;
/// More files changed in one commit than the smallest route window shows.
const CHANGED: usize = 8;
/// Threads race to fill shared memos, so one file's opens move by one or two
/// from run to run. Work done per file adds at least `MANY - FEW`.
#[cfg(target_os = "linux")]
const OPEN_JITTER: usize = 4;

fn assert_work_does_not_follow_size(language: &Language) -> TestResult {
    let few = work(language, FEW, 1)?;
    let many = work(language, MANY, 1)?;
    let name = language.name;
    assert_eq!(
        few.git.len(),
        many.git.len(),
        "{name}: Git processes grew from {FEW} to {MANY} files in the repository: {:?}",
        many.git
    );
    #[cfg(target_os = "linux")]
    {
        assert!(few.most_opened.0 > 0, "{name}: no file open was seen");
        assert!(
            many.most_opened.0 <= few.most_opened.0 + OPEN_JITTER,
            "{name}: one file is opened more often in a larger repository: {:?} of {FEW} files, \
             {:?} of {MANY}",
            few.most_opened,
            many.most_opened
        );
    }
    let changed = work(language, MANY, CHANGED)?;
    assert_eq!(
        many.git.len(),
        changed.git.len(),
        "{name}: Git processes grew from 1 to {CHANGED} changed files: {:?}",
        changed.git
    );
    Ok(())
}

#[cfg(feature = "lang-rust")]
#[test]
fn a_rust_check_does_not_start_more_git_or_reread_files_as_the_repo_grows() -> TestResult {
    assert_work_does_not_follow_size(&RUST)
}

#[cfg(feature = "lang-typescript")]
#[test]
fn a_typescript_check_does_not_start_more_git_or_reread_files_as_the_repo_grows() -> TestResult {
    assert_work_does_not_follow_size(&TYPESCRIPT)
}

#[cfg(feature = "lang-python")]
#[test]
fn a_python_check_does_not_start_more_git_or_reread_files_as_the_repo_grows() -> TestResult {
    assert_work_does_not_follow_size(&PYTHON)
}

/// Git processes of one cold `check --worktree` where `changed` of eight
/// modules have an uncommitted edit in a private-value function, the shape
/// whose repair start prints a commit step.
#[cfg(feature = "lang-rust")]
fn commit_step_git(changed: usize) -> TestResult<Vec<String>> {
    let module = |i: usize, added: usize| {
        (
            format!("src/m{i}.rs"),
            format!(
                "use super::*;\npub fn mk{i}() -> Duration {{\n    Duration::new(5)\n}}\n\
                 pub fn f{i}(x: u64) -> u64 {{\n    x + {added}\n}}\n\
                 #[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        \
                 assert_eq!(mk{i}().as_secs(), 5);\n    }}\n}}\n"
            ),
        )
    };
    let modules: String = (0..CHANGED).map(|i| format!("pub mod m{i};\n")).collect();
    let workspace = Workspace(super::unique_temp_workspace("commit-step-growth"));
    let root = workspace.0.join("repo");
    for file in (RUST.fixed)(0).into_iter().take(1) {
        write(&root, file)?;
    }
    let duration = "#[derive(Debug, PartialEq)]\npub struct Duration {\n    s: u64,\n}\n\
                    impl Duration {\n    pub fn new(s: u64) -> Self {\n        Self { s }\n    }\n    \
                    pub fn as_secs(&self) -> u64 {\n        self.s\n    }\n}\n";
    write(
        &root,
        ("src/lib.rs".to_string(), format!("{duration}{modules}")),
    )?;
    write(&root, (".gitignore".to_string(), "target\n".to_string()))?;
    // `ripr` lists the ignored files of the work tree while another thread
    // creates its cache under `target/`. A listing that already sees a
    // `target/` without a Cargo marker asks Git which files in it are tracked,
    // so whichever came first decided the count (#22354). A built repository
    // has the marker.
    write(
        &root,
        (
            "target/CACHEDIR.TAG".to_string(),
            "Signature: 8a477f597d28d172789f06886806bc55\n".to_string(),
        ),
    )?;
    for index in 0..CHANGED {
        write(&root, module(index, 1))?;
    }
    git(&root, &["-c", "init.templateDir=", "init", "-q"])?;
    git(&root, &["config", "user.email", "t@example.com"])?;
    git(&root, &["config", "user.name", "t"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
    for index in 0..changed {
        write(&root, module(index, 2))?;
    }
    let trace = workspace.0.join("git.trace");
    let cache = root.join("target/ripr/cache");
    let output = run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        &root,
        &["check", "--base", "HEAD", "--worktree", "--format", "json"],
        &[
            ("GIT_TRACE", &trace.to_string_lossy()),
            ("RIPR_CACHE_DIR", &cache.to_string_lossy()),
        ],
    )?;
    if !output.status.success() {
        return Err(format!("check: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    let git: Vec<String> = std::fs::read_to_string(&trace)?
        .lines()
        .filter_map(|line| line.split_once("trace: built-in: git "))
        .map(|(_, command)| command.to_string())
        .collect();
    // Without the read this test is about, equal counts would mean nothing.
    let every_file = format!("src/m{}.rs", changed - 1);
    assert!(
        git.iter()
            .any(|command| command.starts_with("hash-object") && command.contains(&every_file)),
        "no commit step was checked: {git:?}"
    );
    // #21209: just before the commit check reads HEAD, the route checks for
    // a nested root once and the edit cage verifies the root independently.
    // The earlier inline-target check has its own root read.
    let root_reads = git
        .iter()
        .rev()
        .skip_while(|command| command.as_str() != "rev-parse --verify --quiet HEAD")
        .skip(1)
        .take_while(|command| command.as_str() == "rev-parse --show-toplevel")
        .count();
    assert_eq!(root_reads, 2, "root reads before the commit check: {git:?}");
    Ok(git)
}

#[cfg(feature = "lang-rust")]
#[test]
fn a_commit_step_does_not_start_more_git_for_more_uncommitted_files() -> TestResult {
    let few = commit_step_git(2)?;
    let many = commit_step_git(CHANGED)?;
    assert_eq!(
        few.len(),
        many.len(),
        "Git processes grew from 2 to {CHANGED} uncommitted files: {many:?}"
    );
    Ok(())
}

/// Whole-tree tracked-file probes of one `ripr repair` selection over one
/// file holding `functions` branch functions (#21874).
#[cfg(feature = "lang-rust")]
fn repair_listing_probes(functions: usize) -> TestResult<usize> {
    let workspace = Workspace(super::unique_temp_workspace("repair-listing-growth"));
    let root = workspace.0.join("repo");
    write(
        &root,
        (
            "Cargo.toml".to_string(),
            "[package]\nname = \"ver\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_string(),
        ),
    )?;
    write(
        &root,
        (
            ".gitignore".to_string(),
            "/target\nCargo.lock\n".to_string(),
        ),
    )?;
    write(
        &root,
        (
            "tests/t.rs".to_string(),
            "use ver::*;\n#[test]\nfn t() {\n    assert_eq!(f1(1), 1);\n}\n".to_string(),
        ),
    )?;
    let mut library = String::new();
    for index in 1..=functions {
        library.push_str(&format!(
            "fn h{index}(x: u64) -> u64 {{\n    if x > 5 {{ x + 1 }} else {{ x }}\n}}\n\
             pub fn f{index}(x: u64) -> u64 {{\n    h{index}(x)\n}}\n"
        ));
    }
    write(&root, ("src/lib.rs".to_string(), library.clone()))?;
    git(
        &root,
        &["-c", "init.templateDir=", "init", "-q", "-b", "main"],
    )?;
    git(&root, &["config", "user.email", "t@example.com"])?;
    git(&root, &["config", "user.name", "t"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
    git(&root, &["checkout", "-q", "-b", "topic"])?;
    write(
        &root,
        (
            "src/lib.rs".to_string(),
            library.replacen("x > 5", "x > 6", 1),
        ),
    )?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "--no-gpg-sign", "-m", "change"])?;

    let trace = workspace.0.join("git.trace");
    let cache = root.join("target/ripr/cache");
    let output = run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        &root,
        &["repair", "--base", "main"],
        &[
            ("GIT_TRACE", &trace.to_string_lossy()),
            ("RIPR_CACHE_DIR", &cache.to_string_lossy()),
        ],
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout.contains("ripr found") || stderr.contains("ripr found"),
        "repair did not examine the seam inventory: stdout={stdout} stderr={stderr}"
    );
    let listings = std::fs::read_to_string(&trace)?
        .lines()
        .filter_map(|line| line.split_once("trace: built-in: git "))
        .map(|(_, command)| command.to_string())
        .filter(|command| command.starts_with("ls-files -z -- ."))
        .count();
    assert!(listings > 0, "no whole-tree tracked-file probe was read");
    Ok(listings)
}

#[cfg(feature = "lang-rust")]
#[test]
fn a_repair_start_does_not_start_more_file_listings_for_more_functions() -> TestResult {
    let few = repair_listing_probes(5)?;
    let many = repair_listing_probes(20)?;
    assert_eq!(
        (few, many),
        (1, 1),
        "whole-tree ls-files probes were not shared across one repair"
    );
    Ok(())
}

/// File opens seen by inotify.
#[cfg(target_os = "linux")]
mod opens {
    use super::TestResult;
    use rustix::fs::inotify;
    use std::collections::BTreeMap;
    use std::os::fd::OwnedFd;
    use std::path::PathBuf;

    /// Count opens of the files directly in `directories` from now on.
    ///
    /// The kernel merges an event equal to the one before it, so two opens in
    /// a row would count once. Closes are watched too: they separate the
    /// opens of one reader.
    pub(super) fn watch(directories: &[PathBuf]) -> TestResult<OwnedFd> {
        let fd = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC)?;
        for directory in directories {
            inotify::add_watch(
                &fd,
                directory,
                inotify::WatchFlags::OPEN
                    | inotify::WatchFlags::CLOSE_NOWRITE
                    | inotify::WatchFlags::ONLYDIR,
            )?;
        }
        Ok(fd)
    }

    /// The most opens one file had, with its name.
    pub(super) fn most_opened(fd: &OwnedFd) -> TestResult<(usize, String)> {
        let mut buffer = [std::mem::MaybeUninit::uninit(); 8192];
        let mut reader = inotify::Reader::new(fd, &mut buffer);
        let mut opens: BTreeMap<String, usize> = BTreeMap::new();
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(rustix::io::Errno::AGAIN) => break,
                Err(error) => return Err(error.into()),
            };
            if event.events().contains(inotify::ReadFlags::QUEUE_OVERFLOW) {
                return Err("the inotify queue overflowed, so opens were lost".into());
            }
            if event.events().contains(inotify::ReadFlags::OPEN)
                && let Some(name) = event.file_name()
            {
                *opens
                    .entry(name.to_string_lossy().into_owned())
                    .or_default() += 1;
            }
        }
        Ok(opens
            .into_iter()
            .map(|(name, count)| (count, name))
            .max()
            .unwrap_or_default())
    }

    #[test]
    fn repeated_opens_of_one_file_are_counted() -> TestResult {
        let directory = super::Workspace(super::super::unique_temp_workspace("opens"));
        std::fs::create_dir_all(&directory.0)?;
        std::fs::write(directory.0.join("a.rs"), "a")?;
        std::fs::write(directory.0.join("b.rs"), "b")?;
        let fd = watch(std::slice::from_ref(&directory.0))?;
        for _ in 0..30 {
            std::fs::read(directory.0.join("a.rs"))?;
        }
        std::fs::read(directory.0.join("b.rs"))?;
        assert_eq!(most_opened(&fd)?, (30, "a.rs".to_string()));
        Ok(())
    }
}
