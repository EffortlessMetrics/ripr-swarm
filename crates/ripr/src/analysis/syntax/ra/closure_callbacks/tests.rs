#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;
use std::error::Error;

fn positions(test: &str, helper: &str) -> Result<BTreeSet<usize>, String> {
    closure_argument_positions(test, helper).ok_or_else(|| format!("premise: parses: {test}"))
}

fn invoked(helper: &str) -> Result<Vec<(usize, String)>, String> {
    Ok(invoked_callback_params(helper)
        .ok_or_else(|| format!("premise: parses and is a free fn: {helper}"))?
        .into_iter()
        .map(|param| (param.position, param.name))
        .collect())
}

fn run_positions(helper: &str) -> Result<Vec<usize>, String> {
    Ok(unconditionally_invoked_param_positions(helper)
        .ok_or_else(|| format!("premise: parses and is a sync free fn: {helper}"))?
        .into_iter()
        .collect())
}

#[test]
fn unconditional_invocation_admits_only_calls_every_call_of_the_helper_runs() -> Result<(), String>
{
    for (shape, helper, want) in [
        ("statement", "fn h(f: fn()) { f(); }", vec![0]),
        ("tail", "fn h(f: fn() -> u8) -> u8 { f() }", vec![0]),
        (
            "let",
            "fn h(f: fn() -> u8) { let got = f(); drop(got); }",
            vec![0],
        ),
        (
            "assert_eq operand",
            "fn h(f: fn(u8) -> u8, w: u8) { assert_eq!(f(1), w); }",
            vec![0],
        ),
        (
            "assert operand compared",
            "fn h(w: u8, f: fn(u8) -> u8) { assert!(f(1) == w); }",
            vec![1],
        ),
        (
            "argument of another call",
            "fn h(f: fn() -> u8) { drop(f()); }",
            vec![0],
        ),
        (
            "left side of a short circuit",
            "fn h(f: fn() -> bool, g: bool) { assert!(f() && g); }",
            vec![0],
        ),
        (
            "nested field read",
            "fn h(f: fn() -> (u8, u8)) { assert_eq!(f().0, 1); }",
            vec![0],
        ),
        (
            "right side of a short circuit",
            "fn h(f: fn() -> bool, g: bool) { assert!(g && f()); }",
            vec![],
        ),
        (
            "message argument is not an operand",
            "fn h(f: fn() -> u8) { assert!(true, \"{}\", f()); }",
            vec![],
        ),
        ("branch", "fn h(f: fn(), g: bool) { if g { f(); } }", vec![]),
        (
            "match arm",
            "fn h(f: fn(), g: bool) { match g { true => f(), false => {} } }",
            vec![],
        ),
        ("loop", "fn h(f: fn()) { for _ in 0..0 { f(); } }", vec![]),
        (
            "closure body",
            "fn h(f: fn() -> u8) { let _c = || f(); }",
            vec![],
        ),
        (
            "async block",
            "fn h(f: fn() -> u8) { let _c = async { f() }; }",
            vec![],
        ),
        (
            "nested fn",
            "fn h(f: fn() -> u8) { fn inner(f: fn() -> u8) -> u8 { f() } }",
            vec![],
        ),
        (
            "after an early return",
            "fn h(f: fn(), g: bool) { if g { return; } f(); }",
            vec![],
        ),
        (
            "after a try",
            "fn h(f: fn(), g: Result<u8, u8>) -> Result<(), u8> { g?; f(); Ok(()) }",
            vec![],
        ),
        (
            "shadowing let",
            "fn h(f: fn() -> u8) { let f = || 1u8; f(); }",
            vec![],
        ),
        ("mut binding", "fn h(mut f: fn()) { f(); }", vec![]),
        (
            "mutably borrowed",
            "fn h(f: fn()) { let _r = &mut f; f(); }",
            vec![],
        ),
        ("stored only", "fn h(f: fn()) { let _k = f; }", vec![]),
        ("forwarded only", "fn h(f: fn()) { run(f); }", vec![]),
        (
            "method call named like the parameter",
            "fn h(f: fn(), x: X) { x.f(); }",
            vec![],
        ),
        (
            "qualified call named like the parameter",
            "fn h(f: fn()) { m::f(); }",
            vec![],
        ),
        (
            "unknown macro operand",
            "fn h(f: fn() -> u8) { custom!(f()); }",
            vec![],
        ),
    ] {
        assert_eq!(run_positions(helper)?, want, "{shape}");
    }
    assert_eq!(
        unconditionally_invoked_param_positions("async fn h(f: fn()) { f(); }"),
        None,
        "an async fn does not run its body when called"
    );
    assert_eq!(
        unconditionally_invoked_param_positions("fn h(&self, f: fn()) { f(); }"),
        None,
        "a method is not a free helper"
    );
    assert_eq!(
        unconditionally_invoked_param_positions("fn h(f: fn() {"),
        None
    );
    Ok(())
}

