//! The evaluator against real JavaScript, and the edit and resolution shapes
//! the differential reading refuses. Each expected value in `NODE_ROWS` was
//! printed by Node 22 for the same function body and arguments.

use super::machine::{Module, Value, literal_value, shown};
use super::*;

fn text(value: &str) -> Value {
    Value::Text(value.to_string())
}

const PRELUDE: &str = "const K = 1000 * 60; const J = K / 7;\n\
function helper(x, y) { return y === undefined ? x * 10 : x + y; }\n";

/// Run `export function f(a, b) { body }` of a module on `arguments`.
fn run(module: &str, arguments: &str) -> Option<Value> {
    let (module, call) = (module.to_string(), format!("f({arguments});"));
    parse_on_worker(Path::new("m.ts"), "", move |file, _, allocator| {
        let module = allocator.alloc_str(&module);
        let call = allocator.alloc_str(&call);
        let program = Parser::new(allocator, module, source_type_for(file)).parse();
        let call = Parser::new(allocator, call, source_type_for(file)).parse();
        let Some(Statement::ExpressionStatement(statement)) = call.program.body.first() else {
            return None;
        };
        let Expression::CallExpression(call) = &statement.expression else {
            return None;
        };
        let arguments = call
            .arguments
            .iter()
            .map(|argument| literal_value(argument.as_expression()?, 0))
            .collect::<Option<Vec<_>>>()?;
        Module::load(&program.program)?.call_export("f", arguments)
    })
    .ok()
    .flatten()
}

fn module_with(body: &str) -> String {
    format!("{PRELUDE}export function f(a, b) {{ {body} }}\n")
}

/// Printed by `node` for the same body and arguments.
fn node_rows() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        ("return Math.round(a)", "2.5", Value::Number(3.0)),
        ("return Math.round(a)", "-2.5", Value::Number(-2.0)),
        ("return Math.round(a)", "-0.4", Value::Number(-0.0)),
        (
            "return Math.round(a)",
            "0.49999999999999994",
            Value::Number(0.0),
        ),
        ("return Math.round(a)", "-2.6", Value::Number(-3.0)),
        ("return Math.floor(a)", "-0.5", Value::Number(-1.0)),
        ("return Math.ceil(a)", "-0.5", Value::Number(-0.0)),
        ("return Math.trunc(a)", "-1.7", Value::Number(-1.0)),
        ("return Math.abs(a)", "-3", Value::Number(3.0)),
        ("return Math.max(a, b)", "-0, 0", Value::Number(0.0)),
        ("return Math.min(a, b)", "0, -0", Value::Number(-0.0)),
        ("return Math.max(a, b)", "1, NaN", Value::Number(f64::NAN)),
        ("return `${a}`", "-0", text("0")),
        ("return `${a}`", "1.5", text("1.5")),
        ("return `${a}`", "0.1", text("0.1")),
        (
            "return `${a}`",
            "9007199254740991",
            text("9007199254740991"),
        ),
        ("return `${a}`", "-1234567", text("-1234567")),
        ("return `${a}`", "NaN", text("NaN")),
        ("return `${a}`", "-Infinity", text("-Infinity")),
        ("return `${a}`", "1234.5678", text("1234.5678")),
        ("return `${a}`", "0.000001", text("0.000001")),
        ("return `${a}`", "1e21", text("1e+21")),
        ("return `${a}`", "1e-7", text("1e-7")),
        ("return `${a / b}`", "1, 3", text("0.3333333333333333")),
        ("return a + b", "1, '2'", text("12")),
        ("return a + b", "'x', null", text("xnull")),
        ("return a + b", "'x', undefined", text("xundefined")),
        ("return a + b", "'x', true", text("xtrue")),
        (
            "return a + b",
            "0.1, 0.2",
            Value::Number(0.30000000000000004),
        ),
        ("return a % b", "-7, 3", Value::Number(-1.0)),
        ("return a % b", "7, -3", Value::Number(1.0)),
        ("return a % b", "7, 0", Value::Number(f64::NAN)),
        ("return a / b", "1, 0", Value::Number(f64::INFINITY)),
        ("return a / b", "-1, 0", Value::Number(f64::NEG_INFINITY)),
        ("return a * b", "-1, 0", Value::Number(-0.0)),
        ("return a - b", "5, 8", Value::Number(-3.0)),
        ("return a === b", "NaN, NaN", Value::Flag(false)),
        ("return a === b", "0, -0", Value::Flag(true)),
        ("return a !== b", "'1', 1", Value::Flag(true)),
        ("return a >= b", "2, 2", Value::Flag(true)),
        ("return a > b", "2, 2", Value::Flag(false)),
        ("return a <= b", "NaN, 1", Value::Flag(false)),
        ("return a < b", "-1, 0", Value::Flag(true)),
        ("return a || b", "0, 'd'", text("d")),
        ("return a && b", "1, 'd'", text("d")),
        ("return a && b", "'', 1", text("")),
        ("return a ?? b", "0, 1", Value::Number(0.0)),
        ("return a ?? b", "null, 1", Value::Number(1.0)),
        ("return !a", "NaN", Value::Flag(true)),
        ("return -a", "0", Value::Number(-0.0)),
        ("return typeof a", "null", text("object")),
        ("return typeof a", "undefined", text("undefined")),
        ("return typeof a", "'s'", text("string")),
        ("return typeof a", "{ x: 1 }", text("object")),
        (
            "return typeof a !== 'number' || !Number.isFinite(a)",
            "Infinity",
            Value::Flag(true),
        ),
        ("return Number.isFinite(a)", "'3'", Value::Flag(false)),
        ("return Number.isNaN(a)", "'x'", Value::Flag(false)),
        ("return Number.isInteger(a)", "5.5", Value::Flag(false)),
        ("return a?.long", "undefined", Value::Undefined),
        ("return a?.long", "{ long: true }", Value::Flag(true)),
        ("return a?.long", "{}", Value::Undefined),
        ("return a.long", "{ long: 0 }", Value::Number(0.0)),
        ("return a ? 'y' : 'n'", "{}", text("y")),
        (
            "if (a > 1) { return 'big'; } else if (a < 0) { return 'neg'; } return 'mid'",
            "-4",
            text("neg"),
        ),
        ("if (a > 1) return 'big';", "0", Value::Undefined),
        (
            "const c = a + 1; let d = c * 2; { const c = 100; d; } return c + d",
            "1",
            Value::Number(6.0),
        ),
        (
            "return helper(a, b) + helper(b)",
            "1, 2",
            Value::Number(23.0),
        ),
        ("return K * a + J", "2", Value::Number(128571.42857142857)),
    ]
}

