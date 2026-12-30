#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const FEE_SOURCE: &str = "def fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    raise ValueError('bad big')\n";

fn finding_has_guard_shared_match_downgrade(finding: &Finding) -> bool {
    let haystack = format!(
        "{} {} {:?}",
        finding.ripr.reveal.discriminate.summary,
        finding.missing.join(" "),
        finding.evidence
    );
    haystack.contains("outcomes alike") || haystack.contains("pins only the exception class")
}

fn classify_fee(old: &str, new: &str, tests: &str) -> Result<Finding, String> {
    let file = Path::new("fee.py");
    let source = FEE_SOURCE.to_string();
    let owners = extract_owners(file, &source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    classify_change_with_source(file, 2, new, Some(old), &owners, &tests, Some(&source))
        .ok_or_else(|| "fee guard change must classify".to_string())
}

#[test]
fn match_that_fits_both_arm_messages_is_weakly_exposed_on_a_boundary_edit() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|missing| missing.value.contains("n == 10")),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn distinguishing_match_stays_exposed_on_a_boundary_edit() -> Result<(), String> {
    for pattern in ["bad big", "bad small", "bad b"] {
        let tests = format!(
            "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='{pattern}'):\n        fee(10)\n"
        );
        let finding = classify_fee("    if n < 10:", "    if n <= 10:", &tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{pattern}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn distinct_exception_types_stay_exposed() -> Result<(), String> {
    let source = "def fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    raise TypeError('bad big')\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        2,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "mixed types must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn unittest_assertraisesregex_honest_twins() -> Result<(), String> {
    let shared = "import unittest\nfrom fee import fee\n\nclass T(unittest.TestCase):\n    def test_ten(self):\n        with self.assertRaisesRegex(ValueError, 'bad'):\n            fee(10)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", shared)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);

    let distinct = shared.replace("'bad'", "'bad big'");
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", &distinct)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn match_that_pins_the_old_outcome_stays_exposed_when_the_other_arm_is_a_call() -> Result<(), String>
{
    let source = "def check(n):\n    raise ValueError('bad big')\n\n\ndef fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    return check(n)\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "callee arm must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_caught_exception_read_in_the_raises_block_keeps_exposed() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad') as exc_info:\n        fee(10)\n    assert exc_info.value.args[0] == 'bad big'\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_caught_exception_read_after_the_raises_block_keeps_exposed() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad') as exc_info:\n        fee(10)\n    assert str(exc_info.value) == 'bad big'\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn dropping_redundant_shared_match_keeps_after_block_credit() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError) as exc_info:\n        fee(10)\n    assert str(exc_info.value) == 'bad big'\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_known_return_on_the_other_arm_is_not_downgraded_by_shared_match() -> Result<(), String> {
    let source =
        "def fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    return 7\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    assert fee(10) == 7\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        2,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "return arm must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn boundary_raises_match_stays_exposed_when_other_arm_does_not_raise() -> Result<(), String> {
    let source = "def validate(n):\n    if n > 11:\n        raise ValueError('too big')\n    return {}.get(n)\n";
    let tests_source = "import pytest\nfrom src.validation import validate\n\ndef test_low():\n    assert validate(1) is None\n\ndef test_limit():\n    with pytest.raises(ValueError, match='too big'):\n        validate(11)\n";
    let owners = extract_owners(Path::new("src/validation.py"), source);
    let tests = extract_tests(Path::new("tests/test_validation.py"), tests_source);
    let finding = classify_change_with_source(
        Path::new("src/validation.py"),
        2,
        "    if n > 10:",
        Some("    if n > 11:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "non-raise arm with boundary pytest match must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(
        !finding_has_guard_shared_match_downgrade(&finding),
        "{finding:?}"
    );

    let reverse = classify_change_with_source(
        Path::new("src/validation.py"),
        2,
        "    if n > 11:",
        Some("    if n > 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "reverse guard tighten must classify".to_string())?;
    assert_eq!(reverse.class, ExposureClass::Exposed, "{reverse:?}");
    Ok(())
}

#[test]
fn distinguishing_helper_match_stays_exposed_while_shared_helper_prefix_stays_weak() -> Result<(), String> {
    let source = "def check(n):\n    raise ValueError('bad big')\n\n\ndef fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    return check(n)\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let distinct_tests = extract_tests(
        Path::new("tests/test_fee.py"),
        "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(10)\n",
    );
    let distinct = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &distinct_tests,
        Some(source),
    )
    .ok_or_else(|| "distinguishing helper boundary match must classify".to_string())?;
    assert_eq!(distinct.class, ExposureClass::Exposed, "{distinct:?}");

    let shared_tests = extract_tests(
        Path::new("tests/test_fee_shared.py"),
        "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n",
    );
    let shared = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &shared_tests,
        Some(source),
    )
    .ok_or_else(|| "shared helper-prefix boundary match must classify".to_string())?;
    assert_eq!(shared.class, ExposureClass::WeaklyExposed, "{shared:?}");
    Ok(())
}

#[test]
fn mirrored_helper_shared_prefix_fails_closed_on_boundary() -> Result<(), String> {
    let new_source = "def check():\n    raise ValueError('value too big')\n\n\ndef fee(n):\n    if n <= 10:\n        return check()\n    raise ValueError('value too small')\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='value too'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), new_source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(new_source),
    )
    .ok_or_else(|| "mirrored helper shared match must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn mirrored_helper_distinct_match_stays_exposed_when_baseline_passes_and_edit_fails() -> Result<(), String> {
    let new_source = "def check():\n    raise ValueError('value too big')\n\n\ndef fee(n):\n    if n < 10:\n        return check()\n    raise ValueError('value too small')\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='value too big'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), new_source);
    let tests = extract_tests(Path::new("tests/test_fee_distinct.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n < 10:",
        Some("    if n <= 10:"),
        &owners,
        &tests,
        Some(new_source),
    )
    .ok_or_else(|| "mirrored helper distinct match must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn mirrored_helper_distinct_panel_regression_discriminates_unreadable_helper_raise(
) -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='value too big'):\n        fee(10)\n";
    let unresolved_helper_source = "def check():\n    pass\n\n\ndef fee(n):\n    if n < 10:\n        return check()\n    raise ValueError('value too small')\n";
    let resolved_helper_source = "def check():\n    raise ValueError('value too big')\n\n\ndef fee(n):\n    if n < 10:\n        return check()\n    raise ValueError('value too small')\n";
    let owners_unresolved = extract_owners(Path::new("fee.py"), unresolved_helper_source);
    let owners_resolved = extract_owners(Path::new("fee.py"), resolved_helper_source);
    let tests = extract_tests(Path::new("tests/test_fee_distinct.py"), tests);
    let predecessor_style = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n < 10:",
        Some("    if n <= 10:"),
        &owners_unresolved,
        &tests,
        Some(unresolved_helper_source),
    )
    .ok_or_else(|| "mirrored distinct unreadable helper must classify".to_string())?;
    assert_eq!(
        predecessor_style.class,
        ExposureClass::WeaklyExposed,
        "{predecessor_style:?}"
    );
    let corrected = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n < 10:",
        Some("    if n <= 10:"),
        &owners_resolved,
        &tests,
        Some(resolved_helper_source),
    )
    .ok_or_else(|| "mirrored distinct resolved helper must classify".to_string())?;
    assert_eq!(corrected.class, ExposureClass::Exposed, "{corrected:?}");
    Ok(())
}

#[test]
fn helper_small_reverse_edit_stays_exposed_with_resolved_helper_raise() -> Result<(), String> {
    let new_source = "def helper_small():\n    raise ValueError('bad small')\n\n\ndef fee(n):\n    if n < 10:\n        return helper_small()\n    raise ValueError('bad big')\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad small'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), new_source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let reverse = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n < 10:",
        Some("    if n <= 10:"),
        &owners,
        &tests,
        Some(new_source),
    )
    .ok_or_else(|| "helper_small reverse edit must classify".to_string())?;
    assert_eq!(reverse.class, ExposureClass::Exposed, "{reverse:?}");
    Ok(())
}

#[test]
fn helper_small_reverse_panel_regression_discriminates_unreadable_helper_raise() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad small'):\n        fee(10)\n";
    let unresolved_helper_source = "def helper_small():\n    pass\n\n\ndef fee(n):\n    if n < 10:\n        return helper_small()\n    raise ValueError('bad big')\n";
    let resolved_helper_source = "def helper_small():\n    raise ValueError('bad small')\n\n\ndef fee(n):\n    if n < 10:\n        return helper_small()\n    raise ValueError('bad big')\n";
    let owners_unresolved = extract_owners(Path::new("fee.py"), unresolved_helper_source);
    let owners_resolved = extract_owners(Path::new("fee.py"), resolved_helper_source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let predecessor_style = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n < 10:",
        Some("    if n <= 10:"),
        &owners_unresolved,
        &tests,
        Some(unresolved_helper_source),
    )
    .ok_or_else(|| "helper_small reverse unreadable helper must classify".to_string())?;
    assert_eq!(
        predecessor_style.class,
        ExposureClass::WeaklyExposed,
        "{predecessor_style:?}"
    );
    let corrected = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n < 10:",
        Some("    if n <= 10:"),
        &owners_resolved,
        &tests,
        Some(resolved_helper_source),
    )
    .ok_or_else(|| "helper_small reverse resolved helper must classify".to_string())?;
    assert_eq!(corrected.class, ExposureClass::Exposed, "{corrected:?}");
    Ok(())
}

