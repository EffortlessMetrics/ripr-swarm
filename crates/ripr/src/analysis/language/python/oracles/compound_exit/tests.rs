//! #20209: compound statements of a test body that always leave the test.

use super::{compound_statement_leaves, literal_truth};
use rustpython_parser::ast::{self, Stmt};
use std::path::Path;

/// Whether the first statement of the first function in `source` always
/// leaves the test.
fn leaves(body: &str) -> Result<bool, String> {
    let mut source = String::from("def test_x():\n");
    for line in body.lines() {
        source.push_str("    ");
        source.push_str(line);
        source.push('\n');
    }
    let parsed = super::super::super::source_facts::parse_module_result(
        Path::new("tests/test_m.py"),
        &source,
    );
    let Ok(ast::Mod::Module(module)) = parsed else {
        return Err(format!("parse error: {source}"));
    };
    let Some(Stmt::FunctionDef(function)) = module.body.first() else {
        return Err(format!("no function: {source}"));
    };
    Ok(function.body.first().is_some_and(compound_statement_leaves))
}

fn condition(text: &str) -> Option<bool> {
    let parsed = super::super::super::source_facts::parse_module_result(
        Path::new("tests/test_m.py"),
        &format!("{text}\n"),
    );
    let Ok(ast::Mod::Module(module)) = parsed else {
        return None;
    };
    match module.body.first() {
        Some(Stmt::Expr(expr)) => literal_truth(&expr.value),
        _ => None,
    }
}

#[test]
fn a_with_returns_through_any_manager_and_raises_through_open_only() -> Result<(), String> {
    assert!(leaves("with open('/dev/null'):\n    return")?);
    assert!(leaves("with open('/dev/null'):\n    pytest.skip('x')")?);
    assert!(leaves(
        "with contextlib.suppress(BaseException):\n    return"
    )?);
    assert!(!leaves(
        "with contextlib.suppress(BaseException):\n    pytest.skip('x')"
    )?);
    assert!(!leaves(
        "with pytest.raises(ValueError):\n    raise ValueError()"
    )?);
    assert!(!leaves("with open('/dev/null'):\n    pass")?);
    Ok(())
}

#[test]
fn a_try_leaves_only_when_no_handler_can_resume() -> Result<(), String> {
    assert!(leaves("try:\n    return\nexcept OSError:\n    pass")?);
    assert!(leaves("try:\n    pytest.skip('x')\nfinally:\n    pass")?);
    assert!(leaves(
        "try:\n    f()\nexcept OSError:\n    return\nelse:\n    pass\nfinally:\n    return"
    )?);
    assert!(leaves(
        "try:\n    pytest.skip('x')\nexcept OSError:\n    raise"
    )?);
    // The call may raise into the handler, which falls through.
    assert!(!leaves(
        "try:\n    f()\n    return\nexcept OSError:\n    pass"
    )?);
    assert!(!leaves("try:\n    return f()\nexcept OSError:\n    pass")?);
    assert!(!leaves(
        "try:\n    raise ValueError()\nexcept ValueError:\n    pass"
    )?);
    // A pytest outcome is outside the `Exception` family.
    assert!(leaves(
        "try:\n    pytest.skip('x')\nexcept OSError:\n    pass"
    )?);
    assert!(leaves(
        "try:\n    pytest.skip('x')\nexcept (ValueError, Exception):\n    pass"
    )?);
    assert!(!leaves(
        "try:\n    pytest.skip('x')\nexcept BaseException:\n    pass"
    )?);
    assert!(!leaves("try:\n    pytest.skip('x')\nexcept:\n    pass")?);
    assert!(!leaves(
        "try:\n    pytest.skip('x')\nexcept Skipped:\n    pass"
    )?);
    assert!(!leaves(
        "try:\n    self.skipTest('x')\nexcept Exception:\n    pass"
    )?);
    assert!(!leaves("try:\n    pass\nexcept OSError:\n    return")?);
    Ok(())
}

#[test]
fn a_loop_leaves_when_it_cannot_fall_through() -> Result<(), String> {
    assert!(leaves("while True:\n    return")?);
    assert!(leaves("while 1:\n    f()")?);
    assert!(leaves(
        "while True:\n    if f():\n        continue\n    return"
    )?);
    assert!(!leaves(
        "while True:\n    if f():\n        break\n    return"
    )?);
    assert!(!leaves("while f():\n    return")?);
    assert!(leaves("for _ in 'a':\n    return")?);
    assert!(leaves("for _ in [1, 2]:\n    pytest.skip('x')")?);
    assert!(!leaves("for _ in '':\n    return")?);
    assert!(!leaves("for _ in []:\n    return")?);
    assert!(!leaves("for _ in [*items]:\n    return")?);
    assert!(!leaves("for _ in items:\n    return")?);
    assert!(!leaves(
        "for _ in 'a':\n    if f():\n        continue\n    return"
    )?);
    // A nested loop's `break` is its own.
    assert!(leaves(
        "while True:\n    for _ in items:\n        break\n    return"
    )?);
    Ok(())
}

