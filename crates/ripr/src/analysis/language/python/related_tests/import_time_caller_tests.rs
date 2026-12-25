//! Tests for the import-time caller reading of the weak `helper_owner_call`
//! relation (#18964): a top-level helper that only module-level statements
//! call is reached by a test that imports its module through another owner,
//! with reach-only evidence that never grades an oracle or earns `exposed`.

use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::*;
use std::path::Path;

const HELPER_BODY: &str = "PLURALS = []\n\n\ndef _irregular(singular, plural):\n    PLURALS.insert(0, (singular, plural))\n\n\ndef pluralize(word):\n    for key, value in PLURALS:\n        if word == key:\n            return value\n    return word + 's'\n";
const CHANGED_LINE: &str = "    PLURALS.insert(0, (singular, plural))";
const TEST_PY: &str = "from src.mini import pluralize\n\n\ndef test_pluralize_irregular():\n    assert pluralize('person') == 'people'\n";

fn finding_for(source: &str, tests_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/mini.py"), source);
    let tests = extract_tests(Path::new("tests/test_mini.py"), tests_source);
    assert!(
        owners
            .iter()
            .any(|owner| owner.qualified_name == "_irregular"),
        "fixture must parse the helper owner"
    );
    assert_eq!(tests.len(), 1, "fixture must parse exactly one test");
    classify_change(Path::new("src/mini.py"), 5, CHANGED_LINE, &owners, &tests)
        .ok_or_else(|| "expected a finding for the changed helper line".to_string())
}

fn import_time_called(source: &str, name: &str) -> Result<bool, String> {
    extract_owners(Path::new("src/mini.py"), source)
        .iter()
        .find(|owner| owner.qualified_name == name)
        .map(|owner| owner.class_facts.import_time_called)
        .ok_or_else(|| format!("fixture must parse owner `{name}`"))
}

#[test]
fn given_module_level_calls_of_a_registration_helper_then_an_importing_test_is_weakly_related()
-> Result<(), String> {
    let source =
        format!("{HELPER_BODY}\n\n_irregular('person', 'people')\n_irregular('man', 'men')\n");
    assert!(import_time_called(&source, "_irregular")?);
    assert!(!import_time_called(&source, "pluralize")?);

    let finding = finding_for(&source, TEST_PY)?;

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.related_tests.len(), 1);
    let row = &finding.related_tests[0];
    assert_eq!(row.name, "test_pluralize_irregular");
    // The caller-reach row shows the test's assertion (#17855) but does not
    // grade it against the changed helper.
    assert_eq!(
        row.oracle.as_deref(),
        Some("assert pluralize('person') == 'people'")
    );
    assert_eq!(row.oracle_strength, OracleStrength::Unknown);
    for expected in [
        "related_test_relation: helper_owner_call (test_pluralize_irregular)",
        "related_test_uncertain: helper_owner_call (test_pluralize_irregular)",
        "helper_owner_call: module-level code calls _irregular at import time; the test imports its module through pluralize (test_pluralize_irregular)",
    ] {
        assert!(
            finding.evidence.iter().any(|line| line == expected),
            "missing `{expected}` in {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn given_an_assignment_of_the_helper_call_at_module_level_then_it_counts() -> Result<(), String> {
    let source = format!("{HELPER_BODY}\n\nREGISTERED = _irregular('person', 'people')\n");
    assert!(import_time_called(&source, "_irregular")?);
    let annotated = format!("{HELPER_BODY}\n\nREGISTERED: None = _irregular('person', 'people')\n");
    assert!(import_time_called(&annotated, "_irregular")?);
    Ok(())
}

#[test]
fn given_the_call_only_under_a_main_guard_then_the_helper_stays_no_static_path()
-> Result<(), String> {
    let source = format!(
        "{HELPER_BODY}\n\nif __name__ == '__main__':\n    _irregular('person', 'people')\n"
    );
    assert!(!import_time_called(&source, "_irregular")?);

    let finding = finding_for(&source, TEST_PY)?;

    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn given_guarded_or_nested_or_early_calls_then_none_is_an_import_time_call() -> Result<(), String> {
    for (label, tail) in [
        (
            "type_checking",
            "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    _irregular('a', 'b')\n",
        ),
        (
            "import_fallback",
            "try:\n    import fast\nexcept ImportError:\n    _irregular('a', 'b')\n",
        ),
        ("loop", "for pair in [('a', 'b')]:\n    _irregular(*pair)\n"),
        (
            "nested_argument",
            "register = list\nregister(_irregular('a', 'b'))\n",
        ),
        (
            "attribute_call",
            "import src.mini as self_module\nself_module._irregular('a', 'b')\n",
        ),
        (
            "function_body",
            "def register():\n    _irregular('a', 'b')\n",
        ),
        ("class_body", "class Registry:\n    _irregular('a', 'b')\n"),
    ] {
        let source = format!("{HELPER_BODY}\n\n{tail}");
        assert!(
            !import_time_called(&source, "_irregular")?,
            "{label} must not be an import-time call"
        );
    }
    let early = format!("_irregular('a', 'b')\n\n\n{HELPER_BODY}");
    assert!(
        !import_time_called(&early, "_irregular")?,
        "a call before the def is not a call of this function"
    );
    let coroutine = "async def _irregular(singular, plural):\n    return (singular, plural)\n\n\n_irregular('a', 'b')\n";
    assert!(
        !import_time_called(coroutine, "_irregular")?,
        "calling a coroutine function only builds the coroutine"
    );
    Ok(())
}

#[test]
fn given_a_call_only_inside_an_uncalled_function_then_the_helper_stays_no_static_path()
-> Result<(), String> {
    let source = format!("{HELPER_BODY}\n\ndef register():\n    _irregular('person', 'people')\n");

    let finding = finding_for(&source, TEST_PY)?;

    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn given_a_test_that_reaches_no_owner_of_the_module_then_the_helper_stays_no_static_path()
-> Result<(), String> {
    let source = format!("{HELPER_BODY}\n\n_irregular('person', 'people')\n");
    let unrelated = "def test_other():\n    assert 1 + 1 == 2\n";

    let finding = finding_for(&source, unrelated)?;

    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn given_a_test_that_calls_a_same_named_function_of_another_module_then_no_relation()
-> Result<(), String> {
    let source = format!("{HELPER_BODY}\n\n_irregular('person', 'people')\n");
    let rival = "def pluralize(word):\n    return word + 'z'\n";
    let mut owners = extract_owners(Path::new("src/mini.py"), &source);
    owners.extend(extract_owners(Path::new("src/other.py"), rival));
    super::apply_rival_definition_modules(&mut owners, &[]);
    let classify = |tests_source: &str| {
        let tests = extract_tests(Path::new("tests/test_mini.py"), tests_source);
        assert_eq!(tests.len(), 1, "fixture must parse exactly one test");
        classify_change(Path::new("src/mini.py"), 5, CHANGED_LINE, &owners, &tests)
            .ok_or_else(|| "expected a finding for the changed helper line".to_string())
    };
    let other_module = "from src.other import pluralize\n\n\ndef test_other_pluralize():\n    assert pluralize('person') == 'people'\n";

    let finding = classify(other_module)?;

    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    // The same workspace with the test importing the helper's own module
    // keeps the relation, so the rival definition alone withholds it.
    assert_eq!(classify(TEST_PY)?.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn given_a_helper_rebound_after_its_module_level_call_then_no_relation() -> Result<(), String> {
    let source = format!("{HELPER_BODY}\n\n_irregular('person', 'people')\n_irregular = print\n");

    let finding = finding_for(&source, TEST_PY)?;

    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    Ok(())
}
