#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::{HELP_JSON_SCHEMA_VERSION, build_document, document_violations, render_help_json};
use crate::cli::command_catalog::{CommandClass, catalog};
use crate::cli::command_metadata::metadata;
use crate::cli::workflow_catalog::{WorkflowNext, workflow_catalog};

fn production_document() -> Result<super::HelpJsonDocument, String> {
    build_document(catalog(), metadata(), workflow_catalog()).map_err(|error| error.to_string())
}

/// The machine catalog must advertise its own route. `cmd:help` is the
/// command that emits this document; reporting no JSON flag for
/// it made `ripr help --json` undiscoverable from the catalog (#5266).
#[test]
fn help_command_reports_json_flag_in_the_machine_catalog() -> Result<(), String> {
    let document = production_document()?;
    let Some(help) = document.commands.iter().find(|row| row.id == "cmd:help") else {
        return Err("cmd:help row missing from the machine catalog".to_string());
    };
    if help.accepts_json_flag != Some("--json") {
        return Err(
            "cmd:help must report accepts_json_flag --json because ripr help --json emits this document"
                .to_string(),
        );
    }
    if help.path != "help" {
        return Err(format!("cmd:help path misprojected: {}", help.path));
    }
    Ok(())
}

#[test]
fn production_document_is_valid_and_nonempty() -> Result<(), String> {
    let rendered = render_help_json()?;
    let value: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|error| format!("document is not valid JSON: {error}"))?;
    if value["schema_version"] != HELP_JSON_SCHEMA_VERSION {
        return Err(format!("wrong schema_version: {}", value["schema_version"]));
    }
    let commands = value["commands"].as_array().ok_or("commands missing")?;
    let workflows = value["workflows"].as_array().ok_or("workflows missing")?;
    if commands.len() != catalog().len() {
        return Err("command row count does not cover the catalog".to_string());
    }
    if workflows.len() != workflow_catalog().len() || workflows.is_empty() {
        return Err("workflow rows do not cover the catalog".to_string());
    }
    let digest = value["catalog_digest"].as_str().ok_or("digest missing")?;
    if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("digest is not a sha256 hex string: {digest:?}"));
    }
    Ok(())
}

#[test]
fn output_is_byte_stable_and_explicitly_ordered() -> Result<(), String> {
    let first = render_help_json()?;
    let second = render_help_json()?;
    if first != second {
        return Err("render is not byte-stable".to_string());
    }
    if first.contains('\n') || !first.ends_with('}') {
        return Err("document must be one complete JSON line".to_string());
    }
    let document = production_document()?;
    let mut last: Option<&str> = None;
    for row in &document.commands {
        if let Some(previous) = last
            && row.id < previous
        {
            return Err("command rows are not sorted by id".to_string());
        }
        last = Some(row.id);
    }
    last = None;
    for row in &document.workflows {
        if let Some(previous) = last
            && row.id < previous
        {
            return Err("workflow rows are not sorted by id".to_string());
        }
        last = Some(row.id);
    }
    Ok(())
}

#[test]
fn reordered_source_rows_normalize_to_the_same_document() -> Result<(), String> {
    let mut entries = catalog().to_vec();
    entries.reverse();
    let mut workflows = workflow_catalog().to_vec();
    workflows.reverse();
    let document =
        build_document(&entries, metadata(), &workflows).map_err(|error| error.to_string())?;
    let production = production_document()?;
    if document.catalog_digest != production.catalog_digest {
        return Err("reordered source rows changed the semantic digest".to_string());
    }
    Ok(())
}

#[test]
fn duplicate_command_identity_fails_closed() -> Result<(), String> {
    let mut entries = catalog().to_vec();
    let Some(first) = entries.first().copied() else {
        return Err("catalog empty".to_string());
    };
    entries.push(first);
    let violations = document_violations(&entries, metadata(), workflow_catalog());
    if violations
        .iter()
        .any(|violation| violation.contains("duplicate"))
    {
        return Ok(());
    }
    Err(format!(
        "expected duplicate-identity failure, got {violations:?}"
    ))
}

#[test]
fn zero_command_or_workflow_rows_fail_closed() -> Result<(), String> {
    let empty_workflows: Vec<crate::cli::workflow_catalog::WorkflowCatalogEntry> = Vec::new();
    if build_document(catalog(), metadata(), &empty_workflows).is_ok() {
        return Err("zero workflow rows must fail closed".to_string());
    }
    let empty_entries: Vec<crate::cli::command_catalog::CommandCatalogEntry> = Vec::new();
    if build_document(&empty_entries, metadata(), workflow_catalog()).is_ok() {
        return Err("zero command rows must fail closed".to_string());
    }
    Ok(())
}

