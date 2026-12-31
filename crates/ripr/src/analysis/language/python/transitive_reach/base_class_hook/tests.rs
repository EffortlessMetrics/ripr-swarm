#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::tests::classify_owner;
use super::*;
use crate::domain::{ExposureClass, Finding, StaticLimitKind};

fn finding(source: &str, tests: &str) -> Result<Finding, String> {
    let line = source
        .lines()
        .find(|line| line.contains("  # changed"))
        .ok_or_else(|| "the source marks its changed line".to_string())?;
    classify_owner(source, tests, "pkg/m.py", "tests/test_m.py", line)
}

/// `(what, source, tests, base class named)`.
type Row = (&'static str, String, String, Option<&'static str>);

fn class(import: &str, base: &str, method: &str) -> String {
    format!(
        "{import}\n\n\nclass C({base}):\n    n = 0\n\n    def {method}(self, value):\n        return value + 1  # changed\n"
    )
}

fn test_of(body: &str) -> String {
    format!("import json\nfrom pkg.m import C\n\n\ndef test_a():\n    {body}\n")
}

fn check(rows: Vec<Row>) -> Result<(), String> {
    for (what, source, tests, base) in rows {
        let finding = finding(&source, &tests)?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{what}");
        assert!(finding.related_tests.is_empty(), "{what}");
        let missing = finding.missing.join("\n");
        match base {
            Some(base) => {
                assert_eq!(
                    finding.static_limit_kind,
                    Some(StaticLimitKind::PythonTransitiveReachUnresolved),
                    "{what}"
                );
                assert!(
                    missing.contains(&format!("`{base}` calls")),
                    "{what}: {missing}"
                );
                assert!(
                    !missing.contains("found no Python test"),
                    "{what}: {missing}"
                );
                assert!(
                    finding.evidence.iter().any(|line| line.contains("test_a")),
                    "{what}"
                );
            }
            None => {
                assert_eq!(finding.static_limit_kind, None, "{what}");
                assert!(!missing.contains("` calls `"), "{what}: {missing}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_method_its_standard_library_base_calls_names_the_limitation() -> Result<(), String> {
    let used = || test_of("assert json.dumps(1, cls=C) == '2'");
    check(vec![
        (
            "encoder class handed to a call",
            class("import json", "json.JSONEncoder", "default"),
            used(),
            Some("JSONEncoder"),
        ),
        (
            "base imported by name",
            class("from json import JSONEncoder", "JSONEncoder", "default"),
            used(),
            Some("JSONEncoder"),
        ),
        (
            "base imported under another name",
            class("from json import JSONEncoder as Base", "Base", "default"),
            used(),
            Some("JSONEncoder"),
        ),
        (
            "parser object",
            class(
                "from html.parser import HTMLParser",
                "HTMLParser",
                "handle_data",
            ),
            test_of("c = C()\n    c.feed('a')\n    assert c.n == 0"),
            Some("HTMLParser"),
        ),
        (
            "thread",
            class("import threading", "threading.Thread", "run"),
            test_of("c = C()\n    c.start()\n    c.join()\n    assert c.n == 0"),
            Some("Thread"),
        ),
        (
            "a class of the file in between",
            class("import ast", "Base", "visit_Name").replacen(
                "class C",
                "class Base(ast.NodeVisitor):\n    pass\n\n\nclass C",
                1,
            ),
            test_of("assert C().visit(json.loads('1')) is None"),
            Some("NodeVisitor"),
        ),
        (
            "only a function of the module uses the class",
            format!(
                "{}\n\ndef dump(value):\n    return json.dumps(value, cls=C)\n",
                class("import json", "json.JSONEncoder", "default")
            ),
            "from pkg.m import dump\n\n\ndef test_a():\n    assert dump(1) == '2'\n".to_string(),
            Some("JSONEncoder"),
        ),
    ])
}

#[test]
fn any_other_method_or_base_keeps_its_line() -> Result<(), String> {
    let used = || test_of("assert json.dumps(1, cls=C) == '2'");
    check(vec![
        (
            "a method the base does not call",
            class("import json", "json.JSONEncoder", "summary"),
            used(),
            None,
        ),
        (
            "a base of that name from the project",
            class("from pkg.base import JSONEncoder", "JSONEncoder", "default"),
            used(),
            None,
        ),
        (
            "no base",
            class("import json", "object", "default"),
            used(),
            None,
        ),
        (
            "no test uses the class",
            class("import json", "json.JSONEncoder", "default"),
            "from pkg.m import other\n\n\ndef test_a():\n    assert other() == 1\n".to_string(),
            None,
        ),
        (
            "a comment is no use",
            class("import json", "json.JSONEncoder", "default"),
            test_of("assert json.dumps(1) == '1'  # not with C"),
            None,
        ),
    ])
}
