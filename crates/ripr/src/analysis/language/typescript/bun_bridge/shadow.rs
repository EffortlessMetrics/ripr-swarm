//! Shadow the configured Bun profiles in the shared edge registry (#6489).
//! The native producer remains the authority for every advisory verdict.

use super::*;
use crate::provider_contract::{
    BoundaryFamilyV1, CrossLanguageEdgeDirectionV1, CrossLanguageEdgeRegistryErrorCodeV1,
    CrossLanguageEdgeRegistryErrorV1, CrossLanguageEdgeV1, CrossLanguageGeneratedArtifactV1,
    CrossLanguageProjectIdentityV1, CrossLanguageSubjectV1, EdgeCurrentnessV1, EdgeDispositionV1,
    EdgeExactnessV1, EdgeLimitationV1, EdgeNonClaimV1, EdgeProducerBasisV1, EdgeStrengthV1,
};
#[cfg(test)]
use crate::provider_contract::{
    CrossLanguageEdgeProducerRegistrationV1, CrossLanguageEdgeRegistryV1,
    LoadedCrossLanguageEdgeRegistryV1, RIPR_CROSS_LANGUAGE_EDGE_REGISTRY_SCHEMA_VERSION,
    analyze_cross_language_edge_registry_currentness, cross_language_edge_registry_semantic_digest,
};
use sha2::{Digest, Sha256};

const PRODUCER: &str = "typescript.bun.configured_bridge";
const FAMILY: BoundaryFamilyV1 = BoundaryFamilyV1::ManualRegisteredBridge;

/// Producer evidence prefix for a single checked [`CrossLanguageEdgeV1`].
pub(crate) const REGISTERED_EDGE_EVIDENCE_PREFIX: &str = "cross_language_registered_edge_v1: ";

/// Digest of the fixed preview binding descriptor (not a workspace config
/// snapshot). Identifies the configured-bridge registration the producer owns.
pub(crate) fn configured_preview_config_digest() -> String {
    const DESCRIPTOR: &str =
        "typescript.bun.configured_preview.v1|configured_bridge|preview_advisory_only";
    format!("sha256:{:x}", Sha256::digest(DESCRIPTOR.as_bytes()))
}

/// Placeholder project identity for configured Bun preview seams until the
/// workspace supplies explicit registration metadata on every snapshot.
pub(crate) fn configured_preview_project() -> CrossLanguageProjectIdentityV1 {
    CrossLanguageProjectIdentityV1 {
        project_id: "typescript.bun.configured_preview.v1".into(),
        package_id: Some("configured_bridge".into()),
        config_digest: configured_preview_config_digest(),
    }
}

/// The project/configuration owner supplies the registered pair separately
/// from the observed sources. A matching filename cannot register a binding.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) struct BunBinding<'a> {
    pub profile: TypeScriptBunBridgeProfileKind,
    pub rust: &'a CrossLanguageProjectIdentityV1,
    pub external: &'a CrossLanguageProjectIdentityV1,
    pub generated: &'a [CrossLanguageGeneratedArtifactV1],
}

#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub project: &'a CrossLanguageProjectIdentityV1,
    pub path: &'a Path,
    pub text: &'a str,
}

/// One changed seam. Paths are repository relative. An absent seam on the
/// base or head is represented by omitting its input from that snapshot.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) struct BunInput<'a> {
    pub binding: Option<BunBinding<'a>>,
    pub currentness: EdgeCurrentnessV1,
    pub rust: Source<'a>,
    pub line: usize,
    pub external: Source<'a>,
    pub generated: &'a [CrossLanguageGeneratedArtifactV1],
}

