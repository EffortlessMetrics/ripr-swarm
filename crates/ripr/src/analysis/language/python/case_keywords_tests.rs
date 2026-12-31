#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! `**kwargs` over a parametrize column of dict literals reads as the call
//! each case spells (#21647, `boundary/case_keywords.rs`). Any way the
//! keywords can differ from the dict the decorator shows keeps the call
//! undecidable.

use super::fixtures_tests::workspace;
use super::*;
use std::path::Path;

const SHOP: &str = "def natural(items, *, max_items=None):\n    if max_items is not None and max_items < 1:\n        raise ValueError(\"max_items must be at least 1\")\n    return \", \".join(str(item) for item in items[:max_items])\n";

const TEST: &str = "import pytest\n\nfrom shop import natural\n\n\n@pytest.mark.parametrize(\n    \"items, kwargs, expected\",\n    [\n        ([\"a\", \"b\"], {\"max_items\": 1}, \"a\"),\n        ([\"a\", \"b\"], {\"max_items\": 2}, \"a, b\"),\n    ],\n)\ndef test_options(items, kwargs, expected):\n    assert natural(items, **kwargs) == expected\n";

/// The finding for `max_items < 1` -> `max_items <= 1` under `test`.
fn classify(test: &str) -> Result<Finding, String> {
    let (owners, tests) = workspace(&[("shop/__init__.py", SHOP), ("tests/test_shop.py", test)]);
    classify_change(
        Path::new("shop/__init__.py"),
        2,
        "    if max_items is not None and max_items <= 1:",
        &owners,
        &tests,
    )
    .ok_or_else(|| "the changed guard must classify".to_string())
}

