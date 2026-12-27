//! #19737: the parts of a test body that never run.

use super::{dead_ranges, is_dead};
use rustpython_parser::ast::{self, Ranged, Stmt};
use std::path::Path;

/// The dead text of the first function in `source`, one entry per range.
fn dead_text(source: &str) -> Vec<String> {
    let parsed =
        super::super::source_facts::parse_module_result(Path::new("tests/test_m.py"), source);
    let Ok(ast::Mod::Module(module)) = parsed else {
        return vec!["<parse error>".to_string()];
    };
    let Some(Stmt::FunctionDef(function)) = module.body.first() else {
        return vec!["<no function>".to_string()];
    };
    let base = function.range().start();
    let text = &source[usize::from(base)..usize::from(function.range().end())];
    dead_ranges(&function.body, base)
        .into_iter()
        .map(|(start, end)| text[start..end].to_string())
        .collect()
}

#[test]
fn given_raises_body_with_unknown_if_then_branch_calls_stay_live() {
    let dead = dead_text(
        "def test_a():\n    with pytest.raises(ValueError):\n        if flag:\n            f(2)\n        f(9)\n",
    );
    assert!(
        !dead.iter().any(|chunk| chunk.contains("f(2)")),
        "unknown if arm must not be dead: {dead:?}"
    );
}

#[test]
fn given_falsy_literal_branches_then_their_bodies_are_dead() {
    assert_eq!(
        dead_text("def test_x():\n    f(5)\n    if False:\n        f(0)\n"),
        vec!["f(0)"]
    );
    assert_eq!(
        dead_text("def test_x():\n    if 0:\n        f(0)\n    else:\n        f(1)\n"),
        vec!["f(0)"]
    );
    assert_eq!(
        dead_text("def test_x():\n    if True:\n        f(1)\n    else:\n        f(0)\n"),
        vec!["f(0)"]
    );
    assert_eq!(
        dead_text("def test_x():\n    while None:\n        f(0)\n"),
        vec!["f(0)"]
    );
}

#[test]
fn given_an_unconditional_exit_then_the_rest_of_its_block_is_dead() {
    assert_eq!(
        dead_text("def test_x():\n    f(5)\n    return\n    f(0)\n    g(0)\n"),
        vec!["f(0)\n    g(0)"]
    );
    assert_eq!(
        dead_text("def test_x():\n    for x in xs:\n        continue\n        f(0)\n    f(1)\n"),
        vec!["f(0)"]
    );
    assert_eq!(
        dead_text("def test_x():\n    pytest.skip('off')\n    f(0)\n"),
        vec!["f(0)"]
    );
}

#[test]
fn given_a_branch_that_may_run_then_nothing_is_dead() {
    for source in [
        "def test_x():\n    if flag:\n        f(0)\n",
        "def test_x():\n    if n > 0:\n        return\n    f(0)\n",
        "def test_x():\n    sys.exit(0)\n    f(0)\n",
        "def test_x():\n    try:\n        f(0)\n    except ValueError:\n        f(1)\n",
        "def test_x():\n    def helper():\n        return\n        f(0)\n    helper()\n",
    ] {
        assert_eq!(dead_text(source), Vec::<String>::new(), "{source}");
    }
}

#[test]
fn given_a_raises_body_then_lines_after_the_first_raising_call_are_dead() {
    assert_eq!(
        dead_text(
            "def test_a():\n    with pytest.raises(ValueError):\n        total(9)\n        total(2)\n"
        ),
        vec!["total(2)".to_string()]
    );
    assert_eq!(
        dead_text(
            "def test_a():\n    with pytest.raises(ValueError):\n        if True:\n            total(9)\n            total(2)\n"
        ),
        vec!["total(2)".to_string()]
    );
    assert_eq!(
        dead_text(
            "def test_a():\n    with pytest.raises(ValueError):\n        if True:\n            pass\n        total(2)\n"
        ),
        Vec::<String>::new()
    );
}

#[test]
fn a_dead_range_holds_only_its_own_offsets() {
    let ranges = [(10, 14)];
    assert!(!is_dead(&ranges, 9));
    assert!(is_dead(&ranges, 10));
    assert!(is_dead(&ranges, 13));
    assert!(!is_dead(&ranges, 14));
}
