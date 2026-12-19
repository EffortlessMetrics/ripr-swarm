use super::{iterates_non_empty_literal_range, names_bound_in_literal_range_loops};
use ra_ap_syntax::{AstNode, Edition, SourceFile, ast};

fn admits(header: &str) -> bool {
    let source = format!("fn t() {{ {header} {{ body(); }} }}");
    let parse = SourceFile::parse(&source, Edition::CURRENT);
    assert!(parse.errors().is_empty(), "{source}: {:?}", parse.errors());
    let table = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::ForExpr::cast);
    assert!(table.is_some(), "{source}: no `for`");
    table.is_some_and(|table| iterates_non_empty_literal_range(&table))
}

#[test]
fn non_empty_integer_literal_ranges_are_admitted() {
    for header in [
        "for base in 1..36",
        "for base in 1..=36",
        "for x in 0..=0",
        "for x in (0..10)",
        "for x in 0u8..10",
        "for x in 0..10_usize",
        "for x in 0x10..0x20",
        "for x in -3..3",
        "for x in -3..=-3",
        "for x in -5..-3",
        "for _ in 0..1",
    ] {
        assert!(admits(header), "{header}");
    }
}

#[test]
fn empty_reversed_and_unread_ranges_are_refused() {
    for header in [
        "for x in 0..0",
        "for x in 5..3",
        "for x in 5..=3",
        "for x in -3..-5",
        "for x in 3..-3",
        "for x in 1..n",
        "for x in n..36",
        "for x in 0..",
        "for x in 0..len()",
        "for x in 0..N",
        "for x in 'a'..'z'",
        "for x in (0..10).rev()",
        "for x in (0..10).step_by(2)",
        "for x in ((0..10))",
        "for x in --3..3",
        "for x in 0..(10)",
        "for x in 0..10 + n",
        "for x in rows",
        "for x in 0..340282366920938463463374607431768211455",
    ] {
        assert!(!admits(header), "{header}");
    }
}

#[test]
fn names_bound_by_a_literal_range_loop_and_inside_it_are_listed() {
    let names = |body: &str| names_bound_in_literal_range_loops(&format!("fn t() {{ {body} }}"));
    assert_eq!(
        names("for n in 1..10 { let ages = vec![40; n]; assert_eq!(count(&ages), n); }"),
        ["n", "ages"]
    );
    assert_eq!(
        names("let outer = 1; for (a, b) in 0..=3 { let (c, _) = pair(); } let after = 2;"),
        ["a", "b", "c"]
    );
    // A loop that is not admitted binds nothing here: its assertions are
    // not read at all.
    for body in [
        "for n in 0..0 { let ages = 1; }",
        "for n in 0..limit() { let ages = 1; }",
        "for n in [1, 2] { let ages = 1; }",
        "let ages = 1; assert_eq!(count(ages), 1);",
        "for n in 1..10 { let ages = ; }",
    ] {
        assert!(names(body).is_empty(), "{body}");
    }
}
