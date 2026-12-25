//! #14348: every hook in the repository-root `.pre-commit-hooks.yaml` runs its
//! `entry` through the real `ripr` binary, the way pre-commit does (from the
//! repository root, `pass_filenames: false`). A renamed or removed flag would
//! otherwise ship a hook that fails in every consumer's commit or push while
//! `check-file-policy` still passes, because that gate only sees the file.
//!
//! Each entry must exit 0 on a project with a gap (the hooks are advisory),
//! report the change it is meant to see, and keep progress lines out of the
//! hook log. The no-`--quiet` control shows the progress assertion can fail.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct Hook {
    id: String,
    entry: String,
    stages: String,
    pass_filenames: String,
    types_or: String,
    types: bool,
}

fn manifest() -> Result<String, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.pre-commit-hooks.yaml");
    std::fs::read_to_string(&path).map_err(|error| format!("read {}: {error}", path.display()))
}

/// Reads the `id`, `entry` and `stages` scalars of each top-level list item.
/// The manifest is a flat list of flat mappings, so a line reader is enough
/// and keeps the test free of a YAML dependency; an item missing either
/// `id` or `entry` is an error rather than a silent skip.
fn hooks(text: &str) -> Result<Vec<Hook>, String> {
    type Item = (Option<String>, Option<String>, String, String, String, bool);
    fn finish(item: Option<Item>, hooks: &mut Vec<Hook>) -> Result<(), String> {
        if let Some((id, entry, stages, pass_filenames, types_or, types)) = item {
            let id = id.ok_or("hook without id")?;
            let entry = entry.ok_or_else(|| format!("hook {id} without entry"))?;
            hooks.push(Hook {
                id,
                entry,
                stages,
                pass_filenames,
                types_or,
                types,
            });
        }
        Ok(())
    }
    let mut hooks = Vec::new();
    let mut current: Option<Item> = None;
    for line in text.lines() {
        if line.trim_start().starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let (body, starts_item) = match line.strip_prefix("- ") {
            Some(rest) => (rest, true),
            None => (line.trim_start(), false),
        };
        if starts_item {
            finish(current.take(), &mut hooks)?;
            current = Some((
                None,
                None,
                String::new(),
                String::new(),
                String::new(),
                false,
            ));
        }
        let item = current
            .as_mut()
            .ok_or_else(|| format!("key outside a list item: {line}"))?;
        if let Some(value) = body.strip_prefix("id: ") {
            item.0 = Some(value.trim().to_string());
        } else if let Some(value) = body.strip_prefix("entry: ") {
            item.1 = Some(value.trim().to_string());
        } else if let Some(value) = body.strip_prefix("stages: ") {
            item.2 = value.trim().to_string();
        } else if let Some(value) = body.strip_prefix("pass_filenames: ") {
            item.3 = value.trim().to_string();
        } else if let Some(value) = body.strip_prefix("types_or: ") {
            item.4 = value.trim().to_string();
        } else if body.starts_with("types:") {
            item.5 = true;
        }
    }
    finish(current.take(), &mut hooks)?;
    Ok(hooks)
}

/// Repository selectors a Git hook or wrapper exports. A test run launched
/// from a hook must not let them point the fixture's git (or ripr) at the
/// caller's repository or index.
const GIT_SELECTORS: [&str; 4] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
];

fn without_git_selectors(command: &mut Command) -> &mut Command {
    for key in GIT_SELECTORS {
        command.env_remove(key);
    }
    command
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let status = without_git_selectors(Command::new("git").current_dir(root).args(args))
        .status()
        .map_err(|error| format!("spawn git {args:?}: {error}"))?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| format!("git {args:?} failed"))
}

const BASE_SOURCE: &str = "pub fn gate(x: i32) -> bool {\n    x > 10\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert!(super::gate(20));\n    }\n}\n";

/// A Cargo crate on branch `feat` with one committed boundary edit against
/// local `main` (what `ripr-push` sees) and one further staged boundary edit
/// against `HEAD` (what `ripr` sees at commit time).
fn project() -> Result<Scratch, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    // Create the fixture directory exclusively so a leftover from an
    // interrupted run is never reused or removed by this run's cleanup.
    let parent = std::env::temp_dir();
    std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    let root = loop {
        let candidate = parent.join(format!(
            "ripr-pre-commit-manifest-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&candidate) {
            Ok(()) => break candidate,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    };
    let scratch = Scratch(root.clone());
    std::fs::create_dir(root.join("src")).map_err(|error| error.to_string())?;
    let excludes = root.join("empty-excludes");
    std::fs::write(&excludes, "").map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join(".gitignore"),
        "/target/\n/empty-excludes\n/no-hooks/\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), BASE_SOURCE).map_err(|error| error.to_string())?;
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["config", "user.email", "ripr@example.invalid"])?;
    git(&root, &["config", "user.name", "ripr tests"])?;
    git(&root, &["config", "commit.gpgsign", "false"])?;
    std::fs::create_dir(root.join("no-hooks")).map_err(|error| error.to_string())?;
    git(&root, &["config", "core.hooksPath", "no-hooks"])?;
    git(
        &root,
        &[
            "config",
            "core.excludesFile",
            excludes.to_str().ok_or("non-utf8 excludes path")?,
        ],
    )?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    git(&root, &["checkout", "-q", "-b", "feat"])?;
    std::fs::write(
        root.join("src/lib.rs"),
        BASE_SOURCE.replace("x > 10", "x >= 10"),
    )
    .map_err(|error| error.to_string())?;
    git(&root, &["commit", "-q", "-am", "pushed change"])?;
    std::fs::write(
        root.join("src/lib.rs"),
        BASE_SOURCE.replace("x > 10", "x >= 11"),
    )
    .map_err(|error| error.to_string())?;
    git(&root, &["add", "src/lib.rs"])?;
    Ok(scratch)
}

