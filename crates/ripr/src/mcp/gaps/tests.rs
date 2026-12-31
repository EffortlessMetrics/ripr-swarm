#![cfg(not(ripr_lib_test_skip = "mcp"))]
use super::*;
use std::path::PathBuf;

fn finding() -> Result<Finding, String> {
    test_finding()
}

fn value_fact(line: usize) -> crate::domain::ValueFact {
    crate::domain::ValueFact {
        line,
        text: format!("assert_eq!(f({line}), {line})"),
        value: line.to_string(),
        context: crate::domain::ValueContext::AssertionArgument,
    }
}

/// Audit finding 3: `observed_values` is the producer's dump of literals
/// across the test surface. The projection ranks entries at or just after
/// a related test first, caps the list, and discloses what it dropped;
/// `missing_discriminators` is untouched.
#[test]
fn observed_values_are_ranked_toward_related_tests_capped_and_disclosed() -> Result<(), String> {
    let mut finding = finding()?;
    // The fixture's one related test starts at line 40. Unrelated values
    // come first in producer order; the two related ones come last.
    let mut lines: Vec<usize> = (200..240).collect();
    lines.extend([41, 44]);
    finding.activation.observed_values = lines.iter().copied().map(value_fact).collect();
    let activation = bounded_activation(&finding.activation, &finding.related_tests)?;
    let kept = activation["observed_values"]
        .as_array()
        .ok_or("observed_values lost")?;
    if kept.len() != MAX_OBSERVED_VALUES
        || kept[0]["line"] != 41
        || kept[1]["line"] != 44
        || activation["observed_values_total"] != 42
        || activation["observed_values_omitted"] != 42 - MAX_OBSERVED_VALUES
    {
        return Err(format!(
            "observed values not bounded and ranked: {activation}"
        ));
    }
    // Negative: a short list is unchanged and discloses zero omitted.
    finding.activation.observed_values = vec![value_fact(7)];
    let short = bounded_activation(&finding.activation, &finding.related_tests)?;
    if short["observed_values"].as_array().map(Vec::len) != Some(1)
        || short["observed_values_omitted"] != 0
        || short["missing_discriminators"] != serde_json::json!([])
    {
        return Err(format!("short list must pass through whole: {short}"));
    }
    Ok(())
}

fn related_row(name: &str, line: usize) -> crate::domain::RelatedTest {
    crate::domain::RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/test_slug.py"),
        line,
        oracle: None,
        oracle_kind: crate::domain::OracleKind::Unknown,
        oracle_strength: crate::domain::OracleStrength::Unknown,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

/// A heavily tested Python owner lists every candidate test with several
/// per-test evidence lines; the document keeps the first `MAX_RELATED_TESTS`
/// rows, drops only the per-test lines of omitted rows, and discloses both.
#[test]
fn related_tests_and_their_per_test_evidence_are_capped_and_disclosed() -> Result<(), String> {
    let mut finding = finding()?;
    let total = MAX_RELATED_TESTS + 5;
    finding.related_tests = (0..total)
        .map(|index| related_row(&format!("test_{index}"), 10 + index))
        .collect();
    // A retained and an omitted row share one name (two unittest classes
    // with the same method): that name's lines stay.
    finding.related_tests[total - 1].name = "test_0".to_string();
    finding.related_tests_matched_total = Some(total);
    let mut evidence = vec!["owner: slugify".to_string()];
    for index in 0..total - 1 {
        evidence.push(format!("test_framework: unittest (test_{index})"));
        evidence.push(format!("related_test_relation: direct (test_{index})"));
    }
    evidence.push("test_framework: unittest (test_0)".to_string());
    // Not a per-test line of an omitted row: a parenthesized aside.
    evidence.push("changed default (see test_9 docs)".to_string());
    finding.evidence = evidence;
    let readiness = RepairReadiness::from_finding(&finding, Path::new("/repo"));
    let core = gap_evidence_core(&finding, "gap:test:1", Path::new("/repo"), &readiness)?;
    let rows = core["related_tests"]
        .as_array()
        .ok_or("related_tests lost")?;
    let lines: Vec<&str> = core["evidence"]
        .as_array()
        .ok_or("evidence lost")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    // Omitted rows: test_8..test_11 (test_12 is renamed test_0).
    let omitted_names = total - 1 - MAX_RELATED_TESTS;
    if rows.len() != MAX_RELATED_TESTS
        || rows[0]["name"] != "test_0"
        || core["related_tests_total"] != total
        || core["evidence_omitted"] != 2 * omitted_names
        || lines
            .iter()
            .any(|line| line.ends_with("(test_8)") || line.ends_with("(test_11)"))
        || !lines.contains(&"related_test_relation: direct (test_7)")
        || lines
            .iter()
            .filter(|line| line.ends_with("(test_0)"))
            .count()
            != 3
        || !lines.contains(&"owner: slugify")
        || !lines.contains(&"changed default (see test_9 docs)")
    {
        return Err(format!(
            "related tests/evidence not bounded as specified: {core}"
        ));
    }
    // Negative: a finding within the cap keeps every line and omits none.
    let small = test_finding()?;
    let readiness = RepairReadiness::from_finding(&small, Path::new("/repo"));
    let core = gap_evidence_core(&small, "gap:test:1", Path::new("/repo"), &readiness)?;
    if core["evidence_omitted"] != 0
        || core["evidence"] != serde_json::json!(small.evidence)
        || core["related_tests"].as_array().map(Vec::len) != Some(1)
    {
        return Err(format!("a small finding must pass through whole: {core}"));
    }
    Ok(())
}

#[cfg(feature = "lang-rust")]
#[test]
fn limited_journey_mcp_preserves_shared_guidance_and_refusal() -> Result<(), String> {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or("missing repository root")?;
    let fixture = repository.join("fixtures/rust_transitive_reach_positive");
    let root = fixture.join("input");
    let output = crate::app::check_workspace(crate::app::CheckInput {
        root: root.clone(),
        diff_file: Some(fixture.join("diff.patch")),
        mode: crate::app::Mode::Fast,
        ..Default::default()
    })?;
    assert_eq!(output.findings.len(), 1, "nonempty real producer subject");
    let finding = &output.findings[0];
    assert_eq!(finding.class, crate::domain::ExposureClass::NoStaticPath);
    assert!(matches!(
        finding.static_limit_kind,
        Some(crate::domain::StaticLimitKind::RustIntegrationPublicApiPathUnresolved)
    ));
    let item = GapItem::from_finding(finding, &root)?;
    let expected = crate::output::next_step::reconcile_next_step(finding);
    assert!(
        expected
            .contains("Tests through the public API cannot close this static-analysis limitation")
    );
    assert!(expected.contains("entry `outer` -> owner `inner`"));
    assert_ne!(
        finding.recommended_next_step.as_deref(),
        Some(expected.as_str())
    );
    assert_eq!(item.evidence_core["recommended_next_step"], expected);
    assert_eq!(item.evidence_core["class"], "no_static_path");
    assert_eq!(
        item.evidence_core["source_currentness"],
        serde_json::to_value(finding.source_currentness).map_err(|error| error.to_string())?
    );
    assert_eq!(item.evidence_core["evidence"], json!(finding.evidence));
    assert_eq!(
        item.evidence_core["readiness"]["repair_packet_ready"],
        false
    );

    let mut absent = finding.clone();
    absent.recommended_next_step = None;
    let absent = GapItem::from_finding(&absent, &root)?;
    assert_eq!(absent.evidence_core["recommended_next_step"], Value::Null);

    let mut no_edge = finding.clone();
    no_edge
        .evidence
        .retain(|line| !line.starts_with(crate::domain::LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX));
    let projected = GapItem::from_finding(&no_edge, &root)?;
    assert_eq!(
        projected.evidence_core["recommended_next_step"],
        json!(no_edge.recommended_next_step)
    );

    let mut unrelated = finding.clone();
    unrelated.static_limit_kind =
        Some(crate::domain::StaticLimitKind::RustValuePropagationUnresolved);
    let projected = GapItem::from_finding(&unrelated, &root)?;
    assert_eq!(
        projected.evidence_core["recommended_next_step"],
        json!(unrelated.recommended_next_step)
    );
    Ok(())
}

#[test]
fn related_test_totals_bind_equal_windows_to_distinct_evidence() -> Result<(), String> {
    let mut source = finding()?;
    let row = source.related_tests[0].clone();
    source.related_tests = (0..8)
        .map(|index| {
            let mut row = row.clone();
            row.name = format!("checkout_{index}");
            row.line += index;
            row
        })
        .collect();
    source.related_tests_matched_total = Some(12);
    let twelve = GapItem::from_finding(&source, Path::new("."))?;
    source.related_tests_matched_total = Some(13);
    let thirteen = GapItem::from_finding(&source, Path::new("."))?;
    assert_eq!(twelve.evidence_core["related_tests_total"], 12);
    assert_eq!(thirteen.evidence_core["related_tests_total"], 13);
    assert_eq!(
        twelve.evidence_core["related_tests"],
        thirteen.evidence_core["related_tests"]
    );
    assert_eq!(
        twelve.evidence_core["related_tests"]
            .as_array()
            .map(Vec::len),
        Some(8)
    );
    let mut only_total_changed = twelve.evidence_core.clone();
    only_total_changed["related_tests_total"] = json!(13);
    assert_eq!(only_total_changed, thirteen.evidence_core);
    assert_eq!(twelve.evidence_bytes, thirteen.evidence_bytes);
    assert_ne!(twelve.evidence_sha256, thirteen.evidence_sha256);
    assert_eq!(twelve.repair_readiness, thirteen.repair_readiness);
    assert_eq!(twelve.list_summary, thirteen.list_summary);

    for (total, retained) in [(1, 1), (0, 0)] {
        source.related_tests.truncate(retained);
        source.related_tests_matched_total = Some(total);
        let item = GapItem::from_finding(&source, Path::new("."))?;
        assert_eq!(item.evidence_core["related_tests_total"], json!(total));
        assert_eq!(
            item.evidence_core["related_tests"].as_array().map(Vec::len),
            Some(retained)
        );
    }
    Ok(())
}

#[test]
fn legacy_serialized_findings_project_retained_totals_without_digest_drift() -> Result<(), String> {
    let mut source = finding()?;
    let row = source.related_tests[0].clone();
    source.related_tests = (0..3)
        .map(|index| {
            let mut row = row.clone();
            row.name = format!("checkout_{index}");
            row.line += index;
            row
        })
        .collect();
    source.related_tests_matched_total = Some(3);
    let explicit = GapItem::from_finding(&source, Path::new("."))?;
    let serialized = serde_json::to_value(&source).map_err(|error| error.to_string())?;
    for metadata in [None, Some(Value::Null), Some(json!(0))] {
        let mut legacy = serialized.clone();
        let object = legacy
            .as_object_mut()
            .ok_or("Finding must serialize as an object")?;
        object.remove("related_tests_matched_total");
        if let Some(metadata) = metadata {
            object.insert("related_tests_matched_total".to_string(), metadata);
        }
        let decoded: Finding = serde_json::from_value(legacy).map_err(|error| error.to_string())?;
        assert_eq!(decoded.related_tests.len(), 3);
        let projected = GapItem::from_finding(&decoded, Path::new("."))?;
        assert_eq!(projected.evidence_core["related_tests_total"], 3);
        assert_eq!(projected.evidence_core, explicit.evidence_core);
        assert_eq!(projected.evidence_bytes, explicit.evidence_bytes);
        assert_eq!(projected.evidence_sha256, explicit.evidence_sha256);
        assert_eq!(projected.repair_readiness, explicit.repair_readiness);
    }
    Ok(())
}

/// #5996: a verbatim Windows analysis root must not leak into finding
/// locations. MCP gap locations use the bare spelling (#15645). Check
/// JSON, context and the human header keep their `./` spelling.
///
/// #8743 scope note: the packet here is rendered with the default
/// configuration, and this test claims parity only for fields that are
/// configuration-independent — the location strings above. `severity`
/// is config-resolved on the packet since 1.1, so the production MCP
/// route (which renders with the session's repo config) may legitimately
/// carry a different `severity` value under a user override; full-packet
/// parity is only claimed when the effective configurations match.
#[test]
fn finding_location_keeps_each_surface_spelling_under_default_config() -> Result<(), String> {
    // check-local-context forbids drive-letter path literals; assemble
    // the verbatim root from parts (the `//?/` text lives in the owner's
    // own unit tests).
    let drive = "F:";
    let backslash = '\\';
    let root = PathBuf::from(format!(
        "{backslash}{backslash}?{backslash}{drive}{backslash}repo"
    ));
    let mut finding = finding()?;
    finding.probe.location =
        crate::domain::SourceLocation::new(root.join("src").join("main.rs"), 4, 1);
    // Check/context/human keep the shared `./` spelling (#5996); the MCP
    // item serves the same location without that prefix.
    let expected = "./src/main.rs";
    let served = "src/main.rs";

    let item = GapItem::from_finding(&finding, &root)?;
    if item.file != served {
        return Err(format!(
            "MCP diagnostic budget key must keep the shared spelling: {}",
            item.file
        ));
    }
    let location_file = item
        .evidence_core
        .get("location")
        .and_then(|location| location.get("file"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            format!(
                "gap evidence must carry a location file: {}",
                item.evidence_core
            )
        })?;
    if location_file != served {
        return Err(format!(
            "MCP gap location file must be workspace-relative: {location_file}"
        ));
    }

    let output = crate::app::CheckOutput {
        value_origins: Default::default(),
        schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
        harness_projections: Vec::new(),
        tool: "ripr".to_string(),
        mode: crate::app::Mode::Draft,
        root: root.clone(),
        base: None,
        analysis_outcome: None,
        summary: crate::domain::Summary::default(),
        findings: vec![finding.clone()],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };
    let check_json: Value = serde_json::from_str(&crate::output::json::render(&output))
        .map_err(|error| format!("parse check JSON: {error}"))?;
    if check_json
        .pointer("/findings/0/probe/file")
        .and_then(Value::as_str)
        != Some(expected)
    {
        return Err(format!("check JSON probe.file must match: {check_json}"));
    }

    let packet: Value = serde_json::from_str(&crate::output::json::render_context_packet(
        &finding,
        5,
        &crate::config::RiprConfig::default(),
        &root,
    ))
    .map_err(|error| format!("parse context packet: {error}"))?;
    if packet.pointer("/probe/file").and_then(Value::as_str) != Some(expected) {
        return Err(format!("context packet probe.file must match: {packet}"));
    }

    let header = crate::output::human::render_finding_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        &root,
        crate::output::human::JsonPointerWording::CheckFlag,
    );
    if !header
        .lines()
        .next()
        .is_some_and(|line| line.contains(expected))
    {
        return Err(format!(
            "human header must carry the same location: {header}"
        ));
    }
    Ok(())
}

