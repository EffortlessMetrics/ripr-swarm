use super::{
    iterates_non_empty_literal_range, literal_range_inputs_at, names_bound_in_literal_range_loops,
};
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

#[test]
fn loop_inputs_list_the_values_and_what_varies_with_them() {
    let inputs = |body: &str| literal_range_inputs_at(&format!("fn t() {{\n{body}\n}}"), 1);
    let read = inputs(
        "for x in 2..5 { let y = x; let z = 7; let mut a = 0; let mut b = 0; a += y; b += z; f(z); }",
    );
    assert!(read.is_some());
    if let Some(read) = read {
        assert_eq!(read.variables, [("x".to_string(), 2..=4)]);
        assert_eq!(read.varying, ["x", "y", "a"]);
        assert!(read.varies("f(\"{x}\")"));
        assert!(!read.varies("f(z, x1, b)"));
    }
    // A rebound variable, an early exit and a pattern give no values.
    for body in [
        "for x in 0..2 { let x = x + 1; f(x); }",
        "for x in 0..2 { f(x); break; }",
        "for x in 0..2 { f(x)?; }",
        "for mut x in 0..2 { x += 1; f(x); }",
    ] {
        let read = inputs(body);
        assert!(
            read.is_some_and(|read| read.variables.is_empty() && read.varies("x")),
            "{body}"
        );
    }
    // A `mut` local that outlives the iterations varies.
    let read = inputs("let mut n = 0; for _ in 0..2 { f(n); n += 1; }");
    assert!(read.is_some_and(|read| read.varies("n")));
    assert!(inputs("for x in 0..0 { f(x); }").is_none());
    assert!(inputs("for x in [1, 2] { f(x); }").is_none());
}

/// What a loop varies is read once, however many assertions ask, and each
/// loop, line and test text gets its own answer.
#[test]
fn the_names_a_loop_varies_are_read_once_per_loop() {
    let rows: String = (0..30)
        .map(|index| format!("let v{index} = g(x); assert_eq!(v{index}, 1);\n"))
        .collect();
    let body =
        format!("fn t() {{\nfor x in 0..2 {{\n{rows}}}\nfor y in 0..3 {{\nh(y);\n}}\nh(1);\n}}");
    super::INPUT_READS.with(|count| count.set(0));
    for line in 2..32 {
        let read = literal_range_inputs_at(&body, line);
        assert!(
            read.is_some_and(|read| read.varies("x") && read.varies("v29") && !read.varies("y")),
            "{line}"
        );
    }
    assert_eq!(super::INPUT_READS.with(std::cell::Cell::get), 1);
    let second = literal_range_inputs_at(&body, 34);
    assert!(second.is_some_and(|read| read.varies("y") && !read.varies("x")));
    assert!(literal_range_inputs_at(&body, 36).is_none());
    let other = literal_range_inputs_at("fn t() {\nfor z in 0..2 {\nh(z);\n}\n}", 2);
    assert!(other.is_some_and(|read| read.varies("z") && !read.varies("x")));
}
