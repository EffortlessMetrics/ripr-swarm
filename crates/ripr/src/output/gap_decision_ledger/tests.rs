#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use std::fs;
use std::path::Path;

mod python_repair_card_inventory;
use python_repair_card_inventory::RepairCardAlignment::{
    self, ChangedSinkToken, Direct, DirectThroughModule, FamilySelection, NoStrongOracle,
    Orthogonal,
};
use python_repair_card_inventory::{REPAIR_CARDS_FILE, parse_repair_cards_file};

fn corpus() -> String {
    include_str!("../../../../../fixtures/gap-decision-ledger/corpus.json").to_string()
}

fn python_static_limit_check_output() -> String {
    include_str!("../../../../../fixtures/python_dynamic_dispatch_limit/expected/check.json")
        .to_string()
}

fn python_dynamic_import_static_limit_check_output() -> String {
    include_str!("../../../../../fixtures/python_dynamic_import_limit/expected/check.json")
        .to_string()
}

fn python_wrong_owner_check_output() -> String {
    include_str!(
        "../../../../../fixtures/python_adversarial_same_method_other_class/expected/check.json"
    )
    .to_string()
}

fn python_boundary_gap_check_output() -> String {
    include_str!("../../../../../fixtures/python_boundary_gap/expected/check.json").to_string()
}

/// Compares the observed Python repair cards per fixture and alignment
/// category with each fixture's own `repair_cards.toml` (#18468), naming
/// every fixture whose cards and file disagree.
///
/// `files` holds one entry per fixture that has the file: its parsed rows,
/// or why the file was refused. A fixture with cards and no file, and a file
/// naming a category its fixture does not carry, are both drift.
fn python_repair_card_inventory_drift(
    files: &BTreeMap<String, Result<BTreeMap<RepairCardAlignment, usize>, String>>,
    observed: &BTreeMap<(String, RepairCardAlignment), usize>,
) -> Result<(), String> {
    let mut problems = Vec::new();
    for (fixture, file) in files {
        if let Err(error) = file {
            problems.push(format!(
                "fixtures/{fixture}/{REPAIR_CARDS_FILE} is not a usable inventory: {error}"
            ));
        }
    }
    for ((fixture, category), count) in observed {
        let table = format!("[[card]] alignment = \"{category:?}\" count = {count}");
        match files.get(fixture) {
            None => problems.push(format!(
                "fixture `{fixture}` carries {count} {category:?} repair card(s) but has no fixtures/{fixture}/{REPAIR_CARDS_FILE}; add it with {table}"
            )),
            // The refused file is already named above.
            Some(Err(_)) => {}
            Some(Ok(rows)) => match rows.get(category) {
                None => problems.push(format!(
                    "fixture `{fixture}` carries {count} {category:?} repair card(s) but its {REPAIR_CARDS_FILE} has no such table; add {table}"
                )),
                Some(row) if row != count => problems.push(format!(
                    "fixture `{fixture}` carries {count} {category:?} repair card(s) but its {REPAIR_CARDS_FILE} says {row}"
                )),
                Some(_) => {}
            },
        }
    }
    for (fixture, file) in files {
        for (category, row) in file.iter().flatten() {
            if !observed.contains_key(&(fixture.clone(), *category)) {
                problems.push(format!(
                    "fixtures/{fixture}/{REPAIR_CARDS_FILE} pins {row} {category:?} repair card(s) but the fixture carries none; remove or correct the table"
                ));
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Python repair-card inventory drift (fixtures/python*/{REPAIR_CARDS_FILE}):\n{}",
            problems.join("\n")
        ))
    }
}

#[test]
fn python_repair_card_inventory_drift_names_each_disagreeing_fixture() -> Result<(), String> {
    let mut files: BTreeMap<String, Result<BTreeMap<RepairCardAlignment, usize>, String>> = [
        ("python_a", Direct, 1),
        ("python_b", Orthogonal, 2),
        ("python_c", NoStrongOracle, 1),
    ]
    .into_iter()
    .map(|(fixture, category, count)| {
        (fixture.to_string(), Ok(BTreeMap::from([(category, count)])))
    })
    .collect();
    let mut observed: BTreeMap<(String, RepairCardAlignment), usize> = files
        .iter()
        .flat_map(|(fixture, rows)| {
            rows.iter()
                .flatten()
                .map(|(category, count)| ((fixture.clone(), *category), *count))
        })
        .collect();
    python_repair_card_inventory_drift(&files, &observed)?;

    // A new card without a file, a changed count, a category move, a stale
    // table and a refused file are each named for their own fixture.
    observed.insert(("python_d".to_string(), FamilySelection), 1);
    observed.insert(("python_b".to_string(), Orthogonal), 3);
    observed.remove(&("python_c".to_string(), NoStrongOracle));
    observed.insert(("python_c".to_string(), DirectThroughModule), 1);
    observed.insert(("python_e".to_string(), Direct), 1);
    files.insert("python_e".to_string(), parse_repair_cards_file(""));
    files.insert("python_f".to_string(), parse_repair_cards_file(""));
    let error = python_repair_card_inventory_drift(&files, &observed)
        .err()
        .unwrap_or_default();
    assert!(
        error.contains(
            "`python_d` carries 1 FamilySelection repair card(s) but has no fixtures/python_d/repair_cards.toml"
        ),
        "{error}"
    );
    assert!(
        error.contains(
            "`python_b` carries 3 Orthogonal repair card(s) but its repair_cards.toml says 2"
        ),
        "{error}"
    );
    assert!(
        error.contains(
            "`python_c` carries 1 DirectThroughModule repair card(s) but its repair_cards.toml has no such table"
        ),
        "{error}"
    );
    assert!(
        error.contains(
            "fixtures/python_c/repair_cards.toml pins 1 NoStrongOracle repair card(s) but the fixture carries none"
        ),
        "{error}"
    );
    // An empty file is refused whether or not its fixture carries a card.
    for fixture in ["python_e", "python_f"] {
        assert!(
            error.contains(&format!(
                "fixtures/{fixture}/repair_cards.toml is not a usable inventory: lists no [[card]] table"
            )),
            "{error}"
        );
    }
    assert!(!error.contains("python_a"), "{error}");
    Ok(())
}

#[test]
fn python_repair_cards_file_refuses_rows_that_pin_nothing() -> Result<(), String> {
    let rows = parse_repair_cards_file(
        "[[card]]\nalignment = \"FamilySelection\"\ncount = 2\n\n[[card]]\nalignment = \"NoStrongOracle\"\ncount = 1\n",
    )?;
    assert_eq!(
        rows,
        BTreeMap::from([(FamilySelection, 2), (NoStrongOracle, 1)])
    );
    for (text, reason) in [
        ("", "lists no [[card]] table"),
        ("card = []\n", "lists no [[card]] table"),
        ("[[card]]\nalignment = \"Direct\"\ncount = 0\n", "count = 0"),
        (
            "[[card]]\nalignment = \"Direct\"\ncount = 1\n[[card]]\nalignment = \"Direct\"\ncount = 1\n",
            "listed twice",
        ),
        (
            "[[card]]\nalignment = \"Sideways\"\ncount = 1\n",
            "unknown variant",
        ),
        (
            "[[card]]\nalignment = \"Direct\"\ncount = 1\nnote = \"x\"\n",
            "unknown field",
        ),
        ("[[card]]\nalignment = \"Direct\"\n", "missing field"),
    ] {
        let error = parse_repair_cards_file(text).err().unwrap_or_default();
        assert!(error.contains(reason), "{text:?}: {error}");
    }
    Ok(())
}

fn require_one_record_per_python_repair_card(
    records: &[GapRecord],
    source_ids: &BTreeSet<String>,
    fixture: &str,
) -> Result<(), String> {
    for record in records.iter().filter(|record| {
        record.language == "python"
            && record.gap_state == "actionable"
            && record.static_limit_kind.as_deref() == Some("python_preview")
            && record.repair_route.is_some()
    }) {
        if !source_ids.contains(&record.canonical_gap_id) {
            return Err(format!(
                "unexpected produced Python repair-card record: {fixture}/{}",
                record.canonical_gap_id
            ));
        }
    }
    for canonical_gap_id in source_ids {
        let produced = records
            .iter()
            .filter(|record| record.canonical_gap_id == *canonical_gap_id)
            .count();
        if produced != 1 {
            return Err(format!(
                "repair card must produce exactly one ledger record: {fixture}/{canonical_gap_id} produced={produced}"
            ));
        }
    }
    Ok(())
}

fn insert_unique_python_repair_card_source_id(
    source_ids: &mut BTreeSet<String>,
    canonical_gap_id: &str,
    fixture: &str,
) -> Result<(), String> {
    if !source_ids.insert(canonical_gap_id.to_string()) {
        return Err(format!(
            "duplicate source repair-card canonical gap id: {fixture}/{canonical_gap_id}"
        ));
    }
    Ok(())
}

fn typescript_preview_gap_before_check_output() -> String {
    include_str!(
        "../../../../../fixtures/first_successful_pr/typescript-preview-gap/inputs/reports/before-check.json"
    )
    .to_string()
}

fn minimal_record() -> Value {
    serde_json::json!({
        "gap_id": "gap:minimal",
        "canonical_gap_id": "gap:minimal",
        "kind": "AlreadyObserved",
        "language": "rust",
        "language_status": "stable",
        "scope": "repo_scoped",
        "evidence_class": "already_observed",
        "gap_state": "already_improved",
        "policy_state": "baseline",
        "repairability": "no_action",
        "projection_eligibility": {
            "agent_packet": {"eligible": false, "reason": "already_observed"}
        },
        "authority_boundary": "gate_decision_artifact_only"
    })
}

fn report_from_json(value: Value) -> GapDecisionLedgerReport {
    build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "records.json".to_string(),
        records_json: Ok(value.to_string()),
    })
}

fn report_from_check_output(value: Value) -> GapDecisionLedgerReport {
    build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "check.json".to_string(),
        records_json: Ok(value.to_string()),
    })
}

#[test]
fn gap_decision_ledger_parses_corpus_records_and_summarizes_projection_boundaries() {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "fixtures/gap-decision-ledger/corpus.json".to_string(),
        records_json: Ok(corpus()),
    });

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.records_total, 18);
    assert_eq!(report.summary.projection_gate_candidate, 1);
    assert_eq!(report.summary.ripr_zero_target_count, 1);
    assert_eq!(report.summary.preview_ineligible_total, 1);
    assert_eq!(report.summary.missing_output_contract_total, 1);
    assert_eq!(report.summary.receipt_improved_total, 1);
    assert_eq!(report.summary.receipt_unchanged_after_attempt_total, 1);
    assert!(report.warnings.is_empty());
}

#[test]
fn gap_decision_ledger_accepts_supported_record_roots() {
    let raw_array = report_from_json(serde_json::json!([minimal_record()]));
    assert_eq!(raw_array.status, "advisory");
    assert_eq!(raw_array.summary.records_total, 1);

    let records = report_from_json(serde_json::json!({"records": [minimal_record()]}));
    assert_eq!(records.status, "advisory");
    assert_eq!(records.summary.no_action_total, 1);

    let gap_records = report_from_json(serde_json::json!({"gap_records": [minimal_record()]}));
    assert_eq!(gap_records.status, "advisory");
    assert_eq!(gap_records.summary.no_action_total, 1);
}

#[test]
fn gap_decision_ledger_derives_missing_output_contract_from_check_output_alignment() {
    let report = report_from_check_output(serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "findings": [
            {"id": "help-label-decl", "source_currentness": "candidate_current"},
            {"id": "help-label-literal", "source_currentness": "candidate_current"}
        ],
        "finding_alignment": {
            "scope": "supported_classes",
            "items": [
                {
                    "canonical_gap_id": "presentation_text::HELP_DEVICE_LABEL",
                    "canonical_item_kind": "gap",
                    "evidence_class": "presentation_text",
                    "gap_state": "actionable",
                    "actionability": "add_output_observer",
                    "raw_group_size": 2,
                    "group_reason": "declaration_and_literal_same_text_constant",
                    "why": "Changed text flows to CLI help output and no supported output observer is found.",
                    "recommended_repair": "Add or update a help-output snapshot assertion for HELP_DEVICE_LABEL.",
                    "related_test": null,
                    "verify_command": "cargo xtask evidence-quality-scorecard",
                    "static_limitations": [],
                    "confidence": {
                        "basis": "fixture_backed",
                        "notes": ["Visible unobserved presentation text is actionable only for supported sink patterns."]
                    },
                    "raw_findings": [
                        {
                            "file": "crates/ripr/src/cli/help.rs",
                            "line": 42,
                            "kind": "exposed",
                            "expression": "pub const HELP_DEVICE_LABEL: &str =",
                            "probe_kind": "field_construction",
                            "source_id": "help-label-decl",
                            "evidence_record_ref": "help-label-decl"
                        },
                        {
                            "file": "crates/ripr/src/cli/help.rs",
                            "line": 43,
                            "kind": "static_unknown",
                            "expression": "\"Device label\";",
                            "probe_kind": "static_unknown",
                            "source_id": "help-label-literal",
                            "evidence_record_ref": "help-label-literal"
                        }
                    ],
                    "presentation_text": {
                        "constant_name": "HELP_DEVICE_LABEL",
                        "text_literal": "Device label",
                        "visibility": "user_visible",
                        "observer": "none",
                        "actionability": "add_output_observer",
                        "source_kind": "const_decl",
                        "canonical_group_reason": "declaration_and_literal_same_text_constant",
                        "recommended_observer": "cli_help_output",
                        "repair_kind": "output_observer",
                        "target_test_type": "help_output_snapshot",
                        "suggested_assertion": "Assert CLI help output includes the HELP_DEVICE_LABEL text."
                    }
                }
            ]
        }
    }));

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.records_total, 1);
    assert_eq!(report.summary.repairable_total, 1);
    assert_eq!(report.summary.missing_output_contract_total, 1);
    assert_eq!(report.summary.projection_pr_comment_eligible, 1);
    assert_eq!(report.summary.projection_gate_candidate, 0);
    assert_eq!(report.summary.ripr_zero_target_count, 0);
    let record = &report.records[0];
    assert_eq!(record.kind, "MissingOutputContract");
    assert_eq!(record.scope, "pr_local");
    assert_eq!(
        record
            .repair_route
            .as_ref()
            .map(|route| route.route_kind.as_str()),
        Some("AddOutputGolden")
    );
    assert_eq!(
        record.verification_commands,
        vec!["cargo xtask goldens check".to_string()]
    );
    assert_eq!(
        record
            .projection_eligibility
            .get("pr_comment")
            .map(|projection| projection.eligible),
        Some(true)
    );
    assert_eq!(
        record.evidence_ids,
        vec![
            "help-label-decl".to_string(),
            "help-label-literal".to_string()
        ]
    );
}

#[test]
fn gap_decision_ledger_renders_json_and_markdown() -> Result<(), String> {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "fixtures/gap-decision-ledger/corpus.json".to_string(),
        records_json: Ok(corpus()),
    });

    let json = render_gap_decision_ledger_json(&report)?;
    assert!(json.contains("\"kind\": \"gap_decision_ledger\""));
    assert!(json.contains("\"MissingOutputContract\""));
    assert!(json.contains("\"AddOutputGolden\""));

    let markdown = render_gap_decision_ledger_markdown(&report);
    assert!(markdown.starts_with("# RIPR Gap Decision Ledger"));
    assert!(markdown.contains("gate candidates=`1`"));
    assert!(
        markdown.contains("Gate-decision artifacts remain the only configured pass/fail authority")
    );
    assert!(markdown.contains("AddOutputGolden"));
    Ok(())
}

#[test]
fn records_source_renders_document_complete_line_only_when_bounded() {
    // #9010: the bounded check document says so beside the verdict; the
    // unbounded control carries no such line.
    let render = |outcome: serde_json::Value| {
        render_gap_decision_ledger_markdown(&report_from_json(serde_json::json!({
            "analysis_outcome": outcome,
            "records": []
        })))
    };
    let bounded = render(serde_json::json!({
        "analysis_complete": true,
        "document_complete": false,
        "outcome": {"kind": "complete_with_findings"}
    }));
    assert!(bounded.contains("Analysis complete: `true`"), "{bounded}");
    assert!(bounded.contains("Document complete: `false`"), "{bounded}");
    let control = render(serde_json::json!({
        "analysis_complete": true,
        "outcome": {"kind": "complete_with_findings"}
    }));
    assert!(!control.contains("Document complete"), "{control}");
}

#[test]
fn records_source_preserves_incomplete_outcome_in_json_and_markdown() -> Result<(), String> {
    let report = report_from_json(serde_json::json!({
        "analysis_outcome": {
            "analysis_complete": false,
            "outcome": {"kind": "unsupported_input"}
        },
        "records": []
    }));

    let json = render_gap_decision_ledger_json(&report)?;
    assert!(json.contains("\"analysis_complete\": false"));
    assert!(json.contains("\"kind\": \"unsupported_input\""));

    let markdown = render_gap_decision_ledger_markdown(&report);
    assert!(markdown.contains("Analysis complete: `false`"));
    assert!(markdown.contains("analysis outcome: `unsupported_input`"));
    Ok(())
}

#[test]
fn gap_decision_ledger_renders_optional_markdown_fields_and_escapes_inline_text() {
    let report = report_from_json(serde_json::json!({
        "records": [
            {
                "gap_id": "gap:`pipe|line",
                "canonical_gap_id": "gap:escaped",
                "kind": "MissingArtifact",
                "language": "rust",
                "language_status": "stable",
                "scope": "artifact_missing",
                "evidence_class": "missing_artifact",
                "gap_state": "missing_artifact",
                "policy_state": "not_policy_targeted",
                "repairability": "repairable",
                "repair_route": {
                    "route_kind": "RegenerateArtifact",
                    "target_file": "target/ripr/reports/index.md",
                    "assertion_shape": "report contains `start|here`"
                },
                "anchor": {
                    "file": "docs|OUTPUT_SCHEMA.md",
                    "line": 7,
                    "owner": "output::`schema`",
                    "dedupe_fingerprint": "gap:escaped"
                },
                "projection_eligibility": {
                    "agent_packet": {"eligible": true, "reason": "repair_command_present"}
                },
                "verification_commands": ["cargo xtask check-output-contracts"],
                "regeneration_commands": ["cargo xtask reports\nindex"],
                "receipt": {"movement": "missing_receipt"}
            }
        ]
    }));

    let markdown = render_gap_decision_ledger_markdown(&report);
    // The fence outgrows the backtick inside, and the pipe stays bare: the
    // report has no table, so a `\\|` would show its backslash.
    assert!(markdown.contains("### ``gap:`pipe|line``\n"));
    assert!(markdown.contains("`docs|OUTPUT_SCHEMA.md`:7"));
    assert!(markdown.contains("owner `` output::`schema` ``"));
    assert!(markdown.contains("Assertion or observer: `` report contains `start|here` ``"));
    assert!(markdown.contains("cargo xtask reports index"));
    assert!(markdown.contains("Receipt movement: `missing_receipt`"));
}

#[test]
fn gap_decision_ledger_reports_bad_or_missing_records_as_blocked() {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "missing.json".to_string(),
        records_json: Err("read missing.json failed: not found".to_string()),
    });

    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.records_total, 0);
    assert_eq!(
        report.warnings,
        vec!["read missing.json failed: not found".to_string()]
    );
}

#[test]
fn gap_decision_ledger_reports_malformed_record_inputs() {
    let invalid_json = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "bad.json".to_string(),
        records_json: Ok("{".to_string()),
    });
    assert_eq!(invalid_json.status, "blocked");
    assert!(invalid_json.warnings[0].contains("invalid JSON"));

    let wrong_root = report_from_json(serde_json::json!("not records"));
    assert_eq!(wrong_root.status, "blocked");
    assert!(wrong_root.warnings[0].contains("expected object or array"));

    let missing_case_record = report_from_json(serde_json::json!({
        "cases": [{"id": "missing"}]
    }));
    assert_eq!(missing_case_record.status, "blocked");
    assert!(missing_case_record.warnings[0].contains("missing expected_gap_record"));
}

/// #5264: a valid check output whose findings the `--check-output` route
/// cannot project (Rust has no projection) is a healthy no-op, not
/// corrupt input. It must not share the `blocked` status a parse failure
/// produces, and it must carry a machine-readable warning naming the
/// route's language coverage and how many findings went unprojected.
#[test]
fn gap_decision_ledger_distinguishes_valid_rust_check_output_from_malformed_input() {
    let rust_check_output = report_from_check_output(serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "findings": [
            {"id": "probe:src_lib_rs:predicate:c80557eb",
             "source_currentness": "candidate_current", "language": "rust"},
            {"id": "probe:src_lib_rs:return:d41d8cd9",
             "source_currentness": "candidate_current", "language": "rust"},
            {"id": "probe:src_main_rs:predicate:abb07d04",
             "source_currentness": "candidate_current", "language": "rust"}
        ]
    }));
    assert_eq!(rust_check_output.status, "no_records");
    assert_eq!(rust_check_output.summary.records_total, 0);
    assert!(
        rust_check_output.warnings.iter().any(|warning| {
            warning.contains("3 findings")
                && warning.contains("Python/TypeScript/Perl")
                && warning.contains("--check-output")
                && warning.contains("ripr check")
                && warning.contains("ripr repair")
        }),
        "zero derived records from a valid Rust check output must carry the \
             route-coverage warning, got {:?}",
        rust_check_output.warnings
    );

    let malformed = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "check.json".to_string(),
        records_json: Ok("{".to_string()),
    });
    assert_eq!(malformed.status, "blocked");
    assert!(malformed.warnings[0].contains("invalid JSON"));
}

/// A non-object entry in the findings array is malformed input, not an
/// unprojectable finding: it stays `blocked` with a parse warning, and
/// cannot ride the healthy `no_records` state (review round 1, #5264).
#[test]
fn gap_decision_ledger_rejects_malformed_check_output_findings_entries() {
    let malformed = report_from_check_output(serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "findings": [null]
    }));
    assert_eq!(malformed.status, "blocked");
    assert!(malformed.warnings[0].contains("findings array entry 0"));
    assert_eq!(malformed.summary.records_total, 0);
}

/// A valid check output with zero findings derives zero records for the
/// honest reason: there was nothing to project. That is `no_records`
/// without the language-coverage warning.
#[test]
fn gap_decision_ledger_no_records_for_valid_empty_check_output_has_no_language_warning() {
    let empty = report_from_check_output(serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "findings": []
    }));
    assert_eq!(empty.status, "no_records");
    assert_eq!(empty.summary.records_total, 0);
    assert!(empty.warnings.is_empty());
}

/// #10733: a producer refusal envelope (`diff_scope_oversized`, exit 2,
/// `downstream_consumable: false`, empty findings) parses cleanly to zero
/// records, but it is not a healthy empty run — nothing was analyzed.
/// Admitting it as `no_records` lets a saved refusal ride into a gate
/// pass; it must land on `blocked` with a warning naming the typed
/// refusal and the non-consumable flag.
#[test]
fn gap_decision_ledger_refuses_diff_scope_oversized_refusal_envelope() {
    let report = report_from_check_output(serde_json::json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "mode": "fast",
        "root": ".",
        "summary": {
            "changed_rust_files": 0,
            "probes": 0,
            "findings": 0,
            "exposed": 0,
            "weakly_exposed": 0,
            "reachable_unrevealed": 0,
            "no_static_path": 0,
            "infection_unknown": 0,
            "propagation_unknown": 0,
            "static_unknown": 0,
            "changed_files_by_language": []
        },
        "findings": [],
        "analysis_scope": {
            "scope": "diff",
            "run_status": "diff_scope_oversized",
            "basis": "rust_diff_scope_budget",
            "downstream_consumable": false,
            "limitation": "diff_scope_oversized",
            "repair_route": "analysis/diff-scope-budget"
        },
        "run_limitations": [
            {
                "category": "diff_scope_oversized",
                "run_status": "diff_scope_oversized",
                "basis": "rust_diff_scope_budget",
                "downstream_consumable": false,
                "message": "diff_scope_oversized: changed Rust exceeds the diff scope budget",
                "repair_route": "analysis/diff-scope-budget"
            }
        ]
    }));
    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.records_total, 0);
    assert!(
        report.warnings.iter().any(|warning| {
            warning.contains("diff_scope_oversized") && warning.contains("downstream_consumable")
        }),
        "refusal admission must name the typed run status and the consumable flag: {:?}",
        report.warnings
    );
}

/// The repo-scope guard emits the same non-consumable refusal envelope
/// with only the scope identity different (#2109); admission refuses it
/// identically (#10733).
#[test]
fn gap_decision_ledger_refuses_repo_scope_oversized_refusal_envelope() {
    let report = report_from_check_output(serde_json::json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "mode": "fast",
        "root": ".",
        "summary": {"changed_rust_files": 0, "probes": 0, "findings": 0},
        "findings": [],
        "analysis_scope": {
            "scope": "repo",
            "run_status": "repo_scope_oversized",
            "basis": "rust_repo_scope_budget",
            "downstream_consumable": false,
            "limitation": "repo_scope_oversized",
            "repair_route": "analysis/repo-scope-budget"
        },
        "run_limitations": [
            {
                "category": "repo_scope_oversized",
                "run_status": "repo_scope_oversized",
                "basis": "rust_repo_scope_budget",
                "downstream_consumable": false,
                "message": "repo_scope_oversized: indexed Rust files exceed the repo scope budget",
                "repair_route": "analysis/repo-scope-budget"
            }
        ]
    }));
    assert_eq!(report.status, "blocked");
    assert!(
        report.warnings.iter().any(|warning| {
            warning.contains("repo_scope_oversized") && warning.contains("downstream_consumable")
        }),
        "refusal admission must name the typed run status and the consumable flag: {:?}",
        report.warnings
    );
}

/// #10733 review repair: the refusal marker counts from EITHER position
/// the check schema opens for it. When only `analysis_scope` carries the
/// explicit `downstream_consumable: false`, the old admission either
/// missed the refusal entirely (unknown status) or saved a ledger whose
/// schema keeps no `analysis_scope` — the saved document degraded to a
/// healthy `no_records` ledger the gate then passed. Admission must
/// refuse and the saved ledger must retain a marker the gate's generic
/// non-consumable check reads.
#[test]
fn gap_decision_ledger_refuses_refusal_flagged_only_in_analysis_scope() -> Result<(), String> {
    let report = report_from_check_output(serde_json::json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "mode": "fast",
        "root": ".",
        "summary": {"findings": 0},
        "findings": [],
        "analysis_scope": {
            "scope": "diff",
            "run_status": "diff_scope_oversized",
            "basis": "rust_diff_scope_budget",
            "downstream_consumable": false,
            "limitation": "diff_scope_oversized",
            "repair_route": "analysis/diff-scope-budget"
        },
        "run_limitations": [
            {
                "category": "diff_scope_oversized",
                "run_status": "diff_scope_oversized",
                "basis": "rust_diff_scope_budget",
                "message": "diff_scope_oversized: changed Rust exceeds the diff scope budget",
                "repair_route": "analysis/diff-scope-budget"
            }
        ]
    }));
    assert_eq!(
        report.status, "blocked",
        "the typed refusal must land on blocked when only analysis_scope \
             carries the flag: {:?}",
        report.warnings
    );
    assert!(
        report.warnings.iter().any(|warning| {
            warning.contains("diff_scope_oversized") && warning.contains("downstream_consumable")
        }),
        "refusal admission must name the typed run status and the consumable flag: {:?}",
        report.warnings
    );
    let saved = saved_ledger_value(&report)?;
    assert!(
        crate::output::gate::discloses_non_consumable_record(&saved),
        "the saved ledger must retain the non-consumable marker when only \
             analysis_scope carried it: {saved}"
    );
    Ok(())
}

