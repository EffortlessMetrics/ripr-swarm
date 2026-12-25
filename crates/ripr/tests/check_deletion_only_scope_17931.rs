//! #17931: a deletion-only diff must not read as "no tracked files changed".
//!
//! Deleted files seed no probe, so the run is nothing-in-scope. The human
//! text and the JSON `scope_disclosures` used to say the working tree had no
//! changed tracked files while only stderr named the deletion. They now say
//! deleted files are not analyzed and name them (count plus first path). A
//! genuinely empty diff keeps its original wording.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const DELETED_FACT: &str =
    "the diff deleted 1 file(s), first `src/old.rs`; deleted files are not analyzed";
const EMPTY_DIFF_LINE: &str =
    "Nothing to check: the diff against the comparison base is empty (no changed files)";

struct Repo(PathBuf);

impl Repo {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-del-only-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        let repo = Self(root);
        repo.write(".gitignore", "/target/\n")?;
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"delonly\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        repo.write("src/lib.rs", "pub fn one() -> i32 {\n    1\n}\n")?;
        repo.write("src/old.rs", "pub fn two() -> i32 {\n    2\n}\n")?;
        repo.git(&["-c", "init.templateDir=", "init", "-q", "-b", "main"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn check(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .env("RIPR_QUIET", "1")
            .arg("check")
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.code() != Some(0) {
            return Err(format!(
                "check must complete: {:?}\n{}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.0);
    }
}

fn require(text: &str, needle: &str, wanted: bool) -> Result<(), String> {
    if text.contains(needle) == wanted {
        Ok(())
    } else {
        Err(format!(
            "expected contains({needle:?}) == {wanted}:\n{text}"
        ))
    }
}

#[test]
fn deletion_only_worktree_human_names_the_deleted_file() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    let human = repo.check(&[])?;
    require(&human, DELETED_FACT, true)?;
    require(&human, "no changed tracked files", false)?;
    require(&human, "no changed files", false)?;
    require(
        &human,
        "Safe next action: against `main`, the diff deleted 1 file(s)",
        true,
    )
}

#[test]
fn deletion_only_worktree_json_names_the_deleted_file() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    let json = repo.check(&["--format", "json"])?;
    require(&json, DELETED_FACT, true)?;
    require(&json, "has no analyzable changed files", false)?;
    require(&json, "\"scope_status\": \"no_scope_provided\"", true)
}

#[test]
fn deletion_only_committed_range_json_names_the_deleted_file() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "delete"])?;
    let json = repo.check(&["--base", "HEAD~1", "--format", "json"])?;
    require(&json, "\"scope_disclosures\"", true)?;
    require(
        &json,
        "\"scope_status\": \"deleted_files_not_analyzed\"",
        true,
    )?;
    require(&json, "\"category\": \"deleted_files_disclosure\"", true)?;
    require(
        &json,
        "against HEAD~1, the diff deleted 1 file(s), first `src/old.rs`",
        true,
    )?;
    require(&json, "not an all-clear for the deleted behavior", true)?;
    require(&json, "no_scope_disclosure", false)
}

#[test]
fn deletion_only_committed_range_names_the_deleted_file() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "delete"])?;
    let human = repo.check(&["--base", "HEAD~1"])?;
    require(&human, DELETED_FACT, true)?;
    require(&human, "no changed files", false)?;
    // The committed range reaches the deleted-files Safe next action, and the
    // range note (`empty_scope_note`) names the deleted file after its
    // category list.
    require(
        &human,
        "Safe next action: against `HEAD~1`, the diff deleted 1 file(s)",
        true,
    )?;
    require(
        &human,
        "does NOT mean no behavior changed. Here the diff deleted 1 file(s), first `src/old.rs`",
        true,
    )?;
    // The behavior parenthetical is stated once, in the headline.
    if human
        .matches("deleted behavior has no new-side code")
        .count()
        != 1
    {
        return Err(format!("parenthetical must appear once:\n{human}"));
    }
    Ok(())
}

#[test]
fn actually_empty_diff_keeps_its_wording() -> Result<(), String> {
    let repo = Repo::create()?;
    let human = repo.check(&[])?;
    require(&human, EMPTY_DIFF_LINE, true)?;
    require(&human, "Safe next action: you are on `main`", true)?;
    require(&human, "the diff deleted", false)?;
    let json = repo.check(&["--format", "json"])?;
    require(&json, "has no analyzable changed files", true)?;
    require(&json, "the diff deleted", false)?;
    // An explicit empty range discloses no deleted files either.
    let ranged = repo.check(&["--base", "HEAD", "--format", "json"])?;
    require(&ranged, "deleted_files_not_analyzed", false)
}

