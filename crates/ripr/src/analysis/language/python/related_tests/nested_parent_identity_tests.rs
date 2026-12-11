//! A nested function is reached through its enclosing function only when the
//! test calls that enclosing function itself (#12141). The parent's identity
//! is its qualified name: a bare call of a same-named module function does
//! not reach a nested def inside the method `Box.render` (#19074).

use super::super::owners_tests::{extract_owners, extract_tests};
use super::{PythonRelationKind, body_calls_owner, import_binds_owner_name, related_test_relation};
use std::path::Path;

/// A module function and a method sharing the name `render`; only the
/// method encloses (and calls) the nested `_name`.
const METHOD_PARENT: &str = "def render(value):\n    return \"string\" if isinstance(value, str) else \"other\"\n\n\nclass Box:\n    def render(self, value):\n        def _name(kind):\n            if kind == str:\n                return \"string\"\n            return \"other\"\n\n        return _name(type(value))\n";

/// The same nested function under a module-level `render`.
const MODULE_PARENT: &str = "def render(value):\n    def _name(kind):\n        if kind == str:\n            return \"string\"\n        return \"other\"\n\n    return _name(type(value))\n";

const RENDER_TEST: &str = "from pkg.core import render\n\n\ndef test_render():\n    assert render(\"a\") == \"string\"\n    assert render(1) == \"other\"\n";

fn relation(
    source: &str,
    nested: &str,
    test_source: &str,
) -> Result<Option<PythonRelationKind>, String> {
    let owners = extract_owners(Path::new("src/pkg/core.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == nested)
        .ok_or_else(|| format!("expected the nested owner {nested}"))?;
    if !owner.nested_called_by_parent {
        return Err(format!("fixture must have the parent call {nested}"));
    }
    let tests = extract_tests(Path::new("tests/test_core.py"), test_source);
    let [test] = tests.as_slice() else {
        return Err("expected one test".into());
    };
    if !test
        .imports
        .iter()
        .any(|import| import.imported == "render")
    {
        return Err("the test must import `render`".into());
    }
    let binds = test
        .imports
        .iter()
        .any(|import| import_binds_owner_name(import, owner, test));
    let relation = related_test_relation(test, owner);
    if binds != relation.is_some() {
        return Err(format!(
            "import binding ({binds}) and relation ({relation:?}) disagree for {nested}"
        ));
    }
    Ok(relation)
}

#[test]
fn a_same_named_module_function_does_not_reach_a_nested_def_in_a_method() -> Result<(), String> {
    assert_eq!(
        relation(METHOD_PARENT, "Box.render._name", RENDER_TEST)?,
        None,
        "`render(...)` calls the module function, not the method `Box.render`"
    );
    Ok(())
}

#[test]
fn a_module_function_parent_still_reaches_its_nested_def() -> Result<(), String> {
    assert_eq!(
        relation(MODULE_PARENT, "render._name", RENDER_TEST)?,
        Some(PythonRelationKind::SyntacticCall),
        "a test calling the module-level enclosing function reaches its nested def"
    );
    Ok(())
}

#[test]
fn only_the_qualified_parent_spelling_reaches_a_nested_def() -> Result<(), String> {
    let owners = extract_owners(Path::new("src/pkg/core.py"), METHOD_PARENT);
    let in_method = owners
        .iter()
        .find(|owner| owner.qualified_name == "Box.render._name")
        .ok_or("expected the nested owner in the method")?;
    assert!(!body_calls_owner(
        "    assert render(1) == 'other'\n",
        in_method
    ));
    assert!(body_calls_owner(
        "    assert Box.render(Box(), 1) == 'other'\n",
        in_method
    ));

    let chained = "def outer(n):\n    def mid(m):\n        def leaf(k):\n            return k + 1\n        return leaf(m)\n    return mid(n)\n";
    let owners = extract_owners(Path::new("src/pkg/chain.py"), chained);
    let leaf = owners
        .iter()
        .find(|owner| owner.qualified_name == "outer.mid.leaf")
        .ok_or("expected the doubly nested owner")?;
    assert!(leaf.nested_called_by_parent, "`mid` calls `leaf`");
    assert!(
        !body_calls_owner("    assert mid(1) == 2\n", leaf),
        "a bare `mid(...)` is not the nested `outer.mid`"
    );
    Ok(())
}