#[test]
fn helper_small_else_arm_widen_edit_stays_exposed_with_resolved_helper_raise() -> Result<(), String> {
    let new_source = "def helper_small():\n    raise ValueError('bad small')\n\n\ndef fee(n):\n    if n <= 10:\n        raise ValueError('bad big')\n    return helper_small()\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad small'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), new_source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let widen = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(new_source),
    )
    .ok_or_else(|| "helper_small else-arm widen edit must classify".to_string())?;
    assert_eq!(widen.class, ExposureClass::Exposed, "{widen:?}");
    Ok(())
}

#[test]
fn shared_boundary_match_stays_weakly_when_off_boundary_test_pins_nine() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n\ndef test_nine():\n    with pytest.raises(ValueError, match='bad small'):\n        fee(9)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn off_boundary_distinguishing_tests_do_not_block_boundary_weakly_exposed() -> Result<(), String> {
    let boundary_only = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", boundary_only)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");

    let with_off_boundary_pin = format!(
        "{boundary_only}\n\ndef test_eleven():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(11)\n"
    );
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", &with_off_boundary_pin)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "off-boundary pin must not upgrade the boundary: {finding:?}"
    );
    Ok(())
}

#[test]
fn distinguishing_assertion_wins_over_fail_closed_patterns_in_any_order() -> Result<(), String> {
    let regex_first = "import pytest\nfrom fee import fee\n\ndef test_anchor():\n    with pytest.raises(ValueError, match='^bad'):\n        fee(10)\n\ndef test_pin():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(10)\n";
    let pin_first = "import pytest\nfrom fee import fee\n\ndef test_pin():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(10)\n\ndef test_anchor():\n    with pytest.raises(ValueError, match='^bad'):\n        fee(10)\n";
    for tests in [regex_first, pin_first] {
        let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "order-sensitive gap: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn non_literal_pattern_fails_closed() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad (small|big)'):\n        fee(10)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn chained_range_boundary_honest_twins() -> Result<(), String> {
    let new_source = "def fee(n):\n    if 0 <= n <= 10:\n        raise ValueError('bad small')\n    raise ValueError('bad big')\n";
    let owners = extract_owners(Path::new("fee.py"), new_source);
    let shared = extract_tests(
        Path::new("tests/test_fee.py"),
        "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n",
    );
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        2,
        "    if 0 <= n <= 10:",
        Some("    if 0 <= n < 10:"),
        &owners,
        &shared,
        Some(new_source),
    )
    .ok_or_else(|| "chained guard must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");

    let distinct = extract_tests(
        Path::new("tests/test_fee.py"),
        "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(10)\n",
    );
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        2,
        "    if 0 <= n <= 10:",
        Some("    if 0 <= n < 10:"),
        &owners,
        &distinct,
        Some(new_source),
    )
    .ok_or_else(|| "chained guard must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn unknown_false_arm_with_a_shared_match_fails_closed() -> Result<(), String> {
    let source = "def check(n):\n    raise ValueError('value too big')\n\n\ndef fee(n):\n    if n <= 10:\n        raise ValueError('value too small')\n    return check(n)\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='value too'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "callee false arm on the boundary must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn boundary_and_off_boundary_calls_match_literals_exactly() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n\ndef test_hundred():\n    with pytest.raises(ValueError, match='bad'):\n        fee(100)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn off_boundary_call_with_a_shared_match_stays_exposed() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_hundred():\n    with pytest.raises(ValueError, match='bad'):\n        fee(100)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("pins only the exception class")),
        "off-boundary fee(100) must not trigger guard shared-match downgrade: {finding:?}"
    );
    Ok(())
}