#[test]
fn closure_literal_positions_require_a_call_that_runs_with_the_closure()
-> Result<(), Box<dyn Error>> {
    for (shape, body, want) in [
        ("expression closure", "run(true, || gate(1));", vec![1]),
        ("block closure", "run(|| { gate(1) }, true);", vec![0]),
        ("method call", "run(true, || x.gate());", vec![1]),
        ("two closures", "run(|| gate(1), || gate(2));", vec![0, 1]),
        ("no call", "run(true, || true);", vec![]),
        ("plain value", "let g = || gate(1); run(true, g);", vec![]),
        ("boxed closure", "run(true, Box::new(|| gate(1)));", vec![]),
        ("reference to closure", "run(true, &|| gate(1));", vec![]),
        (
            "async block in closure",
            "run(true, || async { gate(1) });",
            vec![],
        ),
        (
            "closure returning closure",
            "run(true, || || gate(1));",
            vec![],
        ),
        (
            "nested fn in closure",
            "run(true, || { fn inner() { gate(1) } 1 });",
            vec![],
        ),
        ("async closure", "run(true, async || gate(1));", vec![]),
        (
            "exit in an earlier argument, statement",
            "run({ return; true }, || gate(1));",
            vec![],
        ),
        (
            "exit in a later argument, statement",
            "run(|| gate(1), { return; true });",
            vec![],
        ),
        (
            "exit in an argument, let initializer",
            "let _ = run({ return; true }, || gate(1));",
            vec![],
        ),
        (
            "exit in a later argument, let initializer",
            "let _ = run(|| gate(1), { return; true });",
            vec![],
        ),
        (
            "exit in an argument, tail",
            "run({ return; true }, || gate(1))",
            vec![],
        ),
        (
            "exit in a later argument, tail",
            "run(|| gate(1), { return; true })",
            vec![],
        ),
        (
            "question mark in an argument",
            "run(x?, || gate(1));",
            vec![],
        ),
        (
            "opaque macro in an argument",
            "run(m!(), || gate(1));",
            vec![],
        ),
        (
            "transparent macro in an argument",
            "run(format!(\"x\"), || gate(1));",
            vec![1],
        ),
        (
            "a closure-owned return in an argument is refused too (shared escape authority)",
            "run((|| { return 1; })(), || gate(1));",
            vec![],
        ),
        (
            "return written in the callback literal itself",
            "run(true, || { return gate(1); });",
            vec![],
        ),
        (
            "question mark written in the callback literal itself",
            "run(true, || { gate(1)?; true });",
            vec![],
        ),
        (
            "hidden return in a transparent macro argument",
            "run(&format!(\"{}\", { return; \"x\" }), || gate(1));",
            vec![],
        ),
        (
            "hidden return in a preceding macro statement",
            "let _ = format!(\"{}\", { return; \"x\" }); run(true, || gate(1));",
            vec![],
        ),
        (
            "hidden question mark in a tail macro argument",
            "run(format!(\"{}\", x?), || gate(1))",
            vec![],
        ),
        (
            "benign transparent macro arguments",
            "run(&format!(\"hi {}\", \"bob\"), || gate(1));",
            vec![1],
        ),
        (
            "return after the executed helper call",
            "run(true, || gate(1)); return;",
            vec![1],
        ),
        ("let initializer", "let _ = run(true, || gate(1));", vec![1]),
        ("tail call", "run(true, || gate(1))", vec![1]),
        (
            "under if false",
            "if false { run(true, || gate(1)); }",
            vec![],
        ),
        (
            "after a possible early return",
            "if x { return; } run(true, || gate(1));",
            vec![],
        ),
        (
            "after an opaque macro",
            "m!(); run(true, || gate(1));",
            vec![],
        ),
        (
            "after an assertion macro",
            "assert!(x); run(true, || gate(1));",
            vec![1],
        ),
        (
            "after an unrelated nested fn exit",
            "fn o() { return; } run(true, || gate(1));",
            vec![1],
        ),
        ("path call", "other::run(true, || gate(1));", vec![]),
        ("method call of helper", "x.run(true, || gate(1));", vec![]),
        (
            "helper call under test closure",
            "let l = || run(true, || gate(1)); l();",
            vec![],
        ),
        ("different helper", "other(true, || gate(1));", vec![]),
    ] {
        let text = format!("fn t() {{ {body} }}");
        let got = positions(&text, "run")?.into_iter().collect::<Vec<_>>();
        assert_eq!(got, want, "{shape}");
    }
    assert_eq!(closure_argument_positions("fn t( {", "run"), None);
    Ok(())
}

