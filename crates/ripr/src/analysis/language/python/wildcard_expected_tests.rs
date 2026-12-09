//! #17967: an expected side made only of `ANY` pins no value.

use super::owners_tests::extract_tests;
use crate::domain::{OracleKind, OracleStrength};
use std::path::Path;

fn strengths(body: &str) -> Vec<(OracleKind, OracleStrength)> {
    let source = format!(
        "import unittest\nfrom unittest import mock\nfrom unittest.mock import ANY\nfrom m import f\n\n\nclass T(unittest.TestCase):\n    def test_x(self):\n{body}"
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
