#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for `@overload` stubs (#21265): no call runs one, so a changed line
//! of a stub is not a behavior probe.

use super::overload_stub::overload_stub_line_ranges;
use super::type_checking_block_tests::{analyze, line, probed_lines};
use std::path::Path;

const STUBS: &str = "from typing import overload\n\n\n@overload\ndef total(prices: dict) -> int: ...\n@overload\ndef total(\n    prices: list,\n    start: int = 0,\n) -> int:\n    \"\"\"Doc.\"\"\"\n\n\ndef total(prices, start=0):\n    return sum(prices) + start\n";

fn ranges(source: &str) -> Vec<(usize, usize)> {
    overload_stub_line_ranges(Path::new("src/pricing.py"), source)
        .into_iter()
        .map(|range| (*range.start(), *range.end()))
        .collect()
}

#[test]
fn stubs_before_the_definition_that_replaces_them_are_read() {
    assert_eq!(ranges(STUBS), [(4, 5), (6, 11)]);
    let qualified = STUBS
        .replace("from typing import overload", "import typing as t")
        .replace("@overload", "@t.overload");
    assert_eq!(ranges(&qualified), [(4, 5), (6, 11)]);
    let method = "from typing import overload\n\n\nclass Basket:\n    @overload\n    @classmethod\n    def total(cls, a: int) -> int: ...\n    @classmethod\n    def total(cls, a):\n        return a\n";
    assert_eq!(ranges(method), [(5, 7)]);
}

#[test]
fn a_definition_that_may_run_is_not_a_stub() {
    for (source, why) in [
        (
            STUBS.replace(
                "from typing import overload",
                "from package import overload",
            ),
            "another decorator of that name",
        ),
        (
            STUBS
                .replace(
                    "import overload",
                    "import overload\nfrom package import my_overload",
                )
                .replace("@overload", "@my_overload"),
            "another decorator whose name ends the same way",
        ),
        (
            STUBS.replace(
                "from typing import overload",
                "def overload(f):\n    return f",
            ),
            "a decorator of the file",
        ),
        (
            STUBS.replace("overload\n\n\n@", "overload\noverload = register\n\n\n@"),
            "a rebound name",
        ),
        (
            STUBS
                .split("def total(prices, start=0)")
                .next()
                .unwrap_or_default()
                .to_string(),
            "no definition replaces them",
        ),
        (
            STUBS.replace("def total(prices, start=0)", "def other(prices, start=0)"),
            "the next definition has another name",
        ),
        (
            STUBS.replace(
                "def total(prices, start=0)",
                "KEEP = total\n\n\ndef total(prices, start=0)",
            ),
            "a statement may read the stub",
        ),
    ] {
        assert!(ranges(&source).is_empty(), "{why}");
    }
    let body = STUBS.replace("-> int: ...", "-> int: return 1");
    assert_eq!(ranges(&body), [(6, 11)], "a stub with a body");
    let default = STUBS.replace("start: int = 0", "start: int = first()");
    assert!(ranges(&default).is_empty(), "a default that calls");
}

#[test]
fn a_changed_stub_line_yields_no_finding() -> Result<(), String> {
    let old = vec![line(5, "def total(prices: tuple) -> int: ...")];
    assert!(analyze("stub", STUBS, &[5], old)?.is_empty());
    let old = vec![line(9, "    start: int = 1,")];
    assert!(analyze("stub-default", STUBS, &[9], old)?.is_empty());
    let old = vec![line(15, "    return sum(prices)")];
    assert_eq!(
        probed_lines(&analyze("implementation", STUBS, &[15], old)?),
        [15]
    );
    Ok(())
}