#[test]
fn workflow_references_resolve_to_exact_command_rows() -> Result<(), String> {
    let document = production_document()?;
    for workflow in &document.workflows {
        for step in workflow.steps.iter().chain(workflow.optional_steps.iter()) {
            let Some(command) = document.commands.iter().find(|row| row.id == step.command) else {
                return Err(format!(
                    "workflow {:?} step references missing command {:?}",
                    workflow.id, step.command
                ));
            };
            if !matches!(
                command.class,
                "public" | "compatibility" | "advanced" | "internal"
            ) {
                return Err(format!("command {:?} has no classification", command.id));
            }
        }
        for family in &workflow.result_families {
            if !document.commands.iter().any(|row| row.id == family.from) {
                return Err(format!(
                    "workflow {:?} family {:?} names missing producer {:?}",
                    workflow.id, family.family, family.from
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn single_metadata_change_updates_only_the_intended_row_and_digest() -> Result<(), String> {
    let production = production_document()?;
    let mut rows = metadata().to_vec();
    let Some(check) = rows.iter_mut().find(|row| row.id == "cmd:check") else {
        return Err("cmd:check metadata missing".to_string());
    };
    // A summary edit is a single metadata-field change. Cost/operation
    // are governed by the coherence invariants, so they cannot be
    // mutated one-sided the way control 9 models a real edit.
    check.summary = "mutation-pinned summary proving row-isolation control";
    let mutated =
        build_document(catalog(), &rows, workflow_catalog()).map_err(|error| error.to_string())?;
    if mutated.catalog_digest == production.catalog_digest {
        return Err("a metadata change must remint the digest".to_string());
    }
    let mut changed = 0;
    for (before, after) in production.commands.iter().zip(mutated.commands.iter()) {
        let before_json =
            serde_json::to_string(before).map_err(|error| format!("serialize row: {error}"))?;
        let after_json =
            serde_json::to_string(after).map_err(|error| format!("serialize row: {error}"))?;
        if before_json != after_json {
            changed += 1;
            if before.id != "cmd:check" {
                return Err(format!("unintended row change: {}", before.id));
            }
        }
    }
    if changed != 1 {
        return Err(format!("expected exactly one changed row, got {changed}"));
    }
    Ok(())
}

#[test]
fn single_workflow_transition_change_updates_row_and_digest() -> Result<(), String> {
    let production = production_document()?;
    let mut workflows = workflow_catalog().to_vec();
    let Some(row) = workflows.iter_mut().find(|row| row.id == "inspect-change") else {
        return Err("inspect-change missing".to_string());
    };
    let mut families = row.result_families.to_vec();
    // Mutate an already-terminal transition's statement. Re-pointing a
    // command edge would sever declared reachability, which is a graph
    // invariant, not the row-isolation surface this control targets.
    let Some(family) = families
        .iter_mut()
        .find(|family| matches!(family.next, WorkflowNext::Terminal(_)))
    else {
        return Err("inspect-change has no terminal family".to_string());
    };
    family.next =
        WorkflowNext::Terminal("stop: pinned transition mutation for the row-isolation control");
    row.result_families = Box::leak(families.into_boxed_slice());
    let mutated =
        build_document(catalog(), metadata(), &workflows).map_err(|error| error.to_string())?;
    if mutated.catalog_digest == production.catalog_digest {
        return Err("a workflow transition change must remint the digest".to_string());
    }
    let mut changed = 0;
    for (before, after) in production.workflows.iter().zip(mutated.workflows.iter()) {
        let before_json =
            serde_json::to_string(before).map_err(|error| format!("serialize row: {error}"))?;
        let after_json =
            serde_json::to_string(after).map_err(|error| format!("serialize row: {error}"))?;
        if before_json != after_json {
            changed += 1;
            if before.id != "inspect-change" {
                return Err(format!("unintended workflow change: {}", before.id));
            }
        }
    }
    if changed != 1 {
        return Err(format!(
            "expected exactly one changed workflow, got {changed}"
        ));
    }
    Ok(())
}

#[test]
fn human_help_wording_is_outside_the_identity_surface() -> Result<(), String> {
    let rendered = render_help_json()?;
    // The renderer headers of the human workflow route are not governed
    // catalog fields; they must never leak into the machine document.
    if rendered.contains("RIPR workflows — bounded task guidance") {
        return Err("human help header leaked into the machine document".to_string());
    }
    if rendered.contains("Nothing on this screen runs a command") {
        return Err("human help copy leaked into the machine document".to_string());
    }
    Ok(())
}

#[test]
fn classifications_and_aliases_are_projected() -> Result<(), String> {
    let document = production_document()?;
    let mut compatibility = 0;
    let mut advanced = 0;
    for row in &document.commands {
        match row.class {
            "compatibility" => compatibility += 1,
            "advanced" => advanced += 1,
            "public" | "internal" => {}
            other => return Err(format!("unknown classification {other:?}")),
        }
        let entry = catalog()
            .iter()
            .find(|entry| entry.id == row.id)
            .ok_or_else(|| format!("catalog lost {:?}", row.id))?;
        // Aliases are compatibility identity (C1): every source alias must
        // project exactly, in the governed sorted order, for every class.
        let mut expected_aliases = entry.aliases.to_vec();
        expected_aliases.sort_unstable();
        if row.aliases != expected_aliases {
            return Err(format!("row {:?} lost or reordered its aliases", row.id));
        }
        if (entry.class == CommandClass::Public) != (row.class == "public") {
            return Err(format!("row {:?} misprojects its classification", row.id));
        }
    }
    if compatibility == 0 || advanced == 0 {
        return Err("compatibility and advanced classifications must both project".to_string());
    }
    Ok(())
}

#[test]
fn compatibility_relation_projects_the_canonical_target() -> Result<(), String> {
    let document = production_document()?;
    let Some(row) = document
        .commands
        .iter()
        .find(|row| row.id == "cmd:compat.start-here")
    else {
        return Err("cmd:compat.start-here row missing".to_string());
    };
    // A machine consumer must resolve the compatibility spelling to its
    // canonical command without scraping human help (C1 relation).
    match &row.relation {
        super::RelationJson::AliasOf { target } if *target == "first-pr" => {}
        other => {
            return Err(format!("start-here relation misprojected: {other:?}").to_string());
        }
    }
    if row.discovery != "compatibility_alias" {
        return Err(format!(
            "start-here discovery posture misprojected: {}",
            row.discovery
        ));
    }
    Ok(())
}

const MUTATED_LIMITATIONS: &[&str] = &["mutated document copy pin"];

#[test]
fn catalog_digest_ignores_product_version_and_document_copy() -> Result<(), String> {
    let mut document = production_document()?;
    let original_digest = document.catalog_digest.clone();
    // A package release or a wording edit of the boundary statements
    // remints neither the catalog nor its digest.
    document.product_version = "0.0.0-mutation-pin";
    document.limitations = MUTATED_LIMITATIONS;
    document.non_claims = MUTATED_LIMITATIONS;
    let reminted = super::catalog_digest(&document)?;
    if reminted != original_digest {
        return Err(
            "catalog digest moved under a product-version or document-copy-only change".to_string(),
        );
    }
    Ok(())
}

#[test]
fn step_effects_follow_the_supplied_metadata_table() -> Result<(), String> {
    let mut rows = metadata().to_vec();
    let Some(check) = rows.iter_mut().find(|row| row.id == "cmd:check") else {
        return Err("cmd:check metadata missing".to_string());
    };
    // An unmirrored flag: valid to differ in a supplied table, and the
    // workflow step projection must follow the same table the command
    // rows project from — never the production global.
    check.effects.may_use_network = true;
    let document =
        build_document(catalog(), &rows, workflow_catalog()).map_err(|error| error.to_string())?;
    let Some(workflow) = document
        .workflows
        .iter()
        .find(|row| row.id == "inspect-change")
    else {
        return Err("inspect-change missing".to_string());
    };
    let Some(step) = workflow
        .steps
        .iter()
        .find(|step| step.command == "cmd:check")
    else {
        return Err("cmd:check step missing".to_string());
    };
    if !step.effects.may_use_network {
        return Err("step effects ignored the supplied metadata table".to_string());
    }
    let Some(command) = document.commands.iter().find(|row| row.id == "cmd:check") else {
        return Err("cmd:check command row missing".to_string());
    };
    if command.effects.may_use_network != step.effects.may_use_network {
        return Err("command and step projections disagree".to_string());
    }
    Ok(())
}

fn command_exit_json(id: &str) -> Result<serde_json::Value, String> {
    let document = production_document()?;
    let Some(row) = document.commands.iter().find(|row| row.id == id) else {
        return Err(format!("{id} missing from the machine catalog"));
    };
    serde_json::to_value(&row.exit).map_err(|error| format!("serialize {id} exit: {error}"))
}

#[test]
fn orchestrator_exit_contracts_match_the_implemented_mapping() -> Result<(), String> {
    use crate::cli::{
        CommandError, EXIT_COMPLETED, EXIT_COULD_NOT_COMPLETE, EXIT_DECISION_OR_REFUSAL,
    };
    use crate::output::gate::{GATE_STATUS_BLOCKED, GATE_STATUS_CONFIG_ERROR};

    let check = command_exit_json("cmd:check")?;
    if check["kind"] != "advisory_findings" {
        return Err(format!("cmd:check kind misprojected: {check}"));
    }
    if check["findings_including_exposed"] != EXIT_COMPLETED
        || check["completed"] != EXIT_COMPLETED
        || check["could_not_complete"] != EXIT_COULD_NOT_COMPLETE
        || check["unsupported_input"] != EXIT_COULD_NOT_COMPLETE
        || check["partial_with_limitations"] != EXIT_COMPLETED
    {
        return Err(format!("cmd:check codes contradict CommandError: {check}"));
    }

    let gate = command_exit_json("cmd:gate.evaluate")?;
    if gate["kind"] != "gate_evaluate" {
        return Err(format!("cmd:gate.evaluate kind misprojected: {gate}"));
    }
    if gate[GATE_STATUS_CONFIG_ERROR] != CommandError::Failure("config".to_string()).exit_code()
        || gate[GATE_STATUS_BLOCKED] != CommandError::Decision("blocked".to_string()).exit_code()
    {
        return Err(format!(
            "cmd:gate.evaluate codes contradict gate.rs mapping: {gate}"
        ));
    }

    // RIPR-SPEC-0435: the one-command gate projects the same contract.
    let gate_check = command_exit_json("cmd:gate.check")?;
    if gate_check != gate {
        return Err(format!(
            "cmd:gate.check exit must equal cmd:gate.evaluate: {gate_check} vs {gate}"
        ));
    }

    let verify = command_exit_json("cmd:agent.verify")?;
    if verify["kind"] != "decision_or_refusal"
        || verify["decision_or_refusal"] != EXIT_DECISION_OR_REFUSAL
        || verify["stdout_on_refusal"] != "empty"
    {
        return Err(format!(
            "cmd:agent.verify must be exit-3 with empty stdout: {verify}"
        ));
    }

    let execute = command_exit_json("cmd:agent.verify-execute")?;
    if execute["stdout_on_refusal"] != "document" {
        return Err(format!(
            "cmd:agent.verify-execute must disclose stdout document: {execute}"
        ));
    }

    let repair = command_exit_json("cmd:agent.repair")?;
    if repair["stdout_on_refusal"] != "json_optional" {
        return Err(format!(
            "cmd:agent.repair must disclose json-optional stdout: {repair}"
        ));
    }

    let receipt = command_exit_json("cmd:receipt.check")?;
    if receipt["kind"] != "receipt_check"
        || receipt["orphan_or_gap_mismatch"] != EXIT_COULD_NOT_COMPLETE
    {
        return Err(format!(
            "cmd:receipt.check mismatch must stay could-not-complete: {receipt}"
        ));
    }

    // #5102: doctor findings are a completed typed answer (3), while a
    // usage/operational failure before a report stays could-not-complete.
    let doctor = command_exit_json("cmd:doctor")?;
    if doctor["kind"] != "doctor_findings"
        || doctor["completed"] != EXIT_COMPLETED
        || doctor["could_not_complete"] != EXIT_COULD_NOT_COMPLETE
        || doctor["findings"]
            != CommandError::Decision("doctor found issues".to_string()).exit_code()
    {
        return Err(format!(
            "cmd:doctor codes contradict the doctor Decision mapping: {doctor}"
        ));
    }

    let help = command_exit_json("cmd:help")?;
    if help["kind"] != "completed_or_failed" || help.get("decision_or_refusal").is_some() {
        return Err(format!("cmd:help must stay completed-or-failed: {help}"));
    }
    Ok(())
}

#[test]
fn every_command_row_projects_a_typed_exit_object() -> Result<(), String> {
    let rendered = render_help_json()?;
    let value: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|error| format!("document is not valid JSON: {error}"))?;
    let commands = value["commands"].as_array().ok_or("commands missing")?;
    for row in commands {
        let Some(exit) = row.get("exit") else {
            return Err(format!("command {} lost its exit object", row["id"]));
        };
        if exit.get("kind").and_then(|kind| kind.as_str()).is_none() {
            return Err(format!("command {} exit has no kind: {exit}", row["id"]));
        }
        if exit.get("completed").and_then(|code| code.as_i64()) != Some(0) {
            return Err(format!(
                "command {} completed code is not 0: {exit}",
                row["id"]
            ));
        }
    }
    Ok(())
}