#[test]
fn invoked_parameters_are_plain_singly_bound_statement_level_calls() -> Result<(), Box<dyn Error>> {
    for (shape, helper, want) in [
        (
            "generic bound",
            "fn h<F: Fn() -> bool>(w: bool, f: F) { let g = f(); assert_eq!(g, w); }",
            vec![(1, "f")],
        ),
        (
            "two parameters",
            "fn h(a: impl Fn() -> bool, b: impl Fn() -> bool) { assert_eq!(a(), b()); let _ = a(); let _ = b(); }",
            vec![(0, "a"), (1, "b")],
        ),
        (
            "only one invoked",
            "fn h(a: impl Fn() -> bool, b: impl Fn() -> bool) { let _ = &a; let _ = b(); }",
            vec![(1, "b")],
        ),
        (
            "not invoked",
            "fn h(f: impl Fn() -> bool) { let _ = &f; }",
            vec![],
        ),
        (
            "invoked only in a closure",
            "fn h(f: impl Fn() -> bool) { let r = || f(); let _ = r(); }",
            vec![],
        ),
        (
            "invoked only in an async block",
            "fn h(f: impl Fn() -> bool) { let _ = async { f() }; }",
            vec![],
        ),
        (
            "invoked only in a macro argument",
            "fn h(f: impl Fn() -> bool) { assert!(f()); }",
            vec![],
        ),
        (
            "invoked only as a path call",
            "fn h(f: impl Fn() -> bool) { let _ = m::f(); let _ = &f; }",
            vec![],
        ),
        (
            "rebound by let",
            "fn h(f: impl Fn() -> bool) { let f = || true; let _ = f(); }",
            vec![],
        ),
        (
            "rebound by match",
            "fn h(f: Option<fn() -> bool>) { match f { Some(f) => { f(); } None => {} } }",
            vec![],
        ),
        (
            "expression statement",
            "fn h(f: impl Fn() -> bool) { f(); }",
            vec![(0, "f")],
        ),
        (
            "tail call",
            "fn h(f: impl Fn() -> bool) -> bool { f() }",
            vec![(0, "f")],
        ),
        (
            "after an unrelated if without an exit",
            "fn h(f: impl Fn() -> bool, w: bool) { if w { let _ = w; } let _ = f(); }",
            vec![(0, "f")],
        ),
        (
            "under if false",
            "fn h(f: impl Fn() -> bool) { if false { let _ = f(); } }",
            vec![],
        ),
        (
            "under if let",
            "fn h(f: impl Fn() -> bool, o: Option<u8>) { if let Some(_) = o { f(); } }",
            vec![],
        ),
        (
            "under match",
            "fn h(f: impl Fn() -> bool, o: u8) { match o { 1 => { f(); } _ => {} } }",
            vec![],
        ),
        (
            "under a loop",
            "fn h(f: impl Fn() -> bool) { loop { f(); break; } }",
            vec![],
        ),
        (
            "under a for",
            "fn h(f: impl Fn() -> bool) { for _ in 0..1 { f(); } }",
            vec![],
        ),
        (
            "under a while",
            "fn h(f: impl Fn() -> bool) { while false { f(); } }",
            vec![],
        ),
        (
            "after an early return",
            "fn h(f: impl Fn() -> bool, w: bool) { if w { return; } let _ = f(); }",
            vec![],
        ),
        (
            "after a question mark",
            "fn h(f: impl Fn() -> bool, r: Result<u8, u8>) -> Result<(), u8> { let _ = r?; let _ = f(); Ok(()) }",
            vec![],
        ),
        (
            "after an opaque macro",
            "fn h(f: impl Fn() -> bool) { early_exit!(); let _ = f(); }",
            vec![],
        ),
        (
            "after an assertion macro",
            "fn h(f: impl Fn() -> bool) { assert!(true); let _ = f(); }",
            vec![(0, "f")],
        ),
        (
            "after a transparent macro hiding an exit",
            "fn h(f: impl Fn() -> bool) { let _ = format!(\"{}\", { return; 1 }); let _ = f(); }",
            vec![],
        ),
        (
            "after a transparent macro with a benign argument",
            "fn h(f: impl Fn() -> bool, x: u8) { let _ = format!(\"{}\", x); let _ = f(); }",
            vec![(0, "f")],
        ),
        (
            "after a loop",
            "fn h(f: impl Fn() -> bool) { loop { break; } let _ = f(); }",
            vec![],
        ),
        (
            "let else",
            "fn h(f: impl Fn() -> Option<u8>) { let Some(_) = f() else { return; }; }",
            vec![],
        ),
        (
            "result used through a call chain",
            "fn h(f: impl Fn() -> bool) { let _ = f().then(|| 1); }",
            vec![],
        ),
        (
            "mut parameter, never reassigned",
            "fn h(mut f: impl FnMut() -> bool) { let _ = f(); }",
            vec![],
        ),
        (
            "reassigned before the call",
            "fn h(mut f: fn() -> bool) { f = other; let _ = f(); }",
            vec![],
        ),
        (
            "parenthesized assignment target",
            "fn h(mut f: fn() -> String) { (f) = always_hi; let _ = f(); }",
            vec![],
        ),
        (
            "destructuring assignment",
            "fn h(mut f: fn() -> String) { (f,) = (always_hi as fn() -> String,); let _ = f(); }",
            vec![],
        ),
        (
            "mem replace through a parenthesized mutable borrow",
            "fn h(mut f: fn() -> String) { std::mem::replace(&mut (f), always_hi); let _ = f(); }",
            vec![],
        ),
        (
            "reassigned inside a macro argument",
            "fn h(mut f: fn() -> bool) { m!(f = other); let _ = f(); }",
            vec![],
        ),
        (
            "mutable borrow of an immutable name",
            "fn h(f: fn() -> bool) { swap(&mut f); let _ = f(); }",
            vec![],
        ),
        (
            "pattern parameter",
            "fn h((f, _g): (fn() -> bool, u8)) { f(); }",
            vec![],
        ),
        (
            "binding with at pattern",
            "fn h(f @ _: fn() -> bool) { f(); }",
            vec![],
        ),
    ] {
        let want = want
            .into_iter()
            .map(|(position, name)| (position, name.to_string()))
            .collect::<Vec<_>>();
        assert_eq!(invoked(helper)?, want, "{shape}");
    }
    Ok(())
}

