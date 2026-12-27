#![cfg(not(ripr_lib_test_skip = "analysis::diff::head_commit_naming"))]
use super::super::{
    AnalyzedRevisions, HeadCommitNaming, head_commit_naming_limitation,
    merge_head_commit_naming_limitation, resolve_analyzed_revisions,
};
use super::{ignore_remove_dir_all, init_git_repo, run_git_checked, unique_fixture_root};
use crate::analysis_outcome::{AnalysisLimitationKind, AnalysisOutcome, AnalysisOutcomeKind};
use std::fs;
use std::time::Duration;

#[test]
fn loaded_head_commit_is_reused_without_a_fresh_rev_parse() -> std::io::Result<()> {
    let dir = unique_fixture_root("loaded-head-commit")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    let loaded = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let revisions = resolve_analyzed_revisions(&dir, "HEAD", false, None, None, None, Some(loaded));
    assert_eq!(revisions.head_commit.as_deref(), Some(loaded));
    assert_eq!(revisions.head_commit_naming, HeadCommitNaming::Disclosed);
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn unanswered_head_probe_records_a_naming_limitation() -> std::io::Result<()> {
    let dir = unique_fixture_root("head-naming-limit")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    let revisions = resolve_analyzed_revisions(
        &dir,
        "HEAD~1",
        false,
        Some(Duration::ZERO),
        None,
        None,
        None,
    );
    assert!(revisions.head_commit.is_none());
    assert_eq!(
        revisions.head_commit_naming,
        HeadCommitNaming::ProbeUnanswered
    );
    let limitation = head_commit_naming_limitation(&revisions)
        .map_err(std::io::Error::other)?
        .ok_or_else(|| std::io::Error::other("expected a naming limitation"))?;
    assert_eq!(limitation.kind, AnalysisLimitationKind::ProducerFailure);
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn confirmed_unborn_head_discloses_absence_without_a_naming_limitation() -> std::io::Result<()> {
    let dir = unique_fixture_root("head-naming-unborn")?;
    ignore_remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    run_git_checked(&dir, &["init", "-q"])?;
    let revisions = resolve_analyzed_revisions(&dir, "HEAD", false, None, None, None, None);
    assert!(revisions.head_commit.is_none());
    assert_eq!(revisions.head_commit_naming, HeadCommitNaming::Disclosed);
    assert!(
        head_commit_naming_limitation(&revisions)
            .map_err(std::io::Error::other)?
            .is_none()
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn failed_head_commit_peel_with_resolved_ref_is_not_treated_as_disclosed() -> std::io::Result<()> {
    let dir = unique_fixture_root("head-naming-deleted-tip")?;
    ignore_remove_dir_all(&dir);
    init_git_repo(&dir, "main")?;
    run_git_checked(&dir, &["config", "gc.auto", "0"])?;
    fs::write(dir.join("a.txt"), "a\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "-m", "A"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "-b", "feature"])?;
    fs::write(dir.join("b.txt"), "b\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "--quiet", "-m", "F"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "main"])?;
    fs::write(dir.join("c.txt"), "c\n")?;
    run_git_checked(&dir, &["add", "."])?;
    run_git_checked(&dir, &["commit", "--quiet", "-m", "B"])?;
    run_git_checked(&dir, &["checkout", "--quiet", "feature"])?;

    let tip = run_git_checked(&dir, &["rev-parse", "feature"])?;
    let tip = tip.trim();
    let object = dir.join(".git/objects").join(&tip[..2]).join(&tip[2..]);
    fs::remove_file(object)?;
    run_git_checked(&dir, &["rev-parse", "--verify", "--quiet", "HEAD"])?;

    let revisions = resolve_analyzed_revisions(&dir, "main", false, None, None, None, None);
    assert!(revisions.head_commit.is_none());
    assert_eq!(
        revisions.head_commit_naming,
        HeadCommitNaming::ProbeUnanswered
    );
    assert!(
        head_commit_naming_limitation(&revisions)
            .map_err(std::io::Error::other)?
            .is_some(),
        "a fatal peel failure must not be read as a confirmed absent HEAD"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn merge_head_commit_naming_limitation_marks_a_complete_outcome_partial() -> Result<(), String> {
    let mut result = crate::analysis::AnalysisResult {
        value_origins: crate::value_origins::ValueOrigins::default(),
        harness_projections: Vec::new(),
        analysis_outcome: Some(AnalysisOutcome::new(
            AnalysisOutcomeKind::NoScope,
            Default::default(),
            Default::default(),
            Vec::new(),
        )?),
        summary: Default::default(),
        findings: Vec::new(),
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        partial_scope: None,
        effective_base: Some("HEAD~1".to_string()),
        uncommitted_source_paths: Vec::new(),
        analyzed_revisions: Some(AnalyzedRevisions {
            base_ref: "HEAD~1".to_string(),
            working_tree: false,
            head_commit_naming: HeadCommitNaming::ProbeUnanswered,
            ..AnalyzedRevisions::default()
        }),
        untracked_source_paths: Vec::new(),
        ignored_source_paths: Vec::new(),
        preview_fact_caches: Vec::new(),
        rust_diagnostic_origins: Default::default(),
        rust_consumed_sources: Default::default(),
        owner_opt_outs: Vec::new(),
        language_view: None,
        changed_lines: None,
    };
    merge_head_commit_naming_limitation(&mut result)?;
    let outcome = result
        .analysis_outcome
        .as_ref()
        .ok_or_else(|| "outcome must remain present".to_string())?;
    assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
    assert!(
        outcome
            .limitations
            .iter()
            .any(|limitation| limitation.kind == AnalysisLimitationKind::ProducerFailure),
        "limitations: {:?}",
        outcome.limitations
    );
    assert!(
        !outcome.kind.is_complete(),
        "a missing head.commit after an unanswered probe must not claim analysis_complete"
    );
    Ok(())
}
