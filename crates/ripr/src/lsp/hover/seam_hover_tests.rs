#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::analysis::seams::{
    ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::{RelatedTestGrip, TestGripEvidence};
use crate::app::Mode;
use crate::domain::DiscriminatorShape;
use crate::domain::{
    Confidence, MissingDiscriminatorFact, OracleKind, OracleStrength, StageEvidence, StageState,
    ValueContext, ValueFact,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use tower_lsp_server::ls_types::{NumberOrString, Position, Range};

fn stage(state: StageState, summary: &str) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, summary)
}

fn weakly_gripped_classified() -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        42,
        88,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    )
    .with_owner_call(crate::analysis::seams::OwnerCallShape::Free);
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: "below_threshold_has_no_discount".to_string(),
            file: PathBuf::from("tests/pricing.rs"),
            line: 12,
            test_target: Some(
                crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                    "below_threshold_has_no_discount",
                    std::path::Path::new("tests/pricing.rs"),
                    12,
                ),
            ),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            evidence_summary: "exact value assertion".to_string(),
            relation_reason: crate::analysis::test_grip_evidence::RelationReason::DirectOwnerCall,
            relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
        })],
        reach: stage(StageState::Yes, "Related tests reach discounted_total"),
        unresolved_reach_limit: None,
        activate: stage(StageState::Yes, "Observed amount = 50, amount = 10000"),
        propagate: stage(StageState::Yes, "Seam flows to return_value"),
        observe: stage(StageState::Yes, "Exact value assertion exists"),
        discriminate: stage(StageState::Weak, "Equality boundary missing"),
        observed_values: vec![
            ValueFact {
                line: 12,
                text: "discounted_total(50, 100)".to_string(),
                value: "50".to_string(),
                context: ValueContext::FunctionArgument,
            }
            .into(),
        ],
        missing_discriminators: vec![MissingDiscriminatorFact {
            value: "discount_threshold (equality boundary)".to_string(),
            reason: "observed values do not include the equality-boundary case".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }],
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
        statically_contradicted_related_tests: 0,
    };
    ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::WeaklyGripped,
    }
}

/// #12061: the hover words a field write by the receiver mode the seam
/// records: a borrowed receiver is read on the value it was called on, a
/// by-value receiver (a moved copy) on the value the call returns, and an
/// unrecorded mode names neither.
#[test]
fn field_write_next_step_follows_the_receiver_mode() {
    let step = |borrows: Option<bool>| {
        let mut entry = weakly_gripped_classified();
        entry.seam = RepoSeam::new(
            "src/req.rs",
            "req::Req::timeout",
            SeamKind::FieldConstruction,
            10,
            11,
            "self.timeout = t * 2",
            RequiredDiscriminator::FieldValue {
                field: "self.timeout = t * 2".to_string(),
            },
            ExpectedSink::ReturnValue,
        )
        .with_owner_borrows_receiver(borrows);
        seam_next_step_for(&entry)
    };
    let borrowed = step(Some(true));
    assert!(
        borrowed.contains("on the value it was called on"),
        "{borrowed}"
    );
    let by_value = step(Some(false));
    assert!(
        by_value.contains("on the value the call returns") && !by_value.contains("called on"),
        "{by_value}"
    );
    let unrecorded = step(None);
    assert!(
        !unrecorded.contains("called on") && !unrecorded.contains("call returns"),
        "{unrecorded}"
    );
}

#[test]
fn localized_collection_push_side_effect_hover_names_contents_check_not_mock() {
    use crate::analysis::repair_route::COLLECTION_CONTENTS_CHECK_NEXT_STEP;

    let seam = RepoSeam::new(
        "src/lib.rs",
        "log_line",
        SeamKind::SideEffect,
        5,
        6,
        "buf.push(msg.to_string())",
        RequiredDiscriminator::Effect {
            sink: "buf.push(msg.to_string())".to_string(),
        },
        ExpectedSink::SideEffect,
    );
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::Yes, "test reaches owner"),
        activate: stage(StageState::Yes, "test activates change"),
        propagate: stage(
            StageState::Yes,
            &format!(
                "Static propagation to `side_effect` sink is yes; {}",
                crate::analysis::test_grip_evidence::PUSHED_COLLECTION_COUNT_PINNED
            ),
        ),
        observe: stage(StageState::Yes, "count read observes"),
        discriminate: stage(StageState::Weak, "count read is weak"),
        observed_values: Vec::new(),
        missing_discriminators: Vec::new(),
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
        statically_contradicted_related_tests: 0,
        unresolved_reach_limit: None,
    };
    let entry = ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::WeaklyGripped,
    };
    let step = seam_next_step_for(&entry);
    assert_eq!(step, COLLECTION_CONTENTS_CHECK_NEXT_STEP);
    assert!(!step.contains("mock"), "{step}");

    // Stage states and the push shape alone are not the repair route's
    // precondition (#12456): without the count-pinned marker (aliased,
    // conditional or unfollowed receiver) the mock wording stays.
    let mut unmarked = entry;
    unmarked.evidence.propagate = stage(StageState::Yes, "push follows to local");
    assert_eq!(
        seam_next_step_for(&unmarked),
        "Add a mock expectation, event observer, or persistence assertion."
    );
}

fn sample_diagnostic() -> Diagnostic {
    Diagnostic {
        range: Range {
            start: Position {
                line: 87,
                character: 0,
            },
            end: Position {
                line: 87,
                character: 120,
            },
        },
        severity: None,
        code: Some(NumberOrString::String(
            "ripr-seam-weakly-gripped".to_string(),
        )),
        code_description: None,
        source: Some("ripr".to_string()),
        message: "Tests only loosely check this".to_string(),
        related_information: None,
        tags: None,
        data: Some(serde_json::json!({"seam_id": "f3c9e4d21a0b7c88"})),
    }
}