#[test]
fn invoked_parameter_reports_the_first_call_line() -> Result<(), Box<dyn Error>> {
    let params = invoked_callback_params(
        "fn h(f: impl Fn() -> bool) {\n    let a = 1;\n    let _ = f();\n    let _ = f();\n}",
    )
    .ok_or("premise: parses")?;

    assert_eq!(params.len(), 1);
    assert_eq!((params[0].end_line, params[0].end_column), (3, 16));
    Ok(())
}

#[test]
fn methods_and_unparsable_text_have_no_invoked_parameters() {
    assert_eq!(
        invoked_callback_params("impl S { fn h(&self, f: impl Fn()) { f(); } }"),
        None
    );
    assert_eq!(invoked_callback_params("fn h(f: impl Fn() {"), None);
    assert_eq!(invoked_callback_params("fn h(f: impl Fn());"), None);
}

#[test]
fn invocation_end_orders_statements_sharing_a_line() -> Result<(), Box<dyn Error>> {
    let params = invoked_callback_params("fn h(f: impl Fn() -> bool) { let g = f(); assert!(g); }")
        .ok_or("premise: parses")?;

    assert_eq!(params.len(), 1);
    assert_eq!(params[0].end_line, 1);
    // The invoking statement ends right after its `;`, before the assertion.
    assert_eq!(params[0].end_column, 41);
    Ok(())
}

#[test]
fn macro_sites_come_from_the_parser_not_from_text() -> Result<(), Box<dyn Error>> {
    let text = "fn h() {\n    /* assert_eq!(a, b); */ let g = f(); assert_eq!(a, b);\n    let s = \"assert_eq!(a, b);\"; m!(x);\n}";

    let commented = macro_call_columns(text, 2).ok_or("premise: parses")?;
    assert_eq!(commented.len(), 1, "{commented:?}");
    assert_eq!(commented[0].0, "assert_eq!(a, b)");
    assert_eq!(
        commented[0].1,
        text.lines()
            .nth(1)
            .and_then(|l| l.rfind("assert_eq!"))
            .ok_or("premise")?
    );

    let in_string = macro_call_columns(text, 3).ok_or("premise: parses")?;
    assert_eq!(in_string.len(), 1, "{in_string:?}");
    assert_eq!(in_string[0].0, "m!(x)");
    assert_eq!(macro_call_columns(text, 1), Some(Vec::new()));
    assert_eq!(macro_call_columns("fn h( {", 1), None);
    Ok(())
}

