//! Baseline afce6c572514da6ecc98a8aa729cd3f6d1ab9f15, Linux, default features.
//! Each entry maps old binary `ripr::<module>`, test `<name>`, to
//! `ripr::predicate_assertion_strength`, test `<module>::<name>`. All were enabled.

use std::process::Command;

const ORIGINAL_CASES: &[&str] = &[
    "bool_local_equality_strength::a_compared_bool_local_is_only_as_strong_as_its_initializer",
    "matches_bool_equality_strength::a_matches_compared_with_true_is_only_as_strong_as_its_pattern",
    "matches_or_pattern_strength::an_or_pattern_of_values_reads_like_a_disjunction_not_an_exact_pin",
];

fn native_cases(ignored_only: bool) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args(["--list", "--format=terse"]);
    if ignored_only {
        command.arg("--ignored");
    }
    let output = command.output()?;
    assert!(
        output.status.success(),
        "libtest listing failed: {} (stdout_bytes={}, stderr_bytes={})",
        output.status,
        output.stdout.len(),
        output.stderr.len()
    );
    let listing = String::from_utf8(output.stdout)?;
    let mut cases = Vec::new();
    for line in listing.lines() {
        let name = line
            .strip_suffix(": test")
            .ok_or_else(|| format!("unexpected libtest entry: {line}"))?;
        cases.push(name.to_owned());
    }
    cases.sort_unstable();
    Ok(cases)
}

#[test]
fn native_inventory_matches_baseline() -> Result<(), Box<dyn std::error::Error>> {
    let mut expected = ORIGINAL_CASES.to_vec();
    expected.push("inventory::native_inventory_matches_baseline");
    // Added after the baseline (#21376).
    expected.push(
        "whole_struct_equality_match::a_second_assertion_keeps_the_credit_of_a_whole_struct_boundary_test",
    );
    expected.push(
        "whole_struct_equality_match::whole_struct_assertions_that_pass_on_both_versions_are_not_credited",
    );
    expected.sort_unstable();
    assert_eq!(native_cases(false)?, expected);
    assert_eq!(native_cases(true)?, Vec::<String>::new());
    Ok(())
}
