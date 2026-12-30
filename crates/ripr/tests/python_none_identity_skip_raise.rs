//! Review controls for the exact `is None` pin (#18100 J2).
//!
//! A guard edit that makes the call raise `unittest.SkipTest` turns
//! `assert validate('US') is None` into a skipped test, not a failing one,
//! so the raise is no observed difference. Only an ordinary builtin failure
//! (`ValueError('..')`) counts; the reported `SkipTest` shape and its near
//! misses stay below `exposed`.
#![cfg(feature = "lang-python")]

use ripr::config::RiprConfig;
use ripr::domain::{Finding, LanguageId};
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace_with_config};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const TEST: &str = "from src.validation import validate\n\n\ndef test_validate():\n    assert validate('US') is None\n";

/// The finding on line `line` of `source`, whose text was `old` before the
/// edit, with `tests` as the only test file.
fn finding(source: &str, line: usize, old: &str, tests: &str) -> Result<Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-py-none-skip-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.root.join(directory))
            .map_err(|error| format!("mkdir {directory}: {error}"))?;
    }
    let new = source
        .lines()
        .nth(line - 1)
        .ok_or("premise: the changed line exists")?;
    let diff = format!(
        "diff --git a/src/validation.py b/src/validation.py\nindex 1111111..2222222 100644\n--- a/src/validation.py\n+++ b/src/validation.py\n@@ -{line},1 +{line},1 @@\n-{old}\n+{new}\n"
    );
    let files = [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        ("src/__init__.py", ""),
        ("src/validation.py", source),
        ("tests/test_validation.py", tests),
        ("diff.patch", diff.as_str()),
    ];
    for (path, text) in files {
        std::fs::write(repo.root.join(path), text)
            .map_err(|error| format!("write {path}: {error}"))?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let output = check_workspace_with_config(
        CheckInput {
            root: repo.root.clone(),
            base: None,
            diff_file: Some(repo.root.join("diff.patch")),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let found: Vec<&Finding> = output
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    match found.as_slice() {
        [one] => Ok((*one).clone()),
        _ => Err(format!(
            "premise: one finding on line {line}: {found:?}; all: {:?}",
            output
                .findings
                .iter()
                .map(|finding| (
                    finding.probe.location.file.clone(),
                    finding.probe.location.line
                ))
                .collect::<Vec<_>>()
        )),
    }
}

// The issue's original literal-return case must retain a useful threshold
// whether or not the result reader can evaluate the call.
#[test]
fn a_literal_none_pin_preserves_the_existing_threshold() -> Result<(), String> {
    for (op, expected) in [(">", "n == 11"), (">=", "n == 10")] {
        let source = format!(
            "def validate(n):\n    if n {op} 11:\n        raise ValueError()\n    return None\n"
        );
        let tests = "from src.validation import validate\n\ndef test_low():\n    assert validate(1) is None\n";
        let found = finding(&source, 2, &format!("    if n {op} 10:"), tests)?;
        assert_eq!(found.class, ExposureClass::WeaklyExposed, "{found:?}");
        assert!(
            found
                .activation
                .missing_discriminators
                .iter()
                .any(|gap| gap.value == expected),
            "{op}: {:?}",
            found.activation.missing_discriminators
        );
        assert!(
            found
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| step.contains(expected))
        );
    }
    Ok(())
}

// RIPR-SPEC-0028, #21964. The call returns None on both versions. The
// separating input comes from comparing the two guards: for >= it is the
// old bound, so falling back to the new line's literal gives the wrong test.
#[test]
fn an_off_boundary_none_pin_keeps_the_missing_input_and_its_reason() -> Result<(), String> {
    for (operator, pin, expected) in [
        (">", "assert validate(1) is None", "n == 11"),
        (">=", "assert None is validate(1)", "n == 10"),
    ] {
        let source = format!(
            "def validate(n):\n    if n {operator} 11:\n        raise ValueError('too big')\n    return {{}}.get(n)\n"
        );
        let tests = format!("from src.validation import validate\n\ndef test_low():\n    {pin}\n");
        let found = finding(&source, 2, &format!("    if n {operator} 10:"), &tests)?;
        assert_eq!(found.related_tests.len(), 1);
        assert_eq!(
            found.class,
            ExposureClass::WeaklyExposed,
            "{pin}: {found:?}"
        );
        assert_eq!(found.static_limit_kind, None);
        assert_eq!(found.oracle_alignment.as_deref(), Some("unknown"));
        assert_eq!(
            found.alignment_reason.as_deref(),
            Some("unresolved_none_result")
        );
        let [gap] = found.activation.missing_discriminators.as_slice() else {
            return Err(format!("expected one missing boundary: {found:?}"));
        };
        assert_eq!(gap.value, expected);
        assert!(gap.reason.contains("observed n values: 1"), "{gap:?}");
        assert!(found.missing.iter().any(|line| line.contains(&gap.reason)));
        assert_eq!(gap.flow_sink.as_ref().map(|sink| sink.line), Some(2));
        assert!(found.activation.observed_values.iter().any(|value| {
            value.line == 4 && value.value == "n = 1" && value.text.contains(pin)
        }));
        assert!(
            found
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| step.contains(expected))
        );
    }
    Ok(())
}

