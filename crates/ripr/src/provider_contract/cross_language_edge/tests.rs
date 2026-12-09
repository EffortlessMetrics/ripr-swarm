#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "provider_contract"))]
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::json;

use super::*;

const HASH: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_HASH: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const CONFIG: &str = "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn project(project_id: &str, package_id: Option<&str>) -> CrossLanguageProjectIdentityV1 {
    CrossLanguageProjectIdentityV1 {
        project_id: project_id.into(),
        package_id: package_id.map(str::to_string),
        config_digest: CONFIG.into(),
    }
}

fn subject(language: &str, subject_id: &str, project_id: &str) -> CrossLanguageSubjectV1 {
    CrossLanguageSubjectV1 {
        language: language.into(),
        subject_id: subject_id.into(),
        subject_body_digest: HASH.into(),
        display_name: Some(subject_id.into()),
        project: project(project_id, Some("pkg")),
    }
}

fn supported_families() -> Vec<BoundaryFamilyV1> {
    BoundaryFamilyV1::ALL.into()
}

fn stub_producer() -> CrossLanguageEdgeProducerRegistrationV1 {
    CrossLanguageEdgeProducerRegistrationV1 {
        producer_id: "producer.test".into(),
        producer_version: "1".into(),
        supported_families: supported_families(),
    }
}

fn base_registry(edges: Vec<CrossLanguageEdgeV1>) -> CrossLanguageEdgeRegistryV1 {
    CrossLanguageEdgeRegistryV1 {
        schema_version: RIPR_CROSS_LANGUAGE_EDGE_REGISTRY_SCHEMA_VERSION.into(),
        proof_generation: "proof.v1".into(),
        currentness_generation: "currentness.v1".into(),
        supported_boundary_families: supported_families(),
        registered_producers: vec![stub_producer()],
        edges,
        semantic_digest: None,
    }
}

fn positive_edge(
    edge_id: &str,
    family: BoundaryFamilyV1,
    direction: CrossLanguageEdgeDirectionV1,
    strength: EdgeStrengthV1,
) -> CrossLanguageEdgeV1 {
    CrossLanguageEdgeV1 {
        edge_id: edge_id.into(),
        source: subject("rust", &format!("{edge_id}.source"), "project.alpha"),
        target: subject("typescript", &format!("{edge_id}.target"), "project.beta"),
        direction,
        boundary_family: family,
        producer_id: "producer.test".into(),
        producer_basis: EdgeProducerBasisV1::RegisteredProducerFact,
        exactness: EdgeExactnessV1::Exact,
        declared_strength: strength,
        effective_strength: strength,
        propagation_ceiling: strength,
        generated_artifacts: vec![CrossLanguageGeneratedArtifactV1 {
            artifact_id: format!("{edge_id}.artifact"),
            generator_id: "generator.test".into(),
            input_digest: HASH.into(),
            output_digest: OTHER_HASH.into(),
        }],
        obligations: vec![EdgeObligationV1 {
            obligation_id: format!("{edge_id}.obligation"),
            description: "verify external oracle alignment".into(),
            required_strength: strength,
        }],
        first_unresolved_leg: None,
        currentness: EdgeCurrentnessV1::Current,
        disposition: EdgeDispositionV1::PositiveRegistered,
        limitations: vec![],
        non_claims: vec![EdgeNonClaimV1 {
            claim: "runtime_success".into(),
            reason: "static registry only".into(),
        }],
    }
}

#[derive(Debug, Deserialize)]
struct CorpusFile {
    cases: Vec<CorpusCase>,
}

#[derive(Debug, Deserialize)]
struct CorpusCase {
    id: String,
    expect: String,
    #[serde(default)]
    error_code: Option<String>,
    registry: CrossLanguageEdgeRegistryV1,
}

fn corpus_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/cross-language-edge-registry-corpus/corpus.json")
}