#[test]
fn the_written_keyword_control_is_exposed() -> Result<(), String> {
    let test = TEST.replace("**kwargs", "max_items=1");
    assert_eq!(classify(&test)?.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_dict_literal_column_reads_as_the_keywords_it_spells() -> Result<(), String> {
    assert_eq!(classify(TEST)?.class, ExposureClass::Exposed);
    // Beside another keyword the dict does not repeat, and with an empty dict
    // in one case.
    let test = TEST
        .replace("natural(items, **kwargs)", "natural(items=items, **kwargs)")
        .replace(
            "([\"a\", \"b\"], {\"max_items\": 2}, \"a, b\"),",
            "([\"a\", \"b\"], {}, \"a, b\"),",
        );
    assert_eq!(classify(&test)?.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn rows_off_the_boundary_stay_weakly_exposed() -> Result<(), String> {
    // 2 and 3 give the same result under `< 1` and `<= 1`.
    let test = TEST.replace("{\"max_items\": 1}, \"a\"", "{\"max_items\": 3}, \"a, b\"");
    assert_eq!(classify(&test)?.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_table_whose_read_dicts_are_all_empty_stays_undecidable() -> Result<(), String> {
    // The one case that sets the keyword never runs, or is not there.
    let one = "([\"a\", \"b\"], {\"max_items\": 1}, \"a\"),";
    let two = "([\"a\", \"b\"], {\"max_items\": 2}, \"a, b\"),";
    let empty = "([\"a\", \"b\"], {}, \"a, b\"),";
    let skipped =
        "pytest.param([\"a\", \"b\"], {\"max_items\": 1}, \"a\", marks=pytest.mark.skip),";
    for (case, first) in [("skipped", skipped), ("empty", empty)] {
        let test = TEST.replace(one, first).replace(two, empty);
        assert!(!test.contains("\"max_items\": 2"), "{case}: table edited");
        assert_eq!(
            classify(&test)?.class,
            ExposureClass::WeaklyExposed,
            "{case}"
        );
    }
    Ok(())
}

#[test]
fn keywords_the_decorator_does_not_fix_stay_undecidable() -> Result<(), String> {
    let row = "{\"max_items\": 1}, \"a\"";
    let call = "    assert natural(items, **kwargs) == expected\n";
    for (case, test) in [
        // The dict is a name, a call, or carries another dict.
        ("name", TEST.replace(row, "ONE, \"a\"")),
        ("call", TEST.replace(row, "dict(max_items=1), \"a\"")),
        ("nested unpack", TEST.replace(row, "{**ONE}, \"a\"")),
        // A key that is not a string literal, a repeated key (the last
        // wins), a value read in module scope.
        ("name key", TEST.replace(row, "{KEY: 1}, \"a\"")),
        (
            "repeated key",
            TEST.replace(row, "{\"max_items\": 1, \"max_items\": 2}, \"a\""),
        ),
        (
            "name value",
            TEST.replace(row, "{\"max_items\": ONE}, \"a\""),
        ),
        // The body touches the dict before or after the call.
        (
            "item store",
            TEST.replace(call, &format!("    kwargs[\"max_items\"] = 2\n{call}")),
        ),
        (
            "update",
            TEST.replace(call, &format!("    kwargs.update(max_items=2)\n{call}")),
        ),
        (
            "rebound",
            TEST.replace(call, &format!("    kwargs = {{\"max_items\": 2}}\n{call}")),
        ),
        (
            "handed on",
            TEST.replace(call, &format!("    adjust(kwargs)\n{call}")),
        ),
        // A second unpack, and a keyword the dict repeats (a TypeError).
        (
            "second unpack",
            TEST.replace("natural(items, **kwargs)", "natural(*items, **kwargs)"),
        ),
        (
            "repeated keyword",
            TEST.replace(
                "natural(items, **kwargs)",
                "natural(items, max_items=2, **kwargs)",
            ),
        ),
        // Something besides the decorator holds the dict before the call: a
        // requested fixture, a wrapping decorator, a mark shared by name, an
        // `ids` callable, a `usefixtures` mark.
        (
            "requested fixture",
            TEST.replace(
                "(items, kwargs, expected)",
                "(items, kwargs, expected, roomy)",
            ),
        ),
        (
            "wrapping decorator",
            TEST.replace("def test_options", "@adjusted\ndef test_options"),
        ),
        (
            "usefixtures",
            TEST.replace(
                "def test_options",
                "@pytest.mark.usefixtures(\"roomy\")\ndef test_options",
            ),
        ),
        (
            "ids callable",
            TEST.replace("    ],\n)", "    ],\n    ids=describe,\n)"),
        ),
        (
            "shared mark",
            TEST.replace(
                "@pytest.mark.parametrize(",
                "options = pytest.mark.parametrize(",
            )
            .replace("def test_options", "@options\ndef test_options"),
        ),
        // An assignment without spaces, a key that is no identifier, and a
        // triple-quoted value the argument splitter cannot follow.
        (
            "no-space rebinding",
            TEST.replace(call, &format!("    kwargs={{\"max_items\": 2}}\n{call}")),
        ),
        (
            "non-identifier key",
            TEST.replace(row, "{\"max items\": 1}, \"a\""),
        ),
        (
            "triple-quoted value",
            TEST.replace(row, "{\"max_items\": 1, \"label\": \"\"\"x\"\"\"}, \"a\""),
        ),
        // A method: its class can carry marks and setup of its own.
        (
            "method",
            TEST.replace(
                "@pytest.mark.parametrize(",
                "class TestOptions:\n  @pytest.mark.parametrize(",
            )
            .replace("def test_options(items", "  def test_options(self, items")
            .replace("    assert natural", "      assert natural"),
        ),
        // A case may skip the call: a branch over another argname, an early
        // return, a short-circuit.
        (
            "branch",
            TEST.replace(
                call,
                "    if expected:\n        assert natural(items, **kwargs) == expected\n",
            ),
        ),
        (
            "early return",
            TEST.replace(
                call,
                &format!("    if not expected:\n        return\n{call}"),
            ),
        ),
        (
            "short circuit",
            TEST.replace(
                call,
                "    assert expected is None or natural(items, **kwargs) == expected\n",
            ),
        ),
        // Something is called before the call: a helper may skip the case.
        (
            "helper first",
            TEST.replace(call, &format!("    require(expected)\n{call}")),
        ),
        (
            "call earlier in the statement",
            TEST.replace(
                call,
                "    assert check(expected) == natural(items, **kwargs)\n",
            ),
        ),
        // Not a parametrize argname: a fixture.
        (
            "fixture",
            TEST.replace("\"items, kwargs, expected\"", "\"items, expected\"")
                .replace("{\"max_items\": 1}, ", "")
                .replace("{\"max_items\": 2}, ", ""),
        ),
    ] {
        assert_ne!(classify(&test)?.class, ExposureClass::Exposed, "{case}");
    }
    Ok(())
}
