//! Calls back into an owner against the rules that read test calls (#19548).
//!
//! Each case is one owner whose changed line no test call activates, with a
//! `fallback` function the owner calls on a path a test does take. With an
//! inert `fallback` the rule names its gap; once `fallback` calls the owner
//! with the activating input, the test does observe the edit and the gap is
//! withdrawn.

use super::classify::classify_change_with_source;
use super::owner_reentry::{
    CallForm, call_forms, code_only_builds, runs_again_in_its_file, without_lambda_bodies,
};
use super::owners_tests::{extract_owners, extract_tests};
use super::{ExposureClass, Finding};
use std::path::Path;

fn classify_edit(
    old_source: &str,
    line: usize,
    new_line: &str,
    test_source: &str,
) -> Result<Finding, String> {
    let old_line = old_source
        .lines()
        .nth(line - 1)
        .ok_or_else(|| "the changed line should exist".to_string())?;
    let new_source = old_source.replacen(old_line, new_line, 1);
    let owners = extract_owners(Path::new("src/lib.py"), &new_source);
    let tests = extract_tests(Path::new("tests/test_lib.py"), test_source);
    classify_change_with_source(
        Path::new("src/lib.py"),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        Some(&new_source),
    )
    .ok_or_else(|| "the change should classify".to_string())
}

