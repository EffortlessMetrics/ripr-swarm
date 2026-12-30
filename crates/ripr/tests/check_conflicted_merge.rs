//! Mid-merge `ripr check` and `ripr doctor`: the conflict region of an
//! unmerged Rust file is not read as changes, so no finding is offered from it
//! (a wrong actionable signal is worse than a missed one), the run is
//! incomplete (exit 2), and doctor names the in-progress merge with the next
//! step. The live loader reads the worktree with zero-context hunks, which
//! split `<<<<<<<` from `=======`/`>>>>>>>` when the line between them equals
//! the base; this drives the real binary so that production path is exercised.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(root: &Path, args: &[&str]) -> Result<std::process::ExitStatus, String> {
    Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map(|output| output.status)
        .map_err(|error| format!("spawn git {args:?}: {error}"))
}

fn git_ok(root: &Path, args: &[&str]) -> Result<(), String> {
    git(root, args)?
        .success()
        .then_some(())
        .ok_or_else(|| format!("git {args:?} failed"))
}

const LIB: &str = "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n\n\
#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn adult() {\n        \
assert!(is_adult(30));\n    }\n}\n";

/// A Cargo crate whose `main` and `feat` branches both edit the one body line,
/// left on `main` before any merge.
fn diverged(label: &str) -> Result<Scratch, String> {
    diverged_with(label, false)
}

/// `remove_helper` also deletes an unrelated, base-tested helper on `main`, so
/// a run carries a removed-code finding next to the conflict (#18008: the
/// removed-code summary must not lead `Start here`).
fn diverged_with(label: &str, remove_helper: bool) -> Result<Scratch, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-conflicted-merge-{label}-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let scratch = Scratch(root.clone());
    git_ok(&root, &["init", "-q", "-b", "main"])?;
    git_ok(&root, &["config", "user.email", "ripr@example.invalid"])?;
    git_ok(&root, &["config", "user.name", "ripr tests"])?;
    git_ok(&root, &["config", "merge.conflictStyle", "merge"])?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"conflicted\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join(".gitignore"), "/target\n/ripr.toml\n")
        .map_err(|error| error.to_string())?;
    let base_lib = if remove_helper {
        LIB.replace(
            "\n#[cfg(test)]",
            "\npub fn gone(a: u32) -> u32 {\n    if a > 3 { a + 1 } else { a }\n}\n\n#[cfg(test)]",
        )
    } else {
        LIB.to_string()
    };
    std::fs::write(root.join("src/lib.rs"), &base_lib).map_err(|error| error.to_string())?;
    git_ok(&root, &["add", "."])?;
    git_ok(&root, &["commit", "-q", "-m", "base"])?;
    git_ok(&root, &["checkout", "-q", "-b", "feat"])?;
    std::fs::write(root.join("src/lib.rs"), base_lib.replace(">= 18", "> 18"))
        .map_err(|error| error.to_string())?;
    git_ok(&root, &["commit", "-q", "-am", "feat"])?;
    git_ok(&root, &["checkout", "-q", "main"])?;
    let mut main_lib = base_lib.replace(">= 18", ">= 21");
    if remove_helper {
        main_lib = main_lib.replace(
            "pub fn gone(a: u32) -> u32 {\n    if a > 3 { a + 1 } else { a }\n}\n\n",
            "",
        );
    }
    std::fs::write(root.join("src/lib.rs"), main_lib).map_err(|error| error.to_string())?;
    git_ok(&root, &["commit", "-q", "-am", "main"])?;
    Ok(scratch)
}

/// [`diverged`], merged so that `src/lib.rs` is left unmerged with the
/// unchanged signature line before and the unchanged closing brace after the
/// conflict region.
fn conflicted_merge(label: &str) -> Result<Scratch, String> {
    conflicted_merge_with(label, false)
}

