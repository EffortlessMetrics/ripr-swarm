//! RIPR-SPEC-0238 rule 1. A wildcard pins no value (#17967), but a
//! display of wildcards can still distinguish two return shapes (#21970).

use super::owners_tests::extract_tests;
use crate::domain::{OracleKind, OracleStrength};
use std::path::Path;

const MOCK_IMPORTS: &str = "from unittest import mock\nfrom unittest.mock import ANY\n";

fn strengths(body: &str) -> Vec<(OracleKind, OracleStrength)> {
    strengths_with(MOCK_IMPORTS, body)
}

/// Grades of the one test whose file starts with `header` (imports and
/// module-level bindings) and whose method body is `body`.
fn strengths_with(header: &str, body: &str) -> Vec<(OracleKind, OracleStrength)> {
    let source = format!(
        "import unittest\n{header}from m import f\n\n\nclass T(unittest.TestCase):\n    def test_x(self):\n{body}"
    );
    let tests = extract_tests(Path::new("tests/test_m.py"), &source);
    assert_eq!(tests.len(), 1, "fixture must parse to one test: {source}");
    tests[0]
        .assertions
        .iter()
        .map(|assertion| {
            (
                assertion.oracle_kind.clone(),
                assertion.oracle_strength.clone(),
            )
        })
        .collect()
}

const WEAK: (OracleKind, OracleStrength) = (OracleKind::RelationalCheck, OracleStrength::Weak);
const EXACT: (OracleKind, OracleStrength) = (OracleKind::ExactValue, OracleStrength::Strong);

#[test]
fn an_expected_side_made_only_of_any_is_a_weak_relational_check() {
    for body in [
        "        assert f(2) == ANY\n",
        "        assert f(2) == mock.ANY\n",
        "        assert ANY == f(2)\n",
        "        assert f(2) == [ANY]\n",
        "        assert f(2) == (ANY, mock.ANY)\n",
        "        assert f(2) == {\"size\": ANY}\n",
        "        assert f(2) == {\"size\": [ANY], \"unit\": ANY}\n",
        "        assert f(2) == ANY == 6\n",
        "        self.assertEqual(f(2), mock.ANY)\n",
        "        self.assertEqual({\"size\": ANY}, f(2))\n",
        "        self.assertDictEqual(f(2), {\"size\": ANY})\n",
    ] {
        assert_eq!(strengths(body), vec![WEAK], "{body}");
    }
}

#[test]
fn a_side_that_pins_a_value_beside_any_stays_exact() {
    for body in [
        "        assert f(2) == 6\n",
        "        assert f(2) == {\"size\": 6, \"id\": ANY}\n",
        "        assert f(2) == [2, ANY]\n",
        "        assert f(2) == {**base, \"id\": ANY}\n",
        "        assert f(2) == []\n",
        "        assert f(2) == {}\n",
        "        assert f(2) == anything\n",
        "        assert f(2) == ANYTHING\n",
        "        assert f(2) == 6 == ANY\n",
        "        self.assertEqual(f(2), {\"size\": 6, \"id\": ANY})\n",
    ] {
        assert_eq!(strengths(body), vec![EXACT], "{body}");
    }
}

/// The reading follows the binding: every spelling that reaches
/// `unittest.mock.ANY` through a module-level import is the wildcard.
#[test]
fn any_reached_through_an_import_alias_is_a_weak_relational_check() {
    for (header, body) in [
        (
            "from unittest.mock import ANY as A\n",
            "        assert f(2) == A\n",
        ),
        (
            "from unittest.mock import ANY as Whatever\n",
            "        assert f(2) == [Whatever]\n",
        ),
        (
            "from unittest import mock as m\n",
            "        self.assertEqual(f(2), m.ANY)\n",
        ),
        (
            "from unittest import mock as um\n",
            "        assert f(2) == um.ANY\n",
        ),
        (
            "import unittest.mock as um\n",
            "        assert f(2) == {\"k\": um.ANY}\n",
        ),
    ] {
        assert_eq!(strengths_with(header, body), vec![WEAK], "{header}{body}");
    }
}

/// An assignment alias of the wildcard binds the same wildcard (#17967).
#[test]
fn any_reached_through_an_assignment_alias_is_a_weak_relational_check() {
    for (header, body) in [
        (
            "from unittest import mock\nanything = mock.ANY\n",
            "        assert f(2) == anything\n",
        ),
        (
            "from unittest.mock import ANY\nanything = ANY\n",
            "        assert f(2) == {\"size\": anything}\n",
        ),
        (
            "from unittest import mock\nanything = [mock.ANY]\n",
            "        assert f(2) == anything\n",
        ),
        (
            "from unittest import mock\nanything = mock.ANY\nother = anything\n",
            "        assert f(2) == other\n",
        ),
        // The aliased import is conditional and nothing else binds the name.
        (
            "try:\n    from unittest.mock import ANY\nexcept ImportError:\n    pass\nanything = ANY\n",
            "        assert f(2) == anything\n",
        ),
        // A display that is only compared still holds the wildcard.
        (
            "from unittest import mock\nanything = {\"k\": mock.ANY}\n",
            "        assert {\"k\": f(2)} == anything\n",
        ),
    ] {
        assert_eq!(strengths_with(header, body), vec![WEAK], "{header}{body}");
    }
}

