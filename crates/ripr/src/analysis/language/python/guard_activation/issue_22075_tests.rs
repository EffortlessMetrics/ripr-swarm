#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #22075: continuation-line parameter rebounding and guarded-arm reason wording.

use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

fn replaced(
    source: &str,
    tests: &[(&Path, &str)],
    line: usize,
    before: &str,
    after: &str,
) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let mut extracted = Vec::new();
    for (path, body) in tests {
        extracted.extend(extract_tests(path, body));
    }
    classify_change_with_source(
        file,
        line,
        after,
        Some(before),
        &owners,
        &extracted,
        Some(source),
    )
    .ok_or_else(|| "behavioral fixture must produce a finding".to_string())
}

#[test]
fn baseline_earlier_exit_final_return_is_weak() -> Result<(), String> {
    let owner = "def pairs(xs):\n    for x in xs:\n        return [x, 7]\n    return {\"a\": 10, \"b\": 7}\n";
    let finding = replaced(
        owner,
        &[(
            Path::new("tests/test_subject.py"),
            "from src.subject import pairs\n\ndef test_pairs():\n    r = pairs([1, 2, 3])\n    assert r[\"a\"] == 1\n",
        )],
        4,
        "    return {\"a\": 10, \"b\": 7}",
        "    return {\"a\": 20, \"b\": 7}",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

fn reason(finding: &Finding) -> String {
    finding
        .activation
        .missing_discriminators
        .first()
        .map(|missing| missing.reason.clone())
        .unwrap_or_default()
}

/// Issue body item 1: a `for` target split across lines must rebind the parameter.
#[test]
fn continuation_line_for_rebinding_reads_exposed() -> Result<(), String> {
    let owner = "def clamp(num, top):\n    for (\n        num\n    ) in ([1] if isinstance(num, str) else [num]): pass\n    if num > top:\n        return 0\n    return num + \"x\"\n";
    let tests = [(
        Path::new("tests/test_subject.py"),
        "import pytest\nfrom src.subject import clamp\n\n\ndef test_clamp():\n    with pytest.raises(TypeError):\n        clamp(\"a\", 5)\n    assert clamp(12, 9) == 0\n",
    )];
    let finding = replaced(owner, &tests, 6, "    return num + \"x\"", "    return 1")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");

    for header in [
        "    for (\n        num,\n    ) in ([1] if isinstance(num, str) else [num]): pass\n",
        "    async for (\n        num,\n    ) in ([1] if isinstance(num, str) else [num]): pass\n",
        "    match num:\n        case (\n            num\n        ):\n            pass\n",
    ] {
        let owner = format!(
            "def clamp(num, top):\n{header}    if num > top:\n        return 0\n    return num + \"x\"\n"
        );
        let changed_line = owner
            .lines()
            .position(|line| line.contains("return num"))
            .ok_or("fixture return line")?
            + 1;
        let exposed = replaced(
            &owner,
            &tests,
            changed_line,
            "    return num + \"x\"",
            "    return 1",
        )?;
        assert_eq!(exposed.class, ExposureClass::Exposed, "{header}{exposed:?}");
    }

    Ok(())
}

/// Multi-line call arguments must not count as parameter rebinding (#22075 review).
#[test]
fn multiline_call_argument_does_not_rebind_parameter() -> Result<(), String> {
    let owner = "def clamp(num, top):\n    helper(\n        num,\n        top,\n    )\n    if num > top:\n        return 0\n    return num + \"x\"\n";
    let finding = replaced(
        owner,
        &[(
            Path::new("tests/test_subject.py"),
            "from src.subject import clamp\n\n\ndef test_clamp():\n    assert clamp(12, 9) == 0\n",
        )],
        8,
        "    return num + \"x\"",
        "    return 1",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn unrebound_parameter_with_guard_only_stays_weak() -> Result<(), String> {
    let owner =
        "def clamp(num, top):\n    if num > top:\n        return 0\n    return num + \"x\"\n";
    let finding = replaced(
        owner,
        &[(
            Path::new("tests/test_subject.py"),
            "from src.subject import clamp\n\n\ndef test_clamp():\n    assert clamp(12, 9) == 0\n",
        )],
        4,
        "    return num + \"x\"",
        "    return 1",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn item2_assert_only_on_early_exit_is_weak() -> Result<(), String> {
    let owner = "def clamp(items, num, top):\n    if num > top:\n        return 0\n    for item in items:\n        return item\n    return num + \"x\"\n";
    let finding = replaced(
        owner,
        &[(
            Path::new("tests/test_subject.py"),
            "from src.subject import clamp\n\n\ndef test_clamp():\n    assert clamp([], 12, 9) == 0\n",
        )],
        6,
        "    return num + \"x\"",
        "    return 1",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

/// Item 2: a raising call must not be described as leaving at a later loop exit.
#[test]
fn raising_call_reason_names_the_comparison_not_a_later_loop() -> Result<(), String> {
    let owner = "def clamp(items, num, top):\n    if num > top:\n        return 0\n    for item in items:\n        return item\n    return num + \"x\"\n";
    let tests = [(
        Path::new("tests/test_subject.py"),
        "import pytest\nfrom src.subject import clamp\n\n\ndef test_clamp():\n    with pytest.raises(TypeError):\n        clamp([7], \"a\", 5)\n    assert clamp([], 12, 9) == 0\n",
    )];
    let finding = replaced(owner, &tests, 6, "    return num + \"x\"", "    return 1")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let reason = reason(&finding);
    assert!(reason.contains("the related call on test line"), "{reason}");
    assert!(!reason.contains("len(items)"), "{reason}");
    assert!(
        reason.contains("num > top") || reason.contains("no other strong related test input"),
        "{reason}"
    );
    Ok(())
}

/// Item 3: when an input is shown to pass a loop, the reason must not claim none is.
#[test]
fn loop_passage_reason_mentions_an_observed_empty_input() -> Result<(), String> {
    let owner = "def clamp(items, num, top):\n    for item in items:\n        return item\n    if num > top:\n        return 0\n    return num + \"x\"\n";
    let tests = [(
        Path::new("tests/test_subject.py"),
        "from src.subject import clamp\n\n\ndef test_clamp():\n    assert clamp([], 8, 4) == 0\n",
    )];
    let finding = replaced(owner, &tests, 6, "    return num + \"x\"", "    return 1")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let reason = reason(&finding);
    assert!(
        !reason.contains("is shown to get past the preceding early exit"),
        "{reason}"
    );
    assert!(
        reason.contains("num > top") || reason.contains("len(items) > 0"),
        "{reason}"
    );
    Ok(())
}

/// Item 4 (#8114199824): raising lines dedupe by file as well as line number.
#[test]
fn raising_lines_in_two_files_use_plural_wording() -> Result<(), String> {
    let owner = "def clamp(n, top):\n    if n > top:\n        return 0\n    return n + \"x\"\n";
    let test_a = "import pytest\nfrom src.subject import clamp\n\ndef test_a():\n    with pytest.raises(TypeError):\n        clamp(\"a\", 5)\n    assert clamp(9, 5) == 0\n";
    let test_b = "import pytest\nfrom src.subject import clamp\n\ndef test_b():\n    with pytest.raises(TypeError):\n        clamp(None, 5)\n    assert clamp(10, 5) == 0\n";
    let tests = [
        (Path::new("tests/test_a.py"), test_a),
        (Path::new("tests/test_b.py"), test_b),
    ];
    let finding = replaced(owner, &tests, 4, "    return n + \"x\"", "    return 1")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let reason = reason(&finding);
    assert!(
        reason.contains("the related calls on test line"),
        "{reason}"
    );
    assert!(
        reason.contains("tests/test_a.py") && reason.contains("tests/test_b.py"),
        "{reason}"
    );
    assert!(
        !reason
            .lines()
            .any(|line| line.contains("the related call on test line") && line.contains("raises")),
        "{reason}"
    );
    Ok(())
}
