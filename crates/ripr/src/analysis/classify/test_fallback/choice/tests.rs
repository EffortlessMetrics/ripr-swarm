use super::super::super::owner_value_sink::parse_expression;
use super::ChoiceOutcomes;

/// Whether the condition `n > 10` of `body` separates `value` read with `own`.
/// `None` when the outcomes of the condition are not read.
fn separates(body: &str, value: &str, own: &str) -> Option<bool> {
    let text = format!("pub fn find(n: i32) -> Out {{\n{body}\n}}");
    let at = text.lines().position(|line| line.contains("n > 10"))?;
    let (value, own) = (parse_expression(value)?, parse_expression(own)?);
    Some(ChoiceOutcomes::read(&text, at)?.separates(&value, &own))
}

const FIND: &str = "    if n > 10 {\n        return Some(5);\n    }\n    None";

#[test]
fn a_result_that_differs_from_the_fallback_separates() {
    for (body, value, own) in [
        (FIND, "find(10).unwrap_or(0)", "0"),
        (FIND, "app::find(10).unwrap_or_else(|| 0)", "0"),
        (FIND, "find(10).map(|v| v + 1).unwrap_or(0)", "0"),
        (
            "    if n > 10 { Ok(true) } else { Err(E::Low) }",
            "find(10).unwrap_or(false)",
            "false",
        ),
        (
            "    if n > 10 {\n        return Err(E::High);\n    }\n    Ok(n)",
            "find(10).err().unwrap_or(E::Low)",
            "E::Low",
        ),
        (
            "    if n > 10 {\n        return Some(n);\n    }\n    None",
            "find(10).unwrap_or(0)",
            "0",
        ),
        (
            "    if n < 0 {\n        return Some(0);\n    }\n    if n > 10 {\n        return Some(5);\n    }\n    None",
            "find(10).unwrap_or(0)",
            "0",
        ),
    ] {
        assert_eq!(separates(body, value, own), Some(true), "{body} {value}");
    }
}

#[test]
fn a_result_that_may_equal_the_fallback_does_not() {
    for (body, value, own) in [
        (FIND, "find(10).unwrap_or(5)", "5"),
        (FIND, "find(10).map(|v| v - 5).unwrap_or(0)", "0"),
        (FIND, "find(10).map(|v| shift(v)).unwrap_or(0)", "0"),
        (FIND, "find(10).unwrap_or(ZERO)", "ZERO"),
        (FIND, "other(10).unwrap_or(0)", "0"),
        (
            "    if n > 10 {\n        return Err(E::High);\n    }\n    Err(E::Low)",
            "find(10).unwrap_or(0)",
            "0",
        ),
        (
            "    if n > 10 {\n        return Some(0);\n    }\n    None",
            "find(10).unwrap_or(0)",
            "0",
        ),
        (
            "    if n > 10 {\n        return Some(5);\n    }\n    if n > 5 {\n        return Some(5);\n    }\n    None",
            "find(10).unwrap_or(0)",
            "0",
        ),
        (
            "    if n > 10 {\n        return Some(n);\n    }\n    None",
            "find(0).unwrap_or(0)",
            "0",
        ),
        (
            "    if n > 10 {\n        return Some(size(n));\n    }\n    None",
            "find(10).unwrap_or(0)",
            "0",
        ),
    ] {
        assert_eq!(separates(body, value, own), Some(false), "{body} {value}");
    }
}

#[test]
fn a_function_with_an_unread_exit_gives_no_answer() {
    for body in [
        "    if n > 10 {\n        log(n);\n    }\n    None",
        "    if n > 10 {\n        return Some(5);\n    }\n    probe(n)?;\n    None",
        "    for _ in 0..n {\n        if n > 10 {\n            return Some(5);\n        }\n    }\n    None",
        "    if n > 10 {\n        return Some(5);\n    }\n    bail!(\"low\")",
        "    if n > 10 {\n        return lookup(n);\n    }\n    None",
    ] {
        assert_eq!(
            separates(body, "find(10).unwrap_or(0)", "0"),
            None,
            "{body}"
        );
    }
}
