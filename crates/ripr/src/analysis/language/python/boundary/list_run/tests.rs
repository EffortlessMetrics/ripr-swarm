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

/// #22120 review: the results differ, but the assertion reads only what both
/// have in common.
#[test]
fn an_assertion_that_holds_for_both_results_is_no_credit() -> Result<(), String> {
    for check in [
        "assert len(pick([1, 2])) == 1",
        "assert sum(pick([3, 1, 4])) == 4",
        "assert max(pick([5, 5])) == 5 or True",
        "assert len(pick([1, 2])) == size",
        "assert 7 not in pick([1, 2])",
        "got = pick([1, 2])\n    assert len(got) == 1",
        "got = len(pick([1, 2]))\n    assert got == 1",
    ] {
        assert_ne!(
            classify(EVENS, "== 0", "== 1", check)?,
            ExposureClass::Exposed,
            "{check}"
        );
    }
    for check in [
        "assert len(pick([1, 2, 3])) == 2",
        "assert len(pick([1, 2, 3])) == size",
        "assert sum(pick([3, 1, 5])) == 9",
        "assert sorted(pick([3, 1])) == [1, 3]",
        "assert set(pick([3, 1])) == {1, 3}",
        "assert pick([1, 2]) == expected",
        "assert pick([1, 2])[0] == 1",
        "got = pick([1, 2])\n    assert got == [1]",
    ] {
        assert_eq!(
            classify(EVENS, "== 0", "== 1", check)?,
            ExposureClass::Exposed,
            "{check}"
        );
    }
    Ok(())
}

/// A test that passes on neither version catches no edit, and an added flag
/// beside a length comparison keeps its own reader's answer.
#[test]
fn a_test_that_passes_on_neither_version_is_no_credit() -> Result<(), String> {
    for check in [
        "assert pick([1, 2, 3]) == [7]",
        "assert pick([1, 2, 3]) == [1, 3]\n    assert pick([5]) == []",
        "assert pick([5]) == []\n    assert pick([1, 2, 3]) == [1, 3]",
        "assert len(pick([1, 2, 3])) == 3",
        "assert pick([1, 2, 3]) == [2]\n    assert pick([5]) == [5]",
    ] {
        assert_ne!(
            classify(EVENS, "== 0", "== 1", check)?,
            ExposureClass::Exposed,
            "{check}"
        );
    }
    for check in [
        "assert pick([1, 2, 3]) == [1, 3]\n    assert pick([5]) == [5]",
        // The test nobody has adapted to the edit yet.
        "assert pick([1, 2, 3]) == [2]\n    assert pick([5]) == []",
    ] {
        assert_eq!(
            classify(EVENS, "== 0", "== 1", check)?,
            ExposureClass::Exposed,
            "{check}"
        );
    }
    Ok(())
}

/// #22120 review: a version that raises is noticed only where the exception
/// gets out of the test, or a raises check waits for it.
#[test]
fn a_raise_the_test_swallows_is_no_credit() -> Result<(), String> {
    let owner = "def pick(xs):\n    if len(xs) > 1 and xs[0] > 1:\n        raise ValueError(\"x\")\n    return len(xs)\n";
    for (check, expected) in [
        ("assert pick([2, 2]) == 2", true),
        (
            "with pytest.raises(ValueError, match=\"x\"):\n        pick([2, 2])",
            true,
        ),
        (
            "with contextlib.suppress(ValueError):\n        assert pick([2, 2]) == 2",
            false,
        ),
        ("with quiet():\n        assert pick([2, 2]) == 2", false),
        (
            "try:\n        assert pick([2, 2]) == 2\n    except ValueError:\n        pass",
            false,
        ),
    ] {
        let class = classify(owner, "len(xs) > 2", "len(xs) > 1", check)?;
        assert_eq!(class == ExposureClass::Exposed, expected, "{check}");
    }
    Ok(())
}

/// The run reads the owner as written: a default that is a name, or a second
/// binding of the owner, gives no answer.
#[test]
fn a_replaced_default_or_owner_is_no_credit() -> Result<(), String> {
    let owner = |default: &str, below: &str| {
        format!(
            "_1 = 0\n\ndef pick(xs, out={default}):\n    for item in xs:\n        if item % 2 == 1:\n            return out\n    return 0\n{below}"
        )
    };
    let check = "assert pick([1, 3]) == 1";
    for (default, below, expected) in [
        ("1", "", true),
        ("_1", "", false),
        ("1", "\npick.__defaults__ = (0,)\n", false),
        ("1", "\ndef pick(xs, out=1):\n    return 1\n", false),
    ] {
        let class = classify(&owner(default, below), "== 0", "== 1", check)?;
        assert_eq!(
            class == ExposureClass::Exposed,
            expected,
            "{default} {below}"
        );
    }
    Ok(())
}
