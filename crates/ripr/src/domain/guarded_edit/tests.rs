#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "domain"))]
type Mutation = (
    &'static str,
    GuardedEditUnavailableReason,
    Box<dyn Fn(&mut serde_json::Value)>,
);

use super::*;
use crate::domain::CanonicalItemId;

fn sample_input() -> GuardedEditBuildInput {
    GuardedEditBuildInput {
        identity: GuardedEditIdentity {
            workspace_identity: Some("ws:demo".to_string()),
            repository_head: Some("abc123".to_string()),
            input_identity: Some("input:1".to_string()),
            snapshot_identity: Some("snap:1".to_string()),
            config_identity: Some("cfg:1".to_string()),
            base_revision: Some("base:1".to_string()),
        },
        canonical_item: CanonicalItemId::from_canonical_gap_id("gap:67f9714ba37b3967").ok(),
        seam_id: Some("seam:demo".to_string()),
        instruction_semantic_id: None,
        instruction_instance_id: None,
        test_selector: "tests/demo.rs::rejects_self_game".to_string(),
        test_file: "tests/demo.rs".to_string(),
        assertion_range: NegotiatedSourceRange {
            start_line: 10,
            start_character: 4,
            end_line: 10,
            end_character: 29,
        },
        original_source_text: Some("assert!(result.is_err());".to_string()),
        document_version: Some(3),
        exact_replacement_text: "assert_eq!(result, Err(StandingsError::SelfGame));".to_string(),
        parse_validation_status: GuardedEditValidationStatus::Passed,
        format_validation_status: GuardedEditValidationStatus::Passed,
        allowed_edit_surface: vec!["tests/demo.rs".to_string()],
        must_not_change: vec!["src/standings.rs".to_string()],
        verification_command_refs: vec!["ripr agent verify --phase after".to_string()],
        receipt_command_refs: vec!["ripr agent receipt --phase after".to_string()],
        ambiguous_fix_site: false,
        required_import: false,
        preview_or_static_limitation: false,
        stale_snapshot: false,
        production_file_target: false,
        multi_file_edit: false,
    }
}

