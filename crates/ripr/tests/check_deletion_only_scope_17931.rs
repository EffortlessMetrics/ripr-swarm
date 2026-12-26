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

    fn run(&self, args: &[&str]) -> Result<std::process::Output, String> {
        Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .env("RIPR_QUIET", "1")
            .arg("check")
            .args(args)
            .output()
            .map_err(|e| e.to_string())
    }

    fn check(&self, args: &[&str]) -> Result<String, String> {
        let output = self.run(args)?;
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

/// The `deleted_source_files` records of a `--format json` run.
fn deleted_records(json: &str) -> Result<Vec<serde_json::Value>, String> {
    let json: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(json["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .ok_or_else(|| format!("no limitations array: {json}"))?
        .iter()
        .filter(|item| item["kind"] == "deleted_source_files")
        .cloned()
        .collect())
}

/// A function with a test, and an edit of it that leaves a finding.
const TESTED: &str = "pub fn one(x: i32) -> bool {\n    x > 1\n}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert!(super::one(5));\n    }\n}\n";

fn repo_with_readme() -> Result<Repo, String> {
    let repo = Repo::create()?;
    repo.write("src/lib.rs", TESTED)?;
    repo.write("README.md", "hello\n")?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "readme and test"])?;
    Ok(repo)
}

/// #21609: a deletion outside `--path`, or removed by `--exclude`, is a file
/// the operator left out. It takes the refusal a modified file takes and is
/// never named as unanalyzed behavior.
#[test]
fn a_deletion_outside_the_requested_scope_takes_the_scope_refusal() -> Result<(), String> {
    let repo = repo_with_readme()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    for scope in [
        ["--path", "src/lib.rs"],
        ["--exclude", "src/old.rs"],
        ["--path", "src/OLD.rs"],
    ] {
        let output = repo.run(&scope)?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if output.status.success() {
            return Err(format!("{scope:?} must refuse:\n{text}"));
        }
        require(&text, "scope_filter_matched_nothing", true)?;
        require(
            &text,
            "left none of the 1 changed file(s) in scope (src/old.rs)",
            true,
        )?;
        require(&text, "deleted behavior", false)?;
        require(&text, "no changed tracked files", false)?;
        require(
            &text,
            "differs only in letter case from src/old.rs",
            scope[1] == "src/OLD.rs",
        )?;
    }
    // Control: a scope that holds the deletion still names it, also when
    // another changed file is left out.
    repo.write("src/lib.rs", &TESTED.replace("x > 1", "x >= 1"))?;
    let human = repo.check(&["--path", "src/old.rs"])?;
    require(&human, DELETED_FACT, true)?;
    require(&human, "Scope note: 1 changed file(s) were outside", true)?;
    // The same scope over a patch file: a well-formed diff, never garbage.
    let patch = "diff --git a/src/old.rs b/src/old.rs\ndeleted file mode 100644\n--- a/src/old.rs\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-pub fn two() -> i32 {\n-    2\n-}\ndiff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    x > 1\n+    x >= 1\n";
    repo.write("change.patch", patch)?;
    let output = repo.run(&["--diff", "change.patch", "--path", "src/old.rs"])?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    require(&stderr, "ripr: diff deleted 1 file(s) (src/old.rs)", true)?;
    require(&stderr, "valid unified diff", false)
}

/// #21609: beside an in-scope edit, a deletion outside `--path` is counted in
/// the requested-scope note and carries no deletion record.
#[test]
fn an_out_of_scope_deletion_beside_an_edit_joins_the_scope_note() -> Result<(), String> {
    let repo = repo_with_readme()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    repo.write("src/lib.rs", &TESTED.replace("x > 1", "x >= 1"))?;
    let scope = ["--path", "src/lib.rs", "--format"];
    let json = repo.check(&[&scope[..], &["json"]].concat())?;
    if !deleted_records(&json)?.is_empty() {
        return Err(format!("an out-of-scope deletion was recorded:\n{json}"));
    }
    require(
        &json,
        "1 changed file(s) were outside the requested scope",
        true,
    )?;
    let agent = repo.check(&[&scope[..], &["agent"]].concat())?;
    require(&agent, "scope_note=1 file(s) left out", true)?;
    require(&agent, "note=deleted_source_files", false)
}