#[test]
fn an_unresolved_none_pin_needs_a_concrete_miss_before_suggesting_a_test() -> Result<(), String> {
    // Another call is on the boundary or might be. Its computed return
    // cannot be evaluated, so neither credit nor a missing input is sound.
    let source = "def validate(n):\n    if n > 11:\n        raise ValueError('too big')\n    return {}.get(n)\n";
    for input in ["11", "int('11')"] {
        let tests = format!(
            "from src.validation import validate\n\ndef test_low():\n    assert validate(1) is None\n\ndef test_other():\n    assert validate({input}) is None\n"
        );
        let found = finding(source, 2, "    if n > 10:", &tests)?;
        assert_eq!(found.related_tests.len(), 2);
        assert_eq!(
            found.class,
            ExposureClass::StaticUnknown,
            "{input}: {found:?}"
        );
        assert!(found.activation.missing_discriminators.is_empty());
        assert!(found.recommended_next_step.is_none());
        assert!(
            found
                .missing
                .iter()
                .any(|line| line.contains("returns None on both versions"))
        );
    }
    Ok(())
}

#[test]
fn a_separate_boundary_witness_keeps_its_credit_beside_a_none_pin() -> Result<(), String> {
    let source = "def validate(n):\n    if n > 11:\n        raise ValueError('too big')\n    return {}.get(n)\n";
    let tests = "import pytest\nfrom src.validation import validate\n\ndef test_low():\n    assert validate(1) is None\n\ndef test_limit():\n    with pytest.raises(ValueError, match='too big'):\n        validate(11)\n";
    let found = finding(source, 2, "    if n > 10:", tests)?;
    assert_eq!(found.related_tests.len(), 2);
    assert_eq!(found.class, ExposureClass::Exposed, "{found:?}");
    assert!(found.activation.missing_discriminators.is_empty());
    assert!(
        found
            .activation
            .observed_values
            .iter()
            .any(|value| value.line == 9 && value.value == "n == 11")
    );
    Ok(())
}

#[test]
fn a_named_equality_alone_cannot_replace_the_none_limit() -> Result<(), String> {
    let tests =
        "from src.validation import validate\n\ndef test_low():\n    assert validate(1) is None\n";
    for (source, line, old) in [
        // 1 already separates these guards. Both raise at 10.
        (
            "def validate(n):\n    if n <= 10:\n        raise ValueError()\n    return {}.get(n)\n",
            2,
            "    if n == 10:",
        ),
        // 11 returns before the edited guard on both versions.
        (
            "def validate(n):\n    if n == 11:\n        return {}.get(n)\n    if n > 11:\n        raise ValueError()\n    return {}.get(n)\n",
            4,
            "    if n > 10:",
        ),
        // 11 separates the comparisons but the assertion always passes.
        (
            "def validate(n):\n    if n > 11:\n        return {}.get(n)\n    return {}.get(n)\n",
            2,
            "    if n > 10:",
        ),
        // A test argument cannot move a fixed module constant.
        (
            "LIMIT = 1\n\ndef validate(n):\n    if LIMIT > 11:\n        raise ValueError()\n    return {}.get(n)\n",
            4,
            "    if LIMIT > 10:",
        ),
    ] {
        let found = finding(source, line, old, tests)?;
        assert_eq!(
            found.class,
            ExposureClass::StaticUnknown,
            "{source}: {found:?}"
        );
        assert!(found.activation.missing_discriminators.is_empty());
        assert!(found.recommended_next_step.is_none());
    }
    Ok(())
}

