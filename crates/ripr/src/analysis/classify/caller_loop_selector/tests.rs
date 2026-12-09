#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::caller_loop_selector"))]
use super::*;

const CONSTS: &str = "const MAX_BYTES: usize = 4;\n";

#[test]
fn integer_literals_read_decimal_hex_separators_and_suffixes() {
    assert_eq!(int_literal("2"), Some(2));
    assert_eq!(int_literal(" 0x07FF "), Some(0x07FF));
    assert_eq!(int_literal("0x0010_FFFF"), Some(0x0010_FFFF));
    assert_eq!(int_literal("4usize"), Some(4));
    assert_eq!(int_literal("n"), None);
    assert_eq!(int_literal("4.0"), None);
}

#[test]
fn an_arm_selector_is_one_integer_literal() {
    assert_eq!(arm_selector("        2 => 0x07FF,"), Some(2));
    assert_eq!(arm_selector("        1 | 2 => 0,"), None);
    assert_eq!(arm_selector("        1..=2 => 0,"), None);
    assert_eq!(arm_selector("        n if n > 2 => 0,"), None);
    assert_eq!(arm_selector("        _ => unreachable!(),"), None);
}

#[test]
fn the_selector_param_is_the_one_matched_name() {
    let code = "fn m(n: usize) -> u32 { match n { 1 => 1, _ => 0 } }";
    assert!(selector_param(code, "m"));
    let two = "fn m(n: usize, k: u8) -> u32 { match n { 1 => 1, _ => 0 } }";
    assert!(!selector_param(two, "m"));
    let other = "fn m(n: usize) -> u32 { match other { 1 => 1, _ => 0 } }";
    assert!(!selector_param(other, "m"));
}

fn domain_of(code: &str) -> Option<(u64, u64)> {
    match caller_loop(code, "m", CONSTS, 1) {
        CallerLoop::Domain(domain) => Some((domain.start, domain.end)),
        _ => None,
    }
}

#[test]
fn a_const_and_literal_range_is_enumerated() {
    let body = "{ for i in 1..MAX_BYTES { let x = m(i); use_it(x); } }";
    assert_eq!(domain_of(body), Some((1, 4)));
    let inclusive = "{ for i in 1..=3 { let x = m(i); } }";
    assert_eq!(domain_of(inclusive), Some((1, 4)));
}

#[test]
fn the_domain_bound_is_exact() {
    let at_bound = format!("{{ for i in 0..{MAX_DOMAIN} {{ let x = m(i); }} }}");
    assert_eq!(domain_of(&at_bound), Some((0, MAX_DOMAIN)));
    let over = format!("{{ for i in 0..{} {{ let x = m(i); }} }}", MAX_DOMAIN + 1);
    assert_eq!(domain_of(&over), None);
}

#[test]
fn unreadable_loops_are_refused() {
    // Unresolved bound, empty range, a call behind an exit, a rebound
    // variable, an expression argument, and a conditional call.
    for body in [
        "{ for i in 1..LIMIT { let x = m(i); } }",
        "{ for i in 3..3 { let x = m(i); } }",
        "{ for i in 1..4 { if skip() { continue; } let x = m(i); } }",
        "{ for i in 1..4 { let i = 2; let x = m(i); } }",
        "{ for i in 1..4 { let x = m(i + 1); } }",
        "{ for i in 1..4 { if ok() { let x = m(i); } } }",
        "{ for i in 1..4 { let x = m(i); let y = m(i); } }",
    ] {
        assert!(
            matches!(caller_loop(body, "m", CONSTS, 1), CallerLoop::Refused),
            "{body}"
        );
    }
    assert!(matches!(
        caller_loop("{ let x = m(2); }", "m", CONSTS, 1),
        CallerLoop::NotLooped
    ));
}

#[test]
fn only_free_calls_of_the_whole_name_count() {
    assert!(calls_name("let x = m(i);", "m"));
    for text in ["foo_m(i)", "self.m(i)", "x::m(i)", "m (i)", "let m = 1;"] {
        assert!(!calls_name(text, "m"), "{text}");
    }
}

