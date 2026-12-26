//! Perl adapter tests.
//!
//! Extracted from perl.rs as part of Campaign 31 PR 2 (the behaviour-preserving
//! monolith split). The tests are moved verbatim; the parent perl.rs now carries
//! only the production (cfg-test-gated) adapter code.

use super::*;
use crate::domain::RelatedTestMiss;

pub(super) fn complete_perl_actionability_context() -> PerlActionabilityContext {
    PerlActionabilityContext {
        receipt_command: Some(
            [
                "ripr",
                "agent",
                "receipt",
                "--root",
                ".",
                "--verify-json",
                "target/ripr/workflow/agent-verify.json",
                "--seam-id",
                "perl-gap",
                "--json",
            ]
            .into_iter()
            .map(str::to_string)
            .collect(),
        ),
        allowed_edit_boundaries: vec!["t/app.t".to_string()],
        forbidden_edit_boundaries: vec![
            "lib/My/App.pm".to_string(),
            "badges/ripr-plus.json".to_string(),
        ],
        stop_if: vec![
            "perl-lsp packet status changes".to_string(),
            "related test no longer reaches owner".to_string(),
        ],
        must_not_change: vec![
            "do not edit Perl production code".to_string(),
            "do not add suppressions or intent ledger entries".to_string(),
        ],
    }
}

fn command_args(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_string()).collect()
}

/// A default `AnalysisOptions` for packet-parsing tests: a throwaway temp
/// root, no base/diff. Coherence checks pass (no consumer base to compare
/// against); freshness checks no-op (no source files exist on disk under the
/// temp root, so the loop skips each file).
pub(super) fn packet_test_options() -> crate::analysis::AnalysisOptions {
    use crate::analysis::{AnalysisMode, AnalysisOptions};
    AnalysisOptions {
        root: std::env::temp_dir().join(format!("ripr-perl-packet-test-{}", std::process::id())),
        base: None,
        diff_file: None,
        mode: AnalysisMode::Draft,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    }
}

/// Convenience wrapper: consume a packet text with the default test options.
pub(super) fn consume(packet_text: &str) -> Result<PerlFactPacket, String> {
    PerlAdapter.consume_fact_packet(packet_text, &packet_test_options())
}

fn blocking_boundary_kind_cases() -> [(BoundaryKind, &'static str); 15] {
    [
        (BoundaryKind::DynamicDispatch, "dynamic_dispatch"),
        (
            BoundaryKind::ModuleResolutionUnknown,
            "module_resolution_unknown",
        ),
        (BoundaryKind::GeneratedSymbol, "generated_symbol"),
        (BoundaryKind::RoleComposition, "role_composition"),
        (
            BoundaryKind::MonkeypatchOrSymbolPatch,
            "monkeypatch_or_symbol_patch",
        ),
        (BoundaryKind::EvalOrStringCode, "eval_or_string_code"),
        (BoundaryKind::SymbolTableMutation, "symbol_table_mutation"),
        (BoundaryKind::FrameworkIndirection, "framework_indirection"),
        (BoundaryKind::UnknownHelper, "unknown_helper"),
        (BoundaryKind::UnsupportedSyntax, "unsupported_syntax"),
        (BoundaryKind::MissingTestRunner, "missing_test_runner"),
        (BoundaryKind::MissingDiffOwner, "missing_diff_owner"),
        (BoundaryKind::PacketIncomplete, "packet_incomplete"),
        (BoundaryKind::PartialEmitter, "partial_emitter"),
        (BoundaryKind::Unknown, "unknown"),
    ]
}

fn blocking_limitation_kind_labels() -> [&'static str; 16] {
    [
        "dynamic_dispatch",
        "module_resolution_unknown",
        "generated_symbol",
        "role_composition",
        "monkeypatch_or_symbol_patch",
        "eval_or_string_code",
        "symbol_table_mutation",
        "framework_indirection",
        "unknown_helper",
        "unsupported_syntax",
        "missing_test_runner",
        "missing_diff_owner",
        "narrowed_representation",
        "packet_incomplete",
        "partial_emitter",
        "unknown",
    ]
}

#[test]
fn perl_strict_command_guards_accept_only_bounded_verify_and_receipt_shapes() {
    assert!(is_verify_command(&command_args(&["prove", "t/app.t"])));
    assert!(is_verify_command(&command_args(&[
        "yath",
        "test",
        "t/app_test2.t"
    ])));
    assert!(is_verify_command(&command_args(&[
        "carton",
        "exec",
        "prove",
        "t/app_exception.t"
    ])));
    assert!(is_verify_command(&command_args(&[
        "dzil",
        "test",
        "--test",
        "t/app_fatal.t"
    ])));
    assert!(!is_verify_command(&command_args(&["cargo", "test"])));
    assert!(!is_verify_command(&command_args(&[
        "prove",
        "../outside.t"
    ])));
    assert!(!is_verify_command(&command_args(&[
        "prove", "t/app.t", "&&"
    ])));

    assert!(is_receipt_command(&command_args(&[
        "ripr",
        "agent",
        "receipt",
        "--root",
        ".",
        "--verify-json",
        "target/ripr/workflow/agent-verify.json",
        "--seam-id",
        "perl-gap",
        "--json",
    ])));
    assert!(is_receipt_command(&command_args(&[
        "cargo",
        "run",
        "-p",
        "ripr",
        "--",
        "agent",
        "receipt",
        "--verify-json",
        "target/ripr/workflow/agent-verify.json",
        "--seam-id",
        "perl-gap",
        "--test",
        "t/app.t",
        "--command",
        "prove",
        "--out",
        "target/ripr/reports/agent-receipt.json",
        "--json",
    ])));
    assert!(!is_receipt_command(&command_args(&[
        "ripr",
        "agent",
        "receipt",
        "--root",
        "../outside",
        "--verify-json",
        "target/ripr/workflow/agent-verify.json",
        "--seam-id",
        "perl-gap",
        "--json",
    ])));
    assert!(!is_receipt_command(&command_args(&[
        "ripr",
        "agent",
        "receipt",
        "--verify-json",
        "../agent-verify.json",
        "--seam-id",
        "perl-gap",
        "--json",
    ])));
    assert!(!is_receipt_command(&command_args(&[
        "ripr",
        "agent",
        "receipt",
        "--verify-json",
        "target/ripr/workflow/agent-verify.json",
        "--json",
    ])));
    assert!(!is_receipt_command(&command_args(&[
        "ripr",
        "agent",
        "receipt",
        "--verify-json",
        "target/ripr/workflow/agent-verify.json",
        "--seam-id",
        "--json",
        "--json",
    ])));

    assert!(is_safe_repo_relative_path(
        "target/ripr/reports/agent-receipt.json"
    ));
    assert!(!is_safe_repo_relative_path("../outside.pm"));
    assert!(!is_safe_repo_relative_path("crate:outside.pm"));
    assert!(!is_safe_repo_relative_path("t\\app.t"));
}

#[test]
fn perl_fact_packet_adapter_consumes_exact_return_fixture() -> Result<(), String> {
    let packet = consume(EXACT_RETURN_PACKET)?;

    assert_eq!(packet.schema_version, crate::app::PERL_FACT_PACKET_SCHEMA);
    assert_eq!(packet.packet_status, PacketStatus::Complete);
    assert_eq!(packet.files.len(), 2);

    let owner = packet
        .owner("perl:lib/My/App.pm::My::App::discount")
        .ok_or_else(|| "missing owner fact".to_string())?;
    assert_eq!(owner.kind, OwnerKind::Sub);
    assert_eq!(owner.package.as_deref(), Some("My::App"));
    assert_eq!(owner.confidence, Confidence::High);

    let relation = packet
        .relation("relation:change:discount-return:test:threshold")
        .ok_or_else(|| "missing relation fact".to_string())?;
    assert_eq!(relation.relation_kind, RelationKind::DirectOwnerCall);
    assert_eq!(relation.reachability_hint, ReachabilityHint::Reachable);

    let command = packet
        .verify_command_for_test("test:t/app.t:test_discount_threshold")
        .ok_or_else(|| "missing verify command fact".to_string())?;
    assert_eq!(command.runner, Runner::Prove);
    assert_eq!(command.argv, ["prove", "t/app.t"]);

    Ok(())
}

#[test]
fn perl_fact_packet_adapter_accepts_v1_and_v2_schema_versions() -> Result<(), String> {
    let v1 = consume(EXACT_RETURN_PACKET)?;
    assert_eq!(v1.schema_version, crate::app::PERL_FACT_PACKET_SCHEMA);

    let v2_text = EXACT_RETURN_PACKET.replace("\"ripr-perl-facts-v1\"", "\"ripr-perl-facts-v2\"");
    let v2 = consume(&v2_text)?;
    assert_eq!(v2.schema_version, crate::app::PERL_FACT_PACKET_V2_SCHEMA);
    Ok(())
}

#[test]
fn perl_fact_packet_adapter_rejects_unknown_schema_version() -> Result<(), String> {
    let err = match consume(
        &EXACT_RETURN_PACKET.replace("\"ripr-perl-facts-v1\"", "\"ripr-perl-facts-v3\""),
    ) {
        Ok(_) => return Err("unknown schema version should fail closed".to_string()),
        Err(err) => err,
    };

    assert!(err.contains("unsupported Perl fact packet schema"));
    assert!(err.contains(crate::app::PERL_FACT_PACKET_SCHEMA));

    Ok(())
}

#[test]
fn perl_fact_packet_adapter_parses_partial_dynamic_boundary_limitation() -> Result<(), String> {
    let packet = consume(PARTIAL_DYNAMIC_BOUNDARY_PACKET)?;

    assert_eq!(packet.packet_status, PacketStatus::Partial);
    assert_eq!(packet.dynamic_boundaries.len(), 1);
    assert_eq!(
        packet.dynamic_boundaries[0].kind,
        BoundaryKind::DynamicDispatch
    );
    assert_eq!(packet.limitations.len(), 1);
    assert_eq!(packet.limitations[0].kind, "dynamic_dispatch");
    assert!(
        packet
            .verify_command_for_test("test:t/app.t:test_dynamic_discount")
            .is_none(),
        "partial dynamic-boundary fixture must not invent a verify command"
    );

    Ok(())
}

#[test]
fn perl_diff_projection_keeps_partial_packet_incomplete() -> Result<(), String> {
    let packet_path = std::env::temp_dir().join(format!(
        "ripr-perl-partial-projection-{}.json",
        std::process::id()
    ));
    std::fs::write(
        &packet_path,
        bless_fingerprint(PARTIAL_DYNAMIC_BOUNDARY_PACKET),
    )
    .map_err(|error| error.to_string())?;
    let mut options = packet_test_options();
    options.perl_facts_path = Some(packet_path.clone());
    let result = PerlAdapter.analyze_diff(&options, &OraclePolicy::default(), &[])?;
    assert_eq!(result.limitations.len(), 1);
    assert_eq!(
        result.limitations[0].kind,
        AnalysisLimitationKind::LanguageScopeUnsupported
    );
    assert!(
        result.limitations[0]
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("packet partial"))
    );
    std::fs::remove_file(packet_path).map_err(|error| error.to_string())?;
    Ok(())
}

/// #3668 review: a Partial fact packet analyzed in repo mode retains its
/// findings but must disclose the partial run through `partial_reason`,
/// so the pipeline records a partial `LanguageRun` and gates fail
/// closed on the truncated denominator.
#[test]
fn perl_repo_projection_discloses_partial_packet() -> Result<(), String> {
    let packet_path = std::env::temp_dir().join(format!(
        "ripr-perl-partial-repo-{}.json",
        std::process::id()
    ));
    std::fs::write(
        &packet_path,
        bless_fingerprint(PARTIAL_DYNAMIC_BOUNDARY_PACKET),
    )
    .map_err(|error| error.to_string())?;
    let mut options = packet_test_options();
    options.perl_facts_path = Some(packet_path.clone());
    let result = PerlAdapter.analyze_repo(&options, &OraclePolicy::default())?;
    assert!(
        !result.findings.is_empty(),
        "partial packet findings are retained"
    );
    let reason = result
        .partial_reason
        .as_deref()
        .ok_or("partial packet must disclose the partial run")?;
    assert!(
        reason.contains("partial"),
        "reason should name the partial packet: {reason}"
    );
    std::fs::remove_file(packet_path).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn perl_fact_packet_adapter_keeps_verify_command_as_fact_not_result() -> Result<(), String> {
    let packet = consume(EXACT_RETURN_PACKET)?;
    let command = packet
        .verify_command_for_test("test:t/app.t:test_discount_threshold")
        .ok_or_else(|| "missing verify command fact".to_string())?;

    assert_eq!(command.preconditions, ["prove_on_path"]);
    assert!(
        packet
            .provenance
            .iter()
            .any(|fact| fact.provenance_id == "prov:runner:1"),
        "runner detection is provenance, not an executed result"
    );

    Ok(())
}

#[test]
fn perllsp_exporter_fixture_is_consumed_without_actionable_gap_state() -> Result<(), String> {
    let fixture = include_str!(
        "../../../../../../fixtures/perl_lsp_facts_exporter/expected/ripr-perl-facts-v1.json"
    );
    let packet = consume(fixture)?;

    assert_eq!(packet.producer.name, "perl-lsp");
    assert_eq!(packet.schema_version, crate::app::PERL_FACT_PACKET_SCHEMA);
    assert_eq!(packet.packet_status, PacketStatus::Complete);
    assert_eq!(
        packet.input.requested_fact_classes,
        ["owners", "changes", "tests", "oracles"]
    );
    assert!(
        packet
            .files
            .iter()
            .all(|file| !file.path.contains('\\') && !file.path.contains(':')),
        "exporter fixture paths must stay repo-relative"
    );

    let value: serde_json::Value = serde_json::from_str(fixture).map_err(|err| err.to_string())?;
    assert!(
        value.get("canonical_gap_id").is_none(),
        "perl-lsp packets must not emit RIPR-derived gap IDs"
    );
    assert!(
        value.get("gap_state").is_none(),
        "perl-lsp packets must not emit RIPR-derived actionability"
    );

    Ok(())
}

#[test]
fn ingestion_accepts_canonical_and_compat_perl_fact_exporters() -> Result<(), String> {
    for producer in ["perl-ripr-facts", "perllsp", "perl-lsp"] {
        let packet = EXACT_RETURN_PACKET.replace(
            "\"name\": \"perl-lsp\"",
            &format!("\"name\": \"{producer}\""),
        );
        let consumed = consume(&bless_fingerprint(&packet))?;
        assert_eq!(consumed.producer.name, producer);
    }

    Ok(())
}

#[test]
fn perl_fact_packet_adapter_preserves_source_test_and_oracle_taxonomy() -> Result<(), String> {
    let fixture = include_str!(
        "../../../../../../fixtures/perl_lsp_facts_exporter/expected/ripr-perl-source-test-oracle-facts-v1.json"
    );
    let packet = consume(fixture)?;

    assert_eq!(packet.files_with_role(FileRole::Source).len(), 1);
    assert_eq!(packet.files_with_role(FileRole::Test).len(), 6);
    assert_eq!(packet.tests_for_framework(TestFramework::TestMore).len(), 1);
    assert_eq!(packet.tests_for_framework(TestFramework::Test2V0).len(), 1);
    assert_eq!(
        packet.tests_for_framework(TestFramework::Test2Suite).len(),
        1
    );
    assert_eq!(
        packet
            .tests_for_framework(TestFramework::TestException)
            .len(),
        1
    );
    assert_eq!(
        packet.tests_for_framework(TestFramework::TestFatal).len(),
        1
    );
    assert_eq!(packet.tests_for_framework(TestFramework::Unknown).len(), 1);

    assert_eq!(
        packet.verify_command_runners(),
        BTreeSet::from([Runner::Prove, Runner::Yath, Runner::Carton, Runner::Dzil])
    );

    let strong_shapes = packet
        .strong_exact_oracles()
        .into_iter()
        .map(|oracle| oracle.kind.assertion_shape())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        strong_shapes,
        BTreeSet::from([
            "exact_return_assertion",
            "predicate_boundary_assertion",
            "exception_observer",
            "hash_or_object_field_assertion",
            "output_observer",
            "warn_observer",
            "log_observer"
        ])
    );

    let advisory_shapes = packet
        .advisory_oracles()
        .into_iter()
        .map(|oracle| oracle.kind.assertion_shape())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        advisory_shapes,
        BTreeSet::from([
            "smoke_ok",
            "mention_only",
            "dies_only",
            "unknown_helper",
            "dynamic_framework_indirection"
        ])
    );

    for kind in [
        OracleKind::SmokeOk,
        OracleKind::MentionOnly,
        OracleKind::DiesOnly,
        OracleKind::UnknownHelper,
        OracleKind::DynamicFrameworkIndirection,
    ] {
        assert!(
            packet
                .oracles_for_kind(kind)
                .iter()
                .all(|oracle| !oracle.is_strong_exact()),
            "{kind:?} must stay advisory and non-strong in Perl preview facts"
        );
    }

    let value: serde_json::Value = serde_json::from_str(fixture).map_err(|err| err.to_string())?;
    assert!(
        value.get("canonical_gap_id").is_none(),
        "Perl source/test/oracle fixture must not emit RIPR-derived gap IDs"
    );
    assert!(
        value.get("gap_state").is_none(),
        "Perl source/test/oracle fixture must not emit RIPR-derived actionability"
    );

    Ok(())
}

#[test]
fn perl_related_test_linking_classifies_reachability_and_revealability() -> Result<(), String> {
    let fixture = include_str!(
        "../../../../../../fixtures/perl_lsp_facts_exporter/expected/ripr-perl-source-test-oracle-facts-v1.json"
    );
    let packet = consume(fixture)?;

    let return_related = packet.related_test_evidence_for_change("change:lib/My/App.pm:8:return");
    assert_eq!(return_related.len(), 1);
    let return_evidence = &return_related[0];
    assert_eq!(
        return_evidence.relation_id,
        "relation:return:discount-smoke"
    );
    assert_eq!(return_evidence.test_path, "t/app.t");
    assert_eq!(return_evidence.test_name, "discount_smoke");
    assert_eq!(return_evidence.relation_kind, RelationKind::DirectOwnerCall);
    assert_eq!(
        return_evidence.reachability_hint,
        ReachabilityHint::Reachable
    );
    assert_eq!(
        return_evidence.oracle_shape.as_deref(),
        Some("exact_return_assertion")
    );
    assert_eq!(
        return_evidence.oracle_strength,
        Some(OracleStrength::StrongExact)
    );
    assert_eq!(return_evidence.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        return_evidence.verify_command.as_deref(),
        Some(&["prove".to_string(), "t/app.t".to_string()][..])
    );
    assert!(
        return_evidence
            .evidence_refs
            .contains(&"prov:relation:return".to_string())
    );
    assert!(
        return_evidence
            .evidence_refs
            .contains(&"prov:oracle:exact-return".to_string())
    );

    assert_eq!(
        packet.classify_change_from_related_tests("change:lib/My/App.pm:8:return"),
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        packet.classify_change_from_related_tests("change:lib/My/App.pm:14:predicate"),
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        packet.classify_change_from_related_tests("change:lib/My/App.pm:20:exception"),
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        packet.classify_change_from_related_tests("change:lib/My/App.pm:25:field"),
        ExposureClass::NoStaticPath,
        "unlinked Perl oracles must not imply related-test reachability"
    );

    let partial_text = fixture.replace(
        r#""packet_status": "complete""#,
        r#""packet_status": "partial""#,
    );
    let partial_packet = consume(&bless_fingerprint(&partial_text))?;
    assert_eq!(
        partial_packet.classify_change_from_related_tests("change:lib/My/App.pm:8:return"),
        ExposureClass::WeaklyExposed,
        "partial alpha packets with valid relation evidence still support draft exposure classification"
    );

    let stale_owner_text = fixture.replace(
        r#""relation_id": "relation:return:discount-smoke",
      "change_id": "change:lib/My/App.pm:8:return",
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "test_id": "test:t/app.t:discount_smoke",
      "oracle_id": "oracle:t/app.t:7:is""#,
        r#""relation_id": "relation:return:discount-smoke",
      "change_id": "change:lib/My/App.pm:8:return",
      "owner_id": "perl:lib/My/App.pm::My::App::eligible",
      "test_id": "test:t/app.t:discount_smoke",
      "oracle_id": "oracle:t/app.t:7:is""#,
    );
    let stale_owner_packet = consume(&bless_fingerprint(&stale_owner_text))?;
    assert!(
        stale_owner_packet
            .related_test_evidence_for_change("change:lib/My/App.pm:8:return")
            .is_empty(),
        "stale relation owners must not count as related-test evidence for the change"
    );
    assert_eq!(
        stale_owner_packet.classify_change_from_related_tests("change:lib/My/App.pm:8:return"),
        ExposureClass::NoStaticPath
    );

    let weak_text = fixture.replace(
        r#""relation_id": "relation:return:discount-smoke",
      "change_id": "change:lib/My/App.pm:8:return",
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "test_id": "test:t/app.t:discount_smoke",
      "oracle_id": "oracle:t/app.t:7:is""#,
        r#""relation_id": "relation:return:discount-smoke",
      "change_id": "change:lib/My/App.pm:8:return",
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "test_id": "test:t/app.t:discount_smoke",
      "oracle_id": "oracle:t/app.t:6:ok""#,
    );
    let weak_packet = consume(&bless_fingerprint(&weak_text))?;
    let weak_related =
        weak_packet.related_test_evidence_for_change("change:lib/My/App.pm:8:return");
    assert_eq!(weak_related.len(), 1);
    assert_eq!(
        weak_related[0].oracle_shape.as_deref(),
        Some("smoke_ok"),
        "the relation still names the related test but keeps the advisory oracle shape"
    );
    assert_eq!(
        weak_packet.classify_change_from_related_tests("change:lib/My/App.pm:8:return"),
        ExposureClass::ReachableUnrevealed
    );

    let static_unknown_text = fixture.replacen(
        r#""reachability_hint": "reachable""#,
        r#""reachability_hint": "static_unknown""#,
        1,
    );
    let static_unknown_packet = consume(&bless_fingerprint(&static_unknown_text))?;
    assert_eq!(
        static_unknown_packet.classify_change_from_related_tests("change:lib/My/App.pm:8:return"),
        ExposureClass::StaticUnknown
    );

    let value: serde_json::Value = serde_json::from_str(fixture).map_err(|err| err.to_string())?;
    assert!(
        value.get("repair_packet").is_none(),
        "Perl related-test linking must not emit repair packets before strict actionability"
    );
    assert!(
        value.get("gap_state").is_none(),
        "Perl related-test linking must not emit RIPR-derived actionability"
    );

    Ok(())
}

pub(super) const RETURN_PACKET: &str = include_str!(
    "../../../../../../fixtures/perl_lsp_facts_exporter/expected/ripr-perl-source-test-oracle-facts-v1.json"
);

pub(super) fn concrete_return_packet() -> Result<PerlFactPacket, String> {
    let mut packet = consume(RETURN_PACKET)?;
    let change = packet
        .changes
        .iter_mut()
        .find(|change| change.change_id == "change:lib/My/App.pm:8:return")
        .ok_or("missing return change")?;
    change.missing_discriminator = Some("discounted amount".to_string());
    Ok(packet)
}

#[test]
fn perl_strict_actionability_requires_all_packet_and_context_fields() -> Result<(), String> {
    let packet = concrete_return_packet()?;
    let context = complete_perl_actionability_context();
    let gap = packet
        .canonical_gap_identity_for_change("change:lib/My/App.pm:8:return")
        .ok_or_else(|| "missing canonical gap identity".to_string())?;

    let actionable = packet
        .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context)
        .map_err(|err| format!("{err:?}"))?;

    assert_eq!(actionable.packet_id, format!("perl-repair:{}", gap.id));
    assert_eq!(actionable.canonical_gap_id, gap.id);
    assert_eq!(actionable.gap_state, PerlGapState::Actionable);
    assert_eq!(
        actionable.changed_owner_id,
        "perl:lib/My/App.pm::My::App::discount"
    );
    assert_eq!(actionable.evidence_class, ExposureClass::WeaklyExposed);
    assert_eq!(actionable.missing_discriminator, "discounted amount");
    assert_eq!(actionable.repair_kind, "add_exact_return_assertion");
    assert_eq!(
        actionable.target_test_shape,
        "Test::More exact_return_assertion"
    );
    assert_eq!(
        actionable.suggested_test_location,
        "t/app.t::discount_smoke"
    );
    assert_eq!(actionable.related_test_id, "test:t/app.t:discount_smoke");
    assert_eq!(actionable.verify_command, ["prove", "t/app.t"]);
    assert_eq!(
        actionable.receipt_command,
        [
            "ripr",
            "agent",
            "receipt",
            "--root",
            ".",
            "--verify-json",
            "target/ripr/workflow/agent-verify.json",
            "--seam-id",
            "perl-gap",
            "--json"
        ]
    );
    assert_eq!(actionable.confidence, Confidence::Medium);
    assert_eq!(actionable.allowed_edit_boundaries, ["t/app.t"]);
    assert_eq!(
        actionable.forbidden_edit_boundaries,
        ["lib/My/App.pm", "badges/ripr-plus.json"]
    );
    assert_eq!(
        actionable.stop_if,
        [
            "perl-lsp packet status changes",
            "related test no longer reaches owner"
        ]
    );
    assert_eq!(
        actionable.must_not_change,
        [
            "do not edit Perl production code",
            "do not add suppressions or intent ledger entries"
        ]
    );
    assert!(actionable.raw_evidence_refs.iter().any(|reference| {
        reference.kind == "perl_change"
            && reference.source_id == "change:lib/My/App.pm:8:return"
            && reference.path == "lib/My/App.pm"
    }));
    assert!(actionable.raw_evidence_refs.iter().any(|reference| {
        reference.kind == "perl_source_file"
            && reference.source_id == "file:lib/My/App.pm"
            && reference.path == "lib/My/App.pm"
    }));
    assert!(actionable.raw_evidence_refs.iter().any(|reference| {
        reference.kind == "perl_owner_file"
            && reference.source_id == "file:lib/My/App.pm"
            && reference.path == "lib/My/App.pm"
    }));
    assert!(actionable.raw_evidence_refs.iter().any(|reference| {
        reference.kind == "perl_relation"
            && reference.source_id == "relation:return:discount-smoke"
            && reference.path == "t/app.t"
    }));
    assert!(actionable.raw_evidence_refs.iter().any(|reference| {
        reference.kind == "perl_test"
            && reference.source_id == "test:t/app.t:discount_smoke"
            && reference.path == "t/app.t"
    }));
    assert!(actionable.raw_evidence_refs.iter().any(|reference| {
        reference.kind == "perl_test_file"
            && reference.source_id == "file:t/app.t"
            && reference.path == "t/app.t"
    }));
    assert!(actionable.raw_evidence_refs.iter().any(|reference| {
        reference.kind == "perl_oracle"
            && reference.source_id == "oracle:t/app.t:7:is"
            && reference.path == "t/app.t"
    }));
    assert!(actionable.raw_evidence_refs.iter().any(|reference| {
        reference.kind == "perl_verify_command"
            && reference.source_id == "verify:t/app.t:prove"
            && reference.path == "t/app.t"
    }));
    assert!(actionable.raw_evidence_refs.iter().any(|reference| {
        reference.kind == "perl_provenance"
            && reference.source_id == "prov:diff:return"
            && reference.path == "lib/My/App.pm"
    }));

    Ok(())
}

#[test]
fn perl_strict_actionability_uses_selected_strict_evidence_for_gap_identity() -> Result<(), String>
{
    let mut packet = concrete_return_packet()?;
    packet.relations.insert(
        0,
        RelationFact {
            relation_id: "relation:return:smoke-first".to_string(),
            change_id: "change:lib/My/App.pm:8:return".to_string(),
            owner_id: "perl:lib/My/App.pm::My::App::discount".to_string(),
            test_id: "test:t/app.t:discount_smoke".to_string(),
            oracle_id: Some("oracle:t/app.t:6:ok".to_string()),
            callsite_id: None,
            relation_kind: RelationKind::DirectOwnerCall,
            reachability_hint: ReachabilityHint::Reachable,
            confidence: Confidence::High,
            provenance_refs: vec!["prov:relation:return".to_string()],
        },
    );

    let advisory_first_gap = packet
        .canonical_gap_identity_for_change("change:lib/My/App.pm:8:return")
        .ok_or_else(|| "missing canonical gap identity".to_string())?;
    assert_eq!(advisory_first_gap.assertion_shape, "smoke_ok");

    let expected_strict_gap = packet
        .canonical_gap_identity_for_change_with_assertion_shape(
            "change:lib/My/App.pm:8:return",
            "exact_return_assertion",
        )
        .ok_or_else(|| "missing strict canonical gap identity".to_string())?;
    let actionable = packet
        .strict_actionability_for_change(
            "change:lib/My/App.pm:8:return",
            &complete_perl_actionability_context(),
        )
        .map_err(|err| format!("{err:?}"))?;

    assert_ne!(actionable.canonical_gap_id, advisory_first_gap.id);
    assert_eq!(actionable.canonical_gap_id, expected_strict_gap.id);
    assert_eq!(
        actionable.target_test_shape,
        "Test::More exact_return_assertion"
    );

    Ok(())
}

#[test]
fn perl_strict_actionability_blocks_limitation_on_any_related_evidence() -> Result<(), String> {
    let mut packet = concrete_return_packet()?;
    let mut additional_relation = packet
        .relations
        .first()
        .cloned()
        .ok_or_else(|| "missing fixture relation".to_string())?;
    additional_relation.relation_id = "relation:return:additional-smoke".to_string();
    packet.relations.push(additional_relation);
    packet.limitations.push(LimitationFact {
        limitation_id: "limitation:related-evidence:additional-smoke".to_string(),
        kind: "framework_indirection".to_string(),
        message: "a related test has an opaque assertion boundary".to_string(),
        evidence_refs: vec!["relation:return:additional-smoke".to_string()],
    });

    assert_eq!(
        packet.strict_actionability_for_change(
            "change:lib/My/App.pm:8:return",
            &complete_perl_actionability_context(),
        ),
        Err(PerlActionabilityBlocker::DynamicBoundary),
        "a limitation attached to a non-selected related test must still block actionability"
    );

    Ok(())
}

