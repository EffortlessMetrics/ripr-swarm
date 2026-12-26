#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{atom_is_relational_or_equality_comparison, changed_comparison_atom};

#[test]
fn truthiness_conjunct_changes_are_out_of_scope() -> Result<(), String> {
    if atom_is_relational_or_equality_comparison("self.port")
        || atom_is_relational_or_equality_comparison("self.port is not None")
    {
        return Err("truthiness edits must not enter the compound boundary gate".to_string());
    }
    if !atom_is_relational_or_equality_comparison("self.minor == self.patch == 0") {
        return Err("chained equalities must remain in scope".to_string());
    }
    Ok(())
}

#[test]
fn parameter_only_or_branch_is_not_a_receiver_atom_gate() -> Result<(), String> {
    let pair = changed_comparison_atom(
        "        if token == \"\" or (token == \"rc\" and self.minor == self.patch == 0):",
        "        if token != \"\" or (token == \"rc\" and self.minor == self.patch == 0):",
    )
    .ok_or_else(|| "fixture must identify one changed atom".to_string())?;
    assert_eq!(pair.0, "token == \"\"");
    assert_eq!(pair.1, "token != \"\"");
    Ok(())
}

#[test]
fn or_then_and_branch_locates_receiver_atom() -> Result<(), String> {
    let pair = changed_comparison_atom(
        "        if token == \"\" or (token == \"rc\" and self.minor == self.patch == 0):",
        "        if token == \"\" or (token == \"rc\" and self.minor == self.patch >= 0):",
    )
    .ok_or_else(|| "fixture must identify one changed atom".to_string())?;
    assert_eq!(pair.0, "self.minor == self.patch == 0");
    assert_eq!(pair.1, "self.minor == self.patch >= 0");
    Ok(())
}