#[test]
fn a_line_with_two_arms_is_not_one_selector() {
    assert_eq!(arm_selector("1 => a, 2 => b,"), None);
}

#[test]
fn a_second_match_in_the_owner_is_refused() {
    let code = "fn m(n: usize) -> u32 { match n { 1 => 1, _ => 0 } match kind { 2 => 2, _ => 0 } }";
    assert!(!selector_param(code, "m"));
}

#[test]
fn a_named_bound_the_caller_rebinds_is_refused() {
    for body in [
        "{ let MAX_BYTES = 2; for i in 1..MAX_BYTES { let x = m(i); } }",
        "{ let mut MAX_BYTES = 2; for i in 1..MAX_BYTES { let x = m(i); } }",
    ] {
        assert!(matches!(
            caller_loop(body, "m", CONSTS, 1),
            CallerLoop::Refused
        ));
    }
    // Plain uses of the const elsewhere in the caller are not bindings.
    let used = "{ for i in 1..MAX_BYTES { let x = m(i); } let a = [0; MAX_BYTES]; }";
    assert_eq!(domain_of(used), Some((1, 4)));
}

#[test]
fn a_second_const_definition_is_ambiguous() {
    let source = "const MAX_BYTES: usize = 4;\nmod other { const MAX_BYTES: usize = 9; }\n";
    assert_eq!(bound("MAX_BYTES", source), None);
    assert_eq!(bound("MAX_BYTES", CONSTS), Some(4));
}

#[test]
fn only_a_direct_collect_compared_whole_is_a_consumer() {
    let imp: &str = "impl Seq { fn new(a: u32, b: u32) -> Self { Seq } }\nimpl Other { fn new(a: u32) -> Vec<u32> { vec![] } }";
    let good = "let seqs = Seq::new(1, 2).collect::<Vec<_>>(); assert_eq!(seqs, vec![1]);";
    assert!(collects_and_compares(good, "Seq", imp));
    let plain = "let seqs = Seq::new(1, 2).collect(); assert_eq!(vec![1], seqs);";
    assert!(collects_and_compares(plain, "Seq", imp));
    // An earlier unrelated constructor call does not hide the later one.
    let earlier = "let first = Seq::new(1, 2).next(); let seqs = Seq::new(1, 2).collect(); assert_eq!(seqs, vec![1]);";
    assert!(collects_and_compares(earlier, "Seq", imp));
    for bad in [
        "let seqs = Seq::new(1, 2).collect::<Vec<_>>(); assert_eq!(seqs, seqs);",
        "let seqs = Seq::new(1, 2).collect::<Vec<_>>(); assert_ne!(seqs, vec![]);",
        "let seqs = Seq::new(1, 2).take(1).collect::<Vec<_>>(); assert_eq!(seqs, vec![1]);",
        "let seqs = Seq::new(1, 2).map(f).collect::<Vec<_>>(); assert_eq!(seqs, vec![1]);",
        "let seqs = Seq::new(1, 2).collect::<Vec<_>>(); assert_eq!(seqs.len(), 1);",
        "let mut seqs = Seq::new(1, 2).collect::<Vec<_>>(); seqs.pop(); assert_eq!(seqs, vec![1]);",
        "let seqs = Seq::new(1, 2).collect::<Vec<_>>();",
        "let seqs = Other::new(1, 2).collect::<Vec<_>>(); assert_eq!(seqs, vec![1]);",
        "let seqs = Seq::new(1, 2).next(); assert_eq!(seqs, Some(1));",
    ] {
        assert!(!collects_and_compares(bad, "Seq", imp), "{bad}");
    }
    // A constructor that returns another type is not the iterator.
    let other =
        "impl Seq { fn new(a: u32, b: u32) -> std::iter::Empty<u32> { std::iter::empty() } }";
    assert!(!collects_and_compares(good, "Seq", other));
    // Two definitions of the constructor are ambiguous.
    let twice = "impl Seq { fn new() -> Self { Seq } fn new() -> Self { Seq } }";
    assert!(!collects_and_compares(good, "Seq", twice));
}
