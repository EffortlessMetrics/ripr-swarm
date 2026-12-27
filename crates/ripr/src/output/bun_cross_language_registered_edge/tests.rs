use super::*;
use crate::provider_contract::{
    BoundaryFamilyV1, CrossLanguageEdgeDirectionV1, CrossLanguageEdgeV1, CrossLanguageSubjectV1,
    EdgeCurrentnessV1, EdgeDispositionV1, EdgeExactnessV1, EdgeLimitationV1, EdgeNonClaimV1,
    EdgeProducerBasisV1, EdgeStrengthV1,
};

#[test]
fn parse_rust_subject_round_trips_rust_owner_with_path_separators() -> Result<(), String> {
    let subject_id = "src/jsc/Blob.rs:42:Blob::from_js_without_defer_gc:array_buffer.shared || array_buffer.resizable";
    let (file, owner, boundary) = parse_rust_subject(subject_id).ok_or_else(|| {
        "expected parse_rust_subject to accept rust owners containing ::".to_string()
    })?;
    if file != "src/jsc/Blob.rs" {
        return Err(format!("unexpected file: {file}"));
    }
    if owner != "Blob::from_js_without_defer_gc" {
        return Err(format!("unexpected owner: {owner}"));
    }
    if boundary != "array_buffer.shared || array_buffer.resizable" {
        return Err(format!("unexpected boundary: {boundary}"));
    }
    Ok(())
}

#[test]
fn grip_from_registered_edge_preserves_blob_owner_and_boundary() -> Result<(), String> {
    let edge = blob_registered_edge();
    let actionability = crate::output::preview_actionability::PreviewActionability {
        authority_boundary: "preview_advisory_only".into(),
        repair_packet_ready: false,
        gap_state: "ungripped".into(),
        actionability_category: "preview_only".into(),
        why_not_actionable: "missing discriminator".into(),
        repair_route: "external_test".into(),
        missing_actionability_fields: Vec::new(),
        missing_graph_legs: vec!["resizable_array_buffer".into()],
        unlock_condition: None,
        evidence_needed_to_promote: "discriminator".into(),
        raw_evidence_refs: Vec::new(),
    };
    let grip = bun_cross_language_grip_from_registered_edge(&edge, &actionability, None)
        .ok_or_else(|| "expected grip from registered edge".to_string())?;
    if grip.rust_owner != "Blob::from_js_without_defer_gc" {
        return Err(format!("unexpected rust_owner: {}", grip.rust_owner));
    }
    if grip.rust_boundary != "array_buffer.shared || array_buffer.resizable" {
        return Err(format!("unexpected rust_boundary: {}", grip.rust_boundary));
    }
    Ok(())
}

fn blob_registered_edge() -> CrossLanguageEdgeV1 {
    CrossLanguageEdgeV1 {
        edge_id: "test-edge".into(),
        source: CrossLanguageSubjectV1 {
            language: "rust".into(),
            subject_id: "src/jsc/Blob.rs:42:Blob::from_js_without_defer_gc:array_buffer.shared || array_buffer.resizable".into(),
            subject_body_digest: "sha256:00".into(),
            display_name: None,
            project: crate::provider_contract::CrossLanguageProjectIdentityV1 {
                project_id: "test".into(),
                package_id: None,
                config_digest: "sha256:00".into(),
            },
        },
        target: CrossLanguageSubjectV1 {
            language: "typescript".into(),
            subject_id: "test/js/web/fetch/blob.test.ts#sha256:abc".into(),
            subject_body_digest: "sha256:00".into(),
            display_name: None,
            project: crate::provider_contract::CrossLanguageProjectIdentityV1 {
                project_id: "test".into(),
                package_id: None,
                config_digest: "sha256:00".into(),
            },
        },
        direction: CrossLanguageEdgeDirectionV1::SourceToTarget,
        boundary_family: BoundaryFamilyV1::ManualRegisteredBridge,
        producer_id: "typescript.bun.configured_bridge".into(),
        producer_basis: EdgeProducerBasisV1::RegisteredProducerFact,
        exactness: EdgeExactnessV1::Partial,
        declared_strength: EdgeStrengthV1::Unsupported,
        effective_strength: EdgeStrengthV1::Unsupported,
        propagation_ceiling: EdgeStrengthV1::Unsupported,
        generated_artifacts: Vec::new(),
        obligations: Vec::new(),
        first_unresolved_leg: Some("resizable_array_buffer".into()),
        currentness: EdgeCurrentnessV1::Current,
        disposition: EdgeDispositionV1::UnresolvedLeg,
        limitations: vec![EdgeLimitationV1 {
            limitation_id: "preview_advisory_only".into(),
            category: "ts_missing_resizable".into(),
            message: "add resizable".into(),
        }],
        non_claims: vec![EdgeNonClaimV1 {
            claim: "runtime_execution".into(),
            reason: "preview_advisory_only".into(),
        }],
    }
}