#[test]
fn corpus_cases_cover_registry_acceptance_matrix() -> Result<(), String> {
    let text =
        std::fs::read_to_string(corpus_path()).map_err(|error| format!("read corpus: {error}"))?;
    let corpus: CorpusFile =
        serde_json::from_str(&text).map_err(|error| format!("parse corpus: {error}"))?;
    assert!(
        corpus.cases.len() >= 8,
        "expected corpus acceptance/rejection matrix cases"
    );
    let matrix = corpus
        .cases
        .iter()
        .find(|case| case.id == "matrix_all_boundary_families")
        .ok_or_else(|| "missing matrix_all_boundary_families corpus case".to_string())?;
    assert_eq!(
        matrix.registry.edges.len(),
        BoundaryFamilyV1::ALL.len(),
        "matrix case must cover every boundary family"
    );
    for case in corpus.cases {
        let result = case.registry.validate();
        match case.expect.as_str() {
            "accept" => result.map_err(|error| format!("{}: {error}", case.id))?,
            "reject" => {
                let error = result
                    .err()
                    .ok_or_else(|| format!("{} expected rejection but validated", case.id))?;
                if let Some(expected) = &case.error_code {
                    let actual = format!("{:?}", error.code);
                    if actual != *expected {
                        return Err(format!(
                            "{} expected error {:?}, got {:?}",
                            case.id, expected, error
                        ));
                    }
                }
            }
            other => return Err(format!("{} has unknown expect `{other}`", case.id)),
        }
    }
    Ok(())
}

#[test]
fn same_display_name_without_edge_is_unrelated() {
    let left = CrossLanguageSubjectV1 {
        display_name: Some("Blob::from_js".into()),
        ..subject("rust", "blob.from_js", "project.alpha")
    };
    let right = CrossLanguageSubjectV1 {
        display_name: Some("Blob::from_js".into()),
        ..subject("typescript", "Blob.from_js", "project.beta")
    };
    let registry = base_registry(vec![]);
    assert!(!subjects_related_by_registered_edge(
        &left, &right, &registry
    ));
}

fn require_ok<T, E: std::fmt::Display>(result: Result<T, E>, label: &str) -> Result<T, String> {
    result.map_err(|error| format!("{label}: {error}"))
}

fn require_err<T, E: std::fmt::Display>(result: Result<T, E>, label: &str) -> Result<E, String> {
    match result {
        Err(error) => Ok(error),
        Ok(_) => Err(format!("{label}: expected error")),
    }
}

