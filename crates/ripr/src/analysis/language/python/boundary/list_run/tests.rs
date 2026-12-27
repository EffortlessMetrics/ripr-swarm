//! Pins for conditions over a written list (#21980, RIPR-SPEC-0028).

use crate::analysis::language::python::classify::{
    PythonNoBehaviorContext, classify_change_with_context,
};
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

/// Classify `old` -> `new` in an owner whose condition line holds `new`.
fn classify(owner: &str, old: &str, new: &str, check: &str) -> Result<ExposureClass, String> {
    let line = owner
        .lines()
        .position(|text| text.contains(new))
        .ok_or_else(|| "owner holds the condition".to_string())?;
    let text = owner.lines().nth(line).unwrap_or_default();
    let owners = extract_owners(Path::new("src/shop.py"), owner);
    let tests = extract_tests(
        Path::new("tests/test_shop.py"),
        &format!("import pytest\nfrom src.shop import pick\n\n\ndef test_pick():\n    {check}\n"),
    );
    classify_change_with_context(
        Path::new("src/shop.py"),
        line + 1,
        text,
        Some(&text.replace(new, old)),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

const EVENS: &str = "def pick(xs):\n    out = []\n    for item in xs:\n        if item % 2 == 1:\n            out.append(item)\n    return out\n";
const ANY: &str = "def pick(xs):\n    for item in xs:\n        if item % 2 == 1:\n            return True\n    return False\n";
const FIRST: &str = "def pick(xs):\n    if len(xs) > 2 and xs[0] == 2:\n        return \"big\"\n    return \"small\"\n";
const CHAIN: &str = "def pick(xs):\n    if len(xs) == 0:\n        return \"none\"\n    elif len(xs) == 2:\n        return \"one\"\n    return \"many\"\n";

#[test]
fn a_list_that_gives_two_results_is_credited() -> Result<(), String> {
    for (owner, old, new, check) in [
        (EVENS, "== 0", "== 1", "assert pick([1, 2, 3]) == [1, 3]"),
        (ANY, "== 0", "== 1", "assert pick([2, 4]) == False"),
        (FIRST, "== 1", "== 2", "assert pick([1, 5, 6]) == \"small\""),
        (CHAIN, "== 1", "== 2", "assert pick([7]) == \"many\""),
    ] {
        assert_eq!(
            classify(owner, old, new, check)?,
            ExposureClass::Exposed,
            "{check}"
        );
    }
    Ok(())
}

#[test]
fn a_list_that_gives_one_result_is_not() -> Result<(), String> {
    for (owner, old, new, check) in [
        // One odd and one even item: both versions find one.
        (ANY, "== 0", "== 1", "assert pick([1, 2]) == True"),
        (EVENS, "== 0", "== 1", "assert pick([]) == []"),
        (FIRST, "== 1", "== 2", "assert pick([1, 5]) == \"small\""),
        (CHAIN, "== 1", "== 2", "assert pick([7, 8, 9]) == \"many\""),
    ] {
        assert_ne!(
            classify(owner, old, new, check)?,
            ExposureClass::Exposed,
            "{check}"
        );
    }
    Ok(())
}
