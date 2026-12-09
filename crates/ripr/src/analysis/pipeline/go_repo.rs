//! Go uses the versioned preview identity while legacy findings keep their
//! five-language contract. The repository aggregate owns every public run.
use super::*;
use crate::analysis::language::LanguageRepoResult;
use crate::config::GoSelection;
use ripr_contract::analysis::language_outcome::{
    LanguageOutcomeStatus, LanguageResourceObservations, OutcomeMode,
};

pub(super) struct GoRepoRun {
    pub(super) outcome: LanguageAnalysisOutcomeV1,
    pub(super) advisory: Option<PreviewLanguageAdvisory>,
    pub(super) result: Option<LanguageRepoResult>,
}

fn advisory(
    paths: &[PathBuf],
    count: usize,
    enabled: bool,
    skipped: &BTreeSet<&str>,
) -> Option<PreviewLanguageAdvisory> {
    (count > 0).then(|| PreviewLanguageAdvisory {
        language: "go".to_string(),
        file_count: count,
        sample_paths: paths
            .iter()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .filter(|path| !skipped.contains(path.as_str()))
            .take(3)
            .collect(),
        javascript_file_count: 0,
        enabled,
        nested_packages: Vec::new(),
    })
}

fn failure(status: LanguageOutcomeStatus, reason: String) -> LanguageAnalysisOutcomeV1 {
    LanguageAnalysisOutcomeV1::new(
        "go".into(),
        OutcomeMode::Repo,
        None,
        status,
        Default::default(),
        LanguageResourceObservations::default(),
        vec![reason],
    )
}

pub(super) fn analyze(
    options: &AnalysisOptions,
    policy: &OraclePolicy,
    selection: GoSelection,
    paths: &[PathBuf],
) -> Result<Option<GoRepoRun>, String> {
    cancellation::checkpoint()?;
    match selection {
        GoSelection::Disabled => {
            if paths.is_empty() || !cfg!(feature = "lang-go") {
                return Ok(None);
            }
            Ok(Some(GoRepoRun {
                outcome: LanguageAnalysisOutcomeV1::repo_not_selected(
                    "go",
                    paths.len(),
                    "language not in the effective [languages].enabled set",
                ),
                advisory: advisory(paths, paths.len(), false, &BTreeSet::new()),
                result: None,
            }))
        }
        GoSelection::Unavailable => Ok(Some(GoRepoRun {
            outcome: failure(
                LanguageOutcomeStatus::Unavailable,
                "The configured Go adapter is unavailable. Rebuild ripr with the lang-go feature."
                    .into(),
            ),
            advisory: advisory(paths, paths.len(), false, &BTreeSet::new()),
            result: None,
        })),
        GoSelection::Enabled => enabled(options, policy, paths).map(Some),
    }
}

#[cfg(feature = "lang-go")]
fn enabled(
    options: &AnalysisOptions,
    policy: &OraclePolicy,
    paths: &[PathBuf],
) -> Result<GoRepoRun, String> {
    use crate::analysis::language::preview_adapter;
    use crate::domain::PreviewLanguageId;
    let adapter = preview_adapter(PreviewLanguageId::Go)
        .ok_or("Go selection lost the compiled lang-go adapter")?;
    let attempted = contain_named_adapter_panic("go", || adapter.analyze_repo(options, policy));
    cancellation::checkpoint()?;
    match attempted {
        Ok(result) => {
            let outcome = LanguageAnalysisOutcomeV1::from_preview_repo_result(
                PreviewLanguageId::Go,
                &result,
                None,
            );
            let selected = result.file_accounting.selected.unwrap_or(0);
            let skipped = result
                .limitations
                .iter()
                .filter_map(|row| row.path.as_deref())
                .collect();
            Ok(GoRepoRun {
                outcome,
                advisory: advisory(paths, selected, true, &skipped),
                result: Some(result),
            })
        }
        Err(reason) => Ok(GoRepoRun {
            outcome: failure(LanguageOutcomeStatus::Failed, reason),
            advisory: None,
            result: None,
        }),
    }
}

#[cfg(not(feature = "lang-go"))]
fn enabled(_: &AnalysisOptions, _: &OraclePolicy, _: &[PathBuf]) -> Result<GoRepoRun, String> {
    Err("Go selection requires a binary compiled with the lang-go feature".into())
}
