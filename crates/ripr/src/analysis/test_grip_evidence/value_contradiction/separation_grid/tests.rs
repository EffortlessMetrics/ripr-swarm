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
    let grid = separation_grid(2, &current, &baseline, None);
    assert_eq!(grid[..8], small);
    assert_eq!(grid[8..], [50, 51, -1, 49]);
    // One parameter keeps the wider fixed values.
    assert_eq!(
        separation_grid(1, &current, &baseline, None)[8..],
        [16, 31, 64, 100, 255, 1000, 4096, 65536, 50, 51, -1, 49]
    );

    let many = owner(
        "a > 20 && n > 30 && a < 40 && n < 50 && a != 60 && n != 70 && a != 80 && n != 90 && a != 99",
    )?;
    let grid = separation_grid(2, &many, &many, None);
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
        separation_grid(4, &current, &baseline, None),
        [0, 1, 50, 2, 51, 3, -1, 49]
    );
    assert!(versions_differ_on_small_inputs(&current, &baseline));
    assert!(!versions_differ_on_small_inputs(
        &current,
        &owner("n > 50 && c > 0 && a > b")?
    ));
    let many = owner("a > 20 && b > 30 && c < 40 && n < 50 && a != 60 && n != 70 && b != 80")?;
    assert_eq!(
        separation_grid(4, &many, &many, None),
        [0, 1, 20, 30, 40, 50, 60, 70]
    );
    Ok(())
}

/// `c == '\u{10FFFF}'` holds for no `char` above it, and no `char` stands
/// between `'\u{D7FF}'` and `'\u{E000}'`.
#[test]
fn no_difference_is_found_at_a_number_that_is_no_char() -> Result<(), String> {
    for (after, before, differ) in [
        ("n > 1114111", "n > 1114111 && n < 0", false),
        ("n > 55295", "n >= 57344", false),
        ("n > 55294", "n >= 57344", true),
        ("n > 1114110", "n > 1114111", true),
    ] {
        assert_eq!(
            versions_differ_on_small_inputs(&owner(after)?, &owner(before)?),
            differ,
            "{before} -> {after}"
        );
    }
    Ok(())
}
