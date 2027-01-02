// #11396 residuals: an empty scope never headlines "No findings", names no
// fixed language list, and a docs-only change is not explained twice.
use super::{init_git_fixture_repo, run_ripr, unique_temp_workspace};

#[test]
fn clean_tree_and_docs_only_changes_headline_what_was_not_examined()
-> Result<(), Box<dyn std::error::Error>> {
    let root = unique_temp_workspace("check-honesty");
    std::fs::create_dir_all(&root)?;
    init_git_fixture_repo(&root)?;
    let root_arg = root.display().to_string();

    let clean = run_ripr(&["check", "--root", &root_arg, "--quiet"]);
    let clean_out = String::from_utf8_lossy(&clean.stdout).into_owned();

    std::fs::write(root.join("marker.txt"), "fixture\nedited\n")?;
    let docs = run_ripr(&["check", "--root", &root_arg, "--quiet"]);
    let docs_out = String::from_utf8_lossy(&docs.stdout).into_owned();
    let docs_err = String::from_utf8_lossy(&docs.stderr).into_owned();
    let json = run_ripr(&["check", "--root", &root_arg, "--quiet", "--json"]);
    let json_err = String::from_utf8_lossy(&json.stderr).into_owned();
    let json_status = json.status.code();
    let docs_status = docs.status.code();
    let _ = std::fs::remove_dir_all(&root);

    assert!(
        clean_out.contains("Nothing to check: the diff against the comparison base is empty"),
        "clean tree must name the empty diff, not the language: {clean_out}"
    );
    assert!(
        docs_out.contains("Nothing to check: no changed source file in a language ripr analyzes"),
        "docs only: {docs_out}"
    );
    for (label, out) in [("clean tree", &clean_out), ("docs only", &docs_out)] {
        assert!(!out.contains("No findings:"), "{label}: {out}");
        assert!(
            !out.contains("Rust, Python or TypeScript"),
            "{label} must not name a fixed language list: {out}"
        );
    }
    // The stderr note names what was skipped and keeps the non-claim for every
    // format; the headline adds the verdict for the default scope.
    assert_eq!(docs_status, Some(0), "{docs_err}");
    assert_eq!(json_status, Some(0), "{json_err}");
    for (label, err) in [("human", &docs_err), ("json", &json_err)] {
        assert!(
            err.contains("1 non-source file(s) (.txt)"),
            "{label} must name the count and extension: {err}"
        );
        assert!(
            err.contains(
                "Nothing was analyzed, so this says nothing about whether changed behavior is tested."
            ),
            "{label} must keep the non-claim: {err}"
        );
        assert!(!err.contains("Perl"), "{label}: {err}");
    }
    Ok(())
}

fn commit_all(root: &std::path::Path, message: &str) -> Result<(), Box<dyn std::error::Error>> {
    super::run_git(root, &["add", "-A"])?;
    let commit = super::run_command(
        "git",
        Some(root),
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-m",
            message,
        ],
    )?;
    assert!(commit.status.success(), "commit failed: {commit:?}");
    Ok(())
}

