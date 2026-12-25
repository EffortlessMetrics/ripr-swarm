#![cfg(not(ripr_lib_test_skip = "analysis::git_candidate_entry_tests"))]
use super::*;
use crate::domain::{GitCandidateBase, GitCandidateSubject, GitObjectId};

fn subject_options() -> Result<AnalysisOptions, String> {
    Ok(AnalysisOptions {
        git_candidate: Some(GitCandidateSubject::new(
            std::env::temp_dir(),
            GitCandidateBase::EmptyTree,
            GitObjectId::parse("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
                .map_err(|error| error.to_string())?,
        )),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        ..default_options_for_entry_test()?
    })
}

fn default_options_for_entry_test() -> Result<AnalysisOptions, String> {
    Ok(AnalysisOptions {
        root: std::env::temp_dir(),
        base: None,
        diff_file: None,
        mode: AnalysisMode::Draft,
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    })
}

#[test]
fn direct_analysis_entries_reject_git_candidate_subjects() -> Result<(), String> {
    // #3276: the direct public entries must never execute a subject
    // against worktree/diff semantics. The named error is the single
    // authority (GitCandidateSubjectError::ExecutionUnsupported).
    let options = subject_options()?;
    let error = run_analysis(&options)
        .err()
        .unwrap_or_else(|| "expected rejection".to_string());
    assert!(
        error.contains("refusing to fall back"),
        "run_analysis must fail closed: {error:?}"
    );
    let repo_error = run_repo_analysis(&options)
        .err()
        .unwrap_or_else(|| "expected rejection".to_string());
    assert!(
        repo_error.contains("refusing to fall back"),
        "run_repo_analysis must fail closed: {repo_error:?}"
    );
    Ok(())
}
