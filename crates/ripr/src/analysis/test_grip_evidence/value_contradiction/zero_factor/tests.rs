#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::{every_call_zeroes_a_factor_of_the_product, is_zero_literal, owner_calls};
use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};

const OWNER: &str = "pub fn order_cost(unit: u64, qty: u64) -> u64 {\n    qty * unit\n}\n";

/// The reading for `owner` (changed from `before` to `after`) under a test
/// whose body is `test_body`.
fn reading(owner: &str, before: &str, after: &str, test_body: &str) -> Result<bool, String> {
    let source = format!(
        "{owner}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn pins() {{\n        {test_body}\n    }}\n}}\n"
    );
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "order_cost")
        .ok_or("owner function is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    if tests.is_empty() {
        return Err("the fixture's test is indexed".to_string());
    }
    Ok(every_call_zeroes_a_factor_of_the_product(
        owner, before, after, &tests,
    ))
}

fn swapped(test_body: &str) -> Result<bool, String> {
    reading(OWNER, "unit * qty", "qty * unit", test_body)
}

#[test]
fn a_zero_factor_at_every_call_is_read() -> Result<(), String> {
    for body in [
        "assert_eq!(order_cost(7, 0), 0);",
        "assert_eq!(order_cost(0, 7), 0);",
        "assert_eq!(order_cost(7, 0u64), 0);",
        "assert_eq!(order_cost(7, 0_u64), 0);",
        "assert_eq!(order_cost(7, 0x0), 0);",
        "assert_eq!(order_cost(7, 0,), 0);",
        "assert_eq!(super::order_cost(7, 0), 0);",
        "assert_eq!(crate::order_cost(7, 0), 0);",
        "let unit = 7; assert_eq!(order_cost(unit, 0), 0);",
        "for unit in [1, 2, 3] { assert_eq!(order_cost(unit, 0), 0); }",
        "for unit in 1..50 { assert_eq!(order_cost(unit, 0), 0, \"unit {unit}\"); }",
        "assert_eq!(order_cost(7, 0), 0); assert_eq!(order_cost(0, 9), 0);",
        "assert_eq!(order_cost(helper(3), 0), 0);",
        "// order_cost(7, 3) is covered elsewhere\n        assert_eq!(order_cost(7, 0), 0);",
        "assert_eq!(order_cost(7, 0), 0, \"order_cost(7, 3)\");",
    ] {
        assert!(swapped(body)?, "zero factor at every call: {body}");
    }
    Ok(())
}

#[test]
fn a_call_without_a_zero_factor_keeps_the_reading() -> Result<(), String> {
    for body in [
        "assert_eq!(order_cost(7, 3), 21);",
        "assert_eq!(order_cost(7, 0), 0); assert_eq!(order_cost(7, 3), 21);",
        "let qty = 0; assert_eq!(order_cost(7, qty), 0);",
        "assert_eq!(order_cost(7, 10), 70);",
        "assert_eq!(order_cost(7, 0 + 1), 7);",
        "assert_eq!(order_cost(7, zero()), 0);",
        "assert_eq!(order_cost(7, 0.0 as u64), 0);",
        "for qty in 0..3 { assert_eq!(order_cost(0 + 1, qty), qty); }",
    ] {
        assert!(!swapped(body)?, "no literal zero factor: {body}");
    }
    Ok(())
}

#[test]
fn a_mention_that_is_not_a_plain_call_keeps_the_reading() -> Result<(), String> {
    for body in [
        "let f = order_cost; assert_eq!(f(7, 0), 0);",
        "let order_cost = |a: u64, b: u64| a + b; assert_eq!(order_cost(7, 0), 7);",
        "fn order_cost(a: u64, b: u64) -> u64 { a + b } assert_eq!(order_cost(7, 0), 7);",
        "assert_eq!(shop.order_cost(7, 0), 0);",
        "assert_eq!(<u64 as Shop>::order_cost(7, 0), 0);",
        "assert_eq!(order_cost(7), 0);",
        "assert_eq!([(7, 0)].map(|(a, b)| order_cost(a, b)), [0]);",
    ] {
        assert!(
            !swapped(body)?,
            "not a plain call with a literal zero: {body}"
        );
    }
    Ok(())
}