/// Runs a hook entry as pre-commit would: split on whitespace, the first word
/// resolved from PATH (here the binary under test), from the repository root.
/// Force immediate progress so `--quiet` must suppress a real stream on every
/// host; the two-second human-pipe hold is covered by the fake-clock tests.
fn run_entry(root: &Path, entry: &str) -> Result<Output, String> {
    let mut words = entry.split_whitespace();
    let program = words.next().ok_or("empty entry")?;
    if program != "ripr" {
        return Err(format!("entry must start with `ripr`: {entry}"));
    }
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command
        .current_dir(root)
        .args(words)
        .env("RIPR_PROGRESS", "1")
        .env_remove("RIPR_QUIET")
        .env_remove("RIPR_VERBOSE");
    without_git_selectors(&mut command)
        .output()
        .map_err(|error| format!("spawn {entry}: {error}"))
}

fn hook<'a>(hooks: &'a [Hook], id: &str) -> Result<&'a Hook, String> {
    hooks
        .iter()
        .find(|hook| hook.id == id)
        .ok_or_else(|| format!("manifest has no hook `{id}`: {hooks:?}"))
}

#[test]
fn manifest_lists_the_commit_and_push_hooks_on_separate_stages_without_filenames()
-> Result<(), String> {
    let hooks = hooks(&manifest()?)?;
    let ids: Vec<&str> = hooks.iter().map(|hook| hook.id.as_str()).collect();
    assert_eq!(ids, ["ripr", "ripr-push"], "{hooks:?}");
    assert_eq!(
        hook(&hooks, "ripr")?.stages,
        "[pre-commit, pre-merge-commit, manual]"
    );
    assert_eq!(hook(&hooks, "ripr-push")?.stages, "[pre-push]");
    // Otherwise pre-commit appends every selected path to the entry, which
    // changes what `ripr check` is asked to analyze.
    for hook in &hooks {
        assert_eq!(hook.pass_filenames, "false", "{hook:?}");
    }
    Ok(())
}

/// #16961: pre-commit ORs `types_or` tags, so a Python or TypeScript repo
/// that copies `- id: ripr` must be selected, and a stray AND-ed `types:` line
/// would silently exclude every other language again. The tags only decide
/// when the hook runs; ripr itself decides what it analyzes.
#[test]
fn both_hooks_select_every_analyzable_language_through_one_or_list() -> Result<(), String> {
    let hooks = hooks(&manifest()?)?;
    for hook in &hooks {
        assert_eq!(
            hook.types_or, "[rust, python, javascript, jsx, ts, tsx]",
            "{hook:?}"
        );
        assert!(!hook.types, "`types` would AND with `types_or`: {hook:?}");
    }
    Ok(())
}

#[test]
fn commit_hook_entry_runs_quietly_and_sees_the_staged_change() -> Result<(), String> {
    let hooks = hooks(&manifest()?)?;
    let scratch = project()?;
    let out = run_entry(&scratch.0, &hook(&hooks, "ripr")?.entry)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stdout}\n{stderr}");
    assert!(stdout.contains("base: HEAD"), "{stdout}");
    assert!(stdout.contains("x >= 11"), "{stdout}");
    assert!(!stderr.contains("ripr progress"), "{stderr}");
    Ok(())
}

#[test]
fn push_hook_entry_runs_quietly_and_sees_the_committed_change() -> Result<(), String> {
    let hooks = hooks(&manifest()?)?;
    let scratch = project()?;
    let out = run_entry(&scratch.0, &hook(&hooks, "ripr-push")?.entry)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stdout}\n{stderr}");
    assert!(stdout.contains("base: main"), "{stdout}");
    assert!(stdout.contains("x >= 10"), "{stdout}");
    assert!(
        !stdout.contains("x >= 11"),
        "staged edit is not pushed: {stdout}"
    );
    assert!(!stderr.contains("ripr progress"), "{stderr}");
    Ok(())
}

