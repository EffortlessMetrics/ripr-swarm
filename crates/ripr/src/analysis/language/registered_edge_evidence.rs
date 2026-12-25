//! Parse registered-edge evidence rows carried on a finding (#6434).
//!
//! The TypeScript adapter writes these rows, but a finding is also read back
//! from JSON, so every build must be able to read them: this module has no
//! language feature gate.

use crate::domain::Finding;
use crate::provider_contract::{
    CrossLanguageEdgeV1, RIPR_CROSS_LANGUAGE_EDGE_REGISTRY_SCHEMA_VERSION,
    load_cross_language_edge_registry_from_json,
};

/// Evidence prefix for a single checked [`CrossLanguageEdgeV1`].
pub(crate) const REGISTERED_EDGE_EVIDENCE_PREFIX: &str = "cross_language_registered_edge_v1: ";

pub(crate) fn registered_edge_evidence_values(finding: &Finding) -> Vec<CrossLanguageEdgeV1> {
    finding
        .evidence
        .iter()
        .filter_map(|line| line.strip_prefix(REGISTERED_EDGE_EVIDENCE_PREFIX))
        .filter_map(|json| parse_registered_edge(json).ok())
        .collect()
}

pub(crate) fn parse_registered_edge(json: &str) -> Result<CrossLanguageEdgeV1, String> {
    let edge: CrossLanguageEdgeV1 =
        serde_json::from_str(json).map_err(|error| error.to_string())?;
    let registry = serde_json::json!({
        "schema_version": RIPR_CROSS_LANGUAGE_EDGE_REGISTRY_SCHEMA_VERSION,
        "proof_generation": "preview.consumer.v1",
        "currentness_generation": "preview.consumer.v1",
        "supported_boundary_families": ["manual_registered_bridge"],
        "registered_producers": [{
            "producer_id": "typescript.bun.configured_bridge",
            "producer_version": "1",
            "supported_families": ["manual_registered_bridge"],
        }],
        "edges": [edge],
    });
    let loaded = load_cross_language_edge_registry_from_json(&registry.to_string())
        .map_err(|e| e.message)?;
    loaded
        .registry
        .edges
        .into_iter()
        .next()
        .ok_or_else(|| "registered edge payload was empty".to_string())
}