#[test]
fn registered_edge_connects_exact_subjects() -> Result<(), String> {
    let left = subject("rust", "connect.source", "project.alpha");
    let right = subject("typescript", "connect.target", "project.beta");
    let edge = positive_edge(
        "connect",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let registry = base_registry(vec![edge]);
    require_ok(registry.validate(), "valid registry")?;
    assert!(subjects_related_by_registered_edge(
        &left, &right, &registry
    ));
    Ok(())
}

#[test]
fn duplicate_edge_ids_fail_precisely() -> Result<(), String> {
    let edge = positive_edge(
        "dup",
        BoundaryFamilyV1::NativeAddon,
        CrossLanguageEdgeDirectionV1::TargetToSource,
        EdgeStrengthV1::PropagationLimited,
    );
    let registry = base_registry(vec![edge.clone(), edge]);
    let error = require_err(registry.validate(), "duplicate edge")?;
    if error.code != CrossLanguageEdgeRegistryErrorCodeV1::DuplicateEdgeId {
        return Err(format!("duplicate edge: got {:?}", error.code));
    }
    Ok(())
}

#[test]
fn incompatible_family_strength_fails_precisely() -> Result<(), String> {
    let edge = positive_edge(
        "subprocess-too-strong",
        BoundaryFamilyV1::SubprocessCli,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::OracleEstablished,
    );
    let registry = base_registry(vec![edge]);
    let error = require_err(registry.validate(), "family ceiling")?;
    if error.code != CrossLanguageEdgeRegistryErrorCodeV1::IncompatibleFamilyStrength {
        return Err(format!("family ceiling: got {:?}", error.code));
    }
    Ok(())
}

#[test]
fn unknown_fields_are_rejected_at_deserialize() -> Result<(), String> {
    let encoded = require_ok(
        serde_json::to_value(base_registry(vec![])),
        "encode registry",
    )?;
    let mut value = encoded;
    let object = value
        .as_object_mut()
        .ok_or_else(|| "registry did not serialize as object".to_string())?;
    object.insert("unexpected".into(), json!(true));
    match serde_json::from_value::<CrossLanguageEdgeRegistryV1>(value) {
        Err(error) if error.to_string().contains("unknown field") => Ok(()),
        Err(error) => Err(format!("unknown field failed for other reason: {error}")),
        Ok(_) => Err("unknown field accepted".into()),
    }
}

#[test]
fn every_boundary_family_has_a_constructible_edge_shape() -> Result<(), String> {
    for family in BoundaryFamilyV1::ALL {
        let mut edge = positive_edge(
            family.as_str(),
            family,
            CrossLanguageEdgeDirectionV1::SourceToTarget,
            EdgeStrengthV1::VerificationObligation,
        );
        match family {
            BoundaryFamilyV1::SubprocessCli => {
                edge.declared_strength = EdgeStrengthV1::ProcessBoundary;
                edge.effective_strength = EdgeStrengthV1::ProcessBoundary;
                edge.propagation_ceiling = EdgeStrengthV1::ProcessBoundary;
                edge.obligations[0].required_strength = EdgeStrengthV1::ProcessBoundary;
            }
            BoundaryFamilyV1::UnknownDynamicBoundary => {
                edge.disposition = EdgeDispositionV1::UnsupportedFamily;
                edge.producer_basis = EdgeProducerBasisV1::UnsupportedManual;
                edge.declared_strength = EdgeStrengthV1::Unsupported;
                edge.effective_strength = EdgeStrengthV1::Unsupported;
                edge.propagation_ceiling = EdgeStrengthV1::Unsupported;
                edge.exactness = EdgeExactnessV1::Unsupported;
                edge.obligations[0].required_strength = EdgeStrengthV1::Unsupported;
            }
            BoundaryFamilyV1::SchemaProtocol
            | BoundaryFamilyV1::SharedResource
            | BoundaryFamilyV1::SerializationContract => {
                edge.declared_strength = EdgeStrengthV1::VerificationObligation;
                edge.effective_strength = EdgeStrengthV1::VerificationObligation;
                edge.propagation_ceiling = EdgeStrengthV1::VerificationObligation;
                edge.obligations[0].required_strength = EdgeStrengthV1::VerificationObligation;
            }
            _ => {}
        }
        let registry = base_registry(vec![edge]);
        require_ok(registry.validate(), family.as_str())?;
    }
    Ok(())
}

#[test]
fn config_digest_is_load_bearing_for_subject_identity() {
    let left = subject("rust", "edge.source", "project.alpha");
    let mut right = subject("typescript", "edge.target", "project.beta");
    right.project.config_digest = OTHER_HASH.into();
    let edge = positive_edge(
        "connect",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let registry = base_registry(vec![edge]);
    assert!(!subjects_related_by_registered_edge(
        &left, &right, &registry
    ));
}

#[test]
fn colon_in_project_ids_do_not_collide_identities() -> Result<(), String> {
    let left = CrossLanguageSubjectV1 {
        project: CrossLanguageProjectIdentityV1 {
            project_id: "a:b".into(),
            package_id: Some("c".into()),
            config_digest: CONFIG.into(),
        },
        ..subject("rust", "shared.subject", "unused")
    };
    let right = CrossLanguageSubjectV1 {
        project: CrossLanguageProjectIdentityV1 {
            project_id: "a".into(),
            package_id: Some("b:c".into()),
            config_digest: CONFIG.into(),
        },
        ..subject("rust", "shared.subject", "unused")
    };
    let mut edge = positive_edge(
        "colon",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    edge.source = left.clone();
    edge.target = subject("typescript", "colon.target", "project.beta");
    let registry = base_registry(vec![edge]);
    require_ok(registry.validate(), "valid edge")?;
    assert!(!subjects_related_by_registered_edge(
        &left, &right, &registry
    ));
    assert!(!subjects_related_by_registered_edge(
        &right, &left, &registry
    ));
    Ok(())
}

#[test]
fn uppercase_hex_digests_match_lowercase_identities() -> Result<(), String> {
    let edge = positive_edge(
        "hex",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let left = edge.source.clone();
    let right = edge.target.clone();
    let registry = base_registry(vec![edge]);
    require_ok(registry.validate(), "valid edge")?;
    let mut upper_left = left.clone();
    upper_left.subject_body_digest = format!(
        "sha256:{}",
        upper_left
            .subject_body_digest
            .strip_prefix("sha256:")
            .unwrap_or("")
            .to_ascii_uppercase()
    );
    assert!(subjects_related_by_registered_edge(
        &upper_left,
        &right,
        &registry
    ));
    Ok(())
}

#[test]
fn positive_edge_with_unresolved_leg_is_rejected() -> Result<(), String> {
    let mut edge = positive_edge(
        "unresolved",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    edge.first_unresolved_leg = Some("external_oracle".into());
    let registry = base_registry(vec![edge]);
    let error = require_err(registry.validate(), "unresolved positive")?;
    if error.code != CrossLanguageEdgeRegistryErrorCodeV1::CompletenessConflict {
        return Err(format!("unresolved positive: got {:?}", error.code));
    }
    Ok(())
}

#[test]
fn same_language_positive_edge_is_rejected() -> Result<(), String> {
    let mut edge = positive_edge(
        "same_lang",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    edge.target = subject("rust", "same_lang.target", "project.beta");
    let registry = base_registry(vec![edge]);
    let error = require_err(registry.validate(), "same language")?;
    if error.code != CrossLanguageEdgeRegistryErrorCodeV1::UnsupportedDisposition {
        return Err(format!("same language: got {:?}", error.code));
    }
    Ok(())
}

#[test]
fn duplicate_producer_ids_are_rejected() -> Result<(), String> {
    let mut registry = base_registry(vec![]);
    registry
        .registered_producers
        .push(CrossLanguageEdgeProducerRegistrationV1 {
            producer_id: "producer.dup".into(),
            producer_version: "1".into(),
            supported_families: vec![BoundaryFamilyV1::FfiBinding],
        });
    registry
        .registered_producers
        .push(CrossLanguageEdgeProducerRegistrationV1 {
            producer_id: "producer.dup".into(),
            producer_version: "2".into(),
            supported_families: vec![BoundaryFamilyV1::NativeAddon],
        });
    let error = require_err(registry.validate(), "duplicate producer")?;
    if error.code != CrossLanguageEdgeRegistryErrorCodeV1::DuplicateEdgeId {
        return Err(format!("duplicate producer: got {:?}", error.code));
    }
    Ok(())
}

#[test]
fn semantic_digest_is_order_and_relocation_invariant() -> Result<(), String> {
    let edge_a = positive_edge(
        "b",
        BoundaryFamilyV1::WasmBoundary,
        CrossLanguageEdgeDirectionV1::Bidirectional,
        EdgeStrengthV1::RegisteredBinding,
    );
    let edge_b = positive_edge(
        "a",
        BoundaryFamilyV1::ManualRegisteredBridge,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::VerificationObligation,
    );
    let mut reordered = base_registry(vec![edge_a, edge_b]);
    let digest = cross_language_edge_registry_semantic_digest(&reordered)
        .map_err(|error| error.to_string())?;
    reordered.edges.reverse();
    reordered.semantic_digest = Some(digest.clone());
    reordered.validate().map_err(|error| error.to_string())?;
    let mut relocated = reordered.clone();
    relocated.edges[0].source.display_name = Some("/tmp/checkout/src/foo.rs".into());
    relocated.edges[0].target.display_name = Some("/tmp/other-checkout/src/foo.ts".into());
    relocated.semantic_digest = None;
    let relocated_digest = cross_language_edge_registry_semantic_digest(&relocated)
        .map_err(|error| error.to_string())?;
    assert_eq!(digest, relocated_digest);
    Ok(())
}

fn currentness_corpus_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/cross-language-edge-registry-currentness-corpus/corpus.json")
}

#[derive(Debug, Deserialize)]
struct CurrentnessCorpusFile {
    cases: Vec<CurrentnessCorpusCase>,
}

#[derive(Debug, Deserialize)]
struct CurrentnessCorpusCase {
    id: String,
    expect: String,
    #[serde(default)]
    movement_kind: Option<String>,
    #[serde(default)]
    registry: Option<CrossLanguageEdgeRegistryV1>,
    #[serde(default)]
    base: Option<CrossLanguageEdgeRegistryV1>,
    #[serde(default)]
    head: Option<CrossLanguageEdgeRegistryV1>,
}

fn registry_json(registry: &CrossLanguageEdgeRegistryV1) -> Result<String, String> {
    serde_json::to_string(registry).map_err(|error| error.to_string())
}

#[test]
fn currentness_corpus_cases() -> Result<(), String> {
    let text = std::fs::read_to_string(currentness_corpus_path())
        .map_err(|error| format!("read currentness corpus: {error}"))?;
    let corpus: CurrentnessCorpusFile = serde_json::from_str(&text)
        .map_err(|error| format!("parse currentness corpus: {error}"))?;
    assert!(
        corpus.cases.len() >= 8,
        "expected currentness/movement corpus matrix"
    );

    for case in corpus.cases {
        match case.expect.as_str() {
            "load_accept" => {
                let registry = case
                    .registry
                    .as_ref()
                    .ok_or_else(|| format!("{} missing registry", case.id))?;
                let loaded = load_cross_language_edge_registry_from_json(&registry_json(registry)?)
                    .map_err(|error| format!("{}: {error}", case.id))?;
                let report = analyze_cross_language_edge_registry_currentness(&loaded)
                    .map_err(|error| format!("{}: {error}", case.id))?;
                assert_eq!(
                    report.semantic_digest, loaded.semantic_digest,
                    "{} digest mismatch",
                    case.id
                );
            }
            "load_reject" => {
                let registry = case
                    .registry
                    .as_ref()
                    .ok_or_else(|| format!("{} missing registry", case.id))?;
                if load_cross_language_edge_registry_from_json(&registry_json(registry)?).is_ok() {
                    return Err(format!("{} expected load rejection", case.id));
                }
            }
            "effective_not_positive" => {
                let registry = case
                    .registry
                    .as_ref()
                    .ok_or_else(|| format!("{} missing registry", case.id))?;
                let loaded = load_cross_language_edge_registry_from_json(&registry_json(registry)?)
                    .map_err(|error| format!("{}: {error}", case.id))?;
                let report = analyze_cross_language_edge_registry_currentness(&loaded)
                    .map_err(|error| format!("{}: {error}", case.id))?;
                let edge_id = case
                    .movement_kind
                    .as_deref()
                    .ok_or_else(|| format!("{} missing edge id in movement_kind", case.id))?;
                let record = report
                    .effective_edges
                    .iter()
                    .find(|record| record.edge_id == edge_id)
                    .ok_or_else(|| format!("{} missing effective record {edge_id}", case.id))?;
                if record.positive_relation_available {
                    return Err(format!(
                        "{} expected no positive relation for {edge_id}",
                        case.id
                    ));
                }
            }
            "movement" => {
                let expected = case
                    .movement_kind
                    .as_deref()
                    .ok_or_else(|| format!("{} missing movement_kind", case.id))?;
                let base = case
                    .base
                    .as_ref()
                    .ok_or_else(|| format!("{} missing base registry", case.id))?;
                let head = case
                    .head
                    .as_ref()
                    .ok_or_else(|| format!("{} missing head registry", case.id))?;
                let base_loaded =
                    load_cross_language_edge_registry_from_json(&registry_json(base)?)
                        .map_err(|error| format!("{} base: {error}", case.id))?;
                let head_loaded =
                    load_cross_language_edge_registry_from_json(&registry_json(head)?)
                        .map_err(|error| format!("{} head: {error}", case.id))?;
                let report = compare_cross_language_edge_registries(&base_loaded, &head_loaded)
                    .map_err(|error| format!("{}: {error}", case.id))?;
                if !report
                    .records
                    .iter()
                    .any(|record| record.movement_kind.as_str() == expected)
                {
                    return Err(format!(
                        "{} expected movement kind {expected}, got {:?}",
                        case.id,
                        report
                            .records
                            .iter()
                            .map(|record| record.movement_kind.as_str())
                            .collect::<Vec<_>>()
                    ));
                }
                if case.id == "movement_moved"
                    && report.records.iter().any(|record| {
                        record.movement_kind == CrossLanguageEdgeMovementKindV1::BaseOnlyDeleted
                    })
                {
                    return Err(format!(
                        "{} moved edge must not also emit base_only_deleted",
                        case.id
                    ));
                }
            }
            "anomaly" => {
                let registry = case
                    .registry
                    .as_ref()
                    .ok_or_else(|| format!("{} missing registry", case.id))?;
                let loaded = load_cross_language_edge_registry_from_json(&registry_json(registry)?)
                    .map_err(|error| format!("{}: {error}", case.id))?;
                let report = analyze_cross_language_edge_registry_currentness(&loaded)
                    .map_err(|error| format!("{}: {error}", case.id))?;
                let expected = case
                    .movement_kind
                    .as_deref()
                    .ok_or_else(|| format!("{} missing anomaly kind in movement_kind", case.id))?;
                if !report
                    .anomalies
                    .iter()
                    .any(|anomaly| format!("{:?}", anomaly.kind) == expected)
                {
                    return Err(format!("{} expected anomaly {expected}", case.id));
                }
            }
            other => return Err(format!("{} unknown expect `{other}`", case.id)),
        }
    }
    Ok(())
}

#[test]
fn missing_producer_registration_removes_positive_relation() -> Result<(), String> {
    // Evaluation-only path: partial head registries may be analyzed before producer
    // registration catches up; validated loads still reject this shape at parse time.
    let mut registry = base_registry(vec![positive_edge(
        "pos",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    )]);
    registry.edges[0].producer_id = "producer.missing".into();
    registry.registered_producers.clear();
    let digest = cross_language_edge_registry_semantic_digest(&registry)
        .map_err(|error| error.to_string())?;
    let loaded = LoadedCrossLanguageEdgeRegistryV1 {
        registry,
        semantic_digest: digest,
    };
    let report = analyze_cross_language_edge_registry_currentness(&loaded)
        .map_err(|error| error.to_string())?;
    let record = &report.effective_edges[0];
    assert!(!record.positive_relation_available);
    assert_eq!(
        record.effective_disposition,
        EdgeDispositionV1::UnresolvedLeg
    );
    assert_eq!(
        record.first_unresolved_leg.as_deref(),
        Some("missing_producer_registration")
    );
    Ok(())
}

#[test]
fn producer_and_edge_reorder_preserves_semantic_digest_on_load() -> Result<(), String> {
    let edge_a = positive_edge(
        "a",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let edge_b = positive_edge(
        "b",
        BoundaryFamilyV1::NativeAddon,
        CrossLanguageEdgeDirectionV1::TargetToSource,
        EdgeStrengthV1::PropagationLimited,
    );
    let forward = base_registry(vec![edge_a.clone(), edge_b.clone()]);
    let mut reversed = base_registry(vec![edge_b, edge_a]);
    reversed.registered_producers.reverse();
    let forward_loaded = load_cross_language_edge_registry_from_json(&registry_json(&forward)?)
        .map_err(|error| error.to_string())?;
    let reversed_loaded = load_cross_language_edge_registry_from_json(&registry_json(&reversed)?)
        .map_err(|error| error.to_string())?;
    assert_eq!(
        forward_loaded.semantic_digest,
        reversed_loaded.semantic_digest
    );
    Ok(())
}

#[test]
fn generated_artifact_cannot_cross_bind_projects() -> Result<(), String> {
    let mut left = positive_edge(
        "left",
        BoundaryFamilyV1::GeneratedBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let mut right = positive_edge(
        "right",
        BoundaryFamilyV1::GeneratedBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    left.generated_artifacts[0].artifact_id = "shared.ts".into();
    right.generated_artifacts[0].artifact_id = "shared.ts".into();
    right.source.project = project("project.gamma", Some("pkg"));
    right.target.project = project("project.delta", Some("pkg"));
    let registry = base_registry(vec![left, right]);
    let loaded = load_cross_language_edge_registry_from_json(&registry_json(&registry)?)
        .map_err(|error| error.to_string())?;
    let report = analyze_cross_language_edge_registry_currentness(&loaded)
        .map_err(|error| error.to_string())?;
    assert!(report.anomalies.iter().any(|anomaly| {
        anomaly.kind == CrossLanguageEdgeRegistryAnomalyKindV1::ArtifactCrossBind
    }));
    Ok(())
}

#[test]
fn edge_id_rename_with_same_facts_reports_unchanged_movement() -> Result<(), String> {
    let base_edge = positive_edge(
        "old-id",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let mut head_edge = base_edge.clone();
    head_edge.edge_id = "new-id".into();
    let base_loaded =
        load_cross_language_edge_registry_from_json(&registry_json(&base_registry(vec![
            base_edge,
        ]))?)
        .map_err(|error| error.to_string())?;
    let head_loaded =
        load_cross_language_edge_registry_from_json(&registry_json(&base_registry(vec![
            head_edge,
        ]))?)
        .map_err(|error| error.to_string())?;
    let report = compare_cross_language_edge_registries(&base_loaded, &head_loaded)
        .map_err(|error| error.to_string())?;
    assert_eq!(report.records.len(), 1);
    assert_eq!(
        report.records[0].movement_kind,
        CrossLanguageEdgeMovementKindV1::Unchanged
    );
    Ok(())
}

fn analyze_unvalidated(
    edges: Vec<CrossLanguageEdgeV1>,
) -> Result<CrossLanguageEdgeRegistryCurrentnessReportV1, String> {
    // Evaluation-only path, as in `missing_producer_registration_removes_positive_relation`:
    // anomaly shapes may reach analysis from partial registries.
    let registry = base_registry(edges);
    let digest = cross_language_edge_registry_semantic_digest(&registry)
        .map_err(|error| error.to_string())?;
    let loaded = LoadedCrossLanguageEdgeRegistryV1 {
        registry,
        semantic_digest: digest,
    };
    analyze_cross_language_edge_registry_currentness(&loaded).map_err(|error| error.to_string())
}

fn positive_available(
    report: &CrossLanguageEdgeRegistryCurrentnessReportV1,
    edge_id: &str,
) -> Result<bool, String> {
    report
        .effective_edges
        .iter()
        .find(|record| record.edge_id == edge_id)
        .map(|record| record.positive_relation_available)
        .ok_or_else(|| format!("no effective record for {edge_id}"))
}

#[test]
fn clean_positive_edge_keeps_positive_relation() -> Result<(), String> {
    let report = analyze_unvalidated(vec![positive_edge(
        "clean",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    )])?;
    assert!(report.anomalies.is_empty());
    assert!(positive_available(&report, "clean")?);
    Ok(())
}

#[test]
fn over_broad_edge_loses_positive_relation_but_clean_sibling_keeps_it() -> Result<(), String> {
    let broad = positive_edge(
        "broad",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::Bidirectional,
        EdgeStrengthV1::PropagationLimited,
    );
    let clean = positive_edge(
        "clean",
        BoundaryFamilyV1::NativeAddon,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let report = analyze_unvalidated(vec![broad, clean])?;
    assert!(
        report.anomalies.iter().any(|anomaly| {
            anomaly.kind == CrossLanguageEdgeRegistryAnomalyKindV1::OverBroadEdge
        })
    );
    assert!(!positive_available(&report, "broad")?);
    let record = report
        .effective_edges
        .iter()
        .find(|record| record.edge_id == "broad")
        .ok_or("missing broad record")?;
    assert_eq!(
        record.effective_disposition,
        EdgeDispositionV1::UnresolvedLeg
    );
    assert_eq!(
        record.first_unresolved_leg.as_deref(),
        Some("registry_anomaly")
    );
    assert!(positive_available(&report, "clean")?);
    Ok(())
}

#[test]
fn reversed_pair_loses_positive_relation_on_both_edges() -> Result<(), String> {
    let forward = positive_edge(
        "a-forward",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let mut backward = positive_edge(
        "b-backward",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    backward.source = forward.target.clone();
    backward.target = forward.source.clone();
    let report = analyze_unvalidated(vec![forward, backward])?;
    assert!(
        report.anomalies.iter().any(|anomaly| {
            anomaly.kind == CrossLanguageEdgeRegistryAnomalyKindV1::ReversedEdge
        })
    );
    assert!(!positive_available(&report, "a-forward")?);
    assert!(!positive_available(&report, "b-backward")?);
    Ok(())
}

#[test]
fn artifact_cross_bind_loses_positive_relation_on_both_edges() -> Result<(), String> {
    let mut left = positive_edge(
        "left",
        BoundaryFamilyV1::GeneratedBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let mut right = positive_edge(
        "right",
        BoundaryFamilyV1::GeneratedBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    left.generated_artifacts[0].artifact_id = "shared.ts".into();
    right.generated_artifacts[0].artifact_id = "shared.ts".into();
    right.source.project = project("project.gamma", Some("pkg"));
    right.target.project = project("project.delta", Some("pkg"));
    let report = analyze_unvalidated(vec![left, right])?;
    assert!(!positive_available(&report, "left")?);
    assert!(!positive_available(&report, "right")?);
    Ok(())
}

#[test]
fn conflicting_slot_demotes_every_member_even_when_the_pair_scan_is_adjacent_only()
-> Result<(), String> {
    let first = positive_edge(
        "a",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let mut second = first.clone();
    second.edge_id = "b".into();
    let mut third = first.clone();
    third.edge_id = "c".into();
    third.effective_strength = EdgeStrengthV1::PropagationLimited;
    let report = analyze_unvalidated(vec![first, second, third])?;
    assert!(report.anomalies.iter().any(|anomaly| {
        anomaly.kind == CrossLanguageEdgeRegistryAnomalyKindV1::ConflictingEdge
    }));
    for id in ["a", "b", "c"] {
        assert!(!positive_available(&report, id)?, "{id} must be demoted");
    }
    Ok(())
}

#[test]
fn byte_identical_positive_duplicate_demotes_via_reversed_scan_only() -> Result<(), String> {
    let first = positive_edge(
        "a",
        BoundaryFamilyV1::FfiBinding,
        CrossLanguageEdgeDirectionV1::SourceToTarget,
        EdgeStrengthV1::RegisteredBinding,
    );
    let mut second = first.clone();
    second.edge_id = "b".into();
    let report = analyze_unvalidated(vec![first, second])?;
    assert!(report.anomalies.iter().any(|anomaly| {
        anomaly.kind == CrossLanguageEdgeRegistryAnomalyKindV1::DuplicateSemanticEdge
    }));
    // The duplicate kind alone does not demote; the reversed-edge scan is
    // direction-agnostic, so two positive claims on one endpoint pair demote
    // both (fail-closed).
    assert!(
        report.anomalies.iter().any(|anomaly| {
            anomaly.kind == CrossLanguageEdgeRegistryAnomalyKindV1::ReversedEdge
        })
    );
    assert!(!report.anomalies.iter().any(|anomaly| {
        anomaly.kind == CrossLanguageEdgeRegistryAnomalyKindV1::ConflictingEdge
    }));
    assert!(!positive_available(&report, "a")?);
    assert!(!positive_available(&report, "b")?);
    Ok(())
}

#[test]
fn anomaly_demotion_survives_the_report_cap() -> Result<(), String> {
    // 40 over-broad edges exceed the 32-anomaly report cap; every one still
    // loses its positive relation, so the truncated list is not load-bearing.
    let edges: Vec<CrossLanguageEdgeV1> = (0..40)
        .map(|index| {
            positive_edge(
                &format!("broad-{index:02}"),
                BoundaryFamilyV1::FfiBinding,
                CrossLanguageEdgeDirectionV1::Bidirectional,
                EdgeStrengthV1::PropagationLimited,
            )
        })
        .collect();
    let report = analyze_unvalidated(edges)?;
    assert_eq!(report.anomalies.len(), 32);
    assert_eq!(report.effective_edges.len(), 40);
    assert!(
        report
            .effective_edges
            .iter()
            .all(|record| !record.positive_relation_available)
    );
    Ok(())
}