/// The same either-location retention for a refusal under a status this
/// reader does not know (for example the post-argv-parse guard
/// `base_unresolvable`): with no `run_limitations` entry at all, the flag
/// lived only in `analysis_scope`, and the saved ledger used to lose it
/// entirely — a healthy `no_records` ledger the gate passed.
#[test]
fn gap_decision_ledger_refuses_generic_flag_retained_from_analysis_scope() -> Result<(), String> {
    let report = report_from_check_output(serde_json::json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "mode": "fast",
        "root": ".",
        "summary": {"findings": 0},
        "findings": [],
        "analysis_scope": {
            "scope": "diff",
            "run_status": "base_unresolvable",
            "basis": "analysis/base-resolution",
            "downstream_consumable": false,
            "limitation": "base_unresolvable",
            "repair_route": "analysis/base-resolution"
        }
    }));
    assert_eq!(
        report.status, "blocked",
        "the generic non-consumable refusal must land on blocked when only \
             analysis_scope carries the flag: {:?}",
        report.warnings
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("downstream_consumable")),
        "generic refusal landing must name the consumable flag: {:?}",
        report.warnings
    );
    let saved = saved_ledger_value(&report)?;
    assert!(
        crate::output::gate::discloses_non_consumable_record(&saved),
        "the saved ledger must retain the non-consumable marker when only \
             analysis_scope carried it: {saved}"
    );
    Ok(())
}

/// #10733 review repair (RIPR-SPEC-0362 identity): a known refusal run
/// status WITHOUT an explicit `downstream_consumable: false` is the
/// healthy complete shape — the producer never writes the member on a
/// complete run — so the ledger admits it as the ordinary
/// healthy `no_records` state instead of refusing it.
#[test]
fn gap_decision_ledger_admits_known_status_without_explicit_false_as_healthy() {
    let report = report_from_check_output(serde_json::json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "mode": "fast",
        "root": ".",
        "summary": {"findings": 0},
        "findings": [],
        "run_status": "diff_scope_oversized"
    }));
    assert_eq!(
        report.status, "no_records",
        "a known refusal status without the explicit false flag is admitted \
             as the healthy complete shape: {:?}",
        report.warnings
    );
    assert!(
        report.warnings.is_empty(),
        "the healthy complete shape carries no refusal warning: {:?}",
        report.warnings
    );
}

/// Render a ledger report to the exact saved JSON and parse it back, so
/// retention assertions see what a downstream gate reader would read.
fn saved_ledger_value(report: &GapDecisionLedgerReport) -> Result<serde_json::Value, String> {
    let rendered = render_gap_decision_ledger_json(report)?;
    serde_json::from_str(&rendered).map_err(|error| format!("parse saved ledger: {error}"))
}

/// Refusal admission is narrow: a complete run with an empty
/// `run_limitations` array and zero findings stays the healthy
/// `no_records` state, and a bounded document keeps its existing
/// handling (the gate refuses it by its typed `limited_findings_bound`
/// name — the ledger does not steal that vocabulary).
#[test]
fn gap_decision_ledger_refusal_admission_keeps_healthy_controls() {
    let empty_limitations = report_from_check_output(serde_json::json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "mode": "fast",
        "root": ".",
        "summary": {"findings": 0},
        "findings": [],
        "run_limitations": []
    }));
    assert_eq!(empty_limitations.status, "no_records");
    assert!(empty_limitations.warnings.is_empty());

    let bounded = report_from_check_output(serde_json::json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "mode": "fast",
        "root": ".",
        "summary": {"findings": 2},
        "findings": [
            {"id": "rendered-prefix-finding", "classification": "reachable_unrevealed"}
        ],
        "run_limitations": [
            {
                "category": "limited_findings_bound",
                "run_status": "limited_findings_bound",
                "basis": "check_findings_byte_budget",
                "downstream_consumable": false,
                "message": "rendered 1 of 2 findings within the findings-array byte budget",
                "repair_route": "output/check-findings-budget"
            }
        ]
    }));
    assert_ne!(
        bounded.status, "blocked",
        "a findings-bounded document keeps its existing ledger handling: {:?}",
        bounded.warnings
    );
    assert!(
        bounded
            .run_limitations
            .as_ref()
            .is_some_and(|limitations| limitations.to_string().contains("limited_findings_bound")),
        "bounded run_limitations keep propagating unchanged"
    );
}

#[test]
fn gap_decision_ledger_warns_on_unsafe_projection() {
    let record = serde_json::json!({
        "records": [
            {
                "gap_id": "gap:bad",
                "source_currentness": "candidate_current",
                "canonical_gap_id": "gap:bad",
                "kind": "MissingBoundaryAssertion",
                "language": "typescript",
                "language_status": "preview",
                "scope": "pr_local",
                "evidence_class": "predicate_boundary",
                "gap_state": "actionable",
                "policy_state": "new",
                "repairability": "repairable",
                "projection_eligibility": {
                    "gate_candidate": {"eligible": true, "reason": "bad"},
                    "ripr_zero_count": {"eligible": true, "reason": "bad"}
                },
                "verification_commands": []
            }
        ]
    });

    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "bad.json".to_string(),
        records_json: Ok(record.to_string()),
    });

    let warnings = report.warnings.join("\n");
    assert!(warnings.contains("repairable but missing repair_route"));
    assert!(warnings.contains("repairable but missing verification_commands"));
    assert!(warnings.contains("gate-candidate eligible but safe_gate_predicate is incomplete"));
    assert!(warnings.contains("preview evidence but eligible for gate or badge authority"));
}

// ── repairability_from_evidence ──────────────────────────────────────────

#[test]
fn repairability_from_evidence_covers_all_branches() {
    // actionable + supported actionability values → repairable
    for actionability in &[
        "add_focused_test",
        "upgrade_assertion",
        "extend_related_test",
        "add_output_observer",
    ] {
        assert_eq!(
            repairability_from_evidence("actionable", actionability),
            "repairable",
            "expected repairable for actionability={actionability}"
        );
    }
    // actionable + unsupported actionability → unknown
    assert_eq!(
        repairability_from_evidence("actionable", "some_other_kind"),
        "unknown"
    );
    // already_observed / internal_only → no_action
    assert_eq!(
        repairability_from_evidence("already_observed", "anything"),
        "no_action"
    );
    assert_eq!(
        repairability_from_evidence("internal_only", "anything"),
        "no_action"
    );
    // static_limitation → analyzer_limitation
    assert_eq!(
        repairability_from_evidence("static_limitation", "anything"),
        "analyzer_limitation"
    );
    // unknown gap_state → unknown
    assert_eq!(
        repairability_from_evidence("unrecognized_state", "x"),
        "unknown"
    );
}

// ── gap_kind_from_evidence ───────────────────────────────────────────────

#[test]
fn gap_kind_from_evidence_covers_all_branches() {
    assert_eq!(
        gap_kind_from_evidence("already_observed", "anything"),
        "NoActionAlreadyObserved"
    );
    assert_eq!(
        gap_kind_from_evidence("internal_only", "anything"),
        "NoActionInternal"
    );
    assert_eq!(
        gap_kind_from_evidence("static_limitation", "anything"),
        "StaticLimitation"
    );
    assert_eq!(
        gap_kind_from_evidence("actionable", "presentation_text"),
        "MissingOutputContract"
    );
    for seam_kind in &["predicate_boundary", "match_arm"] {
        assert_eq!(
            gap_kind_from_evidence("actionable", seam_kind),
            "MissingBoundaryAssertion",
            "expected MissingBoundaryAssertion for seam_kind={seam_kind}"
        );
    }
    assert_eq!(
        gap_kind_from_evidence("actionable", "error_variant"),
        "MissingErrorDiscriminator"
    );
    for seam_kind in &["field_construction", "return_value"] {
        assert_eq!(
            gap_kind_from_evidence("actionable", seam_kind),
            "MissingValueAssertion",
            "expected MissingValueAssertion for seam_kind={seam_kind}"
        );
    }
    for seam_kind in &["call_presence", "side_effect"] {
        assert_eq!(
            gap_kind_from_evidence("actionable", seam_kind),
            "MissingSideEffectObserver",
            "expected MissingSideEffectObserver for seam_kind={seam_kind}"
        );
    }
    assert_eq!(
        gap_kind_from_evidence("actionable", "unrecognized"),
        "Unknown"
    );
    assert_eq!(gap_kind_from_evidence("unknown_state", "x"), "Unknown");
}

// ── fallback_gap_id ──────────────────────────────────────────────────────

#[test]
fn fallback_gap_id_returns_unknown_for_blank_gap_id() {
    let blank = GapRecord {
        gap_id: "   ".to_string(),
        ..GapRecord::default()
    };
    assert_eq!(fallback_gap_id(&blank), "unknown-gap");

    let empty = GapRecord {
        gap_id: String::new(),
        ..GapRecord::default()
    };
    assert_eq!(fallback_gap_id(&empty), "unknown-gap");

    let with_id = GapRecord {
        gap_id: "gap:real".to_string(),
        ..GapRecord::default()
    };
    assert_eq!(fallback_gap_id(&with_id), "gap:real");
}

#[test]
fn preview_receipt_write_command_roots_nested_verify_and_keeps_root_level() {
    let nested = GapRecord {
        canonical_gap_id: "gap:python:price:1".to_string(),
        language: "python".to_string(),
        verification_commands: vec![
            "python -m pytest tests/test_price.py::test_discount".to_string(),
        ],
        verify_cwd: Some("py".to_string()),
        ..GapRecord::default()
    };
    let nested_command = preview_receipt_write_command(&nested);
    assert!(
        nested_command.contains(
            "--verify-command '(cd -- py && python -m pytest tests/test_price.py::test_discount)'"
        ),
        "nested receipt must embed the rooted verify form, got: {nested_command}"
    );

    let root_level = GapRecord {
        verify_cwd: None,
        ..nested.clone()
    };
    let root_command = preview_receipt_write_command(&root_level);
    assert!(
        root_command
            .contains("--verify-command 'python -m pytest tests/test_price.py::test_discount'")
            && !root_command.contains("cd --"),
        "root-level receipt must stay byte-identical, got: {root_command}"
    );
}

// ── GapDecisionLedgerSourceKind::as_str ─────────────────────────────────

#[test]
fn source_kind_as_str_returns_correct_values() {
    assert_eq!(GapDecisionLedgerSourceKind::Records.as_str(), "records");
    assert_eq!(
        GapDecisionLedgerSourceKind::RepoExposure.as_str(),
        "repo_exposure"
    );
    assert_eq!(
        GapDecisionLedgerSourceKind::CheckOutput.as_str(),
        "check_output"
    );
}

// ── gap_records_from_repo_exposure_json ──────────────────────────────────

fn make_repo_exposure_seam(
    gap_state: &str,
    actionability: &str,
    seam_kind: &str,
) -> serde_json::Value {
    serde_json::json!({
        "seam_id": "seam:test",
        "evidence_record": {
            "seam_id": "seam:test",
            "seam_kind": seam_kind,
            "canonical_gap_id": "gap:rust:seam:test",
            "location": {"file": "src/lib.rs", "line": 10},
            "owner": "my_crate",
            "raw_findings": [
                {"source_id": "finding-001", "expression": "fn foo()"}
            ],
            "recommendation": {
                "assertion_shape": {"example": "assert_eq!(foo(), expected)"},
                "recommended_test": {"file": "tests/lib_test.rs"},
                "verify_command": "cargo test foo"
            },
            "canonical_item": {
                "gap_state": gap_state,
                "actionability": actionability,
                "evidence_class": seam_kind,
                "related_test": {"name": "test_foo", "file": "tests/lib_test.rs", "line": 5},
                "verify_command": "cargo test"
            }
        }
    })
}

#[test]
fn repo_exposure_json_parses_seam_to_record() -> Result<(), String> {
    let payload = serde_json::json!({
        "seams": [make_repo_exposure_seam("actionable", "add_focused_test", "predicate_boundary")]
    });
    let records = gap_records_from_repo_exposure_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    assert_eq!(records.len(), 1);
    let r = &records[0];
    assert_eq!(r.repairability, "repairable");
    assert_eq!(r.kind, "MissingBoundaryAssertion");
    assert_eq!(r.language, "rust");
    assert_eq!(r.scope, "repo_scoped");
    assert_eq!(r.policy_state, "new");
    let Some(route) = &r.repair_route else {
        return Err("expected repair_route".to_string());
    };
    assert_eq!(route.route_kind, "AddBoundaryAssertion");
    assert!(r.evidence_ids.contains(&"seam:test".to_string()));
    assert!(r.evidence_ids.contains(&"finding-001".to_string()));
    let anchor = r.anchor.as_ref().ok_or("expected anchor")?;
    assert_eq!(anchor.file.as_deref(), Some("src/lib.rs"));
    assert_eq!(anchor.line, Some(10));
    Ok(())
}

#[test]
fn repo_exposure_whitespace_verify_cannot_authorize_rust_projections() -> Result<(), String> {
    let mut seam = make_repo_exposure_seam("actionable", "add_focused_test", "predicate_boundary");
    seam["evidence_record"]["canonical_item"]["verify_command"] = Value::String(" \t ".to_string());
    seam["evidence_record"]["recommendation"]["verify_command"] = Value::String("  ".to_string());
    let payload = serde_json::json!({"seams": [seam]});
    let records = gap_records_from_repo_exposure_json(&payload.to_string())?;
    let record = records
        .first()
        .ok_or_else(|| "whitespace Rust seam did not produce a record".to_string())?;
    assert!(record.verification_commands.is_empty());
    assert!(!projection_eligible(record, "pr_comment"));
    assert!(!projection_eligible(record, "agent_packet"));
    assert!(!projection_eligible(record, "gate_candidate"));
    Ok(())
}

/// #16329: a Rust row with typed routes carries the canonical
/// `ripr receipt write` as its typed receipt route (same argv as the printed
/// string, the default receipt path as its write), and a route whose display
/// would fail validation stays string-only so the ledger remains readable.
#[test]
fn repo_exposure_typed_receipt_route_is_the_canonical_writer() -> Result<(), String> {
    let verify_spec = crate::agent::command_specs::agent_verify_command_spec(
        ".",
        "target/ripr/pilot/repo-exposure.json",
        "target/ripr/pilot/after.repo-exposure.json",
        None,
    );
    let verify_value =
        serde_json::to_value(&verify_spec).map_err(|error| format!("serialize: {error}"))?;
    let long_verify = format!("cargo test {}", "x".repeat(480));
    for (label, verify, typed) in [
        ("short", verify_spec.display.clone(), true),
        ("over the display cap", long_verify, false),
    ] {
        let mut seam =
            make_repo_exposure_seam("actionable", "add_focused_test", "predicate_boundary");
        seam["evidence_record"]["canonical_item"]["verify_command"] = Value::String(verify.clone());
        seam["evidence_record"]["canonical_item"]["command_specs"] =
            serde_json::json!({"verify": [verify_value.clone()]});
        let payload = serde_json::json!({"seams": [seam]});
        let records = gap_records_from_repo_exposure_json(&payload.to_string())
            .map_err(|error| format!("{label}: bridge parse failed: {error}"))?;
        let record = records
            .first()
            .ok_or_else(|| format!("{label}: no record"))?;
        let printed = record
            .receipt_command
            .clone()
            .ok_or_else(|| format!("{label}: no receipt_command"))?;
        let specs = record
            .command_specs
            .as_ref()
            .ok_or_else(|| format!("{label}: typed routes were dropped"))?;
        assert_eq!(specs.verify.len(), 1, "{label}");
        if !typed {
            assert!(specs.receipt.is_empty(), "{label}: {:?}", specs.receipt);
            continue;
        }
        assert_eq!(specs.receipt.len(), 1, "{label}");
        let receipt = &specs.receipt[0];
        assert_eq!(receipt.command_id, "ripr:receipt:write");
        assert_eq!(receipt.role, crate::domain::CommandRole::Receipt);
        assert_eq!(receipt.display, printed);
        assert_eq!(
            receipt.args,
            vec![
                "receipt".to_string(),
                "write".to_string(),
                "--gap".to_string(),
                record.canonical_gap_id.clone(),
                "--verify-command".to_string(),
                verify.clone(),
                "--status".to_string(),
                "not_run".to_string(),
            ]
        );
        assert_eq!(receipt.expected_writes.len(), 1);
        assert!(
            receipt.expected_writes[0].starts_with("target/ripr/receipts/")
                && receipt.expected_writes[0].ends_with(".json"),
            "{:?}",
            receipt.expected_writes
        );
        receipt
            .validate()
            .map_err(|error| format!("typed receipt route must validate: {error:?}"))?;
    }
    Ok(())
}

#[test]
fn repo_exposure_null_typed_command_slots_remain_legacy_readable() -> Result<(), String> {
    let mut seam = make_repo_exposure_seam("actionable", "add_focused_test", "predicate_boundary");
    seam["evidence_record"]["canonical_item"]["command_specs"] = serde_json::json!({
        "verify": null,
        "receipt": null,
    });
    let payload = serde_json::json!({"seams": [seam]});
    let records = gap_records_from_repo_exposure_json(&payload.to_string())
        .map_err(|error| format!("null typed command slots should be unavailable: {error}"))?;
    assert_eq!(records.len(), 1);
    assert!(records[0].command_specs.is_none());
    Ok(())
}

/// #4307 (written non-claim fork): the repo-exposure → gap-record bridge
/// must carry the record's canonical verify identity verbatim — the advisory
/// Direct pilot-snapshot verify — so the gate carry pinned by
/// `gap_record_carry_keeps_the_direct_verify_and_the_receipt_input` cannot
/// be reentered from the bridge side (a redirect or a snapshot-family swap).
///
/// #16329: the bridge prints the canonical receipt writer, keyed by the
/// record's `canonical_gap_id`, not the packet's `ripr agent receipt`: the
/// workflow document that writes fails `ripr receipt check --ledger`.
#[test]
fn repo_exposure_seam_carries_the_record_verify_and_canonical_receipt() -> Result<(), String> {
    let verify = "ripr agent verify --root . --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json";
    let legacy_receipt = crate::agent::loop_commands::agent_receipt_command(
        ".",
        crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT,
        "seam-pricing-threshold",
        Some(crate::agent::loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT),
    );
    let mut seam = make_repo_exposure_seam("actionable", "add_focused_test", "predicate_boundary");
    seam["evidence_record"]["canonical_item"]["verify_command"] = Value::String(verify.to_string());
    seam["evidence_record"]["canonical_item"]["receipt_command"] =
        Value::String(legacy_receipt.clone());
    let payload = serde_json::json!({"seams": [seam]});
    let records = gap_records_from_repo_exposure_json(&payload.to_string())
        .map_err(|error| format!("bridge parse failed: {error}"))?;
    let record = records
        .first()
        .ok_or_else(|| "seam with canonical commands did not produce a record".to_string())?;

    assert_eq!(
        record.verification_commands,
        vec![verify.to_string()],
        "bridge must carry the record verify identity verbatim"
    );
    assert!(
        !record.verification_commands[0].contains('>'),
        "bridged verify must stay Direct (no redirect): {}",
        record.verification_commands[0]
    );
    let carried_receipt = record
        .receipt_command
        .as_deref()
        .ok_or_else(|| "a repairable record must carry a receipt command".to_string())?;
    assert_eq!(
        carried_receipt,
        format!(
            "ripr receipt write --gap {} --verify-command '{verify}' --status not_run",
            record.canonical_gap_id
        ),
        "the bridge must print the canonical writer, keyed by canonical_gap_id"
    );
    assert_ne!(carried_receipt, legacy_receipt);
    assert!(!carried_receipt.contains("--out"), "{carried_receipt}");
    Ok(())
}

/// #16329: no verify command, no receipt command (`receipt write` requires
/// `--verify-command`), and a non-repairable row never carries one.
#[test]
fn repo_exposure_receipt_command_needs_a_repairable_row_and_a_verify_command() -> Result<(), String>
{
    let mut no_verify =
        make_repo_exposure_seam("actionable", "add_focused_test", "predicate_boundary");
    no_verify["evidence_record"]["canonical_item"]["verify_command"] = Value::Null;
    no_verify["evidence_record"]["recommendation"]["verify_command"] = Value::Null;
    let mut gripped = make_repo_exposure_seam("observed", "none", "predicate_boundary");
    gripped["evidence_record"]["canonical_item"]["receipt_command"] =
        Value::String("ripr agent receipt --root . --json".to_string());
    for (label, seam) in [("no verify", no_verify), ("not repairable", gripped)] {
        let records =
            gap_records_from_repo_exposure_json(&serde_json::json!({"seams": [seam]}).to_string())?;
        let record = records
            .first()
            .ok_or_else(|| format!("{label}: no record"))?;
        assert_eq!(record.receipt_command, None, "{label}");
    }
    Ok(())
}

#[test]
fn repo_exposure_json_error_paths() -> Result<(), String> {
    // invalid JSON
    let err_msg = gap_records_from_repo_exposure_json("not-json")
        .err()
        .ok_or("expected error for invalid JSON")?;
    assert!(
        err_msg.contains("invalid JSON"),
        "unexpected error: {err_msg}"
    );

    // missing seams array
    let err_msg = gap_records_from_repo_exposure_json(r#"{"other": []}"#)
        .err()
        .ok_or("expected error for missing seams")?;
    assert!(
        err_msg.contains("seams array"),
        "unexpected error: {err_msg}"
    );

    // seam with no evidence_record → skipped (not an error)
    let payload = serde_json::json!({"seams": [{"seam_id": "bare"}]});
    let records = gap_records_from_repo_exposure_json(&payload.to_string())
        .map_err(|e| format!("unexpected error: {e}"))?;
    assert!(records.is_empty());
    Ok(())
}

#[test]
fn repo_exposure_json_all_seam_kinds_produce_correct_routes() -> Result<(), String> {
    let cases = [
        ("match_arm", "AddBoundaryAssertion"),
        ("error_variant", "AddErrorAssertion"),
        ("return_value", "AddValueAssertion"),
        ("field_construction", "AddValueAssertion"),
        ("call_presence", "AddSideEffectObserver"),
        ("side_effect", "AddSideEffectObserver"),
        ("unknown_kind", "AddValueAssertion"),
    ];
    for (seam_kind, expected_route) in &cases {
        let payload = serde_json::json!({
            "seams": [make_repo_exposure_seam("actionable", "add_focused_test", seam_kind)]
        });
        let records = gap_records_from_repo_exposure_json(&payload.to_string())
            .map_err(|e| format!("parse failed for {seam_kind}: {e}"))?;
        let route_kind = records
            .first()
            .and_then(|r| r.repair_route.as_ref())
            .map(|r| r.route_kind.as_str())
            .ok_or_else(|| format!("missing repair_route for {seam_kind}"))?;
        assert_eq!(
            route_kind, *expected_route,
            "wrong route kind for seam_kind={seam_kind}"
        );
    }
    Ok(())
}

#[test]
fn repo_exposure_seam_non_actionable_states_produce_no_repair_route() -> Result<(), String> {
    for gap_state in &["already_observed", "internal_only", "static_limitation"] {
        let payload = serde_json::json!({
            "seams": [make_repo_exposure_seam(gap_state, "add_focused_test", "predicate_boundary")]
        });
        let records = gap_records_from_repo_exposure_json(&payload.to_string())
            .map_err(|e| format!("parse failed for {gap_state}: {e}"))?;
        let r = records.first().ok_or("expected record")?;
        assert!(
            r.repair_route.is_none(),
            "expected no repair_route for gap_state={gap_state}"
        );
        assert_eq!(
            r.policy_state, "not_policy_targeted",
            "wrong policy_state for gap_state={gap_state}"
        );
    }
    Ok(())
}

#[test]
fn repo_exposure_seam_static_limits_populated_from_canonical_item() -> Result<(), String> {
    let payload = serde_json::json!({
        "seams": [{
            "evidence_record": {
                "seam_id": "s1",
                "seam_kind": "predicate_boundary",
                "canonical_item": {
                    "gap_state": "static_limitation",
                    "actionability": "none",
                    "static_limit_kind": "cfg_gate",
                    "static_limit_detail": "hidden behind #[cfg(test)]",
                    "static_limits": [
                        {"kind": "cfg_gate", "detail": "hidden behind #[cfg(test)]"}
                    ]
                }
            }
        }]
    });
    let records = gap_records_from_repo_exposure_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    let r = records.first().ok_or("expected record")?;
    assert_eq!(r.static_limit_kind.as_deref(), Some("cfg_gate"));
    assert!(
        r.static_limit_detail
            .as_deref()
            .unwrap_or("")
            .contains("cfg(test)")
    );
    assert!(!r.static_limits.is_empty());
    Ok(())
}

#[test]
fn repo_exposure_seam_static_limits_fallback_from_evidence_limits() -> Result<(), String> {
    let payload = serde_json::json!({
        "seams": [{
            "evidence_record": {
                "seam_id": "s2",
                "seam_kind": "predicate_boundary",
                "static_limits": [
                    {"kind": "opaque_body", "reason": "body not available"}
                ],
                "canonical_item": {
                    "gap_state": "static_limitation",
                    "actionability": "none"
                }
            }
        }]
    });
    let records = gap_records_from_repo_exposure_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    let r = records.first().ok_or("expected record")?;
    assert_eq!(r.static_limit_kind.as_deref(), Some("opaque_body"));
    assert_eq!(r.static_limit_detail.as_deref(), Some("body not available"));
    Ok(())
}

#[test]
fn repo_exposure_seam_fallback_canonical_gap_id_when_missing() -> Result<(), String> {
    let payload = serde_json::json!({
        "seams": [{
            "seam_id": "outer-seam",
            "evidence_record": {
                "canonical_item": {
                    "gap_state": "already_observed",
                    "actionability": "none"
                }
            }
        }]
    });
    let records = gap_records_from_repo_exposure_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    let r = records.first().ok_or("expected record")?;
    assert_eq!(r.canonical_gap_id, "gap:rust:outer-seam");
    assert_eq!(r.gap_id, "gap:repo:gap:rust:outer-seam");
    Ok(())
}

// ── gap_records_from_check_output_json additional error paths ────────────

#[test]
fn check_output_json_error_paths() -> Result<(), String> {
    // invalid JSON
    let err_msg = gap_records_from_check_output_json("bad json")
        .err()
        .ok_or("expected error for invalid JSON")?;
    assert!(
        err_msg.contains("invalid JSON"),
        "unexpected error: {err_msg}"
    );

    // missing finding_alignment
    let err_msg = gap_records_from_check_output_json(r#"{"other": {}}"#)
        .err()
        .ok_or("expected error for missing finding_alignment")?;
    assert!(
        err_msg.contains("finding_alignment.items or findings array"),
        "unexpected error: {err_msg}"
    );

    // non-presentation_text items are skipped
    let payload = serde_json::json!({
        "finding_alignment": {
            "items": [
                {"evidence_class": "predicate_boundary", "canonical_gap_id": "g1"}
            ]
        }
    });
    let records = gap_records_from_check_output_json(&payload.to_string())
        .map_err(|e| format!("unexpected error: {e}"))?;
    assert!(records.is_empty());

    // presentation_text item produces a valid record
    let payload = serde_json::json!({
        "finding_alignment": {
            "items": [
                {
                    "evidence_class": "presentation_text",
                    "gap_state": "actionable",
                    "actionability": "add_output_observer",
                    "canonical_gap_id": "pt::MY_CONST",
                    "raw_findings": [{"file": "src/lib.rs", "line": 1}],
                    "presentation_text": {
                        "constant_name": "MY_CONST",
                        "text_literal": "hello",
                        "suggested_assertion": "assert output includes MY_CONST"
                    },
                    "related_test": {"name": "test_help", "file": "tests/help.rs", "line": 10}
                }
            ]
        }
    });
    let records = gap_records_from_check_output_json(&payload.to_string())
        .map_err(|e| format!("unexpected error: {e}"))?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].kind, "MissingOutputContract");
    Ok(())
}

