#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::{
    WORKFLOWS, WorkflowCatalogEntry, WorkflowNext, WorkflowResultFamily, WorkflowStep,
    render_workflow, render_workflow_listing, workflow_catalog, workflow_catalog_violations,
    workflow_for,
};
use crate::cli::command_catalog::{CommandClass, catalog};
use crate::cli::command_metadata::{CommandCost, metadata};

fn production_violations() -> Vec<String> {
    workflow_catalog_violations(catalog(), metadata(), WORKFLOWS)
}

/// Test-only promotion of a mutated owned Vec into the table's static
/// slice shape. Bounded fixture use; production rows are const data.
fn leaked_steps(steps: Vec<WorkflowStep>) -> &'static [WorkflowStep] {
    Box::leak(steps.into_boxed_slice())
}

fn leaked_families(families: Vec<WorkflowResultFamily>) -> &'static [WorkflowResultFamily] {
    Box::leak(families.into_boxed_slice())
}

fn with_mutated_row(
    id: &str,
    mutate: impl Fn(&mut WorkflowCatalogEntry),
) -> Result<Vec<WorkflowCatalogEntry>, String> {
    let mut rows: Vec<WorkflowCatalogEntry> = WORKFLOWS.to_vec();
    let Some(row) = rows.iter_mut().find(|row| row.id == id) else {
        return Err(format!("test table lacks workflow {id:?}"));
    };
    mutate(row);
    Ok(rows)
}

fn expect_single_violation(rows: &[WorkflowCatalogEntry], needle: &str) -> Result<(), String> {
    let violations = workflow_catalog_violations(catalog(), metadata(), rows);
    let matching: Vec<&String> = violations
        .iter()
        .filter(|violation| violation.contains(needle))
        .collect();
    match matching.len() {
        1 => Ok(()),
        0 => Err(format!(
            "expected exactly one {needle:?} violation, got {violations:?}"
        )),
        count => Err(format!(
            "expected exactly one {needle:?} violation, got {count}: {violations:?}"
        )),
    }
}

#[test]
fn production_workflow_catalog_is_consistent() -> Result<(), String> {
    let violations = production_violations();
    if violations.is_empty() {
        return Ok(());
    }
    Err(format!("workflow catalog violations: {violations:?}"))
}

#[test]
fn initial_denominator_is_present() -> Result<(), String> {
    for id in [
        "inspect-change",
        "guided-adoption",
        "repair-gap",
        "compose-pr-evidence",
        "adopt-ci",
    ] {
        if workflow_for(id).is_none() {
            return Err(format!("workflow {id:?} is missing from the catalog"));
        }
    }
    Ok(())
}

#[test]
fn listing_render_is_sorted_bounded_and_host_independent() -> Result<(), String> {
    let listing = render_workflow_listing();
    let mut last: Option<usize> = None;
    for id in [
        "adopt-ci",
        "compose-pr-evidence",
        "guided-adoption",
        "inspect-change",
        "repair-gap",
    ] {
        let Some(pos) = listing.find(id) else {
            return Err(format!("listing omits workflow {id:?}:\n{listing}"));
        };
        if let Some(previous) = last
            && pos < previous
        {
            return Err(format!("listing is not sorted by id:\n{listing}"));
        }
        last = Some(pos);
    }
    if listing.lines().count() > 40 {
        return Err(format!("workflow listing exceeds its bound:\n{listing}"));
    }
    if listing.contains('\\') || listing.contains("://") || listing.contains("C:") {
        return Err(format!("listing leaks host-specific text:\n{listing}"));
    }
    Ok(())
}

#[test]
fn single_workflow_render_is_deterministic() -> Result<(), String> {
    let first = render_workflow("repair-gap").map_err(|error| error.to_string())?;
    let second = render_workflow("repair-gap").map_err(|error| error.to_string())?;
    if first == second && first.lines().count() <= 80 {
        return Ok(());
    }
    Err("workflow render is not deterministic or exceeds its bound".to_string())
}

#[test]
fn aliases_resolve_to_the_canonical_workflow() -> Result<(), String> {
    let by_alias = render_workflow("adoption").map_err(|error| error.to_string())?;
    let by_id = render_workflow("guided-adoption").map_err(|error| error.to_string())?;
    if by_alias == by_id && by_alias.starts_with("Workflow: guided-adoption") {
        return Ok(());
    }
    Err(format!("alias render diverged:\n{by_alias}"))
}