#[test]
fn custom_str_exception_refuses_shared_match_downgrade() -> Result<(), String> {
    let source = "class BadErr(ValueError):\n    def __str__(self):\n        return 'rendered'\n\n\ndef fee(n):\n    if n <= 10:\n        raise BadErr('bad small')\n    raise BadErr('bad big')\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(BadErr, match='bad'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        7,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "custom __str__ owner must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn duplicate_check_names_resolve_by_start_line() -> Result<(), String> {
    let source = "class Left:\n    def check(self, n):\n        if n <= 10:\n            raise ValueError('left small')\n        raise ValueError('left big')\n\n\nclass Right:\n    def check(self, n):\n        if n <= 10:\n            raise ValueError('right small')\n        raise ValueError('right big')\n";
    let tests = "import pytest\nfrom fee import Right\n\ndef test_ten():\n    check = Right().check\n    with pytest.raises(ValueError, match='right '):\n        check(10)\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        10,
        "        if n <= 10:",
        Some("        if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "Right.check guard must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn nested_raise_in_a_guard_arm_blocks_shared_match_downgrade() -> Result<(), String> {
    let source = "def fee(n):\n    if n <= 10:\n        if n < 5:\n            raise ValueError('tiny')\n        raise ValueError('bad small')\n    raise ValueError('bad big')\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        2,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "nested raise arm must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn shared_match_with_a_literal_return_arm_stays_exposed() -> Result<(), String> {
    let source =
        "def fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    return 7\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        2,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "literal return arm must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn pass_through_caller_keeps_the_reading() -> Result<(), String> {
    let new_source = "def fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    raise ValueError('bad big')\n\n\ndef run(n):\n    return fee(n)\n";
    let owners = extract_owners(Path::new("subject.py"), new_source);
    let tests = extract_tests(
        Path::new("tests/test_subject.py"),
        "import pytest\nfrom subject import run\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        run(10)\n",
    );
    let finding = classify_change_with_source(
        Path::new("subject.py"),
        2,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(new_source),
    )
    .ok_or_else(|| "forwarder must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn trailing_comment_boundary_token_does_not_place_the_call() -> Result<(), String> {
    let fee_nine = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(9)\n";
    let fee_nine_with_comment = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(9)  # fee(10)\n";
    let fee_ten = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n";
    let finding_nine = classify_fee("    if n < 10:", "    if n <= 10:", fee_nine)?;
    let finding_spoof = classify_fee("    if n < 10:", "    if n <= 10:", fee_nine_with_comment)?;
    let finding_ten = classify_fee("    if n < 10:", "    if n <= 10:", fee_ten)?;
    assert_eq!(
        finding_spoof.class, finding_nine.class,
        "#fee(10) must not scope boundary like fee(10): {:?} vs {:?}",
        finding_spoof.class, finding_nine.class
    );
    assert!(
        finding_has_guard_shared_match_downgrade(&finding_ten),
        "real boundary fee(10) must use the guard shared-match downgrade: {finding_ten:?}"
    );
    assert!(
        !finding_has_guard_shared_match_downgrade(&finding_nine),
        "off-boundary fee(9) must not use the guard shared-match downgrade: {finding_nine:?}"
    );
    assert!(
        !finding_has_guard_shared_match_downgrade(&finding_spoof),
        "#fee(10) must not trigger the guard shared-match downgrade: {finding_spoof:?}"
    );
    Ok(())
}

#[test]
fn unreachable_comparison_inside_raises_block_does_not_distinguish() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad') as exc_info:\n        fee(10)\n        assert str(exc_info.value) == 'bad big'\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "unreachable in-block pin must not upgrade: {finding:?}"
    );
    Ok(())
}

#[test]
fn broad_match_with_after_block_equality_stays_exposed() -> Result<(), String> {
    for tests in [
        "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='b') as exc_info:\n        fee(10)\n    assert str(exc_info.value) == 'bad big'\n",
        "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='b') as exc_info: fee(10)\n    assert str(exc_info.value) == 'bad big'\n",
        "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='b'):\n        fee(10)\n    with pytest.raises(ValueError, match='b') as caught:\n        fee(10)\n    assert str(caught.value) == 'bad big'\n",
    ] {
        let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "after-block pin must stay exposed: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn unrelated_after_block_equality_does_not_distinguish() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='b') as exc_info:\n        fee(10)\n    label = 'bad big'\n    assert label == 'bad big'\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "unrelated after-block literal must not upgrade: {finding:?}"
    );
    Ok(())
}

#[test]
fn multiline_with_header_in_block_assert_stays_unreachable() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(\n        ValueError,\n        match='bad',\n    ) as exc_info:\n        fee(10)\n        assert str(exc_info.value) == 'bad big'\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "in-block assert after multiline with header must not credit: {finding:?}"
    );
    Ok(())
}

#[test]
fn broad_match_with_exact_bad_equality_stays_exposed() -> Result<(), String> {
    let source = "def fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    raise ValueError('bad')\n";
    let file = Path::new("fee.py");
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='b') as exc_info:\n        fee(10)\n    assert str(exc_info.value) == 'bad'\n";
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        file,
        2,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "exact bad equality must classify".to_string())?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "exact post-block equality must distinguish arms despite broad match=: {finding:?}"
    );
    Ok(())
}

#[test]
fn off_boundary_distinguishing_raises_does_not_block_shared_boundary_match() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(11)\n    with pytest.raises(ValueError, match='b'):\n        fee(10)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "only the boundary call's shared match may downgrade: {finding:?}"
    );
    Ok(())
}

#[test]
fn membership_covering_both_arm_messages_does_not_distinguish() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='b') as exc_info:\n        fee(10)\n    assert str(exc_info.value) in ('bad big', 'bad small')\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "membership of both messages must not upgrade: {finding:?}"
    );
    Ok(())
}

#[test]
fn comment_only_boundary_token_does_not_place_the_call() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    # fee(10)\n    with pytest.raises(ValueError, match='bad'):\n        fee(9)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert!(
        !finding_has_guard_shared_match_downgrade(&finding),
        "comment-only boundary token must not downgrade: {finding:?}"
    );
    Ok(())
}