#[test]
fn check_output_python_repair_card_becomes_agent_packet_gap_record() -> Result<(), String> {
    let payload = serde_json::json!({
        "findings": [{
            "id": "probe:src_pricing.py:2:python_preview",
            "source_currentness": "candidate_current",
            "canonical_gap_id": "gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold",
            "canonical_gap": {
                "file": "src/pricing.py",
                "owner": "calculate_discount",
                "behavior_kind": "predicate_boundary"
            },
            "probe": {
                "file": "src/pricing.py",
                "line": 2,
                "family": "predicate"
            },
            "oracle_alignment": "direct",
            "alignment_reason": "strong_oracle_observes_owner_name",
            "related_tests": [{
                "name": "test_calculate_discount_smoke",
                "file": "tests/test_pricing.py",
                "line": 4
            }],
            "python_repair_card": {
                "canonical_gap_id": "gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold",
                "language": "python",
                "language_status": "preview",
                "authority_boundary": "preview_advisory_only",
                "repair_action": "strengthen_existing_test",
                "changed_owner": "calculate_discount",
                "changed_behavior": "predicate_boundary changed at src/pricing.py:2: `if amount >= threshold:`",
                "missing_discriminator": "amount == threshold",
                "suggested_assertion": "Assert the owner result or effect at the boundary `amount == threshold`.",
                "suggested_location": {
                    "test_file": "tests/test_pricing.py",
                    "test_name": "test_calculate_discount_smoke"
                },
                "verify": {
                    "command": "pytest tests/test_pricing.py::test_calculate_discount_smoke"
                },
                "receipt": {
                    "command": null,
                    "status": "unavailable_until_python_gap_ledger"
                },
                "stop_conditions": [
                    "Stop if imports, fixtures, or test setup cannot call the changed owner.",
                    "Stop if adding the test appears to require a production-code edit."
                ],
                "limits": ["Syntax-first Python preview evidence only."]
            }
        }]
    });
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "target/ripr/reports/check.json".to_string(),
        records_json: Ok(payload.to_string()),
    });
    assert!(
        report.warnings.is_empty(),
        "unexpected warnings: {:?}",
        report.warnings
    );
    let records = &report.records;

    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.language, "python");
    assert_eq!(record.language_status, "preview");
    assert_eq!(record.kind, "MissingBoundaryAssertion");
    assert_eq!(record.scope, "pr_local");
    assert_eq!(record.repairability, "repairable");
    assert!(projection_eligible(record, "agent_packet"));
    assert!(!projection_eligible(record, "gate_candidate"));
    assert_eq!(
        record.verification_commands,
        vec!["pytest tests/test_pricing.py::test_calculate_discount_smoke".to_string()]
    );
    let route = record
        .repair_route
        .as_ref()
        .ok_or("expected repair route")?;
    assert_eq!(route.route_kind, "StrengthenExistingTest");
    assert_eq!(route.target_file.as_deref(), Some("tests/test_pricing.py"));
    assert_eq!(
        route.missing_discriminator.as_deref(),
        Some("amount == threshold")
    );
    assert_eq!(
        route.related_test.as_deref(),
        Some("test_calculate_discount_smoke")
    );
    assert_eq!(route.target_line, Some(4));
    assert_eq!(
        record
            .anchor
            .as_ref()
            .and_then(|anchor| anchor.file.as_deref()),
        Some("src/pricing.py")
    );
    assert_eq!(record.authority_boundary, "preview_advisory_only");
    assert_eq!(
        record.regeneration_commands,
        vec!["ripr check --root . --json > target/ripr/reports/after-check.json".to_string()]
    );
    let receipt_cmd = record.receipt_command.as_deref().unwrap_or("");
    assert!(
        receipt_cmd.starts_with("ripr receipt write --gap "),
        "receipt_command must be canonical ripr receipt write per RIPR-SPEC-0079, got: {receipt_cmd}"
    );
    assert!(
        !receipt_cmd.contains("ripr outcome"),
        "receipt_command must not contain ripr outcome, got: {receipt_cmd}"
    );
    let packet = crate::output::agent_seam_packets::render_agent_gap_record_packet_json(
        "target/ripr/reports/gap-decision-ledger.json",
        record,
    )?;
    assert!(
        packet.contains("\"receipt_status\": \"available\""),
        "expected packet receipt availability in {packet}"
    );
    Ok(())
}

#[test]
fn check_output_python_orthogonal_card_stays_advisory() -> Result<(), String> {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: "fixtures/python_adversarial_same_method_other_class/input".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "fixtures/python_adversarial_same_method_other_class/expected/check.json"
            .to_string(),
        records_json: Ok(python_wrong_owner_check_output()),
    });
    assert!(
        report.warnings.is_empty(),
        "unexpected warnings: {:?}",
        report.warnings
    );
    assert_eq!(report.records.len(), 1, "fixture must yield one gap record");
    let record = &report.records[0];
    assert_eq!(record.language, "python");
    assert_eq!(record.language_status, "preview");
    assert!(
        !projection_eligible(record, "agent_packet"),
        "orthogonal wrong-owner evidence must remain advisory"
    );
    assert_eq!(
        record.receipt_command, None,
        "an ineligible advisory record must not receive a receipt command"
    );
    assert_eq!(report.summary.projection_agent_packet_eligible, 0);
    Ok(())
}

#[test]
fn check_output_python_no_strong_oracle_card_is_agent_packet_eligible() -> Result<(), String> {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: "fixtures/python_boundary_gap/input".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "fixtures/python_boundary_gap/expected/check.json".to_string(),
        records_json: Ok(python_boundary_gap_check_output()),
    });
    if report.records.len() != 1 {
        return Err(format!(
            "boundary fixture must yield one record: {:?}",
            report.warnings
        ));
    }
    let record = &report.records[0];
    if !projection_eligible(record, "agent_packet")
        || record.receipt_command.as_deref().is_none_or(str::is_empty)
        || report.summary.projection_agent_packet_eligible != 1
    {
        return Err("bounded unknown/no_strong_oracle record was not delegatable".to_string());
    }
    Ok(())
}

#[test]
fn check_output_python_whitespace_verify_is_not_repairable_or_receipt_backed() -> Result<(), String>
{
    let mut check_output: Value = serde_json::from_str(&python_boundary_gap_check_output())
        .map_err(|error| format!("parse Python boundary fixture: {error}"))?;
    let command = check_output
        .get_mut("findings")
        .and_then(Value::as_array_mut)
        .and_then(|findings| findings.first_mut())
        .and_then(|finding| finding.get_mut("python_repair_card"))
        .and_then(|card| card.get_mut("verify"))
        .and_then(|verify| verify.get_mut("command"))
        .ok_or_else(|| "Python boundary fixture verify command missing".to_string())?;
    *command = Value::String(" \t ".to_string());

    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: "fixtures/python_boundary_gap/input".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "mutated-python-boundary-check.json".to_string(),
        records_json: Ok(check_output.to_string()),
    });
    let record = report
        .records
        .first()
        .ok_or_else(|| "whitespace mutation did not produce an advisory record".to_string())?;
    if record.repairability != "unknown"
        || record.repair_route.is_some()
        || !record.verification_commands.is_empty()
        || record.receipt_command.is_some()
        || projection_eligible(record, "agent_packet")
        || projection_eligible(record, "pr_comment")
        || report.summary.projection_agent_packet_eligible != 0
    {
        return Err(format!(
            "whitespace verify retained repair authority: {record:?}"
        ));
    }
    let markdown = render_gap_decision_ledger_markdown(&report);
    if markdown.contains("- Verify:") || markdown.contains("- Receipt:") {
        return Err(format!(
            "whitespace verify or derived receipt leaked into Markdown: {markdown}"
        ));
    }
    Ok(())
}

#[test]
fn python_agent_packet_alignment_pairs_fail_closed() -> Result<(), String> {
    let accepted = [
        ("direct", "strong_oracle_observes_owner_name"),
        (
            "direct",
            "strong_oracle_observes_owner_method_on_bound_receiver",
        ),
        ("unknown", "no_strong_oracle"),
    ];
    for (alignment, reason) in accepted {
        if !python_agent_packet_eligibility(
            "repairable",
            true,
            true,
            true,
            "actionable",
            Some(alignment),
            Some(reason),
            false,
            false,
            None,
        )
        .0
        {
            return Err(format!("expected accepted pair {alignment}/{reason}"));
        }
    }
    // The orthogonal pair is delegated only with the analyzer's
    // unread-owner-result-field fact, under its own reason.
    let orthogonal = (
        Some("orthogonal"),
        Some("strong_oracle_observes_different_sink"),
    );
    if python_agent_packet_eligibility(
        "repairable",
        true,
        true,
        true,
        "actionable",
        orthogonal.0,
        orthogonal.1,
        true,
        false,
        None,
    ) != (
        true,
        "python_unread_owner_result_field_with_bounded_repair_route",
    ) {
        return Err("orthogonal pair with the unread fact must be accepted".to_string());
    }
    if python_agent_packet_eligibility(
        "repairable",
        true,
        true,
        true,
        "actionable",
        orthogonal.0,
        orthogonal.1,
        false,
        true,
        None,
    ) != (
        true,
        "python_len_only_append_effect_with_bounded_repair_route",
    ) {
        return Err("orthogonal pair with the len-only append fact must be accepted".to_string());
    }
    let denied = [
        orthogonal,
        (Some("orthogonal"), Some("no_strong_oracle")),
        (Some("orthogonal"), Some("no_family_relevant_assertion")),
        (
            Some("orthogonal"),
            Some("other_behavior_assertion_passed_over"),
        ),
        (Some("orthogonal"), None),
        (None, Some("strong_oracle_observes_different_sink")),
        (Some("unknown"), Some("strong_oracle_observes_owner_name")),
        (Some("direct"), Some("no_strong_oracle")),
        (Some("mystery"), Some("no_strong_oracle")),
        (Some("unknown"), Some("mystery")),
        (Some("unknown"), None),
        (None, Some("no_strong_oracle")),
        (None, None),
    ];
    for (alignment, reason) in denied {
        // The fact never opens a pair other than the orthogonal one.
        let with_fact = (alignment, reason) != orthogonal;
        for unread in [false, with_fact] {
            if python_agent_packet_eligibility(
                "repairable",
                true,
                true,
                true,
                "actionable",
                alignment,
                reason,
                unread,
                false,
                None,
            )
            .0
            {
                return Err(format!(
                    "unexpected accepted pair {alignment:?}/{reason:?} (unread fact {unread})"
                ));
            }
        }
    }
    for requirements in [
        ("unknown", true, true, true, "actionable"),
        ("repairable", false, true, true, "actionable"),
        ("repairable", true, false, true, "actionable"),
        ("repairable", true, true, false, "actionable"),
        ("repairable", true, true, true, "report_only"),
    ] {
        for (alignment, reason, unread) in [
            ("unknown", "no_strong_oracle", false),
            ("orthogonal", "strong_oracle_observes_different_sink", true),
        ] {
            if python_agent_packet_eligibility(
                requirements.0,
                requirements.1,
                requirements.2,
                requirements.3,
                requirements.4,
                Some(alignment),
                Some(reason),
                unread,
                true,
                None,
            )
            .0
            {
                return Err(format!(
                    "ordinary requirements failed closed: {requirements:?} {alignment}/{reason}"
                ));
            }
        }
    }
    Ok(())
}

/// #22006: a repair that adds a new test for a changed `raise` opens only the
/// row whose related tests check no exception, and only for the test the
/// producer named.
#[test]
fn python_new_error_test_opens_one_reason_for_the_named_test() {
    let eligibility = |alignment, reason, line: bool, new_test| {
        python_agent_packet_eligibility(
            "repairable",
            true,
            true,
            line,
            "actionable",
            alignment,
            Some(reason),
            false,
            false,
            new_test,
        )
    };
    for alignment in [Some("orthogonal"), Some("unknown")] {
        assert_eq!(
            eligibility(
                alignment,
                "no_family_relevant_assertion",
                true,
                Some(PYTHON_NEW_ERROR_TEST)
            ),
            (true, PYTHON_NEW_ERROR_TEST)
        );
        assert!(!eligibility(alignment, "no_family_relevant_assertion", true, None).0);
        assert!(
            !eligibility(
                alignment,
                "no_family_relevant_assertion",
                false,
                Some(PYTHON_NEW_ERROR_TEST)
            )
            .0
        );
        assert!(
            !eligibility(
                alignment,
                "other_behavior_assertion_passed_over",
                true,
                Some(PYTHON_NEW_ERROR_TEST)
            )
            .0
        );
        assert!(
            !eligibility(
                alignment,
                "strong_oracle_observes_different_sink",
                true,
                Some(PYTHON_NEW_ERROR_TEST)
            )
            .0
        );
    }

    let adds = |action: &str, family: &str, evidence: &[&str]| {
        python_card_adds_new_test(
            &serde_json::json!({"probe": {"family": family}, "evidence": evidence}),
            &serde_json::json!({
                "repair_action": action,
                "suggested_location": {"test_name": "test_area"}
            }),
        ) == Some(PYTHON_NEW_ERROR_TEST)
    };
    let named = "suggested_new_test_beside: test_area";
    assert!(adds("add_new_test", "error_path", &[named]));
    assert!(!adds("strengthen_existing_test", "error_path", &[named]));
    assert!(!adds("add_new_test", "return_value", &[named]));
    assert!(!adds("add_new_test", "error_path", &[]));
    let other = "suggested_new_test_beside: test_other";
    assert!(!adds("add_new_test", "error_path", &[other]));
    assert!(!adds("add_new_test", "error_path", &[named, other]));
    let nested_on_windows = "suggested_pytest_project_cwd: packages/shop";
    assert!(!adds(
        "add_new_test",
        "error_path",
        &[named, nested_on_windows]
    ));
}

/// #21206: the first test of a new function opens its own reason, only for the
/// pair a finding without any related test carries.
#[test]
fn python_first_test_of_a_new_function_opens_its_own_reason() {
    let eligibility = |alignment, reason, new_test| {
        python_agent_packet_eligibility(
            "repairable",
            true,
            true,
            true,
            "actionable",
            Some(alignment),
            Some(reason),
            false,
            false,
            new_test,
        )
    };
    let first = Some(PYTHON_NEW_FUNCTION_TEST);
    assert_eq!(
        eligibility("unknown", "no_strong_oracle", first),
        (true, PYTHON_NEW_FUNCTION_TEST)
    );
    assert!(!eligibility("orthogonal", "strong_oracle_observes_different_sink", first).0);
    assert!(!eligibility("unknown", "no_family_relevant_assertion", first).0);

    let reason = |family: &str, evidence: &[&str]| {
        python_card_adds_new_test(
            &serde_json::json!({"probe": {"family": family}, "evidence": evidence}),
            &serde_json::json!({
                "repair_action": "add_new_test",
                "suggested_location": {"test_name": "test_area"}
            }),
        )
    };
    let beside = "suggested_new_test_beside: test_area";
    let new = "new_function_without_test: share";
    assert_eq!(reason("return_value", &[beside, new]), first);
    assert_eq!(reason("return_value", &[new]), None);
    assert_eq!(reason("error_path", &[beside, new]), None);

    // Refused on Windows, it opens no other reason either.
    let windows = format!("{}packages/shop", crate::domain::WINDOWS_PYTEST_PROJECT_CWD);
    assert_eq!(reason("return_value", &[beside, new, &windows]), None);
    let alignment = |action: &str, evidence: &[&str]| {
        let finding = serde_json::json!({
            "oracle_alignment": "unknown",
            "probe": {"family": "return_value"},
            "evidence": evidence
        });
        let card = serde_json::json!({
            "repair_action": action,
            "suggested_location": {"test_name": "test_area"}
        });
        python_card_oracle_alignment(&finding, &card).map(str::to_string)
    };
    let known = Some("unknown".to_string());
    assert_eq!(alignment("add_new_test", &[beside, new]), known);
    assert_eq!(alignment("add_new_test", &[beside, new, &windows]), None);
    assert_eq!(alignment("strengthen_existing_test", &[&windows]), known);
}

#[test]
fn python_len_only_append_effect_binds_receiver_and_container() {
    let card = serde_json::json!({
        "suggested_location": {"test_name": "test_collects"},
        "missing_discriminator": "buf contents == [<expected value>]"
    });
    let finding = |expression: &str, observed_sink: &str| {
        serde_json::json!({
            "observed_sink": observed_sink,
            "probe": {"family": "side_effect", "expression": expression},
            "evidence": ["related_test_relation: syntactic_call (test_collects)"]
        })
    };
    // The append receiver, the len() argument and the suggested
    // container are the same name: the gate opens.
    assert!(python_card_len_only_append_effect(
        &finding("buf.append(msg.upper())", "assert len(buf) == 1"),
        &card
    ));
    assert!(python_card_len_only_append_effect(
        &finding("self.buf.append(msg)", "assert len(self.buf) == 1"),
        &card
    ));
    // A receiver-mismatched len() does not convert.
    assert!(!python_card_len_only_append_effect(
        &finding("buf.append(msg.upper())", "assert len(other) == 1"),
        &card
    ));
    // An append on another receiver does not convert either.
    assert!(!python_card_len_only_append_effect(
        &finding("other.append(msg.upper())", "assert len(buf) == 1"),
        &card
    ));
    // `.push(` is not a Python list append.
    assert!(!python_card_len_only_append_effect(
        &finding("buf.push(msg)", "assert len(buf) == 1"),
        &card
    ));
    // A len() call used as a subscript index observes the contents at
    // that position, not only the length.
    assert!(!python_card_len_only_append_effect(
        &finding(
            "buf.append(msg.upper())",
            "assert buf[len(buf) - 1] == 'HI'"
        ),
        &card
    ));
}

#[test]
fn other_behavior_assertion_passed_over_repair_card_is_not_delegated() -> Result<(), String> {
    let payload = serde_json::json!({
        "findings": [{
            "id": "probe:src_app.py:python_preview:passed_over",
            "classification": "weakly_exposed",
            "source_currentness": "candidate_current",
            "canonical_gap_id": "gap:python:src/app.py:scale:return_value:return_value:x*3",
            "probe": {
                "file": "src/app.py",
                "line": 4,
                "family": "return_value"
            },
            "oracle_alignment": "unknown",
            "alignment_reason": "other_behavior_assertion_passed_over",
            "superseded_alignment_reason": "strong_oracle_observes_different_sink",
            "related_tests": [{
                "name": "test_scale",
                "file": "tests/test_app.py",
                "line": 6,
                "oracle": "assert scale(2) > 0"
            }],
            "python_repair_card": {
                "canonical_gap_id": "gap:python:src/app.py:scale:return_value:return_value:x*3",
                "language": "python",
                "language_status": "preview",
                "authority_boundary": "preview_advisory_only",
                "repair_action": "strengthen_existing_test",
                "changed_owner": "scale",
                "changed_behavior": "return_value changed at src/app.py:4",
                "missing_discriminator": "scale(2) == 6",
                "suggested_assertion": "Assert the changed return value directly.",
                "suggested_location": {
                    "test_file": "tests/test_app.py",
                    "test_name": "test_scale"
                },
                "verify": {
                    "command": "python -m pytest tests/test_app.py::test_scale"
                },
                "receipt": {
                    "command": null,
                    "status": "unavailable_until_python_gap_ledger"
                },
                "stop_conditions": ["Stop if imports, fixtures, or test setup cannot call the changed owner."],
                "limits": ["Syntax-first Python preview evidence only."]
            }
        }]
    });
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: "fixtures/python_family_selection_passed_over_card/input".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "expected/check.json".to_string(),
        records_json: Ok(payload.to_string()),
    });
    let record = report
        .records
        .first()
        .ok_or_else(|| "passed-over card must produce a gap record".to_string())?;
    if projection_eligible(record, "agent_packet") {
        return Err("other_behavior_assertion_passed_over must not delegate".to_string());
    }
    Ok(())
}

#[test]
fn python_repair_card_corpus_pins_alignment_inventory() -> Result<(), String> {
    let fixture_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| "workspace root missing".to_string())?
        .join("fixtures");
    let mut observed: BTreeMap<(String, RepairCardAlignment), usize> = BTreeMap::new();
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(&fixture_root).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("python") {
            continue;
        }
        // Read the pin before looking for goldens, so a file left in a
        // fixture without `expected/check.json` is reported as pinning
        // cards the fixture does not carry.
        let inventory = entry.path().join(REPAIR_CARDS_FILE);
        if inventory.is_file() {
            let text = fs::read_to_string(&inventory).map_err(|error| error.to_string())?;
            files.insert(name.clone(), parse_repair_cards_file(&text));
        }
        let check = entry.path().join("expected/check.json");
        if !check.is_file() {
            continue;
        }
        let text = fs::read_to_string(&check).map_err(|error| error.to_string())?;
        let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
        let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
            root: name.clone(),
            generated_at: "test".to_string(),
            source_kind: GapDecisionLedgerSourceKind::CheckOutput,
            records_path: check.display().to_string(),
            records_json: Ok(text),
        });
        let repair_card_findings: Vec<&Value> = value
            .get("findings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|finding| finding.get("python_repair_card").is_some())
            .collect();
        let mut source_ids = BTreeSet::new();
        for finding in &repair_card_findings {
            let canonical_gap_id = string_at(finding, &["python_repair_card", "canonical_gap_id"])
                .or_else(|| string_at(finding, &["canonical_gap_id"]))
                .ok_or_else(|| format!("repair card has no canonical gap id: {name}"))?;
            insert_unique_python_repair_card_source_id(&mut source_ids, canonical_gap_id, &name)?;
        }
        require_one_record_per_python_repair_card(&report.records, &source_ids, &name)?;
        for finding in repair_card_findings {
            let pair = (
                string_at(finding, &["oracle_alignment"]),
                string_at(finding, &["alignment_reason"]),
            );
            let canonical_gap_id = string_at(finding, &["python_repair_card", "canonical_gap_id"])
                .or_else(|| string_at(finding, &["canonical_gap_id"]))
                .ok_or_else(|| format!("repair card has no canonical gap id: {name}"))?;
            let record = report
                .records
                .iter()
                .find(|record| record.canonical_gap_id == canonical_gap_id)
                .ok_or_else(|| {
                    format!("repair card record missing from ledger: {name}/{canonical_gap_id}")
                })?;
            let eligible = projection_eligible(record, "agent_packet");
            match pair {
                (Some("direct"), Some("strong_oracle_observes_owner_name"))
                | (Some("direct"), Some("strong_oracle_observes_owner_method_on_bound_receiver")) =>
                {
                    *observed.entry((name.clone(), Direct)).or_default() += 1;
                    if !eligible {
                        return Err(format!("direct fixture denied: {name}"));
                    }
                }
                (Some("unknown"), Some("no_strong_oracle")) => {
                    *observed.entry((name.clone(), NoStrongOracle)).or_default() += 1;
                    if !eligible {
                        return Err(format!("no-strong fixture denied: {name}"));
                    }
                }
                // #16973: a strong oracle on `src.lib.months(...)` through
                // `import src.lib` aligns directly, but the ledger has no
                // delegatable route for that pair, so the card stays out of
                // agent packets (fail-closed).
                (Some("direct"), Some("strong_oracle_observes_owner_call_through_module")) => {
                    *observed
                        .entry((name.clone(), DirectThroughModule))
                        .or_default() += 1;
                    if eligible {
                        return Err(format!("through-module fixture eligible: {name}"));
                    }
                }
                (_, Some("no_family_relevant_assertion"))
                | (Some("unknown" | "direct"), Some("other_behavior_assertion_passed_over")) => {
                    *observed.entry((name.clone(), FamilySelection)).or_default() += 1;
                    // #22006: only a new test beside the related one starts here.
                    if eligible
                        != python_card_adds_new_test(finding, &finding["python_repair_card"])
                            .is_some()
                    {
                        return Err(format!(
                            "no-family-relevant fixture eligibility is {eligible}: {name}"
                        ));
                    }
                }
                (Some("orthogonal"), Some("strong_oracle_observes_different_sink")) => {
                    *observed.entry((name.clone(), Orthogonal)).or_default() += 1;
                    if eligible {
                        return Err(format!("orthogonal fixture eligible: {name}"));
                    }
                }
                // #19864: the strong oracle observes the changed sink token
                // but no call places the boundary input; the ledger has no
                // delegatable route for this pair (fail-closed).
                (Some("changed_sink_token"), Some("strong_oracle_observes_changed_sink_token")) => {
                    *observed
                        .entry((name.clone(), ChangedSinkToken))
                        .or_default() += 1;
                    if eligible {
                        return Err(format!("changed-sink-token fixture eligible: {name}"));
                    }
                }
                (Some("orthogonal"), Some("other_behavior_assertion_passed_over")) => {
                    *observed.entry((name.clone(), Orthogonal)).or_default() += 1;
                    if eligible {
                        return Err(format!("orthogonal fixture eligible: {name}"));
                    }
                }
                other => {
                    return Err(format!(
                        "unexpected repair-card alignment in {name}: {other:?}"
                    ));
                }
            }
        }
    }
    if observed.is_empty() {
        return Err("no Python repair card was read from fixtures/python*".to_string());
    }
    python_repair_card_inventory_drift(&files, &observed)
}

#[test]
fn python_repair_card_corpus_rejects_duplicate_produced_record() -> Result<(), String> {
    let mut report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: "fixtures/python_boundary_gap/input".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "fixtures/python_boundary_gap/expected/check.json".to_string(),
        records_json: Ok(python_boundary_gap_check_output()),
    });
    let record = report
        .records
        .first()
        .cloned()
        .ok_or_else(|| "boundary fixture must produce a record".to_string())?;
    let source_ids = BTreeSet::from([record.canonical_gap_id.clone()]);
    report.records.push(record);

    let error = require_one_record_per_python_repair_card(
        &report.records,
        &source_ids,
        "python_boundary_gap",
    )
    .err()
    .ok_or_else(|| "duplicate produced record passed corpus oracle".to_string())?;
    if !error.contains("produced=2") {
        return Err(format!("unexpected duplicate-record error: {error}"));
    }
    Ok(())
}

