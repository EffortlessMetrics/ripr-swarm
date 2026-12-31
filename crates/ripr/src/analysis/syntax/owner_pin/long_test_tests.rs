#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

fn admitted(source: &str) -> usize {
    let pins = owner_pin_assertions(source, TRUSTED_MACRO_NAMES);
    assert!(pins.parsed, "{source}");
    pins.functions
        .values()
        .flat_map(|function| function.assertions.values())
        .filter(|assertion| assertion.is_ok())
        .count()
}

/// Whether a closure's body runs to its end is a property of the body.
/// Reading it per assertion cost the product of the two.
#[test]
fn a_closure_body_is_read_once_for_all_its_assertions() {
    let rows: String = (0..40)
        .map(|index| format!("assert_eq!(f({index}), {index});\n"))
        .collect();
    let source = format!("#[test]\nfn t() {{\n[1, 2].iter().for_each(|x| {{\n{rows}}});\n}}\n");
    BODY_END_SCANS.with(|count| count.set(0));
    assert_eq!(admitted(&source), 40);
    let once = BODY_END_SCANS.with(std::cell::Cell::get);
    assert_eq!(once, 1);
}

/// The kept answer belongs to one body: the next closure is read afresh.
#[test]
fn a_kept_answer_is_not_used_for_another_body() {
    let test = |name: &str, body: &str| {
        format!("#[test]\nfn {name}() {{\n[1, 2].iter().for_each(|x| {{ {body} }});\n}}\n")
    };
    let runs = "assert_eq!(f(1), 1);";
    let leaves = "if *x > 1 { return; } assert_eq!(f(1), 1);";
    let source = [test("a", runs), test("b", leaves), test("c", runs)].concat();
    assert_eq!(admitted(&source), 2);
}

/// A helper handed to a wrapper ends the test only where the call is built.
#[test]
fn a_disabled_exit_through_a_wrapper_still_ends_nothing() {
    let source = |attribute: &str| {
        format!(
            "fn halt() {{ std::process::exit(0) }}\nfn run(p: fn()) {{ p() }}\n#[test]\nfn t() {{\n{attribute}\nrun(halt);\nassert_eq!(f(1), 1);\n}}\n"
        )
    };
    assert_eq!(admitted(&source("")), 0);
    assert_eq!(admitted(&source("#[cfg(any())]")), 1);
}