#[test]
fn any_call_making_closure_literal_handed_to_the_helper_is_withheld() {
    for (shape, test, expected) in [
        (
            "call-making closure",
            "fn t() { run(1, || greet()); }",
            true,
        ),
        ("method-call closure", "fn t() { run(1, || x.go()); }", true),
        (
            "closure at a later position",
            "fn t() { run(|| greet(), 1); }",
            true,
        ),
        (
            "call under a branch the test may skip",
            "fn t() { if c { run(1, || greet()); } }",
            true,
        ),
        (
            "async closure with a call",
            "fn t() { run(1, async || greet()); }",
            true,
        ),
        ("unparsable text fails closed", "fn t( {", true),
        (
            "boxed closure",
            "fn t() { run(1, Box::new(|| greet())); }",
            true,
        ),
        (
            "referenced closure",
            "fn t() { run(1, &|| greet()); }",
            true,
        ),
        (
            "parenthesized closure",
            "fn t() { run(1, (|| greet())); }",
            true,
        ),
        (
            "closure only inside a nested fn item",
            "fn t() { run(1, { fn n() { let _ = || greet(); } 1 }); }",
            false,
        ),
        ("closure without a call", "fn t() { run(1, || 5); }", false),
        ("no closure argument", "fn t() { run(1, 2); }", false),
        (
            "closure handed to a different callee",
            "fn t() { other(|| greet()); run(1, 2); }",
            false,
        ),
        (
            "path call is not the helper",
            "fn t() { m::run(1, || greet()); }",
            false,
        ),
    ] {
        assert_eq!(passes_call_making_closure(test, "run"), expected, "{shape}");
    }
}

#[test]
fn a_name_bound_earlier_to_a_call_making_closure_is_withheld() {
    for (shape, test, expected) in [
        (
            "named closure",
            "fn t() { let f = || greet(); run(1, f); }",
            true,
        ),
        (
            "named closure at a later position",
            "fn t() { let f = || greet(); run(f, 1); }",
            true,
        ),
        (
            "borrowed and parenthesized uses",
            "fn t() { let f = || greet(); run(1, &f); run(1, (f)); }",
            true,
        ),
        (
            "borrowed and parenthesized literal initializer",
            "fn t() { let f = &|| greet(); run(1, f); }",
            true,
        ),
        (
            "method-call closure",
            "fn t() { let f = || x.go(); run(1, f); }",
            true,
        ),
        (
            "typed binding and block closure",
            "fn t() { let f: fn() = || { greet(); }; run(1, f); }",
            true,
        ),
        (
            "mut binding",
            "fn t() { let mut f = || greet(); run(1, f); }",
            true,
        ),
        (
            "later rebinding does not exempt it",
            "fn t() { let f = || greet(); let f = 5; run(1, f); }",
            true,
        ),
        (
            "binding in an enclosing block",
            "fn t() { let f = || greet(); if c { run(1, f); } }",
            true,
        ),
        (
            "binding in a different scope",
            "fn t() { { let f = || greet(); } run(1, f); }",
            false,
        ),
        (
            "binding in a skipped sibling branch",
            "fn t() { if c { let f = || greet(); } run(1, f); }",
            false,
        ),
        (
            "binding after the helper call",
            "fn t() { run(1, f); let f = || greet(); }",
            false,
        ),
        (
            "closure without a call",
            "fn t() { let f = || 5; run(1, f); }",
            false,
        ),
        (
            "non-closure binding",
            "fn t() { let f = greet(); run(1, f); }",
            false,
        ),
        (
            "boxed named closure is withheld",
            "fn t() { let f = Box::new(|| greet()); run(1, f); }",
            true,
        ),
        (
            "std boxed named closure is withheld",
            "fn t() { let f = std::boxed::Box::new(|| greet()); run(1, f); }",
            true,
        ),
        (
            "arc named closure is withheld",
            "fn t() { let f = Arc::new(|| greet()); run(1, f); }",
            true,
        ),
        (
            "rc named closure is withheld",
            "fn t() { let f = Rc::new(|| greet()); run(1, f); }",
            true,
        ),
        (
            "std arc named closure is withheld",
            "fn t() { let f = std::sync::Arc::new(|| greet()); run(1, f); }",
            true,
        ),
        (
            "std rc named closure is withheld",
            "fn t() { let f = std::rc::Rc::new(|| greet()); run(1, f); }",
            true,
        ),
        (
            "boxed closure without a call",
            "fn t() { let f = Box::new(|| 5); run(1, f); }",
            false,
        ),
        (
            "boxed non-closure value",
            "fn t() { let f = Box::new(make()); run(1, f); }",
            false,
        ),
        (
            "boxed with two arguments",
            "fn t() { let f = Box::new(a, b); run(1, f); }",
            false,
        ),
        (
            "different name",
            "fn t() { let f = || greet(); run(1, g); }",
            false,
        ),
        (
            "path argument is not a bare name",
            "fn t() { let f = || greet(); run(1, m::f); }",
            false,
        ),
        (
            "closure parameter shadow is an over-withhold",
            "fn t() { let f = || greet(); let g = |f| run(1, f); }",
            true,
        ),
        (
            "alias of a named closure is withheld",
            "fn t() { let f = || greet(); let h = f; run(1, h); }",
            true,
        ),
        (
            "borrowed alias of a named closure is withheld",
            "fn t() { let f = || greet(); let h = f; run(1, &h); }",
            true,
        ),
        (
            "two-hop alias of a named closure is withheld",
            "fn t() { let f = || greet(); let g = f; let h = g; run(1, h); }",
            true,
        ),
        (
            "alias of a non-closure name",
            "fn t() { let g = 5; let h = g; run(1, h); }",
            false,
        ),
        (
            "alias in a sibling block",
            "fn t() { let f = || greet(); { let h = f; } run(1, h); }",
            false,
        ),
        (
            "alias after the helper call",
            "fn t() { let f = || greet(); run(1, h); let h = f; }",
            false,
        ),
        (
            "function item by name is a residual",
            "fn t() { run(1, greet_fn); }",
            false,
        ),
        (
            "destructuring binding is not a plain name",
            "fn t() { let (f, g) = (|| greet(), 1); run(1, f); }",
            false,
        ),
    ] {
        assert_eq!(passes_call_making_closure(test, "run"), expected, "{shape}");
    }
}