#[test]
fn python_repair_card_corpus_cardinality_mutations_fail_closed() -> Result<(), String> {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: "fixtures/python_boundary_gap/input".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "fixtures/python_boundary_gap/expected/check.json".to_string(),
        records_json: Ok(python_boundary_gap_check_output()),
    });
    let record = report
        .records
        .first()
        .cloned()
        .ok_or_else(|| "boundary fixture must produce a record".to_string())?;
    let source_ids = BTreeSet::from([record.canonical_gap_id.clone()]);

    let missing_error =
        require_one_record_per_python_repair_card(&[], &source_ids, "python_boundary_gap")
            .err()
            .ok_or_else(|| "missing produced record passed corpus oracle".to_string())?;
    if !missing_error.contains("produced=0") {
        return Err(format!("unexpected missing-record error: {missing_error}"));
    }

    let mut extra_record = record;
    extra_record.canonical_gap_id = "gap:python:synthetic:extra-repair-card".to_string();
    extra_record.gap_id = format!("gap:pr:{}", extra_record.canonical_gap_id);
    let mut extra_records = report.records.clone();
    extra_records.push(extra_record);
    let extra_error = require_one_record_per_python_repair_card(
        &extra_records,
        &source_ids,
        "python_boundary_gap",
    )
    .err()
    .ok_or_else(|| "extra produced repair-card record passed corpus oracle".to_string())?;
    if !extra_error.contains("unexpected produced Python repair-card record") {
        return Err(format!("unexpected extra-record error: {extra_error}"));
    }

    let mut duplicate_source_ids = BTreeSet::new();
    let source_id = source_ids
        .first()
        .ok_or_else(|| "source repair-card id missing".to_string())?;
    insert_unique_python_repair_card_source_id(
        &mut duplicate_source_ids,
        source_id,
        "python_boundary_gap",
    )?;
    let duplicate_source_error = insert_unique_python_repair_card_source_id(
        &mut duplicate_source_ids,
        source_id,
        "python_boundary_gap",
    )
    .err()
    .ok_or_else(|| "duplicate source repair-card id passed corpus oracle".to_string())?;
    if !duplicate_source_error.contains("duplicate source repair-card canonical gap id") {
        return Err(format!(
            "unexpected duplicate-source error: {duplicate_source_error}"
        ));
    }
    Ok(())
}

#[test]
fn check_output_typescript_repair_packet_becomes_agent_packet_gap_record() -> Result<(), String> {
    let payload = serde_json::json!({
        "findings": [{
            "id": "probe:src_discount.ts:typescript_preview:2396aec1",
            "source_currentness": "candidate_current",
            "classification": "weakly_exposed",
            "source_currentness": "candidate_current",
            "probe": {
                "file": "src/discount.ts",
                "line": 2,
                "family": "predicate"
            },
            "related_tests": [{
                "name": "applyDiscount applies discount when amount meets threshold",
                "file": "tests/discount.test.ts",
                "line": 3
            }],
            "typescript_preview_card": {
                "changed_behavior": "predicate changed at src/discount.ts:2: `if (amount >= threshold) {`"
            },
            "typescript_repair_packet": {
                "schema_version": "0.3",
                "source": "typescript_preview_projection",
                "gap_id": "probe:src_discount.ts:typescript_preview:2396aec1",
                "canonical_gap_id": "gap:typescript:typescript_preview:2396aec1",
                "language": "typescript",
                "language_status": "preview",
                "authority_boundary": "preview_advisory_only",
                "file": "src/discount.ts",
                "line": 2,
                "owner": "applyDiscount",
                "verify_command": "jest tests/discount.test.ts",
                "receipt_command": "ripr outcome --before <baseline> --after <repair> --verify-cmd \"jest tests/discount.test.ts\" --out target/ripr/receipts/gap_typescript_typescript_preview_2396aec1.targeted-test-outcome.json",
                "allowed_edit_surface": ["tests/discount.test.ts"],
                "forbidden_files": ["src/discount.ts"],
                "must_not_change": [
                    "Do not edit production code unless the focused proof exposes a real product defect.",
                    "Do not treat preview-language evidence as gate authority."
                ],
                "assertion_shape": "expect(result).toBe(50)",
                "repair_kind": "AddBoundaryAssertion",
                "target_test": "tests/discount.test.ts::applyDiscount applies discount when amount meets threshold",
                "missing_discriminator": "amount == threshold"
            }
        }]
    });
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "target/ripr/reports/check.json".to_string(),
        records_json: Ok(payload.to_string()),
    });
    assert!(
        report.warnings.is_empty(),
        "unexpected warnings: {:?}",
        report.warnings
    );
    let records = &report.records;

    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.language, "typescript");
    assert_eq!(record.language_status, "preview");
    assert_eq!(record.kind, "MissingBoundaryAssertion");
    assert_eq!(record.evidence_class, "predicate_boundary");
    assert_eq!(record.scope, "pr_local");
    assert_eq!(record.repairability, "repairable");
    assert!(projection_eligible(record, "agent_packet"));
    assert!(!projection_eligible(record, "gate_candidate"));
    assert_eq!(
        record.verification_commands,
        vec!["jest tests/discount.test.ts".to_string()]
    );
    let route = record
        .repair_route
        .as_ref()
        .ok_or("expected repair route")?;
    assert_eq!(route.route_kind, "AddBoundaryAssertion");
    assert_eq!(route.target_file.as_deref(), Some("tests/discount.test.ts"));
    assert_eq!(
        route.missing_discriminator.as_deref(),
        Some("amount == threshold")
    );
    assert_eq!(
        route.related_test.as_deref(),
        Some("tests/discount.test.ts::applyDiscount applies discount when amount meets threshold")
    );
    assert_eq!(route.target_line, Some(3));
    assert_eq!(
        record
            .anchor
            .as_ref()
            .and_then(|anchor| anchor.file.as_deref()),
        Some("src/discount.ts")
    );
    assert_eq!(record.authority_boundary, "preview_advisory_only");
    assert_eq!(
        record.regeneration_commands,
        vec!["ripr check --root . --json > target/ripr/reports/after-check.json".to_string()]
    );
    let receipt_cmd = record.receipt_command.as_deref().unwrap_or("");
    assert!(
        receipt_cmd.starts_with("ripr receipt write --gap "),
        "receipt_command must join the canonical receipt loop, got: {receipt_cmd}"
    );
    assert!(
        !receipt_cmd.contains("ripr outcome"),
        "gap-ledger receipt command must not keep the check-output packet outcome command, got: {receipt_cmd}"
    );
    let packet = crate::output::agent_seam_packets::render_agent_gap_record_packet_json(
        "target/ripr/reports/gap-decision-ledger.json",
        record,
    )?;
    assert!(
        packet.contains("\"receipt_status\": \"available\""),
        "expected packet receipt availability in {packet}"
    );
    Ok(())
}

#[test]
fn check_output_typescript_family_no_action_preserves_language() {
    for language in ["typescript", "javascript"] {
        let payload = serde_json::json!({
            "findings": [{
                "id": format!("probe:src_discount.js:typescript_preview:2396aec1:no_action:{language}"),
                "language": language,
                "language_status": "preview",
                "classification": "exposed",
                "probe": {"file": "src/discount.js", "line": 2, "family": "predicate"}
            }]
        });
        let report = check_output_ledger(payload.to_string());
        assert_eq!(report.records.len(), 1, "{language}: {:?}", report.warnings);
        let record = &report.records[0];
        assert_eq!(record.language, language);
        assert_eq!(record.repairability, "no_action");
        // The synthesized identity stays in the TypeScript-family namespace
        // while the record reports the producer language.
        assert!(
            record
                .canonical_gap_id
                .starts_with("gap:typescript:src/discount.js:"),
            "{language}: {}",
            record.canonical_gap_id
        );
        assert_eq!(record.gap_id, format!("gap:pr:{}", record.canonical_gap_id));
    }
}

#[test]
fn check_output_typescript_family_repair_packet_preserves_language() -> Result<(), String> {
    for language in ["typescript", "javascript"] {
        for supplied_id in [true, false] {
            let mut packet = serde_json::json!({
                "source": "typescript_preview_projection",
                "gap_id": format!("probe:src_discount.js:typescript_preview:2396aec1:{language}"),
                "language": language,
                "language_status": "preview",
                "authority_boundary": "preview_advisory_only",
                "file": "src/discount.js",
                "line": 2,
                "owner": "applyDiscount",
                "verify_command": "jest tests/discount.test.js",
                "receipt_command": "ripr receipt write --gap gap:typescript:typescript_preview:2396aec1 --verify-command 'jest tests/discount.test.js' --status not_run",
                "allowed_edit_surface": ["tests/discount.test.js"],
                "assertion_shape": "expect(applyDiscount(100, 100)).toBe(expected)",
                "repair_kind": "AddBoundaryAssertion",
                "target_test": "tests/discount.test.js::discounts",
                "missing_discriminator": "amount == threshold"
            });
            if supplied_id {
                packet["canonical_gap_id"] =
                    Value::from("gap:typescript:typescript_preview:2396aec1");
            }
            let payload = serde_json::json!({
                "findings": [{
                    "id": format!("probe:src_discount.js:typescript_preview:2396aec1:{language}"),
                    "language": language,
                    "language_status": "preview",
                    "classification": "weakly_exposed",
                    "probe": {"file": "src/discount.js", "line": 2, "family": "predicate"},
                    "related_tests": [{"name": "discounts", "file": "tests/discount.test.js", "line": 3}],
                    "typescript_preview_card": {"changed_behavior": "predicate changed"},
                    "typescript_repair_packet": packet
                }]
            });
            let report = check_output_ledger(payload.to_string());
            assert_eq!(report.records.len(), 1, "{language}: {:?}", report.warnings);
            let record = &report.records[0];
            assert_eq!(record.language, language);
            let expected = if supplied_id {
                "gap:typescript:typescript_preview:2396aec1".to_string()
            } else {
                "gap:typescript:check-output:item_0".to_string()
            };
            assert_eq!(
                record.canonical_gap_id, expected,
                "{language} {supplied_id}"
            );
            assert_eq!(record.gap_id, format!("gap:pr:{expected}"));
        }
    }

    let mut mismatched: Value = serde_json::from_str(&typescript_preview_gap_before_check_output())
        .map_err(|error| format!("parse TypeScript fixture: {error}"))?;
    mismatched["findings"][0]["language"] = Value::from("javascript");
    assert!(
        check_output_ledger(mismatched.to_string())
            .records
            .is_empty(),
        "a packet/finding language mismatch must fail closed"
    );
    Ok(())
}

#[test]
fn check_output_typescript_whitespace_verify_stays_non_actionable() -> Result<(), String> {
    let mut payload: Value = serde_json::from_str(&typescript_preview_gap_before_check_output())
        .map_err(|error| format!("parse TypeScript fixture: {error}"))?;
    let command = payload
        .get_mut("findings")
        .and_then(Value::as_array_mut)
        .and_then(|findings| findings.first_mut())
        .and_then(|finding| finding.get_mut("typescript_repair_packet"))
        .and_then(|packet| packet.get_mut("verify_command"))
        .ok_or_else(|| "TypeScript fixture verify command missing".to_string())?;
    *command = Value::String(" \t ".to_string());
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "mutated-typescript-check.json".to_string(),
        records_json: Ok(payload.to_string()),
    });
    let record = report
        .records
        .first()
        .ok_or_else(|| "whitespace TypeScript packet did not produce a record".to_string())?;
    assert_eq!(record.repairability, "unknown");
    assert!(record.repair_route.is_none());
    assert!(record.verification_commands.is_empty());
    assert!(record.receipt_command.is_none());
    assert!(!projection_eligible(record, "agent_packet"));
    assert_eq!(report.summary.projection_agent_packet_eligible, 0);
    Ok(())
}

/// Real `check --json` output for a TypeScript finding whose repair packet
/// the shared validator failed closed (#4105 unreachable boundary input).
fn typescript_fail_closed_packet_check_output() -> String {
    include_str!(
        "../../../../../fixtures/ts_repair_packet_boundary_unreachable/expected/check.json"
    )
    .to_string()
}

fn check_output_ledger(records_json: String) -> GapDecisionLedgerReport {
    build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "check.json".to_string(),
        records_json: Ok(records_json),
    })
}

#[test]
fn check_output_typescript_fail_closed_packet_becomes_non_delegatable_static_limit()
-> Result<(), String> {
    let payload = typescript_fail_closed_packet_check_output();
    // Fixture premise: the validator kept the packet closed and check
    // emitted no packet.
    let value: Value = serde_json::from_str(&payload)
        .map_err(|error| format!("parse fixture check output: {error}"))?;
    let finding = &value["findings"][0];
    assert_eq!(finding["language"], "typescript");
    assert!(finding.get("typescript_repair_packet").is_none());
    assert_eq!(
        finding["preview_actionability"]["repair_packet_ready"],
        false
    );

    let report = check_output_ledger(payload);
    assert_eq!(report.status, "advisory", "{:?}", report.warnings);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(report.records.len(), 1);
    let record = &report.records[0];
    assert_eq!(record.kind, "StaticLimitation");
    assert_eq!(record.language, "typescript");
    assert_eq!(record.scope, "pr_local");
    assert_eq!(record.gap_state, "static_limitation");
    assert_eq!(record.repairability, "analyzer_limitation");
    assert_eq!(
        record.static_limit_kind.as_deref(),
        Some("typescript_repair_packet_not_delegatable")
    );
    // The reason is the shared validator's projection, carried verbatim.
    assert_eq!(
        record.static_limit_detail.as_deref(),
        finding["preview_actionability"]["why_not_actionable"].as_str()
    );
    assert!(record.static_limit_detail.as_deref().is_some_and(|detail| detail
        .contains("validator: is not agent-packet eligible: derive an input that hits the boundary before this repair can be handed to an agent: observed call input `login('alice')` does not reach the missing check `user.length == 3`")));
    assert!(record.static_limits.iter().any(|limit| {
        limit["kind"] == "not_delegatable_target_shape"
            && limit["detail"] == "Add an exact boundary assertion for `user.length == 3`."
    }));
    assert_eq!(
        record
            .anchor
            .as_ref()
            .and_then(|anchor| anchor.file.as_deref()),
        Some("src/auth.ts")
    );
    assert_eq!(report.summary.static_limitation_total, 1);
    Ok(())
}

#[test]
fn check_output_typescript_family_unknown_preserves_advisory_limit() -> Result<(), String> {
    for (language, class) in [
        ("typescript", "static_unknown"),
        ("javascript", "static_unknown"),
        ("typescript", "infection_unknown"),
        ("javascript", "infection_unknown"),
    ] {
        let mut value: Value = serde_json::from_str(&typescript_fail_closed_packet_check_output())
            .map_err(|error| error.to_string())?;
        let finding = &mut value["findings"][0];
        finding["language"] = Value::from(language);
        finding["classification"] = Value::from(class);
        finding["preview_actionability"]["gap_state"] = Value::from("unknown");
        let reason = finding["preview_actionability"]["why_not_actionable"].clone();
        let report = check_output_ledger(value.to_string());
        assert_eq!(report.records.len(), 1, "{language}: {:?}", report.warnings);
        let record = &report.records[0];
        assert_eq!(record.language, language);
        assert_eq!(record.gap_state, "static_limitation");
        assert_eq!(record.static_limit_detail.as_deref(), reason.as_str());
        assert_eq!(record.repairability, "analyzer_limitation");
        assert!(record.repair_route.is_none());
        assert!(record.verification_commands.is_empty());
        assert!(record.receipt_command.is_none());
        for projection in [
            "agent_packet",
            "pr_comment",
            "gate_candidate",
            "ripr_zero_count",
            "ripr_plus_count",
        ] {
            assert!(!projection_eligible(record, projection), "{projection}");
        }
        // A language or reason the producer did not establish cannot be
        // manufactured into a supported static-limit record.
        value["findings"][0]["language"] = Value::from("rust");
        assert!(check_output_ledger(value.to_string()).records.is_empty());
        value["findings"][0]["language"] = Value::from(language);
        value["findings"][0]["preview_actionability"]["why_not_actionable"] = Value::from("");
        assert!(check_output_ledger(value.to_string()).records.is_empty());
    }
    Ok(())
}

// #4226 review: an exposed TypeScript finding also carries
// `repair_packet_ready: false`, but it has nothing to repair; it must not
// become a not-delegatable static limitation.
#[test]
fn check_output_typescript_exposed_finding_is_not_a_static_limitation() {
    let check = include_str!(
        "../../../../../fixtures/ts_predicate_boundary_optional_chaining/expected/check.json"
    );
    assert!(check.contains("\"already_observed\""));
    let report = check_output_ledger(check.to_string());
    assert!(
        report
            .records
            .iter()
            .all(|record| record.static_limit_kind.as_deref()
                != Some("typescript_repair_packet_not_delegatable")),
        "{:?}",
        report.records
    );
}

// An exposed TypeScript finding (for example after the boundary test a
// delegatable packet asked for) is a report-only no-action record, so the
// ledger is not empty and first-pr does not loop on "blocked".
#[test]
fn check_output_typescript_exposed_finding_is_a_report_only_no_action_record() {
    let check = include_str!(
        "../../../../../fixtures/ts_predicate_boundary_optional_chaining/expected/check.json"
    );
    assert!(check.contains("\"classification\": \"exposed\""));
    let report = check_output_ledger(check.to_string());
    assert_eq!(report.status, "advisory", "{:?}", report.warnings);
    assert!(!report.records.is_empty());
    for record in &report.records {
        assert_eq!(record.language, "typescript");
        assert_eq!(record.gap_state, "already_observed");
        assert_eq!(record.kind, "NoActionAlreadyObserved");
        assert_eq!(record.repairability, "no_action");
        assert!(record.repair_route.is_none());
        assert!(record.verification_commands.is_empty());
        assert!(record.receipt_command.is_none());
        for projection in ["agent_packet", "pr_comment", "gate_candidate"] {
            assert!(!projection_eligible(record, projection), "{projection}");
        }
    }
    assert_eq!(report.summary.no_action_total, report.records.len());
}

#[test]
fn check_output_typescript_fail_closed_packet_is_never_delegatable() -> Result<(), String> {
    let report = check_output_ledger(typescript_fail_closed_packet_check_output());
    let record = report
        .records
        .first()
        .ok_or_else(|| "fail-closed TypeScript finding produced no record".to_string())?;
    assert!(record.repair_route.is_none());
    assert!(record.verification_commands.is_empty());
    assert!(record.receipt_command.is_none());
    assert!(record.safe_gate_predicate.is_none());
    for projection in [
        "agent_packet",
        "pr_comment",
        "gate_candidate",
        "lsp_diagnostic",
        "ripr_zero_count",
        "ripr_plus_count",
    ] {
        assert!(
            !projection_eligible(record, projection),
            "{projection} must stay ineligible"
        );
    }
    assert!(
        crate::output::agent_seam_packets::validate_agent_gap_record_packet(record).is_err(),
        "the shared validator must reject the non-delegatable record"
    );
    assert_eq!(report.summary.projection_agent_packet_eligible, 0);
    assert_eq!(report.summary.projection_gate_candidate, 0);

    // This path reads readiness only from the validator's projection: a
    // finding that claims readiness without a packet, or carries no
    // readiness at all, gets no record here (and so no promotion).
    for ready in [Some(Value::Bool(true)), None] {
        let mut payload: Value =
            serde_json::from_str(&typescript_fail_closed_packet_check_output())
                .map_err(|error| format!("parse fixture check output: {error}"))?;
        let actionability = payload["findings"][0]["preview_actionability"]
            .as_object_mut()
            .ok_or_else(|| "preview_actionability missing".to_string())?;
        match ready {
            Some(value) => {
                actionability.insert("repair_packet_ready".to_string(), value);
            }
            None => {
                actionability.remove("repair_packet_ready");
            }
        }
        let report = check_output_ledger(payload.to_string());
        assert!(
            report.records.is_empty(),
            "no packet and repair_packet_ready != false must not form a record: {:?}",
            report.records
        );
    }
    Ok(())
}

// The no-card premise is the rebound-constant fixture: `global` can rebind
// `DISCOUNT_THRESHOLD`, so it stays unresolved and no card forms (#4227).
// The same-stem sibling fixture carried this premise until #4227 resolved
// its once-bound constant and gave it a card.
fn python_no_repair_card_check_output() -> String {
    include_str!(
        "../../../../../fixtures/python_rebound_constant_boundary_limit/expected/check.json"
    )
    .to_string()
}

fn python_no_repair_card_records(report: &GapDecisionLedgerReport) -> Vec<&GapRecord> {
    report
        .records
        .iter()
        .filter(|record| {
            record.static_limit_kind.as_deref() == Some("python_repair_card_unavailable")
        })
        .collect()
}

// #4216: a weakly exposed Python finding that check emitted without a
// repair card and without a static limit used to form no ledger record, so
// first-pr ended at a bare generic "no actionable gap". It now forms a
// non-delegatable static-limitation record that names why and the manual
// step, and never promotes.
#[test]
fn check_output_python_no_repair_card_finding_is_never_delegatable() -> Result<(), String> {
    let payload = python_no_repair_card_check_output();
    // Fixture premise: one weakly exposed Python finding with no card, no
    // static limit, no missing discriminator and a non-heuristic relation.
    let value: Value = serde_json::from_str(&payload)
        .map_err(|error| format!("parse fixture check output: {error}"))?;
    let weak = value["findings"]
        .as_array()
        .ok_or_else(|| "findings missing".to_string())?
        .iter()
        .filter(|finding| finding["classification"] == "weakly_exposed")
        .collect::<Vec<_>>();
    assert_eq!(weak.len(), 1);
    assert_eq!(weak[0]["language"], "python");
    assert!(weak[0].get("python_repair_card").is_none());
    assert!(weak[0].get("static_limit_kind").is_none());
    assert!(!python_finding_is_heuristic_only(weak[0]));

    let report = check_output_ledger(payload);
    let records = python_no_repair_card_records(&report);
    assert_eq!(records.len(), 1, "{:?}", report.records);
    let record = records[0];
    assert_eq!(record.kind, "StaticLimitation");
    assert_eq!(record.gap_state, "static_limitation");
    assert_eq!(record.repairability, "analyzer_limitation");
    assert_eq!(
        record.static_limit_detail.as_deref(),
        Some(
            "this Python preview finding has no repair card (static evidence cannot bind `DISCOUNT_THRESHOLD` to a test input, so the boundary equality cannot become a repair target), so `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; inspect the related test inputs and run the focused test, then rerun `ripr check`"
        )
    );
    assert!(record.repair_route.is_none());
    assert!(record.verification_commands.is_empty());
    assert!(record.receipt_command.is_none());
    assert!(record.safe_gate_predicate.is_none());
    for projection in [
        "agent_packet",
        "pr_comment",
        "gate_candidate",
        "lsp_diagnostic",
        "ripr_zero_count",
        "ripr_plus_count",
    ] {
        assert!(
            !projection_eligible(record, projection),
            "{projection} must stay ineligible"
        );
    }
    assert!(
        crate::output::agent_seam_packets::validate_agent_gap_record_packet(record).is_err(),
        "the shared validator must reject the non-delegatable record"
    );
    assert_eq!(report.summary.projection_agent_packet_eligible, 0);
    assert_eq!(report.summary.projection_gate_candidate, 0);
    Ok(())
}

#[test]
fn python_computed_operand_ledger_reads_the_typed_limit_and_keeps_the_refusal() -> Result<(), String>
{
    let mut finding = serde_json::json!({
        "language": "python",
        "classification": "weakly_exposed",
        "missing": ["arbitrary localized text"],
        "confidence_basis": [{
            "code": "boundary_input_not_established",
            "summary": "arbitrary localized summary"
        }]
    });
    let record = gap_record_from_python_no_repair_card_finding(&finding, 0)
        .ok_or("computed operand did not produce a no-card refusal")?;
    assert!(
        record
            .static_limit_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("inspect the related test inputs")
                && !detail.contains("add or strengthen"))
    );
    assert!(record.repair_route.is_none() && !projection_eligible(&record, "agent_packet"));
    // Same prose without the typed cap cannot manufacture this explanation.
    finding["confidence_basis"] = serde_json::json!([]);
    finding["missing"] = serde_json::json!(["boundary_input_not_established"]);
    let control = gap_record_from_python_no_repair_card_finding(&finding, 0)
        .ok_or("untyped control did not produce a no-card refusal")?;
    assert!(
        control
            .static_limit_detail
            .as_deref()
            .is_some_and(|detail| !detail.contains("inspect the related test inputs"))
    );
    Ok(())
}

// The other reason branch: a finding that names a missing discriminator
// but still has no card is held by incomplete placement or related-test
// evidence, and says so. Scoped to a non-boundary discriminator so the
// #11103 unresolved-operand arm keeps its own specific wording.
#[test]
fn check_output_python_no_repair_card_with_discriminator_names_incomplete_evidence()
-> Result<(), String> {
    let mut payload: Value = serde_json::from_str(&python_no_repair_card_check_output())
        .map_err(|error| format!("parse fixture check output: {error}"))?;
    let findings = payload["findings"]
        .as_array_mut()
        .ok_or_else(|| "findings missing".to_string())?;
    for finding in findings
        .iter_mut()
        .filter(|finding| finding["classification"] == "weakly_exposed")
    {
        finding["missing_discriminators"] =
            serde_json::json!([{"value": "amount == discount_threshold"}]);
        finding["confidence_basis"] = serde_json::json!([]);
        // Drop the unresolved-operand boundary shape so this case
        // exercises the placement-reason branch, not #11103.
        if let Some(missing) = finding["missing"].as_array_mut() {
            missing.clear();
        }
    }
    let report = check_output_ledger(payload.to_string());
    let records = python_no_repair_card_records(&report);
    assert_eq!(records.len(), 1, "{:?}", report.records);
    assert_eq!(
        records[0].static_limit_detail.as_deref(),
        Some(
            "this Python preview finding has no repair card (its test placement or related-test evidence is incomplete), so `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; add or strengthen a test by hand, then rerun `ripr check`"
        )
    );
    assert!(records[0].repair_route.is_none());
    Ok(())
}

// #13790: a several-comparison predicate names that reason in the record
// detail; the record stays a non-delegatable static limitation.
#[test]
fn check_output_python_no_repair_card_names_a_multi_comparison_predicate() -> Result<(), String> {
    let mut payload: Value = serde_json::from_str(&python_no_repair_card_check_output())
        .map_err(|error| format!("parse fixture check output: {error}"))?;
    let findings = payload["findings"]
        .as_array_mut()
        .ok_or_else(|| "findings missing".to_string())?;
    for finding in findings
        .iter_mut()
        .filter(|finding| finding["classification"] == "weakly_exposed")
    {
        finding["missing_discriminators"] = serde_json::json!([]);
        finding["confidence_basis"] = serde_json::json!([]);
        finding["missing"] = serde_json::json!([
            "A strong Python oracle reaches `discount`, but static evidence does not place a related test input at the changed predicate boundary. The changed predicate `rate < 0 or rate >= 1` holds 2 relational comparisons; static evidence cannot establish which boundary a related test call pins."
        ]);
    }
    let report = check_output_ledger(payload.to_string());
    let records = python_no_repair_card_records(&report);
    assert_eq!(records.len(), 1, "{:?}", report.records);
    assert_eq!(
        records[0].static_limit_detail.as_deref(),
        Some(
            "this Python preview finding has no repair card (the changed predicate `rate < 0 or rate >= 1` holds 2 comparisons, so static evidence cannot tell which boundary a test pins), so `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; add or strengthen a test by hand, then rerun `ripr check`"
        )
    );
    assert!(records[0].repair_route.is_none());
    assert!(!projection_eligible(records[0], "agent_packet"));
    Ok(())
}