/// [`conflicted_merge`] over [`diverged_with`].
fn conflicted_merge_with(label: &str, remove_helper: bool) -> Result<Scratch, String> {
    let scratch = diverged_with(label, remove_helper)?;
    let root = scratch.0.clone();
    if git(&root, &["merge", "feat"])?.success() {
        return Err("fixture: the merge was expected to conflict".to_string());
    }
    let unmerged = Command::new("git")
        .current_dir(&root)
        .args(["ls-files", "-u"])
        .output()
        .map_err(|error| error.to_string())?;
    if unmerged.stdout.is_empty() {
        return Err("fixture: expected an unmerged src/lib.rs".to_string());
    }
    let text = std::fs::read_to_string(root.join("src/lib.rs")).map_err(|e| e.to_string())?;
    if !text.contains("<<<<<<<") || !text.contains(">>>>>>>") {
        return Err("fixture: expected conflict markers in src/lib.rs".to_string());
    }
    Ok(scratch)
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(args)
        .arg("--root")
        .arg(root)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

#[test]
fn conflicted_rust_file_offers_no_findings_and_check_exits_incomplete() -> Result<(), String> {
    let scratch = conflicted_merge("check")?;
    let json = ripr(&scratch.0, &["check", "--format", "json"])?;
    let stdout = String::from_utf8_lossy(&json.stdout);
    // The incomplete-analysis exit contract (docs/EXIT_CODES.md) is unchanged.
    assert_eq!(json.status.code(), Some(2), "stdout: {stdout}");
    assert!(
        stdout.contains("\"kind\":\"unresolved_conflict_markers\""),
        "the conflict limitation must stay typed and visible: {stdout}"
    );
    assert!(
        stdout.contains("\"findings\":0") && stdout.contains("\"probes\":0"),
        "no finding or probe may come from a conflict region: {stdout}"
    );

    let human = ripr(&scratch.0, &["check"])?;
    let text = String::from_utf8_lossy(&human.stdout);
    assert_eq!(human.status.code(), Some(2), "stdout: {text}");
    assert!(text.contains("0 changed behaviors checked"), "{text}");
    assert!(
        !text.contains("Next step:") && !text.contains("Changed behavior:"),
        "no actionable repair signal from conflicted lines: {text}"
    );
    Ok(())
}

#[test]
fn doctor_names_the_in_progress_merge_and_its_next_step() -> Result<(), String> {
    let scratch = conflicted_merge("doctor")?;
    let output = ripr(&scratch.0, &["doctor"])?;
    let text = String::from_utf8_lossy(&output.stdout);
    for needle in ["mid-merge", "git merge --continue", "git merge --abort"] {
        assert!(text.contains(needle), "doctor must say {needle:?}: {text}");
    }

    // Negative control: the same repository after the merge is aborted says
    // nothing about an operation in progress.
    git_ok(&scratch.0, &["merge", "--abort"])?;
    let clean = ripr(&scratch.0, &["doctor"])?;
    let clean_text = String::from_utf8_lossy(&clean.stdout);
    assert!(!clean_text.contains("mid-merge"), "{clean_text}");
    Ok(())
}

/// `git am` keeps its state in `rebase-apply`, the directory an apply-backend
/// rebase also uses. Doctor and the check-time warning must name the `am` and
/// its own commands: Git refuses `git rebase --continue` during an `am`.
#[test]
fn doctor_names_an_interrupted_git_am_not_a_rebase() -> Result<(), String> {
    let scratch = diverged("am")?;
    let root = &scratch.0;
    let patches = root.join("target").join("patches");
    let patches_arg = patches.to_string_lossy().to_string();
    git_ok(
        root,
        &["format-patch", "-q", "-1", "feat", "-o", &patches_arg],
    )?;
    let patch = std::fs::read_dir(&patches)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "patch"))
        .ok_or("fixture: format-patch wrote no patch")?;
    let patch_arg = patch.to_string_lossy().to_string();
    if git(root, &["am", "-q", &patch_arg])?.success() {
        return Err("fixture: git am was expected to stop on the conflicting patch".to_string());
    }

    let output = ripr(root, &["doctor"])?;
    let text = String::from_utf8_lossy(&output.stdout);
    for needle in ["mid-am", "git am --continue", "git am --abort"] {
        assert!(text.contains(needle), "doctor must say {needle:?}: {text}");
    }
    assert!(
        !text.contains("git rebase --continue"),
        "an am is not a rebase: {text}"
    );
    let check = ripr(root, &["check", "--base", "HEAD", "--format", "json"])?;
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(
        stderr.contains("mid-am") && !stderr.contains("mid-rebase"),
        "{stderr}"
    );

    // Negative control: once the am is aborted, nothing is in progress.
    git_ok(root, &["am", "--abort"])?;
    let clean = ripr(root, &["doctor"])?;
    let clean_text = String::from_utf8_lossy(&clean.stdout);
    assert!(!clean_text.contains("mid-am"), "{clean_text}");
    Ok(())
}

