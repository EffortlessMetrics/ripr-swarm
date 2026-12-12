//! #6408 records split predicate rows with and without an exact boundary test.
//! Keep the adapter verdict outside these inputs. A reach relation does not
//! establish activation, propagation or observation for the changed boundary.

use super::super::TargetState;
use super::super::language_projection::{
    LanguageNativeProducerFacts, NativeExtensionEnvelopeV1, ProducerIdentity,
    RelatedTestRowWitness, project_native_facts, stage_unknown,
};
use super::super::relations::RelationStatus;
use super::split_finding_relations;
use crate::domain::{LanguageId, RelatedTest, RelationReason};
use sha2::{Digest, Sha256};

pub(in crate::analysis) fn project_split_boundary(
    language: LanguageId,
    owner: &str,
    inputs: &[&str],
    boundary: String,
    rows: &[RelatedTest],
    activations: &[(&str, &str)],
    witnessed: bool,
) -> Result<String, String> {
    let (candidate_relations, established_relations) = split_finding_relations(rows);
    assert!(candidate_relations.is_empty());
    assert_eq!(established_relations.len(), rows.len());
    assert_eq!(rows.len(), activations.len());
    let mut related_test_rows = Vec::new();
    for row in rows {
        assert_eq!(row.relation_reason, Some(RelationReason::DirectOwnerCall));
        let mut matching = activations.iter().filter(|(name, _)| *name == row.name);
        let (_, activation) = matching
            .next()
            .ok_or_else(|| format!("missing activation for {}", row.name))?;
        assert!(
            matching.next().is_none(),
            "duplicate fixture row {}",
            row.name
        );
        related_test_rows.push(RelatedTestRowWitness {
            test_name: row.name.clone(),
            row_assessment: (*activation).into(),
            oracle_kind: row.oracle_kind.as_str().into(),
            oracle_strength: row.oracle_strength.as_str().into(),
            status: RelationStatus::Established,
        });
    }
    let language = language.as_str();
    let bytes = serde_json::to_vec(inputs).map_err(|e| e.to_string())?;
    let mut facts = LanguageNativeProducerFacts {
        language: language.into(),
        native_behavior_family: "predicate_boundary".into(),
        owner_identity: owner.into(),
        owner_source: "native_owner".into(),
        candidate_relations,
        established_relations,
        reach: stage_unknown(),
        activation: stage_unknown(),
        propagation: stage_unknown(),
        observation: stage_unknown(),
        discrimination: stage_unknown(),
        required_discriminator: boundary.clone(),
        required_discriminator_source: "typescript_boundary_input".into(),
        observed_discriminators: Vec::new(),
        missing_discriminators: Vec::new(),
        related_test_rows,
        selected_target: TargetState::TypedAbsence {
            reason: "no_selected_target".into(),
        },
        limitations: vec!["row_facts_only".into()],
        non_claims: Vec::new(),
        native_extensions: NativeExtensionEnvelopeV1 {
            namespace: format!("{language}.preview.v1"),
            schema_version: 1,
            fields: Default::default(),
        },
        producer_identity: ProducerIdentity {
            producer: "typescript_preview_adapter".into(),
            input: format!("sha256:{:x}", Sha256::digest(bytes)),
            capability: "static_predicate_rows_no_config".into(),
            currentness: "current".into(),
        },
    };
    if witnessed {
        facts.observed_discriminators.push(boundary.clone());
    } else {
        facts.missing_discriminators.push(boundary.clone());
    }
    let projected = project_native_facts(facts.clone());
    assert_eq!(projected.producer_identity, facts.producer_identity);
    assert_eq!(projected.owner.identity, owner);
    // Vary only the language, holding paths, input bytes and the native
    // namespace fixed. The two real source files differ on all three.
    let mut relabeled = facts.clone();
    relabeled.language = match language {
        "javascript" => "typescript",
        "typescript" => "javascript",
        _ => return Err(format!("unexpected fixture language: {language}")),
    }
    .into();
    assert_ne!(
        project_native_facts(relabeled).semantic_digest,
        projected.semantic_digest
    );
    facts.related_test_rows.reverse();
    facts.established_relations.reverse();
    assert_eq!(project_native_facts(facts), projected);
    assert!(projected.digest_matches());
    assert_eq!(projected.language, language);
    assert_eq!(
        projected.portable_owner_identity(),
        format!("{language}:{owner}")
    );
    assert!(projected.candidate_relations.is_empty());
    assert_eq!(projected.established_relations.len(), rows.len());
    for relation in &projected.established_relations {
        assert_eq!(relation.relation_reason, "direct_owner_call");
        assert_eq!(relation.status, RelationStatus::Established);
    }
    assert_eq!(projected.discrimination.state, "unknown");
    assert_eq!(projected.required_discriminator.identity, boundary);
    assert_eq!(
        projected.required_discriminator.source,
        "typescript_boundary_input"
    );
    if witnessed {
        assert_eq!(projected.observed_discriminators, [boundary]);
        assert!(projected.missing_discriminators.is_empty());
    } else {
        assert!(projected.observed_discriminators.is_empty());
        assert_eq!(projected.missing_discriminators, [boundary]);
    }
    // The shared digest deliberately ignores test names. Compare each row
    // independently so swapping evidence between tests cannot pass on digest.
    assert!(
        projected
            .related_test_rows
            .iter()
            .all(|row| row.status == RelationStatus::Established)
    );
    let rows: Vec<_> = projected
        .related_test_rows
        .iter()
        .map(|row| {
            (
                row.test_name.as_str(),
                row.row_assessment.as_str(),
                row.oracle_kind.as_str(),
                row.oracle_strength.as_str(),
            )
        })
        .collect();
    let mut expected = vec![
        (
            "at boundary weak",
            "reached_without_discriminator",
            "smoke_only",
            "smoke",
        ),
        ("below", "missed_boundary", "exact_value", "strong"),
    ];
    if witnessed {
        expected.insert(
            0,
            ("at boundary exact", "witnessed", "exact_value", "strong"),
        );
    }
    assert_eq!(rows, expected);
    Ok(projected.semantic_digest)
}
