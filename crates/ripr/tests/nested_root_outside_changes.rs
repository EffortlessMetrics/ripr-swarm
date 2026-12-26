//! #16956: `ripr check` run from a nested crate (its own `Cargo.toml`, not a
//! workspace member) has an empty diff at that root while the repository has
//! edits elsewhere. The next action must name the root-bound command that sees
//! them instead of telling the user to edit a tracked source file.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    top: PathBuf,
}

impl Fixture {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let top = std::env::temp_dir().join(format!(
            "ripr nested-root-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        for dir in ["src", "sub/src"] {
            std::fs::create_dir_all(top.join(dir)).map_err(|e| e.to_string())?;
        }
        let manifest = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n")
        };
        let write = |path: &str, text: String| {
            std::fs::write(top.join(path), text).map_err(|e| e.to_string())
        };
        write("Cargo.toml", manifest("outer"))?;
        write(
            "sub/Cargo.toml",
            format!("{}\n[workspace]\n", manifest("inner")),
        )?;
        write(
            "src/lib.rs",
            "pub fn f(x: i32) -> i32 {\n    x\n}\n".to_string(),
        )?;
        write("sub/src/lib.rs", "pub fn g() {}\n".to_string())?;
        let fixture = Self { top };
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["commit", "-q", "-m", "init"],
        ] {
            fixture.git(args)?;
        }
        Ok(fixture)
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let status = Command::new("git")
            .args(["-c", "user.email=a@b.c", "-c", "user.name=a"])
            .args(args)
            .current_dir(&self.top)
            .status()
            .map_err(|e| e.to_string())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| format!("git {args:?} failed"))
    }

    fn edit_outer(&self) -> Result<(), String> {
        std::fs::write(
            self.top.join("src/lib.rs"),
            "pub fn f(x: i32) -> i32 {\n    x + 1\n}\n",
        )
        .map_err(|e| e.to_string())
    }

    fn edit_inner(&self) -> Result<(), String> {
        std::fs::write(
            self.top.join("sub/src/lib.rs"),
            "pub fn g() -> i32 {\n    2\n}\n",
        )
        .map_err(|e| e.to_string())
    }

    fn stderr_from(&self, dir: &Path, extra: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .arg("check")
            .args(extra)
            .current_dir(dir)
            .output()
            .map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&output.stderr).into_owned())
    }

    fn check_from(&self, dir: &Path, extra: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .arg("check")
            .args(extra)
            .current_dir(dir)
            .output()
            .map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.top);
    }
}

#[test]
fn worktree_edit_outside_nested_root_is_named_with_the_root_command() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.edit_outer()?;
    let stdout = fixture.check_from(&fixture.top.join("sub"), &[])?;
    assert!(stdout.contains("`src/lib.rs`"), "{stdout}");
    assert!(stdout.contains("ripr check --root "), "{stdout}");
    // The fixture path has a space, so the printed root must stay one
    // shell argument when pasted.
    if cfg!(unix) {
        let top = std::fs::canonicalize(&fixture.top).map_err(|e| e.to_string())?;
        let quoted = format!("ripr check --root '{}'", top.display());
        assert!(stdout.contains(&quoted), "expected {quoted} in: {stdout}");
    }
    assert!(!stdout.contains("edit a tracked source file"), "{stdout}");
    // The command it names does see the edit.
    let seen = fixture.check_from(&fixture.top, &[])?;
    assert!(!seen.contains("Nothing to check"), "{seen}");
    Ok(())
}

#[test]
fn committed_change_outside_nested_root_is_named_against_the_default_base() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.git(&["checkout", "-q", "-b", "feature"])?;
    fixture.edit_outer()?;
    fixture.git(&["commit", "-q", "-am", "change"])?;
    let stdout = fixture.check_from(&fixture.top.join("sub"), &[])?;
    assert!(stdout.contains("`src/lib.rs`"), "{stdout}");
    assert!(stdout.contains("ripr check --root "), "{stdout}");
    Ok(())
}