#[test]
fn perl_repair_card_and_agent_packet_project_strict_actionability() -> Result<(), String> {
    let packet = concrete_return_packet()?;
    let context = complete_perl_actionability_context();
    let card = packet
        .repair_card_for_change("change:lib/My/App.pm:8:return", &context)
        .map_err(|err| format!("{err:?}"))?;

    assert_eq!(card.card_version, "perl_repair_card.v1");
    assert_eq!(card.source, "perl_adapter_strict_actionability");
    assert_eq!(card.language, "perl");
    assert_eq!(card.language_status, "preview");
    assert_eq!(card.authority_boundary, "preview_advisory_only");
    assert_eq!(card.projection_scope, "internal_adapter_only");
    assert!(!card.public_repair_packet);
    assert!(!card.public_projection_ready);
    assert_eq!(card.gap_state, "actionable");
    assert_eq!(card.changed_owner, "perl:lib/My/App.pm::My::App::discount");
    assert_eq!(card.evidence_class, "weakly_exposed");
    assert_eq!(card.repair_kind, "add_exact_return_assertion");
    assert_eq!(card.missing_discriminator, "discounted amount");
    assert_eq!(card.target_test_shape, "Test::More exact_return_assertion");
    assert_eq!(card.suggested_test_location, "t/app.t::discount_smoke");
    assert_eq!(
        card.suggested_assertion,
        "assert the exact returned `discounted amount` value"
    );
    assert_eq!(card.verify_command, "prove t/app.t");
    assert_eq!(
        card.receipt_command,
        "ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id perl-gap --json"
    );
    assert_eq!(card.confidence, "medium");
    assert_eq!(card.allowed_edit_boundaries, ["t/app.t"]);
    assert_eq!(
        card.forbidden_edit_boundaries,
        ["lib/My/App.pm", "badges/ripr-plus.json"]
    );
    assert!(
        card.current_test_evidence
            .contains("test:t/app.t:discount_smoke")
    );
    assert!(card.raw_evidence_refs.iter().any(|reference| {
        reference.kind == "perl_provenance"
            && reference.source_id == "prov:oracle:exact-return"
            && reference.path == "t/app.t"
    }));

    let agent_packet = packet
        .agent_packet_for_change("change:lib/My/App.pm:8:return", &context)
        .map_err(|err| format!("{err:?}"))?;
    assert_eq!(agent_packet.packet_version, "perl_internal_agent_packet.v1");
    assert_eq!(agent_packet.packet_id, card.packet_id);
    assert_eq!(agent_packet.canonical_gap_id, card.canonical_gap_id);
    assert_eq!(agent_packet.language, "perl");
    assert_eq!(agent_packet.language_status, "preview");
    assert_eq!(agent_packet.authority_boundary, "preview_advisory_only");
    assert_eq!(agent_packet.projection_scope, "internal_adapter_only");
    assert_eq!(agent_packet.gap_state, "actionable");
    assert_eq!(agent_packet.evidence_class, "weakly_exposed");
    assert!(agent_packet.repair_packet_ready);
    assert!(!agent_packet.public_repair_packet);
    assert!(!agent_packet.public_projection_ready);
    assert_eq!(agent_packet.repair_route, "add_exact_return_assertion");
    assert_eq!(agent_packet.changed_owner, card.changed_owner);
    assert_eq!(
        agent_packet.missing_discriminator,
        card.missing_discriminator
    );
    assert_eq!(agent_packet.target_test_shape, card.target_test_shape);
    assert_eq!(
        agent_packet.suggested_test_location,
        card.suggested_test_location
    );
    assert_eq!(agent_packet.verify_command, card.verify_command);
    assert_eq!(agent_packet.receipt_command, card.receipt_command);
    assert_eq!(agent_packet.verify_command_argv, ["prove", "t/app.t"]);
    assert_eq!(
        agent_packet.receipt_command_argv,
        [
            "ripr",
            "agent",
            "receipt",
            "--root",
            ".",
            "--verify-json",
            "target/ripr/workflow/agent-verify.json",
            "--seam-id",
            "perl-gap",
            "--json"
        ]
    );
    assert_eq!(agent_packet.confidence, card.confidence);
    assert_eq!(agent_packet.allowed_edit_surface, ["t/app.t"]);
    assert_eq!(
        agent_packet.forbidden_files,
        ["lib/My/App.pm", "badges/ripr-plus.json"]
    );
    assert_eq!(agent_packet.stop_if, card.stop_if);
    assert_eq!(agent_packet.must_not_change, card.must_not_change);
    assert_eq!(agent_packet.raw_evidence_refs, card.raw_evidence_refs);

    Ok(())
}

#[test]
fn perl_private_repair_card_and_agent_packet_json_preserve_internal_projection_boundary()
-> Result<(), String> {
    let packet = concrete_return_packet()?;
    let context = complete_perl_actionability_context();
    let card = packet
        .repair_card_for_change("change:lib/My/App.pm:8:return", &context)
        .map_err(|err| format!("{err:?}"))?;
    let agent_packet = packet
        .agent_packet_for_change("change:lib/My/App.pm:8:return", &context)
        .map_err(|err| format!("{err:?}"))?;

    let card_json = card.json_value();
    assert_eq!(card_json["card_version"], "perl_repair_card.v1");
    assert_eq!(card_json["language"], "perl");
    assert_eq!(card_json["language_status"], "preview");
    assert_eq!(card_json["authority_boundary"], "preview_advisory_only");
    assert_eq!(card_json["projection_scope"], "internal_adapter_only");
    assert_eq!(card_json["public_repair_packet"], false);
    assert_eq!(card_json["public_projection_ready"], false);
    assert_eq!(card_json["gap_state"], "actionable");
    assert_eq!(
        card_json["canonical_gap_id"],
        card.canonical_gap_id.as_str()
    );
    assert_eq!(card_json["verify"]["command"], "prove t/app.t");
    assert_eq!(
        card_json["receipt"]["command"],
        "ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id perl-gap --json"
    );
    assert!(
        card_json["raw_evidence_refs"]
            .as_array()
            .is_some_and(|refs| refs.iter().any(|reference| {
                reference["kind"] == "perl_provenance"
                    && reference["source_id"] == "prov:oracle:exact-return"
                    && reference["path"] == "t/app.t"
            }))
    );

    let agent_json = agent_packet.json_value();
    assert_eq!(
        agent_json["packet_version"],
        "perl_internal_agent_packet.v1"
    );
    assert_eq!(agent_json["language"], "perl");
    assert_eq!(agent_json["language_status"], "preview");
    assert_eq!(agent_json["authority_boundary"], "preview_advisory_only");
    assert_eq!(agent_json["projection_scope"], "internal_adapter_only");
    assert_eq!(agent_json["repair_packet_ready"], true);
    assert_eq!(agent_json["public_repair_packet"], false);
    assert_eq!(agent_json["public_projection_ready"], false);
    assert_eq!(
        agent_json["commands"]["verify"]["argv"],
        serde_json::json!(["prove", "t/app.t"])
    );
    assert_eq!(
        agent_json["commands"]["receipt"]["argv"],
        serde_json::json!([
            "ripr",
            "agent",
            "receipt",
            "--root",
            ".",
            "--verify-json",
            "target/ripr/workflow/agent-verify.json",
            "--seam-id",
            "perl-gap",
            "--json"
        ])
    );
    assert_eq!(
        agent_json["allowed_edit_surface"],
        serde_json::json!(["t/app.t"])
    );
    assert_eq!(
        agent_json["forbidden_files"],
        serde_json::json!(["lib/My/App.pm", "badges/ripr-plus.json"])
    );

    Ok(())
}

#[test]
fn perl_repair_card_and_agent_packet_fail_closed_without_strict_actionability() -> Result<(), String>
{
    let packet = concrete_return_packet()?;
    let mut missing_receipt = complete_perl_actionability_context();
    missing_receipt.receipt_command = None;
    assert_eq!(
        packet.repair_card_for_change("change:lib/My/App.pm:8:return", &missing_receipt),
        Err(PerlActionabilityBlocker::MissingReceiptCommand)
    );
    assert_eq!(
        packet.agent_packet_for_change("change:lib/My/App.pm:8:return", &missing_receipt),
        Err(PerlActionabilityBlocker::MissingReceiptCommand)
    );

    let context = complete_perl_actionability_context();
    let mut weak_oracle = packet.clone();
    let relation = weak_oracle
        .relations
        .iter_mut()
        .find(|relation| relation.relation_id == "relation:return:discount-smoke")
        .ok_or_else(|| "missing return relation".to_string())?;
    relation.oracle_id = Some("oracle:t/app.t:6:ok".to_string());
    assert_eq!(
        weak_oracle.repair_card_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingStrongRelatedEvidence)
    );
    assert_eq!(
        weak_oracle.agent_packet_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingStrongRelatedEvidence)
    );

    Ok(())
}

#[test]
fn perl_strict_actionability_fails_closed_for_missing_or_weak_fields() -> Result<(), String> {
    let packet = concrete_return_packet()?;
    let context = complete_perl_actionability_context();

    let mut missing_receipt = context.clone();
    missing_receipt.receipt_command = None;
    assert_eq!(
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &missing_receipt),
        Err(PerlActionabilityBlocker::MissingReceiptCommand)
    );

    let mut invalid_receipt = context.clone();
    invalid_receipt.receipt_command =
        Some(vec!["target/ripr/workflow/agent-verify.json".to_string()]);
    assert_eq!(
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &invalid_receipt),
        Err(PerlActionabilityBlocker::InvalidReceiptCommand)
    );

    let mut non_receipt_command = context.clone();
    non_receipt_command.receipt_command = Some(vec!["cargo".to_string(), "test".to_string()]);
    assert_eq!(
        packet
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &non_receipt_command),
        Err(PerlActionabilityBlocker::InvalidReceiptCommand)
    );

    let mut incomplete_receipt_command = context.clone();
    incomplete_receipt_command.receipt_command = Some(
        [
            "ripr",
            "agent",
            "receipt",
            "--root",
            ".",
            "--verify-json",
            "target/ripr/workflow/agent-verify.json",
            "--json",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
    );
    assert_eq!(
        packet.strict_actionability_for_change(
            "change:lib/My/App.pm:8:return",
            &incomplete_receipt_command
        ),
        Err(PerlActionabilityBlocker::InvalidReceiptCommand)
    );

    let mut outside_receipt_root = context.clone();
    outside_receipt_root.receipt_command = Some(
        [
            "ripr",
            "agent",
            "receipt",
            "--root",
            "../outside",
            "--verify-json",
            "target/ripr/workflow/agent-verify.json",
            "--seam-id",
            "perl-gap",
            "--json",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
    );
    assert_eq!(
        packet.strict_actionability_for_change(
            "change:lib/My/App.pm:8:return",
            &outside_receipt_root
        ),
        Err(PerlActionabilityBlocker::InvalidReceiptCommand)
    );

    let mut missing_allowed = context.clone();
    missing_allowed.allowed_edit_boundaries = vec!["t/other.t".to_string()];
    assert_eq!(
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &missing_allowed),
        Err(PerlActionabilityBlocker::MissingAllowedEditBoundary)
    );

    let mut production_allowed = context.clone();
    production_allowed
        .allowed_edit_boundaries
        .push("lib/My/App.pm".to_string());
    assert_eq!(
        packet
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &production_allowed),
        Err(PerlActionabilityBlocker::AllowedProductionEditBoundary)
    );

    let mut unsafe_allowed = context.clone();
    unsafe_allowed
        .allowed_edit_boundaries
        .push("../outside.pm".to_string());
    assert_eq!(
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &unsafe_allowed),
        Err(PerlActionabilityBlocker::UnsafeEditBoundary)
    );

    let mut unrelated_allowed = context.clone();
    unrelated_allowed
        .allowed_edit_boundaries
        .push("t/unrelated.t".to_string());
    assert_eq!(
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &unrelated_allowed),
        Err(PerlActionabilityBlocker::UnexpectedAllowedEditBoundary)
    );

    let mut missing_forbidden = context.clone();
    missing_forbidden.forbidden_edit_boundaries.clear();
    assert_eq!(
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &missing_forbidden),
        Err(PerlActionabilityBlocker::MissingForbiddenEditBoundary)
    );

    let mut wrong_forbidden = context.clone();
    wrong_forbidden.forbidden_edit_boundaries = vec!["badges/ripr-plus.json".to_string()];
    assert_eq!(
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &wrong_forbidden),
        Err(PerlActionabilityBlocker::MissingForbiddenEditBoundary)
    );

    let mut unsafe_forbidden = context.clone();
    unsafe_forbidden
        .forbidden_edit_boundaries
        .push("../outside.pm".to_string());
    assert_eq!(
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &unsafe_forbidden),
        Err(PerlActionabilityBlocker::UnsafeEditBoundary)
    );

    let mut missing_stop_if = context.clone();
    missing_stop_if.stop_if.clear();
    assert_eq!(
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &missing_stop_if),
        Err(PerlActionabilityBlocker::MissingStopIf)
    );

    let mut missing_must_not_change = context.clone();
    missing_must_not_change.must_not_change.clear();
    assert_eq!(
        packet.strict_actionability_for_change(
            "change:lib/My/App.pm:8:return",
            &missing_must_not_change
        ),
        Err(PerlActionabilityBlocker::MissingMustNotChange)
    );

    let mut irrelevant_must_not_change = context.clone();
    irrelevant_must_not_change.must_not_change = vec!["do not change unrelated files".to_string()];
    assert_eq!(
        packet.strict_actionability_for_change(
            "change:lib/My/App.pm:8:return",
            &irrelevant_must_not_change
        ),
        Err(PerlActionabilityBlocker::MissingMustNotChange)
    );

    let mut missing_verify = packet.clone();
    missing_verify
        .verify_commands
        .retain(|command| command.test_id.as_deref() != Some("test:t/app.t:discount_smoke"));
    assert_eq!(
        missing_verify.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingVerifyCommand)
    );

    let mut invalid_verify = packet.clone();
    let command = invalid_verify
        .verify_commands
        .iter_mut()
        .find(|command| command.command_id == "verify:t/app.t:prove")
        .ok_or_else(|| "missing prove verify command".to_string())?;
    command.argv = vec!["target/ripr/workflow/agent-verify.json".to_string()];
    assert_eq!(
        invalid_verify.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingVerifyCommand)
    );

    let mut outside_verify_path = packet.clone();
    let command = outside_verify_path
        .verify_commands
        .iter_mut()
        .find(|command| command.command_id == "verify:t/app.t:prove")
        .ok_or_else(|| "missing prove verify command".to_string())?;
    command.argv = vec!["prove".to_string(), "../outside.t".to_string()];
    assert_eq!(
        outside_verify_path
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingVerifyCommand)
    );

    let mut unsafe_verify_arg = packet.clone();
    let command = unsafe_verify_arg
        .verify_commands
        .iter_mut()
        .find(|command| command.command_id == "verify:t/app.t:prove")
        .ok_or_else(|| "missing prove verify command".to_string())?;
    command.argv = vec!["prove".to_string(), "t/app.t".to_string(), "&&".to_string()];
    assert_eq!(
        unsafe_verify_arg
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingVerifyCommand)
    );

    let mut low_verify = packet.clone();
    let command = low_verify
        .verify_commands
        .iter_mut()
        .find(|command| command.command_id == "verify:t/app.t:prove")
        .ok_or_else(|| "missing prove verify command".to_string())?;
    command.confidence = Confidence::Low;
    assert_eq!(
        low_verify.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::LowConfidence)
    );

    let mut weak_oracle = packet.clone();
    let relation = weak_oracle
        .relations
        .iter_mut()
        .find(|relation| relation.relation_id == "relation:return:discount-smoke")
        .ok_or_else(|| "missing return relation".to_string())?;
    relation.oracle_id = Some("oracle:t/app.t:6:ok".to_string());
    assert_eq!(
        weak_oracle.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingStrongRelatedEvidence)
    );

    for weak_kind in [
        OracleKind::MentionOnly,
        OracleKind::DiesOnly,
        OracleKind::UnknownHelper,
        OracleKind::DynamicFrameworkIndirection,
    ] {
        let mut weak_kind_packet = packet.clone();
        let oracle = weak_kind_packet
            .oracles
            .iter_mut()
            .find(|oracle| oracle.oracle_id == "oracle:t/app.t:7:is")
            .ok_or_else(|| "missing exact return oracle".to_string())?;
        oracle.kind = weak_kind;
        assert_eq!(
            weak_kind_packet
                .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
            Err(PerlActionabilityBlocker::MissingStrongRelatedEvidence)
        );
    }

    let mut shape_mismatch = packet.clone();
    let oracle = shape_mismatch
        .oracles
        .iter_mut()
        .find(|oracle| oracle.oracle_id == "oracle:t/app.t:7:is")
        .ok_or_else(|| "missing exact return oracle".to_string())?;
    oracle.kind = OracleKind::PredicateBoundaryAssertion;
    assert_eq!(
        shape_mismatch.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::OracleShapeMismatch)
    );

    let mut unsupported_framework = packet.clone();
    let test = unsupported_framework
        .tests
        .iter_mut()
        .find(|test| test.test_id == "test:t/app.t:discount_smoke")
        .ok_or_else(|| "missing discount smoke test".to_string())?;
    test.framework = TestFramework::Unknown;
    assert_eq!(
        unsupported_framework
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::UnsupportedTestFramework)
    );

    let mut unsupported_behavior = packet.clone();
    let change = unsupported_behavior
        .changes
        .iter_mut()
        .find(|change| change.change_id == "change:lib/My/App.pm:8:return")
        .ok_or_else(|| "missing return change".to_string())?;
    change.behavior_hint = BehaviorHint::CallEffect;
    assert_eq!(
        unsupported_behavior
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::UnsupportedBehavior)
    );

    let mut unknown_behavior = packet.clone();
    let change = unknown_behavior
        .changes
        .iter_mut()
        .find(|change| change.change_id == "change:lib/My/App.pm:8:return")
        .ok_or_else(|| "missing return change".to_string())?;
    change.behavior_hint = BehaviorHint::Unknown;
    assert_eq!(
        unknown_behavior.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::UnsupportedBehavior)
    );

    let mut low_confidence = packet.clone();
    let relation = low_confidence
        .relations
        .iter_mut()
        .find(|relation| relation.relation_id == "relation:return:discount-smoke")
        .ok_or_else(|| "missing return relation".to_string())?;
    relation.confidence = Confidence::Low;
    assert_eq!(
        low_confidence.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::LowConfidence)
    );

    let mut unknown_owner = packet.clone();
    let owner = unknown_owner
        .owners
        .iter_mut()
        .find(|owner| owner.owner_id == "perl:lib/My/App.pm::My::App::discount")
        .ok_or_else(|| "missing discount owner".to_string())?;
    owner.kind = OwnerKind::Unknown;
    assert_eq!(
        unknown_owner.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingCanonicalGapId)
    );

    let mut dynamic_boundary = packet.clone();
    dynamic_boundary
        .dynamic_boundaries
        .push(DynamicBoundaryFact {
            boundary_id: "boundary:lib/My/App.pm:discount:dynamic".to_string(),
            kind: BoundaryKind::DynamicDispatch,
            file_id: "file:lib/My/App.pm".to_string(),
            owner_id: Some("perl:lib/My/App.pm::My::App::discount".to_string()),
            range: RangeFact {
                start_line: 8,
                start_column: 5,
                end_line: 8,
                end_column: 14,
            },
            confidence: Confidence::Medium,
            provenance_refs: vec!["prov:dynamic-boundary:discount".to_string()],
        });
    assert_eq!(
        dynamic_boundary.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::DynamicBoundary)
    );

    let mut unrelated_owner_boundary = packet.clone();
    unrelated_owner_boundary
        .dynamic_boundaries
        .push(DynamicBoundaryFact {
            boundary_id: "boundary:lib/My/App.pm:helper:dynamic".to_string(),
            kind: BoundaryKind::DynamicDispatch,
            file_id: "file:lib/My/App.pm".to_string(),
            owner_id: Some("perl:lib/My/App.pm::My::App::dynamic_method".to_string()),
            range: RangeFact {
                start_line: 20,
                start_column: 5,
                end_line: 20,
                end_column: 14,
            },
            confidence: Confidence::Medium,
            provenance_refs: vec!["prov:dynamic-boundary:helper".to_string()],
        });
    assert_eq!(
        unrelated_owner_boundary
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        "owner-scoped dynamic boundaries in the same file must not block unrelated owners"
    );

    let mut test_file_boundary = packet.clone();
    test_file_boundary
        .dynamic_boundaries
        .push(DynamicBoundaryFact {
            boundary_id: "boundary:t/app.t:framework".to_string(),
            kind: BoundaryKind::FrameworkIndirection,
            file_id: "file:t/app.t".to_string(),
            owner_id: None,
            range: RangeFact {
                start_line: 1,
                start_column: 1,
                end_line: 1,
                end_column: 1,
            },
            confidence: Confidence::Medium,
            provenance_refs: vec!["prov:test-discovery:more".to_string()],
        });
    assert_eq!(
        test_file_boundary
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::DynamicBoundary)
    );

    let mut relevant_limitation = packet.clone();
    relevant_limitation.limitations.push(LimitationFact {
        limitation_id: "limitation:framework-indirection:return".to_string(),
        kind: "framework_indirection".to_string(),
        message: "dynamic framework indirection touches selected oracle".to_string(),
        evidence_refs: vec!["oracle:t/app.t:7:is".to_string()],
    });
    assert_eq!(
        relevant_limitation
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::DynamicBoundary)
    );

    let mut missing_provenance_refs = packet.clone();
    let change = missing_provenance_refs
        .changes
        .iter_mut()
        .find(|change| change.change_id == "change:lib/My/App.pm:8:return")
        .ok_or_else(|| "missing return change".to_string())?;
    change.provenance_refs.clear();
    assert_eq!(
        missing_provenance_refs
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingProvenanceRefs)
    );

    let mut missing_file_provenance_refs = packet.clone();
    let test_file = missing_file_provenance_refs
        .files
        .iter_mut()
        .find(|file| file.file_id == "file:t/app.t")
        .ok_or_else(|| "missing test file fact".to_string())?;
    test_file.provenance_refs.clear();
    assert_eq!(
        missing_file_provenance_refs
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingProvenanceRefs)
    );

    let mut unresolved_provenance = packet.clone();
    unresolved_provenance
        .provenance
        .retain(|provenance| provenance.provenance_id != "prov:diff:return");
    assert_eq!(
        unresolved_provenance
            .strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::MissingProvenanceRefs)
    );

    assert_eq!(
        packet.strict_actionability_for_change("missing-change", &context),
        Err(PerlActionabilityBlocker::MissingChange)
    );

    let partial = consume(PARTIAL_DYNAMIC_BOUNDARY_PACKET)?;
    assert_eq!(
        partial.strict_actionability_for_change("change:lib/My/App.pm:22:call", &context),
        Err(PerlActionabilityBlocker::PacketNotComplete)
    );

    Ok(())
}

#[test]
fn perl_dynamic_boundary_kinds_fail_closed_before_canonical_gap_debt() -> Result<(), String> {
    let fixture = include_str!(
        "../../../../../../fixtures/perl_lsp_facts_exporter/expected/ripr-perl-source-test-oracle-facts-v1.json"
    );
    let context = complete_perl_actionability_context();

    for (kind, label) in blocking_boundary_kind_cases() {
        let mut packet = consume(fixture)?;
        let change = packet
            .change("change:lib/My/App.pm:8:return")
            .ok_or_else(|| "missing return change".to_string())?;
        packet.dynamic_boundaries = vec![DynamicBoundaryFact {
            boundary_id: format!("limit:lib/My/App.pm:{label}:8"),
            kind,
            file_id: "file:lib/My/App.pm".to_string(),
            owner_id: Some("perl:lib/My/App.pm::My::App::discount".to_string()),
            range: change.range,
            confidence: Confidence::High,
            provenance_refs: vec!["prov:syntax:discount".to_string()],
        }];

        assert!(
            packet
                .canonical_gap_identity_for_change("change:lib/My/App.pm:8:return")
                .is_none(),
            "{label} must not become canonical gap debt"
        );
        assert_eq!(
            packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
            Err(PerlActionabilityBlocker::DynamicBoundary),
            "{label} must fail closed before strict actionability"
        );
        assert_eq!(
            packet.repair_card_for_change("change:lib/My/App.pm:8:return", &context),
            Err(PerlActionabilityBlocker::DynamicBoundary),
            "{label} must not emit a repair card"
        );
        assert_eq!(
            packet.agent_packet_for_change("change:lib/My/App.pm:8:return", &context),
            Err(PerlActionabilityBlocker::DynamicBoundary),
            "{label} must not emit an agent packet"
        );
    }

    Ok(())
}

#[test]
fn perl_blocking_limitation_kinds_fail_closed_before_repair_packets() -> Result<(), String> {
    let fixture = include_str!(
        "../../../../../../fixtures/perl_lsp_facts_exporter/expected/ripr-perl-source-test-oracle-facts-v1.json"
    );
    let context = complete_perl_actionability_context();

    for label in blocking_limitation_kind_labels() {
        let mut packet = consume(fixture)?;
        packet.limitations = vec![LimitationFact {
            limitation_id: format!("limitation:{label}:discount"),
            kind: label.to_string(),
            message: format!("{label} blocks strict Perl actionability"),
            evidence_refs: vec!["change:lib/My/App.pm:8:return".to_string()],
        }];

        assert!(
            packet
                .canonical_gap_identity_for_change("change:lib/My/App.pm:8:return")
                .is_some(),
            "{label} limitation should block repair projection without hiding raw gap identity"
        );
        assert_eq!(
            packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
            Err(PerlActionabilityBlocker::DynamicBoundary),
            "{label} limitation must fail closed before strict actionability"
        );
        assert_eq!(
            packet.repair_card_for_change("change:lib/My/App.pm:8:return", &context),
            Err(PerlActionabilityBlocker::DynamicBoundary),
            "{label} limitation must not emit a repair card"
        );
        assert_eq!(
            packet.agent_packet_for_change("change:lib/My/App.pm:8:return", &context),
            Err(PerlActionabilityBlocker::DynamicBoundary),
            "{label} limitation must not emit an agent packet"
        );
    }

    Ok(())
}

#[test]
fn perl_blocking_limitations_match_relevant_provenance_refs() -> Result<(), String> {
    let fixture = include_str!(
        "../../../../../../fixtures/perl_lsp_facts_exporter/expected/ripr-perl-source-test-oracle-facts-v1.json"
    );
    let context = complete_perl_actionability_context();
    let mut packet = consume(fixture)?;
    packet.limitations = vec![LimitationFact {
        limitation_id: "limitation:narrowed:discount".to_string(),
        kind: "narrowed_representation".to_string(),
        message: "producer narrowed the changed representation".to_string(),
        evidence_refs: vec!["prov:diff:return".to_string()],
    }];

    assert_eq!(
        packet.strict_actionability_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::DynamicBoundary),
        "a limitation tied through provenance refs must fail closed"
    );
    assert_eq!(
        packet.repair_card_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::DynamicBoundary),
        "a provenance-scoped limitation must not emit a repair card"
    );
    assert_eq!(
        packet.agent_packet_for_change("change:lib/My/App.pm:8:return", &context),
        Err(PerlActionabilityBlocker::DynamicBoundary),
        "a provenance-scoped limitation must not emit an agent packet"
    );

    Ok(())
}

#[test]
fn perl_owner_identity_is_packet_canonical_and_path_qualified() -> Result<(), String> {
    let packet = consume(EXACT_RETURN_PACKET)?;
    let owner = packet
        .canonical_owner_identity("perl:lib/My/App.pm::My::App::discount")
        .ok_or_else(|| "missing canonical owner identity".to_string())?;

    assert_eq!(owner.id, "perl:lib/My/App.pm::My::App::discount");
    assert_eq!(owner.file_path, "lib/My/App.pm");
    assert_eq!(owner.kind, "sub");
    assert_eq!(owner.package.as_deref(), Some("My::App"));
    assert_eq!(owner.name.as_deref(), Some("discount"));

    Ok(())
}

#[test]
fn perl_gap_identity_uses_owner_behavior_discriminator_and_assertion_shape() -> Result<(), String> {
    let packet = consume(EXACT_RETURN_PACKET)?;
    let gap = packet
        .canonical_gap_identity_for_change("change:lib/My/App.pm:15:return")
        .ok_or_else(|| "missing canonical gap identity".to_string())?;

    assert_eq!(gap.owner_id, "perl:lib/My/App.pm::My::App::discount");
    assert_eq!(gap.behavior_kind, "return_value");
    assert_eq!(gap.missing_discriminator, "return_value");
    assert_eq!(gap.assertion_shape, "exact_return_assertion");
    assert_eq!(
        gap.id,
        canonical_perl_gap_id([
            "perl:lib/My/App.pm::My::App::discount",
            "return_value",
            "return_value",
            "exact_return_assertion"
        ])
    );

    Ok(())
}

#[test]
fn perl_gap_identity_is_stable_across_locator_and_fact_id_movement() -> Result<(), String> {
    let original = consume(EXACT_RETURN_PACKET)?;
    let moved_text = EXACT_RETURN_PACKET
        .replace(
            "change:lib/My/App.pm:15:return",
            "change:lib/My/App.pm:99:return",
        )
        .replace(
            "test:t/app.t:test_discount_threshold",
            "test:t/app.t:test_discount_threshold_moved",
        )
        .replace("oracle:t/app.t:8:is", "oracle:t/app.t:88:is")
        .replace(
            r#""range": {"start_line": 15, "start_column": 10, "end_line": 15, "end_column": 18}"#,
            r#""range": {"start_line": 99, "start_column": 10, "end_line": 99, "end_column": 18}"#,
        );
    let moved = consume(&bless_fingerprint(&moved_text))?;

    let original_gap = original
        .canonical_gap_identity_for_change("change:lib/My/App.pm:15:return")
        .ok_or_else(|| "missing original canonical gap identity".to_string())?;
    let moved_gap = moved
        .canonical_gap_identity_for_change("change:lib/My/App.pm:99:return")
        .ok_or_else(|| "missing moved canonical gap identity".to_string())?;

    assert_eq!(original_gap.id, moved_gap.id);
    assert_eq!(original_gap.owner_id, moved_gap.owner_id);
    assert_eq!(original_gap.behavior_kind, moved_gap.behavior_kind);

    Ok(())
}

