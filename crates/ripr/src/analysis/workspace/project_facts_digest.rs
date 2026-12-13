//! Canonical semantic digest for shared project facts (#6423). JSON encoding
//! stays in analysis so domain DTOs remain free of `serde_json`.

use std::collections::BTreeSet;

use crate::config;
use crate::domain::{
    FactCurrentnessV1, PROJECT_FACTS_SCHEMA_VERSION, ProjectFactsV1, SourceUnitFactV1,
    TestEnvironmentFactV1,
};

/// Sort, dedupe, and seal `ProjectFactsV1` with a portable semantic digest.
pub(crate) fn seal_project_facts(mut facts: ProjectFactsV1) -> Result<ProjectFactsV1, String> {
    facts.schema_version = PROJECT_FACTS_SCHEMA_VERSION.to_string();
    facts.package_ids.sort();
    facts.package_ids.dedup();
    facts
        .source_units
        .sort_by(|left, right| left.path.cmp(&right.path));
    facts
        .test_environments
        .sort_by(|left, right| left.environment_id.cmp(&right.environment_id));
    facts.semantic_digest = project_facts_semantic_digest(&facts)?;
    Ok(facts)
}

pub(crate) fn project_facts_semantic_digest(facts: &ProjectFactsV1) -> Result<String, String> {
    #[derive(serde::Serialize)]
    struct DigestInput<'a> {
        schema_version: &'a str,
        language: &'a str,
        repository_identity: &'a str,
        package_ids: &'a [String],
        source_units: &'a [SourceUnitFactV1],
        test_environments: &'a [TestEnvironmentFactV1],
        config_input_keys: &'a BTreeSet<String>,
        currentness: &'a FactCurrentnessV1,
        limitations: &'a [String],
    }
    let input = DigestInput {
        schema_version: &facts.schema_version,
        language: &facts.language,
        repository_identity: &facts.repository_identity,
        package_ids: &facts.package_ids,
        source_units: &facts.source_units,
        test_environments: &facts.test_environments,
        config_input_keys: &facts.config_input_keys,
        currentness: &facts.currentness,
        limitations: &facts.limitations,
    };
    let json = serde_json::to_vec(&input).map_err(|error| {
        format!(
            "project facts digest serialization failed: {error}; report this as a ripr bug with the workspace command that produced it"
        )
    })?;
    Ok(config::bytes_fingerprint(&json))
}

#[cfg(test)]
mod tests;
