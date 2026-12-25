//! Project checked Bun registered-edge rows into preview grips (#6434).

use crate::output::preview_actionability::PreviewActionability;
use crate::output::typescript_preview_card::{
    TypeScriptBunCrossLanguageGrip, TypeScriptBunTestPlacement,
};
use crate::provider_contract::{CrossLanguageEdgeV1, EdgeProducerBasisV1};

pub(crate) fn bun_cross_language_grip_from_registered_edge(
    edge: &CrossLanguageEdgeV1,
    actionability: &PreviewActionability,
    placement: Option<&str>,
) -> Option<TypeScriptBunCrossLanguageGrip> {
    let advisory = edge.limitations.first()?;
    let ts_verdict = advisory.category.clone();
    let action = advisory.message.clone();
    let (rust_file, rust_owner, rust_boundary) = parse_rust_subject(&edge.source.subject_id)?;
    let ts_test_file = typescript_test_file(&edge.target.subject_id)?;
    let bridge_confidence = match edge.producer_basis {
        EdgeProducerBasisV1::UnsupportedManual => "unknown",
        _ => "configured_hint",
    };
    let missing_discriminators = missing_discriminators_for_verdict(&ts_verdict);
    let state = cross_language_state_for_verdict(&ts_verdict).to_string();
    let suggested_test_file =
        suggested_test_file_for_verdict(&rust_file, &ts_verdict, &ts_test_file);

    Some(TypeScriptBunCrossLanguageGrip {
        state,
        rust_file,
        rust_owner,
        rust_boundary,
        ts_test_file,
        ts_verdict,
        bridge_confidence: bridge_confidence.to_string(),
        missing_discriminators,
        limitation_category: actionability.actionability_category.clone(),
        repair_route: actionability.repair_route.clone(),
        missing_graph_legs: actionability.missing_graph_legs.clone(),
        unlock_condition: actionability.unlock_condition.clone(),
        raw_evidence_refs: actionability.raw_evidence_refs.clone(),
        action,
        suggested_test_file,
        placement: placement.and_then(parse_test_placement),
        authority_boundary: "preview_advisory_only".to_string(),
        repair_packet_ready: false,
    })
}

/// Format: `{file}:{line}:{owner}:{boundary}` where `owner` may contain `::`.
fn parse_rust_subject(subject_id: &str) -> Option<(String, String, String)> {
    let (prefix, boundary) = subject_id.rsplit_once(':')?;
    let line_sep = prefix.find(':')?;
    let file = &prefix[..line_sep];
    let after_file = &prefix[line_sep + 1..];
    let (line_str, owner) = after_file.split_once(':')?;
    line_str.parse::<usize>().ok()?;
    if file.is_empty() || owner.is_empty() || boundary.is_empty() {
        return None;
    }
    Some((file.to_string(), owner.to_string(), boundary.to_string()))
}

pub(crate) fn suggested_test_file_for_registered_edge(
    edge: &CrossLanguageEdgeV1,
) -> Option<String> {
    let (rust_file, _, _) = parse_rust_subject(&edge.source.subject_id)?;
    let advisory = edge.limitations.first()?;
    let ts_test_file = typescript_test_file(&edge.target.subject_id)?;
    Some(suggested_test_file_for_verdict(
        &rust_file,
        &advisory.category,
        &ts_test_file,
    ))
}

fn typescript_test_file(subject_id: &str) -> Option<String> {
    subject_id
        .split_once("#sha256:")
        .map(|(prefix, _)| prefix.to_string())
}

fn missing_discriminators_for_verdict(verdict: &str) -> Vec<String> {
    match verdict {
        "ts_missing_resizable" => vec!["resizable_array_buffer".to_string()],
        "ts_missing_shared" => vec!["shared_array_buffer".to_string()],
        "ts_missing_shared_and_resizable" => vec![
            "shared_array_buffer".to_string(),
            "resizable_array_buffer".to_string(),
        ],
        _ => Vec::new(),
    }
}

fn suggested_test_file_for_verdict(
    rust_file: &str,
    verdict: &str,
    configured_ts_test: &str,
) -> String {
    match (rust_file, verdict) {
        (
            "src/jsc/Blob.rs",
            "ts_missing_resizable" | "ts_missing_shared" | "ts_missing_shared_and_resizable",
        ) => configured_ts_test.to_string(),
        _ => "not_applicable".to_string(),
    }
}

fn cross_language_state_for_verdict(verdict: &str) -> &'static str {
    match verdict {
        "ts_discriminated" => "rust_ungripped_ts_discriminated",
        "ts_missing_resizable" | "ts_missing_shared" | "ts_missing_shared_and_resizable" => {
            "rust_ungripped_ts_missing_discriminator"
        }
        "ts_missing_external_oracle" => "rust_ungripped_ts_missing_external_oracle",
        "ts_mention_not_observer" => "ts_mention_not_observer",
        "bridge_unknown" => "bridge_unknown",
        _ => "bridge_unknown",
    }
}

fn parse_test_placement(input: &str) -> Option<TypeScriptBunTestPlacement> {
    super::typescript_preview_card::bun_test_placement_from_evidence(input)
}

#[cfg(test)]
mod tests;