// #5531: a repo-scoped finding (typed `analysis_scope: "repo"` in the check
// JSON) is held by the missing repo-mode repair_routing cell, so the record
// names the scope instead of placement. The same finding without the typed
// scope (diff mode) keeps the placement reason.
#[test]
fn check_output_python_no_repair_card_repo_scope_names_scope_not_placement() -> Result<(), String> {
    for with_discriminator in [false, true] {
        let mut payload: Value = serde_json::from_str(&python_no_repair_card_check_output())
            .map_err(|error| format!("parse fixture check output: {error}"))?;
        let findings = payload["findings"]
            .as_array_mut()
            .ok_or_else(|| "findings missing".to_string())?;
        for finding in findings
            .iter_mut()
            .filter(|finding| finding["classification"] == "weakly_exposed")
        {
            assert!(finding.get("analysis_scope").is_none(), "diff control");
            if with_discriminator {
                finding["missing_discriminators"] =
                    serde_json::json!([{"value": "amount == discount_threshold"}]);
            }
            finding["analysis_scope"] = Value::from("repo");
        }
        let report = check_output_ledger(payload.to_string());
        let records = python_no_repair_card_records(&report);
        assert_eq!(records.len(), 1, "{:?}", report.records);
        assert_eq!(
            records[0].static_limit_detail.as_deref(),
            Some(
                "this Python preview finding has no repair card (repo-mode findings have no repair routing (python/any/repo/repair_routing is not_proven)), so `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; inspect the related test inputs and run the focused test, then rerun `ripr check`"
            )
        );
        assert!(records[0].repair_route.is_none());
    }
    Ok(())
}

// #4226 review, carried to Python: an exposed finding has nothing to
// repair and a no-path finding is a test gap, not an analyzer limitation.
// A card, a static limit, or a heuristic-only link also keeps the finding
// on its own existing path. None may become this static limitation.
#[test]
fn check_output_python_no_repair_card_record_excludes_other_findings() -> Result<(), String> {
    type FindingMutation = (&'static str, fn(&mut Value));
    let mutations: [FindingMutation; 5] = [
        ("exposed", |finding| {
            finding["classification"] = Value::from("exposed");
        }),
        ("no_static_path", |finding| {
            finding["classification"] = Value::from("no_static_path");
        }),
        ("repair card", |finding| {
            finding["python_repair_card"] = serde_json::json!({});
        }),
        ("static limit", |finding| {
            finding["static_limit_kind"] = Value::from("dynamic_dispatch");
        }),
        ("heuristic only", |finding| {
            if let Some(evidence) = finding["evidence"].as_array_mut() {
                evidence.push(Value::from("related_test_uncertain: name similarity"));
            }
        }),
    ];
    for (label, mutate) in mutations {
        let mut payload: Value = serde_json::from_str(&python_no_repair_card_check_output())
            .map_err(|error| format!("parse fixture check output: {error}"))?;
        let findings = payload["findings"]
            .as_array_mut()
            .ok_or_else(|| "findings missing".to_string())?;
        for finding in findings
            .iter_mut()
            .filter(|finding| finding["classification"] == "weakly_exposed")
        {
            mutate(finding);
            // The producer's own gate, independent of dispatch order
            // (the no-action producer runs first for exposed/no-path).
            assert!(
                gap_record_from_python_no_repair_card_finding(finding, 0).is_none(),
                "{label} finding must not form a no-repair-card record"
            );
        }
        let report = check_output_ledger(payload.to_string());
        assert!(
            python_no_repair_card_records(&report).is_empty(),
            "{label} finding must not become a no-repair-card static limitation: {:?}",
            report.records
        );
    }
    Ok(())
}

#[test]
fn check_output_typescript_fixture_synthesizes_receipt_write_for_packet() -> Result<(), String> {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path:
            "fixtures/first_successful_pr/typescript-preview-gap/inputs/reports/before-check.json"
                .to_string(),
        records_json: Ok(typescript_preview_gap_before_check_output()),
    });
    assert!(
        report.warnings.is_empty(),
        "unexpected warnings: {:?}",
        report.warnings
    );
    assert_eq!(report.records.len(), 1);

    let record = &report.records[0];
    assert_eq!(
        record.canonical_gap_id,
        "gap:typescript:typescript_preview:2396aec1"
    );
    assert_eq!(record.language, "typescript");
    assert_eq!(record.language_status, "preview");
    assert_eq!(record.repairability, "repairable");
    assert!(projection_eligible(record, "agent_packet"));
    assert!(!projection_eligible(record, "gate_candidate"));
    // The recorded first-PR report predates #17346's coverage-off Jest form;
    // the ledger replays the command that report saved.
    assert_eq!(
        record.verification_commands,
        vec!["npx --no-install jest tests/discount.test.ts".to_string()]
    );
    let route = record
        .repair_route
        .as_ref()
        .ok_or("expected TypeScript fixture repair route")?;
    assert_eq!(route.route_kind, "AddBoundaryAssertion");
    assert_eq!(route.target_file.as_deref(), Some("tests/discount.test.ts"));
    assert_eq!(
        route.missing_discriminator.as_deref(),
        Some("amount == threshold")
    );
    assert_eq!(
        route.related_test.as_deref(),
        Some("tests/discount.test.ts::applyDiscount applies discount when amount meets threshold")
    );
    assert_eq!(
        record
            .anchor
            .as_ref()
            .and_then(|anchor| anchor.file.as_deref()),
        Some("src/discount.ts")
    );

    let receipt_cmd = record.receipt_command.as_deref().unwrap_or("");
    assert!(
        receipt_cmd.starts_with("ripr receipt write --gap "),
        "TypeScript fixture without packet receipt_command must synthesize canonical receipt write, got: {receipt_cmd}"
    );
    assert!(
        !receipt_cmd.contains("ripr outcome"),
        "gap-ledger receipt command must not reuse outcome receipt syntax, got: {receipt_cmd}"
    );
    Ok(())
}

/// #17346: a current check report carries the coverage-off Jest form; the
/// ledger passes it through to the record and its synthesized receipt
/// unchanged, as it passes the recorded report's plain form (previous test).
#[test]
fn check_output_typescript_current_jest_command_passes_through_to_record_and_receipt()
-> Result<(), String> {
    let recorded = "npx --no-install jest tests/discount.test.ts";
    let current = "npx --no-install jest --coverage=false tests/discount.test.ts";
    let saved = typescript_preview_gap_before_check_output();
    assert!(
        saved.contains(recorded),
        "fixture carries the recorded command"
    );
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "current-check.json".to_string(),
        records_json: Ok(saved.replace(recorded, current)),
    });
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let record = report.records.first().ok_or("one record")?;
    assert_eq!(record.verification_commands, vec![current.to_string()]);
    let receipt_cmd = record.receipt_command.as_deref().unwrap_or("");
    assert!(
        receipt_cmd.starts_with("ripr receipt write --gap "),
        "{receipt_cmd}"
    );
    assert!(receipt_cmd.contains("--coverage=false"), "{receipt_cmd}");
    Ok(())
}

/// #10709: the TypeScript ledger record carries the producer's
/// `source_currentness` and the run's `analysis_outcome`, which the shared
/// agent-packet validator and `first-pr` read before they recommend the
/// gap-bound `ripr agent repair` start. The checked-in portable ledger must
/// agree with what the producer emits for the saved check output, and a
/// finding without an established candidate-current source must not form
/// an agent-packet-eligible record.
#[test]
fn typescript_preview_fixture_ledger_carries_producer_currentness_and_outcome() -> Result<(), String>
{
    fn produce(payload: &Value) -> GapDecisionLedgerReport {
        build_gap_decision_ledger_report(GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "test".to_string(),
            source_kind: GapDecisionLedgerSourceKind::CheckOutput,
            records_path: "typescript-check.json".to_string(),
            records_json: Ok(payload.to_string()),
        })
    }
    let payload: Value = serde_json::from_str(&typescript_preview_gap_before_check_output())
        .map_err(|error| format!("parse TypeScript fixture: {error}"))?;
    let report = produce(&payload);
    let record = report
        .records
        .first()
        .ok_or("TypeScript fixture produced no record")?;
    assert_eq!(
        record.source_currentness.as_deref(),
        Some("candidate_current")
    );
    assert!(projection_eligible(record, "agent_packet"));
    assert_eq!(
        report
            .analysis_outcome
            .as_ref()
            .and_then(|outcome| outcome.get("analysis_complete"))
            .and_then(Value::as_bool),
        Some(true)
    );

    let ledger: Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/first_successful_pr/typescript-preview-gap/inputs/reports/gap-decision-ledger.json"
    ))
    .map_err(|error| format!("parse checked-in TypeScript ledger: {error}"))?;
    assert_eq!(
        ledger["analysis_outcome"],
        report.analysis_outcome.clone().unwrap_or(Value::Null)
    );
    let produced = gap_record_json_value(record)?;
    for key in [
        "canonical_gap_id",
        "source_currentness",
        "language",
        "repairability",
    ] {
        assert_eq!(
            ledger["records"][0][key], produced[key],
            "checked-in ledger record drifted from the producer on `{key}`"
        );
    }

    // Discriminating negatives: no established candidate-current source
    // (missing or unknown) keeps the record but turns the authority
    // projection off; a stale (moved) source forms no record at all.
    for currentness in [None, Some("unknown")] {
        let mut stale = payload.clone();
        let finding = stale["findings"][0]
            .as_object_mut()
            .ok_or("TypeScript finding must be an object")?;
        match currentness {
            Some(value) => {
                finding.insert("source_currentness".to_string(), Value::from(value));
            }
            None => {
                finding.remove("source_currentness");
            }
        }
        let report = produce(&stale);
        let record = report
            .records
            .first()
            .ok_or("a non-current TypeScript finding still forms an advisory record")?;
        assert_ne!(
            record.source_currentness.as_deref(),
            Some("candidate_current"),
            "{currentness:?}"
        );
        assert!(
            !projection_eligible(record, "agent_packet"),
            "{currentness:?}"
        );
    }
    let mut moved = payload;
    moved["findings"][0]["source_currentness"] = Value::from("moved_or_renamed");
    assert!(produce(&moved).records.is_empty());
    Ok(())
}

#[test]
fn check_output_perl_preview_card_becomes_markdown_advisory_gap_record() -> Result<(), String> {
    let finding = crate::output::perl_gap_record_projection::tests::complete_perl_finding();
    let card = crate::output::perl_gap_record_projection::perl_preview_projection_json(&finding)
        .ok_or("expected shared Perl preview projection")?;
    assert!(card.get("gap_record").is_some());
    let payload = serde_json::json!({
        "findings": [{
            "id": finding.id,
            "source_currentness": "candidate_current",
            "perl_preview_card": card,
        }]
    })
    .to_string();
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "target/ripr/reports/check.json".to_string(),
        records_json: Ok(payload.to_string()),
    });
    assert!(
        report.warnings.is_empty(),
        "unexpected warnings: {:?}",
        report.warnings
    );
    let records = &report.records;

    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.language, "perl");
    assert_eq!(record.language_status, "preview");
    assert_eq!(record.kind, "MissingValueAssertion");
    assert_eq!(record.scope, "pr_local");
    assert_eq!(record.policy_state, "not_policy_targeted");
    assert_eq!(record.repairability, "repairable");
    assert!(projection_eligible(record, "markdown_advisory"));
    assert!(!projection_eligible(record, "agent_packet"));
    assert!(!projection_eligible(record, "pr_comment"));
    assert!(!projection_eligible(record, "gate_candidate"));
    assert!(!projection_eligible(record, "ripr_zero_count"));
    assert!(!projection_eligible(record, "ripr_plus_count"));
    assert_eq!(record.receipt_command, None);
    assert!(record.regeneration_commands.is_empty());
    assert_eq!(
        record.verification_commands,
        vec!["prove t/app.t".to_string()]
    );
    let route = record
        .repair_route
        .as_ref()
        .ok_or("expected repair route")?;
    assert_eq!(route.route_kind, "AddExactReturnAssertion");
    assert_eq!(route.target_file.as_deref(), Some("t/app.t"));
    assert_eq!(route.related_test.as_deref(), Some("discount_smoke"));
    assert_eq!(route.target_line, Some(7));
    assert_eq!(route.missing_discriminator.as_deref(), Some("return_value"));
    assert_eq!(
        record
            .anchor
            .as_ref()
            .and_then(|anchor| anchor.file.as_deref()),
        Some("lib/My/App.pm")
    );
    assert_eq!(record.authority_boundary, "preview_advisory_only");
    assert_eq!(report.summary.preview_ineligible_total, 1);

    let markdown = render_gap_decision_ledger_markdown(&report);
    assert!(markdown.contains("language: `perl` / `preview`"));
    assert!(markdown.contains("Eligible projections: `markdown_advisory`"));
    assert!(markdown.contains("Verify:\n  - `prove t/app.t`"));
    assert!(!markdown.contains("Receipt:"));
    assert!(!markdown.contains("agent_packet"));
    assert!(!markdown.contains("pr_comment"));
    Ok(())
}

#[test]
fn embedded_perl_preview_gap_record_fails_closed_on_authority_promotion() -> Result<(), String> {
    let finding = crate::output::perl_gap_record_projection::tests::complete_perl_finding();
    let card = crate::output::perl_gap_record_projection::perl_preview_projection_json(&finding)
        .ok_or("expected shared Perl preview projection")?;
    let payload_for = |card: &Value| {
        serde_json::json!({
            "findings": [{
                "id": finding.id.clone(),
                "source_currentness": "candidate_current",
                "perl_preview_card": card,
            }]
        })
        .to_string()
    };
    let assert_rejected = |card: &Value, label: &str| -> Result<(), String> {
        let records = gap_records_from_check_output_json(&payload_for(card))
            .map_err(|error| format!("{label}: unexpected parse error: {error}"))?;
        assert!(records.is_empty(), "{label}: promoted record was accepted");
        Ok(())
    };

    let mut missing_record = card.clone();
    missing_record
        .as_object_mut()
        .ok_or("card object missing")?
        .remove("gap_record");
    assert_rejected(&missing_record, "missing embedded record")?;

    let mut delegated_receipt = card.clone();
    delegated_receipt["receipt"]["command"] = Value::from("ripr receipt write");
    assert_rejected(&delegated_receipt, "outer delegated receipt")?;

    let mut nested_receipt = card.clone();
    nested_receipt["gap_record"]["receipt_command"] = Value::from("ripr receipt write");
    assert_rejected(&nested_receipt, "nested receipt command")?;

    let mut agent_eligible = card.clone();
    agent_eligible["gap_record"]["projection_eligibility"]["agent_packet"]["eligible"] =
        Value::from(true);
    assert_rejected(&agent_eligible, "agent packet eligibility")?;

    let mut executed_verify = card.clone();
    executed_verify["verify"]["status"] = Value::from("executed");
    assert_rejected(&executed_verify, "executed verify status")?;

    let mut mismatched_verify = card.clone();
    mismatched_verify["verify"]["command"] = Value::from("prove t/other.t");
    assert_rejected(&mismatched_verify, "outer/embedded verify mismatch")?;

    let mut baseline_candidate = card.clone();
    baseline_candidate["baseline_candidate"] = Value::from(true);
    assert_rejected(&baseline_candidate, "baseline candidate")?;
    Ok(())
}

/// #17236 review counterexample: the embedded record must hold the producer's
/// complete redaction, not only the direct receipt/gate fields. Each mutation
/// is applied to the typed record and re-serialized, so a rejection comes from
/// the redaction check and not from a malformed shape failing to deserialize.
#[test]
fn embedded_perl_preview_gap_record_rejects_each_smuggled_operational_field() -> Result<(), String>
{
    fn route(record: &mut GapRecord) -> Result<&mut GapRepairRoute, String> {
        record
            .repair_route
            .as_mut()
            .ok_or_else(|| "embedded record has no repair route".to_string())
    }
    type Mutation = fn(&mut GapRecord);
    let finding = crate::output::perl_gap_record_projection::tests::complete_perl_finding();
    let card = crate::output::perl_gap_record_projection::perl_preview_projection_json(&finding)
        .ok_or("expected shared Perl preview projection")?;
    let embedded: GapRecord = serde_json::from_value(
        card.get("gap_record")
            .cloned()
            .ok_or("card carries no gap_record")?,
    )
    .map_err(|error| format!("embedded record does not deserialize: {error}"))?;
    let records_for = |record: &GapRecord| -> Result<Vec<GapRecord>, String> {
        let mut mutated = card.clone();
        mutated["gap_record"] = serde_json::to_value(record).map_err(|error| error.to_string())?;
        let payload = serde_json::json!({
            "findings": [{
                "id": finding.id.clone(),
                "source_currentness": "candidate_current",
                "perl_preview_card": mutated,
            }]
        })
        .to_string();
        gap_records_from_check_output_json(&payload).map_err(|error| error.to_string())
    };

    // Positive control: the unmodified typed round-trip is still accepted, so
    // every rejection below is caused by its single mutation.
    assert_eq!(records_for(&embedded)?.len(), 1, "unmutated round-trip");

    let record_mutations: [(&str, Mutation); 12] = [
        ("seam_id", |record| {
            record.seam_id = Some("seam:smuggled".to_string());
        }),
        ("regeneration_commands", |record| {
            record.regeneration_commands = vec!["echo smuggled regeneration".to_string()];
        }),
        ("source_currentness", |record| {
            record.source_currentness = Some("candidate_current".to_string());
        }),
        ("command_specs", |record| {
            record.command_specs = Some(GapRecordCommandSpecs::default());
        }),
        ("receipt", |record| {
            record.receipt = Some(GapReceipt::default());
        }),
        ("safe_gate_predicate", |record| {
            record.safe_gate_predicate = Some(SafeGatePredicate::default());
        }),
        ("typescript_package_root", |record| {
            record.typescript_package_root = Some("web".to_string());
        }),
        ("verify_cwd", |record| {
            record.verify_cwd = Some("nested".to_string());
        }),
        ("project_verify", |record| {
            record.project_verify = serde_json::from_value(serde_json::json!({
                "cwd": "nested",
                "program": "python",
                "args": ["-m", "pytest", "tests/test_x.py::test_x"],
            }))
            .ok();
        }),
        ("scope", |record| {
            record.scope = "repo".to_string();
        }),
        ("extra eligible projection", |record| {
            record.projection_eligibility.insert(
                "github_check".to_string(),
                ProjectionEligibility {
                    eligible: true,
                    reason: "smuggled".to_string(),
                },
            );
        }),
        ("missing ineligible projection", |record| {
            record.projection_eligibility.remove("ripr_plus_count");
        }),
    ];
    for (label, mutate) in record_mutations {
        let mut mutated = embedded.clone();
        mutate(&mut mutated);
        assert_ne!(mutated, embedded, "{label}: mutation changed nothing");
        assert!(
            records_for(&mutated)?.is_empty(),
            "{label}: smuggled record was accepted"
        );
    }

    let mut inspect = embedded.clone();
    route(&mut inspect)?.inspection_command = Some("echo smuggled inspect".to_string());
    assert!(
        records_for(&inspect)?.is_empty(),
        "inspection_command: smuggled record was accepted"
    );

    let mut proposed = embedded.clone();
    route(&mut proposed)?.proposed_target = Some(GapProposedRepairTarget {
        proposal_kind: "new_test".to_string(),
        file: "t/smuggled.t".to_string(),
        owner: "My::App::discount".to_string(),
        provenance: None,
    });
    assert!(
        records_for(&proposed)?.is_empty(),
        "proposed_target: smuggled record was accepted"
    );
    Ok(())
}

#[test]
fn check_output_non_actionable_item_produces_record_without_repair_route() -> Result<(), String> {
    let payload = serde_json::json!({
        "finding_alignment": {
            "items": [
                {
                    "evidence_class": "presentation_text",
                    "gap_state": "already_observed",
                    "actionability": "none",
                    "canonical_gap_id": "pt::OBSERVED"
                }
            ]
        }
    });
    let records = gap_records_from_check_output_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    let r = records.first().ok_or("expected record")?;
    assert_eq!(r.repairability, "no_action");
    assert!(r.repair_route.is_none());
    assert!(r.verification_commands.is_empty());
    Ok(())
}

#[test]
fn check_output_item_with_static_limitations() -> Result<(), String> {
    let payload = serde_json::json!({
        "finding_alignment": {
            "items": [
                {
                    "evidence_class": "presentation_text",
                    "gap_state": "static_limitation",
                    "actionability": "none",
                    "canonical_gap_id": "pt::STATIC",
                    "static_limitations": [
                        {"category": "dynamic_text", "repair_route": "needs_runtime"}
                    ]
                }
            ]
        }
    });
    let records = gap_records_from_check_output_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    let r = records.first().ok_or("expected record")?;
    assert_eq!(r.repairability, "analyzer_limitation");
    assert_eq!(r.static_limit_kind.as_deref(), Some("dynamic_text"));
    assert_eq!(r.static_limit_detail.as_deref(), Some("needs_runtime"));
    Ok(())
}

#[test]
fn check_output_python_no_action_findings_become_report_only_records() -> Result<(), String> {
    let payload = serde_json::json!({
        "findings": [
            {
                "id": "probe:src_discount.py:2:python_preview",
                "source_currentness": "candidate_current",
                "canonical_gap_id": "gap:python:src/discount.py:apply_discount:predicate_boundary:predicate:amount>=threshold",
                "canonical_gap": {
                    "language": "python",
                    "file": "src/discount.py",
                    "owner": "apply_discount",
                    "behavior_kind": "predicate_boundary"
                },
                "classification": "exposed",
                "source_currentness": "candidate_current",
                "probe": {
                    "family": "predicate_boundary",
                    "file": "src/discount.py",
                    "line": 2,
                    "owner": "python:src/discount.py::apply_discount"
                },
                "language": "python",
                "language_status": "preview"
            },
            {
                "id": "probe:src_pricing.py:2:python_preview",
                "source_currentness": "candidate_current",
                "canonical_gap_id": "gap:python:src/pricing.py:apply_discount:return_value:return_value:amount-10",
                "canonical_gap": {
                    "language": "python",
                    "file": "src/pricing.py",
                    "owner": "apply_discount",
                    "behavior_kind": "return_value"
                },
                "classification": "no_static_path",
                "source_currentness": "candidate_current",
                "probe": {
                    "family": "return_value",
                    "file": "src/pricing.py",
                    "line": 2,
                    "owner": "python:src/pricing.py::apply_discount"
                },
                "language": "python",
                "language_status": "preview"
            },
            {
                "id": "probe:src_pricing.py:3:python_preview",
                "source_currentness": "candidate_current",
                "canonical_gap_id": "gap:python:src/pricing.py:shipping_fee:return_value:return_value:amount+2",
                "canonical_gap": {
                    "language": "python",
                    "file": "src/pricing.py",
                    "owner": "shipping_fee",
                    "behavior_kind": "return_value"
                },
                "classification": "weakly_exposed",
                "source_currentness": "candidate_current",
                "probe": {
                    "family": "return_value",
                    "file": "src/pricing.py",
                    "line": 3,
                    "owner": "python:src/pricing.py::shipping_fee"
                },
                "evidence": [
                    "owner: shipping_fee",
                    "related_test_uncertain: test_name_similarity (test_shipping_fee)"
                ],
                "language": "python",
                "language_status": "preview"
            }
        ]
    });
    let records = gap_records_from_check_output_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    assert_eq!(records.len(), 3);
    assert_eq!(records[0].gap_state, "already_observed");
    assert_eq!(records[0].kind, "NoActionAlreadyObserved");
    assert_eq!(records[1].gap_state, "no_related_test");
    assert_eq!(records[1].kind, "NoActionNoRelatedTest");
    assert_eq!(records[2].gap_state, "heuristic_only");
    assert_eq!(records[2].kind, "NoActionHeuristicOnly");
    for record in records {
        assert_eq!(record.language, "python");
        assert_eq!(record.language_status, "preview");
        assert_eq!(record.repairability, "no_action");
        assert!(record.repair_route.is_none());
        assert!(record.verification_commands.is_empty());
        assert!(!projection_eligible(&record, "agent_packet"));
        assert!(!projection_eligible(&record, "pr_comment"));
    }
    Ok(())
}

#[test]
fn check_output_item_static_limit_kind_fallback_to_kind_field() -> Result<(), String> {
    let payload = serde_json::json!({
        "finding_alignment": {
            "items": [
                {
                    "evidence_class": "presentation_text",
                    "gap_state": "static_limitation",
                    "actionability": "none",
                    "canonical_gap_id": "pt::STATIC2",
                    "static_limitations": [
                        {"kind": "opaque_body", "reason": "body not visible"}
                    ]
                }
            ]
        }
    });
    let records = gap_records_from_check_output_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    let r = records.first().ok_or("expected record")?;
    assert_eq!(r.static_limit_kind.as_deref(), Some("opaque_body"));
    assert_eq!(r.static_limit_detail.as_deref(), Some("body not visible"));
    Ok(())
}

// ── evidence_ids_from_alignment_item ────────────────────────────────────

#[test]
fn evidence_ids_from_alignment_item_deduplicates_and_falls_back() {
    // With evidence_record_ref in multiple raw_findings, only unique ones kept
    let item = serde_json::json!({
        "raw_findings": [
            {"evidence_record_ref": "id-1"},
            {"evidence_record_ref": "id-1"},
            {"source_id": "id-2", "evidence_record_ref": "id-1"},
            {"source_id": "id-3"}
        ]
    });
    let ids = evidence_ids_from_alignment_item(&item, "fallback-id");
    assert!(ids.contains(&"id-1".to_string()));
    assert!(ids.contains(&"id-2".to_string()) || ids.contains(&"id-3".to_string()));
    // "id-1" should not appear twice
    assert_eq!(ids.iter().filter(|id| *id == "id-1").count(), 1);

    // No raw_findings → fallback to canonical_gap_id
    let item_no_findings = serde_json::json!({});
    let ids = evidence_ids_from_alignment_item(&item_no_findings, "gap:fallback");
    assert_eq!(ids, vec!["gap:fallback".to_string()]);

    // Raw_findings but none with evidence_record_ref or source_id → fallback
    let item_empty_findings = serde_json::json!({"raw_findings": [{"kind": "exposed"}]});
    let ids = evidence_ids_from_alignment_item(&item_empty_findings, "gap:fallback2");
    assert_eq!(ids, vec!["gap:fallback2".to_string()]);
}

// ── evidence_ids_from_repo_evidence ─────────────────────────────────────

#[test]
fn evidence_ids_from_repo_evidence_deduplicates_source_ids() {
    let evidence = serde_json::json!({
        "raw_findings": [
            {"source_id": "s1"},
            {"source_id": "s2"},
            {"source_id": "s1"}
        ]
    });
    let ids = evidence_ids_from_repo_evidence(&evidence, "seam-id");
    assert_eq!(ids[0], "seam-id");
    assert!(ids.contains(&"s1".to_string()));
    assert!(ids.contains(&"s2".to_string()));
    assert_eq!(ids.iter().filter(|id| *id == "s1").count(), 1);

    // No raw_findings
    let evidence_empty = serde_json::json!({});
    let ids = evidence_ids_from_repo_evidence(&evidence_empty, "seam-only");
    assert_eq!(ids, vec!["seam-only".to_string()]);
}

// ── first_raw_finding_expression ────────────────────────────────────────

#[test]
fn first_raw_finding_expression_returns_first_expression() {
    let evidence = serde_json::json!({
        "raw_findings": [
            {"expression": "fn foo()"},
            {"expression": "fn bar()"}
        ]
    });
    assert_eq!(first_raw_finding_expression(&evidence), Some("fn foo()"));

    // No raw_findings
    let no_findings = serde_json::json!({});
    assert_eq!(first_raw_finding_expression(&no_findings), None);

    // Empty array
    let empty = serde_json::json!({"raw_findings": []});
    assert_eq!(first_raw_finding_expression(&empty), None);

    // Finding without expression
    let no_expr = serde_json::json!({"raw_findings": [{"kind": "exposed"}]});
    assert_eq!(first_raw_finding_expression(&no_expr), None);
}

