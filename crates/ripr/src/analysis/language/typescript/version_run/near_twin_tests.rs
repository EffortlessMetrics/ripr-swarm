//! Built-ins that agree on most inputs and differ on a few (#23393). The
//! expected values are the ones Node 22 gives.

use super::tests::{assert_values, read, unseen};
use super::*;

#[test]
fn a_built_in_with_a_near_twin_has_the_value_javascript_gives_it() {
    assert_values(
        r##"
        JSON.stringify({ a: [1, { b: "x" }], c: {}, d: [] }, null, 2) === '{\n  "a": [\n    1,\n    {\n      "b": "x"\n    }\n  ],\n  "c": {},\n  "d": []\n}' ~> true
        JSON.stringify([1, [2]], undefined, "--") === '[\n--1,\n--[\n----2\n--]\n]' ~> true
        JSON.stringify({ a: undefined }, null, 2) ~> "{}"
        JSON.stringify({ a: 1 }, null, 0) ~> "{\"a\":1}"
        JSON.stringify([[]], null, 1) === '[\n []\n]' ~> true
        JSON.stringify([1], null, 12).length ~> 15
        JSON.stringify([1], null, "123456789012").length ~> 15
        JSON.parse('{"a": [1, -2.5e1, true, null], "b": {"c": "x\\"y"}}').b.c.length ~> 3
        JSON.parse('{"a": [1, -2.5e1, true, null], "b": {}}') ~> { a: [1, -25, true, null], b: {} }
        JSON.parse(' [ ] ') ~> []
        JSON.parse('0') ~> 0
        JSON.parse('{"a":1,"a":2}') ~> { a: 2 }
        JSON.parse('"a\\/b"') ~> "a/b"
        JSON.parse(JSON.stringify({ a: [1, "b"] }, null, 4)) ~> { a: [1, "b"] }
        (1.5).toPrecision(3) ~> "1.50"
        (12.34).toPrecision(3) ~> "12.3"
        (1234.5).toPrecision(2) ~> "1.2e+3"
        (0.00001234).toPrecision(2) ~> "0.000012"
        (0.0000001234).toPrecision(2) ~> "1.2e-7"
        (-0.5).toPrecision(1) ~> "-0.5"
        (99.99).toPrecision(3) ~> "100"
        (0).toPrecision(3) ~> "0.00"
        (-0).toPrecision(2) ~> "0.0"
        (0).toPrecision(1) ~> "0"
        (123456).toPrecision(6) ~> "123456"
        (1e21).toPrecision(3) ~> "1.00e+21"
        (0.1).toPrecision(17) ~> "0.10000000000000001"
        (100).toPrecision(1) ~> "1e+2"
        parseInt("0x1f") ~> 31
        parseInt("0x1f", 16) ~> 31
        parseInt("0X1F") ~> 31
        parseInt("0x1f", 10) ~> 0
        parseInt("-0x10") ~> -16
        parseInt("0x") ~> NaN
        parseInt("0xg") ~> NaN
        BigInt(7) % 4n ~> 3n
        BigInt(-0) === 0n ~> true
        BigInt("12") * 2n ~> 24n
        "aB".toLocaleUpperCase() ~> "AB"
        "aB".toLocaleLowerCase() ~> "ab"
        "abab".replace(/(a)(b)/g, "$2$1") ~> "baba"
        "abab".replace(/(a)(b)/g, "$2-$3-$0") ~> "b-$3-$0b-$3-$0"
        "ab".replace(/(a)(x)?/, "[$2]") ~> "[]b"
        "ab".replace(/(a)(x)?/, (m, a, x, at, all) => a + String(x) + at + all) ~> "aundefined0abb"
        "ab".replace(/(a)/, "$01$10") ~> "aa0b"
        "a1".replace(/(\w)(\d)/, "$$1$&") ~> "$1a1"
        "John Smith".replace(/(\w+)\s(\w+)/, "$2, $1") ~> "Smith, John"
        "ab".replace(/b/, "$1") ~> "a$1"
        Object.fromEntries([["a", 1], ["b", 2], ["a", 3]]) ~> { a: 3, b: 2 }
        Object.fromEntries(new Map([["x", 1]])) ~> { x: 1 }
        Object.fromEntries(new Map([["x", 1]]).entries()) ~> { x: 1 }
        Object.fromEntries(Object.entries({ a: 1, b: 2 }).map(([k, v]) => [v, k])) ~> { 1: "a", 2: "b" }
        [1, 2, 3, 4].findLast((n) => n % 2 === 1) ~> 3
        [1, 2, 3].findLast((n) => n > 5) ~> undefined
        [1, 2, 3, 4].findLastIndex((n) => n < 3) ~> 1
        [1, 2].findLastIndex((n) => n > 5) ~> -1
        "a" in { a: undefined } ~> true
        "b" in { a: 1 } ~> false
        1 in { 1: 2 } ~> true
        "toString" in { toString: 1 } ~> true
        ((o) => { let r = ""; for (const k in o) { r += k + o[k]; } return r; })({ b: 1, 2: 0, a: 3, 1: 5 }) ~> "1520b1a3"
        ((o) => { let r = ""; for (const k in o) { if (k === "b") continue; r += k; } return r; })(["x", "y"]) ~> "01"
        ((o) => { for (const k in o) { return k; } return "none"; })({}) ~> "none"
        ((o) => { let n = 0; for (const k in o) { n++; if (n === 2) break; } return n; })({ a: 1, b: 2, c: 3 }) ~> 2
"##,
    );
}