#[test]
fn perl_gap_identity_fails_closed_for_unknown_owner() -> Result<(), String> {
    let unknown_owner_text =
        EXACT_RETURN_PACKET.replacen(r#""kind": "sub""#, r#""kind": "unknown""#, 1);
    let packet = consume(&unknown_owner_text)?;

    assert!(
        packet
            .canonical_owner_identity("perl:lib/My/App.pm::My::App::discount")
            .is_none(),
        "unknown owners must not become canonical owner identities"
    );
    assert!(
        packet
            .canonical_gap_identity_for_change("change:lib/My/App.pm:15:return")
            .is_none(),
        "unknown owners must not become canonical gap debt"
    );

    Ok(())
}

#[test]
fn perl_gap_identity_fails_closed_for_partial_dynamic_boundary_packet() -> Result<(), String> {
    let packet = consume(PARTIAL_DYNAMIC_BOUNDARY_PACKET)?;

    assert!(
        packet
            .canonical_gap_identity_for_change("change:lib/My/App.pm:22:call")
            .is_none(),
        "partial dynamic-boundary packets must not receive canonical gap debt"
    );

    Ok(())
}

#[test]
fn perl_identity_mapping_tables_cover_supported_values() {
    let owner_cases = [
        (OwnerKind::Package, "package"),
        (OwnerKind::Sub, "sub"),
        (OwnerKind::Method, "method"),
        (OwnerKind::Script, "script"),
        (OwnerKind::ModuleInitializer, "module_initializer"),
        (OwnerKind::TestSub, "test_sub"),
        (OwnerKind::Unknown, "unknown"),
    ];
    for (kind, expected) in owner_cases {
        assert_eq!(kind.as_str(), expected);
    }

    let behavior_cases = [
        (
            BehaviorHint::PredicateBoundary,
            "predicate_boundary",
            "predicate_boundary",
            "predicate_boundary_assertion",
        ),
        (
            BehaviorHint::ReturnValue,
            "return_value",
            "return_value",
            "exact_return_assertion",
        ),
        (
            BehaviorHint::ExceptionPath,
            "exception_path",
            "exception_observer",
            "exception_observer",
        ),
        (
            BehaviorHint::HashOrObjectField,
            "hash_or_object_field",
            "hash_or_object_field",
            "hash_or_object_field_assertion",
        ),
        (
            BehaviorHint::OutputObserver,
            "output_observer",
            "output_observer",
            "output_observer",
        ),
        (
            BehaviorHint::WarnObserver,
            "warn_observer",
            "warn_observer",
            "warn_observer",
        ),
        (
            BehaviorHint::LogObserver,
            "log_observer",
            "log_observer",
            "log_observer",
        ),
        (
            BehaviorHint::CallEffect,
            "call_effect",
            "call_effect",
            "side_effect_observer",
        ),
        (
            BehaviorHint::Unknown,
            "unknown",
            "unknown_discriminator",
            "unknown_assertion",
        ),
    ];
    for (hint, expected_kind, expected_discriminator, expected_shape) in behavior_cases {
        assert_eq!(hint.as_str(), expected_kind);
        assert_eq!(hint.default_missing_discriminator(), expected_discriminator);
        assert_eq!(hint.default_assertion_shape(), expected_shape);
    }

    let oracle_cases = [
        (OracleKind::ExactReturnAssertion, "exact_return_assertion"),
        (
            OracleKind::PredicateBoundaryAssertion,
            "predicate_boundary_assertion",
        ),
        (OracleKind::ExceptionObserver, "exception_observer"),
        (
            OracleKind::HashOrObjectFieldAssertion,
            "hash_or_object_field_assertion",
        ),
        (OracleKind::OutputObserver, "output_observer"),
        (OracleKind::WarnObserver, "warn_observer"),
        (OracleKind::LogObserver, "log_observer"),
        (OracleKind::SmokeOk, "smoke_ok"),
        (OracleKind::MentionOnly, "mention_only"),
        (OracleKind::DiesOnly, "dies_only"),
        (OracleKind::UnknownHelper, "unknown_helper"),
        (
            OracleKind::DynamicFrameworkIndirection,
            "dynamic_framework_indirection",
        ),
        (OracleKind::Unknown, "unknown_assertion"),
    ];
    for (kind, expected) in oracle_cases {
        assert_eq!(kind.assertion_shape(), expected);
    }
}

#[test]
fn perl_lsp_export_request_renders_deterministic_batch_command() -> Result<(), String> {
    let request = PerlLspFactExportRequest::new(
        ".",
        "target/ripr/reports/perl-facts.json",
        [
            PerlFactClass::Tests,
            PerlFactClass::Owners,
            PerlFactClass::Oracles,
            PerlFactClass::Changes,
            PerlFactClass::Owners,
        ],
    )?
    .with_diff_range("origin/main", "HEAD");

    let command = request.render_command();

    assert_eq!(command.program, "perl-lsp");
    assert_eq!(
        command.argv,
        [
            "ripr-facts",
            "--schema",
            "ripr-perl-facts-v1",
            "--root",
            ".",
            "--base",
            "origin/main",
            "--head",
            "HEAD",
            "--fact-classes",
            "owners,changes,tests,oracles",
            "--out",
            "target/ripr/reports/perl-facts.json"
        ]
    );

    Ok(())
}

#[test]
fn perl_lsp_export_request_covers_all_fact_class_labels() {
    let cases = [
        (PerlFactClass::Files, "files"),
        (PerlFactClass::Owners, "owners"),
        (PerlFactClass::Changes, "changes"),
        (PerlFactClass::Tests, "tests"),
        (PerlFactClass::Oracles, "oracles"),
        (PerlFactClass::Relations, "relations"),
        (PerlFactClass::DynamicBoundaries, "dynamic_boundaries"),
        (PerlFactClass::VerifyCommands, "verify_commands"),
        (PerlFactClass::Limitations, "limitations"),
        (PerlFactClass::Provenance, "provenance"),
    ];

    for (fact_class, expected) in cases {
        assert_eq!(fact_class.as_str(), expected);
    }
}

#[test]
fn perl_lsp_export_request_rejects_host_specific_paths() -> Result<(), String> {
    let host_qualified_root = PerlLspFactExportRequest::new(
        "host:repo",
        "target/ripr/reports/perl-facts.json",
        [PerlFactClass::Owners],
    );
    let backslash_out = PerlLspFactExportRequest::new(
        ".",
        r"target\ripr\reports\perl-facts.json",
        [PerlFactClass::Owners],
    );
    let parent_path_out = PerlLspFactExportRequest::new(
        ".",
        "../target/ripr/reports/perl-facts.json",
        [PerlFactClass::Owners],
    );

    assert!(
        matches!(host_qualified_root, Err(ref message) if message.contains("repo-relative")),
        "host-qualified roots must not enter deterministic exporter requests"
    );
    assert!(
        matches!(backslash_out, Err(ref message) if message.contains("repo-relative")),
        "backslash paths must not enter deterministic exporter requests"
    );
    assert!(
        matches!(parent_path_out, Err(ref message) if message.contains("repo-relative")),
        "parent-relative paths must not leave the repository"
    );

    Ok(())
}

#[test]
fn perl_lsp_exporter_unavailable_stays_non_actionable() {
    let unavailable =
        PerlLspFactExportRequest::exporter_unavailable("perl-lsp exporter was not found");

    assert_eq!(unavailable.packet_status, PacketStatus::Unavailable);
    assert_eq!(unavailable.limitation_kind, BoundaryKind::PacketIncomplete);
    assert!(unavailable.reason.contains("not found"));
}

// ── Relation-kind gating tests (Campaign 31 PR 12, #1405) ──
// These prove that strict_actionability_for_change now gates by relation
// KIND, not just exposure class. Only DirectOwnerCall relations are eligible
// (#6606: HelperCall keeps weak credit but no repair target, as in the
// projection); PackageReference / TestNameMatch / FileProximity are
// advisory-only (they fail the find() and return MissingStrongRelatedEvidence).

#[test]
fn relation_gate_accepts_direct_owner_call() {
    // Build a packet where the related test evidence has a DirectOwnerCall
    // relation kind — this must pass the strict-actionability gate.
    let packet_text = EXACT_RETURN_PACKET.replace(
        "\"relation_kind\": \"file_proximity\"",
        "\"relation_kind\": \"direct_owner_call\"",
    );
    let result_parse = consume(&packet_text);
    assert!(result_parse.is_ok(), "valid packet must parse");
    let packet = match result_parse {
        Ok(p) => p,
        Err(_) => return,
    };
    let ctx = complete_perl_actionability_context();
    let result = packet.strict_actionability_for_change("change:lib/My/App.pm:15:return", &ctx);
    // DirectOwnerCall should pass the relation gate (may still fail on other
    // gates, but NOT on MissingStrongRelatedEvidence).
    assert!(
        result.is_ok()
            || !matches!(
                result.as_ref().err(),
                Some(PerlActionabilityBlocker::MissingStrongRelatedEvidence)
            ),
        "DirectOwnerCall must not be rejected for MissingStrongRelatedEvidence"
    );
}

#[test]
fn relation_gate_rejects_file_proximity_only() {
    // The reference packet uses DirectOwnerCall relations. To test the gate,
    // modify the relation_kind to file_proximity — this must fail strict
    // actionability with MissingStrongRelatedEvidence.
    let packet_text = EXACT_RETURN_PACKET.replace(
        "\"relation_kind\": \"direct_owner_call\"",
        "\"relation_kind\": \"file_proximity\"",
    );
    let result_parse = consume(&packet_text);
    assert!(result_parse.is_ok(), "valid packet must parse");
    let packet = match result_parse {
        Ok(p) => p,
        Err(_) => return,
    };
    let ctx = complete_perl_actionability_context();
    let result = packet.strict_actionability_for_change("change:lib/My/App.pm:15:return", &ctx);
    assert!(
        matches!(
            result.as_ref().err(),
            Some(PerlActionabilityBlocker::MissingStrongRelatedEvidence)
        ),
        "file_proximity-only relation must fail strict actionability (advisory-only): {:?}",
        result
    );
}

/// #6606: a `helper_call` relation keeps its per-relation `weakly_exposed`
/// (RIPR-SPEC-0235 rule 7, example 14) but, like the projection's suggested
/// test location, is not a strict-actionability target. The same packet with
/// a `direct_owner_call` relation clears the relation gate, so the refusal is
/// the relation kind alone.
#[test]
fn relation_gate_rejects_helper_call_that_keeps_weak_credit() -> Result<(), String> {
    let ctx = complete_perl_actionability_context();
    let change = "change:lib/My/App.pm:15:return";
    let direct = consume(EXACT_RETURN_PACKET)?;
    let direct_result = direct.strict_actionability_for_change(change, &ctx);
    assert!(
        !matches!(
            direct_result.as_ref().err(),
            Some(PerlActionabilityBlocker::MissingStrongRelatedEvidence)
        ),
        "control: direct_owner_call clears the relation gate: {direct_result:?}"
    );
    let helper_text = EXACT_RETURN_PACKET.replace("\"direct_owner_call\"", "\"helper_call\"");
    let helper = consume(&bless_fingerprint(&helper_text))?;
    assert_eq!(
        helper.classify_change_from_related_tests(change),
        ExposureClass::WeaklyExposed,
        "helper_call keeps its weak oracle credit"
    );
    let helper_result = helper.strict_actionability_for_change(change, &ctx);
    assert!(
        matches!(
            helper_result.as_ref().err(),
            Some(PerlActionabilityBlocker::MissingStrongRelatedEvidence)
        ),
        "helper_call must not be a strict-actionability target: {helper_result:?}"
    );
    Ok(())
}

// ── Typed runner-command validation (Campaign 31 PR 13, #1406) ──
// These tests prove the positional matching is replaced by a typed model
// that recognizes prove flags (-l/-lv/-Ilib/-v/etc.) before trailing test
// paths. Red-then-green: these would FAIL before PR 13 because the old
// code treated every arg after "prove" as a test path.

#[test]
fn typed_prove_accepts_lib_flag() {
    let cmd = vec!["prove".to_string(), "-l".to_string(), "t/app.t".to_string()];
    assert!(is_verify_command(&cmd), "prove -l t/app.t must validate");
}

#[test]
fn typed_prove_accepts_lib_verbose_flag() {
    let cmd = vec![
        "prove".to_string(),
        "-lv".to_string(),
        "t/app.t".to_string(),
    ];
    assert!(is_verify_command(&cmd), "prove -lv t/app.t must validate");
}

#[test]
fn typed_prove_accepts_include_flag() {
    let cmd = vec![
        "prove".to_string(),
        "-Ilib".to_string(),
        "t/app.t".to_string(),
    ];
    assert!(is_verify_command(&cmd), "prove -Ilib t/app.t must validate");
}

#[test]
fn typed_prove_accepts_long_verbose_flag() {
    let cmd = vec![
        "prove".to_string(),
        "--verbose".to_string(),
        "t/app.t".to_string(),
    ];
    assert!(
        is_verify_command(&cmd),
        "prove --verbose t/app.t must validate"
    );
}

#[test]
fn typed_carton_exec_prove_accepts_lib_flag() {
    let cmd = vec![
        "carton".to_string(),
        "exec".to_string(),
        "prove".to_string(),
        "-l".to_string(),
        "t/app.t".to_string(),
    ];
    assert!(
        is_verify_command(&cmd),
        "carton exec prove -l t/app.t must validate"
    );
}

#[test]
fn typed_prove_rejects_unknown_flag() {
    let cmd = vec!["prove".to_string(), "-Z".to_string(), "t/app.t".to_string()];
    assert!(
        !is_verify_command(&cmd),
        "prove -Z t/app.t must reject (unknown flag, fail-closed)"
    );
}

#[test]
fn typed_prove_rejects_non_repo_relative_test_path() {
    let cmd = vec![
        "prove".to_string(),
        "-l".to_string(),
        "/etc/passwd".to_string(),
    ];
    assert!(
        !is_verify_command(&cmd),
        "prove -l /etc/passwd must reject (non-repo-relative path)"
    );
}

#[test]
fn typed_prove_rejects_no_test_path() {
    let cmd = vec!["prove".to_string(), "-l".to_string()];
    assert!(
        !is_verify_command(&cmd),
        "prove -l (no test path) must reject"
    );
}

#[test]
fn typed_prove_still_accepts_bare_command() {
    let cmd = vec!["prove".to_string(), "t/app.t".to_string()];
    assert!(
        is_verify_command(&cmd),
        "prove t/app.t (no flags) must still validate"
    );
}

#[test]
fn typed_prove_accepts_multiple_flags_and_paths() {
    let cmd = vec![
        "prove".to_string(),
        "-l".to_string(),
        "-v".to_string(),
        "t/app.t".to_string(),
        "t/discount.t".to_string(),
    ];
    assert!(
        is_verify_command(&cmd),
        "prove -l -v t/app.t t/discount.t must validate"
    );
}

// ── Ingestion boundary tests (Campaign 31 PR 9, #1402) ──
// These prove the 9 integrity checks reject bad packets. Each test
// constructs a modified packet (from the valid EXACT_RETURN_PACKET) that
// violates one check, then asserts consume_fact_packet returns Err.

#[test]
fn ingestion_rejects_unavailable_packet_status() {
    let packet = EXACT_RETURN_PACKET.replace(
        "\"packet_status\": \"complete\"",
        "\"packet_status\": \"unavailable\"",
    );
    let result = consume(&packet);
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(
        result.is_err(),
        "unavailable packet_status must be rejected"
    );
    assert!(
        err.contains("packet_status is `unavailable`"),
        "error must name the check: {err}"
    );
}

#[test]
fn ingestion_rejects_wrong_producer_name() {
    let packet =
        EXACT_RETURN_PACKET.replace("\"name\": \"perl-lsp\"", "\"name\": \"bogus-producer\"");
    let result = consume(&packet);
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(result.is_err(), "wrong producer name must be rejected");
    assert!(
        err.contains("producer name"),
        "error must name the producer check: {err}"
    );
}

#[test]
fn ingestion_rejects_dangling_relation_owner_id() {
    // Change ONLY the relation's owner_id to nonexistent, leaving the owners
    // array entry intact. Use replacen on the owner_id value string.
    let needle = "perl:lib/My/App.pm::My::App::discount";
    let count = EXACT_RETURN_PACKET.matches(needle).count();
    // Replace the LAST occurrence (the relation's owner_id) with a bogus value.
    let packet = EXACT_RETURN_PACKET.replacen(needle, "perl:NONEXISTENT::Owner", count);
    // Restore the earlier occurrences (owners array + change's owner_id) back.
    let packet = packet.replacen("perl:NONEXISTENT::Owner", needle, count - 1);
    let result = consume(&packet);
    assert!(
        result.is_err(),
        "dangling relation owner_id must be rejected"
    );
}

#[test]
fn ingestion_rejects_dangling_relation_change_id() {
    // Change ONLY the relation's change_id to nonexistent, leaving the changes
    // array entry intact. Use replacen to replace just the last occurrence.
    let needle = "\"change_id\": \"change:lib/My/App.pm:15:return\"";
    let count = EXACT_RETURN_PACKET.matches(needle).count();
    // Replace the LAST occurrence (the relation ref) with a bogus value.
    let packet =
        EXACT_RETURN_PACKET.replacen(needle, "\"change_id\": \"change:NONEXISTENT\"", count);
    // Restore the earlier occurrences (changes array) back to original.
    let packet = packet.replacen("\"change_id\": \"change:NONEXISTENT\"", needle, count - 1);
    let result = consume(&packet);
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(
        result.is_err(),
        "dangling relation change_id must be rejected"
    );
    assert!(
        err.contains("unknown change_id"),
        "error must name the referential-integrity check: {err}"
    );
}

#[test]
fn ingestion_accepts_unresolved_relation_change_id_sentinel() {
    // `change:unresolved` is the producer's explicit unbound-relation sentinel.
    // It is not a dangling change reference and must remain valid for relation-
    // only evidence packets.
    let needle = "\"change_id\": \"change:lib/My/App.pm:15:return\"";
    let count = EXACT_RETURN_PACKET.matches(needle).count();
    let packet =
        EXACT_RETURN_PACKET.replacen(needle, "\"change_id\": \"change:unresolved\"", count);
    let packet = packet.replacen("\"change_id\": \"change:unresolved\"", needle, count - 1);
    let result = consume(&bless_fingerprint(&packet));
    assert!(
        result.is_ok(),
        "`change:unresolved` must be accepted as intentional unbound relation evidence: {:?}",
        result.err()
    );
}

#[test]
fn ingestion_accepts_well_formed_reference_packet() {
    let result = consume(EXACT_RETURN_PACKET);
    assert!(
        result.is_ok(),
        "the well-formed reference packet must pass all ingestion checks: {:?}",
        result.err()
    );
}

// ── Integrity hardening tests (Campaign 31 item 2) ──
// These prove the new ingestion checks reject bad packets, one check per test.
// Each test mutates EXACT_RETURN_PACKET to violate exactly one new check, then
// asserts consume() returns Err naming that check. Mutated packets are blessed
// (fingerprint recomputed) EXCEPT the fingerprint-mismatch test, which by
// definition must keep a stale fingerprint.

#[test]
fn ingestion_rejects_mismatched_packet_fingerprint() {
    // Declare a fingerprint that does NOT match the recomputed value. This is
    // the load-bearing tamper/stale detection: a packet whose declared
    // fingerprint disagrees with its content must be rejected.
    let packet = EXACT_RETURN_PACKET.replace(
        "\"packet_fingerprint\": \"sha256:d23dde44154c2ee8eddf3eae1dd87d585371396ac04608c651b30289a89e74f3\"",
        "\"packet_fingerprint\": \"sha256:0000000000000000000000000000000000000000000000000000000000000000\"",
    );
    let result = consume(&packet);
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(result.is_err(), "a mismatched fingerprint must be rejected");
    assert!(
        err.contains("packet_fingerprint mismatch"),
        "error must name the fingerprint check: {err}"
    );
}

#[test]
fn ingestion_rejects_base_mismatch_against_consumer_request() {
    // The consumer asks for base `feature/x`, but the packet was built for
    // `origin/main`. A cross-branch/cross-repo packet must be rejected.
    let mut options = packet_test_options();
    options.base = Some("feature/x".to_string());
    let result = PerlAdapter.consume_fact_packet(EXACT_RETURN_PACKET, &options);
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(result.is_err(), "a base mismatch must be rejected");
    assert!(
        err.contains("base mismatch"),
        "error must name the base coherence check: {err}"
    );
}

#[test]
fn ingestion_rejects_missing_packet_head() {
    // A complete packet must declare the head it was built against.
    let packet = EXACT_RETURN_PACKET.replace("\"head\": \"HEAD\",", "\"head\": null,");
    let result = consume(&bless_fingerprint(&packet));
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(result.is_err(), "a missing head must be rejected");
    assert!(
        err.contains("input.head"),
        "error must name the head coherence check: {err}"
    );
}

#[test]
fn ingestion_rejects_missing_test_facts_capability() {
    // The packet carries tests/oracles but the producer did not advertise
    // `test_facts`. Strip `test_facts` from the capabilities list.
    let packet = EXACT_RETURN_PACKET.replace(
        "\"capabilities\": [\"syntax\", \"workspace\", \"test_facts\"]",
        "\"capabilities\": [\"syntax\", \"workspace\"]",
    );
    let result = consume(&packet);
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(
        result.is_err(),
        "missing test_facts capability must be rejected"
    );
    assert!(
        err.contains("test_facts"),
        "error must name the capability check: {err}"
    );
}

#[test]
fn ingestion_rejects_malformed_id_with_whitespace() {
    // An ID with internal whitespace is not a stable token (SPEC-0064).
    let packet = EXACT_RETURN_PACKET.replace(
        "change:lib/My/App.pm:15:return",
        "change:lib/My/App.pm:15:bad return",
    );
    let result = consume(&bless_fingerprint(&packet));
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(
        result.is_err(),
        "a whitespace-containing ID must be rejected"
    );
    assert!(
        err.contains("malformed") && err.contains("whitespace"),
        "error must name the ID-format check: {err}"
    );
}

#[test]
fn ingestion_rejects_absolute_file_path() {
    // An absolute file path is not repo-relative (SPEC-0064 path_style). Uses
    // a non-home absolute path so the test fixture string does not trip the
    // repo's check-local-context home-path guard.
    let packet = EXACT_RETURN_PACKET.replace(
        "\"path\": \"lib/My/App.pm\"",
        "\"path\": \"/srv/lib/My/App.pm\"",
    );
    let result = consume(&packet);
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(result.is_err(), "an absolute file path must be rejected");
    assert!(
        err.contains("not repo-relative") && err.contains("absolute"),
        "error must name the path-normalization check: {err}"
    );
}

#[test]
fn ingestion_rejects_backslash_file_path() {
    // A backslash-separated path violates SPEC-0064 (`/`-separated required).
    let packet = EXACT_RETURN_PACKET.replace(
        "\"path\": \"lib/My/App.pm\"",
        "\"path\": \"lib\\\\My\\\\App.pm\"",
    );
    let result = consume(&packet);
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(result.is_err(), "a backslash path must be rejected");
    assert!(
        err.contains("backslash"),
        "error must name the path-separator check: {err}"
    );
}

#[test]
fn ingestion_rejects_stale_file_digest_against_on_disk_source() -> Result<(), String> {
    // Write a real file on disk under the test root at the packet's declared
    // path, then keep the packet's stale `sha256:source` digest. The freshness
    // check recomputes the digest from the on-disk bytes and must reject it.
    let temp =
        std::env::temp_dir().join(format!("ripr-perl-digest-freshness-{}", std::process::id()));
    std::fs::create_dir_all(temp.join("lib/My"))
        .map_err(|err| format!("create dir failed: {err}"))?;
    std::fs::write(
        temp.join("lib/My/App.pm"),
        "# real perl source with different content than the declared digest\n",
    )
    .map_err(|err| format!("write file failed: {err}"))?;
    let mut options = packet_test_options();
    options.root = temp.clone();
    let result = PerlAdapter.consume_fact_packet(EXACT_RETURN_PACKET, &options);
    let err = result.as_ref().err().map(String::as_str).unwrap_or("");
    assert!(result.is_err(), "a stale digest must be rejected");
    assert!(
        err.contains("stale digest"),
        "error must name the digest freshness check: {err}"
    );
    let _ = std::fs::remove_dir_all(&temp);
    Ok(())
}

// ── Managed-mode argv parity with SPEC-0064 (Campaign 31 item 4) ──
// The managed producer (`app::check::invoke_perl_lsp_producer`) builds its
// argv via `perl_facts_export_argv`, which MUST match the surface this
// module's `PerlLspFactExportRequest::render_command` builds. This test pins
// `render_command`'s output to the SPEC-0064-canonical surface; the companion
// test `perl_facts_export_argv_matches_spec_canonical_surface` in
// `app::check::tests` pins the same surface. If either diverges, one fails —
// single-source via test, not via shared code (the perl module is
// cfg(feature = "lang-perl") and the managed producer must compile without it).

#[test]
fn render_command_matches_spec_canonical_surface() -> Result<(), String> {
    let request = PerlLspFactExportRequest::new(
        ".",
        "out.json",
        [
            PerlFactClass::Owners,
            PerlFactClass::Changes,
            PerlFactClass::Tests,
            PerlFactClass::Oracles,
        ],
    )?
    .with_diff_range("origin/main", "HEAD");
    let command = request.render_command();
    assert_eq!(
        command.program, "perl-lsp",
        "the compatibility wrapper program name remains `perl-lsp`; canonical producer identity is `perl-ripr-facts`"
    );
    assert_eq!(
        command.argv,
        vec![
            "ripr-facts",
            "--schema",
            "ripr-perl-facts-v1",
            "--root",
            ".",
            "--base",
            "origin/main",
            "--head",
            "HEAD",
            "--fact-classes",
            "owners,changes,tests,oracles",
            "--out",
            "out.json",
        ]
    );
    assert!(
        !command.argv.iter().any(|arg| arg.starts_with("--ripr-")),
        "render_command must not emit the non-spec `--ripr-*` surface: {:?}",
        command.argv
    );
    Ok(())
}

// ── Two-binary proof harness regression corpus (Campaign 31 item 3) ──
// Three committed regression packets under
// fixtures/perl_cpan_alpha/expected/regression-packets/, one per honest
// outcome (actionable / already-observed / limited). These are REGRESSION
// FIXTURES, not producer proof: they prove the consumer pipeline is intact
// independent of the producer. Real producer proof requires the two-binary
// harness (tests/perl_two_binary_harness.rs) running against real perllsp
// output from perl-lsp-swarm Phase B. Each packet carries real inner digests
// for lib/Pricing.pm and t/pricing.t and is consumed with the real fixture
// root, so item 2's freshness check validates the on-disk source.

/// Resolve the perl_cpan_alpha/input fixture root (where lib/Pricing.pm and
/// t/pricing.t live on disk) for the freshness check.
fn cpan_alpha_input_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/perl_cpan_alpha/input")
}

/// Read one of the three committed regression packets.
fn cpan_alpha_regression_packet(name: &str) -> Result<String, String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/perl_cpan_alpha/expected/regression-packets")
        .join(name);
    std::fs::read_to_string(&path).map_err(|err| format!("read regression packet {path:?}: {err}"))
}

#[test]
fn cpan_alpha_actionable_regression_packet_yields_reachable_unrevealed_candidate()
-> Result<(), String> {
    // Outcome 1 (actionable): the boundary change reaches the weak `ok()`
    // oracle but the oracle does not pin the exact boundary. The honest
    // static classification is ReachableUnrevealed — the changed owner is
    // reachable through a direct call but the weak oracle does not reveal
    // the changed behavior. This is the actionable candidate a bounded
    // test-only repair packet would target (the missing discriminator is the
    // boundary equality). NOT Exposed (that needs a strong aligned oracle).
    let text = cpan_alpha_regression_packet("actionable-weak-ok.json")?;
    let mut options = packet_test_options();
    options.root = cpan_alpha_input_root();
    let packet = PerlAdapter
        .consume_fact_packet(&text, &options)
        .map_err(|err| {
            format!("actionable packet must pass ingestion (incl. on-disk freshness): {err}")
        })?;
    let findings = packet_to_findings(&packet);
    let candidate = findings
        .iter()
        .find(|finding| {
            finding.class == ExposureClass::ReachableUnrevealed
                || finding.class == ExposureClass::WeaklyExposed
        })
        .ok_or_else(|| "the boundary change under a weak oracle must yield a reachable-but-not-revealed (actionable) finding, not Exposed".to_string())?;
    assert_ne!(
        candidate.class,
        ExposureClass::Exposed,
        "a weak oracle must not credit the change as Exposed"
    );
    Ok(())
}

#[test]
fn cpan_alpha_already_observed_regression_packet_suppresses_repair_gap() -> Result<(), String> {
    // Outcome 2 (already-observed): the exact `is()` oracle's observed_sink
    // aligns to the change's changed_observable, so the H2 classifier marks
    // the change already-observed (Exposed, no repair gap needed).
    let text = cpan_alpha_regression_packet("already-observed-exact-is.json")?;
    let mut options = packet_test_options();
    options.root = cpan_alpha_input_root();
    let packet = PerlAdapter
        .consume_fact_packet(&text, &options)
        .map_err(|err| format!("already-observed packet must pass ingestion: {err}"))?;
    let findings = packet_to_findings(&packet);
    let exposed = findings
        .iter()
        .find(|finding| finding.class == ExposureClass::Exposed)
        .ok_or_else(|| {
            "the boundary change with an aligned exact oracle must classify as Exposed (already-observed)"
                .to_string()
        })?;
    assert!(
        exposed.canonical_gap.is_none(),
        "an already-observed (Exposed) finding must NOT carry a repair gap"
    );
    Ok(())
}

#[test]
fn cpan_alpha_dynamic_limited_regression_packet_yields_named_limitation() -> Result<(), String> {
    // Outcome 3 (limited): the changed owner is reached only through dynamic
    // dispatch. The producer emits a dynamic_dispatch boundary + a named
    // limitation, NOT a repair packet. No finding may classify as Exposed or
    // carry a repair gap.
    let text = cpan_alpha_regression_packet("dynamic-limited.json")?;
    let mut options = packet_test_options();
    options.root = cpan_alpha_input_root();
    let packet = PerlAdapter
        .consume_fact_packet(&text, &options)
        .map_err(|err| format!("dynamic-limited packet must pass ingestion: {err}"))?;
    assert_eq!(
        packet.packet_status,
        crate::analysis::language::perl::PacketStatus::Partial,
        "a limited packet has status `partial`"
    );
    assert!(
        !packet.dynamic_boundaries.is_empty(),
        "a dynamic-limited packet must carry a dynamic boundary"
    );
    assert!(
        !packet.limitations.is_empty(),
        "a dynamic-limited packet must carry a named limitation"
    );
    let findings = packet_to_findings(&packet);
    let limited = findings
        .iter()
        .find(|finding| finding.class == ExposureClass::StaticUnknown)
        .ok_or_else(|| {
            "dynamic-limited packet must classify the changed owner as static_unknown with a named dynamic limit"
                .to_string()
        })?;
    assert_eq!(
        limited.static_limit_kind,
        Some(crate::domain::StaticLimitKind::DynamicDispatch),
        "dynamic-limited finding must carry the dynamic_dispatch static limit"
    );
    assert!(
        findings
            .iter()
            .all(|finding| finding.canonical_gap.is_none()),
        "a limited packet must not produce any repair-shaped finding"
    );
    Ok(())
}

// ──────────────────────────────────────────────────────────────────────
// Campaign 31 step 2 — consumer-side contract-freeze parity tests.
//
// The producer (perl-lsp-swarm #3104) now emits `changed_observable`,
// `missing_discriminator` on changes and `observed_sink`,
// `expected_expression` on oracles, plus the `Test2::V1` framework wire name.
// These tests prove ripr's deserializer ACCEPTS a packet carrying the new
// fields (so real producer packets don't fail closed) and that the fields are
// accessible to H2 classification. They use #[serde(default)] so older
// packets without the fields still parse.
// ──────────────────────────────────────────────────────────────────────

#[test]
fn consumer_accepts_packet_with_frozen_contract_fields() -> Result<(), String> {
    // Take the base packet and add the new contract fields to its change + oracle.
    let packet = EXACT_RETURN_PACKET
        .replace(
            "\"changed_text_digest\": \"sha256:return\",",
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"$amount / 2\",\n      \"missing_discriminator\": \"$amount == 100\",",
        )
        .replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"$got\",\n      \"expected_expression\": \"10\",",
        );
    let parsed = consume(&bless_fingerprint(&packet))?;
    let change = parsed
        .change("change:lib/My/App.pm:15:return")
        .ok_or_else(|| "missing change".to_string())?;
    assert_eq!(
        change.changed_observable.as_deref(),
        Some("$amount / 2"),
        "consumer must read changed_observable"
    );
    assert_eq!(
        change.missing_discriminator.as_deref(),
        Some("$amount == 100"),
        "consumer must read missing_discriminator"
    );
    let oracle = parsed
        .oracle("oracle:t/app.t:8:is")
        .ok_or_else(|| "missing oracle".to_string())?;
    assert_eq!(
        oracle.observed_sink.as_deref(),
        Some("$got"),
        "consumer must read observed_sink"
    );
    assert_eq!(
        oracle.expected_expression.as_deref(),
        Some("10"),
        "consumer must read expected_expression"
    );
    Ok(())
}