/// An assignment alias counts only while it is a single module-level binding
/// of a wildcard-only expression.
#[test]
fn an_assignment_alias_that_may_not_be_the_wildcard_stays_exact() {
    for (header, body) in [
        // A literal right-hand side pins a value.
        (
            "from unittest import mock\nanything = 6\n",
            "        assert f(2) == anything\n",
        ),
        // Rebound after the alias.
        (
            "from unittest import mock\nanything = mock.ANY\nanything = 6\n",
            "        assert f(2) == anything\n",
        ),
        // Bound again inside a function body.
        (
            "from unittest import mock\nanything = mock.ANY\n\n\ndef helper():\n    anything = 6\n    return anything\n",
            "        assert f(2) == anything\n",
        ),
        // An alias of a rebound alias.
        (
            "from unittest import mock\nanything = mock.ANY\nanything = 8\nother = anything\n",
            "        assert f(2) == other\n",
        ),
        // A chain whose middle name is rebound.
        (
            "from unittest import mock\nanything = mock.ANY\nother = anything\nother = 8\nlast = other\n",
            "        assert f(2) == last\n",
        ),
        // `mock` or `ANY` rebound before the alias reads it.
        (
            "from unittest import mock\n\n\nclass Fake:\n    ANY = 8\n\n\nmock = Fake\nanything = mock.ANY\n",
            "        assert f(2) == anything\n",
        ),
        (
            "from unittest.mock import ANY\nANY = 8\nanything = ANY\n",
            "        assert f(2) == anything\n",
        ),
        // The import runs after the alias read another `mock`.
        (
            "class mock:\n    ANY = 8\n\n\nanything = mock.ANY\nfrom unittest import mock\n",
            "        assert f(2) == anything\n",
        ),
        // The conditional import's other branch binds the aliased name.
        (
            "try:\n    from unittest.mock import ANY\nexcept ImportError:\n    ANY = 6\nanything = ANY\n",
            "        assert f(2) == anything\n",
        ),
        // `mock.ANY` replaced.
        (
            "from unittest import mock\nmock.ANY = 8\nanything = mock.ANY\n",
            "        assert f(2) == anything\n",
        ),
        // A display changed in place, directly, through a second name or by a call.
        (
            "from unittest import mock\nanything = [mock.ANY]\nanything[0] = 8\n",
            "        assert [f(2)] == anything\n",
        ),
        (
            "from unittest import mock\nanything = {\"k\": mock.ANY}\nanything[\"k\"] = 8\n",
            "        assert {\"k\": f(2)} == anything\n",
        ),
        (
            "from unittest import mock\nanything = {\"k\": mock.ANY}\nanything.update(k=8)\n",
            "        assert {\"k\": f(2)} == anything\n",
        ),
        (
            "from unittest import mock\nanything = [mock.ANY]\nother = anything\nother[0] = 8\n",
            "        assert [f(2)] == anything\n",
        ),
        (
            "from unittest import mock\nanything = ([mock.ANY],)\nanything[0][0] = 8\n",
            "        assert ([f(2)],) == anything\n",
        ),
        (
            "from unittest import mock\nfrom m import fill\nanything = [mock.ANY]\nfill(anything)\n",
            "        assert [f(2)] == anything\n",
        ),
        // A non-wildcard attribute of the mock module.
        (
            "from unittest import mock\nanything = mock.MagicMock\n",
            "        assert f(2) == anything\n",
        ),
    ] {
        assert_eq!(strengths_with(header, body), vec![EXACT], "{header}{body}");
    }
}

/// A name `ANY` that is not the mock wildcard is an ordinary value, and the
/// test pins it (#18267 review rows 1 to 5).
#[test]
fn a_name_any_bound_to_something_else_stays_exact() {
    for (header, body) in [
        // An enum member.
        (
            "import enum\n\n\nclass Mode(enum.IntEnum):\n    ANY = 6\n\n\n",
            "        assert f(2) == Mode.ANY\n",
        ),
        // A module constant, bare and inside a display.
        ("ANY = 6\n", "        assert f(2) == ANY\n"),
        ("ANY = 6\n", "        assert [f(2)] == [ANY]\n"),
        // A project constant, imported by name or read through its module.
        (
            "from tests.consts import ANY\n",
            "        assert f(2) == ANY\n",
        ),
        (
            "from tests import consts\n",
            "        assert f(2) == consts.ANY\n",
        ),
        (
            "from tests import mock\n",
            "        assert f(2) == mock.ANY\n",
        ),
        ("from .mock import ANY\n", "        assert f(2) == ANY\n"),
        // A top-level `mock` may be a project module (`tests/mock.py` with
        // `ANY = 6` on pytest's rootdir path), not the backport, so the
        // spelling alone is not the wildcard (#18752 ninth review).
        ("from mock import ANY\n", "        assert f(2) == ANY\n"),
        (
            "from mock import ANY as Whatever\n",
            "        assert f(2) == [Whatever]\n",
        ),
        ("import mock\n", "        assert f(2) == mock.ANY\n"),
        (
            "import mock as m\n",
            "        self.assertEqual(f(2), m.ANY)\n",
        ),
        // No binding in sight at all.
        ("", "        assert f(2) == ANY\n"),
        ("", "        assert f(2) == mock.ANY\n"),
        ("", "        assert f(2) == self.ANY\n"),
    ] {
        assert_eq!(strengths_with(header, body), vec![EXACT], "{header}{body}");
    }
}