#[test]
fn clean_repository_keeps_the_original_next_action() -> Result<(), String> {
    let fixture = Fixture::create()?;
    let stdout = fixture.check_from(&fixture.top.join("sub"), &[])?;
    assert!(stdout.contains("edit a tracked source file"), "{stdout}");
    assert!(!stdout.contains("changed elsewhere"), "{stdout}");
    Ok(())
}

#[test]
fn outside_commit_is_named_under_diff_relative_config() -> Result<(), String> {
    // A user's `diff.relative = true` would make `git diff --name-only` from
    // the nested root print root-relative paths and drop the outside change.
    let fixture = Fixture::create()?;
    fixture.git(&["config", "diff.relative", "true"])?;
    fixture.git(&["checkout", "-q", "-b", "feature"])?;
    fixture.edit_outer()?;
    fixture.git(&["commit", "-q", "-am", "change"])?;
    let stdout = fixture.check_from(&fixture.top.join("sub"), &[])?;
    assert!(stdout.contains("`src/lib.rs`"), "{stdout}");
    assert!(stdout.contains("ripr check --root "), "{stdout}");
    Ok(())
}

#[test]
fn explicit_source_or_base_gets_no_bare_root_advice() -> Result<(), String> {
    // The advice names `ripr check --root <top> --base <base>`, which keeps
    // the default source. After --committed --base X (or --path) that
    // command would analyze a different file set, so no hint is given.
    let fixture = Fixture::create()?;
    fixture.git(&["branch", "review-base"])?;
    fixture.git(&["checkout", "-q", "-b", "feature"])?;
    std::fs::write(fixture.top.join("src/committed.rs"), "pub fn c() {}\n")
        .map_err(|e| e.to_string())?;
    fixture.git(&["add", "src/committed.rs"])?;
    fixture.git(&["commit", "-q", "-m", "committed"])?;
    fixture.edit_outer()?;
    let sub = fixture.top.join("sub");
    for extra in [
        &["--committed", "--base", "review-base", "--format", "json"][..],
        &["--base", "review-base", "--format", "json"],
        &["--worktree", "--format", "json"],
        &["--path", "src", "--format", "json"],
    ] {
        let stderr = fixture.stderr_from(&sub, extra)?;
        assert!(!stderr.contains("changed elsewhere"), "{extra:?}: {stderr}");
    }
    // A default-scope rerun on a dirty tree diffs the working tree against
    // the merge base, so it sees the committed and the edited file.
    let stderr = fixture.stderr_from(&sub, &["--format", "json"])?;
    assert!(stderr.contains("`src/lib.rs`"), "{stderr}");
    assert!(stderr.contains("`src/committed.rs`"), "{stderr}");
    let stdout = fixture.check_from(&sub, &[])?;
    assert!(stdout.contains("2 file(s) changed elsewhere"), "{stdout}");
    let seen = fixture.stderr_from(&fixture.top, &["--format", "json"])?;
    let report = fixture.check_from(&fixture.top, &["--format", "json"])?;
    assert!(
        report.contains("src/committed.rs") && report.contains("src/lib.rs"),
        "{report}\n{seen}"
    );
    // On a clean tree it reads `base...HEAD`: name the committed file.
    fixture.git(&["checkout", "--", "src/lib.rs"])?;
    let stdout = fixture.check_from(&sub, &[])?;
    assert!(stdout.contains("`src/committed.rs`"), "{stdout}");
    assert!(!stdout.contains("`src/lib.rs`"), "{stdout}");
    Ok(())
}

