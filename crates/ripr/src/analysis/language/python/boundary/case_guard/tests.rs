//! Pins for a call the test's own values skip (#21693, RIPR-SPEC-0238 rule 16).

use crate::analysis::language::python::classify::{
    PythonNoBehaviorContext, classify_change_with_context,
};
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

const OWNER: &str = "def fee(total):\n    if total >= 100:\n        return 0\n    return 5\n";

/// Classify `total > 100` -> `total >= 100` against this test module.
fn classify(tests: &str) -> Result<ExposureClass, String> {
    let owners = extract_owners(Path::new("src/shop.py"), OWNER);
    let tests = extract_tests(
        Path::new("tests/test_shop.py"),
        &format!("import pytest\nfrom src.shop import fee\n\n\n{tests}"),
    );
    classify_change_with_context(
        Path::new("src/shop.py"),
        2,
        "    if total >= 100:",
        Some("    if total > 100:"),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(OWNER),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

/// A parametrized test over `mode, total, expected` with this body.
fn table(rows: &str, body: &str) -> Result<ExposureClass, String> {
    classify(&format!(
        "@pytest.mark.parametrize(\"mode, total, expected\", [{rows}])\ndef test_fee(mode, total, expected):\n{body}"
    ))
}

const BRANCH: &str = "    if mode:\n        assert fee(total) == expected\n";

#[test]
fn a_case_that_skips_the_call_is_no_boundary_input() -> Result<(), String> {
    let (off, on) = (
        "(False, 100, 5), (True, 101, 0)",
        "(True, 100, 5), (False, 101, 0)",
    );
    for body in [
        BRANCH,
        "    if not mode:\n        return\n    assert fee(total) == expected\n",
        "    if not mode:\n        pytest.skip(\"off\")\n    assert fee(total) == expected\n",
        "    if not mode:\n        pass\n    else:\n        assert fee(total) == expected\n",
        "    if mode is True:\n        assert fee(total) == expected\n",
        "    if mode and total:\n        assert fee(total) == expected\n",
        "    if mode == 1:\n        assert fee(total) == expected\n",
        "    while mode:\n        assert fee(total) == expected\n        break\n",
        "    try:\n        if mode:\n            got = fee(total)\n            assert got == expected\n    finally:\n        pass\n",
    ] {
        assert_eq!(table(off, body)?, ExposureClass::WeaklyExposed, "{body}");
        assert_eq!(table(on, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn comparisons_over_the_case_values_are_evaluated() -> Result<(), String> {
    for (rows, condition, class) in [
        (
            "(\"a\", 100, 5), (\"b\", 101, 0)",
            "mode == \"b\"",
            ExposureClass::WeaklyExposed,
        ),
        (
            "(\"a\", 100, 5), (\"b\", 101, 0)",
            "mode in (\"a\", \"c\")",
            ExposureClass::Exposed,
        ),
        (
            "(None, 100, 5), (\"b\", 101, 0)",
            "mode is not None",
            ExposureClass::WeaklyExposed,
        ),
        (
            "(1.0, 100, 5), (0.5, 101, 0)",
            "mode == 1",
            ExposureClass::Exposed,
        ),
        (
            "(1, 100, 5), (1, 101, 0)",
            "100 < total",
            ExposureClass::WeaklyExposed,
        ),
        (
            "(1, 100, 5), (1, 101, 0)",
            "0 < total <= 100",
            ExposureClass::Exposed,
        ),
    ] {
        let body = format!("    if {condition}:\n        assert fee(total) == expected\n");
        assert_eq!(table(rows, &body)?, class, "{condition}");
    }
    Ok(())
}

#[test]
fn a_condition_the_values_do_not_settle_keeps_the_credit() -> Result<(), String> {
    let rows = "(False, 100, 5), (True, 101, 0)";
    for body in [
        "    if ready(mode):\n        assert fee(total) == expected\n",
        "    mode = not mode\n    if mode:\n        assert fee(total) == expected\n",
        "    if mode or ready():\n        assert fee(total) == expected\n",
    ] {
        assert_eq!(table(rows, body)?, ExposureClass::Exposed, "{body}");
    }
    assert_eq!(
        table("(Flag(), 100, 5), (None, 101, 0)", BRANCH)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_decorated_method_reads_its_own_cases() -> Result<(), String> {
    for (mode, class) in [
        ("False", ExposureClass::WeaklyExposed),
        ("True", ExposureClass::Exposed),
    ] {
        let test = format!(
            "class TestFee:\n    @pytest.mark.parametrize(\"mode, total, expected\", [\n        ({mode}, 100, 5),\n        (True, 101, 0),\n    ])\n    def test_fee(self, mode, total, expected):\n        if mode:\n            assert fee(total) == expected\n"
        );
        assert_eq!(classify(&test)?, class, "{mode}");
    }
    Ok(())
}

#[test]
fn a_literal_local_settles_the_condition() -> Result<(), String> {
    for (setup, condition, class) in [
        ("mode = False", "mode", ExposureClass::WeaklyExposed),
        ("mode = True", "mode", ExposureClass::Exposed),
        (
            "mode = False\n    mode = True",
            "mode",
            ExposureClass::Exposed,
        ),
        (
            "carts = [1, 2]",
            "len(carts) > 5",
            ExposureClass::WeaklyExposed,
        ),
        ("carts = [1, 2]", "len(carts) > 1", ExposureClass::Exposed),
        (
            "carts = [1, 2]\n    carts.append(3)",
            "len(carts) > 2",
            ExposureClass::Exposed,
        ),
    ] {
        let test = format!(
            "def test_fee():\n    {setup}\n    if {condition}:\n        assert fee(100) == 5\n"
        );
        assert_eq!(classify(&test)?, class, "{setup} / {condition}");
    }
    // The second turn of the loop finds one item.
    let test = "def test_fee():\n    carts = []\n    for _ in range(2):\n        if len(carts) == 1:\n            assert fee(100) == 5\n        carts.append(1)\n";
    assert_eq!(classify(test)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_test_that_still_asserts_may_reach_the_owner_another_way() -> Result<(), String> {
    let test = "def test_fee():\n    mode = False\n    if mode:\n        assert fee(100) == 5\n    price = fee\n    assert price(100) == 5\n";
    assert_eq!(classify(test)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn another_test_on_the_boundary_keeps_the_credit() -> Result<(), String> {
    let skipped = "@pytest.mark.parametrize(\"mode, total, expected\", [(False, 100, 5), (True, 101, 0)])\ndef test_fee(mode, total, expected):\n    if mode:\n        assert fee(total) == expected\n";
    assert_eq!(classify(skipped)?, ExposureClass::WeaklyExposed);
    let direct = format!("{skipped}\n\ndef test_edge():\n    assert fee(100) == 5\n");
    assert_eq!(classify(&direct)?, ExposureClass::Exposed);
    Ok(())
}

/// Classify the boundary of `src/shop.py` holding this owner.
fn with_owner(owner: &str, rows: &str, body: &str) -> Result<ExposureClass, String> {
    let line = owner
        .lines()
        .position(|text| text.contains(">= 100"))
        .ok_or_else(|| "owner holds the boundary".to_string())?;
    let new = owner.lines().nth(line).unwrap_or_default();
    let owners = extract_owners(Path::new("src/shop.py"), owner);
    let tests = extract_tests(
        Path::new("tests/test_shop.py"),
        &format!(
            "import pytest\nfrom src.shop import fee\n\n\n@pytest.mark.parametrize(\"mode, total, expected\", [{rows}])\ndef test_fee(mode, total, expected):\n{body}"
        ),
    );
    classify_change_with_context(
        Path::new("src/shop.py"),
        line + 1,
        new,
        Some(&new.replace(">= 100", "> 100")),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

const LATE: &str = "    got = fee(total)\n    if mode:\n        assert got == expected\n";

#[test]
fn a_case_that_asserts_nothing_is_no_boundary_input() -> Result<(), String> {
    let (off, on) = (
        "(False, 100, 5), (True, 101, 0)",
        "(True, 100, 5), (False, 101, 0)",
    );
    for body in [
        LATE,
        "    got = fee(total)\n    if not mode:\n        return\n    assert got == expected\n",
        "    got = fee(total)\n    if not mode:\n        pytest.skip(\"off\")\n    assert got == expected\n",
        "    got = fee(total)\n    if not mode:\n        pass\n    else:\n        assert got == expected\n",
        "    got = fee(total)\n    if mode:\n        assert got == expected\n    if mode and total:\n        assert got != 7\n",
    ] {
        assert_eq!(table(off, body)?, ExposureClass::WeaklyExposed, "{body}");
        assert_eq!(table(on, body)?, ExposureClass::Exposed, "{body}");
    }
    // No case asserts at the boundary, and none asserts at all below it.
    for (mode, class) in [
        ("False", ExposureClass::WeaklyExposed),
        ("True", ExposureClass::Exposed),
    ] {
        let test = format!(
            "def test_fee():\n    mode = {mode}\n    got = fee(100)\n    if mode:\n        assert got == 5\n"
        );
        assert_eq!(classify(&test)?, class, "{mode}");
    }
    Ok(())
}

#[test]
fn a_statement_that_may_observe_the_result_keeps_the_credit() -> Result<(), String> {
    let rows = "(False, 100, 5), (True, 101, 0)";
    for observer in [
        "    assert got == expected\n",
        "    check(got, expected)\n",
        "    seen.append(got)\n",
        "    left = 1 // got\n",
        "    for _ in range(1):\n        assert got == expected\n",
        "    with pytest.raises(ZeroDivisionError):\n        1 // (got - 5)\n",
        "    if got != expected:\n        pytest.fail(\"no\")\n",
        "    if ready(mode):\n        assert got == expected\n",
    ] {
        let body = format!(
            "    got = fee(total)\n{observer}    if mode:\n        assert got == expected\n"
        );
        assert_eq!(table(rows, &body)?, ExposureClass::Exposed, "{observer}");
    }
    Ok(())
}

#[test]
fn an_owner_that_may_raise_or_write_keeps_the_credit() -> Result<(), String> {
    let rows = "(False, 100, 5), (True, 101, 0)";
    for (arm, class) in [
        ("return 0", ExposureClass::WeaklyExposed),
        ("return total * 0 // 2", ExposureClass::WeaklyExposed),
        ("return max(total, 7) - total", ExposureClass::WeaklyExposed),
        ("raise ValueError(total)", ExposureClass::Exposed),
        ("return total + \"x\"", ExposureClass::Exposed),
        ("return total // (total - 100)", ExposureClass::Exposed),
        ("return reject(total)", ExposureClass::Exposed),
        ("return UNKNOWN", ExposureClass::Exposed),
        ("return total.big", ExposureClass::Exposed),
        ("assert total < 5", ExposureClass::Exposed),
        ("LOG[0] = total", ExposureClass::Exposed),
    ] {
        let owner = format!("def fee(total):\n    if total >= 100:\n        {arm}\n    return 5\n");
        assert_eq!(with_owner(&owner, rows, LATE)?, class, "{arm}");
    }
    // The other arm alone binds what is returned.
    let owner = "def fee(total):\n    if total >= 100:\n        pass\n    else:\n        out = 5\n    return out\n";
    assert_eq!(with_owner(owner, rows, LATE)?, ExposureClass::Exposed);
    Ok(())
}

/// A strong test whose input the reader cannot place may stand on the
/// boundary, so the skipped case is no evidence that none does.
#[test]
fn a_call_with_an_unread_input_keeps_every_case() -> Result<(), String> {
    let skipped = "@pytest.mark.parametrize(\"mode, total, expected\", [(False, 100, 5), (True, 101, 0)])\ndef test_fee(mode, total, expected):\n    if mode:\n        assert fee(total) == expected\n";
    assert_eq!(classify(skipped)?, ExposureClass::WeaklyExposed);
    for other in [
        "def test_edge():\n    assert fee(edge() + 0) == 5\n",
        "def test_edge():\n    price = fee\n    assert price(100) == 5\n",
        "def test_edge():\n    assert list(map(fee, [100])) == [5]\n",
    ] {
        let tests = format!("{skipped}\n\n{other}");
        assert_eq!(classify(&tests)?, ExposureClass::Exposed, "{other}");
    }
    Ok(())
}

#[test]
fn a_decorator_of_the_project_may_change_the_cases() -> Result<(), String> {
    let test = "@pytest.mark.parametrize(\"mode, total, expected\", [(False, 100, 5), (True, 101, 0)])\n@always_on\ndef test_fee(mode, total, expected):\n    if mode:\n        assert fee(total) == expected\n";
    assert_eq!(classify(test)?, ExposureClass::Exposed);
    Ok(())
}

/// `pytest.xfail` returns under `--runxfail`, a pytest class may define a
/// `skipTest` of its own, and a file may bind `len`.
#[test]
fn a_leaving_call_or_a_length_that_may_mean_something_else_is_open() -> Result<(), String> {
    let decorator = "    @pytest.mark.parametrize(\"mode, total, expected\", [(False, 100, 5), (True, 101, 0)])\n";
    let own = format!(
        "class TestFee:\n    def skipTest(self, reason):\n        pass\n\n{decorator}    def test_fee(self, mode, total, expected):\n        if not mode:\n            self.skipTest(\"off\")\n        assert fee(total) == expected\n"
    );
    assert_eq!(classify(&own)?, ExposureClass::Exposed);
    let body =
        "    if not mode:\n        pytest.xfail(\"off\")\n    assert fee(total) == expected\n";
    assert_eq!(
        table("(False, 100, 5), (True, 101, 0)", body)?,
        ExposureClass::Exposed
    );
    let length = "def len(_items):\n    return 9\n\n\ndef test_fee():\n    carts = [1, 2]\n    if len(carts) > 5:\n        assert fee(100) == 5\n";
    assert_eq!(classify(length)?, ExposureClass::Exposed);
    let filled = "def test_fee():\n    carts = [1, 2]\n    fill_len(carts)\n    if len(carts) > 5:\n        assert fee(100) == 5\n";
    assert_eq!(classify(filled)?, ExposureClass::Exposed);
    Ok(())
}

/// #21867: a case passed as the whole argument list is an input only where the
/// call runs and an assertion reads it.
#[test]
fn a_skipped_case_of_an_argument_list_is_no_input() -> Result<(), String> {
    let test = |rows: &str, body: &str| {
        format!(
            "@pytest.mark.parametrize(\"row, mode, expected\", [{rows}])\ndef test_fee(row, mode, expected):\n{body}"
        )
    };
    let guarded = "    if mode:\n        assert fee(*row) == expected\n";
    let late = "    got = fee(*row)\n    if mode:\n        assert got == expected\n";
    for body in [guarded, late] {
        let skipped = test("((100,), False, 5), ((101,), True, 0)", body);
        assert_eq!(classify(&skipped)?, ExposureClass::WeaklyExposed, "{body}");
        let run = test("((100,), True, 5), ((101,), False, 0)", body);
        assert_eq!(classify(&run)?, ExposureClass::Exposed, "{body}");
    }
    let undecided = guarded.replace("mode", "ready(mode)");
    let open = test("((100,), False, 5), ((101,), True, 0)", &undecided);
    assert_eq!(classify(&open)?, ExposureClass::Exposed);
    Ok(())
}
