#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::argument_fold"))]
use super::*;

const FILE: &str = "fn level(text: &str) -> u32 {\n    text.parse().unwrap()\n}\n";

fn fold(file: &str, body: &str, argument: &str) -> Option<String> {
    folded_parse_call(body, argument, FoldScope::of_source(file, 1))
}

const BODY: &str = "fn t() {\n    let _ = bucket(level(\"10\"));\n}";

#[test]
fn a_unique_unwrapped_parse_helper_folds_a_digit_literal() {
    assert_eq!(fold(FILE, BODY, "level(\"10\")").as_deref(), Some("10"));
    assert_eq!(
        fold(FILE, BODY, " level ( \"007\" ) ").as_deref(),
        Some("7")
    );
    for helper in [
        "fn level(text: &str) -> u32 { text.parse::<u32>().unwrap() }\n",
        "pub fn level(text: &str) -> u32 { text.parse().expect(\"a number\") }\n",
        "pub(crate) fn level(text: &str) -> u32 { text.parse::<u32>().expect(\"n\") }\n",
        "fn level(text: &str) -> usize { text.parse().unwrap() }\n",
    ] {
        assert_eq!(
            fold(helper, BODY, "level(\"10\")").as_deref(),
            Some("10"),
            "{helper}"
        );
    }
}

#[test]
fn a_helper_that_is_not_the_closed_unwrapped_parse_does_not_fold() {
    for helper in [
        // A second definition makes the callee ambiguous.
        "fn level(text: &str) -> u32 { text.parse().unwrap() }\nfn level(text: &str) -> u32 { 99 }\n",
        "fn level(text: &str) -> u32 { text.parse().unwrap() }\nmod other {\n    pub fn level(text: &str) -> u32 { 99 }\n}\n",
        // A shadowing copy in the test's own module, which the outer one would hide.
        "use super::*;\nfn level(text: &str) -> u32 { text.parse().unwrap() }\nmod inner {\n    use super::*;\n    fn level(text: &str) -> u32 { text.parse::<u32>().unwrap() + 5 }\n}\n",
        // The result is not a bare unwrapped parse.
        "fn level(text: &str) -> u32 { text.parse().unwrap_or(0) }\n",
        "fn level(text: &str) -> u32 { text.trim().parse().unwrap() }\n",
        "fn level(text: &str) -> u32 { text.parse().unwrap() + 1 }\n",
        "fn level(text: &str) -> u32 { text.parse::<u64>().unwrap() as u32 }\n",
        "fn level(text: &str) -> u32 { text.parse::<u64>().unwrap() }\n",
        "fn level(text: &str) -> u32 { other.parse().unwrap() }\n",
        "fn level(text: &str) -> u32 { text.parse().expect(&message()) }\n",
        "fn level(text: &str) -> u32 { let n = text.parse().unwrap(); n }\n",
        "fn level(text: &str) -> u32 { text.parse().unwrap(); }\n",
        "fn level(text: &str) -> u32 { if text.is_empty() { 0 } else { text.parse().unwrap() } }\n",
        // The signature is not one `&str` parameter and an integer result.
        "fn level(text: &str) -> Result<u32, std::num::ParseIntError> { text.parse() }\n",
        "fn level(text: &str) -> Option<u32> { text.parse().ok() }\n",
        "fn level(text: &str) -> String { text.parse().unwrap() }\n",
        "fn level(text: String) -> u32 { text.parse().unwrap() }\n",
        "fn level(text: &str, extra: u32) -> u32 { text.parse().unwrap() }\n",
        "fn level() -> u32 { 10 }\n",
        "fn level<T>(text: &str) -> u32 { text.parse().unwrap() }\n",
        "fn level(text: &str) { text.parse().unwrap() }\n",
        // A qualifier, attribute, import or associated block changes the callee.
        "async fn level(text: &str) -> u32 { text.parse().unwrap() }\n",
        "const fn level(text: &str) -> u32 { text.parse().unwrap() }\n",
        "unsafe fn level(text: &str) -> u32 { text.parse().unwrap() }\n",
        "#[cfg(feature = \"x\")]\nfn level(text: &str) -> u32 { text.parse().unwrap() }\n",
        "use other::level;\nfn level(text: &str) -> u32 { text.parse().unwrap() }\n",
        "impl Rates {\n    fn level(text: &str) -> u32 { text.parse().unwrap() }\n}\n",
        "// fn level(text: &str) -> u32 { text.parse().unwrap() }\n",
        "fn levels(text: &str) -> u32 { text.parse().unwrap() }\n",
    ] {
        assert_eq!(fold(helper, BODY, "level(\"10\")"), None, "{helper}");
    }
}

