use super::*;

/// The test's last closure (the `for_each` argument), read by
/// [`for_each_table`] under `rows_hold`.
fn table(body: &str, rows_hold: fn(&ast::ArrayExpr) -> bool) -> Result<bool, String> {
    let source = format!("#[test]\nfn t() {{\n{body}\n}}\n");
    let parse = parse_clean_source_file(&source).ok_or("fixture must parse cleanly")?;
    let closure = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::ClosureExpr::cast)
        .last()
        .ok_or("fixture must hold a closure")?;
    Ok(for_each_table(&closure, rows_hold).is_some())
}

fn admitted(body: &str) -> Result<bool, String> {
    table(body, constant_rows)
}

#[test]
fn a_constant_row_table_over_iter_or_into_iter_is_admitted() -> Result<(), String> {
    for body in [
        "[(10, true), (9, false)].iter().for_each(|(q, e)| assert_eq!(over(*q), *e));",
        "[(10, true), (9, false)].into_iter().for_each(|(q, e)| { assert_eq!(over(q), e); });",
        // Identifiers that merely contain a refused word stay plain.
        "[(10, true)].iter().for_each(|(q, e)| assert_eq!(over(*q), exit_code(*e)));",
    ] {
        assert!(admitted(body)?, "{body}");
    }
    Ok(())
}

#[test]
fn an_early_exit_token_inside_the_assertion_macro_refuses_the_table() -> Result<(), String> {
    for exit in [
        "assert_eq!(over(*q), parse(e)?)",
        "assert_eq!(over(*q), { break })",
        "assert_eq!(over(*q), { continue })",
        "assert_eq!(over(*q), { return })",
        "assert!(over(*q) || *e)",
        "assert!(over(*q) | *e)",
        "{ assert_eq!(over(*q), *e); std::process::exit(0) }",
        "{ assert_eq!(over(*q), *e); abort() }",
    ] {
        let body = format!("[(10, true), (9, false)].iter().for_each(|(q, e)| {exit});");
        assert!(!admitted(&body)?, "{body}");
    }
    Ok(())
}

#[test]
fn a_row_computed_by_a_call_is_admitted_only_by_the_loop_reach_rule() -> Result<(), String> {
    let body = "[(10, over(10)), (9, false)].iter().for_each(|(q, e)| assert_eq!(over(*q), *e));";
    assert!(
        table(body, rows_reach_the_loop)?,
        "loop reach admits a called row"
    );
    assert!(!admitted(body)?, "constant rows refuse a called row");
    Ok(())
}

#[test]
fn an_adaptor_empty_or_non_literal_table_is_refused() -> Result<(), String> {
    for body in [
        "[(10, true)].iter().filter(|r| r.1).for_each(|(q, e)| assert_eq!(over(*q), *e));",
        "[(10, true)].iter().rev().for_each(|(q, e)| assert_eq!(over(*q), *e));",
        "[(10, true); 0].iter().for_each(|(q, e)| assert_eq!(over(*q), *e));",
        "rows.iter().for_each(|(q, e)| assert_eq!(over(*q), *e));",
        "[(10, true)].iter().for_each(|q, e| assert_eq!(over(q), e));",
    ] {
        assert!(!admitted(body)?, "{body}");
    }
    Ok(())
}
