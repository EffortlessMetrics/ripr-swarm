use super::*;
use crate::provider_contract::{
    CrossLanguageEdgeMovementKindV1 as Movement, compare_cross_language_edge_registries,
    load_cross_language_edge_registry_from_json,
};
use TypeScriptBunBridgeVerdict as Verdict;

const BLOB: &str = r#"
test("shared and resizable inputs", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const view = new Uint8Array(growable);
  const blob = new Blob([view, new Uint8Array(shared)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;
const MARKDOWN: &str = r#"
test("resizable input", () => {
  const growable = new ArrayBuffer(16, { maxByteLength: 32 });
  const html = Bun.markdown(growable);
  expect(html).toBe("<p>hello</p>");
});
"#;
const MENTION: &str = r#"
test("mentions growth", () => {
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  expect(growable.byteLength).toBe(4);
});
"#;

fn project(package: &str) -> CrossLanguageProjectIdentityV1 {
    CrossLanguageProjectIdentityV1 {
        project_id: "bun".into(),
        package_id: Some(package.into()),
        config_digest: format!("sha256:{:x}", Sha256::digest(b"bun-config")),
    }
}

fn sample<'a>(
    profile: TypeScriptBunBridgeProfile,
    rust: &'a CrossLanguageProjectIdentityV1,
    external: &'a CrossLanguageProjectIdentityV1,
) -> BunInput<'a> {
    let (rust_text, test_text) = match profile.kind {
        TypeScriptBunBridgeProfileKind::BlobArrayBuffer => {
            ("if array_buffer.shared || array_buffer.resizable {", BLOB)
        }
        TypeScriptBunBridgeProfileKind::ArrayBufferCopyToUnshared => {
            ("fn copy_to_unshared(&self) {", BLOB)
        }
        TypeScriptBunBridgeProfileKind::MarkdownResizableArrayBuffer => {
            ("if self.0.resizable && !self.0.shared {", MARKDOWN)
        }
    };
    BunInput {
        binding: Some(BunBinding {
            profile: profile.kind,
            rust,
            external,
            generated: &[],
        }),
        currentness: EdgeCurrentnessV1::Current,
        line: 1,
        rust: Source {
            project: rust,
            path: Path::new(profile.rust_file),
            text: rust_text,
        },
        external: Source {
            project: external,
            path: Path::new(profile.ts_test_file),
            text: test_text,
        },
        generated: &[],
    }
}

#[test]
fn every_profile_preserves_the_native_seam_and_advisory_ceiling() -> Result<(), ProjectionError> {
    let rust = project("runtime");
    let external = project("tests");
    for &profile in BUN_RUST_CROSS_LANGUAGE_BRIDGE_PROFILES {
        let input = sample(profile, &rust, &external);
        let shadow = project_bun_edges(&[input])?;
        let [native] = shadow.native.as_slice() else {
            return Err(ProjectionError::Profile);
        };
        let edge = &shadow.registered.registry.edges[0];
        let tests = extract_tests(input.external.path, input.external.text);
        let facts = collect_profile_bun_array_buffer_facts(&tests, profile);
        assert_eq!(native.facts, facts);
        assert_eq!(
            Some(native.hint.clone()),
            bun_bridge_hint_for_profile(&facts, profile)
        );
        assert_eq!(native.hint.verdict, Verdict::TsDiscriminated);
        assert_eq!(native.line, 1);
        assert_eq!(edge.source.language, "rust");
        assert_eq!(edge.target.language, "typescript");
        assert!(edge.source.subject_id.contains(profile.rust_owner));
        assert!(edge.source.subject_id.contains(profile.rust_boundary));
        assert!(
            edge.target
                .subject_id
                .starts_with(&format!("{}#sha256:", profile.ts_test_file))
        );
        assert_eq!(edge.source.project, rust);
        assert_eq!(edge.target.project, external);
        assert_eq!(edge.disposition, EdgeDispositionV1::PositiveRegistered);
        assert_eq!(edge.propagation_ceiling, EdgeStrengthV1::RegisteredBinding);
        assert_eq!(
            edge.boundary_family,
            BoundaryFamilyV1::ManualRegisteredBridge
        );
        assert_eq!(edge.limitations[0].limitation_id, "preview_advisory_only");
        assert!(
            edge.non_claims
                .iter()
                .any(|n| n.claim == "repair_packet_ready")
        );
        let refs = typescript_bun_cross_language_raw_evidence_refs(
            input.rust.path,
            input.line,
            &facts,
            &native.hint,
            &edge.edge_id,
        );
        for leg in [
            "rust_seam",
            "binding_edge",
            "boundary_discriminator",
            "external_callsite",
            "external_oracle",
        ] {
            assert!(refs.iter().any(|r| r.contains(leg)), "{leg}: {refs:?}");
        }
    }
    Ok(())
}

#[test]
fn native_missing_legs_and_mentions_stay_non_positive() -> Result<(), ProjectionError> {
    let p = project("bun");
    let shared = BLOB.replace(
        "new ArrayBuffer(4, { maxByteLength: 8 })",
        "new ArrayBuffer(4)",
    );
    let growable = BLOB.replace("new SharedArrayBuffer(4)", "new ArrayBuffer(4)");
    let neither = shared.replace("new SharedArrayBuffer(4)", "new ArrayBuffer(4)");
    let weak = BLOB.replace(
        "expect([...copied]).toEqual([0, 0, 0, 0]);",
        "expect(copied).toBeDefined();",
    );
    for (text, verdict) in [
        (MENTION, Verdict::TsMentionNotObserver),
        (&shared, Verdict::TsMissingResizable),
        (&growable, Verdict::TsMissingShared),
        (&neither, Verdict::TsMissingSharedAndResizable),
        (&weak, Verdict::TsMissingExternalOracle),
    ] {
        let mut input = sample(BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE, &p, &p);
        input.external.text = text;
        let shadow = project_bun_edges(&[input])?;
        let native = &shadow.native[0];
        assert_eq!(native.hint.verdict, verdict);
        let missing =
            bun_cross_language_missing_graph_legs(verdict, &native.facts, native.hint.profile_kind);
        let edge = &shadow.registered.registry.edges[0];
        assert_eq!(
            edge.first_unresolved_leg.as_deref(),
            missing.first().copied()
        );
        assert_eq!(
            edge.limitations
                .iter()
                .skip(1)
                .map(|l| l.limitation_id.as_str())
                .collect::<Vec<_>>(),
            missing
        );
        assert_eq!(edge.effective_strength, EdgeStrengthV1::Unsupported);
        assert_eq!(edge.disposition, EdgeDispositionV1::UnresolvedLeg);
        assert!(
            !analyze_cross_language_edge_registry_currentness(&shadow.registered)?.effective_edges
                [0]
            .positive_relation_available
        );
    }
    Ok(())
}

#[test]
fn a_real_observer_without_a_configured_binding_stays_unknown() -> Result<(), ProjectionError> {
    let p = project("bun");
    for &profile in BUN_RUST_CROSS_LANGUAGE_BRIDGE_PROFILES {
        let mut input = sample(profile, &p, &p);
        input.binding = None;
        let shadow = project_bun_edges(&[input])?;
        let edge = &shadow.registered.registry.edges[0];
        assert_eq!(shadow.native[0].hint.verdict, Verdict::BridgeUnknown);
        assert_eq!(
            edge.first_unresolved_leg.as_deref(),
            Some("binding_or_ffi_edge")
        );
        assert_eq!(edge.producer_basis, EdgeProducerBasisV1::UnsupportedManual);
        assert_eq!(edge.disposition, EdgeDispositionV1::UnresolvedLeg);
        input.external.text = "test('unrelated', () => { expect(2).toBe(2) });";
        assert!(project_bun_edges(&[input])?.native.is_empty());
    }
    Ok(())
}

#[test]
fn profile_paths_package_and_config_must_match_the_registered_pair() -> Result<(), ProjectionError>
{
    let p = project("bun");
    let case = sample(BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE, &p, &p);
    let mut wrong = case;
    wrong.rust.path = Path::new("other/Blob.rs");
    assert_eq!(
        project_bun_edges(&[wrong]).err(),
        Some(ProjectionError::Profile)
    );
    wrong = case;
    wrong.external.path = Path::new("other/blob.test.ts");
    assert_eq!(
        project_bun_edges(&[wrong]).err(),
        Some(ProjectionError::Profile)
    );
    wrong = case;
    wrong.rust.text = "fn unrelated() {}";
    assert_eq!(
        project_bun_edges(&[wrong]).err(),
        Some(ProjectionError::Profile)
    );
    wrong = case;
    wrong.binding = sample(BUN_ARRAY_BUFFER_COPY_TO_UNSHARED_BRIDGE_PROFILE, &p, &p).binding;
    assert_eq!(
        project_bun_edges(&[wrong]).err(),
        Some(ProjectionError::Profile)
    );
    let mut other_config = p.clone();
    other_config.config_digest = format!("sha256:{:x}", Sha256::digest(b"elsewhere"));
    for unrelated in [project("other-package"), other_config] {
        let mut wrong = case;
        wrong.external.project = &unrelated;
        assert_eq!(
            project_bun_edges(&[wrong]).err(),
            Some(ProjectionError::Project)
        );
    }
    Ok(())
}

#[test]
fn stale_partial_and_regenerated_inputs_remove_registration() -> Result<(), ProjectionError> {
    let p = project("bun");
    let artifact = CrossLanguageGeneratedArtifactV1 {
        artifact_id: "bindings".into(),
        generator_id: "bun-bindgen".into(),
        input_digest: format!("sha256:{:x}", Sha256::digest(b"input")),
        output_digest: format!("sha256:{:x}", Sha256::digest(b"generated")),
    };
    let recorded = [artifact.clone()];
    let mut case = sample(BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE, &p, &p);
    case.generated = &recorded;
    if let Some(binding) = &mut case.binding {
        binding.generated = &recorded;
    }
    let base = project_bun_edges(&[case])?;
    assert_eq!(
        base.registered.registry.edges[0].generated_artifacts,
        recorded
    );
    for currentness in [EdgeCurrentnessV1::Stale, EdgeCurrentnessV1::PartialFacts] {
        let shadow = project_bun_edges(&[BunInput {
            currentness,
            ..case
        }])?;
        assert_eq!(shadow.native[0].hint.verdict, Verdict::TsDiscriminated);
        assert_eq!(
            shadow.registered.registry.edges[0].effective_strength,
            EdgeStrengthV1::Unsupported
        );
    }
    let changed = format!("sha256:{:x}", Sha256::digest(b"changed"));
    for generated in [
        vec![],
        vec![CrossLanguageGeneratedArtifactV1 {
            input_digest: changed.clone(),
            ..artifact.clone()
        }],
        vec![CrossLanguageGeneratedArtifactV1 {
            output_digest: changed.clone(),
            ..artifact.clone()
        }],
    ] {
        let head = project_bun_edges(&[BunInput {
            generated: &generated,
            ..case
        }])?;
        assert_eq!(
            head.registered.registry.edges[0].disposition,
            EdgeDispositionV1::Stale
        );
        let moved = compare_cross_language_edge_registries(&base.registered, &head.registered)?;
        assert_eq!(moved.records[0].movement_kind, Movement::StaleOnHead);
    }
    Ok(())
}

#[test]
fn profile_movement_order_and_checkout_spelling_are_portable() -> Result<(), String> {
    let p = project("bun");
    let mut blob = sample(BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE, &p, &p);
    let md = sample(BUN_MARKDOWN_RESIZABLE_BRIDGE_PROFILE, &p, &p);
    let copy = sample(BUN_ARRAY_BUFFER_COPY_TO_UNSHARED_BRIDGE_PROFILE, &p, &p);
    let base = project_bun_edges(&[blob, copy]).map_err(|e| format!("{e:?}"))?;
    blob.rust.path = Path::new("./src/jsc/Blob.rs");
    blob.external.path = Path::new("./test/js/web/fetch/blob.test.ts");
    let reordered = project_bun_edges(&[copy, blob]).map_err(|e| format!("{e:?}"))?;
    assert_eq!(base.registered, reordered.registered);
    let encoded = serde_json::to_string(&base.registered.registry).map_err(|e| e.to_string())?;
    assert_eq!(
        load_cross_language_edge_registry_from_json(&encoded).map_err(|e| e.message)?,
        base.registered
    );
    let head = project_bun_edges(&[copy, md]).map_err(|e| format!("{e:?}"))?;
    let movement = compare_cross_language_edge_registries(&base.registered, &head.registered)
        .map_err(|e| e.message)?;
    for kind in [
        Movement::BaseOnlyDeleted,
        Movement::HeadOnlyAdded,
        Movement::Unchanged,
    ] {
        assert_eq!(
            movement
                .records
                .iter()
                .filter(|m| m.movement_kind == kind)
                .count(),
            1
        );
    }
    Ok(())
}

#[test]
fn native_leg_coordinates_and_registered_limitations_cannot_drift() -> Result<(), ProjectionError> {
    let p = project("bun");
    let mut case = sample(BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE, &p, &p);
    let mut shadow = project_bun_edges(&[case])?;
    shadow.native[0].facts.reverse();
    shadow.check_parity()?;
    shadow.native[0].facts[0].line += 1;
    assert!(matches!(
        shadow.check_parity(),
        Err(ProjectionError::Parity {
            difference: Difference::Identity,
            ..
        })
    ));
    shadow.native[0].facts.clear();
    assert!(shadow.check_parity().is_err());
    case.external.text = MENTION;
    let mut shadow = project_bun_edges(&[case])?;
    shadow.registered.registry.edges[0].limitations[1].message = "unrelated".into();
    assert!(matches!(
        shadow.check_parity(),
        Err(ProjectionError::Parity {
            difference: Difference::Legs,
            ..
        })
    ));
    let mut shadow = project_bun_edges(&[case])?;
    shadow.registered.registry.edges[0].producer_basis = EdgeProducerBasisV1::UnsupportedManual;
    assert!(matches!(
        shadow.check_parity(),
        Err(ProjectionError::Parity {
            difference: Difference::Authority,
            ..
        })
    ));
    Ok(())
}

#[test]
fn parity_disagreements_name_the_broken_contract() -> Result<(), ProjectionError> {
    let p = project("bun");
    let input = sample(BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE, &p, &p);
    for difference in [
        Difference::Membership,
        Difference::Identity,
        Difference::Authority,
        Difference::Legs,
        Difference::NonClaims,
    ] {
        let mut shadow = project_bun_edges(&[input])?;
        let registry = &mut shadow.registered.registry;
        let edge = &mut registry.edges[0];
        match difference {
            Difference::Membership => registry.edges.clear(),
            Difference::Identity => edge.source.subject_id.push_str("_other"),
            Difference::Authority => edge.propagation_ceiling = EdgeStrengthV1::Unsupported,
            Difference::Legs => edge.limitations.clear(),
            Difference::NonClaims => edge.non_claims.clear(),
        }
        assert!(
            matches!(shadow.check_parity(), Err(ProjectionError::Parity { difference: actual, .. }) if actual == difference),
            "{difference:?}"
        );
    }
    Ok(())
}