#[test]
fn a_number_like_name_can_hide_an_input_on_the_boundary() -> Result<(), String> {
    for (parameter, other) in [
        ("_1", "assert validate(11) is None"),
        ("n", "_1 = 11\n    assert validate(_1) is None"),
    ] {
        let source = format!(
            "def validate({parameter}):\n    if {parameter} > 11:\n        raise ValueError()\n    return {{}}.get({parameter})\n"
        );
        let tests = format!(
            "from src.validation import validate\n\ndef test_low():\n    assert validate(1) is None\n\ndef test_other():\n    {other}\n"
        );
        let found = finding(&source, 2, &format!("    if {parameter} > 10:"), &tests)?;
        assert_eq!(
            found.class,
            ExposureClass::StaticUnknown,
            "{parameter}: {found:?}"
        );
        assert!(found.activation.missing_discriminators.is_empty());
        assert!(found.recommended_next_step.is_none());
    }
    Ok(())
}

#[test]
fn an_indirect_argument_may_already_select_the_changed_branch() -> Result<(), String> {
    // Each second call passes 11, even if a scalar reader sees 1 or -1.
    let guard = "    if n > 11:\n        raise ValueError()\n    return {}.get(n)\n";
    for (header, suffix, setup, other) in [
        (
            "_1 = -11\ndef validate(n=-_1):",
            "",
            "",
            "def test_high():\n    assert validate() is None",
        ),
        (
            "def validate(n):",
            "",
            "import pytest\n_1 = 11",
            "@pytest.mark.parametrize('x', [_1])\ndef test_high(x):\n    assert validate(x) is None",
        ),
        (
            "def validate(n):",
            "",
            "_1 = 11\nHIGH = _1",
            "def test_high():\n    assert validate(HIGH) is None",
        ),
        (
            "def validate(n):",
            "\ndef forward(n=11):\n    return validate(n)\n",
            "from src.validation import forward",
            "def test_high():\n    assert forward() is None",
        ),
    ] {
        let source = format!("{header}\n{guard}{suffix}");
        let tests = format!(
            "from src.validation import validate\n{setup}\n\ndef test_low():\n    assert validate(1) is None\n\n{other}\n"
        );
        let found = finding(
            &source,
            header.lines().count() + 1,
            "    if n > 10:",
            &tests,
        )?;
        assert_eq!(
            found.class,
            ExposureClass::StaticUnknown,
            "{other}: {found:?}"
        );
        assert!(found.activation.missing_discriminators.is_empty());
        assert!(found.recommended_next_step.is_none());
    }
    Ok(())
}

#[test]
fn all_parsed_calls_must_be_accounted_for_before_naming_a_miss() -> Result<(), String> {
    let source =
        "def validate(n):\n    if n > 11:\n        raise ValueError()\n    return {}.get(n)\n";
    for between in ["", "\ndef test_high():\n"] {
        // The comment hides the second call from the argument scanner.
        let tests = format!(
            "from src.validation import validate\n\ndef test_low():\n    assert validate(1) is None\n{between}    assert (validate  # high\n        (11) is None)\n"
        );
        let found = finding(source, 2, "    if n > 10:", &tests)?;
        assert_eq!(found.class, ExposureClass::StaticUnknown, "{found:?}");
        assert!(found.activation.missing_discriminators.is_empty());
        assert!(found.recommended_next_step.is_none());
    }
    Ok(())
}

#[test]
fn a_discarded_boundary_call_can_already_fail_the_test() -> Result<(), String> {
    let source =
        "def validate(n):\n    if n > 11:\n        raise ValueError()\n    return {}.get(n)\n";
    for call in ["validate(11)", "x = validate(11)", "validate(n=11)"] {
        let tests = format!(
            "from src.validation import validate\n\ndef test_low():\n    assert validate(1) is None\n    {call}\n"
        );
        let found = finding(source, 2, "    if n > 10:", &tests)?;
        assert_eq!(
            found.class,
            ExposureClass::StaticUnknown,
            "{call}: {found:?}"
        );
        assert!(found.activation.missing_discriminators.is_empty());
        assert!(found.recommended_next_step.is_none());
    }
    // A discarded call away from the edit leaves the missing input intact.
    let tests = "from src.validation import validate\n\ndef test_low():\n    assert validate(1) is None\n    validate(2)\n";
    let found = finding(source, 2, "    if n > 10:", tests)?;
    assert_eq!(found.class, ExposureClass::WeaklyExposed, "{found:?}");
    assert!(
        found
            .activation
            .missing_discriminators
            .iter()
            .any(|gap| gap.value == "n == 11")
    );
    Ok(())
}