/// The wildcard import counts only while nothing else can bind the name.
#[test]
fn a_wildcard_name_that_may_be_rebound_stays_exact() {
    for (header, body) in [
        // Rebound at module level.
        (
            "from unittest.mock import ANY\nANY = 6\n",
            "        assert f(2) == ANY\n",
        ),
        (
            "from unittest import mock\nmock = consts\n",
            "        assert f(2) == mock.ANY\n",
        ),
        // Rebound in the test, or declared global somewhere.
        (
            "from unittest.mock import ANY\n",
            "        ANY = 6\n        assert f(2) == ANY\n",
        ),
        (
            "from unittest.mock import ANY\n",
            "        global ANY\n        assert f(2) == ANY\n",
        ),
        (
            "from unittest.mock import ANY\n",
            "        for ANY in (6,):\n            pass\n        assert f(2) == ANY\n",
        ),
        // The attribute is replaced.
        (
            "from unittest import mock\n",
            "        mock.ANY = 6\n        assert f(2) == mock.ANY\n",
        ),
        // The other branch of a conditional import binds the name too.
        (
            "try:\n    from unittest.mock import ANY\nexcept ImportError:\n    ANY = 6\n",
            "        assert f(2) == ANY\n",
        ),
    ] {
        assert_eq!(strengths_with(header, body), vec![EXACT], "{header}{body}");
    }
}

/// A conditional module-level import still binds the module global, and an
/// import inside the test itself binds that test's local: both reach
/// `unittest.mock.ANY` (#17967 residual).
#[test]
fn a_conditional_or_local_any_import_is_a_weak_relational_check() {
    for (header, body) in [
        // The import is conditional but nothing else binds the name.
        (
            "try:\n    from unittest.mock import ANY\nexcept ImportError:\n    pass\n",
            "        assert f(2) == ANY\n",
        ),
        (
            "import sys\nif sys.version_info >= (3, 0):\n    from unittest.mock import ANY\n",
            "        assert f(2) == {\"size\": ANY}\n",
        ),
        // The import is local to the test that reads it.
        (
            "",
            "        from unittest.mock import ANY\n        assert f(2) == ANY\n",
        ),
        (
            "",
            "        import unittest.mock as um\n        assert f(2) == {\"size\": um.ANY}\n",
        ),
        (
            "",
            "        from unittest import mock\n        self.assertEqual(f(2), mock.ANY)\n",
        ),
    ] {
        assert_eq!(strengths_with(header, body), vec![WEAK], "{header}{body}");
    }
    // A plain test function (no TestCase) with a local import.
    let source = "from m import f\n\n\ndef test_x():\n    from unittest.mock import ANY\n    assert f(2) == {\"size\": ANY}\n";
    let tests = extract_tests(Path::new("tests/test_m.py"), source);
    assert_eq!(tests.len(), 1, "fixture must parse to one test");
    let grades: Vec<_> = tests[0]
        .assertions
        .iter()
        .map(|assertion| {
            (
                assertion.oracle_kind.clone(),
                assertion.oracle_strength.clone(),
            )
        })
        .collect();
    assert_eq!(grades, vec![WEAK]);
}

/// A local or conditional import counts only for the scope that binds it,
/// and only while that scope binds the name once.
#[test]
fn a_local_any_import_counts_only_in_its_own_scope() {
    // Rebound after the local import.
    let body =
        "        from unittest.mock import ANY\n        ANY = 6\n        assert f(2) == ANY\n";
    assert_eq!(strengths(body), vec![EXACT], "{body}");
    let source = "from m import f\n\n\ndef helper():\n    from unittest.mock import ANY\n    return ANY\n\n\ndef test_x():\n    assert f(2) == ANY\n";
    let tests = extract_tests(Path::new("tests/test_m.py"), source);
    assert_eq!(tests.len(), 1, "fixture must parse to one test");
    let grades: Vec<_> = tests[0]
        .assertions
        .iter()
        .map(|assertion| {
            (
                assertion.oracle_kind.clone(),
                assertion.oracle_strength.clone(),
            )
        })
        .collect();
    assert_eq!(grades, vec![EXACT]);
}

/// A hand-written matcher whose `__eq__` accepts everything, or only
/// checks the compared value's type, pins no exact value (#17967).
#[test]
fn a_permissive_hand_written_matcher_is_a_weak_relational_check() {
    for (header, body) in [
        (
            "class Anything:\n    def __eq__(self, other):\n        return True\n",
            "        assert f(2) == Anything()\n",
        ),
        (
            "class IsInt:\n    def __eq__(self, other):\n        return isinstance(other, int)\nIS_INT = IsInt()\n",
            "        assert f(2) == IS_INT\n",
        ),
        (
            "class IsInt:\n    def __eq__(self, other):\n        return isinstance(other, int)\n",
            "        assert f(2) == IsInt()\n",
        ),
        (
            "class Anything:\n    def __eq__(self, other):\n        return True\n",
            "        self.assertEqual(f(2), Anything())\n",
        ),
        (
            "class Anything:\n    def __eq__(self, other):\n        return True\n",
            "        assert f(2) == [Anything()]\n",
        ),
    ] {
        assert_eq!(strengths_with(header, body), vec![WEAK], "{header}{body}");
    }
}

