//! #17363 item 10: with no default base (a `trunk`-only repository), doctor's
//! first command names a base that resolves there, never a `REF` placeholder,
//! and running it as printed does not stop on the missing default base.

use std::path::{Path, PathBuf};
use std::process::Command;

const FIRST_COMMAND: &str = "- Recommended first command: ";
const LIB: &str = "pub fn f(a: u32) -> bool {\n    a >= 10\n}\n";
const EDITED_LIB: &str = "pub fn f(a: u32) -> bool {\n    a > 10\n}\n";

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .args([
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .env("GIT_AUTHOR_NAME", "ripr")
        .env("GIT_AUTHOR_EMAIL", "ripr@example.invalid")
        .env("GIT_COMMITTER_NAME", "ripr")
        .env("GIT_COMMITTER_EMAIL", "ripr@example.invalid")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .current_dir(root)
        .output()
        .map_err(|error| format!("run git {args:?}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

/// Exit code, stdout and stderr of the built binary run in `root`.
fn ripr(root: &Path, args: &[&str]) -> Result<(Option<i32>, String, String), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .current_dir(root)
        .output()
        .map_err(|error| format!("run ripr {args:?}: {error}"))?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

fn write(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    std::fs::write(root.join(relative), contents)
        .map_err(|error| format!("write {relative}: {error}"))
}

fn commit(root: &Path) -> Result<(), String> {
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-qm", "change"])
}

fn fresh_dir(label: &str) -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("doctor-base-{label}-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|error| format!("clear {label}: {error}"))?;
    }
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir: {error}"))?;
    Ok(root)
}

/// A crate with one commit on `branch`, in its own Git repository.
fn repository(label: &str, branch: &str) -> Result<PathBuf, String> {
    let root = fresh_dir(label)?;
    git(&root, &["init", "-q", "-b", branch])?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write(&root, ".gitignore", "target/\n")?;
    write(&root, "src/lib.rs", LIB)?;
    commit(&root)?;
    Ok(root)
}

fn second_commit(root: &Path) -> Result<(), String> {
    write(root, "src/lib.rs", EDITED_LIB)?;
    commit(root)
}

/// Assert doctor's first command and run it exactly as printed. Returns the
/// doctor screen and the replayed check's stdout.
fn recommended_runs(root: &Path, expected: &str) -> Result<(String, String), String> {
    let mut screens = None;
    for args in [&["doctor"][..], &["doctor", "-v"]] {
        let (code, doctor, stderr) = ripr(root, args)?;
        if code != Some(0) {
            return Err(format!("{args:?} exited {code:?}: {doctor}{stderr}"));
        }
        if doctor.contains("--base REF\n") || doctor.contains("replace `REF`") {
            return Err(format!("{args:?} printed a placeholder base: {doctor}"));
        }
        let command = doctor
            .lines()
            .find_map(|line| line.strip_prefix(FIRST_COMMAND))
            .ok_or_else(|| format!("{args:?} recommended nothing: {doctor}"))?;
        if command != expected {
            return Err(format!("expected {expected:?}, got {command:?}: {doctor}"));
        }
        screens.get_or_insert(doctor);
    }
    let words: Vec<&str> = expected.split_whitespace().skip(1).collect();
    let (code, check, stderr) = ripr(root, &words)?;
    if code != Some(0) || stderr.contains("could not resolve a default base") {
        return Err(format!("{expected:?} exited {code:?}: {check}{stderr}"));
    }
    Ok((screens.unwrap_or_default(), check))
}

fn cleanup(root: &Path) -> Result<(), String> {
    std::fs::remove_dir_all(root).map_err(|error| format!("cleanup: {error}"))
}

#[test]
fn one_commit_is_said_plainly_and_reads_an_uncommitted_edit() -> Result<(), String> {
    let root = repository("one-commit", "trunk")?;
    let (doctor, _) = recommended_runs(&root, "ripr check --base HEAD --worktree")?;
    if !doctor.contains("this branch has one commit") {
        return Err(format!("the single commit is not named: {doctor}"));
    }
    // The note's claim: an uncommitted tracked edit is enough.
    write(&root, "src/lib.rs", EDITED_LIB)?;
    let (_, check) = recommended_runs(&root, "ripr check --base HEAD --worktree")?;
    if !check.contains("Counts: 1 changed file,") {
        return Err(format!("the uncommitted edit was not read: {check}"));
    }
    cleanup(&root)
}

#[test]
fn two_commits_compare_the_last_commit() -> Result<(), String> {
    let root = repository("two-commits", "trunk")?;
    second_commit(&root)?;
    let (_, check) = recommended_runs(&root, "ripr check --base HEAD~1")?;
    if !check.contains("Counts: 1 changed file,") {
        return Err(format!("the last commit was not read: {check}"));
    }
    cleanup(&root)
}

#[test]
fn a_branch_with_work_of_its_own_names_the_other_branch() -> Result<(), String> {
    let root = repository("feature-branch", "trunk")?;
    git(&root, &["checkout", "-qb", "feature"])?;
    second_commit(&root)?;
    let (doctor, check) = recommended_runs(&root, "ripr check --base trunk")?;
    if !doctor.contains("`trunk` lacks 1 commit of HEAD") {
        return Err(format!("the chosen branch is not named: {doctor}"));
    }
    if !check.contains("Counts: 1 changed file,") {
        return Err(format!("the branch's change was not read: {check}"));
    }
    cleanup(&root)
}

/// A branch at `HEAD` gives an empty range, so it is not the first command.
#[test]
fn a_branch_that_contains_head_is_not_recommended() -> Result<(), String> {
    let root = repository("detached", "trunk")?;
    second_commit(&root)?;
    git(&root, &["checkout", "-q", "--detach"])?;
    let (_, check) = recommended_runs(&root, "ripr check --base HEAD~1")?;
    if !check.contains("Counts: 1 changed file,") {
        return Err(format!("the last commit was not read: {check}"));
    }
    cleanup(&root)
}

fn empty_commit(root: &Path) -> Result<(), String> {
    git(root, &["commit", "-qm", "more", "--allow-empty"])
}

/// A merged leftover branch loses to a closer one. Alone, it is still the
/// recommendation, and the note says how many commits that covers.
#[test]
fn the_closest_branch_beats_a_merged_leftover() -> Result<(), String> {
    let root = repository("leftover", "trunk")?;
    git(&root, &["branch", "aaa"])?;
    second_commit(&root)?;
    empty_commit(&root)?;
    let (doctor, _) = recommended_runs(&root, "ripr check --base aaa")?;
    if !doctor.contains("`aaa` lacks 2 commits of HEAD") {
        return Err(format!("the covered commits are not stated: {doctor}"));
    }
    git(&root, &["branch", "zzz", "HEAD~1"])?;
    let (doctor, _) = recommended_runs(&root, "ripr check --base zzz")?;
    if !doctor.contains("`zzz` lacks 1 commit of HEAD") {
        return Err(format!("the closest branch is not named: {doctor}"));
    }
    cleanup(&root)
}

/// A branch that shares its short name with a tag is never offered: Git
/// would read the name as the tag.
#[test]
fn a_branch_named_like_a_tag_is_not_recommended() -> Result<(), String> {
    let root = repository("tagname", "trunk")?;
    git(&root, &["branch", "aaa"])?;
    git(&root, &["branch", "rel"])?;
    second_commit(&root)?;
    // `rel` now reads as this tag, one commit behind, not as the branch.
    git(&root, &["tag", "rel"])?;
    empty_commit(&root)?;
    let (doctor, _) = recommended_runs(&root, "ripr check --base aaa")?;
    if !doctor.contains("`aaa` lacks 2 commits of HEAD") || doctor.contains("--base rel`") {
        return Err(format!("the ambiguous name was offered: {doctor}"));
    }
    cleanup(&root)
}

/// Six merged branches that sort first must not hide a closer one: the
/// recommendation reads every probed branch, not the refusal's short list.
#[test]
fn a_closer_branch_past_the_refusal_list_is_chosen() -> Result<(), String> {
    let root = repository("many-stale", "trunk")?;
    for n in 1..=6 {
        git(&root, &["branch", &format!("aa-stale-{n}")])?;
    }
    second_commit(&root)?;
    git(&root, &["update-ref", "refs/remotes/origin/trunk", "HEAD"])?;
    empty_commit(&root)?;
    let (doctor, _) = recommended_runs(&root, "ripr check --base origin/trunk")?;
    if !doctor.contains("`origin/trunk` lacks 1 commit of HEAD") {
        return Err(format!("the closer branch is not named: {doctor}"));
    }
    cleanup(&root)
}

/// The other branch need not be an ancestor: the count is of `HEAD`'s own
/// commits since the two diverged.
#[test]
fn a_diverged_branch_counts_the_commits_of_head() -> Result<(), String> {
    let root = repository("diverged", "trunk")?;
    git(&root, &["checkout", "-qb", "other"])?;
    write(&root, "src/other.rs", "// only on the other branch\n")?;
    commit(&root)?;
    git(&root, &["checkout", "-q", "trunk"])?;
    second_commit(&root)?;
    empty_commit(&root)?;
    let (doctor, _) = recommended_runs(&root, "ripr check --base other")?;
    if !doctor.contains("`other` lacks 2 commits of HEAD") {
        return Err(format!("the diverged count is wrong: {doctor}"));
    }
    cleanup(&root)
}

/// A default base that resolves but shares no history with `HEAD` is not
/// usable: the command still runs, and the note does not deny the branch.
#[test]
fn an_unrelated_default_base_is_called_unusable() -> Result<(), String> {
    let root = repository("orphan-main", "trunk")?;
    second_commit(&root)?;
    git(&root, &["checkout", "-q", "--orphan", "main"])?;
    git(&root, &["commit", "-qm", "orphan"])?;
    git(&root, &["checkout", "-q", "trunk"])?;
    let (doctor, _) = recommended_runs(&root, "ripr check --base HEAD~1")?;
    if !doctor.contains("has no merge base with HEAD")
        || !doctor.contains("there is no usable default base here")
    {
        return Err(format!("the unrelated base is not described: {doctor}"));
    }
    write(&root, "ripr.toml", "[analysis]\nbase_ref = \"main\"\n")?;
    let (code, doctor, stderr) = ripr(&root, &["doctor"])?;
    if code != Some(0) {
        return Err(format!("doctor exited {code:?}: {doctor}{stderr}"));
    }
    let line = doctor
        .lines()
        .find_map(|line| line.strip_prefix(FIRST_COMMAND))
        .ok_or_else(|| format!("doctor recommended nothing: {doctor}"))?;
    if !line.starts_with("correct `analysis.base_ref` in ripr.toml")
        || !line.contains("or pass `--base`")
    {
        return Err(format!("unexpected recommendation: {doctor}"));
    }
    cleanup(&root)
}

/// The current branch's upstream is preferred, even over a closer branch.
#[test]
fn the_upstream_branch_is_preferred() -> Result<(), String> {
    let root = repository("upstream", "trunk")?;
    git(&root, &["remote", "add", "origin", "../nowhere"])?;
    git(&root, &["update-ref", "refs/remotes/origin/trunk", "HEAD"])?;
    git(&root, &["branch", "-q", "--set-upstream-to=origin/trunk"])?;
    second_commit(&root)?;
    git(&root, &["branch", "aaa"])?;
    empty_commit(&root)?;
    let (doctor, _) = recommended_runs(&root, "ripr check --base origin/trunk")?;
    if !doctor.contains("`origin/trunk` lacks 2 commits of HEAD") {
        return Err(format!("the upstream is not named: {doctor}"));
    }
    cleanup(&root)
}

/// Both commands on the screen name the diagnosed root when run from outside.
#[test]
fn another_root_is_bound_into_both_commands() -> Result<(), String> {
    let root = repository("other-root", "trunk")?;
    let outside = fresh_dir("other-root-cwd")?;
    let target = root.display().to_string();
    for args in [
        &["doctor", "--root", &target][..],
        &["doctor", "-v", "--root", &target],
    ] {
        let (code, doctor, stderr) = ripr(&outside, args)?;
        if code != Some(0) {
            return Err(format!("{args:?} exited {code:?}: {doctor}{stderr}"));
        }
        let command = doctor
            .lines()
            .find_map(|line| line.strip_prefix(FIRST_COMMAND))
            .ok_or_else(|| format!("{args:?} recommended nothing: {doctor}"))?;
        let bound = command
            .strip_suffix(" --base HEAD --worktree")
            .filter(|bound| bound.starts_with("ripr check --root "))
            .ok_or_else(|| format!("{args:?} did not bind the root: {command:?}"))?;
        if !doctor.contains(&format!("run `{bound} --base HEAD~1`")) {
            return Err(format!("{args:?} follow-up is not bound: {doctor}"));
        }
    }
    cleanup(&outside)?;
    cleanup(&root)
}

/// An unresolvable `analysis.base_ref` is repaired, never worked around with
/// an invented command.
#[test]
fn an_unresolvable_configured_base_names_the_repair() -> Result<(), String> {
    let root = repository("configured-base", "trunk")?;
    write(&root, "ripr.toml", "[analysis]\nbase_ref = \"absent\"\n")?;
    second_commit(&root)?;
    for args in [&["doctor"][..], &["doctor", "-v"]] {
        let (code, doctor, stderr) = ripr(&root, args)?;
        if code != Some(0) {
            return Err(format!("{args:?} exited {code:?}: {doctor}{stderr}"));
        }
        let line = doctor
            .lines()
            .find_map(|line| line.strip_prefix(FIRST_COMMAND))
            .ok_or_else(|| format!("{args:?} recommended nothing: {doctor}"))?;
        if !line.starts_with("correct `analysis.base_ref` in ripr.toml")
            || line.contains("ripr check")
            || doctor.contains("Base note")
        {
            return Err(format!("{args:?} unexpected recommendation: {doctor}"));
        }
        if args.contains(&"-v") && !doctor.contains("repair the comparison base first") {
            return Err(format!("{args:?} next action is not the repair: {doctor}"));
        }
    }
    cleanup(&root)
}

/// A depth-1 clone has one local commit but is not a one-commit project: no
/// command is named until the base branch is fetched.
#[test]
fn a_shallow_clone_names_the_fetch_instead_of_a_command() -> Result<(), String> {
    let source = repository("shallow-source", "trunk")?;
    second_commit(&source)?;
    let clone = fresh_dir("shallow-clone")?;
    cleanup(&clone)?;
    let url = format!("file://{}", source.display());
    let target = clone.display().to_string();
    git(&source, &["clone", "-q", "--depth=1", &url, &target])?;
    git(&clone, &["checkout", "-q", "--detach"])?;
    git(&clone, &["branch", "-qD", "trunk"])?;
    git(&clone, &["update-ref", "-d", "refs/remotes/origin/HEAD"])?;
    git(&clone, &["update-ref", "-d", "refs/remotes/origin/trunk"])?;
    let (code, doctor, stderr) = ripr(&clone, &["doctor"])?;
    if code != Some(0) {
        return Err(format!("doctor exited {code:?}: {doctor}{stderr}"));
    }
    let line = doctor
        .lines()
        .find_map(|line| line.strip_prefix(FIRST_COMMAND))
        .ok_or_else(|| format!("doctor recommended nothing: {doctor}"))?;
    if !line.starts_with("this is a shallow clone") || line.contains("ripr check") {
        return Err(format!("unexpected recommendation: {doctor}"));
    }
    cleanup(&source)?;
    cleanup(&clone)
}
