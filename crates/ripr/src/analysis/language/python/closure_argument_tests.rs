#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for the short-circuiting local closure argument gate (#18096).

use super::owners_tests::{extract_owners, extract_tests};
use super::*;

const SOURCE: &str = "def get_objects(user=None):\n    events = []\n\n    def permitted(model_name):\n        return user is None or user.has_perm(model_name)\n\n    if permitted(\"medication\"):\n        events.append(\"medication\")\n    return events\n";

fn classify(source: &str, test_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/timeline.py"), source);
    let tests = extract_tests(Path::new("tests/test_timeline.py"), test_source);
    classify_change_with_source(
        Path::new("src/timeline.py"),
        7,
        "    if permitted(\"note\"):",
        Some("    if permitted(\"medication\"):"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "a closure argument change should classify".to_string())
}

#[test]
fn settled_guard_does_not_expose_a_changed_closure_argument() -> Result<(), String> {
    let finding = classify(
        SOURCE,
        "from src.timeline import get_objects\n\n\ndef test_events():\n    assert get_objects() == [\"medication\"]\n    assert get_objects(None) == [\"medication\"]\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn one_call_that_leaves_the_guard_open_keeps_the_verdict() -> Result<(), String> {
    let finding = classify(
        SOURCE,
        "from src.timeline import get_objects\n\n\ndef test_events():\n    assert get_objects() == [\"medication\"]\n    assert get_objects(Viewer()) == []\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn guard_over_the_closures_own_argument_keeps_the_verdict() -> Result<(), String> {
    let source = SOURCE.replace("user is None or", "model_name is None or");
    let finding = classify(
        &source,
        "from src.timeline import get_objects\n\n\ndef test_events():\n    assert get_objects() == [\"medication\"]\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}