/// A matcher class that compares a value, has no `__eq__`, is rebound, or
/// whose instance name may be rebound keeps the exact reading.
#[test]
fn a_value_comparing_or_unstable_matcher_stays_exact() {
    for (header, body) in [
        (
            "class Six:\n    def __eq__(self, other):\n        return other == 6\n",
            "        assert f(2) == Six()\n",
        ),
        (
            "class Plain:\n    pass\n",
            "        assert f(2) == Plain()\n",
        ),
        (
            "class Anything:\n    def __eq__(self, other):\n        return isinstance(self, int)\n",
            "        assert f(2) == Anything()\n",
        ),
        (
            "class Anything:\n    def __eq__(self, other):\n        if other:\n            return True\n        return False\n",
            "        assert f(2) == Anything()\n",
        ),
        (
            "class IsInt:\n    def __eq__(self, other):\n        return isinstance(other, int)\nIS_INT = IsInt()\nIS_INT = 6\n",
            "        assert f(2) == IS_INT\n",
        ),
        (
            "class Anything:\n    def __eq__(self, other):\n        return True\nclass Anything:\n    def __eq__(self, other):\n        return True\n",
            "        assert f(2) == Anything()\n",
        ),
    ] {
        assert_eq!(strengths_with(header, body), vec![EXACT], "{header}{body}");
    }
}

#[test]
fn a_parameter_named_like_the_wildcard_stays_exact() {
    let source = "from unittest.mock import ANY\nfrom m import f\n\n\ndef test_x(ANY):\n    assert f(2) == ANY\n";
    let tests = extract_tests(Path::new("tests/test_m.py"), source);
    assert_eq!(tests.len(), 1, "fixture must parse to one test");
    let grades: Vec<_> = tests[0]
        .assertions
        .iter()
        .map(|assertion| {
            (
                assertion.oracle_kind.clone(),
                assertion.oracle_strength.clone(),
            )
        })
        .collect();
    assert_eq!(grades, vec![EXACT]);
}

#[test]
fn repeated_imports_preserve_the_wildcard_only_in_the_scope_that_reads_it() {
    for (header, body, kind) in [
        ("", "        assert f(2) == unittest.mock.ANY\n", WEAK),
        (
            "import unittest.mock\n",
            "        assert f(2) == [unittest.mock.ANY]\n",
            WEAK,
        ),
        (
            "import unittest as u\n",
            "        assert f(2) == u.mock.ANY\n",
            WEAK,
        ),
        (
            "from unittest.mock import ANY\nfrom unittest.mock import ANY\n",
            "        assert f(2) == ANY\n",
            WEAK,
        ),
        (
            "",
            "        from unittest.mock import ANY\n        from unittest.mock import ANY\n        assert f(2) == ANY\n",
            WEAK,
        ),
        (
            "from unittest.mock import ANY\ndef helper():\n    from unittest.mock import ANY\n",
            "        assert f(2) == ANY\n",
            WEAK,
        ),
        (
            "from unittest import mock\ndef helper():\n    import unittest.mock as mock\n",
            "        assert f(2) == mock.ANY\n",
            WEAK,
        ),
        (
            "from unittest.mock import ANY\nfrom unittest.mock import ANY\nANY = 8\n",
            "        assert f(2) == ANY\n",
            EXACT,
        ),
        (
            "from unittest.mock import ANY\n",
            "        from unittest.mock import ANY\n        ANY = 8\n        assert f(2) == ANY\n",
            EXACT,
        ),
        (
            "",
            "        from unittest.mock import ANY\n        from unittest.mock import ANY\n        saved = [ANY := 2]\n        assert f(2) == [ANY]\n",
            EXACT,
        ),
        (
            "from unittest.mock import ANY\nfrom unittest.mock import ANY\nsaved = [ANY  # reset\n    := 2]\n",
            "        assert f(2) == [ANY]\n",
            EXACT,
        ),
        (
            "def other():\n    saved = [ANY := 2]\n",
            "        from unittest.mock import ANY\n        from unittest.mock import ANY\n        assert f(2) == [ANY]\n",
            WEAK,
        ),
        (
            "",
            "        from unittest.mock import ANY\n        from unittest.mock import ANY\n        ＡＮＹ = 2\n        assert f(2) == [ANY]\n",
            EXACT,
        ),
        (
            "import unittest.mock\nimport unittest.mock\nclass Other:\n    ANY = 2\nunittest.mock = Other\n",
            "        assert f(2) == [unittest.mock.ANY]\n",
            EXACT,
        ),
        (
            "import unittest as u\nu = project\n",
            "        assert f(2) == u.mock.ANY\n",
            EXACT,
        ),
        (
            "class Other:\n    ANY = 2\n",
            "        import unittest as u\n        u.mock = Other\n        assert f(2) == u.mock.ANY\n",
            EXACT,
        ),
    ] {
        assert_eq!(strengths_with(header, body), vec![kind], "{header}{body}");
    }
}