#[test]
fn only_a_two_factor_product_of_plain_integer_parameters_is_read() -> Result<(), String> {
    let pin = "assert_eq!(order_cost(7, 0), 0);";
    for (owner, before, after) in [
        // A sum is not zero at a zero operand.
        (
            "pub fn order_cost(unit: u64, qty: u64) -> u64 {\n    qty + unit\n}\n",
            "unit + qty",
            "qty + unit",
        ),
        // The baseline was not a product, so the pin fails on it.
        (OWNER, "unit + qty", "qty * unit"),
        // Three factors: `unit * unit` may overflow before the zero is read.
        (
            "pub fn order_cost(unit: u64, qty: u64) -> u64 {\n    unit * unit * qty\n}\n",
            "qty * unit * unit",
            "unit * unit * qty",
        ),
        // The other factor is a call, which may do anything.
        (
            "pub fn order_cost(unit: u64, qty: u64) -> u64 {\n    qty * price(unit)\n}\n",
            "price(unit) * qty",
            "qty * price(unit)",
        ),
        // A float product is not zero at every other factor (`0.0 * NAN`).
        (
            "pub fn order_cost(unit: f64, qty: f64) -> f64 {\n    qty * unit\n}\n",
            "unit * qty",
            "qty * unit",
        ),
        // The zeroed name is rebound before the product.
        (
            "pub fn order_cost(unit: u64, qty: u64) -> u64 {\n    let qty = qty + 1;\n    qty * unit\n}\n",
            "unit * qty",
            "qty * unit",
        ),
        (
            "pub fn order_cost(unit: u64, mut qty: u64) -> u64 {\n    qty += 1;\n    qty * unit\n}\n",
            "unit * qty",
            "qty * unit",
        ),
        // A macro in the owner may rebind the name.
        (
            "pub fn order_cost(unit: u64, qty: u64) -> u64 {\n    bump!(qty);\n    qty * unit\n}\n",
            "unit * qty",
            "qty * unit",
        ),
        // The zeroed parameter is not a factor of the baseline.
        (
            "pub fn order_cost(unit: u64, qty: u64) -> u64 {\n    qty * unit\n}\n",
            "unit * unit",
            "qty * unit",
        ),
        // The product sits inside a larger expression.
        (
            "pub fn order_cost(unit: u64, qty: u64) -> u64 {\n    1 + qty * unit\n}\n",
            "1 + unit * qty",
            "1 + qty * unit",
        ),
    ] {
        assert!(
            !reading(owner, before, after, pin)?,
            "unread product: {before} -> {after} in {owner}"
        );
    }
    // The zeroed parameter is the first one here, and a literal is a factor.
    assert!(reading(
        "pub fn order_cost(unit: u64, qty: u64) -> u64 {\n    unit * 3\n}\n",
        "unit * 2",
        "unit * 3",
        "for qty in 1..5 { assert_eq!(order_cost(0, qty), 0); }",
    )?);
    Ok(())
}

#[test]
fn zero_literals_are_whole_integer_zeroes() {
    for zero in ["0", "0u8", "0_usize", "0x00", "0b0", "0o0", "00", "0i128"] {
        assert!(is_zero_literal(zero), "{zero}");
    }
    for other in [
        "", "1", "10", "0x10", "0.0", "0 + 1", "zero", "-0", "0u", "u8", "_",
    ] {
        assert!(!is_zero_literal(other), "{other}");
    }
}

#[test]
fn owner_mentions_are_read_from_code_only() {
    assert_eq!(
        owner_calls(
            "f(1, g(2, 3)); // f(9)\nlet s = \"f(8)\"; m::f(4,);",
            "f",
            false
        ),
        Some(vec![
            vec!["1".to_string(), "g(2, 3)".to_string()],
            vec!["4".to_string()],
        ])
    );
    assert_eq!(owner_calls("x.f(1)", "f", false), None);
    assert_eq!(owner_calls("f::<u8>(1)", "f", false), None);
    assert_eq!(owner_calls("let g = f;", "f", false), None);
    assert_eq!(
        owner_calls("xf(1); f2(1); af_(1)", "f", false),
        Some(Vec::new())
    );
}