#[test]
fn unknown_workflow_suggests_only_workflow_identities() -> Result<(), String> {
    let Err(error) = render_workflow("inspec-change") else {
        return Err("a typo workflow name must not render".to_string());
    };
    if !error.starts_with("unknown workflow") {
        return Err(format!("wrong error family: {error}"));
    }
    if error.contains("unknown command") {
        return Err(format!("used the unknown-command family: {error}"));
    }
    if !error.contains("`inspect-change`") {
        return Err(format!("missing scoped suggestion: {error}"));
    }
    let Err(command_like) = render_workflow("check") else {
        return Err("a bare command name must not render as a workflow".to_string());
    };
    if command_like.contains("Did you mean") && command_like.contains("`check`") {
        return Err(format!("suggested a command name: {command_like}"));
    }
    Ok(())
}

#[test]
fn repair_gap_law_holds() -> Result<(), String> {
    let Some(row) = workflow_for("repair-gap") else {
        return Err("repair-gap missing".to_string());
    };
    let Some(first) = row.steps.first() else {
        return Err("repair-gap has no required steps".to_string());
    };
    if first.command != "cmd:repair" {
        return Err(format!(
            "repair-gap must start at cmd:repair, got {:?}",
            first.command
        ));
    }
    if row.advanced_alternatives.is_empty() {
        return Err(
            "repair-gap must keep the low-level commands as advanced/control routes".to_string(),
        );
    }
    for alternative in row.advanced_alternatives {
        let Some(entry) = catalog().iter().find(|entry| entry.id == *alternative) else {
            return Err(format!("advanced alternative {alternative:?} missing"));
        };
        if entry.class != CommandClass::Advanced {
            return Err(format!(
                "repair-gap alternative {alternative:?} is not Advanced class"
            ));
        }
    }
    let rendered = render_workflow("repair-gap")?;
    for non_claim in [
        "never performs the edit",
        "never closes an attempt",
        "--verify-authorized and a matching authority",
    ] {
        if !rendered.contains(non_claim) {
            return Err(format!(
                "repair-gap render lost the non-claim {non_claim:?}"
            ));
        }
    }
    if rendered.contains("never runs the authorized test command itself") {
        return Err(
            "repair-gap render still claims ripr never runs the verify command; the verify phase runs it when explicitly authorized"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn missing_required_command_row_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("inspect-change", |row| {
        let mut steps = row.steps.to_vec();
        if steps.is_empty() {
            return;
        }
        steps[0].command = "cmd:not-a-command";
        row.first_command = "cmd:not-a-command";
        row.steps = leaked_steps(steps);
    })?;
    expect_single_violation(&rows, "references missing command")
}

#[test]
fn duplicate_required_role_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("inspect-change", |row| {
        let mut steps = row.steps.to_vec();
        if steps.len() < 2 {
            return;
        }
        steps[1].command = steps[0].command;
        row.steps = leaked_steps(steps);
    })?;
    expect_single_violation(&rows, "repeats required command role")
}

#[test]
fn cyclic_workflow_edge_is_rejected() -> Result<(), String> {
    // Route the "handoff context collected" family (produced by
    // cmd:context) back to the first command; this closes
    // check -> explain -> context -> check.
    let rows = with_mutated_row("inspect-change", |row| {
        let mut families: Vec<WorkflowResultFamily> = row.result_families.to_vec();
        if families.len() < 3 {
            return;
        }
        families[2].next = WorkflowNext::Command("cmd:check");
        row.result_families = leaked_families(families);
    })?;
    expect_single_violation(&rows, "cycle")
}

#[test]
fn removing_a_workflow_edge_is_rejected() -> Result<(), String> {
    // Emptying the result families removes the typed next routes; the
    // families themselves are the workflow edges the catalog check owns.
    let rows = with_mutated_row("inspect-change", |row| {
        row.result_families = leaked_families(Vec::new());
    })?;
    let violations = workflow_catalog_violations(catalog(), metadata(), &rows);
    if violations
        .iter()
        .any(|violation| violation.contains("declares no result families"))
    {
        return Ok(());
    }
    Err(format!(
        "expected a missing-families violation, got {violations:?}"
    ))
}

#[test]
fn removing_one_result_family_is_rejected() -> Result<(), String> {
    // Removing a single family must not silently pass: its producing step
    // loses its declared outcome even though the remaining family edges
    // still connect the step chain.
    let rows = with_mutated_row("inspect-change", |row| {
        let mut families: Vec<WorkflowResultFamily> = row.result_families.to_vec();
        if families.len() < 2 {
            return;
        }
        families.remove(1); // "finding explained", produced by cmd:explain
        row.result_families = leaked_families(families);
    })?;
    expect_single_violation(&rows, "produces no result family")
}

#[test]
fn alias_collision_with_a_later_workflow_id_is_rejected() -> Result<(), String> {
    // An alias that equals the canonical id of a *later* row must still
    // collide; the first-match lookup would otherwise resolve the later
    // id to the earlier workflow.
    let rows = with_mutated_row("inspect-change", |row| {
        row.aliases = Box::leak(vec!["guided-adoption"].into_boxed_slice());
    })?;
    expect_single_violation(&rows, "collides with another identity")
}

#[test]
fn non_public_step_classification_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("inspect-change", |row| {
        let mut steps = row.steps.to_vec();
        if steps.is_empty() {
            return;
        }
        steps[0].command = "cmd:agent.start";
        row.steps = leaked_steps(steps);
    })?;
    let violations = workflow_catalog_violations(catalog(), metadata(), &rows);
    if violations
        .iter()
        .any(|violation| violation.contains("not a public/compatibility command"))
    {
        return Ok(());
    }
    Err(format!(
        "expected classification violation, got {violations:?}"
    ))
}

