//! #19520: a large valid document passes the exact validator, and a malformed
//! row near its end is still named, instead of both stopping at the fixed
//! evaluation budget.

use super::{
    MAX_INPUT_NODES, MAX_SCHEMA_STEPS, SCHEMA_STEPS_PER_INPUT_NODE, read_exact_json, read_json,
    schema_steps_for_input, validate_exact_value_against_schema,
};
use serde_json::Value;

const SEAMS: usize = 2_000;

/// The committed `repo-seams` capture with its rows repeated to `SEAMS` rows,
/// each with its own `seam_id`, as a workspace of that size would report.
fn large_inventory() -> Result<Value, String> {
    let root = crate::repo_root()?;
    let mut document =
        read_json(root.join("tests/fixtures/verification/ripr/repo-seams.valid.json"))?;
    let rows = document["seams"]
        .as_array()
        .filter(|rows| !rows.is_empty())
        .cloned()
        .ok_or("the repo-seams capture has no seams to repeat; restore its seams array")?;
    let seams: Vec<Value> = (0..SEAMS)
        .map(|index| {
            let mut row = rows[index % rows.len()].clone();
            row["seam_id"] = Value::String(format!("{index:016x}"));
            row
        })
        .collect();
    document["seams"] = Value::Array(seams);
    Ok(document)
}

fn violations_of(document: &Value) -> Result<Vec<String>, String> {
    let root = crate::repo_root()?;
    let schema = read_exact_json(root.join("schemas/ripr/repo-seams.schema.json"))?;
    let text = serde_json::to_string(document).map_err(|error| error.to_string())?;
    let value = crate::exact_schema_json::parse(text.as_bytes())?;
    let mut violations = Vec::new();
    validate_exact_value_against_schema(
        &value,
        &schema,
        &schema,
        "inventory".into(),
        &mut violations,
    );
    Ok(violations)
}

#[test]
fn a_two_thousand_seam_inventory_passes_the_published_schema() -> Result<(), String> {
    let document = large_inventory()?;
    assert_eq!(violations_of(&document)?, Vec::<String>::new());
    Ok(())
}

#[test]
fn a_malformed_row_near_the_end_of_a_large_inventory_is_named() -> Result<(), String> {
    let mut document = large_inventory()?;
    let last = SEAMS - 2;
    let row = document["seams"][last]
        .as_object_mut()
        .ok_or("the repeated seam row is not an object")?;
    row.remove("kind");
    let violations = violations_of(&document)?;
    assert!(
        violations.iter().any(|violation| violation
            .starts_with(&format!("inventory.seams[{last}]"))
            && violation.contains("kind")),
        "{violations:?}"
    );
    assert!(
        !violations
            .iter()
            .any(|violation| violation.contains("resource limit")),
        "{violations:?}"
    );
    Ok(())
}

#[test]
fn the_budget_keeps_its_floor_and_grows_only_with_the_input() {
    assert_eq!(schema_steps_for_input(0), MAX_SCHEMA_STEPS);
    assert_eq!(schema_steps_for_input(100), MAX_SCHEMA_STEPS);
    assert_eq!(
        schema_steps_for_input(MAX_INPUT_NODES),
        MAX_INPUT_NODES * SCHEMA_STEPS_PER_INPUT_NODE
    );
}
