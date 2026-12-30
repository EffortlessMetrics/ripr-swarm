#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::{mark_watching_files, only_emits_a_message};
use crate::analysis::language::python::classify::classify_change_with_source;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const OLD: &str = "old text";
const NEW: &str = "new words";

/// Whether the edit of `OLD` to `NEW` in `body` of `def f(n)` only changes a
/// message.
fn only_a_message(body: &str) -> Option<bool> {
    let source =
        format!("import logging\nimport warnings\n\n\ndef f(n):\n{body}\n    return abs(n)\n");
    let at = source.lines().position(|line| line.contains(OLD))?;
    let old = source.lines().nth(at)?.to_string();
    Some(only_emits_a_message(
        &source.replacen(OLD, NEW, 1),
        at + 1,
        Some(&old),
    ))
}

#[test]
fn a_warning_or_log_message_is_no_part_of_the_result() {
    for body in [
        "    warnings.warn(\"old text\", DeprecationWarning, stacklevel=2)",
        "    warnings.warn(\n        \"old text\",\n        DeprecationWarning,\n    )",
        "    warnings.warn(\n        \"a \"\n        \"old text\"\n    )",
        "    logging.warning(\n        \"old text %s\",\n        n,\n    )",
        "    message = \"old text\"\n    warnings.warn(message, DeprecationWarning)",
        "    if n > 0:\n        message = (\n            \"old text\"\n            \" more\"\n        )\n        warnings.warn(message)",
        "    from warnings import warn\n    warn(f\"old text {n}\")",
    ] {
        assert_eq!(only_a_message(body), Some(true), "{body}");
    }
}

#[test]
fn a_text_that_goes_elsewhere_keeps_its_reading() {
    for body in [
        // Another object's method may raise or store it.
        "    parser.error(\"old text\")",
        "    n.warn(\"old text\")",
        "    catalog.error(\"old text\")",
        // The local is read by something else.
        "    message = \"old text\"\n    warnings.warn(message)\n    n = len(message)",
        "    message = \"old text\"\n    warnings.warn(message)\n    n = f\"{message}\"",
        "    message = \"old text\"\n    warnings.warn(message)\n    print(locals())",
        "    message = \"old text\"",
        // The name is not the module here.
        "    warnings = n\n    warnings.warn(\"old text\")",
        "    def g(warnings):\n        warnings.warn(\"old text\")\n        return warnings.value",
        // The changed line holds another statement.
        "    warnings.warn(\"old text\"); n = take(n)",
        // An argument may do something of its own.
        "    warnings.warn(\"old text\" + take(n))",
        "    n = str(\"old text\")",
    ] {
        assert_eq!(only_a_message(body), Some(false), "{body}");
    }
}

#[test]
fn the_old_line_has_to_be_a_message_too() {
    let source = "import warnings\n\n\ndef f(n):\n    if n < 0:\n        warnings.warn(\n            \"new\",\n        )\n    return n\n";
    for (line, old, wanted) in [
        (6, None, true),
        (7, None, true),
        (6, Some("        warnings.warn(\"old\")"), true),
        (7, Some("            \"old\","), true),
        (6, Some("        return 0"), false),
        (6, Some("        n = take("), false),
        (9, Some("    return -n"), false),
    ] {
        assert_eq!(
            only_emits_a_message(source, line, old),
            wanted,
            "{line} {old:?}"
        );
    }
}

#[test]
fn a_test_that_may_look_at_messages_keeps_the_credit() -> Result<(), String> {
    let source = "import warnings\n\n\ndef f(n):\n    warnings.warn(\n        \"new\",\n    )\n    return abs(n)\n";
    let file = Path::new("src/m.py");
    for (test, class) in [
        (
            "def test_f():\n    assert f(-3) == 3\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "def test_f():\n    with pytest.warns(UserWarning, match=\"new\"):\n        assert f(-3) == 3\n",
            ExposureClass::Exposed,
        ),
        (
            "def test_f(recwarn):\n    assert f(-3) == 3\n    assert str(recwarn[0].message) == \"new\"\n",
            ExposureClass::Exposed,
        ),
    ] {
        let tests = format!("import pytest\nfrom src.m import f\n\n\n{test}");
        let finding = classify_change_with_source(
            file,
            6,
            "        \"new\",",
            Some("        \"old\","),
            &extract_owners(file, source),
            &extract_tests(Path::new("tests/test_m.py"), &tests),
            Some(source),
        )
        .ok_or("the edit must produce a finding")?;
        assert_eq!(finding.class, class, "{test}");
    }
    Ok(())
}

#[test]
fn code_beside_the_tests_may_watch_for_messages() {
    let test = "def test_f():\n    assert f(-3) == 3\n";
    for (beside, watches) in [
        ("import logging\nfrom src.catalog import f", false),
        ("# mock the logger output later", false),
        ("from pytest import warns as expect", true),
        ("from src.catalog import f as call", false),
        ("def call(n):\n    return f(n)", false),
        (
            "def call(n):\n    with warnings.catch_warnings(record=True) as seen:\n        return f(n)",
            true,
        ),
        (
            "pytestmark = pytest.mark.filterwarnings(\"error\", \"ignore:old\")",
            true,
        ),
        (
            "class Base:\n    def setUp(self):\n        logging.getLogger().addHandler(self.seen)",
            true,
        ),
        (
            "@pytest.fixture(autouse=True)\ndef quiet(monkeypatch):\n    monkeypatch.setattr(m, \"logger\", None)",
            true,
        ),
        // Another test's own watching is no part of this one.
        (
            "def test_g():\n    with pytest.warns(UserWarning):\n        f(-1)",
            false,
        ),
    ] {
        let source = format!("{beside}\n\n\n{test}");
        let file = Path::new("tests/test_m.py");
        let mut tests = extract_tests(file, &source);
        assert!(!tests.is_empty());
        let sources: HashMap<PathBuf, String> = [(file.to_path_buf(), source)].into();
        mark_watching_files(&mut tests, &sources);
        assert!(
            tests
                .iter()
                .all(|test| test.file_watches_messages == watches),
            "{beside}"
        );
    }
}
