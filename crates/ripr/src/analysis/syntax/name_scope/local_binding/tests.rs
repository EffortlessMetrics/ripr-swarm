#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::every_mention_bound_locally_in_tree;
use crate::analysis::syntax::ra::LineIndex;
use ra_ap_syntax::{Edition, SourceFile};

/// Reads `source` (whose test `t` is declared on line 2) for `dt`.
fn bound(source: &str) -> bool {
    let parse = SourceFile::parse(source, Edition::Edition2024);
    let tree = parse.tree();
    let lines = LineIndex::new(source);
    every_mention_bound_locally_in_tree(&tree, Some(&[]), &lines, 2, "t", "dt")
}

#[test]
fn local_bindings_of_the_name_settle_every_mention() {
    let cases = [
        (
            "closure binding",
            "let dt = |x: i32| x + 1;\n    assert_eq!(dt(100), 101);",
            true,
        ),
        (
            "let alias of another function",
            "let dt = other;\n    dt(1);",
            true,
        ),
        (
            "nested fn",
            "fn dt(x: i32) -> i32 { x }\n    assert!(dt(1) > 0);",
            true,
        ),
        (
            "closure parameter",
            "let apply = |dt: fn(i32) -> i32| dt(1);\n    apply(other);",
            true,
        ),
        (
            "tuple pattern",
            "let (a, dt) = (1, other);\n    dt(a);",
            true,
        ),
        (
            "value mention after the binding",
            "let dt = other;\n    let f = dt;\n    f(1);",
            true,
        ),
        (
            "call before the binding",
            "dt(1);\n    let dt = other;\n    dt(2);",
            false,
        ),
        (
            "call in the binding's own initializer",
            "let dt = |x: i32| dt(x) + 1;\n    dt(1);",
            false,
        ),
        (
            "call after the binding's block",
            "{ let dt = other; dt(1); }\n    dt(2);",
            false,
        ),
        (
            "qualified call",
            "let dt = other;\n    super::dt(1);",
            false,
        ),
        (
            "qualified call inside a std macro",
            "let dt = other;\n    assert_eq!(crate::dt(1), 2);",
            false,
        ),
        (
            "path prefix inside a std macro",
            "let dt = other;\n    assert_eq!(dt(1), dt::ONE);",
            true,
        ),
        (
            "block import beside the binding",
            "let dt = other;\n    { use super::dt; dt(1); }",
            false,
        ),
        (
            "block glob",
            "let dt = other;\n    { use super::*; dt(1); }",
            false,
        ),
        (
            "match arm binder",
            "match Some(other) { Some(dt) => dt(1), None => 0 };",
            true,
        ),
        (
            "match guard reads the arm binder",
            "match Some(other) { Some(dt) if dt(1) > 0 => 1, _ => 0 };",
            true,
        ),
        (
            "match scrutinee before the arm binder",
            "match dt(1) { dt => dt };",
            false,
        ),
        (
            "call in a sibling arm",
            "match Some(other) { Some(dt) => dt(1), None => dt(2) };",
            false,
        ),
        ("for binder", "for dt in [other] { dt(1); }", true),
        (
            "for iterator before the binder",
            "for dt in [dt(1)] { drop(dt); }",
            false,
        ),
        (
            "call after the for loop",
            "for dt in [other] { dt(1); }\n    dt(2);",
            false,
        ),
        (
            "if let binder",
            "if let Some(dt) = Some(other) { dt(1); }",
            true,
        ),
        (
            "if let chain",
            "if let Some(dt) = Some(other) && dt(1) > 0 {}",
            true,
        ),
        (
            "if let scrutinee",
            "if let Some(dt) = Some(dt(1)) { drop(dt); }",
            false,
        ),
        (
            "call in the if let else branch",
            "if let Some(dt) = Some(other) { dt(1); } else { dt(2); }",
            false,
        ),
        (
            "while let binder",
            "while let Some(dt) = next() { dt(1); }",
            true,
        ),
        (
            "call after the while let loop",
            "while let Some(dt) = next() { dt(1); }\n    dt(2);",
            false,
        ),
        (
            "non-std macro",
            "let dt = other;\n    check!(dt(1));",
            false,
        ),
        ("no mention", "assert!(true);", false),
        (
            "cfg-gated binding",
            "#[cfg(test)]\n    let dt = other;\n    dt(1);",
            false,
        ),
        (
            "nested fn body sees no outer let",
            "let dt = other;\n    fn inner() -> i32 { dt(1) }",
            false,
        ),
        ("method call only", "let s = S;\n    s.dt();", false),
        (
            "import inside a macro operand block",
            "let dt = |x: i32| x + 1;\n    assert_eq!({ use super::{dt}; dt(100) }, 90);",
            false,
        ),
        (
            "nested macro in an assertion operand",
            "let dt = |x: i32| x;\n    assert_eq!(route!(dt(1)), 2);",
            false,
        ),
        (
            "inequality in an assertion operand",
            "let dt = |x: i32| x;\n    assert!(dt(1) != 2);",
            true,
        ),
        (
            "named field pattern",
            "let Pair { callback: dt } = Pair { callback: other };\n    assert_eq!(dt(1), 1);",
            true,
        ),
        ("reference pattern", "let &dt = &other;\n    dt(1);", true),
        ("slice pattern", "let [dt] = [other];\n    dt(1);", true),
        (
            "shorthand field pattern",
            "let Pair { dt } = Pair { dt: other };\n    dt(1);",
            true,
        ),
    ];
    for (label, body, expected) in cases {
        let source = format!("fn other(x: i32) -> i32 {{ x }}\nfn t() {{\n    {body}\n}}\n");
        assert_eq!(bound(&source), expected, "{label}");
    }
}

#[test]
fn a_generated_body_is_read_from_its_expanded_fragment() {
    let file = SourceFile::parse("macro_rules! case { () => {}; }\n", Edition::Edition2024).tree();
    let read = |body: &str| {
        let fragment = SourceFile::parse(body, Edition::Edition2024).tree();
        super::every_mention_bound_locally_in_fragment(&file, Some(&[]), &fragment, "dt")
    };
    assert!(read(
        "#[test]\nfn t() {\n    let dt = |x: u32| x;\n    assert_eq!(dt(9), 9);\n}\n"
    ));
    assert!(!read("#[test]\nfn t() {\n    assert_eq!(dt(9), 9);\n}\n"));
    assert!(!read("fn t() { let dt = other; dt(1); }\nfn u() {}\n"));
}

#[test]
fn a_std_macro_redefined_in_the_file_is_not_settled() {
    let source = "fn other(x: i32) -> i32 { x }\nfn t() {\n    let dt = other;\n    assert!(dt(1) > 0);\n}\nmacro_rules! assert { ($e:expr) => {}; }\n";
    assert!(!bound(source));
    let unknown_chain = SourceFile::parse(source, ra_ap_syntax::Edition::Edition2024).tree();
    let lines = LineIndex::new(source);
    assert!(!every_mention_bound_locally_in_tree(
        &unknown_chain,
        None,
        &lines,
        2,
        "t",
        "dt"
    ));
}