#[test]
fn an_if_leaves_when_its_taken_arm_or_every_arm_leaves_but_not_at_the_top() -> Result<(), String> {
    assert!(!leaves("if 1 == 1:\n    return")?);
    assert!(leaves(
        "with open('/dev/null'):\n    if 1 == 1:\n        return"
    )?);
    assert!(leaves(
        "with open('/dev/null'):\n    if f():\n        return\n    else:\n        return"
    )?);
    assert!(!leaves(
        "with open('/dev/null'):\n    if f():\n        return"
    )?);
    assert!(!leaves(
        "with open('/dev/null'):\n    if 1 == 2:\n        return"
    )?);
    Ok(())
}

#[test]
fn a_process_exit_does_not_leave() -> Result<(), String> {
    assert!(!leaves("with open('/dev/null'):\n    sys.exit(0)")?);
    Ok(())
}

#[test]
fn literal_comparisons_evaluate() {
    assert_eq!(condition("1 == 1"), Some(true));
    assert_eq!(condition("1 != 1"), Some(false));
    assert_eq!(condition("2 > 10"), Some(false));
    assert_eq!(condition("'a' < 'b'"), Some(true));
    assert_eq!(condition("'a' == 'a'"), Some(true));
    assert_eq!(condition("1"), Some(true));
    assert_eq!(condition("1 == '1'"), None);
    assert_eq!(condition("1 < 2 < 3"), None);
    assert_eq!(condition("x == 1"), None);
    assert_eq!(condition("1 is 1"), None);
}

#[test]
fn a_statement_before_the_exit_may_raise_into_a_resuming_handler() -> Result<(), String> {
    // #20211 review: `clamp(-1)` raises, the handler passes, and the test
    // carries on.
    assert!(!leaves(
        "try:\n    clamp(-1)\n    pytest.fail('no raise')\nexcept ValueError:\n    pass"
    )?);
    assert!(!leaves(
        "try:\n    import foo\n    pytest.skip('x')\nexcept ImportError:\n    pass"
    )?);
    assert!(!leaves(
        "with contextlib.suppress(ValueError):\n    clamp(-1)\n    return"
    )?);
    // One level down, inside a loop.
    assert!(!leaves(
        "try:\n    for _ in 'a':\n        clamp(-1)\n        pytest.skip('x')\nexcept ValueError:\n    pass"
    )?);
    assert!(!leaves(
        "with contextlib.suppress(ValueError):\n    while True:\n        clamp(-1)\n        return"
    )?);
    // An outcome whose argument is computed may raise first.
    assert!(!leaves(
        "try:\n    pytest.skip(reason())\nexcept ValueError:\n    pass"
    )?);
    // The exit opening the body, directly or one level down, still leaves.
    assert!(leaves(
        "try:\n    for _ in 'a':\n        pytest.skip('x')\nexcept ValueError:\n    pass"
    )?);
    assert!(leaves(
        "with contextlib.suppress(ValueError):\n    while True:\n        return"
    )?);
    // Handlers that all leave, or a manager that keeps exceptions, still
    // leave after an earlier statement.
    assert!(leaves(
        "try:\n    clamp(-1)\n    pytest.fail('no raise')\nexcept ValueError:\n    return"
    )?);
    assert!(leaves(
        "with open('/dev/null'):\n    clamp(-1)\n    return"
    )?);
    Ok(())
}

#[test]
fn entering_the_opening_exit_must_not_raise_either() -> Result<(), String> {
    // #20211 review: each of these can raise before the exit runs, into a
    // handler or manager that resumes.
    assert!(!leaves(
        "try:\n    return missing\nexcept NameError:\n    pass"
    )?);
    assert!(!leaves(
        "try:\n    pytest.skip(**1)\nexcept TypeError:\n    pass"
    )?);
    assert!(!leaves(
        "try:\n    for a, b in [1]:\n        return\nexcept TypeError:\n    pass"
    )?);
    assert!(!leaves(
        "with contextlib.suppress(TypeError) as (a, b):\n    return"
    )?);
    assert!(!leaves(
        "with contextlib.suppress(ValueError), make():\n    return"
    )?);
    // A literal `return`, a named literal argument, a plain loop name and a
    // plain manager name still leave.
    assert!(leaves(
        "try:\n    return None\nexcept NameError:\n    pass"
    )?);
    assert!(leaves(
        "try:\n    pytest.skip(reason='x')\nexcept TypeError:\n    pass"
    )?);
    assert!(leaves(
        "try:\n    for a in [1]:\n        return\nexcept TypeError:\n    pass"
    )?);
    assert!(leaves(
        "with contextlib.suppress(TypeError) as quiet:\n    return"
    )?);
    Ok(())
}
