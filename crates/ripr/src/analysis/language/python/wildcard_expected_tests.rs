//! #17967: an expected side made only of `ANY` pins no value.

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
