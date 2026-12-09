#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::mut_parameter_unwritten_at;

/// serde's `format_u8` shape: the write sits in an earlier arm.
const CHAIN: &str = "fn f(mut n: u8) -> usize {\n    if n >= 100 {\n        n /= 100;\n        3\n    } else if n >= 10 {\n        2\n    } else {\n        1\n    }\n}\n";

fn at(source: &str, needle: &str) -> bool {
    let line = source
        .lines()
        .position(|line| line.contains(needle))
        .unwrap_or(usize::MAX);
    mut_parameter_unwritten_at(source, "n", line)
}

#[test]
fn a_write_in_an_earlier_arm_does_not_reach_a_later_condition() {
    assert!(at(CHAIN, "else if n >= 10"));
    // The first condition runs before any write.
    assert!(at(CHAIN, "if n >= 100"));
}

#[test]
fn a_parameter_never_written_is_stable_anywhere() {
    let plain =
        "fn f(mut n: u8) -> u8 {\n    let m = n.min(3);\n    if n > 9 { 1 } else { m }\n}\n";
    assert!(at(plain, "if n > 9"));
    // A read-only method with a prefix (`checked_`) is not a write.
    let checked = "fn f(mut n: u8) -> bool {\n    let _ = n.checked_add(1);\n    if n > 9 { true } else { false }\n}\n";
    assert!(at(checked, "if n > 9"));
}

#[test]
fn a_write_that_can_run_before_the_condition_refuses() {
    for source in [
        "fn f(mut n: u8) -> u8 {\n    n -= 1;\n    if n > 9 { 1 } else { 0 }\n}\n",
        "fn f(mut n: u8) -> u8 {\n    n = n / 2;\n    if n > 9 { 1 } else { 0 }\n}\n",
        "fn f(mut n: u8, x: bool) -> u8 {\n    if x { n = 0; }\n    if n > 9 { 1 } else { 0 }\n}\n",
        "fn f(mut n: u8) -> u8 {\n    if { n += 1; true } && n > 9 { 1 } else { 0 }\n}\n",
        "fn f(mut n: u8) -> u8 {\n    bump(&mut n);\n    if n > 9 { 1 } else { 0 }\n}\n",
    ] {
        assert!(!at(source, "n > 9"), "{source}");
    }
}

#[test]
fn a_write_in_a_later_arm_or_an_unrelated_chain_refuses() {
    // The write is in the arm after the condition's own chain position
    // but before it textually: a different chain.
    let other_chain = "fn f(mut n: u8, x: u8) -> u8 {\n    if x > 1 {\n        n = 0;\n    } else if x > 0 {\n        n = 1;\n    }\n    if n > 9 { 1 } else { 0 }\n}\n";
    assert!(!at(other_chain, "if n > 9"));
    // An `else` block write before a later condition in the same chain
    // does not exist; a write in the arm *of* the condition is after it.
    let own_arm = "fn f(mut n: u8) -> u8 {\n    if n > 9 {\n        n = 0;\n        1\n    } else {\n        0\n    }\n}\n";
    assert!(at(own_arm, "if n > 9"));
}

#[test]
fn loops_closures_methods_and_macros_refuse() {
    for source in [
        "fn f(mut n: u8) -> u8 {\n    for _ in 0..2 { n += 1; }\n    if n > 9 { 1 } else { 0 }\n}\n",
        "fn f(mut n: u8) -> u8 {\n    let mut g = || n += 1;\n    g();\n    if n > 9 { 1 } else { 0 }\n}\n",
        "fn f(mut n: u8) -> u8 {\n    n.add_assign(1);\n    if n > 9 { 1 } else { 0 }\n}\n",
        "fn f(mut n: u8) -> u8 {\n    set!(n = 4);\n    if n > 9 { 1 } else { 0 }\n}\n",
        "fn f(mut n: u8) -> u8 {\n    reset!(n);\n    if n > 9 { 1 } else { 0 }\n}\n",
        "trait Z { fn to_zero(&mut self); }\nfn f(mut n: u8) -> u8 {\n    n.to_zero();\n    if n > 9 { 1 } else { 0 }\n}\n",
        "fn f(mut n: String) -> usize {\n    if n.len() > 9 { 1 } else { 0 }\n}\n",
        "fn f(mut n: u8) -> u8 {\n    let n = n / 2;\n    if n > 9 { 1 } else { 0 }\n}\n",
    ] {
        assert!(!at(source, "n > 9"), "{source}");
    }
}

#[test]
fn only_a_declared_mut_parameter_qualifies() {
    let not_mut = "fn f(n: u8) -> u8 {\n    if n > 9 { 1 } else { 0 }\n}\n";
    assert!(!at(not_mut, "n > 9"));
    // The condition line must be exactly one `if` condition.
    let none = "fn f(mut n: u8) -> bool {\n    n -= 1;\n    n > 9\n}\n";
    assert!(!at(none, "n > 9"));
}
