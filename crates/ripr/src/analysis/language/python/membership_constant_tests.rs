#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for membership in a module tuple constant (#17965; RIPR-SPEC-0260,
//! "Understood guard forms"): `if name in COLORS:` reads like the display it
//! names only when nothing can make `COLORS` mean another value.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/shop.py";
const TEST_FILE: &str = "tests/test_shop.py";
const OLD: &str = "        return 10";
const PLAIN: &str = "COLORS = (\"red\", \"green\")\n";

/// Classify the `return 11` line of `owner` against a test whose body is
/// `test_body` (already indented).
fn classify_marked(owner: &str, test_body: &str) -> Result<ExposureClass, String> {
    let line = owner
        .lines()
        .position(|line| line.trim() == "return 11")
        .ok_or("owner has a `return 11` line")?
        + 1;
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &format!(
            "from src import shop\nfrom src.shop import code\n\n\ndef test_code():\n{test_body}"
        ),
    );
    classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        "        return 11",
        Some(OLD),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

fn classify(owner: &str, call: &str, expected: &str) -> Result<ExposureClass, String> {
    classify_marked(owner, &format!("    assert {call} == {expected}\n"))
}

/// `prelude`, then an owner whose arm sits under `if {guard}:`.
fn guarded(prelude: &str, guard: &str) -> String {
    format!("{prelude}\n\ndef code(name):\n    if {guard}:\n        return 11\n    return 0\n")
}

#[test]
fn an_input_absent_from_the_tuple_constant_does_not_credit() -> Result<(), String> {
    let owner = guarded(PLAIN, "name in COLORS");
    assert_eq!(
        classify(&owner, "code(\"pink\")", "0")?,
        ExposureClass::WeaklyExposed
    );
    // A member enters the arm.
    assert_eq!(
        classify(&owner, "code(\"red\")", "11")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn not_in_the_tuple_constant_reads_the_other_way() -> Result<(), String> {
    let owner = guarded(PLAIN, "name not in COLORS");
    assert_eq!(
        classify(&owner, "code(\"red\")", "0")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify(&owner, "code(\"pink\")", "11")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_annotated_or_one_element_tuple_constant_is_read() -> Result<(), String> {
    for prelude in [
        "COLORS: tuple[str, ...] = (\"red\", \"green\")\n",
        "COLORS = (\"red\",)\n",
        "COLORS = \"red\", \"green\"\n",
    ] {
        let owner = guarded(prelude, "name in COLORS");
        assert_eq!(
            classify(&owner, "code(\"pink\")", "0")?,
            ExposureClass::WeaklyExposed,
            "{prelude}"
        );
        assert_eq!(
            classify(&owner, "code(\"red\")", "11")?,
            ExposureClass::Exposed,
            "{prelude}"
        );
    }
    Ok(())
}

#[test]
fn an_early_exit_on_the_tuple_constant_is_read() -> Result<(), String> {
    let owner = format!(
        "{PLAIN}\n\ndef code(name):\n    if name not in COLORS:\n        return 0\n    if name:\n        return 11\n    return 1\n"
    );
    assert_eq!(
        classify(&owner, "code(\"pink\")", "0")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify(&owner, "code(\"red\")", "11")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_constant_that_may_hold_another_value_keeps_credit() -> Result<(), String> {
    for prelude in [
        // In-place mutable containers are not read.
        "COLORS = [\"red\", \"green\"]\n",
        "COLORS = {\"red\", \"green\"}\n",
        "COLORS = {\"red\": 1, \"green\": 2}\n",
        // Rebound, extended or conditionally bound.
        "COLORS = (\"red\", \"green\")\nCOLORS = (\"pink\",)\n",
        "COLORS = (\"red\", \"green\")\nCOLORS += (\"pink\",)\n",
        "import os\nif os.name:\n    COLORS = (\"red\", \"green\")\n",
        // A function elsewhere rebinds it.
        "COLORS = (\"red\", \"green\")\n\n\ndef widen():\n    global COLORS\n    COLORS = (\"pink\",)\n",
        // A computed element, a call, an empty tuple.
        "BASE = \"red\"\nCOLORS = (BASE, \"green\")\n",
        "COLORS = tuple([\"red\", \"green\"])\n",
        "COLORS = ()\n",
    ] {
        let owner = guarded(prelude, "name in COLORS");
        assert_eq!(
            classify(&owner, "code(\"pink\")", "0")?,
            ExposureClass::Exposed,
            "{prelude}"
        );
    }
    Ok(())
}

#[test]
fn an_owner_that_may_shadow_the_constant_keeps_credit() -> Result<(), String> {
    for owner in [
        // A parameter of the same name.
        format!(
            "{PLAIN}\n\ndef code(name, COLORS=(\"pink\",)):\n    if name in COLORS:\n        return 11\n    return 0\n"
        ),
        // A local binding before the guard.
        format!(
            "{PLAIN}\n\ndef code(name):\n    COLORS = (\"pink\",)\n    if name in COLORS:\n        return 11\n    return 0\n"
        ),
        // A nested scope or lambda the reader does not follow.
        format!(
            "{PLAIN}\n\ndef code(name):\n    def inner():\n        return 1\n    if name in COLORS:\n        return 11\n    return 0\n"
        ),
        format!(
            "{PLAIN}\n\ndef code(name):\n    key = lambda value: value\n    if name in COLORS:\n        return 11\n    return 0\n"
        ),
        // Not the bare constant.
        format!(
            "{PLAIN}\n\ndef code(name):\n    if name in COLORS[:1]:\n        return 11\n    return 0\n"
        ),
        format!(
            "{PLAIN}\n\ndef code(name):\n    if name in COLORS.__class__(\"pink\"):\n        return 11\n    return 0\n"
        ),
    ] {
        assert_eq!(
            classify(&owner, "code(\"pink\")", "0")?,
            ExposureClass::Exposed,
            "{owner}"
        );
    }
    Ok(())
}

#[test]
fn a_test_that_names_the_constant_keeps_credit() -> Result<(), String> {
    let owner = guarded(PLAIN, "name in COLORS");
    for body in [
        "    shop.COLORS = (\"pink\",)\n    assert code(\"pink\") == 0\n",
        "    setattr(shop, \"COLORS\", (\"pink\",))\n    assert code(\"pink\") == 0\n",
    ] {
        assert_eq!(
            classify_marked(&owner, body)?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    Ok(())
}
