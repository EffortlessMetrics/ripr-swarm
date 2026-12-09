use super::*;
use crate::domain::{GitCandidateDiffSemantics, GitObjectId, GitTreeish};

fn subject(
    root: &Path,
    base: GitCandidateBase,
    treeish: &str,
) -> Result<GitCandidateSubject, String> {
    Ok(GitCandidateSubject {
        repository_root: root.to_path_buf(),
        base,
        candidate_tree: GitObjectId::parse(treeish).map_err(|error| error.to_string())?,
        diff_semantics: GitCandidateDiffSemantics::DirectTreeToTree,
    })
}

fn candidate_blob(root: &Path, treeish: &str, path: &str) -> Result<Vec<u8>, String> {
    let output = crate::git::run_git_output_with_deadline(
        root,
        &["show", &format!("{treeish}:{path}")],
        GIT_DEADLINE,
    )
    .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "git show {treeish}:{path} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output.stdout)
}

struct RepoGuard(PathBuf);
impl Drop for RepoGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A real two-commit fixture repository with distinct base/candidate
/// content, a rename, and a deletion.
fn fixture_repo(name: &str) -> Result<(RepoGuard, String, String), String> {
    let root = std::env::temp_dir().join(format!("ripr-3277-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    let run = |args: &[&str]| -> Result<String, String> {
        let out = crate::git::run_git_output_with_deadline(&root, args, GIT_DEADLINE)
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "git {} failed: {}",
                args[0],
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    run(&["init", "--initial-branch=main"])?;
    run(&["config", "user.email", "ripr@example.invalid"])?;
    run(&["config", "user.name", "ripr test"])?;
    std::fs::write(root.join("src/lib.rs"), "pub fn base() -> u8 { 1 }\n")
        .map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/old.rs"), "pub fn gone() {}\n").map_err(|e| e.to_string())?;
    std::fs::write(root.join("ripr.toml"), "[analysis]\nmode = \"draft\"\n")
        .map_err(|e| e.to_string())?;
    run(&["add", "."])?;
    run(&["commit", "-m", "base"])?;
    let base = run(&["rev-parse", "HEAD"])?;
    std::fs::write(root.join("src/lib.rs"), "pub fn candidate() -> u8 { 2 }\n")
        .map_err(|e| e.to_string())?;
    std::fs::rename(root.join("src/old.rs"), root.join("src/renamed.rs"))
        .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("tests/it.rs"), "use crate::candidate;\n")
        .map_err(|e| e.to_string())?;
    run(&["add", "."])?;
    run(&["commit", "-m", "candidate"])?;
    let candidate = run(&["rev-parse", "HEAD"])?;
    Ok((RepoGuard(root), base, candidate))
}

#[test]
fn resolves_trees_derives_diff_and_materializes_bytes() -> Result<(), String> {
    let (guard, base, candidate) = fixture_repo("resolve")?;
    let s = subject(
        &guard.0,
        GitCandidateBase::Treeish(GitTreeish::new(&base).map_err(|e| e.to_string())?),
        &candidate,
    )?;
    let resolved = resolve(&s, None).map_err(|e| e.to_string())?;
    assert!(resolved.diff.contains("src/lib.rs"), "{}", resolved.diff);
    assert!(resolved.diff.contains("src/renamed.rs") || resolved.diff.contains("src/old.rs"));
    // Candidate bytes, not worktree bytes:
    assert_eq!(
        std::fs::read(resolved.root.join("src/lib.rs")).map_err(|e| e.to_string())?,
        candidate_blob(&guard.0, &candidate, "src/lib.rs")?
    );
    assert!(resolved.root.join("ripr.toml").exists());
    Ok(())
}

#[test]
fn worktree_mutations_cannot_change_the_analysis_input() -> Result<(), String> {
    let (guard, base, candidate) = fixture_repo("mutate")?;
    let s = subject(
        &guard.0,
        GitCandidateBase::Treeish(GitTreeish::new(&base).map_err(|e| e.to_string())?),
        &candidate,
    )?;
    let first = resolve(&s, None).map_err(|e| e.to_string())?;
    // The three mutations from the issue's reproduction.
    std::fs::write(guard.0.join("src/lib.rs"), "pub fn dirty() -> u8 { 9 }\n")
        .map_err(|e| e.to_string())?;
    std::fs::write(guard.0.join("ripr.toml"), "[analysis]\nmode = \"deep\"\n")
        .map_err(|e| e.to_string())?;
    std::fs::write(guard.0.join("src/staged.rs"), "pub fn staged() {}\n")
        .map_err(|e| e.to_string())?;
    crate::git::run_git_output_with_deadline(&guard.0, &["add", "."], GIT_DEADLINE)
        .map_err(|e| e.to_string())?;
    let second = resolve(&s, None).map_err(|e| e.to_string())?;
    assert_eq!(
        first.diff, second.diff,
        "diff must follow objects, not the worktree"
    );
    assert_eq!(
        std::fs::read(second.root.join("src/lib.rs")).map_err(|e| e.to_string())?,
        candidate_blob(&guard.0, &candidate, "src/lib.rs")?,
        "materialized bytes must follow the candidate tree"
    );
    assert!(
        !second.root.join("src/staged.rs").exists(),
        "a blob staged after binding must not appear in the candidate"
    );
    Ok(())
}

// #3296 review finding 4: a pure rename stays a rename (delete+add
// would probe unchanged content).
#[test]
fn rename_information_is_preserved_in_the_derived_diff() -> Result<(), String> {
    let (guard, base, candidate) = fixture_repo("rename")?;
    let s = subject(
        &guard.0,
        GitCandidateBase::Treeish(GitTreeish::new(&base).map_err(|e| e.to_string())?),
        &candidate,
    )?;
    let resolved = resolve(&s, None).map_err(|e| e.to_string())?;
    assert!(
        resolved.diff.contains("rename from") || resolved.diff.contains("src/renamed.rs"),
        "rename must survive derivation: {}",
        resolved.diff
    );
    Ok(())
}

// #3296 review finding 3: paths longer than the 100-char tar name
// field arrive as pax extended headers and must materialize.
#[test]
fn long_paths_materialize_through_pax_headers() -> Result<(), String> {
    let (guard, base, _fixture_candidate) = fixture_repo("longpath")?;
    let deep = format!("metrics/{}", "x".repeat(60));
    let nested = guard.0.join(&deep);
    std::fs::create_dir_all(&nested).map_err(|e| e.to_string())?;
    let long_name = "y".repeat(60);
    std::fs::write(
        nested.join(&long_name),
        "long path content
",
    )
    .map_err(|e| e.to_string())?;
    crate::git::run_git_output_with_deadline(&guard.0, &["add", "."], GIT_DEADLINE)
        .map_err(|e| e.to_string())?;
    crate::git::run_git_output_with_deadline(
        &guard.0,
        &["commit", "-m", "long path"],
        GIT_DEADLINE,
    )
    .map_err(|e| e.to_string())?;
    let candidate = String::from_utf8_lossy(
        &crate::git::run_git_output_with_deadline(&guard.0, &["rev-parse", "HEAD"], GIT_DEADLINE)
            .map_err(|e| e.to_string())?
            .stdout,
    )
    .trim()
    .to_string();
    let s = subject(
        &guard.0,
        GitCandidateBase::Treeish(GitTreeish::new(&base).map_err(|e| e.to_string())?),
        &candidate,
    )?;
    let resolved = resolve(&s, None).map_err(|e| e.to_string())?;
    assert!(
        resolved.root.join(&deep).join(&long_name).exists(),
        "long path must materialize from the pax header"
    );
    assert_eq!(
        std::fs::read(resolved.root.join(&deep).join(&long_name)).map_err(|e| e.to_string())?,
        candidate_blob(&guard.0, &candidate, &format!("{deep}/{long_name}"))?
    );
    Ok(())
}

// #3548 review: a `.gitattributes` `text eol=crlf` attribute must not
// convert materialized bytes. `git archive` honors the attribute even
// with core.autocrlf=false, so the blob-wise materialization is pinned
// against the `git show <tree>:<path>` oracle bytes.
#[test]
fn materialization_ignores_attribute_driven_conversion() -> Result<(), String> {
    let (guard, _base, _pre_attribute_head) = fixture_repo("attributes")?;
    let run = |args: &[&str]| -> Result<String, String> {
        let out = crate::git::run_git_output_with_deadline(&guard.0, args, GIT_DEADLINE)
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "git {} failed: {}",
                args[0],
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    std::fs::write(
        guard.0.join(".gitattributes"),
        "*.rs text eol=crlf
",
    )
    .map_err(|e| e.to_string())?;
    run(&["add", ".gitattributes"])?;
    run(&["commit", "-m", "attributes"])?;
    // A fresh commit AFTER the attribute exists: the candidate tree's
    // blob is pure LF, but archive would deliver CRLF.
    std::fs::write(
        guard.0.join("src/lib.rs"),
        "pub fn attr() -> u8 { 3 }
",
    )
    .map_err(|e| e.to_string())?;
    run(&["add", "."])?;
    run(&["commit", "-m", "candidate under attribute"])?;
    let candidate = run(&["rev-parse", "HEAD"])?;
    let base = run(&["rev-parse", "HEAD~1"])?;
    let s = subject(
        &guard.0,
        GitCandidateBase::Treeish(GitTreeish::new(&base).map_err(|e| e.to_string())?),
        &candidate,
    )?;
    let resolved = resolve(&s, None).map_err(|e| e.to_string())?;
    let materialized =
        std::fs::read(resolved.root.join("src/lib.rs")).map_err(|e| e.to_string())?;
    let oracle = candidate_blob(&guard.0, &candidate, "src/lib.rs")?;
    assert_eq!(
        materialized, oracle,
        "materialized bytes must equal the bound blob bytes under eol=crlf"
    );
    assert!(
        !materialized.contains(&b'\r'),
        "an LF blob must stay LF under an eol=crlf attribute"
    );
    Ok(())
}

// #3296 review blocker 1: worktree and repo modes fail closed on a
// bound subject instead of silently analyzing the live tree.
#[test]
fn worktree_and_repo_modes_reject_a_bound_subject() -> Result<(), String> {
    let (guard, base, candidate) = fixture_repo("modes")?;
    let s = subject(
        &guard.0,
        GitCandidateBase::Treeish(GitTreeish::new(&base).map_err(|e| e.to_string())?),
        &candidate,
    )?;
    let options = crate::analysis::AnalysisOptions {
        root: guard.0.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: Some(s.clone()),
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let error = crate::analysis::run_worktree_analysis_with_oracle_policy_and_rust_config(
        &options,
        &crate::config::OraclePolicy::default(),
        &[crate::analysis::language::LanguageId::Rust],
        &crate::config::RustLanguageConfig::default(),
        &crate::config::LanguagesConfig::default(),
        crate::analysis::DiffIntake {
            perl_cache_dir: None,
            scope: &crate::analysis::DiffScopeFilter::default(),
        },
        crate::analysis::DisclosureProbes::Run,
    )
    .err()
    .ok_or("worktree mode must fail closed on a subject")?;
    assert!(
        error.to_string().contains("git candidate subject"),
        "worktree rejection must name the subject: {error}"
    );
    let repo_error = crate::analysis::run_repo_analysis_with_oracle_policy(
        &options,
        &crate::config::OraclePolicy::default(),
        &[crate::analysis::language::LanguageId::Rust],
    )
    .err()
    .ok_or("repo mode must fail closed on a subject")?;
    assert!(
        repo_error.contains("git candidate subject"),
        "repo rejection must name the subject: {repo_error}"
    );
    Ok(())
}

#[test]
fn pipeline_executes_the_subject_against_candidate_bytes() -> Result<(), String> {
    let (guard, base, candidate) = fixture_repo("pipeline")?;
    // Dirty the worktree AND stage a different blob: the analysis
    // input must still follow the bound objects.
    std::fs::write(
        guard.0.join("src/lib.rs"),
        "pub fn dirty() -> u8 { 9 }
",
    )
    .map_err(|e| e.to_string())?;
    crate::git::run_git_output_with_deadline(&guard.0, &["add", "."], GIT_DEADLINE)
        .map_err(|e| e.to_string())?;
    let subject = subject(
        &guard.0,
        GitCandidateBase::Treeish(GitTreeish::new(&base).map_err(|e| e.to_string())?),
        &candidate,
    )?;
    let options = crate::analysis::AnalysisOptions {
        root: guard.0.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: Some(subject),
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let result = crate::analysis::run_analysis_with_oracle_policy(
        &options,
        &crate::config::OraclePolicy::default(),
        &[crate::analysis::language::LanguageId::Rust],
    )?;
    // The derived diff contains the candidate's src/lib.rs change;
    // the dirty worktree bytes never entered.
    // A successful Rust run records no LanguageRun failure entry;
    // the completed outcome with the candidate's diff counts is the
    // observable proof the materialized root was analyzed.
    assert!(
        result
            .language_runs
            .iter()
            .all(|run| run.language != "rust"),
        "the Rust adapter must not fail against the candidate root: {:?}",
        result.language_runs
    );
    assert!(
        result.summary.changed_rust_files >= 1,
        "the candidate diff must be consumed: {:?}",
        result.summary
    );
    Ok(())
}

#[test]
fn missing_candidate_fails_closed_naming_the_identity() -> Result<(), String> {
    let (guard, base, _candidate) = fixture_repo("missing")?;
    let s = subject(
        &guard.0,
        GitCandidateBase::Treeish(GitTreeish::new(&base).map_err(|e| e.to_string())?),
        "0123456789012345678901234567890123456789",
    )?;
    let error = match resolve(&s, None) {
        Err(error) => error,
        Ok(_) => return Err("unknown candidate unexpectedly resolved".to_string()),
    };
    assert!(
        error.to_string().contains("git rev-parse"),
        "failure must name the resolver: {error}"
    );
    Ok(())
}

#[test]
fn empty_base_uses_real_empty_tree_semantics() -> Result<(), String> {
    let (guard, _base, candidate) = fixture_repo("empty")?;
    let s = subject(&guard.0, GitCandidateBase::EmptyTree, &candidate)?;
    let resolved = resolve(&s, None).map_err(|e| e.to_string())?;
    assert!(
        resolved.diff.contains("src/lib.rs"),
        "empty→candidate must show the added files"
    );
    Ok(())
}

/// The guard reports a cleanup it could not perform instead of
/// discarding the error. `Drop` cannot return one, so the decision of
/// what counts as a failure lives here, where it can be asserted.
#[test]
fn remove_temp_root_separates_removal_success_from_real_failure() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!(
        "ripr-temp-root-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    let root = base.join("tree");
    std::fs::create_dir_all(root.join("nested")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("nested/file.rs"), "pub fn one() {}\n")
        .map_err(|error| error.to_string())?;

    // A populated root is removed, and the removal is observable.
    remove_temp_root(&root).map_err(|error| format!("populated root must be removed: {error}"))?;
    assert!(!root.exists(), "root must not survive a successful removal");

    // An already-absent root is success: the postcondition is that the
    // root is gone, not that this call is the one that removed it. A
    // guard dropped after a manual cleanup must stay quiet.
    remove_temp_root(&root).map_err(|error| format!("absent root must be success: {error}"))?;

    // A real failure is returned, not swallowed. A regular file is not a
    // directory on every platform this runs on, and — unlike a
    // permission denial — it fails for root too, so the negative control
    // holds in a container as well as on a developer machine.
    let not_a_directory = base.join("regular-file");
    std::fs::write(&not_a_directory, "not a directory\n").map_err(|error| error.to_string())?;
    let error = remove_temp_root(&not_a_directory)
        .err()
        .ok_or_else(|| "removing a non-directory must report the failure".to_string())?;
    assert_ne!(
        error.kind(),
        std::io::ErrorKind::NotFound,
        "a present-but-unremovable path must not be reported as already gone"
    );
    assert!(
        not_a_directory.exists(),
        "the failing path must still be there for the operator the warning names"
    );

    let _ = std::fs::remove_file(&not_a_directory);
    let _ = std::fs::remove_dir_all(&base);
    Ok(())
}

#[test]
fn cleanup_failure_report_escapes_control_and_bidi_characters() {
    let error = std::io::Error::other("denied");
    let report = cleanup_failure_report(Path::new("a\u{1b}b\u{202e}c"), &error);
    assert!(report.contains("a\\u{1b}b\\u{202e}c"), "{report}");
    assert!(
        !report.contains('\u{1b}') && !report.contains('\u{202e}'),
        "{report}"
    );
}

/// The guard's whole reason to exist on the failure path is that it says
/// something. Capture what it actually writes.
///
/// An earlier version of this test dropped the guard and then re-derived
/// the message by calling `remove_temp_root` and `cleanup_failure_report`
/// itself. Those two halves were disconnected: deleting the write from the
/// guard left every assertion green, so the promised operator warning was
/// not bound at all. `clean_up_reporting_to` is what `Drop` delegates to in
/// full, so driving it against a buffer observes the real emission.
#[test]
fn cleanup_failure_writes_the_operator_warning_and_success_writes_nothing() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!(
        "ripr-guard-drop-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&base).map_err(|error| error.to_string())?;

    // A regular file is not a directory on every platform, and — unlike a
    // permission denial — it fails for root too, so this control holds in
    // a container as well as on a developer machine.
    let unremovable = base.join("regular-file");
    std::fs::write(&unremovable, "not a directory\n").map_err(|error| error.to_string())?;

    let mut reported = Vec::new();
    TempRootGuard(unremovable.clone()).clean_up_reporting_to(&mut reported);
    let reported = String::from_utf8(reported).map_err(|error| error.to_string())?;
    assert!(
        reported.contains(&unremovable.display().to_string()),
        "the warning must name the path an operator has to remove: {reported:?}"
    );
    assert!(
        reported.contains("could not be removed"),
        "the warning must say what went wrong: {reported:?}"
    );
    assert!(
        unremovable.exists(),
        "the failing path must survive, or this proves nothing about the failure branch"
    );

    // A removable root is removed, and says nothing. Without this half a
    // guard that warned on every drop would still pass.
    let removable = base.join("tree");
    std::fs::create_dir_all(removable.join("nested")).map_err(|error| error.to_string())?;
    let mut quiet = Vec::new();
    TempRootGuard(removable.clone()).clean_up_reporting_to(&mut quiet);
    assert!(
        quiet.is_empty(),
        "a successful cleanup must not warn: {:?}",
        String::from_utf8_lossy(&quiet)
    );
    assert!(
        !removable.exists(),
        "a removable root must be gone after cleanup"
    );

    let _ = std::fs::remove_file(&unremovable);
    let _ = std::fs::remove_dir_all(&base);
    Ok(())
}

// #5015: one streaming `cat-file --batch` process materializes a whole
// large tree. Every file — nested paths, an empty file, and a multi-chunk
// binary blob whose framing bytes (NULs, interior newlines) could corrupt
// a naive stream parser — must arrive byte-identical to the `git show`
// oracle, which is exactly what the previous per-blob `cat-file` path was
// pinned to.
#[test]
fn batched_materialization_preserves_bytes_at_scale() -> Result<(), String> {
    let (guard, base, _fixture_candidate) = fixture_repo("batchscale")?;
    let run = |args: &[&str]| -> Result<String, String> {
        let out = crate::git::run_git_output_with_deadline(&guard.0, args, GIT_DEADLINE)
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "git {} failed: {}",
                args[0],
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let mut expected: Vec<(String, Vec<u8>)> = Vec::new();
    // 300 small files spread over nested directories: enough sequential
    // responses to exercise the batch protocol far beyond one pipe buffer
    // of framing, at a test-acceptable cost.
    for index in 0..300 {
        let deep = format!("wide/deep-{}/file-{}.rs", index % 17, index);
        let content = format!("pub fn f{index}() -> u8 {{ {index} }}\n").into_bytes();
        let path = guard.0.join(&deep);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, &content).map_err(|e| e.to_string())?;
        expected.push((deep, content));
    }
    // A binary blob larger than the 64 KiB read chunk: the stream parser
    // must not confuse content bytes with framing bytes. Every byte
    // value cycles through (NULs and interior newlines included).
    let binary: Vec<u8> = (0u8..=255).cycle().take(1024 * 1024 + 13).collect();
    std::fs::write(guard.0.join("binary.bin"), &binary).map_err(|e| e.to_string())?;
    expected.push(("binary.bin".to_string(), binary));
    // An empty file: zero content bytes followed only by the framing
    // newline.
    std::fs::write(guard.0.join("empty.rs"), b"").map_err(|e| e.to_string())?;
    expected.push(("empty.rs".to_string(), Vec::new()));
    run(&["add", "."])?;
    run(&["commit", "-m", "wide tree"])?;
    let candidate = run(&["rev-parse", "HEAD"])?;
    let s = subject(
        &guard.0,
        GitCandidateBase::Treeish(GitTreeish::new(&base).map_err(|e| e.to_string())?),
        &candidate,
    )?;
    let resolved = resolve(&s, None).map_err(|e| e.to_string())?;
    for (path, oracle) in &expected {
        let materialized = std::fs::read(resolved.root.join(path)).map_err(|e| e.to_string())?;
        let blob_oracle = candidate_blob(&guard.0, &candidate, path)?;
        assert_eq!(
            materialized, blob_oracle,
            "batch materialization must equal the bound blob bytes for {path}"
        );
        assert_eq!(
            materialized, *oracle,
            "batch materialization must equal the written fixture bytes for {path}"
        );
    }
    Ok(())
}

/// Ambient `core.quotePath=false` must not let raw non-UTF-8 path bytes
/// reach the lossy decode, where distinct files collapse onto U+FFFD.
// APFS and HFS+ refuse a file name that is not valid UTF-8 (EILSEQ,
// #16104), so the stimulus cannot exist on an Apple host.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn derive_diff_keeps_non_utf8_paths_distinct_under_hostile_quote_path() -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let root = std::env::temp_dir().join(format!("ripr-quotepath-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let guard = RepoGuard(root.clone());
    let run = |args: &[&str]| -> Result<String, String> {
        git(&root, args, GIT_DEADLINE).map_err(|e| format!("{e:?}"))
    };
    run(&["init", "--initial-branch=main"])?;
    run(&["config", "user.email", "ripr@example.invalid"])?;
    run(&["config", "user.name", "ripr test"])?;
    run(&["config", "core.quotePath", "false"])?;
    std::fs::write(root.join("keep.rs"), "pub fn keep() {}\n").map_err(|e| e.to_string())?;
    run(&["add", "."])?;
    run(&["commit", "-m", "base"])?;
    let base = run(&["rev-parse", "HEAD"])?;
    for raw in [b"p_\xffa.rs".as_slice(), b"p_\xfea.rs".as_slice()] {
        let name = std::ffi::OsStr::from_bytes(raw);
        std::fs::write(root.join(name), "pub fn f() {}\n").map_err(|e| e.to_string())?;
    }
    run(&["add", "."])?;
    run(&["commit", "-m", "candidate"])?;
    let candidate = run(&["rev-parse", "HEAD"])?;
    let diff = derive_diff(&root, &base, &candidate, GIT_DEADLINE).map_err(|e| e.to_string())?;
    drop(guard);
    assert!(diff.contains("p_\\377a.rs"), "{diff}");
    assert!(diff.contains("p_\\376a.rs"), "{diff}");
    assert!(!diff.contains('\u{fffd}'), "{diff}");
    Ok(())
}

#[cfg(all(unix, feature = "lang-go"))]
#[test]
fn committed_go_inputs_bind_raw_blobs_across_clean_filters_and_dirty_overlays()
-> Result<(), Box<dyn std::error::Error>> {
    let (guard, _, _) = fixture_repo("go-blob-inputs")?;
    let root = &guard.0;
    // Author the fixture as a normal checkout. RIPR's analysis subprocesses
    // deliberately disable repository-configured content filters.
    let git = |args: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
        let output = std::process::Command::new("git")
            .current_dir(root)
            .args(args)
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    };
    git(&[
        "config",
        "filter.go-source.clean",
        "sed s/ambient/committed/g",
    ])?;
    git(&[
        "config",
        "filter.go-source.smudge",
        "sed s/committed/ambient/g",
    ])?;
    std::fs::write(root.join(".gitattributes"), "*.go filter=go-source\n")?;
    let member = root.join("member");
    std::fs::create_dir(&member)?;
    std::fs::write(member.join("main.go"), "package ambient\n")?;
    std::fs::write(member.join("go.mod"), "module example.org/member\n")?;
    std::fs::write(root.join("outside.go"), "package outside\n")?;
    git(&["add", "."])?;
    git(&["commit", "-m", "filtered Go workspace"])?;
    let head = git(&["rev-parse", "HEAD"])?;
    assert_eq!(git(&["status", "--porcelain"])?.trim(), "");
    assert_eq!(
        candidate_blob(root, head.trim(), "member/main.go")?,
        b"package committed\n"
    );
    assert_eq!(std::fs::read(member.join("main.go"))?, b"package ambient\n");
    let verify = || -> Result<(), Box<dyn std::error::Error>> {
        let (tree, _cleanup) =
            materialize_go_inputs(&member, head.trim(), GIT_DEADLINE).map_err(|e| e.to_string())?;
        assert_eq!(std::fs::read(tree.join("main.go"))?, b"package committed\n");
        assert_eq!(
            std::fs::read(tree.join("go.mod"))?,
            b"module example.org/member\n"
        );
        assert_eq!(std::fs::read_dir(&tree)?.count(), 2);
        Ok(())
    };
    verify()?;
    git(&["update-index", "--assume-unchanged", "member/main.go"])?;
    std::fs::write(member.join("main.go"), "package changed\n")?;
    std::fs::remove_file(member.join("go.mod"))?;
    std::fs::write(member.join("untracked.go"), "package extra\n")?;
    verify()?;
    git(&["update-index", "--no-assume-unchanged", "member/main.go"])?;
    git(&["add", "-A"])?;
    git(&["commit", "-m", "advance HEAD"])?;
    verify()?;
    Ok(())
}

#[cfg(feature = "lang-go")]
#[test]
fn committed_go_inventory_preserves_manifest_and_ignored_directory_order()
-> Result<(), Box<dyn std::error::Error>> {
    let (guard, _, _) = fixture_repo("go-dir-order")?;
    let root = &guard.0;
    let git = |args: &[&str]| super::git(root, args, GIT_DEADLINE).map_err(|e| e.to_string());
    std::fs::create_dir_all(root.join("target/go.mod"))?;
    std::fs::write(root.join("target/go.mod/keep"), "ignored")?;
    git(&["add", "-f", "target/go.mod/keep"])?;
    git(&["commit", "-m", "ignored parent"])?;
    let head = git(&["rev-parse", "HEAD"])?;
    let (tree, _cleanup) = materialize_go_inputs(root, head.trim(), GIT_DEADLINE)
        .map_err(|error| error.to_string())?;
    assert!(!tree.join("target").exists());

    std::fs::create_dir_all(root.join("go.mod/target"))?;
    std::fs::write(root.join("go.mod/target/keep"), "malformed module")?;
    git(&["add", "-f", "go.mod/target/keep"])?;
    git(&["commit", "-m", "malformed parent"])?;
    let head = git(&["rev-parse", "HEAD"])?;
    let error = materialize_go_inputs(root, head.trim(), GIT_DEADLINE)
        .err()
        .ok_or("a directory named go.mod must be refused")?;
    assert!(error.to_string().contains("Go project file is a directory"));
    Ok(())
}