#[test]
fn every_modeled_result_is_the_javascript_result() {
    // Values whose JavaScript spelling the evaluator does not reproduce.
    let refused = ["1e21", "1e-7", "1, 3"];
    for (body, arguments, expected) in node_rows() {
        let actual = run(&module_with(body), arguments);
        if body.starts_with("return `") && refused.contains(&arguments) {
            assert_eq!(actual, None, "{body} ({arguments})");
        } else {
            assert!(
                actual.as_ref().is_some_and(|actual| match expected {
                    Value::Number(number) if number.is_nan() =>
                        matches!(actual, Value::Number(actual) if actual.is_nan()),
                    _ => actual.same_primitive(&expected),
                }),
                "{body} ({arguments}): {actual:?}, node says {expected:?}"
            );
        }
    }
}

#[test]
fn unmodeled_constructs_give_no_value() {
    for body in [
        "return this.x",
        "return Date.now()",
        "return String(a)",
        "return a.toFixed(2)",
        "return 'abc'.length",
        "return /x/.test(a)",
        "return a == b",
        "return a ** b",
        "return a | 0",
        "return parseInt(a, 10)",
        "return [a]",
        "throw new Error('x')",
        "try { return a } catch { return b }",
        "for (;;) { return a }",
        "switch (a) { default: return b }",
        "let c = 1; c = a; return c",
        "let c = 1; c++; return c",
        "a.x = 1; return a",
        "return missing",
        "return helper",
        "return later; const later = 1",
        "return g(a); function g(x) { return x }",
        "return f(a, b)",
        "return ((x) => x)(a)",
        "return await a",
        "return new Map()",
        "return `${{}}`",
        "return 1 + {}",
        "return Math.random()",
        "return Math.sign(a)",
        "const { x } = a; return x",
    ] {
        assert_eq!(run(&module_with(body), "1, 2"), None, "{body}");
    }
    // A member of a value that has it, so reading members would be seen.
    for body in ["return a.length", "return a?.length"] {
        assert_eq!(run(&module_with(body), "'ab', 2"), None, "{body}");
    }
}

#[test]
fn a_module_with_unmodeled_load_effects_is_not_read() {
    let body = "export function f(a, b) { return a }";
    for head in [
        "import './patch';",
        "import { x } from './x';",
        "let count = 0;",
        "var count = 0;",
        "const c = read();",
        "const c = { n: 1 }; c.n = 2;",
        "run();",
        "class C {}",
        "enum E { A }",
        "export * from './x';",
        "module.exports = 1;",
    ] {
        assert_eq!(run(&format!("{head}\n{body}"), "1, 2"), None, "{head}");
    }
    // A regex constant is inert, but reading it is not modeled.
    let regex = "const R = /x/;\nexport function f(a, b) { return a }";
    assert_eq!(run(regex, "1, 2"), Some(Value::Number(1.0)));
}