#[test]
fn consumer_accepts_test2_v1_framework_wire_name() -> Result<(), String> {
    // The producer (post #3104) emits "Test2::V1". ripr's TestFramework must
    // deserialize it — serde rejects unknown enum variants by default, so a
    // missing variant would fail closed on real producer packets.
    let packet = EXACT_RETURN_PACKET.replace("\"Test::More\"", "\"Test2::V1\"");
    let parsed = consume(&packet)?;
    assert_eq!(
        parsed.tests_for_framework(TestFramework::Test2V1).len(),
        1,
        "Test2::V1 framework must deserialize and be queryable"
    );
    assert!(
        TestFramework::Test2V1.supports_strict_actionability(),
        "Test2::V1 must support strict actionability (alpha requirement)"
    );
    Ok(())
}

#[test]
fn consumer_still_parses_legacy_packets_without_frozen_fields() -> Result<(), String> {
    // Backward compat: the base EXACT_RETURN_PACKET has NONE of the new fields.
    // It must still parse (#[serde(default)] on the new fields).
    let parsed = consume(EXACT_RETURN_PACKET)?;
    let change = parsed
        .change("change:lib/My/App.pm:15:return")
        .ok_or_else(|| "missing change".to_string())?;
    assert!(
        change.changed_observable.as_deref().is_none(),
        "legacy packet without changed_observable must default to None, not fail"
    );
    assert!(
        change.missing_discriminator.is_none(),
        "legacy packet without missing_discriminator must default to None"
    );
    Ok(())
}

// ──────────────────────────────────────────────────────────────────────
// PR H1 — mapping-integrity adversarial tests.
//
// These are the FIRST tests to exercise the production mapper
// `packet_to_findings` directly. Before H1, every `related_test.file` was
// built from the PRODUCTION source path (mod.rs:178), so the edit surface
// could point at `lib/*.pm`. These tests pin the H1 contract: the test file
// resolves through `test.file_id`, verify commands are selected by `test_id`,
// dynamic boundaries keep their conservative scope, advisory relations never
// promote past ReachableUnrevealed, and no canonical repair gap is built from
// a generic discriminator label.
// ──────────────────────────────────────────────────────────────────────

/// Drive the production mapper: consume a packet, then map to Findings.
pub(crate) fn findings_from_packet(text: &str) -> Result<Vec<crate::domain::Finding>, String> {
    let packet = consume(&bless_fingerprint(text))?;
    Ok(packet_to_findings(&packet))
}

#[test]
fn perl_displayed_oracle_strength_respects_kind_eligibility() -> Result<(), String> {
    use crate::domain::{ExposureClass, OracleStrength};

    for (kind, expected_strength, expected_class) in [
        (
            "exact_return_assertion",
            OracleStrength::Strong,
            ExposureClass::WeaklyExposed,
        ),
        (
            "smoke_ok",
            OracleStrength::Smoke,
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "dies_only",
            OracleStrength::Unknown,
            ExposureClass::ReachableUnrevealed,
        ),
    ] {
        let packet = edited_packet(EXACT_RETURN_PACKET, |packet| {
            set_first(packet, "oracles", "kind", kind.into())
        })?;
        let findings = findings_from_packet(&packet)?;
        let [finding] = findings.as_slice() else {
            return Err(format!("{kind}: expected one finding"));
        };
        let [related] = finding.related_tests.as_slice() else {
            return Err(format!("{kind}: expected one related test"));
        };
        assert_eq!(finding.class, expected_class, "{kind}");
        assert_eq!(related.oracle_strength, expected_strength, "{kind}");
    }
    Ok(())
}

#[test]
fn perl_displayed_relation_does_not_label_method_receiver_a_direct_call() -> Result<(), String> {
    use crate::domain::{ExposureClass, RelationConfidence, RelationReason};

    for (kind, expected) in [
        (
            "direct_owner_call",
            (
                Some(RelationReason::DirectOwnerCall),
                Some(RelationConfidence::High),
            ),
        ),
        ("method_receiver", (None, None)),
    ] {
        let packet = edited_packet(EXACT_RETURN_PACKET, |packet| {
            set_first(packet, "relations", "relation_kind", kind.into())
        })?;
        let findings = findings_from_packet(&packet)?;
        let [finding] = findings.as_slice() else {
            return Err(format!("{kind}: expected one finding"));
        };
        let [related] = finding.related_tests.as_slice() else {
            return Err(format!("{kind}: expected one related test"));
        };
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{kind}");
        assert_eq!(
            (related.relation_reason, related.relation_confidence),
            expected,
            "{kind}"
        );
    }
    Ok(())
}

/// Recompute and patch the `packet_fingerprint` field of a packet's JSON text
/// so a test-built (mutated) packet passes the production fingerprint check.
/// This mirrors exactly what a real producer must do after building a packet,
/// and keeps the production `validate_ingestion` check strict rather than
/// forking a test-only validation path. Returns the JSON with the fingerprint
/// rewritten to the recomputed value. Panics-free: a malformed packet is
/// returned unchanged so the downstream `consume()` reports the real error.
fn bless_fingerprint(text: &str) -> String {
    // Recompute from a single typed parse; bail out (return input unchanged)
    // if the packet does not parse, so `consume()` surfaces the genuine error.
    let Ok(packet) = serde_json::from_str::<PerlFactPacket>(text) else {
        return text.to_string();
    };
    let recomputed = packet.recompute_packet_fingerprint();
    rewrite_fingerprint_field(text, &recomputed)
}

/// Replace the value of the `"packet_fingerprint"` field in `text` with
/// `new_value`, preserving the surrounding JSON. Done by locating the
/// `"packet_fingerprint": "<old>"` substring and swapping `<old>`. Returns
/// `text` unchanged if the field is not found.
fn rewrite_fingerprint_field(text: &str, new_value: &str) -> String {
    let key = "\"packet_fingerprint\":";
    let Some(key_pos) = text.find(key) else {
        return text.to_string();
    };
    let value_start = key_pos + key.len();
    let Some(open_quote) = text[value_start..].find('"') else {
        return text.to_string();
    };
    let value_open = value_start + open_quote + 1;
    let Some(close_quote) = text[value_open..].find('"') else {
        return text.to_string();
    };
    let value_close = value_open + close_quote;
    let mut result = String::with_capacity(text.len() + new_value.len());
    result.push_str(&text[..value_open]);
    result.push_str(new_value);
    result.push_str(&text[value_close..]);
    result
}

// ──────────────────────────────────────────────────────────────────────
// PR H2 — classification semantics: the "already-observed" outcome.
//
// H2 uses oracle.observed_sink aligned to change.changed_observable to
// distinguish a test that ALREADY discriminates the changed sink (Exposed /
// already-observed — no test needed) from one that merely reaches the owner
// (WeaklyExposed). This is the discrimination distinction: owner-
// target identity is NOT observation (the false-exposed family). These tests
// pin both the promotion and the fail-closed behavior.
// ──────────────────────────────────────────────────────────────────────

/// A packet where a strong-exact oracle's `observed_sink` aligns exactly to
/// the change's `changed_observable` must classify `Exposed` (already-observed),
/// emit `perl_already_discriminated:` evidence, and carry NO repair gap
/// (no test needs adding). This is maintainer end-state outcome #2.
#[test]
fn h2_sink_aligned_oracle_classifies_exposed_and_suppresses_repair_gap() -> Result<(), String> {
    // changed_observable == observed_sink == "$amount / 2" (exact alignment).
    let packet = EXACT_RETURN_PACKET
        .replace(
            "\"changed_text_digest\": \"sha256:return\",",
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"$amount / 2\",",
        )
        .replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"$amount / 2\",\n      \"expected_expression\": \"10\",",
        );
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::Exposed,
        "sink-aligned strong oracle must classify Exposed (already-observed)"
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|e| e.starts_with("perl_already_discriminated:")),
        "already-observed must emit perl_already_discriminated evidence"
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|e| e.starts_with("perl_suggested_test_location")),
        "already-observed must NOT suggest a test location (no test needed)"
    );
    assert!(
        finding.canonical_gap.is_none(),
        "already-observed must carry no repair gap"
    );
    assert!(
        finding.activation.missing_discriminators.is_empty(),
        "already-observed must have no missing discriminator"
    );
    Ok(())
}

/// RIPR-SPEC-0235 rule 5 and example 28: sink alignment uses the same oracle
/// binding as classification. An oracle whose `test_id` is not the relation's
/// test is absent for that relation, so an aligned sink in another test's
/// oracle must not make the change `Exposed`.
#[test]
fn h2_aligned_sink_on_another_tests_oracle_does_not_promote() -> Result<(), String> {
    let aligned = EXACT_RETURN_PACKET
        .replace(
            "\"changed_text_digest\": \"sha256:return\",",
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"$amount / 2\",",
        )
        .replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"$amount / 2\",",
        );
    // Control: the same packet with the oracle bound to the relation's test
    // is Exposed, so the cross-test packet below differs only in the binding.
    let control = findings_from_packet(&aligned)?;
    assert_eq!(
        control.first().map(|finding| &finding.class),
        Some(&crate::domain::ExposureClass::Exposed),
        "control: an aligned sink on the relation's own test is Exposed"
    );
    let oracle_test = "\"oracle_id\": \"oracle:t/app.t:8:is\",\n      \"test_id\": \"test:t/app.t:test_discount_threshold\",";
    if !aligned.contains(oracle_test) {
        return Err("fixture drifted: oracle test_id line not found".to_string());
    }
    let cross_test = aligned.replace(
        oracle_test,
        "\"oracle_id\": \"oracle:t/app.t:8:is\",\n      \"test_id\": \"test:t/other.t:test_other\",",
    );
    let findings = findings_from_packet(&cross_test)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::ReachableUnrevealed,
        "another test's oracle is absent for the relation"
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|e| e.starts_with("perl_already_discriminated:")),
        "a cross-test oracle must not emit already-discriminated evidence"
    );
    let related = finding
        .related_tests
        .first()
        .ok_or_else(|| "expected the relation's related test".to_string())?;
    assert_eq!(
        related.oracle, None,
        "another test's assertion is not displayed as this test's oracle"
    );
    assert_eq!(
        related.oracle_strength,
        crate::domain::OracleStrength::Unknown,
        "another test's oracle strength is not credited to this test"
    );
    Ok(())
}

/// A strong-exact oracle whose `observed_sink` does NOT match the change's
/// `changed_observable` must NOT classify Exposed. Owner-target identity is
/// not sink observation — this is the cardinal false-exposed guard.
#[test]
fn h2_non_aligned_sink_stays_weakly_exposed() -> Result<(), String> {
    // changed_observable = "$rate * 0.9" but observed_sink = "$amount / 2".
    // Same owner, strong oracle, but the oracle observes a DIFFERENT sink.
    let packet = EXACT_RETURN_PACKET
        .replace(
            "\"changed_text_digest\": \"sha256:return\",",
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"$rate * 0.9\",",
        )
        .replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"$amount / 2\",\n      \"expected_expression\": \"10\",",
        );
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    // #6606: pin the exact class, so a regression to `static_unknown` or
    // `no_static_path` cannot pass as "not exposed".
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::WeaklyExposed,
        "non-aligned sink keeps the strong oracle's weak credit, never Exposed"
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|e| e.starts_with("perl_already_discriminated:")),
        "non-aligned sink must not emit already-discriminated evidence"
    );
    Ok(())
}

/// RIPR-SPEC-0235 rule 19 (#9418): an exact oracle on one input observes what
/// a pattern does with that input, not which inputs it accepts, so equal sink
/// text does not make a changed pattern `exposed`. Sinks with no pattern keep
/// rule 9's alignment.
#[test]
fn h2_changed_pattern_is_not_observed_by_equal_sink_text() -> Result<(), String> {
    let class_for = |sink: &str| -> Result<crate::domain::ExposureClass, String> {
        let packet = EXACT_RETURN_PACKET
            .replace(
                "\"changed_text_digest\": \"sha256:return\",",
                &format!(
                    "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"{sink}\","
                ),
            )
            .replace(
                "\"expression\": \"is($got, 10, 'discount threshold')\",",
                &format!(
                    "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"{sink}\","
                ),
            );
        Ok(findings_from_packet(&packet)?
            .first()
            .ok_or_else(|| "expected one finding".to_string())?
            .class
            .clone())
    };
    for pattern in [
        "$s =~ /^v?[0-9]+$/ ? 1 : 0",
        "$s !~ /x/",
        "split /,/, $s",
        "split(/,/, $s)",
        "$s =~ m{ab}",
        "qr/ab/",
        "$s =~ s/a/b/r",
        "$s =~ tr/a/b/r",
    ] {
        assert_eq!(
            class_for(pattern)?,
            crate::domain::ExposureClass::WeaklyExposed,
            "a changed pattern must not align by equal text: {pattern}"
        );
    }
    // Controls: the words `s`, `m` and `y` as a variable, a method, a hash key
    // or part of a longer name apply no pattern, so equal text still aligns.
    for plain in [
        "$amount / 2",
        "$s * $y",
        "$obj->s(1)",
        "{ s => 1 }",
        "$rate * 0.9",
    ] {
        assert_eq!(
            class_for(plain)?,
            crate::domain::ExposureClass::Exposed,
            "a sink with no pattern keeps exact alignment: {plain}"
        );
    }
    Ok(())
}

/// RIPR-SPEC-0235 rule 22 (#8979): an exact oracle on one input observes the
/// value at that input, not whether the input sits near a changed ordering
/// threshold, and the packet has no row-owned predicate-input fact, so equal
/// sink text on a changed ordering comparison is `static_unknown` with no gap
/// and no location, never `exposed`, unless the oracle's owner call passes the
/// threshold literal. Equal sink text with no ordering comparison, including
/// `->` and `=>`, keeps rule 9's alignment.
#[test]
fn h2_changed_ordering_comparison_is_not_observed_by_equal_sink_text() -> Result<(), String> {
    let finding_for = |sink: &str| -> Result<crate::domain::Finding, String> {
        let packet = EXACT_RETURN_PACKET
            .replace(
                "\"changed_text_digest\": \"sha256:return\",",
                &format!(
                    "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"{sink}\","
                ),
            )
            .replace(
                "\"expression\": \"is($got, 10, 'discount threshold')\",",
                &format!(
                    "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"{sink}\","
                ),
            );
        Ok(findings_from_packet(&packet)?
            .first()
            .ok_or_else(|| "expected one finding".to_string())?
            .clone())
    };
    for comparison in [
        "'gold' if 1000 <= $points",
        "$points >= 1000",
        "$n < 3",
        "$n > 3",
        "$a lt $b",
        "$a ge $b",
        "$a <=> $b",
        "$a cmp $b",
    ] {
        let finding = finding_for(comparison)?;
        assert_eq!(
            finding.class,
            crate::domain::ExposureClass::StaticUnknown,
            "a changed ordering comparison must not align by equal text: {comparison}"
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|e| e.starts_with("perl_already_discriminated:")),
            "{comparison}: no already-discriminated evidence"
        );
        assert!(
            finding
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| step.contains("on each side of the boundary")),
            "{comparison}: the next step says what settles it"
        );
        // Rule 13: no gap and no suggested test location or assertion.
        assert!(
            finding.canonical_gap.is_none(),
            "{comparison}: an unknown threshold input emits no canonical gap"
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|e| e.starts_with("perl_suggested_")),
            "{comparison}: no suggested test location or assertion"
        );
    }
    // An owner call whose literal argument is the threshold keeps the
    // alignment: that test does put an input on the boundary.
    let on_threshold = EXACT_RETURN_PACKET
        .replace(
            "\"changed_text_digest\": \"sha256:return\",",
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"$amount >= 100\",",
        )
        .replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            "\"expression\": \"is(discount(100), 10, 'discount threshold')\",\n      \"observed_sink\": \"$amount >= 100\",",
        );
    let exposed = findings_from_packet(&on_threshold)?
        .first()
        .ok_or_else(|| "expected one finding".to_string())?
        .class
        .clone();
    assert_eq!(
        exposed,
        crate::domain::ExposureClass::Exposed,
        "a literal threshold input in the owner call keeps exact alignment"
    );
    // A far literal in the owner call is not a threshold input: the test
    // asserts the value at 5, not near 100.
    let far = EXACT_RETURN_PACKET
        .replace(
            "\"changed_text_digest\": \"sha256:return\",",
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"$amount >= 100\",",
        )
        .replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            "\"expression\": \"is(discount(5), 10, 'discount threshold')\",\n      \"observed_sink\": \"$amount >= 100\",",
        );
    assert_eq!(
        findings_from_packet(&far)?
            .first()
            .ok_or_else(|| "expected one finding".to_string())?
            .class,
        crate::domain::ExposureClass::StaticUnknown,
        "discount(5) against >= 100 is not a threshold input"
    );
    // The aligned oracle's own call is far, but a later strong exact oracle of
    // the same test calls the owner on the threshold: that supplies the input.
    let second_oracle = far.replace(
        "      \"provenance_refs\": [\"prov:oracle:1\"]\n    }\n  ],",
        "      \"provenance_refs\": [\"prov:oracle:1\"]\n    },\n    {\n      \"oracle_id\": \"oracle:t/app.t:9:is\",\n      \"test_id\": \"test:t/app.t:test_discount_threshold\",\n      \"kind\": \"exact_return_assertion\",\n      \"strength\": \"strong_exact\",\n      \"target_owner_id\": \"perl:lib/My/App.pm::My::App::discount\",\n      \"expression\": \"is(discount(100), 10, 'at the threshold')\",\n      \"range\": {\"start_line\": 9, \"start_column\": 1, \"end_line\": 9, \"end_column\": 40},\n      \"confidence\": \"medium\",\n      \"provenance_refs\": [\"prov:oracle:1\"]\n    }\n  ],",
    );
    assert_ne!(second_oracle, far, "the second oracle must be inserted");
    assert_eq!(
        findings_from_packet(&second_oracle)?
            .first()
            .ok_or_else(|| "expected one finding".to_string())?
            .class,
        crate::domain::ExposureClass::Exposed,
        "a later strong exact oracle on the threshold supplies the input"
    );
    // Controls: arrows, fat commas, hash keys named like the operators and
    // equality tests are not ordering comparisons, so equal text still aligns.
    for plain in [
        "$obj->total",
        "{ lt => 1 }",
        "$h{gt}",
        "$rate * 0.9",
        "$a eq $b",
        "$a == $b",
    ] {
        assert_eq!(
            finding_for(plain)?.class,
            crate::domain::ExposureClass::Exposed,
            "a sink with no ordering comparison keeps exact alignment: {plain}"
        );
    }
    Ok(())
}

/// RIPR-SPEC-0235 rule 20 (#9416): a direct owner call no oracle is linked to,
/// in a test that also asserts through a code reference, may be observed
/// through a closure the owner returned, so it reads `static_unknown` with a
/// named limit. The same call with no code reference stays a gap.
#[test]
fn closure_oracle_beside_an_unlinked_owner_call_is_unknown_not_a_gap() -> Result<(), String> {
    let unlinked = |expression: &str| {
        EXACT_RETURN_PACKET
            .replace(
                "\"oracle_id\": \"oracle:t/app.t:8:is\",\n      \"relation_kind\"",
                "\"oracle_id\": null,\n      \"relation_kind\"",
            )
            .replace(
                "\"target_owner_id\": \"perl:lib/My/App.pm::My::App::discount\",",
                "\"target_owner_id\": null,",
            )
            .replace("is($got, 10, 'discount threshold')", expression)
    };
    let first = |packet: &str| -> Result<crate::domain::Finding, String> {
        findings_from_packet(packet)?
            .into_iter()
            .next()
            .ok_or_else(|| "expected one finding".to_string())
    };

    for coderef in [
        "is($c->(), 10, 'counter starts')",
        "is(&$c(), 10, 'counter starts')",
        "is(&{$c}(), 10, 'counter starts')",
    ] {
        let finding = first(&unlinked(coderef))?;
        assert_eq!(
            finding.class,
            crate::domain::ExposureClass::StaticUnknown,
            "{coderef}"
        );
        assert_eq!(
            finding.static_limit_kind,
            Some(crate::domain::StaticLimitKind::DynamicDispatch),
            "{coderef}"
        );
        assert!(finding.canonical_gap.is_none(), "{coderef}");
        assert!(
            finding
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| step.contains("code reference")),
            "{coderef}"
        );
    }

    // Controls: no code reference, `&&` written without spaces, or an oracle
    // that is linked to the owner.
    for logical_and in [
        "ok($got&&$ready, 'counter starts')",
        "ok($got &&{ready => 1}, 'counter starts')",
    ] {
        let finding = first(&unlinked(logical_and))?;
        assert_eq!(
            finding.class,
            crate::domain::ExposureClass::ReachableUnrevealed,
            "{logical_and}"
        );
    }
    let plain = first(&unlinked("is($got, 10, 'discount threshold')"))?;
    assert_eq!(
        plain.class,
        crate::domain::ExposureClass::ReachableUnrevealed
    );
    let linked = first(&EXACT_RETURN_PACKET.replace(
        "is($got, 10, 'discount threshold')",
        "is($c->(), 10, 'counter starts')",
    ))?;
    assert_ne!(linked.class, crate::domain::ExposureClass::StaticUnknown);
    Ok(())
}

/// RIPR-SPEC-0235 rule 21 (#9420): an added source line no change or owner
/// covers, in a file whose owner-less boundaries name a static limit, reads
/// `static_unknown` with that limit instead of nothing. Covered lines, blank
/// and comment lines, files without such a boundary and test files stay as
/// they were.
#[test]
fn uncovered_top_level_line_beside_file_boundaries_is_a_stated_limit() -> Result<(), String> {
    let boundary = r#""dynamic_boundaries": [
    {
      "boundary_id": "boundary:lib/My/App.pm:symbol_table_mutation:1",
      "kind": "symbol_table_mutation",
      "file_id": "file:lib/My/App.pm",
      "owner_id": null,
      "range": {"start_line": 28, "start_column": 1, "end_line": 28, "end_column": 20},
      "confidence": "high",
      "provenance_refs": []
    }
  ],"#;
    let with_boundary = EXACT_RETURN_PACKET.replace("\"dynamic_boundaries\": [],", boundary);
    let diff_of = |path: &str, lines: &[(usize, &str)]| ChangedFile {
        path: std::path::PathBuf::from(path),
        added_lines: lines
            .iter()
            .map(|&(line, text)| crate::analysis::diff::ChangedLine {
                line,
                text: text.to_string(),
                new_side_line: line,
            })
            .collect(),
        removed_lines: Vec::new(),
    };
    let unowned = |packet_text: &str, file: &ChangedFile| -> Result<Vec<_>, String> {
        let packet = consume(&bless_fingerprint(packet_text))?;
        Ok(unowned_change_findings(
            &packet,
            std::slice::from_ref(file),
            &super::ObservedSources::new(std::path::Path::new(".")),
        ))
    };

    // Line 30 sits past the only owner (12 to 20) and change (15); 19 is
    // covered by the owner alone and 21 by the one-line tolerance after it
    // (the producer's lines are zero-based, SPEC-0064's one-based); 22 is the
    // first line past that tolerance; 31 and 32 are a comment and a blank line.
    let file = diff_of(
        "lib/My/App.pm",
        &[
            (30, "my %M = (a => 3);"),
            (19, "return 2;"),
            (21, "return 3;"),
            (22, "my $z = 1;"),
            (31, "# note"),
            (32, "  "),
        ],
    );
    let findings = unowned(&with_boundary, &file)?;
    let mut lines: Vec<usize> = findings.iter().map(|f| f.probe.location.line).collect();
    lines.sort_unstable();
    assert_eq!(lines, vec![22, 30], "only the uncovered code lines");
    let finding = findings
        .iter()
        .find(|f| f.probe.location.line == 30)
        .ok_or("finding on line 30")?;
    assert_eq!(finding.class, crate::domain::ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(crate::domain::StaticLimitKind::Metaprogramming)
    );
    assert!(finding.canonical_gap.is_none());
    assert!(finding.related_tests.is_empty());

    // Controls: no owner-less boundary, a boundary owned by a sub, a test file.
    assert!(unowned(EXACT_RETURN_PACKET, &file)?.is_empty());
    let owned = with_boundary.replace(
        "\"owner_id\": null,\n      \"range\": {\"start_line\": 28",
        "\"owner_id\": \"perl:lib/My/App.pm::My::App::discount\",\n      \"range\": {\"start_line\": 28",
    );
    assert!(unowned(&owned, &file)?.is_empty());
    let test_file = diff_of("t/app.t", &[(30, "ok(1);")]);
    assert!(unowned(&with_boundary, &test_file)?.is_empty());
    Ok(())
}

/// An advisory relation (file_proximity) with a matching sink must NOT
/// classify Exposed. The relation-kind gate holds even when sinks align —
/// only DirectOwnerCall can prove observation.
#[test]
fn h2_advisory_relation_with_matching_sink_does_not_promote() -> Result<(), String> {
    // Matching sinks, but the relation is file_proximity (advisory).
    let packet = EXACT_RETURN_PACKET
        .replace(
            "\"changed_text_digest\": \"sha256:return\",",
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"$amount / 2\",",
        )
        .replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"$amount / 2\",",
        )
        .replace("\"direct_owner_call\"", "\"file_proximity\"");
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::ReachableUnrevealed,
        "file_proximity is capped at ReachableUnrevealed even with a matching sink (rule 7)"
    );
    Ok(())
}

/// Token-substring coincidence must NOT pass as sink alignment. `buffer` vs
/// `buffered_stream` is the recurring false-exposed family — the sink must
/// match exactly, not as a substring.
#[test]
fn h2_token_substring_coincidence_does_not_align() -> Result<(), String> {
    // changed_observable = "buffer", observed_sink = "buffered_stream".
    // Substring coincidence — must NOT align.
    let packet = EXACT_RETURN_PACKET
        .replace(
            "\"changed_text_digest\": \"sha256:return\",",
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"buffer\",",
        )
        .replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"buffered_stream\",",
        );
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::WeaklyExposed,
        "token-substring coincidence (buffer vs buffered_stream) must not align"
    );
    Ok(())
}

/// `return <expr>` alignment: a change whose observable is `return $x` aligns
/// to an oracle observing `$x` (the normalized form). This is the legitimate
/// aliasing the helper accepts.
#[test]
fn h2_return_prefix_aliasing_aligns() -> Result<(), String> {
    let packet = EXACT_RETURN_PACKET
        .replace(
            "\"changed_text_digest\": \"sha256:return\",",
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"return $discounted\",",
        )
        .replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"$discounted\",",
        );
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::Exposed,
        "`return $x` observable must align to `$x` observed_sink (normalized)"
    );
    Ok(())
}

/// RIPR-SPEC-0235 rule 9, example 19: a sink that differs from the changed
/// observable only in whitespace outside a quoted literal is the same sink.
/// Whitespace that separates two identifier characters or sits inside a literal is
/// part of the value and keeps the finding at `weakly_exposed`.
#[test]
fn h2_sink_whitespace_aligns_outside_literals_only() -> Result<(), String> {
    use crate::domain::ExposureClass;
    for (observable, sink, expected) in [
        ("$amount*0.9", "$amount * 0.9", ExposureClass::Exposed),
        (
            "return  $amount *0.9",
            "$amount* 0.9",
            ExposureClass::Exposed,
        ),
        ("$a - -1", "$a- -1", ExposureClass::Exposed),
        ("'a  b'", "'a b'", ExposureClass::WeaklyExposed),
        ("$a lt $b", "$altb", ExposureClass::WeaklyExposed),
        ("scalar @a", "scalar@a", ExposureClass::Exposed),
        ("$a - -1", "$a--1", ExposureClass::WeaklyExposed),
        ("$a =~ $b", "$a = ~$b", ExposureClass::WeaklyExposed),
        ("1 . 5", "1.5", ExposureClass::WeaklyExposed),
        ("$x =~ /a  b/", "$x =~ /a b/", ExposureClass::WeaklyExposed),
        ("q(a, b)", "q(a,b)", ExposureClass::WeaklyExposed),
        (
            "$amount * 0.9",
            "$amount * 0.8",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let packet = with_sinks(observable, Some(sink));
        assert_eq!(
            first_finding_misses(&packet)?.0,
            expected,
            "{observable:?} vs {sink:?}"
        );
    }
    Ok(())
}

/// RIPR-SPEC-0235 rule 18, example 32: a producer that wrote
/// `changed_observable: null` found nothing for a sink to align to, so a strong
/// oracle on the owner is unknown, not a gap. A packet that never carried the
/// field (an older packet) keeps `weakly_exposed`.
#[test]
fn h2_producer_declared_absent_observable_is_unknown_not_a_gap() -> Result<(), String> {
    use crate::domain::ExposureClass;
    let declared_null = EXACT_RETURN_PACKET.replace(
        "\"changed_text_digest\": \"sha256:return\",",
        "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": null,",
    );
    assert_ne!(declared_null, EXACT_RETURN_PACKET);
    let findings = findings_from_packet(&declared_null)?;
    let finding = findings.first().ok_or("expected one finding")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(finding.activation.missing_discriminators.is_empty());
    let next_step = finding.recommended_next_step.as_deref().unwrap_or("");
    assert!(next_step.contains("found no observable"), "{next_step}");
    assert!(!next_step.contains("Add a focused"), "{next_step}");
    assert_eq!(
        first_finding_misses(EXACT_RETURN_PACKET)?.0,
        ExposureClass::WeaklyExposed,
        "a packet without the field keeps today's class"
    );
    Ok(())
}

/// Spacing that can carry meaning never aligns, even inside constructs the
/// canonical form does not model (regex bodies, `q` forms, `$"`).
#[test]
fn sink_text_eq_fails_closed_on_spacing_that_carries_meaning() {
    for (left, right) in [
        ("$\" . \"a, b\"", "$\" . \"a,b\""),
        ("m{a, b}", "m{a,b}"),
        ("$a / 2", "$a/2"),
        ("$a == -1", "$a==-1"),
        ("1 # note\n + 2", "1 # note + 2"),
    ] {
        assert!(!sink_text_eq(left, right), "{left:?} vs {right:?}");
    }
    assert!(sink_text_eq("$a == 1", "$a==1"));
}

/// `t/app.t` must NEVER project the production source path as the related-test
/// file. Every `related_tests[*].file` must resolve to the test file.
#[test]
fn h1_production_source_path_never_becomes_related_test_file() -> Result<(), String> {
    let findings = findings_from_packet(EXACT_RETURN_PACKET)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding from EXACT_RETURN_PACKET".to_string())?;
    assert!(
        finding.related_tests.iter().all(|t| {
            let p = t.file.display().to_string();
            p == "t/app.t"
        }),
        "every related-test file must be the TEST path (t/app.t), never the \
         production source (lib/My/App.pm); got: {:?}",
        finding
            .related_tests
            .iter()
            .map(|t| t.file.display().to_string())
            .collect::<Vec<_>>()
    );
    // The probe location, by contrast, IS the production source — that's
    // correct and must remain so.
    assert_eq!(
        finding.probe.location.file.display().to_string(),
        "lib/My/App.pm",
        "probe location stays on the production source file"
    );
    Ok(())
}

/// The related-test line must come from the TestFact range, not the hardcoded
/// `1`. EXACT_RETURN_PACKET's test starts at line 4; its oracle at line 8.
#[test]
fn h1_related_test_line_uses_test_range_not_hardcoded_one() -> Result<(), String> {
    let findings = findings_from_packet(EXACT_RETURN_PACKET)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    let related = finding
        .related_tests
        .first()
        .ok_or_else(|| "expected a related test".to_string())?;
    assert_ne!(
        related.line, 1,
        "related-test line must not be the hardcoded 1"
    );
    assert!(
        related.line >= 4,
        "related-test line should reflect the test/oracle range (>=4); got {}",
        related.line
    );
    Ok(())
}

/// A `file_proximity` relation must NOT promote the change to `WeaklyExposed`.
/// It is advisory-only and is capped at `ReachableUnrevealed`, and carries no
/// repair-gap fields (no `perl_suggested_test_location`). The packet carries a
/// concrete `discriminator:` digest, so the `direct_owner_call` control does
/// emit a location and the location check discriminates (#6606).
#[test]
fn h1_file_proximity_relation_is_not_eligible() -> Result<(), String> {
    let with_discriminator = EXACT_RETURN_PACKET.replace(
        "\"changed_text_digest\": \"sha256:return\"",
        "\"changed_text_digest\": \"discriminator:$amount == $threshold\"",
    );
    let location = |finding: &crate::domain::Finding| {
        finding
            .evidence
            .iter()
            .any(|e| e.starts_with("perl_suggested_test_location"))
    };
    let control = findings_from_packet(&with_discriminator)?;
    let control = control
        .first()
        .ok_or_else(|| "expected one control finding".to_string())?;
    assert_eq!(control.class, crate::domain::ExposureClass::WeaklyExposed);
    assert!(
        location(control),
        "control: direct_owner_call with a concrete discriminator emits a location"
    );

    let packet = with_discriminator.replace("\"direct_owner_call\"", "\"file_proximity\"");
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::ReachableUnrevealed,
        "file_proximity is capped at ReachableUnrevealed"
    );
    assert!(
        !location(finding),
        "file_proximity must not emit a repair-gap test location"
    );
    Ok(())
}

