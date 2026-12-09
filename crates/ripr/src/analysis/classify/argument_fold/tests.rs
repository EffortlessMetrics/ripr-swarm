#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::argument_fold"))]
use super::*;

fn fold(body: &str, argument: &str) -> Option<String> {
    folded_argument(body, argument, FoldScope::default())
}

fn fold_in(file: &str, body: &str, argument: &str) -> Option<String> {
    fold_at(file, 1, body, argument)
}

fn fold_at(file: &str, test_line: usize, body: &str, argument: &str) -> Option<String> {
    folded_argument(body, argument, FoldScope::of_source(file, test_line))
}

#[test]
fn arithmetic_over_a_single_literal_binding_folds() {
    let calls = "score(base + 1); score(base * 2); score((base + 1) * 2); score(base-1); score(2 + 3); score(base + 2 * 3);";
    let body = format!("fn t() {{\n    let base = 9;\n    {calls}\n}}");
    assert_eq!(fold(&body, "base + 1").as_deref(), Some("10"));
    assert_eq!(fold(&body, "base * 2").as_deref(), Some("18"));
    assert_eq!(fold(&body, "(base + 1) * 2").as_deref(), Some("20"));
    assert_eq!(fold(&body, "base-1").as_deref(), Some("8"));
    assert_eq!(fold(&body, "2 + 3"), None, "literals alone name no binding");
    assert_eq!(fold(&body, "base + 2 * 3").as_deref(), Some("15"));
    assert_eq!(
        fold(&body, "base + 7"),
        None,
        "an argument the body never writes"
    );
}

#[test]
fn two_bindings_fold_together() {
    let body = "fn t() {\n    let width = 4;\n    let height = 5;\n    let _ = score(width * height); let _ = score(width * width);\n}";
    assert_eq!(fold(body, "width * height").as_deref(), Some("20"));
    assert_eq!(fold(body, "width * width").as_deref(), Some("16"));
}

#[test]
fn a_binding_that_may_hold_another_value_does_not_fold() {
    let mutable = "fn t() {\n    let mut base = 9;\n    base += 1;\n    score(base + 1);\n}";
    assert_eq!(fold(mutable, "base + 1"), None);
    let shadowed = "fn t() {\n    let base = 9;\n    let base = base + 5;\n    score(base + 1);\n}";
    assert_eq!(fold(shadowed, "base + 1"), None);
    let looped =
        "fn t() {\n    let base = 9;\n    for base in 0..3 {\n        score(base + 1);\n    }\n}";
    assert_eq!(fold(looped, "base + 1"), None);
    let closure = "fn t() {\n    let base = 9;\n    let f = |base: u32| score(base + 1);\n}";
    assert_eq!(fold(closure, "base + 1"), None);
    let pattern = "fn t() {\n    let base = 9;\n    if let Some(base) = lookup() {\n        score(base + 1);\n    }\n}";
    assert_eq!(fold(pattern, "base + 1"), None);
    let later = "fn t() {\n    assert!(score(base + 1));\n    let base = 9;\n}";
    assert_eq!(fold(later, "base + 1"), None, "the let follows the call");
    let assigned = "fn t() {\n    let base = 9;\n    base = 3;\n    score(base + 1);\n}";
    assert_eq!(fold(assigned, "base + 1"), None);
}

#[test]
fn an_operand_that_is_not_a_plain_decimal_binding_does_not_fold() {
    let body = "fn t() {\n    let base = 9;\n    let name = \"ab\";\n    let ratio = 1.5;\n    let sum = base + 1;\n    let big = 9u32;\n}";
    assert_eq!(fold(body, "name + 1"), None);
    assert_eq!(fold(body, "ratio + 1"), None);
    assert_eq!(fold(body, "sum + 1"), None);
    assert_eq!(fold(body, "big + 1"), None);
    assert_eq!(fold(body, "unbound + 1"), None);
    assert_eq!(fold(body, "base + unbound"), None);
}

#[test]
fn a_call_a_cast_or_a_method_around_the_operands_does_not_fold() {
    let body = "fn t() {\n    let base = 9;\n}";
    for argument in [
        "load(base) + 1",
        "base.max(3) + 1",
        "base as u8 + 1",
        "base + 1u32",
        "base + 1_0",
        "base + 1.5",
        "base + helper!()",
        "&base",
        "[base; 2]",
        "-base",
        "",
    ] {
        assert_eq!(fold(body, argument), None, "`{argument}`");
    }
}

