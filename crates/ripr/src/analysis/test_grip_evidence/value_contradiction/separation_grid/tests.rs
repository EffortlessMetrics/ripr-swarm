use super::separation_grid;
use crate::analysis::test_grip_evidence::value_contradiction::{
    owner_fold::OwnerFold, versions_differ_on_small_inputs,
};

fn owner(condition: &str) -> Result<OwnerFold, String> {
    OwnerFold::read(&format!(
        "fn f(a: i32, n: i32) -> i32 {{ if {condition} {{ 1 }} else {{ 2 }} }}"
    ))
    .ok_or_else(|| format!("reads: {condition}"))
}

#[test]
fn a_difference_at_a_spelled_value_or_beside_it_is_found() -> Result<(), String> {
    for (after, before) in [
        ("a > 0 && n > 50", "a > 0 && n >= 50"),
        ("a == 97 && n > 5", "a == 97 && n >= 5"),
        ("a > 0 && n > -50", "a > 0 && n >= -50"),
        // Only the older version spells the value at which they differ.
        ("a > 0 && n > 40", "a > 0 && n > 41"),
        // The operand is one below, and one above, the value.
        ("a > 0 && n + 1 > 50", "a > 0 && n + 1 >= 50"),
        ("a > 0 && n - 1 > 50", "a > 0 && n - 1 >= 50"),
    ] {
        assert!(
            versions_differ_on_small_inputs(&owner(after)?, &owner(before)?),
            "{before} -> {after}"
        );
    }
    // An equivalent rewrite still has no such call.
    assert!(!versions_differ_on_small_inputs(
        &owner("a > 0 && n > 50")?,
        &owner("n > 50 && a > 0")?
    ));
    Ok(())
}

#[test]
fn spelled_values_come_before_their_neighbours_up_to_a_limit() -> Result<(), String> {
    let current = owner("a > 0 && n > 50")?;
    let baseline = owner("a > 0 && n >= 50")?;
    let small = [0, 1, 2, 3, 5, 6, 7, 10];
    let grid = separation_grid(2, current.text(), baseline.text());
    assert_eq!(grid[..8], small);
    assert_eq!(grid[8..], [50, 51, -1, 49]);
    // One parameter keeps the wider fixed values.
    assert_eq!(
        separation_grid(1, current.text(), baseline.text())[8..],
        [16, 31, 64, 100, 255, 1000, 4096, 65536, 50, 51, -1, 49]
    );

    let many = owner(
        "a > 20 && n > 30 && a < 40 && n < 50 && a != 60 && n != 70 && a != 80 && n != 90 && a != 99",
    )?;
    let grid = separation_grid(2, many.text(), many.text());
    assert_eq!(grid[8..], [20, 30, 40, 50, 60, 70, 80, 90]);
    Ok(())
}

#[test]
fn four_parameters_take_the_values_that_the_versions_spell() -> Result<(), String> {
    let owner = |condition: &str| {
        OwnerFold::read(&format!(
            "fn f(a: i32, b: i32, c: i32, n: i32) -> i32 {{ if {condition} {{ 1 }} else {{ 2 }} }}"
        ))
        .ok_or_else(|| format!("reads: {condition}"))
    };
    let current = owner("a > b && c > 0 && n > 50")?;
    let baseline = owner("a > b && c > 0 && n >= 50")?;
    assert_eq!(
        separation_grid(4, current.text(), baseline.text()),
        [0, 1, 50, 2, 51, 3, -1, 49]
    );
    assert!(versions_differ_on_small_inputs(&current, &baseline));
    assert!(!versions_differ_on_small_inputs(
        &current,
        &owner("n > 50 && c > 0 && a > b")?
    ));
    let many = owner("a > 20 && b > 30 && c < 40 && n < 50 && a != 60 && n != 70 && b != 80")?;
    assert_eq!(
        separation_grid(4, many.text(), many.text()),
        [0, 1, 20, 30, 40, 50, 60, 70]
    );
    Ok(())
}

#[test]
fn a_body_with_statements_spells_its_values_too() -> Result<(), String> {
    let version = |limit: &str| {
        OwnerFold::read(&format!(
            "fn f(a: i32, n: i32) -> i32 {{ let total = a + n; if total > {limit} {{ 50 }} else {{ total }} }}"
        ))
        .ok_or("reads the owner")
    };
    assert!(versions_differ_on_small_inputs(
        &version("50")?,
        &version("51")?
    ));
    Ok(())
}
