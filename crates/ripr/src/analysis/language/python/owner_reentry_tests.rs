//! Calls back into an owner against the rules that read test calls (#19548).
//!
//! Each case is one owner whose changed line no test call activates, with a
//! `fallback` function the owner calls on a path a test does take. With an
//! inert `fallback` the rule names its gap; once `fallback` calls the owner
//! with the activating input, the test does observe the edit and the gap is
//! withdrawn.

use super::classify::classify_change_with_source;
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
        "from src.lib import fee\n\n\ndef test_fee():\n    assert fee(0) == 7\n    assert fee(5) == 1\n",
        "fee(500)",
        "7",
    ),
    (
        "match_arm",
        "def kind(value):\n    match value:\n        case 0:\n            return fallback()\n        case int():\n            return \"int\"\n        case _:\n            return \"other\"\n\n\ndef fallback():\n    return {BACK}\n",
        8,
        "            return \"misc\"",
        "from src.lib import kind\n\n\ndef test_kind():\n    assert kind(0) == \"zero\"\n    assert kind(5) == \"int\"\n",
        "kind(\"x\")",
        "\"zero\"",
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
        "def get_objects(user=None, alt=False):\n    events = []\n    if alt:\n        return fallback()\n\n    def permitted(model_name):\n        return user is None or user.has_perm(model_name)\n\n    if permitted(\"medication\"):\n        events.append(\"medication\")\n    return events\n\n\ndef fallback():\n    return {BACK}\n",
        9,
        "    if permitted(\"note\"):",
        "from src.lib import get_objects\n\n\ndef test_events():\n    assert get_objects() == [\"medication\"]\n    assert get_objects(None, True) == []\n",
        "get_objects(Viewer())",
        "[]",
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
        "n",
    ),
    (
        "truthiness_direct_recursion",
        "def pick(x, d):\n    if x is None:\n        return d\n    return {BACK}\n",
        2,
        "    if not x:",
        "from src.lib import pick\n\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert pick(5, 3) == 3\n",
        "pick(x - 5, d)",
        "x",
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
        "method_names_own_class_no_cycle",
        "class Meter:\n    def rate(self, n):\n        if n > 100:\n            return {BACK}\n        return 1\n\n    def other(self):\n        return 3\n",
        3,
        "        if n >= 100:",
        "from src.lib import Meter\n\n\ndef test_rate():\n    assert Meter().rate(5) == 1\n    assert Meter().rate(500) == 2\n",
        "Meter().other() - 1",
        "2",
    ),
];

/// The rules that withhold until one test call witnesses the edit keep
/// withholding: a call back into the owner is not a witness they can read.
const WITHHELD_EITHER_WAY: &[&str] = &["range", "match_alternatives"];

/// Shapes with no cycle through the owner: the gap stands.
const NO_CYCLE: &[&str] = &["plain_caller_no_cycle", "method_names_own_class_no_cycle"];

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
    assert_eq!(withdrawn, 14);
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
fn rules_that_wait_for_a_witness_keep_withholding() -> Result<(), String> {
    assert_eq!(
        classes("range")?,
        (ExposureClass::StaticUnknown, ExposureClass::StaticUnknown)
    );
    assert_eq!(
        classes("match_alternatives")?,
        (ExposureClass::WeaklyExposed, ExposureClass::WeaklyExposed)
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
    let text = format!("{finding:?}");
    assert!(text.contains("runs again inside a test call"), "{text}");
    assert!(!text.contains("Add a test"), "{text}");
    Ok(())
}

#[test]
fn a_walk_past_its_budget_counts_as_a_call_back() -> Result<(), String> {
    // `fee` reaches `step0`, each step the next; only the last mentions
    // `fee`. Past the budget the walk stops reading and withdraws the gap.
    let chain = |steps: usize| {
        let mut source = String::from(
            "def fee(n):\n    if n == 0:\n        return step0()\n    if n > 100:\n        return 2\n    return 1\n",
        );
        for step in 0..steps {
            let next = if step + 1 == steps {
                "fee(100)".to_string()
            } else {
                format!("step{}()", step + 1)
            };
            source.push_str(&format!("\n\ndef step{step}():\n    return {next}\n"));
        }
        source
    };
    let tests = "from src.lib import fee\n\n\ndef test_fee():\n    assert fee(0) == 2\n    assert fee(5) == 1\n    assert fee(500) == 2\n";
    for steps in [3, 80] {
        let finding = classify_edit(&chain(steps), 4, "    if n >= 100:", tests)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{steps} steps");
    }
    // The same long chain with no way back keeps the gap: the first pass
    // finds no function that mentions `fee` and never starts the walk.
    let open = chain(80).replace("fee(100)", "2");
    let finding = classify_edit(&open, 4, "    if n >= 100:", tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}
