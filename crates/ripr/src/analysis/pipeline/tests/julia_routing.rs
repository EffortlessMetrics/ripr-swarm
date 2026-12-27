//! Julia routing, disclosure and skip behavior in both feature builds.
use super::*;

const FILE: &str = "src/Stats.jl";

fn limitation_text(analysis: &AnalysisResult) -> Result<String, String> {
    let outcome = analysis
        .analysis_outcome
        .as_ref()
        .ok_or("expected a typed analysis outcome")?;
    serde_json::to_string(&outcome.limitations).map_err(|error| error.to_string())
}

#[cfg(not(feature = "lang-julia"))]
#[test]
fn julia_file_stays_a_typed_unanalyzed_limitation_without_the_adapter() -> Result<(), String> {
    let (analysis, aggregate) = run_aggregate(
        "julia-feature-off",
        &[FILE],
        &ts_diff(&[FILE]),
        &[LanguageId::Rust],
    )?;
    let text = limitation_text(&analysis)?;
    assert!(
        text.contains("language_scope_unsupported") && text.contains("Julia: 1"),
        "{text}"
    );
    assert!(analysis.preview_language_advisories.is_empty());
    assert_eq!(aggregate.completeness(), DiffCompleteness::Incomplete);
    Ok(())
}

#[cfg(feature = "lang-julia")]
#[test]
fn julia_file_is_disclosed_as_not_enabled_when_only_compiled() -> Result<(), String> {
    let (analysis, aggregate) = run_aggregate(
        "julia-not-enabled",
        &[FILE],
        &ts_diff(&[FILE]),
        &[LanguageId::Rust],
    )?;
    let advisory = analysis
        .preview_language_advisories
        .iter()
        .find(|advisory| advisory.language == "julia")
        .ok_or("expected a Julia preview advisory")?;
    assert!(!advisory.enabled);
    assert_eq!(advisory.sample_paths, vec![FILE]);
    assert!(advisory.not_enabled_why().contains("julia"));
    let text = limitation_text(&analysis)?;
    assert!(text.contains("julia"), "{text}");
    assert_eq!(
        child_status(&aggregate, "julia"),
        Some(LanguageOutcomeStatus::NotSelected)
    );
    assert_eq!(aggregate.completeness(), DiffCompleteness::Incomplete);
    Ok(())
}

#[cfg(feature = "lang-julia")]
#[test]
fn julia_diff_without_a_julia_file_adds_no_limitation() -> Result<(), String> {
    let (analysis, _) = run_aggregate(
        "julia-untouched",
        &["README.md"],
        &ts_diff(&["README.md"]),
        &[LanguageId::Julia],
    )?;
    let text = limitation_text(&analysis)?;
    assert!(!text.to_lowercase().contains("julia"), "{text}");
    assert!(analysis.findings.is_empty());
    Ok(())
}

#[cfg(feature = "lang-julia")]
#[test]
fn julia_repo_mode_is_a_named_partial_run_with_no_finding() -> Result<(), String> {
    let root = temp_root("julia-repo-mode")?;
    write(&root.join(FILE), "f(x) = x > 0\n")?;
    let diff_file = root.join("unused.diff");
    let result = run_repo_pipeline_with_oracle_policy(
        &aggregate_options(root.clone(), diff_file),
        &OraclePolicy::default(),
        &[LanguageId::Julia],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    assert!(result.findings.is_empty());
    let run = result
        .language_runs
        .iter()
        .find(|run| run.language == "julia")
        .ok_or("expected a Julia language run")?;
    assert_eq!(run.status, LanguageRunStatus::Partial);
    assert!(
        run.reason
            .as_deref()
            .is_some_and(|reason| reason.contains("Julia repository mode is not implemented")),
        "{run:?}"
    );
    Ok(())
}

#[cfg(feature = "lang-julia")]
#[test]
fn julia_changed_lines_are_bounded_by_the_shared_line_limit() -> Result<(), String> {
    let limit = crate::analysis::language::diff_changed_rust_line_limit()?;
    let mut file = changed_file(FILE);
    let line = diff::ChangedLine {
        line: 1,
        text: "x = 1".to_string(),
        new_side_line: 1,
    };
    file.added_lines = vec![line; limit + 1];
    let config = crate::config::LanguagesConfig::default();
    let refused = enforce_changed_preview_line_limits(
        &[LanguageId::Julia],
        std::slice::from_ref(&file),
        &config,
    );
    assert!(
        refused.is_err_and(|error| error.to_string().contains("changed Julia lines")),
        "an oversized Julia diff must be refused"
    );
    enforce_changed_preview_line_limits(&[LanguageId::Rust], &[file], &config)
        .map_err(|error| error.to_string())
}