/// Keep the native facts beside the edge. Individual callsite, discriminator
/// and oracle coordinates belong to this profile, even when two profiles
/// share an external test file.
#[derive(Debug)]
pub(crate) struct NativeBridge {
    pub hint: TypeScriptBunBridgeHint,
    pub facts: Vec<TypeScriptBunArrayBufferFact>,
    pub line: usize,
    source: CrossLanguageSubjectV1,
    target: CrossLanguageSubjectV1,
    currentness: EdgeCurrentnessV1,
    generated: Vec<CrossLanguageGeneratedArtifactV1>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ProjectionError {
    #[cfg(test)]
    Profile,
    #[cfg(test)]
    Project,
    Artifact,
    Registry(CrossLanguageEdgeRegistryErrorV1),
    #[cfg(test)]
    Parity {
        edge_id: String,
        difference: Difference,
    },
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Difference {
    Membership,
    Identity,
    Authority,
    Legs,
    NonClaims,
}

#[cfg(test)]
#[derive(Debug)]
pub(crate) struct BunShadow {
    pub native: Vec<NativeBridge>,
    pub registered: LoadedCrossLanguageEdgeRegistryV1,
}

impl From<CrossLanguageEdgeRegistryErrorV1> for ProjectionError {
    fn from(value: CrossLanguageEdgeRegistryErrorV1) -> Self {
        Self::Registry(value)
    }
}

fn artifacts(
    input: &[CrossLanguageGeneratedArtifactV1],
) -> Result<Vec<CrossLanguageGeneratedArtifactV1>, ProjectionError> {
    let mut sorted = input.to_vec();
    sorted.sort_by(|a, b| a.artifact_id.cmp(&b.artifact_id));
    if sorted
        .windows(2)
        .any(|pair| pair[0].artifact_id == pair[1].artifact_id)
    {
        return Err(ProjectionError::Artifact);
    }
    for artifact in &sorted {
        artifact.validate()?;
    }
    Ok(sorted)
}

fn subject(input: Source<'_>, language: &str, id: String) -> CrossLanguageSubjectV1 {
    CrossLanguageSubjectV1 {
        language: language.into(),
        subject_id: id,
        subject_body_digest: format!("sha256:{:x}", Sha256::digest(input.text.as_bytes())),
        display_name: Some(normalized_path(input.path)),
        project: input.project.clone(),
    }
}

/// Preserve the precise witness inside the test file. Two rows in a single
/// unchanged file can have the same verdict but cite different facts.
fn external_id(file: &str, facts: &[TypeScriptBunArrayBufferFact]) -> String {
    let mut canonical = facts.to_vec();
    sort_bun_array_buffer_facts(&mut canonical);
    let mut digest = Sha256::new();
    for fact in canonical {
        digest.update((fact.line as u64).to_le_bytes());
        for field in [fact.kind.as_str(), &normalized_path(&fact.file), &fact.text] {
            digest.update((field.len() as u64).to_le_bytes());
            digest.update(field.as_bytes());
        }
    }
    format!("{file}#sha256:{:x}", digest.finalize())
}

#[cfg(test)]
fn native_bridge(input: BunInput<'_>) -> Result<Option<NativeBridge>, ProjectionError> {
    let line = input
        .line
        .checked_sub(1)
        .and_then(|n| input.rust.text.lines().nth(n))
        .ok_or(ProjectionError::Profile)?;
    let mut profile = BUN_RUST_CROSS_LANGUAGE_BRIDGE_PROFILES
        .iter()
        .copied()
        .find(|p| {
            normalized_path(input.rust.path) == p.rust_file
                && normalized_path(input.external.path) == p.ts_test_file
                && p.kind.line_text_matches(line)
        })
        .ok_or(ProjectionError::Profile)?;
    let mut currentness = input.currentness;
    let generated = artifacts(input.generated)?;
    if let Some(binding) = input.binding {
        if binding.profile != profile.kind {
            return Err(ProjectionError::Profile);
        }
        if binding.rust != input.rust.project
            || binding.external != input.external.project
            || binding.rust.package_id.is_none()
            || binding.external.package_id.is_none()
        {
            return Err(ProjectionError::Project);
        }
        if artifacts(binding.generated)? != generated {
            currentness = EdgeCurrentnessV1::Stale;
        }
    } else {
        profile.confidence = TypeScriptBunBridgeConfidence::Unknown;
    }
    let tests = extract_tests(Path::new(profile.ts_test_file), input.external.text);
    let facts = collect_profile_bun_array_buffer_facts(&tests, profile);
    let Some(hint) = bun_bridge_hint_for_profile(&facts, profile) else {
        return Ok(None);
    };
    Ok(Some(NativeBridge {
        source: subject(
            input.rust,
            "rust",
            format!(
                "{}:{}:{}:{}",
                profile.rust_file, input.line, profile.rust_owner, profile.rust_boundary
            ),
        ),
        target: subject(
            input.external,
            "typescript",
            external_id(profile.ts_test_file, &facts),
        ),
        line: input.line,
        hint,
        facts,
        currentness,
        generated,
    }))
}

fn non_claims() -> Vec<EdgeNonClaimV1> {
    [
        "runtime_execution",
        "repair_packet_ready",
        "support_promotion",
    ]
    .into_iter()
    .map(|claim| EdgeNonClaimV1 {
        claim: claim.into(),
        reason: "preview_advisory_only".into(),
    })
    .collect()
}

fn registered_edge_advisory_verdict(hint: &TypeScriptBunBridgeHint) -> TypeScriptBunBridgeVerdict {
    if hint.confidence == TypeScriptBunBridgeConfidence::Unknown {
        TypeScriptBunBridgeVerdict::BridgeUnknown
    } else {
        hint.verdict
    }
}

impl NativeBridge {
    fn id(&self) -> String {
        format!(
            "bun:{}:{}:{}:{}:{}",
            self.source.project.portable_key(),
            self.target.project.portable_key(),
            self.hint.rust_file,
            self.hint.rust_owner,
            self.line
        )
    }

    fn missing(&self) -> Vec<&'static str> {
        let mut legs = bun_cross_language_missing_graph_legs(
            self.hint.verdict,
            &self.facts,
            self.hint.profile_kind,
        );
        match self.currentness {
            EdgeCurrentnessV1::Current => {}
            EdgeCurrentnessV1::Stale => legs.insert(0, "stale_binding"),
            EdgeCurrentnessV1::PartialFacts => legs.insert(0, "partial_facts"),
        }
        legs
    }

    fn edge(&self) -> CrossLanguageEdgeV1 {
        let missing = self.missing();
        let (disposition, strength) = if self.currentness == EdgeCurrentnessV1::Stale {
            (EdgeDispositionV1::Stale, EdgeStrengthV1::Unsupported)
        } else if missing.is_empty()
            && self.hint.confidence == TypeScriptBunBridgeConfidence::ConfiguredHint
            && self.hint.verdict == TypeScriptBunBridgeVerdict::TsDiscriminated
        {
            (
                EdgeDispositionV1::PositiveRegistered,
                EdgeStrengthV1::RegisteredBinding,
            )
        } else {
            (
                EdgeDispositionV1::UnresolvedLeg,
                EdgeStrengthV1::Unsupported,
            )
        };
        let advisory_verdict = registered_edge_advisory_verdict(&self.hint);
        let mut limitations = vec![EdgeLimitationV1 {
            limitation_id: "preview_advisory_only".into(),
            category: advisory_verdict.as_str().into(),
            message: advisory_verdict.expected_action().into(),
        }];
        limitations.extend(missing.iter().map(|leg| EdgeLimitationV1 {
            limitation_id: (*leg).into(),
            category: "missing_graph_leg".into(),
            message: advisory_verdict.cross_language_state().into(),
        }));
        CrossLanguageEdgeV1 {
            edge_id: self.id(),
            source: self.source.clone(),
            target: self.target.clone(),
            direction: CrossLanguageEdgeDirectionV1::SourceToTarget,
            boundary_family: FAMILY,
            producer_id: PRODUCER.into(),
            producer_basis: if self.currentness == EdgeCurrentnessV1::Stale {
                EdgeProducerBasisV1::StaleProducerFact
            } else if self.hint.confidence == TypeScriptBunBridgeConfidence::Unknown {
                EdgeProducerBasisV1::UnsupportedManual
            } else {
                EdgeProducerBasisV1::RegisteredProducerFact
            },
            // The configured hint never establishes runtime propagation.
            exactness: EdgeExactnessV1::Partial,
            declared_strength: strength,
            effective_strength: strength,
            propagation_ceiling: strength,
            generated_artifacts: self.generated.clone(),
            obligations: Vec::new(),
            first_unresolved_leg: missing.first().map(|leg| (*leg).into()),
            currentness: self.currentness,
            disposition,
            limitations,
            non_claims: non_claims(),
        }
    }
}

pub(crate) struct ResolvedBunBridgeInput<'a> {
    pub hint: TypeScriptBunBridgeHint,
    pub facts: Vec<TypeScriptBunArrayBufferFact>,
    pub line: usize,
    pub rust_path: &'a Path,
    pub rust_line_text: &'a str,
    pub external_path: &'a Path,
    /// Full external test file body used for `target.subject_body_digest`.
    pub external_source_text: &'a str,
    pub project: &'a CrossLanguageProjectIdentityV1,
    pub currentness: EdgeCurrentnessV1,
}