#[test]
fn a_call_two_hosts_or_two_languages_may_answer_apart_is_not_read() {
    for expression in [
        // A tie: Rust and JavaScript round it in their own ways.
        "(2.5).toPrecision(1)",
        "(1.25).toPrecision(2)",
        "(1).toPrecision(0)",
        "(1).toPrecision(101)",
        // A Turkish host has a dotted and a dotless letter.
        "\"I\".toLocaleLowerCase()",
        "\"i\".toLocaleUpperCase()",
        // JavaScript throws, or runs a function this does not.
        "JSON.parse(\"{a: 1}\")",
        "JSON.parse(\"[1,]\")",
        "JSON.parse(\"01\")",
        "JSON.parse(\".5\")",
        "JSON.parse(\"5.\")",
        "JSON.parse(\"1 2\")",
        "JSON.parse(\"\")",
        "JSON.parse(\"[1]\", (k, v) => v)",
        "JSON.parse('{\"__proto__\": 1}')",
        "JSON.stringify({ a: 1 }, [\"a\"], 2)",
        "JSON.stringify({ toJSON: 1 }, null, 2)",
        "Object.fromEntries([1])",
        "\"toString\" in {}",
        "BigInt(1.5)",
        "BigInt(\"x\")",
        "BigInt(undefined)",
        "\"a\" in \"abc\"",
        "((o) => { for (var k in o) {} return k; })({ a: 1 })",
    ] {
        assert_eq!(read(expression), None, "{expression}");
    }
}

/// The call that tells the two versions apart, for a test that `call` alone
/// makes. `None` when the edit is not read as unseen.
fn telling(given: &str, old: &str, new: &str, call: &str) -> Option<Option<String>> {
    let source = format!("export function f({given}): any {{\n  return @@;\n}}\n");
    let test = format!(
        "import {{ f }} from \"./m\";\nit(\"c\", () => {{ expect({call}).toEqual(0); }});\n"
    );
    let unseen = unseen(&source, old, new, &test, &[call])?;
    Some(unseen.example.map(|example| example.call))
}

#[test]
fn an_input_that_tells_near_twins_apart_is_tried() {
    for (given, old, new, call, expected) in [
        (
            "n: number",
            "n.toFixed(2)",
            "n.toPrecision(3)",
            "f(1.5)",
            Some("f(0.5)"),
        ),
        (
            "s: string",
            "parseInt(s)",
            "parseInt(s, 10)",
            "f('10')",
            Some("f(\"0x10\")"),
        ),
        (
            "n: number",
            "BigInt(n) % 3n",
            "BigInt(n) % 4n",
            "f(1)",
            Some("f(3)"),
        ),
        (
            "n: number",
            "n.toFixed(1)",
            "n.toPrecision(2)",
            "f(2)",
            Some("f(1234.5)"),
        ),
        (
            "s: string",
            "parseInt(s, 10)",
            "parseFloat(s)",
            "f('7')",
            Some("f(\"1.5\")"),
        ),
        ("n: bigint", "n > 5n", "n >= 5n", "f(1n)", Some("f(5n)")),
        (
            "x: number",
            "x === 0",
            "Object.is(x, 0)",
            "f(0)",
            Some("f(-0)"),
        ),
        (
            "s: string, x: string",
            "s.replace('a', x)",
            "s.replace('a', () => x)",
            "f('b', 'z')",
            Some("f(\"a\", \"$&\")"),
        ),
        // The text with line ends is not written into the advice.
        (
            "o: object",
            "JSON.stringify(o, null, 2)",
            "JSON.stringify(o, null, 4)",
            "JSON.parse(f({ a: 1 }))",
            None,
        ),
    ] {
        let found = telling(given, old, new, call);
        assert_eq!(found, Some(expected.map(String::from)), "{old} to {new}");
    }
}

#[test]
fn an_edit_that_changes_the_order_alone_is_told_as_that() {
    for (old, new, reordered) in [
        ("new Set([n, 2])", "new Set([2, n])", true),
        ("{ a: new Set([n, 2]) }", "{ a: new Set([2, n]) }", true),
        (
            "new Map([[\"a\", n], [\"b\", 2]])",
            "new Map([[\"b\", 2], [\"a\", n]])",
            true,
        ),
        ("{ a: n, b: 2 }", "{ b: 2, a: n }", true),
        ("[n, 1]", "[1, n]", false),
    ] {
        let source = "export function f(n: number): any {\n  return (@@);\n}\n";
        let test = "import { f } from \"./m\";\nit(\"c\", () => { expect(f(1)).toEqual(0); });\n";
        let found = unseen(source, old, new, test, &["f(1)"]).map(|unseen| unseen.reordered);
        assert_eq!(found, Some(reordered), "{old} to {new}");
    }
    // A check that sees the order, and one that sees another member.
    let source = "export function f(n: number): any {\n  return @@;\n}\n";
    for (new, seen) in [
        ("new Set([2, n])", "[...f(1)]"),
        ("new Set([n, 3])", "f(1)"),
    ] {
        let test = format!(
            "import {{ f }} from \"./m\";\nit(\"c\", () => {{ expect({seen}).toEqual(0); }});\n"
        );
        assert!(
            unseen(source, "new Set([n, 2])", new, &test, &[seen]).is_none(),
            "{new}"
        );
    }
}