#[test]
fn cloned_callback_names_keep_the_plain_helper_withhold() {
    for (shape, test, expected) in [
        (
            "direct clone",
            "fn t() { let f = || greet(); run(1, f.clone()); }",
            true,
        ),
        (
            "cloned callback in the first argument",
            "fn t() { let f = || greet(); run(f.clone(), 1); }",
            true,
        ),
        (
            "borrowed parenthesized clone receiver and argument",
            "fn t() { let f = || greet(); run(1, &((&f).clone())); }",
            true,
        ),
        (
            "repeated clone",
            "fn t() { let f = || greet(); run(1, f.clone().clone()); }",
            true,
        ),
        (
            "bound clone",
            "fn t() { let f = || greet(); let g = f.clone(); run(1, g); }",
            true,
        ),
        (
            "mixed alias and clone chain",
            "fn t() { let f = || greet(); let g = &f; let h = g.clone(); run(1, h.clone()); }",
            true,
        ),
        (
            "clone of a boxed callback binding",
            "fn t() { let f = Arc::new(|| greet()); run(1, f.clone()); }",
            true,
        ),
        (
            "clone of a std arc callback binding",
            "fn t() { let f = std::sync::Arc::new(|| greet()); run(1, f.clone()); }",
            true,
        ),
        (
            "clone of a std rc callback binding",
            "fn t() { let f = std::rc::Rc::new(|| greet()); run(1, f.clone()); }",
            true,
        ),
        (
            "bound clone of a std arc callback",
            "fn t() { let f = std::sync::Arc::new(|| greet()); let g = f.clone(); run(1, g); }",
            true,
        ),
        (
            "earlier enclosing binding",
            "fn t() { let f = || greet(); if ready { run(1, f.clone()); } }",
            true,
        ),
        (
            "shadowing still withholds conservatively",
            "fn t() { let f = || greet(); let f = 5; run(1, f.clone()); }",
            true,
        ),
        (
            "sibling binding is not the receiver",
            "fn t() { { let f = || greet(); } let f = 5; run(1, f.clone()); }",
            false,
        ),
        (
            "later closure binding is not the receiver",
            "fn t() { let f = 5; run(1, f.clone()); let f = || greet(); }",
            false,
        ),
        (
            "clone initializer resolves before its own binding",
            "fn t() { let f = 5; let g = f.clone(); let f = || greet(); run(1, g); }",
            false,
        ),
        (
            "sibling clone binding is not the argument",
            "fn t() { let f = || greet(); { let g = f.clone(); } run(1, g); }",
            false,
        ),
        (
            "ordinary computed value clone",
            "fn t() { run(1, greet().clone()); }",
            false,
        ),
        (
            "ordinary bound value clone",
            "fn t() { let f = greet(); run(1, f.clone()); }",
            false,
        ),
        (
            "ordinary bound clone alias",
            "fn t() { let f = greet(); let g = f.clone(); run(1, g); }",
            false,
        ),
        (
            "call-less closure clone",
            "fn t() { let f = || 5; run(1, f.clone()); }",
            false,
        ),
        (
            "std arc ordinary value clone",
            "fn t() { let f = std::sync::Arc::new(greet()); run(1, f.clone()); }",
            false,
        ),
        (
            "std rc ordinary value clone",
            "fn t() { let f = std::rc::Rc::new(greet()); run(1, f.clone()); }",
            false,
        ),
        (
            "std arc call-less closure clone",
            "fn t() { let f = std::sync::Arc::new(|| 5); run(1, f.clone()); }",
            false,
        ),
        (
            "another method is not clone",
            "fn t() { let f = || greet(); run(1, f.to_owned()); }",
            false,
        ),
        (
            "clone with an argument is outside the retained-value grammar",
            "fn t() { let f = || greet(); run(1, f.clone(1)); }",
            false,
        ),
        (
            "generic clone is outside the retained-value grammar",
            "fn t() { let f = || greet(); run(1, f.clone::<u32>()); }",
            false,
        ),
        (
            "a field receiver is not the binding",
            "fn t() { let f = || greet(); run(1, holder.f.clone()); }",
            false,
        ),
        (
            "qualified receiver is not the binding",
            "fn t() { let f = || greet(); run(1, other::f.clone()); }",
            false,
        ),
        (
            "function item remains a residual",
            "fn t() { run(1, make.clone()); }",
            false,
        ),
    ] {
        assert_eq!(passes_call_making_closure(test, "run"), expected, "{shape}");
    }
}