#[test]
fn arithmetic_that_does_not_stay_exact_does_not_fold() {
    let body = "fn t() {\n    let base = 9;\n    let zero = 0;\n    let huge = 2147483647;\n}";
    assert_eq!(fold(body, "base - 10"), None, "underflow");
    assert_eq!(fold(body, "base / zero"), None, "division by zero");
    assert_eq!(fold(body, "huge + 1"), None, "past the evaluator's bound");
}

#[test]
fn a_body_that_does_not_parse_folds_nothing() {
    assert_eq!(fold("fn t() { let base = 9; ", "base + 1"), None);
}

const FILE: &str = "pub const BASE: u32 = 9;\nconst WIDE: u64 = 4000000000;\nfn big() -> u32 {\n    10\n}\nfn small() -> u64 { 9 }\n";

#[test]
fn a_file_const_and_a_nullary_literal_helper_fold() {
    let body = "fn t() {\n    let n = 3;\n    score(big() * n);\n}";
    assert_eq!(fold_in(FILE, body, "BASE + 1").as_deref(), Some("10"));
    assert_eq!(fold_in(FILE, body, "BASE").as_deref(), Some("9"));
    assert_eq!(fold_in(FILE, body, "big()").as_deref(), Some("10"));
    assert_eq!(fold_in(FILE, body, "small( ) + 1").as_deref(), Some("10"));
    assert_eq!(fold_in(FILE, body, "big() - BASE").as_deref(), Some("1"));
    assert_eq!(fold_in(FILE, body, "big() * n").as_deref(), Some("30"));
}

#[test]
fn a_name_the_file_does_not_pin_down_does_not_fold() {
    let body = "fn t() {}";
    for (file, argument) in [
        ("const BASE: u32 = 9;\nconst BASE: u32 = 14;\n", "BASE + 1"),
        ("const BASE: u32 = 4 + 5;\n", "BASE + 1"),
        ("static mut BASE: u32 = 9;\n", "BASE + 1"),
        ("use other::BASE;\nconst BASE: u32 = 9;\n", "BASE + 1"),
        ("const BASE: &str = \"9\";\n", "BASE + 1"),
        ("const OTHER: u32 = 9;\n", "BASE + 1"),
        ("fn big() -> u32 { 10 }\nfn big() -> u32 { 15 }\n", "big()"),
        (
            "mod a { pub fn big() -> u32 { 10 } }\nfn big() -> u32 { 15 }\n",
            "big()",
        ),
        ("use other::big;\nfn big() -> u32 { 10 }\n", "big()"),
        ("fn big() -> u32 { 10 + extra() }\n", "big()"),
        ("fn big() -> u32 { let x = 10; x }\n", "big()"),
        ("fn big(extra: u32) -> u32 { 10 }\n", "big()"),
        ("fn big<T>() -> u32 { 10 }\n", "big()"),
        ("fn big() -> String { 10 }\n", "big()"),
        ("fn big() -> u32 { 1_0 }\n", "big()"),
        ("fn big() -> u32 { 10u32 }\n", "big()"),
        ("impl Rates {\n    fn big() -> u32 { 10 }\n}\n", "big()"),
        ("trait Rates {\n    fn big() -> u32 { 10 }\n}\n", "big()"),
        ("// fn big() -> u32 { 10 }\n", "big()"),
        ("fn bigger() -> u32 { 10 }\n", "big()"),
        ("fn big() -> u32 { 10 }\n", "big(1)"),
        ("fn big() -> u32 { 10 }\n", "BIG()"),
        ("const WIDE: u64 = 4000000000;\n", "WIDE + 1"),
    ] {
        assert_eq!(
            fold_in(file, body, argument),
            None,
            "`{argument}` in `{file}`"
        );
    }
    assert_eq!(
        fold(body, "BASE + 1"),
        None,
        "no file scope reads no constants"
    );
    assert_eq!(fold(body, "big()"), None, "no file scope reads no helpers");
}