fn sample_gap_diagnostic() -> Diagnostic {
    Diagnostic {
        range: Range {
            start: Position {
                line: 41,
                character: 0,
            },
            end: Position {
                line: 41,
                character: 120,
            },
        },
        severity: None,
        code: Some(NumberOrString::String(
            "ripr-gap-MissingBoundaryAssertion".to_string(),
        )),
        code_description: None,
        source: Some("ripr".to_string()),
        message: "ripr gap: MissingBoundaryAssertion; repair route: AddBoundaryAssertion; changed behavior: amount >= threshold; suggested check: assert_eq!(price(threshold), expected); preview advisory evidence".to_string(),
        related_information: None,
        tags: None,
        data: Some(serde_json::json!({
            "schema_version": "0.1",
            "source": "gap_decision_ledger",
            "gap_ledger": "target/ripr/reports/gap-decision-ledger.json",
            "gap_id": "gap:py:pricing:threshold",
            "canonical_gap_id": "gap:py:pricing:threshold",
            "gap_kind": "MissingBoundaryAssertion",
            "language": "python",
            "language_status": "preview",
            "scope": "pr_local",
            "evidence_class": "predicate_boundary",
            "gap_state": "actionable",
            "policy_state": "new",
            "repairability": "repairable",
            "static_limit_kind": "missing_import_graph",
            "static_limit_detail": "Imported owner targets were not resolved in preview mode.",
            "repair_route": {
                "route_kind": "AddBoundaryAssertion",
                "target_file": "tests/test_pricing.py",
                "target_line": 33,
                "related_test": "tests/test_pricing.py::test_discount_boundary",
                "assertion_shape": "assert price(threshold) == expected",
                "changed_behavior": "amount >= threshold",
                "stop_conditions": ["Stop if the target owner moved."]
            },
            "anchor": {
                "file": "src/pricing.py",
                "line": 42,
                "owner": "pricing.discounted_total"
            },
            "verification_commands": ["ripr agent verify --root . --json"],
            "regeneration_commands": ["cargo xtask ripr-pr --check"],
            "receipt": {
                "path": "target/ripr/agent/agent-receipt.json",
                "movement": "improved"
            },
            "authority_boundary": "advisory"
        })),
    }
}

fn sample_snapshot(mode: Mode) -> AnalysisSnapshot {
    AnalysisSnapshot {
        root: PathBuf::from("/workspace"),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        base: None,
        mode,
        refresh: super::super::state::RefreshMetadata::default(),
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: crate::config::LspDiagnosticProfile::Full,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        harness_facts: super::super::state::HarnessFactsOnSnapshot::NotRegistered,
        diagnostics_by_uri: BTreeMap::new().into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: false,
        seam_inventory_on_full_refresh: false,
        partial_scope: None,
        component_outcomes: Vec::new(),
        out_of_scope_test_file_findings: 0,
        owner_opt_out_findings: 0,
        unavailable_adapter: super::super::state::UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    }
}

#[test]
fn gap_diagnostic_hover_renders_the_python_stop_condition_in_plain_words() -> Result<(), String> {
    // The real producer sentence (pinned against the producer in
    // `python_repair_card`'s drift test), rendered through the hover.
    let mut diagnostic = sample_gap_diagnostic();
    if let Some(data) = diagnostic.data.as_mut() {
        data["repair_route"]["stop_conditions"] = serde_json::json!([
            "Stop if the expected value for the missing discriminator is ambiguous."
        ]);
    }
    let hover = diagnostic_hover_response(&diagnostic);
    let md = extract_markup(&hover)?;
    if !md.contains("Stop if the expected value for the missing check is ambiguous.") {
        return Err(format!("plain stop condition missing from hover:\n{md}"));
    }
    if md.contains("missing discriminator") {
        return Err(format!("jargon stop condition reached the hover:\n{md}"));
    }
    Ok(())
}