/// Rewrites `EXACT_RETURN_PACKET` as a `partial` packet whose relations are
/// replaced by `relations` (a JSON array), so a test names exactly which
/// change-linked evidence survives.
fn partial_packet_with_relations(relations: serde_json::Value) -> Result<String, String> {
    let mut packet: serde_json::Value =
        serde_json::from_str(EXACT_RETURN_PACKET).map_err(|error| format!("parse: {error}"))?;
    packet["packet_status"] = serde_json::json!("partial");
    packet["relations"] = relations;
    serde_json::to_string(&packet).map_err(|error| format!("serialize: {error}"))
}

/// #8352: a `partial` packet whose only linkage is `file_proximity`, or that
/// has no relation at all, establishes nothing about the change. It must
/// classify `static_unknown` (never `reachable_unrevealed` or `no_static_path`,
/// which read as an assessed result), carry no canonical gap or repair
/// evidence (the shared validator, tested in the output layer, rejects partial packets).
#[test]
fn partial_packet_without_change_linked_relations_is_static_unknown() -> Result<(), String> {
    use crate::domain::ExposureClass;
    let proximity_only = {
        let mut packet: serde_json::Value =
            serde_json::from_str(EXACT_RETURN_PACKET).map_err(|error| format!("parse: {error}"))?;
        let relations = packet["relations"]
            .as_array_mut()
            .ok_or("fixture relations must be an array")?;
        assert!(!relations.is_empty(), "fixture must carry a relation");
        for relation in relations.iter_mut() {
            relation["relation_kind"] = serde_json::json!("file_proximity");
        }
        packet["packet_status"] = serde_json::json!("partial");
        serde_json::to_string(&packet).map_err(|error| format!("serialize: {error}"))?
    };

    for (label, text) in [
        ("file_proximity only", proximity_only),
        (
            "no relations",
            partial_packet_with_relations(serde_json::json!([]))?,
        ),
    ] {
        let findings = findings_from_packet(&text)?;
        assert!(
            !findings.is_empty(),
            "{label}: the change must still project"
        );
        for finding in &findings {
            assert_eq!(
                finding.class,
                ExposureClass::StaticUnknown,
                "{label}: a partial packet with no change-linked relation must be static_unknown"
            );
            assert!(finding.canonical_gap.is_none(), "{label}: no canonical gap");
            assert!(
                !finding.evidence.iter().any(|entry| {
                    entry.starts_with("perl_suggested_test_location")
                        || entry.starts_with("perl_suggested_assertion")
                }),
                "{label}: no repair evidence: {:?}",
                finding.evidence
            );
        }
    }
    Ok(())
}

/// Discrimination for the case above: the same file_proximity-only relations in
/// a `complete` packet keep their advisory class, and a `partial` packet with a
/// change-linked `direct_owner_call` keeps its earned class. Only the
/// partial-and-unlinked combination collapses to `static_unknown`.
#[test]
fn static_unknown_for_partial_unlinked_packets_does_not_swallow_linked_or_complete()
-> Result<(), String> {
    use crate::domain::ExposureClass;
    let (complete_class, _) = first_finding_misses(
        &EXACT_RETURN_PACKET.replace("\"direct_owner_call\"", "\"file_proximity\""),
    )?;
    assert_eq!(complete_class, ExposureClass::ReachableUnrevealed);
    let (partial_linked_class, _) = first_finding_misses(&EXACT_RETURN_PACKET.replace(
        "\"packet_status\": \"complete\"",
        "\"packet_status\": \"partial\"",
    ))?;
    assert_eq!(partial_linked_class, ExposureClass::WeaklyExposed);
    Ok(())
}

/// The emitted verify command must belong to the selected test (keyed by
/// `test_id`), never a different test's runner. EXACT_RETURN_PACKET's verify
/// command is `prove t/app.t` scoped to `test:t/app.t:test_discount_threshold`.
#[test]
fn h1_verify_command_belongs_to_selected_test() -> Result<(), String> {
    let findings = findings_from_packet(EXACT_RETURN_PACKET)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    let verify = finding
        .evidence
        .iter()
        .find_map(|e| e.strip_prefix("perl_verify_command: "))
        .ok_or_else(|| "expected a perl_verify_command".to_string())?;
    assert_eq!(
        verify, "prove t/app.t",
        "verify command must be the per-test command, not a global scan result"
    );
    Ok(())
}

/// A dynamic boundary on a DIFFERENT explicit owner AND a different file must
/// not block this change's classification. (A boundary on the *changed file*
/// conservatively blocks regardless of owner — that is tested separately by
/// `h1_ownerless_file_boundary_still_blocks`. This test isolates the
/// owner-match path: boundary is on another file+owner entirely.)
#[test]
fn h1_boundary_on_explicit_other_owner_does_not_block() -> Result<(), String> {
    // Add a second file for the boundary to live on (different from the changed
    // file and the test file), owned by a different owner.
    let packet = EXACT_RETURN_PACKET
        .replace(
            "\"dynamic_boundaries\": []",
            "\"dynamic_boundaries\": [{\
           \"boundary_id\":\"bnd:other-owner\",\
           \"kind\":\"dynamic_dispatch\",\
           \"file_id\":\"file:lib/Other.pm\",\
           \"owner_id\":\"perl:lib/Other.pm::Other::thing\",\
           \"range\":{\"start_line\":1,\"start_column\":1,\"end_line\":1,\"end_column\":2},\
           \"confidence\":\"medium\",\
           \"provenance_refs\":[\"prov:bnd:1\"]\
         }]",
        )
        .replace(
            "\"provenance_refs\":[\"prov:runner:1\"]\n      }\n    ]",
            "\"provenance_refs\":[\"prov:runner:1\"]\n      },\n      {\
           \"provenance_id\":\"prov:bnd:1\",\
           \"source\":\"semantic\",\
           \"file_id\":\"file:lib/Other.pm\",\
           \"range\":null,\
           \"confidence\":\"medium\"\
         }]",
        );
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert_ne!(
        finding.class,
        crate::domain::ExposureClass::StaticUnknown,
        "a boundary on a different file+owner must not block this change; got {:?}",
        finding.class
    );
    Ok(())
}

/// An OWNERLESS file-level boundary on the changed file must STILL block
/// (conservative). This pins that H1 does NOT narrow to owner-only.
#[test]
fn h1_ownerless_file_boundary_still_blocks() -> Result<(), String> {
    // Boundary with no owner_id, on the changed file.
    let packet = EXACT_RETURN_PACKET.replace(
        "\"dynamic_boundaries\": []",
        "\"dynamic_boundaries\": [{\
           \"boundary_id\":\"bnd:file-level\",\
           \"kind\":\"dynamic_dispatch\",\
           \"file_id\":\"file:lib/My/App.pm\",\
           \"owner_id\":null,\
           \"range\":{\"start_line\":1,\"start_column\":1,\"end_line\":1,\"end_column\":2},\
           \"confidence\":\"medium\",\
           \"provenance_refs\":[\"prov:bnd:1\"]\
         }]",
    );
    let packet = packet.replace(
        "\"provenance_refs\":[\"prov:runner:1\"]\n      }\n    ]",
        "\"provenance_refs\":[\"prov:runner:1\"]\n      },\n      {\
           \"provenance_id\":\"prov:bnd:1\",\
           \"source\":\"semantic\",\
           \"file_id\":\"file:lib/My/App.pm\",\
           \"range\":null,\
           \"confidence\":\"medium\"\
         }]",
    );
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::StaticUnknown,
        "an ownerless file-level boundary on the changed file must still block; got {:?}",
        finding.class
    );
    Ok(())
}

#[test]
fn h1_dynamic_dispatch_limitation_blocks_related_finding_classification() -> Result<(), String> {
    let mut packet = consume(EXACT_RETURN_PACKET)?;
    packet.limitations = vec![LimitationFact {
        limitation_id: "limitation:dynamic-dispatch:relation".to_string(),
        kind: "dynamic_dispatch".to_string(),
        message: "producer could not bind the related call through dynamic dispatch".to_string(),
        evidence_refs: vec!["relation:change:discount-return:test:threshold".to_string()],
    }];

    let findings = packet_to_findings(&packet);
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert!(
        !finding.related_tests.is_empty(),
        "fixture must keep related evidence so this covers the related-evidence limitation branch"
    );
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::StaticUnknown,
        "a dynamic_dispatch limitation tied to related evidence must block strict finding classification"
    );
    Ok(())
}

#[test]
fn h1_dynamic_dispatch_limitation_suppresses_concrete_repair_gap() -> Result<(), String> {
    let text = EXACT_RETURN_PACKET.replace(
        "\"changed_text_digest\": \"sha256:return\"",
        "\"changed_text_digest\": \"discriminator:$amount == $threshold\"",
    );
    let mut packet = consume(&bless_fingerprint(&text))?;
    packet.limitations = vec![LimitationFact {
        limitation_id: "limitation:dynamic-dispatch:relation".to_string(),
        kind: "dynamic_dispatch".to_string(),
        message: "producer could not bind the related call through dynamic dispatch".to_string(),
        evidence_refs: vec!["relation:change:discount-return:test:threshold".to_string()],
    }];

    let findings = packet_to_findings(&packet);
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::StaticUnknown,
        "a dynamic_dispatch limitation tied to related evidence must stay fail-closed"
    );
    assert!(
        finding.canonical_gap.is_none(),
        "static-limited Perl findings must not attach repair gap identities"
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|e| e.starts_with("perl_suggested_test_location")),
        "static-limited Perl findings must not suggest a repair test location"
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|e| e.starts_with("perl_suggested_assertion")),
        "static-limited Perl findings must not suggest a repair assertion"
    );
    Ok(())
}

#[test]
fn h1_dynamic_dispatch_limitation_blocks_no_static_path_classification() -> Result<(), String> {
    let mut packet = consume(EXACT_RETURN_PACKET)?;
    packet.relations.clear();
    packet.limitations = vec![LimitationFact {
        limitation_id: "limitation:dynamic-dispatch:change".to_string(),
        kind: "dynamic_dispatch".to_string(),
        message: "producer could not bind the changed call through dynamic dispatch".to_string(),
        evidence_refs: vec!["change:lib/My/App.pm:15:return".to_string()],
    }];

    let findings = packet_to_findings(&packet);
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert!(
        finding.related_tests.is_empty(),
        "fixture mutation must remove relation evidence so this covers the change-only limitation branch"
    );
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::StaticUnknown,
        "a change-scoped dynamic_dispatch limitation must outrank no_static_path"
    );
    Ok(())
}

/// A change whose `changed_text_digest` is NOT a `discriminator:`-prefixed
/// concrete discriminator must NOT carry a canonical repair gap. EXACT_RETURN_PACKET
/// uses `"sha256:return"` (generic), so it must yield `canonical_gap: None`.
#[test]
fn h1_generic_discriminator_produces_no_canonical_repair_gap() -> Result<(), String> {
    let findings = findings_from_packet(EXACT_RETURN_PACKET)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert!(
        finding.canonical_gap.is_none(),
        "a generic (non-`discriminator:`-prefixed) changed_text_digest must not \
         produce a canonical repair gap; got {:?}",
        finding.canonical_gap
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|e| e.starts_with("perl_suggested_test_location")),
        "generic discriminator must not emit a repair-gap test location"
    );
    Ok(())
}

/// Conversely, when the producer DOES supply a concrete discriminator
/// (`discriminator:` prefix), the canonical gap IS attached. This proves the
/// gate opens for the real-producer case (PRs 4–7).
#[test]
fn h1_concrete_discriminator_attaches_canonical_gap() -> Result<(), String> {
    let packet = EXACT_RETURN_PACKET.replace(
        "\"changed_text_digest\": \"sha256:return\"",
        "\"changed_text_digest\": \"discriminator:$amount == $threshold\"",
    );
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    assert!(
        finding.canonical_gap.is_some(),
        "a `discriminator:`-prefixed changed_text_digest must attach a canonical \
         repair gap; got None"
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|e| e.starts_with("perl_suggested_test_location")),
        "concrete discriminator must emit the repair-gap test location"
    );
    Ok(())
}

/// #6829: the documented `missing_discriminator` change field is the
/// canonical gap-discriminator channel. A spec/doc-shaped packet — plain
/// `sha256:` digest, no `discriminator:` prefix, only the field — must form
/// a referenceable canonical gap carrying the field's text, instead of the
/// pre-#6829 behavior that dropped the supplied discriminator and attached
/// no gap.
#[test]
fn h1_missing_discriminator_field_attaches_canonical_gap() -> Result<(), String> {
    let packet = EXACT_RETURN_PACKET.replace(
        "\"changed_text_digest\": \"sha256:return\"",
        "\"changed_text_digest\": \"sha256:return\",\n      \"missing_discriminator\": \"$amount == $threshold\"",
    );
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    let gap = finding.canonical_gap.as_ref().ok_or_else(|| {
        format!(
            "a packet supplying `missing_discriminator` must attach a canonical repair \
                 gap; got None with missing={:?}",
            finding.missing
        )
    })?;
    assert_eq!(
        gap.normalized_discriminator, "$amount == $threshold",
        "the gap must carry the field's discriminator text"
    );
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value == "$amount == $threshold"),
        "the finding must restate the supplied discriminator, not claim it missing"
    );
    Ok(())
}

/// #6829: both documented channels form the IDENTICAL canonical gap. A
/// producer following the spec (`missing_discriminator` field) and a
/// producer using the compatibility `discriminator:` prefix on
/// `changed_text_digest` must produce the same `canonical_gap_id` and
/// `normalized_discriminator` for the same change.
#[test]
fn h1_missing_discriminator_field_and_prefix_channel_form_identical_gap() -> Result<(), String> {
    let field_channel = findings_from_packet(&EXACT_RETURN_PACKET.replace(
        "\"changed_text_digest\": \"sha256:return\"",
        "\"changed_text_digest\": \"sha256:return\",\n      \"missing_discriminator\": \"$amount == $threshold\"",
    ))?;
    let prefix_channel = findings_from_packet(&EXACT_RETURN_PACKET.replace(
        "\"changed_text_digest\": \"sha256:return\"",
        "\"changed_text_digest\": \"discriminator:$amount == $threshold\"",
    ))?;
    let field_gap = field_channel
        .first()
        .ok_or_else(|| "expected one finding (field channel)".to_string())?
        .canonical_gap
        .as_ref()
        .ok_or_else(|| "field channel must attach a canonical gap".to_string())?;
    let prefix_gap = prefix_channel
        .first()
        .ok_or_else(|| "expected one finding (prefix channel)".to_string())?
        .canonical_gap
        .as_ref()
        .ok_or_else(|| "prefix channel must attach a canonical gap".to_string())?;
    assert_eq!(
        field_gap.id, prefix_gap.id,
        "both discriminator channels must form the identical canonical gap id"
    );
    assert_eq!(
        field_gap.normalized_discriminator, prefix_gap.normalized_discriminator,
        "both channels must normalize to the same discriminator"
    );
    Ok(())
}

/// #6829: when both channels are present, the documented
/// `missing_discriminator` field wins over the compatibility prefix.
#[test]
fn h1_missing_discriminator_field_wins_over_prefix_when_both_present() -> Result<(), String> {
    let packet = EXACT_RETURN_PACKET
        .replace(
            "\"changed_text_digest\": \"sha256:return\"",
            "\"changed_text_digest\": \"discriminator:$output == $other\"",
        )
        .replace(
            "\"behavior_hint\": \"return_value\"",
            "\"behavior_hint\": \"return_value\",\n      \"missing_discriminator\": \"$amount == $threshold\"",
        );
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    let gap = finding
        .canonical_gap
        .as_ref()
        .ok_or_else(|| "both channels present must attach a canonical gap".to_string())?;
    assert_eq!(
        gap.normalized_discriminator, "$amount == $threshold",
        "the field channel must win over the compatibility prefix"
    );
    Ok(())
}

/// #6829 fail-closed control: a blank `missing_discriminator` field is NOT a
/// supplied discriminator. Without the prefix channel the gap gate stays
/// closed and the finding carries no canonical repair gap.
#[test]
fn h1_blank_missing_discriminator_field_does_not_open_gap_gate() -> Result<(), String> {
    for blank in ["", "   "] {
        let packet = EXACT_RETURN_PACKET.replace(
            "\"changed_text_digest\": \"sha256:return\"",
            &format!(
                "\"changed_text_digest\": \"sha256:return\",\n      \"missing_discriminator\": \"{blank}\""
            ),
        );
        let findings = findings_from_packet(&packet)?;
        let finding = findings
            .first()
            .ok_or_else(|| "expected one finding".to_string())?;
        assert!(
            finding.canonical_gap.is_none(),
            "a blank `missing_discriminator` ({blank:?}) must not open the gap gate; got {:?}",
            finding.canonical_gap
        );
    }
    Ok(())
}

/// A dynamic boundary tied to a SECOND/subsequent related test's file must
/// STILL block the change — the boundary check must not depend on which
/// related evidence happens to be first (ordering independence, PR H1 followup
/// to the droid-review finding). Before the fix, only `.first()` was sampled,
/// so a boundary on the 2nd test was silently missed.
#[test]
fn h1_boundary_check_is_ordering_independent_across_related_tests() -> Result<(), String> {
    // Two related tests on two test files; the boundary is on the SECOND
    // test's file (file:t/second.t), not the first (file:t/app.t).
    let packet = EXACT_RETURN_PACKET
        // 1. Add the second test file.
        .replace(
            "],\n  \"owners\": [",
            ",{\n      \"file_id\": \"file:t/second.t\",\n      \"path\": \"t/second.t\",\n      \"role\": [\"test\"],\n      \"digest\": \"sha256:second\",\n      \"package_names\": [],\n      \"provenance_refs\": [\"prov:file-index:second\"]\n    }\n  ],\n  \"owners\": [",
        )
        // 2. Add the second test + second oracle + second relation pointing at
        //    the changed owner, with the boundary on the SECOND test's file.
        .replace(
            "\"dynamic_boundaries\": [],",
            "\"dynamic_boundaries\": [{\
               \"boundary_id\":\"bnd:second-file\",\
               \"kind\":\"dynamic_dispatch\",\
               \"file_id\":\"file:t/second.t\",\
               \"owner_id\":null,\
               \"range\":{\"start_line\":1,\"start_column\":1,\"end_line\":1,\"end_column\":2},\
               \"confidence\":\"medium\",\
               \"provenance_refs\":[\"prov:bnd:1\"]\
             }],",
        )
        .replace(
            "\"provenance_refs\":[\"prov:runner:1\"]\n      }\n    ]",
            "\"provenance_refs\":[\"prov:runner:1\"]\n      },\n      {\
               \"provenance_id\":\"prov:file-index:second\",\
               \"source\":\"workspace\",\
               \"file_id\":\"file:t/second.t\",\
               \"range\":null,\
               \"confidence\":\"high\"\
             },{\n               \"provenance_id\":\"prov:bnd:1\",\
               \"source\":\"semantic\",\
               \"file_id\":\"file:t/second.t\",\
               \"range\":null,\
               \"confidence\":\"medium\"\
             }]",
        );
    // Append a second test + oracle + relation (linked to the changed owner).
    let packet = packet.replace(
        "  \"tests\": [\n    {",
        "  \"tests\": [\n    {\n      \"test_id\": \"test:t/second.t:second_discount\",\n      \"file_id\": \"file:t/second.t\",\n      \"framework\": \"Test::More\",\n      \"name\": \"second_discount\",\n      \"range\": {\"start_line\": 3, \"start_column\": 1, \"end_line\": 8, \"end_column\": 2},\n      \"runner_hints\": [\"prove\"],\n      \"confidence\": \"medium\",\n      \"provenance_refs\": [\"prov:file-index:second\"]\n    },\n    {",
    );
    let packet = packet.replace(
        "  \"oracles\": [\n    {",
        "  \"oracles\": [\n    {\n      \"oracle_id\": \"oracle:t/second.t:4:is\",\n      \"test_id\": \"test:t/second.t:second_discount\",\n      \"kind\": \"exact_return_assertion\",\n      \"strength\": \"strong_exact\",\n      \"target_owner_id\": \"perl:lib/My/App.pm::My::App::discount\",\n      \"expression\": \"is($got, 10)\",\n      \"range\": {\"start_line\": 4, \"start_column\": 1, \"end_line\": 4, \"end_column\": 20},\n      \"confidence\": \"medium\",\n      \"provenance_refs\": [\"prov:file-index:second\"]\n    },\n    {",
    );
    let packet = packet.replace(
        "      \"provenance_refs\": [\"prov:relation:1\"]\n    }\n  ],\n  \"dynamic_boundaries\":",
        "      \"provenance_refs\": [\"prov:relation:1\"]\n    },\n    {\n      \"relation_id\": \"relation:change:discount:return:test:second\",\n      \"change_id\": \"change:lib/My/App.pm:15:return\",\n      \"owner_id\": \"perl:lib/My/App.pm::My::App::discount\",\n      \"test_id\": \"test:t/second.t:second_discount\",\n      \"oracle_id\": \"oracle:t/second.t:4:is\",\n      \"relation_kind\": \"direct_owner_call\",\n      \"reachability_hint\": \"reachable\",\n      \"confidence\": \"medium\",\n      \"provenance_refs\": [\"prov:file-index:second\"]\n    }\n  ],\n  \"dynamic_boundaries\":",
    );

    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    // There must be at least 2 related tests for ordering to matter at all.
    assert!(
        finding.related_tests.len() >= 2,
        "ordering test requires >=2 related tests; got {}",
        finding.related_tests.len()
    );
    assert_eq!(
        finding.class,
        crate::domain::ExposureClass::StaticUnknown,
        "a boundary on the SECOND related test's file must still block; got \
         {:?} (before the fix this returned non-StaticUnknown because only \
         .first() was sampled)",
        finding.class
    );
    Ok(())
}

pub(crate) const EXACT_RETURN_PACKET: &str = r#"{
  "schema_version": "ripr-perl-facts-v1",
  "packet_id": "perl-facts:repo:exact-return",
  "packet_status": "complete",
  "packet_fingerprint": "sha256:d23dde44154c2ee8eddf3eae1dd87d585371396ac04608c651b30289a89e74f3",
  "producer": {
    "name": "perl-lsp",
    "version": "0.0.0-fixture",
    "capabilities": ["syntax", "workspace", "test_facts"]
  },
  "root": {
    "repo_relative": ".",
    "vcs_head": "abc123",
    "path_style": "repo_relative"
  },
  "input": {
    "base": "origin/main",
    "head": "HEAD",
    "diff_id": "sha256:diff",
    "requested_fact_classes": ["owners", "tests", "oracles"]
  },
  "files": [
    {
      "file_id": "file:lib/My/App.pm",
      "path": "lib/My/App.pm",
      "role": ["source"],
      "digest": "sha256:source",
      "package_names": ["My::App"],
      "provenance_refs": ["prov:file-index:source"]
    },
    {
      "file_id": "file:t/app.t",
      "path": "t/app.t",
      "role": ["test"],
      "digest": "sha256:test",
      "package_names": [],
      "provenance_refs": ["prov:file-index:test"]
    }
  ],
  "owners": [
    {
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "file_id": "file:lib/My/App.pm",
      "kind": "sub",
      "package": "My::App",
      "name": "discount",
      "range": {"start_line": 12, "start_column": 1, "end_line": 20, "end_column": 2},
      "confidence": "high",
      "provenance_refs": ["prov:syntax:discount"]
    }
  ],
  "changes": [
    {
      "change_id": "change:lib/My/App.pm:15:return",
      "file_id": "file:lib/My/App.pm",
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "range": {"start_line": 15, "start_column": 10, "end_line": 15, "end_column": 18},
      "behavior_hint": "return_value",
      "changed_text_digest": "sha256:return",
      "provenance_refs": ["prov:diff:1"]
    }
  ],
  "tests": [
    {
      "test_id": "test:t/app.t:test_discount_threshold",
      "file_id": "file:t/app.t",
      "framework": "Test::More",
      "name": "test_discount_threshold",
      "range": {"start_line": 4, "start_column": 1, "end_line": 12, "end_column": 2},
      "runner_hints": ["prove"],
      "confidence": "medium",
      "provenance_refs": ["prov:test-discovery:1"]
    }
  ],
  "oracles": [
    {
      "oracle_id": "oracle:t/app.t:8:is",
      "test_id": "test:t/app.t:test_discount_threshold",
      "kind": "exact_return_assertion",
      "strength": "strong_exact",
      "target_owner_id": "perl:lib/My/App.pm::My::App::discount",
      "expression": "is($got, 10, 'discount threshold')",
      "range": {"start_line": 8, "start_column": 1, "end_line": 8, "end_column": 37},
      "confidence": "medium",
      "provenance_refs": ["prov:oracle:1"]
    }
  ],
  "relations": [
    {
      "relation_id": "relation:change:discount-return:test:threshold",
      "change_id": "change:lib/My/App.pm:15:return",
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "test_id": "test:t/app.t:test_discount_threshold",
      "oracle_id": "oracle:t/app.t:8:is",
      "relation_kind": "direct_owner_call",
      "reachability_hint": "reachable",
      "confidence": "medium",
      "provenance_refs": ["prov:relation:1"]
    }
  ],
  "dynamic_boundaries": [],
  "verify_commands": [
    {
      "command_id": "verify:t/app.t:prove",
      "runner": "prove",
      "argv": ["prove", "t/app.t"],
      "scope": "file",
      "test_id": "test:t/app.t:test_discount_threshold",
      "confidence": "medium",
      "preconditions": ["prove_on_path"],
      "provenance_refs": ["prov:runner:1"]
    }
  ],
  "limitations": [],
  "provenance": [
    {
      "provenance_id": "prov:file-index:source",
      "source": "workspace",
      "file_id": "file:lib/My/App.pm",
      "range": null,
      "confidence": "high"
    },
    {
      "provenance_id": "prov:file-index:test",
      "source": "workspace",
      "file_id": "file:t/app.t",
      "range": null,
      "confidence": "high"
    },
    {
      "provenance_id": "prov:syntax:discount",
      "source": "syntax",
      "file_id": "file:lib/My/App.pm",
      "range": {"start_line": 12, "start_column": 1, "end_line": 20, "end_column": 2},
      "confidence": "high"
    },
    {
      "provenance_id": "prov:diff:1",
      "source": "diff",
      "file_id": "file:lib/My/App.pm",
      "range": {"start_line": 15, "start_column": 10, "end_line": 15, "end_column": 18},
      "confidence": "high"
    },
    {
      "provenance_id": "prov:test-discovery:1",
      "source": "test_discovery",
      "file_id": "file:t/app.t",
      "range": {"start_line": 4, "start_column": 1, "end_line": 12, "end_column": 2},
      "confidence": "medium"
    },
    {
      "provenance_id": "prov:oracle:1",
      "source": "oracle_extraction",
      "file_id": "file:t/app.t",
      "range": {"start_line": 8, "start_column": 1, "end_line": 8, "end_column": 37},
      "confidence": "medium"
    },
    {
      "provenance_id": "prov:relation:1",
      "source": "semantic",
      "file_id": "file:t/app.t",
      "range": {"start_line": 8, "start_column": 1, "end_line": 8, "end_column": 37},
      "confidence": "medium"
    },
    {
      "provenance_id": "prov:runner:1",
      "source": "runner_detection",
      "file_id": "file:t/app.t",
      "range": null,
      "confidence": "medium"
    }
  ]
}"#;