#[test]
fn evidence_identity_serializes_once_and_matches_encoded_bytes() -> Result<(), String> {
    struct Observed<'a> {
        value: &'a Value,
        calls: std::cell::Cell<usize>,
    }

    impl serde::Serialize for Observed<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            self.calls.set(self.calls.get() + 1);
            serde::Serialize::serialize(self.value, serializer)
        }
    }

    let item = GapItem::from_finding(&finding()?, Path::new("."))?;
    let values = [
        Value::Null,
        json!({}),
        json!([]),
        json!({
            "escaped": "quote: \" backslash: \\ newline: \n",
            "unicode": "é e\u{301} 😀",
            "nested": [true, false, 42, -17, 0.125, null, {"empty": ""}],
            "large": "x".repeat(65_536),
        }),
        item.evidence_core,
    ];
    for value in values {
        let bytes = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
        let observed = Observed {
            value: &value,
            calls: std::cell::Cell::new(0),
        };
        let (length, digest) = serialized_evidence_identity(&observed)?;
        assert_eq!(observed.calls.get(), 1, "evidence must serialize only once");
        assert_eq!(length, bytes.len());
        assert_eq!(digest, format!("{:x}", Sha256::digest(&bytes)));
    }
    Ok(())
}

#[test]
fn evidence_identity_preserves_the_first_serialization_error_context() {
    struct Refused;

    impl serde::Serialize for Refused {
        fn serialize<S: serde::Serializer>(&self, _serializer: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom(
                "injected evidence encoding failure",
            ))
        }
    }

    assert_eq!(
        serialized_evidence_identity(&Refused),
        Err("serialize gap item: injected evidence encoding failure".to_string())
    );
}

#[test]
fn gap_projection_preserves_evidence_length_and_digest() -> Result<(), String> {
    let mut finding = finding()?;
    finding.recommended_next_step = Some("assert \"é😀\"\nwith a \\ escape".to_string());
    let item = GapItem::from_finding(&finding, Path::new("."))?;
    let bytes = serde_json::to_vec(&item.evidence_core).map_err(|error| error.to_string())?;
    assert_eq!(item.evidence_bytes, bytes.len());
    assert_eq!(item.evidence_sha256, format!("{:x}", Sha256::digest(bytes)));
    Ok(())
}

#[test]
fn canonical_id_prefers_the_producer_gap_identity() -> Result<(), String> {
    let item = GapItem::from_finding(&finding()?, Path::new("."))?;
    if item.canonical_id != "gap:test:1" || item.finding_id != "finding:test:1" {
        return Err(format!(
            "canonical identity must prefer the producer gap id: {item:?}",
            item = (item.canonical_id.clone(), item.finding_id.clone())
        ));
    }
    if item.list_summary.pointer("/class").and_then(Value::as_str) != Some("weakly_exposed") {
        return Err(format!(
            "unexpected class wire token: {}",
            item.list_summary
        ));
    }
    if item.file != "src/lib.rs"
        || item.list_summary.pointer("/line").and_then(Value::as_u64) != Some(12)
    {
        return Err(format!(
            "location projection drifted: {}:{}",
            item.file, item.list_summary
        ));
    }
    Ok(())
}

#[test]
fn fallback_identity_uses_the_finding_id() -> Result<(), String> {
    let mut finding = finding()?;
    finding.canonical_gap = None;
    let item = GapItem::from_finding(&finding, Path::new("."))?;
    if item.canonical_id != "finding:test:1" {
        return Err(format!(
            "without a canonical gap the finding id must be the item identity: {}",
            item.canonical_id
        ));
    }
    Ok(())
}

#[test]
fn eligibility_follows_the_producer_actionability_predicate() -> Result<(), String> {
    use crate::lsp::diagnostic_budget::DiagnosticBudgetEligibility;
    let actionable = budget_items(&[GapItem::from_finding(&finding()?, Path::new("."))?]);
    let Some(actionable_item) = actionable.first() else {
        return Err("budget items must not be empty".to_string());
    };
    if actionable_item.eligibility != DiagnosticBudgetEligibility::Actionable {
        return Err("candidate-current findings must stay actionable".to_string());
    }
    let mut base_deleted = finding()?;
    base_deleted.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let filtered = budget_items(&[GapItem::from_finding(&base_deleted, Path::new("."))?]);
    let Some(filtered_item) = filtered.first() else {
        return Err("budget items must not be empty".to_string());
    };
    if filtered_item.eligibility != DiagnosticBudgetEligibility::ProfileFiltered {
        return Err(
            "non-candidate-current findings must map to the producer's filtered state".to_string(),
        );
    }
    Ok(())
}

/// #15335: the gap document carries the old-file line of a finding on
/// removed code beside the unchanged current-file location, and omits
/// the key when the producer named none.
#[test]
fn evidence_core_carries_the_old_line_of_a_finding_on_removed_code() -> Result<(), String> {
    let mut removed = finding()?;
    removed.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let line = removed.probe.location.line;
    let without = GapItem::from_finding(&removed, Path::new("."))?;
    if without.evidence_core.get("base_line").is_some() {
        return Err(format!("base_line invented: {}", without.evidence_core));
    }
    removed.base_line = Some(line + 11);
    let with = GapItem::from_finding(&removed, Path::new("."))?;
    if with.evidence_core["base_line"] != serde_json::json!(line + 11)
        || with.evidence_core["location"]["line"] != serde_json::json!(line)
        || with.evidence_core["source_currentness"] != "base_deleted"
    {
        return Err(format!("old line not carried: {}", with.evidence_core));
    }
    if with.evidence_core.get("base_file").is_some() {
        return Err(format!("base_file invented: {}", with.evidence_core));
    }
    // #18014: a renamed file's old path travels with the old line.
    removed.base_file = Some("src/old.rs".into());
    let renamed = GapItem::from_finding(&removed, Path::new("."))?;
    if renamed.evidence_core["base_file"] != "src/old.rs" {
        return Err(format!("old path not carried: {}", renamed.evidence_core));
    }
    Ok(())
}

#[test]
fn evidence_document_reports_producer_repair_readiness() -> Result<(), String> {
    let item = GapItem::from_finding(&finding()?, Path::new("."))?;
    let document = item.document("snapshot:sha256:abc");
    let readiness = document
        .pointer("/item/readiness/repair_packet_ready")
        .ok_or_else(|| "gap document lost its readiness block".to_string())?;
    if readiness != &serde_json::json!(true) {
        return Err(format!(
            "the fully established fixture finding must project repair readiness: {document}"
        ));
    }
    let reason = document
        .pointer("/item/readiness/reason")
        .and_then(Value::as_str)
        .ok_or_else(|| "readiness needs its evaluation reason".to_string())?;
    if reason.is_empty() {
        return Err("readiness reason must not be empty".to_string());
    }
    // Internal slice provenance (`prepared_by`, `evaluation_basis`) stays
    // out of the MCP-facing document: it names the producing repair
    // slice, not a fact about the gap, and no documented MCP consumer
    // reads it.
    if document.pointer("/item/readiness/prepared_by").is_some()
        || document
            .pointer("/item/readiness/evaluation_basis")
            .is_some()
        || document
            .pointer("/item/repair_boundary/prepared_by")
            .is_some()
    {
        return Err(
            "internal provenance fields must not leak into the MCP gap document".to_string(),
        );
    }
    if document.pointer("/item/repair_boundary/allowed_edit_surface")
        != Some(&serde_json::json!("none_declared"))
    {
        return Err("gap evidence must not invent an allowed edit surface".to_string());
    }
    if document.pointer("/item/links/repair_attempt") != Some(&Value::Null) {
        return Err("the repair-attempt link must stay an explicit null".to_string());
    }
    let snapshot_link = document
        .pointer("/item/links/snapshot")
        .and_then(Value::as_str)
        .ok_or_else(|| "gap document lost its snapshot link".to_string())?;
    if snapshot_link != "ripr://snapshot/snapshot:sha256:abc" {
        return Err(format!("snapshot link drifted: {snapshot_link}"));
    }
    Ok(())
}

