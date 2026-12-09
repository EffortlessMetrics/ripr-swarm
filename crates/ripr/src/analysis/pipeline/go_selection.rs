//! Public diff selection for the separately reserved, syntax-only Go adapter.
use super::*;
use crate::config::GoSelection;
use ripr_contract::analysis::language_outcome::{LanguageOutcomeStatus, OutcomeMode};

#[derive(Default)]
pub(super) struct GoDiff {
    pub(super) changed_files: usize,
    pub(super) outcomes: Vec<LanguageAnalysisOutcomeV1>,
    pub(super) limitations: Vec<AnalysisLimitation>,
}

pub(super) fn analyze_diff(
    selection: GoSelection,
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
        let attempted = contain_named_adapter_panic(id.as_str(), || {
            adapter.analyze_diff(options, oracle_policy, files)
        });
        cancellation::checkpoint()?;
        let result = match attempted {
            Ok(result) => result,
            Err(reason) => {
                let changed_files = files
                    .iter()
                    .filter(|file| adapter.accepts_path(&file.path))
                    .count();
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
            outcomes,
            limitations: result.limitations,
        });
    }
    #[cfg(not(feature = "lang-go"))]
    let _ = (options, oracle_policy);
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
        outcomes: vec![outcome],
        limitations: vec![limitation],
    })
}