#[test]
fn a_committed_file_restored_in_the_worktree_is_not_named() -> Result<(), String> {
    // The dirty-tree rerun diffs the working tree against the merge base, so a
    // file changed in a commit and then restored in the worktree is not in it.
    let fixture = Fixture::create()?;
    std::fs::write(fixture.top.join("src/restored.rs"), "pub fn r() {}\n")
        .map_err(|e| e.to_string())?;
    fixture.git(&["add", "src/restored.rs"])?;
    fixture.git(&["commit", "-q", "-m", "restored base"])?;
    fixture.git(&["checkout", "-q", "-b", "feature"])?;
    std::fs::write(fixture.top.join("src/restored.rs"), "pub fn r() { () }\n")
        .map_err(|e| e.to_string())?;
    std::fs::write(fixture.top.join("src/before.rs"), "pub fn b() {}\n")
        .map_err(|e| e.to_string())?;
    fixture.git(&["add", "-A"])?;
    fixture.git(&["commit", "-q", "-m", "feature"])?;
    std::fs::write(fixture.top.join("src/restored.rs"), "pub fn r() {}\n")
        .map_err(|e| e.to_string())?;
    fixture.edit_outer()?;
    let stderr = fixture.stderr_from(&fixture.top.join("sub"), &["--format", "json"])?;
    assert!(stderr.contains("2 file(s) changed elsewhere"), "{stderr}");
    assert!(stderr.contains("`src/before.rs`"), "{stderr}");
    assert!(stderr.contains("`src/lib.rs`"), "{stderr}");
    assert!(!stderr.contains("restored.rs"), "{stderr}");
    // The suggested rerun reads the same net set.
    let report = fixture.check_from(&fixture.top, &["--format", "json"])?;
    assert!(!report.contains("restored.rs"), "{report}");
    assert!(report.contains("src/lib.rs"), "{report}");
    Ok(())
}

#[test]
fn a_committed_rename_outside_the_root_is_named_once() -> Result<(), String> {
    // The rerun detects renames and reports one changed file at the new path.
    let fixture = Fixture::create()?;
    fixture.git(&["checkout", "-q", "-b", "feature"])?;
    std::fs::create_dir_all(fixture.top.join("lib2")).map_err(|e| e.to_string())?;
    fixture.git(&["mv", "src/lib.rs", "lib2/new.rs"])?;
    fixture.git(&["commit", "-q", "-m", "move"])?;
    let stderr = fixture.stderr_from(&fixture.top.join("sub"), &["--format", "json"])?;
    assert!(stderr.contains("1 file(s) changed elsewhere"), "{stderr}");
    assert!(stderr.contains("`lib2/new.rs`"), "{stderr}");
    Ok(())
}

#[test]
fn edited_renames_are_named_once_under_a_low_rename_limit() -> Result<(), String> {
    // An ambient `diff.renameLimit=1` would turn two edited renames into four
    // paths; the rerun pins its own limit and reports two renamed files.
    let fixture = Fixture::create()?;
    let body = "pub fn a() -> i32 {\n    1\n}\npub fn b() -> i32 {\n    2\n}\npub fn c() -> i32 {\n    3\n}\n";
    for name in ["one", "two"] {
        std::fs::write(fixture.top.join(format!("src/{name}.rs")), body)
            .map_err(|e| e.to_string())?;
    }
    fixture.git(&["add", "-A"])?;
    fixture.git(&["commit", "-q", "-m", "two files"])?;
    fixture.git(&["config", "diff.renameLimit", "1"])?;
    fixture.git(&["checkout", "-q", "-b", "feature"])?;
    std::fs::create_dir_all(fixture.top.join("moved")).map_err(|e| e.to_string())?;
    for name in ["one", "two"] {
        // A new basename: same-basename pairs skip the rename limit.
        fixture.git(&[
            "mv",
            &format!("src/{name}.rs"),
            &format!("moved/x{name}.rs"),
        ])?;
        std::fs::write(
            fixture.top.join(format!("moved/x{name}.rs")),
            body.replace("    3", "    4"),
        )
        .map_err(|e| e.to_string())?;
    }
    fixture.git(&["commit", "-q", "-am", "move and edit"])?;
    let stderr = fixture.stderr_from(&fixture.top.join("sub"), &["--format", "json"])?;
    assert!(stderr.contains("2 file(s) changed elsewhere"), "{stderr}");
    assert!(stderr.contains("`moved/xone.rs`"), "{stderr}");
    assert!(!stderr.contains("src/one.rs"), "{stderr}");
    Ok(())
}

const PARTIAL_NOTE: &str = "were not analyzed. Run `ripr check --root ";