#[test]
fn a_helper_or_constant_the_test_may_rebind_does_not_fold() {
    let shadowed = "fn t() {\n    let big = || 15;\n    score(big());\n}";
    assert_eq!(fold_in(FILE, shadowed, "big()"), None, "a local closure");
    let nested = "fn t() {\n    fn big() -> u32 { 15 }\n}";
    let file = format!("{FILE}{nested}");
    assert_eq!(
        fold_in(&file, nested, "big()"),
        None,
        "a second declaration"
    );
    let inner_const = "fn t() {\n    const BASE: u32 = 14;\n}";
    let file = format!("{FILE}{inner_const}");
    assert_eq!(fold_in(&file, inner_const, "BASE + 1"), None);
}

#[test]
fn a_method_call_a_path_or_a_cast_around_a_helper_does_not_fold() {
    let body = "fn t() {}";
    for argument in [
        "Self::big()",
        "rates::big()",
        "x.big()",
        "big() as u8",
        "&big()",
        "big()?",
    ] {
        assert_eq!(fold_in(FILE, body, argument), None, "`{argument}`");
    }
}

#[test]
fn a_declaration_the_test_cannot_see_does_not_fold() {
    let body = "fn t() {}";
    // Line numbers below count from the test's `#[test]` line.
    let parent = "const BASE: u32 = 9;\nfn big() -> u32 { 10 }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn t() {}\n}\n";
    assert_eq!(fold_at(parent, 6, body, "BASE + 1").as_deref(), Some("10"));
    assert_eq!(fold_at(parent, 6, body, "big()").as_deref(), Some("10"));
    // A sibling module's item is not in scope at the test.
    let sibling = "mod hidden {\n    pub const BASE: u32 = 9;\n    pub fn big() -> u32 { 10 }\n}\nmod tests {\n    use super::*;\n    #[test]\n    fn t() {}\n}\n";
    assert_eq!(fold_at(sibling, 7, body, "BASE + 1"), None);
    assert_eq!(fold_at(sibling, 7, body, "big()"), None);
    // A glob of another module may bind the name instead of the parent's.
    let glob = parent.replace(
        "use super::*;",
        "use super::*;\n    use crate::external::*;",
    );
    assert_eq!(fold_at(&glob, 7, body, "BASE + 1"), None);
    assert_eq!(fold_at(&glob, 7, body, "big()"), None);
    // Without `use super::*` the parent's item is not imported at all.
    let bare = parent.replace("    use super::*;\n", "    use crate::external::*;\n");
    assert_eq!(fold_at(&bare, 6, body, "BASE + 1"), None);
    // Two modules down needs a path the fold does not read.
    let deep = "const BASE: u32 = 9;\nmod a {\n    mod tests {\n        use super::*;\n        #[test]\n        fn t() {}\n    }\n}\n";
    assert_eq!(fold_at(deep, 5, body, "BASE + 1"), None);
    // An item inside another function is not in scope either.
    let inner = "fn other() {\n    const BASE: u32 = 9;\n}\n#[test]\nfn t() {}\n";
    assert_eq!(fold_at(inner, 4, body, "BASE + 1"), None);
    // A declaration in the test's own module wins over any glob.
    let own = "mod tests {\n    use crate::external::*;\n    const BASE: u32 = 9;\n    #[test]\n    fn t() {}\n}\n";
    assert_eq!(fold_at(own, 4, body, "BASE + 1").as_deref(), Some("10"));
    // A file with no position for the test reads nothing.
    assert_eq!(fold_at(parent, 0, body, "BASE + 1"), None);
    assert_eq!(fold_at(parent, 99, body, "BASE + 1"), None);
}

#[test]
fn a_hop_argument_folds_only_over_readable_caller_parameters() {
    let read = |name: &str| match name {
        "items" => Some("3".to_string()),
        "big" => Some("2000000000".to_string()),
        "text" => Some("\"3\"".to_string()),
        _ => None,
    };
    let fold = |argument: &str| folded_hop_argument(argument, read);
    assert_eq!(fold("items * 10").as_deref(), Some("30"));
    assert_eq!(fold("(items + 1) * 2").as_deref(), Some("8"));
    assert_eq!(fold("items - 3 + items").as_deref(), Some("3"));
    for refused in [
        "10 * 3",
        "items - 4",
        "items / (items - 3)",
        "big * 2",
        "-items",
        "items * 10u32",
        "items * 1_0",
        "items.pow(2)",
        "items as u8",
        "items * other",
        "items * LIMIT",
        "text + 1",
        "items(2)",
        "items * f(1)",
        "",
    ] {
        assert_eq!(fold(refused), None, "{refused}");
    }
}