/// #17359: committing only a `chmod +x` on a Rust file changes no byte, so
/// the commit hook must not refuse the commit with exit 2 ("analysis could
/// not complete"). It reports an empty scope, says nothing was analyzed, and
/// exits 0.
#[cfg(unix)]
#[test]
fn commit_hook_entry_does_not_refuse_a_mode_only_commit() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let hooks = hooks(&manifest()?)?;
    let scratch = project()?;
    // Drop the staged text edit so the staged change is the mode flip alone.
    git(&scratch.0, &["checkout", "-q", "HEAD", "--", "src/lib.rs"])?;
    let lib = scratch.0.join("src/lib.rs");
    std::fs::set_permissions(&lib, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| error.to_string())?;
    git(&scratch.0, &["add", "src/lib.rs"])?;
    let out = run_entry(&scratch.0, &hook(&hooks, "ripr")?.entry)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("only binary files or file modes"),
        "the staged mode flip must reach the analysis: {stdout}\n{stderr}"
    );
    assert_eq!(out.status.code(), Some(0), "{stdout}\n{stderr}");
    assert!(!stdout.contains("not supported"), "{stdout}");
    assert!(!stderr.contains("could not complete"), "{stderr}");
    Ok(())
}

#[test]
fn without_quiet_the_same_entry_writes_progress_lines() -> Result<(), String> {
    let hooks = hooks(&manifest()?)?;
    let entry = hook(&hooks, "ripr")?.entry.replace(" --quiet", "");
    assert!(!entry.contains("--quiet"), "{entry}");
    let scratch = project()?;
    let out = run_entry(&scratch.0, &entry)?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("ripr progress: loading_input [worktree]"),
        "{stderr}"
    );
    assert!(
        stderr.contains("ripr progress: completed [worktree]"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn reader_rejects_a_hook_without_an_entry() {
    let result = hooks("- id: ripr\n  name: x\n");
    assert!(result.is_err(), "{result:?}");
}

/// A fresh repository with nothing committed: the state of a new project's
/// first `git commit`, where the hook runs against an unborn `HEAD`.
fn fresh_repo_with_staged(files: &[(&str, String)]) -> Result<Scratch, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-pre-commit-first-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let scratch = Scratch(root.clone());
    git(&root, &["init", "-q", "-b", "main"])?;
    // Hermetic like `project()`: an ambient global excludes file must not
    // drop a fixture file from `git add .`.
    let excludes = root.join(".git").join("empty-excludes");
    std::fs::write(&excludes, "").map_err(|error| error.to_string())?;
    git(
        &root,
        &[
            "config",
            "core.excludesFile",
            excludes.to_str().ok_or("non-utf8 excludes path")?,
        ],
    )?;
    std::fs::create_dir(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    for (path, content) in files {
        std::fs::write(root.join(path), content).map_err(|error| error.to_string())?;
    }
    git(&root, &["add", "."])?;
    Ok(scratch)
}

#[test]
fn commit_hook_entry_analyzes_the_first_commit_instead_of_refusing_an_unborn_head()
-> Result<(), String> {
    let hooks = hooks(&manifest()?)?;
    let scratch = fresh_repo_with_staged(&[("src/lib.rs", BASE_SOURCE.to_string())])?;
    let out = run_entry(&scratch.0, &hook(&hooks, "ripr")?.entry)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stdout}\n{stderr}");
    assert!(
        !stderr.contains("does not resolve to a commit") && !stderr.contains("no commits yet"),
        "{stderr}"
    );
    // The staged file is the change being committed, so it is the analyzed
    // diff: its source shows up in the report, not a refusal.
    assert!(stdout.contains("src/lib.rs"), "{stdout}");
    assert!(stdout.contains("x > 10"), "{stdout}");
    Ok(())
}

#[test]
fn unborn_head_keeps_other_bases_refused() -> Result<(), String> {
    let scratch = fresh_repo_with_staged(&[("src/lib.rs", BASE_SOURCE.to_string())])?;
    let out = run_entry(&scratch.0, "ripr check --worktree --base main --quiet")?;
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    Ok(())
}

#[test]
fn oversized_first_commit_refusal_names_the_hook_bypass_and_scoping() -> Result<(), String> {
    let hooks = hooks(&manifest()?)?;
    let mut generated = String::new();
    for index in 0..2100 {
        generated.push_str(&format!(
            "pub fn generated_{index}() -> i32 {{ {index} }}\n"
        ));
    }
    let scratch = fresh_repo_with_staged(&[("src/lib.rs", generated)])?;
    let out = run_entry(&scratch.0, &hook(&hooks, "ripr")?.entry)?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    // Still could-not-complete (exit 2), never a silent pass.
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("diff_scope_oversized"), "{stderr}");
    assert!(stderr.contains("SKIP=ripr git commit"), "{stderr}");
    assert!(stderr.contains("--path <glob>"), "{stderr}");
    assert!(stderr.contains("--exclude <glob>"), "{stderr}");
    Ok(())
}
