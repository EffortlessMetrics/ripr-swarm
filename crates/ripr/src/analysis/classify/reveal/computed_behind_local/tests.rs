#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]
use super::{Sides, template_pieces};

/// The value of a name bound once by `let name = value;`, as the shared
/// reader gives it: strings masked.
fn bound_once(body: &str, name: &str) -> Option<String> {
    let start = format!("let {name} = ");
    let (_, rest) = body.split_once(&start)?;
    let value = rest.split_once(";\n")?.0;
    Some(crate::analysis::extract::mask_comments_and_strings(value))
}

fn compares_with_itself(lines: &str, assertion: &str) -> bool {
    let body = format!("fn a() {{\n{lines}\n{assertion};\n}}\n");
    Sides {
        test_body: &body,
        owner: "label",
        free_owner: true,
        reaches_owner: &|_, called| called == "first",
        operand_value: &|name| bound_once(&body, name),
    }
    .both_come_from_owner(assertion)
}

#[test]
fn an_owner_value_behind_a_local_a_template_or_a_closure_is_seen() {
    for (lines, assertion) in [
        ("let want = first();", "assert_eq!(label(1), want)"),
        (
            "let want = first();\nlet got = label(1);",
            "assert_eq!(got, want)",
        ),
        (
            "let k = label(1);",
            "assert_eq!(label(1), format!(\"{k}\"))",
        ),
        (
            "let k = label(1);",
            "assert_eq!(label(1), format!(\"{}\", k))",
        ),
        (
            "let k = label(1);\nlet want = format!(\"{k}\");",
            "assert_eq!(label(1), want)",
        ),
        ("", "assert_eq!(label(1), format!(\"{}\", label(1)))"),
        ("", "assert_eq!(format!(\"{x}\", x = first()), label(1))"),
        (
            "let f = |n| label(n);",
            "assert_eq!(label(1), format!(\"{}\", f(1)))",
        ),
        (
            "let mut k = label(2);\nk.pop();",
            "assert_eq!(label(1), format!(\"{k}{}\", 1))",
        ),
        (
            "let want = first();",
            "assert_eq!(label(1).size, want.size)",
        ),
    ] {
        assert!(
            compares_with_itself(lines, assertion),
            "{lines} {assertion}"
        );
    }
}

#[test]
fn a_value_of_the_tests_own_is_not_the_owners() {
    for (lines, assertion) in [
        ("", "assert_eq!(label(1), \"item-1\")"),
        ("let n = 1;", "assert_eq!(label(n), format!(\"item-{n}\"))"),
        (
            "let want = format!(\"item-{}\", 1);",
            "assert_eq!(label(1), want)",
        ),
        ("let want = other();", "assert_eq!(label(1), want)"),
        // The template's own text pins what the owner adds around it.
        (
            "let k = label(1);",
            "assert_eq!(label(2), format!(\"{k}-again\"))",
        ),
        (
            "let k = tail();",
            "assert_eq!(label(1), format!(\"{}{k}\", \"item-\"))",
        ),
        (
            "let k = label(1);",
            "assert_eq!(other(1), format!(\"{k}\"))",
        ),
    ] {
        assert!(
            !compares_with_itself(lines, assertion),
            "{lines} {assertion}"
        );
    }
}

#[test]
fn only_templates_without_text_of_their_own_are_taken_apart() {
    for (expression, expected) in [
        ("format!(\"{k}\")", Some(vec!["k"])),
        ("format!(\"{k:>4}{}\", n + 1)", Some(vec!["n + 1", "k"])),
        ("format!(\"{0}\", k)", Some(vec!["k"])),
        ("format!(\"{a}\", a = b)", Some(vec!["b"])),
        ("format!(\"-{k}\")", None),
        ("format!(\"{k} \")", None),
        ("format!(\"{{k}}\")", None),
        ("format!(\"{}\", \"item\")", None),
        ("println!(\"{k}\")", None),
        ("k", None),
    ] {
        let expected = expected.map(|pieces| pieces.into_iter().map(String::from).collect());
        assert_eq!(template_pieces(expression), expected, "{expression}");
    }
}