#[test]
fn root_with_findings_names_changed_files_outside_it_in_human_output() -> Result<(), String> {
    // #17537: the root's own file is analyzed and has findings, while an edit
    // elsewhere in the repository is left out. The result must not read as
    // complete for the whole diff.
    let fixture = Fixture::create()?;
    fixture.edit_outer()?;
    fixture.edit_inner()?;
    let stdout = fixture.check_from(&fixture.top.join("sub"), &[])?;
    assert!(
        stdout.contains("Analysis outcome: findings below"),
        "{stdout}"
    );
    assert!(stdout.contains("Scope note: 1 file(s) changed elsewhere in this repository (`src/lib.rs`) are outside the analysis root"), "{stdout}");
    assert!(stdout.contains(PARTIAL_NOTE), "{stdout}");
    assert!(stdout.contains("to analyze them too"), "{stdout}");
    assert!(!stdout.contains("has no changes"), "{stdout}");
    let outcome = stdout.find("Analysis outcome:").unwrap_or(usize::MAX);
    let note = stdout.find("Scope note: 1 file(s)").unwrap_or(0);
    assert!(outcome < note, "{stdout}");
    Ok(())
}

#[test]
fn root_with_findings_prints_the_stderr_note_and_keeps_json_stdout_valid() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.edit_outer()?;
    fixture.edit_inner()?;
    let sub = fixture.top.join("sub");
    let stderr = fixture.stderr_from(&sub, &["--format", "json"])?;
    assert!(
        stderr.contains("1 file(s) changed elsewhere in this repository (`src/lib.rs`) are outside the analysis root"),
        "{stderr}"
    );
    assert!(stderr.contains(PARTIAL_NOTE), "{stderr}");
    assert!(!stderr.contains("has no changes"), "{stderr}");
    let stdout = fixture.check_from(&sub, &["--format", "json"])?;
    assert!(stdout.trim_start().starts_with('{'), "{stdout}");
    assert!(stdout.trim_end().ends_with('}'), "{stdout}");
    assert!(!stdout.contains("changed elsewhere"), "{stdout}");
    assert!(stdout.contains("\"findings\""), "{stdout}");
    Ok(())
}

/// #19556: agent stdout carries the fact too, as one `scope=` record, so an
/// agent that reads stdout alone sees that part of the diff was left out.
#[test]
fn agent_stdout_names_the_outside_files_with_a_scope_record() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.edit_outer()?;
    let sub = fixture.top.join("sub");
    // Unchanged root: the outside files are the only changes.
    let stdout = fixture.check_from(&sub, &["--format", "agent"])?;
    assert!(
        stdout.contains(
            "\nscope=outside_root_only|outside_root=1|files=src/lib.rs|rerun=ripr check --root "
        ),
        "{stdout}"
    );
    // A changed root: the result covers part of the diff.
    fixture.edit_inner()?;
    let stdout = fixture.check_from(&sub, &["--format", "agent"])?;
    assert!(
        stdout.contains("\nscope=partial|outside_root=1|files=src/lib.rs|rerun=ripr check --root "),
        "{stdout}"
    );
    assert_eq!(stdout.matches("\nscope=").count(), 1, "{stdout}");
    // Run from the top level, nothing is outside the root.
    let stdout = fixture.check_from(&fixture.top, &["--format", "agent"])?;
    assert!(!stdout.contains("\nscope="), "{stdout}");
    Ok(())
}

#[test]
fn root_with_findings_and_no_outside_changes_has_no_scope_note() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.edit_inner()?;
    let sub = fixture.top.join("sub");
    let stdout = fixture.check_from(&sub, &[])?;
    assert!(stdout.contains("Analysis outcome:"), "{stdout}");
    assert!(!stdout.contains("changed elsewhere"), "{stdout}");
    let stderr = fixture.stderr_from(&sub, &["--format", "json"])?;
    assert!(!stderr.contains("changed elsewhere"), "{stderr}");
    Ok(())
}

#[test]
fn explicit_base_keeps_the_scope_note_off_when_the_root_has_findings() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.git(&["branch", "review-base"])?;
    fixture.edit_outer()?;
    fixture.edit_inner()?;
    let sub = fixture.top.join("sub");
    let stdout = fixture.check_from(&sub, &["--base", "review-base"])?;
    assert!(stdout.contains("Analysis outcome:"), "{stdout}");
    assert!(!stdout.contains("changed elsewhere"), "{stdout}");
    let stderr = fixture.stderr_from(&sub, &["--base", "review-base", "--format", "json"])?;
    assert!(!stderr.contains("changed elsewhere"), "{stderr}");
    Ok(())
}

