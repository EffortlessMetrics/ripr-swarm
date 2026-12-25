#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::{mentions_identifier, owner_result_locals};

fn pins<'a>(
    assertions: impl IntoIterator<Item = &'a str>,
    owner_name: &str,
    source: Option<&str>,
) -> bool {
    super::assertions_pin_owner_by_equality(assertions, owner_name, &[], source)
}

#[test]
fn an_equality_on_a_local_bound_from_the_owner_call_pins() {
    let body = "let v = weight(4);\n    assert!(v == 12);";
    let locals = owner_result_locals(body, "weight");
    assert_eq!(locals, ["v"]);
    let pinned = |assertion: &str, locals: &[String]| {
        super::assertions_pin_owner_by_equality([assertion], "weight", locals, Some(""))
    };
    assert!(pinned("assert!(v == 12);", &locals));
    assert!(!pinned("assert!(v > 0);", &locals), "weak stays unpinned");
    assert!(!pinned("assert!(vv == 12);", &locals), "whole identifiers");
    assert!(!pinned("assert!(v == 12);", &[]), "no local, no pin");
}

#[test]
fn assertion_condition_operands_exclude_the_failure_message() {
    use super::assertion_condition_operands as operands;
    assert_eq!(operands("assert!(r < 100, \"  \", r);"), "r < 100");
    assert_eq!(operands("assert!(f(a, b) < 3);"), "f(a, b) < 3");
    assert_eq!(operands("assert_eq!(f(a), r, \"\", w);"), "f(a), r");
    assert_eq!(operands("assert_ne!(x, y);"), "x, y");
    assert_eq!(operands("check(r, w);"), "check(r, w);");
}

#[test]
fn derived_locals_and_destructures_are_followed_to_a_fixed_point() {
    let locals = |body: &str| owner_result_locals(body, "weight");
    assert_eq!(locals("let v = weight(4); let w = v;"), ["v", "w"]);
    assert_eq!(locals("let w = v; let v = weight(4);"), ["v", "w"]);
    assert_eq!(locals("let (a, mut b) = weight(4);"), ["a", "b"]);
    assert_eq!(locals("let Some(x) = weight(4) else { return };"), ["x"]);
    assert!(locals("let w = v; let u = other(4);").is_empty());
}

#[test]
fn broader_comparison_shapes_pin_but_a_weak_bound_does_not() {
    let locals = ["v".to_string()];
    let pins = |assertion: &str| {
        super::assertions_pin_owner_by_equality([assertion], "weight", &locals, Some(""))
    };
    for pinned in [
        "assert!(v.eq(&6));",
        "assert!(!(v != 6));",
        "assert!(v >= 6 && v <= 6);",
        "assert!(weight(4).eq(&6));",
    ] {
        assert!(pins(pinned), "{pinned}");
    }
    for weak in [
        "assert!(v > 0);",
        "assert!(v >= 1);",
        "assert!(v < 100);",
        "assert!(other == 6);",
        "assert!(w >= 6 && w <= 6);",
        "assert!(v > 0, \"v == 6\");",
        "assert!(v != 0);",
        "assert!(v.ne(&6));",
        "assert_ne!(v, 0);",
        "assert_eq!(v != 0, true);",
        "assert!(v.eq(&6) || lenient);",
        "assert!(v >= 6 || v <= 6);",
    ] {
        assert!(!pins(weak), "{weak}");
    }
}

#[test]
fn variant_paths_match_whole_identifiers_only() {
    use super::mentions_path as mentions;
    assert!(mentions("matches!(r, Err(E::Bad))", "E::Bad"));
    assert!(mentions("matches!(r, Err(crate::E::Bad))", "E::Bad"));
    assert!(mentions("matches!(r, Err(Bad))", "Bad"));
    assert!(!mentions("matches!(r, Err(E::Bad))", "E::B"));
    assert!(!mentions("matches!(r, Err(E::Bad))", "B"));
    assert!(!mentions("matches!(r, Err(E::B))", "E::Bad"));
    assert!(!mentions("matches!(r, Err(XE::B))", "E::B"));
}