#[test]
fn cloned_callback_binding_chains_keep_the_existing_depth_limit() {
    // At four alias edges an ordinary value is still established. A fifth
    // edge withholds even for that value: the existing bounded walk fails closed.
    for (initializer, aliases, expected) in
        [("5", 4, false), ("5", 5, true), ("|| greet()", 4, true)]
    {
        let mut text = format!("fn t() {{ let c0 = {initializer}; ");
        for n in 1..=aliases {
            text.push_str(&format!("let c{n} = c{}.clone(); ", n - 1));
        }
        text.push_str(&format!("run(1, c{aliases}.clone()); }}"));
        assert_eq!(passes_call_making_closure(&text, "run"), expected, "{text}");
    }
}

#[test]
fn memoized_callback_reads_match_uncached_and_key_on_text_and_helper() {
    let test = "fn t() { run(1, || greet()); other(|| greet()); }";
    let changed = "fn t() { run(1, 2); other(|| greet()); }";
    let helper = "fn h(f: impl Fn() -> bool) { let g = f(); assert!(g); }";
    let changed_helper = "fn h(f: impl Fn(), g: impl Fn()) { g(); }";
    let params = |text: &str| {
        invoked_callback_params(text).map(|params| {
            params
                .into_iter()
                .map(|p| (p.position, p.name))
                .collect::<Vec<_>>()
        })
    };
    let params_uncached = |text: &str| {
        invoked_callback_params_uncached(text).map(|params| {
            params
                .into_iter()
                .map(|p| (p.position, p.name))
                .collect::<Vec<_>>()
        })
    };
    // Premise: the inputs give distinct answers, so a key that ignored text or helper name
    // would return a stale value below.
    assert_ne!(
        closure_argument_positions_uncached(test, "run"),
        closure_argument_positions_uncached(test, "other")
    );
    assert_ne!(
        passes_call_making_closure_uncached(test, "run"),
        passes_call_making_closure_uncached(changed, "run")
    );
    assert_ne!(params_uncached(helper), params_uncached(changed_helper));

    for _scope in 0..2 {
        let _memo = crate::analysis::syntax::run_memo::enter();
        for _repeat in 0..2 {
            for (text, name) in [(test, "run"), (test, "other"), (changed, "run")] {
                assert_eq!(
                    closure_argument_positions(text, name),
                    closure_argument_positions_uncached(text, name),
                    "{name}: {text}"
                );
                assert_eq!(
                    passes_call_making_closure(text, name),
                    passes_call_making_closure_uncached(text, name),
                    "{name}: {text}"
                );
            }
            for text in [helper, changed_helper] {
                assert_eq!(params(text), params_uncached(text), "{text}");
            }
        }
    }
}