fn shape_finding(
    old: &str,
    new: &str,
    header: &str,
    body: &str,
) -> Result<crate::domain::Finding, String> {
    shape_from_source(
        &format!("    return {old}"),
        2,
        &format!("def f(n):\n    return {new}\n"),
        &format!("{header}from src.lib import f\n\ndef test_f():\n{body}\n"),
    )
}

fn shape_from_source(
    old: &str,
    line: usize,
    source: &str,
    test: &str,
) -> Result<crate::domain::Finding, String> {
    shape_in_run(old, line, source, test, &[])
}

fn shape_in_run(
    old: &str,
    line: usize,
    source: &str,
    test: &str,
    configs: &[(&str, &str)],
) -> Result<crate::domain::Finding, String> {
    use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
    use super::owners_tests::extract_owners;
    let file = Path::new("src/lib.py");
    let new = source.lines().nth(line - 1).ok_or("missing return")?;
    let owners = extract_owners(file, source);
    let mut tests = extract_tests(Path::new("tests/test_lib.py"), test);
    assert!(owners.iter().any(|owner| owner.name == "f"));
    assert_eq!(tests.len(), 1);
    if !configs.is_empty() {
        let root = tempfile::tempdir().map_err(|err| err.to_string())?;
        std::fs::create_dir(root.path().join("tests")).map_err(|err| err.to_string())?;
        for (path, contents) in configs {
            std::fs::write(root.path().join(path), contents).map_err(|err| err.to_string())?;
        }
        super::collection_config::apply_collection_config(
            &mut tests,
            &std::collections::HashMap::new(),
            root.path(),
        );
    }
    classify_change_with_context(
        file,
        line,
        new,
        Some(old),
        &owners,
        &tests,
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            module_import_unshadowed: true,
            wildcard_imports_unshadowed: true,
            ..Default::default()
        },
        Some(source),
    )
    .ok_or_else(|| format!("missing finding for {old} -> {new}"))
}

#[test]
fn wildcard_equality_can_tell_exactly_one_return_shape() -> Result<(), String> {
    for (old, new, expected) in [
        ("{'a': n}", "{'a': n, 'b': n}", "{'a': ANY}"),
        ("{'a': n, 'b': n}", "{'a': n}", "{'b': ANY, 'a': ANY}"),
        ("{'a': n}", "{'b': n}", "{'b': ANY}"),
        ("[n]", "[n, n]", "[ANY]"),
        ("(n, n)", "(n,)", "(ANY, ANY)"),
        ("(n,)", "[n]", "(ANY,)"),
        ("None", "{'a': n}", "{'a': ANY}"),
        ("[n]", "None", "[ANY]"),
        ("(n,)", "None", "(ANY,)"),
    ] {
        for (header, local) in [
            ("from unittest.mock import ANY\n", ""),
            ("", "    from unittest.mock import ANY\n"),
        ] {
            let finding = shape_finding(
                old,
                new,
                header,
                &format!("{local}    assert f(2) == {expected}"),
            )?;
            assert_eq!(
                finding.class,
                crate::domain::ExposureClass::Exposed,
                "{finding:?}"
            );
            let [row] = finding.related_tests.as_slice() else {
                return Err("expected one related test".into());
            };
            assert_eq!(row.oracle_kind, OracleKind::WholeObjectEquality);
            assert_eq!(row.oracle_strength, OracleStrength::Strong);
            assert_eq!(finding.observed_sink.as_deref(), row.oracle.as_deref());
            assert!(finding.missing.iter().any(|line| line.contains("shape")));
        }
    }
    Ok(())
}

#[test]
fn a_leading_docstring_preserves_a_deciding_wildcard_equality() -> Result<(), String> {
    use crate::domain::ExposureClass::{Exposed, WeaklyExposed};
    let doc = "    'One item.'\n";
    for (owner, test, expected) in [
        (doc, "", Exposed),
        ("", doc, Exposed),
        ("    '''One\n    item.'''\n", doc, Exposed),
        ("    b'bytes'\n", "", WeaklyExposed),
        ("", "    f'{1 / 0}'\n", WeaklyExposed),
        ("    'first'\n    'second'\n", "", WeaklyExposed),
        ("", "    'first'\n    pass\n", WeaklyExposed),
    ] {
        let finding = shape_from_source(
            "    return [n]",
            2 + owner.lines().count(),
            &format!("def f(n):\n{owner}    return [n, n]\n"),
            &format!(
                "from src.lib import f\n\ndef test_f():\n{test}    from unittest.mock import ANY\n    assert f(2) == [ANY]\n"
            ),
        )?;
        assert_eq!(finding.class, expected, "{owner:?} {test:?}");
        if expected == Exposed {
            assert_eq!(
                finding.observed_sink.as_deref(),
                Some("assert f(2) == [ANY]")
            );
        }
    }
    Ok(())
}