#[test]
fn an_item_or_type_that_shadows_the_helper_or_its_return_type_does_not_fold() {
    let helper = "fn level(text: &str) -> u32 { text.parse().unwrap() }\n";
    for extra in [
        // A function-pointer const or static of the helper's name.
        "const level: fn(&str) -> u32 = other;\n",
        "static level: fn(&str) -> u32 = other;\n",
        "static mut level: fn(&str) -> u32 = other;\n",
        "mod level {}\n",
        // A second declaration the exact spelling `fn level` does not see.
        "fn  level(text: &str) -> u32 { 99 }\n",
        "fn\tlevel(text: &str) -> u32 { 99 }\n",
        "fn\nlevel(text: &str) -> u32 { 99 }\n",
        // A local type that stands in for the integer type.
        "type u32 = u8;\n",
        "struct u32;\n",
        "use other::Small as u32;\n",
        // Raw identifiers name the same item but split the token scan.
        "fn r#level(text: &str) -> u32 { 99 }\n",
        "const r#level: fn(&str) -> u32 = other;\n",
        "type r#u32 = u8;\n",
        // A comment between the keyword and the name is masked away.
        "fn /* c */ level(text: &str) -> u32 { 99 }\n",
    ] {
        let file = format!("{helper}{extra}");
        assert_eq!(fold(&file, BODY, "level(\"10\")"), None, "{extra}");
    }
    let alias = "type u32 = u8;\nfn level(text: &str) -> u32 { text.parse().unwrap() }\n";
    assert_eq!(fold(alias, BODY, "level(\"256\")"), None);
    assert_eq!(fold(FILE, BODY, "level(\"10\")").as_deref(), Some("10"));
}

#[test]
fn a_literal_the_parse_would_reject_or_the_evaluator_cannot_hold_does_not_fold() {
    for argument in [
        "level(\"-3\")",
        "level(\"+3\")",
        "level(\" 3\")",
        "level(\"3 \")",
        "level(\"1_0\")",
        "level(\"1.5\")",
        "level(\"0x10\")",
        "level(\"\")",
        "level(\"ten\")",
        "level(\"10\", \"11\")",
        "level(10)",
        "level(text)",
        "level(r\"10\")",
        "level(\"10\").max(3)",
        "level(\"10\") + 1",
        "other::level(\"10\")",
        "level(\"2147483647\")",
        "level(\"99999999999999999999999999999999999999999\")",
    ] {
        assert_eq!(fold(FILE, BODY, argument), None, "`{argument}`");
    }
    let narrow = "fn level(text: &str) -> u8 { text.parse().unwrap() }\n";
    assert_eq!(fold(narrow, BODY, "level(\"255\")").as_deref(), Some("255"));
    assert_eq!(
        fold(narrow, BODY, "level(\"256\")"),
        None,
        "unwrap would panic"
    );
}

#[test]
fn a_helper_name_the_test_rebinds_or_cannot_see_does_not_fold() {
    let rebound = "fn t() {\n    let level = |s: &str| 3;\n    let _ = bucket(level(\"10\"));\n}";
    assert_eq!(fold(FILE, rebound, "level(\"10\")"), None);
    let nested = format!("{FILE}fn t() {{\n    fn level(s: &str) -> u32 {{ 3 }}\n}}\n");
    assert_eq!(fold(&nested, BODY, "level(\"10\")"), None);
    let sibling =
        "mod other {\n    fn level(text: &str) -> u32 { text.parse().unwrap() }\n}\nfn t() {}\n";
    assert_eq!(fold(sibling, BODY, "level(\"10\")"), None);
    assert_eq!(
        folded_parse_call(BODY, "level(\"10\")", FoldScope::default()),
        None,
        "a test file the index does not hold"
    );
}