#[test]
fn fix_instruction_guarded_edit_builds_broad_error_precondition() -> Result<(), String> {
    let precondition = try_build_exact_test_edit_precondition(&sample_input())
        .map_err(|unavailable| format!("{unavailable:?}"))?;
    assert_eq!(
        precondition.schema_version,
        EXACT_TEST_EDIT_PRECONDITION_SCHEMA_VERSION
    );
    assert!(
        precondition
            .edit_instruction_id
            .as_str()
            .starts_with("edit-instruction:")
    );
    assert_eq!(precondition.test_file, "tests/demo.rs");
    assert!(precondition.required_client_capability.workspace_edit);
    assert!(
        precondition
            .required_client_capability
            .ripr_editor_guarded_test_edit
    );
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_boundary_value_fixture() -> Result<(), String> {
    let mut input = sample_input();
    input.test_selector = "tests/pricing.rs::boundary_equality".to_string();
    input.test_file = "tests/pricing.rs".to_string();
    input.original_source_text = Some("assert_eq!(total, 50);".to_string());
    input.assertion_range.end_character = 26;
    input.exact_replacement_text = "assert_eq!(total, discount_threshold);".to_string();
    input.allowed_edit_surface = vec!["tests/pricing.rs".to_string()];
    let precondition = try_build_exact_test_edit_precondition(&input)
        .map_err(|unavailable| format!("{unavailable:?}"))?;
    assert_eq!(
        precondition.exact_replacement_text,
        input.exact_replacement_text
    );
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_fail_closed_reason_fixture() -> Result<(), String> {
    let mut input = sample_input();
    input.ambiguous_fix_site = true;
    match try_build_exact_test_edit_precondition(&input) {
        Err(unavailable) => {
            assert_eq!(
                unavailable.reason,
                GuardedEditUnavailableReason::AmbiguousFixSite
            );
        }
        Ok(_) => return Err("expected unavailable".to_string()),
    }
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_corpus_cases() -> Result<(), String> {
    let corpus_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/boundary_gap/expected/guarded-edit-precondition/corpus.json");
    let raw =
        std::fs::read_to_string(&corpus_path).map_err(|error| format!("read corpus: {error}"))?;
    let corpus: serde_json::Value =
        serde_json::from_str(&raw).map_err(|error| format!("parse corpus: {error}"))?;
    let cases = corpus
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "corpus missing cases".to_string())?;
    for case in cases {
        let id = case
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("<missing-id>");
        let expect = case
            .get("expect")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("{id}: missing expect"))?;
        let input_value = case
            .get("input")
            .ok_or_else(|| format!("{id}: missing input"))?;
        let input: GuardedEditBuildInput = serde_json::from_value(input_value.clone())
            .map_err(|error| format!("{id}: input decode: {error}"))?;
        match expect {
            "precondition" => {
                let built = try_build_exact_test_edit_precondition(&input)
                    .map_err(|unavailable| format!("{id}: {unavailable:?}"))?;
                let expected = case
                    .get("precondition")
                    .ok_or_else(|| format!("{id}: missing precondition"))?;
                let built_value = serde_json::to_value(&built)
                    .map_err(|error| format!("{id}: encode built: {error}"))?;
                // The expected identity and digest are literals derived by a
                // transliteration of RIPR-SPEC-0320, never copied from
                // this build's output, so a hash that stops binding an input
                // shows up as drift.
                for key in [
                    "schema_version",
                    "edit_instruction_id",
                    "original_source_digest",
                    "test_file",
                    "exact_replacement_text",
                    "test_selector",
                ] {
                    if expected.get(key).is_none() {
                        return Err(format!("{id}: corpus missing `{key}`"));
                    }
                    if built_value.get(key) != expected.get(key) {
                        return Err(format!("{id}: field `{key}` drift"));
                    }
                }
                built.validate().map_err(|unavailable| {
                    format!("{id}: built precondition invalid: {unavailable:?}")
                })?;
            }
            "invalid_precondition" => {
                let built = try_build_exact_test_edit_precondition(&input)
                    .map_err(|e| format!("{id}: setup: {e:?}"))?;
                let mut value = serde_json::to_value(built).map_err(|e| e.to_string())?;
                let overrides = case["overrides"]
                    .as_object()
                    .ok_or_else(|| format!("{id}: overrides missing"))?;
                for (key, replacement) in overrides {
                    value[key] = replacement.clone();
                }
                let decoded: ExactTestEditPrecondition =
                    serde_json::from_value(value).map_err(|e| e.to_string())?;
                let expected = case["reason"]
                    .as_str()
                    .ok_or_else(|| format!("{id}: reason missing"))?;
                assert_eq!(
                    decoded.validate().err().map(|e| e.reason.as_str()),
                    Some(expected),
                    "{id}"
                );
            }
            "unavailable" => {
                let unavailable = match try_build_exact_test_edit_precondition(&input) {
                    Err(unavailable) => unavailable,
                    Ok(_) => return Err(format!("{id}: expected unavailable")),
                };
                let expected_reason = case
                    .get("reason")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| format!("{id}: missing reason"))?;
                assert_eq!(unavailable.reason.as_str(), expected_reason, "{id}");
            }
            other => return Err(format!("{id}: unknown expect `{other}`")),
        }
    }
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_rejects_stale_and_production_targets() -> Result<(), String> {
    let mut stale = sample_input();
    stale.stale_snapshot = true;
    match try_build_exact_test_edit_precondition(&stale) {
        Err(unavailable) => assert_eq!(
            unavailable.reason,
            GuardedEditUnavailableReason::StaleSnapshot
        ),
        Ok(_) => return Err("expected stale unavailable".to_string()),
    }
    let mut production = sample_input();
    production.production_file_target = true;
    match try_build_exact_test_edit_precondition(&production) {
        Err(unavailable) => assert_eq!(
            unavailable.reason,
            GuardedEditUnavailableReason::ProductionFileTarget
        ),
        Ok(_) => return Err("expected production unavailable".to_string()),
    }
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_absent_document_version_never_verifies() -> Result<(), String> {
    let precondition = try_build_exact_test_edit_precondition(&sample_input())
        .map_err(|unavailable| format!("{unavailable:?}"))?;
    // Current document version unknown: refuse.
    match verify_document_version(&precondition, None) {
        Err(unavailable)
            if unavailable.reason == GuardedEditUnavailableReason::DocumentVersionMismatch => {}
        other => return Err(format!("expected mismatch for unknown current: {other:?}")),
    }
    // RIPR-SPEC-0320 Behavior: an absent precondition version never verifies.
    // Mint without a version through the real builder, preserving v1 behavior.
    let mut input = sample_input();
    input.document_version = None;
    let unversioned =
        try_build_exact_test_edit_precondition(&input).map_err(|e| format!("{e:?}"))?;
    for current in [None, Some(3)] {
        match verify_document_version(&unversioned, current) {
            Err(unavailable)
                if unavailable.reason == GuardedEditUnavailableReason::DocumentVersionMismatch => {}
            other => return Err(format!("expected mismatch for {current:?}: {other:?}")),
        }
    }
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_range_must_cover_the_retained_text() -> Result<(), String> {
    let range = |sl, sc, el, ec| NegotiatedSourceRange {
        start_line: sl,
        start_character: sc,
        end_line: el,
        end_character: ec,
    };
    // Single line, UTF-16 units: U+1D11E is two units, U+00E9 one.
    assert!(range(2, 4, 2, 29).covers_text("assert!(result.is_err());"));
    assert!(!range(2, 4, 2, 28).covers_text("assert!(result.is_err());"));
    assert!(!range(2, 4, 2, 30).covers_text("assert!(result.is_err());"));
    assert!(range(0, 0, 0, 3).covers_text("\u{1d11e}\u{e9}"));
    assert!(!range(0, 0, 0, 2).covers_text("\u{1d11e}\u{e9}"));
    // Multi-line: one line per break, ends at the last line's width.
    assert!(range(1, 4, 3, 2).covers_text("a(\n  b,\n);"));
    assert!(!range(1, 4, 2, 2).covers_text("a(\n  b,\n);"));
    assert!(!range(1, 4, 3, 3).covers_text("a(\n  b,\n);"));
    // The builder refuses with the named reason, in both directions.
    for end in [28, 30] {
        let mut input = sample_input();
        input.assertion_range.end_character = end;
        assert_eq!(
            reason_of(&input)?,
            GuardedEditUnavailableReason::SourceTextMismatch,
            "end_character {end}"
        );
    }
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_document_and_source_checks() -> Result<(), String> {
    let precondition = try_build_exact_test_edit_precondition(&sample_input())
        .map_err(|unavailable| format!("{unavailable:?}"))?;
    verify_document_version(&precondition, Some(3))
        .map_err(|unavailable| format!("doc ok: {unavailable:?}"))?;
    assert_eq!(
        verify_document_version(&precondition, Some(4))
            .err()
            .map(|e| e.reason),
        Some(GuardedEditUnavailableReason::DocumentVersionMismatch)
    );
    verify_source_text(&precondition, "assert!(result.is_err());")
        .map_err(|unavailable| format!("text ok: {unavailable:?}"))?;
    assert_eq!(
        verify_source_text(&precondition, "assert!(result.is_ok());")
            .err()
            .map(|e| e.reason),
        Some(GuardedEditUnavailableReason::SourceTextMismatch)
    );
    client_supports_guarded_edit(true, true).map_err(|e| format!("{e:?}"))?;
    assert_eq!(
        client_supports_guarded_edit(true, false)
            .err()
            .map(|e| e.reason),
        Some(GuardedEditUnavailableReason::ClientCapabilityMissing)
    );
    Ok(())
}

fn built() -> Result<ExactTestEditPrecondition, String> {
    try_build_exact_test_edit_precondition(&sample_input())
        .map_err(|unavailable| format!("{unavailable:?}"))
}

fn id_of(input: &GuardedEditBuildInput) -> Result<String, String> {
    try_build_exact_test_edit_precondition(input)
        .map(|p| p.edit_instruction_id.as_str().to_string())
        .map_err(|unavailable| format!("{unavailable:?}"))
}

fn reason_of(input: &GuardedEditBuildInput) -> Result<GuardedEditUnavailableReason, String> {
    match try_build_exact_test_edit_precondition(input) {
        Err(unavailable) => Ok(unavailable.reason),
        Ok(_) => Err("expected unavailable".to_string()),
    }
}

/// The identity is snapshot-bound (identity/catalog.rs): every governed
/// input changes it, each perturbation on its own.
#[test]
fn fix_instruction_guarded_edit_id_binds_every_governed_input() -> Result<(), String> {
    let baseline = id_of(&sample_input())?;
    assert_eq!(baseline, id_of(&sample_input())?, "deterministic");
    type Perturb = (&'static str, fn(&mut GuardedEditBuildInput));
    let perturbations: Vec<Perturb> = vec![
        ("document_version", |i| i.document_version = Some(4)),
        ("document_version removed", |i| i.document_version = None),
        ("instruction_instance_id", |i| {
            i.instruction_instance_id =
                InstructionInstanceId::parse("instruction-instance:abc").ok();
        }),
        ("instruction_semantic_id", |i| {
            i.instruction_semantic_id =
                InstructionSemanticId::parse("instruction-semantic:abc").ok();
        }),
        ("workspace_identity", |i| {
            i.identity.workspace_identity = Some("ws:other".into())
        }),
        ("repository_head", |i| {
            i.identity.repository_head = Some("def456".into())
        }),
        ("input_identity", |i| {
            i.identity.input_identity = Some("input:2".into())
        }),
        ("snapshot_identity", |i| {
            i.identity.snapshot_identity = Some("snap:2".into())
        }),
        ("config_identity", |i| {
            i.identity.config_identity = Some("cfg:2".into())
        }),
        ("base_revision", |i| {
            i.identity.base_revision = Some("base:2".into())
        }),
        ("snapshot_identity removed", |i| {
            i.identity.snapshot_identity = None
        }),
        ("seam_id", |i| i.seam_id = Some("seam:other".into())),
        ("range", |i| {
            i.assertion_range.start_character = 5;
            i.assertion_range.end_character = 30;
        }),
        ("replacement", |i| {
            i.exact_replacement_text = "assert_eq!(a, b);".into()
        }),
        ("original text", |i| {
            i.original_source_text = Some("assert!(other.is_err());".into());
            i.assertion_range.end_character = 28;
        }),
        ("test_selector", |i| {
            i.test_selector = "tests/demo.rs::other".into()
        }),
    ];
    for (name, perturb) in perturbations {
        let mut input = sample_input();
        perturb(&mut input);
        let changed = id_of(&input)?;
        assert_ne!(changed, baseline, "id must change when {name} changes");
    }
    // An absent optional input is not the same as an empty one.
    let mut empty = sample_input();
    empty.identity.config_identity = Some(String::new());
    let mut absent = sample_input();
    absent.identity.config_identity = None;
    assert_ne!(id_of(&empty)?, id_of(&absent)?, "empty vs absent");
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_requires_passed_validation_evidence() -> Result<(), String> {
    for (name, parse, format, expected) in [
        (
            "parse not run",
            GuardedEditValidationStatus::NotRun,
            GuardedEditValidationStatus::Passed,
            GuardedEditUnavailableReason::SourcePreconditionMissing,
        ),
        (
            "format not run",
            GuardedEditValidationStatus::Passed,
            GuardedEditValidationStatus::NotRun,
            GuardedEditUnavailableReason::SourcePreconditionMissing,
        ),
        (
            "parse failed",
            GuardedEditValidationStatus::Failed,
            GuardedEditValidationStatus::Passed,
            GuardedEditUnavailableReason::ParseValidationFailed,
        ),
        (
            "format failed",
            GuardedEditValidationStatus::Passed,
            GuardedEditValidationStatus::Failed,
            GuardedEditUnavailableReason::FormatValidationFailed,
        ),
    ] {
        let mut input = sample_input();
        input.parse_validation_status = parse;
        input.format_validation_status = format;
        assert_eq!(reason_of(&input)?, expected, "{name}");
    }
    // Omitted fields default to NotRun and must not mint (serde default).
    let omitted: GuardedEditBuildInput = serde_json::from_value(serde_json::json!({
        "test_selector": "tests/demo.rs::t",
        "test_file": "tests/demo.rs",
        "original_source_text": "assert!(x);",
        "exact_replacement_text": "assert_eq!(x, 1);",
        "allowed_edit_surface": ["tests/demo.rs"],
        "must_not_change": ["src/lib.rs"],
        "verification_command_refs": ["v"],
        "receipt_command_refs": ["r"],
    }))
    .map_err(|error| error.to_string())?;
    assert_eq!(
        reason_of(&omitted)?,
        GuardedEditUnavailableReason::SourcePreconditionMissing,
        "omitted validation fields"
    );
    Ok(())
}

/// A decoded or mutated precondition is held to the builder's rules.
#[test]
fn fix_instruction_guarded_edit_decoded_dto_is_validated_like_the_builder() -> Result<(), String> {
    let valid = serde_json::to_value(built()?).map_err(|e| e.to_string())?;
    let decode =
        |mutate: &dyn Fn(&mut serde_json::Value)| -> Result<ExactTestEditPrecondition, String> {
            let mut value = valid.clone();
            mutate(&mut value);
            serde_json::from_value(value).map_err(|e| e.to_string())
        };
    decode(&|_| {})?
        .validate()
        .map_err(|unavailable| format!("unmutated decode must validate: {unavailable:?}"))?;
    let mutations: Vec<Mutation> = vec![
        (
            "production test_file and surface",
            GuardedEditUnavailableReason::OutsideAllowedEditSurface,
            Box::new(|v| {
                v["test_file"] = "src/lib.rs".into();
                v["allowed_edit_surface"] = serde_json::json!(["src/lib.rs"]);
            }),
        ),
        (
            "traversal test_file",
            GuardedEditUnavailableReason::OutsideAllowedEditSurface,
            Box::new(|v| {
                v["test_file"] = "tests/../src/lib.rs".into();
                v["allowed_edit_surface"] = serde_json::json!(["tests/../src/lib.rs"]);
            }),
        ),
        (
            "parse failed",
            GuardedEditUnavailableReason::ParseValidationFailed,
            Box::new(|v| v["parse_validation_status"] = "failed".into()),
        ),
        (
            "format failed",
            GuardedEditUnavailableReason::FormatValidationFailed,
            Box::new(|v| v["format_validation_status"] = "failed".into()),
        ),
        (
            "parse not run",
            GuardedEditUnavailableReason::SourcePreconditionMissing,
            Box::new(|v| v["parse_validation_status"] = "not_run".into()),
        ),
        (
            "format not run",
            GuardedEditUnavailableReason::SourcePreconditionMissing,
            Box::new(|v| v["format_validation_status"] = "not_run".into()),
        ),
        (
            "empty selector",
            GuardedEditUnavailableReason::SourcePreconditionMissing,
            Box::new(|v| v["test_selector"] = "  ".into()),
        ),
        (
            "workspace_edit disabled",
            GuardedEditUnavailableReason::ClientCapabilityMissing,
            Box::new(|v| {
                v["required_client_capability"]["workspace_edit"] = false.into();
            }),
        ),
        (
            "guarded edit capability disabled",
            GuardedEditUnavailableReason::ClientCapabilityMissing,
            Box::new(|v| {
                v["required_client_capability"]["ripr_editor_guarded_test_edit"] = false.into();
            }),
        ),
        (
            "replacement changed under a minted id",
            GuardedEditUnavailableReason::SourcePreconditionMissing,
            Box::new(|v| {
                v["exact_replacement_text"] = "assert!(true);".into();
            }),
        ),
        (
            "document_version changed under a minted id",
            GuardedEditUnavailableReason::SourcePreconditionMissing,
            Box::new(|v| v["document_version"] = 9.into()),
        ),
        (
            "snapshot identity changed under a minted id",
            GuardedEditUnavailableReason::SourcePreconditionMissing,
            Box::new(|v| {
                v["identity"]["snapshot_identity"] = "snap:other".into();
            }),
        ),
        (
            "range one short of the retained text",
            GuardedEditUnavailableReason::SourceTextMismatch,
            Box::new(|v| v["assertion_range"]["end_character"] = 28.into()),
        ),
        (
            "range one long for the retained text",
            GuardedEditUnavailableReason::SourceTextMismatch,
            Box::new(|v| v["assertion_range"]["end_character"] = 30.into()),
        ),
        (
            "digest malformed",
            GuardedEditUnavailableReason::SourcePreconditionMissing,
            Box::new(|v| v["original_source_digest"] = "sha256:xyz".into()),
        ),
        (
            "digest mismatches retained text",
            GuardedEditUnavailableReason::SourceTextMismatch,
            Box::new(|v| {
                v["original_source_digest"] = sha256_digest("something else").into();
            }),
        ),
        (
            "two edit surfaces",
            GuardedEditUnavailableReason::OutsideAllowedEditSurface,
            Box::new(|v| {
                v["allowed_edit_surface"] = serde_json::json!(["tests/demo.rs", "tests/other.rs"]);
            }),
        ),
    ];
    for (name, expected, mutate) in mutations {
        let decoded = decode(&*mutate)?;
        assert_eq!(
            decoded.validate().err().map(|e| e.reason),
            Some(expected),
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_decoded_path_is_canonical() -> Result<(), String> {
    for path in [
        "tests\\demo.rs",
        " tests/demo.rs",
        "tests/demo.rs ",
        "tests/./demo.rs",
        "tests/../tests/demo.rs",
        "/tests/demo.rs",
    ] {
        let mut value = serde_json::to_value(built()?).map_err(|e| e.to_string())?;
        value["test_file"] = path.into();
        value["allowed_edit_surface"] = serde_json::json!([path]);
        let decoded: ExactTestEditPrecondition =
            serde_json::from_value(value).map_err(|e| e.to_string())?;
        assert_eq!(
            decoded.validate().err().map(|e| e.reason),
            Some(GuardedEditUnavailableReason::OutsideAllowedEditSurface),
            "{path}"
        );
    }
    // Producer input may use native separators, but the minted DTO is canonical.
    let mut input = sample_input();
    input.test_file = "tests\\demo.rs".into();
    input.allowed_edit_surface = vec![input.test_file.clone()];
    let normalized =
        try_build_exact_test_edit_precondition(&input).map_err(|e| format!("{e:?}"))?;
    assert_eq!(normalized, built()?);
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_lsp_line_breaks() -> Result<(), String> {
    for text in ["a\rb", "a\r\nb", "a\nb", "a\r\n"] {
        let width = if text.ends_with('b') { 1 } else { 0 };
        let range = NegotiatedSourceRange {
            start_line: 2,
            start_character: 4,
            end_line: 3,
            end_character: width,
        };
        assert!(range.covers_text(text), "{text:?}");
        let mut input = sample_input();
        input.original_source_text = Some(text.into());
        input.assertion_range = range;
        let dto = try_build_exact_test_edit_precondition(&input)
            .map_err(|e| format!("{text:?}: {e:?}"))?;
        dto.validate().map_err(|e| format!("{e:?}"))?;
        let wrong = NegotiatedSourceRange {
            start_line: 2,
            start_character: 4,
            end_line: 2,
            end_character: 4 + text.encode_utf16().count() as u32,
        };
        assert!(!wrong.covers_text(text), "must count line break: {text:?}");
    }
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_advisory_refs_do_not_change_identity() -> Result<(), String> {
    // RIPR-SPEC-0320 Identity: v1 identifies the exact source replacement,
    // not the surrounding advisory envelope or permission to execute it.
    let baseline = built()?;
    for field in [
        "must_not_change",
        "verification_command_refs",
        "receipt_command_refs",
    ] {
        let mut value = serde_json::to_value(&baseline).map_err(|e| e.to_string())?;
        value[field] = serde_json::json!(["different advisory reference"]);
        let decoded: ExactTestEditPrecondition =
            serde_json::from_value(value).map_err(|e| e.to_string())?;
        decoded.validate().map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            decoded.edit_instruction_id, baseline.edit_instruction_id,
            "{field}"
        );
    }
    Ok(())
}

#[test]
fn fix_instruction_guarded_edit_test_path_must_be_a_contained_rust_test_source() {
    for accepted in [
        "tests/demo.rs",
        "crates/ripr/tests/demo.rs",
        "tests\\demo.rs",
    ] {
        assert!(is_recognized_rust_test_source_file(accepted), "{accepted}");
    }
    // A drive-prefixed path, built so the literal is not a local path.
    let drive_prefixed = format!("{}:/tests/demo.rs", 'C');
    assert!(!is_recognized_rust_test_source_file(&drive_prefixed));
    for rejected in [
        "tests/../src/lib.rs",
        "tests/readme.md",
        "../other/tests/demo.rs",
        "/tests/demo.rs",
        "tests//demo.rs",
        "tests/./demo.rs",
        "tests/",
        "tests",
        "",
        "src/lib.rs",
        "mytests/demo.rs",
        "src/widget_test.rs",
        "src/widget_tests.rs",
        "tests/.rs",
    ] {
        assert!(!is_recognized_rust_test_source_file(rejected), "{rejected}");
    }
}

#[test]
fn fix_instruction_guarded_edit_digest_only_representation_verifies_against_the_digest()
-> Result<(), String> {
    let full = built()?;
    // Text and digest retained.
    verify_source_text(&full, "assert!(result.is_err());")
        .map_err(|unavailable| format!("text present: {unavailable:?}"))?;
    assert_eq!(
        verify_source_text(&full, "assert!(result.is_ok());")
            .err()
            .map(|e| e.reason),
        Some(GuardedEditUnavailableReason::SourceTextMismatch)
    );
    // Only the digest retained (the passive representation).
    let mut digest_only = full.clone();
    digest_only.original_source_text = None;
    digest_only
        .validate()
        .map_err(|unavailable| format!("digest-only must validate: {unavailable:?}"))?;
    verify_source_text(&digest_only, "assert!(result.is_err());")
        .map_err(|unavailable| format!("digest-only match: {unavailable:?}"))?;
    assert_eq!(
        verify_source_text(&digest_only, "assert!(result.is_ok());")
            .err()
            .map(|u| u.reason),
        Some(GuardedEditUnavailableReason::SourceTextMismatch)
    );
    // A malformed retained digest never verifies.
    let mut malformed = digest_only.clone();
    malformed.original_source_digest = Some("sha256:00".to_string());
    assert_eq!(
        malformed.validate().err().map(|e| e.reason),
        Some(GuardedEditUnavailableReason::SourcePreconditionMissing)
    );
    assert_eq!(
        verify_source_text(&malformed, "assert!(result.is_err());")
            .err()
            .map(|e| e.reason),
        Some(GuardedEditUnavailableReason::SourceTextMismatch)
    );
    // Neither retained: nothing to verify against.
    let mut neither = digest_only;
    neither.original_source_digest = None;
    assert_eq!(
        verify_source_text(&neither, "x").err().map(|u| u.reason),
        Some(GuardedEditUnavailableReason::SourcePreconditionMissing)
    );
    Ok(())
}