// ── projection_eligibility_from_repo_evidence ───────────────────────────

#[test]
fn repo_projection_eligibility_eligible_when_fully_repairable() {
    let projections = projection_eligibility_from_repo_evidence(
        "repairable",
        true, // has_repair_route
        true, // has_verify_command
        true, // has_local_anchor
        "actionable",
    );
    assert!(projections["agent_packet"].eligible);
    assert!(projections["lsp_diagnostic"].eligible);
    assert!(projections["ripr_zero_count"].eligible);
    assert!(projections["ripr_plus_count"].eligible);
    assert!(projections["ci_summary"].eligible);
    assert!(projections["report_packet"].eligible);
    // repo-scoped never gets pr_comment or gate_candidate
    assert!(!projections["pr_comment"].eligible);
    assert!(!projections["gate_candidate"].eligible);
}

#[test]
fn repo_projection_eligibility_ineligible_without_repair_route() {
    let projections = projection_eligibility_from_repo_evidence(
        "repairable",
        false, // no repair route
        true,
        true,
        "actionable",
    );
    assert!(!projections["agent_packet"].eligible);
    assert!(!projections["lsp_diagnostic"].eligible);
    assert!(!projections["ripr_zero_count"].eligible);
    assert!(!projections["ripr_plus_count"].eligible);
}

#[test]
fn repo_projection_eligibility_lsp_ineligible_without_anchor() {
    let projections = projection_eligibility_from_repo_evidence(
        "repairable",
        true,
        true,
        false, // no local anchor
        "actionable",
    );
    assert!(projections["agent_packet"].eligible);
    assert!(!projections["lsp_diagnostic"].eligible);
}

#[test]
fn repo_projection_eligibility_ripr_counts_ineligible_when_not_actionable() {
    let projections = projection_eligibility_from_repo_evidence(
        "repairable",
        true,
        true,
        true,
        "already_observed",
    );
    assert!(projections["agent_packet"].eligible);
    assert!(!projections["ripr_zero_count"].eligible);
    assert!(!projections["ripr_plus_count"].eligible);
}

// ── projection_eligibility_from_pr_evidence ──────────────────────────────

#[test]
fn pr_projection_eligibility_eligible_when_fully_repairable() {
    let projections =
        projection_eligibility_from_pr_evidence("repairable", true, true, true, "actionable");
    assert!(projections["pr_comment"].eligible);
    assert!(projections["agent_packet"].eligible);
    assert!(projections["lsp_diagnostic"].eligible);
    assert!(projections["ci_summary"].eligible);
    assert!(projections["report_packet"].eligible);
    // pr-local never gets gate_candidate or ripr counts
    assert!(!projections["gate_candidate"].eligible);
    assert!(!projections["ripr_zero_count"].eligible);
    assert!(!projections["ripr_plus_count"].eligible);
}

#[test]
fn pr_projection_eligibility_pr_comment_ineligible_when_not_actionable() {
    let projections =
        projection_eligibility_from_pr_evidence("repairable", true, true, true, "already_observed");
    // non-actionable gap_state overrides pr_comment to false
    assert!(!projections["pr_comment"].eligible);
}

#[test]
fn pr_projection_eligibility_ineligible_without_anchor() {
    let projections = projection_eligibility_from_pr_evidence(
        "repairable",
        true,
        true,
        false, // no anchor
        "actionable",
    );
    assert!(!projections["pr_comment"].eligible);
    assert!(!projections["lsp_diagnostic"].eligible);
    assert!(projections["agent_packet"].eligible);
}

#[test]
fn pr_projection_eligibility_not_repairable_disables_all_action_projections() {
    let projections = projection_eligibility_from_pr_evidence(
        "analyzer_limitation",
        false,
        false,
        false,
        "static_limitation",
    );
    assert!(!projections["pr_comment"].eligible);
    assert!(!projections["agent_packet"].eligible);
    assert!(!projections["lsp_diagnostic"].eligible);
}

// ── safe_gate_predicate_satisfied ───────────────────────────────────────

#[test]
fn safe_gate_predicate_satisfied_requires_all_conditions() {
    let good_predicate = SafeGatePredicate {
        policy_target_enabled: true,
        suppressed: false,
        waived: false,
        acknowledged_only: false,
        baseline_known: false,
        preview_language: false,
        static_unknown_only: false,
    };
    let good_record = GapRecord {
        gap_id: "gap:test".to_string(),
        source_currentness: Some("candidate_current".to_string()),
        language: "rust".to_string(),
        language_status: "stable".to_string(),
        scope: "pr_local".to_string(),
        policy_state: "new".to_string(),
        repairability: "repairable".to_string(),
        repair_route: Some(GapRepairRoute {
            route_kind: "AddBoundaryAssertion".to_string(),
            ..GapRepairRoute::default()
        }),
        verification_commands: vec!["cargo test".to_string()],
        command_specs: None,
        safe_gate_predicate: Some(good_predicate.clone()),
        ..GapRecord::default()
    };
    assert!(safe_gate_predicate_satisfied(&good_record));

    for invalid_commands in [
        vec!["  ".to_string()],
        vec!["cargo test".to_string(), " \t".to_string()],
    ] {
        let invalid = GapRecord {
            verification_commands: invalid_commands,
            ..good_record.clone()
        };
        assert!(!safe_gate_predicate_satisfied(&invalid));
    }

    // Missing predicate → false
    let no_predicate = GapRecord {
        safe_gate_predicate: None,
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&no_predicate));

    // Wrong language
    let wrong_lang = GapRecord {
        language: "typescript".to_string(),
        safe_gate_predicate: Some(good_predicate.clone()),
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&wrong_lang));

    // Preview language_status
    let preview = GapRecord {
        language_status: "preview".to_string(),
        safe_gate_predicate: Some(good_predicate.clone()),
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&preview));

    // Suppressed
    let suppressed = GapRecord {
        safe_gate_predicate: Some(SafeGatePredicate {
            suppressed: true,
            ..good_predicate.clone()
        }),
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&suppressed));

    // policy_target_enabled = false
    let not_enabled = GapRecord {
        safe_gate_predicate: Some(SafeGatePredicate {
            policy_target_enabled: false,
            ..good_predicate.clone()
        }),
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&not_enabled));

    // waived
    let waived = GapRecord {
        safe_gate_predicate: Some(SafeGatePredicate {
            waived: true,
            ..good_predicate.clone()
        }),
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&waived));

    // acknowledged_only
    let ack_only = GapRecord {
        safe_gate_predicate: Some(SafeGatePredicate {
            acknowledged_only: true,
            ..good_predicate.clone()
        }),
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&ack_only));

    // baseline_known
    let baseline = GapRecord {
        safe_gate_predicate: Some(SafeGatePredicate {
            baseline_known: true,
            ..good_predicate.clone()
        }),
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&baseline));

    // static_unknown_only
    let static_only = GapRecord {
        safe_gate_predicate: Some(SafeGatePredicate {
            static_unknown_only: true,
            ..good_predicate
        }),
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&static_only));

    // Wrong scope
    let wrong_scope = GapRecord {
        scope: "repo_scoped".to_string(),
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&wrong_scope));

    // blocked policy_state is accepted
    let blocked_policy = GapRecord {
        policy_state: "blocked".to_string(),
        ..good_record.clone()
    };
    assert!(safe_gate_predicate_satisfied(&blocked_policy));

    // Wrong policy_state
    let wrong_policy = GapRecord {
        policy_state: "not_policy_targeted".to_string(),
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&wrong_policy));

    // No repair_route
    let no_route = GapRecord {
        repair_route: None,
        ..good_record.clone()
    };
    assert!(!safe_gate_predicate_satisfied(&no_route));

    // No verification_commands
    let no_cmds = GapRecord {
        verification_commands: vec![],
        ..good_record
    };
    assert!(!safe_gate_predicate_satisfied(&no_cmds));
}

// ── validate_record warning paths ───────────────────────────────────────

#[test]
fn validate_record_warns_on_blank_gap_id() {
    let record = GapRecord {
        gap_id: "".to_string(),
        ..GapRecord::default()
    };
    let mut warnings = Vec::new();
    validate_record(&record, &mut warnings);
    assert!(warnings.iter().any(|w| w.contains("missing gap_id")));
}

#[test]
fn validate_record_warns_on_blank_kind() {
    let record = GapRecord {
        gap_id: "gap:test".to_string(),
        source_currentness: Some("candidate_current".to_string()),
        kind: "".to_string(),
        ..GapRecord::default()
    };
    let mut warnings = Vec::new();
    validate_record(&record, &mut warnings);
    assert!(warnings.iter().any(|w| w.contains("missing kind")));
}

#[test]
fn validate_record_warns_pr_comment_eligible_without_dedupe_fingerprint() {
    let mut projections = BTreeMap::new();
    insert_projection(&mut projections, "pr_comment", true, "test");
    let record = GapRecord {
        gap_id: "gap:test".to_string(),
        source_currentness: Some("candidate_current".to_string()),
        kind: "SomeKind".to_string(),
        projection_eligibility: projections,
        anchor: Some(GapAnchor {
            dedupe_fingerprint: None,
            changed_expression: None,
            ..GapAnchor::default()
        }),
        ..GapRecord::default()
    };
    let mut warnings = Vec::new();
    validate_record(&record, &mut warnings);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("missing anchor.dedupe_fingerprint"))
    );
}

#[test]
fn validate_record_warns_artifact_missing_without_regeneration_commands() {
    let record = GapRecord {
        gap_id: "gap:test".to_string(),
        source_currentness: Some("candidate_current".to_string()),
        kind: "MissingArtifact".to_string(),
        scope: "artifact_missing".to_string(),
        regeneration_commands: vec![],
        ..GapRecord::default()
    };
    let mut warnings = Vec::new();
    validate_record(&record, &mut warnings);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("no regeneration_commands"))
    );
}

#[test]
fn validate_record_no_warnings_for_clean_record() {
    let record = GapRecord {
        gap_id: "gap:clean".to_string(),
        source_currentness: Some("candidate_current".to_string()),
        kind: "NoActionAlreadyObserved".to_string(),
        repairability: "no_action".to_string(),
        ..GapRecord::default()
    };
    let mut warnings = Vec::new();
    validate_record(&record, &mut warnings);
    assert!(warnings.is_empty());
}

#[test]
fn validate_record_warns_on_unknown_receipt_movement() {
    let record = GapRecord {
        gap_id: "gap:unknown-receipt-movement".to_string(),
        source_currentness: Some("candidate_current".to_string()),
        kind: "NoActionAlreadyObserved".to_string(),
        repairability: "no_action".to_string(),
        receipt: Some(GapReceipt {
            movement: Some("unrecognized_movement".to_string()),
            ..GapReceipt::default()
        }),
        ..GapRecord::default()
    };
    let mut warnings = Vec::new();
    validate_record(&record, &mut warnings);
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("unknown receipt movement")
                && warning.contains("unrecognized_movement")),
        "expected unknown receipt movement warning, got {warnings:?}"
    );
}

#[test]
fn validate_record_accepts_recognized_receipt_movements() {
    for movement in [
        "improved",
        "unchanged",
        "missing_receipt",
        "not_applicable",
        "changed",
        "resolved",
        "unknown",
        "worsened",
    ] {
        let record = GapRecord {
            gap_id: format!("gap:receipt-{movement}"),
            source_currentness: Some("candidate_current".to_string()),
            kind: "NoActionAlreadyObserved".to_string(),
            repairability: "no_action".to_string(),
            receipt: Some(GapReceipt {
                movement: Some(movement.to_string()),
                ..GapReceipt::default()
            }),
            ..GapRecord::default()
        };
        let mut warnings = Vec::new();
        validate_record(&record, &mut warnings);
        assert!(
            warnings.is_empty(),
            "recognized movement {movement} warned: {warnings:?}"
        );
    }
}

// ── summarize_records counters ───────────────────────────────────────────

#[test]
fn summarize_records_counts_all_categories() {
    let mut projections_gate = BTreeMap::new();
    insert_projection(&mut projections_gate, "gate_candidate", true, "test");
    insert_projection(&mut projections_gate, "ripr_zero_count", true, "test");
    insert_projection(&mut projections_gate, "ripr_plus_count", true, "test");
    insert_projection(&mut projections_gate, "pr_comment", true, "test");
    insert_projection(&mut projections_gate, "agent_packet", true, "test");

    let records = vec![
        GapRecord {
            gap_id: "gap:r1".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            kind: "MissingValueAssertion".to_string(),
            repairability: "repairable".to_string(),
            ..GapRecord::default()
        },
        GapRecord {
            gap_id: "gap:r2".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            kind: "StaticLimitation".to_string(),
            repairability: "analyzer_limitation".to_string(),
            ..GapRecord::default()
        },
        GapRecord {
            gap_id: "gap:r3".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            kind: "NoActionAlreadyObserved".to_string(),
            repairability: "no_action".to_string(),
            ..GapRecord::default()
        },
        GapRecord {
            gap_id: "gap:r4".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            kind: "NoActionInternal".to_string(),
            repairability: "no_action".to_string(),
            ..GapRecord::default()
        },
        GapRecord {
            gap_id: "gap:r5".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            kind: "MissingArtifact".to_string(),
            scope: "artifact_missing".to_string(),
            repairability: "unknown".to_string(),
            ..GapRecord::default()
        },
        GapRecord {
            gap_id: "gap:r6".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            kind: "MissingOutputContract".to_string(),
            projection_eligibility: projections_gate.clone(),
            verification_commands: vec!["cargo test".to_string()],
            repairability: "no_action".to_string(),
            ..GapRecord::default()
        },
        GapRecord {
            gap_id: "gap:r7".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            kind: "MissingValueAssertion".to_string(),
            language_status: "preview".to_string(),
            repairability: "no_action".to_string(),
            ..GapRecord::default()
        },
        GapRecord {
            gap_id: "gap:r8".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            kind: "MissingValueAssertion".to_string(),
            repairability: "no_action".to_string(),
            receipt: Some(GapReceipt {
                movement: Some("improved".to_string()),
                ..GapReceipt::default()
            }),
            ..GapRecord::default()
        },
        GapRecord {
            gap_id: "gap:r9".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            kind: "MissingValueAssertion".to_string(),
            repairability: "no_action".to_string(),
            receipt: Some(GapReceipt {
                movement: Some("unchanged".to_string()),
                ..GapReceipt::default()
            }),
            ..GapRecord::default()
        },
    ];
    let summary = summarize_records(&records);
    assert_eq!(summary.records_total, 9);
    assert_eq!(summary.repairable_total, 1);
    assert_eq!(summary.static_limitation_total, 1);
    assert_eq!(summary.no_action_total, 6); // r3, r4, r6, r7, r8, r9 (repairability=no_action or kind NoAction*)
    assert_eq!(summary.missing_artifact_total, 1);
    assert_eq!(summary.unknown_total, 0);
    assert_eq!(summary.projection_gate_candidate, 1);
    assert_eq!(summary.ripr_zero_target_count, 1);
    assert_eq!(summary.ripr_plus_target_count, 1);
    assert_eq!(summary.projection_pr_comment_eligible, 1);
    assert_eq!(summary.projection_agent_packet_eligible, 1);
    assert_eq!(summary.missing_output_contract_total, 1);
    assert_eq!(summary.receipt_improved_total, 1);
    assert_eq!(summary.receipt_unchanged_after_attempt_total, 1);
    // r7: preview language_status, not eligible for gate/ripr counts → preview_ineligible
    assert_eq!(summary.preview_ineligible_total, 1);
}

#[test]
fn summarize_records_buckets_partition_records_total() {
    let record = |kind: &str, repairability: &str, scope: &str| GapRecord {
        gap_id: format!("gap:{kind}:{repairability}:{scope}"),
        kind: kind.to_string(),
        repairability: repairability.to_string(),
        scope: scope.to_string(),
        ..GapRecord::default()
    };
    let cases = [
        // (record, repairable, static_limitation, no_action, missing_artifact, unknown)
        (
            record("MissingValueAssertion", "repairable", "pr_local"),
            [1, 0, 0, 0, 0],
        ),
        (
            record("StaticLimitation", "analyzer_limitation", "pr_local"),
            [0, 1, 0, 0, 0],
        ),
        (
            record("StaticLimitation", "no_action", "pr_local"),
            [0, 1, 0, 0, 0],
        ),
        (
            record("NoActionInternal", "repairable", "repo_scoped"),
            [0, 0, 1, 0, 0],
        ),
        (
            record("MissingValueAssertion", "no_action", "repo_scoped"),
            [0, 0, 1, 0, 0],
        ),
        (
            record("Unknown", "unknown", "artifact_missing"),
            [0, 0, 0, 1, 0],
        ),
        (
            record("MissingArtifact", "repairable", "artifact_missing"),
            [0, 0, 0, 1, 0],
        ),
        (
            record(
                "MissingSideEffectObserver",
                "needs_human_design",
                "pr_local",
            ),
            [0, 0, 0, 0, 1],
        ),
        (record("Unknown", "unknown", "pr_local"), [0, 0, 0, 0, 1]),
        (record("", "", ""), [0, 0, 0, 0, 1]),
    ];
    let mut all = Vec::new();
    for (record, expected) in cases {
        let summary = summarize_records(std::slice::from_ref(&record));
        let counts = [
            summary.repairable_total,
            summary.static_limitation_total,
            summary.no_action_total,
            summary.missing_artifact_total,
            summary.unknown_total,
        ];
        assert_eq!(counts, expected, "{}", record.gap_id);
        assert_eq!(counts.iter().sum::<usize>(), summary.records_total);
        all.push(record);
    }
    let summary = summarize_records(&all);
    assert_eq!(
        summary.repairable_total
            + summary.static_limitation_total
            + summary.no_action_total
            + summary.missing_artifact_total
            + summary.unknown_total,
        summary.records_total
    );
}

#[test]
fn summarize_records_rejects_blank_and_mixed_projection_commands() {
    let mut projections = BTreeMap::new();
    for projection in [
        "pr_comment",
        "gate_candidate",
        "agent_packet",
        "ripr_zero_count",
        "ripr_plus_count",
    ] {
        insert_projection(&mut projections, projection, true, "caller-declared");
    }
    for commands in [
        vec![" \t ".to_string()],
        vec!["cargo test".to_string(), "  ".to_string()],
    ] {
        let summary = summarize_records(&[GapRecord {
            gap_id: "gap:invalid-commands".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            language_status: "preview".to_string(),
            projection_eligibility: projections.clone(),
            verification_commands: commands,
            ..GapRecord::default()
        }]);
        assert_eq!(summary.projection_pr_comment_eligible, 0);
        assert_eq!(summary.projection_gate_candidate, 0);
        assert_eq!(summary.projection_agent_packet_eligible, 0);
        assert_eq!(summary.ripr_zero_target_count, 0);
        assert_eq!(summary.ripr_plus_target_count, 0);
        assert_eq!(summary.preview_ineligible_total, 1);
    }
}

// ── render_record_markdown covers no-anchor, no-repair, no-projections ──

#[test]
fn render_record_markdown_without_optional_fields() {
    let record = GapRecord {
        gap_id: "gap:bare".to_string(),
        source_currentness: Some("candidate_current".to_string()),
        kind: "NoActionAlreadyObserved".to_string(),
        scope: "repo_scoped".to_string(),
        policy_state: "baseline".to_string(),
        repairability: "no_action".to_string(),
        evidence_class: "already_observed".to_string(),
        gap_state: "already_observed".to_string(),
        language: "rust".to_string(),
        language_status: "stable".to_string(),
        anchor: None,
        repair_route: None,
        projection_eligibility: BTreeMap::new(),
        verification_commands: vec![],
        command_specs: None,
        regeneration_commands: vec![],
        receipt: None,
        ..GapRecord::default()
    };
    let mut out = String::new();
    render_record_markdown(&record, &mut out);
    assert!(out.contains("### `gap:bare`"));
    assert!(!out.contains("Anchor:"));
    assert!(!out.contains("Repair:"));
    assert!(!out.contains("Eligible projections:"));
    assert!(!out.contains("Verify:"));
    assert!(!out.contains("Regenerate:"));
    assert!(!out.contains("Receipt movement:"));
}

#[test]
fn render_record_markdown_fails_closed_for_blank_or_mixed_verification_commands() {
    for commands in [
        vec![" \t ".to_string()],
        vec!["cargo test".to_string(), "  ".to_string()],
    ] {
        let record = GapRecord {
            gap_id: "gap:incomplete-verify".to_string(),
            source_currentness: Some("candidate_current".to_string()),
            verification_commands: commands,
            ..GapRecord::default()
        };
        let mut out = String::new();
        render_record_markdown(&record, &mut out);
        assert!(out.contains("Verify: `unavailable_incomplete_command_list`"));
        assert!(!out.contains("  - `cargo test`"));
        assert!(!out.contains("  - `  `"));
    }
}

#[test]
fn render_record_markdown_with_anchor_no_line_no_owner() {
    let record = GapRecord {
        gap_id: "gap:anchor".to_string(),
        source_currentness: Some("candidate_current".to_string()),
        kind: "MissingBoundaryAssertion".to_string(),
        anchor: Some(GapAnchor {
            file: Some("src/lib.rs".to_string()),
            line: None,
            owner: None,
            dedupe_fingerprint: None,
            changed_expression: None,
        }),
        ..GapRecord::default()
    };
    let mut out = String::new();
    render_record_markdown(&record, &mut out);
    assert!(out.contains("Anchor: `src/lib.rs`"));
    assert!(!out.contains("owner"));
}

#[test]
fn render_record_markdown_repair_route_with_no_target_file_no_assertion() {
    let record = GapRecord {
        gap_id: "gap:nofile".to_string(),
        source_currentness: Some("candidate_current".to_string()),
        kind: "MissingValueAssertion".to_string(),
        repair_route: Some(GapRepairRoute {
            route_kind: "AddValueAssertion".to_string(),
            target_file: None,
            assertion_shape: None,
            ..GapRepairRoute::default()
        }),
        ..GapRecord::default()
    };
    let mut out = String::new();
    render_record_markdown(&record, &mut out);
    assert!(out.contains("Repair: `AddValueAssertion`"));
    assert!(!out.contains("in `"));
    assert!(!out.contains("Assertion or observer:"));
}

// ── eligible_projection_names ───────────────────────────────────────────

#[test]
fn eligible_projection_names_returns_only_eligible() {
    let mut projections = BTreeMap::new();
    insert_projection(&mut projections, "ci_summary", true, "test");
    insert_projection(&mut projections, "agent_packet", false, "not_repairable");
    insert_projection(&mut projections, "report_packet", true, "test");
    let record = GapRecord {
        projection_eligibility: projections,
        ..GapRecord::default()
    };
    let names = eligible_projection_names(&record);
    assert!(names.contains(&"ci_summary".to_string()));
    assert!(names.contains(&"report_packet".to_string()));
    assert!(!names.contains(&"agent_packet".to_string()));
    assert_eq!(names.len(), 2);
}

// ── parse_gap_records_json / gap_records_from_value ─────────────────────

#[test]
fn parse_gap_records_json_invalid_json_returns_error() -> Result<(), String> {
    let err_msg = parse_gap_records_json("{invalid")
        .err()
        .ok_or("expected error for invalid JSON")?;
    assert!(
        err_msg.contains("invalid JSON"),
        "unexpected error: {err_msg}"
    );
    Ok(())
}

#[test]
fn gap_ledger_roundtrip_preserves_producer_seam_and_inspection_identity() -> Result<(), String> {
    let source = serde_json::json!({
        "gap_records": [{
            "gap_id": "gap:pricing",
            "canonical_gap_id": "pricing::discount::threshold",
            "seam_id": "seam-pricing-threshold",
            "gap_state": "actionable",
            "repairability": "repairable",
            "repair_route": {
                "route_kind": "AddBoundaryAssertion",
                "inspection_command": "ripr agent brief --root . --seam-id seam-pricing-threshold --json"
            }
        }]
    });
    let report = report_from_json(source);
    let rendered = render_gap_decision_ledger_json(&report)
        .map_err(|err| format!("ledger render failed: {err}"))?;
    let records = parse_gap_records_json(&rendered)
        .map_err(|err| format!("rendered ledger should parse: {err}"))?;
    let record = records
        .first()
        .ok_or_else(|| "round-tripped ledger should retain one record".to_string())?;
    assert_eq!(record.seam_id.as_deref(), Some("seam-pricing-threshold"));
    assert_eq!(
        record
            .repair_route
            .as_ref()
            .and_then(|route| route.inspection_command.as_deref()),
        Some("ripr agent brief --root . --seam-id seam-pricing-threshold --json")
    );
    Ok(())
}

#[test]
fn gap_ledger_markdown_preserves_producer_seam_and_inspection_identity() -> Result<(), String> {
    let source = serde_json::json!({
        "gap_records": [{
            "gap_id": "gap:pricing",
            "canonical_gap_id": "pricing::discount::threshold",
            "seam_id": "seam-pricing-threshold",
            "repair_route": {
                "route_kind": "AddBoundaryAssertion",
                "inspection_command": "ripr agent brief --root . --seam-id seam-pricing-threshold --json"
            }
        }]
    });
    let markdown = render_gap_decision_ledger_markdown(&report_from_json(source));
    assert!(markdown.contains("- Seam: `seam-pricing-threshold`"));
    assert!(markdown.contains(
        "- Inspect: `ripr agent brief --root . --seam-id seam-pricing-threshold --json`"
    ));
    Ok(())
}

#[test]
fn duplicate_gap_ledger_seam_identity_is_rejected() -> Result<(), String> {
    let source = serde_json::json!({
        "gap_records": [{
            "canonical_gap_id": "pricing::discount::threshold",
            "seam_id": "seam-pricing-threshold"
        }]
    });
    let mut records = parse_gap_records_json(&source.to_string())?;
    let duplicate = records
        .first()
        .cloned()
        .ok_or_else(|| "expected one seam-bearing record".to_string())?;
    records.push(duplicate);
    let errors = validate_gap_record_seam_identities(&records)
        .err()
        .ok_or_else(|| "duplicate seam identity should fail closed".to_string())?;
    assert!(errors.iter().any(|error| {
        error.contains(
            "duplicate gap-ledger records with seam identity for canonical gap pricing::discount::threshold",
        )
    }));
    Ok(())
}

/// #20367: two gaps in one function can share a canonical gap id. Each names
/// its own seam at its own line, so they are two rows, not a conflict.
#[test]
fn gaps_sharing_a_canonical_id_on_two_lines_are_not_a_conflict() -> Result<(), String> {
    let row = |seam: Option<&str>, line: Option<u64>| {
        serde_json::json!({
            "canonical_gap_id": "gap:shared",
            "seam_id": seam,
            "anchor": { "file": "src/lib.rs", "line": line },
        })
    };
    let verdict = |rows: Vec<serde_json::Value>| -> Result<Result<(), Vec<String>>, String> {
        let source = serde_json::json!({ "gap_records": rows });
        Ok(validate_gap_record_seam_identities(
            &parse_gap_records_json(&source.to_string())?,
        ))
    };
    assert_eq!(
        verdict(vec![row(Some("a"), Some(3)), row(Some("b"), Some(5))])?,
        Ok(())
    );
    for (name, rows) in [
        (
            "one anchor, two seams",
            vec![row(Some("a"), Some(3)), row(Some("b"), Some(3))],
        ),
        (
            "one seam, two anchors",
            vec![row(Some("a"), Some(3)), row(Some("a"), Some(5))],
        ),
        (
            "a row with no seam",
            vec![row(Some("a"), Some(3)), row(None, Some(5))],
        ),
        (
            "a row with no line",
            vec![row(Some("a"), Some(3)), row(Some("b"), None)],
        ),
    ] {
        assert!(verdict(rows)?.is_err(), "{name} must be refused");
    }
    Ok(())
}