// #13036/#13644: a bare check on the comparison base analyzes the last commit
// (the paste-ready `--base HEAD~1` hint remains for runs the fallback skips);
// a tests-only range says the base probably already includes the production
// change.
#[test]
fn empty_diff_and_tests_only_ranges_name_the_real_cause_and_command()
-> Result<(), Box<dyn std::error::Error>> {
    let root = unique_temp_workspace("check-empty-diff-hint");
    std::fs::create_dir_all(&root)?;
    init_git_fixture_repo(&root)?;
    super::run_git(&root, &["checkout", "-B", "main"])?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"sm\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn gate(x: u64) -> bool { x > 100 }\n",
    )?;
    commit_all(&root, "feature")?;
    let root_arg = root.display().to_string();

    let on_base = run_ripr(&["check", "--root", &root_arg, "--quiet"]);
    let on_base_out = String::from_utf8_lossy(&on_base.stdout).into_owned();
    let on_base_err = String::from_utf8_lossy(&on_base.stderr).into_owned();

    std::fs::create_dir_all(root.join("tests"))?;
    std::fs::write(
        root.join("tests/t.rs"),
        "#[test]\nfn t() { assert!(true); }\n",
    )?;
    commit_all(&root, "tests")?;
    let tests_only = run_ripr(&["check", "--root", &root_arg, "--quiet", "--base", "HEAD~1"]);
    let tests_only_out = String::from_utf8_lossy(&tests_only.stdout).into_owned();
    let _ = std::fs::remove_dir_all(&root);

    // #13644 supersedes the #13036 hint for this state: a bare human check
    // on a clean base branch with a parent analyzes the last commit and says
    // so instead of printing the command to paste.
    assert!(on_base_out.contains("base: HEAD~1"), "{on_base_out}");
    assert!(
        on_base_err.contains("analyzed the last commit (--base HEAD~1)"),
        "{on_base_err}"
    );
    // #18038 supersedes the #13036 hint for a tests-only range: the
    // `evidence_only_change` disclosure names the files and carries the same
    // base route, and the summary says no production behavior was examined.
    assert!(
        tests_only_out.contains("rerun with a base before that change"),
        "{tests_only_out}"
    );
    assert!(
        tests_only_out
            .contains("Nothing to check: every changed source file in scope is test code"),
        "{tests_only_out}"
    );
    assert!(
        !tests_only_out.contains("No findings: ripr checked no changed behavior"),
        "{tests_only_out}"
    );
    Ok(())
}

// #13036 negative controls: a docs-only range keeps the language wording and no
// base hint; a single-commit repo on its base keeps the old action text.
#[test]
fn docs_only_and_single_commit_ranges_keep_their_existing_wording()
-> Result<(), Box<dyn std::error::Error>> {
    let root = unique_temp_workspace("check-empty-diff-controls");
    std::fs::create_dir_all(&root)?;
    init_git_fixture_repo(&root)?;
    super::run_git(&root, &["checkout", "-B", "main"])?;
    let root_arg = root.display().to_string();
    let single = run_ripr(&["check", "--root", &root_arg, "--quiet"]);
    let single_out = String::from_utf8_lossy(&single.stdout).into_owned();

    std::fs::write(root.join("marker.txt"), "fixture\nedited\n")?;
    commit_all(&root, "docs")?;
    let docs = run_ripr(&["check", "--root", &root_arg, "--quiet", "--base", "HEAD~1"]);
    let docs_out = String::from_utf8_lossy(&docs.stdout).into_owned();
    let _ = std::fs::remove_dir_all(&root);

    assert!(
        single_out.contains("edit a tracked source file or switch to a feature branch"),
        "{single_out}"
    );
    assert!(!single_out.contains("--base HEAD~1"), "{single_out}");
    assert!(
        docs_out.contains("no changed source file in a language ripr analyzes"),
        "{docs_out}"
    );
    assert!(!docs_out.contains("choose a base before"), "{docs_out}");
    Ok(())
}

// #15330: the last-commit fallback retries `--base HEAD~1`; a retry that is
// discarded (the last commit only deleted a file, so it has no changed file
// either) must not print its "diff deleted" note beside the empty diff that
// the report actually describes.
#[test]
fn discarded_last_commit_retry_prints_no_deletion_note() -> Result<(), Box<dyn std::error::Error>> {
    let root = unique_temp_workspace("check-discarded-retry-deletion");
    std::fs::create_dir_all(&root)?;
    init_git_fixture_repo(&root)?;
    super::run_git(&root, &["checkout", "-B", "main"])?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"sm\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn gate(x: u64) -> bool { x > 100 }\n",
    )?;
    std::fs::write(root.join("dependabot.yml"), "version: 2\n")?;
    commit_all(&root, "feature")?;
    super::run_git(&root, &["rm", "-q", "dependabot.yml"])?;
    commit_all(&root, "turn off dependabot")?;
    let root_arg = root.display().to_string();

    let bare = run_ripr(&["check", "--root", &root_arg]);
    let bare_out = String::from_utf8_lossy(&bare.stdout).into_owned();
    let bare_err = String::from_utf8_lossy(&bare.stderr).into_owned();
    // The same deletion-only diff reported on purpose keeps its note.
    let explicit = run_ripr(&["check", "--root", &root_arg, "--base", "HEAD~1"]);
    let explicit_err = String::from_utf8_lossy(&explicit.stderr).into_owned();
    let _ = std::fs::remove_dir_all(&root);

    assert!(
        bare_out.contains("Counts: 0 changed files, "),
        "fixture must reach the empty diff: {bare_out}"
    );
    assert!(
        !bare_err.contains("diff deleted") && !bare_err.contains("non-source file(s)"),
        "a discarded retry must not print its deletion note: {bare_err}"
    );
    assert!(
        !bare_err.contains("analyzed the last commit"),
        "the deletion-only retry must be discarded, not adopted: {bare_err}"
    );
    assert!(
        // #21609: a deleted `.yml` counts with the non-source files.
        explicit_err.contains("diff contained 1 non-source file(s) (.yml)"),
        "a reported deletion-only diff keeps its note: {explicit_err}"
    );
    Ok(())
}

