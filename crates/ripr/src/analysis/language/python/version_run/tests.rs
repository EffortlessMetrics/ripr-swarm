//! What the interpreter answers, beside what Python answers.

use super::super::module_parse::parse_module_shared;
use super::{Module, Run};
use rustpython_parser::ast::Mod;
use std::path::Path;

/// The module every row's function `f` stands in.
const MODULE: &str =
    "LIMIT = 5\n\n\ndef helper(value, by=10):\n    return value * by\n\n\ndef f():\n";

/// Expressions and their `repr`, printed by Python 3.13.
const EXPRESSIONS: &[(&str, &str)] = &[
    ("1 + 2 * 3", "7"),
    ("7 // -2", "-4"),
    ("-7 % 3", "2"),
    ("7 % -3", "-2"),
    ("-7 // 2", "-4"),
    ("2 ** 10", "1024"),
    ("7 / 2", "3.5"),
    ("1 / 4 + 1", "1.25"),
    ("True + 1", "2"),
    ("0.5 * 4", "2.0"),
    (r#""ab" * 3"#, "'ababab'"),
    (r#""a" + "b""#, "'ab'"),
    ("[1] + [2]", "[1, 2]"),
    ("(1,) + (2, 3)", "(1, 2, 3)"),
    ("1 == 1.0", "True"),
    (r#""a" == 1"#, "False"),
    ("[1, 2] == (1, 2)", "False"),
    (r#"{"a": 1} == {"a": 1.0}"#, "True"),
    ("1 < 2 < 2", "False"),
    ("1 < 2 <= 2", "True"),
    (r#""a" < "B""#, "False"),
    (r#""b" in "abc""#, "True"),
    ("2 in {1, 2}", "True"),
    ("3 not in [1, 2]", "True"),
    (r#""k" in {"k": None}"#, "True"),
    ("None is None", "True"),
    ("0 is False", "False"),
    (r#""" or "x""#, "'x'"),
    ("0 and 1", "0"),
    ("not []", "True"),
    (r#""abc"[1]"#, "'b'"),
    (r#""abc"[-1]"#, "'c'"),
    (r#""abcdef"[1:-1]"#, "'bcde'"),
    (r#""abcdef"[-3:]"#, "'def'"),
    (r#""abc"[5:]"#, "''"),
    (r#""abc"[::-1]"#, "'cba'"),
    ("[1, 2, 3][:2]", "[1, 2]"),
    (r#"{"a": 1}["a"]"#, "1"),
    (r#"len("abc")"#, "3"),
    (r#"len({"a": 1})"#, "1"),
    ("str(1.0)", "'1.0'"),
    ("str(None)", "'None'"),
    (r#"str([1, "a"])"#, r#""[1, 'a']""#),
    (r#"bool("")"#, "False"),
    ("abs(-3)", "3"),
    (r#"int(" 12 ")"#, "12"),
    (r#"int("-7")"#, "-7"),
    ("int(3.9)", "3"),
    ("int(-3.9)", "-3"),
    (r#"float("1.5")"#, "1.5"),
    ("round(2.6)", "3"),
    ("min(3, 1, 2)", "1"),
    ("max([1, 3, 2])", "3"),
    ("sum([1, 2, 3])", "6"),
    ("sorted([3, 1, 2])", "[1, 2, 3]"),
    (r#"list("ab")"#, "['a', 'b']"),
    ("tuple([1, 2])", "(1, 2)"),
    (r#"any([0, "", 3])"#, "True"),
    ("all([])", "True"),
    ("isinstance(True, int)", "True"),
    (r#"isinstance("a", (int, str))"#, "True"),
    (r#""aB c".lower()"#, "'ab c'"),
    (r#""aB".upper()"#, "'AB'"),
    (r#""hELLO wORLD".capitalize()"#, "'Hello world'"),
    (r#"" a ".strip()"#, "'a'"),
    (r#""xxaxx".strip("x")"#, "'a'"),
    (r#""xxaxx".lstrip("x")"#, "'axx'"),
    (r#""abc".removeprefix("ab")"#, "'c'"),
    (r#""abc".removesuffix("bc")"#, "'a'"),
    (r#""abc".startswith(("x", "ab"))"#, "True"),
    (r#""abc".endswith("bc")"#, "True"),
    (r#""a-b-c".replace("-", "")"#, "'abc'"),
    (r#"" a  b ".split()"#, "['a', 'b']"),
    (r#""a,b,,c".split(",")"#, "['a', 'b', '', 'c']"),
    (r#""a,b,c".split(",", 1)"#, "['a', 'b,c']"),
    (r#""a:b:c".partition(":")"#, "('a', ':', 'b:c')"),
    (r#""a:b:c".rpartition(":")"#, "('a:b', ':', 'c')"),
    (r#""abc".rpartition(":")"#, "('', '', 'abc')"),
    (r#""-".join(["a", "b"])"#, "'a-b'"),
    (r#""abcabc".find("c")"#, "2"),
    (r#""abcabc".rfind("c")"#, "5"),
    (r#""abc".find("z")"#, "-1"),
    (r#""banana".count("an")"#, "2"),
    (r#""12".isdigit()"#, "True"),
    (r#""".isalpha()"#, "False"),
    (r#""7".zfill(3)"#, "'007'"),
    (r#"{"a": 1}.get("b")"#, "None"),
    (r#"{"a": 1}.get("b", 2)"#, "2"),
    (r#"f"{1 + 1}-{'x'}""#, "'2-x'"),
    (r#""a" if 1 > 2 else "b""#, "'b'"),
    (r#""aaa".replace("a", "b", 1)"#, "'baa'"),
    (r#""aaa".replace("a", "b", 0)"#, "'aaa'"),
    (r#""aaa".replace("a", "b", -1)"#, "'bbb'"),
    ("sum([1, 2], 3)", "6"),
    ("round(2.567, 1)", "2.6"),
    ("round(2.675, 2)", "2.67"),
    ("round(7, 2)", "7"),
    ("round(-1.05, 1)", "-1.1"),
    ("list(range(3))", "[0, 1, 2]"),
    ("list(range(0, 7, 3))", "[0, 3, 6]"),
    ("list(range(3, 0, -1))", "[3, 2, 1]"),
    ("sum(range(5))", "10"),
    ("max(range(5))", "4"),
    ("[x * 2 for x in [1, 2, 3] if x > 1]", "[4, 6]"),
    (
        "[x + y for x in (1, 2) for y in (10, 20)]",
        "[11, 21, 12, 22]",
    ),
    (r#"[c for c in "ab"]"#, "['a', 'b']"),
    (r#"[k for k in {"a": 1}]"#, "['a']"),
    ("any(x > 0 for x in [0, 1])", "True"),
    ("all(x > 0 for x in [0, 1])", "False"),
    ("sum(x * x for x in range(4))", "14"),
    (r#""-".join(str(x) for x in (1, 2))"#, "'1-2'"),
    ("sorted(-x for x in [1, 2])", "[-2, -1]"),
    ("[(a, b) for a, b in [(1, 2)]]", "[(1, 2)]"),
    (r#"f"{1.5:.1f}""#, "'1.5'"),
    (r#"f"{1.25:.3g}""#, "'1.25'"),
    (r#"f"{1.25:.2f}""#, "'1.25'"),
    (r#"f"{100.0:.3g}""#, "'100'"),
    (r#"f"{0.00012345:.2g}""#, "'0.00012'"),
    (r#"f"{3:.2f}""#, "'3.00'"),
    (r#"f"{-0.001:.2f}""#, "'-0.00'"),
    (r#"f"{7:03d}""#, "'007'"),
    (r#"f"{-7:03d}""#, "'-07'"),
    (r#"f"{7:3}""#, "'  7'"),
    (r#"f"{1234567:,}""#, "'1,234,567'"),
    (r#"f"{-1234567:,}""#, "'-1,234,567'"),
    (r#"f"{1234.5:,.2f}""#, "'1,234.50'"),
    (r#"f"{123:,}""#, "'123'"),
    (r#"f"{2.5:8.1f}""#, "'     2.5'"),
    (r#"f"{2.5:08.1f}""#, "'000002.5'"),
    (r#"f"{0.1:f}""#, "'0.100000'"),
    (r#"f"{9.999:.2f}""#, "'10.00'"),
    (r#"f"{0.9999:.2g}""#, "'1'"),
];

/// Expressions that raise, or that Python decides by more than the model has.
const UNREAD_EXPRESSIONS: &[&str] = &[
    "1 / 0",
    "1 // 0",
    r#""abc"[5]"#,
    r#"{"a": 1}["b"]"#,
    r#"1 < "a""#,
    r#""a" + 1"#,
    r#"int("x")"#,
    r#"int("1_0")"#,
    "round(2.5)",
    "round(2.5, 0)",
    "round(0.125, 2)",
    r#""é".upper()"#,
    "(x for x in [1])",
    "range(3)",
    "len(range(3))",
    "bool(x for x in [])",
    "[1 / x for x in [0]]",
    "[x for x in 3]",
    "range(0, 3, 0)",
    "(lambda: 1)()",
    r#"print("a")"#,
    "unknown",
    "unknown()",
    r#""a".encode()"#,
    r#"f"{0.125:.2f}""#,
    r#"f"{'a':>5}""#,
    r#"f"{True:d}""#,
    r#"f"{1000:09,}""#,
    r#"f"{1e20:.3g}""#,
    r#"f"{12345.0:.3g}""#,
    r#""%s" % 1"#,
    "2 ** 1000",
    r#""a" * 100000"#,
    r#""a" is "a""#,
    r#"float("inf")"#,
    "[1, 2, 3][::2]",
    "{**{}}",
];

/// Function bodies and the `repr` of what they return, printed by Python 3.13.
const BODIES: &[(&str, &str)] = &[
    (
        "text = \" a \".strip()\nif text:\n    return text + \"!\"\nreturn None",
        "'a!'",
    ),
    ("a, b = (1, 2)\na += b\nreturn a", "3"),
    ("total: int = 3\npass\nreturn helper(total, by=2)", "6"),
    ("return helper(4)", "40"),
    ("return LIMIT + 1", "6"),
    (r#""""Say.""""#, "None"),
    ("a = b = 2\nreturn a * b", "4"),
];

const UNREAD_BODIES: &[&str] = &[
    "for x in [1]:\n    return x\nreturn 2",
    "while False:\n    pass\nreturn 1",
    "try:\n    return 1\nexcept ValueError:\n    return 2",
    "items = [1]\nitems += [2]\nreturn items",
    "items = [1]\nitems.append(2)\nreturn items",
    "if LIMIT > 9:\n    late = 1\nreturn late",
    "LIMIT = LIMIT + 1\nreturn LIMIT",
    "global LIMIT\nreturn LIMIT",
    "raise ValueError()",
    "helper(1)\nreturn 1",
    "a, b = (1, 2, 3)\nreturn a",
    "return helper(1, 2, 3)",
    "return helper(1, value=1)",
    "return helper(1, other=1)",
    "return f()",
];

/// The `repr` of what `f` returns, when the interpreter runs `body`.
fn answer(body: &str) -> Option<String> {
    let mut source = MODULE.to_string();
    for line in body.lines() {
        source.push_str(&format!("    {line}\n"));
    }
    let tree = parse_module_shared(Path::new("m.py"), &source).ok()?;
    let Mod::Module(tree) = tree.as_ref() else {
        return None;
    };
    let module = Module::read(&source, &tree.body);
    Run::new(&module, None)
        .call("f", Vec::new(), Vec::new())?
        .repr()
}

fn wrong<'r>(rows: impl IntoIterator<Item = (String, Option<&'r str>)>) -> Vec<String> {
    rows.into_iter()
        .filter_map(|(body, wanted)| {
            let answered = answer(&body);
            (answered.as_deref() != wanted).then(|| format!("{body}: {answered:?}"))
        })
        .collect()
}

#[test]
fn an_expression_has_pythons_value() {
    let rows = EXPRESSIONS
        .iter()
        .map(|(text, value)| (format!("return {text}"), Some(*value)));
    assert_eq!(wrong(rows), Vec::<String>::new());
}

#[test]
fn an_expression_outside_the_model_has_no_value() {
    let rows = UNREAD_EXPRESSIONS
        .iter()
        .map(|text| (format!("return {text}"), None));
    assert_eq!(wrong(rows), Vec::<String>::new());
}

#[test]
fn a_body_returns_what_python_returns() {
    let rows = BODIES
        .iter()
        .map(|(body, value)| (body.to_string(), Some(*value)));
    assert_eq!(wrong(rows), Vec::<String>::new());
}

#[test]
fn a_body_outside_the_model_returns_nothing() {
    let rows = UNREAD_BODIES.iter().map(|body| (body.to_string(), None));
    assert_eq!(wrong(rows), Vec::<String>::new());
}
