//! Public diff selection for the separately reserved, syntax-only Go adapter.
use super::*;
use crate::config::GoSelection;
use ripr_contract::analysis::language_outcome::{LanguageOutcomeStatus, OutcomeMode};

#[derive(Default)]
pub(super) struct GoDiff {
    pub(super) changed_files: usize,
    pub(super) advisory: Option<PreviewLanguageAdvisory>,
    pub(super) outcomes: Vec<LanguageAnalysisOutcomeV1>,
    pub(super) limitations: Vec<AnalysisLimitation>,
}

fn diff_advisory(files: &[diff::ChangedFile], enabled: bool) -> Option<PreviewLanguageAdvisory> {
    let paths = files
        .iter()
        .map(|file| file.path.as_path())
        .filter(|path| super::super::language::is_go_source_path(path))
        .collect::<BTreeSet<_>>();
    if paths.is_empty() {
        return None;
    }
    Some(PreviewLanguageAdvisory {
        language: "go".into(),
        file_count: paths.len(),
        sample_paths: paths
            .into_iter()
            .take(3)
            .map(super::super::stable_path_text)
            .collect(),
        javascript_file_count: 0,
        enabled,
        nested_packages: Vec::new(),
    })
}

pub(super) fn analyze_diff(
    selection: GoSelection,
    go_commit: Option<&str>,
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    files: &[diff::ChangedFile],
    scope: &str,
) -> Result<GoDiff, String> {
    #[cfg(feature = "lang-go")]
    if selection == GoSelection::Enabled {
        use crate::domain::PreviewLanguageId;
        let id = PreviewLanguageId::Go;
        let adapter = super::super::language::preview_adapter(id)
            .ok_or("compiled Go adapter was unavailable at dispatch")?;
        let advisory = diff_advisory(files, true);
        let attempted = contain_named_adapter_panic(id.as_str(), || {
            let Some(advisory) = &advisory else {
                return Ok(LanguageDiffResult::default());
            };
            let Some(commit) = go_commit else {
                return adapter.analyze_diff(options, oracle_policy, files);
            };
            let (root, _guard) = match super::super::git_candidate_execution::materialize_go_inputs(
                &options.root,
                commit,
                options.git_timeout,
            ) {
                Ok(materialized) => materialized,
                Err(error) => {
                    let count = advisory.file_count;
                    let reason = format!(
                        "Go syntax was not inspected. Committed source was unavailable. {error}"
                    );
                    let limitation = AnalysisLimitation::new(
                        AnalysisLimitationKind::ProducerFailure,
                        AnalysisStage::LanguageAdapter,
                        AnalysisRecovery::new(
                            AnalysisRecoveryKind::InspectFailure,
                            "Inspect Go inputs in the committed tree and rerun the analysis.",
                        )?,
                    )
                    .with_detail(bounded_language_run_detail(
                        "go",
                        &crate::terminal_text::terminal_safe(reason),
                    ))?
                    .with_affected_items(count as u64)?;
                    return Ok(LanguageDiffResult {
                        changed_files: count,
                        skipped_files: count,
                        limitations: vec![limitation],
                        ..Default::default()
                    });
                }
            };
            let committed = AnalysisOptions {
                root,
                ..options.clone()
            };
            let mut result = adapter.analyze_diff(&committed, oracle_policy, files)?;
            for row in &mut result.limitations {
                if let Some(detail) = &row.bounded_detail
                    && let Ok(bound) = row.clone().with_detail(format!(
                        "{detail} Go inputs came from the committed Git tree."
                    ))
                {
                    *row = bound;
                }
            }
            Ok(result)
        });
        cancellation::checkpoint()?;
        let result = match attempted {
            Ok(result) => result,
            Err(reason) => {
                let changed_files = advisory.as_ref().map_or(0, |item| item.file_count);
                let limitation = AnalysisLimitation::new(
                    AnalysisLimitationKind::ProducerFailure,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::InspectFailure,
                        "Inspect the Go adapter failure and rerun the analysis.",
                    )?,
                )
                .with_detail(&reason)?;
                let outcome = LanguageAnalysisOutcomeV1::new(
                    id.as_str().into(),
                    OutcomeMode::Diff,
                    Some(scope.into()),
                    LanguageOutcomeStatus::Failed,
                    Default::default(),
                    Default::default(),
                    vec![reason],
                );
                return Ok(GoDiff {
                    changed_files,
                    advisory,
                    outcomes: vec![outcome],
                    limitations: vec![limitation],
                });
            }
        };
        let mut touched = BTreeSet::new();
        if result.changed_files > 0 {
            touched.insert(id.as_str().to_owned());
        }
        let outcomes = LanguageAnalysisOutcomeV1::from_preview_diff_result(
            id,
            &result,
            &limitation_kind_labels(&result.limitations),
            &touched,
            scope,
        );
        return Ok(GoDiff {
            changed_files: result.changed_files,
            advisory,
            outcomes,
            limitations: result.limitations,
        });
    }
    #[cfg(not(feature = "lang-go"))]
    let _ = (go_commit, options, oracle_policy);
    if selection == GoSelection::Disabled && !cfg!(feature = "lang-go") {
        return Ok(GoDiff::default());
    }
    let paths: Vec<String> = files
        .iter()
        .filter(|file| super::super::language::is_go_source_path(&file.path))
        .map(|file| super::super::stable_path_text(&file.path))
        .collect();
    if paths.is_empty() {
        return Ok(GoDiff::default());
    }
    let (outcome, limitation) = if selection == GoSelection::Disabled {
        let reason = "language not in the effective [languages].enabled set";
        let limitation = AnalysisLimitation::new(
            AnalysisLimitationKind::LanguageScopeUnsupported,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::EnableLanguage,
                "Enable go in [languages].enabled to inspect Go syntax.",
            )?,
        )
        .with_affected_items(paths.len() as u64)?
        .with_detail(format!(
            "{} changed Go file(s) were not selected: {}",
            paths.len(),
            bounded_path_listing(&paths)
        ))?;
        (
            LanguageAnalysisOutcomeV1::not_selected("go", paths.len(), reason, scope),
            limitation,
        )
    } else {
        let limitation = unavailable_language_limitation("go", "lang-go", &paths)?;
        let outcome = LanguageAnalysisOutcomeV1::new(
            "go".into(),
            OutcomeMode::Diff,
            Some(scope.into()),
            LanguageOutcomeStatus::Unavailable,
            Default::default(),
            Default::default(),
            vec![limitation.recovery.detail.clone()],
        );
        (outcome, limitation)
    };
    Ok(GoDiff {
        changed_files: paths.len(),
        advisory: diff_advisory(files, false),
        outcomes: vec![outcome],
        limitations: vec![limitation],
    })
}