/// Build a checked registered edge from an already-resolved native hint (#6434).
pub(crate) fn native_bridge_from_resolved_hint(
    input: ResolvedBunBridgeInput<'_>,
) -> Result<NativeBridge, ProjectionError> {
    let ResolvedBunBridgeInput {
        hint,
        facts,
        line,
        rust_path,
        rust_line_text,
        external_path,
        external_source_text,
        project,
        currentness,
    } = input;
    let generated = artifacts(&[])?;
    if normalized_path(rust_path) != hint.rust_file {
        return Err(ProjectionError::Registry(
            CrossLanguageEdgeRegistryErrorV1 {
                code: CrossLanguageEdgeRegistryErrorCodeV1::CompletenessConflict,
                message: "rust path did not match configured bridge profile".into(),
            },
        ));
    }
    let source = subject(
        Source {
            project,
            path: rust_path,
            text: rust_line_text,
        },
        "rust",
        format!(
            "{}:{}:{}:{}",
            hint.rust_file, line, hint.rust_owner, hint.rust_boundary
        ),
    );
    let ts_file = normalized_path(external_path);
    let target = subject(
        Source {
            project,
            path: external_path,
            text: external_source_text,
        },
        "typescript",
        external_id(&ts_file, &facts),
    );
    Ok(NativeBridge {
        hint,
        facts,
        line,
        source,
        target,
        currentness,
        generated,
    })
}

