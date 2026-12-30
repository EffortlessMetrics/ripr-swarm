//! Enhanced test identity without execution credit.
//!
//! A genuine registration keeps its test name and source location. Package
//! compatibility and resolution are checked at analysis time; neither proves
//! that the returned program executes or that its assertion discriminates.

use super::effect_profile::{EffectVersion, resolve};
use super::*;

pub(crate) struct EffectEvidence {
    pub(crate) class: ExposureClass,
    pub(crate) execution: &'static str,
    pub(crate) reach: StageState,
    pub(crate) infect: StageState,
    pub(crate) propagate: StageState,
    pub(crate) observe: StageState,
    pub(crate) discriminate: StageState,
    pub(crate) summary: String,
    pub(crate) recommendation: String,
    pub(crate) evidence: Vec<String>,
}

/// An enhanced callback contributes no assertion until its execution is
/// established. The caller retains any independent ordinary exact witness.
pub(crate) fn assess(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    root: Option<&Path>,
) -> Option<EffectEvidence> {
    let test = candidates
        .iter()
        .find(|candidate| {
            candidate.owner_path() == TypeScriptOwnerPathDisposition::TrustedOwnerPath
                && candidate.relation.uses_oracle()
                && candidate.test.effect_execution != TypeScriptEffectTestExecution::Ordinary
        })?
        .test;
    let profile = root.map(|root| resolve(&owner.file, root));
    let test_profile = root.map(|root| resolve(&test.file, root));
    let version = profile
        .as_ref()
        .map_or(EffectVersion::Unresolved, |profile| profile.version);
    let mut reason = "effect_test_registration_unresolved";
    let compatible = version != EffectVersion::Unresolved
        && test_profile
            .as_ref()
            .is_some_and(|profile| profile.version == version);
    if !compatible {
        reason = "effect_version_unresolved";
    } else if test_profile
        .as_ref()
        .is_none_or(|profile| !profile.adapter_compatible)
    {
        reason = "effect_test_adapter_version_unresolved";
    } else if test.effect_execution == TypeScriptEffectTestExecution::LegacyScoped
        && version != EffectVersion::V3
    {
        reason = "effect_api_profile_mismatch";
    }
    let resolution_gap = compatible
        .then(|| {
            let root = root?;
            // The file's own imports hold the adapter as `vitest`.
            let mut test_imports = test.imports_in_file.to_vec();
            test_imports.push(TypeScriptImport {
                source: super::vitest_reexport::EFFECT_ADAPTER.to_string(),
                imported: Some("it".to_string()),
                local: "it".to_string(),
                namespace: false,
            });
            super::effect_resolution::limitation(&owner.file, &owner.imports, alias_map, root)
                .or_else(|| {
                    super::effect_resolution::limitation(&test.file, &test_imports, alias_map, root)
                })
        })
        .flatten();
    if let Some(gap) = &resolution_gap {
        reason = gap.reason;
    }
    if test.conditional_registration.is_some() {
        reason = "effect_conditional_registration";
    }
    let summary = format!(
        "The Effect path from `{}` through test `{}` is unresolved ({reason}) at {}:{}; this is a limit of the static model, not an established test gap.",
        owner.name,
        test.name,
        normalized_path(&test.file),
        test.line
    );
    let mut evidence = vec![
        "typescript_effect_execution: unresolved".to_string(),
        format!("typescript_effect: {reason}"),
        format!("typescript_effect_profile: {}", version.as_str()),
        format!(
            "typescript_effect_test: {}:{} ({})",
            normalized_path(&test.file),
            test.line,
            test.name
        ),
        format!("static_limit typescript_effect_execution_unresolved: {reason}"),
    ];
    evidence.extend(
        TypeScriptNamedLimitation {
            name: "typescript_effect_execution_unresolved",
            sample_source: format!("{}:{}", normalized_path(&test.file), test.line),
            why_not_actionable: summary.clone(),
            repair_route: "analysis/typescript-effect-programs",
        }
        .evidence_lines(),
    );
    if let Some(config) = resolution_gap.and_then(|gap| gap.config) {
        evidence.push(format!(
            "typescript_effect_resolution_config: {}",
            normalized_path(&config)
        ));
    }
    if let Some(profile) = profile {
        evidence.push(format!(
            "typescript_effect_profile_basis: {}{}",
            profile.reason,
            profile.manifest.as_ref().map_or(String::new(), |path| {
                format!(" ({})", normalized_path(path))
            })
        ));
    }
    Some(EffectEvidence {
        class: ExposureClass::StaticUnknown,
        execution: "unresolved",
        reach: StageState::Unknown,
        infect: StageState::Unknown,
        propagate: StageState::Unknown,
        observe: StageState::Unknown,
        discriminate: StageState::Unknown,
        summary,
        recommendation: "Review this Effect path with its existing test and pinned package version; no test repair is inferred from unresolved execution evidence.".to_string(),
        evidence,
    })
}
