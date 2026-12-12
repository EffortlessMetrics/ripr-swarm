//! Tests for the TypeScript preview adapter.

mod classification_property_tests;

use super::*;
use std::path::{Path, PathBuf};

fn changed(path: &str) -> ChangedFile {
    ChangedFile {
        path: PathBuf::from(path),
        added_lines: Vec::new(),
        removed_lines: Vec::new(),
    }
}

pub(super) fn test_owner(name: &str, file: &str) -> TypeScriptOwner {
    TypeScriptOwner {
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 20,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    }
}

#[test]
fn node_expected_failure_test_cannot_donate_classifier_oracle_credit() -> Result<(), String> {
    let mut owner = test_owner("applyDiscount", "src/lib.ts");
    owner.params = vec!["amount".into(), "threshold".into()];
    owner.arity = Some(2);
    let qualified = r#"
import assert from "node:assert/strict";
import { test } from "node:test";
import { applyDiscount } from "../src/lib";
test("qualified", { expectFailure: true }, () => {
    assert.strictEqual(applyDiscount(100, 100), 90);
});
"#;
    for qualified in [
        qualified.to_string(),
        format!(
            "const undefined = true;\n{}",
            qualified.replace("expectFailure: true", "expectFailure: undefined")
        ),
    ] {
        for (neighbor, exposed) in [
            ("", false),
            (
                r#"test("ordinary exact", () => { assert.strictEqual(applyDiscount(100, 100), 90); });"#,
                true,
            ),
            (
                r#"test("ordinary far", () => { assert.strictEqual(applyDiscount(500, 100), 450); });"#,
                false,
            ),
        ] {
            let source = format!("{qualified}\n{neighbor}");
            let tests = extract_tests(Path::new("tests/lib.test.ts"), &source);
            let finding = classify_change(
                Path::new("src/lib.ts"),
                2,
                "    if (amount >= threshold) {",
                std::slice::from_ref(&owner),
                &tests,
                None,
                &ReExportIndex::empty(),
                None,
            )
            .ok_or("missing classifier subject")?;
            assert_eq!(
                matches!(finding.class, ExposureClass::Exposed),
                exposed,
                "{neighbor}: {finding:?}"
            );
            assert!(
                finding
                    .related_tests
                    .iter()
                    .all(|test| !test.name.contains("qualified"))
            );
            if exposed {
                assert!(
                    finding
                        .related_tests
                        .iter()
                        .any(|test| test.oracle_strength == OracleStrength::Strong)
                );
            }
        }
    }
    Ok(())
}

fn smoke_assertion() -> TypeScriptAssertion {
    TypeScriptAssertion {
        matcher: "toBeTruthy".to_string(),
        argument_count: 0,
        line: 2,
        oracle_kind: OracleKind::SmokeOnly,
        oracle_strength: OracleStrength::Smoke,
        mock_payload: None,
        error_payload: None,
        observed_start: None,
        observed_expression: None,
        expected_value_or_variant: None,
        has_dynamic_matcher_arg: false,
        dynamic_expected_text: None,
        oracle_confidence: OracleConfidence::Low,
        rendered_call: None,
        loose_number_expected: false,
        expected_object_const: None,
        compares_reference_identity: false,
    }
}

pub(super) fn weak_direct_test_for(owner_name: &str) -> TypeScriptTest {
    TypeScriptTest {
        name: format!("{owner_name} smoke"),
        local_name: format!("{owner_name} smoke"),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: format!("const result = {owner_name}(50, 100);\nexpect(result).toBeTruthy();"),
        assertions: vec![smoke_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/lib".to_string(),
            imported: Some(owner_name.to_string()),
            local: owner_name.to_string(),
            namespace: false,
        }]
        .into(),
    }
}

#[test]
fn class_method_no_static_path_guidance_names_current_supported_boundary() {
    let mut owner = test_owner("build", "src/owners.ts");
    owner.owner_kind = OwnerKind::ClassMethod;
    owner.class_name = Some("Cart".to_string());

    let missing = no_static_path_missing(&owner);
    let recommendation = no_static_path_recommendation(&owner);

    assert!(
        missing.contains("Direct same-file or imported `Class.method(...)` calls are supported")
    );
    assert!(missing.contains("local shadows"));
    assert!(missing.contains("dynamic member access"));
    assert!(!missing.contains("class-method related-test matching lands"));
    assert!(recommendation.contains("direct same-file or imported `Class.method(...)` observer"));
    assert!(recommendation.contains("namespace chains"));
    assert!(!recommendation.contains("class-method related-test matching lands"));
}

fn mock_interaction_test_for(owner_name: &str) -> TypeScriptTest {
    TypeScriptTest {
        name: format!("{owner_name} records status"),
        local_name: format!("{owner_name} records status"),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: format!(
            "const sink = {{ record: vi.fn() }};\n{owner_name}(status, sink);\nexpect(sink.record).toHaveBeenCalledWith(status);"
        ),
        assertions: vec![TypeScriptAssertion {
            matcher: "toHaveBeenCalledWith".to_string(),
            argument_count: 1,
            line: 3,
            oracle_kind: OracleKind::MockExpectation,
            oracle_strength: OracleStrength::Medium,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: None,
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/lib".to_string(),
            imported: Some(owner_name.to_string()),
            local: owner_name.to_string(),
            namespace: false,
        }]
        .into(),
    }
}

pub(super) fn direct_test_with_assertion(
    test_name: &str,
    owner_name: &str,
    body_text: impl Into<String>,
    matcher: &str,
    argument_count: usize,
    oracle_kind: OracleKind,
    oracle_strength: OracleStrength,
) -> TypeScriptTest {
    TypeScriptTest {
        name: test_name.to_string(),
        local_name: test_name.to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: body_text.into(),
        assertions: vec![TypeScriptAssertion {
            matcher: matcher.to_string(),
            argument_count,
            line: 2,
            oracle_kind: oracle_kind.clone(),
            oracle_strength: oracle_strength.clone(),
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: None,
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Unknown,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/lib".to_string(),
            imported: Some(owner_name.to_string()),
            local: owner_name.to_string(),
            namespace: false,
        }]
        .into(),
    }
}

fn heuristic_name_test_for(owner_name: &str) -> TypeScriptTest {
    TypeScriptTest {
        name: format!("{owner_name} boundary"),
        local_name: format!("{owner_name} boundary"),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line: 1,
        // References the owner without a recognized call shape: a heuristic
        // link requires a reference (RIPR-SPEC-0027).
        reach_body_text: None,
        body_text: format!("const subject = {owner_name};\nexpect(90).toBe(90);"),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 1,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: None,
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    }
}

fn classify_weak_direct_line(line_text: &str) -> Result<Finding, String> {
    let owner = test_owner("applyDiscount", "src/lib.ts");
    let test = weak_direct_test_for("applyDiscount");
    classify_change(
        Path::new("src/lib.ts"),
        2,
        line_text,
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected TypeScript preview finding".to_string())
}

pub(super) fn missing_discriminator_values(finding: &Finding) -> Vec<String> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.clone())
        .collect()
}

fn bun_fact_kinds_for_source(source: &str) -> Vec<&'static str> {
    let tests = extract_tests(Path::new("test/js/web/fetch/blob.test.ts"), source);
    let mut kinds = tests
        .iter()
        .flat_map(bun_array_buffer_facts_for_test)
        .map(|fact| fact.kind.as_str())
        .collect::<Vec<_>>();
    kinds.sort();
    kinds.dedup();
    kinds
}

fn assert_static_limit(finding: &Finding, kind: StaticLimitKind, expected_text: &str) {
    assert_eq!(finding.static_limit_kind, Some(kind));
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains(expected_text)),
        "expected evidence containing {expected_text:?}, got {:?}",
        finding.evidence
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains(expected_text)),
        "expected missing text containing {expected_text:?}, got {:?}",
        finding.missing
    );
    let recommended = finding.recommended_next_step.as_deref().unwrap_or_default();
    assert!(
        recommended.contains(expected_text) && recommended.contains("Repair route:"),
        "expected limitation-oriented next step for {expected_text:?}, got {recommended:?}"
    );
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_evidence_contains(finding, "gap_state: static_limitation");
    assert_evidence_contains(
        finding,
        &format!("actionability_category: {}", kind.as_str()),
    );
    assert_evidence_contains(finding, "why_not_actionable: static limit");
}

fn assert_bun_fact(source: &str, expected: TypeScriptBunArrayBufferFactKind) {
    let kinds = bun_fact_kinds_for_source(source);
    assert!(
        kinds.contains(&expected.as_str()),
        "expected Bun ArrayBuffer fact {:?}, got {:?}",
        expected,
        kinds
    );
}

fn bun_bridge_hint_for_source_with_confidence(
    source: &str,
    confidence: TypeScriptBunBridgeConfidence,
) -> Option<TypeScriptBunBridgeHint> {
    let tests = extract_tests(Path::new(BUN_BLOB_ARRAY_BUFFER_TS_TEST_FILE), source);
    let facts = tests
        .iter()
        .flat_map(bun_array_buffer_facts_for_test)
        .collect::<Vec<_>>();
    let profile = TypeScriptBunBridgeProfile {
        confidence,
        ..BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE
    };
    bun_bridge_hint_for_profile(&facts, profile)
}

fn bun_bridge_hint_for_source(source: &str) -> Result<TypeScriptBunBridgeHint, String> {
    bun_bridge_hint_for_source_with_confidence(
        source,
        TypeScriptBunBridgeConfidence::ConfiguredHint,
    )
    .ok_or_else(|| "expected configured Bun bridge hint".to_string())
}

fn bun_cross_language_finding_for_source(source: &str) -> Result<Finding, String> {
    bun_cross_language_finding_for_source_with_confidence(
        source,
        TypeScriptBunBridgeConfidence::ConfiguredHint,
    )
}

fn bun_cross_language_finding_for_source_with_confidence(
    source: &str,
    confidence: TypeScriptBunBridgeConfidence,
) -> Result<Finding, String> {
    bun_cross_language_finding_for_source_with_profile_and_confidence(
        source,
        BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE,
        confidence,
        3420,
        "    if (array_buffer.shared || array_buffer.resizable) {",
    )
}

fn bun_cross_language_finding_for_source_with_profile_and_confidence(
    source: &str,
    profile: TypeScriptBunBridgeProfile,
    confidence: TypeScriptBunBridgeConfidence,
    rust_line: usize,
    line_text: &str,
) -> Result<Finding, String> {
    let tests = extract_tests(Path::new(profile.ts_test_file), source);
    let profile = TypeScriptBunBridgeProfile {
        confidence,
        ..profile
    };
    bun_cross_language_finding_for_changed_rust_line_with_profile(
        Path::new(profile.rust_file),
        rust_line,
        line_text,
        &tests,
        profile,
    )
    .ok_or_else(|| "expected Bun cross-language finding".to_string())
}

fn bun_markdown_bridge_hint_for_source(source: &str) -> Result<TypeScriptBunBridgeHint, String> {
    let tests = extract_tests(Path::new(BUN_MARKDOWN_RESIZABLE_TS_TEST_FILE), source);
    let facts = tests
        .iter()
        .flat_map(bun_array_buffer_facts_for_test)
        .collect::<Vec<_>>();
    bun_bridge_hint_for_profile(&facts, BUN_MARKDOWN_RESIZABLE_BRIDGE_PROFILE)
        .ok_or_else(|| "expected Bun markdown bridge hint".to_string())
}

fn bun_markdown_cross_language_finding_for_source(source: &str) -> Result<Finding, String> {
    let tests = extract_tests(Path::new(BUN_MARKDOWN_RESIZABLE_TS_TEST_FILE), source);
    bun_cross_language_finding_for_changed_rust_line_with_profile(
        Path::new(BUN_MARKDOWN_RESIZABLE_RUST_FILE),
        60,
        "    if self.0.resizable && !self.0.shared {",
        &tests,
        BUN_MARKDOWN_RESIZABLE_BRIDGE_PROFILE,
    )
    .ok_or_else(|| "expected Bun markdown cross-language finding".to_string())
}

fn assert_evidence_contains(finding: &Finding, expected_text: &str) {
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains(expected_text)),
        "expected evidence containing {expected_text:?}, got {:?}",
        finding.evidence
    );
}

fn assert_evidence_lacks(finding: &Finding, unexpected_text: &str) {
    assert!(
        finding
            .evidence
            .iter()
            .all(|line| !line.contains(unexpected_text)),
        "unexpected evidence containing {unexpected_text:?}, got {:?}",
        finding.evidence
    );
}

#[test]
fn extract_tests_classifies_bun_blob_shared_and_resizable_discriminators() {
    let source = r#"
test("blob copies shared and resizable buffers", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  growable.resize(6);
  const view = new Uint8Array(growable);
  const blob = new Blob([view, new Uint8Array(shared)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0, 0, 0]);
});
"#;
    let kinds = bun_fact_kinds_for_source(source);

    assert_eq!(
        kinds,
        vec![
            "array_buffer_resize",
            "array_buffer_view",
            "blob_array_buffer_observer",
            "resizable_array_buffer",
            "shared_array_buffer",
            "stable_byte_copy_oracle",
            "view_backed_blob_input",
        ]
    );
}

#[test]
fn extract_tests_marks_max_byte_length_without_blob_observer_as_mention_only() {
    let source = r#"
test("records growable allocation shape", () => {
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  expect(growable.byteLength).toBe(4);
});
"#;
    let kinds = bun_fact_kinds_for_source(source);

    assert!(kinds.contains(&"resizable_array_buffer"));
    assert!(kinds.contains(&"max_byte_length_mention_only"));
    assert!(!kinds.contains(&"view_backed_blob_input"));
    assert!(!kinds.contains(&"stable_byte_copy_oracle"));
}

#[test]
fn extract_tests_does_not_credit_blob_without_parts_array_as_view_backed() {
    let source = r#"
test("unrelated view and scalar blob", () => {
  const view = new Uint8Array(4);
  const blob = new Blob("not a parts array");
  expect(view.byteLength).toBe(4);
  expect(blob).toBeDefined();
});
"#;
    let kinds = bun_fact_kinds_for_source(source);

    assert!(kinds.contains(&"array_buffer_view"));
    assert!(!kinds.contains(&"view_backed_blob_input"));
}

#[test]
fn extract_tests_ignores_bun_array_buffer_comment_and_string_mentions() {
    let source = r#"
test("mentions new SharedArrayBuffer( in the title", () => {
  // new ArrayBuffer(4, { maxByteLength: 8 })
  const note = "new Blob([new Uint8Array(await blob.arrayBuffer())])";
  expect(note).toBe("new Blob([new Uint8Array(await blob.arrayBuffer())])");
});
"#;

    assert!(bun_fact_kinds_for_source(source).is_empty());
}

#[test]
fn extract_tests_recognizes_text_blob_stable_oracle() {
    let source = r#"
test("blob text is stable", async () => {
  const view = new Uint8Array(new ArrayBuffer(4, { maxByteLength: 8 }));
  const blob = new Blob([view]);
  expect(await blob.text()).toBe("\0\0\0\0");
});
"#;

    assert_bun_fact(
        source,
        TypeScriptBunArrayBufferFactKind::StableByteCopyOracle,
    );
    assert_bun_fact(
        source,
        TypeScriptBunArrayBufferFactKind::ViewBackedBlobInput,
    );
    assert!(!bun_fact_kinds_for_source(source).contains(&"max_byte_length_mention_only"));
}

#[test]
fn extract_tests_marks_blob_byte_smoke_assertion_as_weak_oracle() {
    let source = r#"
test("blob byte smoke is not stable", async () => {
  const view = new Uint8Array(new ArrayBuffer(4, { maxByteLength: 8 }));
  const blob = new Blob([view]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect(copied).toBeDefined();
});
"#;
    let kinds = bun_fact_kinds_for_source(source);

    assert!(kinds.contains(&"weak_byte_smoke_oracle"));
    assert!(!kinds.contains(&"stable_byte_copy_oracle"));
}

#[test]
fn extract_tests_marks_blob_byte_snapshot_assertion_as_weak_oracle() {
    let source = r#"
test("blob byte snapshot is not stable", async () => {
  const view = new Uint8Array(new ArrayBuffer(4, { maxByteLength: 8 }));
  const blob = new Blob([view]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toMatchSnapshot();
});
"#;
    let kinds = bun_fact_kinds_for_source(source);

    assert!(kinds.contains(&"weak_byte_snapshot_oracle"));
    assert!(!kinds.contains(&"stable_byte_copy_oracle"));
}

#[test]
fn extract_tests_marks_blob_byte_read_without_assertion_as_mention_only() {
    let source = r#"
test("blob byte read alone is not an oracle", async () => {
  const view = new Uint8Array(new ArrayBuffer(4, { maxByteLength: 8 }));
  const blob = new Blob([view]);
  await blob.arrayBuffer();
});
"#;
    let kinds = bun_fact_kinds_for_source(source);

    assert!(kinds.contains(&"byte_oracle_mention_only"));
    assert!(!kinds.contains(&"stable_byte_copy_oracle"));
}

#[test]
fn bun_bridge_hint_classifies_shared_and_resizable_blob_observer() -> Result<(), String> {
    let source = r#"
test("blob copies shared and resizable buffers", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const view = new Uint8Array(growable);
  const blob = new Blob([view, new Uint8Array(shared)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;

    let hint = bun_bridge_hint_for_source(source)?;

    assert_eq!(
        hint.confidence,
        TypeScriptBunBridgeConfidence::ConfiguredHint
    );
    assert_eq!(hint.verdict, TypeScriptBunBridgeVerdict::TsDiscriminated);
    assert_eq!(hint.verdict.missing_discriminators(), &[] as &[&str]);
    assert_eq!(hint.rust_file, BUN_BLOB_ARRAY_BUFFER_RUST_FILE);
    assert_eq!(hint.rust_owner, BUN_BLOB_ARRAY_BUFFER_RUST_OWNER);
    Ok(())
}

#[test]
fn bun_bridge_hint_names_missing_resizable_discriminator() -> Result<(), String> {
    let source = r#"
test("blob copies shared buffers", async () => {
  const shared = new SharedArrayBuffer(4);
  const blob = new Blob([new Uint8Array(shared)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;

    let hint = bun_bridge_hint_for_source(source)?;

    assert_eq!(hint.verdict, TypeScriptBunBridgeVerdict::TsMissingResizable);
    assert_eq!(
        hint.verdict.missing_discriminators(),
        &["resizable_array_buffer"]
    );
    assert_eq!(
        hint.verdict.expected_action(),
        "route_cross_language_oracle_visibility_limitation"
    );
    assert_eq!(
        hint.suggested_test_file(),
        BUN_BLOB_ARRAY_BUFFER_TS_TEST_FILE
    );
    assert_eq!(
        hint.placement_reason().as_deref(),
        Some(
            "existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer"
        )
    );
    Ok(())
}

#[test]
fn bun_bridge_hint_names_missing_shared_discriminator() -> Result<(), String> {
    let source = r#"
test("blob copies resizable buffers", async () => {
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const view = new Uint8Array(growable);
  const blob = new Blob([view]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;

    let hint = bun_bridge_hint_for_source(source)?;

    assert_eq!(hint.verdict, TypeScriptBunBridgeVerdict::TsMissingShared);
    assert_eq!(
        hint.verdict.missing_discriminators(),
        &["shared_array_buffer"]
    );
    assert_eq!(
        hint.verdict.expected_action(),
        "route_cross_language_oracle_visibility_limitation"
    );
    assert_eq!(
        hint.suggested_test_file(),
        BUN_BLOB_ARRAY_BUFFER_TS_TEST_FILE
    );
    assert_eq!(
        hint.placement_reason().as_deref(),
        Some(
            "existing Blob + ArrayBuffer integration tests live there; missing discriminator is SharedArrayBuffer"
        )
    );
    Ok(())
}

#[test]
fn bun_bridge_hint_names_both_missing_boundary_discriminators() -> Result<(), String> {
    let source = r#"
test("blob copies scalar view buffers", async () => {
  const view = new Uint8Array(4);
  const blob = new Blob([view]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;

    let hint = bun_bridge_hint_for_source(source)?;

    assert_eq!(
        hint.verdict,
        TypeScriptBunBridgeVerdict::TsMissingSharedAndResizable
    );
    assert_eq!(
        hint.verdict.missing_discriminators(),
        &["shared_array_buffer", "resizable_array_buffer"]
    );
    assert_eq!(
        hint.verdict.expected_action(),
        "route_cross_language_oracle_visibility_limitation"
    );
    assert_eq!(
        hint.suggested_test_file(),
        BUN_BLOB_ARRAY_BUFFER_TS_TEST_FILE
    );
    assert_eq!(
        hint.placement_reason().as_deref(),
        Some(
            "existing Blob + ArrayBuffer integration tests live there; missing discriminators are SharedArrayBuffer and resizable ArrayBuffer"
        )
    );
    Ok(())
}

#[test]
fn bun_bridge_hint_does_not_credit_max_byte_length_mention_without_blob_observer()
-> Result<(), String> {
    let source = r#"
test("records growable allocation shape", () => {
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  expect(growable.byteLength).toBe(4);
});
"#;

    let hint = bun_bridge_hint_for_source(source)?;

    assert_eq!(
        hint.verdict,
        TypeScriptBunBridgeVerdict::TsMentionNotObserver
    );
    assert_eq!(
        hint.verdict.expected_action(),
        "do_not_credit_token_mention"
    );
    assert_eq!(hint.suggested_test_file(), "not_applicable");
    Ok(())
}

#[test]
fn bun_bridge_hint_routes_partial_blob_observer_as_missing_external_oracle() -> Result<(), String> {
    let source = r#"
test("blob records shared and growable inputs without byte oracle", () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)]);
  expect(blob.size).toBe(8);
});
"#;

    let hint = bun_bridge_hint_for_source(source)?;

    assert_eq!(
        hint.verdict,
        TypeScriptBunBridgeVerdict::TsMissingExternalOracle
    );
    assert_eq!(hint.verdict.missing_discriminators(), &[] as &[&str]);
    assert_eq!(
        hint.verdict.cross_language_state(),
        "rust_ungripped_ts_missing_external_oracle"
    );
    assert_eq!(
        hint.verdict.expected_action(),
        "route_cross_language_oracle_visibility_limitation"
    );
    Ok(())
}

#[test]
fn bun_bridge_hint_can_report_unknown_bridge_confidence() -> Result<(), String> {
    let source = r#"
test("blob copies shared and resizable buffers", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const view = new Uint8Array(growable);
  const blob = new Blob([view, new Uint8Array(shared)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;

    let hint =
        bun_bridge_hint_for_source_with_confidence(source, TypeScriptBunBridgeConfidence::Unknown)
            .ok_or_else(|| {
                "complete TS discriminators should produce bridge_unknown with an unknown profile"
                    .to_string()
            })?;

    assert_eq!(hint.confidence, TypeScriptBunBridgeConfidence::Unknown);
    assert_eq!(hint.verdict, TypeScriptBunBridgeVerdict::BridgeUnknown);
    assert_eq!(
        hint.verdict.expected_action(),
        "report_bridge_unknown_not_no_static_path"
    );
    Ok(())
}

#[test]
fn classify_change_projects_trusted_related_bun_array_buffer_facts_as_advisory_evidence()
-> Result<(), String> {
    let owner = test_owner("hydrateBlob", "src/blob.ts");
    let tests = extract_tests(
        Path::new("test/js/web/fetch/blob.test.ts"),
        r#"
import { hydrateBlob } from "../../../../src/blob";

test("Blob copies ArrayBuffer-backed bytes", async () => {
  const shared = new SharedArrayBuffer(4);
  const fixed = new ArrayBuffer(4);
  const view = new Uint8Array(fixed);
  const blob = new Blob([view, new Uint8Array(shared)]);
  hydrateBlob(blob);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    let finding = classify_change(
        Path::new("src/blob.ts"),
        2,
        "  return blob;",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected TypeScript preview finding".to_string())?;

    // RIPR-SPEC-0098: the assertion observes `[...copied]`, not the direct
    // return value of hydrateBlob, so observation_confirmed fails.
    // The finding is correctly downgraded to WeaklyExposed.
    assert!(
        matches!(
            finding.class,
            ExposureClass::Exposed | ExposureClass::WeaklyExposed
        ),
        "expected Exposed or WeaklyExposed for bun advisory test, got {:?}",
        finding.class
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_advisory_fact: shared_array_buffer",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_advisory_fact: view_backed_blob_input",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_advisory_fact: stable_byte_copy_oracle",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_hint: confidence=configured_hint",
    );
    assert_evidence_contains(&finding, "rust_owner=Blob::from_js_without_defer_gc");
    assert_evidence_contains(&finding, "rust_owner=copy_to_unshared");
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_verdict: ts_missing_resizable missing_discriminators=resizable_array_buffer action=route_cross_language_oracle_visibility_limitation",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_boundary: preview_advisory_only",
    );
    assert!(
        finding
            .evidence
            .iter()
            .all(|entry| !entry.contains("max_byte_length_mention_only")),
        "maxByteLength mention-only must not be emitted for a Blob stable-byte observer: {:?}",
        finding.evidence
    );
    let placement_evidence: Vec<_> = finding
        .evidence
        .iter()
        .filter(|entry| entry.starts_with("typescript_bun_ub_test_placement:"))
        .collect();
    assert_eq!(
        placement_evidence.len(),
        1,
        "expected Blob-only placement evidence"
    );
    assert!(
        placement_evidence[0].contains("missing discriminator is resizable ArrayBuffer"),
        "expected the sole placement record to belong to the Blob profile: {placement_evidence:?}"
    );
    Ok(())
}

#[test]
fn changed_rust_blob_boundary_projects_ts_discriminated_cross_language_grip() -> Result<(), String>
{
    let source = r#"
test("blob copies shared and resizable buffers", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;
    let finding = bun_cross_language_finding_for_source(source)?;

    assert!(matches!(finding.class, ExposureClass::Exposed));
    assert_eq!(finding.language, Some(DomainLanguageId::TypeScript));
    assert_eq!(finding.language_status, Some(LanguageStatus::Preview));
    assert_eq!(
        finding.probe.location.file,
        PathBuf::from("src/jsc/Blob.rs")
    );
    assert_eq!(
        finding.related_tests[0].file,
        PathBuf::from(BUN_BLOB_ARRAY_BUFFER_TS_TEST_FILE)
    );
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_discriminated",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_verdict: ts_discriminated missing_discriminators=none action=no_missing_bridge_discriminator",
    );
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=rust_seam;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=binding_edge;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=boundary_discriminator;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_callsite;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_oracle;");
    assert!(
        finding
            .evidence
            .iter()
            .all(|entry| !entry.starts_with("missing_graph_legs:")),
        "complete TS witness must not report missing graph legs: {:?}",
        finding.evidence
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("no new test suggested"))
    );
    Ok(())
}

#[test]
fn changed_rust_markdown_boundary_projects_ts_discriminated_cross_language_grip()
-> Result<(), String> {
    let source = r#"
test("markdown accepts a resizable ArrayBuffer", () => {
  const growable = new ArrayBuffer(16, { maxByteLength: 32 });
  const html = Bun.markdown(growable);
  expect(html).toBe("<p>hello</p>\n");
});
"#;
    let hint = bun_markdown_bridge_hint_for_source(source)?;
    assert_eq!(
        hint.profile_kind,
        TypeScriptBunBridgeProfileKind::MarkdownResizableArrayBuffer
    );
    assert_eq!(hint.verdict, TypeScriptBunBridgeVerdict::TsDiscriminated);
    assert_eq!(hint.suggested_test_file(), "not_applicable");

    let finding = bun_markdown_cross_language_finding_for_source(source)?;

    assert!(matches!(finding.class, ExposureClass::Exposed));
    assert_eq!(finding.language, Some(DomainLanguageId::TypeScript));
    assert_eq!(finding.language_status, Some(LanguageStatus::Preview));
    assert_eq!(
        finding.probe.location.file,
        PathBuf::from(BUN_MARKDOWN_RESIZABLE_RUST_FILE)
    );
    assert_eq!(
        finding.related_tests[0].file,
        PathBuf::from(BUN_MARKDOWN_RESIZABLE_TS_TEST_FILE)
    );
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_advisory_fact: resizable_array_buffer",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_advisory_fact: bun_markdown_callsite",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_advisory_fact: markdown_strong_oracle",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_discriminated",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_verdict: ts_discriminated missing_discriminators=none action=no_missing_bridge_discriminator suggested_test_file=not_applicable repair_packet_ready=false",
    );
    assert_evidence_contains(&finding, "gap_state: already_observed");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=rust_seam;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=binding_edge;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=boundary_discriminator;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_callsite;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_oracle;");
    assert!(
        finding
            .evidence
            .iter()
            .all(|entry| !entry.starts_with("missing_graph_legs:")),
        "complete Markdown TS witness must not report missing graph legs: {:?}",
        finding.evidence
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("no new test suggested"))
    );
    Ok(())
}

#[test]
fn changed_rust_markdown_cross_language_without_strong_oracle_stays_limitation()
-> Result<(), String> {
    let source = r#"
test("markdown smoke covers a resizable ArrayBuffer", () => {
  const growable = new ArrayBuffer(16, { maxByteLength: 32 });
  const html = Bun.markdown(growable);
  expect(html).toBeDefined();
});
"#;
    let finding = bun_markdown_cross_language_finding_for_source(source)?;

    assert!(matches!(finding.class, ExposureClass::StaticUnknown));
    assert_eq!(finding.stop_reasons, vec![StopReason::StaticProbeUnknown]);
    assert_evidence_contains(&finding, "gap_state: static_limitation");
    assert_evidence_contains(
        &finding,
        "actionability_category: cross_language_oracle_visibility_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "repair_route: analysis/cross-language-oracle-visibility",
    );
    assert_evidence_contains(
        &finding,
        "missing_graph_legs: external_oracle:markdown_strong_oracle",
    );
    assert_evidence_contains(
        &finding,
        "unlock_condition: Connect the partial Bun markdown evidence to a strong markdown output oracle",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_verdict: ts_missing_external_oracle missing_discriminators=none action=route_cross_language_oracle_visibility_limitation suggested_test_file=not_applicable repair_packet_ready=false",
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("before suggesting a test target"))
    );
    Ok(())
}

#[test]
fn changed_rust_markdown_cross_language_without_resizable_stays_targetless() -> Result<(), String> {
    let source = r##"
test("markdown string input has a strong oracle", () => {
  const html = Bun.markdown("# hello");
  expect(html).toBe("<h1>hello</h1>\n");
});
"##;
    let finding = bun_markdown_cross_language_finding_for_source(source)?;

    assert!(matches!(finding.class, ExposureClass::StaticUnknown));
    assert_eq!(finding.stop_reasons, vec![StopReason::StaticProbeUnknown]);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["resizable_array_buffer"]
    );
    assert_evidence_contains(&finding, "gap_state: static_limitation");
    assert_evidence_contains(
        &finding,
        "missing_graph_legs: boundary_discriminator:resizable_array_buffer",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_verdict: ts_missing_resizable missing_discriminators=resizable_array_buffer action=route_cross_language_oracle_visibility_limitation suggested_test_file=not_applicable repair_packet_ready=false",
    );
    assert!(
        finding
            .evidence
            .iter()
            .all(|entry| !entry.starts_with("typescript_bun_ub_test_placement:")),
        "MarkdownObject missing-discriminator limitation must not infer a TypeScript placement: {:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn changed_rust_blob_boundary_projects_missing_resizable_cross_language_grip() -> Result<(), String>
{
    let source = r#"
test("blob copies shared buffers", async () => {
  const shared = new SharedArrayBuffer(4);
  const blob = new Blob([new Uint8Array(shared)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;
    let finding = bun_cross_language_finding_for_source(source)?;

    assert!(matches!(finding.class, ExposureClass::StaticUnknown));
    assert_eq!(finding.stop_reasons, vec![StopReason::StaticProbeUnknown]);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["resizable_array_buffer"]
    );
    assert_evidence_contains(&finding, "gap_state: static_limitation");
    assert_evidence_contains(
        &finding,
        "actionability_category: cross_language_oracle_visibility_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "repair_route: analysis/cross-language-oracle-visibility",
    );
    assert_evidence_contains(
        &finding,
        "missing_graph_legs: boundary_discriminator:resizable_array_buffer",
    );
    assert_evidence_contains(
        &finding,
        "unlock_condition: add or inspect the missing external TypeScript discriminator(s) in test/js/web/fetch/blob.test.ts",
    );
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=rust_seam;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=binding_edge;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=boundary_discriminator;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_callsite;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_oracle;");
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_missing_discriminator",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_verdict: ts_missing_resizable missing_discriminators=resizable_array_buffer action=route_cross_language_oracle_visibility_limitation suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_test_placement: rank=1 suggested_test_file=test/js/web/fetch/blob.test.ts reason=\"existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer\"",
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains(
                "suggest the configured TypeScript observer file only as advisory placement"
            ))
    );
    Ok(())
}

#[test]
fn changed_rust_blob_boundary_with_unknown_bridge_stays_limitation() -> Result<(), String> {
    let source = r#"
test("blob copies shared and resizable buffers", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;
    let finding = bun_cross_language_finding_for_source_with_confidence(
        source,
        TypeScriptBunBridgeConfidence::Unknown,
    )?;

    assert!(matches!(finding.class, ExposureClass::StaticUnknown));
    assert_eq!(finding.stop_reasons, vec![StopReason::StaticProbeUnknown]);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_evidence_contains(&finding, "gap_state: static_limitation");
    assert_evidence_contains(
        &finding,
        "actionability_category: cross_language_oracle_visibility_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_hint: confidence=unknown",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_cross_language_grip: state=bridge_unknown",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_verdict: bridge_unknown missing_discriminators=none action=report_bridge_unknown_not_no_static_path suggested_test_file=not_applicable repair_packet_ready=false",
    );
    assert_evidence_contains(&finding, "missing_graph_legs: binding_or_ffi_edge");
    assert_evidence_contains(
        &finding,
        "unlock_condition: name the binding or FFI edge from the Rust seam to the external test",
    );
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=rust_seam;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=boundary_discriminator;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_callsite;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_oracle;");
    assert_evidence_lacks(&finding, "raw_evidence_ref: leg=binding_edge;");
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("analysis/cross-language-oracle-visibility"))
    );
    Ok(())
}

#[test]
fn changed_rust_copy_to_unshared_projects_configured_bridge_evidence() -> Result<(), String> {
    let source = r#"
test("blob copies shared and resizable buffers through copy path", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;
    let finding = bun_cross_language_finding_for_source_with_profile_and_confidence(
        source,
        BUN_ARRAY_BUFFER_COPY_TO_UNSHARED_BRIDGE_PROFILE,
        TypeScriptBunBridgeConfidence::ConfiguredHint,
        341,
        "pub fn copy_to_unshared(buffer: JSValue) -> JSValue {",
    )?;

    assert!(matches!(finding.class, ExposureClass::Exposed));
    assert_eq!(
        finding.probe.location.file,
        PathBuf::from(BUN_ARRAY_BUFFER_COPY_TO_UNSHARED_RUST_FILE)
    );
    assert_evidence_contains(&finding, "rust_owner=copy_to_unshared");
    assert_evidence_contains(
        &finding,
        "rust_file=src/jsc/array_buffer.rs rust_owner=copy_to_unshared",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_discriminated",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_verdict: ts_discriminated missing_discriminators=none action=no_missing_bridge_discriminator",
    );
    assert_evidence_contains(
        &finding,
        "raw_evidence_ref: leg=binding_edge;file=src/jsc/array_buffer.rs;line=341;kind=configured_bridge;",
    );
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_callsite;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_oracle;");
    assert!(
        finding
            .evidence
            .iter()
            .all(|entry| !entry.starts_with("missing_graph_legs:")),
        "configured copy_to_unshared bridge must not report missing graph legs: {:?}",
        finding.evidence
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("no new test suggested"))
    );
    Ok(())
}

#[test]
fn related_copy_to_unshared_test_emits_configured_bridge_hint() -> Result<(), String> {
    let source = r#"
test("blob copies shared and resizable buffers through copy path", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;
    let tests = extract_tests(Path::new(BUN_BLOB_ARRAY_BUFFER_TS_TEST_FILE), source);
    let facts = tests
        .iter()
        .flat_map(bun_array_buffer_facts_for_test)
        .collect::<Vec<_>>();

    let hints = collect_related_bun_bridge_hints(&facts);
    assert!(hints.iter().any(|hint| {
        hint.profile_kind == TypeScriptBunBridgeProfileKind::ArrayBufferCopyToUnshared
            && hint.rust_owner == BUN_ARRAY_BUFFER_COPY_TO_UNSHARED_RUST_OWNER
            && hint.ts_test_file == Path::new(BUN_BLOB_ARRAY_BUFFER_TS_TEST_FILE)
    }));
    Ok(())
}

#[test]
fn changed_rust_copy_to_unshared_unknown_bridge_stays_limitation() -> Result<(), String> {
    let source = r#"
test("blob copies shared and resizable buffers through copy path", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;
    let finding = bun_cross_language_finding_for_source_with_profile_and_confidence(
        source,
        BUN_ARRAY_BUFFER_COPY_TO_UNSHARED_BRIDGE_PROFILE,
        TypeScriptBunBridgeConfidence::Unknown,
        341,
        "pub fn copy_to_unshared(buffer: JSValue) -> JSValue {",
    )?;

    assert!(matches!(finding.class, ExposureClass::StaticUnknown));
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_hint: confidence=unknown rust_file=src/jsc/array_buffer.rs rust_owner=copy_to_unshared",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_cross_language_grip: state=bridge_unknown",
    );
    assert_evidence_contains(&finding, "missing_graph_legs: binding_or_ffi_edge");
    assert_evidence_lacks(&finding, "raw_evidence_ref: leg=binding_edge;");
    assert_evidence_contains(&finding, "suggested_test_file=not_applicable");
    Ok(())
}

#[test]
fn changed_rust_blob_boundary_keeps_max_byte_length_mention_out_of_grip() -> Result<(), String> {
    let source = r#"
test("mentions growable buffers without Blob observer", () => {
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  expect(growable.byteLength).toBe(4);
});
"#;
    let finding = bun_cross_language_finding_for_source(source)?;

    assert!(matches!(finding.class, ExposureClass::StaticUnknown));
    assert_eq!(finding.stop_reasons, vec![StopReason::StaticProbeUnknown]);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_cross_language_grip: state=ts_mention_not_observer",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_verdict: ts_mention_not_observer missing_discriminators=none action=do_not_credit_token_mention",
    );
    assert_evidence_contains(
        &finding,
        "missing_graph_legs: external_callsite:view_backed_blob_input, external_oracle:stable_byte_copy",
    );
    assert_evidence_contains(
        &finding,
        "unlock_condition: connect a Blob-backed external callsite and stable-byte oracle",
    );
    Ok(())
}

#[test]
fn changed_rust_blob_boundary_projects_partial_blob_observer_as_limitation() -> Result<(), String> {
    let source = r#"
test("blob records shared and growable inputs without byte oracle", () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const blob = new Blob([new Uint8Array(shared), new Uint8Array(growable)]);
  expect(blob.size).toBe(8);
});
"#;
    let finding = bun_cross_language_finding_for_source(source)?;

    assert!(matches!(finding.class, ExposureClass::StaticUnknown));
    assert_eq!(finding.stop_reasons, vec![StopReason::StaticProbeUnknown]);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_evidence_contains(&finding, "gap_state: static_limitation");
    assert_evidence_contains(
        &finding,
        "actionability_category: cross_language_oracle_visibility_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "repair_route: analysis/cross-language-oracle-visibility",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_missing_external_oracle",
    );
    assert_evidence_contains(
        &finding,
        "typescript_bun_ub_bridge_verdict: ts_missing_external_oracle missing_discriminators=none action=route_cross_language_oracle_visibility_limitation suggested_test_file=not_applicable repair_packet_ready=false",
    );
    assert_evidence_contains(
        &finding,
        "missing_graph_legs: external_oracle:stable_byte_copy",
    );
    assert_evidence_contains(
        &finding,
        "unlock_condition: Connect the partial Blob observer evidence to a stable byte oracle",
    );
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=rust_seam;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=binding_edge;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=boundary_discriminator;");
    assert_evidence_contains(&finding, "raw_evidence_ref: leg=external_callsite;");
    assert_evidence_lacks(&finding, "raw_evidence_ref: leg=external_oracle;");
    assert!(
        !finding
            .recommended_next_step
            .as_deref()
            .unwrap_or_default()
            .contains("no new test suggested")
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("analysis/cross-language-oracle-visibility"))
    );
    Ok(())
}

#[test]
fn accepts_ts_jsx_paths() {
    let adapter = TypeScriptAdapter;
    assert!(adapter.accepts_path(Path::new("src/index.ts")));
    assert!(adapter.accepts_path(Path::new("src/component.tsx")));
    assert!(adapter.accepts_path(Path::new("src/index.js")));
    assert!(adapter.accepts_path(Path::new("src/component.jsx")));
    // Modern ESM/CJS extensions route to this adapter as well.
    assert!(adapter.accepts_path(Path::new("src/module.mts")));
    assert!(adapter.accepts_path(Path::new("src/module.cts")));
    assert!(adapter.accepts_path(Path::new("src/module.mjs")));
    assert!(adapter.accepts_path(Path::new("src/module.cjs")));
    // `.d.ts` declaration files keep routing here via "ts" and stay accepted.
    assert!(adapter.accepts_path(Path::new("src/types.d.ts")));
    assert!(!adapter.accepts_path(Path::new("src/lib.rs")));
    assert!(!adapter.accepts_path(Path::new("scripts/run.py")));
    assert!(!adapter.accepts_path(Path::new("README.md")));
}

#[test]
fn esm_cjs_extensions_parse_with_module_correct_source_type() {
    // `.mts` is TypeScript ESM: type annotations must parse, `import` must
    // be legal module syntax. `.cts` is TypeScript CJS: `require` must parse.
    assert!(
        parse_error_reason(
            Path::new("src/cart.mts"),
            "export function f(x: number): number { return x; }\n"
        )
        .is_none(),
        ".mts source with type annotations must parse"
    );
    assert!(
        parse_error_reason(
            Path::new("src/tool.cts"),
            "const path = require('node:path');\n"
        )
        .is_none(),
        ".cts source with require must parse"
    );
    assert!(
        parse_error_reason(Path::new("src/tool.mjs"), "export const value = 1;\n").is_none(),
        ".mjs source must parse"
    );
    assert!(
        parse_error_reason(Path::new("src/tool.cjs"), "module.exports = 1;\n").is_none(),
        ".cjs source with module.exports must parse"
    );
    // And each routed extension still surfaces parser errors instead of
    // silently dropping the file.
    assert!(
        parse_error_reason(
            Path::new("src/cart.mts"),
            "this is not :: valid +++ typescript"
        )
        .is_some(),
        ".mts parse errors must be reported, not swallowed"
    );
}

#[test]
fn extract_owners_returns_empty_when_source_does_not_parse() {
    let owners = extract_owners(
        Path::new("src/index.ts"),
        "this is not :: valid +++ typescript",
    );
    assert!(owners.is_empty());
}

#[test]
fn parse_error_reason_reports_parser_errors() {
    let reason = parse_error_reason(
        Path::new("src/index.ts"),
        "this is not :: valid +++ typescript",
    );
    assert!(reason.is_some());
    let reason = reason.unwrap_or_default();
    assert!(reason.contains("parser error"));
}

#[test]
fn parse_error_reason_includes_first_parser_message() {
    // The reason must carry the first oxc message, not just a bare count,
    // so the limitation is actionable.
    let reason = parse_error_reason(Path::new("src/index.ts"), "const x = ;").unwrap_or_default();
    assert!(
        reason.starts_with("1 parser error(s): "),
        "reason must include the first parser message: {reason}"
    );
    let message = reason.trim_start_matches("1 parser error(s): ");
    assert!(!message.is_empty(), "parser message must be non-empty");
}

#[test]
fn unsupported_syntax_finding_is_preview_static_unknown() {
    let limit = TypeScriptParseLimit {
        file: PathBuf::from("src/index.ts"),
        reason: "1 parser error(s)".to_string(),
    };
    let finding =
        unsupported_syntax_finding(Path::new("src/index.ts"), 3, "  const value = ;", &limit);

    assert!(matches!(finding.class, ExposureClass::StaticUnknown));
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::UnsupportedSyntax)
    );
    assert_eq!(finding.language, Some(DomainLanguageId::TypeScript));
    assert_eq!(finding.language_status, Some(LanguageStatus::Preview));
    assert_eq!(finding.stop_reasons, vec![StopReason::StaticProbeUnknown]);
    assert_evidence_contains(
        &finding,
        "evidence_needed_to_promote: resolve the named static limit and re-run TypeScript preview evidence extraction",
    );
}

#[test]
fn is_test_file_matches_test_and_spec_suffixes() {
    assert!(is_test_file(Path::new("tests/lib.test.ts")));
    assert!(is_test_file(Path::new("src/Header.spec.tsx")));
    assert!(is_test_file(Path::new("legacy.test.js")));
    // Modern ESM/CJS extensions follow the same suffix conventions.
    assert!(is_test_file(Path::new("tests/lib.test.mts")));
    assert!(is_test_file(Path::new("tests/lib.spec.mjs")));
    assert!(is_test_file(Path::new("tests/lib.test.cjs")));
    assert!(!is_test_file(Path::new("src/lib.ts")));
    assert!(!is_test_file(Path::new("src/lib.mts")));
    assert!(!is_test_file(Path::new("README.md")));
}

#[test]
fn is_test_file_matches_test_directory_convention() {
    // AVA / Mocha / node:test: feature-named source under test/ or tests/.
    assert!(is_test_file(Path::new("test/body-size.ts")));
    assert!(is_test_file(Path::new("tests/utils.ts")));
    assert!(is_test_file(Path::new("src/__tests__/Header.tsx")));
    assert!(is_test_file(Path::new("packages/core/test/index.jsx")));
    // Component match, not substring — these are NOT tests.
    assert!(!is_test_file(Path::new("src/latest/feature.ts")));
    assert!(!is_test_file(Path::new("test-utils/helper.ts")));
    assert!(!is_test_file(Path::new("src/contest.ts")));
    // Non-TS/JS files under test/ are not source test files.
    assert!(!is_test_file(Path::new("test/fixtures/data.json")));
}

#[test]
fn line_for_offset_counts_newlines() {
    let source = "line1\nline2\nline3\n";
    assert_eq!(line_for_offset(source, 0), 1);
    assert_eq!(line_for_offset(source, 5), 1);
    assert_eq!(line_for_offset(source, 6), 2);
    assert_eq!(line_for_offset(source, 12), 3);
}

#[test]
fn normalized_path_strips_dot_prefix_and_normalizes_separators() {
    assert_eq!(normalized_path(Path::new(r".\src\b.ts")), "src/b.ts");
}

#[test]
fn normalized_path_eq_matches_plain_paths() {
    // gemini-code-assist review on #10283: assert the allocating and
    // alloc-free forms on the SAME corpus so the two cannot drift apart
    // (normalized_path_eq must be exactly normalized_path(path) == n).
    for (path, expected) in [
        ("src/a/b.ts", "src/a/b.ts"),
        ("./src/a.ts", "src/a.ts"),
        ("././x.ts", "x.ts"),
    ] {
        assert!(normalized_path_eq(Path::new(path), expected), "{path:?}");
        assert_eq!(normalized_path(Path::new(path)), expected, "{path:?}");
    }
    assert!(!normalized_path_eq(Path::new("src/a.ts"), "src/b.ts"));
    assert!(!normalized_path_eq(Path::new("src/a.ts"), "other/a.ts"));
}

#[test]
fn normalized_path_eq_agrees_with_normalized_path_on_backslash_spellings() {
    // #10024: a literal backslash-spelled path collides with the
    // forward-slash spelling under normalized_path; the eq helper must keep
    // recognizing it through the allocating slow path.
    for (path, expected) in [
        (r"src\a\b.ts", "src/a/b.ts"),
        (r".\src\b.ts", "src/b.ts"),
        (r"src/a\b.ts", "src/a/b.ts"),
    ] {
        assert!(
            normalized_path_eq(Path::new(path), expected),
            "{path:?} must equal {expected:?}"
        );
        assert_eq!(normalized_path(Path::new(path)), expected);
    }
    assert!(!normalized_path_eq(Path::new(r"src\a\b.ts"), "src/a/c.ts"));
}

#[test]
fn extract_owners_recognizes_function_declaration() {
    let owners = extract_owners(
        Path::new("src/lib.ts"),
        "function applyDiscount(amount: number): number {\n    return amount;\n}\n",
    );
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].name, "applyDiscount");
    assert_eq!(owners[0].start_line, 1);
    assert_eq!(owners[0].owner_kind, OwnerKind::Function);
}

#[test]
fn extract_owners_recognizes_exported_function() {
    let owners = extract_owners(
        Path::new("src/lib.ts"),
        "export function publicHelper(): void {}\n",
    );
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].name, "publicHelper");
    assert_eq!(owners[0].owner_kind, OwnerKind::Function);
}

#[test]
fn extract_owners_recognizes_arrow_const_and_module_initializer() {
    let owners = extract_owners(
        Path::new("src/lib.ts"),
        r#"const formatPrice = (amount: number) => {
    return amount.toFixed(2);
};
const defaultRate = 0.08;
"#,
    );
    assert_eq!(owners.len(), 2);
    assert_eq!(owners[0].name, "formatPrice");
    assert_eq!(owners[0].owner_kind, OwnerKind::ArrowFunction);
    assert_eq!(owners[0].start_line, 1);
    assert_eq!(owners[0].end_line, 3);
    assert_eq!(owners[1].name, "defaultRate");
    assert_eq!(owners[1].owner_kind, OwnerKind::ModuleFunction);
    assert_eq!(owners[1].start_line, 4);
}

#[test]
fn extract_owners_recognizes_class_methods() {
    let owners = extract_owners(
        Path::new("src/cart.ts"),
        r#"class Cart {
    total() {
        return 1;
    }
    static build() {
        return new Cart();
    }
}
"#,
    );
    assert_eq!(owners.len(), 2);
    assert_eq!(owners[0].name, "total");
    assert_eq!(owners[0].owner_kind, OwnerKind::Method);
    assert_eq!(owners[0].start_line, 2);
    assert_eq!(owners[1].name, "build");
    assert_eq!(owners[1].owner_kind, OwnerKind::ClassMethod);
    assert_eq!(owners[1].start_line, 5);
}

#[test]
fn extract_owners_recognizes_default_function_and_class_methods() {
    let function_owners = extract_owners(
        Path::new("src/defaults.ts"),
        r#"export default function calculate(value: number) {
    return value + 1;
}
"#,
    );
    let class_owners = extract_owners(
        Path::new("src/default-class.ts"),
        r#"
export default class Formatter {
    render() {
        return "ok";
    }
}
"#,
    );
    assert_eq!(function_owners.len(), 1);
    assert_eq!(function_owners[0].name, "calculate");
    assert_eq!(function_owners[0].owner_kind, OwnerKind::Function);
    assert_eq!(class_owners.len(), 1);
    assert_eq!(class_owners[0].name, "render");
    assert_eq!(class_owners[0].owner_kind, OwnerKind::Method);
}

#[test]
fn extract_owners_recognizes_reactish_function_and_arrow_components() {
    let owners = extract_owners(
        Path::new("src/card.tsx"),
        r#"export function PriceTag() {
    return <span>price</span>;
}
const InlinePrice = () => (
    <span>price</span>
);
"#,
    );
    assert_eq!(owners.len(), 2);
    assert_eq!(owners[0].name, "PriceTag");
    assert_eq!(owners[0].owner_kind, OwnerKind::Component);
    assert_eq!(owners[1].name, "InlinePrice");
    assert_eq!(owners[1].owner_kind, OwnerKind::Component);
}

#[test]
fn extract_owners_does_not_create_owner_from_comments_or_strings() {
    let owners = extract_owners(
        Path::new("src/docs.ts"),
        r#"// function fakeOwner() {}
"function stringOwner() {}";
"#,
    );
    assert!(owners.is_empty());
}

#[test]
fn extract_tests_recognizes_test_and_it_blocks() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("alpha", () => { expect(applyDiscount(50, 100)).toBe(50); });
it("beta", () => { expect(otherHelper()).toBe(true); });
"#,
    );
    assert_eq!(tests.len(), 2);
    assert_eq!(tests[0].name, "alpha");
    assert_eq!(tests[1].name, "beta");
    assert!(tests[0].body_text.contains("applyDiscount(50, 100)"));
}

#[test]
fn find_related_tests_matches_by_call_name() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = vec![
        TypeScriptTest {
            name: "alpha".to_string(),
            local_name: "alpha".to_string(),
            describe_names: Vec::new(),
            file: PathBuf::from("tests/lib.test.ts"),
            line: 1,
            reach_body_text: None,
            body_text: r#"test("alpha", () => { expect(applyDiscount(50, 100)).toBe(50); });"#
                .to_string(),
            assertions: Vec::new(),
            type_only_import_locals: Default::default(),
            mocks_in_file: Default::default(),
            unstable_member_roots_in_file: Default::default(),
            stable_static_class_imports: Default::default(),
            scope_bindings: Default::default(),
            identity_helpers_in_file: Default::default(),
            default_member_only_locals_in_file: Default::default(),
            barrel_namespace_members_in_file: Default::default(),
            barrel_reached_modules_in_file: Default::default(),
            written_locals_in_file: Default::default(),
            member_replacements_in_file: Default::default(),
            function_replacements_in_file: Default::default(),
            dynamic_load_specifiers_in_file: Default::default(),
            mock_factories_in_file: Default::default(),
            mock_spread_sources_in_file: Default::default(),
            assertion_admission: TypeScriptAssertionAdmission::Unresolved,
            conditional_registration: None,
            factory_call_line: None,
            setup_hook_bodies: Vec::new(),
            imports_in_file: Default::default(),
        },
        TypeScriptTest {
            name: "unrelated".to_string(),
            local_name: "unrelated".to_string(),
            describe_names: Vec::new(),
            file: PathBuf::from("tests/other.test.ts"),
            line: 1,
            reach_body_text: None,
            body_text: r#"test("unrelated", () => { expect(otherHelper()).toBe(true); });"#
                .to_string(),
            assertions: Vec::new(),
            type_only_import_locals: Default::default(),
            mocks_in_file: Default::default(),
            unstable_member_roots_in_file: Default::default(),
            stable_static_class_imports: Default::default(),
            scope_bindings: Default::default(),
            identity_helpers_in_file: Default::default(),
            default_member_only_locals_in_file: Default::default(),
            barrel_namespace_members_in_file: Default::default(),
            barrel_reached_modules_in_file: Default::default(),
            written_locals_in_file: Default::default(),
            member_replacements_in_file: Default::default(),
            function_replacements_in_file: Default::default(),
            dynamic_load_specifiers_in_file: Default::default(),
            mock_factories_in_file: Default::default(),
            mock_spread_sources_in_file: Default::default(),
            assertion_admission: TypeScriptAssertionAdmission::Unresolved,
            conditional_registration: None,
            factory_call_line: None,
            setup_hook_bodies: Vec::new(),
            imports_in_file: Default::default(),
        },
    ];
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].name, "alpha");
}

#[test]
fn find_related_tests_ignores_object_method_calls_for_function_owners() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = vec![TypeScriptTest {
        name: "method call on another object".to_string(),
        local_name: "method call on another object".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/cart.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "expect(order.applyDiscount(50)).toBe(40);".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    }];

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn find_related_tests_matches_bounded_method_receiver_calls() {
    let owner = TypeScriptOwner {
        name: "total".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 5,
        end_line: 8,
        owner_kind: OwnerKind::Method,
        class_name: Some("Cart".to_string()),
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { Cart as Subject } from "../src/owners";

test("cart total observes receiver", () => {
    const cart = new Subject();
    expect(cart.total()).toBe(1);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ReceiverOwnerCall
    );
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].name, "cart total observes receiver");
    assert_eq!(related[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(related[0].oracle_strength, OracleStrength::Strong);
}

#[test]
fn find_related_tests_keeps_factory_receiver_calls_unrelated_for_method_owners() {
    let owner = TypeScriptOwner {
        name: "total".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 5,
        end_line: 8,
        owner_kind: OwnerKind::Method,
        class_name: Some("Cart".to_string()),
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { Cart } from "../src/owners";

test("cart total through factory stays ambiguous", () => {
    const cart = makeCart();
    expect(cart.total()).toBe(1);
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn find_related_tests_keeps_dynamic_method_receiver_calls_unrelated() {
    let owner = TypeScriptOwner {
        name: "total".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 5,
        end_line: 8,
        owner_kind: OwnerKind::Method,
        class_name: Some("Cart".to_string()),
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { Cart } from "../src/owners";

test("cart total through dynamic method stays ambiguous", () => {
    const cart = new Cart();
    const method = "total";
    expect(cart[method]()).toBe(1);
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn find_related_tests_relates_inline_and_one_line_constructed_receivers() {
    let owner = TypeScriptOwner {
        name: "total".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 5,
        end_line: 8,
        owner_kind: OwnerKind::Method,
        class_name: Some("Cart".to_string()),
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let cases = [
        (
            "import { Cart } from \"../src/owners\";\ntest(\"a\", () => {\n  expect(new Cart().total()).toBe(1);\n});\n",
            true,
        ),
        (
            "import { Cart } from \"../src/owners\";\ntest(\"a\", () => { const c = new Cart(); expect(c.total()).toBe(1); });\n",
            true,
        ),
        // Same class name from an unrelated module.
        (
            "import { Cart } from \"../src/other\";\ntest(\"a\", () => {\n  expect(new Cart().total()).toBe(1);\n});\n",
            false,
        ),
        // The owner's module is mocked.
        (
            "import { Cart } from \"../src/owners\";\nvi.mock(\"../src/owners\");\ntest(\"a\", () => {\n  expect(new Cart().total()).toBe(1);\n});\n",
            false,
        ),
        // A different method, and a commented-out call.
        (
            "import { Cart } from \"../src/owners\";\ntest(\"a\", () => {\n  expect(new Cart().count()).toBe(1);\n});\n",
            false,
        ),
        (
            "import { Cart } from \"../src/owners\";\ntest(\"a\", () => {\n  setup(); // new Cart().total()\n});\n",
            false,
        ),
    ];
    for (source, expected) in cases {
        let tests = extract_tests(Path::new("tests/owners.test.ts"), source);
        let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);
        assert_eq!(!related.is_empty(), expected, "{source}");
    }
}

#[test]
fn find_related_tests_keeps_mocked_method_receiver_calls_unrelated() {
    let owner = TypeScriptOwner {
        name: "total".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 5,
        end_line: 8,
        owner_kind: OwnerKind::Method,
        class_name: Some("Cart".to_string()),
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { Cart } from "../src/owners";

vi.mock("../src/owners");

test("mocked cart total stays ambiguous", () => {
    const cart = new Cart();
    expect(cart.total()).toBe(1);
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn find_related_tests_keeps_mocked_function_owner_call_at_proximity() {
    // issue #2269: a test that mocks the changed Function owner's OWN module
    // must NOT be credited `DirectOwnerCall` — the owner call executes the
    // mock, not the changed code. Only the advisory same-file-stem proximity
    // heuristic may link the test.
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { applyDiscount } from "../src/owners";

vi.mock("../src/owners");

test("mocked applyDiscount stays ambiguous", () => {
    const result = applyDiscount(100, 100);
    expect(result).toBe(90);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );

    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.relation.is_uncertain()),
        "mocked owner module must not credit any oracle-using relation: {candidates:?}"
    );
    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::SameFileProximity
    );
}

#[test]
fn find_related_tests_keeps_mocked_arrow_function_owner_call_at_proximity() {
    // issue #2269 (ArrowFunction arm): the owner-module mock guard must cover
    // both Function and ArrowFunction owner kinds — an arrow-function owner
    // call under its own module's mock executes the mock, not the changed
    // code, so only the advisory proximity heuristic may link the test.
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::ArrowFunction,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { applyDiscount } from "../src/owners";

vi.mock("../src/owners");

test("mocked arrow applyDiscount stays ambiguous", () => {
    const result = applyDiscount(100, 100);
    expect(result).toBe(90);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );

    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.relation.is_uncertain()),
        "mocked owner module must not credit any oracle-using relation: {candidates:?}"
    );
    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::SameFileProximity
    );
}

#[test]
fn find_related_tests_keeps_mocked_namespace_import_owner_call_at_proximity() {
    // issue #2269 (ImportedOwnerCall arm): the #2269 guard sits above BOTH the
    // `DirectOwnerCall` and the `ImportedOwnerCall` arms in
    // `owner_call_relation`. A namespace-import member call
    // (`discount.applyDiscount(...)`) cannot hit `DirectOwnerCall` (the `.`
    // receiver breaks the call boundary) and would credit `ImportedOwnerCall`
    // (`uses_oracle`) if unguarded — see the unmocked positive control
    // `find_related_tests_namespace_import_unchanged_imported_owner_call`.
    // Under an owner-module mock it must fall back to the advisory
    // same-file-stem proximity link only.
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import * as discount from "../src/owners";

jest.mock("../src/owners");

test("mocked namespace applyDiscount stays ambiguous", () => {
    const result = discount.applyDiscount(100, 100);
    expect(result).toBe(90);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );

    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.relation.is_uncertain()),
        "mocked owner module must not credit any oracle-using relation: {candidates:?}"
    );
    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::SameFileProximity
    );
}

#[test]
fn find_related_tests_credits_unmocked_function_owner_call() {
    // Positive control for the #2269 guard: the same scenario WITHOUT the
    // owner-module mock keeps the `DirectOwnerCall` credit.
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { applyDiscount } from "../src/owners";

test("unmocked applyDiscount observes the owner", () => {
    const result = applyDiscount(100, 100);
    expect(result).toBe(90);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );

    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::DirectOwnerCall
    );
}

#[test]
fn classify_change_stays_weakly_exposed_when_test_mocks_owner_module() -> Result<(), String> {
    // issue #2269: mocked owner module + strong exact-value oracle must not
    // classify `exposed`; the `mocked_module` static limit stays disclosed.
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"import { applyDiscount } from "../src/lib";

jest.mock("../src/lib");

test("mocked applyDiscount stays ambiguous", () => {
    const result = applyDiscount(100, 100);
    expect(result).toBe(90);
});
"#,
    );
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding for the changed line".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "expected weakly_exposed, got {:?}",
        finding.class
    );
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MockedModule)
    );
    // Fail-closed actionability contract (review round, #2269): the
    // classify-level `Finding` carries no `repair_packet_ready` field — the
    // preview actionability evidence is the surface the struct does carry.
    // Pin the static-limitation gap and the absence of any packet credit; the
    // output-layer `repair packet ready: false` is pinned by the
    // `typescript_adversarial_owner_module_mock` golden and the corpus gate's
    // `must_not_emit_repair_packet` assertion.
    assert_evidence_contains(&finding, "gap_state: static_limitation");
    assert_evidence_contains(&finding, "actionability_category: mocked_module");
    assert_evidence_contains(
        &finding,
        "why_not_actionable: static limit `mocked_module` prevents bounded TypeScript repair guidance",
    );
    assert_evidence_lacks(&finding, "repair_packet_ready: true");
    Ok(())
}

#[test]
fn find_related_tests_matches_bounded_class_method_calls() {
    let owner = TypeScriptOwner {
        name: "build".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 10,
        end_line: 12,
        owner_kind: OwnerKind::ClassMethod,
        class_name: Some("Cart".to_string()),
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { Cart as Subject } from "../src/owners";

test("static build observes class method", () => {
    expect(Subject.build()).toBeDefined();
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ClassMethodCall
    );
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].name, "static build observes class method");
    assert_eq!(related[0].oracle_kind, OracleKind::SmokeOnly);
    assert_eq!(related[0].oracle_strength, OracleStrength::Smoke);
}

#[test]
fn find_related_tests_keeps_shadowed_class_method_calls_unrelated() {
    let owner = TypeScriptOwner {
        name: "build".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 10,
        end_line: 12,
        owner_kind: OwnerKind::ClassMethod,
        class_name: Some("Cart".to_string()),
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { Cart } from "../src/owners";

test("shadowed static build stays ambiguous", () => {
    const Cart = { build: () => "shadow" };
    expect(Cart.build()).toBe("shadow");
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn find_related_tests_matches_same_file_class_method_calls() {
    let owner = TypeScriptOwner {
        name: "build".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 10,
        end_line: 12,
        owner_kind: OwnerKind::ClassMethod,
        class_name: Some("Cart".to_string()),
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("src/owners.ts"),
        r#"test("same file static build observes class method", () => {
    expect(Cart.build()).toBeDefined();
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ClassMethodCall
    );
    assert_eq!(related.len(), 1);
    assert_eq!(
        related[0].name,
        "same file static build observes class method"
    );
}

#[test]
fn find_related_tests_keeps_namespace_class_method_calls_unrelated() {
    let owner = TypeScriptOwner {
        name: "build".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 10,
        end_line: 12,
        owner_kind: OwnerKind::ClassMethod,
        class_name: Some("Cart".to_string()),
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import * as Owners from "../src/owners";

test("namespace static build stays ambiguous", () => {
    expect(Owners.Cart.build()).toBeDefined();
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn find_related_tests_keeps_mocked_class_method_calls_unrelated() {
    let owner = TypeScriptOwner {
        name: "build".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 10,
        end_line: 12,
        owner_kind: OwnerKind::ClassMethod,
        class_name: Some("Cart".to_string()),
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { Cart } from "../src/owners";

vi.mock("../src/owners");

test("mocked static build stays ambiguous", () => {
    expect(Cart.build()).toBeDefined();
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn find_related_tests_requires_class_name_for_class_method_calls() {
    let owner = TypeScriptOwner {
        name: "build".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 10,
        end_line: 12,
        owner_kind: OwnerKind::ClassMethod,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { Cart } from "../src/owners";

test("unknown class static build stays ambiguous", () => {
    expect(Cart.build()).toBeDefined();
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn find_related_tests_matches_module_initializer_named_import_observer() {
    let owner = TypeScriptOwner {
        name: "DEFAULT_RATE".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 15,
        end_line: 15,
        owner_kind: OwnerKind::ModuleFunction,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { DEFAULT_RATE as rate } from "../src/owners";

test("rate value observes initializer", () => {
    expect(rate).toBe(0.09);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ModuleValueReference
    );
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].name, "rate value observes initializer");
    assert_eq!(related[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(related[0].oracle_strength, OracleStrength::Strong);
}

#[test]
fn find_related_tests_matches_module_initializer_namespace_observer() {
    let owner = TypeScriptOwner {
        name: "DEFAULT_RATE".to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 15,
        end_line: 15,
        owner_kind: OwnerKind::ModuleFunction,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import * as owners from "../src/owners";

test("rate value observes namespace initializer", () => {
    expect(owners.DEFAULT_RATE).toBe(0.09);
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].name, "rate value observes namespace initializer");
    assert_eq!(related[0].oracle_kind, OracleKind::ExactValue);
}

fn module_value_owner(name: &str) -> TypeScriptOwner {
    TypeScriptOwner {
        name: name.to_string(),
        file: PathBuf::from("src/owners.ts"),
        start_line: 15,
        end_line: 15,
        owner_kind: OwnerKind::ModuleFunction,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    }
}

#[test]
fn find_related_tests_keeps_module_initializer_shadow_and_string_references_unrelated() {
    let owner = module_value_owner("DEFAULT_RATE");
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { DEFAULT_RATE } from "../src/owners";

test("shadowed rate stays ambiguous", () => {
    const DEFAULT_RATE = 0.1;
    expect(DEFAULT_RATE).toBe(0.1);
});

test("string mention stays ambiguous", () => {
    expect("DEFAULT_RATE").toBe("DEFAULT_RATE");
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

/// #8568: an imported module value used as a plain value (an argument, an
/// array element) outside `expect(IMPORTED)` relates the test, but only
/// through the uncertain `ModuleValueUse` relation, which lends no oracle.
#[test]
fn find_related_tests_relates_imported_module_value_used_as_a_value_without_oracle_credit() {
    let owner = module_value_owner("stop");
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { run, stop } from "../src/owners";
import { stop as halt } from "../src/owners";

test("argument use", () => {
    expect(run([1, stop, 3])).toEqual([1]);
});

test("derived use", () => {
    const actual = stop;
    expect(actual).toBe(stop);
});

test("aliased use", () => {
    expect(run([halt])).toEqual([]);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );

    assert_eq!(candidates.len(), 3);
    for candidate in &candidates {
        assert_eq!(candidate.relation, TypeScriptRelationKind::ModuleValueUse);
        assert!(!candidate.relation.uses_oracle());
        assert!(candidate.relation.is_uncertain());
    }
}

#[test]
fn find_related_tests_module_value_use_negative_controls_stay_unrelated() {
    let owner = module_value_owner("stop");
    let tests = extract_tests(
        Path::new("tests/owners.test.ts"),
        r#"import { run, stop } from "../src/owners";

test("unused import", () => {
    expect(run([1, 2])).toEqual([1, 2]);
});

test("shadowed local", () => {
    const stop = Symbol("other");
    expect(run([stop])).toEqual([stop]);
});

test("comment and string mention only", () => {
    // stop is mentioned here
    expect(run(["stop"])).toEqual(["stop"]);
});

test("object key and member property are not the binding", () => {
    const options = { stop: 1 };
    expect(options.stop).toBe(1);
});
"#,
    );
    assert_eq!(tests.len(), 4);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");

    // Same name imported from a different module is not the owner.
    let other_module = extract_tests(
        Path::new("tests/other.test.ts"),
        r#"import { stop } from "../src/other";

test("foreign stop", () => {
    expect(run([stop])).toEqual([]);
});
"#,
    );
    assert_eq!(other_module.len(), 1);
    let candidates = related_test_candidates(
        &owner,
        &other_module,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");

    // A test that mocks the owner module does not consume the real value.
    let mocked = extract_tests(
        Path::new("tests/mocked.test.ts"),
        r#"import { run, stop } from "../src/owners";
jest.mock("../src/owners");

test("mocked owner module", () => {
    expect(run([stop])).toEqual([]);
});
"#,
    );
    assert_eq!(mocked.len(), 1);
    let candidates = related_test_candidates(
        &owner,
        &mocked,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");
}

#[test]
fn find_related_tests_module_value_use_namespace_import_positive_and_negatives() {
    let owner = module_value_owner("stop");
    let positive = extract_tests(
        Path::new("tests/ns.test.ts"),
        r#"import * as ns from "../src/owners";

test("namespace member used as a value", () => {
    expect(ns.run([ns.stop])).toEqual([]);
});
"#,
    );
    assert_eq!(positive.len(), 1);
    let candidates = related_test_candidates(
        &owner,
        &positive,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(candidates.len(), 1, "{candidates:?}");
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ModuleValueUse
    );

    let negatives = extract_tests(
        Path::new("tests/ns_neg.test.ts"),
        r#"import * as ns from "../src/owners";

test("namespace redeclared locally", () => {
    const ns = { run: (v: unknown[]) => v, stop: 1 };
    expect(ns.run([ns.stop])).toEqual([1]);
});

test("namespace member only in a string", () => {
    expect(ns.run(["ns.stop"])).toEqual(["ns.stop"]);
});

test("block comment and template literal mentions", () => {
    /* stop */
    expect(ns.run([`${"stop"}`])).toEqual(["stop"]);
});
"#,
    );
    assert_eq!(negatives.len(), 3);
    let candidates = related_test_candidates(
        &owner,
        &negatives,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");

    let mocked = extract_tests(
        Path::new("tests/ns_mock.test.ts"),
        r#"import * as ns from "../src/owners";
jest.mock("../src/owners");

test("mocked namespace", () => {
    expect(ns.run([ns.stop])).toEqual([]);
});
"#,
    );
    assert_eq!(mocked.len(), 1);
    let candidates = related_test_candidates(
        &owner,
        &mocked,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");
}

#[test]
fn find_related_tests_module_value_use_block_comment_and_template_negatives() {
    let owner = module_value_owner("stop");
    let tests = extract_tests(
        Path::new("tests/named_neg.test.ts"),
        r#"import { run, stop } from "../src/owners";

test("block comment mention", () => {
    /* stop */
    expect(run([1])).toEqual([1]);
});

test("template literal mention", () => {
    expect(run([`stop`])).toEqual(["stop"]);
});

test("plain third mention", () => {
    expect(run([1])).toEqual([1]);
});
"#,
    );
    assert_eq!(tests.len(), 3);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");

    let type_only = extract_tests(
        Path::new("tests/type_only.test.ts"),
        r#"import type { stop } from "../src/owners";

test("type-only import never binds the runtime value", () => {
    const marker: typeof stop = undefined as never;
    expect(marker).toBeUndefined();
});
"#,
    );
    assert_eq!(type_only.len(), 1);
    let candidates = related_test_candidates(
        &owner,
        &type_only,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");
}

#[test]
fn find_related_tests_module_value_use_masks_trailing_and_multiline_comments_and_templates() {
    let owner = module_value_owner("stop");
    let tests = extract_tests(
        Path::new("tests/masked.test.ts"),
        r#"import { run, stop } from "../src/owners";

test("trailing line comment", () => {
    expect(run([1])).toEqual([1]); // stop is unused
});

test("multi-line block comment", () => {
    /* the stop
       value is unused */
    expect(run([1])).toEqual([1]);
});

test("multi-line template literal", () => {
    const text = `first line
    mentions stop here`;
    expect(run([text])).toEqual([text]);
});
"#,
    );
    assert_eq!(tests.len(), 3);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");
}

#[test]
fn find_related_tests_module_value_use_enclosing_scope_shadow_negatives() {
    let owner = module_value_owner("stop");
    let tests = extract_tests(
        Path::new("tests/scope.test.ts"),
        r#"import { run, stop } from "../src/owners";

describe("suite with a describe-level local", () => {
    const stop = Symbol("local");

    test("uses the describe-level stop", () => {
        expect(run([stop])).toEqual([stop]);
    });
});

it.each([1, 2])("parameter named stop", (stop) => {
    expect(run([stop])).toEqual([stop]);
});
"#,
    );
    assert_eq!(tests.len(), 2);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");

    let namespace = extract_tests(
        Path::new("tests/scope_ns.test.ts"),
        r#"import * as ns from "../src/owners";

describe("suite with a describe-level ns", () => {
    const ns = { run: (v: unknown[]) => v, stop: 1 };

    test("uses the local ns", () => {
        expect(ns.run([ns.stop])).toEqual([1]);
    });
});
"#,
    );
    assert_eq!(namespace.len(), 1);
    let candidates = related_test_candidates(
        &owner,
        &namespace,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");
}

#[test]
fn find_related_tests_module_value_use_masking_only_negatives() {
    let owner = module_value_owner("stop");
    let tests = extract_tests(
        Path::new("tests/masking.test.ts"),
        r#"import { run, stop } from "../src/owners";

test("trailing comment after code", () => {
    expect(run([1])).toEqual([1]); // stop is unused
});

test("block comment between statements", () => {
    run([1]); /* stop */ run([2]);
    const it = "it's";
    expect(it).toBe("it's");
});

test("regex literal", () => {
    expect(/stop/.test("go")).toBe(false);
});

test("template second line", () => {
    const text = `first
    stop here`;
    expect(run([text])).toEqual([text]);
});
"#,
    );
    assert_eq!(tests.len(), 4);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "{candidates:?}");
}

#[test]
fn find_related_tests_matches_named_import_alias_calls() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/pricing.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import { applyDiscount as subject } from "../src/pricing";

test("alias import observes threshold", () => {
    expect(subject(100, 100)).toBe(90);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    // RIPR-SPEC-0102: alias-rename import must produce ImportAliasOwnerCall,
    // which maps to relation_reason=direct_owner_call / relation_confidence=high.
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].name, "alias import observes threshold");
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ImportAliasOwnerCall,
        "alias-rename import must be classified as ImportAliasOwnerCall"
    );
    assert_eq!(
        related[0].relation_reason,
        Some(crate::domain::RelationReason::DirectOwnerCall),
        "alias-rename import maps to domain DirectOwnerCall"
    );
    assert_eq!(
        related[0].relation_confidence,
        Some(crate::domain::RelationConfidence::High),
        "alias-rename import must have High relation confidence"
    );
}

/// RIPR-SPEC-0102 control 2: wrong-name alias (`import { otherFn as cv }`,
/// otherFn != owner) must NOT be credited as ImportAliasOwnerCall.
#[test]
fn find_related_tests_alias_wrong_name_not_credited() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/pricing.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import { otherFn as cv } from "../src/pricing";

test("wrong-name alias", () => {
    expect(cv(100)).toBe(90);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );

    assert!(
        candidates
            .iter()
            .all(|c| c.relation != TypeScriptRelationKind::ImportAliasOwnerCall),
        "wrong-name alias (otherFn != owner) must not produce ImportAliasOwnerCall"
    );
}

/// RIPR-SPEC-0102 control 3: shadowed local binding — the test re-declares
/// the alias in the body (`const cv = ...`), so `cv(...)` reaches the shadow,
/// not the owner.  Must NOT be credited at High confidence.
#[test]
fn find_related_tests_alias_shadowed_local_not_credited_high() {
    let owner = TypeScriptOwner {
        name: "computeValue".to_string(),
        file: PathBuf::from("src/compute.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/compute.test.ts"),
        r#"import { computeValue as cv } from "../src/compute";

test("shadow guard", () => {
    const cv = () => 42;
    expect(cv(5)).toBe(42);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );

    assert!(
        candidates
            .iter()
            .all(|c| c.relation != TypeScriptRelationKind::ImportAliasOwnerCall),
        "shadowed local alias must not produce ImportAliasOwnerCall (shadow guard)"
    );
}

/// RIPR-SPEC-0102 control 4: non-alias import (`import { computeValue }`)
/// still produces DirectOwnerCall via the existing path.
#[test]
fn find_related_tests_non_alias_import_still_direct_owner_call() {
    let owner = TypeScriptOwner {
        name: "computeValue".to_string(),
        file: PathBuf::from("src/compute.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/compute.test.ts"),
        r#"import { computeValue } from "../src/compute";

test("non-alias direct call", () => {
    expect(computeValue(5)).toBe(10);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::DirectOwnerCall,
        "non-alias import must remain DirectOwnerCall, not ImportAliasOwnerCall"
    );
    assert_eq!(
        related[0].relation_reason,
        Some(crate::domain::RelationReason::DirectOwnerCall)
    );
    assert_eq!(
        related[0].relation_confidence,
        Some(crate::domain::RelationConfidence::High)
    );
}

/// RIPR-SPEC-0102 control 5: namespace import (`import * as ns`) still
/// produces ImportedOwnerCall (out of scope for alias upgrade) → import_path_affinity/medium.
#[test]
fn find_related_tests_namespace_import_unchanged_imported_owner_call() {
    let owner = TypeScriptOwner {
        name: "computeValue".to_string(),
        file: PathBuf::from("src/compute.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/compute.test.ts"),
        r#"import * as ns from "../src/compute";

test("namespace import member call", () => {
    expect(ns.computeValue(5)).toBe(10);
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ImportedOwnerCall,
        "namespace import must remain ImportedOwnerCall (out of scope for alias upgrade)"
    );
    assert_eq!(
        related[0].relation_reason,
        Some(crate::domain::RelationReason::ImportPathAffinity),
        "namespace import must still map to import_path_affinity"
    );
    assert_eq!(
        related[0].relation_confidence,
        Some(crate::domain::RelationConfidence::Medium),
        "namespace import must remain Medium confidence"
    );
}

#[test]
fn find_related_tests_matches_namespace_import_member_calls() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/pricing.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import * as pricing from "../src/pricing";

test("namespace import observes threshold", () => {
    expect(pricing.applyDiscount(100, 100)).toBe(90);
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].name, "namespace import observes threshold");
}

#[test]
fn find_related_tests_ignores_unrelated_and_type_only_import_aliases() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/pricing.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import { applyDiscount as otherSubject } from "../src/other-pricing";
import type { applyDiscount as typeOnlySubject } from "../src/pricing";
import { applyDiscount } from "../src/other-pricing";

test("wrong import source", () => {
    expect(otherSubject(100, 100)).toBe(90);
});

test("wrong direct import source", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});

test("type only import", () => {
    expect(typeOnlySubject(100, 100)).toBe(90);
});
"#,
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn find_related_tests_ignores_call_shaped_string_mentions() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = vec![TypeScriptTest {
        name: "string mention".to_string(),
        local_name: "string mention".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/docs.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: r#"expect("applyDiscount(").toContain("applyDiscount(");"#.to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    }];

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn find_related_tests_ignores_call_shaped_comment_mentions() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = vec![
        TypeScriptTest {
            name: "line comment mention".to_string(),
            local_name: "line comment mention".to_string(),
            describe_names: Vec::new(),
            file: PathBuf::from("tests/docs.test.ts"),
            line: 1,
            reach_body_text: None,
            body_text: "// applyDiscount(\nexpect(total).toBe(40);".to_string(),
            assertions: Vec::new(),
            type_only_import_locals: Default::default(),
            mocks_in_file: Default::default(),
            unstable_member_roots_in_file: Default::default(),
            stable_static_class_imports: Default::default(),
            scope_bindings: Default::default(),
            identity_helpers_in_file: Default::default(),
            default_member_only_locals_in_file: Default::default(),
            barrel_namespace_members_in_file: Default::default(),
            barrel_reached_modules_in_file: Default::default(),
            written_locals_in_file: Default::default(),
            member_replacements_in_file: Default::default(),
            function_replacements_in_file: Default::default(),
            dynamic_load_specifiers_in_file: Default::default(),
            mock_factories_in_file: Default::default(),
            mock_spread_sources_in_file: Default::default(),
            assertion_admission: TypeScriptAssertionAdmission::Unresolved,
            conditional_registration: None,
            factory_call_line: None,
            setup_hook_bodies: Vec::new(),
            imports_in_file: Default::default(),
        },
        TypeScriptTest {
            name: "block comment mention".to_string(),
            local_name: "block comment mention".to_string(),
            describe_names: Vec::new(),
            file: PathBuf::from("tests/docs.test.ts"),
            line: 4,
            reach_body_text: None,
            body_text: "/* applyDiscount(\n */\nexpect(total).toBe(40);".to_string(),
            assertions: Vec::new(),
            type_only_import_locals: Default::default(),
            mocks_in_file: Default::default(),
            unstable_member_roots_in_file: Default::default(),
            stable_static_class_imports: Default::default(),
            scope_bindings: Default::default(),
            identity_helpers_in_file: Default::default(),
            default_member_only_locals_in_file: Default::default(),
            barrel_namespace_members_in_file: Default::default(),
            barrel_reached_modules_in_file: Default::default(),
            written_locals_in_file: Default::default(),
            member_replacements_in_file: Default::default(),
            function_replacements_in_file: Default::default(),
            dynamic_load_specifiers_in_file: Default::default(),
            mock_factories_in_file: Default::default(),
            mock_spread_sources_in_file: Default::default(),
            assertion_admission: TypeScriptAssertionAdmission::Unresolved,
            conditional_registration: None,
            factory_call_line: None,
            setup_hook_bodies: Vec::new(),
            imports_in_file: Default::default(),
        },
    ];

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);

    assert!(related.is_empty());
}

#[test]
fn related_test_candidates_use_name_and_proximity_links_as_uncertain_relations() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/pricing.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    // Each test references the owner without a recognized call shape, so the
    // proximity/name heuristics only rank an existing reference
    // (RIPR-SPEC-0027).
    let mut tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"test("threshold documented elsewhere", () => {
    const discount = applyDiscount;
    expect(90).toBe(90);
});
"#,
    );
    tests.extend(extract_tests(
        Path::new("tests/checkout.test.ts"),
        r#"describe("applyDiscount", () => {
    test("threshold documented elsewhere", () => {
        expect(applyDiscount).toBeDefined();
        expect(90).toBe(90);
    });
});
"#,
    ));
    tests.extend(extract_tests(
        Path::new("tests/cart.test.ts"),
        r#"test("applyDiscount boundary", () => {
    [100].map(applyDiscount);
    expect(90).toBe(90);
});
"#,
    ));

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let relations: Vec<_> = candidates
        .iter()
        .map(|candidate| candidate.relation)
        .collect();

    assert_eq!(
        relations,
        vec![
            TypeScriptRelationKind::SameFileProximity,
            TypeScriptRelationKind::DescribeName,
            TypeScriptRelationKind::TestName,
        ]
    );
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.relation.is_uncertain())
    );

    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);
    assert_eq!(related.len(), 3);
    assert!(
        related
            .iter()
            .all(|test| test.oracle_kind == OracleKind::Unknown)
    );
}

#[test]
fn related_test_name_proximity_ignores_partial_tokens() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/pricing.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/checkout.test.ts"),
        r#"describe("application discounting", () => {
    test("discount boundary", () => {
        expect(90).toBe(90);
    });
});
"#,
    );

    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );

    assert!(candidates.is_empty());
}

#[test]
fn classify_change_uses_heuristic_links_as_weak_uncertain_proximity() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/pricing.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"test("threshold documented elsewhere", () => {
    const discount = applyDiscount;
    expect(90).toBe(90);
});
"#,
    );

    let finding = classify_change(
        Path::new("src/pricing.ts"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding when an owner contains the changed line".to_string())?;

    assert!(matches!(finding.class, ExposureClass::WeaklyExposed));
    assert_eq!(finding.ripr.reach.state, StageState::Weak);
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::Unknown);
    assert!(finding.evidence.iter().any(|item| item
        == "related_test_relation: same_file_proximity (threshold documented elsewhere)"));
    assert!(finding.evidence.iter().any(|item| item
        == "related_test_uncertain: same_file_proximity (threshold documented elsewhere)"));
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("heuristic only"))
    );
    Ok(())
}

#[test]
fn classify_change_returns_weakly_exposed_when_related_test_exists() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "alpha".to_string(),
        local_name: "alpha".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(50, 100)".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    };
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding when an owner contains the changed line".to_string())?;
    assert!(matches!(finding.class, ExposureClass::WeaklyExposed));
    assert_eq!(finding.language, Some(DomainLanguageId::TypeScript));
    assert_eq!(finding.language_status, Some(LanguageStatus::Preview));
    assert_eq!(finding.related_tests.len(), 1);
    Ok(())
}

#[test]
fn classify_change_marks_weak_direct_typescript_candidate_advisory() -> Result<(), String> {
    let finding = classify_weak_direct_line("    if (amount >= threshold) {")?;

    assert!(finding.canonical_gap.is_none());
    assert_evidence_contains(&finding, "gap_state: unknown");
    assert_evidence_contains(&finding, "actionability_category: incomplete_repair_packet");
    assert_evidence_contains(
        &finding,
        "why_not_actionable: TypeScript preview has owner, related-test, oracle, and probe evidence but lacks a complete repair packet contract",
    );
    assert_evidence_contains(&finding, "missing_actionability_fields: canonical_gap_id");
    assert_evidence_contains(&finding, "verify_command");
    assert_evidence_contains(&finding, "receipt_command");
    assert_evidence_contains(
        &finding,
        "raw_evidence_ref: file=src/lib.ts;line=2;kind=typescript_preview_probe",
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("incomplete_repair_packet")),
        "expected actionability summary in missing text, got {:?}",
        finding.missing
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("smoke-only oracle")),
        "expected weak smoke oracle guidance, got {:?}",
        finding.missing
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("smoke-only assertion")
                && step.contains("no actionable repair packet is emitted"))
    );
    Ok(())
}

#[test]
fn typescript_preview_weak_oracle_guidance_names_snapshot_exact_value_shape() -> Result<(), String>
{
    let owner = test_owner("renderSummary", "src/lib.ts");
    let test = direct_test_with_assertion(
        "renders summary snapshot",
        "renderSummary",
        "const value = renderSummary(status);\nexpect(value).toMatchSnapshot();",
        "toMatchSnapshot",
        0,
        OracleKind::Snapshot,
        OracleStrength::Medium,
    );
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    return `summary:${status.trim()}`;",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected TypeScript preview finding".to_string())?;

    assert!(matches!(finding.class, ExposureClass::WeaklyExposed));
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::Snapshot);
    assert!(finding.canonical_gap.is_none());
    assert_evidence_contains(&finding, "gap_state: unknown");
    assert!(
        finding.missing.iter().any(|line| {
            line.contains("snapshot evidence")
                && line.contains("weak preview evidence")
                && line.contains("add an exact-value assertion for the changed behavior")
        }),
        "expected snapshot exact-value guidance, got {:?}",
        finding.missing
    );
    let recommended = finding
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "expected recommended next step".to_string())?;
    assert!(
        recommended.contains("add an exact-value assertion alongside the snapshot")
            && recommended.contains("no actionable repair packet is emitted"),
        "expected snapshot advisory recommendation, got {recommended:?}"
    );
    Ok(())
}

#[test]
fn typescript_preview_weak_oracle_guidance_names_smoke_exact_value_shape() -> Result<(), String> {
    let finding = classify_weak_direct_line("    return count >= 1;")?;

    assert!(matches!(finding.class, ExposureClass::WeaklyExposed));
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::SmokeOnly);
    assert!(finding.canonical_gap.is_none());
    assert_evidence_contains(&finding, "gap_state: unknown");
    assert!(
        finding.missing.iter().any(|line| {
            line.contains("smoke-only oracle") && line.contains("exact-value assertion")
        }),
        "expected smoke-only exact-value guidance, got {:?}",
        finding.missing
    );
    let recommended = finding
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "expected recommended next step".to_string())?;
    assert!(
        recommended.contains("replace or augment the smoke-only assertion")
            && recommended.contains("no actionable repair packet is emitted"),
        "expected smoke-only advisory recommendation, got {recommended:?}"
    );
    Ok(())
}

#[test]
fn typescript_preview_weak_oracle_guidance_keeps_broad_error_advisory() -> Result<(), String> {
    let owner = test_owner("parseUser", "src/lib.ts");
    let test = direct_test_with_assertion(
        "rejects empty user broadly",
        "parseUser",
        "expect(() => parseUser('')).toThrow();",
        "toThrow",
        0,
        OracleKind::BroadError,
        OracleStrength::Weak,
    );
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    throw new Error(\"empty user\");",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected TypeScript preview finding".to_string())?;

    assert!(matches!(finding.class, ExposureClass::WeaklyExposed));
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::BroadError);
    assert!(finding.canonical_gap.is_none());
    assert_evidence_contains(&finding, "gap_state: unknown");
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("broad error evidence") && line.contains("keep it weak")),
        "expected broad-error advisory guidance, got {:?}",
        finding.missing
    );
    let recommended = finding
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "expected recommended next step".to_string())?;
    assert!(
        recommended.contains("broad error evidence does not establish the missing check")
            && recommended.contains("no actionable repair packet is emitted"),
        "expected broad-error advisory recommendation, got {recommended:?}"
    );
    assert!(
        !recommended.contains("exact-value assertion"),
        "broad error preview guidance should not ask for an exact-value assertion: {recommended:?}"
    );
    Ok(())
}

/// #12124: the default check screen prints this text as the Next step, so
/// every oracle kind names the gap as "the missing check" and none leaks the
/// internal term; the packet boundary sentence stays.
#[test]
fn weak_oracle_recommendation_uses_plain_words_for_every_kind() {
    for kind in [
        OracleKind::Snapshot,
        OracleKind::SmokeOnly,
        OracleKind::BroadError,
        OracleKind::ExactValue,
    ] {
        let recommended = weak_oracle_recommendation(&kind, "amount == threshold", None);
        assert!(
            recommended.contains("the missing check `amount == threshold`"),
            "{kind:?}: {recommended}"
        );
        assert!(
            !recommended.to_lowercase().contains("discriminator"),
            "{kind:?}: {recommended}"
        );
        assert!(
            recommended.contains("no actionable repair packet is emitted"),
            "{kind:?}: {recommended}"
        );
    }
    // Mock expectations have their own two wordings (no payload / payload).
    for payload in [None, Some("toHaveBeenCalledWith(5)")] {
        let recommended = weak_oracle_recommendation(
            &OracleKind::MockExpectation,
            "amount == threshold",
            payload,
        );
        assert!(
            recommended.contains("`amount == threshold`"),
            "{recommended}"
        );
        assert!(
            !recommended.to_lowercase().contains("discriminator"),
            "{payload:?}: {recommended}"
        );
        assert!(
            recommended.contains("no actionable repair packet is emitted"),
            "{payload:?}: {recommended}"
        );
    }
}

#[test]
fn typescript_preview_weak_oracle_guidance_distinguishes_mock_payload_limits() -> Result<(), String>
{
    let owner = test_owner("notifyStatus", "src/lib.ts");
    let test = mock_interaction_test_for("notifyStatus");
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    sink.record(status);",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected TypeScript preview finding".to_string())?;

    assert!(matches!(finding.class, ExposureClass::WeaklyExposed));
    assert_eq!(
        finding.related_tests[0].oracle_kind,
        OracleKind::MockExpectation
    );
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Medium
    );
    assert!(finding.canonical_gap.is_none());
    assert_evidence_contains(&finding, "gap_state: unknown");
    assert_evidence_contains(&finding, "actionability_category: incomplete_repair_packet");
    assert!(
            finding.missing.iter().any(|line| line.contains(
                "mock interaction oracle, but TypeScript preview does not yet establish the changed call payload"
            )),
            "expected mock-payload limitation in missing text, got {:?}",
            finding.missing
        );
    let recommended = finding
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "expected recommended next step".to_string())?;
    assert!(
        recommended.contains("mock payloads are not yet a safe check"),
        "expected mock-payload recommendation, got {recommended:?}"
    );
    assert!(
        !recommended.contains("exact-value assertion"),
        "mock interaction preview guidance should not ask for an exact-value assertion: {recommended:?}"
    );
    Ok(())
}

#[test]
fn typescript_preview_mock_payload_guidance_names_literal_payload_without_repair_packet()
-> Result<(), String> {
    let owner = test_owner("notifyReady", "src/lib.ts");
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"import { notifyReady } from "../src/lib";
test("records ready status", () => {
    const sink = { record: vi.fn() };
    notifyReady(sink);
    expect(sink.record).toHaveBeenCalledWith("ready");
});
"#,
    );
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    sink.record(\"ready\");",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected TypeScript preview finding".to_string())?;

    assert!(matches!(finding.class, ExposureClass::WeaklyExposed));
    assert_eq!(
        finding.related_tests[0].oracle_kind,
        OracleKind::MockExpectation
    );
    assert_eq!(
        finding.related_tests[0].oracle.as_deref(),
        Some("expect(sink.record).toHaveBeenCalledWith(\"ready\")")
    );
    assert!(finding.canonical_gap.is_none());
    assert_evidence_contains(&finding, "gap_state: unknown");
    assert_evidence_contains(
        &finding,
        "mock_payload_evidence: expect(sink.record).toHaveBeenCalledWith(\"ready\")",
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("bounded mock payload evidence")
                && line.contains("expect(sink.record).toHaveBeenCalledWith(\"ready\")")),
        "expected bounded mock-payload guidance, got {:?}",
        finding.missing
    );
    let recommended = finding
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "expected recommended next step".to_string())?;
    assert!(
        recommended.contains("related mock payload evidence")
            && recommended.contains("syntax-bounded")
            && recommended.contains("no actionable repair packet is emitted"),
        "expected advisory mock-payload recommendation, got {recommended:?}"
    );
    assert!(
        !recommended.contains("exact-value assertion"),
        "mock payload preview guidance should not ask for an exact-value assertion: {recommended:?}"
    );
    Ok(())
}

#[test]
fn classify_change_labels_javascript_sources_separately() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.js"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "alpha".to_string(),
        local_name: "alpha".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.js"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(50, 100)".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    };

    let finding = classify_change(
        Path::new("src/lib.js"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a JavaScript preview finding".to_string())?;

    assert_eq!(finding.language, Some(DomainLanguageId::JavaScript));
    assert_eq!(finding.language_status, Some(LanguageStatus::Preview));
    Ok(())
}

#[test]
fn classify_change_matches_owner_file_before_line_range() -> Result<(), String> {
    let owners = vec![
        TypeScriptOwner {
            name: "alphaScore".to_string(),
            file: PathBuf::from("src/a.ts"),
            start_line: 1,
            end_line: 5,
            owner_kind: OwnerKind::Function,
            class_name: None,
            decorated: false,
            exported_as_default: false,
            class_default_export: false,
            default_object_member: false,
            default_object_unsafe_siblings: Vec::new(),
            commonjs_default_export: false,
            commonjs_whole_function: false,
            constructor_callback: false,
            module_entries: Vec::new(),
            arity: None,
            params: Vec::new(),
            source_text: None,
            imports: Default::default(),
            method_kind: TypeScriptMethodKind::Ordinary,
        },
        TypeScriptOwner {
            name: "betaScore".to_string(),
            file: PathBuf::from("src/b.ts"),
            start_line: 1,
            end_line: 5,
            owner_kind: OwnerKind::Function,
            class_name: None,
            decorated: false,
            exported_as_default: false,
            class_default_export: false,
            default_object_member: false,
            default_object_unsafe_siblings: Vec::new(),
            commonjs_default_export: false,
            commonjs_whole_function: false,
            constructor_callback: false,
            module_entries: Vec::new(),
            arity: None,
            params: Vec::new(),
            source_text: None,
            imports: Default::default(),
            method_kind: TypeScriptMethodKind::Ordinary,
        },
    ];
    let tests = vec![
        TypeScriptTest {
            name: "alpha keeps its threshold".to_string(),
            local_name: "alpha keeps its threshold".to_string(),
            describe_names: Vec::new(),
            file: PathBuf::from("tests/a.test.ts"),
            line: 1,
            reach_body_text: None,
            body_text: "expect(alphaScore(12)).toBe(13);".to_string(),
            assertions: Vec::new(),
            type_only_import_locals: Default::default(),
            mocks_in_file: Default::default(),
            unstable_member_roots_in_file: Default::default(),
            stable_static_class_imports: Default::default(),
            scope_bindings: Default::default(),
            identity_helpers_in_file: Default::default(),
            default_member_only_locals_in_file: Default::default(),
            barrel_namespace_members_in_file: Default::default(),
            barrel_reached_modules_in_file: Default::default(),
            written_locals_in_file: Default::default(),
            member_replacements_in_file: Default::default(),
            function_replacements_in_file: Default::default(),
            dynamic_load_specifiers_in_file: Default::default(),
            mock_factories_in_file: Default::default(),
            mock_spread_sources_in_file: Default::default(),
            assertion_admission: TypeScriptAssertionAdmission::Unresolved,
            conditional_registration: None,
            factory_call_line: None,
            setup_hook_bodies: Vec::new(),
            imports_in_file: Default::default(),
        },
        TypeScriptTest {
            name: "beta keeps its threshold".to_string(),
            local_name: "beta keeps its threshold".to_string(),
            describe_names: Vec::new(),
            file: PathBuf::from("tests/b.test.ts"),
            line: 1,
            reach_body_text: None,
            body_text: "expect(betaScore(12)).toBe(13);".to_string(),
            assertions: Vec::new(),
            type_only_import_locals: Default::default(),
            mocks_in_file: Default::default(),
            unstable_member_roots_in_file: Default::default(),
            stable_static_class_imports: Default::default(),
            scope_bindings: Default::default(),
            identity_helpers_in_file: Default::default(),
            default_member_only_locals_in_file: Default::default(),
            barrel_namespace_members_in_file: Default::default(),
            barrel_reached_modules_in_file: Default::default(),
            written_locals_in_file: Default::default(),
            member_replacements_in_file: Default::default(),
            function_replacements_in_file: Default::default(),
            dynamic_load_specifiers_in_file: Default::default(),
            mock_factories_in_file: Default::default(),
            mock_spread_sources_in_file: Default::default(),
            assertion_admission: TypeScriptAssertionAdmission::Unresolved,
            conditional_registration: None,
            factory_call_line: None,
            setup_hook_bodies: Vec::new(),
            imports_in_file: Default::default(),
        },
    ];

    let finding = classify_change(
        Path::new("src/b.ts"),
        2,
        "    if (value >= 10) {",
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected the changed file's owner to be selected".to_string())?;

    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry == "owner: betaScore")
    );
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(finding.related_tests[0].name, "beta keeps its threshold");
    assert_eq!(
        finding.related_tests[0].file,
        PathBuf::from("tests/b.test.ts")
    );
    assert!(finding.missing.iter().all(|line| !line.contains("alpha")));
    Ok(())
}

#[test]
fn extract_tests_collects_expect_to_be_as_strong_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("alpha", () => {
    expect(applyDiscount(50, 100)).toBe(50);
    expect(applyDiscount(10000, 100)).toEqual(9990);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 2);
    assert_eq!(tests[0].assertions[0].matcher, "toBe");
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(tests[0].assertions[1].matcher, "toEqual");
}

#[test]
fn extract_tests_recurses_nested_describe_blocks() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"describe("pricing", () => {
    describe("discounts", () => {
        it("pins threshold", () => {
            expect(applyDiscount(100, 100)).toStrictEqual(90);
        });
    });
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].name, "pricing discounts pins threshold");
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toStrictEqual");
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::ExactValue);
}

#[test]
fn extract_tests_recognizes_test_each_table_calls() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test.each([
    [100, 100, 90],
    [150, 100, 140],
])("discounts %#", (amount, threshold, expected) => {
    expect(applyDiscount(amount, threshold)).toBe(expected);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].name, "discounts %#");
    // An inline literal table reads one concrete assertion per row.
    assert_eq!(tests[0].assertions.len(), 2);
    assert!(tests[0].assertions.iter().all(|a| a.matcher == "toBe"));
    assert_eq!(
        tests[0]
            .assertions
            .iter()
            .map(|a| a.expected_value_or_variant.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("90"), Some("140")]
    );
    assert!(tests[0].body_text.contains("applyDiscount("));
}

#[test]
fn extract_tests_recognizes_it_each_table_calls() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"it.each([
    ["ready"],
])("notifies %s", (status) => {
    const sink = { record: vi.fn() };
    notifyStatus(status, sink);
    expect(sink.record).toHaveBeenCalledWith(status);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].name, "notifies %s");
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toHaveBeenCalledWith");
    assert_eq!(
        tests[0].assertions[0].oracle_kind,
        OracleKind::MockExpectation
    );
}

#[test]
fn extract_tests_records_safe_mock_payload_shapes() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("mock payloads", () => {
    const sink = { record: vi.fn() };
    expect(sink.record).toHaveBeenCalledWith("ready");
    expect(sink.record).toHaveBeenCalledWith({ status: "ok" });
    expect(sink.record).toHaveBeenCalledTimes(1);
    expect(sink.record).toHaveBeenCalledWith("ready", 2);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    let payloads: Vec<Option<String>> = tests[0]
        .assertions
        .iter()
        .map(|assertion| {
            assertion
                .mock_payload
                .as_ref()
                .map(TypeScriptMockPayload::oracle_text)
        })
        .collect();
    assert_eq!(
        payloads,
        vec![
            Some("expect(sink.record).toHaveBeenCalledWith(\"ready\")".to_string()),
            Some("expect(sink.record).toHaveBeenCalledWith({ status: \"ok\" })".to_string()),
            Some("expect(sink.record).toHaveBeenCalledTimes(1)".to_string()),
            Some("expect(sink.record).toHaveBeenCalledWith(\"ready\", 2)".to_string()),
        ]
    );
}

#[test]
fn extract_tests_keeps_ambiguous_mock_payload_shapes_unbounded() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("mock payloads", () => {
    expect(sink.record).toHaveBeenCalledWith(status);
    expect(sink.record).toHaveBeenCalledWith({ status });
    expect(sink.record).toHaveBeenCalledWith(...args);
    expect(sink.record).toHaveBeenCalledWith("ready", status);
    expect(sink[method]).toHaveBeenCalledWith("ready");
    expect(getSink()).toHaveBeenCalledTimes(1);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 6);
    assert!(
        tests[0]
            .assertions
            .iter()
            .all(|assertion| assertion.mock_payload.is_none()),
        "ambiguous mock payloads must stay unbounded: {:?}",
        tests[0].assertions
    );
}

#[test]
fn extract_tests_recognizes_resolves_async_chain() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("async", async () => {
    await expect(loader()).resolves.toBe(42);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toBe");
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::ExactValue);
}

#[test]
fn extract_tests_recognizes_return_await_resolves_async_chain() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("async return", async () => {
    return await expect(loader()).resolves.toBe(42);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toBe");
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::ExactValue);
}

#[test]
fn extract_tests_collects_assertions_nested_in_control_flow() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("nested", () => {
    if (enabled) {
        expect(applyDiscount(50, 100)).toBe(50);
    } else {
        expect(applyDiscount(1, 100)).toEqual(1);
    }
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 2);
    assert_eq!(tests[0].assertions[0].matcher, "toBe");
    assert_eq!(tests[0].assertions[1].matcher, "toEqual");
}

#[test]
fn extract_tests_collects_assertions_nested_in_loop_switch_and_label_bodies() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("nested statements", () => {
    while (enabled) {
        expect(loopValue).toBe(1);
    }
    do {
        expect(done).toBeTruthy();
    } while (retry);
    for (let index = 0; index < items.length; index++) {
        expect(items[index]).toBeDefined();
    }
    for (const key in record) {
        expect(record[key]).toEqual("value");
    }
    for (const item of items) {
        expect(item).toBeDefined();
    }
    retry: {
        expect(labelled).toBe(false);
    }
    switch (kind) {
        case "a":
            expect(kind).toBe("a");
            break;
        default:
            expect(kind).toEqual("fallback");
    }
});
"#,
    );
    assert_eq!(tests.len(), 1);
    let matchers: Vec<&str> = tests[0]
        .assertions
        .iter()
        .map(|assertion| assertion.matcher.as_str())
        .collect();
    assert_eq!(
        matchers,
        vec![
            "toBe",
            "toBeTruthy",
            "toBeDefined",
            "toEqual",
            "toBeDefined",
            "toBe",
            "toBe",
            "toEqual"
        ]
    );
}

#[test]
fn extract_tests_withholds_caught_assertions_but_reads_handler_and_finally() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("try-catch", () => {
    try {
        expect(parseUser("Ada")).toEqual({ name: "Ada" });
    } catch (err) {
        expect(err).toBeDefined();
    } finally {
        expect(cleanup).toHaveBeenCalled();
    }
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 2);
    assert_eq!(tests[0].assertions[0].matcher, "toBeDefined");
    assert_eq!(tests[0].assertions[1].matcher, "toHaveBeenCalled");
}

#[test]
fn extract_tests_withholds_assertions_a_finalizer_completion_can_replace() {
    let assertions_at = |path: &str, body: &str| {
        let source = format!("test(\"t\", async () => {{\n{body}\n}});\n");
        // Every input must parse: a parse failure would otherwise yield no
        // assertions and satisfy the `is_empty()` checks vacuously.
        assert_eq!(parse_error_reason(Path::new(path), &source), None, "{body}");
        let tests = extract_tests(Path::new(path), &source);
        assert_eq!(tests.len(), 1, "{body}");
        tests[0]
            .assertions
            .iter()
            .map(|assertion| assertion.matcher.clone())
            .collect::<Vec<_>>()
    };
    let assertions = |body: &str| assertions_at("tests/lib.test.ts", body);
    let check = "expect(a).toBe(1);";
    for replaced in [
        format!("try {{ {check} }} finally {{ return; }}"),
        format!("try {{ {check} }} finally {{ if (x) {{ return; }} }}"),
        format!("try {{ {check} }} finally {{ try {{}} finally {{ throw 1; }} }}"),
        format!("for (;;) {{ try {{ {check} }} finally {{ break; }} }}"),
        format!("for (;;) {{ try {{ {check} }} finally {{ continue; }} }}"),
        format!("a: for (;;) {{ for (;;) {{ try {{ {check} }} finally {{ break a; }} }} }}"),
        format!("try {{ f(); }} catch {{ {check} }} finally {{ return; }}"),
        format!("try {{ {check} }} finally {{ if (x) {{ f(); }} else {{ return; }} }}"),
        format!("try {{ {check} }} finally {{ {{ throw 1; }} }}"),
        format!(
            "outer: for (;;) {{ try {{ {check} }} finally {{ while (x) {{ continue outer; }} }} }}"
        ),
        format!("try {{ {check} }} finally {{ for (const k in o) {{ return; }} }}"),
        format!(
            "out: for (;;) {{ try {{ {check} }} finally {{ for (const k of o) {{ break out; }} }} }}"
        ),
        format!(
            "out: for (;;) {{ try {{ {check} }} finally {{ do {{ break out; }} while (x); }} }}"
        ),
        format!("try {{ {check} }} finally {{ lbl: {{ return; }} }}"),
        format!("try {{ {check} }} finally {{ switch (x) {{ case 1: return; }} }}"),
        format!(
            "for (;;) {{ try {{ {check} }} finally {{ switch (x) {{ case 1: continue; }} }} }}"
        ),
        format!("try {{ {check} }} finally {{ try {{ f(); }} catch {{ return; }} }}"),
    ] {
        assert!(assertions(&replaced).is_empty(), "{replaced}");
    }
    for kept in [
        format!("try {{ {check} }} finally {{ cleanup(); }}"),
        format!("try {{ {check} }} finally {{ const f = () => {{ return 1; }}; }}"),
        format!("try {{ {check} }} finally {{ for (;;) {{ break; }} }}"),
        format!("try {{ {check} }} finally {{ switch (x) {{ case 1: break; }} }}"),
        format!("try {{ {check} }} finally {{ b: {{ break b; }} }}"),
        format!("try {{ f(); }} finally {{ {check} }}"),
        format!("try {{ f(); }} finally {{ {check} return; }}"),
        format!("try {{ {check} }} finally {{ while (x) {{ continue; }} }}"),
        format!("try {{ {check} }} finally {{ for (const k of o) {{ break; }} }}"),
        format!("try {{ {check} }} finally {{ lbl: for (;;) {{ break lbl; }} }}"),
        format!("try {{ {check} }} finally {{ if (x) {{ f(); }} else {{ g(); }} }}"),
    ] {
        assert_eq!(assertions(&kept), ["toBe"], "{kept}");
    }
    // `with` is a syntax error in module/strict `.ts`, so it is exercised as
    // sloppy-mode `.cjs`, with a positive control that keeps its assertion.
    let sloppy = |body: &str| assertions_at("tests/lib.test.cjs", body);
    let with_return = format!("try {{ {check} }} finally {{ with (o) {{ return; }} }}");
    assert!(sloppy(&with_return).is_empty(), "{with_return}");
    let with_benign = format!("try {{ {check} }} finally {{ with (o) {{ f(); }} }}");
    assert_eq!(sloppy(&with_benign), ["toBe"], "{with_benign}");
}

#[test]
fn extract_tests_unknown_matcher_maps_to_unknown_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("alpha", () => {
    expect(applyDiscount(50, 100)).customDomainMatcher(50);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::Unknown);
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Unknown
    );
}

#[test]
fn extract_tests_maps_bare_tothrow_to_broad_error_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("throws", () => {
    expect(() => parseUser("")).toThrow();
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toThrow");
    assert_eq!(tests[0].assertions[0].argument_count, 0);
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::BroadError);
    assert_eq!(tests[0].assertions[0].oracle_strength, OracleStrength::Weak);
}

#[test]
fn extract_tests_maps_literal_tothrow_to_exact_error_variant_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("throws", () => {
    expect(() => parseUser("")).toThrow("empty user");
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toThrow");
    assert_eq!(tests[0].assertions[0].argument_count, 1);
    assert_eq!(
        tests[0].assertions[0].oracle_kind,
        OracleKind::ExactErrorVariant
    );
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        tests[0].assertions[0]
            .error_payload
            .as_ref()
            .map(TypeScriptErrorPayload::oracle_text)
            .as_deref(),
        Some("expect(...).toThrow(\"empty user\")")
    );
}

#[test]
fn extract_tests_keeps_dynamic_tothrow_payload_broad() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("throws", () => {
    expect(() => parseUser("")).toThrow(message);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toThrow");
    assert_eq!(tests[0].assertions[0].argument_count, 1);
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::BroadError);
    assert_eq!(tests[0].assertions[0].oracle_strength, OracleStrength::Weak);
    assert!(tests[0].assertions[0].error_payload.is_none());
}

#[test]
fn extract_tests_maps_rejects_tothrow_literal_to_exact_error_variant_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("rejects", async () => {
    await expect(loadProfile("")).rejects.toThrow("missing id");
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toThrow");
    assert_eq!(
        tests[0].assertions[0].oracle_kind,
        OracleKind::ExactErrorVariant
    );
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        tests[0].assertions[0]
            .error_payload
            .as_ref()
            .map(TypeScriptErrorPayload::oracle_text)
            .as_deref(),
        Some("await expect(...).rejects.toThrow(\"missing id\")")
    );
}

#[test]
fn extract_tests_maps_rejects_match_object_literal_to_exact_error_variant_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("rejects", async () => {
    await expect(loadProfile("")).rejects.toMatchObject({ code: "E_AUTH" });
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toMatchObject");
    assert_eq!(
        tests[0].assertions[0].oracle_kind,
        OracleKind::ExactErrorVariant
    );
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        tests[0].assertions[0]
            .error_payload
            .as_ref()
            .map(TypeScriptErrorPayload::oracle_text)
            .as_deref(),
        Some("await expect(...).rejects.toMatchObject({ code: \"E_AUTH\" })")
    );
}

#[test]
fn extract_tests_keeps_dynamic_rejects_match_object_unbounded() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("rejects", async () => {
    await expect(loadProfile("")).rejects.toMatchObject({ code });
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toMatchObject");
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::Unknown);
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Unknown
    );
    assert!(tests[0].assertions[0].error_payload.is_none());
}

// --- toThrow exact-payload oracle upgrade tests (RIPR-SPEC-0097) ---

#[test]
fn extract_tests_maps_object_tothrow_to_exact_error_variant_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("throws with code", () => {
    expect(() => parseUser("")).toThrow({ code: "ENOENT", message: "not found" });
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toThrow");
    assert_eq!(tests[0].assertions[0].argument_count, 1);
    assert_eq!(
        tests[0].assertions[0].oracle_kind,
        OracleKind::ExactErrorVariant
    );
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        tests[0].assertions[0]
            .error_payload
            .as_ref()
            .map(TypeScriptErrorPayload::oracle_text)
            .as_deref(),
        Some("expect(...).toThrow({ code: \"ENOENT\", message: \"not found\" })")
    );
}

#[test]
fn extract_tests_maps_class_tothrow_to_exact_error_variant_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("throws class", () => {
    expect(() => parseUser("")).toThrow(TypeError);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toThrow");
    assert_eq!(tests[0].assertions[0].argument_count, 1);
    assert_eq!(
        tests[0].assertions[0].oracle_kind,
        OracleKind::ExactErrorVariant
    );
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        tests[0].assertions[0]
            .error_payload
            .as_ref()
            .map(TypeScriptErrorPayload::oracle_text)
            .as_deref(),
        Some("expect(...).toThrow(TypeError)")
    );
}

#[test]
fn extract_tests_maps_dotted_class_tothrow_to_exact_error_variant_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("throws namespaced class", () => {
    expect(() => parseUser("")).toThrow(Errors.NotFoundError);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(
        tests[0].assertions[0].oracle_kind,
        OracleKind::ExactErrorVariant
    );
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        tests[0].assertions[0]
            .error_payload
            .as_ref()
            .map(TypeScriptErrorPayload::oracle_text)
            .as_deref(),
        Some("expect(...).toThrow(Errors.NotFoundError)")
    );
}

#[test]
fn extract_tests_keeps_lowercase_ident_tothrow_broad() {
    // Control: lowercase-first identifier cannot be confirmed as a class ref.
    // Fail-closed: stays BroadError / Weak.
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("throws", () => {
    expect(() => parseUser("")).toThrow(message);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toThrow");
    assert_eq!(tests[0].assertions[0].argument_count, 1);
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::BroadError);
    assert_eq!(tests[0].assertions[0].oracle_strength, OracleStrength::Weak);
    assert!(tests[0].assertions[0].error_payload.is_none());
}

#[test]
fn extract_tests_keeps_dynamic_object_tothrow_broad() {
    // Control: object with shorthand (non-literal) value stays broad.
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("throws dynamic", () => {
    expect(() => parseUser("")).toThrow({ code });
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toThrow");
    assert_eq!(tests[0].assertions[0].argument_count, 1);
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::BroadError);
    assert_eq!(tests[0].assertions[0].oracle_strength, OracleStrength::Weak);
    assert!(tests[0].assertions[0].error_payload.is_none());
}

#[test]
fn extract_tests_maps_class_rejects_tothrow_to_exact_error_variant_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("async throws class", async () => {
    await expect(loadProfile("")).rejects.toThrow(AuthError);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toThrow");
    assert_eq!(
        tests[0].assertions[0].oracle_kind,
        OracleKind::ExactErrorVariant
    );
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        tests[0].assertions[0]
            .error_payload
            .as_ref()
            .map(TypeScriptErrorPayload::oracle_text)
            .as_deref(),
        Some("await expect(...).rejects.toThrow(AuthError)")
    );
}

#[test]
fn extract_tests_maps_object_rejects_tothrow_to_exact_error_variant_oracle() {
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"test("async throws with object", async () => {
    await expect(loadProfile("")).rejects.toThrow({ code: "AUTH_FAILED" });
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(tests[0].assertions[0].matcher, "toThrow");
    assert_eq!(
        tests[0].assertions[0].oracle_kind,
        OracleKind::ExactErrorVariant
    );
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        tests[0].assertions[0]
            .error_payload
            .as_ref()
            .map(TypeScriptErrorPayload::oracle_text)
            .as_deref(),
        Some("await expect(...).rejects.toThrow({ code: \"AUTH_FAILED\" })")
    );
}

#[test]
fn oracle_for_matcher_covers_canonical_jest_vitest_set() {
    assert_eq!(
        oracle_for_matcher("toBe"),
        (OracleKind::ExactValue, OracleStrength::Strong)
    );
    assert_eq!(
        oracle_for_matcher("toEqual"),
        (OracleKind::ExactValue, OracleStrength::Strong)
    );
    assert_eq!(
        oracle_for_matcher("toThrow"),
        (OracleKind::BroadError, OracleStrength::Weak)
    );
    assert_eq!(
        oracle_for_matcher("toMatchSnapshot"),
        (OracleKind::Snapshot, OracleStrength::Medium)
    );
    assert_eq!(
        oracle_for_matcher("toHaveBeenCalledWith"),
        (OracleKind::MockExpectation, OracleStrength::Medium)
    );
    assert_eq!(
        oracle_for_matcher("toBeTruthy"),
        (OracleKind::SmokeOnly, OracleStrength::Smoke)
    );
    assert_eq!(
        oracle_for_matcher("toContain"),
        (OracleKind::RelationalCheck, OracleStrength::Weak)
    );
    assert_eq!(
        oracle_for_matcher("someUnknownMatcher"),
        (OracleKind::Unknown, OracleStrength::Unknown)
    );
}

#[test]
fn classify_change_returns_exposed_when_related_test_has_strong_oracle() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: Some(2),
        params: vec!["amount".into(), "threshold".into()],
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "alpha".to_string(),
        local_name: "alpha".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line: 1,
        // RIPR-SPEC-0027: the observed call sits at the changed boundary
        // (`amount == threshold`), so the strong oracle witnesses it.
        reach_body_text: None,
        body_text: "expect(applyDiscount(100, 100)).toBe(90)".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("applyDiscount(100, 100)".to_string()),
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/lib".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding for the changed line".to_string())?;
    assert!(matches!(finding.class, ExposureClass::Exposed));
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    assert!(finding.canonical_gap.is_none());
    assert_evidence_contains(&finding, "gap_state: already_observed");
    assert_evidence_contains(&finding, "actionability_category: strong_oracle_observed");
    assert_evidence_contains(
        &finding,
        "why_not_actionable: related Jest/Vitest evidence already has a strong exact oracle",
    );
    Ok(())
}

#[test]
fn classify_change_exposed_t_assertion_uses_execution_context_label() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: Some(2),
        params: vec!["amount".into(), "threshold".into()],
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "alpha".to_string(),
        local_name: "alpha".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line: 1,
        // RIPR-SPEC-0027: the observed call sits at the changed boundary.
        reach_body_text: None,
        body_text: "t.is(applyDiscount(100, 100), 90);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "is".to_string(),
            argument_count: 2,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("applyDiscount(100, 100)".to_string()),
            expected_value_or_variant: Some("90".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/lib".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding for the changed line".to_string())?;
    assert!(matches!(finding.class, ExposureClass::Exposed));
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(
        finding.related_tests[0].oracle.as_deref(),
        Some("t.is(...)")
    );
    assert_evidence_contains(&finding, "gap_state: already_observed");
    assert_evidence_contains(
        &finding,
        "why_not_actionable: related TypeScript `t.*` evidence already has a strong exact oracle",
    );
    Ok(())
}

#[test]
fn classify_change_returns_no_static_path_when_no_related_test() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &[],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding when an owner contains the changed line".to_string())?;
    assert!(matches!(finding.class, ExposureClass::NoStaticPath));
    assert!(finding.related_tests.is_empty());
    assert!(finding.canonical_gap.is_none());
    assert_evidence_contains(&finding, "gap_state: unknown");
    assert_evidence_contains(&finding, "actionability_category: missing_context");
    assert_evidence_contains(&finding, "related_test_or_observer");
    Ok(())
}

#[test]
fn classify_change_returns_none_when_line_is_outside_any_owner() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 10,
        end_line: 20,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let finding = classify_change(
        Path::new("src/lib.ts"),
        5,
        "// top-level comment",
        &[owner],
        &[],
        None,
        &ReExportIndex::empty(),
        None,
    );
    assert!(finding.is_none());
}

#[test]
fn analyze_diff_returns_zero_findings_and_counts_accepted_files() -> Result<(), String> {
    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: PathBuf::from("/nonexistent_workspace"),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![
        changed("src/index.ts"),
        changed("src/lib.rs"),
        changed("docs/README.md"),
        changed("src/Header.tsx"),
    ];
    let result = adapter.analyze_diff(&options, &policy, &changed_files)?;
    // No workspace files on disk -> no findings; counted-file tally
    // still reflects accepted changed paths.
    assert!(result.findings.is_empty());
    assert_eq!(result.changed_files, 2);
    Ok(())
}

#[test]
fn invalid_utf8_source_produces_no_finding_or_is_disclosed() -> Result<(), String> {
    // PINS CURRENT BEHAVIOR (agentic-trust failure-mode audit): a changed
    // TypeScript file whose bytes are not valid UTF-8 hits the
    // `read_to_string` guard in `analyze_diff` and is skipped silently — no
    // finding is emitted and no static limit is disclosed. Lane
    // ts-d-silent-gaps owns adding that disclosure; this test must be
    // updated when the disclosure lands.
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-ts-utf8-{stamp}"));
    let _ = fs::create_dir_all(root.join("src"));
    // 0xFE 0xFF is never valid UTF-8.
    let _ = fs::write(
        root.join("src").join("broken.ts"),
        [0xFE_u8, 0xFF, 0x20, 0x3B],
    );

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![changed("src/broken.ts")];
    let result = adapter.analyze_diff(&options, &policy, &changed_files)?;
    assert!(
        result
            .findings
            .iter()
            .all(|finding| finding.probe.location.file.as_path() != Path::new("src/broken.ts")),
        "invalid UTF-8 source must not produce a finding for src/broken.ts (silently skipped today; disclosure owned by lane ts-d-silent-gaps)"
    );
    Ok(())
}

#[test]
fn analyze_diff_splits_changed_files_into_typescript_and_javascript() -> Result<(), String> {
    // #2103 review: this adapter covers .js/.jsx/.mjs/.cjs as javascript;
    // the summary must not attribute JS files to typescript.
    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: PathBuf::from("/nonexistent_workspace"),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![
        changed("src/index.ts"),
        changed("src/app.js"),
        changed("src/Header.jsx"),
        changed("src/module.mts"),
        changed("src/module.cts"),
        changed("src/app.mjs"),
        changed("src/app.cjs"),
        changed("src/lib.rs"),
    ];
    let result = adapter.analyze_diff(&options, &policy, &changed_files)?;
    assert_eq!(result.changed_files, 7);
    assert_eq!(
        result.changed_files_by_language,
        vec![
            (crate::analysis::language::LanguageId::TypeScript, 3),
            (crate::analysis::language::LanguageId::JavaScript, 4),
        ]
    );
    Ok(())
}

/// A `.mts` source file must be discovered, parsed, and analyzed — before
/// the extension-routing lane the router dropped `.mts`/`.cts`/`.mjs`/`.cjs`
/// entirely, so half of a modern ESM/CJS tree was silently unread with no
/// limitation.
///
/// This is the cross-extension end-to-end discriminator: a real temp
/// workspace, the IMPORTED source file actually created on disk, and a test
/// that imports it through the *other* modern suffix (`.mjs` import naming a
/// `.mts` owner). The oracle asserted is the evidence decision — a Strong
/// ExactValue related test credited to the owner — not merely a changed-file
/// count. Removing the new-suffix module stripping in
/// `strip_typescript_module_extension` turns this finding into
/// `NoStaticPath` with zero related tests.
#[test]
fn analyze_diff_credits_cross_extension_related_test_oracle_for_mts_sources() -> Result<(), String>
{
    let root = ts_unique_tempdir("mts-cross-extension")?;

    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"pkg","scripts":{"test":"vitest"},"devDependencies":{"vitest":"^1.0.0"}}"#,
    )?;
    ts_write_file(
        &root.join("src/cart.mts"),
        "export function cartTotal(items: number[]): number {\n  return items.reduce((a, b) => a + b, 0);\n}\n",
    )?;
    // The import names `../src/cart.mjs` while the owner on disk is
    // `src/cart.mts` — only cross-extension module normalization can
    // connect them.
    ts_write_file(
        &root.join("tests/cart.test.mts"),
        "import { cartTotal } from '../src/cart.mjs';\ntest('totals items', () => {\n  const result = cartTotal([1, 2]);\n  expect(result).toBe(3);\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/cart.mts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 1,
            new_side_line: 1,
            text: "export function cartTotal(items: number[]): number {".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    assert_eq!(
        result.changed_files, 1,
        "the .mts change must be counted as analyzed"
    );
    let finding = result
        .findings
        .iter()
        .find(|f| f.probe.location.file.as_path() == Path::new("src/cart.mts"))
        .ok_or_else(|| {
            format!(
                "expected a finding for the .mts owner; got {} finding(s)",
                result.findings.len()
            )
        })?;

    assert_eq!(
        finding.language,
        Some(DomainLanguageId::TypeScript),
        "the .mts finding must be attributed to typescript"
    );
    // The evidence decision, not the file count: a `.mjs` import must credit
    // the `.mts` owner a real oracle-bearing related test.
    assert_eq!(
        finding.related_tests.len(),
        1,
        "the cross-extension import must credit exactly one related test; got {:?}",
        finding
            .related_tests
            .iter()
            .map(|t| t.file.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        finding.related_tests[0].oracle_kind,
        OracleKind::ExactValue,
        "the cross-extension related test must carry a real extracted oracle"
    );
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong,
        "the `toBe(3)` assertion must classify as a Strong oracle"
    );
    assert!(
        !matches!(finding.class, ExposureClass::NoStaticPath),
        "a credited cross-extension Strong oracle must not fall back to no_static_path"
    );
    assert_evidence_contains(finding, "typescript_oracle_expected: 3");
    Ok(())
}

/// CommonJS half of the cross-extension seam: a `.cts` owner imported through
/// a `.cjs` specifier must resolve the same way the ESM half does. This is a
/// separate control, not a duplicate — it fails independently if only the ESM
/// suffixes are wired into module normalization.
#[test]
fn analyze_diff_credits_cross_extension_related_test_oracle_for_cts_sources() -> Result<(), String>
{
    let root = ts_unique_tempdir("cts-cross-extension")?;

    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"pkg","scripts":{"test":"vitest"},"devDependencies":{"vitest":"^1.0.0"}}"#,
    )?;
    ts_write_file(
        &root.join("src/cart.cts"),
        "export function cartTotal(items: number[]): number {\n  return items.reduce((a, b) => a + b, 0);\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/cart.test.cts"),
        "import { cartTotal } from '../src/cart.cjs';\ntest('totals items', () => {\n  const result = cartTotal([1, 2]);\n  expect(result).toBe(3);\n});\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/cart.cts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 1,
            new_side_line: 1,
            text: "export function cartTotal(items: number[]): number {".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    let finding = result
        .findings
        .iter()
        .find(|f| f.probe.location.file.as_path() == Path::new("src/cart.cts"))
        .ok_or_else(|| {
            format!(
                "expected a finding for the .cts owner; got {} finding(s)",
                result.findings.len()
            )
        })?;

    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong,
        "the .cjs-imported related test must carry a Strong oracle"
    );
    assert!(
        !matches!(finding.class, ExposureClass::NoStaticPath),
        "a credited cross-extension Strong oracle must not fall back to no_static_path"
    );
    Ok(())
}

/// Cross-extension resolution must fail closed rather than invent credit: a
/// `.mjs` test importing a DIFFERENT modern module must not pick up the
/// `.mts` owner's oracle. Without this, a green "related test exists" result
/// would be untrustworthy.
#[test]
fn analyze_diff_does_not_credit_related_test_from_a_different_modern_module() -> Result<(), String>
{
    let root = ts_unique_tempdir("mts-cross-extension-negative")?;

    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"pkg","scripts":{"test":"vitest"},"devDependencies":{"vitest":"^1.0.0"}}"#,
    )?;
    ts_write_file(
        &root.join("src/cart.mts"),
        "export function cartTotal(items: number[]): number {\n  return items.reduce((a, b) => a + b, 0);\n}\n",
    )?;
    // A different modern module, asserting a different owner entirely.
    ts_write_file(
        &root.join("tests/basket.test.mts"),
        "import { basketTotal } from '../src/basket.mjs';\ntest('totals basket', () => {\n  const result = basketTotal([1, 2]);\n  expect(result).toBe(3);\n});\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/cart.mts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 1,
            new_side_line: 1,
            text: "export function cartTotal(items: number[]): number {".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    let finding = result
        .findings
        .iter()
        .find(|f| f.probe.location.file.as_path() == Path::new("src/cart.mts"))
        .ok_or_else(|| {
            format!(
                "expected a finding for the .mts owner; got {} finding(s)",
                result.findings.len()
            )
        })?;

    assert!(
        finding.related_tests.is_empty(),
        "an unrelated modern module must not credit a related test to the cart owner; got {:?}",
        finding
            .related_tests
            .iter()
            .map(|t| t.file.clone())
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn analyze_diff_surfaces_over_limit_read_as_named_limitation() -> Result<(), String> {
    // A workspace file larger than the 16 MiB default per-file cap must not be
    // silently skipped: it surfaces as a named limitation whose recovery names
    // the env knob (bounded_read.rs contract).
    let root = ts_unique_tempdir("capped-read")?;
    ts_write_file(&root.join("src/ok.ts"), "export const ok = 1;\n")?;
    let over_limit = vec![b'x'; (DEFAULT_TS_MAX_FILE_READ_BYTES + 1) as usize];
    std::fs::write(root.join("src/huge.ts"), over_limit)
        .map_err(|err| format!("write huge fixture: {err}"))?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed("src/entry.ts")],
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    let capped = result.limitations.iter().find(|limitation| {
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("file_read_capped"))
    });
    let capped = capped.ok_or_else(|| {
        format!(
            "expected a named limitation for the over-limit file; got {:?}",
            result
                .limitations
                .iter()
                .map(|limitation| limitation.bounded_detail.clone())
                .collect::<Vec<_>>()
        )
    })?;
    assert_eq!(capped.path.as_deref(), Some("src/huge.ts"));
    assert!(matches!(
        capped.kind,
        AnalysisLimitationKind::LanguageScopeUnsupported
    ));
    assert!(
        matches!(
            capped.recovery.kind,
            AnalysisRecoveryKind::IncreaseConfiguredLimit
        ),
        "recovery must name the configured limit, got {:?}",
        capped.recovery.kind
    );
    assert!(
        capped
            .recovery
            .detail
            .contains("RIPR_TS_MAX_FILE_READ_BYTES"),
        "recovery must name the env knob: {}",
        capped.recovery.detail
    );
    Ok(())
}

/// Aggregate refusals must reach the same eight-path sample and true-total
/// summary as per-file refusals (#7868). Literal expectations independently
/// pin the advertised disclosure cap instead of deriving it from production.
#[test]
fn analyze_diff_bounds_workspace_budget_disclosure_with_true_total() -> Result<(), String> {
    let root = ts_unique_tempdir("workspace-budget-sample")?;
    let source = "// synthetic source padding exceeds the 32-byte workspace budget\nexport const value = 1;\n";
    assert!(
        source.len() > 32 && source.len() <= 1024,
        "fixture must trigger only the aggregate cap"
    );
    for index in (0..12).rev() {
        ts_write_file(&root.join(format!("src/pkg_{index:02}.ts")), source)?;
    }
    let options = ts_analysis_options(root.clone());
    let result = TypeScriptAdapter::analyze_diff_with_read_limits(
        &options,
        &[changed("src/entry.ts")],
        1024,
        32,
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    let disclosure = result
        .limitations
        .iter()
        .filter(|limitation| {
            limitation.bounded_detail.as_deref().is_some_and(|detail| {
                detail.starts_with("workspace_read_budget_exhausted:")
                    || detail.starts_with("typescript_read_limit_sampled:")
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(disclosure.len(), 9, "eight paths plus one summary");
    assert_eq!(
        disclosure
            .iter()
            .filter_map(|limitation| limitation.path.as_deref())
            .collect::<Vec<_>>(),
        vec![
            "src/pkg_00.ts",
            "src/pkg_01.ts",
            "src/pkg_02.ts",
            "src/pkg_03.ts",
            "src/pkg_04.ts",
            "src/pkg_05.ts",
            "src/pkg_06.ts",
            "src/pkg_07.ts"
        ],
    );
    for limitation in &disclosure[..8] {
        assert_eq!(limitation.affected_items, Some(1));
        assert_eq!(
            limitation.bounded_detail.as_deref(),
            Some(
                "workspace_read_budget_exhausted: per-run read budget exhausted with only 32 bytes remaining (RIPR_TS_MAX_WORKSPACE_READ_BYTES)"
            )
        );
    }
    let summary = disclosure[8];
    assert_eq!(summary.path, None);
    assert_eq!(summary.affected_items, Some(12));
    assert!(summary.bounded_detail.as_deref().is_some_and(|detail| {
        detail.starts_with(
            "typescript_read_limit_sampled: 12 workspace file(s) refused by read caps;",
        ) && detail.contains("4 further refused path(s)")
    }));
    for limitation in &disclosure {
        assert_eq!(
            limitation.kind,
            AnalysisLimitationKind::LanguageScopeUnsupported
        );
        assert_eq!(
            limitation.producer_stage,
            crate::analysis_outcome::AnalysisStage::LanguageAdapter
        );
        assert_eq!(
            limitation.recovery.kind,
            AnalysisRecoveryKind::IncreaseConfiguredLimit
        );
        assert_eq!(
            limitation.recovery.detail,
            "Raise RIPR_TS_MAX_FILE_READ_BYTES and/or RIPR_TS_MAX_WORKSPACE_READ_BYTES, then re-run the analysis."
        );
    }
    assert!(
        result.findings.is_empty(),
        "refused sources produce no findings"
    );
    Ok(())
}

/// #5022: a capped monorepo whose refused-file count exceeds the disclosure
/// sample cap must emit a bounded limitation count — a stable-sorted sample
/// of refused paths plus one summary entry carrying the true refused count —
/// instead of one limitation per refused file (up to the 20,000-file
/// discovery cap).
#[test]
fn analyze_diff_bounds_capped_read_disclosure_with_stable_sample_and_total() -> Result<(), String> {
    let root = ts_unique_tempdir("bounded-read-sample")?;
    let sample_cap = crate::analysis::language::read_limit_disclosure::MAX_READ_LIMIT_SAMPLE_PATHS;
    let total = sample_cap + 4;
    for index in 0..total {
        ts_write_file(
            &root.join(format!("src/pkg_{index:02}.ts")),
            &format!("export const value{index} = {};\n", "x".repeat(200)),
        )?;
    }

    let options = ts_analysis_options(root.clone());
    let result = TypeScriptAdapter::analyze_diff_with_read_limits(
        &options,
        &[changed("src/entry.ts")],
        64,
        DEFAULT_TS_MAX_WORKSPACE_READ_BYTES,
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    let sample = result
        .limitations
        .iter()
        .filter(|limitation| {
            limitation.path.is_some()
                && matches!(
                    &limitation.recovery.kind,
                    AnalysisRecoveryKind::IncreaseConfiguredLimit
                )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        sample.len(),
        sample_cap,
        "per-file disclosure is bounded to the sample, got {:?}",
        result
            .limitations
            .iter()
            .map(|limitation| limitation.bounded_detail.clone())
            .collect::<Vec<_>>()
    );
    assert!(
        sample.windows(2).all(|pair| pair[0].path <= pair[1].path),
        "sample paths must be sorted so repeated runs are byte-stable"
    );
    assert!(
        sample.iter().all(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("file_read_capped"))
        }),
        "sample entries keep the distinguishable refusal reason"
    );
    let summary = result
        .limitations
        .iter()
        .find(|limitation| {
            limitation.path.is_none()
                && limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.starts_with("typescript_read_limit_sampled:"))
        })
        .ok_or_else(|| {
            format!(
                "expected one folded summary limitation, got {:?}",
                result
                    .limitations
                    .iter()
                    .map(|limitation| limitation.bounded_detail.clone())
                    .collect::<Vec<_>>()
            )
        })?;
    let refused_total =
        u64::try_from(total).map_err(|err| format!("refused count overflows u64: {err}"))?;
    assert_eq!(
        summary.affected_items,
        Some(refused_total),
        "summary must carry the true refused count"
    );
    let detail = summary.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("not materialized in output"),
        "summary must state why the full per-file list is absent: {detail}"
    );
    assert!(
        summary
            .recovery
            .detail
            .contains("RIPR_TS_MAX_FILE_READ_BYTES"),
        "the recovery must name the env knob, got {}",
        summary.recovery.detail
    );
    Ok(())
}

#[test]
fn analyze_diff_does_not_count_excluded_or_generated_typescript_files() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-excluded-diff-{}-{stamp}",
        std::process::id()
    ));
    let source = "export function shippingFee(total: number) {\n  return total > 50 ? 0 : 5;\n}\n";
    for rel in [
        "src/ok.ts",
        "node_modules/pkg/index.ts",
        "dist/bundle.js",
        "vendor/lib.ts",
        "build/out.js",
        "coverage/report.ts",
        "src/client.generated.ts",
        "public/js/app.min.js",
        "packages/docs/components/ecosystem.ts",
    ] {
        let path = root.join(rel);
        let parent = path
            .parent()
            .ok_or_else(|| format!("missing parent for {rel}"))?;
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {}: {err}", parent.display()))?;
        std::fs::write(&path, source).map_err(|err| format!("write {}: {err}", path.display()))?;
    }
    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let changed_line = crate::analysis::diff::ChangedLine {
        line: 2,
        new_side_line: 2,
        text: "  return total >= 50 ? 0 : 5;".to_string(),
    };
    let changed_files = [
        "src/ok.ts",
        "node_modules/pkg/index.ts",
        "dist/bundle.js",
        "vendor/lib.ts",
        "build/out.js",
        "coverage/report.ts",
        "src/client.generated.ts",
        "public/js/app.min.js",
        "packages/docs/components/ecosystem.ts",
    ]
    .into_iter()
    .map(|path| ChangedFile {
        path: PathBuf::from(path),
        added_lines: vec![changed_line.clone()],
        removed_lines: Vec::new(),
    })
    .collect::<Vec<_>>();
    let result = adapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove temp workspace: {err}"))?;

    if result.changed_files != 1 {
        return Err(format!(
            "expected only src/ok.ts to count, got {} (by language {:?})",
            result.changed_files, result.changed_files_by_language
        ));
    }
    let excluded_finding = result.findings.iter().any(|finding| {
        finding.probe.location.file.components().any(|component| {
            matches!(
                component.as_os_str().to_str(),
                Some(
                    "node_modules"
                        | "dist"
                        | "vendor"
                        | "build"
                        | "coverage"
                        | "__generated__"
                        | "docs"
                )
            )
        }) || finding
            .probe
            .location
            .file
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.contains(".generated.") || name.ends_with(".min.js"))
    });
    if excluded_finding {
        return Err(format!(
            "excluded or generated change produced a finding: {:?}",
            result
                .findings
                .iter()
                .map(|finding| finding.probe.location.file.display().to_string())
                .collect::<Vec<_>>()
        ));
    }
    if !result
        .findings
        .iter()
        .any(|finding| finding.probe.location.file == Path::new("src/ok.ts"))
    {
        return Err(format!(
            "the src/ok.ts control change produced no finding; files were {:?}",
            result
                .findings
                .iter()
                .map(|finding| finding.probe.location.file.display().to_string())
                .collect::<Vec<_>>()
        ));
    }
    Ok(())
}

#[test]
fn analyze_diff_surfaces_over_limit_tsconfig_read_as_named_limitation() -> Result<(), String> {
    // An over-limit tsconfig.json must fail-close the alias map AND surface a
    // named limitation naming the env knob, so the missing alias resolution is
    // not silent (bounded_read.rs disclosure contract).
    let root = ts_unique_tempdir("capped-tsconfig-read")?;
    ts_write_file(&root.join("src/ok.ts"), "export const ok = 1;\n")?;
    let over_limit = vec![b'{'; (DEFAULT_TS_MAX_FILE_READ_BYTES + 1) as usize];
    std::fs::write(root.join("tsconfig.json"), over_limit)
        .map_err(|err| format!("write over-limit tsconfig fixture: {err}"))?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: true,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed("src/entry.ts")],
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    let capped = result.limitations.iter().find(|limitation| {
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("file_read_capped"))
    });
    let capped = capped.ok_or_else(|| {
        format!(
            "expected a named limitation for the over-limit tsconfig; got {:?}",
            result
                .limitations
                .iter()
                .map(|limitation| limitation.bounded_detail.clone())
                .collect::<Vec<_>>()
        )
    })?;
    assert!(
        capped
            .path
            .as_deref()
            .is_some_and(|path| path.ends_with("tsconfig.json")),
        "limitation path must name tsconfig.json, got {:?}",
        capped.path
    );
    assert!(
        matches!(
            capped.recovery.kind,
            AnalysisRecoveryKind::IncreaseConfiguredLimit
        ),
        "recovery must name the configured limit, got {:?}",
        capped.recovery.kind
    );
    assert!(
        capped
            .recovery
            .detail
            .contains("RIPR_TS_MAX_FILE_READ_BYTES"),
        "recovery must name the env knob: {}",
        capped.recovery.detail
    );
    Ok(())
}

#[test]
fn analyze_diff_surfaces_absolute_base_url_as_named_limitation() -> Result<(), String> {
    // An absolute compilerOptions.baseUrl cannot be anchored to the
    // workspace root by single-hop resolution. Alias lookup must fail
    // closed AND surface the named limitation
    // `typescript_base_url_absolute_unsupported` instead of silently
    // trimming the leading slash into a wrong in-root path.
    let root = ts_unique_tempdir("absolute-base-url")?;
    ts_write_file(&root.join("src/ok.ts"), "export const ok = 1;\n")?;
    ts_write_file(
        &root.join("tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":"/abs/base","paths":{"@/*":["src/*"]}}}"#,
    )?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: true,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed("src/entry.ts")],
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    let limited = result.limitations.iter().find(|limitation| {
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("typescript_base_url_absolute_unsupported"))
    });
    let limited = limited.ok_or_else(|| {
        format!(
            "expected the absolute-baseUrl named limitation; got {:?}",
            result
                .limitations
                .iter()
                .map(|limitation| limitation.bounded_detail.clone())
                .collect::<Vec<_>>()
        )
    })?;
    assert_eq!(limited.path.as_deref(), Some("tsconfig.json"));
    assert!(matches!(
        limited.kind,
        AnalysisLimitationKind::LanguageScopeUnsupported
    ));
    Ok(())
}

#[test]
fn analyze_repo_discloses_unreadable_root_instead_of_silent_empty() -> Result<(), String> {
    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: PathBuf::from("/nonexistent_workspace"),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Deep,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let result = adapter.analyze_repo(&options, &policy)?;
    assert!(result.findings.is_empty());
    assert_eq!(result.production_files, 0);
    // An unreadable workspace root can never back a complete zero: the
    // producer discloses the partial run on the shared channel.
    assert!(
        result
            .partial_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("workspace root could not be read")),
        "{:?}",
        result.partial_reason
    );
    Ok(())
}

/// Two identical added lines in the same owner collide on the
/// content-addressed probe id (path/family/owner/normalized expression,
/// no line number — classifier.rs). The adapter's post-hoc ordinal pass
/// must keep both findings distinct: the first keeps its id, the second
/// gets the `.2` suffix (mirror of the Rust path's `dedup_probe_ids`),
/// so the packet projection's `finding.id` dedupe fingerprint cannot
/// collapse two distinct changed lines into one.
#[test]
fn analyze_diff_dedups_colliding_probe_ids_for_identical_added_lines() -> Result<(), String> {
    let root = ts_unique_tempdir("probe-dedup")?;

    // Two identical `if (x > 0) {` guards in one owner function.
    ts_write_file(
        &root.join("src/lib.ts"),
        "export function classify(x: number): number {\n  if (x > 0) {\n    return 1;\n  }\n  if (x > 0) {\n    return 2;\n  }\n  return 0;\n}\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![
            crate::analysis::diff::ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "  if (x > 0) {".to_string(),
            },
            crate::analysis::diff::ChangedLine {
                line: 5,
                new_side_line: 5,
                text: "  if (x > 0) {".to_string(),
            },
        ],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    assert_eq!(
        result.findings.len(),
        2,
        "both identical added lines must produce a finding each"
    );
    let first = &result.findings[0];
    let second = &result.findings[1];
    assert_eq!(first.probe.location.line, 2, "findings stay in diff order");
    assert_eq!(second.probe.location.line, 5);
    assert_ne!(
        first.id, second.id,
        "colliding probe ids must be de-duped into distinct identities"
    );
    // Second occurrence carries the ordinal suffix on probe and finding id.
    let expected_second = format!("{}.2", first.probe.id.0);
    assert_eq!(
        second.probe.id.0, expected_second,
        "second occurrence must append the .2 collision suffix"
    );
    assert_eq!(
        second.id, second.probe.id.0,
        "finding id must track the de-duped probe id"
    );
    // First occurrence keeps its ordinal-1 id: the fp8 hex tail carries no
    // `.N` suffix (the id legitimately contains '.' from the file name, so
    // only the last colon-separated segment is checked).
    let tail = first.probe.id.0.rsplit(':').next().unwrap_or("");
    assert!(
        !tail.contains('.'),
        "ordinal-1 id must stay suffix-free, got {}",
        first.probe.id.0
    );
    Ok(())
}

/// Single-occurrence findings keep their ordinal-1 ids: the de-dup pass
/// must not perturb ids that occur once. This pins the stability of the
/// existing TS fixture goldens (e.g. `fixtures/typescript_strong_oracle`
/// pins `probe:src_discount.ts:typescript_preview:2396aec1`).
#[test]
fn analyze_diff_keeps_single_occurrence_probe_ids_stable() -> Result<(), String> {
    let root = ts_unique_tempdir("probe-stable")?;

    ts_write_file(
        &root.join("src/lib.ts"),
        "export function applyDiscount(amount: number, threshold: number): number {\n  if (amount >= threshold) {\n    return amount - 10;\n  }\n  return amount;\n}\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "  if (amount >= threshold) {".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    assert_eq!(result.findings.len(), 1);
    let finding = &result.findings[0];
    let owner = finding
        .probe
        .owner
        .as_ref()
        .ok_or_else(|| "expected a resolved owner".to_string())?;
    // Recompute the content-addressed id exactly as the adapter does;
    // ordinal 1 means no collision suffix.
    let expected = fingerprint_probe_id(
        "probe",
        "src_lib.ts",
        "typescript_preview",
        owner.0.as_str(),
        &normalize_expression("  if (amount >= threshold) {"),
        1,
    );
    assert_eq!(
        finding.probe.id, expected,
        "single-occurrence probe id must stay exactly the ordinal-1 id"
    );
    assert_eq!(finding.id, expected.0);
    Ok(())
}

#[test]
fn a_one_line_function_body_classifies_like_the_same_statement_on_its_own_line() {
    // #11487: formatting must not change the shape or the boundary.
    let one_line =
        "export function disc(a: number, t: number) { if (a >= t) { return 10 } return 0 }";
    let (family, delta) = classify_probe_shape(one_line);
    assert_eq!(family, ProbeFamily::Predicate);
    assert_eq!(delta, DeltaKind::Control);
    assert_eq!(
        typescript_boundary_discriminator(one_line),
        typescript_boundary_discriminator("  if (a >= t) {"),
    );
    assert!(typescript_boundary_discriminator(one_line).is_some());
    // Braces inside the parameter annotation are not the body.
    let annotated = "function f(o: { a: number }, t: number): boolean { return o.a > t }";
    assert_eq!(
        typescript_boundary_discriminator(annotated),
        typescript_boundary_discriminator("return o.a > t"),
    );
    // A signature whose body continues on later lines has nothing to read
    // after the brace, so it yields no boundary of its own.
    assert_eq!(
        typescript_boundary_discriminator("export function disc(a: number, t: number) {"),
        None
    );
}

#[test]
fn a_one_line_function_returned_comparison_is_its_boundary_like_its_own_line() {
    // #17361: the closing brace of the one-line body must not hide the
    // returned comparison, or `> 1` -> `>= 1` reads as a return value and an
    // exact oracle at a non-boundary input is credited as exposed.
    for (one_line, own_line) in [
        (
            "export function f(a: number) { return a >= 1; }",
            "    return a >= 1;",
        ),
        ("function f(a) { return a > 1 }", "    return a > 1"),
        (
            "export async function ok(total: number): Promise<boolean> { return total <= limit; }",
            "    return total <= limit;",
        ),
    ] {
        assert_eq!(
            classify_probe_shape(one_line),
            (ProbeFamily::Predicate, DeltaKind::Control),
            "{one_line}"
        );
        assert_eq!(
            classify_probe_shape(one_line),
            classify_probe_shape(own_line),
            "{one_line}"
        );
        assert_eq!(
            typescript_boundary_discriminator(one_line),
            typescript_boundary_discriminator(own_line),
            "{one_line}"
        );
        assert!(
            typescript_boundary_discriminator(one_line).is_some(),
            "{one_line}"
        );
    }
    // Equality and compound returns stay return values in either layout.
    for (one_line, own_line) in [
        (
            "export function f(a: number) { return a === 1; }",
            "    return a === 1;",
        ),
        (
            "export function f(a: number) { return a > 1 && ready; }",
            "    return a > 1 && ready;",
        ),
    ] {
        assert_eq!(
            classify_probe_shape(one_line),
            (ProbeFamily::ReturnValue, DeltaKind::Value),
            "{one_line}"
        );
        assert_eq!(
            classify_probe_shape(one_line),
            classify_probe_shape(own_line),
            "{one_line}"
        );
    }
}

#[test]
fn one_line_function_reading_does_not_claim_lookalikes_or_unchanged_guards() {
    use super::probe_shape::{inline_guard_condition, one_line_function_body};
    // `function` must be a whole keyword (reviewer finding on #11564).
    for line in [
        "functionality(a) { if (a > 1) { return 2 } }",
        "functionHandler = (a) => { if (a > 1) { return 2 } }",
    ] {
        assert_eq!(one_line_function_body(line), line, "{line}");
    }
    // A generator is a function.
    assert_ne!(
        one_line_function_body("function* g(a) { if (a > 1) { yield 2 } }"),
        "function* g(a) { if (a > 1) { yield 2 } }"
    );
    // The unchanged-guard check sees through the function head, so an edit
    // to the statement after the guard is not credited at the guard's
    // threshold.
    let old = "function f(n: number) { if (n > 100) return n - 20; return 0 }";
    let new = "function f(n: number) { if (n > 100) return n - 21; return 0 }";
    assert!(inline_guard_condition(new).is_some());
    assert_eq!(inline_guard_condition(old), inline_guard_condition(new));
}

#[test]
fn one_line_function_first_statement_is_parseable_on_its_own() {
    use super::probe_shape::one_line_function_first_statement as first;
    assert_eq!(
        first("export function d(a: number, t: number) { if (a >= t) { return 10 } return 0 }"),
        "if (a >= t) { return 10 }"
    );
    assert_eq!(
        first("function f(o: { a: number }, t: number): boolean { return o.a > t }"),
        "return o.a > t"
    );
    // A brace inside a string does not close the consequent early.
    assert_eq!(
        first("function f(a) { if (a > 1) { return \"}\" } return 0 }"),
        "if (a > 1) { return \"}\" }"
    );
    // Not a one-line function: unchanged.
    assert_eq!(first("  if (a >= t) {"), "  if (a >= t) {");
}

#[test]
fn classify_probe_shape_recognises_if_predicate() {
    let (family, delta) = classify_probe_shape("    if (amount >= threshold) {");
    assert_eq!(family, ProbeFamily::Predicate);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn classify_probe_shape_recognises_else_if_predicate() {
    let (family, delta) = classify_probe_shape("    } else if (amount === 0) {");
    assert_eq!(family, ProbeFamily::Predicate);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn classify_probe_shape_recognises_return_value() {
    let (family, delta) = classify_probe_shape("    return amount - 10;");
    assert_eq!(family, ProbeFamily::ReturnValue);
    assert_eq!(delta, DeltaKind::Value);
}

#[test]
fn classify_probe_shape_reads_a_returned_ternary_as_its_condition_boundary() {
    // A `>=` -> `>` change in the condition is witnessed only at
    // `total == 100`; as `return_value`, any exact oracle such as
    // `expect(discount(500)).toBe(450)` read it as exposed.
    let line = "    return total > 100 ? total * 0.9 : total;";
    assert_eq!(
        classify_probe_shape(line),
        (ProbeFamily::Predicate, DeltaKind::Control)
    );
    assert_eq!(
        typescript_boundary_discriminator(line).as_deref(),
        Some("total == 100")
    );
    // Only the condition is the boundary: a comparison in an arm does not
    // select the branch.
    let arm = "    return ready ? amount >= LIMIT : false;";
    assert_eq!(classify_probe_shape(arm).0, ProbeFamily::Predicate);
    assert_eq!(typescript_boundary_discriminator(arm), None);
    // A quoted ` ? ` in the condition and a quoted ` : ` in an arm do not
    // move the split.
    let quoted = "    return kind === 'a ? b' ? 1 : 0;";
    assert_eq!(classify_probe_shape(quoted).0, ProbeFamily::Predicate);
    // The split must hand the same condition to the boundary reader as the
    // `if` form does.
    assert_eq!(
        typescript_boundary_discriminator(quoted),
        typescript_boundary_discriminator("    if (kind === 'a ? b') {")
    );
    let quoted_arm = "    return total > 100 ? 'x : y' : 'z';";
    assert_eq!(
        typescript_boundary_discriminator(quoted_arm).as_deref(),
        Some("total == 100")
    );
    // `??`, `?.`, and a `?` inside a string are not conditionals.
    for line in [
        "    return total ?? 0;",
        "    return order?.total;",
        "    return \"a ? b : c\";",
        "    return ok ? value",
        "    return ok ? 'x : y'",
    ] {
        assert_eq!(
            classify_probe_shape(line),
            (ProbeFamily::ReturnValue, DeltaKind::Value),
            "{line}"
        );
    }
}

/// #11256: a quoted operand is one operand, and an operator inside a string
/// literal is no comparison.
#[test]
fn boundary_discriminator_is_faithful_or_withheld() {
    // A plain quoted literal is named whole.
    assert_eq!(
        typescript_boundary_discriminator("  if (arg === \"stop\") {").as_deref(),
        Some("arg == \"stop\"")
    );
    assert_eq!(
        typescript_boundary_discriminator("  if (\"stop\" === arg) {").as_deref(),
        Some("\"stop\" == arg")
    );
    // A literal holding `-` or a space was cut at that character (`arg == "`).
    for line in [
        "  if (arg !== \"--\") {",
        "  if (\"--\" === arg) {",
        "  if (mode === \"a b\") {",
        "  if (mode === 'a-b') {",
        "  if (mode === \"unterminated) {",
    ] {
        assert_eq!(typescript_boundary_discriminator(line), None, "{line}");
    }
    // A comparison-looking operator inside a string, or an arrow, is not a
    // second comparison.
    assert_eq!(
        typescript_boundary_discriminator("  if (total >= 100 && ready) {").as_deref(),
        Some("total == 100")
    );
    assert_eq!(
        typescript_boundary_discriminator("  if (kind === \"a>=b\") {").as_deref(),
        None,
        "an unsimple literal is withheld"
    );
    assert_eq!(
        typescript_boundary_discriminator("  if (kind === \"ab\" && ok) {").as_deref(),
        Some("kind == \"ab\"")
    );
    // Through the changed-comparison selection the production path uses: the
    // `--` edit names no discriminator (it was `arg == "`), and the compound
    // edit names its own comparison, not the neighbouring `typeof` test.
    let narrowed = |old: &str, new: &str| {
        typescript_boundary_discriminator(&typescript_changed_boundary_text(
            Path::new("src/_parser.ts"),
            &ProbeFamily::Predicate,
            Some(old),
            new,
        ))
    };
    assert_eq!(
        narrowed("    if (arg === \"--\") {", "    if (arg !== \"--\") {"),
        None
    );
    assert_eq!(
        narrowed("    if (arg === \"stop\") {", "    if (arg !== \"stop\") {").as_deref(),
        Some("arg == \"stop\"")
    );
    assert_eq!(
        narrowed(
            "    if (type === \"boolean\" && typeof value === \"string\") {",
            "    if (type !== \"boolean\" && typeof value === \"string\") {"
        )
        .as_deref(),
        Some("type == \"boolean\"")
    );
}

#[test]
fn boundary_discriminator_reads_the_condition_of_a_one_line_guard_statement() {
    // `if (cond) return x;` is the same boundary as the braced form; the
    // statement after the closing paren must not leak into the right operand.
    for (line, boundary) in [
        ("  if (total > 100) return total - 10;", "total == 100"),
        ("  if (total >= 100) return total - 10;", "total == 100"),
        ("  } else if (count <= 3) return 0;", "count == 3"),
        ("  while (retries < 5) retries += 1;", "retries == 5"),
        ("  if (total > 100) { return 1; }", "total == 100"),
    ] {
        assert_eq!(
            typescript_boundary_discriminator(line).as_deref(),
            Some(boundary),
            "{line}"
        );
    }
    // A call in the condition stays fail-closed, and a quoted paren stays an
    // unsimple operand rather than ending the group early.
    for line in [
        "  if (limit(total) > 100) return 1;",
        "  if (kind === \"a)\") return 1;",
    ] {
        assert_eq!(typescript_boundary_discriminator(line), None, "{line}");
    }
    // A compound or arithmetic condition is not one comparison, so the inline
    // form stays unparsed: a test at the threshold may skip the branch.
    for line in [
        "  if (enabled && total >= 100) return 1;",
        "  if (total >= 100 || force) return 1;",
        "  if (total + 1 > 100) return 1;",
    ] {
        assert_eq!(typescript_boundary_discriminator(line), None, "{line}");
    }
    // A statement-only edit leaves the guard's condition unchanged.
    assert_eq!(
        inline_guard_condition("  if (total > 100) return total - 20;"),
        inline_guard_condition("  if (total  > 100)  return total - 10;"),
    );
    assert_ne!(
        inline_guard_condition("  if (total > 100) return total - 10;"),
        inline_guard_condition("  if (total >= 100) return total - 10;"),
    );
    assert_eq!(inline_guard_condition("  if (total > 100) {"), None);
    // The braced and wrapped forms keep their existing answer.
    assert_eq!(
        typescript_boundary_discriminator("  if (total > 100) {").as_deref(),
        Some("total == 100")
    );
}

#[test]
fn classify_probe_shape_reads_a_declared_arrow_and_paren_ternary_as_its_condition_boundary() {
    // A concise arrow body and a parenthesized ternary are the same
    // conditional as `return cond ? a : b`: only `total == 100` flips them.
    for line in [
        "export const tax = (total: number): number => (total > 100 ? total * 2 : total * 3);",
        "export const tax = (total: number): number => total > 100 ? total * 2 : total * 3;",
        "const tax = async (total: number) => total > 100 ? total * 2 : total * 3;",
        "    return (total > 100 ? total * 2 : total * 3);",
    ] {
        assert_eq!(
            classify_probe_shape(line).0,
            ProbeFamily::Predicate,
            "{line}"
        );
        assert_eq!(
            typescript_boundary_discriminator(line).as_deref(),
            Some("total == 100"),
            "{line}"
        );
    }
    // A balanced parenthesized condition is not unwrapped: it stays
    // unparsed (fail closed), as it did before arrow bodies were read.
    assert_eq!(
        typescript_boundary_discriminator("    return (total > 100) ? 1 : 2;"),
        None
    );
    // Not a declared body: a callback arrow in a call, a block body, and an
    // arm comparison read no condition boundary from the arrow form.
    for line in [
        "const totals = rows.map((row) => row.total > 100 ? 1 : 2);",
        "export const tax = (total: number) => { return total > 100 ? 1 : 2; };",
        "export const ready = (total: number) => total > 100;",
        "const { fmt = (x) => x > 1 ? 'a' : 'b' } = opts;",
        "export function f(cb = (x) => x > 1 ? 1 : 2) {",
        "export function g(cb = x => x > 1 ? 1 : 2) {",
        "const f = (a) => (b) => b > 1 ? a : b;",
        "const x = (a) ? n => n > 1 ? 1 : 2 : d;",
        "const s = (x) + \" => a > 1 ? b : c\";",
        "const m = (kind) + ' => n > 1 ? a : b';",
        "return (a) => a > 1 ? x : y;",
        "return ((a) => a > 1 ? x : y);",
    ] {
        assert_eq!(typescript_boundary_discriminator(line), None, "{line}");
    }
}

#[test]
fn classify_probe_shape_reads_a_returned_comparison_as_its_boundary() {
    // `expect(isLarge(500)).toBe(true)` holds before and after `>=` -> `>`.
    let line = "    return total > 100;";
    assert_eq!(
        classify_probe_shape(line),
        (ProbeFamily::Predicate, DeltaKind::Control)
    );
    assert_eq!(
        typescript_boundary_discriminator(line).as_deref(),
        Some("total == 100")
    );
    // Equality, computed operands, arrows and compound conditions stay
    // return values.
    for line in [
        "    return total === 100;",
        "    return items.length() > 0;",
        "    return total + 1 > limit;",
        "    return (x) => x > 1;",
        "    return total > 100 && ready;",
    ] {
        assert_eq!(
            classify_probe_shape(line),
            (ProbeFamily::ReturnValue, DeltaKind::Value),
            "{line}"
        );
    }
}

#[test]
fn classify_probe_shape_recognises_bare_return() {
    let (family, delta) = classify_probe_shape("    return;");
    assert_eq!(family, ProbeFamily::ReturnValue);
    assert_eq!(delta, DeltaKind::Value);
}

#[test]
fn classify_probe_shape_recognises_throw_error_path() {
    let (family, delta) = classify_probe_shape("    throw new Error('out of range');");
    assert_eq!(family, ProbeFamily::ErrorPath);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn classify_probe_shape_recognises_promise_reject_error_path() {
    let (family, delta) = classify_probe_shape("    return Promise.reject(new Error('boom'));");
    assert_eq!(family, ProbeFamily::ErrorPath);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn classify_probe_shape_recognises_return_await_promise_reject_error_path() {
    let (family, delta) =
        classify_probe_shape("    return await Promise.reject(new Error('boom'));");
    assert_eq!(family, ProbeFamily::ErrorPath);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn classify_probe_shape_recognises_bare_await_promise_reject_error_path() {
    let (family, delta) = classify_probe_shape("    await Promise.reject(new Error('boom'));");
    assert_eq!(family, ProbeFamily::ErrorPath);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn classify_probe_shape_recognises_field_construction() {
    let (family, delta) = classify_probe_shape("    this.count = next;");
    assert_eq!(family, ProbeFamily::FieldConstruction);
    assert_eq!(delta, DeltaKind::Value);
}

#[test]
fn classify_probe_shape_recognises_side_effect_call() {
    let (family, delta) = classify_probe_shape("    logger.record(event);");
    assert_eq!(family, ProbeFamily::SideEffect);
    assert_eq!(delta, DeltaKind::Effect);
}

#[test]
fn classify_probe_shape_recognises_await_side_effect_call() {
    let (family, delta) = classify_probe_shape("    await logger.flush();");
    assert_eq!(family, ProbeFamily::SideEffect);
    assert_eq!(delta, DeltaKind::Effect);
}

#[test]
fn classify_probe_shape_recognises_ternary_as_predicate() {
    let (family, delta) = classify_probe_shape("    amount >= threshold ? amount - 10 : amount;");
    assert_eq!(family, ProbeFamily::Predicate);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn classify_probe_shape_falls_through_to_predicate_default_for_const_decl() {
    // `const` declarations do not match a specific family in the
    // preview adapter; conservative fall-through keeps the historical
    // owner+test sub-slice default (#777) rather than guessing.
    let (family, delta) =
        classify_probe_shape("    const total = applyDiscount(amount, threshold);");
    assert_eq!(family, ProbeFamily::Predicate);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn classify_change_emits_predicate_probe_fact_discriminator() -> Result<(), String> {
    let finding = classify_weak_direct_line("    if (amount >= threshold) {")?;

    assert_eq!(finding.probe.family, ProbeFamily::Predicate);
    assert!(
        finding
            .probe
            .expected_sinks
            .contains(&"branch result".to_string())
    );
    assert!(
        finding
            .probe
            .required_oracles
            .contains(&"boundary input".to_string())
    );
    assert!(finding.flow_sinks.is_empty());
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["amount == threshold"]
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry == "missing_discriminator: amount == threshold")
    );
    Ok(())
}

/// #17566: a one-line object literal whose old and new lines differ in one
/// field names that field in the missing check, not the literal's first
/// field. Two changed fields keep the line-text reading.
#[test]
fn missing_check_names_the_changed_field_of_a_one_line_object() -> Result<(), String> {
    let owner = "export function render(name: string) {\n  return { tag: 'div', text: `Hello ${name}` };\n}\n";
    let test = |oracle: &str| {
        format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ render }} from '../src/render';\n\ntest('renders', () => {{\n  {oracle}\n}});\n"
        )
    };
    let finding_for =
        |label: &str, oracle: &str, old: &str, new: &str| -> Result<Finding, String> {
            let root = ts_unique_tempdir(label)?;
            ts_write_file(&root.join("src/render.ts"), &owner.replace(old, new))?;
            ts_write_file(&root.join("tests/render.test.ts"), &test(oracle))?;
            let line = |text: &str| crate::analysis::diff::ChangedLine {
                line: 2,
                text: owner.lines().nth(1).unwrap_or_default().replace(old, text),
                new_side_line: 2,
            };
            let changed = ChangedFile {
                path: PathBuf::from("src/render.ts"),
                added_lines: vec![line(new)],
                removed_lines: vec![line(old)],
            };
            let result = TypeScriptAdapter.analyze_diff(
                &ts_analysis_options(root.clone()),
                &OraclePolicy::default(),
                &[changed],
            );
            let _ = std::fs::remove_dir_all(&root);
            let finding = result?
                .findings
                .into_iter()
                .next()
                .ok_or_else(|| format!("{label}: expected a finding"))?;
            assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
            Ok(finding)
        };
    let truthy = "expect(render('bo')).toBeTruthy();";
    let values = |label: &str, old: &str, new: &str| -> Result<Vec<String>, String> {
        Ok(missing_discriminator_values(&finding_for(
            label, truthy, old, new,
        )?))
    };
    assert_eq!(
        values("changed-field-text", "Hello", "Hi")?,
        vec!["text == `Hi ${name}`"]
    );
    assert_eq!(
        values("changed-field-tag", "'div'", "'span'")?,
        vec!["tag == 'span'"]
    );
    assert_eq!(
        values(
            "changed-field-both",
            "tag: 'div', text: `Hello",
            "tag: 'span', text: `Hi"
        )?,
        vec!["tag == 'span'"],
        "two changed fields keep the first-field reading"
    );
    // A strong assertion on the unchanged sibling `tag`: the limitation that
    // names the changed sink names `text`'s new value, not `'div'`.
    let sibling = finding_for(
        "changed-field-sibling-oracle",
        "expect(render('bo').tag).toBe('div');",
        "Hello",
        "Hi",
    )?;
    let sink_line = sibling
        .missing
        .iter()
        .find(|line| line.contains("changed value sinks to"))
        .ok_or_else(|| {
            format!(
                "expected a changed-sink limitation in {:?}",
                sibling.missing
            )
        })?;
    assert!(sink_line.contains("(``Hi ${name}``)"), "{sink_line}");
    assert!(!sink_line.contains("'div'"), "{sink_line}");
    Ok(())
}

#[test]
fn classify_change_emits_return_value_probe_fact_discriminator() -> Result<(), String> {
    let finding = classify_weak_direct_line("    return amount - discount;")?;

    assert_eq!(finding.probe.family, ProbeFamily::ReturnValue);
    assert_eq!(finding.flow_sinks.len(), 1);
    assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["return value == amount - discount"]
    );
    assert_eq!(
        finding.activation.missing_discriminators[0]
            .flow_sink
            .as_ref()
            .map(|sink| &sink.kind),
        Some(&FlowSinkKind::ReturnValue)
    );
    Ok(())
}

#[test]
fn classify_change_omits_return_value_discriminator_for_bare_return() -> Result<(), String> {
    let finding = classify_weak_direct_line("    return;")?;

    assert_eq!(finding.probe.family, ProbeFamily::ReturnValue);
    assert_eq!(finding.flow_sinks.len(), 1);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding
            .evidence
            .iter()
            .all(|entry| !entry.starts_with("missing_discriminator:"))
    );
    Ok(())
}

#[test]
fn classify_change_emits_error_path_probe_fact_discriminator() -> Result<(), String> {
    let finding = classify_weak_direct_line("    throw new RangeError(\"too low\");")?;

    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath);
    assert_eq!(finding.flow_sinks.len(), 1);
    assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::ErrorVariant);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["throws RangeError matching \"too low\""]
    );
    Ok(())
}

#[test]
fn classify_change_omits_error_discriminator_for_generic_throw_identifier() -> Result<(), String> {
    let finding = classify_weak_direct_line("    throw err;")?;

    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath);
    assert_eq!(finding.flow_sinks.len(), 1);
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

#[test]
fn classify_change_omits_error_discriminator_for_generic_rejected_identifier() -> Result<(), String>
{
    let finding = classify_weak_direct_line("    return Promise.reject(err);")?;

    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath);
    assert_eq!(finding.flow_sinks.len(), 1);
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

#[test]
fn classify_change_emits_field_construction_probe_fact_discriminator() -> Result<(), String> {
    let finding = classify_weak_direct_line("    profile.status = nextStatus;")?;

    assert_eq!(finding.probe.family, ProbeFamily::FieldConstruction);
    assert_eq!(finding.flow_sinks.len(), 1);
    assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::StructField);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["profile.status == nextStatus"]
    );
    Ok(())
}

#[test]
fn classify_change_omits_field_discriminator_for_computed_field_assignment() -> Result<(), String> {
    let finding = classify_weak_direct_line("    profile[key] = nextStatus;")?;

    assert_eq!(finding.probe.family, ProbeFamily::FieldConstruction);
    assert!(finding.flow_sinks.is_empty());
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

#[test]
fn classify_change_emits_object_literal_field_probe_fact_discriminator() -> Result<(), String> {
    let finding = classify_weak_direct_line("    return { status: nextStatus, total };")?;

    assert_eq!(finding.probe.family, ProbeFamily::FieldConstruction);
    assert_eq!(finding.flow_sinks.len(), 1);
    assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::StructField);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["status == nextStatus"]
    );
    Ok(())
}

#[test]
fn classify_change_omits_object_field_discriminator_for_computed_object_key() -> Result<(), String>
{
    let finding = classify_weak_direct_line("    return { [key]: nextStatus, total };")?;

    assert_eq!(finding.probe.family, ProbeFamily::FieldConstruction);
    assert!(finding.flow_sinks.is_empty());
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

#[test]
fn classify_change_emits_call_side_effect_probe_fact_discriminator() -> Result<(), String> {
    let finding = classify_weak_direct_line("    audit.record(status);")?;

    assert_eq!(finding.probe.family, ProbeFamily::SideEffect);
    assert_eq!(finding.flow_sinks.len(), 1);
    assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::CallEffect);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["call audit.record includes status"]
    );
    assert!(
        missing_discriminator_values(&finding)
            .iter()
            .all(|value| !value.contains("mock interaction"))
    );
    Ok(())
}

#[test]
fn classify_change_emits_mock_interaction_probe_fact_discriminator() -> Result<(), String> {
    let finding = classify_weak_direct_line("    mockSend(payload);")?;

    assert_eq!(finding.probe.family, ProbeFamily::SideEffect);
    assert_eq!(finding.flow_sinks.len(), 1);
    assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::CallEffect);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["mock interaction mockSend called with payload"]
    );
    Ok(())
}

#[test]
fn classify_change_uses_call_effect_wording_for_console_log_without_literal() -> Result<(), String>
{
    let finding = classify_weak_direct_line("    console.log(status);")?;

    assert_eq!(finding.probe.family, ProbeFamily::SideEffect);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["call console.log includes status"]
    );
    assert!(
        missing_discriminator_values(&finding)
            .iter()
            .all(|value| !value.contains("log contains"))
    );
    Ok(())
}

#[test]
fn classify_change_omits_probe_facts_for_ambiguous_const_expression() -> Result<(), String> {
    let finding = classify_weak_direct_line("    const total = applyDiscount(amount, threshold);")?;

    // #14381: analysis keeps the ambiguous fallback; only the presented
    // family and delta read as a value for a plain value declaration.
    assert!(
        !classify_probe_shape_detail("    const total = applyDiscount(amount, threshold);")
            .specific
    );
    assert_eq!(finding.probe.family, ProbeFamily::ReturnValue);
    assert_eq!(finding.probe.delta, DeltaKind::Value);
    assert!(finding.probe.expected_sinks.is_empty());
    assert!(finding.probe.required_oracles.is_empty());
    assert!(finding.flow_sinks.is_empty());
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry == "probe_fact: ambiguous_fallback")
    );
    Ok(())
}

/// #14381: an unrecognised declaration whose initializer tests a condition
/// keeps the conservative predicate presentation.
#[test]
fn classify_change_keeps_predicate_for_ambiguous_conditional_declaration() -> Result<(), String> {
    let line = "    const ready = !pending;";
    assert!(!classify_probe_shape_detail(line).specific);
    let finding = classify_weak_direct_line(line)?;

    assert_eq!(finding.probe.family, ProbeFamily::Predicate);
    assert_eq!(finding.probe.delta, DeltaKind::Control);
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry == "probe_fact: ambiguous_fallback")
    );
    Ok(())
}

/// #14381: the closed recognizer for a plain single-name value declaration.
#[test]
fn plain_value_declaration_recognizer_is_closed() {
    for line in [
        "    const desc = Object.getOwnPropertyDescriptor(raw, key);",
        "  let total: number = base - bonus;",
        "var label = `name: ok`;",
        "  const cache: Map<string, number> = new Map();",
        "  const first = items[0]?.name;",
        "  const text = \"a > b\";",
        "  const $el = query('#root');",
        "  const quoted = 'it\\'s > x';",
        "  const spaced =\tbase\t-\tbonus;",
        "  export const desc = Object.getOwnPropertyDescriptor(raw, key);",
        "  const total = sum(items.map(price));",
    ] {
        assert!(
            is_typescript_plain_value_declaration(line),
            "`{line}` is a plain value declaration"
        );
    }
    for line in [
        "  const ok = a > b;",
        "  const same = a === b;",
        "  const ready = !pending;",
        "  const pick = flag ? a : b;",
        "  const both = a && b;",
        "  const either = a || b;",
        "  const fallback = value ?? 0;",
        "  const f = (x) => x + 1;",
        "  const v = await load();",
        "  const has = key in obj;",
        "  const isDate = value instanceof Date;",
        "  const kind = typeof value;",
        "  const { a, b } = obj;",
        "  const [head] = list;",
        "  const shape = {",
        "  const value = compute(a,",
        "  const x = 1; const y = 2;",
        "  total = base - bonus;",
        "  if (x) {",
        "  const handler = function () {};",
        "  const g = a = b;",
        "  const message = isError",
        "  const $el = query('#root')",
        "  const x = compute(a); // a > b",
        "  const re = /'/;",
        "  const label = `${ready ? 'yes' : 'no'}`;",
        "  const shown = `${count} items`;",
        "  const present = key\tin\tobj;",
        "  const kind = typeof\tvalue;",
        "  const sum = a /* note */ + b;",
        "  const kind = typeof(value);",
        "  const has = key in(obj);",
        "  const has = (key)in obj;",
        "  const v = await(load());",
        "  export const ok = a > b;",
        "  export default value;",
    ] {
        assert!(
            !is_typescript_plain_value_declaration(line),
            "`{line}` must keep the conservative predicate presentation"
        );
    }
}

/// #14381: a recognised (specific) shape is presented unchanged, and only the
/// ambiguous predicate fallback is re-presented.
#[test]
fn presented_shape_rewrites_only_the_ambiguous_fallback() {
    let declaration = "    const desc = Object.getOwnPropertyDescriptor(raw, key);";
    assert_eq!(
        presented_typescript_shape(&TypeScriptProbeShape::ambiguous_fallback(), declaration),
        (ProbeFamily::ReturnValue, DeltaKind::Value)
    );
    let specific = TypeScriptProbeShape::new(ProbeFamily::Predicate, DeltaKind::Control);
    assert_eq!(
        presented_typescript_shape(&specific, declaration),
        (ProbeFamily::Predicate, DeltaKind::Control)
    );
    assert_eq!(
        presented_typescript_shape(
            &TypeScriptProbeShape::ambiguous_fallback(),
            "  const ok = a > b;"
        ),
        (ProbeFamily::Predicate, DeltaKind::Control)
    );
}

#[test]
fn classify_change_omits_probe_facts_for_ambiguous_computed_member_call() -> Result<(), String> {
    let finding = classify_weak_direct_line("    handlers[name](payload);")?;

    assert_eq!(finding.probe.family, ProbeFamily::SideEffect);
    assert!(finding.flow_sinks.is_empty());
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_static_limit(
        &finding,
        StaticLimitKind::DynamicDispatch,
        "dynamic_dispatch",
    );
    Ok(())
}

#[test]
fn classify_change_surfaces_metaprogramming_static_limit() -> Result<(), String> {
    let finding = classify_weak_direct_line("    return new Proxy(target, handler);")?;

    assert_eq!(finding.probe.family, ProbeFamily::ReturnValue);
    assert_static_limit(
        &finding,
        StaticLimitKind::Metaprogramming,
        "metaprogramming",
    );
    Ok(())
}

#[test]
fn classify_change_does_not_surface_static_limits_from_string_literals() -> Result<(), String> {
    let proxy_string = classify_weak_direct_line("    return \"Proxy(\";")?;
    let computed_string = classify_weak_direct_line("    return \"actions[key](\";")?;

    assert_eq!(proxy_string.static_limit_kind, None);
    assert_eq!(computed_string.static_limit_kind, None);
    Ok(())
}

#[test]
fn classify_change_surfaces_decorator_indirection_static_limit() -> Result<(), String> {
    let mut owner = test_owner("save", "src/service.ts");
    owner.decorated = true;
    let test = weak_direct_test_for("save");
    let finding = classify_change(
        Path::new("src/service.ts"),
        2,
        "    return value;",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected decorated owner finding".to_string())?;

    assert_static_limit(
        &finding,
        StaticLimitKind::DecoratorIndirection,
        "decorator_indirection",
    );
    Ok(())
}

#[test]
fn extract_owners_marks_class_method_as_decorated_when_class_is_decorated() {
    let owners = extract_owners(
        Path::new("src/service.ts"),
        r#"@sealed
class Service {
    save(value: string) {
        return value;
    }
}
"#,
    );

    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].name, "save");
    assert!(owners[0].decorated);
}

#[test]
fn classify_change_surfaces_missing_import_graph_static_limit() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.ts"),
        r#"import { normalizeTotal } from "./math";

export function discountedTotal(amount: number): number {
    return normalizeTotal(amount);
}
"#,
    );
    let test = weak_direct_test_for("discountedTotal");
    let finding = classify_change(
        Path::new("src/pricing.ts"),
        4,
        "    return normalizeTotal(amount);",
        &owners,
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected imported-symbol finding".to_string())?;

    assert_static_limit(
        &finding,
        StaticLimitKind::MissingImportGraph,
        "missing_import_graph",
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("normalizeTotal"))
    );
    Ok(())
}

#[test]
fn classify_change_omits_discriminator_for_call_shaped_predicate_operand() -> Result<(), String> {
    let finding = classify_weak_direct_line("    if (input.trim() === \"\") {")?;

    assert_eq!(finding.probe.family, ProbeFamily::Predicate);
    assert!(finding.flow_sinks.is_empty());
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

#[test]
fn classify_change_omits_probe_facts_for_heuristic_only_related_test() -> Result<(), String> {
    let owner = test_owner("applyDiscount", "src/lib.ts");
    let test = heuristic_name_test_for("applyDiscount");
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected heuristic TypeScript preview finding".to_string())?;

    assert!(matches!(finding.class, ExposureClass::WeaklyExposed));
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("heuristic only"))
    );
    Ok(())
}

#[test]
fn extract_tests_collects_vi_mock_paths_in_file() {
    let source = r#"
import { vi } from "vitest";
vi.mock("./api");
vi.mock("./logger");
test("alpha", () => {
    expect(applyDiscount(50, 100)).toBe(50);
});
"#;
    let tests = extract_tests(Path::new("tests/lib.test.ts"), source);
    assert_eq!(tests.len(), 1);
    assert_eq!(
        tests[0].mocks_in_file,
        vec!["./api".to_string(), "./logger".to_string()]
    );
}

#[test]
fn extract_tests_collects_jest_mock_paths_in_file() {
    let source = r#"
jest.mock("./repository");
test("alpha", () => {
    expect(applyDiscount(50, 100)).toBe(50);
});
"#;
    let tests = extract_tests(Path::new("tests/lib.test.ts"), source);
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].mocks_in_file, vec!["./repository".to_string()]);
}

#[test]
fn extract_tests_collects_mock_paths_in_try_finally() {
    // Every try-statement arm (block, handler, finalizer) must be walked:
    // a `jest.mock` hoisted into a `finally` block still counts (#4103).
    let source = r#"
test("alpha", () => {
    try {
        jest.mock("./repository");
    } finally {
        jest.mock("./service");
    }
    expect(applyDiscount(50, 100)).toBe(50);
});
"#;
    let tests = extract_tests(Path::new("tests/lib.test.ts"), source);
    assert_eq!(tests.len(), 1);
    assert_eq!(
        tests[0].mocks_in_file,
        vec!["./repository".to_string(), "./service".to_string()]
    );
}

#[test]
fn extract_tests_returns_empty_mock_list_when_no_mock_call() {
    let source = r#"
test("alpha", () => {
    expect(applyDiscount(50, 100)).toBe(50);
});
"#;
    let tests = extract_tests(Path::new("tests/lib.test.ts"), source);
    assert_eq!(tests.len(), 1);
    assert!(tests[0].mocks_in_file.is_empty());
}

#[test]
fn collect_related_mock_paths_dedups_across_tests_in_same_file() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = vec![
        TypeScriptTest {
            name: "alpha".to_string(),
            local_name: "alpha".to_string(),
            describe_names: Vec::new(),
            file: PathBuf::from("tests/lib.test.ts"),
            line: 1,
            reach_body_text: None,
            body_text: "applyDiscount(1, 2)".to_string(),
            assertions: Vec::new(),
            type_only_import_locals: Default::default(),
            mocks_in_file: vec!["./api".to_string()].into(),
            unstable_member_roots_in_file: Default::default(),
            stable_static_class_imports: Default::default(),
            scope_bindings: Default::default(),
            identity_helpers_in_file: Default::default(),
            default_member_only_locals_in_file: Default::default(),
            barrel_namespace_members_in_file: Default::default(),
            barrel_reached_modules_in_file: Default::default(),
            written_locals_in_file: Default::default(),
            member_replacements_in_file: Default::default(),
            function_replacements_in_file: Default::default(),
            dynamic_load_specifiers_in_file: Default::default(),
            mock_factories_in_file: Default::default(),
            mock_spread_sources_in_file: Default::default(),
            assertion_admission: TypeScriptAssertionAdmission::Unresolved,
            conditional_registration: None,
            factory_call_line: None,
            setup_hook_bodies: Vec::new(),
            imports_in_file: vec![TypeScriptImport {
                source: "../src/lib".to_string(),
                imported: Some("applyDiscount".to_string()),
                local: "applyDiscount".to_string(),
                namespace: false,
            }]
            .into(),
        },
        TypeScriptTest {
            name: "beta".to_string(),
            local_name: "beta".to_string(),
            describe_names: Vec::new(),
            file: PathBuf::from("tests/lib.test.ts"),
            line: 2,
            reach_body_text: None,
            body_text: "applyDiscount(3, 4)".to_string(),
            assertions: Vec::new(),
            type_only_import_locals: Default::default(),
            mocks_in_file: vec!["./api".to_string()].into(),
            unstable_member_roots_in_file: Default::default(),
            stable_static_class_imports: Default::default(),
            scope_bindings: Default::default(),
            identity_helpers_in_file: Default::default(),
            default_member_only_locals_in_file: Default::default(),
            barrel_namespace_members_in_file: Default::default(),
            barrel_reached_modules_in_file: Default::default(),
            written_locals_in_file: Default::default(),
            member_replacements_in_file: Default::default(),
            function_replacements_in_file: Default::default(),
            dynamic_load_specifiers_in_file: Default::default(),
            mock_factories_in_file: Default::default(),
            mock_spread_sources_in_file: Default::default(),
            assertion_admission: TypeScriptAssertionAdmission::Unresolved,
            conditional_registration: None,
            factory_call_line: None,
            setup_hook_bodies: Vec::new(),
            imports_in_file: vec![TypeScriptImport {
                source: "../src/lib".to_string(),
                imported: Some("applyDiscount".to_string()),
                local: "applyDiscount".to_string(),
                namespace: false,
            }]
            .into(),
        },
    ];
    let paths = collect_related_mock_paths(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(paths, vec!["./api".to_string()]);
    // The line context projects the mock paths from the candidates it already
    // computed: one relation scan per owner (#10925), and the same paths the
    // standalone collector derives by scanning again.
    assert!(
        !related_test_candidates(
            &owner,
            &tests,
            None,
            &ReExportIndex::empty(),
            None,
            &RelationIndex::empty()
        )
        .is_empty(),
        "fixture must relate at least one test"
    );
    let before = related_tests::RELATED_CANDIDATE_SCANS.with(|count| count.get());
    let context = owner_line_context(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        &RelationIndex::empty(),
        None,
    );
    let scans = related_tests::RELATED_CANDIDATE_SCANS.with(|count| count.get()) - before;
    assert_eq!(scans, 1, "owner_line_context must scan candidates once");
    assert_eq!(context.mock_paths, paths);
    // The workspace-root branch also runs the unresolved-ownership scan; it
    // must enumerate through the relation index, not a second candidate scan.
    let root = PathBuf::from("/ripr-no-such-workspace");
    let before = related_tests::RELATED_CANDIDATE_SCANS.with(|count| count.get());
    let rooted = owner_line_context(
        &owner,
        &tests,
        Some(root.as_path()),
        &ReExportIndex::empty(),
        &RelationIndex::empty(),
        None,
    );
    let scans = related_tests::RELATED_CANDIDATE_SCANS.with(|count| count.get()) - before;
    assert_eq!(
        scans, 1,
        "rooted owner_line_context must scan candidates once"
    );
    assert_eq!(rooted.mock_paths, paths);
}

/// #10925: one owner's line context enumerates the relation index exactly once
/// and feeds the same candidate slice to both named-limitation scans. The
/// outputs equal the standalone (self-enumerating) scans, and both limitations
/// fire so the equality is not vacuous.
#[test]
fn owner_line_context_enumerates_relation_index_once_for_named_limitations() -> Result<(), String> {
    let root = ts_unique_tempdir("named-lim-single-enum")?;
    ts_write_file(&root.join("packages/a/package.json"), r#"{"name":"a"}"#)?;
    ts_write_file(&root.join("packages/b/package.json"), r#"{"name":"b"}"#)?;
    let owner = test_owner("applyDiscount", "packages/a/src/pricing.ts");
    let mut spied = weak_direct_test_for("applyDiscount");
    spied.file = PathBuf::from("packages/a/tests/pricing.test.ts");
    spied.body_text = "const spy = vi.spyOn(pricing, 'applyDiscount').mockReturnValue(42);\n\
                       expect(applyDiscount(100)).toBe(42);"
        .to_string();
    let mut foreign = weak_direct_test_for("applyDiscount");
    foreign.file = PathBuf::from("packages/b/tests/pricing.test.ts");
    foreign.body_text = "expect(applyDiscount(100)).toBe(1);".to_string();
    foreign.imports_in_file = Default::default();
    let tests = vec![spied, foreign];

    let index = RelationIndex::empty();
    let enumerations = || relation_index::RELATION_INDEX_ENUMERATIONS.with(|count| count.get());
    // The related-candidate scan enumerates the index itself; measure it alone
    // so the named-limitation share is the remainder.
    let before = enumerations();
    let _ = related_test_candidates(
        &owner,
        &tests,
        Some(root.as_path()),
        &ReExportIndex::empty(),
        None,
        &index,
    );
    let related_only = enumerations() - before;
    let before = enumerations();
    let context = owner_line_context(
        &owner,
        &tests,
        Some(root.as_path()),
        &ReExportIndex::empty(),
        &index,
        None,
    );
    assert_eq!(
        enumerations() - before - related_only,
        1,
        "both named-limitation scans must share one relation-index enumeration"
    );

    // Independent reference: the self-enumerating scans over the same inputs.
    let reference_ownership = named_limitations_for_unresolved_ownership(
        &owner,
        &tests,
        &index,
        root.as_path(),
        &context.related_candidates,
    );
    let all: Vec<&TypeScriptTest> = tests.iter().collect();
    let reference_spy = named_limitations_for_spy_fabrication_from_candidates(&owner, &all);
    assert_eq!(context.named_limitations_from_ownership.len(), 1);
    assert_eq!(context.named_limitations_from_spy.len(), 1);
    assert_eq!(
        context.named_limitations_from_ownership[0].sample_source,
        "packages/b/tests/pricing.test.ts:1"
    );
    assert_eq!(
        context.named_limitations_from_spy[0].sample_source,
        "packages/a/tests/pricing.test.ts:1"
    );
    assert_eq!(
        context.named_limitations_from_ownership,
        reference_ownership
    );
    assert_eq!(context.named_limitations_from_spy, reference_spy);
    Ok(())
}

/// Independent reference for the mock-path projection: the original
/// collector loop, inlined (candidate order, `mocks_in_file` order, dedup with
/// `iter().any`, push in order).
fn reference_mock_paths(candidates: &[TypeScriptRelatedCandidate<'_>]) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for candidate in candidates {
        for path in &candidate.test.mocks_in_file {
            if !paths.iter().any(|existing| existing == path) {
                paths.push(path.clone());
            }
        }
    }
    paths
}

#[test]
fn mock_paths_projection_matches_reference_loop_in_order() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let make = |name: &str, line: usize, mocks: &[&str]| TypeScriptTest {
        name: name.to_string(),
        local_name: name.to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line,
        reach_body_text: None,
        body_text: "applyDiscount(1, 2)".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: mocks
            .iter()
            .map(|path| path.to_string())
            .collect::<Vec<_>>()
            .into(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/lib".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let candidates_of = |tests: &[TypeScriptTest]| {
        related_test_candidates(
            &owner,
            tests,
            None,
            &ReExportIndex::empty(),
            None,
            &RelationIndex::empty(),
        )
        .iter()
        .map(|candidate| candidate.test.name.clone())
        .collect::<Vec<_>>()
    };

    // Overlapping, differently ordered lists across three candidates.
    let tests = vec![
        make("alpha", 1, &["./a", "./b"]),
        make("beta", 2, &["./b", "./c", "./a"]),
        make("gamma", 3, &["./d"]),
    ];
    assert_eq!(candidates_of(&tests), ["alpha", "beta", "gamma"]);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let expected: Vec<String> = ["./a", "./b", "./c", "./d"]
        .iter()
        .map(|path| path.to_string())
        .collect();
    assert_eq!(reference_mock_paths(&candidates), expected);
    assert_eq!(mock_paths_from_candidates(&candidates), expected);
    let context = owner_line_context(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        &RelationIndex::empty(),
        None,
    );
    assert_eq!(context.mock_paths, expected);

    // No test declares a mock: the projection is empty.
    let bare = vec![make("alpha", 1, &[]), make("beta", 2, &[])];
    let candidates = related_test_candidates(
        &owner,
        &bare,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(candidates.len(), 2, "fixture must relate both tests");
    assert!(reference_mock_paths(&candidates).is_empty());
    assert!(mock_paths_from_candidates(&candidates).is_empty());
    let context = owner_line_context(
        &owner,
        &bare,
        None,
        &ReExportIndex::empty(),
        &RelationIndex::empty(),
        None,
    );
    assert!(context.mock_paths.is_empty());
}

#[test]
fn collect_related_mock_paths_ignores_unrelated_tests() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = vec![TypeScriptTest {
        name: "unrelated".to_string(),
        local_name: "unrelated".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/other.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "otherHelper()".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: vec!["./api".to_string()].into(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    }];
    let paths = collect_related_mock_paths(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(paths.is_empty());
}

#[test]
fn collect_related_mock_paths_ignores_object_method_mentions() {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = vec![TypeScriptTest {
        name: "unrelated method".to_string(),
        local_name: "unrelated method".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/cart.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "expect(order.applyDiscount(50)).toBe(40);".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: vec!["./api".to_string()].into(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    }];
    let paths = collect_related_mock_paths(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(paths.is_empty());
}

#[test]
fn classify_change_surfaces_mocked_module_static_limit_in_missing_and_evidence()
-> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = vec![TypeScriptTest {
        name: "alpha".to_string(),
        local_name: "alpha".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(50, 100)".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: vec!["./api".to_string()].into(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    }];
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding for the changed line".to_string())?;
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("Static limit `mocked_module`") && line.contains("./api"))
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.starts_with("static_limit mocked_module:"))
    );
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MockedModule)
    );
    Ok(())
}

/// Cross-package negative control: a test in `packages/b` that mocks a path
/// resolving to the owner's module in `packages/a` must NOT surface a
/// `mocked_module` static limit on the `packages/a` finding. The package-local
/// filter excludes the test from the credited relation set; the mock
/// collector must not re-admit it (a `mocked_module` limit forces
/// `gap_state: static_limitation` with empty missing fields, so this would be
/// a wrong actionable signal built from a deliberately excluded test).
#[test]
fn classify_change_cross_package_mock_does_not_surface_mocked_module_limit() -> Result<(), String> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-mock-cross-pkg-{stamp}"));
    let pkg_a = root.join("packages").join("pkg-a");
    let pkg_b = root.join("packages").join("pkg-b");
    let _ = fs::create_dir_all(pkg_a.join("src"));
    let _ = fs::create_dir_all(pkg_b.join("tests"));
    let _ = fs::write(pkg_a.join("package.json"), r#"{"name":"pkg-a"}"#);
    let _ = fs::write(pkg_b.join("package.json"), r#"{"name":"pkg-b"}"#);

    let owner = TypeScriptOwner {
        name: "doWork".to_string(),
        file: pkg_a.join("src").join("work.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: Vec::new(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        source_text: None,
    };
    // The test body calls the owner (it would be credited without the
    // package-local filter) and mocks a path resolving to the owner's module.
    let tests = vec![TypeScriptTest {
        name: "cross-package doWork test".to_string(),
        local_name: "cross-package doWork test".to_string(),
        describe_names: Vec::new(),
        file: pkg_b.join("tests").join("work.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "doWork();".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: vec!["./work".to_string()].into(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    }];

    // Live pipeline (workspace_root supplied): the cross-package test is
    // excluded from the credited relation set, so no `mocked_module` limit.
    let finding = classify_change(
        &pkg_a.join("src").join("work.ts"),
        2,
        "    return doWorkImpl();",
        &[owner],
        &tests,
        Some(&root),
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding for the changed line".to_string())?;
    assert!(
        finding.static_limit_kind != Some(StaticLimitKind::MockedModule),
        "cross-package mock must not surface a `mocked_module` limit, got {:?}",
        finding.static_limit_kind
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("static_limit mocked_module:")),
        "cross-package mock must not emit a `mocked_module` evidence line"
    );

    // Removal/known-wrong control: without the package-local filter (the
    // single-package path), the same fixtures DO credit the test and surface
    // the limit — proving the negative control exercises the real producer.
    let owner = TypeScriptOwner {
        name: "doWork".to_string(),
        file: pkg_a.join("src").join("work.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: Vec::new(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        source_text: None,
    };
    let unfiltered = classify_change(
        &pkg_a.join("src").join("work.ts"),
        2,
        "    return doWorkImpl();",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding for the changed line".to_string())?;
    assert_eq!(
        unfiltered.static_limit_kind,
        Some(StaticLimitKind::MockedModule),
        "without the package-local filter the cross-package test is credited \
         and the `mocked_module` limit must fire (non-vacuous control)"
    );
    Ok(())
}

// ── Named limitation taxonomy (RIPR-SPEC-0085 §PR4) ────────────────────────
//
// Each test below verifies a REAL producer for its named limitation.
// Unit tests hand-set fixture data but each producer corresponds to a real
// TypeScript AST condition; the full production path is exercised via the
// fixture goldens (typescript_mocked_module_limit,
// typescript_static_limit_taxonomy, typescript_jest_vitest_assertion_facts,
// typescript_limitation_custom_matcher).

/// `typescript_mock_only_observer` fires when `static_limit_kind == MockedModule`,
/// which is produced by `collect_related_mock_paths` when a related test file
/// contains `vi.mock(...)` / `jest.mock(...)` calls.
#[test]
fn named_limitation_mock_only_observer_emitted_for_mocked_module_static_limit() -> Result<(), String>
{
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = vec![TypeScriptTest {
        name: "alpha".to_string(),
        local_name: "alpha".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(50, 100)".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: None,
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: vec!["./api".to_string()].into(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    }];
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // The named limitation must be present in evidence
    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_mock_only_observer",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_sample: typescript_mock_only_observer at src/lib.ts:2",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_why: typescript_mock_only_observer",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_repair_route: typescript_mock_only_observer → analysis/typescript-mock-shape-resolution",
    );
    // The existing static_limit_kind field must NOT change
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MockedModule)
    );
    // repair_packet_ready remains false (checked via gap_state)
    assert_evidence_contains(&finding, "gap_state: static_limitation");
    Ok(())
}

/// `typescript_import_graph_unresolved` fires when `static_limit_kind == MissingImportGraph`,
/// which is produced by `static_limit_for_change` when the changed line calls
/// an imported symbol from the owner's import list.
#[test]
fn named_limitation_import_graph_unresolved_emitted_for_missing_import_graph() -> Result<(), String>
{
    let owner = TypeScriptOwner {
        name: "LabelView".to_string(),
        file: PathBuf::from("src/label.jsx"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: vec![TypeScriptImport {
            source: "./labels".to_string(),
            imported: Some("normalizeLabel".to_string()),
            local: "normalizeLabel".to_string(),
            namespace: false,
        }]
        .into(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let tests = vec![TypeScriptTest {
        name: "LabelView smoke".to_string(),
        local_name: "LabelView smoke".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/label.test.jsx"),
        line: 1,
        reach_body_text: None,
        body_text: "LabelView({ label: ' Ready ' });".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBeTruthy".to_string(),
            argument_count: 0,
            line: 2,
            oracle_kind: OracleKind::SmokeOnly,
            oracle_strength: OracleStrength::Smoke,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: None,
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Low,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    }];
    let finding = classify_change(
        Path::new("src/label.jsx"),
        2,
        "    return normalizeLabel(props.label);",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_import_graph_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_sample: typescript_import_graph_unresolved at src/label.jsx:2",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_why: typescript_import_graph_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_repair_route: typescript_import_graph_unresolved → analysis/typescript-import-graph",
    );
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MissingImportGraph)
    );
    assert_evidence_contains(&finding, "gap_state: static_limitation");
    Ok(())
}

/// `typescript_snapshot_discriminator_unresolved` fires when an oracle-eligible
/// related test has an assertion with `OracleKind::Snapshot`.
/// Real producer: `oracle.rs::oracle_for_matcher` maps `toMatchSnapshot` /
/// `toMatchInlineSnapshot` to `OracleKind::Snapshot`.
#[test]
fn named_limitation_snapshot_discriminator_emitted_for_snapshot_oracle() -> Result<(), String> {
    let owner = test_owner("renderSummary", "src/signals.ts");
    let tests = extract_tests(
        Path::new("tests/signals.test.ts"),
        r#"import { renderSummary } from "../src/signals";
test("renders summary snapshot", () => {
  expect(renderSummary("ready")).toMatchSnapshot();
});
"#,
    );
    let finding = classify_change(
        Path::new("src/signals.ts"),
        2,
        "    return `summary:${status.trim()}`;",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_snapshot_discriminator_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_why: typescript_snapshot_discriminator_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_repair_route: typescript_snapshot_discriminator_unresolved → analysis/typescript-snapshot-oracle-hardening",
    );
    assert_evidence_contains(
        &finding,
        "the available snapshot evidence does not establish an expected value for the changed behavior",
    );
    // static_limit_kind is unset (snapshot is not a static_limit, it is oracle-based)
    assert_eq!(finding.static_limit_kind, None);
    // repair_packet_ready remains false — gap_state is unknown (not static_limitation)
    // because snapshot is not a StaticLimitKind
    assert!(
        !finding
            .evidence
            .iter()
            .any(|e| e.contains("gap_state: static_limitation"))
    );
    Ok(())
}

/// `typescript_custom_matcher_unresolved` fires when an oracle-eligible related
/// test has an assertion with `OracleKind::Unknown` AND a non-empty matcher string.
/// Real producer: any `expect(x).<matcher>(...)` whose matcher is not in
/// `oracle.rs`'s recognised set returns `(OracleKind::Unknown, OracleStrength::Unknown)`.
#[test]
fn named_limitation_custom_matcher_emitted_for_unrecognised_matcher() -> Result<(), String> {
    let owner = test_owner("computePrice", "src/pricing.ts");
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import { computePrice } from "../src/pricing";
test("price is in expected range", () => {
  const price = computePrice(10, 3);
  expect(price).toBeWithinRange(20, 40);
});
"#,
    );
    let finding = classify_change(
        Path::new("src/pricing.ts"),
        2,
        "    if (base >= 0) {",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_custom_matcher_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_why: typescript_custom_matcher_unresolved — the test uses an unrecognised matcher `.toBeWithinRange(...)`",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_repair_route: typescript_custom_matcher_unresolved → analysis/typescript-custom-matcher-resolution",
    );
    // Static limit kind is unset (custom matcher is oracle-based, not a static limit)
    assert_eq!(finding.static_limit_kind, None);
    Ok(())
}

/// Recognised matchers (e.g. `toBe`) must NOT trigger
/// `typescript_custom_matcher_unresolved`.
#[test]
fn named_limitation_custom_matcher_not_emitted_for_recognised_matcher() -> Result<(), String> {
    let owner = test_owner("applyDiscount", "src/lib.ts");
    let test = direct_test_with_assertion(
        "discount test",
        "applyDiscount",
        "applyDiscount(100, 100)",
        "toBe",
        1,
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let finding = classify_change(
        Path::new("src/lib.ts"),
        2,
        "    if (amount >= threshold) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_lacks(
        &finding,
        "typescript_limitation: typescript_custom_matcher_unresolved",
    );
    Ok(())
}

/// `typescript_oracle_helper_gated` fires when an oracle-eligible related test
/// wraps the changed owner call in an assertion-shaped helper, but the
/// syntax-first extractor finds no direct supported assertion to credit.
#[test]
fn named_limitation_oracle_helper_gated_emitted_for_assertion_helper_wrapping_owner_call()
-> Result<(), String> {
    let owner = test_owner("computePrice", "src/pricing.ts");
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import { computePrice } from "../src/pricing";
test("price is checked through helper", () => {
  assertPriceBoundary(computePrice(10, 3), 20);
});
"#,
    );
    let finding = classify_change(
        Path::new("src/pricing.ts"),
        2,
        "    if (base >= 0) {",
        &[owner],
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_oracle_helper_gated",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_sample: typescript_oracle_helper_gated at tests/pricing.test.ts:3",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_why: typescript_oracle_helper_gated — the test calls assertion helper `assertPriceBoundary(...)` around owner `computePrice`",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_repair_route: typescript_oracle_helper_gated → analysis/typescript-oracle-helper-resolution",
    );
    assert_eq!(finding.static_limit_kind, None);
    assert!(!matches!(finding.class, ExposureClass::Exposed));
    assert_evidence_lacks(&finding, "repair_packet_ready: true");
    Ok(())
}

/// Heuristic-only (name/proximity) related tests must NOT trigger oracle-based
/// named limitations, because heuristic relations are not oracle-eligible.
#[test]
fn named_limitation_oracle_based_not_emitted_for_heuristic_only_relation() -> Result<(), String> {
    // A heuristic (test-name match) test with snapshot assertion — must NOT
    // trigger typescript_snapshot_discriminator_unresolved because the relation
    // is not oracle-eligible.
    let owner = test_owner("renderSummary", "src/signals.ts");
    let test = TypeScriptTest {
        name: "renderSummary snapshot".to_string(), // name match only
        local_name: "renderSummary snapshot".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/signals.test.ts"),
        line: 1,
        // No call to renderSummary( in body_text → heuristic-only name relation
        reach_body_text: None,
        body_text: "expect(getOutput()).toMatchSnapshot();".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toMatchSnapshot".to_string(),
            argument_count: 0,
            line: 2,
            oracle_kind: OracleKind::Snapshot,
            oracle_strength: OracleStrength::Medium,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: None,
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    };
    let finding = classify_change(
        Path::new("src/signals.ts"),
        2,
        "    return `summary:${status.trim()}`;",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // Heuristic relation: no oracle-eligible relation → no snapshot limitation
    assert_evidence_lacks(
        &finding,
        "typescript_limitation: typescript_snapshot_discriminator_unresolved",
    );
    Ok(())
}

// ──────────────────────────────────────────────────────────────────────────────
// PR5: Oracle metadata evidence lines (RIPR-SPEC-0085 §PR5)
// ──────────────────────────────────────────────────────────────────────────────

/// Oracle metadata lines are emitted for an oracle-eligible relation with a
/// literal expected value: observed_expression, expected_value_or_variant,
/// confidence (high), and evidence_ref.
#[test]
fn oracle_metadata_emitted_for_literal_expected_value() {
    // Parse a bare expression statement (not wrapped in a test() call)
    // so collect_expect_assertions_in_statements can find it directly.
    let source = "expect(clamp(-5, 0, 10)).toBe(0);";
    let file = PathBuf::from("tests/clamp.test.ts");
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        None,
    );
    assert_eq!(assertions.len(), 1, "should extract one assertion");
    let assertion = &assertions[0];
    assert_eq!(assertion.matcher, "toBe");
    assert_eq!(
        assertion.observed_expression.as_deref(),
        Some("clamp(-5, 0, 10)")
    );
    assert_eq!(assertion.expected_value_or_variant.as_deref(), Some("0"));
    assert!(!assertion.has_dynamic_matcher_arg);
    assert_eq!(assertion.oracle_confidence, OracleConfidence::High);

    let lines = oracle_metadata_evidence_lines(assertion, &file, assertion.line);
    assert!(
        lines
            .iter()
            .any(|l| l == "typescript_oracle_observed: clamp(-5, 0, 10)"),
        "expected observed line, got: {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l == "typescript_oracle_expected: 0"),
        "expected expected line, got: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l == "typescript_oracle_confidence: high"),
        "expected confidence high, got: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("typescript_oracle_evidence_ref: tests/clamp.test.ts:")),
        "expected evidence_ref line, got: {lines:?}"
    );
}

/// oxc represents `-1` / `+1` as unary operators over a NumericLiteral, not as
/// a negative NumericLiteral node. Those signed numeric literals are
/// compile-time constants, so `toBe(-1)` must not be reported as a dynamic
/// matcher argument (#7647).
#[test]
fn oracle_metadata_treats_signed_numeric_literal_as_literal_expected() {
    for (source, expected) in [
        ("expect(add(2, 3)).toBe(-1);", "-1"),
        ("expect(add(2, 3)).toBe(+1);", "+1"),
    ] {
        let allocator = Allocator::default();
        let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
        let assertions = collect_expect_assertions_in_statements(
            &parse_result.program.body,
            &SourceText::new(source),
            None,
        );
        assert_eq!(assertions.len(), 1, "{source}");
        let assertion = &assertions[0];
        assert_eq!(
            assertion.expected_value_or_variant.as_deref(),
            Some(expected),
            "{source}"
        );
        assert!(
            !assertion.has_dynamic_matcher_arg,
            "{source}: {assertion:?}"
        );
        assert_eq!(
            assertion.oracle_confidence,
            OracleConfidence::High,
            "{source}"
        );
    }
}

/// Unary forms that are not a sign applied directly to a numeric literal stay
/// dynamic: a negated identifier, a negated call, and boolean not (#7647).
#[test]
fn oracle_metadata_keeps_non_literal_unary_matcher_args_dynamic() {
    for source in [
        "expect(add(2, 3)).toBe(-x);",
        "expect(add(2, 3)).toBe(-f());",
        "expect(flag()).toBe(!true);",
    ] {
        let allocator = Allocator::default();
        let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
        let assertions = collect_expect_assertions_in_statements(
            &parse_result.program.body,
            &SourceText::new(source),
            None,
        );
        assert_eq!(assertions.len(), 1, "{source}");
        let assertion = &assertions[0];
        assert!(assertion.has_dynamic_matcher_arg, "{source}: {assertion:?}");
        assert!(
            assertion.expected_value_or_variant.is_none(),
            "{source}: {assertion:?}"
        );
        assert_eq!(
            assertion.oracle_confidence,
            OracleConfidence::Medium,
            "{source}"
        );
    }
}

/// Oracle metadata: `has_dynamic_matcher_arg = true` and no expected value when
/// the matcher argument is a variable (non-literal dynamic expression).
#[test]
fn oracle_metadata_has_dynamic_matcher_arg_for_variable_expected() {
    let source = "expect(clamp(-5, 0, 10)).toBe(expected);";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        None,
    );
    assert_eq!(assertions.len(), 1);
    let assertion = &assertions[0];
    assert_eq!(assertion.matcher, "toBe");
    assert_eq!(
        assertion.observed_expression.as_deref(),
        Some("clamp(-5, 0, 10)")
    );
    assert!(assertion.expected_value_or_variant.is_none());
    assert!(assertion.has_dynamic_matcher_arg);
    assert_eq!(assertion.oracle_confidence, OracleConfidence::Medium);
}

/// Oracle metadata: `has_dynamic_matcher_arg = true` and no expected value when
/// the matcher argument is a function call expression.
#[test]
fn oracle_metadata_has_dynamic_matcher_arg_for_call_expression() {
    let source = "expect(getValue()).toBe(computeExpected(0));";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        None,
    );
    assert_eq!(assertions.len(), 1);
    let assertion = &assertions[0];
    assert!(assertion.has_dynamic_matcher_arg);
    assert!(assertion.expected_value_or_variant.is_none());
}

/// Oracle metadata: no `has_dynamic_matcher_arg` for matchers that take no argument.
#[test]
fn oracle_metadata_no_dynamic_flag_for_no_arg_matchers() {
    let source = "expect(result).toBeTruthy();\nexpect(fn).toThrow();";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        None,
    );
    for assertion in &assertions {
        assert!(
            !assertion.has_dynamic_matcher_arg,
            "no-arg matchers should not set has_dynamic_matcher_arg: {assertion:?}"
        );
    }
}

/// AVA `t.is(actual, expected)` is recognized as an exact-value oracle when the
/// receiver matches the test callback's first parameter. Observed = arg 0
/// (`actual`), expected = arg 1 literal, mirroring Jest's
/// `expect(actual).toBe(expected)`.
#[test]
fn ava_is_assertion_extracts_exact_value_oracle() {
    let source = "t.is(score(10, 3), 7);";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        Some("t"),
    );
    assert_eq!(assertions.len(), 1, "should extract one AVA assertion");
    let assertion = &assertions[0];
    assert_eq!(assertion.matcher, "is");
    assert_eq!(assertion.oracle_kind, OracleKind::ExactValue);
    assert_eq!(assertion.oracle_strength, OracleStrength::Strong);
    assert_eq!(
        assertion.observed_expression.as_deref(),
        Some("score(10, 3)")
    );
    assert_eq!(assertion.expected_value_or_variant.as_deref(), Some("7"));
    assert!(!assertion.has_dynamic_matcher_arg);
}

/// AVA `t.not(actual, expected)` reaches the observed value but only proves a
/// non-equality relation. It must stay weak relational evidence rather than a
/// strong exact-value oracle.
#[test]
fn ava_not_assertion_extracts_relational_oracle() {
    let source = "t.not(score(10, 3), 8);";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        Some("t"),
    );
    assert_eq!(assertions.len(), 1, "should extract one AVA assertion");
    let assertion = &assertions[0];
    assert_eq!(assertion.matcher, "not");
    assert_eq!(assertion.oracle_kind, OracleKind::RelationalCheck);
    assert_eq!(assertion.oracle_strength, OracleStrength::Weak);
    assert_eq!(
        assertion.observed_expression.as_deref(),
        Some("score(10, 3)")
    );
    assert_eq!(assertion.expected_value_or_variant.as_deref(), Some("8"));
    assert_eq!(assertion_oracle_text(assertion), "t.not(...)");
    assert!(!assertion.has_dynamic_matcher_arg);
}

/// Mocha passes a `done` callback, not an AVA `t` context; rendered oracle
/// text must use the parameter name (#6594).
#[test]
fn execution_context_oracle_text_uses_the_callback_parameter_name() {
    let source = "test('p', (done) => { done.is(price(150), 130); });";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let call = parse_result
        .program
        .body
        .iter()
        .find_map(|stmt| match stmt {
            Statement::ExpressionStatement(stmt) => match &stmt.expression {
                Expression::CallExpression(call) => Some(call),
                _ => None,
            },
            _ => None,
        });
    assert!(call.is_some(), "expected a test() call expression");
    let Some(call) = call else { return };
    let result = test_name_and_assertions_from_call(
        call,
        &SourceText::new(source),
        &TypeScriptAssertionBindings::default(),
    );
    assert!(result.is_some(), "should recognize the test call");
    let Some((_, assertions)) = result else {
        return;
    };
    assert_eq!(assertions.len(), 1);
    assert_eq!(assertion_oracle_text(&assertions[0]), "done.is(...)");
}

/// End-to-end: a full AVA `test('name', t => { t.is(...) })` call has its
/// callback receiver (`t`) extracted and threaded so the inner `t.is(...)` is
/// credited as an exact-value oracle.
#[test]
fn ava_test_call_threads_callback_receiver() {
    let source = "test('scores the difference', t => { t.is(score(10, 3), 7); });";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let call = parse_result
        .program
        .body
        .iter()
        .find_map(|stmt| match stmt {
            Statement::ExpressionStatement(stmt) => match &stmt.expression {
                Expression::CallExpression(call) => Some(call),
                _ => None,
            },
            _ => None,
        });
    assert!(call.is_some(), "expected a test() call expression");
    let Some(call) = call else { return };
    let result = test_name_and_assertions_from_call(
        call,
        &SourceText::new(source),
        &TypeScriptAssertionBindings::default(),
    );
    assert!(result.is_some(), "should recognize the AVA test call");
    let Some((name, assertions)) = result else {
        return;
    };
    assert_eq!(name, "scores the difference");
    assert_eq!(assertions.len(), 1, "AVA assertion should be threaded");
    assert_eq!(assertions[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(assertions[0].oracle_strength, OracleStrength::Strong);
}

/// Fail-closed: an AVA assertion is only credited when its receiver is the test
/// callback's parameter. A same-named method on an unrelated object
/// (`helper.is(...)`) is NOT an AVA assertion.
#[test]
fn ava_assertion_requires_matching_receiver() {
    let source = "helper.is(score(10, 3), 7);";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        Some("t"),
    );
    assert!(
        assertions.is_empty(),
        "wrong receiver must not be credited as an AVA assertion: {assertions:?}"
    );
}

/// Fail-closed: an unrecognized method on the AVA receiver yields no oracle (no
/// assertion), so an unknown discriminator is never over-credited.
#[test]
fn ava_unknown_method_not_credited() {
    let source = "t.frobnicate(score(10, 3), 7);";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        Some("t"),
    );
    assert!(
        assertions.is_empty(),
        "unknown AVA method must not be credited: {assertions:?}"
    );
}

/// AVA `t.truthy(...)` is a smoke-only oracle — it reaches but does not pin the
/// exact changed value, so it must not be promoted to a strong exact oracle.
#[test]
fn ava_truthy_is_smoke_only() {
    let source = "t.truthy(score(10, 3));";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        Some("t"),
    );
    assert_eq!(assertions.len(), 1);
    assert_eq!(assertions[0].oracle_kind, OracleKind::SmokeOnly);
    assert_eq!(assertions[0].oracle_strength, OracleStrength::Smoke);
}

/// An all-literal array expected value is a concrete discriminator, not a
/// dynamic argument (`t.deepEqual(x, [10, 20, 30])`).
#[test]
fn ava_deep_equal_all_literal_array_is_not_dynamic() {
    let source = "t.deepEqual(score(10, 3), [10, -20, [30, 'a']]);";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        Some("t"),
    );
    assert_eq!(assertions.len(), 1);
    assert!(!assertions[0].has_dynamic_matcher_arg, "{assertions:?}");
    assert!(assertions[0].expected_value_or_variant.is_some());
}

/// Discriminating negative: arrays holding an identifier, call, spread, object
/// or hole stay dynamic.
#[test]
fn ava_deep_equal_non_literal_arrays_stay_dynamic() {
    for expected in ["[10, x]", "[10, f()]", "[...xs]", "[{a: 1}]", "[1, , 2]"] {
        let source = format!("t.deepEqual(score(10, 3), {expected});");
        let allocator = Allocator::default();
        let parse_result = Parser::new(&allocator, &source, SourceType::ts()).parse();
        let assertions = collect_expect_assertions_in_statements(
            &parse_result.program.body,
            &SourceText::new(&source),
            Some("t"),
        );
        assert_eq!(assertions.len(), 1, "{expected}");
        assert!(
            assertions[0].has_dynamic_matcher_arg,
            "`{expected}` must stay dynamic: {assertions:?}"
        );
    }
}

/// AVA `t.is` / `strictEqual` compare by reference: an array literal is never
/// the value a call returns, so it stays a dynamic argument there, while
/// `deepEqual` accepts it.
#[test]
fn ava_reference_equality_array_literal_stays_dynamic() {
    for (method, dynamic) in [
        ("is", true),
        ("strictEqual", true),
        ("deepEqual", false),
        ("equal", true),
    ] {
        let source = format!("t.{method}(score(10, 3), [1, 2]);");
        let allocator = Allocator::default();
        let parse_result = Parser::new(&allocator, &source, SourceType::ts()).parse();
        let assertions = collect_expect_assertions_in_statements(
            &parse_result.program.body,
            &SourceText::new(&source),
            Some("t"),
        );
        assert_eq!(assertions.len(), 1, "{method}");
        assert_eq!(assertions[0].has_dynamic_matcher_arg, dynamic, "{method}");
    }
}

/// Jest: `toEqual` / `toStrictEqual` / `toMatchObject` accept an all-literal
/// array (including `[]`); `toBe` and arrays holding a non-literal such as
/// `[-x]` stay dynamic.
#[test]
fn jest_array_expected_values_are_literal_for_equality_matchers() {
    for (call, dynamic) in [
        ("expect(f(1)).toEqual([1, 2])", false),
        ("expect(f(1)).toStrictEqual([1, 'a', [2]])", false),
        ("expect(f(1)).toEqual([])", false),
        ("expect(f(1)).toBe([1])", true),
        // #11255: `toMatchObject` takes an all-literal container too.
        ("expect(f(1)).toMatchObject([1])", false),
        ("expect(f(1)).toEqual([-x])", true),
        ("expect(f(1)).toEqual([1, y])", true),
    ] {
        let source = format!("{call};");
        let allocator = Allocator::default();
        let parse_result = Parser::new(&allocator, &source, SourceType::ts()).parse();
        let assertions = collect_expect_assertions_in_statements(
            &parse_result.program.body,
            &SourceText::new(&source),
            None,
        );
        assert_eq!(assertions.len(), 1, "{call}");
        assert_eq!(assertions[0].has_dynamic_matcher_arg, dynamic, "{call}");
    }
}

/// A zero or empty array matches a field's initial state just like a scalar
/// zero, so it never pins a field update.
#[test]
fn zero_like_expected_values_include_empty_and_zero_arrays() {
    for zero in ["0", "''", "null", "[]", "[ ]", "[0, 0]", "[[], '']"] {
        assert!(ts_expected_is_zero_like(zero), "{zero}");
    }
    for live in ["1", "[1]", "[0, 1]", "['a']", "[10]", "[[0], 2]"] {
        assert!(!ts_expected_is_zero_like(live), "{live}");
    }
}

/// Tape / node:test positive equality aliases use the same receiver-gated path
/// as AVA: `t.equal(...)`, `t.strictEqual(...)`, and positive deep-equality
/// forms are exact-value oracles when the receiver matches the test callback
/// parameter.
#[test]
fn tape_equal_aliases_extract_exact_value_oracles() {
    for method in ["equal", "strictEqual", "deepEqual"] {
        let source = format!("t.{method}(score(10, 3), 7);");
        let allocator = Allocator::default();
        let parse_result = Parser::new(&allocator, &source, SourceType::ts()).parse();
        let assertions = collect_expect_assertions_in_statements(
            &parse_result.program.body,
            &SourceText::new(&source),
            Some("t"),
        );
        assert_eq!(
            assertions.len(),
            1,
            "{method} should extract one receiver-gated assertion"
        );
        let assertion = &assertions[0];
        assert_eq!(assertion.matcher, method);
        assert_eq!(assertion.oracle_kind, OracleKind::ExactValue);
        assert_eq!(assertion.oracle_strength, OracleStrength::Strong);
        assert_eq!(
            assertion.observed_expression.as_deref(),
            Some("score(10, 3)")
        );
        assert_eq!(assertion.expected_value_or_variant.as_deref(), Some("7"));
        assert_eq!(assertion_oracle_text(assertion), format!("t.{method}(...)"));
        assert!(!assertion.has_dynamic_matcher_arg);
    }
}

/// Tape / node:test negated equality aliases are not exact-value oracles. They
/// observe that the value is not equal to another value, so they stay weak
/// relational evidence.
#[test]
fn tape_negated_equal_aliases_extract_relational_oracles() {
    for method in ["notEqual", "notStrictEqual", "notDeepEqual"] {
        let source = format!("t.{method}(score(10, 3), 8);");
        let allocator = Allocator::default();
        let parse_result = Parser::new(&allocator, &source, SourceType::ts()).parse();
        let assertions = collect_expect_assertions_in_statements(
            &parse_result.program.body,
            &SourceText::new(&source),
            Some("t"),
        );
        assert_eq!(
            assertions.len(),
            1,
            "{method} should extract one receiver-gated assertion"
        );
        let assertion = &assertions[0];
        assert_eq!(assertion.matcher, method);
        assert_eq!(assertion.oracle_kind, OracleKind::RelationalCheck);
        assert_eq!(assertion.oracle_strength, OracleStrength::Weak);
        assert_eq!(
            assertion.observed_expression.as_deref(),
            Some("score(10, 3)")
        );
        assert_eq!(assertion.expected_value_or_variant.as_deref(), Some("8"));
        assert_eq!(assertion_oracle_text(assertion), format!("t.{method}(...)"));
        assert!(!assertion.has_dynamic_matcher_arg);
    }
}

/// Tape `t.ok(...)` / `t.notOk(...)` reach the value but do not pin the changed
/// discriminator, so they remain smoke-only.
#[test]
fn tape_ok_aliases_are_smoke_only() {
    for method in ["ok", "notOk"] {
        let source = format!("t.{method}(score(10, 3));");
        let allocator = Allocator::default();
        let parse_result = Parser::new(&allocator, &source, SourceType::ts()).parse();
        let assertions = collect_expect_assertions_in_statements(
            &parse_result.program.body,
            &SourceText::new(&source),
            Some("t"),
        );
        assert_eq!(
            assertions.len(),
            1,
            "{method} should extract one receiver-gated assertion"
        );
        let assertion = &assertions[0];
        assert_eq!(assertion.matcher, method);
        assert_eq!(assertion.oracle_kind, OracleKind::SmokeOnly);
        assert_eq!(assertion.oracle_strength, OracleStrength::Smoke);
        assert_eq!(
            assertion.observed_expression.as_deref(),
            Some("score(10, 3)")
        );
        assert!(assertion.expected_value_or_variant.is_none());
        assert!(!assertion.has_dynamic_matcher_arg);
    }
}

/// Without a receiver (Jest/Vitest callbacks take no execution context), AVA
/// matching is never attempted — `t.is(...)` here is just an unrelated call.
#[test]
fn ava_assertion_not_attempted_without_receiver() {
    let source = "t.is(score(10, 3), 7);";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let assertions = collect_expect_assertions_in_statements(
        &parse_result.program.body,
        &SourceText::new(source),
        None,
    );
    assert!(
        assertions.is_empty(),
        "no receiver means no AVA assertion: {assertions:?}"
    );
}

/// `typescript_dynamic_assertion_unresolved` limitation emitted when a direct
/// oracle-eligible related test has `has_dynamic_matcher_arg = true`.
#[test]
fn named_limitation_dynamic_assertion_emitted_for_dynamic_matcher_arg() -> Result<(), String> {
    let owner = test_owner("clamp", "src/clamp.ts");
    // Manually construct a test with a dynamic matcher arg
    let test = TypeScriptTest {
        name: "clamps below minimum".to_string(),
        local_name: "clamps below minimum".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/clamp.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const expected = computeExpected(0);\nclamp(-5, 0, 10);\nexpect(clamp(-5, 0, 10)).toBe(expected);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 3,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("clamp(-5, 0, 10)".to_string()),
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: true,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/clamp".to_string(),
            imported: Some("clamp".to_string()),
            local: "clamp".to_string(),
            namespace: false,
        }].into(),
    };
    let finding = classify_change(
        Path::new("src/clamp.ts"),
        2,
        "    if (value < min) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_dynamic_assertion_unresolved",
    );
    assert_evidence_lacks(
        &finding,
        "typescript_limitation: typescript_table_case_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_sample: typescript_dynamic_assertion_unresolved at tests/clamp.test.ts:3",
    );
    assert_evidence_contains(&finding, "typescript_oracle_observed: clamp(-5, 0, 10)");
    // No expected value — dynamic arg
    assert_evidence_lacks(&finding, "typescript_oracle_expected:");
    assert_evidence_contains(&finding, "typescript_oracle_confidence: medium");
    // repair_packet_ready stays false
    assert_evidence_contains(&finding, "repair_route:");
    Ok(())
}

/// Discriminating negative for the family-scoped limit (RIPR-SPEC-0104): a dynamic
/// error-family expectation (AVA `throwsAsync` with a dynamic option) cannot hide
/// a discriminator for a changed predicate, so it must NOT raise
/// `typescript_dynamic_assertion_unresolved`. The sibling test above keeps a
/// dynamic value-family assertion raising the limit.
#[test]
fn named_limitation_dynamic_assertion_not_emitted_for_other_family_assertion() -> Result<(), String>
{
    let owner = test_owner("clamp", "src/clamp.ts");
    // Manually construct a test with a dynamic matcher arg
    let test = TypeScriptTest {
        name: "clamps below minimum".to_string(),
        local_name: "clamps below minimum".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/clamp.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const expected = computeExpected(0);\nclamp(-5, 0, 10);\nexpect(clamp(-5, 0, 10)).toBe(expected);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "throwsAsync".to_string(),
            argument_count: 1,
            line: 3,
            oracle_kind: OracleKind::BroadError,
            oracle_strength: OracleStrength::Weak,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("clamp(-5, 0, 10)".to_string()),
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: true,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/clamp".to_string(),
            imported: Some("clamp".to_string()),
            local: "clamp".to_string(),
            namespace: false,
        }].into(),
    };
    let finding = classify_change(
        Path::new("src/clamp.ts"),
        2,
        "    if (value < min) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_lacks(
        &finding,
        "typescript_limitation: typescript_dynamic_assertion_unresolved",
    );
    Ok(())
}

/// Retained-case control for the family-scoped limit: a dynamic error-family
/// assertion on an error-path seam still raises
/// `typescript_dynamic_assertion_unresolved`.
#[test]
fn named_limitation_dynamic_assertion_emitted_for_error_family_assertion_on_error_seam()
-> Result<(), String> {
    let owner = test_owner("clamp", "src/clamp.ts");
    // Manually construct a test with a dynamic matcher arg
    let test = TypeScriptTest {
        name: "clamps below minimum".to_string(),
        local_name: "clamps below minimum".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/clamp.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const expected = computeExpected(0);\nclamp(-5, 0, 10);\nexpect(clamp(-5, 0, 10)).toBe(expected);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toThrow".to_string(),
            argument_count: 1,
            line: 3,
            oracle_kind: OracleKind::ExactErrorVariant,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("clamp(-5, 0, 10)".to_string()),
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: true,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/clamp".to_string(),
            imported: Some("clamp".to_string()),
            local: "clamp".to_string(),
            namespace: false,
        }].into(),
    };
    let finding = classify_change(
        Path::new("src/clamp.ts"),
        2,
        "    throw new RangeError(\"below minimum\");",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_dynamic_assertion_unresolved",
    );
    Ok(())
}

/// `typescript_table_case_unresolved` limitation emitted when an oracle-eligible
/// `test.each` / `it.each` table case uses a row-derived dynamic matcher arg.
#[test]
fn named_limitation_table_case_emitted_for_table_dynamic_matcher_arg() -> Result<(), String> {
    let owner = test_owner("clamp", "src/clamp.ts");
    let test = TypeScriptTest {
        name: "clamps table %#".to_string(),
        local_name: "clamps table %#".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/clamp.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "test.each([[ -5, 0 ]])(\"clamps table %#\", (value, expected) => {\nclamp(value, 0, 10);\nexpect(clamp(value, 0, 10)).toBe(expected);\n});".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 3,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("clamp(value, 0, 10)".to_string()),
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: true,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/clamp".to_string(),
            imported: Some("clamp".to_string()),
            local: "clamp".to_string(),
            namespace: false,
        }].into(),
    };
    let finding = classify_change(
        Path::new("src/clamp.ts"),
        2,
        "    if (value < min) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_table_case_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_sample: typescript_table_case_unresolved at tests/clamp.test.ts:3",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_repair_route: typescript_table_case_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_dynamic_assertion_unresolved",
    );
    assert_evidence_lacks(&finding, "repair_packet_ready: true");
    Ok(())
}

/// `typescript_dynamic_assertion_unresolved` must NOT fire for heuristic-only
/// relations (not oracle-eligible).
#[test]
fn named_limitation_dynamic_assertion_not_emitted_for_heuristic_only_relation() -> Result<(), String>
{
    let owner = test_owner("clamp", "src/clamp.ts");
    // Heuristic: no "clamp(" in body_text → name-proximity only
    let test = TypeScriptTest {
        name: "clamp boundary".to_string(),
        local_name: "clamp boundary".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/clamp.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const expected = computeExpected(0);\nexpect(result).toBe(expected);"
            .to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("result".to_string()),
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: true,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    };
    let finding = classify_change(
        Path::new("src/clamp.ts"),
        2,
        "    if (value < min) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // Heuristic relation → no dynamic assertion limitation
    assert_evidence_lacks(
        &finding,
        "typescript_limitation: typescript_dynamic_assertion_unresolved",
    );
    Ok(())
}

/// Oracle metadata confidence is `high` when oracle strength is Strong and
/// expected value is a concrete literal.
#[test]
fn oracle_confidence_high_when_strong_oracle_and_literal_expected() {
    assert_eq!(
        derive_oracle_confidence(&OracleStrength::Strong, &Some("42".to_string()), "toBe"),
        OracleConfidence::High
    );
}

/// Oracle metadata confidence is `medium` when strong oracle but no literal.
#[test]
fn oracle_confidence_medium_when_strong_oracle_and_no_literal() {
    assert_eq!(
        derive_oracle_confidence(&OracleStrength::Strong, &None, "toBe"),
        OracleConfidence::Medium
    );
}

/// Oracle metadata confidence is `medium` for Medium oracle strength.
#[test]
fn oracle_confidence_medium_for_medium_strength() {
    assert_eq!(
        derive_oracle_confidence(&OracleStrength::Medium, &None, "toMatchSnapshot"),
        OracleConfidence::Medium
    );
}

/// Oracle metadata confidence is `low` for Weak and Smoke oracle strengths.
#[test]
fn oracle_confidence_low_for_weak_and_smoke() {
    assert_eq!(
        derive_oracle_confidence(&OracleStrength::Weak, &None, "toContain"),
        OracleConfidence::Low
    );
    assert_eq!(
        derive_oracle_confidence(&OracleStrength::Smoke, &None, "toBeTruthy"),
        OracleConfidence::Low
    );
}

// ──────────────────────────────────────────────────────────────────────────────
// PR6: Ownership hardening — package-local, import forms, typescript_target_unresolved
// ──────────────────────────────────────────────────────────────────────────────

/// The per-owner package scope answers every (owner, test) pair exactly as
/// `same_package_root` does, on first (walking) and repeated (cached)
/// queries: nested packages, a directory outside any package, absolute and
/// relative test paths, and an owner with no package root.
#[test]
fn owner_package_scope_matches_same_package_root_for_every_pair() -> Result<(), String> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp = std::env::temp_dir().join(format!("ripr-pkg-scope-{stamp}"));
    let root = temp.join("repo");
    for dir in [
        "packages/a/src",
        "packages/a/tests/deep",
        "packages/a/nested/src",
        "packages/b/test",
        "scripts",
    ] {
        fs::create_dir_all(root.join(dir)).map_err(|error| error.to_string())?;
    }
    for manifest in [
        "packages/a/package.json",
        "packages/a/nested/package.json",
        "packages/b/package.json",
    ] {
        fs::write(root.join(manifest), "{}").map_err(|error| error.to_string())?;
    }
    let files: Vec<PathBuf> = [
        "packages/a/src/cart.ts",
        "packages/a/tests/cart.test.ts",
        "packages/a/tests/deep/cart.test.ts",
        "packages/a/nested/src/inner.test.ts",
        "packages/b/test/cart.test.ts",
        "scripts/cart.test.ts",
        "top.test.ts",
    ]
    .into_iter()
    .map(PathBuf::from)
    .chain([root.join("packages/b/test/abs.test.ts")])
    .collect();
    let mut compared = 0;
    for owner in &files {
        let scope = OwnerPackageScope::new(owner, &root);
        for round in 0..2 {
            for test in &files {
                assert_eq!(
                    scope.contains(test),
                    same_package_root(owner, test, &root),
                    "round {round}: owner {owner:?} / test {test:?}"
                );
                compared += 1;
            }
        }
    }
    let _ = fs::remove_dir_all(&temp);
    assert_eq!(compared, files.len() * files.len() * 2);
    Ok(())
}

/// Package-local filter: a test in the SAME package as the owner IS selected.
#[test]
fn package_local_filter_selects_same_package_test() {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-pkg-local-{stamp}"));
    // pkg-a directory with its own package.json
    let pkg_a = root.join("packages").join("pkg-a");
    let _ = fs::create_dir_all(pkg_a.join("src"));
    let _ = fs::create_dir_all(pkg_a.join("tests"));
    let _ = fs::write(
        pkg_a.join("package.json"),
        r#"{"name":"pkg-a","devDependencies":{"jest":"^29"}}"#,
    );

    let owner = TypeScriptOwner {
        name: "doWork".to_string(),
        file: pkg_a.join("src").join("work.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "do work test".to_string(),
        local_name: "do work test".to_string(),
        describe_names: Vec::new(),
        file: pkg_a.join("tests").join("work.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "doWork();".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/work".to_string(),
            imported: Some("doWork".to_string()),
            local: "doWork".to_string(),
            namespace: false,
        }]
        .into(),
    };

    let tests_slice = [test.clone()];
    let candidates = related_test_candidates(
        &owner,
        &tests_slice,
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    // The package-local filter must NOT exclude same-package tests.
    // (candidates may still be empty if body_text has no call — that's tested
    // elsewhere; here we only verify the package filter is not the bottleneck.)
    // Use workspace_root=None to check the unfiltered count equals
    // workspace_root=Some count (filter didn't discard it).
    let candidates_no_filter = related_test_candidates(
        &owner,
        &tests_slice,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(
        candidates.len(),
        candidates_no_filter.len(),
        "package-local filter must not discard same-package tests"
    );
}

/// Package-local filter: a test in a DIFFERENT package must NOT be selected.
#[test]
fn package_local_filter_rejects_cross_package_test() {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-pkg-cross-{stamp}"));
    let pkg_a = root.join("packages").join("pkg-a");
    let pkg_b = root.join("packages").join("pkg-b");
    let _ = fs::create_dir_all(pkg_a.join("src"));
    let _ = fs::create_dir_all(pkg_b.join("tests"));
    let _ = fs::write(pkg_a.join("package.json"), r#"{"name":"pkg-a"}"#);
    let _ = fs::write(pkg_b.join("package.json"), r#"{"name":"pkg-b"}"#);

    let owner = TypeScriptOwner {
        name: "doWork".to_string(),
        file: pkg_a.join("src").join("work.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "cross-package doWork test".to_string(),
        local_name: "cross-package doWork test".to_string(),
        describe_names: Vec::new(),
        file: pkg_b.join("tests").join("work.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "doWork();".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    };

    let tests_slice = [test.clone()];
    let candidates = related_test_candidates(
        &owner,
        &tests_slice,
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(
        candidates.is_empty(),
        "cross-package test must NOT be selected, got {candidates:?}"
    );
}

/// #4552: a test in a DIFFERENT package that imports the owner's own file
/// relates through that import; the package boundary guards only name/path
/// proximity, not file identity.
#[test]
fn package_local_filter_admits_cross_package_test_importing_owner_file() -> Result<(), String> {
    let root = ts_unique_tempdir("pkg-cross-import")?;
    ts_write_file(
        &root.join("packages/utils/package.json"),
        r#"{"name":"utils"}"#,
    )?;
    ts_write_file(&root.join("test/unit/package.json"), r#"{"name":"unit"}"#)?;

    let owner = test_owner("toArray", "packages/utils/src/helpers.ts");
    let test = TypeScriptTest {
        name: "probe".into(),
        local_name: "probe".into(),
        describe_names: Vec::new(),
        file: "test/unit/test/utils.spec.ts".into(),
        line: 4,
        reach_body_text: None,
        body_text: "expect(toArray(1)).toEqual([1])".into(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../../../packages/utils/src/helpers".into(),
            imported: Some("toArray".into()),
            local: "toArray".into(),
            namespace: false,
        }]
        .into(),
    };

    let candidates = related_test_candidates(
        &owner,
        std::slice::from_ref(&test),
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(candidates.len(), 1, "got {candidates:?}");
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::DirectOwnerCall
    );

    // The import must resolve to the owner's file: the same call through an
    // import of a different module in the owner's package stays rejected.
    let mut other_module = test;
    other_module.imports_in_file[0].source = "../../../packages/utils/src/other".into();
    let candidates = related_test_candidates(
        &owner,
        std::slice::from_ref(&other_module),
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(candidates.is_empty(), "got {candidates:?}");
    Ok(())
}

/// Review #4611: the constructor arm's bare class-name match stays inside the
/// owner's package. A sibling-package test constructing its own same-named
/// class is not related; one that imports the owner's class is.
#[test]
fn cross_package_constructor_requires_owner_class_import() -> Result<(), String> {
    let root = ts_unique_tempdir("pkg-cross-ctor")?;
    ts_write_file(&root.join("packages/a/package.json"), r#"{"name":"a"}"#)?;
    ts_write_file(&root.join("packages/b/package.json"), r#"{"name":"b"}"#)?;

    let mut owner = test_owner("constructor", "packages/a/src/cart.ts");
    owner.owner_kind = OwnerKind::Method;
    owner.method_kind = TypeScriptMethodKind::Constructor;
    owner.class_name = Some("Cart".into());
    let rival = TypeScriptTest {
        name: "total".into(),
        local_name: "total".into(),
        describe_names: Vec::new(),
        file: "packages/b/tests/cart.test.ts".into(),
        line: 4,
        reach_body_text: None,
        body_text: "expect(new Cart(1).total).toBe(1)".into(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/cart".into(),
            imported: Some("Cart".into()),
            local: "Cart".into(),
            namespace: false,
        }]
        .into(),
    };
    let candidates = related_test_candidates(
        &owner,
        std::slice::from_ref(&rival),
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(
        !candidates
            .iter()
            .any(|candidate| candidate.relation == TypeScriptRelationKind::ReceiverOwnerCall),
        "got {candidates:?}"
    );

    let mut importer = rival;
    importer.imports_in_file[0].source = "../../a/src/cart".into();
    let candidates = related_test_candidates(
        &owner,
        std::slice::from_ref(&importer),
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(candidates.len(), 1, "got {candidates:?}");
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ReceiverOwnerCall
    );
    Ok(())
}

/// CommonJS require() destructuring: `const { fn } = require('./path')` should
/// be extracted as an import with `imported = Some("fn")`, `local = "fn"`,
/// `namespace = false`.
#[test]
fn extract_imports_recognizes_commonjs_destructured_require() {
    let source = r#"const { formatAmount, parseAmount: parse } = require('../src/format');
const mod = require('../src/utils');
"#;
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::mjs()).parse();
    let imports = extract_imports_from_statements(&parse_result.program.body);

    // Destructured: formatAmount
    let fmt_matches: Vec<_> = imports
        .iter()
        .filter(|i| i.local == "formatAmount")
        .collect();
    assert_eq!(
        fmt_matches.len(),
        1,
        "expected exactly 1 formatAmount import, got: {imports:?}"
    );
    assert_eq!(fmt_matches[0].source, "../src/format");
    assert_eq!(fmt_matches[0].imported.as_deref(), Some("formatAmount"));
    assert!(!fmt_matches[0].namespace);

    // Renamed destructure: parseAmount → parse
    let parse_matches: Vec<_> = imports.iter().filter(|i| i.local == "parse").collect();
    assert_eq!(
        parse_matches.len(),
        1,
        "expected exactly 1 parse import, got: {imports:?}"
    );
    assert_eq!(parse_matches[0].source, "../src/format");
    assert_eq!(parse_matches[0].imported.as_deref(), Some("parseAmount"));
    assert!(!parse_matches[0].namespace);

    // Namespace-like require: const mod = require(...)
    let mod_matches: Vec<_> = imports.iter().filter(|i| i.local == "mod").collect();
    assert_eq!(
        mod_matches.len(),
        1,
        "expected exactly 1 mod import, got: {imports:?}"
    );
    assert_eq!(mod_matches[0].source, "../src/utils");
    assert!(mod_matches[0].namespace);
}

/// #10724: an ES import that binds the name `require` made the import scan
/// re-derive its own `require` scope without end and overflow the stack.
#[test]
fn extract_imports_terminates_on_es_import_binding_require() {
    let source = "import require from \"./b\";\n";
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let imports = extract_imports_from_statements(&parse_result.program.body);

    assert_eq!(
        imports.len(),
        1,
        "the import is still recorded: {imports:?}"
    );
    assert_eq!(imports[0].local, "require");
    assert_eq!(imports[0].source, "./b");
    assert_eq!(imports[0].imported.as_deref(), Some("default"));

    let control = "import r from \"./b\";\n";
    let control_parse = Parser::new(&allocator, control, SourceType::ts()).parse();
    let control_imports = extract_imports_from_statements(&control_parse.program.body);
    assert_eq!(control_imports.len(), 1);
    assert_eq!(control_imports[0].local, "r");
}

/// Re-export form: `export { x } from './y'` should be extracted as an import
/// so that `import_source_matches_owner` can follow the re-export one hop.
#[test]
fn extract_imports_recognizes_re_export_form() {
    let source = r#"export { applyDiscount, computeBase as base } from './pricing';
"#;
    let allocator = Allocator::default();
    let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
    let imports = extract_imports_from_statements(&parse_result.program.body);

    // Re-exported applyDiscount
    let ad_matches: Vec<_> = imports
        .iter()
        .filter(|i| i.local == "applyDiscount")
        .collect();
    assert_eq!(
        ad_matches.len(),
        1,
        "expected applyDiscount re-export import, got: {imports:?}"
    );
    assert_eq!(ad_matches[0].source, "./pricing");
    assert_eq!(ad_matches[0].imported.as_deref(), Some("applyDiscount"));
    assert!(!ad_matches[0].namespace);

    // Renamed re-export: computeBase exported as base
    let base_matches: Vec<_> = imports.iter().filter(|i| i.local == "base").collect();
    assert_eq!(
        base_matches.len(),
        1,
        "expected base re-export import, got: {imports:?}"
    );
    assert_eq!(base_matches[0].source, "./pricing");
    assert_eq!(base_matches[0].imported.as_deref(), Some("computeBase"));
}

/// `typescript_target_unresolved` is emitted when a cross-package test
/// references the owner by name but is excluded by the package-local filter.
#[test]
fn named_limitation_target_unresolved_emitted_for_cross_package_reference() -> Result<(), String> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-target-unresolved-{stamp}"));
    let pkg_a = root.join("packages").join("pkg-a");
    let pkg_b = root.join("packages").join("pkg-b");
    let _ = fs::create_dir_all(pkg_a.join("src"));
    let _ = fs::create_dir_all(pkg_b.join("tests"));
    let _ = fs::write(
        pkg_a.join("package.json"),
        r#"{"name":"pkg-a","devDependencies":{"jest":"^29"}}"#,
    );
    let _ = fs::write(
        pkg_b.join("package.json"),
        r#"{"name":"pkg-b","devDependencies":{"jest":"^29"}}"#,
    );

    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: pkg_a.join("src").join("discount.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    // Cross-package test that calls applyDiscount by name (local shadow or
    // referencing it without a resolvable import).
    let cross_pkg_test = TypeScriptTest {
        name: "cross-pkg discount test".to_string(),
        local_name: "cross-pkg discount test".to_string(),
        describe_names: Vec::new(),
        file: pkg_b.join("tests").join("pricing.test.ts"),
        line: 5,
        reach_body_text: None,
        body_text: "const result = applyDiscount(100, 20);\nexpect(result).toBe(80);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 6,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: None,
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    };
    // Same-package test that correctly imports
    let same_pkg_test = TypeScriptTest {
        name: "same-pkg discount test".to_string(),
        local_name: "same-pkg discount test".to_string(),
        describe_names: Vec::new(),
        file: pkg_a.join("tests").join("discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(100, 20);".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };

    let all_owners = vec![owner.clone()];
    let all_tests = vec![cross_pkg_test, same_pkg_test];
    let finding = classify_change(
        &pkg_a.join("src").join("discount.ts"),
        2,
        "    if (discountPct >= 100) {",
        &all_owners,
        &all_tests,
        Some(&root),
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // The typescript_target_unresolved limitation must be emitted for the
    // cross-package test reference.
    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_target_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_why: typescript_target_unresolved",
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation_repair_route: typescript_target_unresolved → analysis/typescript-cross-package-ownership",
    );
    // repair_packet_ready stays false
    assert_evidence_lacks(&finding, "repair_packet_ready: true");
    Ok(())
}

/// Exercise the import branch after the package filter with the production
/// workspace-relative file spelling and an absolute workspace root.
///
/// #4552: a sibling-package test whose import resolves to the owner's file is
/// admitted by the relation layer, so the limitation stays silent for it; a
/// sibling-package test with no anchoring import still produces it.
#[test]
fn unresolved_ownership_import_branch_with_relative_paths() -> Result<(), String> {
    let root = ts_unique_tempdir("cross-package-import-identity")?;
    ts_write_file(&root.join("packages/a/package.json"), "{}")?;
    ts_write_file(&root.join("packages/b/package.json"), "{}")?;

    let owner = test_owner("cart", "packages/a/src/cart.ts");
    let import = TypeScriptImport {
        source: "../../a/src/cart.js".into(),
        imported: Some("cart".into()),
        local: "renamed".into(),
        namespace: false,
    };
    let test = TypeScriptTest {
        name: "cart through alias".into(),
        local_name: "cart through alias".into(),
        describe_names: Vec::new(),
        file: "packages/b/tests/cart.test.ts".into(),
        line: 3,
        reach_body_text: None,
        body_text: "renamed();".into(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![import].into(),
    };

    let admitted = related_test_candidates(
        &owner,
        std::slice::from_ref(&test),
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(
        admitted.len(),
        1,
        "import-anchored cross-package test must relate"
    );
    assert_eq!(
        admitted[0].relation,
        TypeScriptRelationKind::ImportAliasOwnerCall
    );
    assert!(
        named_limitations_for_unresolved_ownership(
            &owner,
            std::slice::from_ref(&test),
            &RelationIndex::empty(),
            &root,
            &admitted
        )
        .is_empty(),
        "an admitted cross-package test is resolved ownership"
    );

    // Without the relation layer's admission (the pre-#4552 view), the same
    // reference is what the limitation reports: the producer still reads the
    // import branch with workspace-relative spellings.
    let limitations = named_limitations_for_unresolved_ownership(
        &owner,
        std::slice::from_ref(&test),
        &RelationIndex::empty(),
        &root,
        &[],
    );
    assert_eq!(limitations.len(), 1);
    assert_eq!(limitations[0].name, "typescript_target_unresolved");
    assert_eq!(
        limitations[0].sample_source,
        "packages/b/tests/cart.test.ts:3"
    );

    let mut bare_call = test.clone();
    bare_call.imports_in_file = Default::default();
    bare_call.body_text = "cart();".into();
    let bare_admitted = related_test_candidates(
        &owner,
        std::slice::from_ref(&bare_call),
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(
        bare_admitted.is_empty(),
        "a bare cross-package name call has no anchor and must not relate"
    );
    let bare_limitations = named_limitations_for_unresolved_ownership(
        &owner,
        std::slice::from_ref(&bare_call),
        &RelationIndex::empty(),
        &root,
        &bare_admitted,
    );
    assert_eq!(bare_limitations.len(), 1);
    assert_eq!(bare_limitations[0].name, "typescript_target_unresolved");

    let mut wrong_import = test.clone();
    wrong_import.imports_in_file[0].source = "../../a/src/other.js".into();
    assert!(
        named_limitations_for_unresolved_ownership(
            &owner,
            &[wrong_import],
            &RelationIndex::empty(),
            &root,
            &[]
        )
        .is_empty()
    );
    let mut no_call = test.clone();
    no_call.body_text = "const value = 1;".into();
    assert!(
        named_limitations_for_unresolved_ownership(
            &owner,
            &[no_call],
            &RelationIndex::empty(),
            &root,
            &[]
        )
        .is_empty()
    );
    let mut same_package = test;
    same_package.file = "packages/a/tests/cart.test.ts".into();
    same_package.imports_in_file[0].source = "../src/cart.js".into();
    assert!(
        named_limitations_for_unresolved_ownership(
            &owner,
            &[same_package],
            &RelationIndex::empty(),
            &root,
            &[]
        )
        .is_empty()
    );
    Ok(())
}

/// `typescript_target_unresolved` must NOT be emitted when all tests are in
/// the same package (single-package workspace without a package.json hierarchy
/// does not trigger cross-package detection).
#[test]
fn named_limitation_target_unresolved_not_emitted_for_same_package() -> Result<(), String> {
    let owner = test_owner("applyDiscount", "src/discount.ts");
    let test = TypeScriptTest {
        name: "discount applies".to_string(),
        local_name: "discount applies".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(100, 20);".to_string(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: Default::default(),
    };
    // No workspace_root → no package-local filter → no typescript_target_unresolved
    let finding = classify_change(
        Path::new("src/discount.ts"),
        2,
        "    if (discountPct >= 100) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_lacks(
        &finding,
        "typescript_limitation: typescript_target_unresolved",
    );
    Ok(())
}

// ── RIPR-SPEC-0098: Observation guard tests ───────────────────────────────────

/// Repro fixture (RIPR-SPEC-0098 §fixture-1): a changed `console.log("audit",
/// amount*9)` line is a SideEffect whose value never escapes.  Two unrelated
/// `toBe` assertions in the test body assert the UNCHANGED return value of
/// `applyDiscount(...)`.  Before the fix, this produced `class:"exposed"`.
/// After the fix it MUST produce `class:"weakly_exposed"` with a
/// `propagation_unknown` limitation and `discriminate != yes`.
#[test]
fn ts_swallowed_console_log_exposed_downgrade() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    // Two strong `toBe` assertions on the UNCHANGED return value.
    // Neither `observed_expression` mentions `amount` or `audit` (the changed
    // tokens), so the observation guard MUST fail.
    let test = TypeScriptTest {
        name: "applies discount correctly".to_string(),
        local_name: "applies discount correctly".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(100, 10);\nexpect(applyDiscount(100, 10)).toBe(90);\nexpect(applyDiscount(50, 10)).toBe(45);".to_string(),
        assertions: vec![
            TypeScriptAssertion {
                matcher: "toBe".to_string(),
                argument_count: 1,
                line: 2,
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                mock_payload: None,
                error_payload: None,
                // observed_expression is the return value call — NOT the audit expression
                observed_start: None,
                observed_expression: Some("applyDiscount(100, 10)".to_string()),
                expected_value_or_variant: Some("90".to_string()),
                has_dynamic_matcher_arg: false,
                dynamic_expected_text: None,
                oracle_confidence: OracleConfidence::High,
                rendered_call: None,
                loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
            },
            TypeScriptAssertion {
                matcher: "toBe".to_string(),
                argument_count: 1,
                line: 3,
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                mock_payload: None,
                error_payload: None,
                observed_start: None,
                observed_expression: Some("applyDiscount(50, 10)".to_string()),
                expected_value_or_variant: Some("45".to_string()),
                has_dynamic_matcher_arg: false,
                dynamic_expected_text: None,
                oracle_confidence: OracleConfidence::High,
                rendered_call: None,
                loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
            },
        ],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }].into(),
    };
    // Changed line: SideEffect (console.log call) — the `amount` and `audit`
    // tokens are not in any assertion's observed_expression.
    let finding = classify_change(
        Path::new("src/discount.ts"),
        4,
        "    console.log(\"audit\", amount * 9);",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST be downgraded to weakly_exposed — not exposed.
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "expected WeaklyExposed after observation guard, got {:?}",
        finding.class
    );
    // discriminate MUST NOT be Yes.
    assert!(
        !matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "discriminate must not be Yes after observation guard, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    // Must have a propagation_unknown limitation.
    let all_text: String = finding.missing.join("\n");
    assert!(
        all_text.contains("propagation_unknown"),
        "expected propagation_unknown in missing, got: {all_text:?}"
    );
    Ok(())
}

/// Control fixture (RIPR-SPEC-0098 §fixture-2): the OWNER return arithmetic
/// is changed (`amount - 10` → changed line), and the test asserts
/// `expect(applyDiscount(100, 100)).toBe(90)`.  The `observed_expression` is
/// `applyDiscount(100, 100)` which contains the owner name.  The observation
/// guard MUST confirm (owner-call observation on a ReturnValue family), so the
/// finding MUST remain `class:exposed, discriminate:yes`.
///
/// This is the over-correction control: future tightening that accidentally
/// downgrades a genuine whole-value return discriminator will fail here.
#[test]
fn ts_returnvalue_genuinely_observed_control() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 8,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "applies discount".to_string(),
        local_name: "applies discount".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "expect(applyDiscount(100, 100)).toBe(90);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            // Owner name is IN the observed_expression — confirms ReturnValue.
            observed_start: None,
            observed_expression: Some("applyDiscount(100, 100)".to_string()),
            expected_value_or_variant: Some("90".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let finding = classify_change(
        Path::new("src/discount.ts"),
        3,
        "  return amount - 12;",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST stay exposed — the owner-call observation confirms the return value.
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "expected Exposed (owner-call observation on ReturnValue), got {:?}",
        finding.class
    );
    assert!(
        matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "expected discriminate==Yes, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    Ok(())
}

/// Repro control (RIPR-SPEC-0098 value-sink extension): a ReturnValue seam
/// whose confirming strong assertion observes an UNRELATED expression.
/// The test calls the changed owner (`applyDiscount(100, 10);` →
/// DirectOwnerCall relation) but its only strong assertion is
/// `expect(formatDate(now)).toBe('2024-01-01')` — neither the owner name nor
/// a changed token (`amount`) appears in the observed_expression. Before the
/// value-sink extension this classified `exposed`; now the observation guard
/// MUST fail closed and downgrade to `weakly_exposed` with a
/// `propagation_unknown` limitation.
#[test]
fn ts_returnvalue_unrelated_strong_assertion_downgrades() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 8,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: Vec::new(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        source_text: None,
    };
    let test = TypeScriptTest {
        name: "discount side checks".to_string(),
        local_name: "discount side checks".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(100, 10);\nexpect(formatDate(now)).toBe('2024-01-01');"
            .to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            // Unrelated expression: no owner name, no changed token (`amount`).
            observed_start: None,
            observed_expression: Some("formatDate(now)".to_string()),
            expected_value_or_variant: Some("'2024-01-01'".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let finding = classify_change(
        Path::new("src/discount.ts"),
        3,
        "  return amount - 12;",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST downgrade: the strong assertion observes an unrelated expression.
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "expected WeaklyExposed (unrelated strong assertion on ReturnValue), got {:?}",
        finding.class
    );
    assert!(
        !matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "discriminate must not be Yes after value-sink observation guard, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    let all_text: String = finding.missing.join("\n");
    assert!(
        all_text.contains("propagation_unknown"),
        "expected propagation_unknown in missing, got: {all_text:?}"
    );
    Ok(())
}

/// Over-correction control (RIPR-SPEC-0098 value-sink extension): the exact
/// audit repro — changed line `return amount - 12;` — but this time the test
/// asserts the OWNER CALL (`expect(applyDiscount(100, 10)).toBe(88)`), so the
/// observed_expression references the owner and the guard MUST confirm. The
/// finding stays `class:exposed, discriminate:yes`.
#[test]
fn ts_returnvalue_owner_call_observation_stays_exposed() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 8,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: Vec::new(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        source_text: None,
    };
    let test = TypeScriptTest {
        name: "applies discount".to_string(),
        local_name: "applies discount".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "expect(applyDiscount(100, 10)).toBe(88);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            // Owner name is IN the observed_expression — confirms ReturnValue.
            observed_start: None,
            observed_expression: Some("applyDiscount(100, 10)".to_string()),
            expected_value_or_variant: Some("88".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let finding = classify_change(
        Path::new("src/discount.ts"),
        3,
        "  return amount - 12;",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST stay exposed — the owner-call observation confirms the return value.
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "expected Exposed (owner-call observation on ReturnValue), got {:?}",
        finding.class
    );
    assert!(
        matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "expected discriminate==Yes, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    Ok(())
}

/// One-hop aliasing control (RIPR-SPEC-0108 `must_stay_exposed` controls):
/// the canonical assert-the-return-value pattern captures the owner call in
/// a local and asserts the local — `const result = applyDiscount(100, 10);
/// expect(result).toBe(88)`. The bare-local `observed_expression` (`result`)
/// carries no owner reference, but the initializer does, so the guard MUST
/// confirm via the one-hop aliasing credit and keep the finding
/// `class:exposed, discriminate:yes` (no repair packet, no receipt command).
#[test]
fn ts_returnvalue_owner_aliased_local_observation_stays_exposed() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 8,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: Vec::new(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        source_text: None,
    };
    let test = TypeScriptTest {
        name: "applies discount".to_string(),
        local_name: "applies discount".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const result = applyDiscount(100, 10);\nexpect(result).toBe(88);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            // Bare local — no owner name, no changed token in the expression
            // itself; only the initializer aliases the owner call.
            observed_start: None,
            observed_expression: Some("result".to_string()),
            expected_value_or_variant: Some("88".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let finding = classify_change(
        Path::new("src/discount.ts"),
        3,
        "  return amount - 12;",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST stay exposed — the aliased local observes the changed sink.
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "expected Exposed (owner-aliased local observation on ReturnValue), got {:?}",
        finding.class
    );
    assert!(
        matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "expected discriminate==Yes, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    Ok(())
}

/// Aliasing negative control: a bare-local observed_expression whose
/// initializer is an UNRELATED call (`const other = formatDate(now)`) does
/// not observe the changed sink, even when the test body also calls the
/// owner (`applyDiscount(100, 10);` establishes reach). The one-hop credit
/// must NOT fire, the guard fails closed, and the finding downgrades to
/// `weakly_exposed`.
#[test]
fn ts_returnvalue_unrelated_aliased_local_observation_downgrades() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 8,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: Vec::new(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        source_text: None,
    };
    let test = TypeScriptTest {
        name: "discount side checks".to_string(),
        local_name: "discount side checks".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(100, 10);\nconst other = formatDate(now);\nexpect(other).toBe('2024-01-01');"
            .to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            // Bare local, but the initializer names neither the owner nor a
            // changed token — the aliasing credit must not fire.
            observed_start: None,
            observed_expression: Some("other".to_string()),
            expected_value_or_variant: Some("'2024-01-01'".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }].into(),
    };
    let finding = classify_change(
        Path::new("src/discount.ts"),
        3,
        "  return amount - 12;",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST downgrade — the aliased local does not observe the changed sink.
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "expected WeaklyExposed (unrelated aliased local on ReturnValue), got {:?}",
        finding.class
    );
    assert!(
        !matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "discriminate must not be Yes after value-sink observation guard, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    Ok(())
}

/// Conservative no-downgrade (RIPR-SPEC-0098 §fixture-3): a SideEffect where
/// the test body has TWO strong assertions — one asserting the owner return
/// value (`observed_expression = "trackAction(...)"`) AND one asserting a
/// closure-local side-effect variable (`observed_expression = "sideEffectLog"`).
///
/// Because the second assertion does NOT contain the owner name, the guard
/// treats it as a potential effect observer and returns `confirmed = true`.
/// The finding MUST stay `class:exposed` — we do not downgrade when any
/// assertion is asserting something other than the owner return value.
#[test]
fn ts_sibling_assertion_non_owner_prevents_downgrade() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "side-effect is visible and return value correct".to_string(),
        local_name: "side-effect is visible and return value correct".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const discount = applyDiscount(100, 10);\nconsole.log(discount);\nexpect(applyDiscount(100, 10)).toBe(90);\nexpect(sideEffectLog).toBe(true);".to_string(),
        assertions: vec![
            TypeScriptAssertion {
                matcher: "toBe".to_string(),
                argument_count: 1,
                line: 3,
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                mock_payload: None,
                error_payload: None,
                // This assertion contains the owner name → owner-return-value pattern.
                observed_start: None,
                observed_expression: Some("applyDiscount(100, 10)".to_string()),
                expected_value_or_variant: Some("90".to_string()),
                has_dynamic_matcher_arg: false,
                dynamic_expected_text: None,
                oracle_confidence: OracleConfidence::High,
                rendered_call: None,
                loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
            },
            TypeScriptAssertion {
                matcher: "toBe".to_string(),
                argument_count: 1,
                line: 4,
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                mock_payload: None,
                error_payload: None,
                // This assertion does NOT contain the owner name → could be effect observer.
                observed_start: None,
                observed_expression: Some("sideEffectLog".to_string()),
                expected_value_or_variant: Some("true".to_string()),
                has_dynamic_matcher_arg: false,
                dynamic_expected_text: None,
                oracle_confidence: OracleConfidence::High,
                rendered_call: None,
                loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
            },
        ],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }].into(),
    };
    // Changed line: SideEffect (console.log call)
    let finding = classify_change(
        Path::new("src/discount.ts"),
        4,
        "    console.log(\"audit\", amount * 9);",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // Because `sideEffectLog` does NOT contain the owner name, the guard
    // treats it as a potential side-effect observer → observation confirmed.
    // The finding MUST stay Exposed (conservative: no downgrade when any
    // assertion might be observing the side effect via a side channel).
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "expected Exposed (non-owner assertion prevents downgrade), got {:?}",
        finding.class
    );
    Ok(())
}

/// Import-bound callee control (#11244 staged-(b) narrowing,
/// `unrelated_or_shadowed_imports_remain_real_effect_observers`): an
/// observed call whose callee the test file IMPORTS keeps confirming, even
/// when the import comes from another module under another name. A renamed
/// same-named import (`support.emitReceipt as discount`) reading the
/// captured log is the classic effect-channel shape, and static reading
/// cannot see through it — so an import binding is never affirmative
/// foreign evidence. The test calls the owner (`emitReceipt(100)`) and
/// asserts the imported call (`expect(discount()).toBe(900)`); the finding
/// MUST stay `class:exposed, discriminate:yes`.
#[test]
fn ts_sideeffect_imported_callee_observation_stays_exposed() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "emitReceipt".to_string(),
        file: PathBuf::from("src/receipt.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "audit contract".to_string(),
        local_name: "audit contract".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/receipt.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "emitReceipt(100);\nexpect(discount()).toBe(900);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            // Import-bound callee from another module: not owner, not alias,
            // but bound — never affirmative foreign evidence.
            observed_start: None,
            observed_expression: Some("discount()".to_string()),
            expected_value_or_variant: Some("900".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![
            TypeScriptImport {
                source: "../src/receipt".to_string(),
                imported: Some("emitReceipt".to_string()),
                local: "emitReceipt".to_string(),
                namespace: false,
            },
            TypeScriptImport {
                source: "../src/support".to_string(),
                imported: Some("emitReceipt".to_string()),
                local: "discount".to_string(),
                namespace: false,
            },
        ]
        .into(),
    };
    // Changed line: SideEffect (console.log call)
    let finding = classify_change(
        Path::new("src/receipt.ts"),
        4,
        "    console.log(\"audit\", amount * 9);",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST stay exposed — the imported callee may read the effect channel.
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "expected Exposed (import-bound callee keeps confirmation), got {:?}",
        finding.class
    );
    assert!(
        matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "expected discriminate==Yes, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    Ok(())
}

/// Compound-expression control (#11244 staged-(b) follow-up): a strong
/// assertion that reads BOTH a foreign call and the effect channel —
/// `expect(formatDate(now) && sideEffectLog).toBe(true)` — observes the
/// effect through the channel conjunct, so the foreign call is not the whole
/// observation. The callee extractor only credits a call spanning the whole
/// expression; trailing operators keep the side-channel confirmation and the
/// finding MUST stay `class:exposed, discriminate:yes`.
#[test]
fn ts_sideeffect_compound_foreign_and_channel_observation_stays_exposed() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "discount side checks".to_string(),
        local_name: "discount side checks".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(100, 10);\nexpect(formatDate(now) && sideEffectLog).toBe(true);"
            .to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            // Compound: a foreign call AND the channel conjunct.
            observed_start: None,
            observed_expression: Some("formatDate(now) && sideEffectLog".to_string()),
            expected_value_or_variant: Some("true".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    // Changed line: SideEffect (console.log call)
    let finding = classify_change(
        Path::new("src/discount.ts"),
        4,
        "    console.log(\"audit\", amount * 9);",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST stay exposed — the assertion also reads the effect channel.
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "expected Exposed (compound foreign call plus channel observation), got {:?}",
        finding.class
    );
    assert!(
        matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "expected discriminate==Yes, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    Ok(())
}

/// Effect-seam mirror of `ts_returnvalue_unrelated_strong_assertion_downgrades`
/// (#11244 staged-(b) first slice): a SideEffect seam (`console.log` change)
/// whose only strong assertion observes an affirmatively FOREIGN call —
/// `expect(formatDate(now)).toBe(...)` names neither the owner, a changed
/// token, nor an admitted alias, and `formatDate` is bound nowhere in the
/// test. The side-channel theory (closure-local / captured-mock observer)
/// does not cover a call to an unbound non-owner callee, so the guard MUST
/// fail closed and downgrade to `weakly_exposed` with a
/// `propagation_unknown` limitation.
#[test]
fn ts_sideeffect_unrelated_strong_assertion_downgrades() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "discount side checks".to_string(),
        local_name: "discount side checks".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(100, 10);\nexpect(formatDate(now)).toBe('2024-01-01');"
            .to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            // Foreign call: no owner name, no changed token, unbound callee.
            observed_start: None,
            observed_expression: Some("formatDate(now)".to_string()),
            expected_value_or_variant: Some("'2024-01-01'".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    // Changed line: SideEffect (console.log call)
    let finding = classify_change(
        Path::new("src/discount.ts"),
        4,
        "    console.log(\"audit\", amount * 9);",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST downgrade: the strong assertion observes a foreign call, not the
    // changed effect.
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "expected WeaklyExposed (unrelated strong assertion on SideEffect), got {:?}",
        finding.class
    );
    assert!(
        !matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "discriminate must not be Yes after effect-sink observation guard, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    let all_text: String = finding.missing.join("\n");
    assert!(
        all_text.contains("propagation_unknown"),
        "expected propagation_unknown in missing, got: {all_text:?}"
    );
    Ok(())
}

/// FieldConstruction control (RIPR-SPEC-0098 §fixture-4): a FieldConstruction
/// change where the changed FIELD NAME appears in a strong `toEqual`
/// assertion's `observed_expression` — the token match confirms.  The finding
/// MUST stay `class:exposed`.
#[test]
fn ts_field_construction_observed_control() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "buildConfig".to_string(),
        file: PathBuf::from("src/config.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "builds config with timeout".to_string(),
        local_name: "builds config with timeout".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/config.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "expect(buildConfig()).toEqual({ timeout: 5000 });".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toEqual".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::WholeObjectEquality,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            // Contains the owner name — confirms via owner-call observation for value families.
            observed_start: None,
            observed_expression: Some("buildConfig()".to_string()),
            expected_value_or_variant: Some("{ timeout: 5000 }".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/config".to_string(),
            imported: Some("buildConfig".to_string()),
            local: "buildConfig".to_string(),
            namespace: false,
        }]
        .into(),
    };
    // Changed line: a field value assignment (FieldConstruction)
    let finding = classify_change(
        Path::new("src/config.ts"),
        3,
        "  timeout: 5000,",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // Owner-call observation on a value family → guard confirms → Exposed.
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "expected Exposed (owner-call observation on FieldConstruction), got {:?}",
        finding.class
    );
    assert!(
        matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "expected discriminate==Yes, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    Ok(())
}

/// FieldConstruction downgrade mirror (Droid Auto Review confirmed finding
/// on #4095): the value-family guard branch is shared between ReturnValue
/// and FieldConstruction, so this control pins the sibling seam directly
/// instead of inferring it from the ReturnValue control. A FieldConstruction
/// change (`timeout: 5000,`) reached by a test whose only strong assertion
/// observes an UNRELATED expression MUST downgrade to `weakly_exposed` with
/// a `propagation_unknown` limitation — symmetric to
/// `ts_returnvalue_unrelated_strong_assertion_downgrades`.
#[test]
fn ts_fieldconstruction_unrelated_strong_assertion_downgrades() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "buildConfig".to_string(),
        file: PathBuf::from("src/config.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: Vec::new(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        source_text: None,
    };
    let test = TypeScriptTest {
        name: "config side checks".to_string(),
        local_name: "config side checks".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/config.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "buildConfig();\nexpect(formatDate(now)).toBe('2024-01-01');".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            // Unrelated expression: no owner name, no changed token (`timeout`).
            observed_start: None,
            observed_expression: Some("formatDate(now)".to_string()),
            expected_value_or_variant: Some("'2024-01-01'".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/config".to_string(),
            imported: Some("buildConfig".to_string()),
            local: "buildConfig".to_string(),
            namespace: false,
        }]
        .into(),
    };
    // Changed line: a field value assignment (FieldConstruction).
    let finding = classify_change(
        Path::new("src/config.ts"),
        3,
        "  timeout: 5000,",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST downgrade: the strong assertion observes an unrelated expression.
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "expected WeaklyExposed (unrelated strong assertion on FieldConstruction), got {:?}",
        finding.class
    );
    assert!(
        !matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "discriminate must not be Yes after value-sink observation guard, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    let all_text: String = finding.missing.join("\n");
    assert!(
        all_text.contains("propagation_unknown"),
        "expected propagation_unknown in missing, got: {all_text:?}"
    );
    Ok(())
}

/// #14814: a FieldConstruction change read through a SIBLING field of the
/// returned literal is not observed. `f()` builds `{ retries, verbose }` and
/// the edit moves `retries`; a test asserting `f().verbose` reads a different
/// field, so it cannot witness the changed one. The owner-call blanket credit
/// promoted it to `exposed` only because the expression names `f`. It must
/// downgrade to `weakly_exposed` / `propagation_unknown`, matching the Rust
/// `one_hop_field_projection_sibling` precedent.
#[test]
fn ts_fieldconstruction_sibling_field_read_downgrades() -> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function f(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let test_src = "import { f } from \"./owner\";\ntest(\"verbose flag\", () => { expect(f().verbose).toBe(false); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    assert_eq!(owners.len(), 1, "expected one owner from live extractor");
    assert_eq!(tests.len(), 1, "expected one test from live extractor");

    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "sibling-field read must not read as exposed, got {:?}",
        finding.class
    );
    assert!(
        !matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "discriminate must not be Yes for a sibling-field read, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    let all_text: String = finding.missing.join("\n");
    assert!(
        all_text.contains("propagation_unknown"),
        "expected propagation_unknown in missing, got: {all_text:?}"
    );
    Ok(())
}

/// #14856: the alias form of #14814. `const cfg = buildConfig()` puts the
/// owner call in a local, so the assertion `cfg.verbose` never names the
/// owner call; a read of the sibling field through that alias still cannot
/// witness the `retries` change and must downgrade to `weakly_exposed`.
#[test]
fn ts_fieldconstruction_alias_sibling_field_read_downgrades() -> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function buildConfig(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let test_src = "import { buildConfig } from \"./owner\";\ntest(\"verbose flag\", () => { const cfg = buildConfig(); expect(cfg.verbose).toBe(false); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "an alias sibling-field read must not read as exposed, got {:?}",
        finding.class
    );
    // The downgrade must be affirmative, like the direct form: the row
    // asserts, but not on the changed value, not merely unconfirmed.
    assert_eq!(
        finding.related_tests.first().map(|row| row.miss),
        Some(Some(crate::domain::RelatedTestMiss::AssertionNotObserving)),
        "an alias sibling-field read must be affirmatively not observing, rows: {:?}",
        finding.related_tests
    );
    Ok(())
}

/// #14856 control: the changed field through the same alias stays
/// `exposed`. A fix that downgrades both is over-broad.
#[test]
fn ts_fieldconstruction_alias_changed_field_read_stays_exposed() -> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function buildConfig(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let test_src = "import { buildConfig } from \"./owner\";\ntest(\"retries\", () => { const cfg = buildConfig(); expect(cfg.retries).toBe(5); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "the changed field read through an alias must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #14856: the bracket and optional-chain forms of the alias sibling read
/// downgrade affirmatively too, like the dotted form.
#[test]
fn ts_fieldconstruction_alias_bracket_and_optional_sibling_reads_downgrade() -> Result<(), String> {
    for test_src in [
        "import { buildConfig } from \"./owner\";\ntest(\"verbose flag\", () => { const cfg = buildConfig(); expect(cfg[\"verbose\"]).toBe(false); });\n",
        "import { buildConfig } from \"./owner\";\ntest(\"verbose flag\", () => { const cfg = buildConfig(); expect(cfg?.verbose).toBe(false); });\n",
    ] {
        let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function buildConfig(): C {\n  return { retries: 3, verbose: false };\n}\n";
        let owners = extract_owners(Path::new("owner.ts"), owner_src);
        let tests = extract_tests(Path::new("owner.test.ts"), test_src);
        let finding = classify_change_with_alias_state(
            Path::new("owner.ts"),
            3,
            "  return { retries: 5, verbose: false };",
            Some("  return { retries: 3, verbose: false };"),
            &owners,
            &tests,
            None,
            &ReExportIndex::empty(),
            None,
            None,
        )
        .ok_or_else(|| "expected a finding".to_string())?;
        assert!(
            matches!(finding.class, ExposureClass::WeaklyExposed),
            "an alias bracket/optional sibling read must not read as exposed, got {:?} for {test_src:?}",
            finding.class
        );
        assert_eq!(
            finding.related_tests.first().map(|row| row.miss),
            Some(Some(crate::domain::RelatedTestMiss::AssertionNotObserving)),
            "an alias bracket/optional sibling read must be affirmatively not observing for {test_src:?}"
        );
    }
    Ok(())
}

/// #14856 should-stay controls: a whole-object assertion on the alias pins
/// every field and stays `exposed`; a sibling read on a FOREIGN local stays
/// unexposed without the alias guard needing to claim it.
#[test]
fn ts_fieldconstruction_alias_whole_object_and_foreign_local_stay() -> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function buildConfig(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let whole_src = "import { buildConfig } from \"./owner\";\ntest(\"whole\", () => { const cfg = buildConfig(); expect(cfg).toEqual({ retries: 5, verbose: false }); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), whole_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "a whole-object assertion on the alias must stay exposed, got {:?}",
        finding.class
    );

    let foreign_src = "import { buildConfig } from \"./owner\";\ntest(\"foreign\", () => { buildConfig(); const other = { retries: 3, verbose: false }; expect(other.verbose).toBe(false); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), foreign_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        !matches!(finding.class, ExposureClass::Exposed),
        "a foreign local read must not read as exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #15875 review: a local bound to a PROJECTION of the owner result
/// (`const retries = buildConfig(5).retries`) holds the changed field
/// itself, not the whole result. A read inside it (`retries.limit`)
/// observes the change and must stay `exposed`; the sibling guard must
/// not treat the projected alias as a whole-result alias.
#[test]
fn ts_fieldconstruction_projected_alias_read_stays_exposed() -> Result<(), String> {
    let owner_src = "export function buildConfig(limit: number) {\n  return { retries: { limit: 3 }, verbose: false };\n}\n";
    let test_src = "import { buildConfig } from \"./owner\";\ntest(\"retries limit\", () => { const retries = buildConfig(5).retries; expect(retries.limit).toBe(5); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return { retries: { limit: limit }, verbose: false };",
        Some("  return { retries: { limit: 3 }, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "a read inside a projected alias of the changed field must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #15875 review: the changed field can select the asserted value from
/// inside a computed index (`cfg.items[cfg.selectedIndex]`). The alias
/// member check must see `selectedIndex` inside the brackets; the
/// sibling guard must not downgrade the assertion.
#[test]
fn ts_fieldconstruction_alias_index_read_stays_exposed() -> Result<(), String> {
    let owner_src = "export function buildConfig(selectedIndex: number) {\n  return { selectedIndex: 0, items: [{ label: \"first\" }, { label: \"second\" }] };\n}\n";
    let test_src = "import { buildConfig } from \"./owner\";\ntest(\"selected label\", () => { const cfg = buildConfig(1); expect(cfg.items[cfg.selectedIndex].label).toBe(\"second\"); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return { selectedIndex: selectedIndex, items: [{ label: \"first\" }, { label: \"second\" }] };",
        Some("  return { selectedIndex: 0, items: [{ label: \"first\" }, { label: \"second\" }] };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "a changed field read inside a computed index must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #14857: a change that moves TWO values of the returned literal cannot be
/// reduced to one changed field, so #14814's single-field guard is skipped.
/// A test that reads a THIRD, untouched field still cannot witness the
/// change: it must read `weakly_exposed`, not `exposed`.
#[test]
fn ts_fieldconstruction_multi_value_change_untouched_field_downgrades() -> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean; timeout: number }\nexport function f(): C {\n  return { retries: 3, verbose: false, timeout: 30 };\n}\n";
    let test_src = "import { f } from \"./owner\";\ntest(\"timeout\", () => { expect(f().timeout).toBe(30); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: true, timeout: 30 };",
        Some("  return { retries: 3, verbose: false, timeout: 30 };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "a read of an untouched field must not read as exposed when two values moved, got {:?}",
        finding.class
    );
    assert!(
        !matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "discriminate must not be Yes for an untouched-field read, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    Ok(())
}

/// #14857 control A: the same two-value change, but the assertion names
/// EITHER changed field. That read pins a value the edit moved, so it stays
/// `exposed`. A fix that downgrades this too is over-broad.
#[test]
fn ts_fieldconstruction_multi_value_change_named_read_stays_exposed() -> Result<(), String> {
    for (field, expected) in [("retries", "5"), ("verbose", "true")] {
        let owner_src = "export interface C { retries: number; verbose: boolean; timeout: number }\nexport function f(): C {\n  return { retries: 3, verbose: false, timeout: 30 };\n}\n";
        let test_src = format!(
            "import {{ f }} from \"./owner\";\ntest(\"{field}\", () => {{ expect(f().{field}).toBe({expected}); }});\n"
        );

        let owners = extract_owners(Path::new("owner.ts"), owner_src);
        let tests = extract_tests(Path::new("owner.test.ts"), &test_src);
        let finding = classify_change_with_alias_state(
            Path::new("owner.ts"),
            3,
            "  return { retries: 5, verbose: true, timeout: 30 };",
            Some("  return { retries: 3, verbose: false, timeout: 30 };"),
            &owners,
            &tests,
            None,
            &ReExportIndex::empty(),
            None,
            None,
        )
        .ok_or_else(|| "expected a finding".to_string())?;

        assert!(
            matches!(finding.class, ExposureClass::Exposed),
            "a read of the changed field `{field}` must stay exposed, got {:?}",
            finding.class
        );
    }
    Ok(())
}

/// #14857 round 1 (Devin): a whole-object assertion whose subject is a
/// nullish fallback (`f() ?? defaults.config`) receives the whole object
/// `f()` returns, so it notices both changed values and stays `exposed`.
/// The trailing `.config` belongs to the fallback, not to `f()`; treating it
/// as an untouched field of the owner would be an over-correction.
#[test]
fn ts_fieldconstruction_multi_value_change_nullish_fallback_whole_object_stays_exposed()
-> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean; timeout: number }\nexport function f(): C {\n  return { retries: 3, verbose: false, timeout: 30 };\n}\n";
    let test_src = "import { f } from \"./owner\";\nconst defaults = { config: { retries: 3, verbose: false, timeout: 30 } };\ntest(\"whole\", () => { expect(f() ?? defaults.config).toEqual({ retries: 3, verbose: false, timeout: 30 }); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: true, timeout: 30 };",
        Some("  return { retries: 3, verbose: false, timeout: 30 };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "a whole-object assertion through a nullish fallback must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #14928: classify the #14857 two-value change (`retries` and `verbose`
/// move) against a test whose single assertion is `expect(<subject>)…`.
fn ts_multi_value_change_class_for_subject(
    subject: &str,
    matcher: &str,
) -> Result<ExposureClass, String> {
    let owner_src = "export interface C { retries: number; verbose: boolean; timeout: number; enabled: boolean }\nexport function f(): C {\n  return { retries: 3, verbose: false, timeout: 30, enabled: true };\n}\n";
    let test_src = format!(
        "import {{ f }} from \"./owner\";\nconst defaults = {{ config: {{ retries: 3, verbose: false, timeout: 30, enabled: true }} }};\nconst limit = 4;\ntest(\"subject\", () => {{ expect({subject}).{matcher}; }});\n"
    );
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), &test_src);
    assert_eq!(owners.len(), 1, "expected one owner from live extractor");
    assert_eq!(tests.len(), 1, "expected one test from live extractor");
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: true, timeout: 30, enabled: true };",
        Some("  return { retries: 3, verbose: false, timeout: 30, enabled: true };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| format!("expected a finding for `{subject}`"))?;
    Ok(finding.class)
}

/// #14928: the untouched-field guard must apply to every base that is a
/// plain projection of the owner's result. A postfix non-null assertion and a
/// prefix negation each still read a field the edit never touched, so neither
/// may inherit the blanket owner-call credit. A generic call
/// (`f<string>().timeout`) is covered by the grammar test below: the owner-call
/// reader does not yet resolve `f<T>(...)`, so end to end it already reads
/// `weakly_exposed` and cannot discriminate here.
#[test]
fn ts_fieldconstruction_multi_value_change_untouched_field_through_plain_chain_downgrades()
-> Result<(), String> {
    for (subject, matcher) in [
        ("f()!.timeout", "toBe(30)"),
        ("!f().enabled", "toBe(false)"),
        ("!f()?.enabled", "toBe(false)"),
        // Review of #15607: bases the earlier operator check already guarded
        // stay guarded under the grammar.
        ("void f().timeout", "toBeUndefined()"),
        ("~f().timeout", "toBe(-31)"),
        ("delete f().timeout", "toBe(true)"),
        ("[f()][0].timeout", "toBe(30)"),
        ("[f()][0]?.timeout", "toBe(30)"),
    ] {
        let class = ts_multi_value_change_class_for_subject(subject, matcher)?;
        assert!(
            matches!(class, ExposureClass::WeaklyExposed),
            "`{subject}` reads an untouched field and must be weakly_exposed, got {class:?}"
        );
    }
    Ok(())
}

/// #14928 controls: the same plain-chain shapes that read EITHER changed
/// field, or receive the whole object, keep `exposed`; a compound base
/// (`??`, a comparison, a ternary) is not a projection and keeps its credit.
#[test]
fn ts_fieldconstruction_multi_value_change_plain_chain_changed_or_compound_stays_exposed()
-> Result<(), String> {
    for (subject, matcher) in [
        ("f()!.verbose", "toBe(true)"),
        ("!f().verbose", "toBe(false)"),
        (
            "f() ?? defaults.config",
            "toEqual({ retries: 5, verbose: true, timeout: 30, enabled: true })",
        ),
        (
            "f()! ?? defaults.config",
            "toEqual({ retries: 5, verbose: true, timeout: 30, enabled: true })",
        ),
        // A comparison and a ternary over an UNTOUCHED field: the base is
        // compound, so the guard does not apply.
        ("limit < f().timeout", "toBe(true)"),
        ("cond ? f().timeout : 0", "toBe(30)"),
        ("limit < f() > (bounds).minimum", "toBe(true)"),
    ] {
        let class = ts_multi_value_change_class_for_subject(subject, matcher)?;
        assert!(
            matches!(class, ExposureClass::Exposed),
            "`{subject}` must stay exposed, got {class:?}"
        );
    }
    Ok(())
}

/// #14928: the plain-chain grammar itself, independent of the classifier.
#[test]
fn ts_chain_is_plain_projection_accepts_chains_and_rejects_compounds() {
    use super::classifier::ts_chain_is_plain_projection as plain;
    for base in [
        "f()",
        "a.f()",
        "this.g()",
        "f()?",
        "f()!",
        "!f()",
        "!!f()",
        "f<string>()",
        "f<Map<string, number[]>>()",
        "f<() => void>()",
        "f<A | B>()",
        "f()?.g<T>()",
        "f?.()",
        "f()[0]",
        "(f())",
        "new F()",
        "await f()",
        // Admitted by the original operator check, kept by the union.
        "void f()",
        "~f()",
        "delete f()",
        "typeof f()",
        "[f()][0]",
        "this.#impl()",
    ] {
        assert!(plain(base), "`{base}` is a plain chain");
    }
    for base in [
        "f() ?? defaults",
        "f() || fallback",
        "cond ? f() : g()",
        "a, f()",
        "x = f()",
        "a < b",
        "a < b > c",
        "f<string>",
        "f() > 0",
        "f()! != g()",
        "f() !== g()",
        "a + f()",
        "a ! b",
        // Devin review: a call inside a would-be type-argument list is a
        // chained comparison, not a generic call.
        "limit < f() > (bounds)",
        "a < g(x) > (y)",
    ] {
        assert!(!plain(base), "`{base}` is not a plain chain");
    }
    // An empty base holds no operator, so the original reading (kept by the
    // union) guards it, as it did before #14928: the fail-closed direction.
    assert!(plain(""), "an empty base stays guarded");
}

/// #14814 control: the changed field itself, read off the owner's result,
/// still confirms. `expect(f().retries)` observes `retries`, so the finding
/// stays `exposed`. A fix that suppressed this too would over-apply.
#[test]
fn ts_fieldconstruction_changed_field_read_stays_exposed() -> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function f(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let test_src = "import { f } from \"./owner\";\ntest(\"retries\", () => { expect(f().retries).toBe(5); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "the changed field read by name must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #15285: `??` -> `||` differs only for a falsy non-nullish operand
/// (`""`, `0`, `false`). A test that only supplies `"-"` passes on both
/// versions, so it must read `weakly_exposed`, not `exposed`.
#[test]
fn ts_input_class_nullish_to_or_without_falsy_input_downgrades() -> Result<(), String> {
    let owner_src = "export function joinWords(words: string[], delimiter?: string): string {\n  return words.join(delimiter ?? \" \");\n}\n";
    let test_src = "import { joinWords } from \"./owner\";\ntest(\"dash\", () => { expect(joinWords([\"a\", \"b\"], \"-\")).toBe(\"a-b\"); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return words.join(delimiter || \" \");",
        Some("  return words.join(delimiter ?? \" \");"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "?? -> || with no falsy input must read weakly_exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #15285 control: a test supplying the falsy class (`""`) discriminates
/// `??` from `||`, so it stays `exposed`.
#[test]
fn ts_input_class_nullish_to_or_with_falsy_input_stays_exposed() -> Result<(), String> {
    let owner_src = "export function joinWords(words: string[], delimiter?: string): string {\n  return words.join(delimiter ?? \" \");\n}\n";
    let test_src = "import { joinWords } from \"./owner\";\ntest(\"empty\", () => { expect(joinWords([\"a\", \"b\"], \"\")).toBe(\"ab\"); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return words.join(delimiter || \" \");",
        Some("  return words.join(delimiter ?? \" \");"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "?? -> || with an empty-string input must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #15285: dropping `.trim()` differs only for whitespace-padded input.
/// A test with only unpadded input must read `weakly_exposed`.
#[test]
fn ts_input_class_dropped_trim_without_padded_input_downgrades() -> Result<(), String> {
    let owner_src =
        "export function slugify(text: string): string {\n  return text.trim().toLowerCase();\n}\n";
    let test_src = "import { slugify } from \"./owner\";\ntest(\"plain\", () => { expect(slugify(\"Hello World\")).toBe(\"hello world\"); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return text.toLowerCase();",
        Some("  return text.trim().toLowerCase();"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "dropped .trim() with no padded input must read weakly_exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #15285 control: a padded input discriminates a dropped `.trim()`.
#[test]
fn ts_input_class_dropped_trim_with_padded_input_stays_exposed() -> Result<(), String> {
    let owner_src =
        "export function slugify(text: string): string {\n  return text.trim().toLowerCase();\n}\n";
    let test_src = "import { slugify } from \"./owner\";\ntest(\"padded\", () => { expect(slugify(\"  Hello World  \")).toBe(\"hello world\"); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return text.toLowerCase();",
        Some("  return text.trim().toLowerCase();"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "dropped .trim() with a padded input must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #15285 control (method owner): a padded argument supplied through an
/// instance receiver (`new TokenValidator(...)` then
/// `validator.validate(" abc ")`) witnesses the added `.trim()`, so the
/// finding stays `exposed`. Mirrors
/// `typescript_same_method_owner_identity_positive`, which must never lose
/// `exposed`.
#[test]
fn ts_input_class_trim_on_method_with_padded_instance_input_stays_exposed() -> Result<(), String> {
    let owner_src = "export class TokenValidator {\n  private valid: Set<string>;\n  constructor(valid: string[]) { this.valid = new Set(valid); }\n  validate(token: string): boolean {\n    return this.valid.has(token.trim());\n  }\n}\n";
    let test_src = "import { TokenValidator } from \"./owner\";\ntest(\"padded\", () => { const validator = new TokenValidator([\"abc\"]); expect(validator.validate(\" abc \")).toBe(true); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        5,
        "    return this.valid.has(token.trim());",
        Some("    return this.valid.has(token);"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "padded instance input must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #15285 (method owner): the same method change with only an unpadded
/// instance input must read `weakly_exposed`.
#[test]
fn ts_input_class_trim_on_method_without_padded_input_downgrades() -> Result<(), String> {
    let owner_src = "export class TokenValidator {\n  private valid: Set<string>;\n  constructor(valid: string[]) { this.valid = new Set(valid); }\n  validate(token: string): boolean {\n    return this.valid.has(token.trim());\n  }\n}\n";
    let test_src = "import { TokenValidator } from \"./owner\";\ntest(\"plain\", () => { const validator = new TokenValidator([\"abc\"]); expect(validator.validate(\"abc\")).toBe(true); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        5,
        "    return this.valid.has(token.trim());",
        Some("    return this.valid.has(token);"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "unpadded instance input must read weakly_exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #15285: a changed destructured default differs only when the field is
/// omitted. A test that always supplies the field cannot discriminate it,
/// so it must not read `exposed`. (On this shape the changed line is not
/// itself a return sink, so the pre-existing observation guard already
/// caps it; the input-class guard keeps that cap if credit ever reaches
/// the `Exposed` branch.)
#[test]
fn ts_input_class_later_trim_edit_without_padded_input_downgrades() -> Result<(), String> {
    // An unchanged `.trim()` earlier in the line must not hide the edited
    // one: `a.trim() + text.trim()` -> `a.trim() + text` differs only for
    // padded `text`.
    let owner_src = "export function label(a: string, text: string): string {\n  return a.trim() + text.trim();\n}\n";
    let test_src = "import { label } from \"./owner\";\ntest(\"plain\", () => { expect(label(\"x\", \"Hello\")).toBe(\"xHello\"); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return a.trim() + text;",
        Some("  return a.trim() + text.trim();"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "later .trim() edit with no padded input must read weakly_exposed, got {:?}",
        finding.class
    );
    Ok(())
}

#[test]
fn ts_input_class_optional_trim_with_null_input_stays_exposed() -> Result<(), String> {
    // `text?.trim()` -> `text` also differs for `null` (old `undefined`,
    // new `null`), so a null-supplying test discriminates it.
    let owner_src = "export function show(text?: string | null): string {\n  return text?.trim() ?? \"none\";\n}\n";
    let test_src = "import { show } from \"./owner\";\ntest(\"null\", () => { expect(show(null)).toBe(\"none\"); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return text ?? \"none\";",
        Some("  return text?.trim() ?? \"none\";"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "?.trim() removal with a null input must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

#[test]
fn ts_input_class_trim_with_escaped_padding_stays_exposed() -> Result<(), String> {
    // Padding written as an escape (`\t`) discriminates a dropped `.trim()`.
    let owner_src =
        "export function slugify(text: string): string {\n  return text.trim().toLowerCase();\n}\n";
    let test_src = "import { slugify } from \"./owner\";\ntest(\"tab\", () => { expect(slugify(\"\\tHello\")).toBe(\"hello\"); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return text.toLowerCase();",
        Some("  return text.trim().toLowerCase();"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "escaped padding must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

#[test]
fn ts_input_class_trim_with_unicode_escape_padding_stays_exposed() -> Result<(), String> {
    // Padding written as a unicode escape in the source literal
    // (`"\\u0020Hello"`) discriminates a dropped `.trim()`.
    let owner_src =
        "export function slugify(text: string): string {\n  return text.trim().toLowerCase();\n}\n";
    let test_src = "import { slugify } from \"./owner\";\ntest(\"u\", () => { expect(slugify(\"\\u0020Hello\")).toBe(\"hello\"); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return text.toLowerCase();",
        Some("  return text.trim().toLowerCase();"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "unicode-escaped padding must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

#[test]
fn ts_input_class_trim_with_escaped_backslash_not_padded_downgrades() -> Result<(), String> {
    // A literal backslash followed by `t` (`"\\\\tHello"` in source) is
    // not padding: the escaped backslash consumes the pair, so no test
    // supplies the whitespace class and the finding downgrades.
    let owner_src =
        "export function slugify(text: string): string {\n  return text.trim().toLowerCase();\n}\n";
    let test_src = "import { slugify } from \"./owner\";\ntest(\"bs\", () => { expect(slugify(\"\\\\tHello\")).toBe(\"\\\\thello\"); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  return text.toLowerCase();",
        Some("  return text.trim().toLowerCase();"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "escaped backslash must not count as padding, got {:?}",
        finding.class
    );
    Ok(())
}

#[test]
fn ts_input_class_destructured_default_with_supplied_field_not_exposed() -> Result<(), String> {
    let owner_src = "export function greet(options: { name: string; punct?: string }): string {\n  const { name, punct = \"!\" } = options;\n  return name + punct;\n}\n";
    let test_src = "import { greet } from \"./owner\";\ntest(\"supplied\", () => { expect(greet({ name: \"a\", punct: \"!\" })).toBe(\"a!\"); });\n";
    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        2,
        "  const { name, punct = \"?\" } = options;",
        Some("  const { name, punct = \"!\" } = options;"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert!(
        !matches!(finding.class, ExposureClass::Exposed),
        "destructured default with the field always supplied must not read exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #14814 control: a whole-object assertion pins every field, the changed one
/// included, and keeps its verdict. Recorded on base as `exposed`; this test
/// pins that it does not move.
#[test]
fn ts_fieldconstruction_whole_object_assertion_is_unchanged() -> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function f(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let test_src = "import { f } from \"./owner\";\ntest(\"whole config\", () => { expect(f()).toEqual({ retries: 5, verbose: false }); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "a whole-object assertion pins the changed field, got {:?}",
        finding.class
    );
    Ok(())
}

/// #14814 F3 control: the read path passes THROUGH the changed field.
/// `f().retries.n` has `retries` on the path from the owner call to the
/// outermost segment, so it projects the changed field and keeps `exposed`.
/// A guard that keys only on the outermost segment hides a genuine exposure.
#[test]
fn ts_fieldconstruction_read_through_changed_field_stays_exposed() -> Result<(), String> {
    let owner_src = "export interface C { retries: { n: number }; verbose: boolean }\nexport function f(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let test_src = "import { f } from \"./owner\";\ntest(\"retries\", () => { expect(f().retries.n).toBe(5); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: { n: 5 }, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "a read through the changed field must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #14814 F1: `f()["verbose"]` is a field read too. A bracket string-literal
/// read of a sibling field cannot witness the change, so it downgrades exactly
/// like the dotted form.
#[test]
fn ts_fieldconstruction_bracket_sibling_field_read_downgrades() -> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function f(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let test_src = "import { f } from \"./owner\";\ntest(\"verbose flag\", () => { expect(f()[\"verbose\"]).toBe(false); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "a bracket sibling-field read must not read as exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #14814 must-not-move: a computed key (`f()[k]`) and an index (`f()[0]`) are
/// not field reads, so the sibling guard must not touch them. Both keep the
/// base verdict, `exposed`. Only a bare-identifier bracket key is rewritten.
#[test]
fn ts_fieldconstruction_computed_and_index_reads_stay_exposed() -> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function f(): C {\n  return { retries: 3, verbose: false };\n}\n";
    for test_src in [
        "import { f } from \"./owner\";\ntest(\"computed\", () => { const k = \"retries\"; expect(f()[k]).toBe(5); });\n",
        "import { f } from \"./owner\";\ntest(\"index\", () => { expect(f()[0]).toBe(5); });\n",
    ] {
        let owners = extract_owners(Path::new("owner.ts"), owner_src);
        let tests = extract_tests(Path::new("owner.test.ts"), test_src);
        let finding = classify_change_with_alias_state(
            Path::new("owner.ts"),
            3,
            "  return { retries: 5, verbose: false };",
            Some("  return { retries: 3, verbose: false };"),
            &owners,
            &tests,
            None,
            &ReExportIndex::empty(),
            None,
            None,
        )
        .ok_or_else(|| "expected a finding".to_string())?;

        assert!(
            matches!(finding.class, ExposureClass::Exposed),
            "a computed or index read must keep its base verdict, got {:?} for {test_src:?}",
            finding.class
        );
    }
    Ok(())
}

/// #14814 round 2: an operator glues onto the changed field's segment.
/// `f().retries || f().verbose` reads `retries`, so it witnesses the change
/// and must stay `exposed`; a dot-segment comparison sees `retries || f()`
/// and wrongly downgrades it.
#[test]
fn ts_fieldconstruction_mixed_expression_read_through_changed_field_stays_exposed()
-> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function f(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let test_src = "import { f } from \"./owner\";\ntest(\"retries\", () => { expect(f().retries || f().verbose).toBe(5); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "a mixed expression that reads the changed field must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #14814 round 2: optional chaining glues onto the changed field's segment.
/// `f().retries?.n` reads through `retries`, so it stays `exposed`; a
/// dot-segment comparison sees `retries?` and wrongly downgrades it.
#[test]
fn ts_fieldconstruction_optional_chain_read_through_changed_field_stays_exposed()
-> Result<(), String> {
    let owner_src = "export interface C { retries?: { n: number }; verbose: boolean }\nexport function f(): C {\n  return { retries: { n: 3 }, verbose: false };\n}\n";
    let test_src = "import { f } from \"./owner\";\ntest(\"retries\", () => { expect(f().retries?.n).toBe(5); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: { n: 5 }, verbose: false };",
        Some("  return { retries: { n: 3 }, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "an optional-chain read through the changed field must stay exposed, got {:?}",
        finding.class
    );
    Ok(())
}

/// #14814 round 3: a local that merely spells the changed field's name is not
/// a field read. `retries && f().verbose` reads only the sibling off the owner,
/// so it must downgrade; a whole-expression token scan finds the local and
/// wrongly keeps the credit, which is a false green on the strongest signal.
#[test]
fn ts_fieldconstruction_local_named_like_changed_field_does_not_keep_credit() -> Result<(), String>
{
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function f(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let test_src = "import { f } from \"./owner\";\ntest(\"sibling\", () => { const retries = 1; expect(retries && f().verbose).toBe(false); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "a local named like the changed field is not a field read, got {:?}",
        finding.class
    );
    Ok(())
}

/// #14814 round 3: the member check is owner-rooted, so a member read of the
/// same name on a DIFFERENT object is not a witness of the changed field.
#[test]
fn ts_fieldconstruction_foreign_member_named_like_changed_field_does_not_keep_credit()
-> Result<(), String> {
    let owner_src = "export interface C { retries: number; verbose: boolean }\nexport function f(): C {\n  return { retries: 3, verbose: false };\n}\n";
    let test_src = "import { f } from \"./owner\";\ntest(\"sibling\", () => { const other = { retries: 1 }; expect(other.retries && f().verbose).toBe(false); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    let finding = classify_change_with_alias_state(
        Path::new("owner.ts"),
        3,
        "  return { retries: 5, verbose: false };",
        Some("  return { retries: 3, verbose: false };"),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "a member read on another object is not the changed field, got {:?}",
        finding.class
    );
    Ok(())
}

/// LIVE-pipeline guard test (RIPR-SPEC-0098 §fixture-5, #1235): exercises the
/// REAL oracle extractor end-to-end. Source and test text are parsed by
/// `extract_owners` / `extract_tests`, so the assertions carry whatever
/// `observed_expression` the live extractor produces (NOT a hand-set field).
///
/// This is the regression guard the #1235 review demanded: it fails if the
/// observation guard ever regresses to a fail-OPEN that depends on
/// `observed_expression` being populated in a particular way. A swallowed
/// `console.log` side effect, observed only by value-shaped `toBe` assertions on
/// the owner return value, MUST downgrade to WeaklyExposed.
#[test]
fn ts_swallowed_console_log_downgrade_live_extractor() -> Result<(), String> {
    let owner_src = "export function applyDiscount(amount, threshold) {\n  console.log(\"audit\", amount * 9);\n  if (amount >= threshold) return amount - 12;\n  return amount;\n}\n";
    let test_src = "import { applyDiscount } from \"./owner\";\ntest(\"discount big\", () => { expect(applyDiscount(100, 100)).toBe(88); });\ntest(\"discount small\", () => { expect(applyDiscount(50, 100)).toBe(50); });\n";

    let owners = extract_owners(Path::new("owner.ts"), owner_src);
    let tests = extract_tests(Path::new("owner.test.ts"), test_src);
    assert_eq!(owners.len(), 1, "expected one owner from live extractor");
    assert!(
        !tests.is_empty(),
        "expected at least one test from live extractor"
    );
    // Sanity: the live extractor produces a strong assertion — proving the guard
    // keys on real extracted data, not a hand-set field.
    let any_strong = tests
        .iter()
        .flat_map(|t| t.assertions.iter())
        .any(|a| a.oracle_strength.rank() >= OracleStrength::Strong.rank());
    assert!(
        any_strong,
        "expected a strong assertion from live extractor"
    );

    // Changed line is the console.log side effect (line 2 of owner_src).
    let finding = classify_change(
        Path::new("owner.ts"),
        2,
        "  console.log(\"audit\", amount * 9);",
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "live extractor: expected WeaklyExposed after observation guard, got {:?}",
        finding.class
    );
    assert!(
        !matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "live extractor: discriminate must not be Yes, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    let all_text: String = finding.missing.join("\n");
    assert!(
        all_text.contains("propagation_unknown"),
        "live extractor: expected propagation_unknown in missing, got: {all_text:?}"
    );
    Ok(())
}

/// MockExpectation stays exposed (RIPR-SPEC-0098 §fixture-6, #1235): a
/// SideEffect change observed by a `toHaveBeenCalledWith` mock expectation IS a
/// genuine effect observer. The guard MUST confirm via `oracle_kind` alone
/// (MockExpectation), keeping the finding Exposed even when
/// `observed_expression` is None. This protects the effect-observer path from
/// the fail-closed downgrade.
#[test]
fn ts_side_effect_observed_by_mock_expectation_stays_exposed() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    // A strong MockExpectation assertion with observed_expression None — exactly
    // the live shape for `expect(spy).toHaveBeenCalledWith(...)` where the
    // decision must rest on oracle_kind, NOT observed_expression.
    let test = TypeScriptTest {
        name: "logs audit with discounted amount".to_string(),
        local_name: "logs audit with discounted amount".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "applyDiscount(100, 10);\nexpect(logSpy).toHaveBeenCalledWith(\"audit\", 900);"
            .to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toHaveBeenCalledWith".to_string(),
            argument_count: 2,
            line: 2,
            oracle_kind: OracleKind::MockExpectation,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: None,
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let finding = classify_change(
        Path::new("src/discount.ts"),
        4,
        "    console.log(\"audit\", amount * 9);",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "expected Exposed (MockExpectation observes the side effect), got {:?}",
        finding.class
    );
    assert!(
        matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "expected discriminate==Yes for MockExpectation, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    Ok(())
}

/// Should-stay-`weakly_exposed` control (RIPR-SPEC-0098 false-confirmation
/// family): a SideEffect seam whose discriminator is the call-effect sentence
/// `call tracker.record includes event` must NOT be confirmed by a strong
/// assertion that merely happens to call `.includes(...)` on the owner return
/// value. Before this control, the raw substring check
/// `observed.contains("includes")` promoted the swallowed side effect to
/// `Exposed`. Template vocabulary (`includes` / `occurs` / …) is generator
/// wording, not changed code, and dot-adjacent segments (`tracker`, `record`)
/// name a different receiver's members; none of them may confirm.
#[test]
fn ts_side_effect_includes_template_word_does_not_confirm() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "trackLogin".to_string(),
        file: PathBuf::from("src/tracker.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: Vec::new(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        source_text: None,
    };
    // The observed expression names the owner (so the side-channel arm does
    // not fire) but only "confirms" via the substring `includes` — which is
    // synthesized discriminator vocabulary, not a changed token.
    let test = TypeScriptTest {
        name: "tracks login and checks the label".to_string(),
        local_name: "tracks login and checks the label".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/tracker.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "expect(trackLogin(\"login\").includes(payload)).toBe(true);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("trackLogin(\"login\").includes(payload)".to_string()),
            expected_value_or_variant: Some("true".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/tracker".to_string(),
            imported: Some("trackLogin".to_string()),
            local: "trackLogin".to_string(),
            namespace: false,
        }]
        .into(),
    };
    // Changed line: SideEffect member call — the effect never escapes.
    let finding = classify_change(
        Path::new("src/tracker.ts"),
        4,
        "    tracker.record(event);",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // The `.includes(...)` assertion does NOT observe the call effect: it
    // must fail closed to weakly_exposed with a propagation_unknown limitation.
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "expected WeaklyExposed (template word must not confirm), got {:?}",
        finding.class
    );
    assert!(
        !matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "discriminate must not be Yes when only a template word matched, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    let all_text: String = finding.missing.join("\n");
    assert!(
        all_text.contains("propagation_unknown"),
        "expected propagation_unknown in missing, got: {all_text:?}"
    );
    Ok(())
}

// ── RIPR-SPEC-0099: tsconfig.json path-alias resolution ───────────────────────

/// Build a strong `toBe` assertion for RIPR-SPEC-0099 alias tests.
fn strong_be_assertion() -> TypeScriptAssertion {
    TypeScriptAssertion {
        matcher: "toBe".to_string(),
        argument_count: 1,
        line: 3,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        mock_payload: None,
        error_payload: None,
        observed_start: None,
        observed_expression: Some("applyDiscount(100, 10)".to_string()),
        expected_value_or_variant: Some("90".to_string()),
        has_dynamic_matcher_arg: false,
        dynamic_expected_text: None,
        oracle_confidence: OracleConfidence::High,
        rendered_call: None,
        loose_number_expected: false,
        expected_object_const: None,
        compares_reference_identity: false,
    }
}

/// RIPR-SPEC-0099 test 1 — POSITIVE (flag ON):
/// tsconfig baseUrl="." paths={"@/*":["src/*"]}, owner=src/owner.ts,
/// test imports `applyDiscount` from `@/owner` with strong assertion
/// → alias resolves to unique file → test linked → `exposed`.
#[test]
fn tsconfig_alias_resolution_flag_on_credits_test_as_exposed() -> Result<(), String> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-tscfg-pos-{stamp}"));
    fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    )
    .map_err(|e| e.to_string())?;
    fs::write(
        root.join("src").join("owner.ts"),
        "export function applyDiscount(a: number, b: number): number { return a - b; }",
    )
    .map_err(|e| e.to_string())?;

    let alias_map = load_alias_map(&root);
    let alias_map =
        alias_map.ok_or_else(|| "tsconfig.json should parse with a baseUrl".to_string())?;

    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 1,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "applyDiscount returns correct value".to_string(),
        local_name: "applyDiscount returns correct value".to_string(),
        describe_names: Vec::new(),
        // Use a relative path so import_source_matches_owner's relative walk works.
        file: PathBuf::from("src/owner.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const result = applyDiscount(100, 10);\nexpect(result).toBe(90);".to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "@/owner".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let all_tests = [test];

    // Flag ON and tsconfig present: alias @/owner resolves to src/owner.ts → exposed.
    // Pass relative paths matching owner.file so the owner-lookup in classify_change
    // finds the owner (normalized_path must equal owner.file's normalized form).
    let finding = classify_change(
        Path::new("src/owner.ts"),
        1,
        "return a - b;",
        &all_owners,
        &all_tests,
        Some(&root),
        &ReExportIndex::empty(),
        Some(&alias_map),
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "flag ON + unique alias resolution: expected Exposed, got {:?}",
        finding.class
    );
    assert_eq!(
        finding.related_tests.len(),
        1,
        "flag ON: expected 1 related test, got {:?}",
        finding.related_tests
    );
    // No disclosure limitation should appear — the import was credited.
    assert_evidence_lacks(&finding, "typescript_path_alias_unresolved");
    Ok(())
}

/// RIPR-SPEC-0099 test 2 — DEFAULT-OFF CONTROL:
/// Identical setup, alias_map=None (flag OFF) → stays `no_static_path`,
/// BUT the `typescript_path_alias_unresolved` disclosure limitation IS emitted.
#[test]
fn tsconfig_alias_resolution_flag_off_stays_no_static_path_with_disclosure() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 1,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "applyDiscount returns correct value".to_string(),
        local_name: "applyDiscount returns correct value".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("src/owner.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const result = applyDiscount(100, 10);\nexpect(result).toBe(90);".to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "@/owner".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let all_tests = [test];

    // Flag OFF (no alias map) → alias cannot resolve → no_static_path.
    let finding = classify_change(
        Path::new("src/owner.ts"),
        1,
        "return a - b;",
        &all_owners,
        &all_tests,
        None,
        &ReExportIndex::empty(),
        None, // flag OFF
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "flag OFF: expected NoStaticPath (alias not resolved), got {:?}",
        finding.class
    );
    assert!(
        finding.related_tests.is_empty(),
        "flag OFF: no test should be credited, got {:?}",
        finding.related_tests
    );
    // The always-on disclosure limitation MUST be present.
    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_path_alias_unresolved",
    );
    Ok(())
}

/// #4550: when the only test that plausibly reaches the owner imports it
/// through an alias ripr did not resolve, the no-reach `missing` summary and
/// next step name that import and the limitation's own recovery instead of
/// claiming no test references the owner. A finding without the limitation
/// keeps the generic text. The class stays `no_static_path` either way.
#[test]
fn unresolved_alias_import_names_the_import_in_no_reach_text() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 1,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
        module_entries: Vec::new(),
    };
    let test_importing = |source: &str, imported: &str, body: &str| TypeScriptTest {
        name: "discounts".to_string(),
        local_name: "discounts".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("src/owner.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: body.to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: source.to_string(),
            imported: Some(imported.to_string()),
            local: imported.to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let classify = |tests: &[TypeScriptTest]| {
        classify_change(
            Path::new("src/owner.ts"),
            1,
            "return a - b;",
            &all_owners,
            tests,
            None,
            &ReExportIndex::empty(),
            None, // flag OFF
        )
        .ok_or_else(|| "expected a finding".to_string())
    };

    let finding = classify(&[test_importing(
        "@/owner",
        "applyDiscount",
        "const result = applyDiscount(100, 10);\nexpect(result).toBe(90);",
    )])?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_path_alias_unresolved",
    );
    let missing = finding
        .missing
        .first()
        .ok_or("expected a missing summary")?;
    assert!(
        missing.starts_with(
            "Test `discounts` imports `applyDiscount` through non-relative specifier `@/owner`, which ripr did not resolve"
        ) && missing.contains("`[typescript] resolve_tsconfig_paths` is false"),
        "missing must name the import and the typed cause, got: {missing}"
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("add a test that calls the changed owner")),
        "missing must not tell the user to add a test that already exists: {:?}",
        finding.missing
    );
    let next = finding
        .recommended_next_step
        .as_deref()
        .ok_or("expected a next step")?;
    assert!(
        next.contains("test `discounts` imports `applyDiscount` through `@/owner`")
            && next.contains("set `[typescript] resolve_tsconfig_paths = true` for credit"),
        "next step must name the import and the recovery, got: {next}"
    );

    // Negative control: a test that neither imports nor calls the owner
    // carries no alias limitation, so the generic no-reach text stays.
    let finding = classify(&[test_importing(
        "lodash",
        "debounce",
        "expect(debounce(1)).toBe(1);",
    )])?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("typescript_path_alias_unresolved")),
        "control must not carry the alias limitation: {:?}",
        finding.evidence
    );
    assert_eq!(
        finding.missing.first().map(String::as_str),
        Some(
            "No statically linked test call to `applyDiscount(` was established; inspect existing test calls and their import/export paths."
        )
    );
    // #10708: the ordinary owner with no static link carries the honest
    // ordered next step — owner name, add-test route, native verifier,
    // then refresh — without claiming universal test absence or naming an
    // unevidenced file/command. Classification, confidence, related-test
    // evidence and repair eligibility stay put.
    let step = finding
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "owner with no static link must carry guidance".to_string())?;
    for expected in [
        "no statically linked test calls `applyDiscount(`",
        "inspect existing test calls and their import/export paths",
        "if no suitable test exists, add a test",
        "add a test that calls the changed owner",
        "asserts the changed behavior with `toBe` / `toEqual`",
        "run the project's native test command",
        "rerun `ripr check`",
    ] {
        assert!(
            step.contains(expected),
            "next step must contain {expected:?}; got: {step}"
        );
    }
    for forbidden in [
        "vitest run",
        "npx vitest",
        "tests/owner.test.ts",
        "test_owner",
    ] {
        assert!(
            !step.contains(forbidden),
            "no invented exact file/command may appear; found {forbidden:?} in: {step}"
        );
    }
    assert!(
        !step.contains("no test references the changed owner"),
        "must not claim universal test absence; got: {step}"
    );
    assert!(
        (finding.confidence - 0.4).abs() < f32::EPSILON,
        "no-static-path confidence stays 0.4; got {}",
        finding.confidence
    );
    assert!(finding.related_tests.is_empty());
    Ok(())
}

/// #10708: a directly resolved ordinary function owner with no static link
/// carries the honest ordered next step — owner-named add-test/call and
/// assertion, native verifier, then refresh — while classification,
/// confidence, related-test evidence and repair eligibility stay put.
#[test]
fn untested_function_owner_guidance_names_owner_and_ordered_route() -> Result<(), String> {
    let tests = [exact_value_test("shippingFee", "result", "0")];
    let finding = classify_boundary_line("shippingFee", "  if (total >= 50) {", &tests)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.ripr.reach.state, StageState::No);
    assert!(
        (finding.confidence - 0.4).abs() < f32::EPSILON,
        "no-static-path confidence stays 0.4; got {}",
        finding.confidence
    );
    assert!(finding.related_tests.is_empty());
    assert_eq!(finding.static_limit_kind, None);
    // Repair eligibility stays suppressed: the NoStaticPath actionability
    // lands advisory (the preview card's `repair_packet_ready` remains
    // false, pinned by the fixture goldens), so no packet may be emitted
    // on this evidence.
    assert_evidence_contains(&finding, "gap_state: unknown");
    let step = finding
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "owner with no static link must carry guidance".to_string())?;
    for expected in [
        "no statically linked test calls `shippingFee(`",
        "inspect existing test calls and their import/export paths",
        "if no suitable test exists, add a test",
        "add a test that calls the changed owner",
        "asserts the changed behavior with `toBe` / `toEqual`",
        "run the project's native test command",
        "rerun `ripr check`",
    ] {
        assert!(
            step.contains(expected),
            "next step must contain {expected:?}; got: {step}"
        );
    }
    for forbidden in [
        "vitest run",
        "npx vitest",
        "tests/lib.test.ts",
        "test_shipping",
    ] {
        assert!(
            !step.contains(forbidden),
            "no invented exact file/command may appear; found {forbidden:?} in: {step}"
        );
    }
    assert!(
        !step.contains("no test references the changed owner"),
        "must not claim universal test absence; got: {step}"
    );
    Ok(())
}

/// #10708 negative controls: method, class-method, module-initializer and
/// alias/static-limit lanes keep their own qualifiers — the ordinary-owner
/// wording must not leak into them, and unresolved/transitive relations
/// keep their uncertainty without the direct-call advice.
#[test]
fn qualified_owner_lanes_keep_their_own_guidance() -> Result<(), String> {
    // Method owner keeps the receiver-uncertainty qualifier.
    let mut method = test_owner("total", "src/cart.ts");
    method.owner_kind = OwnerKind::Method;
    let method_step = no_static_path_recommendation(&method);
    assert!(
        method_step.contains("receiver"),
        "method guidance must keep the receiver qualifier; got: {method_step}"
    );
    assert!(
        !method_step.contains("no statically linked test calls"),
        "method guidance must not use the ordinary-owner wording; got: {method_step}"
    );
    // Class-method owner keeps its own qualifier.
    let mut class_method = test_owner("build", "src/owners.ts");
    class_method.owner_kind = OwnerKind::ClassMethod;
    class_method.class_name = Some("Cart".to_string());
    let class_step = no_static_path_recommendation(&class_method);
    assert!(
        class_step.contains("class-method relation"),
        "class-method guidance must keep its qualifier; got: {class_step}"
    );
    assert!(
        !class_step.contains("no statically linked test calls"),
        "class-method guidance must not use the ordinary-owner wording; got: {class_step}"
    );
    // Module-initializer owner keeps its own observer qualifier.
    let mut module_fn = test_owner("CART_LIMIT", "src/cart.ts");
    module_fn.owner_kind = OwnerKind::ModuleFunction;
    let module_step = no_static_path_recommendation(&module_fn);
    assert!(
        module_step.contains("module initializer observer"),
        "module-function guidance must keep its qualifier; got: {module_step}"
    );
    assert!(
        !module_step.contains("no statically linked test calls"),
        "module-function guidance must not use the ordinary-owner wording; got: {module_step}"
    );
    // Alias-gap disclosure keeps its own unresolved-import route.
    let ordinary = test_owner("applyDiscount", "src/owner.ts");
    let ordinary_step = no_static_path_recommendation(&ordinary);
    assert!(
        ordinary_step.contains("no statically linked test calls `applyDiscount(`"),
        "ordinary-owner guidance must name the owner; got: {ordinary_step}"
    );
    Ok(())
}

/// #13588: only an initializer that is directly a call with a function-valued
/// argument is a constructor-callback owner; every other module value keeps
/// the plain module-initializer reading.
#[test]
fn constructor_callback_owner_shape_is_closed() {
    let owners = extract_owners(
        Path::new("src/schema.ts"),
        r#"export const ZodTransform = core.$constructor("ZodTransform", (inst, def) => {
    inst.parse = (payload) => payload;
});
export const WithFunction = factory("W", function (inst) {
    inst.x = 1;
});
export const LIMIT = 5;
export const STOP = Symbol("stop");
export const Wrapped = (factory("W", (inst) => {}));
export const Mixed = [factory("W", (inst) => {})];
export const NoCall = (inst) => inst;
export const Doubled = nums.map((n) => n * 2);
export const Each = nums.forEach(function (n) { sink(n); });
export const Later = load().then((v) => v + 1);
export const Caught = load().catch((e) => e);
export const Eager = new Promise((resolve) => resolve(1));
export const Copied = Array.from(nums, (n) => n + 1);
export const Entries = Object.entries(obj).map(([k, v]) => v);
export const Computed = reg["make"]("X", (inst) => {});
export const Eached = _.each(items, (item) => sink(item));
export const Replaced = s.replace(re, (m) => m.toUpperCase());
export const ReplacedAll = s.replaceAll("a", (m) => m + m);
export const Parsed = JSON.parse(text, (k, v) => v);
export const Timed = _.times(3, (i) => i);
"#,
    );
    let flag = |name: &str| {
        owners
            .iter()
            .find(|owner| owner.name == name)
            .map(|owner| (owner.owner_kind, owner.constructor_callback))
    };
    assert_eq!(
        flag("ZodTransform"),
        Some((OwnerKind::ModuleFunction, true))
    );
    assert_eq!(
        flag("WithFunction"),
        Some((OwnerKind::ModuleFunction, true))
    );
    // Negative controls: genuine module-initializer values stay unflagged.
    assert_eq!(flag("LIMIT"), Some((OwnerKind::ModuleFunction, false)));
    assert_eq!(flag("STOP"), Some((OwnerKind::ModuleFunction, false)));
    assert_eq!(flag("Wrapped"), Some((OwnerKind::ModuleFunction, false)));
    assert_eq!(flag("Mixed"), Some((OwnerKind::ModuleFunction, false)));
    // A plain arrow const is not a ModuleFunction owner at all.
    assert_eq!(flag("NoCall"), Some((OwnerKind::ArrowFunction, false)));
    // Eagerly invoked callbacks run at module load: keep the old reading.
    for name in [
        "Doubled",
        "Each",
        "Later",
        "Caught",
        "Eager",
        "Copied",
        "Entries",
        "Computed",
        "Eached",
        "Replaced",
        "ReplacedAll",
        "Parsed",
        "Timed",
    ] {
        assert_eq!(
            flag(name),
            Some((OwnerKind::ModuleFunction, false)),
            "{name}"
        );
    }
}

/// #13588: the constructor-callback shape names per-use execution and never
/// asks for a constant observer; the plain module initializer keeps its
/// advice.
#[test]
fn constructor_callback_owner_gets_its_own_no_static_path_wording() {
    let mut callback = test_owner("ZodTransform", "src/schema.ts");
    callback.owner_kind = OwnerKind::ModuleFunction;
    callback.constructor_callback = true;
    let missing = no_static_path_missing(&callback);
    let step = no_static_path_recommendation(&callback);
    assert!(missing.contains("`ZodTransform`"), "got: {missing}");
    assert!(
        missing.contains("may run only when a value built from"),
        "got: {missing}"
    );
    assert!(
        !missing.contains("module-initializer observer"),
        "got: {missing}"
    );
    assert!(
        step.contains("builds a value from `ZodTransform`"),
        "got: {step}"
    );
    assert!(step.contains("parse a value"), "got: {step}");
    assert!(!step.contains("expect(IMPORTED_CONST).toBe"), "got: {step}");
    assert!(!step.contains("module initializer observer"), "got: {step}");

    let mut constant = test_owner("CART_LIMIT", "src/cart.ts");
    constant.owner_kind = OwnerKind::ModuleFunction;
    let constant_missing = no_static_path_missing(&constant);
    let constant_step = no_static_path_recommendation(&constant);
    assert!(constant_missing.contains("module-initializer observer"));
    assert!(constant_step.contains("expect(IMPORTED_CONST).toBe"));
}

/// RIPR-SPEC-0099 test 3 — AMBIGUOUS FAIL-CLOSED (flag ON):
/// paths value `["gen/*","src/*"]` whose first target is a directory `tsc`
/// may resolve through an index file this map does not model → the fallback
/// walk stops there → uncredited, stays `no_static_path`, disclosure
/// limitation IS emitted.
#[test]
fn tsconfig_alias_resolution_multi_entry_value_fails_closed() -> Result<(), String> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-tscfg-amb-{stamp}"));
    fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    // The first target exists as a directory: it cannot be ruled out, so the
    // later `src/*` target is never reached.
    fs::create_dir_all(root.join("gen").join("owner")).map_err(|e| e.to_string())?;
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["gen/*","src/*"]}}}"#,
    )
    .map_err(|e| e.to_string())?;
    fs::write(
        root.join("src").join("owner.ts"),
        "export function applyDiscount() {}",
    )
    .map_err(|e| e.to_string())?;

    // The map parses and keeps the key; its fallback walk is what fails closed.
    let alias_map =
        load_alias_map(&root).ok_or_else(|| "tsconfig.json should parse".to_string())?;

    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 1,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "applyDiscount test".to_string(),
        local_name: "applyDiscount test".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("src/owner.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const result = applyDiscount();\nexpect(result).toBe(90);".to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "@/owner".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let all_tests = [test];

    // Flag ON but the first fallback target is indeterminate → fail-closed.
    let finding = classify_change(
        Path::new("src/owner.ts"),
        1,
        "export function applyDiscount() {}",
        &all_owners,
        &all_tests,
        None,
        &ReExportIndex::empty(),
        Some(&alias_map),
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "ambiguous (multi-entry): expected NoStaticPath (fail-closed), got {:?}",
        finding.class
    );
    // Disclosure limitation must be emitted even when flag ON but alias ambiguous.
    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_path_alias_unresolved",
    );
    Ok(())
}

/// RIPR-SPEC-0099 test 4 — NON-MATCH NEGATIVE:
/// Test imports `cloneDeep` from `lodash` (non-relative, NOT owner name)
/// → NO `typescript_path_alias_unresolved` limitation emitted.
#[test]
fn tsconfig_alias_non_owner_import_emits_no_limitation() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    // Test only imports `cloneDeep` from lodash — unrelated to the owner name.
    let test = TypeScriptTest {
        name: "some unrelated test".to_string(),
        local_name: "some unrelated test".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("src/other.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const _ = cloneDeep({});\nexpect(_.x).toBe(1);".to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "lodash".to_string(),
            imported: Some("cloneDeep".to_string()),
            local: "cloneDeep".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let all_tests = [test];

    let finding = classify_change(
        Path::new("src/owner.ts"),
        1,
        "return a - b;",
        &all_owners,
        &all_tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // `cloneDeep` != `applyDiscount` → no alias-gap limitation must fire.
    assert_evidence_lacks(&finding, "typescript_path_alias_unresolved");
    Ok(())
}

/// RIPR-SPEC-0099 test 5 — DEFAULT-IMPORT NEGATIVE CONTROL:
/// `import React from 'react'` is recorded as `imported: "default"`, which is
/// NOT the owner's exported name. The limitation must NOT fire: a default
/// import only plausibly targets the owner when the LOCAL binding name matches
/// (`React` != `applyDiscount`). Before the local-binding check, any default
/// import from any non-relative package false-fired this limitation.
#[test]
fn tsconfig_alias_default_import_local_name_mismatch_emits_no_limitation() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: Vec::new(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        source_text: None,
    };
    // Test only imports the React default binding — unrelated to the owner.
    let test = TypeScriptTest {
        name: "renders the app".to_string(),
        local_name: "renders the app".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("src/app.test.tsx"),
        line: 1,
        reach_body_text: None,
        body_text: "const view = renderApp();\nexpect(view).toBeTruthy();".to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "react".to_string(),
            imported: Some("default".to_string()),
            local: "React".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let all_tests = [test];

    let finding = classify_change(
        Path::new("src/owner.ts"),
        1,
        "return a - b;",
        &all_owners,
        &all_tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // `React` (local) != `applyDiscount` (owner) → no alias-gap limitation.
    assert_evidence_lacks(&finding, "typescript_path_alias_unresolved");
    Ok(())
}

/// RIPR-SPEC-0099 test 6 — DEFAULT-IMPORT POSITIVE CONTROL:
/// `import applyDiscount from '@/applyDiscount'` records `imported: "default"`
/// but the LOCAL binding name matches the owner — the import plausibly targets
/// the owner, so the limitation MUST still fire when resolution fails.
#[test]
fn tsconfig_alias_default_import_local_name_match_emits_limitation() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: Vec::new(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        source_text: None,
    };
    let test = TypeScriptTest {
        name: "default import test".to_string(),
        local_name: "default import test".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("src/owner.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const result = applyDiscount(100);\nexpect(result).toBe(90);".to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "@/owner".to_string(),
            imported: Some("default".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let all_tests = [test];

    let finding = classify_change(
        Path::new("src/owner.ts"),
        1,
        "return a - b;",
        &all_owners,
        &all_tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // Local binding == owner name → alias-gap limitation must fire.
    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_path_alias_unresolved",
    );
    Ok(())
}

/// #4106-B remainder: the alias-unresolved advice must name the actual
/// fail-closed cause. Flag OFF → the cause is the missing alias map.
#[test]
fn tsconfig_alias_advice_names_map_unavailable_cause() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        params: Vec::new(),
        source_text: None,
    };
    let test = TypeScriptTest {
        name: "applyDiscount test".to_string(),
        local_name: "applyDiscount test".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("src/owner.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const result = applyDiscount();\nexpect(result).toBe(90);".to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "@/owner".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let all_tests = [test];

    let finding = classify_change(
        Path::new("src/owner.ts"),
        1,
        "return a - b;",
        &all_owners,
        &all_tests,
        None,
        &ReExportIndex::empty(),
        None, // flag OFF → no alias map
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // #4106-B: a None map with no load gap means the FLAG IS OFF, so the
    // advice names the flag instead of a generic "no map" message.
    assert_evidence_contains(&finding, "alias resolution is not enabled");
    assert_evidence_contains(&finding, "set `[typescript] resolve_tsconfig_paths = true`");
    Ok(())
}

/// #4106-B remainder: flag ON with a parsed map whose `paths` keys do NOT
/// match the specifier → the advice names the unmatched-pattern cause.
#[test]
fn tsconfig_alias_advice_names_unmatched_pattern_cause() -> Result<(), String> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-tscfg-unmatched-{stamp}"));
    fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    // The map only owns `@/lib`; the test imports `@/owner`.
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/lib":["src/lib"]}}}"#,
    )
    .map_err(|e| e.to_string())?;
    let alias_map =
        load_alias_map(&root).ok_or_else(|| "tsconfig.json should parse".to_string())?;

    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        params: Vec::new(),
        source_text: None,
    };
    let test = TypeScriptTest {
        name: "applyDiscount test".to_string(),
        local_name: "applyDiscount test".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("src/owner.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const result = applyDiscount();\nexpect(result).toBe(90);".to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "@/owner".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let all_tests = [test];

    let finding = classify_change(
        Path::new("src/owner.ts"),
        1,
        "return a - b;",
        &all_owners,
        &all_tests,
        None,
        &ReExportIndex::empty(),
        Some(&alias_map),
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_contains(
        &finding,
        "no compilerOptions.paths key (literal or single-`*`) matches this specifier",
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

/// #4106-B remainder: flag ON, pattern matches, but the candidate file does
/// not exist → the advice names the unresolved-candidate cause.
#[test]
fn tsconfig_alias_advice_names_unresolved_candidate_cause() -> Result<(), String> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-tscfg-nocand-{stamp}"));
    fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    // `@/*` owns the specifier, but src/owner.ts does not exist.
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    )
    .map_err(|e| e.to_string())?;
    let alias_map =
        load_alias_map(&root).ok_or_else(|| "tsconfig.json should parse".to_string())?;

    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        params: Vec::new(),
        source_text: None,
    };
    let test = TypeScriptTest {
        name: "applyDiscount test".to_string(),
        local_name: "applyDiscount test".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("src/owner.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const result = applyDiscount();\nexpect(result).toBe(90);".to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "@/owner".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let all_tests = [test];

    let finding = classify_change(
        Path::new("src/owner.ts"),
        1,
        "return a - b;",
        &all_owners,
        &all_tests,
        None,
        &ReExportIndex::empty(),
        Some(&alias_map),
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_contains(
        &finding,
        "the matched pattern's candidate did not resolve to exactly one in-root workspace file",
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

/// #4106-B remainder: flag ON with an absolute baseUrl → the advice names
/// the absolute-baseUrl cause (typed limitation
/// `typescript_base_url_absolute_unsupported` owns the map side).
#[test]
fn tsconfig_alias_advice_names_absolute_base_url_cause() -> Result<(), String> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-tscfg-absadv-{stamp}"));
    fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":"/abs/base","paths":{"@/*":["src/*"]}}}"#,
    )
    .map_err(|e| e.to_string())?;
    fs::write(
        root.join("src").join("owner.ts"),
        "export function applyDiscount() {}",
    )
    .map_err(|e| e.to_string())?;
    let alias_map =
        load_alias_map(&root).ok_or_else(|| "tsconfig.json should parse".to_string())?;
    assert!(
        alias_map.base_url_absolute(),
        "absolute baseUrl must be flagged on the map"
    );

    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/owner.ts"),
        start_line: 1,
        end_line: 1,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: None,
        params: Vec::new(),
        source_text: None,
    };
    let test = TypeScriptTest {
        name: "applyDiscount test".to_string(),
        local_name: "applyDiscount test".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("src/owner.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "const result = applyDiscount();\nexpect(result).toBe(90);".to_string(),
        assertions: vec![strong_be_assertion()],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "@/owner".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let all_owners = [owner];
    let all_tests = [test];

    let finding = classify_change(
        Path::new("src/owner.ts"),
        1,
        "export function applyDiscount() {}",
        &all_owners,
        &all_tests,
        None,
        &ReExportIndex::empty(),
        Some(&alias_map),
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_evidence_contains(
        &finding,
        "compilerOptions.baseUrl is absolute or non-normal",
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

// ── RIPR-SPEC-0104: family↔oracle-kind matching (4 controls) ─────────────────

/// RIPR-SPEC-0104 control 1 (REPRO — headline fix):
/// ReturnValue seam; two SEPARATE tests: one with `.toThrow(DiscountError)`
/// (ExactErrorVariant, Strong) on the error path, one with `.toBeGreaterThan(0)`
/// (RelationalCheck, Weak) on the return value.
///
/// The diff changes `0.95 → 0.90` on the gold return value line.
/// Before the fix: the ExactErrorVariant (Strong) was promoted as
/// `strongest_kind`, yielding `Exposed / strong_oracle_observed`.
/// After the fix: only assertions matching the `ReturnValue` family are
/// considered; the best match is `RelationalCheck/Weak` → `weakly_exposed`
/// with an actionable repair card.
#[test]
fn spec_0104_repro_cross_family_error_oracle_does_not_promote_return_value_seam()
-> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 20,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    // Test A: error-path observer — toThrow(DiscountError) — Strong, ExactErrorVariant.
    // This test does NOT match the ReturnValue seam family.
    let error_test = TypeScriptTest {
        name: "applyDiscount throws on invalid input".to_string(),
        local_name: "applyDiscount throws on invalid input".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 10,
        reach_body_text: None,
        body_text: "expect(() => applyDiscount(-1, 'gold')).toThrow(DiscountError);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toThrow".to_string(),
            argument_count: 1,
            line: 11,
            oracle_kind: OracleKind::ExactErrorVariant,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: None,
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Medium,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    // Test B: return-value observer — toBeGreaterThan(0) — Weak, RelationalCheck.
    // This test DOES match the ReturnValue seam family, but only weakly.
    let return_test = TypeScriptTest {
        name: "applyDiscount returns positive amount for gold".to_string(),
        local_name: "applyDiscount returns positive amount for gold".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 15,
        reach_body_text: None,
        body_text: "expect(applyDiscount(100, 'gold')).toBeGreaterThan(0);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBeGreaterThan".to_string(),
            argument_count: 1,
            line: 16,
            oracle_kind: OracleKind::RelationalCheck,
            oracle_strength: OracleStrength::Weak,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("applyDiscount(100, 'gold')".to_string()),
            expected_value_or_variant: None,
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::Low,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    // Changed line: the gold-tier return value (ReturnValue seam).
    let finding = classify_change(
        Path::new("src/discount.ts"),
        5,
        "  return amount * 0.90;",
        &[owner],
        &[error_test, return_test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // MUST be weakly_exposed — the only ReturnValue-matching oracle is Weak.
    assert!(
        matches!(finding.class, ExposureClass::WeaklyExposed),
        "RIPR-SPEC-0104 control 1: expected WeaklyExposed for ReturnValue seam with \
         only cross-family Strong oracle; got {:?}",
        finding.class
    );
    // The strongest oracle reported back MUST NOT be ExactErrorVariant.
    // (The summary text contains the oracle kind.)
    assert!(
        finding
            .evidence
            .iter()
            .all(|line| !line.contains("exact_error_variant")),
        "RIPR-SPEC-0104 control 1: evidence must not name exact_error_variant; \
         got {:?}",
        finding.evidence
    );
    Ok(())
}

/// RIPR-SPEC-0104 control 2 (MUST-NOT-OVER-CORRECT — return + exact value):
/// ReturnValue seam with a `toBe(90)` assertion (ExactValue, Strong).
/// The family-matching filter allows ExactValue for ReturnValue seams.
/// MUST stay `Exposed` (ExactValue matches ReturnValue).
#[test]
fn spec_0104_no_over_correct_return_value_with_exact_value_stays_exposed() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let exact_value_test = TypeScriptTest {
        name: "applyDiscount gold rate".to_string(),
        local_name: "applyDiscount gold rate".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "expect(applyDiscount(100, 'gold')).toBe(90);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("applyDiscount(100, 'gold')".to_string()),
            expected_value_or_variant: Some("90".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let finding = classify_change(
        Path::new("src/discount.ts"),
        3,
        "  return amount * 0.90;",
        &[owner],
        &[exact_value_test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // ExactValue matches ReturnValue → MUST stay Exposed.
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "RIPR-SPEC-0104 control 2: expected Exposed for ReturnValue seam with \
         ExactValue Strong oracle; got {:?}",
        finding.class
    );
    Ok(())
}

/// RIPR-SPEC-0104 control 3 (MUST-NOT-OVER-CORRECT — error + toThrow exact):
/// ErrorPath seam with `expect(() => fn(-1)).toThrow('Invalid amount')`.
/// The `toThrow` with a string literal yields ExactErrorVariant (Strong).
/// ExactErrorVariant matches ErrorPath → MUST stay `Exposed`.
#[test]
fn spec_0104_no_over_correct_error_path_with_exact_error_variant_stays_exposed()
-> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let throw_test = TypeScriptTest {
        name: "applyDiscount throws on negative amount".to_string(),
        local_name: "applyDiscount throws on negative amount".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: "expect(() => applyDiscount(-1, 'gold')).toThrow('Invalid amount');".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toThrow".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactErrorVariant,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            // A real `toThrow('...')` carries its payload; a payload-less
            // exact error variant is the literal rejection-equality shape,
            // which credits only a primitive reason (#7944).
            error_payload: Some(TypeScriptErrorPayload {
                expected: "'Invalid amount'".to_string(),
                kind: TypeScriptErrorPayloadKind::ThrowsLiteral,
            }),
            observed_start: None,
            observed_expression: None,
            expected_value_or_variant: Some("'Invalid amount'".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    let finding = classify_change(
        Path::new("src/discount.ts"),
        3,
        "  throw new Error('Invalid amount');",
        &[owner],
        &[throw_test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // ExactErrorVariant matches ErrorPath → MUST stay Exposed.
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "RIPR-SPEC-0104 control 3: expected Exposed for ErrorPath seam with \
         ExactErrorVariant Strong oracle; got {:?}",
        finding.class
    );
    Ok(())
}

/// RIPR-SPEC-0104 control 4 (SINGLE-TEST-BOTH-ASSERTIONS — over-correction guard):
/// ONE test that asserts BOTH `.toThrow(DiscountError)` (ExactErrorVariant,
/// Strong, wrong-family for ReturnValue) AND `.toBe(90)` (ExactValue, Strong,
/// matches ReturnValue) in a single test body.
/// The diff changes the gold return value.
///
/// This test proves the fix operates at the ASSERTION level, not the TEST level.
/// Filtering at the test level would DROP the whole test because its
/// overall-strongest assertion (ExactErrorVariant) is wrong-family, losing the
/// legitimate `.toBe(90)` assertion → false weakly_exposed.
/// With assertion-level filtering, the `.toBe(90)` assertion is kept and the
/// seam MUST stay `Exposed`.
#[test]
fn spec_0104_single_test_both_assertions_retains_matching_family_assertion_stays_exposed()
-> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/discount.ts"),
        start_line: 1,
        end_line: 20,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    // ONE test with TWO assertions:
    //   1. `.toThrow(DiscountError)` — ExactErrorVariant, Strong — wrong-family for ReturnValue.
    //   2. `.toBe(90)` — ExactValue, Strong — matches ReturnValue.
    // A test-level filter would drop the whole test due to assertion 1.
    // An assertion-level filter retains assertion 2 → Exposed.
    let dual_assertion_test = TypeScriptTest {
        name: "applyDiscount gold path and error path".to_string(),
        local_name: "applyDiscount gold path and error path".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: concat!(
            "expect(() => applyDiscount(-1, 'gold')).toThrow(DiscountError);\n",
            "expect(applyDiscount(100, 'gold')).toBe(90);"
        )
        .to_string(),
        assertions: vec![
            // Assertion 1: error-path observer (wrong-family for the changed ReturnValue seam).
            TypeScriptAssertion {
                matcher: "toThrow".to_string(),
                argument_count: 1,
                line: 2,
                oracle_kind: OracleKind::ExactErrorVariant,
                oracle_strength: OracleStrength::Strong,
                mock_payload: None,
                error_payload: None,
                observed_start: None,
                observed_expression: None,
                expected_value_or_variant: None,
                has_dynamic_matcher_arg: false,
                dynamic_expected_text: None,
                oracle_confidence: OracleConfidence::Medium,
                rendered_call: None,
                loose_number_expected: false,
                expected_object_const: None,
                compares_reference_identity: false,
            },
            // Assertion 2: return-value observer (family-matching for ReturnValue seam).
            TypeScriptAssertion {
                matcher: "toBe".to_string(),
                argument_count: 1,
                line: 3,
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                mock_payload: None,
                error_payload: None,
                observed_start: None,
                observed_expression: Some("applyDiscount(100, 'gold')".to_string()),
                expected_value_or_variant: Some("90".to_string()),
                has_dynamic_matcher_arg: false,
                dynamic_expected_text: None,
                oracle_confidence: OracleConfidence::High,
                rendered_call: None,
                loose_number_expected: false,
                expected_object_const: None,
                compares_reference_identity: false,
            },
        ],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/discount".to_string(),
            imported: Some("applyDiscount".to_string()),
            local: "applyDiscount".to_string(),
            namespace: false,
        }]
        .into(),
    };
    // Changed line: the gold-tier return value (ReturnValue seam).
    let finding = classify_change(
        Path::new("src/discount.ts"),
        5,
        "  return amount * 0.90;",
        &[owner],
        &[dual_assertion_test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    // The toBe(90) assertion is family-matching (ExactValue for ReturnValue).
    // The test MUST NOT be dropped due to its toThrow assertion.
    // MUST stay Exposed (assertion-level filter keeps the matching assertion).
    assert!(
        matches!(finding.class, ExposureClass::Exposed),
        "RIPR-SPEC-0104 control 4: expected Exposed (assertion-level filter retains \
         matching ExactValue assertion); got {:?}. \
         If WeaklyExposed, the fix incorrectly filtered at the test level.",
        finding.class
    );
    Ok(())
}

/// Unit test for `ts_oracle_kind_matches_seam`: validates the mapping table.
///
/// Key invariants (RIPR-SPEC-0104 §3):
/// - `ExactErrorVariant` (Strong, error-path discriminator) does NOT match
///   value-family seams (`ReturnValue`, `Predicate`, `FieldConstruction`, `MatchArm`).
///   This is THE PRIMARY FIX — ExactErrorVariant must not promote a ReturnValue seam.
/// - `ExactValue` (Strong, value discriminator) does NOT match `ErrorPath` seams.
/// - `BroadError` is excluded from value-family seams (it is error-domain).
/// - `MockExpectation` is excluded from value-family and error-path seams.
/// - For `SideEffect` / `CallDeletion`: all oracle kinds are admitted (RIPR-SPEC-0098
///   observation guard handles those seams independently).
/// - `StaticUnknown` probe family is fail-open: all oracle kinds admitted.
#[test]
fn spec_0104_ts_oracle_kind_matches_seam_mapping_table() {
    // ErrorPath family: excludes value/mock oracles.
    assert!(ts_oracle_kind_matches_seam(
        &OracleKind::ExactErrorVariant,
        &ProbeFamily::ErrorPath
    ));
    assert!(ts_oracle_kind_matches_seam(
        &OracleKind::BroadError,
        &ProbeFamily::ErrorPath
    ));
    assert!(ts_oracle_kind_matches_seam(
        &OracleKind::Snapshot,
        &ProbeFamily::ErrorPath
    ));
    assert!(ts_oracle_kind_matches_seam(
        &OracleKind::SmokeOnly,
        &ProbeFamily::ErrorPath
    ));
    assert!(ts_oracle_kind_matches_seam(
        &OracleKind::Unknown,
        &ProbeFamily::ErrorPath
    ));
    // Excluded from ErrorPath: strong value and mock oracles.
    assert!(!ts_oracle_kind_matches_seam(
        &OracleKind::ExactValue,
        &ProbeFamily::ErrorPath
    ));
    assert!(!ts_oracle_kind_matches_seam(
        &OracleKind::MockExpectation,
        &ProbeFamily::ErrorPath
    ));
    assert!(!ts_oracle_kind_matches_seam(
        &OracleKind::RelationalCheck,
        &ProbeFamily::ErrorPath
    ));

    // Value families: admit value oracles; reject ExactErrorVariant, BroadError, MockExpectation.
    for value_family in [
        ProbeFamily::ReturnValue,
        ProbeFamily::Predicate,
        ProbeFamily::FieldConstruction,
        ProbeFamily::MatchArm,
    ] {
        assert!(
            ts_oracle_kind_matches_seam(&OracleKind::ExactValue, &value_family),
            "{value_family:?} must accept ExactValue"
        );
        assert!(
            ts_oracle_kind_matches_seam(&OracleKind::WholeObjectEquality, &value_family),
            "{value_family:?} must accept WholeObjectEquality"
        );
        assert!(
            ts_oracle_kind_matches_seam(&OracleKind::Snapshot, &value_family),
            "{value_family:?} must accept Snapshot"
        );
        assert!(
            ts_oracle_kind_matches_seam(&OracleKind::RelationalCheck, &value_family),
            "{value_family:?} must accept RelationalCheck"
        );
        assert!(
            ts_oracle_kind_matches_seam(&OracleKind::SmokeOnly, &value_family),
            "{value_family:?} must admit SmokeOnly (weak oracle, rank below Strong)"
        );
        assert!(
            ts_oracle_kind_matches_seam(&OracleKind::Unknown, &value_family),
            "{value_family:?} must admit Unknown (absent oracle)"
        );
        // THE KEY FIX: ExactErrorVariant must NOT match value-family seams.
        assert!(
            !ts_oracle_kind_matches_seam(&OracleKind::ExactErrorVariant, &value_family),
            "{value_family:?} must reject ExactErrorVariant (error-path discriminator \
             must not promote a value seam to Exposed)"
        );
        assert!(
            !ts_oracle_kind_matches_seam(&OracleKind::BroadError, &value_family),
            "{value_family:?} must reject BroadError (error-domain oracle)"
        );
        assert!(
            !ts_oracle_kind_matches_seam(&OracleKind::MockExpectation, &value_family),
            "{value_family:?} must reject MockExpectation (effect observer)"
        );
    }

    // SideEffect / CallDeletion: all oracle kinds admitted (RIPR-SPEC-0098 handles these).
    for effect_family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
        for kind in [
            OracleKind::ExactValue,
            OracleKind::ExactErrorVariant,
            OracleKind::MockExpectation,
            OracleKind::RelationalCheck,
            OracleKind::BroadError,
            OracleKind::Snapshot,
            OracleKind::SmokeOnly,
            OracleKind::Unknown,
        ] {
            assert!(
                ts_oracle_kind_matches_seam(&kind, &effect_family),
                "{effect_family:?} must admit {kind:?} (RIPR-SPEC-0098 handles downgrade)"
            );
        }
    }

    // StaticUnknown is fail-open: accepts all oracle kinds.
    for kind in [
        OracleKind::ExactValue,
        OracleKind::ExactErrorVariant,
        OracleKind::MockExpectation,
        OracleKind::RelationalCheck,
        OracleKind::BroadError,
        OracleKind::Snapshot,
        OracleKind::SmokeOnly,
        OracleKind::Unknown,
    ] {
        assert!(
            ts_oracle_kind_matches_seam(&kind, &ProbeFamily::StaticUnknown),
            "StaticUnknown must accept {kind:?} (fail-open)"
        );
    }
}

// ── Helpers for cockpit-delta-5 / issue-#1245 tests ──────────────────────────

pub(super) fn ts_unique_tempdir(label: &str) -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("system time: {err}"))?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ripr-ts-delta5-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("create_dir_all({}): {err}", dir.display()))?;
    Ok(dir)
}

pub(super) fn ts_write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create_dir_all({}): {err}", parent.display()))?;
    }
    std::fs::write(path, contents).map_err(|err| format!("write({}): {err}", path.display()))
}

/// Control 1 (cockpit delta #5, issue #1245):
/// When the test runner IS resolved (Vitest detected from package.json) and a
/// related test exists, the emitted evidence MUST carry
/// `typescript_verify_command` AND must NOT list `verify_command` in
/// `missing_actionability_fields`.  Fail-open before this fix; fail-closed now.
#[test]
fn delta5_verify_command_absent_from_missing_list_when_runner_resolved() -> Result<(), String> {
    let root = ts_unique_tempdir("derived")?;

    // package.json with vitest in devDependencies — enough for framework detection.
    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"pkg","scripts":{"test":"vitest"},"devDependencies":{"vitest":"^1.0.0"}}"#,
    )?;
    // Lockfile — its presence lets runner detection via lockfile fire; the
    // framework hint already suffices for verify_command but having a lockfile
    // also exercises the medium-confidence path.
    ts_write_file(&root.join("package-lock.json"), "{}")?;

    // Production file: a simple function in a named owner block.
    ts_write_file(
        &root.join("src/lib.ts"),
        "export function applyDiscount(amount: number, threshold: number): number {\n  if (amount >= threshold) {\n    return amount - 10;\n  }\n  return amount;\n}\n",
    )?;

    // Test file: calls applyDiscount directly → DirectOwnerCall relation.
    ts_write_file(
        &root.join("tests/lib.test.ts"),
        "import { applyDiscount } from '../src/lib';\ntest('applies discount when above threshold', () => {\n  const result = applyDiscount(50, 100);\n  expect(result).toBeTruthy();\n});\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "  if (amount >= threshold) {".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    if result.findings.is_empty() {
        return Err(format!(
            "expected at least one finding; got none (changed_files={})",
            result.changed_files
        ));
    }
    let finding = &result.findings[0];

    // verify_command evidence MUST be present (runner resolved).
    let has_verify_cmd = finding
        .evidence
        .iter()
        .any(|ev| ev.starts_with("typescript_verify_command:"));
    if !has_verify_cmd {
        return Err(format!(
            "expected typescript_verify_command evidence when runner resolves; evidence={:?}",
            finding.evidence
        ));
    }

    // missing_actionability_fields MUST NOT list verify_command.
    let bad_line = finding.evidence.iter().find(|ev| {
        ev.starts_with("missing_actionability_fields:") && ev.contains("verify_command")
    });
    if let Some(line) = bad_line {
        return Err(format!(
            "missing_actionability_fields still lists verify_command even though typescript_verify_command is present (self-contradiction): {line:?}"
        ));
    }

    // receipt_command and canonical_gap_id MUST still be in missing list
    // (they are genuinely unprojected — fail-closed).
    let missing_line = finding
        .evidence
        .iter()
        .find(|ev| ev.starts_with("missing_actionability_fields:"));
    if let Some(line) = missing_line {
        // receipt_command is in all blocked categories that include verify_command.
        if !line.contains("receipt_command") {
            return Err(format!(
                "receipt_command should still be in missing_actionability_fields: {line:?}"
            ));
        }
    }

    Ok(())
}

/// #6826 discriminating contrast: the ONLY framework evidence in the
/// workspace is `"test": "node test/pricing.test.mjs"` — the zero-dependency
/// node:test shape whose script carries neither the `node --test` nor the
/// `node:test` marker. The old substring marker set failed detection closed
/// (unresolved framework/runner, no verify command); the broadened detector
/// must resolve `node_test` from the manifest so the finding carries
/// `typescript_verify_command` and `verify_command` leaves
/// `missing_actionability_fields`, with the unresolved limitations gone.
#[test]
fn node_direct_file_script_resolves_framework_hint_and_verify_command() -> Result<(), String> {
    let root = ts_unique_tempdir("node-direct-script")?;

    // Zero dependencies, no lockfile: the direct-invocation script is the
    // sole package.json evidence.
    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"pricing","scripts":{"test":"node test/pricing.test.mjs"}}"#,
    )?;

    ts_write_file(
        &root.join("src/pricing.ts"),
        "export function applyDiscount(amount: number, threshold: number): number {\n  if (amount >= threshold) {\n    return amount - 10;\n  }\n  return amount;\n}\n",
    )?;

    ts_write_file(
        &root.join("test/pricing.test.mjs"),
        "import { test } from 'node:test';\nimport assert from 'node:assert';\nimport { applyDiscount } from '../src/pricing.ts';\ntest('applies discount above threshold', () => {\n  assert.equal(applyDiscount(100, 50), 90);\n});\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/pricing.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "  if (amount >= threshold) {".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    if result.findings.is_empty() {
        return Err(format!(
            "expected at least one finding; got none (changed_files={})",
            result.changed_files
        ));
    }
    let evidence = &result.findings[0].evidence;

    // Framework detection resolves from the direct-invocation script.
    if !evidence
        .iter()
        .any(|ev| ev == "typescript_framework_hint: node_test")
    {
        return Err(format!(
            "expected typescript_framework_hint: node_test from the direct node script; evidence={evidence:?}"
        ));
    }

    // The blocking unresolved-hint limitations must be gone.
    for limitation in [
        "typescript_package_limitation: typescript_framework_hint_unresolved",
        "typescript_package_limitation: typescript_runner_hint_unresolved",
        "typescript_package_limitation: typescript_test_runner_unresolved",
    ] {
        if evidence.iter().any(|ev| ev == limitation) {
            return Err(format!(
                "detection resolved node_test but the blocking limitation {limitation} is still emitted; evidence={evidence:?}"
            ));
        }
    }

    // The verify command is derived from the framework mapping.
    let verify = evidence
        .iter()
        .find(|ev| ev.starts_with("typescript_verify_command:"))
        .ok_or_else(|| {
            format!("expected a typescript_verify_command evidence line; evidence={evidence:?}")
        })?;
    if !verify.contains("node --test test/pricing.test.mjs") {
        return Err(format!(
            "expected the node --test verify command targeting the direct script's file, got: {verify:?}"
        ));
    }

    // The emitted command must not be listed as missing two lines over.
    if let Some(line) = evidence
        .iter()
        .find(|ev| ev.starts_with("missing_actionability_fields:"))
        && line.contains("verify_command")
    {
        return Err(format!(
            "missing_actionability_fields still lists verify_command while typescript_verify_command is present (self-contradiction): {line:?}"
        ));
    }

    Ok(())
}

#[test]
fn verify_command_keeps_package_route_for_node_imports_in_test_files() -> Result<(), String> {
    let root = ts_unique_tempdir("node-test-import-verify")?;
    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"workspace","private":true,"workspaces":["packages/*"]}"#,
    )?;
    ts_write_file(&root.join("package-lock.json"), "{}")?;
    for (name, script, import, expected_command) in [
        (
            "node",
            "node test/pricing.test.mjs",
            "import { test } from 'node:test';",
            Some("node --test test/pricing.test.mjs"),
        ),
        (
            "opaque",
            "node suite.mjs",
            "import { test } from 'node:test';",
            Some("npm test -- test/pricing.test.mjs"),
        ),
        (
            "angular",
            "ng test app --code-coverage",
            "// import { test } from 'node:test';",
            None,
        ),
        (
            "mocha",
            "mocha",
            "import { it as test } from 'mocha';",
            None,
        ),
        (
            "incidental",
            "ng test app --code-coverage",
            "import { mock, test as nodeCheck } from 'node:test';\nnodeCheck('unrelated', () => {});",
            None,
        ),
        (
            "mixed",
            "node suite.mjs",
            "import { test as nodeCheck } from 'node:test';\ntest('unrelated wrapper registration', () => {});",
            Some("npm test -- test/pricing.test.mjs"),
        ),
        (
            "skipped",
            "node suite.mjs",
            "import { test as nodeCheck } from 'node:test';\ntest('unrelated wrapper registration', { skip: true }, () => { throw new Error('skipped callback ran'); });",
            Some("npm test -- test/pricing.test.mjs"),
        ),
        (
            "nested",
            "node suite.mjs",
            "import { test } from 'node:test';",
            Some("npm test -- child/test/pricing.test.mjs"),
        ),
    ] {
        let package = root.join("packages").join(name);
        ts_write_file(
            &package.join("package.json"),
            &serde_json::json!({"name": name, "scripts": {"test": script}}).to_string(),
        )?;
        ts_write_file(
            &package.join("src/pricing.ts"),
            "export function applyDiscount(amount: number, threshold: number): number {\n  if (amount >= threshold) {\n    return amount - 10;\n  }\n  return amount;\n}\n",
        )?;
        let (test_package, price_import) = if name == "nested" {
            let test_package = package.join("child");
            ts_write_file(&test_package.join("package.json"), r#"{"name":"child"}"#)?;
            (test_package, "../../src/pricing.ts")
        } else {
            (package, "../src/pricing.ts")
        };
        let test_file = test_package.join("test/pricing.test.mjs");
        let needs_wrapper_global = matches!(name, "mixed" | "skipped");
        if needs_wrapper_global || name == "opaque" {
            let setup = if needs_wrapper_global {
                "import { test } from 'node:test';\nglobalThis.test = test;\n"
            } else {
                ""
            };
            ts_write_file(
                &test_package.join("suite.mjs"),
                &format!("{setup}await import('./test/pricing.test.mjs');\n"),
            )?;
        }
        let callee = if needs_wrapper_global {
            "nodeCheck"
        } else {
            "test"
        };
        let source = format!(
            "{import}\nimport assert from 'node:assert';\nimport {{ applyDiscount }} from '{price_import}';\n{callee}('applies discount', () => {{ assert.equal(applyDiscount(100, 50), 90); }});\n"
        );
        ts_write_file(&test_file, &source)?;
        if name == "skipped" {
            let indexed = extract_tests(&test_file, &source);
            assert_eq!(
                indexed
                    .iter()
                    .map(|test| test.name.as_str())
                    .collect::<Vec<_>>(),
                ["applies discount"],
                "the skipped wrapper call does not contribute an assertion row"
            );
            assert!(
                try_detect_partial_test_extraction_expanded(&test_file, &source, &indexed, None)?
                    .is_none(),
                "partial extraction also leaves the skipped registration out"
            );
        }

        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[ChangedFile {
                path: PathBuf::from(format!("packages/{name}/src/pricing.ts")),
                added_lines: vec![crate::analysis::diff::ChangedLine {
                    line: 2,
                    new_side_line: 2,
                    text: "  if (amount >= threshold) {".to_string(),
                }],
                removed_lines: Vec::new(),
            }],
        )?;
        let expected_test = test_file
            .strip_prefix(&root)
            .map_err(|err| err.to_string())?;
        let finding = result
            .findings
            .iter()
            .find(|finding| {
                crate::domain::typescript_script_preview_related_test(finding).is_some_and(
                    |related| related.file == expected_test && related.name == "applies discount",
                )
            })
            .ok_or_else(|| format!("expected a finding targeting {expected_test:?}"))?;
        let verify = finding
            .evidence
            .iter()
            .find_map(|line| line.strip_prefix("typescript_verify_command: "));
        if expected_command.is_some() {
            assert_eq!(verify, expected_command, "{name} verification evidence");
        } else {
            assert!(
                verify.is_none_or(|command| !command.starts_with("node --test ")),
                "{name} must retain its own verification route, got {verify:?}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// Control 2 (cockpit delta #5, issue #1245 — fail-closed):
/// When the test runner is NOT resolved (no package.json, no framework), the
/// emitted evidence MUST NOT carry `typescript_verify_command` and MUST still
/// list `verify_command` in `missing_actionability_fields`.
#[test]
fn delta5_verify_command_stays_in_missing_list_when_runner_unresolved() -> Result<(), String> {
    let root = ts_unique_tempdir("unresolved")?;

    // No package.json / no framework — runner cannot be inferred.
    ts_write_file(
        &root.join("src/lib.ts"),
        "export function applyDiscount(amount: number, threshold: number): number {\n  if (amount >= threshold) {\n    return amount - 10;\n  }\n  return amount;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/lib.test.ts"),
        "import { applyDiscount } from '../src/lib';\ntest('stub', () => {\n  applyDiscount(50, 100);\n});\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "  if (amount >= threshold) {".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    if result.findings.is_empty() {
        return Err(format!(
            "expected at least one finding; got none (changed_files={})",
            result.changed_files
        ));
    }
    let finding = &result.findings[0];

    // typescript_verify_command MUST NOT be present (fail-closed).
    let invented_cmd = finding
        .evidence
        .iter()
        .find(|ev| ev.starts_with("typescript_verify_command:"));
    if let Some(cmd) = invented_cmd {
        return Err(format!(
            "runner unresolved: no command should be invented, but got: {cmd:?}"
        ));
    }

    // missing_actionability_fields MUST still list verify_command.
    let missing_line = finding
        .evidence
        .iter()
        .find(|ev| ev.starts_with("missing_actionability_fields:"));
    match missing_line {
        None => {
            // No missing_actionability_fields line at all: acceptable only if
            // the finding is strong_oracle_observed (empty missing list). In
            // that case verify_command absence is trivially correct.
        }
        Some(line) if line.contains("verify_command") => {
            // Good — verify_command is still listed as missing.
        }
        Some(line) => {
            return Err(format!(
                "runner unresolved: verify_command should be in missing_actionability_fields, but got: {line:?}"
            ));
        }
    }

    Ok(())
}

/// Mocha without a lockfile: like Vitest and Jest (#1239), a detected mocha
/// framework launches the local binary through `npx --no-install`, which never
/// downloads a missing package (#15340). The runner is known (`typescript_test_runner: mocha`), so
/// `typescript_test_runner_unresolved` must stay omitted (#7646): that
/// limitation names a missing runner, not a missing file-target command.
#[test]
fn mocha_no_lockfile_omits_runner_unresolved_when_mocha_detected() -> Result<(), String> {
    let root = ts_unique_tempdir("mocha-no-lockfile")?;

    // package.json with mocha in devDependencies; NO lockfile → no runner
    // evidence and no file-target mocha command.
    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"pkg","scripts":{"test":"mocha"},"devDependencies":{"mocha":"^10.0.0"}}"#,
    )?;

    ts_write_file(
        &root.join("src/lib.ts"),
        "export function applyDiscount(amount: number, threshold: number): number {\n  if (amount >= threshold) {\n    return amount - 10;\n  }\n  return amount;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/lib.test.ts"),
        "import { applyDiscount } from '../src/lib';\ntest('applies discount', () => {\n  const result = applyDiscount(50, 100);\n  expect(result).toBeTruthy();\n});\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "  if (amount >= threshold) {".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;

    if result.findings.is_empty() {
        return Err(format!(
            "expected at least one finding; got none (changed_files={})",
            result.changed_files
        ));
    }
    let finding = &result.findings[0];

    // Framework WAS detected — the runner name line must be present.
    let has_runner_name = finding
        .evidence
        .iter()
        .any(|ev| ev == "typescript_test_runner: mocha");
    if !has_runner_name {
        return Err(format!(
            "expected typescript_test_runner: mocha evidence; evidence={:?}",
            finding.evidence
        ));
    }

    // The command launches the local mocha binary and never downloads it.
    let has_local_launch = finding
        .evidence
        .iter()
        .any(|ev| ev == "typescript_verify_command: npx --no-install mocha tests/lib.test.ts");
    if !has_local_launch {
        return Err(format!(
            "mocha without lockfile: expected the local npx --no-install mocha launch; evidence={:?}",
            finding.evidence
        ));
    }

    // The runner-unresolved limitation must NOT fire: mocha was detected.
    let has_limitation = finding
        .evidence
        .iter()
        .any(|ev| ev == "typescript_package_limitation: typescript_test_runner_unresolved");
    if has_limitation {
        return Err(format!(
            "mocha was detected, so typescript_test_runner_unresolved must not appear beside typescript_test_runner: mocha; evidence={:?}",
            finding.evidence
        ));
    }

    Ok(())
}

const RUNNER_UNRESOLVED_LIMITATION: &str =
    "typescript_package_limitation: typescript_test_runner_unresolved";

/// #7646: vitest resolved, no related test → no verify command, and do not
/// stamp `typescript_test_runner_unresolved` next to `typescript_test_runner:
/// vitest`. The missing related test is not an unknown runner.
#[test]
fn vitest_without_related_test_omits_runner_unresolved_limitation() -> Result<(), String> {
    let root = ts_unique_tempdir("vitest-no-related-test")?;

    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"pkg","scripts":{"test":"vitest"},"devDependencies":{"vitest":"^1.0.0"}}"#,
    )?;
    ts_write_file(
        &root.join("src/lib.ts"),
        "export function applyDiscount(amount: number, threshold: number): number {\n  if (amount >= threshold) {\n    return amount - 10;\n  }\n  return amount;\n}\n",
    )?;

    let finding = analyze_ts_probe_at_threshold(&root)?;
    let _ = std::fs::remove_dir_all(&root);

    if !finding.related_tests.is_empty() {
        return Err(format!(
            "setup: expected no related tests; got {:?}",
            finding.related_tests
        ));
    }

    let has_runner_name = finding
        .evidence
        .iter()
        .any(|ev| ev == "typescript_test_runner: vitest");
    if !has_runner_name {
        return Err(format!(
            "expected typescript_test_runner: vitest; evidence={:?}",
            finding.evidence
        ));
    }

    if finding
        .evidence
        .iter()
        .any(|ev| ev.starts_with("typescript_verify_command:"))
    {
        return Err(format!(
            "no related test: no verify command should be invented; evidence={:?}",
            finding.evidence
        ));
    }

    if finding
        .evidence
        .iter()
        .any(|ev| ev == RUNNER_UNRESOLVED_LIMITATION)
    {
        return Err(format!(
            "vitest was detected with no related test: typescript_test_runner_unresolved must not contradict typescript_test_runner: vitest; evidence={:?}",
            finding.evidence
        ));
    }

    Ok(())
}

/// #7646 negative control: no framework and no package-manager runner. The
/// limitation still names the missing runner even when a related test exists
/// (so a no-op that always omits the limitation cannot pass).
#[test]
fn unknown_runner_emits_runner_unresolved_limitation() -> Result<(), String> {
    let root = ts_unique_tempdir("unknown-runner")?;

    ts_write_file(
        &root.join("src/lib.ts"),
        "export function applyDiscount(amount: number, threshold: number): number {\n  if (amount >= threshold) {\n    return amount - 10;\n  }\n  return amount;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/lib.test.ts"),
        "import { applyDiscount } from '../src/lib';\ntest('stub', () => {\n  applyDiscount(50, 100);\n});\n",
    )?;

    let finding = analyze_ts_probe_at_threshold(&root)?;
    let _ = std::fs::remove_dir_all(&root);

    if finding.related_tests.is_empty() {
        return Err("setup: expected a related test so command inference actually ran".to_string());
    }

    if finding
        .evidence
        .iter()
        .any(|ev| ev.starts_with("typescript_test_runner: "))
    {
        return Err(format!(
            "setup: runner must be unknown; evidence={:?}",
            finding.evidence
        ));
    }

    if finding
        .evidence
        .iter()
        .any(|ev| ev.starts_with("typescript_verify_command:"))
    {
        return Err(format!(
            "unknown runner: no command should be invented; evidence={:?}",
            finding.evidence
        ));
    }

    if !finding
        .evidence
        .iter()
        .any(|ev| ev == RUNNER_UNRESOLVED_LIMITATION)
    {
        return Err(format!(
            "expected typescript_test_runner_unresolved when the runner is unknown; evidence={:?}",
            finding.evidence
        ));
    }

    Ok(())
}

fn analyze_ts_probe_at_threshold(root: &Path) -> Result<crate::domain::Finding, String> {
    let adapter = TypeScriptAdapter;
    let options = AnalysisOptions {
        root: root.to_path_buf(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "  if (amount >= threshold) {".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files)?;
    result.findings.into_iter().next().ok_or_else(|| {
        format!(
            "expected at least one finding; got none (changed_files={})",
            result.changed_files
        )
    })
}

/// Control 3 (cockpit delta #5, issue #1245 — unchanged-case guard):
/// `remove_field_from_missing_list` unit tests: correct removal, idempotency,
/// and leave-alone for non-matching input.
#[test]
fn remove_field_from_missing_list_unit() {
    // Removes the named field from the middle of the list.
    assert_eq!(
        remove_field_from_missing_list(
            "missing_actionability_fields: canonical_gap_id, verify_command, receipt_command",
            "verify_command"
        ),
        "missing_actionability_fields: canonical_gap_id, receipt_command"
    );

    // Removes from the start of the list.
    assert_eq!(
        remove_field_from_missing_list(
            "missing_actionability_fields: verify_command, receipt_command",
            "verify_command"
        ),
        "missing_actionability_fields: receipt_command"
    );

    // Removes from the end of the list.
    assert_eq!(
        remove_field_from_missing_list(
            "missing_actionability_fields: canonical_gap_id, verify_command",
            "verify_command"
        ),
        "missing_actionability_fields: canonical_gap_id"
    );

    // Field absent — line returned unchanged.
    assert_eq!(
        remove_field_from_missing_list(
            "missing_actionability_fields: canonical_gap_id, receipt_command",
            "verify_command"
        ),
        "missing_actionability_fields: canonical_gap_id, receipt_command"
    );

    // Wrong prefix — line returned unchanged.
    assert_eq!(
        remove_field_from_missing_list("gap_state: unknown", "verify_command"),
        "gap_state: unknown"
    );

    // Removing another field leaves verify_command intact.
    assert_eq!(
        remove_field_from_missing_list(
            "missing_actionability_fields: canonical_gap_id, verify_command, receipt_command",
            "canonical_gap_id"
        ),
        "missing_actionability_fields: verify_command, receipt_command"
    );
}

fn parse_limit_owner_and_exact_value_test() -> (TypeScriptOwner, TypeScriptTest) {
    let owner = TypeScriptOwner {
        name: "parseLimit".to_string(),
        file: PathBuf::from("src/limiter.ts"),
        start_line: 1,
        end_line: 8,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let test = TypeScriptTest {
        name: "parseLimit parses".to_string(),
        local_name: "parseLimit parses".to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/limiter.test.ts"),
        line: 3,
        reach_body_text: None,
        body_text: "expect(parseLimit('10')).toBe(10);".to_string(),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 4,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some("parseLimit('10')".to_string()),
            expected_value_or_variant: Some("10".to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/limiter".to_string(),
            imported: Some("parseLimit".to_string()),
            local: "parseLimit".to_string(),
            namespace: false,
        }]
        .into(),
    };
    (owner, test)
}

/// A newly added `throw` must not borrow a related test's exact-value
/// assertion as its oracle target. The oracle metadata lines are what the
/// repair-packet projection reads (RIPR-SPEC-0087 G-C); a wrong-family
/// borrow produced a "complete" packet telling the user to strengthen
/// `expect(parseLimit('10')).toBe(10)`, which cannot observe the throw.
#[test]
fn oracle_metadata_is_not_borrowed_from_a_wrong_family_assertion() -> Result<(), String> {
    let (owner, test) = parse_limit_owner_and_exact_value_test();
    let finding = classify_change(
        Path::new("src/limiter.ts"),
        4,
        "    throw new TypeError('invalid limit');",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath);
    assert!(
        finding
            .evidence
            .iter()
            .all(|line| !line.starts_with("typescript_oracle_expected:")
                && !line.starts_with("typescript_oracle_observed:")),
        "an exact-value assertion must not be surfaced as the oracle for an error-path change; got {:?}",
        finding.evidence
    );
    Ok(())
}

/// Control for the wrong-family guard: the same exact-value assertion is
/// still surfaced for a value change it can observe, so the guard does not
/// strip oracle metadata wholesale.
#[test]
fn oracle_metadata_is_kept_for_a_matching_family_assertion() -> Result<(), String> {
    let (owner, test) = parse_limit_owner_and_exact_value_test();
    let finding = classify_change(
        Path::new("src/limiter.ts"),
        6,
        "    return n * 2;",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;

    assert_eq!(finding.probe.family, ProbeFamily::ReturnValue);
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == "typescript_oracle_expected: 10"),
        "a matching-family exact-value assertion keeps its oracle metadata; got {:?}",
        finding.evidence
    );
    Ok(())
}

// ── RIPR-SPEC-0027: predicate boundary witness ───────────────────────────────

pub(super) fn exact_value_test(owner_name: &str, observed: &str, expected: &str) -> TypeScriptTest {
    TypeScriptTest {
        name: format!("{owner_name} {observed}"),
        local_name: format!("{owner_name} {observed}"),
        describe_names: Vec::new(),
        file: PathBuf::from("tests/lib.test.ts"),
        line: 1,
        reach_body_text: None,
        body_text: format!("expect({observed}).toBe({expected});"),
        assertions: vec![TypeScriptAssertion {
            matcher: "toBe".to_string(),
            argument_count: 1,
            line: 2,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: None,
            observed_start: None,
            observed_expression: Some(observed.to_string()),
            expected_value_or_variant: Some(expected.to_string()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            expected_object_const: None,
            compares_reference_identity: false,
        }],
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "../src/lib".to_string(),
            imported: Some(owner_name.to_string()),
            local: owner_name.to_string(),
            namespace: false,
        }]
        .into(),
    }
}

fn classify_boundary_line(
    owner_name: &str,
    line_text: &str,
    tests: &[TypeScriptTest],
) -> Result<Finding, String> {
    classify_change(
        Path::new("src/lib.ts"),
        2,
        line_text,
        &[test_owner(owner_name, "src/lib.ts")],
        tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| format!("expected a finding for `{line_text}`"))
}

/// RIPR-SPEC-0027 repro: `total > 50` → `total >= 50` with strong exact
/// assertions only at 60 and 10. Neither input discriminates the changed
/// comparison, so the finding must not be `exposed`; the weak path names the
/// boundary discriminator `total == 50`.
#[test]
fn spec_0027_off_boundary_strong_assertions_do_not_expose_literal_predicate() -> Result<(), String>
{
    let tests = [
        exact_value_test("shippingFee", "shippingFee(60)", "0"),
        exact_value_test("shippingFee", "shippingFee(10)", "5"),
    ];
    let finding = classify_boundary_line("shippingFee", "  if (total >= 50) {", &tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["total == 50".to_string()]
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("changed predicate boundary `total == 50`")),
        "boundary limitation must be named: {:?}",
        finding.missing
    );
    assert!(
        finding.evidence.iter().any(|line| line
            == "actionability_category: incomplete_repair_packet"
            || line == "actionability_category: complete_repair_packet"),
        "downgraded boundary must route to the repair path: {:?}",
        finding.evidence
    );
    Ok(())
}

/// RIPR-SPEC-0027 control: an exact assertion at the boundary literal keeps
/// the predicate `exposed` (including `50.0`, and a literal inside an object
/// argument).
#[test]
fn spec_0027_boundary_literal_exact_assertion_stays_exposed() -> Result<(), String> {
    for observed in [
        "shippingFee(50)",
        "shippingFee(50.0)",
        "await shippingFee({ total: 50 })",
    ] {
        let tests = [
            exact_value_test("shippingFee", "shippingFee(60)", "0"),
            exact_value_test("shippingFee", observed, "0"),
        ];
        let finding = classify_boundary_line("shippingFee", "  if (total >= 50) {", &tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "`{observed}` sits at the boundary"
        );
        assert!(finding.activation.missing_discriminators.is_empty());
    }
    Ok(())
}

/// RIPR-SPEC-0027 negative controls for the witness itself: a boundary value
/// seen in a weak assertion or in a test set whose related owner calls never
/// sit at the boundary does not witness the boundary. Every test here
/// references the owner, so the F5-9 relation gate is passed and the boundary
/// rule fail-closes to `weakly_exposed`.
#[test]
fn spec_0027_boundary_witness_fails_closed_without_strong_owner_call_at_boundary()
-> Result<(), String> {
    let mut weak_at_boundary = exact_value_test("shippingFee", "shippingFee(50)", "0");
    for assertion in &mut weak_at_boundary.assertions {
        assertion.oracle_kind = OracleKind::RelationalCheck;
        assertion.oracle_strength = OracleStrength::Weak;
    }
    let cases = [
        vec![
            exact_value_test("shippingFee", "shippingFee(60)", "0"),
            weak_at_boundary,
        ],
        vec![
            exact_value_test("shippingFee", "shippingFee(60)", "0"),
            exact_value_test("shippingFee", "otherShippingFee(50)", "0"),
        ],
        vec![exact_value_test("shippingFee", "shippingFee(500)", "0")],
    ];
    for tests in cases {
        let finding = classify_boundary_line("shippingFee", "  if (total >= 50) {", &tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "tests {:?} must not witness the boundary",
            tests
                .iter()
                .map(|test| test.body_text.as_str())
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}

/// Should-stay-`weakly_exposed` control (RIPR-SPEC-0027 false-witness family):
/// a strong assertion that calls a SAME-NAMED method on a DIFFERENT receiver
/// (`expect(other.total(50)).toBe(120)`) must not witness the changed
/// predicate boundary of owner `total`. The literal `50` is present, but the
/// observed call sits on `other`, not on the owner, so the boundary is not
/// witnessed and the finding must fail closed to `weakly_exposed`.
#[test]
fn spec_0027_same_named_method_on_other_receiver_does_not_witness() -> Result<(), String> {
    // The first test anchors the owner relation with a real owner call that
    // is NOT at the boundary literal (`60` vs boundary `50`). The second
    // asserts on a same-named method of a DIFFERENT receiver at the literal;
    // its namespace import binds `other` to `src/other-lib`, NOT to the
    // owner's module, so it is a related, oracle-eligible test whose only
    // boundary-shaped assertion must still be rejected.
    let mut foreign = exact_value_test("total", "other.total(50)", "120");
    foreign.imports_in_file = vec![TypeScriptImport {
        source: "../src/other-lib".to_string(),
        imported: None,
        local: "other".to_string(),
        namespace: true,
    }]
    .into();
    let tests = [exact_value_test("total", "total(60)", "120"), foreign];
    let finding = classify_boundary_line("total", "  if (total >= 50) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a same-named method on a different receiver must not witness the boundary"
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("changed predicate boundary `total == 50`")),
        "boundary limitation must be named: {:?}",
        finding.missing
    );
    Ok(())
}

/// Over-correction control (RIPR-SPEC-0027 receiver resolution): a member
/// call whose receiver is a NAMESPACE IMPORT of the owner's own module
/// (`import * as pricing from "../src/pricing"` observing
/// `pricing.applyDiscount(100, 100)`) IS a genuine owner call. With the
/// boundary `amount == threshold` (no literal operands), the two identical
/// arguments `(100, 100)` witness the boundary and the finding MUST stay
/// `exposed`. This pins the namespace-import witness that a blanket dot-skip
/// would have falsely downgraded.
#[test]
fn spec_0027_namespace_import_member_call_witnesses_boundary() -> Result<(), String> {
    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/pricing.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        params: vec!["amount".into(), "threshold".into()],
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: Some(2),
        source_text: None,
    };
    let mut test = exact_value_test("applyDiscount", "pricing.applyDiscount(100, 100)", "90");
    test.file = PathBuf::from("tests/pricing.test.ts");
    test.imports_in_file = vec![TypeScriptImport {
        source: "../src/pricing".to_string(),
        imported: None,
        local: "pricing".to_string(),
        namespace: true,
    }]
    .into();
    let finding = classify_change(
        Path::new("src/pricing.ts"),
        2,
        "  if (amount >= threshold) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a namespace-import member call on the owner's module must witness the boundary"
    );
    Ok(())
}

/// RIPR-SPEC-0027 + F5-9: a test that never references the owner is not
/// related at all, so the relation gate answers `no_static_path` before the
/// boundary witness is consulted.
#[test]
fn spec_0027_unrelated_test_does_not_reach_the_boundary_witness() -> Result<(), String> {
    let tests = [exact_value_test("shippingFee", "result", "0")];
    let finding = classify_boundary_line("shippingFee", "  if (total >= 50) {", &tests)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.ripr.reach.state, StageState::No);
    assert!(
        finding.missing.iter().any(|line| line
            == "No statically linked test call to `shippingFee(` was established; inspect existing test calls and their import/export paths."),
        "no_static_path must name the missing owner reference: {:?}",
        finding.missing
    );
    Ok(())
}

/// RIPR-SPEC-0027: without literal operands the adapter only accepts an owner
/// call with two identical arguments as the boundary witness.
#[test]
fn spec_0027_non_literal_boundary_requires_identical_arguments() -> Result<(), String> {
    let mut owner = test_owner("isAllowed", "src/lib.ts");
    owner.params = vec!["count".into(), "limit".into()];
    owner.arity = Some(2);
    let below = [exact_value_test("isAllowed", "isAllowed(4, 5)", "true")];
    let finding = classify_boundary_line_for_owner(&owner, "  if (count <= limit) {", &below)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["count == limit".to_string()]
    );

    let at = [
        exact_value_test("isAllowed", "isAllowed(4, 5)", "true"),
        exact_value_test("isAllowed", "isAllowed(5, 5)", "false"),
    ];
    let finding = classify_boundary_line_for_owner(&owner, "  if (count <= limit) {", &at)?;
    assert_eq!(finding.class, ExposureClass::Exposed);

    owner.params = vec!["時".into(), "unused".into(), "limit".into()];
    owner.arity = Some(3);
    for (call, result, expected) in [
        ("isAllowed(0, 0, 10)", "false", ExposureClass::WeaklyExposed),
        ("isAllowed(10, 0, 10)", "true", ExposureClass::Exposed),
    ] {
        let tests = [exact_value_test("isAllowed", call, result)];
        assert_eq!(
            classify_boundary_line_for_owner(&owner, "  if (時 >= limit) {", &tests)?.class,
            expected,
            "{call}"
        );
    }

    // Object-literal props name both operands: equal values witness the
    // boundary, unequal values do not.
    let props_at = [exact_value_test(
        "PriceLabel",
        "PriceLabel({ amount: 100, threshold: 100 })",
        "90",
    )];
    let finding = classify_boundary_line("PriceLabel", "  if (amount >= threshold) {", &props_at)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    let props_above = [exact_value_test(
        "PriceLabel",
        "PriceLabel({ amount: 100, threshold: 50 })",
        "90",
    )];
    let finding =
        classify_boundary_line("PriceLabel", "  if (amount >= threshold) {", &props_above)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

/// RIPR-SPEC-0027: string-literal equality predicates need the literal in the
/// observed owner call.
#[test]
fn spec_0027_string_literal_predicate_requires_literal_argument() -> Result<(), String> {
    let other = [exact_value_test(
        "applyDiscount",
        "applyDiscount(100, 'silver')",
        "95",
    )];
    let finding = classify_boundary_line("applyDiscount", "  if (tier === 'gold') {", &other)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);

    let gold = [exact_value_test(
        "applyDiscount",
        "applyDiscount(100, \"gold\")",
        "90",
    )];
    let finding = classify_boundary_line("applyDiscount", "  if (tier === 'gold') {", &gold)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// RIPR-SPEC-0027: a new guard with no comparison (`Number.isNaN(n)`) is not
/// exposed by a strong assertion on the unguarded path, and gets no invented
/// discriminator.
#[test]
fn spec_0027_guard_without_comparison_is_not_exposed() -> Result<(), String> {
    let tests = [exact_value_test("parseLimit", "parseLimit('10')", "10")];
    let finding = classify_boundary_line("parseLimit", "  if (Number.isNaN(n)) {", &tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == "actionability_category: missing_target_shape"),
        "no discriminator means no repair packet: {:?}",
        finding.evidence
    );
    Ok(())
}

/// RIPR-SPEC-0027: an ambiguous-fallback shape is never `exposed`, and
/// punctuation- or comment-only added lines produce no probe at all.
#[test]
fn spec_0027_ambiguous_fallback_is_never_exposed_and_punctuation_is_ignored() -> Result<(), String>
{
    let tests = [exact_value_test("parseLimit", "parseLimit('10')", "10")];
    let finding = classify_boundary_line("parseLimit", "  n.value", &tests)?;
    assert!(!classify_probe_shape_detail("  n.value").specific);
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(finding.activation.missing_discriminators.is_empty());
    let discriminate = &finding.ripr.reveal.discriminate.summary;
    assert!(
        discriminate.contains("does not recognise the shape of the changed line"),
        "the discrimination summary must not claim a predicate boundary: {discriminate}"
    );
    assert!(
        !discriminate.contains("predicate boundary"),
        "the discrimination summary must not claim a predicate boundary: {discriminate}"
    );
    // RIPR-SPEC-0027: a strong check already exists, so the next step must not
    // ask for another exact-value assertion.
    let next_step = finding
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "expected recommended next step".to_string())?;
    assert!(
        next_step.contains("already strong") && next_step.contains("input that flips it"),
        "strong oracle next step must say the check is strong: {next_step}"
    );
    assert!(
        !next_step.contains("exact-value assertion") && !next_step.contains("discriminator"),
        "strong oracle next step must not ask for another assertion: {next_step}"
    );
    let limitation = ts_predicate_boundary_limitation(
        &classify_probe_shape_detail("  n.value"),
        "  n.value",
        "parseLimit",
    );
    assert!(
        limitation.contains("does not recognise the shape of the changed line"),
        "an unrecognised shape must not read as a predicate change: {limitation}"
    );
    assert!(
        !limitation.contains("predicate boundary"),
        "an unrecognised shape has no predicate claim: {limitation}"
    );
    let call_operand = "  if (this.total() > limit) {";
    let call_shape = classify_probe_shape_detail(call_operand);
    assert!(call_shape.specific, "a comparison is a recognised shape");
    let specific_limitation =
        ts_predicate_boundary_limitation(&call_shape, call_operand, "parseLimit");
    assert!(
        specific_limitation.contains("no statically comparable predicate boundary"),
        "a recognised shape without a boundary keeps the predicate wording: {specific_limitation}"
    );

    for ignored in ["  }", "  });", ")", "  ],", "", "  // note", "  /* note */"] {
        assert!(
            should_ignore_typescript_changed_line(ignored),
            "`{ignored}` carries no behavior"
        );
    }
    for kept in [
        "  if (x) {",
        "  } else {",
        "  return;",
        "  foo();",
        "  x = 1;",
    ] {
        assert!(
            !should_ignore_typescript_changed_line(kept),
            "`{kept}` must still be classified"
        );
    }
    Ok(())
}

/// RIPR-SPEC-0027: the boundary witness does not touch non-predicate families;
/// an exact return-value assertion still exposes a return-value change.
#[test]
fn spec_0027_boundary_witness_leaves_return_value_family_exposed() -> Result<(), String> {
    let tests = [exact_value_test("shippingFee", "shippingFee(60)", "0")];
    let finding = classify_boundary_line("shippingFee", "  return 0;", &tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

// ── #4102/#4103 over-credit controls: predicate boundary witness shapes ─────
// ── and relation-gate shapes (issues #4102, #4103) ──────────────────────────

/// Owner with parameter facts for the #4102 position-aware boundary witness:
/// `applyDiscount(total)` in `src/pricing.ts`.
fn priced_owner() -> TypeScriptOwner {
    TypeScriptOwner {
        params: vec!["total".to_string()],
        arity: Some(1),
        ..test_owner("applyDiscount", "src/pricing.ts")
    }
}

/// Strong exact-value test importing `owner_name` from the owner's own module
/// (`../src/pricing`), so the #4103 declaration-anchor gate is satisfied and
/// only the shape under test can decide the classification.
fn priced_test(owner_name: &str, observed: &str, expected: &str) -> TypeScriptTest {
    let mut test = exact_value_test(owner_name, observed, expected);
    test.imports_in_file = vec![TypeScriptImport {
        source: "../src/pricing".to_string(),
        imported: Some(owner_name.to_string()),
        local: owner_name.to_string(),
        namespace: false,
    }]
    .into();
    test
}

fn classify_pricing_line(
    owner: &TypeScriptOwner,
    line_text: &str,
    tests: &[TypeScriptTest],
) -> Result<Finding, String> {
    classify_change(
        Path::new("src/pricing.ts"),
        2,
        line_text,
        std::slice::from_ref(owner),
        tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| format!("expected a finding for `{line_text}`"))
}

/// #4102 shape 1: a boundary literal parked in an argument position at or
/// beyond the owner's declared arity never reaches the changed comparison
/// (`applyDiscount(150, 100)` against `applyDiscount(total)` — the owner
/// never reads `100`), so it must not witness the boundary. The same literal
/// in the live parameter position still witnesses.
#[test]
fn overcredit_4102_dead_argument_position_does_not_witness_boundary() -> Result<(), String> {
    let owner = priced_owner();
    let dead = [priced_test(
        "applyDiscount",
        "applyDiscount(150, 100)",
        "90",
    )];
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &dead)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("changed predicate boundary `total == 100`")),
        "boundary limitation must be named: {:?}",
        finding.missing
    );

    let live = [priced_test("applyDiscount", "applyDiscount(100)", "90")];
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &live)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// #4102 shape 2: only a whole-argument literal witnesses the boundary — a
/// literal token nested inside a larger expression (`price + 100` evaluates
/// to 160, not 100) never does.
#[test]
fn overcredit_4102_nested_literal_expression_does_not_witness_boundary() -> Result<(), String> {
    let owner = priced_owner();
    let nested = [priced_test(
        "applyDiscount",
        "applyDiscount(price + 100)",
        "160",
    )];
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &nested)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a literal nested in a larger expression must not witness the boundary"
    );

    let whole = [priced_test("applyDiscount", "applyDiscount(100)", "160")];
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &whole)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// #4102 shape 3 (receiver-qualified; landed in #4092 and pinned here): a
/// same-named method on a TEST-LOCAL object
/// (`const pricing = { applyDiscount: (t) => 200 }`) never witnesses the
/// owner's boundary, even when its argument carries the boundary literal.
/// The test also fails the owner-reference heuristic (object-literal keys and
/// foreign member calls do not reference the owner), so the honest outcome is
/// `no_static_path`, not a downgraded weak finding.
#[test]
fn overcredit_4102_test_local_receiver_method_does_not_witness_boundary() -> Result<(), String> {
    let owner = priced_owner();
    let mut local = priced_test("applyDiscount", "pricing.applyDiscount(100)", "200");
    local.body_text = "const pricing = { applyDiscount: (t: number) => 200 };\n\
                       expect(pricing.applyDiscount(100)).toBe(200);"
        .to_string();
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &[local])?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "a test-local receiver method must not witness the owner's boundary"
    );
    Ok(())
}

/// #4102 shape 4: a body-local declaration of the owner name shadows the bare
/// call — `expect(applyDiscount(100)).toBe(42)` observing a body-local
/// function never reaches the owner, so it must not witness the boundary.
/// The shadowed test also fails the owner-reference heuristic, so the honest
/// outcome is `no_static_path`. Without the local declaration the same call
/// witnesses.
#[test]
fn overcredit_4102_body_local_shadow_blocks_bare_call_witness() -> Result<(), String> {
    let owner = priced_owner();
    let mut shadowed = priced_test("applyDiscount", "applyDiscount(100)", "42");
    shadowed.body_text = "function applyDiscount(x: number) { return 42; }\n\
                          expect(applyDiscount(100)).toBe(42);"
        .to_string();
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &[shadowed])?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "a body-local shadow of the owner name must not witness the boundary"
    );

    let direct = [priced_test("applyDiscount", "applyDiscount(100)", "90")];
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &direct)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// #4102 shape 5: the expected side of a boundary assertion must pin a
/// statically resolvable value. A self-comparing tautology
/// (`expect(applyDiscount(100)).toBe(applyDiscount(100))`) and a dynamically
/// resolved expectation both pass under either side of the changed
/// comparison and must not witness; a pinned literal does.
#[test]
fn overcredit_4102_unpinned_expected_side_does_not_witness_boundary() -> Result<(), String> {
    let owner = priced_owner();

    let tautology = [priced_test(
        "applyDiscount",
        "applyDiscount(100)",
        "applyDiscount(100)",
    )];
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &tautology)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a self-comparing assertion cannot discriminate the changed comparison"
    );

    let mut dynamic = priced_test("applyDiscount", "applyDiscount(100)", "90");
    for assertion in &mut dynamic.assertions {
        assertion.expected_value_or_variant = None;
        assertion.has_dynamic_matcher_arg = true;
    }
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &[dynamic])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a dynamically resolved expected side cannot discriminate the changed comparison"
    );

    let pinned = [priced_test("applyDiscount", "applyDiscount(100)", "90")];
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &pinned)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// #4102 shape 5 residual (disclosed typed limitation): a pinned expected
/// literal that contradicts the real owner output (`toBe(999)`) is
/// indistinguishable from a strict expectation without runtime facts, so the
/// static adapter keeps crediting it. This control pins that residual
/// over-credit boundary so a future change must address it deliberately.
#[test]
fn overcredit_4102_dead_expected_literal_stays_credited_known_residual() -> Result<(), String> {
    let owner = priced_owner();
    let dead_expected = [priced_test("applyDiscount", "applyDiscount(100)", "999")];
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &dead_expected)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "pinned-literal credit is kept; contradicting expectations need runtime facts (disclosed limitation)"
    );
    Ok(())
}

/// #4103 shape 1: a bare `ownerName(...)` call with no declaration anchoring
/// the name to the owner (not the owner's own file, no import of the owner
/// from the owner's module) must not be credited `DirectOwnerCall`; the
/// heuristic fallback keeps the test advisory at most. With the import
/// anchor, the same call is a genuine `DirectOwnerCall` and exposes a
/// return-value change.
#[test]
fn overcredit_4103_unanchored_bare_call_is_not_a_direct_owner_call() -> Result<(), String> {
    let owner = priced_owner();
    let mut unanchored = priced_test("applyDiscount", "applyDiscount(100)", "90");
    unanchored.file = PathBuf::from("tests/helper.test.ts");
    unanchored.imports_in_file = Default::default();
    let finding = classify_pricing_line(&owner, "  return 0;", &[unanchored])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "an unanchored bare call must fall back to the heuristic relation"
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("related_test_relation: direct_owner_call")),
        "no direct_owner_call relation may be disclosed: {:?}",
        finding.evidence
    );

    let anchored = [priced_test("applyDiscount", "applyDiscount(100)", "90")];
    let finding = classify_pricing_line(&owner, "  return 0;", &anchored)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// #4103 shape 1 (relation side of #4102 shape 4): a body-local function
/// declaration of the owner name blocks the trusted relation even when an
/// import anchor exists — the bare call reaches the local, not the owner.
/// The shadowed test also fails the owner-reference heuristic, so the honest
/// outcome is `no_static_path`.
#[test]
fn overcredit_4103_body_local_declaration_blocks_direct_owner_call() -> Result<(), String> {
    let owner = priced_owner();
    let mut shadowed = priced_test("applyDiscount", "applyDiscount(100)", "42");
    shadowed.body_text = "function applyDiscount(x: number) { return 42; }\n\
                          expect(applyDiscount(100)).toBe(42);"
        .to_string();
    let finding = classify_pricing_line(&owner, "  return 0;", &[shadowed])?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("related_test_relation: direct_owner_call")),
        "a body-local shadow must not be credited as a direct owner call: {:?}",
        finding.evidence
    );

    let direct = [priced_test("applyDiscount", "applyDiscount(100)", "90")];
    let finding = classify_pricing_line(&owner, "  return 0;", &direct)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// #4103 shape 1: destructuring the owner name out of an unrelated module
/// (`const { applyDiscount } = require("../src/factory")`) binds the bare
/// call to that module's export, not the owner. Destructuring from the
/// owner's own module stays a genuine owner call.
#[test]
fn overcredit_4103_unrelated_destructure_blocks_direct_owner_call() -> Result<(), String> {
    let owner = priced_owner();
    let mut foreign = priced_test("applyDiscount", "applyDiscount(100)", "90");
    foreign.body_text = "const { applyDiscount } = require(\"../src/factory\");\n\
                         expect(applyDiscount(100)).toBe(90);"
        .to_string();
    let finding = classify_pricing_line(&owner, "  return 0;", &[foreign])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a destructure from an unrelated source must not be credited as an owner call"
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("related_test_relation: direct_owner_call")),
        "an unrelated destructure must not be credited as a direct owner call: {:?}",
        finding.evidence
    );

    let mut owned = priced_test("applyDiscount", "applyDiscount(100)", "90");
    owned.body_text = "const { applyDiscount } = require(\"../src/pricing\");\n\
                       expect(applyDiscount(100)).toBe(90);"
        .to_string();
    let finding = classify_pricing_line(&owner, "  return 0;", &[owned])?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "destructuring from the owner's own module is a genuine owner call"
    );
    Ok(())
}

/// #4103 shape 1 (anchor complement): a CommonJS test with NO recorded
/// import whose body destructures the owner from the owner's module
/// (`const { applyDiscount } = require("../src/pricing")` inside the test
/// body) anchors the bare call itself — the import layer extracts only
/// top-level statements, so the anchor must come from the body-local
/// destructure and the finding must be a credited `DirectOwnerCall`, not
/// the heuristic fallback. The unrelated-source control still refuses.
#[test]
fn overcredit_4103_body_local_owner_destructure_anchors_direct_owner_call() -> Result<(), String> {
    let owner = priced_owner();

    let mut commonjs = priced_test("applyDiscount", "applyDiscount(100)", "90");
    commonjs.body_text = "const { applyDiscount } = require(\"../src/pricing\");\n\
                          expect(applyDiscount(100)).toBe(90);"
        .to_string();
    commonjs.imports_in_file = Default::default();
    assert_eq!(
        owner_call_relation(&commonjs, &owner, &ReExportIndex::empty(), None, None),
        Some(TypeScriptRelationKind::DirectOwnerCall),
        "the body-local owner-module destructure must anchor the direct relation"
    );
    let finding = classify_pricing_line(&owner, "  return 0;", &[commonjs])?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a body-local destructure from the owner's module anchors the bare call"
    );

    let mut foreign = priced_test("applyDiscount", "applyDiscount(100)", "90");
    foreign.body_text = "const { applyDiscount } = require(\"../src/factory\");\n\
                         expect(applyDiscount(100)).toBe(90);"
        .to_string();
    foreign.imports_in_file = Default::default();
    let finding = classify_pricing_line(&owner, "  return 0;", &[foreign])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a body-local destructure from an unrelated source must stay uncredited"
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("related_test_relation: direct_owner_call")),
        "an unrelated destructure must not be credited as a direct owner call: {:?}",
        finding.evidence
    );
    Ok(())
}

/// #4103 shapes 2/3: `jest.doMock(...)` and `describe`-nested `vi.mock(...)`
/// are mock registrations the extractor must collect into
/// `mocks_in_file` (`doMock` itself is the non-hoisted variant — collecting
/// it is the conservative owner-module mock treatment, not a hoisting
/// claim); with the owner module mocked the finding stays
/// `weakly_exposed` under the `mocked_module` static limit instead of
/// promoting on fabricated evidence.
#[test]
fn overcredit_4103_domock_and_describe_nested_mock_are_collected() -> Result<(), String> {
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import { applyDiscount } from "../src/pricing";

jest.doMock("../src/pricing");

test("applies discount", () => {
    expect(applyDiscount(100)).toBe(90);
});

describe("pricing", () => {
    vi.mock("../src/pricing");
    it("applies inside describe", () => {
        expect(applyDiscount(100)).toBe(90);
    });
});
"#,
    );
    assert_eq!(tests.len(), 2, "fixture must parse both tests");
    assert!(
        tests.iter().all(|test| test
            .mocks_in_file
            .iter()
            .any(|mock| mock == "../src/pricing")),
        "doMock and describe-nested vi.mock must be collected into every test, got {:?}",
        tests
            .iter()
            .map(|test| &test.mocks_in_file)
            .collect::<Vec<_>>()
    );

    let owner = priced_owner();
    let finding = classify_pricing_line(&owner, "  if (total >= 100) {", &tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MockedModule)
    );
    Ok(())
}

/// #4103 shape 4: `vi.spyOn(module, 'applyDiscount').mockReturnValue(42)`
/// replaces the owner implementation — the observed value is the fabrication,
/// not the changed sink — so no trusted owner-call relation may be credited
/// and the finding must name the `typescript_spy_fabricated_observer`
/// limitation. A bare call-through spyOn is unaffected.
#[test]
fn overcredit_4103_spy_fabrication_blocks_owner_credit_and_names_limitation() -> Result<(), String>
{
    let owner = priced_owner();
    let mut spied = priced_test("applyDiscount", "applyDiscount(100)", "42");
    spied.body_text = "const spy = vi.spyOn(pricing, 'applyDiscount').mockReturnValue(42);\n\
                       expect(applyDiscount(100)).toBe(42);"
        .to_string();
    let finding = classify_pricing_line(&owner, "  return 0;", &[spied])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a fabricated spy observes the fabrication, not the changed sink"
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_spy_fabricated_observer",
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("related_test_relation: direct_owner_call")),
        "a fabricated spy must not be credited as a direct owner call: {:?}",
        finding.evidence
    );

    let mut through = priced_test("applyDiscount", "applyDiscount(100)", "90");
    through.body_text = "const spy = vi.spyOn(pricing, 'applyDiscount');\n\
                         expect(applyDiscount(100)).toBe(90);"
        .to_string();
    let finding = classify_pricing_line(&owner, "  return 0;", &[through])?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a bare call-through spyOn still observes the owner"
    );
    Ok(())
}

/// #4103 shape 4 (fabrication tied to the owner spy): a call-through owner
/// spyOn plus an unrelated `logger.mockReturnValue(...)` must NOT refuse the
/// owner relation — the mock does not fabricate the owner spy's value, so
/// the limitation must stay silent and the anchored relation must survive.
/// The same fabrication invoked on the variable bound to the owner spy still
/// refuses and names `typescript_spy_fabricated_observer`.
#[test]
fn overcredit_4103_spy_fabrication_must_be_tied_to_owner_spy() -> Result<(), String> {
    let owner = priced_owner();

    let mut unrelated = priced_test("applyDiscount", "applyDiscount(100)", "90");
    unrelated.body_text = "const logger = getLogger();\n\
                           logger.mockReturnValue(\"noise\");\n\
                           const spy = vi.spyOn(pricing, 'applyDiscount');\n\
                           expect(applyDiscount(100)).toBe(90);"
        .to_string();
    assert_eq!(
        owner_call_relation(&unrelated, &owner, &ReExportIndex::empty(), None, None),
        Some(TypeScriptRelationKind::DirectOwnerCall),
        "the anchored owner relation must survive an unrelated mock"
    );
    let finding = classify_pricing_line(&owner, "  return 0;", &[unrelated])?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an unrelated mock must not refuse a call-through owner spy"
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("typescript_spy_fabricated_observer")),
        "an unrelated mock must not disclose the spy-fabrication limitation: {:?}",
        finding.evidence
    );

    let mut bound = priced_test("applyDiscount", "applyDiscount(100)", "42");
    bound.body_text = "const spy = vi.spyOn(pricing, 'applyDiscount');\n\
                       spy.mockReturnValue(42);\n\
                       expect(applyDiscount(100)).toBe(42);"
        .to_string();
    let finding = classify_pricing_line(&owner, "  return 0;", &[bound])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a fabrication on the bound owner spy observes the fabrication, not the changed sink"
    );
    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_spy_fabricated_observer",
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("related_test_relation: direct_owner_call")),
        "a fabricated owner spy must not be credited as a direct owner call: {:?}",
        finding.evidence
    );
    Ok(())
}

// ── RIPR-SPEC-0027 boundary-witness identity and liveness guards (#4102) ─────

/// Owner facts mirroring the #4102 fixture owner: a single-parameter
/// `applyDiscount(total)` whose changed predicate `total >= 100` selects
/// between `return total * 0.9;` (changed behavior at the boundary input:
/// 90) and `return total;` (unchanged behavior there: 100). These are the
/// extraction-populated facts the witness needs for position/arity matching
/// and expected-side liveness.
pub(super) fn boundary_witness_owner() -> TypeScriptOwner {
    TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 6,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: Some(1),
        params: vec!["total".to_string()],
        source_text: Some(
            concat!(
                "export function applyDiscount(total: number): number {\n",
                "    if (total >= 100) {\n",
                "        return total * 0.9;\n",
                "    }\n",
                "    return total;\n",
                "}",
            )
            .to_string(),
        ),
    }
}

pub(super) fn classify_boundary_line_for_owner(
    owner: &TypeScriptOwner,
    line_text: &str,
    tests: &[TypeScriptTest],
) -> Result<Finding, String> {
    classify_change(
        Path::new("src/lib.ts"),
        2,
        line_text,
        std::slice::from_ref(owner),
        tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| format!("expected a finding for `{line_text}`"))
}

/// #4102 guard 1 (dead argument): `applyDiscount(150, 100)` against a
/// single-parameter owner puts the boundary literal `100` in an argument the
/// changed comparison (`total >= 100`) never reads — the owner reads only
/// `total` (parameter 0), and the expected `135` is identical under both
/// behaviors at input 150. The boundary must fail closed.
#[test]
fn spec_0027_boundary_literal_in_unread_argument_does_not_witness() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount(150, 100)",
        "135",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a literal in an argument the single-parameter owner never reads must not witness"
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("changed predicate boundary `total == 100`")),
        "boundary limitation must be named: {:?}",
        finding.missing
    );
    Ok(())
}

/// #4102 guard 1 (padding argument): `applyDiscount(0, 100)` — the boundary
/// literal sits in the dead second argument; input `0` behaves identically
/// under both comparisons. The boundary must fail closed.
#[test]
fn spec_0027_boundary_literal_in_padding_argument_does_not_witness() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount(0, 100)",
        "0",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a literal in a padding argument must not witness"
    );
    Ok(())
}

/// #4102 guard 2 (nested containment): `applyDiscount(price + 100)` with
/// `price = 60` — the argument tokenizes beyond the literal, so the effective
/// input (160) is not the boundary even though the literal text is present.
/// Must fail closed even without owner parameter facts.
#[test]
fn spec_0027_contained_boundary_literal_does_not_witness() -> Result<(), String> {
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount(price + 100)",
        "144",
    )];
    let finding = classify_boundary_line("applyDiscount", "  if (total >= 100) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a literal contained in a larger argument expression must not witness"
    );
    Ok(())
}

/// #4102 guard 3 (receiver-qualified same-name): `pricing.applyDiscount(100)`
/// where `pricing` is a test-local object carrying an unrelated same-name
/// member is NOT an owner call — only a namespace import of the owner's own
/// module binds a receiver. The anchor `applyDiscount(150)` call elsewhere in
/// the body does not rescue the boundary-shaped shadow assertion.
#[test]
fn spec_0027_receiver_qualified_same_name_object_does_not_witness() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let mut test = exact_value_test("applyDiscount", "pricing.applyDiscount(100)", "200");
    test.body_text =
        "const unused = applyDiscount(150);\nexpect(pricing.applyDiscount(100)).toBe(200);"
            .to_string();
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a same-named member on an unresolvable receiver must not witness"
    );
    Ok(())
}

/// Control for guard 3: a namespace import of the owner's own module DOES
/// bind the receiver — `pricing.applyDiscount(100)` at the boundary with a
/// live expected value stays `exposed` (the #4102 `w15` genuine control).
#[test]
fn spec_0027_namespace_receiver_owner_call_stays_exposed() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let mut test = exact_value_test("applyDiscount", "pricing.applyDiscount(100)", "90");
    test.imports_in_file = vec![TypeScriptImport {
        source: "../src/lib".to_string(),
        imported: None,
        local: "pricing".to_string(),
        namespace: true,
    }]
    .into();
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a namespace-import receiver at the boundary is a genuine witness"
    );
    Ok(())
}

/// #4102 guard 4 (body-local shadow): a `function applyDiscount(...)`
/// declaration inside the test body executes the shadow, not the changed
/// owner, so its assertions cannot witness the owner's boundary — and the
/// owner-call relation must not be credited over the shadow. The shadowed
/// reference severs owner-call relations entirely (the same tradeoff the
/// landed alias-arm shadow guard makes): the changed owner is genuinely
/// unreferenced by this test, so `no_static_path` is the honest verdict and
/// its "add a test that calls the changed owner" guidance is true.
#[test]
fn spec_0027_body_local_shadow_does_not_witness() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let mut test = exact_value_test("applyDiscount", "applyDiscount(100)", "42");
    test.body_text = "function applyDiscount(total: number): number {\n        return 42;\n    }\n    expect(applyDiscount(100)).toBe(42);".to_string();
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "a body-local same-name declaration must not witness the owner boundary, and the \
         owner-call relation must not be credited over the shadow"
    );
    assert!(
        finding.related_tests.is_empty(),
        "a shadowed body must not credit owner-call relations: {:?}",
        finding.related_tests
    );
    Ok(())
}

/// #4102 guard 5a (self-comparing expectation): `toBe(applyDiscount(100))`
/// compares the owner to itself — statically detectable, never
/// discriminating. Must fail closed.
#[test]
fn spec_0027_tautological_expected_owner_call_does_not_witness() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount(100)",
        "applyDiscount(100)",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "an expected side that calls the owner itself must not witness"
    );
    Ok(())
}

/// #4102 guard 5b (dead expected): `toBe(999)` is wrong under BOTH behaviors
/// at the boundary input (changed: 90, unchanged: 100) — statically provable
/// from the owner body and the changed comparison. Must fail closed.
#[test]
fn spec_0027_dead_expected_value_does_not_witness() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount(100)",
        "999",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "an expected literal that matches neither behavior at the boundary must not witness"
    );
    Ok(())
}

/// Control for guard 5b: the honest boundary assertion `toBe(90)` — the
/// changed behavior's value at the boundary input, distinct from the
/// unchanged behavior's `100` — stays `exposed` with discriminate=yes.
#[test]
fn spec_0027_live_expected_value_stays_exposed() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount(100)",
        "90",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "the genuine boundary assertion must stay exposed"
    );
    assert!(
        matches!(finding.ripr.reveal.discriminate.state, StageState::Yes),
        "discriminate must be Yes for a live boundary assertion, got {:?}",
        finding.ripr.reveal.discriminate.state
    );
    Ok(())
}

/// Control for guard 2's object-pin exception: an object argument that binds
/// the comparison operand's field to the boundary value
/// (`applyDiscount({ total: 100 })`) keeps the effective input known and
/// stays `exposed`.
#[test]
fn spec_0027_object_pin_at_read_position_stays_exposed() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount({ total: 100 })",
        "90",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an object pin of the read operand at the boundary is a genuine witness"
    );
    Ok(())
}

// ── #4104 E: conservative under-credit improvements ──────────────────────────

/// #4104-E1 red: the canonical idiom `const result = applyDiscount(100);
/// expect(result).toBe(90)` observes the owner call through a one-hop local
/// binding. The bare-local `observed_expression` carries no owner reference,
/// but the initializer IS the owner call at the boundary input, so the
/// predicate boundary must be witnessed exactly as for the direct call.
#[test]
fn e4104_const_result_local_binding_witnesses_predicate_boundary() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let mut test = exact_value_test("applyDiscount", "result", "90");
    test.body_text = "const result = applyDiscount(100);\n  expect(result).toBe(90);".to_string();
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a one-hop const binding of the owner call at the boundary input witnesses the changed predicate"
    );
    // The same idiom through an unreassigned `let` witnesses too: the single
    // initializer is still the owner call, and no mutation follows it.
    let mut let_test = exact_value_test("applyDiscount", "result", "90");
    let_test.body_text = "let result = applyDiscount(100);\n  expect(result).toBe(90);".to_string();
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[let_test])?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an unreassigned `let` binding of the owner call witnesses exactly like the const idiom"
    );
    Ok(())
}

/// #4104-E2 red: a changed predicate containing `?.` must boundary-witness
/// after operand normalization (`order?.role` → `order.role`); today the
/// comparison parser rejects `?` so the witness can never fire.
#[test]
fn e4104_optional_chaining_predicate_witnesses_boundary() -> Result<(), String> {
    let mut owner = boundary_witness_owner();
    owner.name = "userIsAdmin".to_string();
    owner.params = vec!["order".to_string(), "other".to_string()];
    owner.arity = Some(2);
    owner.source_text = Some(
        concat!(
            "export function userIsAdmin(order: Order, other?: Order): boolean {\n",
            "    if (order?.role === \"admin\") {\n",
            "        return true;\n",
            "    }\n",
            "    return false;\n",
            "}",
        )
        .to_string(),
    );
    let tests = [exact_value_test(
        "userIsAdmin",
        "userIsAdmin({ role: \"admin\" })",
        "true",
    )];
    let finding =
        classify_boundary_line_for_owner(&owner, "    if (order?.role === \"admin\") {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an optional-chaining predicate normalizes to a comparable boundary and witnesses via the object pin"
    );
    for call in [
        r#"userIsAdmin({}, { role: "admin" })"#,
        r#"userIsAdmin("admin", {})"#,
    ] {
        let test = exact_value_test("userIsAdmin", call, "false");
        let finding = classify_boundary_line_for_owner(
            &owner,
            "    if (order?.role === \"admin\") {",
            &[test],
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{call}");
    }
    Ok(())
}

/// #4104-E2 red: a nullish-coalescing predicate (`if (name ?? "temp") {`)
/// must boundary-witness. The nullish input (`pickLabel(null)`) is the
/// boundary input that flips the changed fallback, so it witnesses at the
/// left operand's read position.
#[test]
fn e4104_nullish_coalescing_predicate_witnesses_boundary() -> Result<(), String> {
    let mut owner = boundary_witness_owner();
    owner.name = "pickLabel".to_string();
    owner.params = vec!["name".to_string()];
    owner.arity = Some(1);
    owner.source_text = Some(
        concat!(
            "export function pickLabel(name: string | null): string {\n",
            "    if (name ?? \"temp\") {\n",
            "        return \"named\";\n",
            "    }\n",
            "    return \"anonymous\";\n",
            "}",
        )
        .to_string(),
    );
    let tests = [exact_value_test(
        "pickLabel",
        "pickLabel(null)",
        "\"named\"",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "    if (name ?? \"temp\") {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a nullish boundary witnesses from the nullish input at the read position"
    );
    Ok(())
}

/// #4104-E2 red: a changed `yield <comparison>` tail in a generator owner is
/// a predicate whose boundary must be witnessable; today the line falls to
/// the ambiguous fallback probe and can never be witnessed.
#[test]
fn e4104_yield_predicate_witnesses_boundary() -> Result<(), String> {
    let mut owner = boundary_witness_owner();
    owner.name = "thresholdsAbove".to_string();
    owner.params = vec!["total".to_string()];
    owner.arity = Some(1);
    owner.source_text = Some(
        concat!(
            "export function* thresholdsAbove(total: number): Generator<number> {\n",
            "    yield total >= 100;\n",
            "    yield total;\n",
            "}",
        )
        .to_string(),
    );
    let tests = [exact_value_test(
        "thresholdsAbove",
        "thresholdsAbove(100)",
        "true",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "    yield total >= 100;", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a yield-tail predicate witnesses through the stripped keyword"
    );
    Ok(())
}

/// #4104-E3 red: `applyDiscount(DISCOUNT_THRESHOLD)` with a single immutable
/// `const DISCOUNT_THRESHOLD = 100` in the test body must boundary-witness
/// like the Rust `named_constant` path does: the argument resolves to `100`,
/// which stands alone at the read position of `total >= 100`.
#[test]
fn e4104_named_constant_test_body_declaration_witnesses_boundary() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let mut test = exact_value_test("applyDiscount", "applyDiscount(DISCOUNT_THRESHOLD)", "90");
    test.body_text =
        "const DISCOUNT_THRESHOLD = 100;\n  expect(applyDiscount(DISCOUNT_THRESHOLD)).toBe(90);"
            .to_string();
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a single immutable integer const in the test body resolves the argument to the boundary value"
    );
    Ok(())
}

/// #4104-E3 red: the same resolution when the constant is imported from the
/// owner's own module (entity identity through the import record and the
/// owner's single module-level `export const` declaration).
#[test]
fn e4104_named_constant_owner_module_argument_witnesses_boundary() -> Result<(), String> {
    let mut owner = boundary_witness_owner();
    owner.source_text = Some(
        concat!(
            "export const DISCOUNT_THRESHOLD = 100;\n",
            "\n",
            "export function applyDiscount(total: number): number {\n",
            "    if (total >= DISCOUNT_THRESHOLD) {\n",
            "        return total * 0.9;\n",
            "    }\n",
            "    return total;\n",
            "}",
        )
        .to_string(),
    );
    let mut test = exact_value_test("applyDiscount", "applyDiscount(DISCOUNT_THRESHOLD)", "90");
    test.imports_in_file.push(TypeScriptImport {
        source: "../src/lib".to_string(),
        imported: Some("DISCOUNT_THRESHOLD".to_string()),
        local: "DISCOUNT_THRESHOLD".to_string(),
        namespace: false,
    });
    let finding = classify_boundary_line_for_owner(
        &owner,
        "    if (total >= DISCOUNT_THRESHOLD) {",
        &[test],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an imported constant from the owner's own module resolves through the import record"
    );
    Ok(())
}

/// #4104-E1 negative: the one-hop credit requires the initializer to BE the
/// owner call. A wrapper around the owner call leaves the observed value
/// unknown, and an off-boundary input stays on the weak path.
#[test]
fn e4104_const_result_wrapper_and_off_boundary_stay_weak() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let cases = [
        // The local binds a wrapper call that CONTAINS the owner call: the
        // observed value is the wrapper's, not the owner's.
        "const result = withTax(applyDiscount(100));\n  expect(result).toBe(90);",
        // The local binds a derived value: the owner result no longer stands
        // alone behind the binding.
        "const result = applyDiscount(100) * 2;\n  expect(result).toBe(180);",
        // The owner call is off the changed boundary.
        "const result = applyDiscount(150);\n  expect(result).toBe(90);",
        // The local is reassigned after the owner call.
        "let result = applyDiscount(100);\n  result = other();\n  expect(result).toBe(90);",
        // The local is compound-reassigned after the owner call: the observed
        // value is derived, so the initializer's arguments cannot witness.
        "let result = applyDiscount(100);\n  result += 1;\n  expect(result).toBe(90);",
        // The name is declared twice: the observed binding is ambiguous.
        "const result = applyDiscount(100);\n  const result = applyDiscount(150);\n  expect(result).toBe(90);",
    ];
    for body in cases {
        let mut test = exact_value_test("applyDiscount", "result", "90");
        test.body_text = body.to_string();
        let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "the one-hop const-result credit must stay fail-closed for `{body}`"
        );
    }
    Ok(())
}

/// #4104-E1 controls: a dead-position literal behind the local binding and a
/// shadowed owner name stay closed; the direct-call boundary assertion keeps
/// working unchanged.
#[test]
fn e4104_const_result_dead_position_and_shadow_stay_closed() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let mut dead = exact_value_test("applyDiscount", "result", "90");
    dead.body_text =
        "const result = applyDiscount(150, 100);\n  expect(result).toBe(90);".to_string();
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[dead])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a boundary literal in an unread argument position must not witness through the local binding"
    );
    Ok(())
}

/// #4104-E2 negatives: normalization must not open the over-credit doors —
/// an off-boundary input, a shadowed candidate, and a dead expected side stay
/// closed under the normalized operands, and the parenthesized compound
/// nullish form keeps failing closed.
#[test]
fn e4104_optional_chaining_negatives_stay_closed() -> Result<(), String> {
    let mut owner = boundary_witness_owner();
    owner.name = "userIsAdmin".to_string();
    owner.params = vec!["order".to_string()];
    owner.arity = Some(1);
    owner.source_text = Some(
        concat!(
            "export function userIsAdmin(order: Order): boolean {\n",
            "    if (order?.role === \"admin\") {\n",
            "        return true;\n",
            "    }\n",
            "    return false;\n",
            "}",
        )
        .to_string(),
    );
    // Off-boundary input: the wrong string literal does not witness.
    let off = [exact_value_test(
        "userIsAdmin",
        "userIsAdmin({ role: \"viewer\" })",
        "true",
    )];
    let finding =
        classify_boundary_line_for_owner(&owner, "    if (order?.role === \"admin\") {", &off)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "an off-boundary literal must not witness the normalized optional-chaining boundary"
    );
    // `?.` inside a string literal must not corrupt the operand: the quoted
    // text keeps its `?`, which stays unparseable (fail closed, unchanged).
    let quoted = [exact_value_test(
        "userIsAdmin",
        "userIsAdmin(\"a?.b\")",
        "true",
    )];
    let finding =
        classify_boundary_line_for_owner(&owner, "    if (mode === \"a?.b\") {", &quoted)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a `?.` inside a string literal must not normalize into an operand"
    );
    Ok(())
}

/// #4104-E2 negative: the nullish-argument rule honors position liveness —
/// a null in an argument the owner never reads cannot witness, and an
/// ambiguous-fallback line still never witnesses.
#[test]
fn e4104_nullish_dead_position_and_ambiguous_stay_closed() -> Result<(), String> {
    let mut owner = boundary_witness_owner();
    owner.name = "pickLabel".to_string();
    owner.params = vec!["name".to_string()];
    owner.arity = Some(1);
    owner.source_text = Some(
        concat!(
            "export function pickLabel(name: string | null): string {\n",
            "    if (name ?? \"temp\") {\n",
            "        return \"named\";\n",
            "    }\n",
            "    return \"anonymous\";\n",
            "}",
        )
        .to_string(),
    );
    let dead = [exact_value_test(
        "pickLabel",
        "pickLabel(5, null)",
        "\"named\"",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "    if (name ?? \"temp\") {", &dead)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a nullish literal parked only in an unread argument position must not witness"
    );
    let no_null = [exact_value_test("pickLabel", "pickLabel(5)", "\"named\"")];
    let finding =
        classify_boundary_line_for_owner(&owner, "    if (name ?? \"temp\") {", &no_null)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "without a nullish boundary input the nullish boundary stays unwitnessed"
    );
    Ok(())
}

/// #4104-E2 negative: a `??` inside a string literal is not a nullish
/// coalesce. The quoted operand stays a string boundary literal, and the
/// nullish-input path must stay armed only for a real nullish boundary, so a
/// `null` argument at the read position cannot witness it.
#[test]
fn e4104_quoted_nullish_operand_stays_closed() -> Result<(), String> {
    let mut owner = boundary_witness_owner();
    owner.name = "tagMatches".to_string();
    owner.params = vec!["mode".to_string()];
    owner.arity = Some(1);
    owner.source_text = Some(
        concat!(
            "export function tagMatches(mode: string): boolean {\n",
            "    if (mode === \"a ?? b\") {\n",
            "        return true;\n",
            "    }\n",
            "    return false;\n",
            "}",
        )
        .to_string(),
    );
    let tests = [exact_value_test("tagMatches", "tagMatches(null)", "true")];
    let finding =
        classify_boundary_line_for_owner(&owner, "    if (mode === \"a ?? b\") {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a quoted `??` is not a nullish boundary: the null argument must not witness"
    );
    Ok(())
}

/// Verified control (#4104 E): an async `await expect(owner(...)).resolves`
/// assertion witnesses the changed predicate boundary exactly like the sync
/// direct call — the observed owner call survives the `.resolves` chain and
/// its input stands alone at the read position.
#[test]
fn e4104_async_resolves_direct_call_stays_exposed() -> Result<(), String> {
    let mut owner = boundary_witness_owner();
    owner.name = "loadTier".to_string();
    owner.params = vec!["tier".to_string()];
    owner.source_text = Some(
        concat!(
            "export async function loadTier(tier: number): Promise<number> {\n",
            "    if (tier >= 100) {\n",
            "        return 90;\n",
            "    }\n",
            "    return tier;\n",
            "}",
        )
        .to_string(),
    );
    let tests = extract_tests(
        Path::new("tests/lib.test.ts"),
        r#"import { loadTier } from '../src/lib';

test("async boundary", async () => {
    await expect(loadTier(100)).resolves.toBe(90);
});
"#,
    );
    assert_eq!(tests.len(), 1, "the async `.resolves` test must parse");
    let finding = classify_boundary_line_for_owner(&owner, "    if (tier >= 100) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an async `.resolves` boundary assertion stays exposed through the unwrapped owner call"
    );
    Ok(())
}

/// #4104-E3 negatives: the named-constant resolution follows the Rust
/// `named_constant` strictness — `let`, computed initializers, ambiguous
/// declarations, and off-value constants all fail closed to the weak path.
#[test]
fn e4104_named_constant_fail_closed_shapes() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let cases = [
        // `let` is not an immutable declaration.
        (
            "let DISCOUNT_THRESHOLD = 100;\n  expect(applyDiscount(DISCOUNT_THRESHOLD)).toBe(90);",
            "a `let` binding must not resolve",
        ),
        // Computed initializer: the value is not a plain integer literal.
        (
            "const DISCOUNT_THRESHOLD = 50 * 2;\n  expect(applyDiscount(DISCOUNT_THRESHOLD)).toBe(90);",
            "a computed initializer must not resolve",
        ),
        // Ambiguous: declared twice in the test body.
        (
            "const DISCOUNT_THRESHOLD = 100;\n  const DISCOUNT_THRESHOLD = 150;\n  expect(applyDiscount(DISCOUNT_THRESHOLD)).toBe(90);",
            "a repeated declaration must not resolve",
        ),
        // Off-value: the constant resolves, but not to the boundary value.
        (
            "const DISCOUNT_THRESHOLD = 150;\n  expect(applyDiscount(DISCOUNT_THRESHOLD)).toBe(90);",
            "an off-value constant must not witness",
        ),
    ];
    for (body, reason) in cases {
        let mut test = exact_value_test("applyDiscount", "applyDiscount(DISCOUNT_THRESHOLD)", "90");
        test.body_text = body.to_string();
        let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{reason}");
    }
    Ok(())
}

/// #4104-E3 negative: a constant imported from a module that is NOT the
/// owner's own module must not resolve — the declaring module is unknown to
/// the adapter, so the argument keeps its name and fails the literal path.
#[test]
fn e4104_named_constant_non_owner_import_stays_closed() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let mut test = exact_value_test("applyDiscount", "applyDiscount(DISCOUNT_THRESHOLD)", "90");
    test.imports_in_file.push(TypeScriptImport {
        source: "../src/config".to_string(),
        imported: Some("DISCOUNT_THRESHOLD".to_string()),
        local: "DISCOUNT_THRESHOLD".to_string(),
        namespace: false,
    });
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a constant from an unresolvable non-owner module must not witness"
    );
    Ok(())
}

/// #4104-E3 control: when the owner module declares the boundary constant,
/// the boundary literal input (`applyDiscount(100)`) also witnesses through
/// the substituted operand — the input equals the owner's own constant.
#[test]
fn e4104_named_constant_value_input_witnesses() -> Result<(), String> {
    let mut owner = boundary_witness_owner();
    owner.source_text = Some(
        concat!(
            "export const DISCOUNT_THRESHOLD = 100;\n",
            "\n",
            "export function applyDiscount(total: number): number {\n",
            "    if (total >= DISCOUNT_THRESHOLD) {\n",
            "        return total * 0.9;\n",
            "    }\n",
            "    return total;\n",
            "}",
        )
        .to_string(),
    );
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount(100)",
        "90",
    )];
    let finding =
        classify_boundary_line_for_owner(&owner, "    if (total >= DISCOUNT_THRESHOLD) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "the literal input equal to the owner module's constant witnesses the constant boundary"
    );
    Ok(())
}

// #4213 review repairs (threads PRRT_kwDOSiSx0c6mUkkI / UkkL / UkkO / UnSc):
// the red/green pairs below pin each repair to its discriminating shape.
// For every case the PRE-repair code classified the negative shape
// `exposed` (or armed the wrong witness path) and the positive control
// `exposed`; the repairs must keep the controls exposed while the
// over-credit shapes stay on the weak path.
// ── #4213 review repair 1 (thread PRRT_kwDOSiSx0c6mUkkI) ────────────────────

/// The nullish fallback literal is never a creditable boundary input: for
/// `name ?? ""` → `name ?? "temp"`, a non-nullish call `pickLabel("temp")`
/// never evaluates the fallback and behaves identically before and after, so
/// only the nullish input at the left operand's read position may witness.
#[test]
fn e4104_nullish_right_fallback_literal_is_never_creditable() -> Result<(), String> {
    let mut owner = boundary_witness_owner();
    owner.name = "pickLabel".to_string();
    owner.params = vec!["name".to_string()];
    owner.arity = Some(1);
    owner.source_text = Some(
        concat!(
            "export function pickLabel(name: string | null): string {\n",
            "    if (name ?? \"temp\") {\n",
            "        return \"named\";\n",
            "    }\n",
            "    return \"anonymous\";\n",
            "}",
        )
        .to_string(),
    );
    let fallback_call = [exact_value_test(
        "pickLabel",
        "pickLabel(\"temp\")",
        "\"named\"",
    )];
    let finding =
        classify_boundary_line_for_owner(&owner, "    if (name ?? \"temp\") {", &fallback_call)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "the right fallback literal is not a boundary input: a non-nullish call never evaluates it"
    );
    // Control: the nullish input at the left operand's read position still
    // witnesses — that is the only creditable boundary input.
    let nullish_call = [exact_value_test(
        "pickLabel",
        "pickLabel(null)",
        "\"named\"",
    )];
    let finding =
        classify_boundary_line_for_owner(&owner, "    if (name ?? \"temp\") {", &nullish_call)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "the nullish input at the left read position still witnesses the nullish boundary"
    );
    Ok(())
}

// ── #4213 review repair 2 (threads PRRT_kwDOSiSx0c6mUkkL / VW3) ─────────────

/// A same-name declaration inside the owner's own span at any non-top-level
/// scope is a shadow: the changed predicate may lexically read the local
/// binding instead of the module constant, and the line-based scan cannot
/// prove otherwise, so resolution FAILS CLOSED — the operand keeps its name,
/// no file-level fallback runs, and a boundary call carrying the top-level
/// value cannot witness. The shadow-free control still witnesses.
#[test]
fn e4104_nested_owner_module_constant_stays_fail_closed() -> Result<(), String> {
    // A helper-local `const` alone is not the module constant: the operand
    // stays unresolved and the boundary call cannot witness.
    let mut owner = boundary_witness_owner();
    owner.source_text = Some(
        concat!(
            "export function helper() {\n",
            "    const DISCOUNT_THRESHOLD = 100;\n",
            "}\n",
            "\n",
            "export function applyDiscount(total: number): number {\n",
            "    if (total >= DISCOUNT_THRESHOLD) {\n",
            "        return total * 0.9;\n",
            "    }\n",
            "    return total;\n",
            "}",
        )
        .to_string(),
    );
    let boundary_100 = [exact_value_test(
        "applyDiscount",
        "applyDiscount(100)",
        "90",
    )];
    let finding = classify_boundary_line_for_owner(
        &owner,
        "    if (total >= DISCOUNT_THRESHOLD) {",
        &boundary_100,
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a nested helper declaration is not the module-level constant"
    );

    // The shadow over-credit shape (thread PRRT_kwDOSiSx0c6mVW3_): a
    // top-level `export const` beside a block-local `const` of the same
    // name that the changed predicate actually reads. The boundary input
    // 100 equals the top-level value, but the changed read observes the
    // local 50, so the boundary call must NOT witness.
    let mut shadowed = boundary_witness_owner();
    shadowed.source_text = Some(
        concat!(
            "export const DISCOUNT_THRESHOLD = 100;\n",
            "\n",
            "export function applyDiscount(total: number): number {\n",
            "    if (total > 0) {\n",
            "        const DISCOUNT_THRESHOLD = 50;\n",
            "        if (total >= DISCOUNT_THRESHOLD) {\n",
            "            return total * 0.9;\n",
            "        }\n",
            "    }\n",
            "    return total;\n",
            "}",
        )
        .to_string(),
    );
    let finding = classify_boundary_line_for_owner(
        &shadowed,
        "        if (total >= DISCOUNT_THRESHOLD) {",
        &boundary_100,
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a block-local shadow of the module constant must block the top-level value's witness"
    );

    // Control: the same owner WITHOUT the local shadow — the module-level
    // declaration resolves and the boundary input 100 witnesses.
    let mut control = boundary_witness_owner();
    control.source_text = Some(
        concat!(
            "export const DISCOUNT_THRESHOLD = 100;\n",
            "\n",
            "export function applyDiscount(total: number): number {\n",
            "    if (total >= DISCOUNT_THRESHOLD) {\n",
            "        return total * 0.9;\n",
            "    }\n",
            "    return total;\n",
            "}",
        )
        .to_string(),
    );
    let finding = classify_boundary_line_for_owner(
        &control,
        "    if (total >= DISCOUNT_THRESHOLD) {",
        &boundary_100,
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "without the shadow, the module constant resolves and the boundary input witnesses"
    );

    // Conservative blanket: even a same-name local in a SIBLING function the
    // changed predicate cannot read keeps the whole resolution closed — the
    // scan cannot place the shadow, so it never substitutes the top-level
    // value (fail closed over wrong credit).
    let mut sibling = boundary_witness_owner();
    sibling.source_text = Some(
        concat!(
            "export const DISCOUNT_THRESHOLD = 150;\n",
            "\n",
            "export function helper() {\n",
            "    const DISCOUNT_THRESHOLD = 100;\n",
            "}\n",
            "\n",
            "export function applyDiscount(total: number): number {\n",
            "    if (total >= DISCOUNT_THRESHOLD) {\n",
            "        return total * 0.9;\n",
            "    }\n",
            "    return total;\n",
            "}",
        )
        .to_string(),
    );
    let boundary_150 = [exact_value_test(
        "applyDiscount",
        "applyDiscount(150)",
        "135",
    )];
    let finding = classify_boundary_line_for_owner(
        &sibling,
        "    if (total >= DISCOUNT_THRESHOLD) {",
        &boundary_150,
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a sibling-function same-name declaration fails the whole resolution closed"
    );
    Ok(())
}

// ── #4213 review repair 3 (thread PRRT_kwDOSiSx0c6mUkkO) ────────────────────

/// The observed-local resolver binds the assertion's read, not the sole
/// same-named declaration anywhere in the body: an outer assertion on an
/// imported `result` is never attributed to a nested helper's
/// `const result = applyDiscount(100)`, while an assertion inside that same
/// scope still witnesses through it.
#[test]
fn e4104_nested_local_declaration_does_not_bind_outer_assertion() -> Result<(), String> {
    let owner = boundary_witness_owner();
    // The assertion sits OUTSIDE the helper block, so the helper's nested
    // `const result` does not bind the observed read — fail closed.
    let mut outer = exact_value_test("applyDiscount", "result", "90");
    outer.body_text = concat!(
        "expect(result).toBe(90);\n",
        "function helper() {\n",
        "    const result = applyDiscount(100);\n",
        "    return result;\n",
        "}\n",
        "helper();",
    )
    .to_string();
    outer.assertions[0].line = 1;
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[outer])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "an assertion outside a nested declaration's scope is not attributed to it"
    );
    // Control: the assertion INSIDE the helper block observes the helper's
    // own binding, so the one-hop credit applies unchanged.
    let mut inner = exact_value_test("applyDiscount", "result", "90");
    inner.body_text = concat!(
        "function helper() {\n",
        "    const result = applyDiscount(100);\n",
        "    expect(result).toBe(90);\n",
        "}\n",
        "helper();",
    )
    .to_string();
    inner.assertions[0].line = 3;
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[inner])?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an assertion inside the declaration's own scope still witnesses through the local"
    );
    // Uniqueness control (the finding's import + nested shape): a top-level
    // declaration alongside the nested one stays ambiguous — fail closed.
    let mut ambiguous = exact_value_test("applyDiscount", "result", "90");
    ambiguous.body_text = concat!(
        "const result = otherImport();\n",
        "function helper() {\n",
        "    const result = applyDiscount(100);\n",
        "}\n",
        "expect(result).toBe(90);",
    )
    .to_string();
    ambiguous.assertions[0].line = 5;
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[ambiguous])?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a repeated declaration across scopes keeps the one-hop credit closed"
    );
    Ok(())
}

// ── #4213 review repair 4 (thread PRRT_kwDOSiSx0c6mUnSc) ────────────────────

/// `nullish` must come from the quote-aware normalization, not a raw
/// `contains("??")`: in `total >= 100 && "??"` the only coalesce-looking
/// text is inside a string literal, so the nullish-input witness path stays
/// disarmed and a `null` argument cannot credit the comparison boundary.
#[test]
fn e4104_quoted_nullish_flag_does_not_arm_nullish_witness() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount(null)",
        "90",
    )];
    let finding =
        classify_boundary_line_for_owner(&owner, "  if (total >= 100 && \"??\") {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a `??` inside a string literal is not a nullish boundary: the null argument must not witness"
    );
    Ok(())
}

/// #4117 review of guard 5b (fail-closed branch scan): a parameter
/// reassignment before the branch `return` invalidates the folded branch
/// value, so `branch_return_expressions` must give up (`None`) instead of
/// folding a guessed expression — otherwise the dead-expected guard skips a
/// genuine boundary witness.
#[test]
fn branch_return_expressions_fails_closed_on_intervening_statement() {
    let lines: Vec<&str> = [
        "export function applyDiscount(total: number): number {",
        "    if (total >= 100) {",
        "        total = 90;",
        "        return total * 0.9;",
        "    }",
        "    return total;",
        "}",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        branch_return_expressions(&lines, 1),
        None,
        "a parameter reassignment before the branch return must fail the scan closed"
    );
}

/// The fallthrough path fails closed the same way (#4117 review): a statement
/// before the fall-through `return` (here a reassignment) makes the folded
/// value wrong, so the scan is unattributable.
#[test]
fn branch_return_expressions_fails_closed_before_fallthrough_return() {
    let lines: Vec<&str> = [
        "export function applyDiscount(total: number): number {",
        "    if (total >= 100) {",
        "        return total * 0.9;",
        "    }",
        "    total = total - 5;",
        "    return total;",
        "}",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        branch_return_expressions(&lines, 1),
        None,
        "a statement before the fall-through return must fail the scan closed"
    );
}

/// Control for the fail-closed branch scan: the attributed shapes are
/// unchanged — a plain two-`return` owner body still folds to both branch
/// expressions, so the dead-expected guard keeps its discriminating power.
#[test]
fn branch_return_expressions_single_return_shapes_still_attributed() {
    let lines: Vec<&str> = [
        "export function applyDiscount(total: number): number {",
        "    if (total >= 100) {",
        "        return total * 0.9;",
        "    }",
        "    return total;",
        "}",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        branch_return_expressions(&lines, 1),
        Some(("total * 0.9".to_string(), "total".to_string()))
    );
}

/// #7433: a one-line `if` closes its own body, so the scan must not read the
/// enclosing block's next `return` as the true branch. The real pair here is
/// 1/2; the scan used to answer 2/3.
#[test]
fn branch_return_expressions_refuses_a_one_line_changed_if() {
    let lines: Vec<&str> = [
        "export function f(s: number, admin: boolean): number {",
        "    if (!admin) {",
        "        if (s === 404) { return 1; }",
        "        return 2;",
        "    }",
        "    return 3;",
        "}",
    ]
    .into_iter()
    .collect();
    assert_eq!(branch_return_expressions(&lines, 2), None);
}

/// #7433: a changed `if` inside a nested arrow belongs to that arrow's
/// returns, not the owner's.
#[test]
fn branch_return_expressions_refuses_a_changed_if_in_a_nested_function() {
    for header in [
        "    const pick = (n: number) => {",
        "    const pick = function (n: number) {",
    ] {
        let lines: Vec<&str> = [
            "export function f(s: number): number {",
            header,
            "        if (n === 404) {",
            "            return 1;",
            "        }",
            "        return 2;",
            "    };",
            "    return pick(s);",
            "}",
        ]
        .into_iter()
        .collect();
        assert_eq!(branch_return_expressions(&lines, 2), None, "{header}");
    }
}

/// #10776: a changed `if` inside an object-literal or class method belongs to
/// that method's returns, not the owner's. Method shorthand carries neither
/// `=>` nor `function`, so the signature itself is what marks the body.
#[test]
fn branch_return_expressions_refuses_a_changed_if_in_a_method_shorthand() {
    for header in [
        "    const o = { pick(n: number) {",
        "    const o = { pick(n: number): number {",
        "    const o = { async pick(n: number) {",
        "    const o = { get pick() {",
        "    const o = { *pick(n: number) {",
        "    const o = { pick<T>(n: T) {",
    ] {
        let lines: Vec<&str> = [
            "export function f(s: number): number {",
            header,
            "        if (n === 404) {",
            "            return 1;",
            "        }",
            "        return 2;",
            "    } };",
            "    return o.pick(s);",
            "}",
        ]
        .into_iter()
        .collect();
        assert_eq!(branch_return_expressions(&lines, 2), None, "{header}");
    }
}

/// #10776 controls: a control head (`for`, `while`, `switch`, `catch`) or a
/// call that passes an object is not a method, so the scan still reads the
/// enclosing owner's returns.
#[test]
fn branch_return_expressions_keeps_control_heads_and_object_arguments() {
    for header in [
        "    for (const k of keys) {",
        "    while (go(s)) {",
        "    try {",
        "    } catch (e) {",
        "    run(s, {",
        "    const o = {",
        "    f(s) < limit {",
    ] {
        let lines: Vec<&str> = [
            "export function f(s: number): number {",
            header,
            "        if (s === 404) {",
            "            return 1;",
            "        }",
            "        return 2;",
            "    }",
            "    return 3;",
            "}",
        ]
        .into_iter()
        .collect();
        assert!(branch_return_expressions(&lines, 2).is_some(), "{header}");
    }
}

/// #7433 controls: a multi-line `if` nested in a plain block, an arrow owner,
/// and braces or `=>` inside earlier strings and comments keep the scan.
#[test]
fn branch_return_expressions_keeps_plain_nesting_and_blanked_literals() {
    let nested: Vec<&str> = [
        "export function f(s: number, admin: boolean): number {",
        "    if (!admin) {",
        "        if (s === 404) {",
        "            return 1;",
        "        }",
        "        return 2;",
        "    }",
        "    return 3;",
        "}",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        branch_return_expressions(&nested, 2),
        Some(("1".to_string(), "2".to_string()))
    );
    let arrow_owner: Vec<&str> = [
        "export const f = (s: number): number => {",
        "    if (s === 404) {",
        "        return 1;",
        "    }",
        "    return 2;",
        "};",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        branch_return_expressions(&arrow_owner, 1),
        Some(("1".to_string(), "2".to_string()))
    );
    let multiline_comment: Vec<&str> = [
        "export function f(s: number): number {",
        "    /* a block comment",
        "       over two lines { => */",
        "    const t = `x",
        "y`;",
        "    if (s === 404) {",
        "        return 1;",
        "    }",
        "    return 2;",
        "}",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        branch_return_expressions(&multiline_comment, 5),
        Some(("1".to_string(), "2".to_string()))
    );
    let literals: Vec<&str> = [
        "export function f(s: number): number {",
        "    const label = \"{ => function {\"; // {",
        "    if (s === 404) {",
        "        return 1;",
        "    }",
        "    return 2;",
        "}",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        branch_return_expressions(&literals, 2),
        Some(("1".to_string(), "2".to_string()))
    );
}

/// #7433 / #10776 through the liveness decision: at the boundary input the
/// real pair is 1/2, so pinning `3` is dead. The scan cannot read a one-line
/// changed `if`, and the witness has already credited the pin, so the check
/// withholds (`Some(false)`) rather than leave a dead pin standing.
#[test]
fn expected_side_is_live_withholds_a_one_line_changed_if() {
    let owner = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function f(s: number, admin: boolean): number {\n",
                "    if (!admin) {\n",
                "        if (s === 404) { return 1; }\n",
                "        return 2;\n",
                "    }\n",
                "    return 3;\n",
                "}",
            )
            .to_string(),
        ),
        params: vec!["s".to_string(), "admin".to_string()],
        ..boundary_witness_owner()
    };
    for expected in ["3", "2", "1"] {
        assert_eq!(
            expected_side_is_live(
                &owner,
                "        if (s === 404) { return 1; }",
                "s",
                "404",
                &["404".to_string()],
                expected,
            ),
            Some(false),
            "pin {expected}: an unreadable branch pair cannot show the pin is live"
        );
    }
}

/// #10776: the same holds for a changed `if` inside a nested arrow, whose
/// returns belong to the arrow, not the owner.
#[test]
fn expected_side_is_live_withholds_a_changed_if_in_a_nested_function() {
    let owner = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function f(s: number): number {\n",
                "    const pick = (n: number) => {\n",
                "        if (n === 404) {\n",
                "            return 1;\n",
                "        }\n",
                "        return 2;\n",
                "    };\n",
                "    return pick(s);\n",
                "}",
            )
            .to_string(),
        ),
        params: vec!["s".to_string()],
        ..boundary_witness_owner()
    };
    assert_eq!(
        expected_side_is_live(
            &owner,
            "        if (n === 404) {",
            "n",
            "404",
            &["404".to_string()],
            "1",
        ),
        Some(false)
    );
}

/// #10776 control: a statement without a trailing `;` stays in the text before
/// the next block head, but the call is not that block's signature, so the
/// block is plain and the scan still reads the owner's returns. A decorator on
/// its own line does not hide the method it decorates.
#[test]
fn branch_return_expressions_reads_a_block_after_a_semicolon_less_call() {
    let after_call: Vec<&str> = [
        "export function f(s: number): number {",
        "    log(s)",
        "    while (go(s)) {",
        "        if (s === 404) {",
        "            return 1;",
        "        }",
        "        return 2;",
        "    }",
        "    return 3;",
        "}",
    ]
    .into_iter()
    .collect();
    assert!(branch_return_expressions(&after_call, 3).is_some());
    let decorated: Vec<&str> = [
        "export function f(s: number): number {",
        "    class C {",
        "        @Get()",
        "        pick(n: number) {",
        "            if (n === 404) {",
        "                return 1;",
        "            }",
        "            return 2;",
        "        }",
        "    }",
        "    return new C().pick(s);",
        "}",
    ]
    .into_iter()
    .collect();
    assert_eq!(branch_return_expressions(&decorated, 4), None);
    // A multi-line parameter list and a brace on its own line keep the name.
    for (header, changed) in [
        (
            vec!["        pick(", "            n: number", "        ) {"],
            5,
        ),
        (vec!["        pick(n: number)", "        {"], 4),
    ] {
        let mut lines: Vec<&str> =
            vec!["export function f(s: number): number {", "    const o = {"];
        lines.extend(header);
        lines.extend([
            "            if (n === 404) {",
            "                return 1;",
            "            }",
            "            return 2;",
            "        }",
            "    };",
            "    return o.pick(s);",
            "}",
        ]);
        assert_eq!(
            branch_return_expressions(&lines, changed),
            None,
            "{lines:?}"
        );
    }
}

/// #10776: a changed `if` inside a class method is withheld the same way.
#[test]
fn expected_side_is_live_withholds_a_changed_if_in_a_method_shorthand() {
    let owner = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function f(s: number): number {\n",
                "    const o = {\n",
                "        async pick(n: number): Promise<number> {\n",
                "            if (n === 404) {\n",
                "                return 1;\n",
                "            }\n",
                "            return 2;\n",
                "        },\n",
                "    };\n",
                "    return o.pick(s);\n",
                "}",
            )
            .to_string(),
        ),
        params: vec!["s".to_string()],
        ..boundary_witness_owner()
    };
    assert_eq!(
        expected_side_is_live(
            &owner,
            "            if (n === 404) {",
            "n",
            "404",
            &["404".to_string()],
            "1",
        ),
        Some(false)
    );
}

/// #10776 control: an `} else if` head is not held to the withholding rule.
/// Its pair is read by the scan as before, so a live pin still folds to
/// `Some(true)` and the dead pin to `Some(false)` through the normal path.
#[test]
fn expected_side_is_live_leaves_an_else_if_head_to_the_scan() {
    let owner = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function f(s: number): number {\n",
                "    if (s < 0) {\n",
                "        return -1;\n",
                "    } else if (s === 404) {\n",
                "        return 1;\n",
                "    } else {\n",
                "        return 2;\n",
                "    }\n",
                "}",
            )
            .to_string(),
        ),
        params: vec!["s".to_string()],
        ..boundary_witness_owner()
    };
    assert_eq!(
        expected_side_is_live(
            &owner,
            "    } else if (s === 404) {",
            "s",
            "404",
            &["404".to_string()],
            "1",
        ),
        None,
        "the previous behavior for an else-if head is kept"
    );
}

/// #10776 control: a brace-less one-line `if (c) return 1;` (#10463) never
/// reached the brace scan, so it keeps its previous behavior (`None`).
#[test]
fn expected_side_is_live_leaves_a_braceless_if_alone() {
    let owner = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function f(s: number): number {\n",
                "    if (s >= 404) return 1;\n",
                "    return 2;\n",
                "}",
            )
            .to_string(),
        ),
        params: vec!["s".to_string()],
        ..boundary_witness_owner()
    };
    assert_eq!(
        expected_side_is_live(
            &owner,
            "    if (s >= 404) return 1;",
            "s",
            "404",
            &["404".to_string()],
            "1",
        ),
        None
    );
}

/// #10776 control: a changed ternary is not an `if` statement. It has no
/// branch pair to read, and its credit stands as before (`None`).
#[test]
fn expected_side_is_live_leaves_a_changed_ternary_alone() {
    let owner = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function discount(quantity: number): number {\n",
                "  return quantity > 10 ? 10 : 0;\n",
                "}",
            )
            .to_string(),
        ),
        params: vec!["quantity".to_string()],
        ..boundary_witness_owner()
    };
    assert_eq!(
        expected_side_is_live(
            &owner,
            "  return quantity > 10 ? 10 : 0;",
            "quantity",
            "10",
            &["10".to_string()],
            "10",
        ),
        None
    );
}

/// #7433 review: an ordinary block that shares its opening line with an
/// unrelated arrow expression is not a nested function. Its branch pair
/// (1/2) still folds, so a pin of `3` stays dead (`Some(false)`) and a pin of
/// `2` stays live; refusing the block as a function would hand the dead pin
/// boundary credit.
#[test]
fn expected_side_is_live_keeps_a_block_that_shares_a_line_with_an_arrow() {
    let owner = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function f(s: number, admin: boolean): number {\n",
                "    if (admin) { const next = (n: number) => n + 1;\n",
                "        if (s === 404) {\n",
                "            return 1;\n",
                "        }\n",
                "        return 2;\n",
                "    }\n",
                "    return 3;\n",
                "}",
            )
            .to_string(),
        ),
        params: vec!["s".to_string(), "admin".to_string()],
        ..boundary_witness_owner()
    };
    let live = |expected: &str| {
        expected_side_is_live(
            &owner,
            "        if (s === 404) {",
            "s",
            "404",
            &["404".to_string()],
            expected,
        )
    };
    assert_eq!(live("3"), Some(false), "a dead pin stays withheld");
    assert_eq!(live("2"), Some(true), "the pre-change value stays live");
}

/// #4117 review of the liveness lookup: a duplicated predicate line cannot be
/// attributed through the declared offset (a multiline declarator can shift
/// the offset onto the identical line of a different function), so the check
/// gives up instead of reading the wrong branch pair.
#[test]
fn expected_side_is_live_gives_up_on_duplicated_predicate_line() {
    let owner = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function applyDiscount(total: number): number {\n",
                "    if (total >= 100) {\n",
                "        return total * 0.9;\n",
                "    }\n",
                "    return total;\n",
                "}\n",
                "\n",
                "export function legacyDiscount(total: number): number {\n",
                "    if (total >= 100) {\n",
                "        return 42;\n",
                "    }\n",
                "    return total;\n",
                "}",
            )
            .to_string(),
        ),
        ..boundary_witness_owner()
    };
    assert_eq!(
        expected_side_is_live(
            &owner,
            "  if (total >= 100) {",
            "total",
            "100",
            &["100".to_string()],
            "42",
        ),
        None,
        "two identical predicate lines must not attribute a branch pair"
    );
}

/// Control: with a unique predicate line the liveness fold still resolves —
/// a live expected value is `Some(true)` and a dead one `Some(false)`.
#[test]
fn expected_side_is_live_unique_line_still_folds_liveness() {
    let owner = boundary_witness_owner();
    assert_eq!(
        expected_side_is_live(
            &owner,
            "  if (total >= 100) {",
            "total",
            "100",
            &["100".to_string()],
            "90",
        ),
        Some(true)
    );
    assert_eq!(
        expected_side_is_live(
            &owner,
            "  if (total >= 100) {",
            "total",
            "100",
            &["100".to_string()],
            "999",
        ),
        Some(false)
    );
}

/// Point a `direct_test_with_assertion` test at `src/clamp.ts` so it relates
/// to the `clamp` owner by a direct imported call.
fn retarget_to_clamp(test: &mut TypeScriptTest) {
    test.file = PathBuf::from("tests/clamp.test.ts");
    test.imports_in_file = vec![TypeScriptImport {
        source: "../src/clamp".to_string(),
        imported: Some("clamp".to_string()),
        local: "clamp".to_string(),
        namespace: false,
    }]
    .into();
}

/// A wrong-family dynamic assertion no longer raises the limitation, but it
/// must not change the class: with a pinned literal assertion beside it, the
/// finding keeps the class it had. (The retained-case control above shows a
/// right-family dynamic assertion still raises the limit.)
#[test]
fn wrong_family_dynamic_assertion_with_pinned_literal_keeps_class() -> Result<(), String> {
    let owner = test_owner("clamp", "src/clamp.ts");
    let mut test = direct_test_with_assertion(
        "clamps",
        "clamp",
        "clamp(-5, 0, 10);\nexpect(clamp(-5, 0, 10)).toBe(0);",
        "toBe",
        1,
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    retarget_to_clamp(&mut test);
    test.assertions[0].line = 2;
    test.assertions[0].observed_expression = Some("clamp(-5, 0, 10)".to_string());
    test.assertions[0].expected_value_or_variant = Some("0".to_string());
    test.assertions[0].oracle_confidence = OracleConfidence::High;
    let mut dynamic_wrong_family = test.assertions[0].clone();
    dynamic_wrong_family.matcher = "throwsAsync".to_string();
    dynamic_wrong_family.line = 3;
    dynamic_wrong_family.oracle_kind = OracleKind::BroadError;
    dynamic_wrong_family.oracle_strength = OracleStrength::Weak;
    dynamic_wrong_family.expected_value_or_variant = None;
    dynamic_wrong_family.has_dynamic_matcher_arg = true;
    test.assertions.push(dynamic_wrong_family);
    let finding = classify_change(
        Path::new("src/clamp.ts"),
        2,
        "    if (value < min) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert_evidence_lacks(
        &finding,
        "typescript_limitation: typescript_dynamic_assertion_unresolved",
    );
    // The class is the one the finding had with the limitation: the narrowing
    // changes which limitation is listed, never the exposure class, and the
    // actionability gate stays the evidence-based projection (unchanged).
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{:?}",
        finding.evidence
    );
    Ok(())
}

/// The family condition scopes the dynamic-assertion limitation only: a
/// table-driven test whose only dynamic assertion is wrong-family keeps
/// `typescript_table_case_unresolved` exactly as before.
#[test]
fn table_case_limitation_is_not_narrowed_by_the_family_condition() -> Result<(), String> {
    let owner = test_owner("clamp", "src/clamp.ts");
    let mut test = direct_test_with_assertion(
        "clamps rows",
        "clamp",
        "test.each([[1, 1]])('row', (v, e) => {\n  expect(clamp(v, 0, 10)).toThrow(e);\n});",
        "toThrow",
        1,
        OracleKind::BroadError,
        OracleStrength::Weak,
    );
    retarget_to_clamp(&mut test);
    test.assertions[0].line = 2;
    test.assertions[0].observed_expression = Some("clamp(v, 0, 10)".to_string());
    test.assertions[0].has_dynamic_matcher_arg = true;
    let finding = classify_change(
        Path::new("src/clamp.ts"),
        2,
        "    if (value < min) {",
        &[owner],
        &[test],
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert_evidence_contains(
        &finding,
        "typescript_limitation: typescript_table_case_unresolved",
    );
    assert_evidence_lacks(
        &finding,
        "typescript_limitation: typescript_dynamic_assertion_unresolved",
    );
    Ok(())
}

/// End to end through the parser: an all-literal `toEqual([...])` array
/// removes the dynamic limit, and an array holding an identifier keeps it.
#[test]
fn literal_array_to_equal_removes_the_dynamic_limit_and_identifier_array_keeps_it()
-> Result<(), String> {
    for (source, limited) in [
        ("expect(clamp(-5, 0, 10)).toEqual([0, 1]);", false),
        ("expect(clamp(-5, 0, 10)).toEqual([0, y]);", true),
    ] {
        let allocator = Allocator::default();
        let parse_result = Parser::new(&allocator, source, SourceType::ts()).parse();
        let assertions = collect_expect_assertions_in_statements(
            &parse_result.program.body,
            &SourceText::new(source),
            None,
        );
        let mut test = direct_test_with_assertion(
            "clamps",
            "clamp",
            format!("clamp(-5, 0, 10);\n{source}"),
            "toEqual",
            1,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        retarget_to_clamp(&mut test);
        test.assertions = assertions
            .into_iter()
            .map(|mut assertion| {
                assertion.line = 2;
                assertion
            })
            .collect();
        let finding = classify_change(
            Path::new("src/clamp.ts"),
            2,
            "    if (value < min) {",
            &[test_owner("clamp", "src/clamp.ts")],
            &[test],
            None,
            &ReExportIndex::empty(),
            None,
        )
        .ok_or_else(|| "expected a finding".to_string())?;
        let has = finding
            .evidence
            .iter()
            .any(|line| line == "typescript_limitation: typescript_dynamic_assertion_unresolved");
        assert_eq!(has, limited, "{source}: {:?}", finding.evidence);
    }
    Ok(())
}

/// A pinned empty or zero-like array does not witness a field update (it can
/// match the field's initial state); a nonzero scalar pin still does.
#[test]
fn field_update_pinned_by_zero_like_array_stays_unwitnessed() {
    let owner = TypeScriptOwner {
        name: "record".to_string(),
        file: PathBuf::from("src/stats.ts"),
        start_line: 1,
        end_line: 5,
        owner_kind: OwnerKind::Method,
        class_name: Some("Stats".to_string()),
        arity: Some(1),
        params: vec!["n".to_string()],
        source_text: Some(
            concat!("record(n: number): void {\n", "    this.hits = n;\n", "}",).to_string(),
        ),
        ..test_owner("record", "src/stats.ts")
    };
    let change = FieldUpdateChange {
        field: "hits".to_string(),
        class_name: "Stats".to_string(),
    };
    let witnessed = |expected: &str, matcher: &str| {
        let mut test = direct_test_with_assertion(
            "records",
            "record",
            format!(
                "const stats = new Stats();\nstats.record(3);\nexpect(stats.hits).{matcher}({expected});"
            ),
            matcher,
            1,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        test.assertions[0].line = 3;
        test.assertions[0].observed_expression = Some("stats.hits".to_string());
        test.assertions[0].expected_value_or_variant = Some(expected.to_string());
        let candidate = TypeScriptRelatedCandidate::with_owner_path(
            &test,
            TypeScriptRelationKind::DirectOwnerCall,
            TypeScriptOwnerPathDisposition::TrustedOwnerPath,
        );
        ts_field_update_witnessed(&change, &owner, &[candidate])
    };
    assert!(
        witnessed("3", "toBe"),
        "control: a nonzero scalar pin witnesses"
    );
    for zero in ["[]", "[0]", "[0, 0]", "0"] {
        assert!(!witnessed(zero, "toEqual"), "{zero} must stay unwitnessed");
    }
}

/// An array expectation equals no scalar arm, so it cannot witness a changed
/// ternary arm; the matching scalar pin still does.
#[test]
fn array_expectation_does_not_witness_a_changed_ternary_arm() {
    let owner = TypeScriptOwner {
        name: "pick".to_string(),
        file: PathBuf::from("src/pick.ts"),
        start_line: 1,
        end_line: 3,
        owner_kind: OwnerKind::Function,
        arity: Some(1),
        params: vec!["p".to_string()],
        source_text: Some(
            concat!(
                "export function pick(p: number): number {\n",
                "    return p > 5 ? 3 : 2;\n",
                "}",
            )
            .to_string(),
        ),
        ..test_owner("pick", "src/pick.ts")
    };
    let change = ts_ternary_arm_change(
        &owner,
        "    return p > 5 ? 3 : 2;",
        Some("    return p > 5 ? 1 : 2;"),
    );
    assert!(
        change.is_some(),
        "the one-arm ternary edit must read as a TernaryArmChange"
    );
    let Some(change) = change else {
        return;
    };
    let witnessed = |expected: &str, matcher: &str| {
        let mut test = direct_test_with_assertion(
            "picks",
            "pick",
            format!("expect(pick(7)).{matcher}({expected});"),
            matcher,
            1,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        test.assertions[0].line = 1;
        test.assertions[0].observed_expression = Some("pick(7)".to_string());
        test.assertions[0].expected_value_or_variant = Some(expected.to_string());
        let candidate = TypeScriptRelatedCandidate::with_owner_path(
            &test,
            TypeScriptRelationKind::DirectOwnerCall,
            TypeScriptOwnerPathDisposition::TrustedOwnerPath,
        );
        ts_arm_change_witnessed(
            &change,
            &owner,
            &[candidate],
            &ReExportIndex::empty(),
            None,
            None,
        )
    };
    assert!(
        witnessed("3", "toBe"),
        "control: the new arm value witnesses"
    );
    assert!(!witnessed("[3]", "toEqual"));
    assert!(!witnessed("[]", "toEqual"));
}

/// A pinned literal array is a dead witness against scalar numeric branches.
#[test]
fn expected_side_is_live_treats_an_array_expectation_as_dead_for_scalar_branches() {
    let owner = boundary_witness_owner();
    for expected in ["[90]", "[ 100 ]", "[]"] {
        assert_eq!(
            expected_side_is_live(
                &owner,
                "  if (total >= 100) {",
                "total",
                "100",
                &["100".to_string()],
                expected,
            ),
            Some(false),
            "{expected}"
        );
    }
    // Control: a non-numeric, non-array expectation stays undetermined.
    assert_eq!(
        expected_side_is_live(
            &owner,
            "  if (total >= 100) {",
            "total",
            "100",
            &["100".to_string()],
            "expectedTotal",
        ),
        None
    );
}

/// A test that still pins the pre-change value at the boundary input fails
/// against the changed code, so its expectation tells the two behaviors
/// apart: live. An expectation equal under both behaviors, or neither, is
/// not.
#[test]
fn expected_side_is_live_credits_an_expectation_pinning_the_unchanged_value() {
    let owner = boundary_witness_owner();
    // At 100 the changed `>=` takes the discount (90); the unchanged
    // behavior returned 100.
    for expected in ["90", "100"] {
        assert_eq!(
            expected_side_is_live(
                &owner,
                "  if (total >= 100) {",
                "total",
                "100",
                &["100".to_string()],
                expected,
            ),
            Some(true),
            "{expected}"
        );
    }
    assert_eq!(
        expected_side_is_live(
            &owner,
            "  if (total >= 100) {",
            "total",
            "100",
            &["100".to_string()],
            "95",
        ),
        Some(false),
        "an expectation matching neither behavior stays dead"
    );
    let same_branches = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function applyDiscount(total: number): number {\n",
                "    if (total >= 100) {\n",
                "        return 7;\n",
                "    }\n",
                "    return 7;\n",
                "}",
            )
            .to_string(),
        ),
        ..boundary_witness_owner()
    };
    assert_eq!(
        expected_side_is_live(
            &same_branches,
            "  if (total >= 100) {",
            "total",
            "100",
            &["100".to_string()],
            "7",
        ),
        Some(false),
        "an expectation equal under both behaviors discriminates nothing"
    );
}

/// Signed matcher text (`-1`, `+1`) is a numeric expected value. On the
/// discount boundary it matches neither 90 nor 100, so it is dead rather
/// than an unparsed `None` that would leave the witness standing (#7647).
#[test]
fn expected_side_is_live_treats_signed_numeric_literals_as_numbers() {
    let owner = boundary_witness_owner();
    for expected in ["-1", "+1"] {
        assert_eq!(
            expected_side_is_live(
                &owner,
                "  if (total >= 100) {",
                "total",
                "100",
                &["100".to_string()],
                expected,
            ),
            Some(false),
            "{expected}"
        );
    }
}

/// A changed branch that returns `-1` is live when the matcher pins that
/// same signed literal.
#[test]
fn expected_side_is_live_credits_a_signed_live_expected_value() {
    let owner = TypeScriptOwner {
        name: "polarity".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 6,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: Some(1),
        params: vec!["n".to_string()],
        source_text: Some(
            concat!(
                "export function polarity(n: number): number {\n",
                "    if (n <= 0) {\n",
                "        return -1;\n",
                "    }\n",
                "    return 1;\n",
                "}",
            )
            .to_string(),
        ),
    };
    assert_eq!(
        expected_side_is_live(
            &owner,
            "    if (n <= 0) {",
            "n",
            "0",
            &["0".to_string()],
            "-1",
        ),
        Some(true)
    );
    assert_eq!(
        expected_side_is_live(
            &owner,
            "    if (n <= 0) {",
            "n",
            "0",
            &["0".to_string()],
            "2",
        ),
        Some(false)
    );
}

/// Jest `toBe` uses `Object.is`, so `toBe(-0)` does not pass against a
/// `return 0` branch even though IEEE equality treats the zeros as equal.
#[test]
fn expected_side_is_live_does_not_equate_negative_zero_with_zero() {
    let owner = TypeScriptOwner {
        name: "gate".to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 6,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_member: false,
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        constructor_callback: false,
        module_entries: Vec::new(),
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
        arity: Some(1),
        params: vec!["n".to_string()],
        source_text: Some(
            concat!(
                "export function gate(n: number): number {\n",
                "    if (n <= 0) {\n",
                "        return 0;\n",
                "    }\n",
                "    return 1;\n",
                "}",
            )
            .to_string(),
        ),
    };
    assert_eq!(
        expected_side_is_live(
            &owner,
            "    if (n <= 0) {",
            "n",
            "0",
            &["0".to_string()],
            "-0",
        ),
        Some(false)
    );
    assert_eq!(
        expected_side_is_live(
            &owner,
            "    if (n <= 0) {",
            "n",
            "0",
            &["0".to_string()],
            "0",
        ),
        Some(true)
    );
}

/// #4117 review (fail-closed branch scan, end to end): the test pins the
/// genuine changed value — at input 100 the changed comparison enters the
/// branch, reassigns `total` to `90`, and returns `81`, while the unchanged
/// comparison returns `100`. The branch scan must give up on the reassignment
/// instead of folding `total * 0.9` to a value the reassignment already
/// replaced, which would have skipped this witness as a dead expectation.
#[test]
fn spec_0027_reassigned_parameter_branch_stays_exposed() -> Result<(), String> {
    let owner = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function applyDiscount(total: number): number {\n",
                "    if (total >= 100) {\n",
                "        total = 90;\n",
                "        return total * 0.9;\n",
                "    }\n",
                "    return total;\n",
                "}",
            )
            .to_string(),
        ),
        ..boundary_witness_owner()
    };
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount(100)",
        "81",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a reassigned parameter before the branch return must not let the dead-expected \
         guard skip a genuine witness"
    );
    Ok(())
}

/// #4117 review (uniqueness before offset, end to end): the identical
/// predicate line of a second function makes the declared line offset
/// untrustworthy; the liveness check must give up so the genuine witness
/// stays exposed instead of being skipped as a dead expectation attributed
/// from the wrong function's branches.
#[test]
fn spec_0027_duplicate_predicate_line_keeps_genuine_witness_exposed() -> Result<(), String> {
    let owner = TypeScriptOwner {
        source_text: Some(
            concat!(
                "export function applyDiscount(total: number): number {\n",
                "    if (total >= 100) {\n",
                "        return total * 0.9;\n",
                "    }\n",
                "    return total;\n",
                "}\n",
                "\n",
                "export function legacyDiscount(total: number): number {\n",
                "    if (total >= 100) {\n",
                "        return 42;\n",
                "    }\n",
                "    return total;\n",
                "}",
            )
            .to_string(),
        ),
        ..boundary_witness_owner()
    };
    let tests = [exact_value_test(
        "applyDiscount",
        "applyDiscount(100)",
        "42",
    )];
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a duplicated predicate line must not attribute the wrong branch pair and skip \
         the witness"
    );
    Ok(())
}

/// #4117 review (scope-aware shadow guard): a `const applyDiscount` declared
/// inside a nested block does not shadow the imported-owner call made outside
/// that block — the direct-owner relation and the boundary witness survive.
#[test]
fn spec_0027_nested_block_shadow_does_not_reject_outer_owner_call() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let mut test = exact_value_test("applyDiscount", "applyDiscount(100)", "90");
    test.body_text = concat!(
        "if (warm) {\n",
        "    const applyDiscount = () => 42;\n",
        "}\n",
        "expect(applyDiscount(100)).toBe(90);",
    )
    .to_string();
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a nested-block declaration must not shadow the outer imported-owner call"
    );
    assert!(
        finding
            .related_tests
            .iter()
            .any(|related| related.relation_reason
                == Some(crate::domain::RelationReason::DirectOwnerCall)),
        "the outer call must still credit the direct-owner relation: {:?}",
        finding.related_tests
    );
    Ok(())
}

/// Control for the scope-aware shadow guard: a call INSIDE the block that
/// declares the local still executes the shadow, so the guard must keep
/// rejecting the relation and the boundary witness (over-credit stays closed).
#[test]
fn spec_0027_nested_block_shadow_still_rejects_call_in_scope() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let mut test = exact_value_test("applyDiscount", "applyDiscount(100)", "42");
    test.body_text = concat!(
        "if (warm) {\n",
        "    const applyDiscount = () => 42;\n",
        "    expect(applyDiscount(100)).toBe(42);\n",
        "}",
    )
    .to_string();
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "a call inside the declaring block still executes the shadow"
    );
    assert!(
        finding.related_tests.is_empty(),
        "the shadowed in-block call must not credit owner-call relations: {:?}",
        finding.related_tests
    );
    Ok(())
}

/// #4117 review (TDZ): a `const applyDiscount` declaration binds its WHOLE
/// block, so a same-block call placed BEFORE the declaration still executes
/// the shadow — it can never reach the imported owner (the binding is in the
/// temporal dead zone at that point, so the call throws). Crediting the
/// owner-call relation for it is an over-credit; the guard must reject the
/// relation and the boundary witness fail-closed.
#[test]
fn spec_0027_same_block_call_before_const_declaration_still_shadowed() -> Result<(), String> {
    let owner = boundary_witness_owner();
    let mut test = exact_value_test("applyDiscount", "applyDiscount(100)", "42");
    test.body_text = concat!(
        "const run = () => applyDiscount(100);\n",
        "const applyDiscount = () => 42;\n",
        "expect(run()).toBe(42);",
    )
    .to_string();
    let finding = classify_boundary_line_for_owner(&owner, "  if (total >= 100) {", &[test])?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "a same-block call before the const declaration still executes the shadow (TDZ)"
    );
    assert!(
        finding.related_tests.is_empty(),
        "the pre-declaration same-block call must not credit owner-call relations: {:?}",
        finding.related_tests
    );
    Ok(())
}

// ── F5-9: a test is related to an owner only when it references the owner ────

/// Owners from the F5-9 re-walk shape: `discountedTotal` (tested) and a new
/// `loyaltyPrice` (no test references it) in the same `src/pricing.ts`.
fn f5_9_owners() -> Vec<TypeScriptOwner> {
    vec![
        TypeScriptOwner {
            start_line: 3,
            end_line: 8,
            ..test_owner("discountedTotal", "src/pricing.ts")
        },
        TypeScriptOwner {
            start_line: 10,
            end_line: 15,
            ..test_owner("loyaltyPrice", "src/pricing.ts")
        },
    ]
}

const F5_9_SIBLING_ONLY_TESTS: &str = r#"import { describe, it, expect } from "vitest";
import { discountedTotal } from "../src/pricing";

describe("discountedTotal", () => {
  it("no discount below threshold", () => {
    expect(discountedTotal(5000)).toBe(5000);
  });
  it("discounts far above threshold", () => {
    expect(discountedTotal(20000)).toBe(18000);
  });
});
"#;

fn classify_f5_9_loyalty_line(tests: &[TypeScriptTest]) -> Result<Finding, String> {
    classify_change(
        Path::new("src/pricing.ts"),
        11,
        "  if (years >= 5) {",
        &f5_9_owners(),
        tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a loyaltyPrice finding".to_string())
}

#[test]
fn same_stem_tests_that_only_call_a_sibling_owner_are_not_related() -> Result<(), String> {
    let tests = extract_tests(Path::new("test/pricing.test.ts"), F5_9_SIBLING_ONLY_TESTS);
    assert_eq!(tests.len(), 2, "fixture must parse both sibling tests");
    assert!(
        tests
            .iter()
            .all(|test| test.body_text.contains("discountedTotal(")),
        "both parsed tests must call the sibling owner"
    );

    let finding = classify_f5_9_loyalty_line(&tests)?;

    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.ripr.reach.state, StageState::No);
    assert!(finding.related_tests.is_empty());
    assert_eq!(
        finding.ripr.reach.summary,
        "0 related test(s) found for owner `loyaltyPrice`"
    );
    assert!(
        finding.missing.iter().any(|line| line
            == "No statically linked test call to `loyaltyPrice(` was established; inspect existing test calls and their import/export paths."),
        "no_static_path must name the missing owner reference: {:?}",
        finding.missing
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("related_test_relation:")),
        "no heuristic relation may be disclosed: {:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn same_stem_tests_still_relate_the_sibling_owner_they_call() -> Result<(), String> {
    let tests = extract_tests(Path::new("test/pricing.test.ts"), F5_9_SIBLING_ONLY_TESTS);
    let finding = classify_change(
        Path::new("src/pricing.ts"),
        4,
        "  if (amount >= DISCOUNT_THRESHOLD) {",
        &f5_9_owners(),
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a discountedTotal finding".to_string())?;

    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    assert_eq!(finding.related_tests.len(), 2);
    Ok(())
}

#[test]
fn a_test_that_calls_the_owner_is_related_and_sibling_only_tests_are_not() -> Result<(), String> {
    let source = r#"import { describe, it, expect } from "vitest";
import { discountedTotal, loyaltyPrice } from "../src/pricing";

describe("pricing", () => {
  it("no discount below threshold", () => {
    expect(discountedTotal(5000)).toBe(5000);
  });
  it("loyal customers get five percent off", () => {
    expect(loyaltyPrice(1000, 5)).toBe(950);
  });
});
"#;
    let tests = extract_tests(Path::new("test/pricing.test.ts"), source);
    assert_eq!(tests.len(), 2);

    let finding = classify_f5_9_loyalty_line(&tests)?;

    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    let names: Vec<&str> = finding
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    assert_eq!(names, vec!["pricing loyal customers get five percent off"]);
    Ok(())
}

#[test]
fn a_non_call_reference_keeps_a_weak_heuristic_link() -> Result<(), String> {
    let source = r#"import { expect, it } from "vitest";
import { loyaltyPrice } from "../src/pricing";

it("prices every tier", () => {
  const prices = [1000, 2000].map((amount) => amount);
  expect(prices.map((amount) => amount)).toEqual([1000, 2000]);
  expect(loyaltyPrice).toBeTypeOf("function");
});
"#;
    let tests = extract_tests(Path::new("test/pricing.test.ts"), source);
    assert_eq!(tests.len(), 1);

    let finding = classify_f5_9_loyalty_line(&tests)?;

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.ripr.reach.state, StageState::Weak);
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == "related_test_relation: same_file_proximity (prices every tier)")
    );
    Ok(())
}

#[test]
fn owner_names_in_titles_comments_strings_and_keys_are_not_references() {
    let owner = &f5_9_owners()[1];
    let source = r#"describe("loyaltyPrice", () => {
  it("loyaltyPrice is documented", () => {
    // loyaltyPrice(1000, 5) is covered elsewhere
    /* loyaltyPrice */
    const label = "loyaltyPrice";
    const config = { loyaltyPrice: 5, other: 1 };
    const also = { other: 1, loyaltyPrice: 5 };
    expect(label.length + config.other + also.other).toBe(14);
  });
});
"#;
    let tests = extract_tests(Path::new("test/pricing.test.ts"), source);
    assert_eq!(tests.len(), 1);

    let candidates = related_test_candidates(
        owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );

    assert!(
        candidates.is_empty(),
        "title, describe, comment, string and object-key mentions are not references: {:?}",
        candidates
            .iter()
            .map(|candidate| candidate.relation)
            .collect::<Vec<_>>()
    );
}

#[test]
fn renamed_and_namespace_references_relate_the_owner_but_member_calls_do_not() {
    let owner = &f5_9_owners()[1];
    let renamed = extract_tests(
        Path::new("test/pricing.test.ts"),
        r#"import { loyaltyPrice as lp } from "../src/pricing";
it("tiers", () => {
  const price = lp;
  expect(typeof price).toBe("function");
});
"#,
    );
    let namespace = extract_tests(
        Path::new("test/pricing.test.ts"),
        r#"import * as pricing from "../src/pricing";
it("tiers", () => {
  const price = pricing.loyaltyPrice;
  expect(typeof price).toBe("function");
});
"#,
    );
    let member_call = extract_tests(
        Path::new("test/pricing.test.ts"),
        r#"it("tiers", () => {
  const result = (globalThis as any).pricing?.loyaltyPrice(1000, 5) ?? 950;
  expect(result).toBe(950);
});
"#,
    );
    let shadowed = extract_tests(
        Path::new("test/pricing.test.ts"),
        r#"it("tiers", () => {
  const loyaltyPrice = (amount: number) => amount;
  expect(typeof loyaltyPrice).toBe("function");
});
"#,
    );

    for (label, tests, related) in [
        ("renamed import", &renamed, true),
        ("namespace member", &namespace, true),
        ("object member call", &member_call, false),
        ("locally shadowed", &shadowed, false),
    ] {
        assert_eq!(tests.len(), 1, "{label}: fixture must parse one test");
        let candidates = related_test_candidates(
            owner,
            tests,
            None,
            &ReExportIndex::empty(),
            None,
            &RelationIndex::empty(),
        );
        assert_eq!(
            !candidates.is_empty(),
            related,
            "{label}: unexpected relation set {:?}",
            candidates
                .iter()
                .map(|candidate| candidate.relation)
                .collect::<Vec<_>>()
        );
    }
}

// ── Silent-gap disclosure: unreadable files, test-file parse errors, ────────
// ── and partial test extraction (typescript_test_extraction_partial) ────────
//
// Spec: a workspace file that cannot be read, a changed test file that cannot
// be parsed, or a recognized test file whose registrations the extractor
// silently drops must produce typed limitations (or at least a real
// `skipped_files` count) instead of vanishing with zero disclosure. Without
// this, owners whose only tests live in those files get a confident false
// `no_static_path` and the advice "add a test that calls the changed owner"
// points at tests that already exist.

pub(super) fn ts_analysis_options(root: PathBuf) -> AnalysisOptions {
    AnalysisOptions {
        root,
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    }
}

/// (a) An unreadable CHANGED file must be disclosed with its path and the
/// read failure, and `skipped_files` must report the real count — including
/// unreadable files that are not part of the diff (counted, not disclosed).
#[test]
fn analyze_diff_discloses_unreadable_changed_file_with_real_skipped_count() -> Result<(), String> {
    let root = ts_unique_tempdir("readfail")?;
    ts_write_file(
        &root.join("src/lib.ts"),
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    )?;
    // Invalid UTF-8 CHANGED file: its added lines can never be classified.
    std::fs::write(
        root.join("src/evil.ts"),
        b"export function evil(): number {\n  \xff\xfe\n}\n",
    )
    .map_err(|err| format!("write invalid-utf8 changed file: {err}"))?;
    // Invalid UTF-8 UNCHANGED file: counted in skipped_files, no limitation.
    std::fs::write(
        root.join("src/stale.ts"),
        b"export function stale(): number {\n  \xff\xfe\n}\n",
    )
    .map_err(|err| format!("write invalid-utf8 unchanged file: {err}"))?;

    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed("src/evil.ts")],
    )?;
    assert_eq!(
        result.skipped_files, 2,
        "both unreadable files must be counted in skipped_files"
    );
    let read_limits = result
        .limitations
        .iter()
        .filter(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.starts_with("read failed:"))
        })
        .collect::<Vec<_>>();
    assert_eq!(
        read_limits.len(),
        1,
        "only the CHANGED unreadable file is disclosed, got {:?}",
        result.limitations
    );
    let limitation = read_limits[0];
    assert_eq!(limitation.path.as_deref(), Some("src/evil.ts"));
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("read failed:"),
        "detail must name the read failure, got {detail:?}"
    );
    Ok(())
}

/// A CHANGED test file with a parse error must produce a limitation just like
/// a changed production file — its tests would otherwise vanish from
/// `all_tests` and flip owners to false `no_static_path` with no trace.
#[test]
fn analyze_diff_discloses_changed_test_file_parse_error() -> Result<(), String> {
    let root = ts_unique_tempdir("testparse")?;
    ts_write_file(
        &root.join("src/lib.ts"),
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    )?;
    // Unclosed arrow body → parser error.
    ts_write_file(
        &root.join("tests/lib.test.ts"),
        "test(\"adds\", () => {\n  expect(add(1, 2)).toBe(3);\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed("tests/lib.test.ts")],
    )?;
    assert!(
        result.limitations.iter().any(|limitation| {
            limitation.path.as_deref() == Some("tests/lib.test.ts")
                && limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("parser error"))
        }),
        "expected a parse-error limitation naming the changed test file, got {:?}",
        result.limitations
    );
    Ok(())
}

/// (b) A recognized test file that parses but registers a test with a
/// template-literal title in a body the extractor does not walk (a `while`
/// block) must emit `typescript_test_extraction_partial`.
#[test]
fn analyze_diff_emits_test_extraction_partial_for_template_literal_title() -> Result<(), String> {
    let root = ts_unique_tempdir("tmpltitle")?;
    ts_write_file(
        &root.join("src/calc.ts"),
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/calc.test.ts"),
        "import { add } from '../src/calc';\nwhile (process.env.CI) {\n  it(`adds ${1} and ${2}`, () => {\n    expect(add(1, 2)).toBe(3);\n  });\n}\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines("src/calc.ts", &[(2, "  return a + b;")])],
    )?;
    assert!(
        result.limitations.iter().any(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("typescript_test_extraction_partial"))
        }),
        "expected a typescript_test_extraction_partial limitation, got {:?}",
        result.limitations
    );
    Ok(())
}

/// #11132: a panic on the parse worker (an oxc or AST-consumer failure) is
/// caught on the worker, which then retires, so the caller sees the typed `parse_worker_failed` refusal
/// instead of the thread's death, and the process keeps running.
#[test]
fn parse_worker_panic_is_a_typed_refusal_not_a_process_failure() -> Result<(), String> {
    let outcome = super::parse::parse_on_worker(
        Path::new("src/boom.ts"),
        "export const a = 1;\n",
        |_file, _source, _allocator| -> usize {
            std::panic::resume_unwind(Box::new("injected consumer panic"))
        },
    );
    let Err(reason) = outcome else {
        return Err("a panicking worker must not return Ok".to_string());
    };
    assert!(
        reason.starts_with("static limit parse_worker_failed:"),
        "typed worker-failure reason, got {reason:?}"
    );
    assert!(super::parse::is_worker_failure(&reason));
    // The next parse, on a fresh worker, is unaffected.
    let next = super::parse::parse_on_worker(
        Path::new("src/ok.ts"),
        "export const a = 1;\n",
        |_file, source, _allocator| source.len(),
    );
    assert_eq!(next, Ok(20), "the failure must not poison later parses");
    Ok(())
}

/// #11132: a worker that dies on a CHANGED file is disclosed as a typed
/// `unsupported_syntax` finding plus a language-scope limitation naming the
/// file, never as a clean result and never as an actionable repair signal.
#[test]
fn analyze_diff_contains_a_parse_worker_panic_on_a_changed_file() -> Result<(), String> {
    let root = ts_unique_tempdir("workerpanic-changed")?;
    ts_write_file(
        &root.join("src/calc.ts"),
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    )?;
    let _armed = super::parse::injected_worker_panic::arm(Path::new("src/calc.ts"), 0);

    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root),
        &OraclePolicy::default(),
        &[changed_with_lines("src/calc.ts", &[(2, "  return a + b;")])],
    )?;
    assert!(
        result.limitations.iter().any(|limitation| {
            limitation.path.as_deref() == Some("src/calc.ts")
                && limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("parse_worker_failed"))
        }),
        "expected a parse_worker_failed limitation naming the file, got {:?}",
        result.limitations
    );
    assert!(
        !result.findings.is_empty(),
        "the contained file still reports its limit as a finding"
    );
    for finding in &result.findings {
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::UnsupportedSyntax),
            "{finding:?}"
        );
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line == "actionability_category: unsupported_syntax"),
            "a contained failure is never actionable: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

/// An armed analysis must not affect another concurrent analysis using the
/// same relative file path under a different workspace root.
#[test]
fn parse_worker_injection_is_scoped_to_the_arming_analysis() -> Result<(), String> {
    let armed_root = ts_unique_tempdir("workerpanic-isolation-armed")?;
    let other_root = ts_unique_tempdir("workerpanic-isolation-other")?;
    for root in [&armed_root, &other_root] {
        ts_write_file(
            &root.join("src/isolation.ts"),
            "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
        )?;
    }
    let run = |root: PathBuf| {
        TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root),
            &OraclePolicy::default(),
            &[changed_with_lines(
                "src/isolation.ts",
                &[(2, "  return a + b;")],
            )],
        )
    };
    let armed = super::parse::injected_worker_panic::arm(Path::new("src/isolation.ts"), 0);
    // The other analysis completes while the first analysis's injection remains armed.
    let other = std::thread::spawn(move || run(other_root))
        .join()
        .map_err(|_panic| "other analysis panicked".to_string())??;
    assert!(
        other.limitations.is_empty(),
        "unrelated analysis: {:?}",
        other.limitations
    );
    let failed = run(armed_root)?;
    assert!(
        failed.limitations.iter().any(|limit| {
            limit.path.as_deref() == Some("src/isolation.ts")
                && limit
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("parse_worker_failed"))
        }),
        "armed analysis must disclose worker failure: {:?}",
        failed.limitations
    );
    drop(armed);
    Ok(())
}

/// #11132: a worker failure while extracting an UNCHANGED test file used to
/// serve an empty extraction with no disclosure, so the file's tests vanished
/// from the index and an owner they cover read as a confident false
/// `no_static_path`. It is now the typed partial-extraction limitation.
#[test]
fn analyze_diff_discloses_a_test_extraction_worker_failure() -> Result<(), String> {
    let root = ts_unique_tempdir("workerpanic-extract")?;
    ts_write_file(
        &root.join("src/calc.ts"),
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/calc.test.ts"),
        "import { add } from '../src/calc';\nit('adds', () => {\n  expect(add(1, 2)).toBe(3);\n});\n",
    )?;
    let run = |root: &Path| {
        TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.to_path_buf()),
            &OraclePolicy::default(),
            &[changed_with_lines("src/calc.ts", &[(2, "  return a + b;")])],
        )
    };
    let is_extraction_failure = |limitation: &AnalysisLimitation| {
        limitation.bounded_detail.as_deref().is_some_and(|detail| {
            detail.contains("typescript_test_extraction_partial")
                && detail.contains("test extraction unavailable (parse worker failed)")
        })
    };

    // Control: the same workspace without a worker failure discloses nothing.
    let control = run(&root)?;
    assert!(
        !control.limitations.iter().any(is_extraction_failure),
        "no failure, no disclosure: {:?}",
        control.limitations
    );

    // The control run cached this file's facts and extraction by content, so
    // the armed run changes the bytes to reach the worker again. The first
    // parse of the test file (its per-file facts) succeeds; the dedicated
    // test extraction after it loses its worker.
    ts_write_file(
        &root.join("tests/calc.test.ts"),
        "// uncached bytes\nimport { add } from '../src/calc';\nit('adds', () => {\n  expect(add(1, 2)).toBe(3);\n});\n",
    )?;
    let _armed = super::parse::injected_worker_panic::arm(Path::new("tests/calc.test.ts"), 1);
    let failed = run(&root)?;
    assert!(
        failed.limitations.iter().any(is_extraction_failure),
        "expected the extraction worker failure to be disclosed, got {:?}",
        failed.limitations
    );
    Ok(())
}

/// Several unrelated test files with unindexed shapes collapse into ONE
/// summary limitation carrying the file count, and the recovery names an
/// inspection or rewrite rather than a bare retry.
///
/// #11702: the collapse oracle calls [`super::test_extraction_partial_summary`]
/// with synthetic gaps so it does not spawn ~16 live 256 MiB parse workers.
/// A thin `analyze_diff` still reaches that producer through the adapter,
/// using relative paths the armed-injection tests never share (`src/calc.ts`,
/// `src/isolation.ts`, `tests/calc.test.ts`).
#[test]
fn analyze_diff_collapses_test_extraction_partial_into_one_summary() -> Result<(), String> {
    let gaps: Vec<TypeScriptTestExtractionGap> = (1..=5)
        .map(|index| TypeScriptTestExtractionGap {
            file: PathBuf::from(format!("tests/tmpltitle_many_{index}.test.ts")),
            sample_line: 3,
            shape: "template-literal title",
            snippet: "it(`adds ${1} and ${2}`, () => {".to_string(),
        })
        .collect();
    assert!(
        super::test_extraction_partial_summary(&[])?.is_none(),
        "no gaps, no summary"
    );
    let single = super::test_extraction_partial_summary(&gaps[..1])?
        .ok_or("one gap must keep a per-file limitation")?;
    assert_eq!(single.affected_items, Some(1));
    assert_eq!(
        single.path.as_deref(),
        Some("tests/tmpltitle_many_1.test.ts")
    );
    assert_eq!(single.recovery.kind, AnalysisRecoveryKind::InspectFailure);
    assert_eq!(
        single.bounded_detail.as_deref(),
        Some(
            "typescript_test_extraction_partial: template-literal title at tests/tmpltitle_many_1.test.ts:3"
        )
    );

    let summary = super::test_extraction_partial_summary(&gaps)?
        .ok_or("five gaps must collapse into one summary")?;
    assert_eq!(summary.affected_items, Some(5));
    assert_eq!(summary.path, None);
    assert_eq!(summary.recovery.kind, AnalysisRecoveryKind::InspectFailure);
    assert_eq!(
        summary.bounded_detail.as_deref(),
        Some(
            "typescript_test_extraction_partial: 5 test file(s) register tests the extractor does not index; e.g. template-literal title at tests/tmpltitle_many_1.test.ts:3; template-literal title at tests/tmpltitle_many_2.test.ts:3; template-literal title at tests/tmpltitle_many_3.test.ts:3 (+2 more)"
        )
    );

    let root = ts_unique_tempdir("tmpltitle-many")?;
    ts_write_file(
        &root.join("src/tmpltitle_many_owner.ts"),
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/tmpltitle_many.test.ts"),
        "import { add } from '../src/tmpltitle_many_owner';\nwhile (process.env.CI) {\n  it(`adds ${1} and ${2}`, () => {\n    expect(add(1, 2)).toBe(3);\n  });\n}\n",
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/tmpltitle_many_owner.ts",
            &[(2, "  return a + b;")],
        )],
    )?;
    assert!(
        result.limitations.iter().any(|limitation| {
            limitation.bounded_detail.as_deref().is_some_and(|detail| {
                detail.contains("typescript_test_extraction_partial")
                    && detail.contains("tmpltitle_many")
                    && !detail.contains("src/calc.ts")
                    && !detail.contains("tests/calc.test.ts")
                    && !detail.contains("parse_worker_failed")
            })
        }),
        "unique-path analyze_diff must still disclose extraction-partial: {:?}",
        result.limitations
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #4099 end-to-end: a VALID tagged-template `.each` registration (the table
/// jest itself accepts) parses cleanly, is not extractable by design, and
/// must surface `typescript_test_extraction_partial` through `analyze_diff`
/// — not only at the detector level. (The original #4104 fx13 fixture was
/// malformed JavaScript — a stray `}` before the call, rejected by node
/// itself — so its silence was the parse-error lane, not this disclosure.)
#[test]
fn analyze_diff_discloses_valid_tagged_template_each() -> Result<(), String> {
    let root = ts_unique_tempdir("fx13-repro")?;
    ts_write_file(
        &root.join("src/pricing.ts"),
        "export function tier(amount: number): string {\n  if (amount >= 150) {\n    return 'premium';\n  }\n  return 'standard';\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/tiers.test.ts"),
        "import { expect, test } from 'vitest';\nimport { tier } from '../src/pricing';\n\ntest.each`\n  amount | expected\n  ${100} | ${'standard'}\n  ${150} | ${'premium'}\n`('computes the boundary case', ({ amount, expected }) => {\n  expect(tier(amount)).toBe(expected);\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/pricing.ts",
            &[(2, "  if (amount >= 150) {")],
        )],
    )?;
    assert!(
        result.limitations.iter().any(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("typescript_test_extraction_partial"))
        }),
        "a valid tagged-template .each file must disclose the partial test extraction e2e, got {:?}",
        result.limitations
    );
    Ok(())
}

/// #4261: the test index is workspace-wide, so a diff that classified
/// nothing against it must not be reported partial by an unrelated test
/// shape. Same unextractable file as above; only the changed path differs.
/// A Rust-only diff, a TS test-file-only diff and an import-only TS change
/// stay complete, while the owner change above still discloses.
#[test]
fn analyze_diff_withholds_extraction_partial_when_no_typescript_owner_changed() -> Result<(), String>
{
    let root = ts_unique_tempdir("extract-scope")?;
    ts_write_file(
        &root.join("src/pricing.ts"),
        "export function tier(amount: number): string {\n  if (amount >= 150) {\n    return 'premium';\n  }\n  return 'standard';\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/tiers.test.ts"),
        "import { expect, test } from 'vitest';\nimport { tier } from '../src/pricing';\n\ntest.each`\n  amount | expected\n  ${100} | ${'standard'}\n  ${150} | ${'premium'}\n`('computes the boundary case', ({ amount, expected }) => {\n  expect(tier(amount)).toBe(expected);\n});\n",
    )?;
    ts_write_file(
        &root.join("src/lib.rs"),
        "pub fn tier(amount: u32) -> bool {\n    amount >= 150\n}\n",
    )?;
    ts_write_file(
        &root.join("src/index.ts"),
        "import { tier } from './pricing';\n\nexport { tier };\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let discloses = |changed_file: ChangedFile| -> Result<bool, String> {
        let result = adapter.analyze_diff(&options, &OraclePolicy::default(), &[changed_file])?;
        Ok(result.limitations.iter().any(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("typescript_test_extraction_partial"))
        }))
    };
    assert!(
        discloses(changed_with_lines(
            "src/pricing.ts",
            &[(2, "  if (amount >= 150) {")]
        ))?,
        "a changed TS owner must still disclose the partial test index"
    );
    assert!(
        !discloses(changed_with_lines(
            "src/lib.rs",
            &[(2, "    amount >= 150")]
        ))?,
        "a Rust-only diff never consulted the TS test index"
    );
    assert!(
        !discloses(changed_with_lines(
            "tests/tiers.test.ts",
            &[(9, "  expect(tier(amount)).toBe(expected);")]
        ))?,
        "a TS test-file-only diff classifies no owner against the index"
    );
    assert!(
        !discloses(changed_with_lines(
            "src/index.ts",
            &[(1, "import { tier } from './pricing';")]
        ))?,
        "an import-only TS change classifies nothing against the index"
    );
    Ok(())
}

/// #10436: a dropped registration in a test file that cannot reach the changed
/// code does not make the analysis partial; one that can (directly, through a
/// helper, or through a barrel) still does, and so does any file whose loading
/// the import scan cannot follow.
#[test]
fn analyze_diff_scopes_extraction_partial_to_test_files_that_reach_the_diff() -> Result<(), String>
{
    let root = ts_unique_tempdir("extract-reach")?;
    ts_write_file(
        &root.join("src/pricing.ts"),
        "export function tier(amount: number): string {\n  if (amount >= 150) {\n    return 'premium';\n  }\n  return 'standard';\n}\n",
    )?;
    ts_write_file(
        &root.join("src/other.ts"),
        "export function other(): number {\n  return 1;\n}\n",
    )?;
    ts_write_file(
        &root.join("src/index.ts"),
        "export * from './pricing';\nexport * from './other';\n",
    )?;
    let dropped = "for (let n = 0; n < count; n++) {\n  it(`adds ${n}`, () => {\n    expect(n).toBe(n);\n  });\n}\n";
    // Reaches only `other.ts`.
    ts_write_file(
        &root.join("tests/unrelated.test.ts"),
        &format!("import {{ other }} from '../src/other';\n{dropped}"),
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let diff = [changed_with_lines(
        "src/pricing.ts",
        &[(2, "  if (amount >= 150) {")],
    )];
    let partial_files = |root: &Path| -> Result<Option<_>, String> {
        let result = adapter.analyze_diff(
            &ts_analysis_options(root.to_path_buf()),
            &OraclePolicy::default(),
            &diff,
        )?;
        Ok(result
            .limitations
            .iter()
            .find(|limitation| {
                limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("typescript_test_extraction_partial"))
            })
            .and_then(|limitation| limitation.affected_items))
    };
    let _ = &options;
    assert_eq!(
        partial_files(&root)?,
        None,
        "a gap file that cannot reach the changed file must not mark the analysis partial"
    );
    // Reaches the changed file through a barrel and a helper.
    ts_write_file(
        &root.join("tests/helper.ts"),
        "export { tier } from '../src';\n",
    )?;
    ts_write_file(
        &root.join("tests/related.test.ts"),
        &format!("import {{ tier }} from './helper';\n{dropped}"),
    )?;
    assert_eq!(
        partial_files(&root)?,
        Some(1),
        "only the gap file that reaches the diff is disclosed"
    );
    // A computed import cannot be followed, so it keeps the disclosure.
    ts_write_file(
        &root.join("tests/related.test.ts"),
        "import { x } from './other-helper';\n",
    )?;
    ts_write_file(
        &root.join("tests/computed.test.ts"),
        &format!("const m = await import(process.env.MOD);\n{dropped}"),
    )?;
    assert_eq!(partial_files(&root)?, Some(1));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// (c) Negative control: a normal, fully extracted test file (plain titles,
/// describe nesting, array-form `.each`) must NOT emit the new limitation.
#[test]
fn analyze_diff_no_extraction_partial_for_fully_extracted_test_file() -> Result<(), String> {
    let root = ts_unique_tempdir("full-extract")?;
    ts_write_file(
        &root.join("src/calc.ts"),
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/calc.test.ts"),
        "import { add } from '../src/calc';\n\
         describe(\"add\", () => {\n\
         \x20 it(\"adds two numbers\", () => {\n\
         \x20   expect(add(1, 2)).toBe(3);\n\
         \x20 });\n\
         \x20 test.each([[1, 2, 3]])(\"row %#\", (row) => {\n\
         \x20   expect(add(row[0], row[1])).toBe(row[2]);\n\
         \x20 });\n\
         });\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed("src/calc.ts")],
    )?;
    assert!(
        !result.limitations.iter().any(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("typescript_test_extraction_partial"))
        }),
        "fully extracted test file must NOT emit typescript_test_extraction_partial, got {:?}",
        result.limitations
    );
    Ok(())
}

/// Detector unit shape: tagged-template `.each` in callee position is flagged.
#[test]
fn detect_partial_flags_tagged_template_each() -> Result<(), String> {
    let file = Path::new("tests/table.test.ts");
    let source =
        "test.each`\n a | b\n 1 | 2\n`('row %#', ({ a, b }) => {\n  expect(a).toBe(b);\n});\n";
    let extracted = extract_tests(file, source);
    assert!(
        extracted.is_empty(),
        "tagged-template .each is not extractable by design, got {extracted:?}"
    );
    let gap = detect_partial_test_extraction(file, source, &extracted)
        .ok_or_else(|| "tagged-template .each must be disclosed".to_string())?;
    assert_eq!(gap.shape, "tagged-template .each");
    assert_eq!(gap.sample_line, 1);
    Ok(())
}

/// Detector unit shape: `it(...)` generated inside a `while` loop body (the
/// extractor walks `for` loops and `.forEach` callbacks only) is flagged.
#[test]
fn detect_partial_flags_test_registered_in_while_loop() -> Result<(), String> {
    let file = Path::new("tests/loop.test.ts");
    let source = "let n = 0;\nwhile (n < 2) {\n  it(\"case \" + n, () => {\n    expect(n).toBe(1);\n  });\n  n++;\n}\n";
    let extracted = extract_tests(file, source);
    assert!(
        extracted.is_empty(),
        "while-loop tests are not extracted, got {extracted:?}"
    );
    let gap = detect_partial_test_extraction(file, source, &extracted)
        .ok_or_else(|| "loop-generated test must be disclosed".to_string())?;
    assert_eq!(gap.shape, "test/it call in loop/callback/nested body");
    assert_eq!(gap.sample_line, 3);
    Ok(())
}

/// Detector unit shape: a template-literal `it(`/`test(` title in a body the
/// extractor does not walk (a helper function) is flagged with that shape.
#[test]
fn detect_partial_flags_template_literal_title() -> Result<(), String> {
    let file = Path::new("tests/tmpl.test.ts");
    let source =
        "function register() {\n  it(`adds ${1}`, () => {\n    expect(1 + 1).toBe(2);\n  });\n}\n";
    let extracted = extract_tests(file, source);
    assert!(
        extracted.is_empty(),
        "a helper function body is not walked, got {extracted:?}"
    );
    let gap = detect_partial_test_extraction(file, source, &extracted)
        .ok_or_else(|| "template-literal title must be disclosed".to_string())?;
    assert_eq!(gap.shape, "template-literal title");
    assert_eq!(gap.sample_line, 2);
    Ok(())
}

/// Detector negative control: a fully extracted file reports no gap.
#[test]
fn detect_partial_none_when_every_test_extracted() {
    let file = Path::new("tests/plain.test.ts");
    let source = "describe(\"suite\", () => {\n  it(\"works\", () => {\n    expect(1).toBe(1);\n  });\n  test.each([[1]])(\"row %#\", (n) => {\n    expect(n).toBe(1);\n  });\n});\n";
    let extracted = extract_tests(file, source);
    assert_eq!(extracted.len(), 2, "both registrations extract");
    assert!(
        detect_partial_test_extraction(file, source, &extracted).is_none(),
        "fully extracted file must not report a partial-extraction gap"
    );
}

/// Review on #10224: type-only parameter lists (`type F = (test: T) => void`,
/// interface method signatures, `declare function`) never create runtime
/// bindings, so their identifiers must not shadow the runner in the enclosing
/// scope. A skipped suite still resolves dormant and reports no gap.
#[test]
fn detect_partial_none_when_type_only_parameters_name_the_runner() {
    let file = Path::new("tests/shadow.test.ts");
    let source = "type Handler = (test: unknown) => void;\ninterface Suite {\n  run(describe: string): void;\n}\ndeclare function setup(test: unknown): void;\ndescribe.skip('legacy', () => {\n  test('works', () => {\n    expect(1).toBe(1);\n  });\n});\n";
    let extracted = extract_tests(file, source);
    assert!(
        detect_partial_test_extraction(file, source, &extracted).is_none(),
        "a skipped suite shadowed only by type-only parameters must stay silent, got {extracted:?}"
    );
}

// ── #4104-A: owner-extraction gap disclosure ─────────────────────────────────

fn changed_with_lines(path: &str, lines: &[(usize, &str)]) -> ChangedFile {
    ChangedFile {
        path: PathBuf::from(path),
        added_lines: lines
            .iter()
            .map(|(line, text)| crate::analysis::diff::ChangedLine {
                line: *line,
                text: (*text).to_string(),
                new_side_line: *line,
            })
            .collect(),
        removed_lines: Vec::new(),
    }
}

/// Shared runner: analyze a fixture whose changed line sits inside an
/// unsupported owner shape and require the typed
/// `typescript_owner_extraction_partial` limitation naming the shape.
fn assert_owner_extraction_gap_disclosed(
    label: &str,
    src_path: &str,
    src: &str,
    added_line: (usize, &str),
    expected_shape: &str,
) -> Result<(), String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join(src_path), src)?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(src_path, &[added_line])],
    )?;
    let disclosed = result.limitations.iter().any(|limitation| {
        limitation.bounded_detail.as_deref().is_some_and(|detail| {
            detail.contains("typescript_owner_extraction_partial")
                && detail.contains(expected_shape)
        })
    });
    assert!(
        disclosed,
        "expected typescript_owner_extraction_partial ({expected_shape}) limitation, got {limitation_result:?}",
        limitation_result = result.limitations
    );
    Ok(())
}

#[test]
fn owner_extraction_gap_discloses_arrow_function_class_field() -> Result<(), String> {
    assert_owner_extraction_gap_disclosed(
        "owner-gap-arrow",
        "src/checkout.ts",
        "export class Checkout {\n  applyDiscount = (amount: number): number => {\n    if (amount >= 100) {\n      return amount * 0.9;\n    }\n    return amount;\n  };\n}\n",
        (3, "    if (amount >= 100) {"),
        "arrow-function class field",
    )
}

#[test]
fn owner_extraction_gap_discloses_string_literal_method_key() -> Result<(), String> {
    assert_owner_extraction_gap_disclosed(
        "owner-gap-string-key",
        "src/ledger.ts",
        "export class Ledger {\n  'adjust'(amount: number): number {\n    if (amount >= 50) {\n      return amount - 5;\n    }\n    return amount;\n  }\n}\n",
        (3, "    if (amount >= 50) {"),
        "class method with unsupported key",
    )
}

/// #10440: a changed line inside a `#private` method used to read as a partial
/// extraction with no finding. It is now an owner, and because no test can
/// name it the finding is `static_unknown`, never the confident
/// `no_static_path` and never credited through a public caller's assertion.
#[test]
fn changed_private_method_is_an_unknown_finding_not_partial_silence() -> Result<(), String> {
    let src = "export class Ledger {\n  #adjust(amount: number): number {\n    if (amount >= 50) {\n      return amount - 5;\n    }\n    return amount;\n  }\n\n  entry(amount: number): number {\n    return this.#adjust(amount);\n  }\n}\n";
    let test = "import { Ledger } from '../src/ledger';\n\ntest('entry adjusts large amounts', () => {\n  expect(new Ledger().entry(60)).toBe(55);\n});\n";
    for (label, with_test) in [
        ("private-no-test", false),
        ("private-public-caller-test", true),
    ] {
        let root = ts_unique_tempdir(label)?;
        ts_write_file(&root.join("src/ledger.ts"), src)?;
        if with_test {
            ts_write_file(&root.join("tests/ledger.test.ts"), test)?;
        }
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root),
            &OraclePolicy::default(),
            &[changed_with_lines(
                "src/ledger.ts",
                &[(3, "    if (amount >= 50) {")],
            )],
        )?;
        assert_eq!(result.findings.len(), 1, "{label}: {:?}", result.findings);
        let finding = &result.findings[0];
        assert!(
            matches!(finding.class, ExposureClass::StaticUnknown),
            "{label}: {:?}",
            finding.class
        );
        let joined = finding.evidence.join("\n");
        assert!(joined.contains("owner: #adjust"), "{label}: {joined}");
        assert!(
            !result.limitations.iter().any(|limitation| limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("typescript_owner_extraction_partial"))),
            "{label}: {:?}",
            result.limitations
        );
        assert_eq!(
            finding.stop_reasons,
            vec![StopReason::TransitiveReachUnresolved],
            "{label}: a private owner's unknown is unmodeled reach, not an unresolved callback"
        );
        let summary = finding.ripr.reveal.discriminate.summary.as_str();
        assert!(
            summary.contains("`#private` class member"),
            "{label}: {summary}"
        );
    }
    Ok(())
}

/// Control for the private-member arm: a public method of the same class and
/// the same shape keeps its ordinary verdict.
#[test]
fn changed_public_method_keeps_its_ordinary_verdict_beside_a_private_one() -> Result<(), String> {
    let src = "export class Ledger {\n  adjust(amount: number): number {\n    if (amount >= 50) {\n      return amount - 5;\n    }\n    return amount;\n  }\n}\n";
    let root = ts_unique_tempdir("public-method-control")?;
    ts_write_file(&root.join("src/ledger.ts"), src)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/ledger.ts",
            &[(3, "    if (amount >= 50) {")],
        )],
    )?;
    assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
    assert!(
        matches!(result.findings[0].class, ExposureClass::NoStaticPath),
        "{:?}",
        result.findings[0].class
    );
    Ok(())
}

#[test]
fn owner_extraction_gap_discloses_enum_member_change() -> Result<(), String> {
    assert_owner_extraction_gap_disclosed(
        "owner-gap-enum",
        "src/plans.ts",
        "export enum PlanRate {\n  Basic = 8,\n  Premium = 18,\n}\n",
        (2, "  Basic = 8,"),
        "enum declaration",
    )
}

/// #9436: the file-level disclosure is not enough. The changed enum member
/// earns its own limited finding, so the edit does not read as silence; an
/// ambient `declare enum` is type-only and a neighbouring unchanged member
/// stays unprobed.
#[test]
fn changed_enum_member_is_a_limited_finding_not_silence() -> Result<(), String> {
    let run = |label: &str, src: &str, line: (usize, &str)| -> Result<Vec<Finding>, String> {
        let root = ts_unique_tempdir(label)?;
        ts_write_file(&root.join("src/level.ts"), src)?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root),
            &OraclePolicy::default(),
            &[changed_with_lines("src/level.ts", &[line])],
        )?;
        Ok(result.findings)
    };
    let findings = run(
        "enum-member-finding",
        "export enum Level {\n  Low = 1,\n  High = 3,\n}\n",
        (3, "  High = 3,"),
    )?;
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(matches!(findings[0].class, ExposureClass::StaticUnknown));
    assert_eq!(findings[0].probe.location.line, 3);
    let joined = findings[0].evidence.join("\n");
    assert!(
        joined.contains("static_limit typescript_owner_extraction_partial: enum member"),
        "{joined}"
    );
    assert!(
        joined.contains("actionability_category: owner_shape_unextracted"),
        "{joined}"
    );

    // Controls: the closing brace and the enum header are not members, and a
    // `declare enum` has no runtime behavior to probe.
    let brace = run(
        "enum-brace-line",
        "export enum Level {\n  Low = 1,\n  High = 3,\n}\n",
        (4, "}"),
    )?;
    assert!(brace.is_empty(), "{brace:?}");
    let ambient = run(
        "enum-ambient",
        "export declare enum Level {\n  Low = 1,\n  High = 3,\n}\n",
        (3, "  High = 3,"),
    )?;
    assert!(ambient.is_empty(), "{ambient:?}");

    // Identical member text in two enums must not collapse into one probe id.
    let root = ts_unique_tempdir("enum-member-twin")?;
    ts_write_file(
        &root.join("src/level.ts"),
        "export enum A {\n  None = 0,\n}\nexport enum B {\n  None = 0,\n}\n",
    )?;
    let twin = TypeScriptAdapter
        .analyze_diff(
            &ts_analysis_options(root),
            &OraclePolicy::default(),
            &[changed_with_lines(
                "src/level.ts",
                &[(2, "  None = 0,"), (5, "  None = 0,")],
            )],
        )?
        .findings;
    assert_eq!(twin.len(), 2, "{twin:?}");
    assert_ne!(twin[0].probe.id, twin[1].probe.id);

    // The id follows the member, not its line: a comment above the enum
    // shifts the line and must not change the id.
    let shifted_root = ts_unique_tempdir("enum-member-shifted")?;
    ts_write_file(
        &shifted_root.join("src/level.ts"),
        "// note\nexport enum A {\n  None = 0,\n}\nexport enum B {\n  None = 0,\n}\n",
    )?;
    let shifted = TypeScriptAdapter
        .analyze_diff(
            &ts_analysis_options(shifted_root),
            &OraclePolicy::default(),
            &[changed_with_lines(
                "src/level.ts",
                &[(3, "  None = 0,"), (6, "  None = 0,")],
            )],
        )?
        .findings;
    assert_eq!(shifted.len(), 2, "{shifted:?}");
    assert_eq!(twin[0].probe.id, shifted[0].probe.id);
    assert_eq!(twin[1].probe.id, shifted[1].probe.id);
    Ok(())
}

/// #18443 gives a directly exported namespace function its own qualified owner.
#[test]
fn owner_extraction_gap_excludes_exported_namespace_function() -> Result<(), String> {
    let root = ts_unique_tempdir("owner-exported-namespace")?;
    let path = "src/geometry.ts";
    ts_write_file(
        &root.join(path),
        "export namespace Pricing {\n  export function tax(amount: number): number {\n    if (amount >= 200) {\n      return amount * 0.3;\n    }\n    return 0;\n  }\n}\n",
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            path,
            &[(4, "      return amount * 0.3;")],
        )],
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    assert!(result.findings.iter().any(|finding| {
        finding.probe.location.line == 4
            && finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::Pricing.tax"))
    }));
    assert!(!result.limitations.iter().any(|limitation| {
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("typescript_owner_extraction_partial"))
    }));
    Ok(())
}

/// #4104-A still discloses private members, even alongside a supported export.
#[test]
fn owner_extraction_gap_discloses_namespace_function() -> Result<(), String> {
    assert_owner_extraction_gap_disclosed(
        "owner-gap-namespace",
        "src/geometry.ts",
        "export namespace Pricing {\n  function tax(amount: number): number {\n    if (amount >= 200) {\n      return amount * 0.3;\n    }\n    return 0;\n  }\n  export function publicRate() { return 1; }\n}\n",
        (4, "      return amount * 0.3;"),
        "module/namespace declaration",
    )
}

/// #17563: a module-scope loop that builds a lookup table belongs to no
/// owner; its changed line is disclosed instead of a silent complete zero.
#[test]
fn owner_extraction_gap_discloses_module_scope_loop() -> Result<(), String> {
    assert_owner_extraction_gap_disclosed(
        "owner-gap-module-loop",
        "src/obs.js",
        "'use strict'\nconst ALLOWED = new Uint8Array(256)\nfor (let i = 0x80; i < 0xff; i++) ALLOWED[i] = 1\n\nfunction isObsText (ch) {\n  return ALLOWED[ch.charCodeAt(0)] === 1\n}\nmodule.exports.isObsText = isObsText\n",
        (3, "for (let i = 0x80; i < 0xff; i++) ALLOWED[i] = 1"),
        "module-scope loop or branch",
    )
}

/// #17563: the lines of a module-scope branch that a function or class spans
/// are left to the owner extractor; every other line of the statement is
/// disclosed as a loop-or-branch gap (#17723 review).
#[test]
fn module_scope_branch_holding_a_function_discloses_only_its_other_lines() {
    let facts = |source: &str| {
        let allocator = oxc_allocator::Allocator::default();
        let ret =
            oxc_parser::Parser::new(&allocator, source, source_type_for(Path::new("src/a.js")))
                .parse();
        let mut shapes = Vec::new();
        super::owners::collect_gap_shapes_for_test(&ret.program.body, source, &mut shapes);
        shapes
            .iter()
            .map(|shape| {
                assert_eq!(shape.shape, "module-scope loop or branch");
                shape.lines
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        facts("if (process.env.X) {\n  globalThis.y = 1\n}\nwhile (false) {}\n"),
        [(1, 3), (4, 4)]
    );
    // The function's own line is left to its owner; the branch around it
    // is disclosed.
    assert_eq!(
        facts("if (process.env.X) {\n  exports.f = function f() { return 1 }\n}\n"),
        [(1, 1), (3, 3)]
    );
    assert_eq!(
        facts("try {\n  module.exports = () => 1\n} catch {}\n"),
        [(1, 1), (3, 3)]
    );
    // #17723 review: a changed table write beside an arrow on the next line
    // is owned by nothing, so its line is disclosed.
    assert_eq!(
        facts("if (enabled) {\n  TABLE[0] = 2;\n  callbacks.push(() => 0);\n}\n"),
        [(1, 2), (4, 4)]
    );
    // A multi-line function keeps all of its lines.
    assert_eq!(
        facts(
            "for (const k of keys) {\n  handlers[k] = function () {\n    return k;\n  };\n  seen += 1;\n}\n"
        ),
        [(1, 1), (5, 6)]
    );
    assert!(facts("const a = 1\nmodule.exports = { a }\n").is_empty());
}

#[test]
fn owner_extraction_gap_discloses_accessor_auto_accessor() -> Result<(), String> {
    assert_owner_extraction_gap_disclosed(
        "owner-gap-accessor",
        "src/gauge.ts",
        "export class Gauge {\n  accessor level = 2;\n}\n",
        (2, "  accessor level = 2;"),
        "accessor auto-accessor",
    )
}

#[test]
fn owner_extraction_gap_discloses_static_block() -> Result<(), String> {
    assert_owner_extraction_gap_disclosed(
        "owner-gap-static-block",
        "src/registry.ts",
        "export class Registry {\n  static defaults = new Map<string, number>();\n\n  static {\n    Registry.defaults.set(\"standard\", 8);\n  }\n\n  rate(key: string): number {\n    return Registry.defaults.get(key) ?? 0;\n  }\n}\n",
        (5, "    Registry.defaults.set(\"standard\", 8);"),
        "class static block",
    )
}

#[test]
fn owner_extraction_gap_discloses_member_assigned_function() -> Result<(), String> {
    // express `lib/response.js` shape (#4754).
    assert_owner_extraction_gap_disclosed(
        "owner-gap-member-fn",
        "lib/response.js",
        "var res = Object.create(null);\nmodule.exports = res;\n\nres.send = function send(body) {\n  if (body >= 1) {\n    return 1;\n  }\n  return 0;\n};\n",
        (5, "  if (body >= 1) {"),
        "member-assigned function",
    )?;
    assert_owner_extraction_gap_disclosed(
        "owner-gap-prototype-fn",
        "lib/ledger.js",
        "function Ledger() {}\nLedger.prototype.adjust = (amount) => {\n  return amount - 5;\n};\n",
        (3, "  return amount - 5;"),
        "member-assigned function",
    )
}

#[test]
fn owner_extraction_gap_discloses_chained_member_assigned_function() -> Result<(), String> {
    // express `lib/response.js` `res.set = res.header = function header()`
    // shape (#17148): the chain's right side is an assignment, not the
    // function, and no extractor owns the function at its end.
    assert_owner_extraction_gap_disclosed(
        "owner-gap-chained-member-fn",
        "lib/res.js",
        "var res = Object.create(null);\nres.set =\nres.header = function header(field, val) {\n  if (val === undefined) { return field; }\n  return field + ':' + val;\n};\nmodule.exports = res;\n",
        (4, "  if (val === undefined) { return field; }"),
        "member-assigned function",
    )?;
    // A chain through CommonJS export targets yields no export owner either
    // (`owners_from_commonjs_export` reads only the statement's right side).
    assert_owner_extraction_gap_disclosed(
        "owner-gap-chained-export-fn",
        "lib/rate.js",
        "exports.rate = exports.price = (amount) => {\n  return amount * 2;\n};\n",
        (2, "  return amount * 2;"),
        "member-assigned function",
    )
}

#[test]
fn owner_extraction_gap_discloses_function_inside_top_level_call() -> Result<(), String> {
    // lodash `;(function() { ... }.call(this))` shape (#4754).
    assert_owner_extraction_gap_disclosed(
        "owner-gap-iife-call",
        "lodash.js",
        ";(function() {\n  function clamp(n) {\n    return n > 9 ? 9 : n;\n  }\n  this.clamp = clamp;\n}.call(this));\n",
        (3, "    return n > 9 ? 9 : n;"),
        "function inside a top-level call",
    )?;
    assert_owner_extraction_gap_disclosed(
        "owner-gap-umd-define",
        "src/umd.js",
        "define([\"dep\"], function (dep) {\n  return dep.rate * 2;\n});\n",
        (2, "  return dep.rate * 2;"),
        "function inside a top-level call",
    )
}

#[test]
fn no_owner_extraction_gap_for_commonjs_exports_or_plain_expression_statements()
-> Result<(), String> {
    // CommonJS export targets are export shapes (#4545), and statements that
    // hold no changed function body are not owner gaps.
    for (label, src, added) in [
        (
            "owner-gap-neg-exports",
            "exports.rate = function (amount) {\n  return amount * 2;\n};\n",
            (2, "  return amount * 2;"),
        ),
        (
            "owner-gap-neg-module-exports",
            "module.exports = function rate(amount) {\n  return amount * 2;\n};\n",
            (2, "  return amount * 2;"),
        ),
        (
            "owner-gap-neg-plain",
            "var config = {};\nconfig.rate = 3;\ninit(config);\n",
            (2, "config.rate = 3;"),
        ),
        (
            "owner-gap-neg-chained-value",
            "var res = {};\nres.limit = res.max = 3;\n",
            (2, "res.limit = res.max = 3;"),
        ),
        (
            "owner-gap-neg-chained-reference",
            "var res = {};\nres.set = res.header = header;\n",
            (2, "res.set = res.header = header;"),
        ),
    ] {
        let root = ts_unique_tempdir(label)?;
        ts_write_file(&root.join("lib/rate.js"), src)?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[changed_with_lines("lib/rate.js", &[added])],
        )?;
        assert!(
            !result.limitations.iter().any(|limitation| {
                limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("typescript_owner_extraction_partial"))
            }),
            "{label}: unexpected typescript_owner_extraction_partial, got {:?}",
            result.limitations
        );
    }
    Ok(())
}

#[test]
fn no_owner_extraction_gap_for_supported_owner_shape() -> Result<(), String> {
    let root = ts_unique_tempdir("owner-gap-negative")?;
    ts_write_file(
        &root.join("src/calc.ts"),
        "export function calc(amount: number): number {\n  if (amount >= 6) {\n    return amount * 2;\n  }\n  return amount;\n}\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/calc.ts",
            &[(2, "  if (amount >= 6) {")],
        )],
    )?;
    assert!(
        !result.limitations.iter().any(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("typescript_owner_extraction_partial"))
        }),
        "supported owner shapes must not emit typescript_owner_extraction_partial, got {:?}",
        result.limitations
    );
    Ok(())
}

// ── #4104-B: relation fixes ───────────────────────────────────────────────────

/// Getter owner: a property READ on a constructed receiver runs the getter
/// body, so `expect(cart.total).toBe(80)` must credit the relation.
#[test]
fn getter_property_read_on_constructed_receiver_credits_relation() -> Result<(), String> {
    let root = ts_unique_tempdir("getter-read")?;
    ts_write_file(
        &root.join("src/cart.ts"),
        "export class Cart {\n  private items: number[] = [30, 40, 30];\n\n  get total(): number {\n    return this.items.reduce((sum, n) => sum + n, 0) * 0.8;\n  }\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/cart.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { Cart } from '../src/cart';\n\ndescribe('Cart', () => {\n  it('totals with the member discount', () => {\n    const cart = new Cart();\n    expect(cart.total).toBe(80);\n  });\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/cart.ts",
            &[(
                6,
                "    return this.items.reduce((sum, n) => sum + n, 0) * 0.8;",
            )],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the getter seam".to_string())?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::Yes,
        "getter property read must credit the receiver relation, evidence: {:?}",
        finding.evidence
    );
    assert!(!matches!(finding.class, ExposureClass::NoStaticPath));
    Ok(())
}

/// Ordinary (non-getter) methods keep the call-only rule: a bare property
/// read must not credit them (negative control for the getter read needle).
#[test]
fn ordinary_method_property_read_does_not_credit_relation() -> Result<(), String> {
    let root = ts_unique_tempdir("method-read-negative")?;
    ts_write_file(
        &root.join("src/counter.ts"),
        "export class Counter {\n  current = 1;\n\n  step(): number {\n    return this.current * 2;\n  }\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/counter.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { Counter } from '../src/counter';\n\ndescribe('Counter', () => {\n  it('reads the field but never calls step', () => {\n    const counter = new Counter();\n    expect(counter.current).toBe(1);\n  });\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/counter.ts",
            &[(5, "    return this.current * 2;")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the method seam".to_string())?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::No,
        "a property read must NOT credit an ordinary method (no call exists), evidence: {:?}",
        finding.evidence
    );
    Ok(())
}

/// Constructor owner: `new Wallet(100)` executes the changed constructor.
#[test]
fn constructor_owner_is_credited_by_new_expression() -> Result<(), String> {
    let root = ts_unique_tempdir("ctor-new")?;
    ts_write_file(
        &root.join("src/wallet.ts"),
        "export class Wallet {\n  balance: number;\n\n  constructor(start: number) {\n    this.balance = start >= 100 ? start - 10 : start;\n  }\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/wallet.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { Wallet } from '../src/wallet';\n\ndescribe('Wallet', () => {\n  it('applies the opening bonus at the boundary', () => {\n    const wallet = new Wallet(100);\n    expect(wallet.balance).toBe(90);\n  });\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/wallet.ts",
            &[(5, "    this.balance = start >= 100 ? start - 10 : start;")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the constructor seam".to_string())?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::Yes,
        "new Wallet(100) must credit the constructor owner, evidence: {:?}",
        finding.evidence
    );
    assert!(!matches!(finding.class, ExposureClass::NoStaticPath));
    Ok(())
}

#[test]
fn new_expression_call_needle_boundary_guards() {
    // Positive.
    assert!(contains_new_expression_call(
        "const wallet = new Wallet(100);",
        "Wallet"
    ));
    // Not the tail of a longer identifier.
    assert!(!contains_new_expression_call(
        "const w = renew Wallet(100);",
        "Wallet"
    ));
    // A different constructor: WalletFactory is not Wallet.
    assert!(!contains_new_expression_call(
        "const w = new WalletFactory(100);",
        "Wallet"
    ));
    // Member chain selects a different constructor.
    assert!(!contains_new_expression_call(
        "const w = new Wallet.Provider(100);",
        "Wallet"
    ));
    // Unsafe identifier never matches.
    assert!(!contains_new_expression_call(
        "const w = new has space(100);",
        "has space"
    ));
}

#[test]
fn new_expression_call_skips_type_only_argument_lists() {
    // Positive: balanced, type-only argument lists relate like `new C(`.
    assert!(contains_new_expression_call(
        "const c = new C<number>(2);",
        "C"
    ));
    assert!(contains_new_expression_call(
        "new C<Map<string, T[]>>(2)",
        "C"
    ));
    assert!(contains_new_expression_call("new C<A | B & D>()", "C"));
    // Negative: operators, unbalanced lists and longer names stay closed.
    assert!(!contains_new_expression_call("new C<a + b>(2)", "C"));
    assert!(!contains_new_expression_call("new C<T(2)", "C"));
    assert!(!contains_new_expression_call("new C<(a)>(2)", "C"));
    assert!(!contains_new_expression_call("new CFactory<T>(2)", "C"));
    assert!(!contains_new_expression_call("new C<T>", "C"));
}

#[test]
fn skip_type_arguments_grammar() {
    assert_eq!(skip_type_arguments("(1)"), Some("(1)"));
    assert_eq!(skip_type_arguments("<number>(1)"), Some("(1)"));
    assert_eq!(skip_type_arguments("<Map<string, T[]>>(1)"), Some("(1)"));
    assert_eq!(skip_type_arguments("<a.B | c[]>(1)"), Some("(1)"));
    assert_eq!(skip_type_arguments("<a + b>(1)"), None);
    assert_eq!(skip_type_arguments("<T(1)"), None);
    assert_eq!(skip_type_arguments("<\"x\">(1)"), None);
    assert_eq!(skip_type_arguments("<T = U>(1)"), None);
    assert_eq!(skip_type_arguments("<T;>(1)"), None);
}

#[test]
fn member_read_needle_boundary_guards() {
    // Positive read.
    assert!(contains_member_read_name(
        "expect(cart.total).toBe(80);",
        "cart",
        "total"
    ));
    // A call is not a read (the call needle covers it).
    assert!(!contains_member_read_name(
        "expect(cart.total(80)).toBe(80);",
        "cart",
        "total"
    ));
    // Longer identifier does not match.
    assert!(!contains_member_read_name(
        "expect(cart.totalAmount).toBe(80);",
        "cart",
        "total"
    ));
    // A different property does not match.
    assert!(!contains_member_read_name(
        "expect(cart.itemCount).toBe(3);",
        "cart",
        "total"
    ));
}

/// Methods of a default-exported class are not themselves the module's
/// default export (review #4138): they carry `class_default_export` for
/// constructor matching while `exported_as_default` stays false. A named
/// class carries neither.
#[test]
fn default_exported_class_methods_carry_class_marker_not_default_flag() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/cart.ts"),
        "export default class Cart {\n  balance: number;\n\n  constructor(start: number) {\n    this.balance = start;\n  }\n\n  get total(): number {\n    return this.balance;\n  }\n}\n",
    );
    let constructor = owners
        .iter()
        .find(|owner| owner.method_kind == TypeScriptMethodKind::Constructor)
        .ok_or("constructor owner extracted")?;
    assert!(
        !constructor.exported_as_default,
        "a method is not the module's default export"
    );
    assert!(
        constructor.class_default_export,
        "the containing class IS the module's default export"
    );
    let getter = owners
        .iter()
        .find(|owner| owner.method_kind == TypeScriptMethodKind::Getter)
        .ok_or("getter owner extracted")?;
    assert!(!getter.exported_as_default);
    assert!(getter.class_default_export);

    let named = extract_owners(
        Path::new("src/plain.ts"),
        "export class Plain {\n  step(): number {\n    return 1;\n  }\n}\n",
    );
    let step = named
        .iter()
        .find(|owner| owner.name == "step")
        .ok_or("method owner extracted")?;
    assert!(!step.exported_as_default);
    assert!(!step.class_default_export);
    Ok(())
}

/// Default-import alias: `import CartAlias from './cart'` + `new
/// CartAlias(100)` runs the constructor of `export default class Cart` even
/// though the class name never appears in the test body (review #4138).
#[test]
fn default_import_alias_constructs_default_exported_class() -> Result<(), String> {
    let root = ts_unique_tempdir("ctor-alias")?;
    ts_write_file(
        &root.join("src/cart.ts"),
        "export default class Cart {\n  balance: number;\n\n  constructor(start: number) {\n    this.balance = start >= 100 ? start - 10 : start;\n  }\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/cart.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport CartAlias from '../src/cart';\n\ndescribe('Cart', () => {\n  it('applies the opening bonus at the boundary', () => {\n    const cart = new CartAlias(100);\n    expect(cart.balance).toBe(90);\n  });\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/cart.ts",
            &[(5, "    this.balance = start >= 100 ? start - 10 : start;")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the aliased constructor seam".to_string())?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::Yes,
        "new CartAlias(100) must credit the default-exported class constructor, evidence: {:?}",
        finding.evidence
    );
    assert!(!matches!(finding.class, ExposureClass::NoStaticPath));
    Ok(())
}

/// Shadow guard: a test-body `function CartAlias` is a genuine constructor
/// of a different binding, so `new CartAlias(100)` inside that body must NOT
/// credit the default-exported class constructor through the alias
/// (review #4138). The declaration guard is the same test-body discipline
/// the other import arms apply.
#[test]
fn locally_redeclared_alias_does_not_credit_default_exported_constructor() -> Result<(), String> {
    let root = ts_unique_tempdir("ctor-alias-shadow")?;
    ts_write_file(
        &root.join("src/cart.ts"),
        "export default class Cart {\n  balance: number;\n\n  constructor(start: number) {\n    this.balance = start >= 100 ? start - 10 : start;\n  }\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/cart.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport CartAlias from '../src/cart';\n\ndescribe('local shadow', () => {\n  it('constructs the local binding', () => {\n    function CartAlias(start: number) {\n      return { balance: start };\n    }\n    const cart = new CartAlias(100);\n    expect(cart.balance).toBe(100);\n  });\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/cart.ts",
            &[(5, "    this.balance = start >= 100 ? start - 10 : start;")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the shadowed constructor seam".to_string())?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::No,
        "a locally re-declared alias constructs the shadow, not the owner constructor, evidence: {:?}",
        finding.evidence
    );
    Ok(())
}

/// Owner-file rename export: `export { computeTotals as totals }` must let
/// `import { totals } from './totals'` credit the owner.
#[test]
fn owner_file_rename_export_credits_the_owner() -> Result<(), String> {
    let root = ts_unique_tempdir("rename-export")?;
    ts_write_file(
        &root.join("src/totals.ts"),
        "function computeTotals(amount: number): number {\n  if (amount >= 100) {\n    return amount - 10;\n  }\n  return amount;\n}\n\nexport { computeTotals as totals };\n",
    )?;
    ts_write_file(
        &root.join("tests/billing.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { totals } from '../src/totals';\n\ndescribe('invoice totals', () => {\n  it('deducts at the threshold', () => {\n    expect(totals(100)).toBe(90);\n  });\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/totals.ts",
            &[(2, "  if (amount >= 100) {")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the rename-export seam".to_string())?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::Yes,
        "the owner-file rename export must credit the import, evidence: {:?}",
        finding.evidence
    );
    assert!(!matches!(finding.class, ExposureClass::NoStaticPath));
    Ok(())
}

/// Default import bound to a local name: the owner IS the module's default
/// export, so `import ride from './greeter'` + `ride(40)` credits it.
#[test]
fn default_import_with_local_name_credits_default_export_owner() -> Result<(), String> {
    let root = ts_unique_tempdir("default-import")?;
    ts_write_file(
        &root.join("src/greeter.ts"),
        "export default function fare(base: number): number {\n  if (base >= 40) {\n    return base + 2;\n  }\n  return base;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/ride.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport ride from '../src/greeter';\n\ndescribe('boundary surcharge', () => {\n  it('adds the fee at the threshold', () => {\n    expect(ride(40)).toBe(42);\n  });\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/greeter.ts",
            &[(2, "  if (base >= 40) {")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the default-import seam".to_string())?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::Yes,
        "the default import of a default-export owner must credit, evidence: {:?}",
        finding.evidence
    );
    Ok(())
}

/// Negative control: a default import does NOT credit a named (non-default)
/// export just because the specifier resolves to the owner file.
#[test]
fn default_import_does_not_credit_named_non_default_owner() -> Result<(), String> {
    let root = ts_unique_tempdir("default-import-negative")?;
    ts_write_file(
        &root.join("src/greeter.ts"),
        "export function fare(base: number): number {\n  if (base >= 40) {\n    return base + 2;\n  }\n  return base;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/ride.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport ride from '../src/greeter';\n\ndescribe('boundary surcharge', () => {\n  it('adds the fee at the threshold', () => {\n    expect(ride(40)).toBe(42);\n  });\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/greeter.ts",
            &[(2, "  if (base >= 40) {")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the named-export seam".to_string())?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::No,
        "a default import must not credit a named non-default owner, evidence: {:?}",
        finding.evidence
    );
    Ok(())
}

// ── #4104-C: ghost relative import disclosure ─────────────────────────────────

#[test]
fn ghost_relative_import_is_disclosed_not_silent() -> Result<(), String> {
    let root = ts_unique_tempdir("ghost-import")?;
    ts_write_file(
        &root.join("src/calc.ts"),
        "export function calc(amount: number): number {\n  if (amount >= 6) {\n    return amount * 2;\n  }\n  return amount;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/calc.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { calc } from './no-such-module';\n\nit('doubles', () => {\n  expect(calc(6)).toBe(12);\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/calc.ts",
            &[(2, "  if (amount >= 6) {")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the ghost-import seam".to_string())?;
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("typescript_relative_import_unresolved")),
        "the ghost relative import must be disclosed, evidence: {:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn resolving_relative_import_emits_no_ghost_disclosure() -> Result<(), String> {
    let root = ts_unique_tempdir("valid-import")?;
    ts_write_file(
        &root.join("src/calc.ts"),
        "export function calc(amount: number): number {\n  if (amount >= 6) {\n    return amount * 2;\n  }\n  return amount;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/calc.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { calc } from '../src/calc';\n\nit('doubles', () => {\n  expect(calc(6)).toBe(12);\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/calc.ts",
            &[(2, "  if (amount >= 6) {")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the valid-import seam".to_string())?;
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("typescript_relative_import_unresolved")),
        "a resolving relative import must NOT be disclosed as ghost, evidence: {:?}",
        finding.evidence
    );
    Ok(())
}

// ── #4106-B: tsconfig unavailability causes ───────────────────────────────────

/// ESM-style `../src/calc.js` specifiers resolve to the `calc.ts` source
/// (TypeScript's JS-extension rewrite; the relation layer already strips the
/// `.js` spelling). The ghost disclosure must agree: probing only `calc.js`
/// previously claimed the specifier "resolves to no workspace file" — a
/// wrong cause for an import that credits (review #4138).
#[test]
fn js_extension_relative_import_resolves_to_ts_source() -> Result<(), String> {
    let root = ts_unique_tempdir("js-ext-import")?;
    ts_write_file(
        &root.join("src/calc.ts"),
        "export function calc(amount: number): number {\n  if (amount >= 6) {\n    return amount * 2;\n  }\n  return amount;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/calc.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { calc } from '../src/calc.js';\n\nit('doubles', () => {\n  expect(calc(6)).toBe(12);\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/calc.ts",
            &[(2, "  if (amount >= 6) {")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the .js-import seam".to_string())?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::Yes,
        "a .js specifier resolving to the .ts source must credit, evidence: {:?}",
        finding.evidence
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("typescript_relative_import_unresolved")),
        "a resolving .js specifier must NOT be disclosed as ghost, evidence: {:?}",
        finding.evidence
    );
    Ok(())
}

/// Dotted module names are NOT JS-extension spellings: `./bar.v2` resolves
/// to `bar.v2.ts` by plain extension-append, never by replacing the suffix
/// (`bar.ts` would be an unrelated file). Positive: the dotted module
/// resolves. Negative control: a specifier for a module that does not exist
/// still discloses.
#[test]
fn dotted_module_name_resolves_by_append_not_replacement() -> Result<(), String> {
    let root = ts_unique_tempdir("dotted-module")?;
    ts_write_file(
        &root.join("src/bar.v2.ts"),
        "export function bar(amount: number): number {\n  if (amount >= 6) {\n    return amount * 2;\n  }\n  return amount;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/dotted.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { bar } from '../src/bar.v2';\n\nit('doubles', () => {\n  expect(bar(6)).toBe(12);\n});\n",
    )?;
    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/bar.v2.ts",
            &[(2, "  if (amount >= 6) {")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the dotted-module seam".to_string())?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::Yes,
        "the dotted module resolves by extension-append and must credit, evidence: {:?}",
        finding.evidence
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("typescript_relative_import_unresolved")),
        "the resolving dotted import must NOT be disclosed as ghost, evidence: {:?}",
        finding.evidence
    );
    // Negative control: a specifier with NO matching module still discloses —
    // the rewrite must not have widened resolution into over-matching.
    let ghost_root = ts_unique_tempdir("dotted-module-ghost")?;
    ts_write_file(
        &ghost_root.join("src/bar.v2.ts"),
        "export function bar(amount: number): number {\n  if (amount >= 6) {\n    return amount * 2;\n  }\n  return amount;\n}\n",
    )?;
    ts_write_file(
        &ghost_root.join("tests/dotted.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { bar } from '../src/no-such';\n\nit('doubles', () => {\n  expect(bar(6)).toBe(12);\n});\n",
    )?;
    let ghost_result = adapter.analyze_diff(
        &ts_analysis_options(ghost_root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/bar.v2.ts",
            &[(2, "  if (amount >= 6) {")],
        )],
    )?;
    let ghost_finding = ghost_result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the ghost seam".to_string())?;
    assert!(
        ghost_finding
            .evidence
            .iter()
            .any(|line| line.contains("typescript_relative_import_unresolved")),
        "an unresolvable specifier must still be disclosed as ghost, evidence: {:?}",
        ghost_finding.evidence
    );
    Ok(())
}

#[test]
fn alias_load_gap_types_distinguish_flag_on_failures() -> Result<(), String> {
    let root = ts_unique_tempdir("alias-gap-types")?;

    // No config at all.
    let (map, err, gap) = load_alias_map_with_read_error(&root);
    assert!(map.is_none());
    assert!(err.is_none());
    assert_eq!(gap, Some(TsAliasMapLoadGap::ConfigMissing));

    // Malformed JSON — parse failure.
    ts_write_file(
        &root.join("tsconfig.json"),
        "{ \"compilerOptions\": { INVALID }\n",
    )?;
    let (map, err, gap) = load_alias_map_with_read_error(&root);
    assert!(map.is_none() && err.is_none());
    match gap {
        Some(TsAliasMapLoadGap::ConfigUnparseable { .. }) => {}
        other => {
            return Err(format!("expected ConfigUnparseable, got {other:?}"));
        }
    }

    // JSONC: comments are accepted like `tsc` accepts them (#4549), so a
    // commented config yields the map and no gap.
    ts_write_file(
        &root.join("tsconfig.json"),
        "{\n  // compiler options\n  \"compilerOptions\": { \"baseUrl\": \".\", \"paths\": { \"@/*\": [\"./src/*\"] } }\n}\n",
    )?;
    let (map, err, gap) = load_alias_map_with_read_error(&root);
    assert!(
        map.is_some() && err.is_none() && gap.is_none(),
        "JSONC comments must not fail the load, gap: {gap:?}"
    );

    // extends is a distinct typed cause: a missing base that could still
    // supply `baseUrl` (#11204 tolerates it only for a self-sufficient config).
    ts_write_file(
        &root.join("tsconfig.json"),
        "{\n  \"extends\": \"./base.json\",\n  \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"] } }\n}\n",
    )?;
    let (map, err, gap) = load_alias_map_with_read_error(&root);
    assert!(map.is_none() && err.is_none());
    assert_eq!(
        gap,
        Some(TsAliasMapLoadGap::ExtendsUnsupported {
            config: "tsconfig.json"
        })
    );

    // `paths` without `baseUrl` is a valid config (#12760).
    ts_write_file(
        &root.join("tsconfig.json"),
        "{ \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"] } } }\n",
    )?;
    let (map, err, gap) = load_alias_map_with_read_error(&root);
    assert!(map.is_some() && err.is_none() && gap.is_none());

    // A parsed config with neither `paths` nor `baseUrl` is incomplete, not
    // unparseable, and its advice does not ask for a `baseUrl`.
    ts_write_file(
        &root.join("tsconfig.json"),
        "{ \"compilerOptions\": { \"strict\": true } }\n",
    )?;
    let (map, err, gap) = load_alias_map_with_read_error(&root);
    assert!(map.is_none() && err.is_none());
    let (why, recovery) = TsAliasMapLoadGap::IncompleteConfig {
        config: "tsconfig.json",
    }
    .parts();
    assert!(why.contains("sets no compilerOptions.paths"), "{why}");
    assert!(
        recovery.contains("add a compilerOptions.paths entry") && recovery.contains("`./`"),
        "{recovery}"
    );
    assert_eq!(
        gap,
        Some(TsAliasMapLoadGap::IncompleteConfig {
            config: "tsconfig.json"
        })
    );

    // A valid config yields the map and no gap.
    ts_write_file(
        &root.join("tsconfig.json"),
        "{ \"compilerOptions\": { \"baseUrl\": \".\", \"paths\": { \"@/*\": [\"./src/*\"] } } }\n",
    )?;
    let (map, err, gap) = load_alias_map_with_read_error(&root);
    assert!(map.is_some() && err.is_none() && gap.is_none());
    Ok(())
}

/// JavaScript-only projects load `jsconfig.json` when `tsconfig.json` is
/// absent. The typed gap and its recovery hints must name the file that was
/// actually loaded, not tell the user to fix a `tsconfig.json` that does not
/// exist (review #4138).
#[test]
fn alias_load_gap_names_the_jsconfig_fallback_file() -> Result<(), String> {
    let root = ts_unique_tempdir("alias-gap-jsconfig")?;
    ts_write_file(
        &root.join("jsconfig.json"),
        "{\n  \"extends\": \"./base.json\",\n  \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"] } }\n}\n",
    )?;
    let (map, err, gap) = load_alias_map_with_read_error(&root);
    assert!(map.is_none() && err.is_none());
    let gap = gap.ok_or("expected a typed load gap for the jsconfig fallback")?;
    assert_eq!(
        gap,
        TsAliasMapLoadGap::ExtendsUnsupported {
            config: "jsconfig.json"
        },
        "the gap must record the jsconfig.json fallback as the loaded config"
    );
    let (cause, hint) = gap.parts();
    assert!(
        cause.contains("jsconfig.json") && !cause.contains("the tsconfig at"),
        "cause must name jsconfig.json, got: {cause}"
    );
    assert!(
        hint.contains("jsconfig.json") && !hint.contains("tsconfig.json"),
        "hint must point at jsconfig.json, got: {hint}"
    );
    Ok(())
}

/// End-to-end #4106-B: with the flag ON and an unparseable tsconfig, the
/// alias advice must name the parse failure and NOT tell the user to enable
/// the already-enabled flag.
#[test]
fn alias_advice_names_the_real_cause_when_flag_is_on() -> Result<(), String> {
    let root = ts_unique_tempdir("alias-advice-flag-on")?;
    ts_write_file(
        &root.join("lib/util.ts"),
        "export function util(amount: number): number {\n  if (amount >= 4) {\n    return amount * 2;\n  }\n  return amount;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/util.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { util } from '@/util';\n\nit('doubles', () => {\n  expect(util(4)).toBe(8);\n});\n",
    )?;
    ts_write_file(
        &root.join("tsconfig.json"),
        "{ \"compilerOptions\": { \"baseUrl\": \".\", INVALID }\n",
    )?;
    let mut options = ts_analysis_options(root.clone());
    options.resolve_tsconfig_paths = true;
    let adapter = TypeScriptAdapter;
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "lib/util.ts",
            &[(2, "  if (amount >= 4) {")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the alias seam".to_string())?;
    let why = finding
        .evidence
        .iter()
        .find(|line| line.contains("typescript_limitation_why: typescript_path_alias_unresolved"))
        .ok_or_else(|| {
            format!(
                "expected the alias limitation to fire, evidence: {:?}",
                finding.evidence
            )
        })?;
    assert!(
        why.contains("could not be parsed as JSON with comments"),
        "the advice must name the parse failure, got: {why}"
    );
    assert!(
        !why.contains("strict JSON"),
        "the advice must not ask for strict JSON: tsc accepts JSONC (#4549), got: {why}"
    );
    // #4550: the no-reach text names the unresolved import and the parse
    // failure, reusing the limitation's cause instead of "No test references".
    let missing = finding
        .missing
        .first()
        .ok_or("expected a missing summary")?;
    assert!(
        missing.contains("`@/util`")
            && missing.contains("could not be parsed as JSON with comments"),
        "missing must name the alias import and the parse failure, got: {missing}"
    );
    let next = finding
        .recommended_next_step
        .as_deref()
        .ok_or("expected a next step")?;
    assert!(
        next.contains("fix the tsconfig.json syntax for credit")
            && !next.contains("resolve_tsconfig_paths = true"),
        "next step must name the config fix, not the already-enabled flag, got: {next}"
    );
    assert!(
        !why.contains("resolve_tsconfig_paths = true"),
        "the advice must NOT tell the user to enable an already-enabled flag, got: {why}"
    );
    Ok(())
}

/// Flag-OFF keeps the honest "enable the flag" advice (negative control).
#[test]
fn alias_advice_names_the_flag_only_when_flag_is_off() -> Result<(), String> {
    let root = ts_unique_tempdir("alias-advice-flag-off")?;
    ts_write_file(
        &root.join("lib/util.ts"),
        "export function util(amount: number): number {\n  if (amount >= 4) {\n    return amount * 2;\n  }\n  return amount;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/util.test.ts"),
        "import { describe, it, expect } from 'vitest';\nimport { util } from '@/util';\n\nit('doubles', () => {\n  expect(util(4)).toBe(8);\n});\n",
    )?;
    let options = ts_analysis_options(root.clone());
    let adapter = TypeScriptAdapter;
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines(
            "lib/util.ts",
            &[(2, "  if (amount >= 4) {")],
        )],
    )?;
    let finding = result
        .findings
        .first()
        .ok_or_else(|| "expected a finding for the alias seam".to_string())?;
    let why = finding
        .evidence
        .iter()
        .find(|line| line.contains("typescript_limitation_why: typescript_path_alias_unresolved"))
        .ok_or_else(|| {
            format!(
                "expected the alias limitation to fire, evidence: {:?}",
                finding.evidence
            )
        })?;
    assert!(
        why.contains("alias resolution is not enabled")
            && why.contains("resolve_tsconfig_paths = true"),
        "flag-off advice must name the flag, got: {why}"
    );
    Ok(())
}
// ── #4103 under-credit half: genuine owner references the gate missed ──────
//
// Red witnesses: the ts-relation probe fixtures (case04b, case07, case08,
// case11/11b, case12a/12b/12d) against main `f72022049`. Every shape below
// reported `no_static_path` with the false "No test references `X(`" message
// (case12b capped at a bare-reference heuristic) before these fixes. Each
// positive test has a wrong-identity negative control.

#[test]
fn undercredit_4103_optional_chain_namespace_member_call_is_credited() {
    let owner = test_owner("loyaltyPrice", "src/pricing.ts");
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import * as pricing from "../src/pricing";
describe("tiers", () => {
  it("veteran", () => {
    expect(pricing?.loyaltyPrice(1000, 5)).toBe(950);
  });
});
"#,
    );
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(
        candidates.len(),
        1,
        "optional-chain member call must credit"
    );
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ImportedOwnerCall
    );
}

#[test]
fn undercredit_4103_optional_chain_member_reference_counts_as_reference() {
    let owner = test_owner("loyaltyPrice", "src/pricing.ts");
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import * as pricing from "../src/pricing";
describe("tiers", () => {
  it("veteran", () => {
    expect(pricing?.loyaltyPrice).toBeDefined();
  });
});
"#,
    );
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(
        candidates.len(),
        1,
        "optional-chain member reference must count as a reference"
    );
    assert!(candidates[0].relation.is_uncertain());
}

#[test]
fn undercredit_4103_direct_optional_call_is_credited_as_call() {
    let owner = test_owner("loyaltyPrice", "src/pricing.ts");
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import { loyaltyPrice } from "../src/pricing";
describe("tiers", () => {
  it("veteran", () => {
    expect(loyaltyPrice?.(1000, 5)).toBe(950);
  });
});
"#,
    );
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(candidates.len(), 1, "optional direct call must credit");
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::DirectOwnerCall
    );
}

#[test]
fn undercredit_4103_optional_chain_unrelated_receiver_is_not_credited() {
    let owner = test_owner("loyaltyPrice", "src/pricing.ts");
    let tests = extract_tests(
        Path::new("tests/other.test.ts"),
        r#"test("same name on an unrelated local", () => {
    const odd = { loyaltyPrice: () => 1 };
    expect(odd?.loyaltyPrice(2)).toBe(1);
});
"#,
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);
    assert!(
        related.is_empty(),
        "a same-name member on an unrelated local must not relate"
    );
}

#[test]
fn undercredit_4103_dynamic_import_member_call_is_credited() {
    let owner = test_owner("loyaltyPrice", "src/pricing.ts");
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"import { describe, it, expect } from "vitest";
describe("pricing", () => {
  it("loyal customers", async () => {
    const m = await import("../src/pricing");
    expect(m.loyaltyPrice(1000, 5)).toBe(950);
  });
});
"#,
    );
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(
        candidates.len(),
        1,
        "dynamic import member call must credit"
    );
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ImportedOwnerCall
    );
}

#[test]
fn undercredit_4103_dynamic_import_spaced_specifier_is_credited() {
    let owner = test_owner("loyaltyPrice", "src/pricing.ts");
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"it("loyal customers", async () => {
    const m = await import( "../src/pricing" );
    expect(m.loyaltyPrice(1000, 5)).toBe(950);
});
"#,
    );
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(
        candidates.len(),
        1,
        "spaced dynamic import specifier must credit"
    );
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ImportedOwnerCall
    );
}

#[test]
fn undercredit_4103_dynamic_import_other_module_is_not_credited() {
    let owner = test_owner("loyaltyPrice", "src/pricing.ts");
    let tests = extract_tests(
        Path::new("tests/other.test.ts"),
        r#"it("imports a different module", async () => {
    const o = await import("../src/other");
    expect(o.loyaltyPrice(1000, 5)).toBe(950);
});
"#,
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);
    assert!(
        related.is_empty(),
        "a dynamic import of another module must not relate"
    );
}

#[test]
fn undercredit_4103_dynamic_import_without_await_is_not_credited() {
    let owner = test_owner("loyaltyPrice", "src/pricing.ts");
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"it("holds a promise", async () => {
    const m = import("../src/pricing");
    expect(m.loyaltyPrice(1000, 5)).toBe(950);
});
"#,
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);
    assert!(
        related.is_empty(),
        "an unawaited dynamic import binds a promise, so the member call cannot reach the owner"
    );
}

#[test]
fn undercredit_4103_named_default_import_under_other_local_is_credited() {
    let mut owner = test_owner("formatPrice", "src/defaulted.ts");
    owner.exported_as_default = true;
    let tests = extract_tests(
        Path::new("tests/money.test.ts"),
        r#"import fp from "../src/defaulted";
describe("money", () => {
  it("formats", () => {
    expect(fp(199)).toBe("1.99");
  });
});
"#,
    );
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert_eq!(
        candidates.len(),
        1,
        "a default import of a named default export must credit"
    );
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ImportedOwnerCall
    );
}

#[test]
fn undercredit_4103_default_import_when_owner_is_not_the_default_export_is_not_credited() {
    let owner = test_owner("formatPrice", "src/defaulted.ts");
    assert!(!owner.exported_as_default);
    let tests = extract_tests(
        Path::new("tests/money.test.ts"),
        r#"import fp from "../src/defaulted";
describe("money", () => {
  it("formats", () => {
    expect(fp(199)).toBe("1.99");
  });
});
"#,
    );
    let related = find_related_tests(&owner, &tests, None, &ReExportIndex::empty(), None);
    assert!(
        related.is_empty(),
        "a default import must not credit an owner that is not the module's default export"
    );
}

#[test]
fn undercredit_4103_star_barrel_import_is_credited() {
    let owner = test_owner("slugify", "src/utils.ts");
    let index = ReExportIndex::from_parts(
        Vec::new(),
        vec![("src/index".to_string(), "src/utils".to_string())],
        vec![("src/utils".to_string(), "slugify".to_string())],
    );
    let tests = extract_tests(
        Path::new("tests/slug.test.ts"),
        r#"import { slugify } from "../src/index";
describe("slugify", () => {
  it("slugs", () => {
    expect(slugify("Hello World")).toBe("hello world");
  });
});
"#,
    );
    let candidates =
        related_test_candidates(&owner, &tests, None, &index, None, &RelationIndex::empty());
    assert_eq!(candidates.len(), 1, "star barrel import must credit");
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ReExportChainFollowed
    );
}

#[test]
fn undercredit_4103_star_barrel_other_name_is_not_credited() {
    let owner = test_owner("slugify", "src/utils.ts");
    let index = ReExportIndex::from_parts(
        Vec::new(),
        vec![("src/index".to_string(), "src/utils".to_string())],
        vec![("src/utils".to_string(), "slugify".to_string())],
    );
    let tests = extract_tests(
        Path::new("tests/slug.test.ts"),
        r#"import { notslugify } from "../src/index";
describe("slug", () => {
  it("slugs", () => {
    expect(notslugify("Hello World")).toBe("hello world");
  });
});
"#,
    );
    let related = find_related_tests(&owner, &tests, None, &index, None);
    assert!(
        related.is_empty(),
        "a star hop invents no aliases: another name through the barrel must not credit"
    );
}

#[test]
fn undercredit_4103_default_as_reexport_is_credited() {
    let mut owner = test_owner("formatPrice", "src/defaulted.ts");
    owner.exported_as_default = true;
    let index = ReExportIndex::from_parts(
        vec![(
            ("src/index".to_string(), "formatPrice".to_string()),
            ("default".to_string(), "src/defaulted".to_string()),
        )],
        Vec::new(),
        Vec::new(),
    );
    let tests = extract_tests(
        Path::new("tests/money.test.ts"),
        r#"import { formatPrice } from "../src/index";
describe("formatPrice", () => {
  it("formats", () => {
    expect(formatPrice(199)).toBe("1.99");
  });
});
"#,
    );
    let candidates =
        related_test_candidates(&owner, &tests, None, &index, None, &RelationIndex::empty());
    assert_eq!(
        candidates.len(),
        1,
        "export {{ default as X }} of a named default export must credit"
    );
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::ReExportChainFollowed
    );
}

#[test]
fn undercredit_4103_default_as_reexport_non_default_owner_is_not_credited() {
    let owner = test_owner("formatPrice", "src/defaulted.ts");
    let index = ReExportIndex::from_parts(
        vec![(
            ("src/index".to_string(), "formatPrice".to_string()),
            ("default".to_string(), "src/defaulted".to_string()),
        )],
        Vec::new(),
        Vec::new(),
    );
    let tests = extract_tests(
        Path::new("tests/money.test.ts"),
        r#"import { formatPrice } from "../src/index";
describe("formatPrice", () => {
  it("formats", () => {
    expect(formatPrice(199)).toBe("1.99");
  });
});
"#,
    );
    let related = find_related_tests(&owner, &tests, None, &index, None);
    assert!(
        related.is_empty(),
        "the `default` original name must not match an owner that is not the module's default export"
    );
}

#[test]
fn undercredit_4103_owner_extraction_records_default_export_fact() {
    let owners = extract_owners(
        Path::new("src/defaulted.ts"),
        "export default function formatPrice(cents: number): string {\n  return (cents / 100).toFixed(2);\n}\n",
    );
    assert_eq!(owners.len(), 1);
    assert!(owners[0].exported_as_default);

    let plain = extract_owners(
        Path::new("src/plain.ts"),
        "export function other(cents: number): string {\n  return \"x\";\n}\n",
    );
    assert_eq!(plain.len(), 1);
    assert!(!plain[0].exported_as_default);
}

mod anonymous_default_class_tests;
mod async_matcher_completion_tests;
mod ava_throws_message_tests;
mod barrel_import_forward_tests;
mod boolean_pin_tests;
mod boundary_arm_operand_tests;
mod built_value_entry_tests;
mod call_lexer_tests;
mod catch_arm_tests;
mod changed_field_scope_tests;
mod changed_field_tests;
mod class_barrel_reexport_tests;
mod class_entry_tests;
mod class_receiver_overclaim_tests;
mod close_to_pin_tests;
mod closure_entry_tests;
mod collapsed_ternary_tests;
mod committed_snapshot_tests;
mod commonjs_barrel_tests;
mod commonjs_class_receiver_tests;
mod commonjs_default_class_tests;
mod commonjs_default_function_tests;
mod commonjs_export_tests;
mod commonjs_function_header_tests;
mod commonjs_helper_reach_tests;
mod commonjs_inline_class_tests;
mod commonjs_inline_export_tests;
mod commonjs_named_class_export_tests;
mod commonjs_unexported_sibling_tests;
mod comparison_edit_tests;
mod cross_module_entry_tests;
mod custom_matcher_tests;
mod decorated_reach_tests;
mod default_class_declaration_tests;
mod default_object_member_tests;
mod derived_operand_tests;
mod directory_specifier_tests;
mod dropped_operand_tests;
mod dropped_term_tests;
mod enum_member_tests;
mod error_payload_tests;
mod export_equals_tests;
mod export_value_alias_tests;
mod field_shadowed_method_tests;
mod floating_promise_tests;
mod folded_module_constant_tests;
mod function_reference_callback_tests;
mod function_replacement_tests;
mod gap_reach_config_tests;
mod getter_matcher_key_tests;
mod guard_entry_tests;
mod implementation_table_tests;
mod import_equals_runner_tests;
mod infection_tests;
mod inherited_and_factory_receiver_tests;
mod inline_new_getter_read_tests;
mod instance_class_tests;
mod instance_factory_tests;
mod issue10925_alias_resolution_tests;
mod issue10925_shadow_index_tests;
mod issue10925_shadow_scan_tests;
mod issue7507_shadow_tests;
mod jsx_barrel_render_tests;
mod literal_arm_return_tests;
mod literal_container_tests;
mod literal_matcher_tests;
mod lookup_table_tests;
mod loop_count_tests;
mod loop_declared_tests;
mod match_object_tests;
mod mocha_hook_owner_tests;
mod mock_call_count_tests;
mod mock_form_tests;
mod mock_object_argument_tests;
mod mock_spread_source_tests;
mod mocked_callee_tests;
mod module_const_tests;
mod module_entry_tests;
mod module_value_read_tests;
mod namespace_reexport_tests;
mod nested_callback_tests;
mod nullish_chain_tests;
mod object_row_callback_comment_tests;
mod object_row_tests;
mod out_dir_specifier_tests;
mod overloaded_method_factory_tests;
mod overwritten_method_tests;
mod plain_class_entry_tests;
mod playwright_fixture_tests;
mod playwright_unit_tests;
mod private_method_owner_tests;
mod push_length_tests;
mod reexport_chain_tests;
mod registration_binding_tests;
mod renamed_default_runner_tests;
mod replaced_method_tests;
mod require_member_import_tests;
mod rethrow_catch_tests;
mod returned_dataflow_tests;
mod returned_expression_tests;
mod returned_value_witness_tests;
mod rounding_mode_tests;
mod runner_test_include_tests;
mod scope_receiver_tests;
mod spec0243_owner_tests;
mod spy_module_object_tests;
mod string_write_scan_tests;
mod suite_factory_tests;
mod table_case_tests;
mod table_loop_tests;
mod tool_config_tests;
mod typed_loose_equality_tests;
mod unemitted_stage_unknown_tests;
mod unexported_class_import_tests;
mod unused_default_tests;
mod value_hiding_tests;
mod var_runner_binding_tests;
mod vitest_for_tests;

/// #4769: an unresolved import of a workspace package by name is a package
/// manifest question. The limitation names that manifest instead of telling
/// the user to enable tsconfig path aliases, which would not help.
#[test]
fn unresolved_workspace_package_import_names_the_manifest() -> Result<(), String> {
    let root = ts_unique_tempdir("pkg-self-import-advice")?;
    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"bundle","main":"./dist/bundle.js"}"#,
    )?;
    ts_write_file(&root.join("src/index.ts"), "export function build() {}\n")?;
    let packages = super::workspace_packages::WorkspacePackages::discover(
        &root,
        &[PathBuf::from("src/index.ts")],
    );
    let map = super::tsconfig::TsAliasMap::workspace_packages_only(&root, packages);
    let owner = test_owner("build", "src/index.ts");
    let test = TypeScriptTest {
        name: "builds".into(),
        local_name: "builds".into(),
        describe_names: Vec::new(),
        file: "tests/build.test.ts".into(),
        line: 3,
        reach_body_text: None,
        body_text: "expect(build()).toBe(1)".into(),
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: vec![TypeScriptImport {
            source: "bundle".into(),
            imported: Some("build".into()),
            local: "build".into(),
            namespace: false,
        }]
        .into(),
    };
    let Some(gap) = super::static_limit::alias_gap_for_unresolved_import(
        &owner,
        std::slice::from_ref(&test),
        |_| false,
        Some(&map),
        None,
    ) else {
        return Err("expected a workspace package import gap".into());
    };
    let limitation = &gap.limitation;
    assert!(
        limitation.why_not_actionable.contains("package.json")
            && !limitation
                .why_not_actionable
                .contains("resolve_tsconfig_paths"),
        "{}",
        limitation.why_not_actionable
    );
    // An unrelated bare specifier keeps the tsconfig advice.
    let mut other = test;
    other.imports_in_file[0].source = "@elsewhere/lib".into();
    let Some(gap) = super::static_limit::alias_gap_for_unresolved_import(
        &owner,
        std::slice::from_ref(&other),
        |_| false,
        Some(&map),
        None,
    ) else {
        return Err("expected an unrelated bare specifier gap".into());
    };
    let limitation = &gap.limitation;
    assert!(
        limitation
            .why_not_actionable
            .contains("resolve_tsconfig_paths"),
        "{}",
        limitation.why_not_actionable
    );
    Ok(())
}

/// #10021: the per-line owner lookup must return the same owner the old
/// linear scan returned — the FIRST same-file owner in extraction order
/// whose span contains the line (the outer owner of a nested line) — while
/// running in O(log n) over the start-line-sorted slice and its prefix-max
/// of end lines.
#[test]
fn owner_index_for_line_matches_the_linear_scan_semantics() {
    let owner_at = |name: &str, start: usize, end: usize| {
        let mut owner = test_owner(name, "src/lib.ts");
        owner.start_line = start;
        owner.end_line = end;
        owner
    };
    // Extraction order: a same-start short owner precedes the wide outer
    // one (the stable sort must keep that relative order), the outer owner
    // precedes the nested inner one, and a far-later owner must not be
    // reachable by its prefix-max end line alone.
    let owners = vec![
        owner_at("short_first", 10, 12),
        owner_at("outer", 10, 100),
        owner_at("inner", 50, 60),
        owner_at("later", 200, 300),
    ];
    let mut sorted = owners.clone();
    sorted.sort_by_key(|owner| owner.start_line);
    let mut prefix_max = Vec::with_capacity(sorted.len());
    let mut max_end = 0usize;
    for owner in &sorted {
        max_end = max_end.max(owner.end_line);
        prefix_max.push(max_end);
    }

    // Contained line: the first containing owner in source order (outer,
    // not the nested inner one — the semantics the changed-line ownership
    // test pins for the old scan).
    let outer_idx = owner_index_for_line(&sorted, &prefix_max, 55);
    assert!(outer_idx.is_some(), "line 55 must be contained");
    let Some(outer_idx) = outer_idx else {
        return;
    };
    assert_eq!(outer_idx, 1);
    assert_eq!(sorted[outer_idx].name, "outer");
    // Same-start owners keep extraction order: the short sibling that
    // precedes the wide outer one is found first for its own lines.
    let short_idx = owner_index_for_line(&sorted, &prefix_max, 11);
    assert!(short_idx.is_some(), "line 11 must be contained");
    let Some(short_idx) = short_idx else {
        return;
    };
    assert_eq!(short_idx, 0);
    assert_eq!(sorted[short_idx].name, "short_first");
    // The last owner starts after the line: no containment.
    assert_eq!(owner_index_for_line(&sorted, &prefix_max, 100), Some(1));
    assert_eq!(owner_index_for_line(&sorted, &prefix_max, 150), None);
    assert_eq!(owner_index_for_line(&sorted, &prefix_max, 9), None);
    // Past every owner.
    assert_eq!(owner_index_for_line(&sorted, &prefix_max, 301), None);
    // Empty slice.
    assert_eq!(owner_index_for_line(&[], &[], 1), None);
}

/// #10024 review: a normalized-path collision can put a later-start owner
/// ahead of an earlier-start one in extraction order — e.g. `src/a/b.ts` at
/// lines 10–12 extracted before a literal `src/a\b.ts` at lines 1–12, both
/// of which `normalized_path` spells identically on every platform. A naive
/// start-line sort would select the backslash-file owner for a change at
/// slash-file line 11, changing the finding ID and classification. The plan
/// must detect the non-monotonic group and keep extraction-order selection,
/// exactly what the pre-index scan did.
#[test]
fn file_owner_plan_preserves_extraction_priority_across_path_collisions() -> Result<(), String> {
    let mut slash = test_owner("slash", "src/a/b.ts");
    slash.start_line = 10;
    slash.end_line = 12;
    let mut backslash = test_owner("backslash", "src/a\\b.ts");
    backslash.start_line = 1;
    backslash.end_line = 12;
    // Both files normalize equal, so both owners land in the same group.
    assert_eq!(
        normalized_path(&slash.file),
        normalized_path(&backslash.file)
    );
    let plan = FileOwnerPlan::build(vec![slash, backslash]);
    // Line 11 lies in both spans; extraction order picked `slash`.
    let owner = plan
        .owner_for_line(11)
        .ok_or("line 11 must resolve to an owner")?;
    assert_eq!(owner.name, "slash");
    // Line 5 only the backslash-file span reaches.
    assert_eq!(
        plan.owner_for_line(5).map(|owner| owner.name.as_str()),
        Some("backslash")
    );
    Ok(())
}

/// A start-monotonic group keeps the binary-search path; equal start lines
/// keep extraction order (the stable sort is a no-op on a monotonic group).
#[test]
fn file_owner_plan_uses_the_index_for_monotonic_groups() -> Result<(), String> {
    let owner_at = |name: &str, start: usize, end: usize| {
        let mut owner = test_owner(name, "src/lib.ts");
        owner.start_line = start;
        owner.end_line = end;
        owner
    };
    let plan = FileOwnerPlan::build(vec![
        owner_at("short_first", 10, 12),
        owner_at("outer", 10, 100),
        owner_at("inner", 50, 60),
    ]);
    // Nested line: the outer owner, as the old scan selected it.
    assert_eq!(
        plan.owner_for_line(55).map(|owner| owner.name.as_str()),
        Some("outer")
    );
    // Same-start owners keep extraction order.
    assert_eq!(
        plan.owner_for_line(11).map(|owner| owner.name.as_str()),
        Some("short_first")
    );
    Ok(())
}

/// The per-owner context memo is keyed by plan index. The added-lines pass
/// gets that index from `owner_index_and_ref_for_line`; the removed-lines
/// pass resolves owners by scanning the extraction-order workspace vec and
/// maps back through `owner_index_by_span`. Both must produce the SAME
/// index for the same owner, or the two passes would not share one
/// memoized context. Monotonic group: the binary-search path.
#[test]
fn owner_index_by_span_agrees_with_line_resolution_on_indexed_plans() {
    let owner_at = |name: &str, start: usize, end: usize| {
        let mut owner = test_owner(name, "src/lib.ts");
        owner.start_line = start;
        owner.end_line = end;
        owner
    };
    let plan = FileOwnerPlan::build(vec![
        owner_at("short_first", 10, 12),
        owner_at("outer", 10, 100),
        owner_at("inner", 50, 60),
    ]);
    // Extraction order survives the stable sort on a monotonic group, so
    // indices match the build input.
    assert_eq!(plan.owner_index_by_span("short_first", 10, 12), Some(0));
    assert_eq!(plan.owner_index_by_span("outer", 10, 100), Some(1));
    assert_eq!(plan.owner_index_by_span("inner", 50, 60), Some(2));
    // Same index from line resolution as from the span identity.
    assert_eq!(
        plan.owner_index_and_ref_for_line(11).map(|(idx, _)| idx),
        plan.owner_index_by_span("short_first", 10, 12)
    );
    assert_eq!(
        plan.owner_index_and_ref_for_line(55).map(|(idx, _)| idx),
        plan.owner_index_by_span("outer", 10, 100)
    );
    // Unknown identities resolve to nothing.
    assert_eq!(plan.owner_index_by_span("outer", 10, 101), None);
    assert_eq!(plan.owner_index_by_span("nope", 10, 100), None);
}

/// Non-monotonic group (the #10024 path-collision shape): the plan keeps
/// extraction order and the span lookup must resolve each owner to its
/// index in that order — still the same index line resolution returns.
#[test]
fn owner_index_by_span_agrees_with_line_resolution_on_linear_plans() {
    let mut slash = test_owner("slash", "src/a/b.ts");
    slash.start_line = 10;
    slash.end_line = 12;
    let mut backslash = test_owner("backslash", "src/a\\b.ts");
    backslash.start_line = 1;
    backslash.end_line = 12;
    let plan = FileOwnerPlan::build(vec![slash, backslash]);
    assert_eq!(plan.owner_index_by_span("slash", 10, 12), Some(0));
    assert_eq!(plan.owner_index_by_span("backslash", 1, 12), Some(1));
    assert_eq!(
        plan.owner_index_and_ref_for_line(11).map(|(idx, _)| idx),
        plan.owner_index_by_span("slash", 10, 12)
    );
    assert_eq!(
        plan.owner_index_and_ref_for_line(5).map(|(idx, _)| idx),
        plan.owner_index_by_span("backslash", 1, 12)
    );
    // A span the plan contains but with the wrong name: not an identity.
    assert_eq!(plan.owner_index_by_span("slash", 1, 12), None);
}

/// #8838 mirror: `if (x > 39113) {` and `if (x > 60939) {` share the
/// eight-hex fingerprint `21e51c17` at one owner. Which of them takes the
/// `.2` suffix must not depend on the order the diff lists them in; the
/// full payload digest ranks `60939` (`21e51c1782f4…`) before `39113`
/// (`21e51c17e5ef…`).
#[test]
fn analyze_diff_keeps_fp8_colliding_ids_under_diff_reorder() -> Result<(), String> {
    let root = ts_unique_tempdir("probe-collision-order")?;
    ts_write_file(
        &root.join("src/lib.ts"),
        "export function classify(x: number): number {\n  if (x > 39113) {\n    return 1;\n  }\n  if (x > 60939) {\n    return 2;\n  }\n  return 0;\n}\n",
    )?;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let low = crate::analysis::diff::ChangedLine {
        line: 2,
        new_side_line: 2,
        text: "  if (x > 39113) {".to_string(),
    };
    let high = crate::analysis::diff::ChangedLine {
        line: 5,
        new_side_line: 5,
        text: "  if (x > 60939) {".to_string(),
    };
    let ids_in_order = |added_lines: Vec<crate::analysis::diff::ChangedLine>| {
        let changed_files = vec![ChangedFile {
            path: PathBuf::from("src/lib.ts"),
            added_lines,
            removed_lines: Vec::new(),
        }];
        let result = TypeScriptAdapter.analyze_diff(&options, &policy, &changed_files)?;
        let mut ids = result
            .findings
            .iter()
            .map(|finding| {
                (
                    finding.probe.expression.trim().to_string(),
                    finding.id.clone(),
                )
            })
            .collect::<Vec<_>>();
        ids.sort();
        Ok::<_, String>(ids)
    };
    let low_first = ids_in_order(vec![low.clone(), high.clone()]);
    let high_first = ids_in_order(vec![high, low]);
    let _ = std::fs::remove_dir_all(&root);
    let (low_first, high_first) = (low_first?, high_first?);

    let base = "probe:src_lib.ts:typescript_preview:21e51c17";
    assert_eq!(
        low_first,
        vec![
            ("if (x > 39113) {".to_string(), format!("{base}.2")),
            ("if (x > 60939) {".to_string(), base.to_string()),
        ],
        "fixture must be an actual fp8 collision ranked by payload digest"
    );
    assert_eq!(
        low_first, high_first,
        "expression-to-id association must not follow diff order"
    );
    Ok(())
}

/// #10349: identical enum-member lines in two enums mint over an
/// `Enum::Member` identity the finding's probe does not carry. `High = 1,`
/// in `Enum20990` and `Enum62211` share the eight-hex fingerprint `1a061247`;
/// ranking must use the minted identity, so the full payload digest puts
/// `Enum62211` (`1a06124726cd…`) before `Enum20990` (`1a0612476682…`) in
/// either diff order.
#[test]
fn analyze_diff_keeps_fp8_colliding_enum_member_ids_under_diff_reorder() -> Result<(), String> {
    let root = ts_unique_tempdir("enum-collision-order")?;
    ts_write_file(
        &root.join("src/lib.ts"),
        "export enum Enum20990 {\n  High = 1,\n}\nexport enum Enum62211 {\n  High = 1,\n}\n",
    )?;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let member = |line: usize| crate::analysis::diff::ChangedLine {
        line,
        new_side_line: line,
        text: "  High = 1,".to_string(),
    };
    let ids_by_line = |added_lines: Vec<crate::analysis::diff::ChangedLine>| {
        let changed_files = vec![ChangedFile {
            path: PathBuf::from("src/lib.ts"),
            added_lines,
            removed_lines: Vec::new(),
        }];
        let result = TypeScriptAdapter.analyze_diff(&options, &policy, &changed_files)?;
        let mut ids = result
            .findings
            .iter()
            .map(|finding| (finding.probe.location.line, finding.id.clone()))
            .collect::<Vec<_>>();
        ids.sort();
        Ok::<_, String>(ids)
    };
    let first_enum_first = ids_by_line(vec![member(2), member(5)]);
    let second_enum_first = ids_by_line(vec![member(5), member(2)]);
    let _ = std::fs::remove_dir_all(&root);
    let (first_enum_first, second_enum_first) = (first_enum_first?, second_enum_first?);

    let base = "probe:src_lib.ts:typescript_preview_enum_member:1a061247";
    assert_eq!(
        first_enum_first,
        vec![(2, format!("{base}.2")), (5, base.to_string())],
        "fixture must be an actual fp8 collision ranked by payload digest"
    );
    assert_eq!(
        first_enum_first, second_enum_first,
        "line-to-id association must not follow diff order"
    );
    Ok(())
}

/// #10438: a test registered under an `if` whose condition static analysis
/// cannot evaluate is indexed for reach, but names the guard and earns no
/// assertion credit.
#[test]
fn if_guarded_registration_is_indexed_with_guard_and_no_assertion_credit() {
    let source = "if (isWindows) {\n  test('a', () => {\n    expect(f(1)).toBe(2);\n  });\n}\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(
        tests[0].conditional_registration.as_deref(),
        Some("isWindows")
    );
    assert!(tests[0].assertions.is_empty(), "{:?}", tests[0].assertions);
}

#[test]
fn else_branch_registration_names_the_negated_guard() {
    let source = "if (isWindows) {\n  test('a', () => { expect(f(1)).toBe(2); });\n} else {\n  test('b', () => { expect(f(1)).toBe(2); });\n}\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    let guards = tests
        .iter()
        .map(|test| test.conditional_registration.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(guards, vec![Some("isWindows"), Some("!(isWindows)")]);
}

#[test]
fn describe_nested_under_an_if_guards_its_tests() {
    let source = "if (isLinux) {\n  describe('s', () => {\n    test('a', () => { expect(f(1)).toBe(2); });\n  });\n}\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(
        tests[0].conditional_registration.as_deref(),
        Some("isLinux")
    );
}

/// #10501: a registration inside a loop over data static analysis cannot
/// enumerate is indexed under the loop head, with no assertion credit.
#[test]
fn for_of_over_non_literal_data_indexes_the_test_under_the_loop_head() {
    let source = "for (const name of readdirSync('fixtures')) {\n  test(`parses ${name}`, () => {\n    expect(parse(name)).toBe(true);\n  });\n}\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(
        tests[0].conditional_registration.as_deref(),
        Some("for (... of readdirSync('fixtures'))")
    );
    assert!(tests[0].assertions.is_empty(), "{:?}", tests[0].assertions);
}

#[test]
fn for_each_over_a_parameter_and_for_in_are_indexed_under_their_loop_head() {
    let source = "cases.forEach((c) => {\n  it('a', () => { expect(f(c)).toBe(1); });\n});\nfor (const k in table) {\n  it('b', () => { expect(f(k)).toBe(1); });\n}\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    let guards = tests
        .iter()
        .map(|test| test.conditional_registration.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(
        guards,
        vec![Some("cases.forEach(...)"), Some("for (... in table)")]
    );
}

#[test]
fn loop_over_a_literal_table_keeps_credit_and_no_guard() {
    let source = "for (const n of [1, 2]) {\n  test('a', () => { expect(f(n)).toBe(n); });\n}\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert!(!tests.is_empty());
    assert!(
        tests
            .iter()
            .all(|test| test.conditional_registration.is_none()),
        "{tests:?}"
    );
}

#[test]
fn loop_binding_a_registration_api_is_not_descended() {
    let source = "for (const test of tests) {\n  test('a', () => { expect(f(1)).toBe(2); });\n}\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert!(tests.is_empty(), "{tests:?}");
}

#[test]
fn non_literal_loop_nested_in_an_if_joins_both_guards() {
    let source = "if (isLinux) {\n  for (const n of load()) {\n    test('a', () => { expect(f(n)).toBe(1); });\n  }\n}\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(
        tests[0].conditional_registration.as_deref(),
        Some("isLinux && for (... of load())")
    );
}

#[test]
fn describe_skip_if_and_run_if_index_their_tests_under_the_factory_guard() {
    let source = "describe.skipIf(!existsSync(dist))('built', () => {\n  describe.runIf(ci)('ci', () => {\n    it('a', () => { expect(f(1)).toBe(2); });\n  });\n  it('b', () => { expect(f(2)).toBe(3); });\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 2, "{tests:?}");
    assert_eq!(
        tests[0].conditional_registration.as_deref(),
        Some("describe.skipIf(!existsSync(dist)) && describe.runIf(ci)")
    );
    assert_eq!(
        tests[1].conditional_registration.as_deref(),
        Some("describe.skipIf(!existsSync(dist))")
    );
    assert!(tests.iter().all(|test| test.assertions.is_empty()));
    assert!(
        tests
            .iter()
            .all(|test| { test.assertion_admission == TypeScriptAssertionAdmission::Unresolved })
    );
}

#[test]
fn describe_run_if_indexes_an_untitled_callback_only_suite_under_the_factory_guard() {
    let run_if = "describe.runIf(!process.env.CI)(() => {\n  it('adds three numbers', () => { expect(add(1, 2)).toBe(3); });\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), run_if);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].local_name, "adds three numbers");
    assert_eq!(
        tests[0].conditional_registration.as_deref(),
        Some("describe.runIf(!process.env.CI)")
    );
    assert!(tests[0].assertions.is_empty(), "{tests:?}");
    assert_eq!(
        tests[0].assertion_admission,
        TypeScriptAssertionAdmission::Unresolved
    );
    let skip_if = "describe.skipIf(!existsSync(dist))(() => {\n  it('built', () => { expect(add(1, 2)).toBe(3); });\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), skip_if);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].local_name, "built");
    assert_eq!(
        tests[0].conditional_registration.as_deref(),
        Some("describe.skipIf(!existsSync(dist))")
    );
}

#[test]
fn describe_run_if_untitled_suite_with_an_inactive_options_object_is_not_descended() {
    let source = "describe.runIf(c)(() => {\n  it('x', () => { expect(f(1)).toBe(2); });\n}, { skip: true });\ndescribe.runIf(c)(() => {\n  it('y', () => { expect(f(1)).toBe(2); });\n}, { skip: false });\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].local_name, "y");
}

#[test]
fn describe_run_if_untitled_callback_parameter_binding_a_runner_name_is_not_a_registration() {
    let source = "describe.runIf(c)((test) => { test('x', () => { expect(f(1)).toBe(2); }); });\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert!(tests.is_empty(), "{tests:?}");
}

#[test]
fn describe_run_if_untitled_callback_strict_directive_keeps_block_functions_block_local() {
    let source = "describe.runIf(c)(() => {\n  'use strict';\n  { function describe() {} }\n  describe('real', () => {\n    it('x', () => { expect(f(1)).toBe(2); });\n  });\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].local_name, "x");
}

/// The untitled callback-only conditional suite
/// (`describe.runIf(cond)(() => { ... })`) is indexed under its factory
/// guard, so it must not fire the `typescript_test_extraction_partial`
/// disclosure the unindexed shape did (#10982).
#[test]
fn analyze_diff_does_not_disclose_an_untitled_conditional_suite() -> Result<(), String> {
    let root = ts_unique_tempdir("untitledrunif")?;
    ts_write_file(
        &root.join("src/math.ts"),
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/math.test.ts"),
        "import { add } from '../src/math';\ndescribe.runIf(!process.env.CI)(() => {\n  it('adds three numbers', () => {\n    expect(add(1, 2)).toBe(3);\n  });\n});\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines("src/math.ts", &[(2, "  return a + b;")])],
    )?;
    assert!(
        !result.limitations.iter().any(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("typescript_test_extraction_partial"))
        }),
        "the untitled conditional suite must be indexed, got {:?}",
        result.limitations
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn describe_skip_if_accepts_an_options_argument_before_the_callback() {
    let source = "describe.skipIf(c)('a', { timeout: 5 }, () => {\n  it('x', () => { expect(f(1)).toBe(2); });\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(
        tests[0].conditional_registration.as_deref(),
        Some("describe.skipIf(c)")
    );
}

#[test]
fn describe_skip_if_on_a_local_or_unrelated_describe_is_not_a_runner_suite() {
    let local = "const describe = { skipIf: () => (_n, cb) => cb() };\ndescribe.skipIf(true)('local', () => {\n  it('x', () => { expect(f(1)).toBe(2); });\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), local);
    assert!(tests.is_empty(), "{tests:?}");
    let imported = "import { describe } from './harness';\ndescribe.skipIf(true)('local', () => {\n  it('x', () => { expect(f(1)).toBe(2); });\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), imported);
    assert!(tests.is_empty(), "{tests:?}");
}

#[test]
fn describe_skip_if_on_another_root_is_not_descended_and_a_dynamic_title_still_is() {
    let source = "runner.skipIf(c)('a', () => {\n  it('x', () => { expect(f(1)).toBe(2); });\n});\ndescribe.skipIf(c)(title, () => {\n  it('y', () => { expect(f(1)).toBe(2); });\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].local_name, "y");
    assert_eq!(
        tests[0].conditional_registration.as_deref(),
        Some("describe.skipIf(c)")
    );
}

#[test]
fn describe_skip_if_with_an_inactive_options_object_is_not_descended() {
    let source = "describe.skipIf(c)('a', { skip: true }, () => {\n  it('x', () => { expect(f(1)).toBe(2); });\n});\ndescribe.runIf(c)('b', { skip: false }, () => {\n  it('y', () => { expect(f(1)).toBe(2); });\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].local_name, "y");
}

#[test]
fn describe_skip_if_reads_use_strict_from_the_callback_not_the_title() {
    let source = "describe.skipIf(c)('s', () => {\n  'use strict';\n  { function describe() {} }\n  describe('inner', () => {\n    it('x', () => { expect(f(1)).toBe(2); });\n  });\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].local_name, "x");
}

#[test]
fn unguarded_registration_keeps_assertion_credit() {
    let source = "test('a', () => {\n  expect(f(1)).toBe(2);\n});\n";
    let tests = extract_tests(Path::new("tests/a.test.ts"), source);
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].conditional_registration, None);
    assert!(!tests[0].assertions.is_empty());
}

/// Review on #10456: a guarded test the finding never relates to must not
/// mark the analysis partial just because it shares a file with the related,
/// unguarded test.
#[test]
fn unrelated_guarded_test_in_a_shared_file_does_not_mark_the_outcome_partial() -> Result<(), String>
{
    let root = ts_unique_tempdir("guard-unrelated")?;
    ts_write_file(
        &root.join("src/calc.ts"),
        "export function f(a: number): number {\n  return a + 1;\n}\nexport function g(a: number): number {\n  return a * 2;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/mixed.test.ts"),
        "import { f, g } from '../src/calc';\nif (isWindows) {\n  test('g doubles', () => {\n    expect(g(2)).toBe(4);\n  });\n}\ntest('f increments', () => {\n  expect(f(1)).toBe(2);\n});\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines("src/calc.ts", &[(2, "  return a + 1;")])],
    )?;
    assert!(
        !result.limitations.iter().any(|limitation| limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("typescript_conditional_registration"))),
        "{:?}",
        result.limitations
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// RIPR-SPEC-0243 rule 11: a conditional assertion in one test of a shared
/// test file marks the analysis incomplete only for findings that consulted
/// that test. `f` is pinned by the unconditional test; `g` rests on the
/// conditional one.
#[test]
fn unrelated_conditional_assertion_in_a_shared_file_does_not_mark_the_outcome_incomplete()
-> Result<(), String> {
    let owner = "export function f(a: number): number {\n  return a + 1;\n}\nexport function g(a: number): number {\n  return a * 2;\n}\n";
    let tests = concat!(
        "import { f, g } from '../src/calc';\n",
        "test('g doubles', () => {\n",
        "  if (ok) {\n",
        "    expect(g(2)).toBe(4);\n",
        "  }\n",
        "});\n",
        "test('f increments', () => {\n",
        "  expect(f(1)).toBe(2);\n",
        "});\n",
    );
    let condition_limited = |changed: &[(usize, &str)]| -> Result<bool, String> {
        let root = ts_unique_tempdir("credit-scope")?;
        ts_write_file(&root.join("src/calc.ts"), owner)?;
        ts_write_file(&root.join("tests/mixed.test.ts"), tests)?;
        let adapter = TypeScriptAdapter;
        let options = ts_analysis_options(root.clone());
        let result = adapter.analyze_diff(
            &options,
            &OraclePolicy::default(),
            &[changed_with_lines("src/calc.ts", changed)],
        )?;
        assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
        let limited = result.limitations.iter().any(|limitation| {
            matches!(
                limitation.kind,
                AnalysisLimitationKind::UnevaluatedCondition
            )
        });
        let _ = std::fs::remove_dir_all(&root);
        Ok(limited)
    };
    assert!(
        !condition_limited(&[(2, "  return a + 1;")])?,
        "f rests only on the unconditional test, so the conditional in g's test is not its limitation"
    );
    assert!(
        condition_limited(&[(5, "  return a * 2;")])?,
        "g rests on the conditional test, so the limitation must stay"
    );
    Ok(())
}

#[test]
fn finding_resting_only_on_a_guarded_test_reads_static_unknown() -> Result<(), String> {
    let root = ts_unique_tempdir("guard-unknown")?;
    ts_write_file(
        &root.join("src/calc.ts"),
        "export function f(a: number): number {\n  return a + 1;\n}\n",
    )?;
    ts_write_file(
        &root.join("tests/f.test.ts"),
        "import { f } from '../src/calc';\nif (isWindows) {\n  test('f increments', () => {\n    expect(f(1)).toBe(2);\n  });\n}\n",
    )?;

    let adapter = TypeScriptAdapter;
    let options = ts_analysis_options(root.clone());
    let result = adapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[changed_with_lines("src/calc.ts", &[(2, "  return a + 1;")])],
    )?;
    assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
    assert!(
        matches!(result.findings[0].class, ExposureClass::StaticUnknown),
        "{:?}",
        result.findings[0].class
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

fn cart_add_owner() -> TypeScriptOwner {
    TypeScriptOwner {
        name: "add".to_string(),
        owner_kind: OwnerKind::Method,
        class_name: Some("Cart".to_string()),
        params: vec!["amount".to_string()],
        arity: Some(1),
        source_text: Some(
            concat!(
                "add(amount: number): number {\n",
                "    this.total += amount * 2;\n",
                "    return this.total;\n",
                "}",
            )
            .to_string(),
        ),
        ..boundary_witness_owner()
    }
}

/// #10850: a changed compound assignment to returned state is judged on its
/// operand, and only when both statements use the same target and operator.
#[test]
fn returned_state_operands_pair_an_edited_operand_of_the_same_operator() {
    let owner = cart_add_owner();
    assert_eq!(
        classifier::returned_state_operands(
            "    this.total += amount * 2;",
            Some("    this.total += amount;"),
            &owner,
        ),
        Some(("amount", "amount * 2"))
    );
    // A different operator changes how the prior state combines with the operand.
    assert_eq!(
        classifier::returned_state_operands(
            "    this.total -= amount * 2;",
            Some("    this.total += amount;"),
            &owner,
        ),
        None
    );
    // A parameter the owner rebinds is not the call's argument.
    let rebinding = TypeScriptOwner {
        source_text: Some(
            concat!(
                "add(amount: number): number {\n",
                "    amount = amount + 1;\n",
                "    this.total += amount * 2;\n",
                "    return this.total;\n",
                "}",
            )
            .to_string(),
        ),
        ..cart_add_owner()
    };
    assert_eq!(
        classifier::returned_state_operands(
            "    this.total += amount * 2;",
            Some("    this.total += amount;"),
            &rebinding,
        ),
        None
    );
    // An added statement has no old operand to compare.
    assert_eq!(
        classifier::returned_state_operands("    this.total += amount * 2;", None, &owner),
        None
    );
}

/// #10850: a state update is read through whatever plain receiver the test
/// calls the method on; a chained receiver is left unnamed.
#[test]
fn instance_call_receivers_name_plain_receivers_only() {
    assert_eq!(
        classifier::instance_call_receivers("cart.add(0)", "add"),
        vec!["cart".to_string()]
    );
    assert_eq!(
        classifier::instance_call_receivers("a.add(1) + b.add(2)", "add"),
        vec!["a".to_string(), "b".to_string()]
    );
    assert!(classifier::instance_call_receivers("a.b.add(1)", "add").is_empty());
    assert!(classifier::instance_call_receivers("add(1)", "add").is_empty());
}

/// #10931: a diff with no file this adapter would analyze returns the empty
/// complete result without walking or reading the workspace. A source over the
/// read cap would otherwise surface as a workspace limitation on a docs edit.
#[test]
fn diff_without_analyzable_files_skips_the_workspace() -> Result<(), String> {
    let root = ts_unique_tempdir("skip-workspace-docs-only")?;
    ts_write_file(
        &root.join("src/huge.ts"),
        &format!("export const value = {};\n", "x".repeat(200)),
    )?;
    let options = ts_analysis_options(root.clone());
    let analyze = |files: &[ChangedFile]| {
        TypeScriptAdapter::analyze_diff_with_read_limits(&options, files, 64, 1024)
    };
    let docs_only = analyze(&[changed("docs/guide.mdx"), changed("package.json")]);
    let excluded = analyze(&[
        changed("node_modules/pkg/index.ts"),
        changed("src/api.generated.ts"),
    ]);
    let ts_edit = analyze(&[changed("src/huge.ts")]);
    let _ = std::fs::remove_dir_all(&root);
    for (label, result) in [("docs-only", docs_only?), ("excluded", excluded?)] {
        if !result.limitations.is_empty()
            || !result.findings.is_empty()
            || result.changed_files != 0
        {
            return Err(format!(
                "{label} diff must return the empty complete result, got {:?}",
                result.limitations
            ));
        }
    }
    let ts_edit = ts_edit?;
    if !ts_edit
        .limitations
        .iter()
        .any(|limitation| limitation.path.as_deref() == Some("src/huge.ts"))
    {
        return Err(format!(
            "a changed TypeScript file must still read the workspace and name the capped file, got {:?}",
            ts_edit.limitations
        ));
    }
    Ok(())
}

/// #10931: each reason a changed file reaches Phase 2 keeps the workspace walk:
/// a JavaScript file, a declared hand-written file under an excluded directory
/// and a Rust file a Bun bridge profile reads against the TypeScript tests.
#[test]
fn diff_needs_workspace_for_every_file_the_loop_would_analyze() {
    let needs = |paths: &[&str], handwritten: &[&str]| {
        let files: Vec<ChangedFile> = paths.iter().map(|path| changed(path)).collect();
        let handwritten: Vec<String> = handwritten.iter().map(|path| path.to_string()).collect();
        diff_needs_typescript_workspace(&files, &handwritten, &[])
    };
    assert!(needs(&["README.md", "src/lib.js"], &[]));
    assert!(needs(&["README.md", "src/lib.tsx"], &[]));
    assert!(!needs(&["README.md", "Cargo.toml", "src/lib.rs"], &[]));
    assert!(!needs(&["dist/bundle.ts"], &[]));
    assert!(needs(&["dist/bundle.ts"], &["dist/bundle.ts"]));
    assert!(!needs(&["src/api.generated.ts"], &[]));
    let bridge = BUN_RUST_CROSS_LANGUAGE_BRIDGE_PROFILES
        .iter()
        .map(|profile| profile.rust_file)
        .next();
    assert!(
        bridge.is_some_and(|file| needs(&[file], &[])),
        "a Bun bridge Rust file must keep the workspace walk"
    );
}

/// #17529: the verify route belongs to the package that can run the related
/// test.
///
/// A package that names tooling of its own carries the route. A nested
/// package with only a bare manifest does not take the route away from the
/// package that collects its test. A package that stands alone and names no
/// tooling keeps its own facts and names no command: the changed file's
/// package is not its working directory.
#[test]
fn verify_route_follows_the_package_that_can_run_the_related_test() -> Result<(), String> {
    for (label, package_json, config, expected_root, expected_command) in [
        (
            "sibling-bare",
            r#"{"name":"b"}"#,
            None,
            Some("packages/b"),
            None,
        ),
        (
            "sibling-node-types",
            r#"{"name":"b","devDependencies":{"@types/node":"^20.0.0"}}"#,
            None,
            Some("packages/b"),
            None,
        ),
        (
            "nested-bare",
            r#"{"name":"child"}"#,
            None,
            Some("packages/a"),
            Some("npx --no-install vitest run child/test/pricing.test.ts"),
        ),
        (
            "nested-node-types",
            r#"{"name":"child","devDependencies":{"@types/node":"^20.0.0"}}"#,
            None,
            Some("packages/a"),
            Some("npx --no-install vitest run child/test/pricing.test.ts"),
        ),
        (
            "nested-config",
            r#"{"name":"child"}"#,
            Some("vitest.config.ts"),
            Some("packages/a/child"),
            None,
        ),
        (
            "nested-script",
            r#"{"name":"child","scripts":{"test":"vitest"}}"#,
            None,
            Some("packages/a/child"),
            Some("npx --no-install vitest run test/pricing.test.ts"),
        ),
    ] {
        let root = ts_unique_tempdir(label)?;
        ts_write_file(
            &root.join("package.json"),
            r#"{"name":"workspace","private":true,"workspaces":["packages/*"]}"#,
        )?;
        ts_write_file(&root.join("package-lock.json"), "{}")?;
        ts_write_file(
            &root.join("packages/a/package.json"),
            r#"{"name":"a","devDependencies":{"vitest":"^3.0.0"}}"#,
        )?;
        ts_write_file(
            &root.join("packages/a/src/pricing.ts"),
            "export function applyDiscount(amount: number, threshold: number): number {\n  if (amount >= threshold) {\n    return amount - 10;\n  }\n  return amount;\n}\n",
        )?;
        let (test_dir, import_path) = if label.starts_with("sibling") {
            (root.join("packages/b"), "../../a/src/pricing.ts")
        } else {
            (root.join("packages/a/child"), "../../src/pricing.ts")
        };
        ts_write_file(&test_dir.join("package.json"), package_json)?;
        if let Some(config) = config {
            ts_write_file(&test_dir.join(config), "export default {};\n")?;
        }
        ts_write_file(
            &test_dir.join("test/pricing.test.ts"),
            &format!(
                "import {{ expect, it }} from 'vitest';\nimport {{ applyDiscount }} from '{import_path}';\nit('applies discount', () => {{\n  expect(applyDiscount(100, 50)).toBe(90);\n}});\n"
            ),
        )?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[ChangedFile {
                path: PathBuf::from("packages/a/src/pricing.ts"),
                added_lines: vec![crate::analysis::diff::ChangedLine {
                    line: 2,
                    new_side_line: 2,
                    text: "  if (amount >= threshold) {".to_string(),
                }],
                removed_lines: Vec::new(),
            }],
        )?;
        let finding = result
            .findings
            .iter()
            .find(|finding| {
                crate::domain::typescript_script_preview_related_test(finding)
                    .is_some_and(|related| related.file.ends_with("test/pricing.test.ts"))
            })
            .ok_or_else(|| format!("{label}: expected a finding for the related test"))?;
        let package_root = finding
            .evidence
            .iter()
            .find_map(|line| line.strip_prefix("typescript_package_root: "));
        let command = finding
            .evidence
            .iter()
            .find_map(|line| line.strip_prefix("typescript_verify_command: "));
        if package_root != expected_root {
            return Err(format!(
                "{label}: package root must be {expected_root:?}, got {package_root:?}: {:?}",
                finding.evidence
            ));
        }
        if command != expected_command {
            return Err(format!(
                "{label}: command must be {expected_command:?}, got {command:?}: {:?}",
                finding.evidence
            ));
        }
        // A finding without a command keeps `verify_command` in the missing
        // actionability list, so the gap stays visible instead of being
        // reported as a resolved field.
        let missing = finding
            .evidence
            .iter()
            .find_map(|line| line.strip_prefix("missing_actionability_fields: "));
        if expected_command.is_none()
            && !missing.is_some_and(|fields| fields.contains("verify_command"))
        {
            return Err(format!(
                "{label}: a finding without a command must keep verify_command missing: {missing:?}"
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(())
}