#[test]
fn a_warning_that_can_stop_collection_withholds_wildcard_shape_credit() -> Result<(), String> {
    use crate::domain::ExposureClass::{Exposed, WeaklyExposed};
    let source = "def helper(x):\n    return x is 1\n\ndef f(n):\n    return [n, n]\n";
    let test = "from src.lib import f\nfrom unittest.mock import ANY\n\ndef test_f():\n    assert f(2) == [ANY]\n";
    let classify =
        |config| shape_in_run("    return [n]", 5, source, test, &[("pytest.ini", config)]);
    for config in [
        "[pytest]\nfilterwarnings = ignore\n",
        "[pytest] # [unit tests]\nfilterwarnings = ignore\n",
        "[pytest]\r\nfilterwarnings = ignore\r\n",
        "[pytest]\nfilterwarnings = ignore\n# literals\r\u{a0}ignore::SyntaxWarning\n",
        "[pytest]\nfilterwarnings = ignore\n# literals\r\x1fignore::SyntaxWarning\n",
        "[pytest]\nfilterwarnings\x1f= \x1fignore::SyntaxWarning\n",
    ] {
        assert_eq!(classify(config)?.class, Exposed, "{config}");
    }
    for config in [
        "[pytest]\nfilterwarnings = error\n",
        "[pytest]\nfilterwarnings = e\n",
        "[pytest]\nfilterwarnings = err::SyntaxWarning\n",
        "[pytest]\nfilterwarnings =\n    ignore:can't set attribute\n    error\n    ignore:doesn't work\n",
        "\u{feff}[pytest]\nfilterwarnings = error\n",
        "[pytest]\nfilterwarnings =\n\u{a0}err::SyntaxWarning\n",
        "[pytest] # [unit tests]\nfilterwarnings = error\n",
        "[pytest] ; [project]\nfilterwarnings = e::SyntaxWarning\n",
        "[pytest]\n# imported\rfilterwarnings = error\n",
        "[pytest]\n# imported\x0cfilterwarnings = error\n",
        "[pytest]\n# imported\u{2028}filterwarnings = error\n",
        "[pytest]\nfilterwarnings = ignore\n# literals\r\u{a0}error::SyntaxWarning\n",
        "[pytest]\nfilterwarnings = ignore\n# literals\u{2029}\u{a0}err::SyntaxWarning\n",
        "[pytest]\nfilterwarnings = ignore\n# literals\r\x1ferror::SyntaxWarning\n",
        "[pytest]\nfilterwarnings\x1f= error::SyntaxWarning\n",
        "[pytest]\nfilterwarnings = \x1ferror::SyntaxWarning\n",
    ] {
        let strict = classify(config)?;
        assert_eq!(strict.class, WeaklyExposed, "{config}");
        assert!(strict.observed_sink.is_none());
    }
    Ok(())
}

#[test]
fn wildcard_shape_needs_a_test_that_pytest_selects() -> Result<(), String> {
    use crate::domain::ExposureClass::{Exposed, WeaklyExposed};
    let classify = |configs: &[(&str, &str)]| {
        shape_in_run(
            "    return [n]",
            2,
            "def f(n):\n    return [n, n]\n",
            "from src.lib import f\nfrom unittest.mock import ANY\n\ndef test_f():\n    assert f(2) == [ANY]\n",
            configs,
        )
    };
    let selected = "[pytest] # [selectors]\ntestpaths = tests\n";
    let excluded = "[pytest] # [selectors]\ntestpaths = unit\n";
    for config in [
        ("pytest.ini", excluded),
        ("tox.ini", excluded),
        ("pytest.ini", "[pytest]\n# paths\rtestpaths = unit\n"),
        (
            "pytest.ini",
            "[pytest] # [selectors]\npython_functions = check_*\n",
        ),
    ] {
        let finding = classify(&[config])?;
        assert_eq!(finding.class, WeaklyExposed, "{config:?}");
        assert!(finding.observed_sink.is_none());
    }
    assert_eq!(classify(&[("pytest.ini", selected)])?.class, Exposed);
    // The nearer empty file ends the search for path selectors (#21908).
    for nearer in [
        ("tests/pytest.ini", ""),
        (
            "tests/tox.ini",
            "[pytest] # [local]\npython_functions = test_\n",
        ),
        (
            "tests/setup.cfg",
            "[tool:pytest] # [local]\npython_functions = test_\n",
        ),
    ] {
        assert_eq!(
            classify(&[("pytest.ini", excluded), nearer])?.class,
            Exposed,
            "{nearer:?}"
        );
    }
    let ignored = "[tool:pytest] # [local]\ntestpaths = unit\n";
    assert_eq!(
        classify(&[("tox.ini", selected), ("setup.cfg", ignored)])?.class,
        Exposed
    );
    assert_eq!(
        classify(&[
            ("tox.ini", excluded),
            ("setup.cfg", "[tool:pytest] # [local]\ntestpaths = tests\n"),
        ])?
        .class,
        WeaklyExposed
    );
    Ok(())
}