const PARTIAL_DYNAMIC_BOUNDARY_PACKET: &str = r#"{
  "schema_version": "ripr-perl-facts-v1",
  "packet_id": "perl-facts:repo:dynamic-boundary",
  "packet_status": "partial",
  "packet_fingerprint": "sha256:5004da4fad36c03cead176f176fc27f10f7d2ca62d4eefba0dc5b836a3bf64a0",
  "producer": {
    "name": "perl-lsp",
    "version": "0.0.0-fixture",
    "capabilities": ["syntax", "workspace", "test_facts"]
  },
  "root": {
    "repo_relative": ".",
    "vcs_head": "abc123",
    "path_style": "repo_relative"
  },
  "input": {
    "base": "origin/main",
    "head": "HEAD",
    "diff_id": "sha256:diff",
    "requested_fact_classes": ["owners", "tests", "oracles"]
  },
  "files": [
    {
      "file_id": "file:lib/My/App.pm",
      "path": "lib/My/App.pm",
      "role": ["source"],
      "digest": "sha256:source",
      "package_names": ["My::App"],
      "provenance_refs": ["prov:file-index:source"]
    }
  ],
  "owners": [
    {
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "file_id": "file:lib/My/App.pm",
      "kind": "sub",
      "package": "My::App",
      "name": "discount",
      "range": {"start_line": 12, "start_column": 1, "end_line": 24, "end_column": 2},
      "confidence": "medium",
      "provenance_refs": ["prov:syntax:discount"]
    }
  ],
  "changes": [
    {
      "change_id": "change:lib/My/App.pm:22:call",
      "file_id": "file:lib/My/App.pm",
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "range": {"start_line": 22, "start_column": 3, "end_line": 22, "end_column": 19},
      "behavior_hint": "call_effect",
      "changed_text_digest": "sha256:call",
      "provenance_refs": ["prov:diff:1"]
    }
  ],
  "tests": [
    {
      "test_id": "test:t/app.t:test_dynamic_discount",
      "file_id": "file:t/app.t",
      "framework": "Test::More",
      "name": "test_dynamic_discount",
      "range": {"start_line": 4, "start_column": 1, "end_line": 12, "end_column": 2},
      "runner_hints": ["unknown"],
      "confidence": "low",
      "provenance_refs": ["prov:test-discovery:1"]
    }
  ],
  "oracles": [
    {
      "oracle_id": "oracle:t/app.t:9:ok",
      "test_id": "test:t/app.t:test_dynamic_discount",
      "kind": "smoke_ok",
      "strength": "weak_smoke",
      "target_owner_id": "perl:lib/My/App.pm::My::App::discount",
      "expression": "ok($result)",
      "range": {"start_line": 9, "start_column": 1, "end_line": 9, "end_column": 12},
      "confidence": "low",
      "provenance_refs": ["prov:oracle:1"]
    }
  ],
  "relations": [],
  "dynamic_boundaries": [
    {
      "boundary_id": "limit:lib/My/App.pm:dynamic-dispatch:22",
      "kind": "dynamic_dispatch",
      "file_id": "file:lib/My/App.pm",
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "range": {"start_line": 22, "start_column": 3, "end_line": 22, "end_column": 19},
      "confidence": "high",
      "provenance_refs": ["prov:semantic:dynamic:1"]
    }
  ],
  "verify_commands": [],
  "limitations": [
    {
      "limitation_id": "limitation:dynamic-dispatch:discount",
      "kind": "dynamic_dispatch",
      "message": "dynamic dispatch blocks strict Perl actionability",
      "evidence_refs": ["limit:lib/My/App.pm:dynamic-dispatch:22"]
    }
  ],
  "provenance": [
    {
      "provenance_id": "prov:file-index:source",
      "source": "workspace",
      "file_id": "file:lib/My/App.pm",
      "range": null,
      "confidence": "high"
    },
    {
      "provenance_id": "prov:syntax:discount",
      "source": "syntax",
      "file_id": "file:lib/My/App.pm",
      "range": {"start_line": 12, "start_column": 1, "end_line": 24, "end_column": 2},
      "confidence": "medium"
    },
    {
      "provenance_id": "prov:diff:1",
      "source": "diff",
      "file_id": "file:lib/My/App.pm",
      "range": {"start_line": 22, "start_column": 3, "end_line": 22, "end_column": 19},
      "confidence": "high"
    },
    {
      "provenance_id": "prov:test-discovery:1",
      "source": "test_discovery",
      "file_id": "file:t/app.t",
      "range": {"start_line": 4, "start_column": 1, "end_line": 12, "end_column": 2},
      "confidence": "low"
    },
    {
      "provenance_id": "prov:oracle:1",
      "source": "oracle_extraction",
      "file_id": "file:t/app.t",
      "range": {"start_line": 9, "start_column": 1, "end_line": 9, "end_column": 12},
      "confidence": "low"
    },
    {
      "provenance_id": "prov:semantic:dynamic:1",
      "source": "semantic",
      "file_id": "file:lib/My/App.pm",
      "range": {"start_line": 22, "start_column": 3, "end_line": 22, "end_column": 19},
      "confidence": "high"
    }
  ]
}"#;

/// #1938: Verify the Perl→domain OracleKind/OracleStrength mapping is
/// non-lossy for the kinds that carry discrimination signal, and explicitly
/// documents which kinds map to Unknown by design (no domain equivalent).
/// #3228: the assertions consume the production mapping authority that
/// `packet_to_findings` projects through — changing one production projection
/// fails this test; a newly added Perl variant is a compile decision inside
/// the mapping helper, not a silent wildcard fallthrough here.
#[test]
fn perl_to_domain_oracle_mapping_preserves_signal_kinds() -> Result<(), String> {
    use super::{
        OracleKind, OracleStrength,
        v2_projection::{perl_oracle_kind_to_domain, perl_oracle_strength_to_domain},
    };
    use crate::domain::{OracleKind as DomainOracleKind, OracleStrength as DomainOracleStrength};

    // OracleKind: signal-bearing kinds must round-trip to non-Unknown domain kinds.
    let signal_kinds = vec![
        (
            OracleKind::ExactReturnAssertion,
            DomainOracleKind::ExactValue,
        ),
        (
            OracleKind::PredicateBoundaryAssertion,
            DomainOracleKind::RelationalCheck,
        ),
        (OracleKind::SmokeOk, DomainOracleKind::SmokeOnly),
    ];
    for (perl_kind, expected_domain) in signal_kinds {
        assert_eq!(
            perl_oracle_kind_to_domain(perl_kind),
            expected_domain,
            "Perl OracleKind {perl_kind:?} must map to {expected_domain:?}"
        );
    }

    // OracleKind: non-signal kinds explicitly map to Unknown (no domain equivalent).
    let unknown_kinds = vec![
        OracleKind::ExceptionObserver,
        OracleKind::HashOrObjectFieldAssertion,
        OracleKind::OutputObserver,
        OracleKind::WarnObserver,
        OracleKind::LogObserver,
        OracleKind::MentionOnly,
        OracleKind::DiesOnly,
        OracleKind::UnknownHelper,
        OracleKind::DynamicFrameworkIndirection,
        OracleKind::Unknown,
    ];
    for kind in unknown_kinds {
        assert_eq!(
            perl_oracle_kind_to_domain(kind),
            DomainOracleKind::Unknown,
            "Perl OracleKind {kind:?} must map to Unknown (no domain equivalent)"
        );
    }

    // OracleStrength: all three signal-bearing strengths must round-trip.
    let signal_strengths = vec![
        (OracleStrength::StrongExact, DomainOracleStrength::Strong),
        (OracleStrength::WeakSmoke, DomainOracleStrength::Smoke),
        (OracleStrength::WeakBroad, DomainOracleStrength::Weak),
    ];
    for (perl_strength, expected_domain) in signal_strengths {
        assert_eq!(
            perl_oracle_strength_to_domain(perl_strength),
            expected_domain,
            "Perl OracleStrength {perl_strength:?} must map to {expected_domain:?}"
        );
    }

    // OracleStrength: MentionOnly and Unknown explicitly map to Unknown.
    for strength in [OracleStrength::MentionOnly, OracleStrength::Unknown] {
        assert_eq!(
            perl_oracle_strength_to_domain(strength),
            DomainOracleStrength::Unknown,
            "Perl OracleStrength {strength:?} must map to Unknown"
        );
    }

    Ok(())
}

/// The mapping assertion must exercise the production Perl finding mapper,
/// rather than a test-local copy of its match expression.
#[test]
fn perl_production_mapping_preserves_oracle_signal_kinds() -> Result<(), String> {
    let cases = [
        (
            "exact",
            "exact_return_assertion",
            "strong_exact",
            crate::domain::OracleKind::ExactValue,
            crate::domain::OracleStrength::Strong,
        ),
        (
            "predicate",
            "predicate_boundary_assertion",
            "strong_exact",
            crate::domain::OracleKind::RelationalCheck,
            crate::domain::OracleStrength::Strong,
        ),
        (
            "smoke",
            "smoke_ok",
            "weak_smoke",
            crate::domain::OracleKind::SmokeOnly,
            crate::domain::OracleStrength::Smoke,
        ),
        (
            "weak",
            "exact_return_assertion",
            "weak_broad",
            crate::domain::OracleKind::ExactValue,
            crate::domain::OracleStrength::Weak,
        ),
    ];
    for (label, kind, strength, expected_kind, expected_strength) in cases {
        let packet = EXACT_RETURN_PACKET
            .replace(
                "\"kind\": \"exact_return_assertion\"",
                &format!("\"kind\": \"{kind}\""),
            )
            .replace(
                "\"strength\": \"strong_exact\"",
                &format!("\"strength\": \"{strength}\""),
            );
        let findings = findings_from_packet(&packet)?;
        let related = findings
            .first()
            .and_then(|finding| finding.related_tests.first())
            .ok_or_else(|| {
                format!("{label}: expected a production finding with related evidence")
            })?;
        assert_eq!(related.oracle_kind, expected_kind, "{label} oracle kind");
        assert_eq!(
            related.oracle_strength, expected_strength,
            "{label} oracle strength"
        );
    }
    Ok(())
}
/// Migration-oracle corpus pin (#3217, PR 1 of the #3216 Perl v2 consumer
/// train): the committed packet was emitted by the real `perl-ripr-facts`
/// producer (see `fixtures/perl_packet_contract_migration/corpus.json` for
/// the pinned producer commit/version/command). The packet bytes are consumed
/// exactly as committed — no normalization — with the analysis root pointed
/// at the committed producer inputs so the file-digest freshness check runs
/// for real. This test pins the current consumer disposition of a real
/// packet; the recorded contradictions live in
/// `expected/contradictions.v1.json` and are validated by
/// `cargo xtask check-fixture-contracts`.
#[test]
fn perl_packet_contract_migration_corpus_pins_real_producer_dispositions() -> Result<(), String> {
    let packet_text = include_str!(
        "../../../../../../fixtures/perl_packet_contract_migration/producer-packets/v1/ordinary_discount.json"
    );

    // Analysis root at the committed producer inputs: the ingestion
    // freshness check recomputes each file digest against the on-disk
    // committed bytes (both must match the packet's declared digests).
    let input_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/perl_packet_contract_migration/producer-inputs/ordinary_discount");
    let mut options = packet_test_options();
    options.root = input_root;

    let packet = PerlAdapter
        .consume_fact_packet(packet_text, &options)
        .map_err(|err| format!("real producer packet must decode and validate: {err}"))?;

    // Pinned producer identity (must match corpus.json).
    assert_eq!(packet.producer.name, "perl-lsp");
    assert_eq!(packet.producer.version, "0.17.0");
    assert_eq!(packet.schema_version, crate::app::PERL_FACT_PACKET_SCHEMA);
    assert_eq!(packet.packet_status, PacketStatus::Partial);

    // Observed contradiction facts pinned so silently "fixing" the packet
    // without a reviewed corpus update fails here too (see
    // expected/contradictions.v1.json for the full typed rows).
    assert_eq!(packet.root.path_style, "posix", "path_style drift pinned");
    let owner = packet
        .owner("owner:lib/App/Discount.pm:sub:App::Discount::discount:51-174")
        .ok_or("real producer owner id changed shape")?;
    assert!(
        !owner.owner_id.starts_with("perl:"),
        "owner id scheme drift pinned: real producer ids do not carry the `perl:` qualifier"
    );
    assert!(
        packet.canonical_owner_identity(&owner.owner_id).is_none(),
        "real producer owner ids cannot yield a canonical owner identity"
    );
    let change = &packet.changes[0];
    assert!(
        change.changed_text_digest.starts_with("fnv64:"),
        "change digest recipe drift pinned"
    );
    assert_eq!(
        change.missing_discriminator, None,
        "missing_discriminator always null in this producer slice"
    );
    assert!(
        change.provenance_refs.is_empty(),
        "change facts carry no provenance refs in this producer slice"
    );
    let limitation_kinds: Vec<&str> = packet.limitations.iter().map(|l| l.kind.as_str()).collect();
    for kind in [
        "unverified_provenance",
        "range_precision",
        "partial_inference",
    ] {
        assert!(
            limitation_kinds.contains(&kind),
            "producer limitation kind `{kind}` outside the SPEC-0064 enumeration must stay pinned"
        );
        assert!(
            !super::limitation_kind_blocks_strict_actionability(kind),
            "unrecognized producer limitation kind `{kind}` must not silently gain blocking power"
        );
    }
    let provenance_range = packet
        .provenance
        .iter()
        .find(|p| p.provenance_id == "prov:test_discovery:file:t/discount.t")
        .ok_or("missing test_discovery provenance")?;
    assert!(
        matches!(&provenance_range.range, Some(serde_json::Value::String(text)) if text == "3:0-3:14"),
        "provenance range string shape drift pinned"
    );
    assert_eq!(
        packet.owners[1].range.start_line, 5,
        "zero-based coordinate basis pinned (declaration is on one-based line 6)"
    );
    assert_eq!(
        packet.input.diff_id, None,
        "diff_id null despite supplied diff"
    );

    // Pipeline disposition, bound to the committed record
    // (expected/consumer-dispositions.v1.json): every load-bearing field of
    // that record is compared against what the consumer actually projected,
    // so an edited record that no longer describes reality fails here.
    let dispositions = serde_json::from_str::<serde_json::Value>(include_str!(
        "../../../../../../fixtures/perl_packet_contract_migration/expected/consumer-dispositions.v1.json"
    ))
    .map_err(|error| format!("consumer-dispositions.v1.json is not valid JSON: {error}"))?;
    let pipeline = dispositions
        .get("pipeline")
        .ok_or("consumer-dispositions.v1.json is missing pipeline")?;
    let findings = super::packet_to_findings(&packet);
    assert_eq!(
        findings.len(),
        pipeline
            .get("findings_count")
            .and_then(serde_json::Value::as_u64)
            .ok_or("dispositions findings_count missing")? as usize,
        "dispositions findings_count must match the projected findings"
    );
    if std::env::var("RIPR_DEBUG_PERL").is_ok() {
        eprintln!(
            "DEBUG class={:?} finding={:#?}",
            findings[0].class, findings[0]
        );
    }
    assert_eq!(
        findings[0].class,
        ExposureClass::Exposed,
        "sink-aligned strong exact oracle over a direct_owner_call relation projects exposed"
    );
    let recorded_class = pipeline
        .get("finding_exposure_class")
        .and_then(serde_json::Value::as_str)
        .ok_or("dispositions finding_exposure_class missing")?;
    assert_eq!(
        recorded_class, "exposed",
        "dispositions finding_exposure_class must match the projected exposure class"
    );
    assert!(
        findings[0].canonical_gap.is_none(),
        "partial packet must not emit canonical gap debt"
    );
    for field in [
        "canonical_gap_emitted",
        "repair_packet_ready",
        "agent_packet_ready",
    ] {
        assert_eq!(
            pipeline.get(field).and_then(serde_json::Value::as_bool),
            Some(false),
            "dispositions {field} must stay false and match the fail-closed pipeline"
        );
    }
    let observed_status = format!("{:?}", packet.packet_status).to_lowercase();
    assert_eq!(
        dispositions
            .get("packet_status_observed")
            .and_then(serde_json::Value::as_str)
            .ok_or("dispositions packet_status_observed missing")?,
        observed_status,
        "dispositions packet_status_observed must match the packet"
    );
    assert!(
        packet
            .canonical_gap_identity_for_change(&change.change_id)
            .is_none(),
        "partial packet cannot derive a canonical gap identity"
    );

    // The partial status keeps the diff projection advisory with a named
    // language limitation (same non-abort contract as hand-authored partial
    // packets). The temp packet file uses an RAII guard so assertion or
    // analysis failures cannot leak it into the system temp dir.
    let packet_path = std::env::temp_dir().join(format!(
        "ripr-perl-migration-corpus-{}.json",
        std::process::id()
    ));
    std::fs::write(&packet_path, packet_text).map_err(|error| error.to_string())?;
    struct TempPacketGuard(std::path::PathBuf);
    impl Drop for TempPacketGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _guard = TempPacketGuard(packet_path.clone());
    options.perl_facts_path = Some(packet_path.clone());
    let result = PerlAdapter.analyze_diff(&options, &OraclePolicy::default(), &[])?;
    assert_eq!(result.findings.len(), 1);
    assert_eq!(result.limitations.len(), 1);
    assert!(
        result.limitations[0]
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("packet partial")),
        "partial real packet keeps the advisory limitation disposition"
    );

    Ok(())
}

/// The streamed file digest equals the in-memory digest of the same bytes,
/// so the packet staleness check keeps its exact meaning without buffering
/// the source file.
#[test]
fn streamed_file_digest_matches_in_memory_digest() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-perl-digest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    for (name, contents) in [
        ("empty.pl", Vec::new()),
        ("small.pl", b"sub f { return 1 }\n".to_vec()),
        ("large.pl", "é\n".repeat(200_000).into_bytes()),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, &contents).map_err(|err| format!("write {name}: {err}"))?;
        let streamed =
            super::hex_sha256_file(&path).map_err(|err| format!("hash {name}: {err}"))?;
        assert_eq!(streamed, super::hex_sha256(&contents), "{name}");
    }
    Ok(())
}

fn real_producer_packet() -> Result<PerlFactPacket, String> {
    let packet_text = include_str!(
        "../../../../../../fixtures/perl_packet_contract_migration/producer-packets/v1/ordinary_discount.json"
    );
    let mut options = packet_test_options();
    options.root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/perl_packet_contract_migration/producer-inputs/ordinary_discount");
    PerlAdapter.consume_fact_packet(packet_text, &options)
}

fn diff_adding(path: &str, lines: &[usize]) -> crate::analysis::diff::ChangedFile {
    crate::analysis::diff::ChangedFile {
        path: std::path::PathBuf::from(path),
        added_lines: lines
            .iter()
            .map(|&line| crate::analysis::diff::ChangedLine {
                line,
                text: String::new(),
                new_side_line: line,
            })
            .collect(),
        removed_lines: Vec::new(),
    }
}

/// The real producer's change sits on zero-based line 8; the diff adds
/// one-based line 9. The finding moves from the owner's declaration to the
/// changed line, and its probe id keeps the named-owner semantic identity.
#[test]
fn perl_finding_lands_on_the_changed_line_the_diff_confirms() -> Result<(), String> {
    let packet = real_producer_packet()?;
    let change_id = "change:file:lib/App/Discount.pm:8:8";

    let lines = change_lines_from_diff(&packet, &[diff_adding("lib/App/Discount.pm", &[9])]);
    assert_eq!(lines.get(change_id), Some(&9));
    let located = packet_to_findings_with_currentness(&packet, &lines, |_, _| {
        crate::domain::SourceCurrentness::UnresolvedSubject
    });
    let unlocated = packet_to_findings(&packet);
    assert_eq!(located.len(), 1);
    assert_eq!(located[0].probe.location.line, 9);
    assert_eq!(
        unlocated[0].probe.location.line, 5,
        "owner declaration fallback"
    );
    assert_eq!(located[0].probe.id, unlocated[0].probe.id);

    // A one-based producer reading: the diff adds line 8 instead.
    let one_based = change_lines_from_diff(&packet, &[diff_adding("lib/App/Discount.pm", &[8])]);
    assert_eq!(one_based.get(change_id), Some(&8));
    Ok(())
}

/// Fail closed: when both readings are added lines, neither is, or the diff
/// does not name the file, the change gets no line and its finding stays on
/// the owner's declaration.
#[test]
fn perl_finding_line_stays_on_the_owner_when_the_diff_cannot_settle_it() -> Result<(), String> {
    let packet = real_producer_packet()?;
    for diff in [
        vec![diff_adding("lib/App/Discount.pm", &[8, 9])],
        vec![diff_adding("lib/App/Discount.pm", &[20])],
        vec![diff_adding("lib/App/Other.pm", &[9])],
        Vec::new(),
    ] {
        let lines = change_lines_from_diff(&packet, &diff);
        assert!(lines.is_empty(), "{diff:?} must not settle a line");
        assert_eq!(
            packet_to_findings_with_currentness(&packet, &lines, |_, _| {
                crate::domain::SourceCurrentness::UnresolvedSubject
            })[0]
                .probe
                .location
                .line,
            5
        );
    }
    Ok(())
}

/// One producer writes the whole packet, so when two changes settle on
/// different bases neither reading is trusted and both stay on the owner. A
/// start line at the top of the range is skipped rather than overflowing.
#[test]
fn perl_finding_lines_need_one_basis_across_the_packet() -> Result<(), String> {
    let mut packet = real_producer_packet()?;
    let mut other = packet
        .changes
        .first()
        .cloned()
        .ok_or("real packet has no change")?;
    other.change_id = "change:file:lib/App/Discount.pm:15:15".to_string();
    other.range.start_line = 15;
    packet.changes.push(other);
    // The first change settles zero-based (adds 9); the second one-based (adds 15).
    let mixed = change_lines_from_diff(&packet, &[diff_adding("lib/App/Discount.pm", &[9, 15])]);
    assert!(mixed.is_empty(), "{mixed:?}");
    // Both zero-based: 9 and 16.
    let agreed = change_lines_from_diff(&packet, &[diff_adding("lib/App/Discount.pm", &[9, 16])]);
    assert_eq!(agreed.len(), 2, "{agreed:?}");
    assert_eq!(
        agreed.get("change:file:lib/App/Discount.pm:15:15"),
        Some(&16)
    );

    let mut top = real_producer_packet()?;
    if let Some(change) = top.changes.first_mut() {
        change.range.start_line = usize::MAX;
    }
    assert!(change_lines_from_diff(&top, &[diff_adding("lib/App/Discount.pm", &[9])]).is_empty());
    Ok(())
}

/// Declared zero-based coordinates settle on the one-based diff line without
/// treating the raw packet line as one-based when only that lower line is added.
#[test]
fn perl_declared_zero_based_basis_governs_diff_settlement() -> Result<(), String> {
    let mut packet = real_producer_packet()?;
    packet.coordinate_line_basis = CoordinateLineBasis::ZeroBased;
    let change_id = "change:file:lib/App/Discount.pm:8:8";

    assert!(
        change_lines_from_diff(&packet, &[diff_adding("lib/App/Discount.pm", &[8])]).is_empty(),
        "zero-based start 8 maps to diff line 9, not 8"
    );
    let lines = change_lines_from_diff(&packet, &[diff_adding("lib/App/Discount.pm", &[9])]);
    assert_eq!(lines.get(change_id), Some(&9));
    Ok(())
}

/// Declared one-based coordinates settle on the packet line number in the diff.
#[test]
fn perl_declared_one_based_basis_governs_diff_settlement() -> Result<(), String> {
    let mut packet = real_producer_packet()?;
    packet.coordinate_line_basis = CoordinateLineBasis::OneBased;
    let change_id = "change:file:lib/App/Discount.pm:8:8";

    let lines = change_lines_from_diff(&packet, &[diff_adding("lib/App/Discount.pm", &[8])]);
    assert_eq!(lines.get(change_id), Some(&8));
    assert!(
        change_lines_from_diff(&packet, &[diff_adding("lib/App/Discount.pm", &[9])]).is_empty()
    );
    Ok(())
}

// ──────────────────────────────────────────────────────────────────────
// #5498 — current-v1 Perl related-test misses (RIPR-SPEC-0224).
//
// On a weakly exposed finding from a complete, unblocked packet (with or
// without a concrete discriminator), only a row whose own direct, strong
// exact, owner-targeted oracle earned the weak exposure, with no established sink alignment, says
// observation is unconfirmed. Every other row keeps no miss.
// ──────────────────────────────────────────────────────────────────────

/// The class and per-row misses of the first finding a packet projects.
pub(crate) fn first_finding_misses(
    text: &str,
) -> Result<(crate::domain::ExposureClass, Vec<Option<RelatedTestMiss>>), String> {
    let findings = findings_from_packet(text)?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected one finding".to_string())?;
    Ok((
        finding.class.clone(),
        finding.related_tests.iter().map(|test| test.miss).collect(),
    ))
}

pub(crate) fn with_sinks(changed_observable: &str, observed_sink: Option<&str>) -> String {
    let packet = EXACT_RETURN_PACKET.replace(
        "\"changed_text_digest\": \"sha256:return\",",
        &format!(
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"{changed_observable}\","
        ),
    );
    match observed_sink {
        Some(sink) => packet.replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            &format!(
                "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"{sink}\","
            ),
        ),
        None => packet,
    }
}

#[test]
fn perl_direct_strong_row_without_sink_alignment_is_observation_unconfirmed() -> Result<(), String>
{
    use crate::domain::ExposureClass;
    let unconfirmed = vec![Some(RelatedTestMiss::ObservationUnconfirmed)];

    // Aligned sinks, exact or through the `return` normalization: exposed,
    // no miss.
    for packet in [
        with_sinks("$amount / 2", Some("$amount / 2")),
        with_sinks("return $amount / 2", Some("$amount / 2")),
    ] {
        assert_eq!(
            first_finding_misses(&packet)?,
            (ExposureClass::Exposed, vec![None])
        );
    }
    // No observed sink (also the shape of an older packet) and textually
    // different sinks are unconfirmed, never `assertion_not_observing`.
    for packet in [
        EXACT_RETURN_PACKET.to_string(),
        with_sinks("$amount / 2", None),
        with_sinks("$rate * 0.9", Some("$amount / 2")),
    ] {
        assert_eq!(
            first_finding_misses(&packet)?,
            (ExposureClass::WeaklyExposed, unconfirmed.clone())
        );
    }
    // A finding-wide discriminator is not lent to the row as an input or
    // exact-assertion miss.
    let with_discriminator = EXACT_RETURN_PACKET.replace(
        "\"changed_text_digest\": \"sha256:return\"",
        "\"changed_text_digest\": \"discriminator:$amount == 100\"",
    );
    let findings = findings_from_packet(&with_discriminator)?;
    let finding = findings.first().ok_or("expected one finding")?;
    assert!(!finding.activation.missing_discriminators.is_empty());
    assert_eq!(
        finding
            .related_tests
            .iter()
            .map(|test| test.miss)
            .collect::<Vec<_>>(),
        unconfirmed
    );
    Ok(())
}

/// #6584: an exposed finding's discriminate stage agrees with its class;
/// a finding that is not exposed still says the discriminator is missing.
#[test]
fn perl_exposed_finding_credits_the_discriminate_stage() -> Result<(), String> {
    use crate::domain::{ExposureClass, StageState};
    for (packet, class, state) in [
        (
            with_sinks("$amount / 2", Some("$amount / 2")),
            ExposureClass::Exposed,
            StageState::Yes,
        ),
        (
            with_sinks("$rate * 0.9", Some("$amount / 2")),
            ExposureClass::WeaklyExposed,
            StageState::Weak,
        ),
    ] {
        let findings = findings_from_packet(&packet)?;
        let finding = findings.first().ok_or("expected one finding")?;
        assert_eq!(finding.class, class);
        assert_eq!(finding.ripr.reveal.discriminate.state, state, "{class:?}");
    }
    Ok(())
}

/// #6586: a Perl finding is candidate-current only when ripr observed its
/// change: the source is on disk under the root (its digest verified at
/// ingestion) and the diff adds a line inside the change's range. Every
/// other case stays the explicit unknown.
#[test]
fn perl_finding_is_candidate_current_only_for_an_observed_changed_line() -> Result<(), String> {
    use crate::analysis::diff::{ChangedFile, ChangedLine};
    use crate::domain::SourceCurrentness;
    let root = std::env::temp_dir().join(format!("ripr-perl-currentness-{}", std::process::id()));
    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _guard = TempDirGuard(root.clone());
    // Lines 14-16 all carry the added text, so only the range check can
    // reject the line-14 and line-16 diffs below.
    let changed_text = "    return $amount / 2;";
    let lines_with = |line15: &str, ending: &str| {
        let mut lines = vec!["# filler"; 13];
        lines.extend([changed_text, line15, changed_text, "1;"]);
        lines.join(ending) + ending
    };
    let source = lines_with(changed_text, "\n");
    let crlf_source = lines_with(changed_text, "\r\n");
    let stale_source = lines_with("    return $amount;", "\n");
    let short_source = "package My::App;\nsub discount { return $_[0] / 2 }\n1;\n".to_string();
    let packet_path = root.join("facts.json");
    let added = |path: &str, line: usize| ChangedFile {
        path: std::path::PathBuf::from(path),
        added_lines: vec![ChangedLine {
            line,
            text: changed_text.to_string(),
            new_side_line: line,
        }],
        removed_lines: Vec::new(),
    };
    let currentness =
        |on_disk: Option<&str>, changed: &[ChangedFile]| -> Result<SourceCurrentness, String> {
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("lib/My")).map_err(|error| error.to_string())?;
            let mut packet = EXACT_RETURN_PACKET.to_string();
            if let Some(source) = on_disk {
                std::fs::write(root.join("lib/My/App.pm"), source)
                    .map_err(|error| error.to_string())?;
                packet = packet.replace(
                    "\"digest\": \"sha256:source\"",
                    &format!(
                        "\"digest\": \"sha256:{}\"",
                        super::hex_sha256(source.as_bytes())
                    ),
                );
            }
            std::fs::write(&packet_path, bless_fingerprint(&packet))
                .map_err(|error| error.to_string())?;
            let mut options = packet_test_options();
            options.root = root.clone();
            options.perl_facts_path = Some(packet_path.clone());
            let result = PerlAdapter.analyze_diff(&options, &OraclePolicy::default(), changed)?;
            let finding = result.findings.first().ok_or("expected one finding")?;
            Ok(finding.source_currentness)
        };
    // The change spans line 15 of lib/My/App.pm.
    for current in [&source, &crlf_source] {
        assert_eq!(
            currentness(Some(current), &[added("lib/My/App.pm", 15)])?,
            SourceCurrentness::CandidateCurrent
        );
    }
    for (on_disk, changed) in [
        // Fixture-only packet: no source to verify.
        (None, vec![added("lib/My/App.pm", 15)]),
        // The diff does not add a line inside the change.
        (Some(&source), vec![added("lib/My/App.pm", 14)]),
        (Some(&source), vec![added("lib/My/App.pm", 16)]),
        (Some(&source), vec![added("lib/My/Other.pm", 15)]),
        (Some(&source), Vec::new()),
        // A stale diff: the source has different text, or no line 15.
        (Some(&stale_source), vec![added("lib/My/App.pm", 15)]),
        (Some(&short_source), vec![added("lib/My/App.pm", 15)]),
    ] {
        assert_eq!(
            currentness(on_disk.map(String::as_str), &changed)?,
            SourceCurrentness::UnresolvedSubject,
            "{on_disk:?} {changed:?}"
        );
    }
    Ok(())
}

