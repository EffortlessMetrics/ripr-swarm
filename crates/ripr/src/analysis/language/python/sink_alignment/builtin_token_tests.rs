//! A Python builtin name on the changed line is not changed-sink identity
//! (#19068): an assertion that also spells `str` must not credit
//! `changed_sink_token`.

use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::*;
use super::is_python_builtin_name;
use std::path::Path;

const OWNER_FILE: &str = "src/rx.py";
const TEST_FILE: &str = "tests/test_rx.py";

/// The schema `Regex.__init__` shape: a conditional expression whose true arm
/// only `repr` reads, annotated `str` and calling the builtin `str`.
const OWNER: &str = "import re\n\n\nclass Regex:\n    def __init__(self, pattern, flags=0):\n        self._pattern_str = pattern\n        self._label: str = \"flags=\" - str(flags) if flags else \"\"\n        self._pattern = re.compile(pattern, flags=flags)\n\n    def __repr__(self):\n        return f\"Regex({self._pattern_str!r}, {self._label})\"\n\n    def validate(self, data):\n        if self._pattern.search(data):\n            return data\n        raise ValueError(data)\n";
const OLD_LINE: &str = "        self._label: str = \"flags=\" + str(flags) if flags else \"\"";

fn classify_label_edit(test_body: &str) -> Result<crate::domain::Finding, String> {
    let owners = extract_owners(Path::new(OWNER_FILE), OWNER);
    let test_source = format!("from src.rx import Regex\n\n\n{test_body}");
    let tests = extract_tests(Path::new(TEST_FILE), &test_source);
    let new_line = OWNER.lines().nth(6).ok_or("owner has no line 7")?;
    classify::classify_change_with_context(
        Path::new(OWNER_FILE),
        7,
        new_line,
        Some(OLD_LINE),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        None,
    )
    .ok_or_else(|| "changed line should classify".to_string())
}

#[test]
fn a_builtin_call_in_the_assertion_does_not_credit_the_changed_sink() -> Result<(), String> {
    for body in [
        // The builtin `str` wraps a constructor argument.
        "def test_regex():\n    assert Regex(str(\"foo\")).validate(\"afoot\") == \"afoot\"\n",
        // The builtin `str` is a schema value in the asserted expression.
        "def test_regex():\n    assert Regex(\"foo\").validate(str(\"afoot\")) == \"afoot\"\n",
    ] {
        let finding = classify_label_edit(body)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{body}");
        assert_ne!(
            finding.oracle_alignment.as_deref(),
            Some("changed_sink_token"),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_changed_sink_name_in_the_assertion_still_credits() -> Result<(), String> {
    // Control: an assertion that reads the changed attribute keeps the
    // changed-sink-token credit the builtin filter must not remove.
    let finding = classify_label_edit(
        "def test_label():\n    assert Regex(\"foo\", 2)._label == \"flags=2\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn builtin_names_are_dropped_from_the_change_tokens_only_as_whole_names() {
    assert!(is_python_builtin_name("str"));
    assert!(is_python_builtin_name("isinstance"));
    assert!(!is_python_builtin_name("strip_prefix"));
    assert!(!is_python_builtin_name("_label"));
    assert!(!is_python_builtin_name("flags"));
}