#[test]
fn parse_gap_record_source_json_preserves_report_metadata() -> Result<(), String> {
    let value = serde_json::json!({
        "root": "fixtures/python/basic",
        "generated_at": "unix_ms:1778240100000",
        "records": [
            {
                "gap_id": "gap:python:pricing-boundary",
                "kind": "MissingBoundaryAssertion",
                "language": "python",
                "language_status": "preview",
                "scope": "pr_local",
                "repairability": "repairable",
                "authority_boundary": "preview_static_advisory"
            }
        ]
    });
    let source = parse_gap_record_source_json(&value.to_string())
        .map_err(|err| format!("parse failed: {err}"))?;
    assert_eq!(source.root.as_deref(), Some("fixtures/python/basic"));
    assert_eq!(
        source.generated_at.as_deref(),
        Some("unix_ms:1778240100000")
    );
    assert_eq!(source.records.len(), 1);
    assert_eq!(source.records[0].gap_id, "gap:python:pricing-boundary");
    Ok(())
}

#[test]
fn gap_records_from_value_cases_key_parses_expected_gap_record() -> Result<(), String> {
    let value = serde_json::json!({
        "cases": [
            {
                "id": "case1",
                "expected_gap_record": {
                    "gap_id": "gap:case1",
                    "kind": "MissingBoundaryAssertion",
                    "language": "rust",
                    "language_status": "stable",
                    "scope": "pr_local",
                    "repairability": "repairable",
                    "authority_boundary": "gate_decision_artifact_only"
                }
            }
        ]
    });
    let records = parse_gap_records_json(&value.to_string()).map_err(|e| format!("failed: {e}"))?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].gap_id, "gap:case1");
    Ok(())
}

#[test]
fn gap_records_from_value_cases_key_missing_expected_gap_record_returns_error() -> Result<(), String>
{
    let value = serde_json::json!({
        "cases": [{"id": "case-bad"}]
    });
    let err_msg = parse_gap_records_json(&value.to_string())
        .err()
        .ok_or("expected error for missing expected_gap_record")?;
    assert!(
        err_msg.contains("missing expected_gap_record"),
        "unexpected error: {err_msg}"
    );
    Ok(())
}

#[test]
fn gap_records_from_value_no_known_key_returns_error() -> Result<(), String> {
    let value = serde_json::json!({"unknown_key": []});
    let err_msg = parse_gap_records_json(&value.to_string())
        .err()
        .ok_or("expected error for unknown key")?;
    assert!(
        err_msg.contains("expected records"),
        "unexpected error: {err_msg}"
    );
    Ok(())
}

// ── repo_exposure source kind via build_gap_decision_ledger_report ───────

#[test]
fn build_report_with_repo_exposure_source_kind() -> Result<(), String> {
    let payload = serde_json::json!({
        "seams": [
            make_repo_exposure_seam("actionable", "add_focused_test", "error_variant")
        ]
    });
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::RepoExposure,
        records_path: "exposure.json".to_string(),
        records_json: Ok(payload.to_string()),
    });
    assert_eq!(report.summary.records_total, 1);
    assert_eq!(report.records[0].kind, "MissingErrorDiscriminator");
    Ok(())
}

#[test]
fn unenveloped_repo_exposure_input_warns_and_enveloped_does_not() {
    let build = |payload: serde_json::Value| {
        build_gap_decision_ledger_report(GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "test".to_string(),
            source_kind: GapDecisionLedgerSourceKind::RepoExposure,
            records_path: "exposure.json".to_string(),
            records_json: Ok(payload.to_string()),
        })
    };
    let seam = make_repo_exposure_seam("actionable", "add_focused_test", "error_variant");
    let bare = build(serde_json::json!({ "seams": [seam.clone()] }));
    assert_eq!(bare.summary.records_total, 1);
    assert!(
        bare.warnings
            .iter()
            .any(|w| w.contains("no artifact envelope")),
        "warnings: {:?}",
        bare.warnings
    );
    let enveloped = build(serde_json::json!({
        "artifact": { "kind": "repo_exposure" },
        "seams": [seam]
    }));
    assert!(
        !enveloped
            .warnings
            .iter()
            .any(|w| w.contains("no artifact envelope")),
        "warnings: {:?}",
        enveloped.warnings
    );
}

#[test]
fn build_report_with_repo_exposure_parse_error_is_blocked() {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::RepoExposure,
        records_path: "exposure.json".to_string(),
        records_json: Ok("not-json".to_string()),
    });
    assert_eq!(report.status, "blocked");
    assert!(report.warnings[0].contains("parse exposure.json failed"));
}

#[test]
fn build_report_with_check_output_parse_error_is_blocked() {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "check.json".to_string(),
        records_json: Ok("not-json".to_string()),
    });
    assert_eq!(report.status, "blocked");
    assert!(report.warnings[0].contains("parse check.json failed"));
}

// ── presentation_text_repair_route uses related_test fields ─────────────

#[test]
fn check_output_repair_route_uses_related_test_and_suggested_assertion() -> Result<(), String> {
    let payload = serde_json::json!({
        "finding_alignment": {
            "items": [{
                "evidence_class": "presentation_text",
                "gap_state": "actionable",
                "actionability": "add_focused_test",
                "canonical_gap_id": "pt::LABEL",
                "related_test": {
                    "name": "test_label_output",
                    "file": "tests/output_test.rs",
                    "line": 42
                },
                "presentation_text": {
                    "constant_name": "LABEL",
                    "text_literal": "some label",
                    "suggested_assertion": "assert_eq!(output, \"some label\")"
                },
                "raw_findings": []
            }]
        }
    });
    let records = gap_records_from_check_output_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    let route = records[0]
        .repair_route
        .as_ref()
        .ok_or("expected repair_route")?;
    assert_eq!(route.related_test.as_deref(), Some("test_label_output"));
    assert_eq!(route.target_file.as_deref(), Some("tests/output_test.rs"));
    assert_eq!(route.target_line, Some(42));
    assert_eq!(
        route.assertion_shape.as_deref(),
        Some("assert_eq!(output, \"some label\")")
    );
    assert_eq!(route.changed_behavior.as_deref(), Some("some label"));
    assert_eq!(route.stop_conditions.len(), 2);
    Ok(())
}

#[test]
fn check_output_repair_route_changed_behavior_falls_back_to_constant_name() -> Result<(), String> {
    let payload = serde_json::json!({
        "finding_alignment": {
            "items": [{
                "evidence_class": "presentation_text",
                "gap_state": "actionable",
                "actionability": "add_focused_test",
                "canonical_gap_id": "pt::LABEL2",
                "presentation_text": {
                    "constant_name": "MY_CONST"
                },
                "raw_findings": []
            }]
        }
    });
    let records = gap_records_from_check_output_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    let route = records[0]
        .repair_route
        .as_ref()
        .ok_or("expected repair_route")?;
    // text_literal absent → falls back to constant_name
    assert_eq!(route.changed_behavior.as_deref(), Some("MY_CONST"));
    Ok(())
}

#[test]
fn check_output_verify_command_fallback_when_not_presentation_text_repairable() -> Result<(), String>
{
    let payload = serde_json::json!({
        "finding_alignment": {
            "items": [{
                "evidence_class": "presentation_text",
                "gap_state": "static_limitation",
                "actionability": "none",
                "canonical_gap_id": "pt::SL",
                "verify_command": "cargo xtask check-output-contracts"
            }]
        }
    });
    let records = gap_records_from_check_output_json(&payload.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    // not repairable, so falls through to verify_command from item
    assert_eq!(
        records[0].verification_commands,
        vec!["cargo xtask check-output-contracts".to_string()]
    );
    Ok(())
}

// ── repair_route_from_evidence uses assertion_shape example fallback ─────

#[test]
fn check_output_python_static_limit_becomes_report_only_gap_record() -> Result<(), String> {
    let payload = python_static_limit_check_output();
    let records =
        gap_records_from_check_output_json(&payload).map_err(|e| format!("parse failed: {e}"))?;
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.kind, "StaticLimitation");
    assert_eq!(record.language, "python");
    assert_eq!(record.language_status, "preview");
    assert_eq!(record.gap_state, "static_limitation");
    assert_eq!(record.policy_state, "not_policy_targeted");
    assert_eq!(record.repairability, "analyzer_limitation");
    assert!(record.repair_route.is_none());
    assert!(record.verification_commands.is_empty());
    assert_eq!(
        record.static_limit_kind.as_deref(),
        Some("dynamic_dispatch")
    );
    assert!(
        record
            .static_limit_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("syntax alone cannot resolve"))
    );
    assert_eq!(
        record.canonical_gap_id,
        "gap:python:src/dispatch.py:call_named:static_limit:return_value:dynamic_dispatch"
    );
    assert_eq!(
        record
            .anchor
            .as_ref()
            .and_then(|anchor| anchor.file.as_deref()),
        Some("src/dispatch.py")
    );
    assert_eq!(
        record.anchor.as_ref().and_then(|anchor| anchor.line),
        Some(2)
    );
    assert!(!projection_eligible(record, "agent_packet"));
    assert!(!projection_eligible(record, "pr_comment"));
    assert!(!projection_eligible(record, "gate_candidate"));
    assert!(!projection_eligible(record, "ripr_zero_count"));
    assert!(!projection_eligible(record, "ripr_plus_count"));

    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: "fixtures/python_dynamic_dispatch_limit/input".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "before-check.json".to_string(),
        records_json: Ok(payload),
    });
    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.records_total, 1);
    assert_eq!(report.summary.static_limitation_total, 1);
    assert_eq!(report.summary.preview_ineligible_total, 1);
    assert_eq!(report.summary.projection_agent_packet_eligible, 0);
    Ok(())
}

#[test]
fn check_output_python_dynamic_import_limit_stays_report_only() -> Result<(), String> {
    let payload = python_dynamic_import_static_limit_check_output();
    let records =
        gap_records_from_check_output_json(&payload).map_err(|e| format!("parse failed: {e}"))?;
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.kind, "StaticLimitation");
    assert_eq!(record.language, "python");
    assert_eq!(record.repairability, "analyzer_limitation");
    assert!(record.repair_route.is_none());
    assert!(record.verification_commands.is_empty());
    assert_eq!(
        record.static_limit_kind.as_deref(),
        Some("missing_import_graph")
    );
    assert!(!projection_eligible(record, "agent_packet"));

    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: "fixtures/python_dynamic_import_limit/input".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "before-check.json".to_string(),
        records_json: Ok(payload),
    });
    assert_eq!(report.summary.records_total, 1);
    assert_eq!(report.summary.repairable_total, 0);
    assert_eq!(report.summary.static_limitation_total, 1);
    assert_eq!(report.summary.projection_agent_packet_eligible, 0);
    Ok(())
}

#[test]
fn swarm_queue_excludes_python_static_limit_gap_records() -> Result<(), String> {
    let payload = python_static_limit_check_output();
    let records =
        gap_records_from_check_output_json(&payload).map_err(|e| format!("parse failed: {e}"))?;

    let rendered = crate::output::agent_seam_packets::render_agent_gap_record_queue_json(
        ".",
        "target/ripr/reports/gap-decision-ledger.json",
        &records,
        "python",
        10,
    )?;
    let queue: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("queue JSON should parse: {err}"))?;
    assert_eq!(queue["summary"]["language_records_total"], 1);
    assert_eq!(queue["summary"]["queue_total"], 0);
    assert_eq!(queue["summary"]["excluded_records_total"], 1);
    assert!(
        queue["exclusion_reasons"]
            .as_array()
            .is_some_and(|reasons| reasons.iter().any(|reason| {
                reason["reason"]
                    .as_str()
                    .is_some_and(|text| text.contains("not_repairable"))
            }))
    );
    assert!(queue["packets"].as_array().is_some_and(Vec::is_empty));
    Ok(())
}

#[test]
fn repo_repair_route_uses_assertion_example_and_recommended_repair_fallback() -> Result<(), String>
{
    // With assertion_shape.example
    let seam_with_example = serde_json::json!({
        "seams": [{
            "evidence_record": {
                "seam_id": "s-example",
                "seam_kind": "predicate_boundary",
                "recommendation": {
                    "assertion_shape": {"example": "assert!(result.is_ok())"},
                    "recommended_test": {"file": "tests/foo.rs"}
                },
                "raw_findings": [
                    {"expression": "fn example()"}
                ],
                "canonical_item": {
                    "gap_state": "actionable",
                    "actionability": "add_focused_test",
                    "related_test": {
                        "name": "test_example",
                        "file": "tests/foo.rs",
                        "line": 5
                    }
                }
            }
        }]
    });
    let records = gap_records_from_repo_exposure_json(&seam_with_example.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    let route = records[0]
        .repair_route
        .as_ref()
        .ok_or("expected repair_route")?;
    assert_eq!(
        route.assertion_shape.as_deref(),
        Some("assert!(result.is_ok())")
    );
    assert_eq!(route.changed_behavior.as_deref(), Some("fn example()"));
    assert_eq!(route.related_test.as_deref(), Some("test_example"));
    assert_eq!(route.target_line, Some(5));

    // Fallback: recommended_repair in canonical_item (no assertion_shape.example)
    let seam_recommended = serde_json::json!({
        "seams": [{
            "evidence_record": {
                "seam_id": "s-rec",
                "seam_kind": "match_arm",
                "canonical_item": {
                    "gap_state": "actionable",
                    "actionability": "add_focused_test",
                    "recommended_repair": "Add a branch assertion for arm."
                }
            }
        }]
    });
    let records = gap_records_from_repo_exposure_json(&seam_recommended.to_string())
        .map_err(|e| format!("parse failed: {e}"))?;
    let route = records[0]
        .repair_route
        .as_ref()
        .ok_or("expected repair_route for recommended")?;
    assert_eq!(
        route.assertion_shape.as_deref(),
        Some("Add a branch assertion for arm.")
    );
    Ok(())
}

// ── render_gap_decision_ledger_markdown with no records ──────────────────

/// #5264: the two empty states render different, honest placeholders. A
/// valid empty input is `no_records`; an unreadable input is `blocked`.
#[test]
fn render_gap_decision_ledger_markdown_no_records_shows_placeholder() {
    let no_records = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "empty.json".to_string(),
        records_json: Ok("[]".to_string()),
    });
    let markdown = render_gap_decision_ledger_markdown(&no_records);
    assert!(markdown.contains("No gap records were derived from the input;"));
    assert!(markdown.contains("Status: `no_records`"));

    let blocked = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "bad.json".to_string(),
        records_json: Ok("{".to_string()),
    });
    let markdown = render_gap_decision_ledger_markdown(&blocked);
    assert!(markdown.contains("No gap records could be read from the input;"));
    assert!(markdown.contains("Status: `blocked`"));
}

#[test]
fn render_gap_decision_ledger_markdown_with_warnings() {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: "/repo".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "bad.json".to_string(),
        records_json: Ok("not-json".to_string()),
    });
    let markdown = render_gap_decision_ledger_markdown(&report);
    assert!(markdown.contains("## Warnings"));
    assert!(markdown.contains("invalid JSON"));
}

// ── parse_record_array error formatting ──────────────────────────────────

#[test]
fn parse_record_array_reports_index_on_invalid_record() -> Result<(), String> {
    let value = serde_json::json!([
        {
            "gap_id": "gap:valid",
            "kind": "NoActionAlreadyObserved",
            "authority_boundary": "gate_decision_artifact_only"
        },
        "not-a-record"
    ]);
    let msg = parse_gap_records_json(&value.to_string())
        .err()
        .ok_or("expected error for invalid record at index 1")?;
    assert!(msg.contains("record 1"), "expected 'record 1' in: {msg}");
    assert!(
        msg.contains("invalid GapRecord"),
        "expected 'invalid GapRecord' in: {msg}"
    );
    Ok(())
}

// ── #1130: gap-ledger does NOT fabricate stale/verify-failed counts ─────

/// Honesty guard for #1130: the gap-decision-ledger build path has no real
/// producer of verify-failed/stale receipt signals (those live in
/// swarm_ingest, a separate artifact). Even if a record carries a
/// `receipt.state` value, the ledger summary must NOT surface a
/// `receipt_stale_total` / `receipt_verify_failed_total` count — emitting one
/// would be a structurally-always-zero fake count. The summary JSON must not
/// contain those keys at all.
#[test]
fn ledger_summary_does_not_emit_fabricated_receipt_state_counts() -> Result<(), String> {
    // Two records carrying receipt.state, exactly the shape that would have
    // tripped the reverted detection.
    let input = serde_json::json!([
        {
            "gap_id": "gap:stale-j",
            "canonical_gap_id": "gap:stale-j",
            "kind": "MissingValueAssertion",
            "language": "rust",
            "language_status": "stable",
            "scope": "repo_scoped",
            "evidence_class": "return_value",
            "gap_state": "actionable",
            "policy_state": "new",
            "repairability": "no_action",
            "authority_boundary": "gate_decision_artifact_only",
            "receipt": {"state": "receipt_stale", "movement": "unchanged"}
        },
        {
            "gap_id": "gap:vf-j",
            "canonical_gap_id": "gap:vf-j",
            "kind": "MissingValueAssertion",
            "language": "rust",
            "language_status": "stable",
            "scope": "repo_scoped",
            "evidence_class": "return_value",
            "gap_state": "actionable",
            "policy_state": "new",
            "repairability": "no_action",
            "authority_boundary": "gate_decision_artifact_only",
            "receipt": {"state": "receipt_verify_failed"}
        }
    ]);
    let report = report_from_json(input);
    let json =
        render_gap_decision_ledger_json(&report).map_err(|err| format!("render failed: {err}"))?;
    assert!(
        !json.contains("receipt_stale_total"),
        "ledger summary must NOT emit a fabricated receipt_stale_total: {json}"
    );
    assert!(
        !json.contains("receipt_verify_failed_total"),
        "ledger summary must NOT emit a fabricated receipt_verify_failed_total: {json}"
    );
    Ok(())
}

#[test]
fn gap_ledger_preserves_producer_typed_commands_without_reparsing_legacy_display()
-> Result<(), String> {
    let verify = crate::agent::command_specs::agent_verify_command_spec(
        ".",
        "target/before with spaces.json",
        "target/after.json",
        None,
    );
    let receipt = crate::agent::command_specs::agent_receipt_command_spec(
        ".",
        "target/verify.json",
        "gap:with spaces",
        Some("target/receipt.json"),
    );
    let input = serde_json::json!([{
        "gap_id": "gap:typed",
        "kind": "MissingValueAssertion",
        "verification_commands": ["legacy display is not authority"],
        "receipt_command": "legacy receipt display",
        "command_specs": {"verify": verify, "receipt": receipt}
    }]);
    let report = report_from_json(input);
    let output = render_gap_decision_ledger_json(&report)
        .map_err(|error| format!("typed command render failed: {error}"))?;
    let value: Value = serde_json::from_str(&output)
        .map_err(|error| format!("rendered ledger did not parse: {error}"))?;
    assert_eq!(
        value["records"][0]["command_specs"]["verify"][0]["args"][5],
        "target/before with spaces.json"
    );
    assert_eq!(
        value["records"][0]["verification_commands"][0],
        "legacy display is not authority"
    );

    let legacy = report_from_json(serde_json::json!([{
        "gap_id": "gap:legacy",
        "kind": "MissingValueAssertion",
        "verification_commands": ["cargo test 'literal-display'"]
    }]));
    let legacy_output = render_gap_decision_ledger_json(&legacy)
        .map_err(|error| format!("legacy command render failed: {error}"))?;
    let legacy_value: Value = serde_json::from_str(&legacy_output)
        .map_err(|error| format!("legacy ledger did not parse: {error}"))?;
    assert!(legacy_value["records"][0].get("command_specs").is_none());
    Ok(())
}

#[test]
fn gap_ledger_rejects_malformed_or_role_mismatched_typed_commands() -> Result<(), String> {
    let verify = crate::agent::command_specs::agent_verify_command_spec(
        ".",
        "before.json",
        "after.json",
        None,
    );
    let mut malformed = serde_json::to_value(&verify)
        .map_err(|error| format!("serialize verify spec failed: {error}"))?;
    malformed["role"] = serde_json::json!("receipt");
    let input = serde_json::json!([{
        "gap_id": "gap:invalid",
        "command_specs": {"verify": malformed}
    }]);
    let error = parse_gap_records_json(&input.to_string())
        .err()
        .ok_or("role-mismatched command spec was accepted")?;
    assert!(
        error.contains("invalid GapRecord"),
        "unexpected error: {error}"
    );

    let receipt = crate::agent::command_specs::agent_receipt_command_spec(
        ".",
        "target/verify.json",
        "gap:role-mismatch",
        Some("target/receipt.json"),
    );
    for (field, spec) in [("verify", receipt), ("receipt", verify)] {
        let input = serde_json::json!([{
            "gap_id": format!("gap:invalid-{field}"),
            "command_specs": {field: spec}
        }]);
        let error = parse_gap_records_json(&input.to_string())
            .err()
            .ok_or_else(|| format!("role-mismatched {field} command spec was accepted"))?;
        assert!(
            error.contains("invalid GapRecord"),
            "unexpected cross-role error for {field}: {error}"
        );
    }
    Ok(())
}

#[test]
fn regeneration_collection_shares_object_or_array_contract() -> Result<(), String> {
    let spec = crate::agent::command_specs::report_regeneration_command_spec_from_display(
        "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md",
        std::path::Path::new("."),
    )
    .ok_or("canonical gap-ledger route was not recoverable")?;
    // Null collection deserializes to empty.
    let null_value = serde_json::json!([{
        "gap_id": "gap:regen-null",
        "command_specs": {"regeneration": null}
    }]);
    let records = parse_gap_records_json(&null_value.to_string())
        .map_err(|error| format!("null regeneration collection was rejected: {error}"))?;
    let specs = records[0]
        .command_specs
        .as_ref()
        .ok_or("null regeneration collection dropped command_specs")?;
    assert!(
        specs.regeneration.is_empty(),
        "null regeneration collection must deserialize to empty: {:?}",
        specs.regeneration
    );
    // A single object is accepted beside an array.
    for shape in [
        serde_json::json!([{
            "gap_id": "gap:regen-object",
            "command_specs": {"regeneration": serde_json::to_value(&spec)
                .map_err(|error| format!("serialize spec failed: {error}"))?}
        }]),
        serde_json::json!([{
            "gap_id": "gap:regen-array",
            "command_specs": {"regeneration": [serde_json::to_value(&spec)
                .map_err(|error| format!("serialize spec failed: {error}"))?]}
        }]),
    ] {
        let records = parse_gap_records_json(&shape.to_string())
            .map_err(|error| format!("regeneration collection shape was rejected: {error}"))?;
        let specs = records[0]
            .command_specs
            .as_ref()
            .ok_or("regeneration collection dropped command_specs")?;
        if specs.regeneration.len() != 1 || specs.regeneration[0] != spec {
            return Err(format!(
                "regeneration collection did not round-trip the spec: {:?}",
                specs.regeneration
            ));
        }
    }
    Ok(())
}

#[test]
fn regeneration_collection_rejects_malformed_and_role_mismatched_specs() -> Result<(), String> {
    // Malformed (neither object nor array):
    let malformed = serde_json::json!([{
        "gap_id": "gap:regen-malformed",
        "command_specs": {"regeneration": "not-a-spec"}
    }]);
    let error = parse_gap_records_json(&malformed.to_string())
        .err()
        .ok_or("malformed regeneration collection was accepted")?;
    assert!(
        error.contains("object or array"),
        "unexpected malformed-collection error: {error}"
    );
    // Role mismatch names the actual roles via command_role_label:
    let receipt = crate::agent::command_specs::agent_receipt_command_spec(
        ".",
        "verify.json",
        "gap:regen-role",
        Some("receipt.json"),
    );
    let mismatched = serde_json::json!([{
        "gap_id": "gap:regen-role-mismatch",
        "command_specs": {"regeneration": receipt}
    }]);
    let error = parse_gap_records_json(&mismatched.to_string())
        .err()
        .ok_or("role-mismatched regeneration spec was accepted")?;
    assert!(
        error.contains("receipt") && error.contains("regeneration"),
        "role mismatch error must name the actual and expected roles: {error}"
    );
    Ok(())
}

/// #3999: a persisted ledger carries no selected-root authority, so a
/// regeneration display bound to some other absolute root stays
/// legacy-string-only when read; the same display bound to the reading
/// directory recovers the portable typed route.
#[test]
fn parse_keeps_a_display_bound_to_a_foreign_root_legacy_string_only() -> Result<(), String> {
    use crate::agent::loop_commands::{bound_root, check_repo_exposure_command};
    let record = |display: &str| {
        serde_json::json!([{
            "gap_id": "gap:bound-regen",
            "kind": "MissingValueAssertion",
            "regeneration_commands": [display]
        }])
        .to_string()
    };
    let reading_root = bound_root(".");
    let foreign_root = bound_root("../ripr-foreign-selected-root");
    assert_ne!(reading_root, foreign_root);

    // Control: bound to the reading directory, the route is typed and
    // its argv carries the portable root.
    let local = check_repo_exposure_command(
        &reading_root,
        "instant",
        "target/ripr/reports/repo-exposure.json",
    );
    let records = parse_gap_records_json(&record(&local))?;
    let specs = records[0]
        .command_specs
        .as_ref()
        .ok_or_else(|| format!("reading-root display was not typed: {local}"))?;
    if specs.regeneration.len() != 1
        || !specs.regeneration[0]
            .args
            .windows(2)
            .any(|pair| pair == ["--root", "."])
    {
        return Err(format!("unexpected typed route: {:?}", specs.regeneration));
    }

    // Foreign root: the display is kept, no typed spec is invented.
    let foreign = check_repo_exposure_command(
        &foreign_root,
        "instant",
        "target/ripr/reports/repo-exposure.json",
    );
    let records = parse_gap_records_json(&record(&foreign))?;
    if records[0].regeneration_commands != vec![foreign.clone()] {
        return Err(format!("legacy display was not kept: {:?}", records[0]));
    }
    if records[0]
        .command_specs
        .as_ref()
        .is_some_and(|specs| !specs.regeneration.is_empty())
    {
        return Err(format!(
            "a display bound to a foreign root gained typed authority: {:?}",
            records[0].command_specs
        ));
    }
    Ok(())
}