/// A conflicted `git revert` leaves `REVERT_HEAD`; doctor names the revert and
/// its commands, and the check-time warning discloses it.
#[test]
fn doctor_names_an_interrupted_revert() -> Result<(), String> {
    let scratch = diverged("revert")?;
    let root = &scratch.0;
    std::fs::write(root.join("src/lib.rs"), LIB.replace(">= 18", ">= 25"))
        .map_err(|error| error.to_string())?;
    git_ok(root, &["commit", "-q", "-am", "later"])?;
    if git(root, &["revert", "--no-edit", "HEAD~1"])?.success() {
        return Err("fixture: the revert was expected to conflict".to_string());
    }

    let output = ripr(root, &["doctor"])?;
    let text = String::from_utf8_lossy(&output.stdout);
    for needle in ["mid-revert", "git revert --continue", "git revert --abort"] {
        assert!(text.contains(needle), "doctor must say {needle:?}: {text}");
    }
    let check = ripr(root, &["check", "--base", "HEAD", "--format", "json"])?;
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(stderr.contains("mid-revert"), "{stderr}");

    git_ok(root, &["revert", "--abort"])?;
    let clean = ripr(root, &["doctor"])?;
    let clean_text = String::from_utf8_lossy(&clean.stdout);
    assert!(!clean_text.contains("mid-revert"), "{clean_text}");
    Ok(())
}

/// The `Start here` block of the bounded human report: its heading through
/// the next blank line.
fn start_here(text: &str) -> String {
    let mut lines = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if line == "Start here:" {
            inside = true;
        } else if inside && line.is_empty() {
            break;
        }
        if inside {
            lines.push(line);
        }
    }
    lines.join("\n")
}

fn human_start_here(root: &Path, base: &str) -> Result<(Option<i32>, String), String> {
    let output = ripr(root, &["check", "--base", base])?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok((output.status.code(), start_here(&text)))
}

#[test]
fn start_here_leads_with_the_merge_in_progress_before_the_removed_code_summary()
-> Result<(), String> {
    let scratch = conflicted_merge_with("start-merge", true)?;
    let (code, block) = human_start_here(&scratch.0, "HEAD~1")?;
    assert_eq!(code, Some(2), "{block}");
    let interrupted = block
        .find("merge in progress")
        .ok_or_else(|| format!("Start here must name the merge in progress: {block}"))?;
    for needle in [
        "git merge --continue",
        "git merge --abort",
        "rerun `ripr check`",
    ] {
        assert!(block.contains(needle), "missing {needle:?}: {block}");
    }
    let removed = block
        .find("removed code")
        .ok_or_else(|| format!("fixture must still carry the removed-code summary: {block}"))?;
    assert!(interrupted < removed, "operation must lead: {block}");
    assert!(
        block
            .lines()
            .nth(1)
            .is_some_and(|line| line.contains("merge in progress")),
        "the operation line is the first line under Start here: {block}"
    );

    // Control: after the merge is aborted there is no conflict limitation and
    // the operation line is gone.
    git_ok(&scratch.0, &["merge", "--abort"])?;
    let (_, aborted) = human_start_here(&scratch.0, "HEAD~1")?;
    assert!(!aborted.contains("in progress"), "{aborted}");
    Ok(())
}

#[test]
fn start_here_names_a_rebase_stopped_on_a_conflict() -> Result<(), String> {
    let scratch = conflicted_merge_with("start-rebase", true)?;
    git_ok(&scratch.0, &["merge", "--abort"])?;
    git_ok(&scratch.0, &["checkout", "-q", "feat"])?;
    if git(&scratch.0, &["rebase", "main"])?.success() {
        return Err("fixture: the rebase was expected to stop on a conflict".to_string());
    }
    let (code, block) = human_start_here(&scratch.0, "main~1")?;
    assert_eq!(code, Some(2), "{block}");
    for needle in [
        "rebase in progress",
        "git rebase --continue",
        "git rebase --abort",
    ] {
        assert!(block.contains(needle), "missing {needle:?}: {block}");
    }
    assert!(!block.contains("merge in progress"), "{block}");
    Ok(())
}

#[test]
fn start_here_is_unchanged_without_an_operation_or_conflict_markers() -> Result<(), String> {
    // A mid-merge run keeps its machine contract: only the human block gains
    // the operation line.
    let scratch = conflicted_merge_with("start-machine", true)?;
    let json = ripr(
        &scratch.0,
        &["check", "--base", "HEAD~1", "--format", "json"],
    )?;
    let stdout = String::from_utf8_lossy(&json.stdout);
    assert_eq!(json.status.code(), Some(2), "{stdout}");
    assert!(!stdout.contains("in progress"), "{stdout}");
    assert!(stdout.contains("\"kind\":\"unresolved_conflict_markers\""));
    Ok(())
}