#[test]
fn a_return_expression_may_raise_the_same_error_at_the_boundary() -> Result<(), String> {
    let tests =
        "from src.validation import validate\n\ndef test_low():\n    assert validate(10) is None\n";
    for result in ["[None][n - 10]", "{}.get(n, [None][n - 10])"] {
        let source = format!(
            "def validate(n):\n    if n > 11:\n        raise IndexError('list index out of range')\n    return {result}\n"
        );
        let found = finding(&source, 2, "    if n > 10:", tests)?;
        assert_eq!(
            found.class,
            ExposureClass::StaticUnknown,
            "{result}: {found:?}"
        );
        assert!(found.activation.missing_discriminators.is_empty());
        assert!(found.recommended_next_step.is_none());
    }
    Ok(())
}

#[test]
fn an_unread_guard_exit_cannot_justify_boundary_advice() -> Result<(), String> {
    let tests =
        "from src.validation import validate\n\ndef test_low():\n    assert validate(1) is None\n";
    for exit in ["unittest.SkipTest()", "SystemExit", "ValueError(str(n))"] {
        let source = format!(
            "import unittest\n\ndef validate(n):\n    if n > 11:\n        raise {exit}\n    return {{}}.get(n)\n"
        );
        let found = finding(&source, 4, "    if n > 10:", tests)?;
        assert_eq!(
            found.class,
            ExposureClass::StaticUnknown,
            "{exit}: {found:?}"
        );
        assert!(found.activation.missing_discriminators.is_empty());
        assert!(found.recommended_next_step.is_none());
    }
    Ok(())
}

/// The class of the finding on the guard line after `'CA'` becomes `'US'`
/// above `raise`.
fn class(raise: &str, prelude: &str) -> Result<ExposureClass, String> {
    let source = format!(
        "import unittest\nimport pytest\n{prelude}\n\nclass Unavailable(unittest.SkipTest):\n    pass\n\n\ndef validate(region):\n    if region == 'US':\n        {raise}\n    return None\n"
    );
    let line = source
        .lines()
        .position(|text| text == "    if region == 'US':")
        .map(|at| at + 1)
        .ok_or("premise: the guard line exists")?;
    Ok(finding(&source, line, "    if region == 'CA':", TEST)?.class)
}

#[test]
fn swapped_parameters_are_not_reported_as_the_same_result() -> Result<(), String> {
    // `validate("US", "CA")` returns None before the swap and raises after it.
    let source = "def validate(\n    b, a\n):\n    if a == 'US':\n        return None\n    raise ValueError('n')\n";
    let tests = "from src.validation import validate\n\n\ndef test_validate():\n    assert validate('US', 'CA') is None\n";
    let swapped = finding(source, 2, "    a, b", tests)?;
    assert_eq!(swapped.class, ExposureClass::StaticUnknown, "{swapped:?}");
    assert!(
        !format!("{swapped:?}").contains("same assertion result"),
        "{swapped:?}"
    );
    // Control: with one parameter list the same-result sentence is true.
    let kept = finding(source, 4, "    if a == 'DE':", tests)?;
    assert!(
        format!("{kept:?}").contains("same assertion result"),
        "control: {kept:?}"
    );
    Ok(())
}

#[test]
fn an_ordinary_builtin_raise_is_observed_and_a_skip_raise_is_not() -> Result<(), String> {
    // Control: `ValueError` fails the pin after the edit and not before.
    assert_eq!(
        class("raise ValueError('region unavailable')", "")?,
        ExposureClass::Exposed
    );
    for raise in [
        "raise unittest.SkipTest('region unavailable')",
        "raise Unavailable('region unavailable')",
        "raise pytest.skip.Exception('region unavailable')",
        "raise ValueError(str(region))",
        "raise SystemExit(0)",
    ] {
        let found = class(raise, "")?;
        assert_ne!(found, ExposureClass::Exposed, "{raise}");
    }
    // A module that rebinds the builtin name can make it a skip.
    let found = class(
        "raise ValueError('region unavailable')",
        "ValueError = unittest.SkipTest",
    )?;
    assert_ne!(found, ExposureClass::Exposed, "rebound ValueError");
    Ok(())
}
