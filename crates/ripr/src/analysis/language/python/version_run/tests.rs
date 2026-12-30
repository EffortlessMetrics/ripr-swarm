//! What the interpreter answers, beside what Python answers.

use super::super::module_parse::parse_module_shared;
use super::{Module, Outcome, Run, Value};
use rustpython_parser::ast::Mod;
use std::path::Path;

/// The module every row's function `f` stands in.
const MODULE: &str = "import math\n\nLIMIT = 5\n\n\ndef helper(value, by=10):\n    return value * by\n\n\ndef f():\n";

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
    ("str([1, 2])", "'[1, 2]'"),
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
    (r#"list("ab")"#, "['a', 'b']"),
    ("tuple([1, 2])", "(1, 2)"),
    (r#"["it's"]"#, r#"["it's"]"#),
    ("math.floor(-2.5)", "-3"),
    ("math.floor(True)", "1"),
    ("math.ceil(2.1)", "3"),
    ("math.trunc(-2.9)", "-2"),
    ("math.fabs(-2)", "2.0"),
    ("math.sqrt(9)", "3.0"),
    (r#"f"{1!r}{'a'!s}""#, "'1a'"),
    (r#""aB c".lower()"#, "'ab c'"),
    (r#""aB".upper()"#, "'AB'"),
    (r#"" a ".strip()"#, "'a'"),
    (r#""abc".endswith("bc")"#, "True"),
    (r#""a-b-c".replace("-", "")"#, "'abc'"),
    (r#"" a  b ".split()"#, "['a', 'b']"),
    (r#""a,b,,c".split(",")"#, "['a', 'b', '', 'c']"),
    (r#""a,b,c".split(",", 1)"#, "['a', 'b,c']"),
    (r#""-".join(["a", "b"])"#, "'a-b'"),
    (r#""12".isdigit()"#, "True"),
    (r#""".isalpha()"#, "False"),
    (r#"{"a": 1}.get("b")"#, "None"),
    (r#"{"a": 1}.get("b", 2)"#, "2"),
    (r#"f"{1 + 1}-{'x'}""#, "'2-x'"),
    (r#""a" if 1 > 2 else "b""#, "'b'"),
    (r#""aaa".replace("a", "b", 1)"#, "'baa'"),
    (r#""aaa".replace("a", "b", -1)"#, "'bbb'"),
    ("sum([1, 2], 3)", "6"),
];

/// Expressions that raise, or that Python decides by more than the model has.
const UNREAD_EXPRESSIONS: &[&str] = &[
    "1 / 0",
    "1 // 0",
    r#""abc"[5]"#,
    r#"{"a": 1}["b"]"#,
    "[1] in {1, 2}",
    "1 in {1, [2]}",
    "([1],) in {1: 2}",
    "{1: 2}.get([1])",
    r#"1 < "a""#,
    r#""a" + 1"#,
    r#"int("x")"#,
    r#"int("1_0")"#,
    "round(2.5)",
    "round(2.567, 1)",
    r#""é".upper()"#,
    "[x for x in [1]]",
    "(lambda: 1)()",
    r#"print("a")"#,
    "unknown",
    "unknown()",
    r#""a".encode()"#,
    r#"f"{1.5:.1f}""#,
    r#""%s" % 1"#,
    r#"f"{'\x01'!r}""#,
    r#""\x7f""#,
    "2 ** 1000",
    r#""a" * 100000"#,
    r#""a" is "a""#,
    r#"float("inf")"#,
    "[1, 2, 3][::2]",
    "{**{}}",
    "math.sqrt(-1)",
    "math.floor(1e300)",
    "math.pi",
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
    Run::new(&module).call("f", Vec::new(), Vec::new())?.repr()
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

#[test]
fn init_outcome_returns_self_state() -> Result<(), String> {
    let source = "class Cap:\n    def __init__(self, ttl):\n        if ttl < 0:\n            self.flag = 1\n        else:\n            self.flag = 0\n";
    let tree = parse_module_shared(Path::new("m.py"), source).map_err(|error| error.to_string())?;
    let Mod::Module(tree) = tree.as_ref() else {
        return Err("module".to_string());
    };
    let module = Module::read(source, &tree.body);
    let mut run = Run::new(&module);
    let outcome = run
        .outcome_call("Cap", vec![Value::Int(0)], vec![])
        .ok_or("Cap(0)")?;
    let Outcome::Return(Value::Dict(entries)) = outcome else {
        return Err("expected self dict".to_string());
    };
    let flag = entries
        .iter()
        .find(|(key, _)| matches!(key, Value::Str(text) if text == "flag"))
        .map(|(_, value)| value.clone())
        .ok_or("flag")?;
    if flag != Value::Int(0) {
        return Err(format!("flag {flag:?}"));
    }
    let new_source = source.replace("ttl < 0", "ttl <= 0");
    let tree =
        parse_module_shared(Path::new("m.py"), &new_source).map_err(|error| error.to_string())?;
    let Mod::Module(tree) = tree.as_ref() else {
        return Err("module".to_string());
    };
    let module = Module::read(&new_source, &tree.body);
    let mut run = Run::new(&module);
    let outcome = run
        .outcome_call("Cap", vec![Value::Int(0)], vec![])
        .ok_or("Cap(0) new")?;
    let Outcome::Return(Value::Dict(entries)) = outcome else {
        return Err("expected self dict on new".to_string());
    };
    let flag = entries
        .iter()
        .find(|(key, _)| matches!(key, Value::Str(text) if text == "flag"))
        .map(|(_, value)| value.clone())
        .ok_or("flag new")?;
    if flag != Value::Int(1) {
        return Err(format!("new flag {flag:?}"));
    }
    Ok(())
}

#[test]
fn raised_outcomes_include_literal_messages() -> Result<(), String> {
    let source = "def f(n):\n    if n < 0:\n        raise ValueError(\"negative\")\n    elif n < 1:\n        raise ValueError(\"zero\")\n    return n\n";
    let tree = parse_module_shared(Path::new("m.py"), source).map_err(|error| error.to_string())?;
    let Mod::Module(tree) = tree.as_ref() else {
        return Err("module".to_string());
    };
    let module = Module::read(source, &tree.body);
    let mut run = Run::new(&module);
    let negative = run
        .outcome_call("f", vec![Value::Int(-1)], vec![])
        .ok_or("negative call")?;
    let zero = run
        .outcome_call("f", vec![Value::Int(0)], vec![])
        .ok_or("zero call")?;
    let (Outcome::Raise(negative_text), Outcome::Raise(zero_text)) = (negative, zero) else {
        return Err("expected raises".to_string());
    };
    if negative_text == zero_text {
        return Err("messages must differ".to_string());
    }
    Ok(())
}