// #15330: an adopted last-commit retry still prints the disclosures it
// buffered (here the pure-rename note), before the "analyzed the last commit"
// label, so the capture never swallows a note about the reported range.
#[test]
fn adopted_last_commit_retry_prints_its_buffered_disclosures()
-> Result<(), Box<dyn std::error::Error>> {
    let root = unique_temp_workspace("check-adopted-retry-disclosure");
    std::fs::create_dir_all(&root)?;
    init_git_fixture_repo(&root)?;
    super::run_git(&root, &["checkout", "-B", "main"])?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"sm\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn gate(x: u64) -> bool { x > 100 }\n",
    )?;
    std::fs::write(root.join("README.md"), "notes\n")?;
    commit_all(&root, "feature")?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn gate(x: u64) -> bool { x >= 100 }\n",
    )?;
    super::run_git(&root, &["mv", "README.md", "NOTES.md"])?;
    commit_all(&root, "tighten gate and rename notes")?;
    let root_arg = root.display().to_string();

    let bare = run_ripr(&["check", "--root", &root_arg]);
    let bare_err = String::from_utf8_lossy(&bare.stderr).into_owned();
    let _ = std::fs::remove_dir_all(&root);

    let label = bare_err
        .find("analyzed the last commit")
        .ok_or_else(|| format!("the retry must be adopted: {bare_err}"))?;
    let rename = bare_err
        .find("1 pure rename(s)")
        .ok_or_else(|| format!("an adopted retry keeps its rename note: {bare_err}"))?;
    assert!(
        rename < label,
        "the buffered note prints before the last-commit label: {bare_err}"
    );
    Ok(())
}

// #16960: on a clean tree whose last commit touched only non-source files,
// stderr states one coherent outcome instead of "Nothing was analyzed"
// followed by "analyzed the last commit"; and a formatting-only Rust commit
// (`&mut*self.value` -> `&mut *self.value`) produces no findings.
#[test]
fn clean_tree_non_source_and_formatting_only_last_commit_are_coherent()
-> Result<(), Box<dyn std::error::Error>> {
    let root = unique_temp_workspace("check-clean-tree-16960");
    std::fs::create_dir_all(root.join("src"))?;
    init_git_fixture_repo(&root)?;
    super::run_git(&root, &["checkout", "-B", "main"])?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"sm\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub struct Guard { value: u32 }\nimpl Guard {\n    pub fn get_mut(&mut self) -> &mut u32 {\n        &mut*(&mut self.value)\n    }\n}\n",
    )?;
    std::fs::write(root.join("README.md"), "initial\n")?;
    commit_all(&root, "initial")?;

    // Case 1: last commit touches only non-source files.
    std::fs::write(root.join("README.md"), "updated\n")?;
    std::fs::write(root.join("NOTES.txt"), "notes\n")?;
    commit_all(&root, "docs only")?;
    let root_arg = root.display().to_string();

    let non_source = run_ripr(&["check", "--root", &root_arg, "--quiet"]);
    let non_source_err = String::from_utf8_lossy(&non_source.stderr).into_owned();

    // Case 2: last commit is a Rust formatting-only edit (`&mut*` -> `&mut *`).
    std::fs::write(
        root.join("src/lib.rs"),
        "pub struct Guard { value: u32 }\nimpl Guard {\n    pub fn get_mut(&mut self) -> &mut u32 {\n        &mut *(&mut self.value)\n    }\n}\n",
    )?;
    commit_all(&root, "rustfmt spacing")?;

    let fmt_only = run_ripr(&["check", "--root", &root_arg, "--quiet"]);
    let fmt_only_out = String::from_utf8_lossy(&fmt_only.stdout).into_owned();
    let fmt_only_err = String::from_utf8_lossy(&fmt_only.stderr).into_owned();
    let _ = std::fs::remove_dir_all(&root);

    assert!(
        non_source_err
            .contains("checked the last commit (--base HEAD~1) because the working tree is clean"),
        "non-source clean-tree fallback must state which range was checked: {non_source_err}"
    );
    assert!(
        non_source_err.contains("2 non-source file(s)"),
        "non-source clean-tree fallback must name what the commit contained: {non_source_err}"
    );
    assert!(
        !non_source_err.contains("analyzed the last commit"),
        "must not print 'analyzed the last commit' after 'Nothing was analyzed': {non_source_err}"
    );

    assert!(
        fmt_only_err.contains("analyzed the last commit (--base HEAD~1)"),
        "formatting-only Rust commit should still report the last-commit fallback: {fmt_only_err}"
    );
    assert!(
        fmt_only_out.contains("No findings: ripr checked no changed behavior"),
        "formatting-only `&mut*` -> `&mut *` commit must produce no findings: {fmt_only_out}"
    );
    Ok(())
}

