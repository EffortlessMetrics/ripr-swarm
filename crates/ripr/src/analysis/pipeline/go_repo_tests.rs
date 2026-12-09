//! Repository-mode Go selection through the on-disk configuration loader.
#![cfg(any(
    all(unix, feature = "lang-go"),
    all(feature = "lang-rust", not(feature = "lang-go"))
))]

use super::run_repo_pipeline_with_oracle_policy_and_rust_config;
use crate::analysis::language_outcome::LanguageOutcomeStatus;
use crate::analysis::{AnalysisMode, AnalysisOptions, AnalysisResult, LanguageRunStatus};
use crate::config::load_for_root;
use std::{error::Error, fs, path::Path};

fn module(root: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(root)?;
    fs::write(
        root.join("go.mod"),
        "module example.test/pricing\n\ngo 1.22\n",
    )?;
    fs::write(
        root.join("price.go"),
        "package pricing\nfunc Price() int { return 1 }\n",
    )?;
    fs::write(root.join("price_test.go"), "package pricing\n")?;
    Ok(())
}

fn analyze(root: &Path) -> Result<AnalysisResult, String> {
    let config = load_for_root(root)?;
    let options = AnalysisOptions {
        root: root.to_owned(),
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
    };
    run_repo_pipeline_with_oracle_policy_and_rust_config(
        &options,
        &config.oracles,
        config.languages.enabled(),
        &config.languages.rust,
        &config.languages,
    )
}

fn go_status(result: &AnalysisResult) -> Option<LanguageOutcomeStatus> {
    result
        .language_view
        .as_ref()?
        .rows
        .iter()
        .find(|row| row.label == "go")
        .map(|row| row.status)
}

fn production(result: &AnalysisResult, language: &str) -> usize {
    result
        .summary
        .changed_files_by_language
        .iter()
        .filter(|row| row.language == language)
        .map(|row| row.files)
        .sum()
}

#[cfg(all(unix, feature = "lang-go"))]
#[test]
fn public_repo_check_retains_go_syntax_limits_and_production_counts() -> Result<(), Box<dyn Error>>
{
    use crate::app::{CheckInput, check_workspace_repo_with_config};

    let root = tempfile::tempdir()?;
    module(root.path())?;
    fs::write(
        root.path().join("ripr.toml"),
        "[languages]\nenabled = [\"go\"]\n",
    )?;
    let config = load_for_root(root.path())?;
    let output = check_workspace_repo_with_config(
        CheckInput {
            root: root.path().to_owned(),
            ..CheckInput::default()
        },
        &config,
    )?;
    assert_eq!(output.summary.changed_rust_files, 0);
    assert!(output.findings.is_empty());
    assert_eq!(output.language_runs.len(), 1);
    assert_eq!(output.language_runs[0].language, "go");
    assert_eq!(output.language_runs[0].status, LanguageRunStatus::Partial);
    assert!(
        output
            .summary
            .changed_files_by_language
            .iter()
            .any(|row| row.language == "go" && row.files == 1)
    );
    Ok(())
}

#[cfg(all(unix, feature = "lang-go"))]
#[test]
fn go_only_selection_keeps_syntax_partial_and_counts_only_admitted_production()
-> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    module(root.path())?;
    fs::write(
        root.path().join("ripr.toml"),
        "[languages]\nenabled = [\"go\"]\n",
    )?;
    let broken = root.path().join("broken.go");
    fs::write(&broken, "package pricing\nfunc Broken() int { return ( }\n")?;

    let before = analyze(root.path())?;
    assert_eq!(go_status(&before), Some(LanguageOutcomeStatus::Partial));
    assert_eq!(before.summary.changed_rust_files, 0);
    assert_eq!(production(&before, "go"), 1);
    assert!(before.findings.is_empty());
    let runs: Vec<_> = before
        .language_runs
        .iter()
        .filter(|row| row.language == "go")
        .collect();
    assert_eq!(runs.len(), 1);
    assert_eq!(
        runs.first().map(|row| row.status),
        Some(LanguageRunStatus::Partial)
    );
    assert!(
        before
            .preview_language_advisories
            .iter()
            .any(|row| row.language == "go" && row.enabled)
    );

    fs::write(broken, "package pricing\nfunc Fixed() int { return 2 }\n")?;
    let after = analyze(root.path())?;
    assert_eq!(production(&after, "go"), 2);
    assert_eq!(go_status(&after), Some(LanguageOutcomeStatus::Partial));
    assert!(after.findings.is_empty());
    let reason = after
        .language_runs
        .iter()
        .find(|row| row.language == "go")
        .and_then(|row| row.reason.as_deref())
        .ok_or("missing Go repository limitation")?;
    assert!(
        reason.contains("syntax") && reason.contains("unavailable"),
        "{reason}"
    );
    Ok(())
}