/// (rule, owner source with `{BACK}` in the helper, line, new line, tests,
/// the call back into the owner, the inert helper result).
const CASES: &[(&str, &str, usize, &str, &str, &str, &str)] = &[
    (
        "guard",
        "def fee(n):\n    if n > 100:\n        return n * 2\n    if n == 0:\n        return fallback()\n    return 1\n\n\ndef fallback():\n    return {BACK}\n",
        3,
        "        return n * 3",
        "from src.lib import fee\n\n\ndef test_fee():\n    assert fee(0) == 1000\n    assert fee(5) == 1\n",
        "fee(500)",
        "1000",
    ),
    (
        "match_arm",
        "def kind(value):\n    match value:\n        case 0:\n            return fallback()\n        case int():\n            return \"int\"\n        case _:\n            return \"other\"\n\n\ndef fallback():\n    return {BACK}\n",
        8,
        "            return \"misc\"",
        "from src.lib import kind\n\n\ndef test_kind():\n    assert kind(0) == \"other\"\n    assert kind(5) == \"int\"\n",
        "kind(\"x\")",
        "\"other\"",
    ),
    (
        "conditional_expression",
        "def greet(name, loud=False):\n    if name == \"\":\n        return fallback()\n    msg = \"hi \" + name\n    return msg.upper() if loud else msg\n\n\ndef fallback():\n    return {BACK}\n",
        5,
        "    return msg.lower() if loud else msg",
        "from src.lib import greet\n\n\ndef test_greet():\n    assert greet(\"a\") == \"hi a\"\n    assert greet(\"\") == \"HI A\"\n",
        "greet(\"a\", True)",
        "\"HI A\"",
    ),
    (
        "membership",
        "def to_bool(val):\n    if val == \"maybe\":\n        return fallback()\n    if val in (True, \"true\", \"yes\", \"y\", \"1\"):\n        return True\n    return False\n\n\ndef fallback():\n    return {BACK}\n",
        4,
        "    if val in (True, \"true\", \"yes\", \"1\"):",
        "from src.lib import to_bool\n\n\ndef test_to_bool():\n    assert to_bool(\"true\") is True\n    assert to_bool(\"no\") is False\n    assert to_bool(\"maybe\") is True\n",
        "to_bool(\"y\")",
        "True",
    ),
    (
        "range",
        "def sum_to(n):\n    if n == 0:\n        return fallback()\n    acc = 0\n    for i in range(1, n + 1):\n        acc += i\n    return acc\n\n\ndef fallback():\n    return {BACK}\n",
        5,
        "    for i in range(1, n):",
        "from src.lib import sum_to\n\n\ndef test_sum_to():\n    assert sum_to(-1) == 0\n    assert sum_to(0) == 15\n",
        "sum_to(5)",
        "15",
    ),
    (
        "truthiness",
        "def pick(x, d):\n    if d == 99:\n        return fallback()\n    if x is None:\n        return d\n    return x\n\n\ndef fallback():\n    return {BACK}\n",
        4,
        "    if not x:",
        "from src.lib import pick\n\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert pick(5, 3) == 5\n    assert pick(1, 99) == 3\n",
        "pick(0, 3)",
        "3",
    ),
    (
        "connective",
        "def ok(a, b):\n    if a == 99:\n        return fallback()\n    return a > 0 and b > 0\n\n\ndef fallback():\n    return {BACK}\n",
        4,
        "    return a > 0 or b > 0",
        "from src.lib import ok\n\n\ndef test_ok():\n    assert ok(1, 2) is True\n    assert ok(-1, -2) is False\n    assert ok(99, 5) is False\n",
        "ok(1, -1)",
        "False",
    ),
    (
        "closure_argument",
        "class Viewer:\n    def has_perm(self, model_name):\n        return model_name == \"medication\"\n\n\ndef get_objects(user=None, alt=False):\n    events = []\n    if alt:\n        return fallback()\n\n    def permitted(model_name):\n        return user is None or user.has_perm(model_name)\n\n    if permitted(\"medication\"):\n        events.append(\"medication\")\n    return events\n\n\ndef fallback():\n    return {BACK}\n",
        14,
        "    if permitted(\"note\"):",
        "from src.lib import get_objects\n\n\ndef test_events():\n    assert get_objects() == [\"medication\"]\n    assert get_objects(None, True) == [\"medication\"]\n",
        "get_objects(Viewer())",
        "[\"medication\"]",
    ),
    (
        "nested_result",
        "def render(value):\n    def _name(v):\n        return 'string' if isinstance(v, str) else 'other'\n    if value is None:\n        return _name(value)\n    if value == 'b':\n        return fallback()\n    return 'x'\n\n\ndef fallback():\n    return {BACK}\n",
        3,
        "        return 'string' if not isinstance(v, str) else 'other'",
        "from src.lib import render\n\n\ndef test_render():\n    assert render('a') == 'x'\n    assert render('b') == 'other'\n",
        "render(None)",
        "'other'",
    ),
    (
        "match_alternatives",
        "def kind(value):\n    match value:\n        case 1 | 2:\n            return \"low\"\n        case 99:\n            return fallback()\n        case _:\n            return \"other\"\n\n\ndef fallback():\n    return {BACK}\n",
        3,
        "        case 1 | 2 | 3:",
        "from src.lib import kind\n\n\ndef test_kind():\n    assert kind(1) == \"low\"\n    assert kind(7) == \"other\"\n    assert kind(99) == \"low\"\n",
        "kind(3)",
        "\"low\"",
    ),
    (
        "term",
        "FREE = 5000\nFLAT = 500\n\n\ndef shipping_fee(subtotal):\n    if subtotal >= FREE:\n        return 0\n    return FLAT\n\n\ndef total(subtotal):\n    if subtotal == 7000:\n        return fallback()\n    return subtotal + shipping_fee(subtotal)\n\n\ndef fallback():\n    return {BACK}\n",
        14,
        "    return subtotal",
        "from src.lib import total\n\n\ndef test_total():\n    assert total(6000) == 6000\n    assert total(7000) == 600\n",
        "total(100)",
        "600",
    ),
    (
        "boundary",
        "def fee(n):\n    if n == 0:\n        return fallback()\n    if n > 100:\n        return 2\n    return 1\n\n\ndef fallback():\n    return {BACK}\n",
        4,
        "    if n >= 100:",
        "from src.lib import fee\n\n\ndef test_fee():\n    assert fee(0) == 2\n    assert fee(5) == 1\n    assert fee(500) == 2\n",
        "fee(100)",
        "2",
    ),
    (
        "boundary_direct_recursion",
        "def count(n):\n    if n > 10:\n        return 0\n    return 1 + {BACK}\n",
        2,
        "    if n >= 10:",
        "from src.lib import count\n\n\ndef test_count():\n    assert count(5) == 6\n",
        "count(n + 1)",
        "n",
    ),
    (
        "guard_direct_recursion",
        "def walk(n):\n    if n > 7:\n        return 2\n    return 1 + {BACK}\n",
        3,
        "        return 3",
        "from src.lib import walk\n\n\ndef test_walk():\n    assert walk(5) == 5\n",
        "walk(n + 1)",
        "4",
    ),
    (
        "truthiness_direct_recursion",
        "def pick(x, d):\n    if x is None:\n        return d\n    if x > 3:\n        return {BACK}\n    return x\n",
        2,
        "    if not x:",
        "from src.lib import pick\n\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert pick(5, 3) == 0\n",
        "pick(x - 5, d)",
        "x - 5",
    ),
    (
        "plain_caller_no_cycle",
        "def fee(n):\n    if n > 100:\n        return 2\n    return 1\n\n\ndef wrapper():\n    return {BACK}\n",
        2,
        "    if n >= 100:",
        "from src.lib import fee\n\n\ndef test_fee():\n    assert fee(5) == 1\n    assert fee(500) == 2\n",
        "fee(100)",
        "2",
    ),
    (
        "method_cycle",
        "class Meter:\n    def rate(self, n):\n        if n == 0:\n            return self.fallback()\n        if n > 100:\n            return 2\n        return 1\n\n    def fallback(self):\n        return {BACK}\n",
        5,
        "        if n >= 100:",
        "from src.lib import Meter\n\n\ndef test_rate():\n    assert Meter().rate(0) == 2\n    assert Meter().rate(5) == 1\n    assert Meter().rate(500) == 2\n",
        "self.rate(100)",
        "2",
    ),
    (
        "method_cycle_through_type",
        "class Meter:\n    def rate(self, n):\n        if n == 0:\n            return self.fallback()\n        if n > 100:\n            return 2\n        return 1\n\n    def fallback(self):\n        return {BACK}\n",
        5,
        "        if n >= 100:",
        "from src.lib import Meter\n\n\ndef test_rate():\n    assert Meter().rate(0) == 2\n    assert Meter().rate(5) == 1\n    assert Meter().rate(500) == 2\n",
        "type(self).rate(self, 100)",
        "2",
    ),
    (
        "method_cycle_through_class",
        "class Meter:\n    def rate(self, n):\n        if n == 0:\n            return self.fallback()\n        if n > 100:\n            return 2\n        return 1\n\n    def fallback(self):\n        return {BACK}\n",
        5,
        "        if n >= 100:",
        "from src.lib import Meter\n\n\ndef test_rate():\n    assert Meter().rate(0) == 2\n    assert Meter().rate(5) == 1\n    assert Meter().rate(500) == 2\n",
        "self.__class__.rate(self, 100)",
        "2",
    ),
    (
        "method_names_own_class_no_cycle",
        "class Meter:\n    def rate(self, n):\n        if n > 100:\n            return {BACK}\n        return 1\n\n    def other(self):\n        return 3\n",
        3,
        "        if n >= 100:",
        "from src.lib import Meter\n\n\ndef test_rate():\n    assert Meter().rate(5) == 1\n    assert Meter().rate(500) == 2\n",
        "Meter().other() - 1",
        "2",
    ),
    (
        "same_name_in_another_class_no_cycle",
        "class Circle:\n    def fee(self, n):\n        if n > 100:\n            return 2\n        return 1\n\n\nclass Square:\n    def fee(self, n):\n        return {BACK}\n",
        3,
        "        if n >= 100:",
        "from src.lib import Circle\n\n\ndef test_fee():\n    assert Circle().fee(5) == 1\n    assert Circle().fee(500) == 2\n",
        "n + 1",
        "0",
    ),
    (
        "super_and_other_receiver_no_cycle",
        "class Base:\n    def get(self, n):\n        return n\n\n\nclass Cache(Base):\n    def __init__(self):\n        self._d = {}\n\n    def get(self, n):\n        if n > 100:\n            return {BACK}\n        return self._d.get(n, 1)\n",
        11,
        "        if n >= 100:",
        "from src.lib import Cache\n\n\ndef test_get():\n    assert Cache().get(5) == 1\n    assert Cache().get(500) == 500\n",
        "super().get(n)",
        "n",
    ),
    (
        "builds_own_class_with_a_sibling_caller_no_cycle",
        "class Money:\n    def __init__(self, cents):\n        self.cents = cents\n\n    def scale(self, n):\n        if n > 100:\n            return Money(0)\n        return {BACK}\n\n    def double(self):\n        return self.scale(2)\n",
        6,
        "        if n >= 100:",
        "from src.lib import Money\n\n\ndef test_scale():\n    assert Money(1).scale(5).cents == 5\n    assert Money(1).scale(500).cents == 0\n",
        "Money(self.cents * n)",
        "Money(n)",
    ),
    (
        "constructor_cycle",
        "class Money:\n    def __init__(self, cents):\n        self.cents = {BACK}\n\n    def scale(self, n):\n        if n > 100:\n            return 0\n        if n == 7:\n            return Money(0).cents\n        return n\n",
        6,
        "        if n >= 100:",
        "from src.lib import Money\n\n\ndef test_scale():\n    assert Money(1).scale(5) == 5\n    assert Money(1).scale(500) == 0\n    assert Money(1).scale(7) == 100\n",
        "cents if cents else self.scale(100)",
        "cents if cents else 100",
    ),
    (
        "same_name_called_on_other_receivers_no_cycle",
        "class Base:\n    def __init__(self):\n        self._d = {}\n\n    def get(self, n):\n        return self._d.get(n, n)\n\n\nclass Cache(Base):\n    def get(self, n):\n        if n > 100:\n            return {BACK}\n        return self._d.get(n, 1)\n",
        11,
        "        if n >= 100:",
        "from src.lib import Cache\n\n\ndef test_get():\n    assert Cache().get(5) == 1\n    assert Cache().get(500) == 500\n",
        "super().get(n)",
        "n",
    ),
    (
        "lambda_and_parameter_no_cycle",
        "def fee(n, fallback=None):\n    if n > 100:\n        return 2\n    later = lambda: {BACK}\n    return 1 if fallback is None else fallback()\n\n\ndef fallback():\n    return fee(100)\n",
        2,
        "    if n >= 100:",
        "from src.lib import fee\n\n\ndef test_fee():\n    assert fee(5) == 1\n    assert fee(500) == 2\n",
        "fee(100)",
        "2",
    ),
    (
        "call_after_a_lambda_cycle",
        "def fee(n):\n    if n == 0:\n        return fallback()\n    if n > 100:\n        return 2\n    return 1\n\n\ndef fallback():\n    return {BACK}\n",
        4,
        "    if n >= 100:",
        "from src.lib import fee\n\n\ndef test_fee():\n    assert fee(0) == 2\n    assert fee(5) == 1\n    assert fee(500) == 2\n",
        "sum(map(lambda c: c, [0])) + fee(100)",
        "sum(map(lambda c: c, [0])) + 2",
    ),
    (
        "nested_name_in_another_function_no_cycle",
        "def fee(n):\n    def inner(x):\n        return x\n\n    if n > 100:\n        return 2\n    return inner(1)\n\n\ndef other():\n    def inner():\n        return {BACK}\n\n    return inner\n",
        5,
        "    if n >= 100:",
        "from src.lib import fee\n\n\ndef test_fee():\n    assert fee(5) == 1\n    assert fee(500) == 2\n",
        "fee(100)",
        "2",
    ),
    (
        "helper_local_named_like_the_owner_no_cycle",
        "def total(n):\n    if n > 100:\n        return 0\n    return {BACK}\n\n\ndef helper(n):\n    total = n  # total(n) is the caller\n    return total\n",
        2,
        "    if n >= 100:",
        "from src.lib import total\n\n\ndef test_total():\n    assert total(5) == 5\n    assert total(500) == 0\n",
        "helper(n)",
        "n",
    ),
    (
        "method_calls_a_builtin_it_is_named_after_no_cycle",
        "class Reading:\n    def round(self, n):\n        \"\"\"round(n) rounds.\"\"\"\n        if n > 100:\n            return 0\n        return {BACK}\n",
        4,
        "        if n >= 100:",
        "from src.lib import Reading\n\n\ndef test_round():\n    assert Reading().round(5) == 5\n    assert Reading().round(500) == 0\n",
        "round(n, 0)",
        "n",
    ),
];