#[test]
fn readiness_stays_fail_closed_on_missing_producer_facts() -> Result<(), String> {
    let mut no_discriminator = finding()?;
    no_discriminator.canonical_gap = None;
    let item = GapItem::from_finding(&no_discriminator, Path::new("."))?;
    if item.repair_readiness.ready
        || item.repair_readiness.ineligibility != Some("discriminator_not_populated_for_language")
    {
        return Err(format!(
            "a finding without a canonical gap must refuse repair as an unpopulated language producer fact: {:?}",
            item.repair_readiness.ineligibility
        ));
    }

    let mut named_missing = finding()?;
    named_missing
        .activation
        .missing_discriminators
        .push(crate::domain::MissingDiscriminatorFact {
            value: "total == 10000".to_string(),
            reason: "boundary not asserted".to_string(),
            flow_sink: None,
            shape: crate::domain::DiscriminatorShape::Boundary,
            drafted_boundary: None,
        });
    // #8717: on a weakly exposed finding the named value is the repair
    // target, so the discriminator gate passes and the finding is ready.
    let item = GapItem::from_finding(&named_missing, Path::new("."))?;
    if !item.repair_readiness.ready || item.repair_readiness.ineligibility.is_some() {
        return Err(format!(
            "a weak finding with a named missing discriminator is the repair target: {:?}",
            item.repair_readiness.ineligibility
        ));
    }
    // Discriminating negative: the same named value on any non-weak class
    // keeps the typed refusal.
    for class in [
        crate::domain::ExposureClass::ReachableUnrevealed,
        crate::domain::ExposureClass::NoStaticPath,
        crate::domain::ExposureClass::InfectionUnknown,
        crate::domain::ExposureClass::PropagationUnknown,
        crate::domain::ExposureClass::StaticUnknown,
        crate::domain::ExposureClass::Exposed,
    ] {
        let mut other = named_missing.clone();
        other.class = class.clone();
        let item = GapItem::from_finding(&other, Path::new("."))?;
        if item.repair_readiness.ready
            || item.repair_readiness.ineligibility != Some("missing_discriminator")
        {
            return Err(format!(
                "a named missing discriminator on {class:?} must stay the typed refusal: {:?}",
                item.repair_readiness.ineligibility
            ));
        }
    }
    // A weak finding whose canonical gap is absent stays refused even
    // with a named missing discriminator.
    let mut ungapped = named_missing.clone();
    ungapped.canonical_gap = None;
    let item = GapItem::from_finding(&ungapped, Path::new("."))?;
    if item.repair_readiness.ready
        || item.repair_readiness.ineligibility != Some("discriminator_not_populated_for_language")
    {
        return Err(format!(
            "a named missing discriminator cannot substitute for a populated gap: {:?}",
            item.repair_readiness.ineligibility
        ));
    }
    // The fix-site gate still applies to the weak repair target.
    let mut no_site = named_missing.clone();
    no_site.related_tests.clear();
    let item = GapItem::from_finding(&no_site, Path::new("."))?;
    if item.repair_readiness.ready
        || item.repair_readiness.ineligibility != Some("fix_site_not_established")
    {
        return Err(format!(
            "a weak finding without a fix site must stay refused: {:?}",
            item.repair_readiness.ineligibility
        ));
    }

    let mut base_deleted = finding()?;
    base_deleted.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let item = GapItem::from_finding(&base_deleted, Path::new("."))?;
    if item.repair_readiness.ready
        || item.repair_readiness.ineligibility != Some("not_candidate_actionable")
    {
        return Err(format!(
            "base-side evidence must not be repair-ready: {:?}",
            item.repair_readiness.ineligibility
        ));
    }

    let mut weak_grip = finding()?;
    for test in &mut weak_grip.related_tests {
        test.oracle_strength = crate::domain::OracleStrength::Weak;
    }
    let item = GapItem::from_finding(&weak_grip, Path::new("."))?;
    if item.repair_readiness.ready
        || item.repair_readiness.ineligibility != Some("fix_site_not_established")
    {
        return Err(format!(
            "a finding without a strong directly-related test must not be repair-ready: {:?}",
            item.repair_readiness.ineligibility
        ));
    }
    Ok(())
}

/// A weakly exposed finding that names its missing discriminator is
/// repaired by extending the weak test that already reaches the changed
/// behavior, so that test is the fix site; requiring a strong one would
/// make the repair target contradict its own gate. Every other fix-site
/// condition stays fail-closed.
#[test]
fn weak_named_discriminator_finding_takes_its_weak_test_as_fix_site() -> Result<(), String> {
    let mut weak = finding()?;
    weak.activation
        .missing_discriminators
        .push(crate::domain::MissingDiscriminatorFact {
            value: "total == 10000".to_string(),
            reason: "boundary not asserted".to_string(),
            flow_sink: None,
            shape: crate::domain::DiscriminatorShape::Boundary,
            drafted_boundary: None,
        });
    for test in &mut weak.related_tests {
        test.oracle_strength = crate::domain::OracleStrength::Weak;
        test.oracle_kind = crate::domain::OracleKind::RelationalCheck;
    }
    let item = GapItem::from_finding(&weak, Path::new("."))?;
    let readiness = &item.repair_readiness;
    let site = readiness
        .fix_site
        .as_ref()
        .ok_or("a weak repair target must carry its fix site")?;
    if !readiness.ready
        || readiness.ineligibility.is_some()
        || site.file != "tests/checkout.rs"
        || site.oracle_strength != "weak"
    {
        return Err(format!("weak repair target is not ready: {readiness:?}"));
    }
    let ids = [
        crate::domain::OracleStrength::Medium,
        crate::domain::OracleStrength::Smoke,
    ];
    for strength in ids {
        let mut other = weak.clone();
        other.related_tests[0].oracle_strength = strength;
        if !GapItem::from_finding(&other, Path::new("."))?
            .repair_readiness
            .ready
        {
            return Err("a reaching test of any graded strength is the repair target".into());
        }
    }
    // Discriminating negatives: an ungraded oracle, a weaker relation, a
    // non-test-surface site, or no named discriminator all stay refused.
    for strength in [
        crate::domain::OracleStrength::None,
        crate::domain::OracleStrength::Unknown,
    ] {
        let mut other = weak.clone();
        other.related_tests[0].oracle_strength = strength;
        let item = GapItem::from_finding(&other, Path::new("."))?;
        if item.repair_readiness.ready
            || item.repair_readiness.ineligibility != Some("fix_site_not_established")
        {
            return Err("an ungraded oracle cannot be the repair target".into());
        }
    }
    let mut indirect = weak.clone();
    indirect.related_tests[0].relation_confidence = Some(crate::domain::RelationConfidence::Medium);
    if GapItem::from_finding(&indirect, Path::new("."))?
        .repair_readiness
        .ready
    {
        return Err("a non-high-confidence relation cannot be the repair target".into());
    }
    let mut off_surface = weak.clone();
    off_surface.related_tests[0].file = std::path::PathBuf::from("src/checkout.rs");
    let item = GapItem::from_finding(&off_surface, Path::new("."))?;
    if item.repair_readiness.ready
        || item.repair_readiness.ineligibility != Some("fix_site_not_test_surface")
    {
        return Err("a weak site off the test surface stays refused".into());
    }
    let mut unnamed = weak.clone();
    unnamed.activation.missing_discriminators.clear();
    let item = GapItem::from_finding(&unnamed, Path::new("."))?;
    if item.repair_readiness.ready
        || item.repair_readiness.ineligibility != Some("fix_site_not_established")
    {
        return Err("a weak test without a named discriminator stays refused".into());
    }
    Ok(())
}

/// With several qualifying weak tests the fix site is the one the shared
/// repair gate recommends (`ripr repair`'s "test to extend"), never the
/// first match; a recommendation outside the item's tests fails closed.
#[test]
fn fix_site_is_the_shared_gates_recommended_test_among_several() -> Result<(), String> {
    let mut weak = finding()?;
    weak.activation
        .missing_discriminators
        .push(crate::domain::MissingDiscriminatorFact {
            value: "total == 10000".to_string(),
            reason: "boundary not asserted".to_string(),
            flow_sink: None,
            shape: crate::domain::DiscriminatorShape::Boundary,
            drafted_boundary: None,
        });
    let mut second = weak.related_tests[0].clone();
    second.name = "second".to_string();
    second.file = std::path::PathBuf::from("tests/second.rs");
    weak.related_tests.push(second);
    for test in &mut weak.related_tests {
        test.oracle_strength = crate::domain::OracleStrength::Weak;
    }
    let root = Path::new(".");
    let site_for = |recommended: Option<&str>| {
        let verdict = recommended.map(|file| SeamVerdict::AdmittedExisting {
            file: file.to_string(),
        });
        RepairReadiness::from_finding(&weak, root)
            .with_seam_verdict(verdict.as_ref())
            .with_recommended_target(&weak, root, verdict.as_ref())
    };
    let first_match = site_for(None);
    if first_match.fix_site.as_ref().map(|site| site.file.as_str()) != Some("tests/checkout.rs") {
        return Err(format!(
            "no recommendation keeps first match: {first_match:?}"
        ));
    }
    let pinned = site_for(Some("tests/second.rs"));
    if !pinned.ready
        || pinned.fix_site.as_ref().map(|site| site.file.as_str()) != Some("tests/second.rs")
    {
        return Err(format!("recommended test must be the fix site: {pinned:?}"));
    }
    let elsewhere = site_for(Some("tests/other.rs"));
    if elsewhere.ready
        || elsewhere.fix_site.is_some()
        || elsewhere.ineligibility != Some("fix_site_not_established")
        || !elsewhere.detail().contains("tests/other.rs")
    {
        return Err(format!(
            "unrelated recommendation must refuse: {elsewhere:?}"
        ));
    }
    // A strong candidate outranks a weak one when nothing is recommended.
    let mut mixed = weak.clone();
    mixed.related_tests[1].oracle_strength = crate::domain::OracleStrength::Strong;
    let ranked = RepairReadiness::from_finding(&mixed, root);
    if ranked.fix_site.as_ref().map(|site| site.file.as_str()) != Some("tests/second.rs") {
        return Err(format!("strongest candidate must lead: {ranked:?}"));
    }
    // The pinned candidate must itself be on a test surface: a ready
    // first candidate cannot launder an off-surface recommendation.
    let mut off_surface = weak.clone();
    let mut off = off_surface.related_tests[0].clone();
    off.name = "off".to_string();
    off.file = std::path::PathBuf::from("src/off.rs");
    off_surface.related_tests.push(off);
    let verdict = SeamVerdict::AdmittedExisting {
        file: "src/off.rs".to_string(),
    };
    let launder = RepairReadiness::from_finding(&off_surface, root)
        .with_seam_verdict(Some(&verdict))
        .with_recommended_target(&off_surface, root, Some(&verdict));
    if launder.ready || launder.ineligibility != Some("fix_site_not_test_surface") {
        return Err(format!(
            "off-surface recommendation must refuse: {launder:?}"
        ));
    }
    Ok(())
}

fn not_test_surface_readiness(file: &str) -> RepairReadiness {
    let mut readiness = ready_readiness();
    readiness.ready = false;
    readiness.ineligibility = Some("fix_site_not_test_surface");
    if let Some(site) = readiness.fix_site.as_mut() {
        site.file = file.to_string();
    }
    readiness
}