/// #17440: an untracked new file puts its staging repair under Start here,
/// but the deletion in the same run keeps its not-an-all-clear disclosure.
#[test]
fn deletion_with_untracked_file_keeps_both_repairs() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    repo.write("src/new.rs", "pub fn three() -> i32 {\n    3\n}\n")?;
    let human = repo.check(&[])?;
    require(&human, "untracked: 1 file not analyzed (src/new.rs)", true)?;
    require(
        &human,
        "Safe next action: run `git add -N <paths>` for the new files, then re-run `ripr check`, or pass `--diff PATH`. Also, against `main`, the diff deleted 1 file(s), first `src/old.rs`",
        true,
    )?;
    require(&human, "not an all-clear for the deleted behavior", true)?;
    if human.matches("git add -N <paths>").count() != 1 {
        return Err(format!("the staging repair must appear once:\n{human}"));
    }
    Ok(())
}

#[test]
fn deletion_only_diff_file_claims_no_analyzed_range() -> Result<(), String> {
    // `--diff` reads no Git range, so the JSON must not name a base it never
    // analyzed, nor say no scope was provided (the patch is the scope).
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "delete"])?;
    let patch = Command::new("git")
        .current_dir(&repo.0)
        .args(["diff", "HEAD~1", "HEAD"])
        .output()
        .map_err(|e| e.to_string())?;
    repo.write("delete.patch", &String::from_utf8_lossy(&patch.stdout))?;
    require(
        &String::from_utf8_lossy(&patch.stdout),
        "deleted file mode",
        true,
    )?;
    for args in [
        vec!["--diff", "delete.patch", "--format", "json"],
        vec![
            "--diff",
            "delete.patch",
            "--base",
            "HEAD",
            "--format",
            "json",
        ],
    ] {
        let json = repo.check(&args)?;
        require(&json, "deleted_files_not_analyzed", false)?;
        require(&json, "against HEAD,", false)?;
        require(&json, "no analysis scope provided", false)?;
    }
    Ok(())
}

/// #18054: a deletion-only range is a valid diff with a real change, so the
/// `github` warning names the deletion instead of asking the reader to check
/// the diff format.
#[test]
fn deletion_only_github_names_the_deletion_not_the_diff_format() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "delete"])?;
    let github = repo.check(&["--base", "HEAD~1", "--format", "github"])?;
    require(&github, "::warning title=ripr nothing analyzed::", true)?;
    require(&github, DELETED_FACT, true)?;
    require(&github, "Review the removed behavior", true)?;
    require(&github, "valid unified diff", false)
}

/// A base where `src/lib.rs` declares the module `src/old.rs` defines.
fn repo_with_declared_module() -> Result<Repo, String> {
    let repo = Repo::create()?;
    repo.write(
        "src/lib.rs",
        "pub mod old;\npub fn one() -> i32 {\n    1\n}\n",
    )?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "declare old"])?;
    Ok(repo)
}

/// #18054: deleting a module beside its `mod` line leaves other changed
/// files, so the run is not nothing-in-scope; the all-clear must still say it
/// covers only the remaining files and name the deleted one, and must not
/// suggest an earlier base (the range does carry the change).
#[test]
fn deleted_module_beside_its_mod_line_is_named_in_the_all_clear() -> Result<(), String> {
    let repo = repo_with_declared_module()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    repo.write("src/lib.rs", "pub fn one() -> i32 {\n    1\n}\n")?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "delete old"])?;
    let human = repo.check(&["--base", "HEAD~1"])?;
    require(
        &human,
        "No findings: ripr checked no changed behavior in the remaining changed files; the diff deleted 1 file(s), first `src/old.rs`",
        true,
    )?;
    require(&human, "Hint: if `HEAD~1` already includes", false)?;
    let github = repo.check(&["--base", "HEAD~1", "--format", "github"])?;
    require(
        &github,
        "::notice title=ripr::No static exposure findings found in the remaining changed files; the diff deleted 1 file(s), first `src/old.rs`",
        true,
    )
}

/// Control for the test above: the same `mod` line removal without deleting
/// a file keeps the plain all-clear and the base hint.
#[test]
fn mod_line_removal_without_a_deletion_keeps_the_plain_all_clear() -> Result<(), String> {
    let repo = repo_with_declared_module()?;
    repo.write("src/lib.rs", "pub fn one() -> i32 {\n    1\n}\n")?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "drop mod line"])?;
    let human = repo.check(&["--base", "HEAD~1"])?;
    require(
        &human,
        "No findings: ripr checked no changed behavior.\n",
        true,
    )?;
    require(&human, "the diff deleted", false)?;
    require(&human, "Hint: if `HEAD~1` already includes", true)?;
    let github = repo.check(&["--base", "HEAD~1", "--format", "github"])?;
    require(
        &github,
        "::notice title=ripr::No static exposure findings found\n",
        true,
    )
}