/// The changed range header rule reports an unknown, not a gap, and keeps
/// doing so: a call back into the owner is not a witness it can read.
const WITHHELD_EITHER_WAY: &[&str] = &["range"];

/// Shapes with no cycle through the owner: the gap stands.
const NO_CYCLE: &[&str] = &[
    "plain_caller_no_cycle",
    "method_names_own_class_no_cycle",
    "same_name_in_another_class_no_cycle",
    "super_and_other_receiver_no_cycle",
    "builds_own_class_with_a_sibling_caller_no_cycle",
    "same_name_called_on_other_receivers_no_cycle",
    "helper_local_named_like_the_owner_no_cycle",
    "method_calls_a_builtin_it_is_named_after_no_cycle",
    "lambda_and_parameter_no_cycle",
    "nested_name_in_another_function_no_cycle",
];

fn classes(rule: &str) -> Result<(ExposureClass, ExposureClass), String> {
    let (_, source, line, new_line, tests, back, inert) = CASES
        .iter()
        .find(|case| case.0 == rule)
        .ok_or_else(|| format!("no case named {rule}"))?;
    let control = classify_edit(&source.replace("{BACK}", inert), *line, new_line, tests)?;
    let reentered = classify_edit(&source.replace("{BACK}", back), *line, new_line, tests)?;
    Ok((control.class, reentered.class))
}