/// #21609: a deleted file no adapter routes held no behavior. It is reported
/// like a modified one, and never as "nothing changed".
#[test]
fn a_deleted_readme_is_not_described_as_removed_behavior() -> Result<(), String> {
    let repo = repo_with_readme()?;
    repo.git(&["rm", "-q", "README.md"])?;
    let output = repo.run(&[])?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    require(
        &stderr,
        "ripr: diff contained 1 non-source file(s) (.md). Nothing was analyzed",
        true,
    )?;
    require(&stderr, "diff deleted", false)?;
    let human = repo.check(&[])?;
    require(
        &human,
        "Nothing to check: no changed source file in a language ripr analyzes was available",
        true,
    )?;
    require(
        &human,
        "against `main`, the diff deleted 1 non-source file(s), first `README.md`",
        true,
    )?;
    for forbidden in [
        "deleted behavior",
        "no changed tracked files",
        "deleted files are not analyzed",
    ] {
        require(&human, forbidden, false)?;
    }
    let explicit = repo.check(&["--base", "main", "--format", "json"])?;
    require(&explicit, "deleted_files_not_analyzed", false)?;
    let github = repo.check(&["--base", "main", "--format", "github"])?;
    require(&github, "No changed source was analyzed", true)?;
    require(&github, "valid unified diff", false)?;
    // Beside deleted source, only the source file is named as behavior.
    repo.git(&["rm", "-q", "src/old.rs"])?;
    require(&repo.check(&[])?, DELETED_FACT, true)
}

/// Control for the test above: beside a code change, a deleted README adds
/// nothing, as a modified README adds nothing.
#[test]
fn a_deleted_readme_beside_a_code_change_adds_no_record() -> Result<(), String> {
    let repo = repo_with_readme()?;
    repo.git(&["rm", "-q", "README.md"])?;
    repo.write("src/lib.rs", &format!("// comment\n{TESTED}"))?;
    let human = repo.check(&[])?;
    require(&human, "removed behavior", false)?;
    let json = repo.check(&["--format", "json"])?;
    if !deleted_records(&json)?.is_empty() {
        return Err(format!("a deleted README was recorded as source:\n{json}"));
    }
    require(
        &repo.check(&["--format", "agent"])?,
        "deleted_source_files",
        false,
    )
}

/// #21609: deleted source beside other changes is carried by JSON and by one
/// agent `note=` line, with findings and without. The outcome stays complete
/// and the findings are unchanged; a language ripr does not analyze counts.
#[test]
fn deleted_source_beside_a_change_is_carried_in_json_and_agent() -> Result<(), String> {
    for (edit, has_findings) in [
        (TESTED.replace("x > 1", "x >= 1"), true),
        (format!("// comment\n{TESTED}"), false),
    ] {
        let repo = repo_with_readme()?;
        repo.write("tool.go", "package main\n")?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "go"])?;
        repo.write("src/lib.rs", &edit)?;
        let before: serde_json::Value =
            serde_json::from_str(&repo.check(&["--format", "json"])?).map_err(|e| e.to_string())?;
        repo.git(&["rm", "-q", "src/old.rs", "README.md", "tool.go"])?;
        let text = repo.check(&["--format", "json"])?;
        let after: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let records = deleted_records(&text)?;
        assert_eq!(records.len(), 1, "{text}");
        assert_eq!(records[0]["affected_items"], 2, "{text}");
        assert_eq!(
            records[0]["bounded_detail"],
            "the diff deleted 2 source file(s), so their removed behavior was not analyzed: src/old.rs, tool.go"
        );
        assert_eq!(after["analysis_outcome"]["analysis_complete"], true);
        assert_eq!(after["findings"], before["findings"], "{text}");
        assert_eq!(
            after["findings"].as_array().is_some_and(|f| !f.is_empty()),
            has_findings,
            "{text}"
        );
        let agent = repo.check(&["--format", "agent"])?;
        assert_eq!(
            agent.matches("\nnote=deleted_source_files|").count(),
            1,
            "{agent}"
        );
        require(&agent, "done=no changed behavior found in scope", false)?;
    }
    Ok(())
}

/// Control: a deletion-only diff is `no_scope`; its scope disclosure already
/// names the file, so it gains no second record.
#[test]
fn a_deletion_only_diff_gains_no_deletion_record() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "src/old.rs"])?;
    let json = repo.check(&["--format", "json"])?;
    require(&json, DELETED_FACT, true)?;
    if deleted_records(&json)?.is_empty() {
        Ok(())
    } else {
        Err(format!("unexpected deletion record:\n{json}"))
    }
}