#[cfg(all(unix, feature = "lang-rust", feature = "lang-go"))]
#[test]
fn mixed_repo_keeps_rust_evidence_and_discloses_disabled_go() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    module(root.path())?;
    fs::create_dir_all(root.path().join("src"))?;
    fs::write(
        root.path().join("Cargo.toml"),
        "[package]\nname='pricing'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    fs::write(
        root.path().join("src/lib.rs"),
        "pub fn discounted(price: i32) -> bool {\n    price > 100\n}\n",
    )?;
    let policy = root.path().join("ripr.toml");
    fs::write(&policy, "[languages]\nenabled=['rust','go']\n")?;
    let both = analyze(root.path())?;
    assert_eq!(production(&both, "go"), 1);
    assert_eq!(go_status(&both), Some(LanguageOutcomeStatus::Partial));
    assert_eq!(production(&both, "rust"), 1);
    assert_eq!(both.summary.changed_rust_files, 1);
    assert!(!both.findings.is_empty());

    fs::write(policy, "[languages]\nenabled=['rust']\n")?;
    let rust = analyze(root.path())?;
    assert_eq!(rust.findings, both.findings);
    assert_eq!(production(&rust, "rust"), 1);
    assert_eq!(production(&rust, "go"), 0);
    assert_eq!(go_status(&rust), Some(LanguageOutcomeStatus::NotSelected));
    assert!(!rust.language_runs.iter().any(|row| row.language == "go"));
    assert!(
        rust.preview_language_advisories
            .iter()
            .any(|row| row.language == "go" && !row.enabled)
    );
    Ok(())
}

#[cfg(all(feature = "lang-rust", not(feature = "lang-go")))]
#[test]
fn unavailable_inherited_go_policy_reports_one_run_without_production_credit()
-> Result<(), Box<dyn Error>> {
    let repo = tempfile::tempdir()?;
    fs::write(
        repo.path().join("Cargo.toml"),
        "[workspace]\nmembers=['member']\n",
    )?;
    fs::write(
        repo.path().join("ripr.toml"),
        "[languages]\nenabled=['rust','go']\n",
    )?;
    let member = repo.path().join("member");
    module(&member)?;
    fs::create_dir_all(member.join("src"))?;
    fs::write(
        member.join("Cargo.toml"),
        "[package]\nname='pricing'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    fs::write(
        member.join("src/lib.rs"),
        "pub fn price(value: u32) -> bool {\n    value > 100\n}\n",
    )?;
    let result = analyze(&member)?;
    assert_eq!(production(&result, "rust"), 1);
    assert_eq!(production(&result, "go"), 0);
    assert_eq!(go_status(&result), Some(LanguageOutcomeStatus::Unavailable));
    let go: Vec<_> = result
        .language_runs
        .iter()
        .filter(|run| run.language == "go")
        .collect();
    assert_eq!(go.len(), 1);
    assert_eq!(
        go.first().map(|row| row.status),
        Some(LanguageRunStatus::Unavailable)
    );
    assert!(result.preview_language_advisories.iter().any(|row| {
        row.language == "go"
            && !row.enabled
            && row
                .unavailable_adapter_recovery()
                .is_some_and(|recovery| recovery.contains("lang-go"))
    }));
    Ok(())
}

#[cfg(all(unix, feature = "lang-go"))]
#[test]
fn cancelled_go_repo_selection_cannot_return_a_partial_success() -> Result<(), Box<dyn Error>> {
    use crate::analysis::cancellation::{self, AnalysisAbortKind, AnalysisCancellationToken};
    let repo = tempfile::tempdir()?;
    module(repo.path())?;
    fs::write(
        repo.path().join("ripr.toml"),
        "[languages]\nenabled=['go']\n",
    )?;
    let token = AnalysisCancellationToken::new();
    assert!(token.cancel(AnalysisAbortKind::Cancelled));
    let error = cancellation::with_token(&token, || analyze(repo.path()))
        .err()
        .ok_or("cancelled repository returned a successful run")?;
    assert!(cancellation::is_cancellation_error(&error), "{error}");
    assert_eq!(token.observed_abort(), Some(AnalysisAbortKind::Cancelled));
    Ok(())
}