/// #17537: when every finding in the root reads as noticed by a test, the
/// all-clear wording is withheld while changed files outside the root were
/// left out. The same root without the outside edit is the control: it does
/// print the all-clear.
#[test]
fn an_all_clear_root_is_not_an_all_clear_while_outside_files_are_left_out() -> Result<(), String> {
    let fixture = Fixture::create()?;
    let inner = |step: i32| {
        format!(
            "pub fn g(x: i32) -> i32 {{\n    x + {step}\n}}\n\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn g_adds_the_step() {{\n        assert_eq!(super::g(1), {});\n    }}\n}}\n",
            1 + step
        )
    };
    let inner_path = fixture.top.join("sub/src/lib.rs");
    std::fs::write(&inner_path, inner(1)).map_err(|e| e.to_string())?;
    fixture.git(&["commit", "-q", "-am", "tested inner"])?;
    std::fs::write(&inner_path, inner(2)).map_err(|e| e.to_string())?;
    let sub = fixture.top.join("sub");
    let alone = fixture.check_from(&sub, &[])?;
    assert!(alone.contains("Safe next action: none needed"), "{alone}");
    assert!(!alone.contains("Scope note:"), "{alone}");

    fixture.edit_outer()?;
    let partial = fixture.check_from(&sub, &[])?;
    assert!(partial.contains("Scope note: 1 file(s)"), "{partial}");
    assert!(!partial.contains("none needed"), "{partial}");
    Ok(())
}

/// #17537: `human-full` renders the scope note on stdout, so it does not also
/// get the stderr copy.
#[test]
fn human_full_states_the_partial_scope_once() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.edit_outer()?;
    fixture.edit_inner()?;
    let sub = fixture.top.join("sub");
    let stdout = fixture.check_from(&sub, &["--format", "human-full"])?;
    let stderr = fixture.stderr_from(&sub, &["--format", "human-full"])?;
    assert_eq!(stdout.matches(PARTIAL_NOTE).count(), 1, "{stdout}");
    assert_eq!(stderr.matches(PARTIAL_NOTE).count(), 0, "{stderr}");
    Ok(())
}

/// The nested root's own `ripr.toml` can pick a different comparison base
/// than the top level would. The outside files are listed against the nested
/// run's base, so the suggested rerun must carry that base: a bare
/// `ripr check --root <top>` here compares against `main`, which already holds
/// the outer change, and would not read the file the note names.
#[test]
fn the_suggested_rerun_reads_the_named_file_when_the_nested_base_differs() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.git(&["branch", "develop"])?;
    std::fs::write(
        fixture.top.join("sub/ripr.toml"),
        "[analysis]\nbase_ref = \"develop\"\n",
    )
    .map_err(|e| e.to_string())?;
    fixture.edit_outer()?;
    fixture.git(&["add", "-A"])?;
    fixture.git(&["commit", "-q", "-m", "outer on main"])?;
    fixture.git(&["checkout", "-q", "-b", "feature"])?;
    fixture.edit_inner()?;
    fixture.git(&["commit", "-q", "-am", "inner on feature"])?;

    let stdout = fixture.check_from(&fixture.top.join("sub"), &[])?;
    assert!(stdout.contains("Scope note: 1 file(s)"), "{stdout}");
    assert!(stdout.contains("(`src/lib.rs`)"), "{stdout}");
    assert!(stdout.contains(" --base develop`"), "{stdout}");

    // The rerun the note names reads the named file; the bare top-level run
    // (the control) does not.
    let rerun = fixture.check_from(&fixture.top, &["--base", "develop", "--format", "json"])?;
    assert!(rerun.contains("\"src/lib.rs\""), "{rerun}");
    let bare = fixture.check_from(&fixture.top, &["--format", "json"])?;
    assert!(!bare.contains("\"src/lib.rs\""), "{bare}");
    Ok(())
}