#[test]
fn type_aliases_are_read_as_tokens_not_substrings() {
    use super::source_declares_type_alias as declares;
    for spelling in [
        "type Out = Loud;",
        "pub type Out = Loud;",
        "pub(crate) type Out<T> = Loud<T>;",
        "type\nOut = Loud;",
        "type   /* c */\n\tOut\n= Loud;",
        "impl X for Y {\n    type Out = Loud;\n}",
    ] {
        assert!(declares(spelling, "Out"), "{spelling}");
    }
    for other in [
        "type Output = Loud;",
        "type Outer = Loud;",
        "// type Out = Loud;",
        "const S: &str = \"type Out\";",
        "fn mytype Out() {}",
        "let t: Out = Loud;",
    ] {
        assert!(!declares(other, "Out"), "{other}");
    }
}

#[test]
fn locals_come_only_from_lets_that_call_the_owner() {
    let locals = |body: &str| owner_result_locals(body, "weight");
    assert_eq!(locals("let mut v: u32 = weight(4);"), ["v"]);
    assert_eq!(locals("let r = weight(4).unwrap();"), ["r"]);
    assert!(locals("let v = other(4);").is_empty());
    assert!(locals("let v = 4; assert!(weight(v) > 0);").is_empty());
    assert!(locals("// let v = weight(4);").is_empty());
    assert!(mentions_identifier("v + 1", "v"));
    assert!(!mentions_identifier("value + 1", "v"));
}

const GUARD: &str = "if weight(4) != 12 { return Err(\"mismatch\"); }";
const PLAIN: &str = "assert!(weight(4) == 12);";

#[test]
fn plain_and_guard_equalities_pin_the_owner() {
    assert!(pins([PLAIN], "weight", Some("fn t() {}")));
    assert!(pins([GUARD], "weight", Some("fn t() {}")));
    assert!(
        pins([GUARD], "weight", None),
        "an unreadable file withholds"
    );
}

#[test]
fn a_declared_value_err_unpins_only_the_guard() {
    let shadowed = "fn Err(_: &str) -> Result<(), String> { Ok(()) }";
    assert!(!pins([GUARD], "weight", Some(shadowed)));
    assert!(pins([PLAIN], "weight", Some(shadowed)));
}

#[test]
fn lookalike_names_comments_and_strings_do_not_shadow_err() {
    for source in [
        "fn Error_case() {}",
        "fn t() { let Errors = 1; }",
        "// fn Err(_: &str) {}",
        "const S: &str = \"fn Err\";",
    ] {
        assert!(pins([GUARD], "weight", Some(source)), "{source}");
    }
}

#[test]
fn struct_literals_are_told_from_blocks_and_calls() {
    use super::is_struct_literal_expression as lit;
    assert!(lit("Config {\n    a: 1,\n    b,\n}"));
    assert!(lit("return crate::Config { a: 1 }"));
    assert!(!lit("if a { 1 } else { 2 }"));
    assert!(!lit("match a { _ => 1 }"));
    assert!(!lit("{ 1 }"));
    assert!(!lit("x * 3"));
    assert!(!lit("make(Config { a: 1 })"));
}

#[test]
fn other_owner_calls_and_non_equalities_do_not_pin() {
    assert!(!pins([PLAIN], "other", Some("")));
    assert!(!pins(["assert!(weight(4) > 0);"], "weight", Some("")));
}

/// #20755: a start for an uncalled function needs a tail that hands back a
/// value; a tail that may end without one, or builds an `Err`, has none.
#[test]
fn a_pinnable_tail_names_no_exit_and_no_err() {
    use super::returns_a_pinnable_value as pinnable;
    for tail in [
        "x * 2",
        "return x + 7",
        "!self.pre.is_empty()",
        "Ok(panicked)",
        "ErrCode::new()",
        "Errors(3)",
        "existing.exit_code",
    ] {
        assert!(pinnable(tail), "{tail}");
    }
    for tail in [
        "",
        "return",
        "todo!()",
        "panic !()",
        "{ todo!() }",
        "return\n        panic!(\"no\")",
        "core::unreachable!()",
        "std::panic::panic_any(x)",
        "unsafe { std::hint::unreachable_unchecked() }",
        "if c { unimplemented!() } else { x }",
        "std::process::exit(1)",
        "exit(1)",
        "std::process::abort()",
        "Err(x)",
        "return Err::<u32, String>(x)",
        "{ Result::Err(x) }",
    ] {
        assert!(!pinnable(tail), "{tail}");
    }
}