/// #5516: only the exact inline module the shared validator admitted can
/// lift `fix_site_not_test_surface`; a different file, a plain admission
/// or no verdict keeps the refusal, and a refusal still wins.
#[test]
fn inline_admission_lifts_only_the_matching_non_surface_fix_site() -> Result<(), String> {
    let inline = SeamVerdict::AdmittedInline {
        file: "src/lib.rs".to_string(),
        module: "tests".to_string(),
    };
    let lifted = not_test_surface_readiness("src/lib.rs").with_seam_verdict(Some(&inline));
    let site = lifted
        .fix_site
        .as_ref()
        .ok_or("lifted readiness lost its fix site")?;
    if !lifted.ready
        || lifted.ineligibility.is_some()
        || site.inline_test_module.as_deref() != Some("tests")
        || !lifted.reason().contains("governed inline")
        || lifted.reason().contains("on a test surface")
    {
        return Err(format!(
            "matching inline admission did not lift: {lifted:?}"
        ));
    }
    let other_file = not_test_surface_readiness("src/other.rs");
    for (name, readiness, verdict) in [
        ("different file", other_file.clone(), Some(&inline)),
        (
            "plain admission",
            other_file.clone(),
            Some(&SeamVerdict::Admitted),
        ),
        ("no verdict", other_file.clone(), None),
    ] {
        let kept = readiness.clone().with_seam_verdict(verdict);
        if kept != readiness {
            return Err(format!("{name} must keep the refusal: {kept:?}"));
        }
    }
    // A test-surface site is never rewritten by an inline verdict.
    let surface = ready_readiness().with_seam_verdict(Some(&inline));
    if surface != ready_readiness() {
        return Err(format!("test-surface readiness changed: {surface:?}"));
    }
    Ok(())
}

fn ready_readiness() -> RepairReadiness {
    RepairReadiness {
        ready: true,
        fix_site: Some(RepairFixSite {
            test_name: "a".to_string(),
            file: "tests/t.rs".to_string(),
            line: 2,
            oracle: Some("assert_eq!(f(), 1);".to_string()),
            oracle_kind: "exact_value",
            oracle_strength: "strong",
            inline_test_module: None,
            new_test_kind: None,
        }),
        ineligibility: None,
        seam_detail: None,
        held_file: None,
        proposed_new_test: None,
    }
}

/// #8717: the shared seam validator's refusal is a conjunct of
/// readiness. A finding-ready item it refuses is not ready, drops its fix
/// site, and keeps the validator's own typed code and explanation; an
/// admitted or unevaluated verdict changes nothing, and a finding-level
/// refusal stays the first failing gate.
#[test]
fn seam_verdict_is_a_conjunct_of_repair_readiness() -> Result<(), String> {
    let refused = SeamVerdict::Refused {
        code: crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED,
        detail: "the shared repair gate refuses: already grip".to_string(),
    };
    let blocked = ready_readiness().with_seam_verdict(Some(&refused));
    if blocked.ready
        || blocked.fix_site.is_some()
        || blocked.ineligibility != Some("seam_already_gripped")
        || !blocked.detail().contains("already grip")
    {
        return Err(format!("refused verdict must block readiness: {blocked:?}"));
    }
    let proposed =
        SeamVerdict::AdmittedProposed(crate::analysis::new_test_target::SelectedProposal {
            kind: crate::analysis::new_test_target::NewTestKind::Integration,
            file: "tests/new.rs".to_string(),
            module: None,
        });
    // The proposal disclosure never changes the admission decision: the
    // proposed verdict keeps readiness exactly as `Admitted` does.
    let admitted_same = ready_readiness().with_seam_verdict(Some(&SeamVerdict::Admitted));
    let proposed_same = ready_readiness().with_seam_verdict(Some(&proposed));
    if (
        admitted_same.ready,
        admitted_same.ineligibility,
        admitted_same.fix_site.is_some(),
    ) != (
        proposed_same.ready,
        proposed_same.ineligibility,
        proposed_same.fix_site.is_some(),
    ) {
        return Err("a proposed verdict must decide readiness exactly like Admitted".to_string());
    }
    let disclosed = ready_readiness().with_selected_proposal(Some(&proposed));
    let undisclosed = ready_readiness().with_selected_proposal(Some(&SeamVerdict::Admitted));
    if disclosed.proposed_new_test.is_none() || undisclosed.proposed_new_test.is_some() {
        return Err("only a proposed verdict discloses the proposal".to_string());
    }
    // The proposal-only case (#13538): no existing fix site is the finding
    // gate's refusal, and the shared verdict's proposal is the fix site, so
    // the item is ready and names the proposal file as its edit target.
    let mut proposal_only = ready_readiness();
    proposal_only.ready = false;
    proposal_only.fix_site = None;
    proposal_only.ineligibility = Some("fix_site_not_established");
    let promoted = proposal_only
        .clone()
        .with_selected_proposal(Some(&proposed));
    if promoted.proposed_new_test.is_none()
        || !promoted.ready
        || promoted.ineligibility.is_some()
        || promoted.fix_site.as_ref().map(|site| site.file.as_str()) != Some("tests/new.rs")
        || promoted
            .fix_site
            .as_ref()
            .and_then(|site| site.new_test_kind)
            != Some("integration")
    {
        return Err(format!(
            "a proposal-only item is ready on the proposal file: {promoted:?}"
        ));
    }
    // Fail-closed: a proposal that cannot take a fix-site shape (an
    // off-test-surface integration file, or an inline proposal naming no
    // module) is disclosed but never lifts the hold.
    for bad in [
        crate::analysis::new_test_target::SelectedProposal {
            kind: crate::analysis::new_test_target::NewTestKind::Integration,
            file: "src/lib.rs".to_string(),
            module: None,
        },
        crate::analysis::new_test_target::SelectedProposal {
            kind: crate::analysis::new_test_target::NewTestKind::InlineUnit,
            file: "src/lib.rs".to_string(),
            module: None,
        },
    ] {
        let held = proposal_only
            .clone()
            .with_selected_proposal(Some(&SeamVerdict::AdmittedProposed(bad)));
        if held.ready || held.ineligibility != Some("fix_site_not_established") {
            return Err(format!("an unshapeable proposal must stay held: {held:?}"));
        }
    }
    // Path-shape defense in depth (shared preflight helpers).
    for bad_file in [
        "../x/tests/a.rs",
        "/abs/tests/a.rs",
        "tests/sub/dir/a.rs",
        "tests/.rs",
        "tests/a.txt",
    ] {
        let bad = crate::analysis::new_test_target::SelectedProposal {
            kind: crate::analysis::new_test_target::NewTestKind::Integration,
            file: bad_file.to_string(),
            module: None,
        };
        if RepairFixSite::from_proposal(&bad).is_some() {
            return Err(format!("`{bad_file}` must not take a fix-site shape"));
        }
    }
    // A READY item whose proposal cannot take a fix-site shape must be
    // held, never keep the stale existing-test fix site.
    for bad in [
        crate::analysis::new_test_target::SelectedProposal {
            kind: crate::analysis::new_test_target::NewTestKind::Integration,
            file: "src/lib.rs".to_string(),
            module: None,
        },
        crate::analysis::new_test_target::SelectedProposal {
            kind: crate::analysis::new_test_target::NewTestKind::InlineUnit,
            file: "src/lib.rs".to_string(),
            module: None,
        },
    ] {
        let held =
            ready_readiness().with_selected_proposal(Some(&SeamVerdict::AdmittedProposed(bad)));
        if held.ready
            || held.fix_site.is_some()
            || held.ineligibility != Some("fix_site_not_established")
            || held.seam_detail.is_none()
        {
            return Err(format!("a ready unshapeable proposal must hold: {held:?}"));
        }
    }
    // A ready item with an existing fix site takes the proposal fix site.
    let swapped = ready_readiness().with_selected_proposal(Some(&proposed));
    if !swapped.ready
        || swapped.fix_site.as_ref().map(|site| site.file.as_str()) != Some("tests/new.rs")
        || swapped
            .fix_site
            .as_ref()
            .and_then(|site| site.new_test_kind)
            != Some("integration")
    {
        return Err(format!("the ready existing site must swap: {swapped:?}"));
    }
    // fix_site_not_test_surface lifts on a shapeable proposal.
    let mut off_surface = ready_readiness();
    off_surface.ready = false;
    off_surface.ineligibility = Some("fix_site_not_test_surface");
    let lifted = off_surface.with_selected_proposal(Some(&proposed));
    if !lifted.ready || lifted.ineligibility.is_some() {
        return Err(format!("not_test_surface must lift: {lifted:?}"));
    }
    // An inline proposal naming its module lifts, confined to that module.
    let inline =
        SeamVerdict::AdmittedProposed(crate::analysis::new_test_target::SelectedProposal {
            kind: crate::analysis::new_test_target::NewTestKind::InlineUnit,
            file: "src/lib.rs".to_string(),
            module: Some("tests".to_string()),
        });
    let inline_lifted = proposal_only.clone().with_selected_proposal(Some(&inline));
    let inline_site = inline_lifted.fix_site.as_ref();
    if !inline_lifted.ready
        || inline_site.map(|site| site.file.as_str()) != Some("src/lib.rs")
        || inline_site.and_then(|site| site.inline_test_module.as_deref()) != Some("tests")
        || inline_site.and_then(|site| site.new_test_kind) != Some("inline_unit")
    {
        return Err(format!("an inline proposal must lift: {inline_lifted:?}"));
    }
    // No verdict, or an Admitted verdict, never lifts the hold.
    for verdict in [None, Some(&SeamVerdict::Admitted)] {
        let held = proposal_only.clone().with_selected_proposal(verdict);
        if held.ready || held.ineligibility != Some("fix_site_not_established") {
            return Err(format!("no proposal verdict must stay held: {held:?}"));
        }
    }
    // Negative: an item held by any other gate, or a refused verdict, names
    // no proposal.
    for gate in [
        "not_candidate_actionable",
        "missing_discriminator",
        "static_limitation",
    ] {
        let mut not_ready = ready_readiness();
        not_ready.ready = false;
        not_ready.ineligibility = Some(gate);
        if not_ready
            .with_selected_proposal(Some(&proposed))
            .proposed_new_test
            .is_some()
        {
            return Err(format!(
                "an item held by `{gate}` must not disclose a proposal"
            ));
        }
    }
    let refused_here = SeamVerdict::Refused {
        code: crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED,
        detail: "refused".to_string(),
    };
    if ready_readiness()
        .with_selected_proposal(Some(&refused_here))
        .proposed_new_test
        .is_some()
    {
        return Err("a refused verdict must not disclose a proposal".to_string());
    }
    // The wire shape: snake_case kind, no null module.
    let wire = proposed_new_test_json(&crate::analysis::new_test_target::SelectedProposal {
        kind: crate::analysis::new_test_target::NewTestKind::Integration,
        file: "tests/new.rs".to_string(),
        module: None,
    });
    if wire
        != json!({"kind": "integration", "file": "tests/new.rs", "summary": "add a new integration test file `tests/new.rs`"})
    {
        return Err(format!("unexpected proposed_new_test shape: {wire}"));
    }
    let inline_wire = proposed_new_test_json(&crate::analysis::new_test_target::SelectedProposal {
        kind: crate::analysis::new_test_target::NewTestKind::InlineUnit,
        file: "src/lib.rs".to_string(),
        module: Some("tests".to_string()),
    });
    if inline_wire["kind"] != "inline_unit" || inline_wire["module"] != "tests" {
        return Err(format!("unexpected inline shape: {inline_wire}"));
    }
    for verdict in [Some(&SeamVerdict::Admitted), Some(&proposed), None] {
        let kept = ready_readiness().with_seam_verdict(verdict);
        if !kept.ready || kept.ineligibility.is_some() || kept.fix_site.is_none() {
            return Err(format!("admitted/unevaluated must keep ready: {kept:?}"));
        }
    }
    let finding_level = RepairReadiness {
        ready: false,
        fix_site: None,
        ineligibility: Some("missing_discriminator"),
        seam_detail: None,
        held_file: None,
        proposed_new_test: None,
    }
    .with_seam_verdict(Some(&refused));
    // #10718: the shared validator is the one authority for the cause, so
    // its refusal outranks the producer-side gate; the same item must not
    // read `missing_discriminator` here and "already gripped" in
    // `ripr repair`.
    if finding_level.ineligibility != Some("seam_already_gripped")
        || finding_level.seam_detail.is_none()
    {
        return Err(format!(
            "the shared validator's refusal must outrank the finding gate: {finding_level:?}"
        ));
    }
    // The saved-worktree withheld verdict is a snapshot-level fact, not a
    // seam decision, so a finding-level gate stays first there (#7357).
    let withheld = SeamVerdict::Refused {
        code: crate::mcp::repair_admission::SEAM_WORKTREE_SOURCE,
        detail: "withheld".to_string(),
    };
    let worktree = RepairReadiness {
        ready: false,
        fix_site: None,
        ineligibility: Some("missing_discriminator"),
        seam_detail: None,
        held_file: None,
        proposed_new_test: None,
    }
    .with_seam_verdict(Some(&withheld));
    if worktree.ineligibility != Some("missing_discriminator") || worktree.seam_detail.is_some() {
        return Err(format!(
            "a worktree withhold must not outrank a finding gate: {worktree:?}"
        ));
    }
    Ok(())
}

