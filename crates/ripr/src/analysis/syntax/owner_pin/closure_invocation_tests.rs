#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;

/// Whether the test's one closure is read as invoked exactly once.
fn invoked(body: &str) -> Result<bool, String> {
    let source = format!("#[test]\nfn t() {{\n{body}\n}}\n");
    let parse = parse_clean_source_file(&source).ok_or("fixture must parse cleanly")?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .ok_or("fixture must hold the test fn")?;
    let closures: Vec<_> = function
        .syntax()
        .descendants()
        .filter_map(ast::ClosureExpr::cast)
        .collect();
    let [closure] = closures.as_slice() else {
        return Err(format!("fixture must hold one closure: {body}"));
    };
    Ok(closure_invocation(closure, &function, None).is_some())
}

#[test]
fn a_one_parameter_closure_called_with_a_plain_argument_is_invoked() -> Result<(), String> {
    for body in [
        "let check = |open: bool| { assert_eq!(open, true); };\ncheck(gate(10));",
        "let check = |_: ()| { assert_eq!(gate(10), true); };\ncheck(());",
        "(|open: bool| assert_eq!(open, true))(gate(10));",
        // Identifiers that merely contain a refused word stay plain.
        "let check = |v: u32| assert_eq!(v, 1);\ncheck(returned_value(exit_code));",
    ] {
        assert!(invoked(body)?, "{body}");
    }
    Ok(())
}

#[test]
fn an_argument_that_may_leave_the_test_first_refuses_the_invocation() -> Result<(), String> {
    for argument in [
        "return",
        "{ return; }",
        "parse(\"1\")?",
        "panic!(\"early\")",
        "todo!()",
        "unimplemented!()",
        "unreachable!()",
        "std::process::exit(1)",
        "std::process::abort()",
        "loop {}",
    ] {
        let bound =
            format!("let check = |_: u32| {{ assert_eq!(gate(10), true); }};\ncheck({argument});");
        assert!(!invoked(&bound)?, "{bound}");
        let direct = format!("(|_: u32| assert_eq!(gate(10), true))({argument});");
        assert!(!invoked(&direct)?, "{direct}");
    }
    // `break` and `continue` leave an enclosing loop before the call; the
    // same loop with a plain argument keeps the invocation.
    let plain = "for _ in 0..1 {\n(|_: u32| assert_eq!(gate(10), true))(1);\n}";
    assert!(invoked(plain)?, "{plain}");
    for argument in ["break", "continue"] {
        let looped =
            format!("for _ in 0..1 {{\n(|_: u32| assert_eq!(gate(10), true))({argument});\n}}");
        assert!(!invoked(&looped)?, "{looped}");
    }
    Ok(())
}