/// #6586: a packet path whose directory is a symlink out of the analysis
/// root is not an observed source, even when the diff adds a line in range.
#[cfg(unix)]
#[test]
fn perl_finding_through_a_symlink_out_of_the_root_stays_unresolved() -> Result<(), String> {
    use crate::analysis::diff::{ChangedFile, ChangedLine};
    use crate::domain::SourceCurrentness;
    let base = std::env::temp_dir().join(format!("ripr-perl-symlink-{}", std::process::id()));
    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _guard = TempDirGuard(base.clone());
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    let outside = base.join("outside/My");
    std::fs::create_dir_all(root.join("lib")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|error| error.to_string())?;
    let mut lines = vec!["# filler"; 14];
    lines.extend(["    return $amount / 2;", "1;"]);
    let source = &(lines.join("\n") + "\n");
    std::fs::write(outside.join("App.pm"), source).map_err(|error| error.to_string())?;
    let changed = [ChangedFile {
        path: std::path::PathBuf::from("lib/My/App.pm"),
        added_lines: vec![ChangedLine {
            line: 15,
            text: "    return $amount / 2;".to_string(),
            new_side_line: 15,
        }],
        removed_lines: Vec::new(),
    }];
    let packet = EXACT_RETURN_PACKET.replace(
        "\"digest\": \"sha256:source\"",
        &format!(
            "\"digest\": \"sha256:{}\"",
            super::hex_sha256(source.as_bytes())
        ),
    );
    let packet_path = base.join("facts.json");
    std::fs::write(&packet_path, bless_fingerprint(&packet)).map_err(|error| error.to_string())?;
    let currentness = || -> Result<SourceCurrentness, String> {
        let mut options = packet_test_options();
        options.root = root.clone();
        options.perl_facts_path = Some(packet_path.clone());
        let result = PerlAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed)?;
        let finding = result.findings.first().ok_or("expected one finding")?;
        Ok(finding.source_currentness)
    };
    // Control: the same source inside the root is candidate-current.
    std::fs::create_dir_all(root.join("lib/My")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("lib/My/App.pm"), source).map_err(|error| error.to_string())?;
    assert_eq!(currentness()?, SourceCurrentness::CandidateCurrent);
    // The same path through a symlink out of the root stays unresolved.
    std::fs::remove_dir_all(root.join("lib/My")).map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink(&outside, root.join("lib/My")).map_err(|error| error.to_string())?;
    assert_eq!(currentness()?, SourceCurrentness::UnresolvedSubject);
    Ok(())
}

/// #6849: currentness needs every in-range added line to be the source line,
/// compares against the bytes whose digest the packet declares, reads each
/// file once, and settles CRLF diff text and a line-1 BOM.
#[test]
fn perl_currentness_requires_every_in_range_line_and_the_verified_bytes() -> Result<(), String> {
    use crate::analysis::diff::{ChangedFile, ChangedLine};
    use crate::domain::SourceCurrentness;
    let root =
        std::env::temp_dir().join(format!("ripr-perl-currentness-6849-{}", std::process::id()));
    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _guard = TempDirGuard(root.clone());
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("lib/My")).map_err(|error| error.to_string())?;
    let source_path = root.join("lib/My/App.pm");

    let packet = consume(&bless_fingerprint(EXACT_RETURN_PACKET))?;
    let mut file = packet
        .file("file:lib/My/App.pm")
        .cloned()
        .ok_or("expected the source file fact")?;
    let mut change = packet
        .changes
        .first()
        .cloned()
        .ok_or("expected one change")?;
    // The change covers lines 15 and 16.
    change.range.start_line = 15;
    change.range.end_line = 16;

    let mut lines = vec!["# filler"; 14];
    lines.extend(["    return $amount / 2;", "1;", "# tail"]);
    let source = lines.join("\n") + "\n";
    std::fs::write(&source_path, &source).map_err(|error| error.to_string())?;
    file.digest = format!("sha256:{}", super::hex_sha256(source.as_bytes()));

    let diff = |added: &[(usize, &str)]| {
        vec![ChangedFile {
            path: std::path::PathBuf::from("lib/My/App.pm"),
            added_lines: added
                .iter()
                .map(|&(line, text)| ChangedLine {
                    line,
                    text: text.to_string(),
                    new_side_line: line,
                })
                .collect(),
            removed_lines: Vec::new(),
        }]
    };
    let currentness = |sources: &ObservedSources<'_>,
                       file: &FileFact,
                       change: &ChangeFact,
                       changed: &[ChangedFile]| {
        perl_change_currentness(
            sources,
            changed,
            file,
            change,
            CoordinateLineBasis::OneBased,
        )
    };

    // Every in-range added line matches: current.
    let both = diff(&[(15, "    return $amount / 2;"), (16, "1;")]);
    assert_eq!(
        currentness(&ObservedSources::new(&root), &file, &change, &both),
        SourceCurrentness::CandidateCurrent
    );
    // A trivial line that happens to match (`1;` at 16) beside one that does
    // not (line 15) is a stale diff, not an observed change.
    let one_trivial = diff(&[(15, "    return $amount;"), (16, "1;")]);
    assert_eq!(
        currentness(&ObservedSources::new(&root), &file, &change, &one_trivial),
        SourceCurrentness::UnresolvedSubject
    );
    // An added line outside the range does not count either way.
    let outside = diff(&[(15, "    return $amount / 2;"), (17, "# changed tail")]);
    assert_eq!(
        currentness(&ObservedSources::new(&root), &file, &change, &outside),
        SourceCurrentness::CandidateCurrent
    );

    // CRLF diff text against an LF source is the same line.
    let crlf = diff(&[(15, "    return $amount / 2;\r"), (16, "1;\r")]);
    assert_eq!(
        currentness(&ObservedSources::new(&root), &file, &change, &crlf),
        SourceCurrentness::CandidateCurrent
    );

    // Bytes that no longer hash to the declared digest (the file changed
    // after ingestion) are not the verified source, even when the text would
    // match.
    let mut stale_file = file.clone();
    stale_file.digest = "sha256:0000".to_string();
    assert_eq!(
        currentness(&ObservedSources::new(&root), &stale_file, &change, &both),
        SourceCurrentness::UnresolvedSubject
    );

    // One read per file: once observed, a later on-disk edit cannot change
    // the answer within the same analysis.
    let sources = ObservedSources::new(&root);
    assert_eq!(
        currentness(&sources, &file, &change, &both),
        SourceCurrentness::CandidateCurrent
    );
    std::fs::write(&source_path, "rewritten\n").map_err(|error| error.to_string())?;
    assert_eq!(
        currentness(&sources, &file, &change, &both),
        SourceCurrentness::CandidateCurrent
    );
    // A fresh analysis reads the new bytes, which fail the digest.
    assert_eq!(
        currentness(&ObservedSources::new(&root), &file, &change, &both),
        SourceCurrentness::UnresolvedSubject
    );

    // A line-1 change in a source that starts with a BOM.
    let bom_source = "\u{feff}package My::App;\n1;\n";
    std::fs::write(&source_path, bom_source).map_err(|error| error.to_string())?;
    file.digest = format!("sha256:{}", super::hex_sha256(bom_source.as_bytes()));
    change.range.start_line = 1;
    change.range.end_line = 1;
    assert_eq!(
        currentness(
            &ObservedSources::new(&root),
            &file,
            &change,
            &diff(&[(1, "package My::App;")])
        ),
        SourceCurrentness::CandidateCurrent
    );
    Ok(())
}

/// #8661: the changed-file count names files the diff adds lines to. A packet
/// change in an untouched file still yields its unresolved finding.
#[test]
fn perl_changed_file_count_ignores_packet_changes_in_untouched_files() -> Result<(), String> {
    let packet_path = std::env::temp_dir().join(format!(
        "ripr-perl-untouched-count-{}.json",
        std::process::id()
    ));
    std::fs::write(&packet_path, bless_fingerprint(EXACT_RETURN_PACKET))
        .map_err(|error| error.to_string())?;
    struct TempPacketGuard(std::path::PathBuf);
    impl Drop for TempPacketGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _guard = TempPacketGuard(packet_path.clone());
    let mut options = packet_test_options();
    options.perl_facts_path = Some(packet_path);
    let count = |changed: &[ChangedFile]| -> Result<(usize, usize), String> {
        let result = PerlAdapter.analyze_diff(&options, &OraclePolicy::default(), changed)?;
        Ok((result.changed_files, result.findings.len()))
    };
    // Control: the diff adds a line to the packet change's file.
    assert_eq!(count(&[diff_adding("lib/My/App.pm", &[15])])?, (1, 1));
    // Another file changed, or only deletions in this one: not counted, and
    // the packet's finding stays (SPEC-0151).
    assert_eq!(count(&[diff_adding("lib/Other.pm", &[3])])?, (0, 1));
    assert_eq!(count(&[diff_adding("lib/My/App.pm", &[])])?, (0, 1));
    Ok(())
}

/// RIPR-SPEC-0235 rule 21 through `analyze_diff`: the unowned-line finding is
/// appended to the packet's own findings, only for lines the diff adds.
#[test]
fn analyze_diff_appends_the_unowned_top_level_finding() -> Result<(), String> {
    let boundary = r#""dynamic_boundaries": [
    {
      "boundary_id": "boundary:lib/My/App.pm:symbol_table_mutation:1",
      "kind": "symbol_table_mutation",
      "file_id": "file:lib/My/App.pm",
      "owner_id": null,
      "range": {"start_line": 28, "start_column": 1, "end_line": 28, "end_column": 20},
      "confidence": "high",
      "provenance_refs": []
    }
  ],"#;
    let packet = EXACT_RETURN_PACKET.replace("\"dynamic_boundaries\": [],", boundary);
    assert_ne!(packet, EXACT_RETURN_PACKET);
    let packet_path = std::env::temp_dir().join(format!(
        "ripr-perl-unowned-append-{}.json",
        std::process::id()
    ));
    std::fs::write(&packet_path, bless_fingerprint(&packet)).map_err(|error| error.to_string())?;
    struct TempPacketGuard(std::path::PathBuf);
    impl Drop for TempPacketGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _guard = TempPacketGuard(packet_path.clone());
    let mut options = packet_test_options();
    options.perl_facts_path = Some(packet_path);
    let classes = |changed: &[ChangedFile]| -> Result<Vec<(usize, String)>, String> {
        let result = PerlAdapter.analyze_diff(&options, &OraclePolicy::default(), changed)?;
        Ok(result
            .findings
            .iter()
            .map(|f| (f.probe.location.line, f.id.clone()))
            .collect())
    };
    // The packet's change on line 15 plus an uncovered added line 30.
    let mut with_top_level = diff_adding("lib/My/App.pm", &[15]);
    with_top_level
        .added_lines
        .push(crate::analysis::diff::ChangedLine {
            line: 30,
            text: "my %M = (a => 3);".to_string(),
            new_side_line: 30,
        });
    let both = classes(&[with_top_level])?;
    assert!(
        both.iter()
            .any(|(line, id)| *line == 30 && id.ends_with(":perl-unowned")),
        "the unowned finding is appended: {both:?}"
    );
    assert!(
        both.iter()
            .any(|(line, id)| *line == 15 && !id.ends_with(":perl-unowned")),
        "the packet's own finding stays: {both:?}"
    );
    // Control: without the added top-level line there is no unowned finding.
    let only = classes(&[diff_adding("lib/My/App.pm", &[15])])?;
    assert!(only.iter().all(|(_, id)| !id.ends_with(":perl-unowned")));
    Ok(())
}

#[test]
fn perl_rows_without_an_established_defect_keep_no_miss() -> Result<(), String> {
    use crate::domain::ExposureClass;
    // Advisory relation with a strong oracle: capped class, no miss.
    let (class, misses) = first_finding_misses(
        &EXACT_RETURN_PACKET.replace("\"direct_owner_call\"", "\"file_proximity\""),
    )?;
    assert_ne!(class, ExposureClass::Exposed);
    assert_eq!(misses, vec![None]);
    // Direct relation with a smoke oracle: no miss.
    let (class, misses) =
        first_finding_misses(&EXACT_RETURN_PACKET.replace("\"strong_exact\"", "\"weak_smoke\""))?;
    assert_eq!(class, ExposureClass::ReachableUnrevealed);
    assert_eq!(misses, vec![None]);
    // Direct relation with a broad oracle: unknown (rule 16), no miss.
    let (class, misses) =
        first_finding_misses(&EXACT_RETURN_PACKET.replace("\"strong_exact\"", "\"weak_broad\""))?;
    assert_eq!(class, ExposureClass::StaticUnknown);
    assert_eq!(misses, vec![None]);
    // A partial packet keeps its class but explains no row.
    let (class, misses) = first_finding_misses(&EXACT_RETURN_PACKET.replace(
        "\"packet_status\": \"complete\"",
        "\"packet_status\": \"partial\"",
    ))?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    assert_eq!(misses, vec![None]);
    Ok(())
}

/// Two rows on one finding: only the direct strong-exact row is explained;
/// the advisory row beside it borrows nothing.
#[test]
fn perl_unconfirmed_observation_stays_on_its_own_row() -> Result<(), String> {
    let fixture = include_str!(
        "../../../../../../fixtures/perl_lsp_facts_exporter/expected/ripr-perl-source-test-oracle-facts-v1.json"
    );
    let advisory = r#""relations": [
    {
      "relation_id": "relation:return:helper-proximity",
      "change_id": "change:lib/My/App.pm:8:return",
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "test_id": "test:t/app_helper.t:helper_indirection",
      "oracle_id": null,
      "relation_kind": "file_proximity",
      "reachability_hint": "weakly_reachable",
      "confidence": "low",
      "provenance_refs": [
        "prov:relation:return"
      ]
    },"#;
    let packet = fixture.replacen("\"relations\": [", advisory, 1);
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.family == crate::domain::ProbeFamily::ReturnValue)
        .ok_or("the return change should project a finding")?;
    assert_eq!(finding.class, crate::domain::ExposureClass::WeaklyExposed);
    let mut rows = finding
        .related_tests
        .iter()
        .map(|test| (test.name.as_str(), test.miss))
        .collect::<Vec<_>>();
    rows.sort_by_key(|(name, _)| *name);
    assert_eq!(
        rows,
        vec![
            (
                "discount_smoke",
                Some(RelatedTestMiss::ObservationUnconfirmed)
            ),
            ("helper_indirection", None),
        ]
    );
    Ok(())
}

/// An advisory row is never explained, even when its relation is reachable
/// and links a strong exact oracle on the changed owner in its own test.
#[test]
fn perl_advisory_row_with_strong_oracle_keeps_no_miss() -> Result<(), String> {
    let fixture = include_str!(
        "../../../../../../fixtures/perl_lsp_facts_exporter/expected/ripr-perl-source-test-oracle-facts-v1.json"
    );
    let strong_helper_oracle = r#""oracles": [
    {
      "oracle_id": "oracle:t/app_helper.t:8:is",
      "test_id": "test:t/app_helper.t:helper_indirection",
      "kind": "exact_return_assertion",
      "strength": "strong_exact",
      "target_owner_id": "perl:lib/My/App.pm::My::App::discount",
      "expression": "is(My::App::discount(100), 10, 'helper discount')",
      "range": {"start_line": 8, "start_column": 1, "end_line": 8, "end_column": 52},
      "confidence": "medium",
      "provenance_refs": ["prov:relation:return"]
    },"#;
    let reachable_proximity = r#""relations": [
    {
      "relation_id": "relation:return:helper-proximity",
      "change_id": "change:lib/My/App.pm:8:return",
      "owner_id": "perl:lib/My/App.pm::My::App::discount",
      "test_id": "test:t/app_helper.t:helper_indirection",
      "oracle_id": "oracle:t/app_helper.t:8:is",
      "relation_kind": "file_proximity",
      "reachability_hint": "reachable",
      "confidence": "medium",
      "provenance_refs": [
        "prov:relation:return"
      ]
    },"#;
    let packet = fixture
        .replacen("\"oracles\": [", strong_helper_oracle, 1)
        .replacen("\"relations\": [", reachable_proximity, 1);
    let findings = findings_from_packet(&packet)?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.family == crate::domain::ProbeFamily::ReturnValue)
        .ok_or("the return change should project a finding")?;
    assert_eq!(finding.class, crate::domain::ExposureClass::WeaklyExposed);
    let mut rows = finding
        .related_tests
        .iter()
        .map(|test| (test.name.as_str(), test.miss))
        .collect::<Vec<_>>();
    rows.sort_by_key(|(name, _)| *name);
    assert_eq!(
        rows,
        vec![
            (
                "discount_smoke",
                Some(RelatedTestMiss::ObservationUnconfirmed)
            ),
            ("helper_indirection", None),
        ]
    );
    Ok(())
}

/// A limitation that blocks actionability but not the class keeps the
/// finding weakly exposed and explains no row.
#[test]
fn perl_actionability_blocked_packet_explains_no_row() -> Result<(), String> {
    use crate::domain::ExposureClass;
    let packet = EXACT_RETURN_PACKET.replace(
        "\"limitations\": [],",
        r#""limitations": [
    {
      "limitation_id": "limitation:missing-runner",
      "kind": "missing_test_runner",
      "message": "no test runner was found",
      "evidence_refs": []
    }
  ],"#,
    );
    assert_ne!(packet, EXACT_RETURN_PACKET);
    assert_eq!(
        first_finding_misses(&packet)?,
        (ExposureClass::WeaklyExposed, vec![None])
    );
    Ok(())
}

/// #5421: the Perl adapter reads only the packet the caller supplied, so a
/// packet declared partial qualifies the run even when the diff touches no
/// Perl file and the packet yields no finding. The preview gate that drops an
/// unrelated workspace scan's refusal must not drop this one.
#[test]
fn supplied_partial_packet_is_disclosed_on_a_rust_only_diff() -> Result<(), String> {
    let limitations = partial_packet_outcome_limitations(
        "rust-only",
        "diff --git a/src/lib.rs b/src/lib.rs\n--- /dev/null\n+++ b/src/lib.rs\n@@ -0,0 +1 @@\n+pub fn discount(amount: u32) -> u32 {\n",
    )?;
    assert!(
        limitations
            .iter()
            .any(|(_, detail)| detail.contains("packet partial")),
        "a supplied partial Perl packet must stay disclosed on a Rust-only diff: {limitations:?}"
    );
    Ok(())
}

/// #5421 review: the kept packet limitation says nothing about the diff, so a
/// non-empty diff with no parseable change is still reported as malformed.
#[test]
fn supplied_partial_packet_does_not_hide_a_malformed_diff() -> Result<(), String> {
    let limitations =
        partial_packet_outcome_limitations("malformed", "this is not a unified diff\n")?;
    let kinds: Vec<&str> = limitations.iter().map(|(kind, _)| kind.as_str()).collect();
    assert!(kinds.contains(&"malformed_diff"), "{limitations:?}");
    assert!(
        limitations
            .iter()
            .any(|(_, detail)| detail.contains("packet partial")),
        "{limitations:?}"
    );
    Ok(())
}

/// #6703: a supplied partial packet that does produce a finding takes the
/// pipeline's finding-producing branch. Its packet limitation is still
/// supplied evidence, so a non-empty diff with no parseable change must still
/// be reported as malformed rather than hidden behind the Perl finding.
#[test]
fn supplied_partial_packet_with_findings_does_not_hide_a_malformed_diff() -> Result<(), String> {
    let packet = EXACT_RETURN_PACKET.replacen(
        r#""packet_status": "complete""#,
        r#""packet_status": "partial""#,
        1,
    );
    assert_ne!(packet, EXACT_RETURN_PACKET);
    let (limitations, finding_count) = partial_packet_outcome(
        "malformed-with-findings",
        "this is not a unified diff for lib/My/App.pm\n",
        &packet,
    )?;
    assert!(
        finding_count > 0,
        "the partial packet must project a `.pm` finding so the finding-producing branch runs"
    );
    let kinds: Vec<&str> = limitations.iter().map(|(kind, _)| kind.as_str()).collect();
    assert!(kinds.contains(&"malformed_diff"), "{limitations:?}");
    assert!(
        limitations
            .iter()
            .any(|(_, detail)| detail.contains("packet partial")),
        "{limitations:?}"
    );
    Ok(())
}

/// #6606: on an empty git diff, a supplied complete Perl packet must still
/// project findings and must not fail `NoScope` outcome validation.
#[test]
fn empty_diff_with_supplied_perl_packet_reports_findings() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system time: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-perl-empty-diff-6606-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create src: {error}"))?;
    let proof = (|| -> Result<(), String> {
        std::fs::write(root.join("src/lib.rs"), "pub fn placeholder() {}\n")
            .map_err(|error| error.to_string())?;
        let facts = root.join("facts.json");
        std::fs::write(&facts, bless_fingerprint(EXACT_RETURN_PACKET))
            .map_err(|error| error.to_string())?;
        let diff = root.join("empty.diff");
        std::fs::write(&diff, "").map_err(|error| error.to_string())?;
        let config =
            crate::config::tests_only_parse("[languages]\nenabled = [\"rust\", \"perl\"]\n")?;
        let output = crate::app::check_workspace_with_config(
            crate::CheckInput {
                root: root.clone(),
                base: Some("origin/main".to_string()),
                diff_file: Some(diff),
                mode: crate::Mode::Draft,
                format: crate::OutputFormat::Json,
                include_unchanged_tests: false,
                perl_facts_path: Some(facts),
                suppression_policy: None,
                git_timeout: None,
                git_candidate: None,
                scope: Default::default(),
            },
            &config,
        )?;
        assert!(
            !output.findings.is_empty(),
            "expected Perl findings on an empty diff with a supplied packet"
        );
        let outcome = output
            .analysis_outcome
            .as_ref()
            .ok_or_else(|| "expected analysis_outcome on successful check".to_string())?;
        assert_eq!(
            outcome.kind,
            crate::analysis_outcome::AnalysisOutcomeKind::CompleteWithFindings,
            "empty diff with Perl findings must not read as NoScope"
        );
        let finding = output
            .findings
            .first()
            .ok_or_else(|| "expected at least one finding".to_string())?;
        assert_eq!(
            finding.source_currentness,
            crate::domain::SourceCurrentness::UnresolvedSubject,
            "empty diff does not establish candidate-current Perl lines"
        );
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    proof
}

/// A partial, finding-free Perl fact packet: it changes and tests nothing.
const PARTIAL_EMPTY_PACKET: &str = r#"{
  "schema_version": "ripr-perl-facts-v1",
  "packet_id": "perl-facts:repo:partial-empty",
  "packet_status": "partial",
  "packet_fingerprint": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
  "producer": {"name": "perl-lsp", "version": "0.0.0", "capabilities": ["syntax"]},
  "root": {"repo_relative": ".", "vcs_head": "abc", "path_style": "repo_relative"},
  "input": {"base": "origin/main", "head": "HEAD", "diff_id": null, "requested_fact_classes": []},
  "files": [], "owners": [], "changes": [], "tests": [], "oracles": [],
  "relations": [], "dynamic_boundaries": [], "verify_commands": [],
  "limitations": [], "provenance": []
}"#;

/// Runs `check` with Perl enabled and a supplied, finding-free partial packet
/// over `diff_text`; returns each outcome limitation as `(kind, detail)`.
fn partial_packet_outcome_limitations(
    name: &str,
    diff_text: &str,
) -> Result<Vec<(String, String)>, String> {
    let (limitations, finding_count) =
        partial_packet_outcome(name, diff_text, PARTIAL_EMPTY_PACKET)?;
    if finding_count != 0 {
        return Err(format!(
            "the empty partial packet projected {finding_count} Perl findings"
        ));
    }
    Ok(limitations)
}

/// Runs `check` with Perl enabled and the supplied `packet` over `diff_text`;
/// returns each outcome limitation as `(kind, detail)` and the count of
/// findings at a `.pm` path (the packet's own findings).
fn partial_packet_outcome(
    name: &str,
    diff_text: &str,
    packet: &str,
) -> Result<(Vec<(String, String)>, usize), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system time: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-perl-partial-{name}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create src: {error}"))?;
    let proof = (|| -> Result<(Vec<(String, String)>, usize), String> {
        let write = |path: &std::path::Path, text: &str| {
            std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
        };
        write(
            &root.join("src/lib.rs"),
            "pub fn discount(amount: u32) -> u32 {\n    if amount > 10 { amount - 1 } else { amount }\n}\n",
        )?;
        let facts = root.join("facts.json");
        write(&facts, &bless_fingerprint(packet))?;
        let diff = root.join("change.diff");
        write(&diff, diff_text)?;
        let config =
            crate::config::tests_only_parse("[languages]\nenabled = [\"rust\", \"perl\"]\n")?;
        let output = crate::app::check_workspace_with_config(
            crate::CheckInput {
                root: root.clone(),
                base: None,
                diff_file: Some(diff),
                mode: crate::Mode::Draft,
                format: crate::OutputFormat::Json,
                include_unchanged_tests: false,
                perl_facts_path: Some(facts),
                suppression_policy: None,
                git_timeout: None,
                git_candidate: None,
                scope: Default::default(),
            },
            &config,
        )?;
        let json = crate::render_check(&output, &crate::OutputFormat::Json)?;
        let value: serde_json::Value =
            serde_json::from_str(&json).map_err(|error| format!("parse: {error}"))?;
        let limitations = value
            .pointer("/analysis_outcome/outcome/limitations")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("missing limitations: {json}"))?;
        let finding_count = output
            .findings
            .iter()
            .filter(|finding| {
                finding
                    .probe
                    .location
                    .file
                    .extension()
                    .is_some_and(|ext| ext == "pm")
            })
            .count();
        let limitations = limitations
            .iter()
            .map(|entry| {
                let text = |key: &str| {
                    entry
                        .get(key)
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                (text("kind"), text("bounded_detail"))
            })
            .collect();
        Ok((limitations, finding_count))
    })();
    let cleanup = std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {}: {error}", root.display()));
    let limitations = proof?;
    cleanup?;
    Ok(limitations)
}

// ──────────────────────────────────────────────────────────────────────
// #5510 — packet-backed related-test miss matrix (RIPR-SPEC-0224).
//
// Every control consumes a frozen packet edited as JSON and re-blessed; no
// Perl runs. The matrix covers the relation and oracle limits, limitation
// and unknown packets, row ownership under reordering, determinism, and
// that the miss changes no decision field. Analysis may not render output,
// so rendered parity and consumer invariance live beside the projections
// (`output::related_test_miss`, `output::human`, `lsp`, `mcp::gaps`) and read
// the findings exported below.
// ──────────────────────────────────────────────────────────────────────

pub(crate) const THRESHOLD_TEST: &str = "test_discount_threshold";
pub(crate) const SECOND_TEST: &str = "test_discount_wrapper";

/// Parse a packet, apply `edit`, and serialize it again. The fingerprint is
/// re-blessed by `findings_from_packet`.
pub(crate) fn edited_packet(
    text: &str,
    edit: impl FnOnce(&mut serde_json::Value) -> Result<(), String>,
) -> Result<String, String> {
    let mut packet: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("parse packet: {error}"))?;
    edit(&mut packet)?;
    serde_json::to_string_pretty(&packet).map_err(|error| format!("render packet: {error}"))
}

pub(crate) fn packet_array<'a>(
    packet: &'a mut serde_json::Value,
    key: &str,
) -> Result<&'a mut Vec<serde_json::Value>, String> {
    packet
        .get_mut(key)
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| format!("packet has no `{key}` array"))
}

/// Set one field of the first fact in `key` (the threshold test's fact in
/// `EXACT_RETURN_PACKET`).
pub(crate) fn set_first(
    packet: &mut serde_json::Value,
    key: &str,
    field: &str,
    value: serde_json::Value,
) -> Result<(), String> {
    let fact = packet_array(packet, key)?
        .first_mut()
        .ok_or_else(|| format!("`{key}` is empty"))?;
    fact[field] = value;
    Ok(())
}

/// Add a second test to a packet built on `EXACT_RETURN_PACKET`, related to
/// the same change by `relation_kind`. `own_oracle` adds the test's own
/// `(kind, strength)` oracle; `linked_oracle_id` is the oracle its relation
/// links, which may be its own, the threshold test's, or none.
pub(crate) fn with_second_row(
    text: &str,
    relation_kind: &str,
    own_oracle: Option<(&str, &str)>,
    linked_oracle_id: Option<&str>,
) -> Result<String, String> {
    edited_packet(text, |packet| {
        let test_id = format!("test:t/app.t:{SECOND_TEST}");
        packet_array(packet, "tests")?.push(serde_json::json!({
            "test_id": test_id,
            "file_id": "file:t/app.t",
            "framework": "Test::More",
            "name": SECOND_TEST,
            "range": {"start_line": 14, "start_column": 1, "end_line": 20, "end_column": 2},
            "runner_hints": ["prove"],
            "confidence": "medium",
            "provenance_refs": ["prov:test-discovery:1"]
        }));
        if let Some((kind, strength)) = own_oracle {
            packet_array(packet, "oracles")?.push(serde_json::json!({
                "oracle_id": "oracle:t/app.t:16:ok",
                "test_id": test_id,
                "kind": kind,
                "strength": strength,
                "target_owner_id": "perl:lib/My/App.pm::My::App::discount",
                "expression": "ok(My::App::discount(5))",
                "range": {"start_line": 16, "start_column": 1, "end_line": 16, "end_column": 26},
                "confidence": "medium",
                "provenance_refs": ["prov:oracle:1"]
            }));
        }
        packet_array(packet, "relations")?.push(serde_json::json!({
            "relation_id": "relation:change:discount-return:test:wrapper",
            "change_id": "change:lib/My/App.pm:15:return",
            "owner_id": "perl:lib/My/App.pm::My::App::discount",
            "test_id": test_id,
            "oracle_id": linked_oracle_id,
            "relation_kind": relation_kind,
            "reachability_hint": "reachable",
            "confidence": "medium",
            "provenance_refs": ["prov:relation:1"]
        }));
        sort_fact_arrays(packet)
    })
}

/// Each fact array and the stable ID it is keyed by.
const FACT_ARRAY_IDS: [(&str, &str); 8] = [
    ("files", "file_id"),
    ("owners", "owner_id"),
    ("changes", "change_id"),
    ("tests", "test_id"),
    ("oracles", "oracle_id"),
    ("relations", "relation_id"),
    ("verify_commands", "command_id"),
    ("provenance", "provenance_id"),
];

/// Sort every fact array by its stable ID, the order RIPR-SPEC-0064 asks
/// producers to emit.
fn sort_fact_arrays(packet: &mut serde_json::Value) -> Result<(), String> {
    for (key, id) in FACT_ARRAY_IDS {
        packet_array(packet, key)?.sort_by(|left, right| {
            left[id]
                .as_str()
                .unwrap_or_default()
                .cmp(right[id].as_str().unwrap_or_default())
        });
    }
    Ok(())
}

/// The two-row finding the surface parity tests share: the threshold test's
/// direct, strong exact row (observation unconfirmed) first, then an
/// advisory `package_reference` row with no oracle.
fn direct_and_advisory_packet() -> Result<String, String> {
    with_second_row(EXACT_RETURN_PACKET, "package_reference", None, None)
}

/// Two direct rows with different oracles: the threshold test's strong exact
/// oracle and the second test's own weak smoke oracle.
fn two_direct_packet() -> Result<String, String> {
    with_second_row(
        EXACT_RETURN_PACKET,
        "direct_owner_call",
        Some(("smoke_ok", "weak_smoke")),
        Some("oracle:t/app.t:16:ok"),
    )
}

/// Reverse the named fact arrays; IDs stay stable, only positions move.
fn reversed_arrays(text: &str, keys: &[&str]) -> Result<String, String> {
    edited_packet(text, |packet| {
        for key in keys {
            packet_array(packet, key)?.reverse();
        }
        Ok(())
    })
}

/// Every fact array name.
fn all_fact_arrays() -> [&'static str; 8] {
    FACT_ARRAY_IDS.map(|(key, _)| key)
}