/// The evaluated-admission default is fail-closed: a finding the shared
/// validator did not cover is refused, never admitted.
#[test]
fn evaluated_admission_refuses_an_uncovered_finding() -> Result<(), String> {
    let evaluated = SeamAdmission::evaluate(
        &[],
        &[],
        crate::app::agent_brief::AgentBriefPolicy::from_config(
            &crate::config::RiprConfig::default(),
        ),
        &crate::mcp::repair_admission::InventoryCompleteness::Complete,
        Path::new("."),
    );
    match evaluated.verdict("probe:uncovered") {
        Some(SeamVerdict::Refused { code, .. })
            if code == crate::mcp::repair_admission::SEAM_NOT_FOUND =>
        {
            Ok(())
        }
        other => Err(format!("uncovered finding must be refused: {other:?}")),
    }
}

/// #9108: the CLI errors before resolving any item when the repo-wide
/// inventory is truncated, so MCP must refuse every finding with the
/// typed truncation reason. Without the fix the empty inventory below
/// yields `seam_not_found` for the truncated case too.
#[test]
fn truncated_inventory_refuses_before_any_resolution() -> Result<(), String> {
    use crate::mcp::repair_admission::{InventoryCompleteness, SEAM_INVENTORY_TRUNCATED};
    let config = crate::config::RiprConfig::default();
    let policy = crate::app::agent_brief::AgentBriefPolicy::from_config(&config);
    let findings = [finding()?];
    let id = findings[0].id.as_str();
    let complete = SeamAdmission::evaluate(
        &findings,
        &[],
        policy,
        &InventoryCompleteness::Complete,
        Path::new("."),
    );
    match complete.verdict(id) {
        Some(SeamVerdict::Refused { code, .. }) if code != SEAM_INVENTORY_TRUNCATED => {}
        other => return Err(format!("complete inventory must not truncate: {other:?}")),
    }
    for completeness in [
        InventoryCompleteness::Truncated {
            analyzed: 3,
            total: 7,
        },
        InventoryCompleteness::Unverified("inventory failed".to_string()),
    ] {
        let evaluated =
            SeamAdmission::evaluate(&findings, &[], policy, &completeness, Path::new("."));
        match evaluated.verdict(id) {
            Some(SeamVerdict::Refused { code, detail }) if code == SEAM_INVENTORY_TRUNCATED => {
                if matches!(completeness, InventoryCompleteness::Truncated { .. })
                    && !(detail.contains("3 of 7")
                        && detail.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT"))
                {
                    return Err(format!("detail must name the counts and remedy: {detail}"));
                }
            }
            other => return Err(format!("{completeness:?} must refuse: {other:?}")),
        }
    }
    // The refusal blocks readiness with its typed reason and a specific
    // explanation, never the generic fallback.
    let refused = SeamVerdict::Refused {
        code: SEAM_INVENTORY_TRUNCATED,
        detail: "truncated".to_string(),
    };
    let blocked = ready_readiness().with_seam_verdict(Some(&refused));
    if blocked.ready
        || blocked.ineligibility != Some(SEAM_INVENTORY_TRUNCATED)
        || blocked.reason().contains("did not establish every")
    {
        return Err(format!("truncation must block readiness: {blocked:?}"));
    }
    // Precedence: the shared validator's refusal, truncation or an
    // ordinary seam refusal alike, outranks a finding-level gate (#10718).
    let unready = RepairReadiness {
        ready: false,
        fix_site: None,
        ineligibility: Some("discriminator_not_populated_for_language"),
        seam_detail: None,
        held_file: None,
        proposed_new_test: None,
    };
    let truncated = unready.clone().with_seam_verdict(Some(&refused));
    if truncated.ineligibility != Some(SEAM_INVENTORY_TRUNCATED) || truncated.seam_detail.is_none()
    {
        return Err(format!("truncation must outrank the gate: {truncated:?}"));
    }
    let ordinary = SeamVerdict::Refused {
        code: "seam_gate_refused",
        detail: "gate".to_string(),
    };
    // The held-target file is typed: only a `Held` verdict carries it; an
    // ordinary `seam_gate_refused` (even one whose prose names a file)
    // yields none.
    let prose = SeamVerdict::Refused {
        code: "seam_gate_refused",
        detail: crate::app::task_first::held_inline_reason("src/lib.rs"),
    };
    if unready
        .clone()
        .with_seam_verdict(Some(&prose))
        .held_file
        .is_some()
        || unready
            .clone()
            .with_seam_verdict(Some(&ordinary))
            .held_file
            .is_some()
    {
        return Err("a non-held refusal must carry no held file".to_string());
    }
    let held = SeamVerdict::Held {
        file: "src/lib.rs".to_string(),
        detail: "held".to_string(),
    };
    let held = unready.clone().with_seam_verdict(Some(&held));
    if held.held_file.as_deref() != Some("src/lib.rs")
        || held.ineligibility != Some("seam_gate_refused")
    {
        return Err(format!("a held verdict must type its file: {held:?}"));
    }
    let outranked = unready.clone().with_seam_verdict(Some(&ordinary));
    if outranked.ineligibility != Some("seam_gate_refused") || outranked.seam_detail.is_none() {
        return Err(format!(
            "an ordinary seam refusal must outrank a finding gate: {outranked:?}"
        ));
    }
    Ok(())
}

/// #9108: the completeness fact is read exactly like the CLI reads it:
/// an error or `analyzed < total` refuses; an exact fit or no limit
/// does not.
#[test]
fn completeness_mirrors_the_cli_truncation_check() {
    use crate::analysis::{SeamLimitInfo, SeamLimitSource};
    use crate::mcp::repair_admission::InventoryCompleteness as C;
    let info = |analyzed, total| {
        Ok(Some(SeamLimitInfo {
            analyzed,
            total,
            source: SeamLimitSource::Default,
        }))
    };
    assert_eq!(
        C::from_inventory_limit(info(3, 7)),
        C::Truncated {
            analyzed: 3,
            total: 7
        }
    );
    assert_eq!(C::from_inventory_limit(info(7, 7)), C::Complete);
    assert_eq!(C::from_inventory_limit(Ok(None)), C::Complete);
    // Parity with the shared predicate the CLI gates read: for every
    // analyzed/total pair the MCP verdict is truncated iff the CLI's is.
    for analyzed in 0..4usize {
        for total in 0..4usize {
            let limit = SeamLimitInfo {
                analyzed,
                total,
                source: SeamLimitSource::Default,
            };
            assert_eq!(
                matches!(
                    C::from_inventory_limit(Ok(Some(limit.clone()))),
                    C::Truncated { .. }
                ),
                analyzed < total,
                "analyzed {analyzed} total {total}"
            );
            assert_eq!(limit.is_truncated(), analyzed < total);
        }
    }
    assert_eq!(
        C::from_inventory_limit(Err("boom".to_string())),
        C::Unverified("boom".to_string())
    );
}

/// #5210: the non-surface refusal names the inline-test boundary, so
/// an MCP caller learns the permanent scope from the refusal itself.
#[test]
fn non_surface_reason_names_the_inline_test_boundary() -> Result<(), String> {
    let readiness = RepairReadiness {
        ready: false,
        fix_site: None,
        ineligibility: Some("fix_site_not_test_surface"),
        seam_detail: None,
        held_file: None,
        proposed_new_test: None,
    };
    let reason = readiness.reason();
    for needle in [
        "only test-surface paths or that admitted module can be the authored edit target",
        "inline",
        "#[cfg(test)]",
        "did not admit",
    ] {
        if !reason.contains(needle) {
            return Err(format!(
                "non-surface reason must name the inline boundary ({needle}): {reason}"
            ));
        }
    }
    Ok(())
}

#[test]
fn unpopulated_language_discriminator_reason_agrees_with_its_own_availability_block()
-> Result<(), String> {
    // #5268: when the producer named no missing discriminator but never
    // populated a normalized discriminator either (every Rust finding
    // today), one served document must not contradict itself: the
    // readiness refusal names the unpopulated producer condition instead
    // of claiming the producer failed to establish a discriminator.
    let mut unpopulated = finding()?;
    unpopulated.canonical_gap = None;
    unpopulated.missing = Vec::new();
    unpopulated.class = crate::domain::ExposureClass::Exposed;
    let item = GapItem::from_finding(&unpopulated, Path::new("."))?;
    let document = item.document("snapshot:sha256:abc");
    let reason = document
        .pointer("/item/readiness/reason")
        .and_then(Value::as_str)
        .ok_or_else(|| "readiness lost its reason".to_string())?;
    if document
        .pointer("/item/readiness/repair_packet_ready")
        .and_then(Value::as_bool)
        != Some(false)
    {
        return Err(format!(
            "an unpopulated discriminator must stay fail-closed: {document}"
        ));
    }
    let availability = document
        .pointer("/item/discriminator_availability/missing_discriminators")
        .and_then(Value::as_array)
        .ok_or_else(|| "availability block lost its missing discriminators".to_string())?;
    if !availability.is_empty() {
        return Err(format!(
            "the mismatch control needs an availability block with nothing missing: {availability:?}"
        ));
    }
    if !reason.contains("normalized discriminator") || !reason.contains("not populated") {
        return Err(format!(
            "the readiness reason must name the unpopulated producer condition, not a contradiction: {reason}"
        ));
    }
    if reason.contains("did not establish a discriminator") {
        return Err(format!(
            "the readiness reason must not claim the producer failed to establish a discriminator while the same document shows nothing missing: {reason}"
        ));
    }
    Ok(())
}

#[test]
fn static_limited_python_finding_refuses_as_static_limitation_not_language_gap()
-> Result<(), String> {
    // A Python producer withholds the canonical gap exactly when the
    // finding carries its own typed static limitation
    // (`analysis/language/python/classify.rs` gates the gap on
    // `static_limit.is_none()`), so such a finding must refuse as
    // `static_limitation` — the limitation, not language-wide
    // non-population, explains the missing fact.
    let mut limited = finding()?;
    limited.canonical_gap = None;
    limited.missing = Vec::new();
    limited.language = Some(crate::domain::LanguageId::Python);
    limited.static_limit_kind = Some(crate::domain::StaticLimitKind::UnsupportedSyntax);
    let item = GapItem::from_finding(&limited, Path::new("."))?;
    if item.repair_readiness.ready
        || item.repair_readiness.ineligibility != Some("static_limitation")
    {
        return Err(format!(
            "a static-limited finding must refuse as static_limitation, not as a language-wide gap: {:?}",
            item.repair_readiness.ineligibility
        ));
    }
    let document = item.document("snapshot:sha256:abc");
    let reason = document
        .pointer("/item/readiness/reason")
        .and_then(Value::as_str)
        .ok_or_else(|| "readiness lost its reason".to_string())?;
    if !reason.contains("static limitation") || reason.contains("not populated") {
        return Err(format!(
            "the static-limited refusal must name the finding's limitation, not the language: {reason}"
        ));
    }
    Ok(())
}

fn limitation_field<'a>(document: &'a Value, name: &str) -> Result<&'a str, String> {
    document
        .pointer(&format!("/limitation/{name}"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("limitation document lacks {name}: {document}"))
}