// #20297: on a fresh clone the last commit is often docs or a version bump, so
// the first check has nothing to show. The last line names an earlier commit
// that has, as a command that works when it is copied.
#[test]
fn a_last_commit_without_source_names_an_earlier_one_to_check()
-> Result<(), Box<dyn std::error::Error>> {
    let root = unique_temp_workspace("check-earlier-source-commit");
    std::fs::create_dir_all(root.join("src"))?;
    init_git_fixture_repo(&root)?;
    // Renamed, not added: a leftover `master` would be offered as the base.
    super::run_git(&root, &["branch", "-M", "main"])?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"sm\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    let source = |bound: &str| format!("pub fn gate(x: u64) -> bool {{\n    x > {bound}\n}}\n");
    std::fs::write(root.join("src/lib.rs"), source("100"))?;
    commit_all(&root, "initial")?;
    std::fs::write(root.join("src/lib.rs"), source("200"))?;
    commit_all(&root, "raise the bound")?;
    let root_arg = root.display().to_string();
    let source_last = run_ripr(&["check", "--root", &root_arg, "--quiet"]);

    std::fs::create_dir_all(root.join("tests"))?;
    std::fs::write(root.join("tests/t.rs"), "#[test]\nfn t() {}\n")?;
    commit_all(&root, "tests only")?;
    std::fs::write(root.join("README.md"), "updated\n")?;
    commit_all(&root, "docs only")?;
    let docs_last = run_ripr(&["check", "--root", &root_arg, "--quiet"]);
    let named = run_ripr(&["check", "--root", &root_arg, "--quiet", "--base", "HEAD~3"]);
    let json = run_ripr(&["check", "--root", &root_arg, "--quiet", "--json"]);

    // A new branch without a commit: a plain rerun reads uncommitted edits.
    super::run_git(&root, &["checkout", "-b", "feature"])?;
    let new_branch = run_ripr(&["check", "--root", &root_arg, "--quiet"]);
    let _ = std::fs::remove_dir_all(&root);

    let stderr =
        |output: &std::process::Output| String::from_utf8_lossy(&output.stderr).into_owned();
    let stdout =
        |output: &std::process::Output| String::from_utf8_lossy(&output.stdout).into_owned();
    let note = "is the newest earlier commit that changed source";
    let docs_err = stderr(&docs_last);
    let last_line = docs_err.lines().last().unwrap_or_default();
    assert!(last_line.contains(note), "{docs_err}");
    assert!(last_line.contains(" --base HEAD~3 ("), "{docs_err}");
    assert!(
        stdout(&named).contains("Changed behavior: x > 200"),
        "{}",
        stdout(&named)
    );

    for quiet in [&source_last, &json, &new_branch] {
        assert!(!stderr(quiet).contains(note), "{}", stderr(quiet));
    }
    assert!(
        stdout(&new_branch).contains("edit a tracked source file or commit a change, then re-run"),
        "{}",
        stdout(&new_branch)
    );
    Ok(())
}