pub(crate) fn registered_edge_for_resolved_hint(
    input: ResolvedBunBridgeInput<'_>,
) -> Result<CrossLanguageEdgeV1, ProjectionError> {
    Ok(native_bridge_from_resolved_hint(input)?.edge())
}

pub(crate) fn registered_edge_evidence_line(
    edge: &CrossLanguageEdgeV1,
) -> Result<String, ProjectionError> {
    let json = serde_json::to_string(edge).map_err(|error| {
        ProjectionError::Registry(CrossLanguageEdgeRegistryErrorV1 {
            code: CrossLanguageEdgeRegistryErrorCodeV1::CompletenessConflict,
            message: error.to_string(),
        })
    })?;
    Ok(format!("{REGISTERED_EDGE_EVIDENCE_PREFIX}{json}"))
}

/// Produce both views from one read of the native bridge facts. No card,
/// finding, classifier or repair consumer runs this shadow projection.
#[cfg(test)]
pub(crate) fn project_bun_edges(inputs: &[BunInput<'_>]) -> Result<BunShadow, ProjectionError> {
    let mut native = Vec::new();
    for &input in inputs {
        if let Some(row) = native_bridge(input)? {
            native.push(row);
        }
    }
    native.sort_by_key(NativeBridge::id);
    let registry = CrossLanguageEdgeRegistryV1 {
        schema_version: RIPR_CROSS_LANGUAGE_EDGE_REGISTRY_SCHEMA_VERSION.into(),
        proof_generation: "bun.bridge.v1".into(),
        currentness_generation: "bun.project_and_artifacts.v1".into(),
        supported_boundary_families: vec![FAMILY],
        registered_producers: vec![CrossLanguageEdgeProducerRegistrationV1 {
            producer_id: PRODUCER.into(),
            producer_version: "1".into(),
            supported_families: vec![FAMILY],
        }],
        edges: native.iter().map(NativeBridge::edge).collect(),
        semantic_digest: None,
    };
    registry.validate()?;
    let semantic_digest = cross_language_edge_registry_semantic_digest(&registry)?;
    let shadow = BunShadow {
        native,
        registered: LoadedCrossLanguageEdgeRegistryV1 {
            registry,
            semantic_digest,
        },
    };
    shadow.check_parity()?;
    Ok(shadow)
}

#[cfg(test)]
impl BunShadow {
    /// Check effective authority after registry-wide currentness and conflict
    /// analysis. A demotion is a discrepancy to review, never a new verdict.
    pub(crate) fn check_parity(&self) -> Result<(), ProjectionError> {
        let edges = &self.registered.registry.edges;
        let report = analyze_cross_language_edge_registry_currentness(&self.registered)?;
        if edges.len() != self.native.len() {
            return Err(ProjectionError::Parity {
                edge_id: PRODUCER.into(),
                difference: Difference::Membership,
            });
        }
        for row in &self.native {
            let fail = |difference| ProjectionError::Parity {
                edge_id: row.id(),
                difference,
            };
            let edge = edges
                .iter()
                .find(|edge| edge.edge_id == row.id())
                .ok_or_else(|| fail(Difference::Membership))?;
            let mut profile = BUN_RUST_CROSS_LANGUAGE_BRIDGE_PROFILES
                .iter()
                .copied()
                .find(|p| p.kind == row.hint.profile_kind)
                .ok_or_else(|| fail(Difference::Identity))?;
            profile.confidence = row.hint.confidence;
            if bun_bridge_hint_for_profile(&row.facts, profile).as_ref() != Some(&row.hint)
                || edge.target.subject_id != external_id(profile.ts_test_file, &row.facts)
                || edge.source != row.source
                || edge.target != row.target
                || edge.generated_artifacts != row.generated
                || edge.currentness != row.currentness
                || edge.direction != CrossLanguageEdgeDirectionV1::SourceToTarget
                || edge.producer_id != PRODUCER
                || edge.boundary_family != FAMILY
            {
                return Err(fail(Difference::Identity));
            }
            let positive = row.currentness == EdgeCurrentnessV1::Current
                && row.hint.verdict == TypeScriptBunBridgeVerdict::TsDiscriminated
                && row.hint.confidence == TypeScriptBunBridgeConfidence::ConfiguredHint;
            let strength = if positive {
                EdgeStrengthV1::RegisteredBinding
            } else {
                EdgeStrengthV1::Unsupported
            };
            let expected_authority = match (row.currentness, row.hint.confidence, positive) {
                (EdgeCurrentnessV1::Stale, _, _) => (
                    EdgeDispositionV1::Stale,
                    EdgeProducerBasisV1::StaleProducerFact,
                ),
                (_, TypeScriptBunBridgeConfidence::Unknown, _) => (
                    EdgeDispositionV1::UnresolvedLeg,
                    EdgeProducerBasisV1::UnsupportedManual,
                ),
                (_, _, false) => (
                    EdgeDispositionV1::UnresolvedLeg,
                    EdgeProducerBasisV1::RegisteredProducerFact,
                ),
                (_, _, true) => (
                    EdgeDispositionV1::PositiveRegistered,
                    EdgeProducerBasisV1::RegisteredProducerFact,
                ),
            };
            if (edge.disposition, edge.producer_basis) != expected_authority
                || edge.declared_strength != strength
                || edge.effective_strength != strength
                || edge.propagation_ceiling != strength
                || edge.exactness != EdgeExactnessV1::Partial
                || !report
                    .effective_edges
                    .iter()
                    .any(|r| r.edge_id == edge.edge_id && r.positive_relation_available == positive)
            {
                return Err(fail(Difference::Authority));
            }
            let missing = row.missing();
            let advisory_verdict = registered_edge_advisory_verdict(&row.hint);
            if edge.first_unresolved_leg.as_deref() != missing.first().copied()
                || edge.limitations.first().is_none_or(|l| {
                    l.limitation_id != "preview_advisory_only"
                        || l.category != advisory_verdict.as_str()
                        || l.message != advisory_verdict.expected_action()
                })
                || edge.limitations.len() != missing.len() + 1
                || edge
                    .limitations
                    .iter()
                    .skip(1)
                    .zip(missing)
                    .any(|(l, leg)| {
                        l.limitation_id != leg
                            || l.category != "missing_graph_leg"
                            || l.message != advisory_verdict.cross_language_state()
                    })
            {
                return Err(fail(Difference::Legs));
            }
            if edge.non_claims != non_claims() || !edge.obligations.is_empty() {
                return Err(fail(Difference::NonClaims));
            }
        }
        self.registered.registry.validate()?;
        if cross_language_edge_registry_semantic_digest(&self.registered.registry)?
            != self.registered.semantic_digest
        {
            return Err(ProjectionError::Parity {
                edge_id: PRODUCER.into(),
                difference: Difference::Identity,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