/// #11622: the terminal marker needs all three typed facts together:
/// `infection_unknown` class, `predicate` family and a producer static
/// limit. Removing any one of them removes the marker.
#[test]
fn terminal_static_limit_needs_class_family_and_a_typed_limit() -> Result<(), String> {
    let mut base = finding()?;
    base.canonical_gap = None;
    base.class = crate::domain::ExposureClass::InfectionUnknown;
    base.probe.family = crate::domain::ProbeFamily::Predicate;
    base.static_limit_kind = Some(crate::domain::StaticLimitKind::UnsupportedSyntax);
    let item = GapItem::from_finding(&base, Path::new("."))?;
    let marker = item
        .terminal_static_limit()
        .ok_or("infection_unknown predicate with a limit must carry the marker")?;
    if marker["kind"] != "unsupported_syntax"
        || marker["reason"] != crate::domain::StaticLimitKind::UnsupportedSyntax.describe()
    {
        return Err(format!("marker lost the typed limit: {marker}"));
    }
    let mut no_limit = base.clone();
    no_limit.static_limit_kind = None;
    let mut other_class = base.clone();
    other_class.class = crate::domain::ExposureClass::WeaklyExposed;
    let mut other_family = base.clone();
    other_family.probe.family = crate::domain::ProbeFamily::ReturnValue;
    for (label, changed) in [
        ("no typed limit", no_limit),
        ("other class", other_class),
        ("other family", other_family),
    ] {
        if GapItem::from_finding(&changed, Path::new("."))?
            .terminal_static_limit()
            .is_some()
        {
            return Err(format!("{label} must not carry the terminal marker"));
        }
    }
    Ok(())
}

/// #1898: the producer's own typed static limitation is the earliest
/// fact and outranks every readiness gate, reusing the shared
/// `describe`/`next_step` vocabulary instead of a renderer-local string.
#[test]
fn limitation_names_the_producer_static_limit_ahead_of_readiness_gates() -> Result<(), String> {
    let mut limited = finding()?;
    limited.canonical_gap = None;
    limited.language = Some(crate::domain::LanguageId::Python);
    limited.static_limit_kind = Some(crate::domain::StaticLimitKind::UnsupportedSyntax);
    let item = GapItem::from_finding(&limited, Path::new("."))?;
    let document = item.limitation_document("snapshot:sha256:abc");
    assert_eq!(limitation_field(&document, "kind")?, "unsupported_syntax");
    assert_eq!(
        limitation_field(&document, "stage")?,
        "producer_static_limit"
    );
    assert_eq!(
        limitation_field(&document, "reason")?,
        crate::domain::StaticLimitKind::UnsupportedSyntax.describe()
    );
    assert_eq!(
        limitation_field(&document, "recovery")?,
        crate::domain::StaticLimitKind::UnsupportedSyntax.next_step()
    );
    assert_eq!(
        document.pointer("/limitation/retryable"),
        Some(&Value::Bool(false))
    );
    assert!(limitation_field(&document, "prohibited_claim")?.contains("stronger"));
    assert_eq!(
        document.pointer("/limitation/restart/snapshot_id"),
        Some(&Value::from("snapshot:sha256:abc"))
    );
    // Discriminating negative: the same finding without the static limit
    // does not report a producer static limit, so the kind is driven by
    // the finding's own typed fact and not by the readiness refusal.
    let mut unlimited = limited.clone();
    unlimited.static_limit_kind = None;
    let other = GapItem::from_finding(&unlimited, Path::new("."))?;
    let other = other.limitation_document("snapshot:sha256:abc");
    assert_ne!(limitation_field(&other, "stage")?, "producer_static_limit");
    Ok(())
}

/// #19934: MCP `ripr_get_top_limitation` recovery matches the human Static
/// limitation block when the producer records route-specific Python guidance
/// on `missing`; without that marker the kind-level next step still applies.
#[test]
fn python_static_limit_recovery_matches_human_route_guidance() -> Result<(), String> {
    let mut limited = finding()?;
    limited.language = Some(crate::domain::LanguageId::Python);
    limited.class = crate::domain::ExposureClass::NoStaticPath;
    limited.static_limit_kind =
        Some(crate::domain::StaticLimitKind::PythonTransitiveReachUnresolved);
    limited.missing = vec![format!(
        "{} {}",
        crate::domain::PYTHON_CALL_ARGUMENT_LIMIT.0,
        crate::domain::PYTHON_CALL_ARGUMENT_LIMIT.1
    )];
    let item = GapItem::from_finding(&limited, Path::new("."))?;
    let document = item.limitation_document("snapshot:sha256:abc");
    assert_eq!(
        limitation_field(&document, "reason")?,
        crate::domain::PYTHON_CALL_ARGUMENT_LIMIT.0
    );
    assert_eq!(
        limitation_field(&document, "recovery")?,
        crate::domain::PYTHON_CALL_ARGUMENT_LIMIT.1
    );
    let cli = crate::output::human::render_finding(&limited);
    assert!(
        cli.contains(&format!(
            "  Next: {}\n",
            crate::domain::PYTHON_CALL_ARGUMENT_LIMIT.1
        )),
        "{cli}"
    );

    // Negative control: same kind without the route-specific missing marker
    // falls back to the kind-level vocabulary.
    limited.missing = vec!["No related test path was established".to_string()];
    let fallback = GapItem::from_finding(&limited, Path::new("."))?;
    let document = fallback.limitation_document("snapshot:sha256:abc");
    assert_eq!(
        limitation_field(&document, "reason")?,
        crate::domain::StaticLimitKind::PythonTransitiveReachUnresolved.describe()
    );
    assert_eq!(
        limitation_field(&document, "recovery")?,
        crate::domain::StaticLimitKind::PythonTransitiveReachUnresolved
            .next_step_for_language(Some(crate::domain::LanguageId::Python))
    );
    Ok(())
}

/// Closed gap: an already-gripped `exposed` item's limitation says nothing
/// remains to do, while an already-gripped non-exposed item keeps the
/// edit-and-refresh recovery.
#[test]
fn already_gripped_exposed_limitation_says_nothing_to_do() -> Result<(), String> {
    let refused = |class: &str| -> Result<Value, String> {
        let mut item = GapItem::from_finding(&finding()?, Path::new("."))?;
        item.class = class.to_string();
        item.repair_readiness = ready_readiness().with_seam_verdict(Some(&SeamVerdict::Refused {
            code: crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED,
            detail: "the seam is already gripped".to_string(),
        }));
        Ok(item.limitation_document("snapshot:sha256:abc"))
    };
    let exposed = refused("exposed")?;
    let recovery = limitation_field(&exposed, "recovery")?;
    assert!(recovery.starts_with("nothing to do"), "{recovery}");
    assert!(!recovery.contains("make the test change"), "{recovery}");
    let weak = refused("weakly_exposed")?;
    let weak_recovery = limitation_field(&weak, "recovery")?;
    assert!(!weak_recovery.starts_with("nothing to do"), "{weak}");
    assert!(weak_recovery.contains("ripr_refresh"), "{weak}");
    Ok(())
}

/// #1898: with no producer static limit the first failing readiness gate
/// is the limitation; the shared seam validator's refusal outranks the
/// finding gates and is attributed to `seam_admission`; a source-custody
/// withhold is the one retryable-without-edit limitation.
#[test]
fn limitation_reports_the_first_failing_readiness_gate_with_its_owner() -> Result<(), String> {
    let mut no_gap = finding()?;
    no_gap.canonical_gap = None;
    let item = GapItem::from_finding(&no_gap, Path::new("."))?;
    let document = item.limitation_document("snapshot:sha256:abc");
    assert_eq!(
        limitation_field(&document, "kind")?,
        "discriminator_not_populated_for_language"
    );
    assert_eq!(limitation_field(&document, "stage")?, "repair_readiness");

    let mut ready = GapItem::from_finding(&finding()?, Path::new("."))?;
    ready.repair_readiness = ready_readiness().with_seam_verdict(Some(&SeamVerdict::Refused {
        code: crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED,
        detail: "the seam is already gripped".to_string(),
    }));
    let document = ready.limitation_document("snapshot:sha256:abc");
    assert_eq!(limitation_field(&document, "kind")?, "seam_already_gripped");
    assert_eq!(limitation_field(&document, "stage")?, "seam_admission");
    assert_eq!(
        limitation_field(&document, "reason")?,
        "the seam is already gripped"
    );
    assert_eq!(
        document.pointer("/limitation/retryable"),
        Some(&Value::Bool(false))
    );

    let mut worktree = GapItem::from_finding(&finding()?, Path::new("."))?;
    worktree.repair_readiness = ready_readiness().with_seam_verdict(Some(&SeamVerdict::Refused {
        code: crate::mcp::repair_admission::SEAM_WORKTREE_SOURCE,
        detail: super::super::workspace::worktree_card_withheld_detail("source moved"),
    }));
    let document = worktree.limitation_document("snapshot:sha256:abc");
    assert_eq!(
        document.pointer("/limitation/retryable"),
        Some(&Value::Bool(true))
    );
    assert!(limitation_field(&document, "recovery")?.contains("Edits settle by refreshing again"));
    Ok(())
}

#[test]
fn limitation_custody_recovery_preserves_the_source_owner_remedy() -> Result<(), String> {
    let committed = super::super::workspace::committed_card_withheld_detail(
        "the checkout has uncommitted Rust source or test files",
    );
    let worktree = super::super::workspace::worktree_card_withheld_detail(
        "a saved source file moved between producers",
    );
    let moved_head = super::super::workspace::committed_card_withheld_detail(
        "the repository head the findings producer observed does not match the head the seam inventory bound",
    );
    for (detail, expected_route) in [
        (committed, "source `worktree` to analyze saved edits"),
        (worktree, "Edits settle by refreshing again"),
        (moved_head, "once the repository head settles"),
    ] {
        let mut item = GapItem::from_finding(&finding()?, Path::new("."))?;
        item.repair_readiness = ready_readiness().with_seam_verdict(Some(&SeamVerdict::Refused {
            code: crate::mcp::repair_admission::SEAM_WORKTREE_SOURCE,
            detail: detail.clone(),
        }));
        let document = item.limitation_document("snapshot:sha256:custody");
        let recovery = limitation_field(&document, "recovery")?;
        assert!(recovery.starts_with(&detail));
        assert!(recovery.contains(expected_route));
        assert!(recovery.contains("keep the snapshot's explicit `base`"));
        assert!(recovery.contains("against the new snapshot"));
        assert!(!recovery.contains("omit `source: \"worktree\"`"));
        assert_eq!(limitation_field(&document, "reason")?, detail);
        assert_eq!(limitation_field(&document, "stage")?, "seam_admission");
        assert_eq!(document["limitation"]["retryable"], true);
        assert_eq!(
            document["limitation"]["restart"]["snapshot_id"],
            "snapshot:sha256:custody"
        );
        assert!(!item.repair_readiness.ready);
    }
    Ok(())
}