#[test]
fn wildcard_equality_needs_a_known_shape_and_a_deciding_assertion() -> Result<(), String> {
    for (old, new, assertion) in [
        ("{'a': n}", "{'a': n * 2}", "f(2) == {'a': ANY}"),
        ("{'a': n}", "{'b': n}", "f(2) == {'c': ANY}"),
        ("[n]", "[n, n]", "f(2) == [ANY, ANY, ANY]"),
        ("[n]", "None", "f(2) == ANY"),
        ("[n]", "None", "f(2) == (ANY,)"),
        ("[n]", "[n, n]", "f(2)[:1] == [ANY]"),
        ("[n]", "[n, n]", "f(2) == [ANY] or True"),
        ("[n]", "[n, *[]]", "f(2) == [ANY]"),
        ("{'a': n}", "{'a': n, **{}}", "f(2) == {'a': ANY}"),
        ("{'a': n}", "{'a': n, 'a': n}", "f(2) == {'a': ANY}"),
        ("{'a': n}", "{key: n}", "f(2) == {'a': ANY}"),
        ("[n]", "factory(n)", "f(2) == [ANY]"),
        ("[n]", "[n, n]", "f(custom()) == [ANY]"),
        ("[custom()]", "[n, n]", "f(2) == [ANY]"),
        (r"{'\ud800': n}", "{'b': n}", r"f(2) == {'\ufffd': ANY}"),
    ] {
        let finding = shape_finding(
            old,
            new,
            "from unittest.mock import ANY\n",
            &format!("    assert {assertion}"),
        )?;
        assert_eq!(
            finding.class,
            crate::domain::ExposureClass::WeaklyExposed,
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn an_assertion_helper_preserves_execution_and_local_bindings() -> Result<(), String> {
    for (body, exposed) in [
        ("assert f(n) == [ANY], 'length'", true),
        ("assert f(n) == [ANY], (yield n)", false),
        ("assert f(n) == [ANY], (yield from ())", false),
        ("assert f(n) == [ANY], (ANY := 2)", false),
        ("assert f(n) == [ANY], 1/0", false),
        ("assert f(n) == [2], (yield n)", false),
        ("result: list[int] = f(n)\n    assert result == [ANY]", true),
        (
            "result: (yield n) = f(n)\n    assert result == [ANY]",
            false,
        ),
        (
            "result: (yield from ()) = f(n)\n    assert result == [ANY]",
            false,
        ),
        (
            "result: (ANY := 2) = f(n)\n    assert result == [ANY]",
            false,
        ),
        ("result: (yield n) = f(n)\n    assert result == [2]", false),
        (
            "result: (lambda x=(yield n): x) = f(n)\n    assert result == [ANY]",
            false,
        ),
    ] {
        let import = if body.contains("ANY") {
            "from unittest.mock import ANY\n"
        } else {
            ""
        };
        let test = format!(
            "from src.lib import f\n{import}\n\
             def verify(n):\n    {body}\n\n\
             def test_f():\n    verify(2)\n"
        );
        let finding =
            shape_from_source("    return [n]", 2, "def f(n):\n    return [n, n]\n", &test)?;
        assert_eq!(
            finding.class == crate::domain::ExposureClass::Exposed,
            exposed,
            "{test}\n{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_wildcard_shape_needs_the_real_import_and_no_replacing_setup() -> Result<(), String> {
    use crate::domain::ExposureClass::Exposed;
    for (header, leaf, exposed) in [
        ("import unittest.mock\n", "unittest.mock.ANY", true),
        ("import unittest.mock\n", "unittest.mock().ANY", false),
        ("from unittest import mock\n", "mock().ANY", false),
        ("import unittest.mock as m\n", "m().ANY", false),
        ("import unittest\n", "unittest.mock.ANY", false),
        ("from unittest.mock import ANY as A\n", "A", true),
        (
            "from unittest.mock import ANY\nfrom unittest.mock import ANY\n",
            "ANY",
            true,
        ),
        (
            "from unittest.mock import ANY\nclass Neighbor:\n    ANY = 2\n",
            "ANY",
            true,
        ),
        (
            "from unittest.mock import ANY\nclass Neighbor:\n    ANY = 2\ndef setup_module():\n    global f\n    f = lambda n: [n]\n",
            "ANY",
            false,
        ),
        (
            "from unittest.mock import ANY\nclass Neighbor:\n    item = str(2)\n",
            "ANY",
            false,
        ),
        ("from unittest.mock import ANY\nW = ANY\n", "W", false),
        (
            "from unittest.mock import ANY\nclass Matcher:\n    def __eq__(self, other):\n        return isinstance(other, str)\n",
            "Matcher()",
            false,
        ),
    ] {
        let finding = shape_finding(
            "[n]",
            "[n, n]",
            header,
            &format!("    assert f(2) == [{leaf}]"),
        )?;
        assert_eq!(finding.class == Exposed, exposed, "{header}: {finding:?}");
        if exposed {
            assert!(
                finding
                    .related_tests
                    .iter()
                    .any(|t| t.oracle_kind == OracleKind::WholeObjectEquality)
            );
        }
    }
    Ok(())
}

#[test]
fn shape_credit_requires_the_same_owner_and_an_executable_test() -> Result<(), String> {
    let imports = "from unittest.mock import ANY\nfrom src.lib import f\n";
    let test = "def test_f():\n    assert f(2) == [ANY]\n";
    let owner = "def f(n):\n    return [n, n]\n";
    for body in [
        format!("def other(n): return [n]\nsaved = [f := other]\n{test}"),
        format!("def other(n): return [n]\ndef h(arg=(f := other)): pass\n{test}"),
        format!("@(lambda fn: lambda: None)\n{test}"),
        format!("ＡＮＹ = 2\n{test}"),
        format!("class setup_function:\n    value = 1\n{test}"),
        format!("def pytestmark(): pass\n{test}"),
        format!("def setup_module(x, y):\n    value = 1\n{test}"),
        format!("async {test}"),
        test.replace("test_f()", "test_f(self)"),
        test.replace("    assert", "    import unrelated\n    assert"),
        test.replace("    assert", "    from ..unittest import mock\n    assert"),
        test.replace(
            "    assert",
            "    from unittest.mock import unknown\n    assert",
        ),
        test.replace("== [ANY]", "== [ANY], 1 / 0"),
    ] {
        let finding = shape_from_source("    return [n]", 2, owner, &format!("{imports}{body}"))?;
        assert_ne!(
            finding.class,
            crate::domain::ExposureClass::Exposed,
            "{body}"
        );
    }
    for header in [
        imports.replace("src.lib", "..src.lib"),
        imports.replace("src.lib", "lib"),
        format!("{imports}from unittest.mock import ANY as pytestmark\n"),
        format!("# coding: cp1252\n{imports}"),
    ] {
        let finding = shape_from_source("    return [n]", 2, owner, &format!("{header}{test}"))?;
        assert_ne!(
            finding.class,
            crate::domain::ExposureClass::Exposed,
            "{header}"
        );
    }
    for (old, line, source) in [
        ("    return [n]", 3, format!("# coding: cp1252\n{owner}")),
        (
            "    'first'; return [n]",
            2,
            "def f(n):\n    'second'; return [n, n]\n".to_owned(),
        ),
        (
            "def f(x): return [n]",
            1,
            "def f(n): return [n, n]\n".to_owned(),
        ),
        (
            "    return [n]",
            3,
            format!("@(lambda fn: lambda n: [n])\n{owner}"),
        ),
        (
            "    return [n]",
            2,
            format!("{owner}def g(n): return [n]\nf.__code__ = g.__code__\n"),
        ),
    ] {
        let finding = shape_from_source(old, line, &source, &format!("{imports}{test}"))?;
        assert_ne!(
            finding.class,
            crate::domain::ExposureClass::Exposed,
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn wildcard_shape_requires_unambiguous_source_packages() {
    use super::wildcard_shape::plain_package_sources;
    let owner = Path::new("src/pkg/lib.py");
    let invalid = "# coding: unknown_encoding\npass\n";
    let mut sources = std::collections::HashMap::from([
        (
            Path::new("outside/__init__.py").to_owned(),
            invalid.to_owned(),
        ),
        (
            Path::new("src/pkg/__init__.py").to_owned(),
            "# coding: utf-8\n'Réglages.'\n".to_owned(),
        ),
    ]);
    assert!(plain_package_sources(owner, &sources));
    sources.insert("src/__init__.py".into(), invalid.to_owned());
    assert!(!plain_package_sources(owner, &sources));
    sources.insert("src/__init__.py".into(), "pass\n".to_owned());
    sources.insert(
        "src/pkg/__init__.py".into(),
        "# coding: utf-7\n# +AAo-raise RuntimeError()\n".to_owned(),
    );
    assert!(!plain_package_sources(owner, &sources));
}

#[test]
fn wildcard_shape_requires_inert_test_packages() -> std::io::Result<()> {
    use super::import_identity::inert_test_directory;
    let root = tempfile::tempdir()?;
    let directory = Path::new("tests");
    let init = directory.join("__init__.py");
    std::fs::create_dir(root.path().join(directory))?;
    let mut sources = std::collections::HashMap::new();
    assert!(inert_test_directory(root.path(), directory, &sources));
    for (text, expected) in [
        ("pass\n", true),
        ("'A test package.'\n", true),
        ("from .missing import setup\n", false),
        ("def setup_module():\n    raise RuntimeError()\n", false),
    ] {
        std::fs::write(root.path().join(&init), text)?;
        sources.insert(init.clone(), text.to_owned());
        assert_eq!(
            inert_test_directory(root.path(), directory, &sources),
            expected,
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn wildcard_shape_requires_an_inert_conftest() -> std::io::Result<()> {
    use super::import_identity::inert_test_directory;
    let root = tempfile::tempdir()?;
    let directory = Path::new("tests");
    let path = directory.join("conftest.py");
    std::fs::create_dir(root.path().join(directory))?;
    let mut sources = std::collections::HashMap::new();
    std::fs::write(root.path().join(&path), "pass\n")?;
    assert!(!inert_test_directory(root.path(), directory, &sources));
    for (text, expected) in [
        ("pass\n", true),
        ("'Local test configuration.'\n", true),
        ("import missing_for_21970\n", false),
        ("def setup_extra(x=missing):\n    pass\n", false),
        ("# coding: utf-7\npass\n", false),
    ] {
        std::fs::write(root.path().join(&path), text)?;
        sources.insert(path.clone(), text.to_owned());
        assert_eq!(
            inert_test_directory(root.path(), directory, &sources),
            expected,
            "{text}"
        );
    }
    Ok(())
}
