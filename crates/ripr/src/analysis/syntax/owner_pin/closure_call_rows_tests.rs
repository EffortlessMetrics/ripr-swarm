use super::*;

/// The rows the test's one bound closure is called with, read by
/// [`closure_call_rows`].
fn rows(body: &str) -> Result<Option<Vec<String>>, String> {
    let source = format!("#[test]\nfn t() {{\n{body}\n}}\n");
    let parse = parse_clean_source_file(&source).ok_or("fixture must parse cleanly")?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .ok_or("fixture must hold a fn")?;
    let closure = function
        .syntax()
        .descendants()
        .find_map(ast::ClosureExpr::cast)
        .ok_or("fixture must hold a closure")?;
    Ok(closure_call_rows(&closure, &function, None).map(|found| {
        found
            .calls
            .iter()
            .map(|call| call.syntax().text().to_string())
            .collect()
    }))
}

const CHECK: &str = "let check = |q: u32, e: bool| assert_eq!(over(q), e);";

#[test]
fn a_closure_called_as_top_level_statements_with_literals_is_a_table() -> Result<(), String> {
    let body = format!("{CHECK}\ncheck(10, true);\ncheck(9, false);");
    assert_eq!(
        rows(&body)?,
        Some(vec![
            "check(10, true)".to_string(),
            "check(9, false)".to_string()
        ])
    );
    let negative = "let check = |q, e| assert_eq!(over(q), e);\ncheck(-1, true);";
    assert!(rows(negative)?.is_some());
    Ok(())
}

#[test]
fn a_use_other_than_a_literal_top_level_call_is_refused() -> Result<(), String> {
    for tail in [
        "",
        "assert_eq!(over(9), false);",
        "check(9, false);\nif cond() { check(10, true); }",
        "check(9, false);\ncheck(n, true);",
        "check(9, false);\ncheck(n + 1, true);",
        "check(9, false);\ncheck(10);",
        "check(9, false);\ncheck(10, true, 1);",
        "check(9, false);\nlet again = check;\nagain(10, true);",
        "check(9, false);\nrun(check);",
        "check(9, false);\nlet check = 5;",
        "let _ = check(9, false);",
        "loop { check(9, false); break; }",
        "check(9, false)\n    ;check(10, true).clone();",
        "check(9, false);\nassert!(matches!(check, _));",
    ] {
        let body = format!("{CHECK}\n{tail}");
        assert_eq!(rows(&body)?, None, "{tail}");
    }
    Ok(())
}

#[test]
fn a_closure_that_is_not_a_plain_non_capturing_non_exiting_binding_is_refused() -> Result<(), String>
{
    for (definition, calls) in [
        (
            "let mut check = |q: u32, e: bool| assert_eq!(over(q), e);",
            "check(10, true);",
        ),
        (
            "let limit = 9;\nlet check = |q: u32, e: bool| assert_eq!(over(q + limit), e);",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| { let f = || over(q); assert_eq!(f(), e) };",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| { if q > 100 { return } assert_eq!(over(q), e) };",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| assert_eq!(over(q), e || { return });",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| { assert_eq!(over(q), e); std::process::exit(0) };",
            "check(10, true);",
        ),
        (
            "let check = |(q, e): (u32, bool)| assert_eq!(over(q), e);",
            "check((10, true));",
        ),
        (
            "let check = |q: u32, e: bool| -> () { assert_eq!(over(q), e) };",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, q: bool| assert_eq!(over(q), q);",
            "check(10, true);",
        ),
        (
            "let check = |mut q: u32, e: bool| assert_eq!(over(q), e);",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| assert_eq!(over(q), e);\nlet check = |q: u32, e: bool| assert_eq!(!over(q), e);",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| assert_eq!(over(q), e);\nrun(check);",
            "check(10, true);",
        ),
        // A body binding that shadows a parameter: the cells never reach
        // the owner.
        (
            "let check = |q: u32, e: bool| { let q = 3; assert_eq!(over(q), e) };",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| { let q = q + 100; assert_eq!(over(q), e) };",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| { let e = true; assert_eq!(over(q), e) };",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| assert_eq!({ let q = 3; over(q) }, e);",
            "check(10, true);",
        ),
        // A cast hides the value the owner receives.
        (
            "let check = |q: i64, e: bool| assert_eq!(over(q as u32), e);",
            "check(1, true);",
        ),
        // An operator around a parameter hides the value the owner receives.
        (
            "let check = |q: i32, e: bool| assert_eq!(over(-q), e);",
            "check(10, false);",
        ),
        (
            "let check = |q: u32, e: bool| assert_eq!(over(*&q), e);",
            "check(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| assert!(over(q) == e);",
            "check(10, true);",
        ),
        // `#[cfg]` on a parameter or an argument may shift the cells.
        (
            "let check = |#[cfg(any())] skip: u32, q: u32, e: bool| assert_eq!(over(q), e);",
            "check(11, 10, true);",
        ),
        (
            "let check = |q: u32, e: bool| assert_eq!(over(q), e);",
            "check(#[cfg(any())] 11, 10, true);",
        ),
        // Another callee may end the process before the later rows.
        (
            "let check = |q: u32, e: bool| { assert_eq!(over(q), e); finish(0) };",
            "check(9, false);\ncheck(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| assert_eq!({ (finish)(q); over(q) }, e);",
            "check(9, false);\ncheck(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| assert_eq!(over(q), e, \"{}\", FNS[0](q));",
            "check(9, false);\ncheck(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| { loop { assert_eq!(over(q), e); } };",
            "check(9, false);\ncheck(10, true);",
        ),
        (
            "let check = |q: u32, e: bool| { assert_eq!(over(q), e); while true {} };",
            "check(9, false);\ncheck(10, true);",
        ),
        // A `char` cell is not placed against a boundary.
        (
            "let check = |q: char, e: bool| assert_eq!(over(q), e);",
            "check('b', true);",
        ),
        (
            "let check = |q: u32, e: bool| { assert_eq!(over(q), e); done!() };",
            "check(9, false);\ncheck(10, true);",
        ),
        // An import in the body may shadow the owner.
        (
            "let check = |q: u32, e: bool| { use other::over; assert_eq!(over(q), e) };",
            "check(10, true);",
        ),
    ] {
        let body = format!("{definition}\n{calls}");
        assert_eq!(rows(&body)?, None, "{body}");
    }
    Ok(())
}

/// The column reader and the admission agree: a refused closure has no
/// column, a table has one per parameter.
#[test]
fn the_columns_are_the_literal_cells_of_each_parameter() {
    let test = format!("fn t() {{\n{CHECK}\ncheck(10, true);\ncheck(9, false);\n}}");
    assert_eq!(
        constant_table_column(&test, "q"),
        Some(vec!["10".to_string(), "9".to_string()])
    );
    assert_eq!(
        constant_table_column(&test, "e"),
        Some(vec!["true".to_string(), "false".to_string()])
    );
    let conditional =
        format!("fn t() {{\n{CHECK}\ncheck(9, false);\nif c() {{ check(10, true); }}\n}}");
    assert_eq!(constant_table_column(&conditional, "q"), None);
}