/// #1898: an item with no limiting fact answers with an explicit typed
/// `no_limitation_established`, never `null`, and claims no runtime result.
#[test]
fn limitation_for_a_ready_item_is_explicit_and_claims_no_runtime_result() -> Result<(), String> {
    let mut item = GapItem::from_finding(&finding()?, Path::new("."))?;
    item.repair_readiness = ready_readiness();
    item.static_limit = None;
    let document = item.limitation_document("snapshot:sha256:abc");
    assert_eq!(
        limitation_field(&document, "kind")?,
        LIMITATION_NONE_ESTABLISHED
    );
    assert_eq!(limitation_field(&document, "stage")?, "none");
    assert!(limitation_field(&document, "prohibited_claim")?.contains("runtime"));
    assert_eq!(
        document.get("schema_version"),
        Some(&Value::from(LIMITATION_SCHEMA_VERSION))
    );
    // Deterministic: repeated reads of unchanged facts are identical.
    assert_eq!(document, item.limitation_document("snapshot:sha256:abc"));
    Ok(())
}

#[test]
fn limitation_resource_route_reads_the_whole_nested_id() {
    assert_eq!(
        limitation_resource_id("ripr://gap/gap:a/b.rs:1/limitation"),
        Some("gap:a/b.rs:1")
    );
    assert_eq!(
        limitation_resource_id("ripr://gap/gap:x/limitation/"),
        Some("gap:x")
    );
    for other in [
        "ripr://gap/gap:x",
        "ripr://gap//limitation",
        "ripr://gap/limitation",
        "ripr://snapshot/x/limitation",
        "ripr://gap/x/limitation//",
    ] {
        assert_eq!(limitation_resource_id(other), None, "{other}");
    }
}

/// #5268 residual: once the Rust producer populates canonical gaps, a
/// producer-shaped Rust finding (the pricing boundary seam) must obey the
/// same gate ordering as every other language — a producer-named missing
/// discriminator keeps the typed refusal ahead of the populated gap, and
/// clearing it (the boundary got pinned by a test) lets the same finding
/// through the discriminator gate.
#[test]
fn populated_rust_gap_opens_the_discriminator_gate_for_weak_named_or_nothing_missing()
-> Result<(), String> {
    let mut boundary = finding()?;
    boundary.language = Some(crate::domain::LanguageId::Rust);
    boundary.canonical_gap = Some(crate::domain::FindingCanonicalGap {
        id: "gap:rust:src/lib.rs:discount:predicate_boundary:predicate:total==100".to_string(),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: "discount".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "total==100".to_string(),
    });
    boundary
        .activation
        .missing_discriminators
        .push(crate::domain::MissingDiscriminatorFact {
            value: "total == 100".to_string(),
            reason: "no test call pins the equality boundary".to_string(),
            flow_sink: None,
            shape: crate::domain::DiscriminatorShape::Boundary,
            drafted_boundary: None,
        });
    // Weak + named missing discriminator + populated gap: the repair
    // target, ready at the finding level (#8717).
    let item = GapItem::from_finding(&boundary, Path::new("."))?;
    if !item.repair_readiness.ready {
        return Err(format!(
            "a weak Rust finding naming its missing discriminator with the gap populated is the repair target: {:?}",
            item.repair_readiness.ineligibility
        ));
    }
    // The same named value on a non-weak class keeps the typed refusal
    // ahead of the populated gap.
    let mut unrevealed = boundary.clone();
    unrevealed.class = crate::domain::ExposureClass::ReachableUnrevealed;
    let item = GapItem::from_finding(&unrevealed, Path::new("."))?;
    if item.repair_readiness.ready
        || item.repair_readiness.ineligibility != Some("missing_discriminator")
    {
        return Err(format!(
            "a named missing discriminator on a non-weak class must keep the typed refusal even with the gap populated: {:?}",
            item.repair_readiness.ineligibility
        ));
    }
    // The boundary got pinned: the producer names nothing missing, the
    // finding is exposed, and the populated gap opens the gate — the
    // finding then fails or passes on the remaining (fix-site) gates
    // exactly like the fixture's strong test surface allows.
    boundary.activation.missing_discriminators.clear();
    boundary.missing.clear();
    boundary.class = crate::domain::ExposureClass::Exposed;
    let item = GapItem::from_finding(&boundary, Path::new("."))?;
    if !item.repair_readiness.ready {
        return Err(format!(
            "an exposed Rust finding with a populated gap and nothing missing must pass the discriminator gate: {:?}",
            item.repair_readiness.ineligibility
        ));
    }
    Ok(())
}

#[test]
fn complete_and_incomplete_evidence_stay_distinct() -> Result<(), String> {
    let mut with_gap = finding()?;
    with_gap.missing = Vec::new();
    let complete = GapItem::from_finding(&with_gap, Path::new("."))?;
    let incomplete = GapItem::from_finding(&finding()?, Path::new("."))?;
    if complete.evidence_bytes == incomplete.evidence_bytes {
        return Err(
            "missing-evidence and complete-evidence items must not project identically".to_string(),
        );
    }
    Ok(())
}

#[test]
fn resource_uri_parsing_is_strict() {
    assert_eq!(gap_resource_id("ripr://gap/gap:test:1"), Some("gap:test:1"));
    assert_eq!(
        snapshot_resource_id("ripr://snapshot/snapshot:sha256:x").as_deref(),
        Some("snapshot:sha256:x")
    );
    for other in [
        "ripr://workspace/status",
        "ripr://gap/",
        "ripr://snapshot/",
        "https://example.com/gap/x",
    ] {
        assert_eq!(gap_resource_id(other), None, "{other}");
    }
    assert_eq!(snapshot_resource_id("ripr://gap/x"), None);
}

/// #9895: every id-bearing resource route tolerates exactly one
/// trailing slash — `ripr://gap/{id}/` addresses the same item as
/// `ripr://gap/{id}` — while a second slash, or a slash that would
/// leave the id empty, still misses.
#[test]
fn resource_id_routes_tolerate_one_trailing_slash() {
    for (uri, expected) in [
        ("ripr://gap/gap:test:1/", Some("gap:test:1")),
        (
            "ripr://gap/gap:rust:src/lib.rs:nested/",
            Some("gap:rust:src/lib.rs:nested"),
        ),
        // A second slash is a different (invalid) id, not a
        // normalization artifact.
        ("ripr://gap/gap:test:1//", None),
        // The bare prefix with only a slash still routes nowhere.
        ("ripr://gap//", None),
    ] {
        assert_eq!(gap_resource_id(uri), expected, "gap route: {uri}");
    }
    for (uri, expected) in [
        (
            "ripr://snapshot/snapshot:sha256:x/",
            Some("snapshot:sha256:x"),
        ),
        ("ripr://snapshot/snapshot:sha256:x//", None),
        ("ripr://snapshot//", None),
        // The single-segment grammar stays strict inside the id.
        ("ripr://snapshot/a/b/", None),
    ] {
        assert_eq!(
            snapshot_resource_id(uri).as_deref(),
            expected,
            "snapshot route: {uri}"
        );
    }
}

/// #13229: template expansion encodes the colons in a snapshot id.
/// Interpret only its captured segment, never the namespace or a second
/// layer of escapes; malformed bytes must not disappear into a valid id.
#[test]
fn snapshot_resource_id_decodes_one_segment_once() {
    for uri in [
        "ripr://snapshot/snapshot:sha256:abc",
        "ripr://snapshot/snapshot%3Asha256%3Aabc",
        "ripr://snapshot/snapshot%3asha256%3aabc",
        "ripr://snapshot/%73napshot%3Asha256%3Aabc",
        "ripr://snapshot/snapshot%3Asha256%3Aabc/",
    ] {
        assert_eq!(
            snapshot_resource_id(uri).as_deref(),
            Some("snapshot:sha256:abc"),
            "{uri}"
        );
    }
    for (id, expected) in [
        ("snapshot%253Asha256%253Aabc", "snapshot%3Asha256%3Aabc"),
        ("snapshot%3Asha256%3Aabc%", "snapshot:sha256:abc%"),
        ("snapshot%3Asha256%3Aabc%3", "snapshot:sha256:abc%3"),
        ("snapshot%3Asha256%3Aabc%GG", "snapshot:sha256:abc%GG"),
        ("snapshot%3Asha256%3Aabc%FF", "snapshot%3Asha256%3Aabc%FF"),
        ("snapshot%3Asha256%3Aabc%2F", "snapshot:sha256:abc/"),
    ] {
        assert_eq!(
            snapshot_resource_id(&format!("ripr://snapshot/{id}")).as_deref(),
            Some(expected),
            "{id}"
        );
    }
    for uri in [
        "ripr://%73napshot/snapshot%3Asha256%3Aabc",
        "ripr:%2F%2Fsnapshot/snapshot%3Asha256%3Aabc",
        "ripr://gap/snapshot%3Asha256%3Aabc",
        "ripr://snapshot/",
        "ripr://snapshot/snapshot%3Asha256%3Aabc//",
        "ripr://snapshot/snapshot:sha256:abc/extra",
    ] {
        assert_eq!(snapshot_resource_id(uri), None, "{uri}");
    }
}

/// #5268 review: the producer gap id embeds a workspace-relative path,
/// so the advertised `ripr://gap/{id}` resource must parse the suffix
/// whole — a nested-file Rust (or Python) finding's resource link has to
/// resolve to the same id its tool calls address. The snapshot grammar
/// stays single-segment.
#[test]
fn gap_resource_route_reads_a_nested_producer_gap_id_whole() {
    let nested = "gap:rust:src/lib.rs:discount:predicate_boundary:predicate:amount==fee";
    assert_eq!(
        gap_resource_id(&format!("ripr://gap/{nested}")),
        Some(nested)
    );
    assert_eq!(
        gap_resource_id(&format!("ripr://gap/{nested}/")),
        Some(nested),
        "one trailing slash must not truncate a nested id"
    );
    assert_eq!(
        crate::mcp::repair_card::repair_card_resource_id(&format!("ripr://repair-card/{nested}")),
        Some(nested)
    );
    assert_eq!(
        crate::mcp::repair_card::repair_card_resource_id(&format!("ripr://repair-card/{nested}/")),
        Some(nested),
        "one trailing slash must not truncate a nested repair-card id"
    );
    // A snapshot id never carries a path, so its grammar stays strict.
    assert_eq!(snapshot_resource_id("ripr://snapshot/a/b"), None);
}

/// #8736: canonical ids embed raw workspace-relative paths (spaces,
/// `#`, and non-ASCII are literal), so URI-emitting clients must
/// percent-encode those characters. The decoder inverts valid `%XX`
/// escapes (either hex case), keeps stray `%` and short tails literal,
/// and reports no change when nothing decoded — the resource route
/// retries the decoded segment only when it differs from the capture.
#[test]
fn percent_decoding_resource_id_segments() {
    assert_eq!(
        percent_decode_resource_id("gap%3Arust%3Asrc%2Flib.rs"),
        Some("gap:rust:src/lib.rs".to_string())
    );
    assert_eq!(
        percent_decode_resource_id("gap:rust:my%20file%23name.rs"),
        Some("gap:rust:my file#name.rs".to_string())
    );
    assert_eq!(
        percent_decode_resource_id("%E2%98%83"),
        Some("☃".to_string())
    );
    assert_eq!(
        percent_decode_resource_id("gap%3arust"),
        Some("gap:rust".to_string())
    );
    // A raw stable-path id (`%25` is a literal percent) must decode to
    // the raw spelling, and the server falls back to the raw capture
    // when the decoded form misses.
    assert_eq!(
        percent_decode_resource_id("pricing_%25FF.rs"),
        Some("pricing_%FF.rs".to_string())
    );
    // Nothing to decode: no `%`, no valid escape, or no change.
    assert_eq!(percent_decode_resource_id("gap:rust:src/lib.rs"), None);
    assert_eq!(percent_decode_resource_id("gap:rust:100%.rs"), None);
    assert_eq!(percent_decode_resource_id("gap:rust:trailing%"), None);
    // Invalid UTF-8 after decoding refuses the retry instead of
    // manufacturing an unmatchable id.
    assert_eq!(percent_decode_resource_id("%FF%FE"), None);
}