#[test]
fn a_call_back_into_the_owner_withdraws_the_missing_input_gap() -> Result<(), String> {
    let mut withdrawn = 0;
    for case in CASES {
        let rule = case.0;
        if WITHHELD_EITHER_WAY.contains(&rule) || NO_CYCLE.contains(&rule) {
            continue;
        }
        let (control, reentered) = classes(rule)?;
        assert_eq!(control, ExposureClass::WeaklyExposed, "{rule} control");
        assert_eq!(reentered, ExposureClass::Exposed, "{rule} re-entered");
        withdrawn += 1;
    }
    assert_eq!(withdrawn, 19);
    Ok(())
}

#[test]
fn a_caller_that_closes_no_cycle_leaves_the_gap() -> Result<(), String> {
    for rule in NO_CYCLE {
        assert_eq!(
            classes(rule)?,
            (ExposureClass::WeaklyExposed, ExposureClass::WeaklyExposed),
            "{rule}"
        );
    }
    Ok(())
}

#[test]
fn the_range_rule_keeps_its_unknown() -> Result<(), String> {
    assert_eq!(
        classes("range")?,
        (ExposureClass::StaticUnknown, ExposureClass::StaticUnknown)
    );
    Ok(())
}

#[test]
fn the_boundary_reason_names_the_second_run() -> Result<(), String> {
    let (_, source, line, new_line, tests, back, _) = CASES
        .iter()
        .find(|case| case.0 == "boundary")
        .ok_or("no boundary case")?;
    let finding = classify_edit(&source.replace("{BACK}", back), *line, new_line, tests)?;
    assert!(
        finding.evidence.iter().any(|entry| {
            entry.starts_with(
                "boundary_activation_unresolved: `fee` may run again inside a test call",
            )
        }),
        "{:?}",
        finding.evidence
    );
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

#[test]
fn a_walk_past_its_budget_leaves_the_gap() -> Result<(), String> {
    // `fee` calls `step0`, each step the next, and the last calls `fee`.
    let chain = |steps: usize, last: &str| {
        let mut source = String::from(
            "def fee(n):\n    if n == 0:\n        return step0()\n    if n > 100:\n        return 2\n    return 1\n",
        );
        for step in 0..steps {
            let next = if step + 1 == steps {
                last.to_string()
            } else {
                format!("step{}()", step + 1)
            };
            source.push_str(&format!("\n\ndef step{step}():\n    return {next}\n"));
        }
        source
    };
    let tests = "from src.lib import fee\n\n\ndef test_fee():\n    assert fee(0) == 2\n    assert fee(5) == 1\n    assert fee(500) == 2\n";
    let class = |source: &str| {
        classify_edit(source, 4, "    if n >= 100:", tests).map(|finding| finding.class)
    };
    assert_eq!(class(&chain(3, "fee(100)"))?, ExposureClass::Exposed);
    assert_eq!(class(&chain(60, "fee(100)"))?, ExposureClass::Exposed);
    assert_eq!(class(&chain(3, "2"))?, ExposureClass::WeaklyExposed);
    // Past the budget the walk stops reading: the cycle is real, and the
    // earlier reading stays.
    assert_eq!(class(&chain(80, "fee(100)"))?, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_call_form_names_the_function_it_calls() {
    for (line, name, expected) in [
        ("    return 1 + count(n + 1)", "count", vec![CallForm::Bare]),
        (
            "        return self.update(n - 1)",
            "update",
            vec![CallForm::On("self")],
        ),
        (
            "        return cls.build (n)",
            "build",
            vec![CallForm::On("cls")],
        ),
        (
            "        return Cache.update(self, 1)",
            "update",
            vec![CallForm::On("Cache")],
        ),
        ("def count(n):", "count", vec![]),
        ("    async def update(self, n):", "update", vec![]),
        (
            "def count(n): return count(n - 1)",
            "count",
            vec![CallForm::Bare],
        ),
        ("        return super().update(n)", "update", vec![]),
        ("        return self._d.update(n)", "update", vec![]),
        ("        return rows[0].update(n)", "update", vec![]),
        ("        return recount(n)", "count", vec![]),
        ("        return count_all(n)", "count", vec![]),
        ("        total = count", "count", vec![]),
        (
            "    x = é.count(1) + “”.count(2)",
            "count",
            vec![CallForm::On("é")],
        ),
        ("    return dict(count=1)", "count", vec![]),
        ("    return dict(x=count(1))", "count", vec![CallForm::Bare]),
    ] {
        assert_eq!(call_forms(line, name), expected, "{line}");
    }
}

#[test]
fn a_lambda_body_is_blanked_and_the_code_after_it_stays() {
    for (line, expected) in [
        (
            "    return 1 + sum(map(lambda c: c, kids)) + depth(n - 1)",
            "    return 1 + sum(map(           , kids)) + depth(n - 1)",
        ),
        (
            "    return sum(map(lambda c: total(c), kids(n)))",
            "    return sum(map(                  , kids(n)))",
        ),
        (
            "    later = lambda x=f(1): g(x) if x else h(x)",
            "    later =                                   ",
        ),
        (
            "    pick = (lambda: fee(1))(), fee(2)",
            "    pick = (              )(), fee(2)",
        ),
        ("    return lambda_count(n)", "    return lambda_count(n)"),
        ("    x = é + lambda: fee(1)", "    x = é +               "),
    ] {
        assert_eq!(without_lambda_bodies(line), expected, "{line}");
    }
}

fn runs_again(source: &str, qualified_name: &str) -> Result<bool, String> {
    let owners = extract_owners(Path::new("src/lib.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == qualified_name)
        .ok_or_else(|| format!("no owner {qualified_name}"))?;
    Ok(runs_again_in_its_file(owner, &owners, Some(source)))
}

#[test]
fn a_construction_method_named_once_is_called_through_its_class() -> Result<(), String> {
    // `__init__` appears once in the file, in its own `def`; `norm` builds
    // another `Money`, which runs `__init__` again.
    let source = |norm: &str| {
        format!(
            "class Money:\n    def __init__(self, cents):\n        self.cents = norm(cents)\n\n\ndef norm(c):\n    return {norm}\n"
        )
    };
    assert!(runs_again(
        &source("Money(0).cents if c < 0 else c"),
        "Money.__init__"
    )?);
    assert!(!runs_again(&source("0 if c < 0 else c"), "Money.__init__")?);
    Ok(())
}

#[test]
fn a_class_body_is_never_marked() -> Result<(), String> {
    let source =
        "class Money:\n    ZERO = 0\n\n    def zero(self):\n        return Money(self.ZERO)\n";
    assert!(!runs_again(source, "Money")?);
    Ok(())
}

#[test]
fn string_text_and_other_receivers_name_no_call() -> Result<(), String> {
    // `count` calls `label`; `label` calls `count` back only in the first
    // source, from an f-string field, which is code.
    let source = |label: &str| {
        format!(
            "def count(n):\n    if n > 100:\n        return 0\n    return label(n)\n\n\ndef label(n):\n    return {label}\n"
        )
    };
    assert!(runs_again(&source("f\"{count(n - 1)}\""), "count")?);
    for label in [
        "f\"count({n})\"",
        "\"count(n)\"",
        "\"a-b\".count(\"-\")",
        "f\"{n}\".count(\"1\")",
        "str(n).count(\"1\")",
        "len(\"x\")  # count(n)",
    ] {
        assert!(!runs_again(&source(label), "count")?, "{label}");
    }
    Ok(())
}

/// A file of `count` functions where `f0` and `f1` call each other, `f2`
/// calls itself and the rest call nothing. `lambda_line` is `f3`'s body.
fn many_functions(count: usize, f3_body: &str) -> String {
    let mut source = String::new();
    for index in 0..count {
        let body = match index {
            0 => "return f1(n - 1) if n else 0".to_string(),
            1 => "return f0(n)".to_string(),
            2 => "return f2(n - 1) if n else 0".to_string(),
            3 => f3_body.to_string(),
            _ => format!("return n + {index}  # f{index}( is a comment here"),
        };
        source.push_str(&format!("def f{index}(n):\n    {body}\n\n\n"));
    }
    source
}

fn run_again_names(source: &str) -> Vec<String> {
    let owners = extract_owners(Path::new("src/lib.py"), source);
    owners
        .iter()
        .filter(|owner| runs_again_in_its_file(owner, &owners, Some(source)))
        .map(|owner| owner.name.clone())
        .collect()
}

#[test]
fn every_owner_of_one_file_shares_one_blanking_pass() {
    let source = many_functions(40, "return n");
    let owners = extract_owners(Path::new("src/lib.py"), &source);
    assert!(owners.len() >= 40, "{}", owners.len());
    // Evict whatever an earlier test on this thread left.
    assert!(run_again_names("def other(n):\n    return other(n)\n") == ["other"]);
    let before = code_only_builds();
    let again: Vec<&str> = owners
        .iter()
        .filter(|owner| runs_again_in_its_file(owner, &owners, Some(&source)))
        .map(|owner| owner.name.as_str())
        .collect();
    assert_eq!(again, ["f0", "f1", "f2"]);
    assert_eq!(
        code_only_builds() - before,
        1,
        "one pass for the whole file"
    );
}

#[test]
fn a_different_source_is_never_answered_from_the_previous_one() {
    // Same owners, same lines; only `f3` differs: it calls itself in one
    // text and names itself inside a string in the other.
    let calls = many_functions(6, "return f3(n - 1) if n else 0");
    let quoted = many_functions(6, "return 'f3(n - 1) if n else'");
    assert_eq!(calls.len(), quoted.len());
    for _ in 0..2 {
        assert_eq!(run_again_names(&calls), ["f0", "f1", "f2", "f3"]);
        assert_eq!(run_again_names(&quoted), ["f0", "f1", "f2"]);
    }
}

#[test]
fn a_line_that_spells_no_name_is_skipped_and_a_lambda_line_is_still_read() {
    // The call sits on a line with a lambda whose body is blanked: the name
    // check runs on the line as written, the call forms on the blanked line.
    let outside = many_functions(5, "return (lambda v: v)(f3(n - 1)) if n else 0");
    assert_eq!(run_again_names(&outside), ["f0", "f1", "f2", "f3"]);
    let inside = many_functions(5, "return (lambda v: f3(v))");
    assert_eq!(run_again_names(&inside), ["f0", "f1", "f2"]);
    // A construction method is found through its class name alone.
    let built = "class Node:\n    def __init__(self, depth):\n        self.child = Node(depth - 1) if depth else None\n";
    assert_eq!(run_again_names(built), ["__init__"]);
}
