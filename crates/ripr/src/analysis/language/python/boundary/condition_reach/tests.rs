#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::{ATOM_READS, GUARD_READS};
use crate::analysis::language::python::reexport_tests::analyze_one_line;

/// `arms` earlier returns before the changed `n > 5`, asked by three calls.
fn reads(label: &str, arms: usize) -> Result<(usize, usize), String> {
    let mut owner = String::from("def f(n, k):\n");
    for index in 0..arms {
        let keyword = if index == 0 { "if" } else { "elif" };
        owner.push_str(&format!(
            "    {keyword} k == {index}:\n        return {index}\n"
        ));
    }
    let changed = owner.lines().count() + 1;
    owner.push_str("    if n >= 5:\n        return \"big\"\n    return \"s\"\n");
    let test = "from size import f\n\n\
                def test_a():\n    assert f(5, -1) == \"big\"\n\n\
                def test_b():\n    assert f(5, -2) == \"big\"\n\n\
                def test_c():\n    assert f(5, -3) == \"big\"\n";
    ATOM_READS.with(|count| count.set(0));
    GUARD_READS.with(|count| count.set(0));
    analyze_one_line(
        label,
        &[("size.py", owner.as_str()), ("tests/test_size.py", test)],
        "size.py",
        changed,
    )?;
    Ok((
        ATOM_READS.with(std::cell::Cell::get),
        GUARD_READS.with(std::cell::Cell::get),
    ))
}

#[test]
fn earlier_conditions_are_read_once_each_without_rescanning_the_owner() -> Result<(), String> {
    let (small, small_guard) = reads("condition_reach_small", 20)?;
    let (large, large_guard) = reads("condition_reach_large", 40)?;
    assert_eq!((small_guard, large_guard), (0, 0), "guard reader calls");
    assert!(small >= 20, "the arms were not read: {small}");
    assert!(
        large <= small * 2,
        "atom reads grew faster than the arms: {small} then {large}"
    );
    Ok(())
}