/// FIX (round-1 review): every persisted-ledger parse path enriches
/// legacy string-only records with typed regeneration specs, and the
/// enrichment is idempotent — producer-carried collections are never
/// double-appended from the legacy strings.
#[test]
fn parse_gap_records_json_enriches_legacy_regeneration_strings_idempotently() -> Result<(), String>
{
    let legacy = serde_json::json!([{
        "gap_id": "gap:legacy-regen",
        "kind": "MissingValueAssertion",
        "regeneration_commands": [
            "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md"
        ]
    }]);
    let records = parse_gap_records_json(&legacy.to_string())?;
    let specs = records[0]
        .command_specs
        .as_ref()
        .ok_or("legacy regeneration strings did not gain typed specs")?;
    if specs.regeneration.len() != 1
        || specs.regeneration[0].command_id != "ripr:reports:gap-ledger"
    {
        return Err(format!(
            "legacy record enrichment produced unexpected specs: {:?}",
            specs.regeneration
        ));
    }
    // Idempotence: reparsing the enriched record keeps exactly one spec.
    let reenriched = serde_json::json!([{
        "gap_id": "gap:legacy-regen",
        "kind": "MissingValueAssertion",
        "regeneration_commands": [
            "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md"
        ],
        "command_specs": serde_json::to_value(records[0].command_specs.clone())
            .map_err(|error| format!("serialize enriched specs failed: {error}"))?
    }]);
    let records = parse_gap_records_json(&reenriched.to_string())?;
    let specs = records[0]
        .command_specs
        .as_ref()
        .ok_or("re-enriched record lost command_specs")?;
    if specs.regeneration.len() != 1 {
        return Err(format!(
            "re-enrichment double-appended regeneration specs: {:?}",
            specs.regeneration
        ));
    }
    // A producer-carried collection wins over the legacy strings.
    let receipt = crate::agent::command_specs::agent_receipt_command_spec(
        ".",
        "verify.json",
        "gap:producer",
        None,
    );
    let mut producer_spec =
        crate::agent::command_specs::report_regeneration_command_spec_from_display(
            "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md", std::path::Path::new(".")
        )
        .ok_or("canonical gap-ledger route was not recoverable")?;
    producer_spec.command_id = crate::testing::fixture_command_id("ripr:producer:gap-ledger");
    let producer = serde_json::json!([{
        "gap_id": "gap:producer-regen",
        "kind": "MissingValueAssertion",
        "regeneration_commands": [
            "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md"
        ],
        "command_specs": {
            "receipt": serde_json::to_value(&receipt)
                .map_err(|error| format!("serialize receipt failed: {error}"))?,
            "regeneration": serde_json::to_value(producer_spec)
                .map_err(|error| format!("serialize producer spec failed: {error}"))?
        }
    }]);
    let records = parse_gap_records_json(&producer.to_string())?;
    let specs = records[0]
        .command_specs
        .as_ref()
        .ok_or("producer-carried specs were dropped")?;
    if specs.regeneration.len() != 1
        || specs.regeneration[0].command_id != "ripr:producer:gap-ledger"
    {
        return Err(format!(
            "producer-carried regeneration specs were replaced or duplicated: {:?}",
            specs.regeneration
        ));
    }
    Ok(())
}

#[test]
fn repo_exposure_preserves_producer_regeneration_specs_and_rejects_invalid_ones()
-> Result<(), String> {
    let spec = crate::agent::command_specs::report_regeneration_command_spec_from_display(
        "ripr check --root . --mode instant --format repo-exposure-json > repo.json",
        std::path::Path::new("."),
    )
    .ok_or("canonical repo-exposure route was not recoverable")?;
    let base = serde_json::json!({
        "seams": [{
            "evidence_record": {
                "seam_id": "seam:regen-specs",
                "canonical_item": {
                    "gap_state": "actionable",
                    "actionability": "add_focused_test",
                    "command_specs": {"regeneration": serde_json::to_value(&spec)
                        .map_err(|error| format!("serialize spec failed: {error}"))?}
                }
            }
        }]
    });
    let records = gap_records_from_repo_exposure_json(&base.to_string())?;
    let specs = records[0]
        .command_specs
        .as_ref()
        .ok_or("producer regeneration specs were discarded in the repo-exposure path")?;
    if specs.regeneration.len() != 1
        || specs.regeneration[0].command_id != "ripr:check:repo-exposure"
    {
        return Err(format!(
            "repo-exposure record lost the producer regeneration specs: {:?}",
            specs.regeneration
        ));
    }
    // Role mismatch is rejected by the preliminary seam validation.
    let verify = crate::agent::command_specs::agent_verify_command_spec(
        ".",
        "before.json",
        "after.json",
        None,
    );
    let mismatched = serde_json::json!({
        "seams": [{
            "evidence_record": {
                "seam_id": "seam:regen-role-mismatch",
                "canonical_item": {
                    "gap_state": "actionable",
                    "actionability": "add_focused_test",
                    "command_specs": {"regeneration": verify}
                }
            }
        }]
    });
    let error = gap_records_from_repo_exposure_json(&mismatched.to_string())
        .err()
        .ok_or("role-mismatched regeneration spec was accepted in the repo-exposure path")?;
    assert!(
        error.contains("invalid typed command specs") && error.contains("regeneration"),
        "unexpected repo-exposure role-mismatch error: {error}"
    );
    Ok(())
}

#[test]
fn repo_exposure_rejects_malformed_typed_command_specs_with_seam_context() -> Result<(), String> {
    let input = serde_json::json!({
        "seams": [{
            "evidence_record": {
                "seam_id": "seam:invalid-command-spec",
                "canonical_item": {
                    "gap_state": "actionable",
                    "actionability": "add_focused_test",
                    "command_specs": {"verify": "not-a-spec"}
                }
            }
        }]
    });
    let error = gap_records_from_repo_exposure_json(&input.to_string())
        .err()
        .ok_or("malformed repo-exposure command specs were accepted")?;
    assert!(error.contains("seam 0"), "missing seam context: {error}");
    assert!(
        error.contains("invalid typed command specs"),
        "missing typed-spec context: {error}"
    );
    Ok(())
}

fn record_with_id(id: &str) -> GapRecord {
    GapRecord {
        gap_id: id.to_string(),
        ..GapRecord::default()
    }
}

/// One canonical gap may carry one producer identity on one record. Anything
/// else would leave the gate to guess which row it speaks for.
#[test]
fn records_of_one_gap_must_agree_on_one_seam_identity() {
    let record = |gap: &str, seam: Option<&str>| {
        let mut record = record_with_id(gap);
        record.canonical_gap_id = gap.to_string();
        record.seam_id = seam.map(ToOwned::to_owned);
        record
    };
    let check = |seams: &[Option<&str>]| {
        let records: Vec<GapRecord> = seams.iter().map(|seam| record("gap:a", *seam)).collect();
        validate_gap_record_seam_identities(&records)
    };
    for readable in [
        &[Some("s1")][..],
        &[None],
        &[None, None],
        &[None, Some("  ")],
    ] {
        assert_eq!(check(readable), Ok(()), "{readable:?}");
    }
    let conflicting = Err(vec![
        "conflicting seam identities for canonical gap gap:a".to_string(),
    ]);
    for ambiguous in [
        [Some("s1"), Some("s2")],
        [Some("s1"), None],
        [Some("s1"), Some(" ")],
    ] {
        assert_eq!(check(&ambiguous), conflicting, "{ambiguous:?}");
    }
    assert_eq!(
        check(&[Some("s1"), Some(" s1 ")]),
        Err(vec![
            "duplicate gap-ledger records with seam identity for canonical gap gap:a".to_string()
        ])
    );
    // Rows without a canonical gap are not one another's duplicates.
    assert_eq!(
        validate_gap_record_seam_identities(&[record(" ", Some("s1")), record(" ", Some("s2"))]),
        Ok(())
    );
}

/// The route shown for a refused source is the refusal's own, not one that a
/// consumable limitation happens to carry.
#[test]
fn a_refused_source_shows_the_route_of_the_refusal() {
    let limitations = serde_json::json!([
        {"repair_route": "consumable without the marker"},
        {"downstream_consumable": true, "repair_route": "consumable"},
        {"downstream_consumable": false, "repair_route": "  "},
        {"downstream_consumable": false, "repair_route": " fix the workspace "},
    ]);
    let route = |scope: Value| {
        recorded_refusal_repair_route(&serde_json::json!({
            "analysis_scope": {"repair_route": scope},
            "run_limitations": limitations,
        }))
    };
    assert_eq!(route(serde_json::json!("widen")).as_deref(), Some("widen"));
    for silent in [Value::Null, serde_json::json!(" ")] {
        assert_eq!(route(silent).as_deref(), Some("fix the workspace"));
    }
}

const SCHEMA: &str = crate::analysis::seam_cache::CACHE_SCHEMA_VERSION;

fn test_corpus() -> Value {
    serde_json::json!({
        "scope": "rust_workspace",
        "cache_schema_version": SCHEMA,
        "files_content_hash": "0123456789abcdef",
        "analyzed_production_files": ["src/lib.rs"],
    })
}

fn test_inputs() -> Value {
    serde_json::json!({"cfg_features_hash": "a", "config_hash": "b", "test_intent_hash": "c", "suppressions_hash": "d", "workspace_manifests_hash": "e", "lockfile_hash": "f", "toolchain_hash": "g", "analyzer_version": "h"})
}

/// The corpus a coverage disclosure carries: the source corpus plus the
/// top-level input identity.
fn test_coverage_corpus() -> Value {
    let mut corpus = test_corpus();
    corpus["analysis_inputs"] = test_inputs();
    corpus
}

/// Members the producer never stamps on a corpus, each wrong on its own.
fn foreign_corpus_members() -> [(&'static str, Value); 7] {
    [
        ("scope", serde_json::json!("other")),
        ("unavailable", serde_json::json!("x")),
        ("cache_schema_version", Value::Null),
        ("cache_schema_version", serde_json::json!("0.0")),
        ("files_content_hash", Value::Null),
        ("files_content_hash", serde_json::json!("deadbeef")),
        ("files_content_hash", serde_json::json!("0123456789ABCDEF")),
    ]
}

#[test]
fn analysis_coverage_is_verified_against_the_exact_record_set() {
    let records = vec![record_with_id("gap:a"), record_with_id("gap:b")];
    let coverage = |records: &[GapRecord]| {
        serde_json::json!({
            "analysis_coverage": {
                "scope": "rust_workspace",
                "basis": "repo_exposure_complete_run",
                "run_status": "complete",
                "corpus": test_coverage_corpus(),
                "records_total": records.len(),
                "records_digest": gap_records_digest(records),
            }
        })
    };
    let document = coverage(&records);
    assert!(verified_analysis_coverage(&document, &records).is_some());
    // Reordered records keep the same digest; a dropped, added or renamed
    // record does not.
    let reordered = vec![record_with_id("gap:b"), record_with_id("gap:a")];
    assert!(verified_analysis_coverage(&document, &reordered).is_some());
    assert!(verified_analysis_coverage(&document, &records[..1]).is_none());
    let renamed = vec![record_with_id("gap:a"), record_with_id("gap:c")];
    assert!(verified_analysis_coverage(&document, &renamed).is_none());
    let mut extra = records.clone();
    extra.push(record_with_id("gap:c"));
    assert!(verified_analysis_coverage(&document, &extra).is_none());
    // Same ids and count, but a non-id field edited: the digest covers the
    // whole record, so this is rejected.
    let mut edited = records.clone();
    edited[0].gap_state = "closed".to_string();
    assert!(
        verified_analysis_coverage(&document, &edited).is_none(),
        "a record edited without changing id or count must not verify"
    );
    // A digest-matching document with a wrong `records_total` is rejected.
    let mut wrong_total = coverage(&records);
    wrong_total["analysis_coverage"]["records_total"] = serde_json::json!(99);
    assert!(verified_analysis_coverage(&wrong_total, &records).is_none());
    // A corpus identity the producer could not have stamped is rejected, for
    // that one member: everything else in the document stays valid.
    for (member, value) in foreign_corpus_members() {
        let mut forged = coverage(&records);
        forged["analysis_coverage"]["corpus"][member] = value;
        assert!(
            verified_analysis_coverage(&forged, &records).is_none(),
            "{forged}"
        );
    }

    for files in [
        Value::Null,
        serde_json::json!("src/lib.rs"),
        serde_json::json!([7]),
        serde_json::json!(["src/lib.rs", "src/lib.rs"]),
        serde_json::json!(["src/../lib.rs"]),
        serde_json::json!(["src\\\\lib.rs"]),
    ] {
        let mut malformed = coverage(&records);
        malformed["analysis_coverage"]["corpus"]["analyzed_production_files"] = files;
        assert!(verified_analysis_coverage(&malformed, &records).is_none());
    }
    let mut missing = coverage(&records);
    if let Some(corpus) = missing["analysis_coverage"]["corpus"].as_object_mut() {
        corpus.remove("analyzed_production_files");
    }
    assert!(verified_analysis_coverage(&missing, &records).is_none());
    // No disclosure, or a non-object one, is no coverage.
    assert!(verified_analysis_coverage(&serde_json::json!({}), &records).is_none());
    assert!(
        verified_analysis_coverage(&serde_json::json!({"analysis_coverage": 1}), &records)
            .is_none()
    );
}

fn complete_source(seams: usize) -> Value {
    serde_json::json!({
        "artifact": {"kind": "repo_exposure", "producer": {"tool": "ripr"}},
        "scope": "repo",
        "run_status": "complete",
        "seams": vec![serde_json::json!({}); seams],
        "source_subject": {"corpus": test_corpus()},
        "analysis_inputs": test_inputs(),
    })
}

#[test]
fn repo_exposure_coverage_requires_a_complete_run_with_a_corpus_identity() {
    let records = vec![record_with_id("gap:a")];
    let complete = complete_source(1);
    assert!(repo_exposure_analysis_coverage(Some(&complete), true, &records).is_some());
    // The governed content commitment must still hold for the bytes read.
    assert!(repo_exposure_analysis_coverage(Some(&complete), false, &records).is_none());
    // A seam the converter dropped leaves records smaller than the run.
    assert!(repo_exposure_analysis_coverage(Some(&complete_source(2)), true, &records).is_none());
    let with = |patch: Value| {
        let mut value = complete.clone();
        if let (Some(target), Some(extra)) = (value.as_object_mut(), patch.as_object()) {
            for (key, entry) in extra {
                target.insert(key.clone(), entry.clone());
            }
        }
        value
    };
    for limited in [
        with(serde_json::json!({"run_status": "limited_declined_files"})),
        with(serde_json::json!({"run_status": "seam_limit_applied"})),
        with(serde_json::json!({"scope": "diff"})),
        with(serde_json::json!({"limitations": [{"category": "generated_rust_source_skipped"}]})),
        with(serde_json::json!({"limitations": [{"category": "rust_files_declined"}]})),
        with(serde_json::json!({"limitations": [{}]})),
        with(serde_json::json!({"limitations": "none"})),
        with(serde_json::json!({"run_limitations": [{"kind": "x"}]})),
        with(serde_json::json!({"analysis_outcome": {"analysis_complete": false}})),
        with(serde_json::json!({"analysis_outcome": "complete"})),
        with(serde_json::json!({"source_subject": {}})),
        with(
            serde_json::json!({"artifact": {"kind": "check_findings", "producer": {"tool": "ripr"}}}),
        ),
        with(serde_json::json!({"artifact": {"kind": "repo_exposure"}})),
        with(serde_json::json!({"seams": "none"})),
        with(serde_json::json!({"analysis_inputs": {}})),
    ] {
        assert!(
            repo_exposure_analysis_coverage(Some(&limited), true, &records).is_none(),
            "{limited}"
        );
    }
    for (member, value) in foreign_corpus_members() {
        let mut foreign = complete.clone();
        foreign["source_subject"]["corpus"][member] = value;
        assert!(
            repo_exposure_analysis_coverage(Some(&foreign), true, &records).is_none(),
            "{foreign}"
        );
    }

    for files in [
        Value::Null,
        serde_json::json!("src/lib.rs"),
        serde_json::json!([7]),
        serde_json::json!(["src/lib.rs", "src/lib.rs"]),
        serde_json::json!(["src/../lib.rs"]),
    ] {
        let mut malformed = complete.clone();
        malformed["source_subject"]["corpus"]["analyzed_production_files"] = files;
        assert!(repo_exposure_analysis_coverage(Some(&malformed), true, &records).is_none());
    }
    let mut missing = complete.clone();
    if let Some(corpus) = missing["source_subject"]["corpus"].as_object_mut() {
        corpus.remove("analyzed_production_files");
    }
    assert!(repo_exposure_analysis_coverage(Some(&missing), true, &records).is_none());
    let mut no_inputs = complete.clone();
    if let Some(object) = no_inputs.as_object_mut() {
        object.remove("analysis_inputs");
    }
    assert!(repo_exposure_analysis_coverage(Some(&no_inputs), true, &records).is_none());
    // The input identity is carried into the coverage corpus.
    let with_inputs = repo_exposure_analysis_coverage(Some(&complete), true, &records);
    assert_eq!(
        with_inputs.and_then(|coverage| coverage.pointer("/corpus/analysis_inputs").cloned()),
        Some(test_inputs())
    );
    // The checkout-independent identity is carried only when it says something.
    for (identity, carried) in [
        (serde_json::json!("abc"), true),
        (serde_json::json!(""), false),
        (serde_json::json!(7), false),
    ] {
        let source = with(serde_json::json!({"portable_workspace_identity": identity}));
        let coverage = repo_exposure_analysis_coverage(Some(&source), true, &records);
        assert!(coverage.is_some(), "{identity}");
        assert_eq!(
            coverage
                .and_then(|it| it.pointer("/corpus/portable_workspace_identity").cloned())
                .as_ref(),
            carried.then_some(&identity)
        );
    }
    let outcome = with(serde_json::json!({"analysis_outcome": {"analysis_complete": true}}));
    assert!(repo_exposure_analysis_coverage(Some(&outcome), true, &records).is_some());
    // Language guidance entries do not narrow Rust coverage.
    let guided = with(serde_json::json!({"limitations": [{"category": "python_diff_first"}]}));
    assert!(repo_exposure_analysis_coverage(Some(&guided), true, &records).is_some());
    assert!(repo_exposure_analysis_coverage(None, true, &records).is_none());
}

#[test]
fn committed_empty_repo_exposure_refuses_non_object_corpus() -> Result<(), String> {
    let report_for = |corpus: Value| -> Result<GapDecisionLedgerReport, String> {
        let mut source = complete_source(0);
        source["source_subject"]["corpus"] = corpus;
        source["artifact"]["content_sha256"] =
            serde_json::json!(crate::agent::artifact::CONTENT_SHA256_PLACEHOLDER);
        let commitment = crate::agent::artifact::recompute_content_commitment(&source.to_string())?;
        source["artifact"]["content_sha256"] = serde_json::json!(commitment);
        let contents = source.to_string();
        assert_eq!(
            crate::agent::artifact::recompute_content_commitment(&contents)?,
            commitment,
            "the malformed-corpus control must pass content commitment verification"
        );
        Ok(build_gap_decision_ledger_report(GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "test".to_string(),
            source_kind: GapDecisionLedgerSourceKind::RepoExposure,
            records_path: "committed.json".to_string(),
            records_json: Ok(contents),
        }))
    };
    // Zero converted seams is a valid complete run, not a malformed input.
    let complete = report_for(test_corpus())?;
    assert_eq!(complete.status, "no_records");
    assert!(complete.records.is_empty());
    assert!(complete.analysis_coverage.is_some());
    for corpus in [
        Value::Null,
        serde_json::json!("rust_workspace"),
        serde_json::json!(7),
        serde_json::json!(true),
        serde_json::json!([]),
    ] {
        let malformed = report_for(corpus.clone())?;
        assert_eq!(malformed.status, "no_records");
        assert!(malformed.records.is_empty());
        assert!(malformed.analysis_coverage.is_none(), "{corpus}");
    }
    Ok(())
}

#[test]
fn the_top_level_analysis_inputs_are_the_only_source_of_the_input_identity() {
    let records = vec![record_with_id("gap:a")];
    // Valid identity only inside source_subject.corpus, no top-level field.
    let mut nested_only = complete_source(1);
    if let Some(object) = nested_only.as_object_mut() {
        object.remove("analysis_inputs");
    }
    nested_only["source_subject"]["corpus"]["analysis_inputs"] = test_inputs();
    assert!(repo_exposure_analysis_coverage(Some(&nested_only), true, &records).is_none());
    // Both present and conflicting: the top-level value wins.
    let mut conflicting = complete_source(1);
    let mut nested = test_inputs();
    nested["config_hash"] = serde_json::json!("nested-loses");
    conflicting["source_subject"]["corpus"]["analysis_inputs"] = nested;
    let coverage = repo_exposure_analysis_coverage(Some(&conflicting), true, &records);
    assert_eq!(
        coverage.and_then(|coverage| coverage.pointer("/corpus/analysis_inputs").cloned()),
        Some(test_inputs())
    );
}

#[test]
fn a_hand_written_minimal_repo_exposure_document_earns_no_coverage() {
    let forged = serde_json::json!({
        "schema_version": "0.3",
        "scope": "repo",
        "run_status": "complete",
        "seams": [],
        "source_subject": {"corpus": {
            "scope": "rust_workspace",
            "files_content_hash": "deadbeef",
        }},
    });
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "now".to_string(),
        source_kind: GapDecisionLedgerSourceKind::RepoExposure,
        records_path: "forged.json".to_string(),
        records_json: Ok(forged.to_string()),
    });
    assert!(report.analysis_coverage.is_none());
    // Same forgery with an envelope and a well-formed corpus, but no valid
    // content commitment, is also refused.
    let mut enveloped = complete_source(0);
    enveloped["artifact"]["content_sha256"] =
        serde_json::json!(format!("sha256:{}", "0".repeat(64)));
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "now".to_string(),
        source_kind: GapDecisionLedgerSourceKind::RepoExposure,
        records_path: "forged.json".to_string(),
        records_json: Ok(enveloped.to_string()),
    });
    assert!(report.analysis_coverage.is_none());
}

#[test]
fn rust_repo_exposure_carries_only_one_complete_drafted_boundary() -> Result<(), String> {
    let positive = serde_json::json!({
        "value": "threshold (equality boundary)",
        "reason": "the existing tests never exercise equality",
        "flow_sink": null,
        "drafted_boundary": {"arguments": ["100", "100"], "expected": "90"}
    });
    let mut no_expected = positive.clone();
    no_expected["drafted_boundary"]["expected"] = Value::Null;
    let mut blank_arg = positive.clone();
    blank_arg["drafted_boundary"]["arguments"] = serde_json::json!(["100", " "]);
    let mut malformed_reason = positive.clone();
    malformed_reason["reason"] = serde_json::json!([]);
    for (label, missing, expected) in [
        (
            "complete",
            serde_json::json!([positive.clone()]),
            Some("threshold (equality boundary)"),
        ),
        ("absent", serde_json::json!([]), None),
        (
            "ambiguous",
            serde_json::json!([positive.clone(), positive]),
            None,
        ),
        ("no expected", serde_json::json!([no_expected]), None),
        ("blank argument", serde_json::json!([blank_arg]), None),
        (
            "malformed reason",
            serde_json::json!([malformed_reason]),
            None,
        ),
    ] {
        let mut seam =
            make_repo_exposure_seam("actionable", "add_focused_test", "predicate_boundary");
        seam["evidence_record"]["missing_discriminators"] = missing;
        seam["evidence_record"]["recommendation"]["assertion_shape"]["example"] =
            serde_json::json!("assert_eq!(discount(100, 100), 90)");
        seam["evidence_record"]["canonical_item"]["receipt_command"] = serde_json::json!(
            "ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id seam:test --json"
        );
        let records =
            gap_records_from_repo_exposure_json(&serde_json::json!({"seams": [seam]}).to_string())?;
        let [record] = records.as_slice() else {
            return Err(format!("{label}: expected one record"));
        };
        let route = record.repair_route.as_ref().ok_or("missing route")?;
        assert_eq!(route.route_kind, "AddBoundaryAssertion", "{label}");
        assert_eq!(
            route.target_file.as_deref(),
            Some("tests/lib_test.rs"),
            "{label}"
        );
        assert_eq!(route.missing_discriminator.as_deref(), expected, "{label}");
        let packet = crate::output::agent_seam_packets::render_agent_gap_record_packet_json(
            "ledger.json",
            record,
        )?;
        let packet: Value = serde_json::from_str(&packet).map_err(|err| err.to_string())?;
        let p = &packet["packets"][0];
        let copyable = p["llm_guidance"]["copyable_packet"]["markdown"]
            .as_str()
            .ok_or("missing markdown")?;
        if expected.is_some() {
            assert_eq!(p["task"], "write_targeted_test", "{label}");
            assert_eq!(
                p["recommended_test"]["file"], "tests/lib_test.rs",
                "{label}"
            );
            assert!(p["recommended_test"]["name"].is_null(), "{label}");
            assert!(
                copyable.contains("leave existing tests unchanged"),
                "{label}"
            );
        } else {
            assert_eq!(p["task"], "inspect_static_limitation", "{label}");
            assert!(p["recommended_test"]["file"].is_null(), "{label}");
            assert!(
                copyable.contains("Do not write or promote a targeted test"),
                "{label}"
            );
        }
        assert!(
            !copyable.contains("Add or strengthen this check"),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn stamped_gap_ledger_schema_version_is_validated() -> Result<(), String> {
    let future = serde_json::json!({
        "schema_version": "0.2",
        "kind": "gap_decision_ledger",
        "records": [{"gap_id": "gap:future"}]
    });
    let error = parse_gap_records_json(&future.to_string())
        .err()
        .ok_or("a future ledger schema must be refused")?;
    assert!(error.contains("[unsupported_schema]"), "{error}");
    assert!(error.contains("0.2"), "{error}");
    assert!(error.contains("0.1"), "{error}");

    let missing = serde_json::json!({
        "kind": "gap_decision_ledger",
        "records": [{"gap_id": "gap:missing"}]
    });
    let error = parse_gap_records_json(&missing.to_string())
        .err()
        .ok_or("a ledger without its schema version must be refused")?;
    assert!(error.contains("[unsupported_schema]"), "{error}");

    // Bare records envelopes and fixture cases are legacy inputs to this
    // parser, not stamped ledgers; they remain accepted.
    let legacy = serde_json::json!({"records": [{"gap_id": "gap:legacy"}]});
    let records = parse_gap_records_json(&legacy.to_string())
        .map_err(|error| format!("legacy records envelope rejected: {error}"))?;
    assert_eq!(records.len(), 1);
    Ok(())
}

/// #23777: a repair attempt's seam-file snapshot holds one production file's
/// seams and reads `run_status: complete`. A ledger built from it, and the
/// badge count `ripr plus --gap-ledger` reads from that ledger, would present
/// one file's gaps as the repository's, so the repo-exposure route refuses it.
/// Control: the same document with `"scope": "repo"` (or no scope member, the
/// spelling that predates the field) is read.
#[test]
fn repo_exposure_ledger_refuses_a_seam_file_snapshot() -> Result<(), String> {
    for whole in [
        serde_json::json!({"scope": "repo", "run_status": "complete", "seams": []}),
        serde_json::json!({"run_status": "complete", "seams": []}),
    ] {
        let records = gap_records_from_repo_exposure_json(&whole.to_string())?;
        assert!(records.is_empty());
    }
    let scoped = serde_json::json!({
        "scope": "seam_file",
        "scope_file": "src/pricing.rs",
        "run_status": "complete",
        "seams": []
    });
    let Err(refusal) = gap_records_from_repo_exposure_json(&scoped.to_string()) else {
        return Err("a seam-file snapshot must not yield a repository ledger".to_string());
    };
    assert!(
        refusal.contains("covers only the seams of `src/pricing.rs`")
            && refusal.contains("badge count")
            && refusal.contains("next step:"),
        "{refusal}"
    );
    Ok(())
}