#[test]
fn advanced_alternative_must_be_advanced_class() -> Result<(), String> {
    let rows = with_mutated_row("repair-gap", |row| {
        row.advanced_alternatives = Box::leak(vec!["cmd:check"].into_boxed_slice());
    })?;
    expect_single_violation(&rows, "not an Advanced-class command")
}

#[test]
fn step_cost_contradicting_command_metadata_is_rejected() -> Result<(), String> {
    // Simulate the command-side change: the C2 row for cmd:check drops to
    // Small while the workflow still claims Analysis for that step.
    let mut command_rows: Vec<crate::cli::command_metadata::CommandMetadata> = metadata().to_vec();
    let Some(check) = command_rows.iter_mut().find(|row| row.id == "cmd:check") else {
        return Err("cmd:check metadata row missing".to_string());
    };
    check.cost = CommandCost::Small;
    let violations = workflow_catalog_violations(catalog(), &command_rows, WORKFLOWS);
    if violations
        .iter()
        .any(|violation| violation.contains("contradicts the command metadata"))
    {
        return Ok(());
    }
    Err(format!(
        "expected a contradictory-metadata violation, got {violations:?}"
    ))
}

#[test]
fn step_artifact_claim_not_in_command_metadata_is_rejected() -> Result<(), String> {
    let rows = with_mutated_row("inspect-change", |row| {
        let mut steps = row.steps.to_vec();
        if steps.is_empty() {
            return;
        }
        steps[0].writes = Box::leak(vec!["target/ripr/secret-report.json"].into_boxed_slice());
        row.steps = leaked_steps(steps);
    })?;
    expect_single_violation(&rows, "the command metadata does not declare")
}

#[test]
fn tag_promotion_requires_command_members() -> Result<(), String> {
    let rows = with_mutated_row("inspect-change", |row| {
        row.command_tag = "no-such-tag";
    })?;
    let violations = workflow_catalog_violations(catalog(), metadata(), &rows);
    if violations
        .iter()
        .any(|violation| violation.contains("is not in WORKFLOW_TAGS"))
    {
        return Ok(());
    }
    Err(format!(
        "expected an unknown-tag violation, got {violations:?}"
    ))
}

#[test]
fn repair_workflow_must_start_at_task_first_repair() -> Result<(), String> {
    let rows = with_mutated_row("repair-gap", |row| {
        let mut steps = row.steps.to_vec();
        if steps.is_empty() {
            return;
        }
        steps[0].command = "cmd:rerun";
        row.first_command = "cmd:rerun";
        row.steps = leaked_steps(steps);
    })?;
    expect_single_violation(&rows, "must use cmd:repair as its ordinary public route")
}

#[test]
fn workflow_accessor_exposes_the_governed_table() -> Result<(), String> {
    if workflow_catalog().len() == WORKFLOWS.len() && !workflow_catalog().is_empty() {
        return Ok(());
    }
    Err("workflow_catalog() does not expose the governed table".to_string())
}