#[test]
fn only_a_pure_insertion_or_a_one_line_replacement_is_an_edit() {
    let runs = |added: &[usize], removed: &[usize]| ChangedLineRuns {
        added: added.iter().copied().collect(),
        removed: removed
            .iter()
            .map(|line| (*line, "old".to_string()))
            .collect(),
    };
    assert_eq!(runs(&[3, 4], &[]).edit_at(3), Some(Edit::Added(3, 4)));
    assert_eq!(
        runs(&[3], &[3]).edit_at(3),
        Some(Edit::Replaced("old".to_string()))
    );
    // An uneven or multi-line replacement has no single old line.
    assert_eq!(runs(&[3, 4], &[3]).edit_at(4), None);
    assert_eq!(runs(&[3], &[3, 3]).edit_at(3), None);
    assert_eq!(runs(&[3, 4], &[3, 3]).edit_at(3), None);
    // A removal right after the run belongs to it.
    assert_eq!(runs(&[3], &[4]).edit_at(3), None);
    // A line the diff did not add.
    assert_eq!(runs(&[3], &[]).edit_at(9), None);
}

/// Objects that reuse objects double as trees at every line, so the size
/// budget refuses long before the values are built out.
#[test]
fn a_doubling_object_chain_is_refused_quickly() {
    let chain = |lines: usize| {
        let mut body = String::from("const a0 = { x: 1 }; ");
        for line in 1..=lines {
            let last = line - 1;
            body.push_str(&format!("const a{line} = {{ p: a{last}, q: a{last} }}; "));
        }
        module_with(&format!("{body}return 'k'"))
    };
    assert_eq!(run(&chain(3), "1, 2"), Some(text("k")));
    let started = std::time::Instant::now();
    for lines in [25, 200] {
        assert_eq!(run(&chain(lines), "1, 2"), None, "{lines}");
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
fn text_is_bounded_when_built_and_when_copied() {
    let long = "x".repeat(2_001);
    assert_eq!(run(&module_with(&format!("return '{long}'")), "1, 2"), None);
    // 2,000 bytes copied 600 times spends the byte budget.
    let copies = "c; ".repeat(600);
    let body = format!("const c = '{}'; {copies}return 'k'", &long[1..]);
    assert_eq!(run(&module_with(&body), "1, 2"), None);
    let few = format!("const c = '{}'; c; c; return 'k'", &long[1..]);
    assert_eq!(run(&module_with(&few), "1, 2"), Some(text("k")));
}

/// A name the module declares is not the global of that name, and a lone
/// surrogate has no text here.
#[test]
fn a_literal_that_is_not_what_it_looks_like_gives_no_value() {
    let body = "export function f(a) { return a }";
    for head in [
        "const t = Infinity; const Infinity = 100;",
        "const Infinity = [1]; const t = Infinity;",
        "const t = NaN; const NaN = 1;",
    ] {
        assert_eq!(run(&format!("{head}\n{body}"), "1"), None, "{head}");
    }
    let unread = format!("const Infinity = [1];\n{body}");
    assert_eq!(run(&unread, "1"), Some(Value::Number(1.0)));
    assert_eq!(run(body, "`\\uD800`"), None);
    assert_eq!(run(body, "'\\uD800'"), None);
}

/// Node throws when loading a module that reads a `const` before it.
#[test]
fn a_constant_is_not_readable_before_its_declaration() {
    let body = "export function f() { return A }";
    let ordered = format!("const g = () => 'k';\nconst A = g();\n{body}");
    assert_eq!(run(&ordered, ""), Some(text("k")));
    let hoisted = format!("const A = g();\nfunction g() {{ return 'k' }}\n{body}");
    assert_eq!(run(&hoisted, ""), Some(text("k")));
    for head in [
        "const A = g();\nconst g = () => 'k';",
        "const A = g();\nfunction g() { return B }\nconst B = 'k';",
    ] {
        assert_eq!(run(&format!("{head}\n{body}"), ""), None, "{head}");
    }
}

#[test]
fn a_value_is_shown_as_javascript_spells_it_on_one_bounded_line() {
    for (value, expected) in [
        (Value::Number(f64::INFINITY), "Infinity"),
        (Value::Number(f64::NEG_INFINITY), "-Infinity"),
        (Value::Number(f64::NAN), "NaN"),
        (Value::Number(-0.0), "-0"),
        (Value::Number(0.0), "0"),
        (Value::Number(1.5), "1.5"),
        (Value::Number(1e21), "1e+21"),
        (Value::Number(1.5e-7), "1.5e-7"),
        (Value::Number(1e20), "100000000000000000000"),
    ] {
        assert_eq!(value.describe(), expected);
    }
    assert_eq!(text("a`\n").describe(), "\"a\\u0060\\n\"");
    let long = text(&"y".repeat(500)).describe();
    assert_eq!(long, format!("\"{}...", "y".repeat(119)));
    assert_eq!(shown("a\u{2028}`b\n"), "a\\u2028\\u0060b\\u000a");
}

#[test]
fn the_old_module_takes_every_changed_line_back() {
    let runs = ChangedLineRuns {
        added: [2, 4].into_iter().collect(),
        removed: vec![(2, "B\r".to_string()), (6, "F".to_string())],
    };
    assert_eq!(runs.old_source("a\nb\nc\nd\ne"), "a\nB\nc\ne\nF");
}