/// #13577: the helper-credit pass asks this once per (test, helper call) in
/// every overlapping index of a diff run, and each ask parsed the test body.
/// Inside a run scope each distinct (body, helper) pair parses once and the
/// answers equal the unmemoized ones.
#[test]
fn call_making_closure_answers_parse_once_per_pair_inside_a_run_scope() {
    let with_closure = "fn t() { run(|| work()); other(|| 1); }";
    let plain = "fn t() { run(work); }";
    let pairs = [
        (with_closure, "run", true),
        (with_closure, "other", false),
        (plain, "run", false),
        (with_closure, "run", true),
        (plain, "run", false),
    ];
    let _ = take_call_making_closure_scans();
    for (text, helper, want) in pairs {
        assert_eq!(passes_call_making_closure(text, helper), want, "{text}");
    }
    assert_eq!(
        take_call_making_closure_scans(),
        pairs.len(),
        "without a scope every ask parses"
    );
    let _scope = crate::analysis::syntax::run_memo::enter();
    for _ in 0..3 {
        for (text, helper, want) in pairs {
            assert_eq!(passes_call_making_closure(text, helper), want, "{text}");
        }
    }
    assert_eq!(
        take_call_making_closure_scans(),
        3,
        "three distinct (body, helper) pairs parse once across three index passes"
    );
}

#[test]
fn forwarding_positions_count_closures_whose_body_holds_a_macro() -> Result<(), String> {
    // #9981: a macro in a closure body may expand to the owner call, so the
    // forwarding-credit position check counts it; the call-free closure and a
    // plain value do not count.
    let count = |test: &str| {
        call_making_closure_positions(test, "run_test")
            .map(|set| set.into_iter().collect::<Vec<_>>())
            .ok_or_else(|| format!("premise: parses: {test}"))
    };
    assert_eq!(
        count("fn t() { run_test(|| my_macro!(greet(\"bob\")), || noop()); }")?,
        vec![0, 1]
    );
    assert_eq!(
        count("fn t() { let c = || my_macro!(greet()); run_test(c, || noop()); }")?,
        vec![0, 1]
    );
    assert_eq!(count("fn t() { run_test(|| 5, || noop()); }")?, vec![1]);
    assert_eq!(count("fn t() { run_test(span, || noop()); }")?, vec![1]);
    // The #9997 withholding reading is unchanged: a macro-only closure alone
    // does not withhold a plain helper.
    assert!(!passes_call_making_closure(
        "fn t() { run_test(|| my_macro!(x)); }",
        "run_test"
    ));
    Ok(())
}

#[test]
fn a_function_sees_the_statics_of_its_file_and_enclosing_modules() -> Result<(), String> {
    let source = "static ROOT: u8 = 0;
fn at_root() { static LOCAL: u8 = 0; }
mod outer {
    static r#OUTER: u8 = 0;
    fn in_outer() {}
    mod inner {
        static INNER: u8 = 0;
        fn in_inner() { fn nested() {} }
    }
    mod sibling { static SIBLING: u8 = 0; }
    fn after_the_modules() {}
}
mod elsewhere;
fn twice() {} fn twice() {}
";
    let statics = module_statics_by_fn(source).ok_or("premise: parses")?;
    let seen = |line: usize, name: &str| {
        statics
            .visible_to(line, name)
            .map(|names| names.iter().map(String::as_str).collect::<Vec<_>>())
    };
    assert_eq!(seen(2, "at_root"), Some(vec!["ROOT"]));
    assert_eq!(seen(5, "in_outer"), Some(vec!["OUTER", "ROOT"]));
    assert_eq!(seen(8, "in_inner"), Some(vec!["INNER", "OUTER", "ROOT"]));
    assert_eq!(seen(8, "nested"), Some(vec!["INNER", "OUTER", "ROOT"]));
    // The walk leaves a module's statics behind with the module.
    assert_eq!(seen(11, "after_the_modules"), Some(vec!["OUTER", "ROOT"]));
    // The line and the name both select, and two matches select nothing.
    assert_eq!(seen(5, "at_root"), None);
    assert_eq!(seen(14, "twice"), None);
    assert!(module_statics_by_fn("fn broken( {").is_none());
    Ok(())
}