#[test]
fn gap_diagnostic_hover_projects_repair_route_with_preview_limits_first() -> Result<(), String> {
    let hover = diagnostic_hover_response(&sample_gap_diagnostic());
    let md = extract_markup(&hover)?;
    for needle in [
        "**ripr** test gap",
        "## Evidence boundary",
        "- Language: `python`",
        "- Status: `preview`",
        "Evidence: syntax-first",
        "Static limit: missing_import_graph",
        "Static limit detail: Imported owner targets were not resolved in preview mode.",
        "Action: advisory only",
        "## Gap",
        "- gap ID (for scripts): `gap:py:pricing:threshold`",
        "- state: `actionable`",
        "- authority: `advisory`",
        "## Why this matters",
        "validated ripr gap record",
        "## Repair route",
        "- route: `Add boundary assertion`",
        "- changed behavior: `amount >= threshold`",
        "- target: `tests/test_pricing.py:33`",
        "- related test: `tests/test_pricing.py::test_discount_boundary`",
        "- assertion shape: `assert price(threshold) == expected`",
        "- stop if:",
        "## Verify and receipt",
        "- verify: `ripr agent verify --root . --json`",
        "- regenerate: `cargo xtask ripr-pr --check`",
        "- receipt artifact: `target/ripr/agent/agent-receipt.json`",
        "- receipt movement: `improved`",
        "## Limits",
        "does not run analysis, mutation testing, providers, or policy gates",
        "does not edit source or generate tests",
    ] {
        if !md.contains(needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    let static_limit_index = md
        .find("Static limit: missing_import_graph")
        .ok_or_else(|| format!("missing static limit in:\n{md}"))?;
    let action_index = md
        .find("Action: advisory only")
        .ok_or_else(|| format!("missing advisory action in:\n{md}"))?;
    let route_index = md
        .find("## Repair route")
        .ok_or_else(|| format!("missing repair route in:\n{md}"))?;
    if !(static_limit_index < action_index && action_index < route_index) {
        return Err(format!(
            "preview limit must appear before action and repair route in:\n{md}"
        ));
    }
    Ok(())
}

#[test]
fn generic_diagnostic_hover_still_renders_non_gap_diagnostic_data() -> Result<(), String> {
    let hover = diagnostic_hover_response(&sample_diagnostic());
    let md = extract_markup(&hover)?;
    if md.contains("## Repair route") || md.contains("test gap") {
        return Err(format!(
            "non-gap diagnostic should not render gap hover:\n{md}"
        ));
    }
    if !md.contains("Probe:") && !md.contains("**ripr**") {
        return Err(format!("expected generic diagnostic hover in:\n{md}"));
    }
    Ok(())
}

/// A scope or budget limitation is not an exposure finding: its hover must
/// keep the stable diagnostic code in the header instead of claiming an
/// `unknown`-class finding (#9367 review).
#[test]
fn limitation_diagnostic_hover_keeps_its_code_instead_of_finding_unknown() -> Result<(), String> {
    let mut diagnostic = sample_diagnostic();
    diagnostic.code = Some(NumberOrString::String(
        "ripr-diagnostic-budget-omitted".to_string(),
    ));
    diagnostic.message =
        "Some current diagnostics were omitted; re-run with --verbose.".to_string();
    let hover = diagnostic_hover_response(&diagnostic);
    let md = extract_markup(&hover)?;
    if md.contains("finding: unknown") || md.contains("finding:") {
        return Err(format!(
            "limitation diagnostic must not masquerade as a finding:\n{md}"
        ));
    }
    if !md.contains("`ripr-diagnostic-budget-omitted`") {
        return Err(format!(
            "limitation diagnostic hover must keep its stable code:\n{md}"
        ));
    }
    Ok(())
}

/// FIX #1617 slice 2: typed regeneration specs render an execution-mode
/// marker before the legacy display strings, and the legacy lines stay
/// for human parity.
#[test]
fn gap_diagnostic_hover_renders_typed_regeneration_spec_modes() -> Result<(), String> {
    let mut diagnostic = sample_gap_diagnostic();
    let data = diagnostic
        .data
        .as_mut()
        .ok_or("gap diagnostic must carry data")?;
    let object = data
        .as_object_mut()
        .ok_or("gap diagnostic data must be an object")?;
    object.insert(
        "regeneration_command_specs".to_string(),
        serde_json::json!([
            {
                "command_id": "ripr:reports:gap-ledger",
                "role": "regeneration",
                "execution_mode": "direct",
                "human_display": "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md"
            },
            {
                "command_id": "ripr:check:repo-exposure",
                "role": "regeneration",
                "execution_mode": "shell_required",
                "human_display": "ripr check --root /workspace --mode instant --format repo-exposure-json > /workspace/target/ripr/reports/repo-exposure.json"
            }
        ]),
    );

    let hover = diagnostic_hover_response(&diagnostic);
    let md = extract_markup(&hover)?;
    let direct = "- regenerate (direct): `ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md`";
    let shell_required = "- regenerate (shell_required): `ripr check --root /workspace --mode instant --format repo-exposure-json > /workspace/target/ripr/reports/repo-exposure.json`";
    let legacy = "- regenerate: `cargo xtask ripr-pr --check`";
    for needle in [direct, shell_required, legacy] {
        if !md.contains(needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    let direct_index = md
        .find(direct)
        .ok_or_else(|| format!("missing direct marker in:\n{md}"))?;
    let shell_index = md
        .find(shell_required)
        .ok_or_else(|| format!("missing shell_required marker in:\n{md}"))?;
    let legacy_index = md
        .find(legacy)
        .ok_or_else(|| format!("missing legacy regenerate line in:\n{md}"))?;
    if direct_index > legacy_index || shell_index > legacy_index {
        return Err(format!(
            "typed spec markers must precede the legacy lines in:\n{md}"
        ));
    }
    Ok(())
}

/// FIX (round-1 review): the marker contract must hold for a real
/// serialized `CommandSpec`, not only hand-built JSON — the hover reads
/// the serde field names (`human_display`, `execution_mode`) exactly as
/// the domain type serializes them.
#[test]
fn gap_diagnostic_hover_recognizes_serialized_command_spec() -> Result<(), String> {
    let spec = crate::agent::command_specs::report_regeneration_command_spec_from_display(
        "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md",
        std::path::Path::new("."),
    )
    .ok_or("canonical gap-ledger route was not recoverable")?;
    let serialized = serde_json::to_value(&spec)
        .map_err(|error| format!("serialize command spec failed: {error}"))?;
    if serialized.get("human_display").and_then(string_value) != Some(spec.display.as_str()) {
        return Err(format!(
            "serialized spec must expose the display as `human_display`: {serialized}"
        ));
    }
    if serialized.get("execution_mode").and_then(string_value) != Some("direct") {
        return Err(format!(
            "serialized spec must expose `execution_mode` as a string: {serialized}"
        ));
    }

    let mut diagnostic = sample_gap_diagnostic();
    let data = diagnostic
        .data
        .as_mut()
        .ok_or("gap diagnostic must carry data")?;
    let object = data
        .as_object_mut()
        .ok_or("gap diagnostic data must be an object")?;
    object.insert(
        "regeneration_command_specs".to_string(),
        serde_json::json!([serialized]),
    );

    let hover = diagnostic_hover_response(&diagnostic);
    let md = extract_markup(&hover)?;
    let marker = format!("- regenerate (direct): `{}`", spec.display);
    if !md.contains(&marker) {
        return Err(format!(
            "missing serialized-spec marker {marker:?} in:\n{md}"
        ));
    }
    Ok(())
}

pub(super) fn unique_hover_root(label: &str) -> Result<PathBuf, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system time before epoch: {err}"))?;
    Ok(std::env::temp_dir().join(format!(
        "ripr-lsp-hover-{label}-{}-{}",
        std::process::id(),
        now.as_nanos()
    )))
}

fn write_first_action_report(root: &Path, report_root: &str, seam_id: &str) -> Result<(), String> {
    write_first_action_report_titled(
        root,
        report_root,
        seam_id,
        "Add equality-boundary discriminator test",
    )
}

fn write_first_action_report_titled(
    root: &Path,
    report_root: &str,
    seam_id: &str,
    title: &str,
) -> Result<(), String> {
    let report_path = root.join(DEFAULT_FIRST_USEFUL_ACTION_OUT);
    let parent = report_path
        .parent()
        .ok_or_else(|| format!("missing parent for {}", report_path.display()))?;
    fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
    let report = serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "first_useful_action",
        "root": report_root,
        "status": "actionable",
        "audience": "developer",
        "action_kind": "write_focused_test",
        "title": title,
        "selected": {
            "seam_id": seam_id,
            "path": "src/pricing.rs",
            "line": 88,
            "missing_discriminator": "discount_threshold (equality boundary)"
        },
        "target": {
            "file": "tests/pricing.rs",
            "related_test": "tests/pricing.rs::below_threshold_has_no_discount"
        },
        "commands": {
            "verify": "ripr agent verify --root . --json",
            "receipt": "ripr agent receipt --root . --json"
        },
        "warnings": []
    });
    fs::write(&report_path, format!("{report}\n"))
        .map_err(|err| format!("write {}: {err}", report_path.display()))
}

fn extract_markup(hover: &Hover) -> Result<&str, String> {
    match &hover.contents {
        HoverContents::Markup(content) => Ok(content.value.as_str()),
        other => Err(format!("expected MarkupContent, got {other:?}")),
    }
}

// #9929: the seam hover's Strong/Weak evidence lists, evidence stage lines
// and missing-discriminator reasons spell the producer marker in words;
// embedded source text with the token is left alone.
#[test]
fn reachable_unrevealed_hover_states_reach_conservatively() -> Result<(), String> {
    let mut seam = weakly_gripped_classified();
    seam.class = SeamGripClass::ReachableUnrevealed;
    let hover = classified_seam_hover_response(&seam, &sample_diagnostic(), None);
    let md = extract_markup(&hover)?;
    for needle in [
        "Tests appear to reach this code, but nothing found would notice a change",
        "tests appear to reach this code, but no check that would notice a change was found.",
    ] {
        if !md.contains(needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    if md.contains("Tests run this code") || md.contains("tests reach this code") {
        return Err(format!("hover states reach as fact:\n{md}"));
    }
    Ok(())
}

#[test]
fn seam_hover_labels_an_error_variant_as_a_value_or_check_not_an_input() -> Result<(), String> {
    let mut seam = weakly_gripped_classified();
    seam.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "PricingError::Boundary".to_string(),
        reason: "no test asserts this error variant".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    let hover = classified_seam_hover_response(&seam, &sample_diagnostic(), None);
    let md = extract_markup(&hover)?;
    for needle in [
        "## Missing value or check",
        "- `PricingError::Boundary` \u{2014} no test asserts this error variant",
        "- missing value or check `PricingError::Boundary`:",
    ] {
        if !md.contains(needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    if md.contains("test input") {
        return Err(format!("an error variant is not a test input:\n{md}"));
    }
    Ok(())
}

#[test]
fn seam_hover_spells_the_unconfirmed_observation_in_words() -> Result<(), String> {
    let mut seam = weakly_gripped_classified();
    seam.evidence.observe = stage(
        StageState::Yes,
        "assertion reads the value (observation_unverified)",
    );
    seam.evidence.discriminate = stage(
        StageState::Weak,
        "changed value never named (observation_unverified)",
    );
    seam.evidence.missing_discriminators = vec![
        MissingDiscriminatorFact {
            value: "a".to_string(),
            reason: "input unexecuted (observation_unverified)".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        },
        MissingDiscriminatorFact {
            value: "b".to_string(),
            reason: "missing proof: `raise ValueError(\"observation_unverified\")`.".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        },
    ];
    let hover = classified_seam_hover_response(&seam, &sample_diagnostic(), None);
    let md = extract_markup(&hover)?;
    if md.contains("(observation_unverified)") {
        return Err(format!("seam hover kept the producer marker:\n{md}"));
    }
    for needle in [
        "- observation yes: assertion reads the value\n",
        "- discrimination weak: changed value never named\n",
        "* observation yes: assertion reads the value\n",
        "- missing value or check `a`: input unexecuted\n",
        "`raise ValueError(\"observation_unverified\")`.",
    ] {
        if !md.contains(needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    Ok(())
}

#[test]
fn given_seam_diagnostic_when_hover_is_requested_then_hover_renders_grip_evidence_path()
-> Result<(), String> {
    let seam = weakly_gripped_classified();
    let diagnostic = sample_diagnostic();
    let hover = classified_seam_hover_response(&seam, &diagnostic, None);
    let md = extract_markup(&hover)?;
    for needle in [
        "changed behavior",
        "amount >= discount_threshold",
        "## How well tests check this",
        "Tests only loosely check this",
        "## Why this diagnostic?",
        "the tests found check this loosely, or a specific value or check is missing.",
        "Strong evidence:",
        "Weak / missing evidence:",
        "Recommended next move:",
        "## Evidence",
        "reach yes:",
        "activation yes:",
        "propagation yes:",
        "observation yes:",
        "discrimination weak:",
    ] {
        if !md.contains(needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    // #10695: static evidence is not stated as a test outcome.
    if md.contains("would not notice") {
        return Err(format!("hover predicts a test outcome:\n{md}"));
    }
    // #10695: no internal jargon or machine class names in hover prose.
    for banned in [
        "Grip",
        "grip class",
        "behavioral seam",
        "weakly_gripped",
        "Missing discriminator",
        "missing discriminator",
    ] {
        if md.contains(banned) {
            return Err(format!("hover prose leaks {banned:?}:\n{md}"));
        }
    }
    Ok(())
}

#[test]
fn given_weakly_gripped_boundary_when_hover_is_rendered_then_missing_boundary_discriminator_is_shown()
-> Result<(), String> {
    let seam = weakly_gripped_classified();
    let diagnostic = sample_diagnostic();
    let hover = classified_seam_hover_response(&seam, &diagnostic, None);
    let md = extract_markup(&hover)?;
    if !md.contains("## Missing value or check") {
        return Err(format!("missing section header in:\n{md}"));
    }
    if !md.contains("discount_threshold (equality boundary)") {
        return Err(format!("missing boundary value in:\n{md}"));
    }
    if !md.contains("missing value or check `discount_threshold (equality boundary)`") {
        return Err(format!("missing classification explanation in:\n{md}"));
    }
    if !md.contains("## Next step") {
        return Err(format!("missing next-step in:\n{md}"));
    }
    if !md.contains("equality boundary") {
        return Err(format!(
            "next-step should mention the equality boundary in:\n{md}"
        ));
    }
    Ok(())
}

#[test]
fn given_seam_with_related_tests_when_hover_is_rendered_then_oracle_kind_and_strength_appear()
-> Result<(), String> {
    let seam = weakly_gripped_classified();
    let diagnostic = sample_diagnostic();
    let hover = classified_seam_hover_response(&seam, &diagnostic, None);
    let md = extract_markup(&hover)?;
    if !md.contains("## Related tests") {
        return Err(format!("missing related-tests section in:\n{md}"));
    }
    if !md.contains("tests/pricing.rs:12") {
        return Err(format!("missing related test location in:\n{md}"));
    }
    if !md.contains("below_threshold_has_no_discount") {
        return Err(format!("missing related test name in:\n{md}"));
    }
    if !md.contains("exact_value / strong") {
        return Err(format!("missing oracle kind/strength in:\n{md}"));
    }
    Ok(())
}

/// A spot with no bounded repair has no file, name or shape to suggest, and
/// the hover does not print the machine value that says so.
#[test]
fn given_seam_without_a_repair_when_hovered_then_no_empty_test_shape_is_shown() -> Result<(), String>
{
    let mut seam = weakly_gripped_classified();
    seam.class = SeamGripClass::Opaque;
    let hover = classified_seam_hover_response(&seam, &sample_diagnostic(), None);
    let md = extract_markup(&hover)?;
    if md.contains("not_applicable") || md.contains("## Suggested test shape") {
        return Err(format!("an empty test suggestion is shown:\n{md}"));
    }
    Ok(())
}

#[test]
fn given_seam_hover_when_rendered_then_suggested_test_shape_is_visible() -> Result<(), String> {
    let seam = weakly_gripped_classified();
    let diagnostic = sample_diagnostic();
    let hover = classified_seam_hover_response(&seam, &diagnostic, None);
    let md = extract_markup(&hover)?;
    for needle in [
        "## Suggested test shape",
        "- file: `tests/pricing.rs`",
        "- name: `discounted_total_boundary_test`",
        "- candidate value: `discount_threshold (equality boundary)`",
        "- assertion shape: assert_eq!(discounted_total",
        "  (replace each /* ... */ comment with a real value from your test before using it; the expected value is what the change is meant to produce; if the code produces something else, report it instead of asserting it)",
    ] {
        if !md.contains(needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    if md.contains("assertion template") {
        return Err(format!(
            "placeholder assertion must not be labelled a template:\n{md}"
        ));
    }
    Ok(())
}

/// #20774: a drafted literal is what the code returns today, and the hover says
/// what to do when the change is not meant to give it.
#[test]
fn seam_hover_puts_the_drafted_note_under_a_drafted_literal() -> Result<(), String> {
    let mut seam = weakly_gripped_classified();
    seam.evidence
        .missing_discriminators
        .first_mut()
        .ok_or("the fixture seam has a missing discriminator")?
        .drafted_boundary = Some(crate::domain::DraftedBoundaryAssertion {
        arguments: vec!["100".to_string(), "100".to_string()],
        expected: Some("90".to_string()),
    });
    let hover = classified_seam_hover_response(&seam, &sample_diagnostic(), None);
    let md = extract_markup(&hover)?;
    let drafted = format!(
        "- assertion shape: assert_eq!(discounted_total(100, 100), 90)\n  ({})",
        crate::output::placeholder_assertion::DRAFTED_ASSERTION_NOTE
    );
    if !md.contains(&drafted) || !drafted.contains("stop and report it") {
        return Err(format!("missing {drafted:?} in:\n{md}"));
    }
    Ok(())
}

#[test]
fn given_seam_hover_with_snapshot_when_rendered_then_verify_and_receipt_commands_match_mode()
-> Result<(), String> {
    let seam = weakly_gripped_classified();
    let diagnostic = sample_diagnostic();
    let snapshot = sample_snapshot(Mode::Ready);
    let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
    let md = extract_markup(&hover)?;
    // #3999/#4001: every handoff command binds the snapshot's selected
    // workspace root — `--root` and the redirect target alike — never
    // the language-server process working directory.
    let workspace = snapshot.root.to_string_lossy();
    let root = loop_commands::shell_arg(&loop_commands::bound_root(&workspace));
    let anchored = |tail: &str| {
        loop_commands::shell_arg(&loop_commands::anchored_redirect_target(&workspace, tail))
    };
    for needle in [
        "## Handoff, verify, and receipt commands".to_string(),
        format!("- packet: `ripr agent packet --root {root} --seam-id"),
        format!("- brief: `ripr agent brief --root {root} --seam-id"),
        format!(
            "- before snapshot (run before adding the test): `ripr pilot --root {root} --mode ready`"
        ),
        format!(
            "- after snapshot: `ripr check --root {root} --mode ready --format repo-exposure-json > "
        ),
        format!(
            "- verify: `ripr agent verify --root {root} --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json --out "
        ),
        format!(
            "ripr agent receipt --root {root} --verify-json target/ripr/agent/agent-verify.json --seam-id"
        ),
        "--json --out target/ripr/agent/agent-receipt.json".to_string(),
        "--json --out target/ripr/agent/agent-packet.json`".to_string(),
        "--json --out target/ripr/agent/agent-brief.json`".to_string(),
        format!(
            "--format repo-exposure-json > {}",
            anchored("target/ripr/pilot/after.repo-exposure.json")
        ),
        "--json --out target/ripr/agent/agent-verify.json`".to_string(),
    ] {
        if !md.contains(&needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    // Discriminator: the process working directory is not the
    // workspace, and no handoff command may name it.
    let process_root = loop_commands::bound_root(".");
    if process_root != loop_commands::bound_root(&workspace) && md.contains(&process_root) {
        return Err(format!("hover named the process working directory:\n{md}"));
    }
    Ok(())
}

#[test]
fn given_matching_first_action_report_when_hover_is_rendered_then_hover_projects_action()
-> Result<(), String> {
    let root = unique_hover_root("matching-action")?;
    let seam = weakly_gripped_classified();
    let seam_id = seam.seam.id().as_str().to_string();
    write_first_action_report(&root, ".", &seam_id)?;
    let diagnostic = sample_diagnostic();
    let mut snapshot = sample_snapshot(Mode::Ready);
    snapshot.root = root.clone();
    let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
    let md = extract_markup(&hover)?;
    for needle in [
        "## First useful action",
        "- status: `actionable`",
        "- action: `write_focused_test`",
        "- title: Add equality-boundary discriminator test",
        "- location: `src/pricing.rs:88`",
        "- missing value or check: `discount_threshold (equality boundary)`",
        "- target: `tests/pricing.rs`",
        "- related test: `tests/pricing.rs::below_threshold_has_no_discount`",
    ] {
        if !md.contains(needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    // #4001: the recorded `--root .` commands name the selected workspace
    // root, so a copy pasted in any directory runs against this workspace.
    let bound = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ));
    for needle in [
        format!("- verify: `ripr agent verify --root {bound} --json`"),
        format!("- receipt: `ripr agent receipt --root {bound} --json`"),
    ] {
        if !md.contains(&needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    if md.contains("--root . ") {
        return Err(format!("hover prints a portable root:\n{md}"));
    }
    fs::remove_dir_all(root).map_err(|err| format!("remove temp hover root: {err}"))?;
    Ok(())
}

/// #4001: a recorded command that names another root, or is not a safe
/// payload, is not shown, and the hover says so instead of printing it.
#[test]
fn first_action_command_that_cannot_be_bound_is_withheld() -> Result<(), String> {
    let root = unique_hover_root("withheld-action-command")?;
    let seam = weakly_gripped_classified();
    let seam_id = seam.seam.id().as_str().to_string();
    write_first_action_report_with_commands(
        &root,
        ".",
        &seam_id,
        "ripr agent verify --root ../elsewhere --json",
        "ripr agent receipt --root . --json; echo injected",
    )?;
    let diagnostic = sample_diagnostic();
    let mut snapshot = sample_snapshot(Mode::Ready);
    snapshot.root = root.clone();
    let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
    let md = extract_markup(&hover)?;
    let withheld = "not shown: the recorded command cannot be bound to this workspace root";
    for needle in [
        format!("- verify: {withheld}"),
        format!("- receipt: {withheld}"),
    ] {
        if !md.contains(&needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    if md.contains("elsewhere") || md.contains("injected") {
        return Err(format!("hover prints a withheld command:\n{md}"));
    }
    fs::remove_dir_all(root).map_err(|err| format!("remove temp hover root: {err}"))?;
    Ok(())
}

/// [`write_first_action_report`] with other recorded commands.
fn write_first_action_report_with_commands(
    root: &Path,
    report_root: &str,
    seam_id: &str,
    verify: &str,
    receipt: &str,
) -> Result<(), String> {
    write_first_action_report(root, report_root, seam_id)?;
    let report_path = root.join(DEFAULT_FIRST_USEFUL_ACTION_OUT);
    let text = fs::read_to_string(&report_path).map_err(|err| format!("read report: {err}"))?;
    let mut report: Value =
        serde_json::from_str(&text).map_err(|err| format!("parse report: {err}"))?;
    report["commands"]["verify"] = Value::String(verify.to_string());
    report["commands"]["receipt"] = Value::String(receipt.to_string());
    fs::write(&report_path, report.to_string()).map_err(|err| format!("write report: {err}"))
}

#[test]
fn given_wrong_root_or_seam_first_action_report_when_hover_is_rendered_then_action_is_ignored()
-> Result<(), String> {
    let matching_seam = weakly_gripped_classified();
    let matching_seam_id = matching_seam.seam.id().as_str().to_string();
    for (label, report_root, seam_id) in [
        ("wrong-root", "other-workspace", matching_seam_id.as_str()),
        ("wrong-seam", ".", "deadbeef00000000"),
    ] {
        let root = unique_hover_root(label)?;
        let seam = weakly_gripped_classified();
        write_first_action_report(&root, report_root, seam_id)?;
        let diagnostic = sample_diagnostic();
        let mut snapshot = sample_snapshot(Mode::Ready);
        snapshot.root = root.clone();
        let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
        let md = extract_markup(&hover)?;
        if md.contains("## First useful action") {
            return Err(format!("{label} should fail closed, got:\n{md}"));
        }
        fs::remove_dir_all(root).map_err(|err| format!("remove temp hover root: {err}"))?;
    }
    Ok(())
}

#[test]
fn given_seam_hover_when_rendered_then_static_limits_are_explicit() -> Result<(), String> {
    let seam = weakly_gripped_classified();
    let diagnostic = sample_diagnostic();
    let hover = classified_seam_hover_response(&seam, &diagnostic, None);
    let md = extract_markup(&hover)?;
    for needle in [
        "## Limits",
        "Static evidence only; this hover does not run mutation testing or prove runtime adequacy.",
        "Suggested assertions are work-order guidance, not generated tests or source edits.",
    ] {
        if !md.contains(needle) {
            return Err(format!("missing {needle:?} in:\n{md}"));
        }
    }
    Ok(())
}

#[test]
fn given_lsp_hover_with_related_tests_when_rendered_then_relation_reason_is_visible()
-> Result<(), String> {
    // Pin the terse trailing tag format chosen for hover:
    //   `test_name — oracle_kind/oracle_strength · reason/confidence`.
    let seam = weakly_gripped_classified();
    let diagnostic = sample_diagnostic();
    let hover = classified_seam_hover_response(&seam, &diagnostic, None);
    let md = extract_markup(&hover)?;
    if !md.contains("· direct_owner_call / high") {
        return Err(format!("hover should carry terse relation tag; got:\n{md}"));
    }
    Ok(())
}

#[test]
fn seam_hover_class_reason_covers_each_grip_class() -> Result<(), String> {
    let mut seam = weakly_gripped_classified();
    for class in SeamGripClass::ALL {
        seam.class = class;
        let reason = seam_class_reason(&seam);
        if reason.is_empty() {
            return Err(format!("missing reason for {}", class.as_str()));
        }
    }
    Ok(())
}

#[test]
fn strongly_gripped_seam_hover_explains_when_no_gap_evidence_is_recorded() -> Result<(), String> {
    let mut seam = weakly_gripped_classified();
    seam.class = SeamGripClass::StronglyGripped;
    seam.evidence.discriminate = stage(StageState::Yes, "Exact boundary assertion exists");
    seam.evidence.missing_discriminators.clear();
    let diagnostic = sample_diagnostic();
    let hover = classified_seam_hover_response(&seam, &diagnostic, None);
    let md = extract_markup(&hover)?;
    if !md.contains("no weak or missing stage evidence recorded") {
        return Err(format!("expected no-gap explanation in:\n{md}"));
    }
    Ok(())
}

#[test]
fn ungripped_seam_hover_explains_when_no_yes_stage_evidence_is_recorded() -> Result<(), String> {
    let mut seam = weakly_gripped_classified();
    seam.class = SeamGripClass::Ungripped;
    seam.evidence.reach = stage(StageState::No, "No related test reaches discounted_total");
    seam.evidence.activate = stage(StageState::No, "No activation evidence recorded");
    seam.evidence.propagate = stage(StageState::No, "No propagation evidence recorded");
    seam.evidence.observe = stage(StageState::No, "No observation evidence recorded");
    seam.evidence.discriminate = stage(StageState::No, "No discriminator evidence recorded");
    seam.evidence.missing_discriminators.clear();
    let diagnostic = sample_diagnostic();
    let hover = classified_seam_hover_response(&seam, &diagnostic, None);
    let md = extract_markup(&hover)?;
    if !md.contains("no yes-stage evidence recorded in the current snapshot") {
        return Err(format!("expected no-yes-stage explanation in:\n{md}"));
    }
    Ok(())
}

#[test]
fn opaque_seam_hover_advises_inspecting_static_limitation() -> Result<(), String> {
    let mut seam = weakly_gripped_classified();
    seam.class = SeamGripClass::Opaque;
    let diagnostic = sample_diagnostic();
    let hover = classified_seam_hover_response(&seam, &diagnostic, None);
    let md = extract_markup(&hover)?;
    if !md.contains("Inspect the static limitation") {
        return Err(format!("expected opaque next-step text in:\n{md}"));
    }
    Ok(())
}

#[test]
fn unknown_class_seam_hover_advises_inspecting_static_limitation() -> Result<(), String> {
    let mut seam = weakly_gripped_classified();
    seam.class = SeamGripClass::ActivationUnknown;
    let diagnostic = sample_diagnostic();
    let hover = classified_seam_hover_response(&seam, &diagnostic, None);
    let md = extract_markup(&hover)?;
    let next_step = md
        .split("## Next step")
        .nth(1)
        .ok_or_else(|| format!("missing Next step section in unknown-class hover:\n{md}"))?;
    if !next_step
        .contains("Inspect the static limitation: helper, macro, or fixture that hides evidence.")
    {
        return Err(format!(
            "unknown-class next-step should inspect the static limitation:\n{md}"
        ));
    }
    if next_step.contains("Add an exact-value assertion") {
        return Err(format!(
            "unknown-class next-step must not advise adding an assertion:\n{md}"
        ));
    }
    Ok(())
}

#[test]
fn unknown_class_seam_hover_omits_brief_handoff_and_keeps_packet() -> Result<(), String> {
    let mut seam = weakly_gripped_classified();
    seam.class = SeamGripClass::ActivationUnknown;
    let diagnostic = sample_diagnostic();
    let snapshot = sample_snapshot(Mode::Ready);
    let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
    let md = extract_markup(&hover)?;
    let handoff = md
        .split("## Handoff, verify, and receipt commands")
        .nth(1)
        .ok_or_else(|| format!("missing Handoff section in unknown-class hover:\n{md}"))?;
    if !handoff.contains("- packet: `ripr agent packet --root") {
        return Err(format!(
            "unknown-class hover must keep the packet handoff:\n{md}"
        ));
    }
    if handoff.contains("- brief:") {
        return Err(format!(
            "unknown-class hover must omit the brief handoff:\n{md}"
        ));
    }
    Ok(())
}

#[test]
fn ordinary_seam_hover_still_offers_brief_handoff() -> Result<(), String> {
    let seam = weakly_gripped_classified();
    let diagnostic = sample_diagnostic();
    let snapshot = sample_snapshot(Mode::Ready);
    let hover = classified_seam_hover_response(&seam, &diagnostic, Some(&snapshot));
    let md = extract_markup(&hover)?;
    let handoff = md
        .split("## Handoff, verify, and receipt commands")
        .nth(1)
        .ok_or_else(|| format!("missing Handoff section in ordinary-seam hover:\n{md}"))?;
    if !handoff.contains("- brief: `ripr agent brief --root") {
        return Err(format!(
            "ordinary gap-class hover must keep the brief handoff:\n{md}"
        ));
    }
    if !handoff.contains("- packet: `ripr agent packet --root") {
        return Err(format!(
            "ordinary gap-class hover must keep the packet handoff:\n{md}"
        ));
    }
    Ok(())
}

/// #17514: the first-useful-action title is free text from a report file in
/// the analyzed repository. It must read as prose in the hover without
/// rendering a live link or image, and an ordinary title must not change.
#[test]
fn first_action_title_with_link_syntax_renders_no_live_link() -> Result<(), String> {
    use pulldown_cmark::{Event, Parser, Tag};

    let title = "Add test [docs](https://evil.example) ![i](https://evil.example/i.png) <https://evil.example/a>";
    let root = unique_hover_root("hostile-action-title")?;
    let seam = weakly_gripped_classified();
    let seam_id = seam.seam.id().as_str().to_string();
    write_first_action_report_titled(&root, ".", &seam_id, title)?;
    let mut snapshot = sample_snapshot(Mode::Ready);
    snapshot.root = root.clone();
    let hover = classified_seam_hover_response(&seam, &sample_diagnostic(), Some(&snapshot));
    let md = extract_markup(&hover)?;
    fs::remove_dir_all(&root).map_err(|err| format!("remove temp hover root: {err}"))?;
    let title_line = md
        .lines()
        .find(|line| line.starts_with("- title: "))
        .ok_or_else(|| format!("hover has no title line:\n{md}"))?;
    if !title_line.contains("Add test") || !title_line.contains("evil.example") {
        return Err(format!(
            "the title text must stay readable, got {title_line:?}"
        ));
    }
    for event in Parser::new(md) {
        if let Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) = event {
            return Err(format!("hover renders a live link to {dest_url}:\n{md}"));
        }
    }
    Ok(())
}

/// #17514: the changed expression, observed values, missing values and
/// related test names come from the analyzed repository's source text. A
/// backtick in one of them must not close its code span and render the rest
/// of the value as a live link in the editor hover.
#[test]
fn repository_text_with_backticks_stays_inside_one_hover_code_span() -> Result<(), String> {
    use pulldown_cmark::{Event, Parser, Tag};

    let expression = "name == \"a`[x](https://evil.example)`\"";
    let value = "b``![i](https://evil.example/i.png)``";
    let mut entry = weakly_gripped_classified();
    entry.seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        42,
        88,
        expression,
        RequiredDiscriminator::BoundaryValue {
            description: expression.to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry.evidence.missing_discriminators[0].value = value.to_string();
    if let Some(fact) = entry.evidence.observed_values.first_mut() {
        fact.value = value.to_string();
    }
    let md = classified_seam_hover_markdown(&entry, None);
    let mut code = Vec::new();
    for event in Parser::new(&md) {
        match event {
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                return Err(format!("hover renders a live link to {dest_url}:\n{md}"));
            }
            Event::Code(text) => code.push(text.to_string()),
            _ => {}
        }
    }
    for wanted in [expression, value] {
        if !code.iter().any(|span| span == wanted) {
            return Err(format!(
                "{wanted:?} is not one code span in {code:?}:\n{md}"
            ));
        }
    }
    Ok(())
}