/// #5510: the MCP gap evidence carries the packet-backed Perl rows with
/// the shared sentence on the direct row only.
#[cfg(feature = "lang-perl")]
#[test]
fn perl_packet_backed_rows_agree_in_gap_evidence() -> Result<(), String> {
    use crate::output::related_test_miss::related_test_miss_reason;
    let finding = crate::analysis::perl_direct_and_advisory_finding()?;
    let [direct, advisory] = finding.related_tests.as_slice() else {
        return Err(format!("expected two rows: {:?}", finding.related_tests));
    };
    let why = related_test_miss_reason(direct, &finding.probe.family)
        .ok_or("the direct row should have a reason")?;
    let item = GapItem::from_finding(&finding, Path::new("/test-root"))?;
    let rows = item.evidence_core["related_tests"]
        .as_array()
        .ok_or("expected related_tests in gap evidence")?;
    let names = rows
        .iter()
        .map(|row| row["name"].as_str().unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(names, [direct.name.as_str(), advisory.name.as_str()]);
    assert_eq!(rows[0]["miss"], "observation_unconfirmed");
    assert_eq!(rows[0]["why"], why.as_str());
    assert!(rows[1]["miss"].is_null() && rows[1]["why"].is_null());
    Ok(())
}

/// #5496: the MCP gap evidence carries the production-classified Python
/// rows with the shared sentence on the explained row only.
#[cfg(feature = "lang-python")]
#[test]
fn python_production_rows_agree_in_gap_evidence() -> Result<(), String> {
    use crate::output::related_test_miss::related_test_miss_reason;
    let finding = crate::analysis::python_direct_and_advisory_finding()?;
    let explained = finding
        .related_tests
        .iter()
        .find(|row| row.miss.is_some())
        .ok_or("expected one explained row")?;
    let withheld = finding
        .related_tests
        .iter()
        .find(|row| row.miss.is_none())
        .ok_or("expected one withheld row")?;
    let why = related_test_miss_reason(explained, &finding.probe.family)
        .ok_or("the explained row should have a reason")?;
    let item = GapItem::from_finding(&finding, Path::new("/test-root"))?;
    let rows = item.evidence_core["related_tests"]
        .as_array()
        .ok_or("expected related_tests in gap evidence")?;
    let explained_row = rows
        .iter()
        .find(|row| row["name"] == explained.name)
        .ok_or("explained row in evidence")?;
    let withheld_row = rows
        .iter()
        .find(|row| row["name"] == withheld.name)
        .ok_or("withheld row in evidence")?;
    assert_eq!(
        explained_row["miss"].as_str(),
        explained.miss.map(|miss| miss.as_str())
    );
    assert_eq!(explained_row["why"], why.as_str());
    assert!(withheld_row["miss"].is_null() && withheld_row["why"].is_null());
    Ok(())
}

#[test]
fn gap_projection_renders_every_served_file_root_relative() -> Result<(), String> {
    // #5254 item 6 and #15645: the list and evidence spell the same
    // file under an absolute root and with both relative input forms.
    let root = std::env::temp_dir().join("ripr-gap-path-root");
    let mut finding = finding()?;
    finding.related_tests[0].file = root.join("tests/checkout.rs");

    for (root, file) in [
        (root.as_path(), root.join("src/lib.rs")),
        (Path::new("."), PathBuf::from("./src/lib.rs")),
        (Path::new("."), PathBuf::from("src/lib.rs")),
    ] {
        finding.probe.location.file = file;
        let item = GapItem::from_finding(&finding, root)?;
        let expected =
            crate::analysis::finding_location_text_bare(root, &finding.probe.location.file);
        let budget = budget_items(std::slice::from_ref(&item));
        assert_eq!(budget[0].document, expected);
        assert_eq!(item.list_summary["file"], "src/lib.rs");
        assert_eq!(item.evidence_core["location"]["file"], "src/lib.rs");
        assert_eq!(item.list_summary["canonical_id"], "gap:test:1");
        assert_eq!(item.evidence_core["canonical_id"], "gap:test:1");
    }

    finding.probe.location.file = root.join("src/lib.rs");
    let item = GapItem::from_finding(&finding, &root)?;
    assert_eq!(
        item.evidence_core
            .pointer("/related_tests/0/file")
            .and_then(Value::as_str),
        Some("tests/checkout.rs")
    );
    let fix_site = item
        .repair_readiness
        .fix_site
        .as_ref()
        .ok_or("the strong related test should establish a fix site")?;
    assert_eq!(fix_site.file, "tests/checkout.rs");
    // Belt and braces: the root's unique marker appears nowhere in the
    // served documents.
    for document in [&item.list_summary, &item.evidence_core] {
        let text = serde_json::to_string(document).map_err(|error| error.to_string())?;
        assert!(
            !text.contains("ripr-gap-path-root"),
            "served documents must not leak host paths: {text}"
        );
    }
    Ok(())
}

/// The served file never carries the presentational `./` prefix, while
/// a plain relative root (already bare) and an out-of-root file are
/// unchanged by the normalization.
#[test]
fn served_finding_file_strips_only_the_dot_slash_prefix() {
    let root = std::env::temp_dir().join("ripr-gap-path-root");
    assert_eq!(
        crate::analysis::finding_location_text_bare(&root, &root.join("src/lib.rs")),
        "src/lib.rs"
    );
    assert_eq!(
        crate::analysis::finding_location_text_bare(Path::new("."), Path::new("src/lib.rs")),
        "src/lib.rs"
    );
    let outside = std::env::temp_dir().join("ripr-gap-path-elsewhere/lib.rs");
    assert_eq!(
        crate::analysis::finding_location_text_bare(&root, &outside),
        outside.to_string_lossy().replace('\\', "/"),
        "an out-of-root file keeps its exact stable spelling"
    );
    assert_eq!(
        crate::analysis::finding_location_text_bare(&root, Path::new("../x")),
        "../x",
        "a parent-relative file keeps its spelling"
    );
}

#[test]
fn gap_projection_keeps_an_out_of_root_file_stable() -> Result<(), String> {
    // A file the root does not contain cannot be expressed relatively;
    // it keeps its full stable spelling rather than an invented location.
    let root = std::env::temp_dir().join("ripr-gap-path-root");
    let elsewhere = std::env::temp_dir().join("ripr-gap-path-elsewhere");
    let mut finding = finding()?;
    finding.probe.location.file = elsewhere.join("lib.rs");

    let item = GapItem::from_finding(&finding, &root)?;
    let expected = crate::analysis::finding_location_text(&root, &finding.probe.location.file);
    assert_eq!(item.file, expected);
    assert_eq!(item.list_summary["file"], expected.as_str());
    assert_eq!(item.evidence_core["location"]["file"], expected.as_str());
    Ok(())
}

/// #19768: `changed_behavior.owner` is the probe owner without its path
/// prefix on a finding without a canonical gap, and absent when the probe
/// recorded none. (A canonical gap keeps its bytes: see below.)
#[test]
fn get_gap_names_the_probe_owner_in_changed_behavior() -> Result<(), String> {
    let mut finding = finding()?;
    finding.canonical_gap = None;
    finding.probe.owner = Some(crate::domain::SymbolId("src/lru.ts::insert".to_string()));
    let root = Path::new("repo");
    let core = gap_evidence_core(&finding, "gap:test:1", root, &ready_readiness())?;
    if core["changed_behavior"]["owner"] != "insert" {
        return Err(format!("owner not named: {}", core["changed_behavior"]));
    }
    // A canonical gap names its owner in `causal_attribution`; its evidence
    // bytes (and so its digest and snapshot id) stay as they were.
    let mut canonical = finding.clone();
    canonical.canonical_gap = Some(crate::domain::FindingCanonicalGap {
        id: "gap:rust:src/lib.rs:insert:predicate_boundary:predicate:x==1".to_string(),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: "insert".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "x==1".to_string(),
    });
    let core = gap_evidence_core(&canonical, "gap:test:1", root, &ready_readiness())?;
    if core["changed_behavior"].get("owner").is_some() {
        return Err(format!(
            "canonical gap bytes changed: {}",
            core["changed_behavior"]
        ));
    }
    finding.probe.owner = None;
    let core = gap_evidence_core(&finding, "gap:test:1", root, &ready_readiness())?;
    if core["changed_behavior"].get("owner").is_some() {
        return Err(format!("owner invented: {}", core["changed_behavior"]));
    }
    Ok(())
}

/// #14420: `ripr_get_gap` names a head-only arm's result beside its
/// head, so an agent sees the value a test must pin. The field is absent
/// when the flow model read none, and the expression stays the head.
#[test]
fn get_gap_names_a_head_only_arm_result() -> Result<(), String> {
    let mut finding = finding()?;
    finding.probe.family = crate::domain::ProbeFamily::MatchArm;
    finding.probe.expression = "Size::Medium =>".to_string();
    let line = finding.probe.location.line;
    finding.flow_sinks = vec![crate::domain::FlowSinkFact {
        kind: crate::domain::FlowSinkKind::MatchArm,
        text: "450".to_string(),
        line,
        owner: None,
    }];
    let root = Path::new("repo");
    let core = gap_evidence_core(&finding, "gap:test:1", root, &ready_readiness())?;
    if core["changed_behavior"]["arm_result"] != "450"
        || core["changed_behavior"]["expression"] != "Size::Medium =>"
    {
        return Err(format!(
            "arm result not named: {}",
            core["changed_behavior"]
        ));
    }

    // A sink on another line was not read for this head.
    let mut elsewhere = finding.clone();
    elsewhere.flow_sinks[0].line = line + 1;
    let core = gap_evidence_core(&elsewhere, "gap:test:1", root, &ready_readiness())?;
    if core["changed_behavior"].get("arm_result").is_some() {
        return Err(format!("off-line sink named: {}", core["changed_behavior"]));
    }

    // A non-arm probe never carries the field.
    let mut predicate = finding;
    predicate.probe.family = crate::domain::ProbeFamily::Predicate;
    let core = gap_evidence_core(&predicate, "gap:test:1", root, &ready_readiness())?;
    if core["changed_behavior"].get("arm_result").is_some() {
        return Err(format!("non-arm probe named: {}", core["changed_behavior"]));
    }
    Ok(())
}

/// #15420: `ripr_get_gap` names the old condition when `before` is the
/// whole old line and the producer carried one, and leaves the field out
/// when `before` is already the condition. `before` is unchanged either way.
#[test]
fn get_gap_names_the_old_condition_of_a_whole_old_line() -> Result<(), String> {
    let mut finding = finding()?;
    finding.probe.family = crate::domain::ProbeFamily::Predicate;
    finding.probe.before = Some("if total >= 100 { total - 10 } else { total }".to_string());
    finding.probe.after = Some("total > 200".to_string());
    finding.probe.before_condition = Some("total >= 100".to_string());
    let root = Path::new("repo");
    let core = gap_evidence_core(&finding, "gap:test:1", root, &ready_readiness())?;
    if core["changed_behavior"]["before_condition"] != "total >= 100"
        || core["changed_behavior"]["before"] != "if total >= 100 { total - 10 } else { total }"
    {
        return Err(format!(
            "old condition not named: {}",
            core["changed_behavior"]
        ));
    }

    let mut cut = finding;
    cut.probe.before = Some("total >= 100".to_string());
    let core = gap_evidence_core(&cut, "gap:test:1", root, &ready_readiness())?;
    if core["changed_behavior"].get("before_condition").is_some() {
        return Err(format!("cut before named: {}", core["changed_behavior"]));
    }
    Ok(())
}
