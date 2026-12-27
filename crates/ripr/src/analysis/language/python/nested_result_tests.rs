#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Nested-call activation and observation (#12182, #19169).

use super::nested_result::plain_return;

#[test]
fn plain_returns_still_need_a_scalar_binding() {
    for line in [
        "        return m + 1",
        "        return f\"@{m}\"",
        "        return m * 2 if flag else 0",
        "return 3",
    ] {
        assert!(plain_return(line).is_some(), "{line} reads values only");
    }
}

#[test]
fn returns_with_calls_or_suspension_are_not_plain() {
    for (line, why) in [
        ("        return values.append(2)", "mutates through a call"),
        ("        return helper(m)", "calls a function"),
        ("        return (yield m)", "yields"),
        ("        return await fetch", "awaits"),
        ("        return lambda: 1", "builds a lambda"),
        ("        return (n := m)", "binds with a walrus"),
        ("        total = m + 1", "is not a return"),
        ("        returned = m", "only starts like a return"),
    ] {
        assert!(plain_return(line).is_none(), "{line} {why}");
    }
}

use super::classify::classify_change_with_source;
use super::owners_tests::{extract_owners, extract_tests};
use super::{ExposureClass, Finding};
use std::path::Path;

fn nested_finding(body: &str, old: &str, tail: &str, assertion: &str) -> Result<Finding, String> {
    let file = Path::new("src/nested.py");
    let source = format!("def render(value):\n    def _name(v):\n        {body}\n    {tail}\n");
    let test =
        format!("from src.nested import render\n\ndef test_render():\n    assert {assertion}\n");
    let owners = extract_owners(file, &source);
    let tests = extract_tests(Path::new("tests/test_nested.py"), &test);
    classify_change_with_source(
        file,
        3,
        source.lines().nth(2).ok_or("missing changed line")?,
        Some(&format!("        {old}")),
        &owners,
        &tests,
        Some(&source),
    )
    .ok_or_else(|| format!("nested edit produced no finding: {source}"))
}

const NEW_KIND: &str = "return 'string' if not isinstance(v, str) else 'other'";
const OLD_KIND: &str = "return 'string' if isinstance(v, str) else 'other'";

#[test]
fn nested_call_in_an_untaken_parent_arm_needs_a_matching_input() -> Result<(), String> {
    let tail = "if value is None:\n        return _name(value)\n    return 'x'";
    let finding = nested_finding(NEW_KIND, OLD_KIND, tail, "render('a') == 'x'")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(finding.missing.iter().any(|s| s.contains("value is None")));
    let entering = nested_finding(NEW_KIND, OLD_KIND, tail, "render(None) == 'other'")?;
    assert_eq!(entering.class, ExposureClass::Exposed);
    let other_path = nested_finding(
        NEW_KIND,
        OLD_KIND,
        "if value is None:\n        return _name(value)\n    return _name(value)",
        "render('a') == 'string'",
    )?;
    assert_eq!(other_path.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn ignored_nested_results_include_predicates_and_local_edits() -> Result<(), String> {
    for (new, old) in [
        (NEW_KIND, OLD_KIND),
        (
            "if v != 'a':\n            return 1\n        return 0",
            "if v == 'a':",
        ),
        ("label = 'other'\n        return label", "label = 'string'"),
    ] {
        let finding = nested_finding(
            new,
            old,
            "_name(value)\n    return 'x'",
            "render('a') == 'x'",
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{new}");
        assert!(
            finding.missing.iter().any(|s| s.contains("result")),
            "{new}"
        );
    }
    for tail in [
        "return _name(value)",
        "result = _name(value)\n    return result",
        "_name(value)\n    return _name(value)",
    ] {
        let finding = nested_finding(NEW_KIND, OLD_KIND, tail, "render('a') == 'string'")?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{tail}");
    }
    for tail in [
        "result = _name(value)\n    return 'x'",
        "_name(value)\n    if value is None:\n        return _name(value)\n    return 'x'",
    ] {
        let finding = nested_finding(NEW_KIND, OLD_KIND, tail, "render('a') == 'x'")?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tail}");
    }
    let side_effect = nested_finding(
        "return values.append(2)",
        "return values.append(1)",
        "values = []\n    _name(value)\n    return values",
        "render('a') == [1]",
    )?;
    assert_eq!(side_effect.class, ExposureClass::Exposed);
    let old_effect = nested_finding(
        "return 0",
        "return values.append(1)",
        "values = []\n    _name(value)\n    return values",
        "render('a') == [1]",
    )?;
    assert_eq!(old_effect.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn discarded_calls_can_still_affect_the_enclosing_result() -> Result<(), String> {
    for (new, old, tail) in [
        (
            "if v == 2:\n            return True\n        return False",
            "if v == 1:",
            "seen = []\n    class Item:\n        def __eq__(self, n):\n            seen.append(n)\n            return False\n    _name(Item())\n    return seen[0]",
        ),
        (
            "n = 1 // v\n        return n",
            "n = 1 // (v+1)",
            "try:\n        _name(value)\n    except ZeroDivisionError:\n        return 2\n    return 1",
        ),
        (
            "n = missing_name\n        return n",
            "n = 1",
            "try:\n        _name(value)\n    except NameError:\n        return 2\n    return 1",
        ),
    ] {
        let finding = nested_finding(new, old, tail, "render(0) == 1")?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{new}");
    }
    Ok(())
}

#[test]
fn discarded_return_operators_can_affect_the_parent() -> Result<(), String> {
    let overloaded = nested_finding(
        "return 2 + v",
        "return 1 + v",
        "seen = []\n    class Item:\n        def __radd__(self, n):\n            seen.append(n)\n            return n\n    _name(Item())\n    return seen[0]",
        "render(0) == 1",
    )?;
    assert_eq!(overloaded.class, ExposureClass::Exposed);
    let tail =
        "try:\n        _name(value)\n    except ZeroDivisionError:\n        return 2\n    return 1";
    for operator in ["/", "//", "%"] {
        let by_input = format!("return 1 {operator} v");
        let by_one = format!("return 1 {operator} 1");
        for (new, old, assertion) in [
            (&by_input, &by_one, "render(0) == 1"),
            (&by_one, &by_input, "render(0) == 2"),
        ] {
            let observed = nested_finding(new, old, tail, assertion)?;
            assert_eq!(observed.class, ExposureClass::Exposed, "{new} vs {old}");
        }
    }
    Ok(())
}

#[test]
fn discarded_scalar_returns_keep_the_result_gap() -> Result<(), String> {
    for (new, old, arg) in [
        ("return v + 2", "return v + 1", "3"),
        ("return v / 2", "return v / 1", "value"),
        ("return v + 'str'", "return v + 'abc'", "'a'"),
        ("return f\"#{v}\"", "return f\"@{v}\"", "'a'"),
        ("return 2", "return 1", "value"),
    ] {
        let tail = format!("_name({arg})\n    return 1");
        let finding = nested_finding(new, old, &tail, "render(0) == 1")?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{new}");
        assert!(
            finding.missing.iter().any(|s| s.contains("result")),
            "{new}"
        );
    }
    Ok(())
}