/// Replace the change's digest with a concrete, finding-wide discriminator.
pub(crate) fn with_concrete_discriminator(text: String) -> String {
    text.replace(
        "\"changed_text_digest\": \"sha256:return\"",
        "\"changed_text_digest\": \"discriminator:$amount == 100\"",
    )
}

/// The packet-backed two-row finding (direct unconfirmed row, then advisory
/// row) for the surface parity tests in other modules.
pub(crate) fn perl_direct_and_advisory_finding() -> Result<crate::domain::Finding, String> {
    findings_from_packet(&direct_and_advisory_packet()?)?
        .into_iter()
        .next()
        .ok_or_else(|| "the return change should project a finding".to_string())
}

/// `(name, miss)` per row, sorted by test name so a row is found by identity
/// rather than by position.
pub(crate) fn rows_by_name(
    finding: &crate::domain::Finding,
) -> Vec<(String, Option<RelatedTestMiss>)> {
    let mut rows = finding
        .related_tests
        .iter()
        .map(|test| (test.name.clone(), test.miss))
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| left.0.cmp(&right.0));
    rows
}

pub(crate) fn only_finding(text: &str) -> Result<crate::domain::Finding, String> {
    let mut findings = findings_from_packet(text)?;
    if findings.len() != 1 {
        return Err(format!("expected one finding, got {}", findings.len()));
    }
    findings
        .pop()
        .ok_or_else(|| "expected one finding".to_string())
}

/// #6583 / RIPR-SPEC-0235 examples 13 and 14: a reachable
/// `method_receiver` or `helper_call` relation bound to an owner-targeted
/// strong oracle earns the same weak credit as a direct owner call. The
/// credit is per-relation and identity-bound: a wrong-owner oracle, a weak
/// oracle, an unreachable hint, or a relation bound to another owner earns
/// nothing, and sink alignment stays direct-only (never `Exposed`).
#[test]
fn perl_method_receiver_and_helper_call_bound_strong_oracle_earns_weak_credit() -> Result<(), String>
{
    use crate::domain::ExposureClass;
    for kind in ["method_receiver", "helper_call"] {
        let packet = edited_packet(EXACT_RETURN_PACKET, |packet| {
            set_first(packet, "relations", "relation_kind", kind.into())
        })?;
        assert_eq!(
            first_finding_misses(&packet)?.0,
            ExposureClass::WeaklyExposed,
            "{kind} bound to the owner-targeted strong oracle must be credited"
        );
        // Weak oracle: no credit.
        let weak = edited_packet(EXACT_RETURN_PACKET, |packet| {
            set_first(packet, "relations", "relation_kind", kind.into())?;
            set_first(packet, "oracles", "strength", "weak_broad".into())
        })?;
        // A broad oracle is unknown (rule 16), never credited.
        assert_eq!(
            first_finding_misses(&weak)?.0,
            ExposureClass::StaticUnknown,
            "{kind} with a weak oracle must not be credited"
        );
        // Wrong receiver: the oracle targets another owner.
        let wrong_owner = edited_packet(EXACT_RETURN_PACKET, |packet| {
            set_first(packet, "relations", "relation_kind", kind.into())?;
            set_first(
                packet,
                "oracles",
                "target_owner_id",
                "perl:lib/My/App.pm::My::App::other".into(),
            )
        })?;
        assert_eq!(
            first_finding_misses(&wrong_owner)?.0,
            ExposureClass::ReachableUnrevealed,
            "{kind} whose oracle targets another owner must not be credited"
        );
        // Unreachable helper/receiver: no credit.
        let unreachable = edited_packet(EXACT_RETURN_PACKET, |packet| {
            set_first(packet, "relations", "relation_kind", kind.into())?;
            set_first(
                packet,
                "relations",
                "reachability_hint",
                "weakly_reachable".into(),
            )
        })?;
        assert_eq!(
            first_finding_misses(&unreachable)?.0,
            ExposureClass::ReachableUnrevealed,
            "{kind} without reachable hint must not be credited"
        );
        // Aligned sink text still does not promote these kinds to Exposed.
        let aligned = with_sinks("$amount * 0.9", Some("$amount * 0.9")).replace(
            "\"relation_kind\": \"direct_owner_call\"",
            &format!("\"relation_kind\": \"{kind}\""),
        );
        assert_eq!(
            first_finding_misses(&aligned)?.0,
            ExposureClass::WeaklyExposed,
            "{kind} with aligned sink stays weakly exposed, not exposed"
        );
    }
    Ok(())
}

/// Cases 7 and 8: advisory and deferred relation kinds never earn a row
/// miss, even when the linked oracle is the strong exact owner oracle. Alone
/// they cap the class; beside a direct row on a weakly exposed finding, with
/// their own reachable strong exact oracle, they still borrow nothing.
#[test]
fn perl_advisory_and_deferred_relation_kinds_keep_no_miss() -> Result<(), String> {
    use crate::domain::ExposureClass;
    for kind in [
        "package_reference",
        "test_name_match",
        "file_proximity",
        "fixture_setup",
        "unknown",
    ] {
        let packet = edited_packet(EXACT_RETURN_PACKET, |packet| {
            set_first(packet, "relations", "relation_kind", kind.into())
        })?;
        assert_eq!(
            first_finding_misses(&packet)?,
            (ExposureClass::ReachableUnrevealed, vec![None]),
            "{kind}"
        );
        let beside_direct = with_second_row(
            EXACT_RETURN_PACKET,
            kind,
            Some(("exact_return_assertion", "strong_exact")),
            Some("oracle:t/app.t:16:ok"),
        )?;
        let finding = only_finding(&beside_direct)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{kind}");
        assert_eq!(
            rows_by_name(&finding),
            vec![
                (
                    THRESHOLD_TEST.to_string(),
                    Some(RelatedTestMiss::ObservationUnconfirmed)
                ),
                (SECOND_TEST.to_string(), None),
            ],
            "{kind}"
        );
    }
    // A direct relation without positive reach is not exact positive reach.
    let packet = edited_packet(EXACT_RETURN_PACKET, |packet| {
        set_first(
            packet,
            "relations",
            "reachability_hint",
            "weakly_reachable".into(),
        )
    })?;
    assert_eq!(
        first_finding_misses(&packet)?,
        (ExposureClass::ReachableUnrevealed, vec![None])
    );
    Ok(())
}

/// Case 9: a direct row with no oracle, or an oracle the schema does not
/// treat as strong exact on the changed owner, keeps its class and no miss.
#[test]
fn perl_direct_row_without_a_strong_owner_oracle_keeps_no_miss() -> Result<(), String> {
    use crate::domain::ExposureClass;
    let mut packets = vec![(
        "no oracle".to_string(),
        edited_packet(EXACT_RETURN_PACKET, |packet| {
            set_first(packet, "relations", "oracle_id", serde_json::Value::Null)
        })?,
    )];
    for strength in ["weak_smoke", "mention_only", "unknown"] {
        packets.push((
            format!("strength {strength}"),
            edited_packet(EXACT_RETURN_PACKET, |packet| {
                set_first(packet, "oracles", "strength", strength.into())
            })?,
        ));
    }
    // A strong strength on a kind that cannot be exact is not strong exact.
    for kind in [
        "smoke_ok",
        "mention_only",
        "dies_only",
        "unknown_helper",
        "dynamic_framework_indirection",
        "unknown",
    ] {
        packets.push((
            format!("kind {kind}"),
            edited_packet(EXACT_RETURN_PACKET, |packet| {
                set_first(packet, "oracles", "kind", kind.into())
            })?,
        ));
    }
    // The oracle targets no owner, so it is not the changed owner's oracle.
    packets.push((
        "untargeted oracle".to_string(),
        edited_packet(EXACT_RETURN_PACKET, |packet| {
            set_first(
                packet,
                "oracles",
                "target_owner_id",
                serde_json::Value::Null,
            )
        })?,
    ));
    for (case, packet) in packets {
        assert_eq!(
            first_finding_misses(&packet)?,
            (ExposureClass::ReachableUnrevealed, vec![None]),
            "{case}"
        );
    }
    // RIPR-SPEC-0235 rule 16: a broad label on a kind that can pin the change
    // is unknown, not a gap. A broad label on a kind that cannot pin it is
    // still a gap.
    let broad = edited_packet(EXACT_RETURN_PACKET, |packet| {
        set_first(packet, "oracles", "strength", "weak_broad".into())
    })?;
    assert_eq!(
        first_finding_misses(&broad)?,
        (ExposureClass::StaticUnknown, vec![None])
    );
    let broad_smoke = edited_packet(EXACT_RETURN_PACKET, |packet| {
        set_first(packet, "oracles", "strength", "weak_broad".into())?;
        set_first(packet, "oracles", "kind", "smoke_ok".into())
    })?;
    assert_eq!(
        first_finding_misses(&broad_smoke)?,
        (ExposureClass::ReachableUnrevealed, vec![None])
    );
    Ok(())
}

/// RIPR-SPEC-0235 rule 16 with `oracle_matcher_grading`: the producer separates
/// an assertion that carries a matcher for the raised error (`strong_exact`)
/// from a bare `weak_broad` one, so the strong exception assertion is unknown
/// and the broad one is a gap again. A packet without the capability keeps the
/// older reading, which the tests above pin.
#[test]
fn perl_matcher_grading_separates_pinned_errors_from_broad_assertions() -> Result<(), String> {
    let graded = |kind: &str, strength: &str| {
        edited_packet(EXACT_RETURN_PACKET, |packet| {
            packet
                .get_mut("producer")
                .and_then(|producer| producer.get_mut("capabilities"))
                .and_then(serde_json::Value::as_array_mut)
                .ok_or("producer has no capabilities")?
                .push(PERL_ORACLE_MATCHER_GRADING.into());
            set_first(packet, "oracles", "kind", kind.into())?;
            set_first(packet, "oracles", "strength", strength.into())
        })
    };
    // A graded strong exception assertion pins the error, not the boundary.
    let pinned = graded("exception_observer", "strong_exact")?;
    assert_eq!(
        first_finding_misses(&pinned)?,
        (ExposureClass::StaticUnknown, vec![None])
    );
    let findings = findings_from_packet(&pinned)?;
    let finding = findings.first().ok_or("expected one finding")?;
    assert!(finding.canonical_gap.is_none());
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("class or message matcher")),
        "{:?}",
        finding.recommended_next_step
    );
    // Equal sink text does not turn the graded assertion into "already observed".
    let aligned = pinned
        .replace(
            "\"changed_text_digest\": \"sha256:return\",",
            "\"changed_text_digest\": \"sha256:return\",\n      \"changed_observable\": \"die 'bad'\",",
        )
        .replace(
            "\"expression\": \"is($got, 10, 'discount threshold')\",",
            "\"expression\": \"is($got, 10, 'discount threshold')\",\n      \"observed_sink\": \"die 'bad'\",",
        );
    assert_ne!(aligned, pinned, "the aligned sink edit must apply");
    let findings = findings_from_packet(&aligned)?;
    let finding = findings.first().ok_or("expected one finding")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(finding.canonical_gap.is_none());
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("perl_already_discriminated:")),
        "{:?}",
        finding.evidence
    );
    // A bare broad exception assertion is a gap again.
    let broad = graded("exception_observer", "weak_broad")?.replace(
        "\"changed_text_digest\": \"sha256:return\"",
        "\"changed_text_digest\": \"discriminator:$amount == $threshold\"",
    );
    assert_eq!(
        first_finding_misses(&broad)?.0,
        ExposureClass::ReachableUnrevealed
    );
    let broad_findings = findings_from_packet(&broad)?;
    let broad_finding = broad_findings.first().ok_or("expected one finding")?;
    assert!(broad_finding.canonical_gap.is_some());
    // A strong assertion on any other kind keeps the ordinary reading.
    assert_eq!(
        first_finding_misses(&graded("exact_return_assertion", "strong_exact")?)?.0,
        ExposureClass::WeaklyExposed
    );
    // Without the capability the same strong exception assertion stays a gap.
    let ungraded = edited_packet(EXACT_RETURN_PACKET, |packet| {
        set_first(packet, "oracles", "kind", "exception_observer".into())
    })?;
    assert_eq!(
        first_finding_misses(&ungraded)?.0,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn perl_broad_oracle_explains_why_it_is_unknown() -> Result<(), String> {
    let broad = EXACT_RETURN_PACKET.replace("\"strong_exact\"", "\"weak_broad\"");
    let findings = findings_from_packet(&broad)?;
    let finding = findings.first().ok_or("expected one finding")?;
    assert_eq!(finding.class, crate::domain::ExposureClass::StaticUnknown);
    assert!(finding.canonical_gap.is_none());
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("grades broad")),
        "{:?}",
        finding.recommended_next_step
    );
    // A concrete discriminator must not turn the unknown into repair output.
    let with_discriminator = broad.replace("sha256:return", "discriminator:$amount == $threshold");
    let findings = findings_from_packet(&with_discriminator)?;
    let finding = findings.first().ok_or("expected one finding")?;
    assert_eq!(finding.class, crate::domain::ExposureClass::StaticUnknown);
    assert!(finding.canonical_gap.is_none());
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("perl_suggested_")),
        "{:?}",
        finding.evidence
    );
    // A smoke label is a known gap and keeps the ordinary next step.
    let smoke = EXACT_RETURN_PACKET.replace("\"strong_exact\"", "\"weak_smoke\"");
    let findings = findings_from_packet(&smoke)?;
    let step = findings
        .first()
        .and_then(|finding| finding.recommended_next_step.as_deref());
    assert!(
        step.is_some_and(|step| !step.contains("grades broad")),
        "{step:?}"
    );
    Ok(())
}

/// Cases 10 and 11: limitation records, dynamic boundaries and unknown
/// reach keep their existing class and explain no row. Limitations that block
/// only actionability keep the weak class, so the missing reason comes from
/// the admission gate, not from a changed class.
#[test]
fn perl_limited_and_unknown_packets_explain_no_row() -> Result<(), String> {
    use crate::domain::ExposureClass;
    for kind in blocking_limitation_kind_labels() {
        let packet = edited_packet(EXACT_RETURN_PACKET, |packet| {
            packet_array(packet, "limitations")?.push(serde_json::json!({
                "limitation_id": format!("limitation:{kind}"),
                "kind": kind,
                "message": "producer limitation",
                "evidence_refs": []
            }));
            Ok(())
        })?;
        let expected_class = if kind == "dynamic_dispatch" {
            ExposureClass::StaticUnknown
        } else {
            ExposureClass::WeaklyExposed
        };
        assert_eq!(
            first_finding_misses(&packet)?,
            (expected_class, vec![None]),
            "limitation {kind}"
        );
    }
    for (_, kind) in blocking_boundary_kind_cases() {
        let packet = edited_packet(EXACT_RETURN_PACKET, |packet| {
            packet_array(packet, "dynamic_boundaries")?.push(serde_json::json!({
                "boundary_id": format!("limit:lib/My/App.pm:{kind}:15"),
                "kind": kind,
                "file_id": "file:lib/My/App.pm",
                "owner_id": "perl:lib/My/App.pm::My::App::discount",
                "range": {"start_line": 15, "start_column": 10, "end_line": 15, "end_column": 18},
                "confidence": "high",
                "provenance_refs": ["prov:diff:1"]
            }));
            Ok(())
        })?;
        // A missing runner blocks repair output but not the class (#3583).
        let expected_class = if kind == "missing_test_runner" {
            ExposureClass::WeaklyExposed
        } else {
            ExposureClass::StaticUnknown
        };
        assert_eq!(
            first_finding_misses(&packet)?,
            (expected_class, vec![None]),
            "boundary {kind}"
        );
    }
    let packet = edited_packet(EXACT_RETURN_PACKET, |packet| {
        set_first(
            packet,
            "relations",
            "reachability_hint",
            "static_unknown".into(),
        )
    })?;
    assert_eq!(
        first_finding_misses(&packet)?,
        (ExposureClass::StaticUnknown, vec![None])
    );
    Ok(())
}

/// Cases 13 and 18: with two direct rows, the reason stays on the row whose
/// own relation, test and oracle earned it, whatever order the packet lists
/// relations, tests and oracles in. A row linking another test's strong
/// oracle borrows nothing.
#[test]
fn perl_unconfirmed_miss_follows_row_identity_not_position() -> Result<(), String> {
    use crate::domain::ExposureClass;
    let expected = vec![
        (
            THRESHOLD_TEST.to_string(),
            Some(RelatedTestMiss::ObservationUnconfirmed),
        ),
        (SECOND_TEST.to_string(), None),
    ];
    let borrowed = with_second_row(
        EXACT_RETURN_PACKET,
        "direct_owner_call",
        None,
        Some("oracle:t/app.t:8:is"),
    )?;
    for base in [two_direct_packet()?, borrowed] {
        for keys in [
            &[][..],
            &["relations"][..],
            &["tests", "oracles"][..],
            &all_fact_arrays()[..],
        ] {
            let finding = only_finding(&reversed_arrays(&base, keys)?)?;
            assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{keys:?}");
            assert_eq!(rows_by_name(&finding), expected, "{keys:?}");
        }
    }
    Ok(())
}

/// Cases 16 and 17: shuffled fact arrays with stable IDs and edited metadata
/// outside the packet identity keep the same fingerprint, finding identity,
/// rows, tokens and the inputs the shared sentence is rendered from. Rows are compared by test name: row order, and
/// guidance is excluded from this reason-only projection. The independent
/// recommendation_tests controls require stable direct-test guidance under
/// reordering, including canonical arrays whose first row is advisory (#6734).
#[test]
fn perl_packet_array_order_and_metadata_do_not_move_reasons() -> Result<(), String> {
    fn projection(
        text: &str,
    ) -> Result<(String, impl PartialEq + std::fmt::Debug + use<>), String> {
        let blessed = bless_fingerprint(text);
        let packet = consume(&blessed)?;
        let fingerprint = packet.recompute_packet_fingerprint();
        let finding = only_finding(text)?;
        let mut rows = finding
            .related_tests
            .iter()
            .map(|test| {
                (
                    test.name.clone(),
                    test.file.clone(),
                    test.line,
                    test.miss,
                    test.oracle.clone(),
                    test.relation_reason,
                )
            })
            .collect::<Vec<_>>();
        rows.sort_by(|left, right| left.0.cmp(&right.0));
        let identity = (
            finding.id.clone(),
            finding.canonical_gap.clone(),
            finding.class.clone(),
            finding.related_tests_total(),
            // With the row fields above, the inputs of the shared sentence.
            finding.activation.missing_discriminators.clone(),
            rows,
        );
        Ok((fingerprint, identity))
    }
    for base in [
        direct_and_advisory_packet()?,
        two_direct_packet()?,
        with_concrete_discriminator(direct_and_advisory_packet()?),
    ] {
        let (fingerprint, identity) = projection(&base)?;
        let shuffled = reversed_arrays(&base, &all_fact_arrays())?;
        assert_ne!(shuffled, base);
        let (shuffled_fingerprint, shuffled_identity) = projection(&shuffled)?;
        assert_eq!(shuffled_fingerprint, fingerprint);
        assert_eq!(shuffled_identity, identity);

        // Metadata outside the packet identity: producer version and a
        // provenance range. The finding is unchanged field for field.
        let edited = edited_packet(&base, |packet| {
            packet["producer"]["version"] = "9.9.9-other".into();
            let provenance = packet_array(packet, "provenance")?;
            let relation = provenance
                .iter_mut()
                .find(|fact| fact["provenance_id"] == "prov:relation:1")
                .ok_or("missing relation provenance")?;
            relation["range"]["end_column"] = 99.into();
            Ok(())
        })?;
        assert_ne!(edited, base);
        assert_eq!(projection(&edited)?.0, fingerprint);
        assert_eq!(only_finding(&edited)?, only_finding(&base)?);
    }
    Ok(())
}

/// The matrix findings the output-side invariance test projects: exact
/// return with and without a concrete discriminator, the direct and
/// advisory pair with and without one, two direct rows, and an aligned
/// (exposed) control.
fn miss_matrix_packets() -> Result<Vec<String>, String> {
    Ok(vec![
        EXACT_RETURN_PACKET.to_string(),
        with_concrete_discriminator(EXACT_RETURN_PACKET.to_string()),
        direct_and_advisory_packet()?,
        with_concrete_discriminator(direct_and_advisory_packet()?),
        two_direct_packet()?,
        with_sinks("$amount / 2", Some("$amount / 2")),
    ])
}

/// The packet-backed matrix findings for the output-side invariance test.
pub(crate) fn perl_miss_matrix_findings() -> Result<Vec<crate::domain::Finding>, String> {
    miss_matrix_packets()?
        .iter()
        .map(|packet| only_finding(packet))
        .collect()
}

/// Verdict invariance, producer side. The same packet marked `partial`
/// closes the miss admission gate, so it stands in for the result without
/// the #5498 rule. With every miss cleared, each matrix finding equals that
/// counterfactual field for field: class, stages, confidence, stop reasons,
/// static limit, finding identity, finding-wide discriminators, evidence
/// (suggested test, verify command), and related-test selection, order and
/// totals. `partial` also withholds the strict canonical gap identity, so
/// that one field is taken from the complete packet. If `partial` gains
/// another effect on findings this fails loudly rather than passing
/// vacuously. The consumer side (no projection reads `miss`) is
/// `output::related_test_miss::tests::perl_packet_backed_miss_changes_no_projected_decision`.
#[test]
fn perl_related_test_miss_is_the_only_field_the_rule_writes() -> Result<(), String> {
    let mut explained_rows = 0;
    for packet in miss_matrix_packets()? {
        let finding = only_finding(&packet)?;
        let mut cleared = finding.clone();
        for row in &mut cleared.related_tests {
            explained_rows += usize::from(row.miss.is_some());
            row.miss = None;
        }
        let partial = packet.replace(
            "\"packet_status\": \"complete\"",
            "\"packet_status\": \"partial\"",
        );
        assert_ne!(partial, packet);
        let mut counterfactual = only_finding(&partial)?;
        // Strict gap identity needs a complete packet, so `partial` also
        // withholds it; that one field comes from the complete packet.
        counterfactual.canonical_gap = cleared.canonical_gap.clone();
        assert_eq!(cleared, counterfactual);
    }
    // Not vacuous: five of the six findings carry one explained row.
    assert_eq!(explained_rows, 5);
    Ok(())
}

/// #5564 control 10: a finding-wide discriminator is never turned into a
/// row-owned support record. Perl v1 has no row-owned discriminator fact, so
/// every matrix row keeps `miss_support: None`, including on findings that do
/// carry a finding-wide discriminator.
#[test]
fn perl_v1_never_attaches_row_support_from_a_finding_wide_discriminator() -> Result<(), String> {
    let mut with_discriminator = 0;
    let mut explained_rows = 0;
    for packet in miss_matrix_packets()? {
        let finding = only_finding(&packet)?;
        with_discriminator += usize::from(!finding.activation.missing_discriminators.is_empty());
        for row in &finding.related_tests {
            explained_rows += usize::from(row.miss.is_some());
            assert_eq!(row.miss_support, None, "{}", row.name);
        }
    }
    // Not vacuous: some finding carries a finding-wide discriminator and some
    // row carries a miss.
    assert!(with_discriminator > 0);
    assert!(explained_rows > 0);
    Ok(())
}

#[path = "recommendation_tests.rs"]
mod recommendation_tests;

#[path = "composition_tests.rs"]
mod composition_tests;

/// RIPR-SPEC-0235 rule 17: `isnt` rejects one value, so passing it does not
/// show the changed value is the right one. The producer grades it
/// `strong_exact`; a reading that credits it names a mutant `isnt` still
/// passes. The corpus rows `perl-test2-fee-isnt-zero` and
/// `perl-testmore-clamp-isnt` showed it before the producer pin moved to
/// 07320a4; the edited `perl-0235-*` packets that keep a `strong_exact` `isnt`
/// still exercise it.
#[test]
fn perl_isnt_is_a_smoke_oracle_not_an_exact_one() -> Result<(), String> {
    use crate::domain::ExposureClass;
    let (exact_class, _) = first_finding_misses(EXACT_RETURN_PACKET)?;
    for spelling in [
        "isnt($got, 10, 'discount threshold')",
        "isnt ($got, 10, 'discount threshold')",
        "Test::More::isnt($got, 10, 'discount threshold')",
        "Test2::V0::isnt($got, 10, 'discount threshold')",
        "Test2::V1::isnt($got, 10, 'discount threshold')",
        "  isnt($got, 10)",
    ] {
        let packet = EXACT_RETURN_PACKET.replace("is($got, 10, 'discount threshold')", spelling);
        let findings = findings_from_packet(&packet)?;
        let finding = findings.first().ok_or("expected one finding")?;
        assert_eq!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{spelling}"
        );
    }
    // A producer that grades `isnt` broad gets the same reading, not rule 16's
    // `static_unknown`.
    let broad = EXACT_RETURN_PACKET
        .replace("is($got, 10, 'discount threshold')", "isnt($got, 10)")
        .replace("\"strong_exact\"", "\"weak_broad\"");
    let findings = findings_from_packet(&broad)?;
    let finding = findings.first().ok_or("expected one finding")?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    // Controls: the exact reading of `is` is unchanged, and a name that only
    // starts with `isnt` is not the negative matcher.
    assert_eq!(exact_class, ExposureClass::WeaklyExposed);
    let packet =
        EXACT_RETURN_PACKET.replace("is($got, 10, 'discount threshold')", "isnt_zero($got, 10)");
    let (class, _) = first_finding_misses(&packet)?;
    assert_eq!(class, exact_class);
    Ok(())
}

/// RIPR-SPEC-0235 rule 23 (#7851): equal sink text is not observation of a
/// changed returned-list element. The producer often copies the whole
/// changed expression onto every strong oracle. A literal-list `is_deeply`
/// still aligns; `is(scalar ...)` and a self-comparison do not. Packets
/// below are edited-producer consumer evidence: they start from
/// `EXACT_RETURN_PACKET` and are not upstream fact emission.
fn equal_fact_list_packet(expression: &str) -> Result<String, String> {
    edited_packet(EXACT_RETURN_PACKET, |packet| {
        set_first(
            packet,
            "changes",
            "changed_observable",
            serde_json::json!("$1"),
        )?;
        set_first(packet, "oracles", "observed_sink", serde_json::json!("$1"))?;
        set_first(
            packet,
            "oracles",
            "expression",
            serde_json::json!(expression),
        )?;
        Ok(())
    })
}

fn first_class(packet: &str) -> Result<crate::domain::ExposureClass, String> {
    findings_from_packet(packet)?
        .into_iter()
        .next()
        .map(|finding| finding.class)
        .ok_or_else(|| "expected one finding".to_string())
}

#[test]
fn list_element_equal_fact_does_not_promote_scalar_or_self_comparison() -> Result<(), String> {
    use crate::domain::ExposureClass;
    const LIST: &str = "is_deeply([PathParts::splitpath('d1/d2/d3/file')], ['', 'd1/d2/d3/', 'file'], 'list splits volume, directory, and file')";
    const SCALAR: &str = "is(scalar PathParts::splitpath('d1/d2/d3/file'), 'file', 'scalar context is the basename')";
    const SELF: &str = "is_deeply([PathParts::splitpath('d1/d2/d3/file')], [PathParts::splitpath('d1/d2/d3/file')], 'list self-comparison')";
    const QUALIFIED_SCALAR: &str =
        "Test::More::is(scalar PathParts::splitpath('d1/d2/d3/file'), 'file', 'scalar')";
    const QUALIFIED_SELF: &str = "Test::More::is_deeply([PathParts::splitpath('d1/d2/d3/file')], [PathParts::splitpath('d1/d2/d3/file')], 'self')";
    const IS_SELF: &str = "is(PathParts::splitpath('d1/d2/d3/file'), PathParts::splitpath('d1/d2/d3/file'), 'is self')";

    let list = findings_from_packet(&equal_fact_list_packet(LIST)?)?;
    let list = list.first().ok_or("expected one finding")?;
    assert_eq!(
        list.class,
        ExposureClass::Exposed,
        "independent list is_deeply must keep exact alignment"
    );
    assert!(
        list.evidence
            .iter()
            .any(|e| e.starts_with("perl_already_discriminated:")),
        "independent list is_deeply must emit already-discriminated evidence"
    );

    for (label, expression) in [
        ("scalar is", SCALAR),
        ("qualified scalar is", QUALIFIED_SCALAR),
        ("list self-comparison", SELF),
        ("qualified list self-comparison", QUALIFIED_SELF),
        ("is self-comparison", IS_SELF),
    ] {
        let findings = findings_from_packet(&equal_fact_list_packet(expression)?)?;
        let finding = findings.first().ok_or("expected one finding")?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label} must not promote equal-fact list-element sinks: {expression}"
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|e| e.starts_with("perl_already_discriminated:")),
            "{label} must not emit already-discriminated evidence"
        );
        assert!(
            finding.canonical_gap.is_some()
                || finding
                    .recommended_next_step
                    .as_deref()
                    .is_some_and(|step| !step.is_empty()),
            "{label} must keep advisory guidance"
        );
    }

    // Controls: a plain `is` with independent expected text still aligns,
    // and a name that only starts with `is_deeply` is not the matcher.
    assert_eq!(
        first_class(&equal_fact_list_packet(
            "is($got, 10, 'discount threshold')",
        )?)?,
        ExposureClass::Exposed,
        "plain is($got, 10) keeps exact alignment"
    );
    assert_eq!(
        first_class(&equal_fact_list_packet(
            "is_deeply_ok([PathParts::splitpath('d1/d2/d3/file')], ['', 'd1/d2/d3/', 'file'])",
        )?)?,
        ExposureClass::Exposed,
        "a longer name than is_deeply is not the self-comparison matcher"
    );

    // Producer-rate preservation: perl-idiom-wantarray-exact credits
    // is(scalar ctx_value(), 3) because the equal sink is the scalar arm.
    let wantarray = edited_packet(EXACT_RETURN_PACKET, |packet| {
        set_first(
            packet,
            "changes",
            "changed_observable",
            serde_json::json!("wantarray ? @r : scalar @r"),
        )?;
        set_first(
            packet,
            "oracles",
            "observed_sink",
            serde_json::json!("wantarray ? @r : scalar @r"),
        )?;
        set_first(
            packet,
            "oracles",
            "expression",
            serde_json::json!("is(scalar Toolkit::ctx_value(), 3, 'scalar context counts')"),
        )?;
        Ok(())
    })?;
    assert_eq!(
        first_class(&wantarray)?,
        ExposureClass::Exposed,
        "is(scalar ...) still aligns when the sink names scalar/wantarray"
    );

    // Scalar-return observables are not numbered captures; scalar `is` keeps credit.
    let scalar_return = edited_packet(EXACT_RETURN_PACKET, |packet| {
        set_first(
            packet,
            "changes",
            "changed_observable",
            serde_json::json!("$result"),
        )?;
        set_first(
            packet,
            "oracles",
            "observed_sink",
            serde_json::json!("$result"),
        )?;
        set_first(
            packet,
            "oracles",
            "expression",
            serde_json::json!("is(scalar Foo::value(), 3, 'scalar return counts')"),
        )?;
        Ok(())
    })?;
    assert_eq!(
        first_class(&scalar_return)?,
        ExposureClass::Exposed,
        "scalar is on a scalar-return observable must not be withheld by rule 23"
    );
    Ok(())
}
