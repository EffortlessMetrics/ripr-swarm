#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

/// How many assertions of a test with this body can still run.
fn admitted(body: &str) -> usize {
    let source = format!("#[test]\nfn t() {{\n{body}\n}}\n");
    let pins = owner_pin_assertions(&source, TRUSTED_MACRO_NAMES);
    assert!(pins.parsed, "{source}");
    pins.functions
        .values()
        .flat_map(|function| function.assertions.values())
        .filter(|assertion| assertion.is_ok())
        .count()
}

/// Reading a nested block twice, once for whether it ends the run and once
/// for where, would double the work at each of these levels.
#[test]
fn an_exit_under_many_blocks_is_read_once_per_level() {
    let nested = |inner: &str| format!("{}{inner}{}", "{\n".repeat(60), "}\n".repeat(60));
    let after = "assert_eq!(f(1), 1);";
    assert_eq!(
        admitted(&format!("{}{after}", nested("std::process::exit(0);\n"))),
        0
    );
    assert_eq!(admitted(&format!("{}{after}", nested("g();\n"))), 1);
}

/// A block that is its own control context still ends the run through an
/// operand that always runs, and a pin before the exit still counts.
#[test]
fn only_what_follows_the_exit_is_dropped() {
    let after = "assert_eq!(f(1), 1);\n";
    for (body, expected) in [
        (format!("{after}{{ std::process::exit(0); }}"), 1),
        (format!("{{ {after}std::process::exit(0); }}"), 1),
        (format!("let x = {{ std::process::exit(0) }};\n{after}"), 0),
        (format!("unsafe {{ std::process::exit(0) }};\n{after}"), 0),
        (format!("(1, std::process::exit(0));\n{after}"), 0),
        (
            format!("let g = async {{ std::process::exit(0) }};\n{after}"),
            1,
        ),
    ] {
        assert_eq!(admitted(&body), expected, "{body}");
    }
}
