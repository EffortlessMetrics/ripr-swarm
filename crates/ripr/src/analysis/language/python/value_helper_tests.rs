#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for same-file value helpers that return the owner call (#15350): the
//! test is related reach-only (`helper_owner_call`), so the change no longer
//! reads `no_static_path`, and it never earns a graded oracle or `exposed`.
//! The row shows its assertion ungraded (#17855). A helper that only hands the
//! call back is written out instead (#23136), so the helpers here compute
//! something from it, such as `total(n) + 0`.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const CORE_PY: &str = "def total(n):\n    return n + 10\n";
const CORE: &str = "src/pkg/core.py";
const TESTS: &str = "tests/test_core.py";

fn finding_for(tests_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new(CORE), CORE_PY);
    let tests = extract_tests(Path::new(TESTS), tests_source);
    classify_change(Path::new(CORE), 2, "    return n + 10", &owners, &tests)
        .ok_or_else(|| "expected a finding for the changed owner line".to_string())
}

/// Every reach-only row shows its test's assertion but never grades it
/// (#17855).
fn assert_shown_not_graded(finding: &Finding) {
    for row in &finding.related_tests {
        assert!(row.oracle.is_some(), "{row:?}");
        assert_eq!(row.oracle_strength, OracleStrength::Unknown, "{row:?}");
        assert_eq!(
            row.miss,
            Some(crate::domain::RelatedTestMiss::ObservationUnconfirmed),
            "{row:?}"
        );
    }
}

#[test]
fn given_a_helper_returning_the_owner_call_then_the_test_is_related_reach_only()
-> Result<(), String> {
    for tests in [
        // Module-level import.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert run(1) == 11\n",
        // The import inside the helper (iniconfig's `parse`), a docstring and
        // a straight-line local first.
        "def run(n):\n    \"\"\"Run it.\"\"\"\n    from pkg.core import total\n\n    value = n\n    return total(value)\n\n\ndef test_total():\n    assert run(1) == 11\n",
    ] {
        let finding = finding_for(tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
        assert_eq!(finding.related_tests.len(), 1, "{tests}");
        let row = &finding.related_tests[0];
        assert_eq!(row.name, "test_total");
        assert_eq!(
            row.oracle.as_deref(),
            Some("assert run(1) == 11"),
            "a reach-only row shows its assertion"
        );
        assert_shown_not_graded(&finding);
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line == "related_test_relation: helper_owner_call (test_total)"),
            "{:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn given_a_helper_shape_that_is_not_established_then_the_test_stays_unrelated() -> Result<(), String>
{
    for tests in [
        // Decorated.
        "import functools\nfrom pkg.core import total\n\n\n@functools.cache\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    assert run(1) == 11\n",
        // Branches before the return.
        "from pkg.core import total\n\n\ndef run(n):\n    if n > 0:\n        return total(n)\n    return 0\n\n\ndef test_total():\n    assert run(1) == 11\n",
        // Async.
        "from pkg.core import total\n\n\nasync def run(n):\n    return total(n)\n\n\ndef test_total():\n    assert run(1) == 11\n",
        // Defined twice: which one runs is not settled here.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef run(n):\n    return n\n\n\ndef test_total():\n    assert run(1) == 11\n",
        // The test binds the helper's name itself.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    run = lambda n: n\n    assert run(1) == 11\n",
        // A fixture of the helper's name shadows it.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total(run):\n    assert run(1) == 11\n",
        // The helper does not call the owner.
        "from pkg.core import total\n\n\ndef run(n):\n    return n + 11\n\n\ndef test_total():\n    assert run(1) == 12\n",
        // The test never calls the helper.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    assert 11 == 11\n",
        // A generator helper.
        "from pkg.core import total\n\n\ndef run(n):\n    x = yield n\n    return total(x)\n\n\ndef test_total():\n    assert run(1) == 11\n",
        // A `yield` inside the returned expression.
        "from pkg.core import total\n\n\ndef run(n):\n    return (yield) or total(n)\n\n\ndef test_total():\n    assert run(1) == 11\n",
        // A lambda nested in a dict never runs the owner.
        "from pkg.core import total\n\n\ndef run(n):\n    return {\"f\": lambda: total(n)}\n\n\ndef test_total():\n    assert run(1)\n",
        // A walrus in the body.
        "from pkg.core import total\n\n\ndef run(n):\n    return (f := total)(n)\n\n\ndef test_total():\n    assert run(1) == 11\n",
        // A parameter named like the owner is what the helper calls.
        "from pkg.core import total\n\n\ndef run(total, n):\n    return total(n)\n\n\ndef test_total():\n    assert run(len, 1) == 11\n",
        // A local named like the owner.
        "from pkg.core import total\n\n\ndef run(n):\n    total = abs\n    return total(n)\n\n\ndef test_total():\n    assert run(1) == 1\n",
        // A parameter shadowing the alias the owner is imported as.
        "from pkg.core import total as t\n\n\ndef run(t, n):\n    return t(n)\n\n\ndef test_total():\n    assert run(abs, 1) == 1\n",
        // Called through an attribute, not the module-level helper.
        "from pkg.core import total\nimport helpers\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    assert helpers.run(1) == 11\n",
        // A longer name that ends in the helper's name.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    assert rerun(1) == 11\n",
        // Only spelled in a string.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    assert \"run(1)\" == \"run(1)\"\n",
    ] {
        let finding = finding_for(tests)?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{tests}");
        assert!(finding.related_tests.is_empty(), "{tests}");
    }
    Ok(())
}

#[test]
fn given_a_direct_owner_call_beside_the_helper_then_the_direct_relation_wins() -> Result<(), String>
{
    let tests = "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    assert total(1) == 11\n    assert run(1) == 11\n";
    let finding = finding_for(tests)?;

    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn given_a_helper_local_import_of_a_rival_owner_then_the_module_import_does_not_mask_it()
-> Result<(), String> {
    let rival = "def total(n):\n    return n\n";
    let mut owners: Vec<PythonOwner> = extract_owners(Path::new(CORE), CORE_PY)
        .into_iter()
        .chain(extract_owners(Path::new("src/pkg/other.py"), rival))
        .filter(|owner| owner.name == "total")
        .collect();
    super::related_tests::apply_rival_definition_modules(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.file == Path::new(CORE))
        .ok_or_else(|| "expected the core owner".to_string())?;
    let relation = |source: &str| {
        super::related_tests::related_test_candidates(
            owner,
            &extract_tests(Path::new(TESTS), source),
        )
        .first()
        .map(|candidate| candidate.relation)
    };

    // Control: the helper uses the module's import of the owner.
    assert_eq!(
        relation(
            "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_x():\n    assert run(1) == 11\n"
        ),
        Some(PythonRelationKind::HelperOwnerCall)
    );
    // The helper's own import of the rival shadows the module's import.
    assert_eq!(
        relation(
            "from pkg.core import total\n\n\ndef run(n):\n    from pkg.other import total\n    return total(n) + 0\n\n\ndef test_x():\n    assert run(1) == 11\n"
        ),
        None
    );
    // The inverse: the module binds the rival, the helper imports the owner.
    assert_eq!(
        relation(
            "from pkg.other import total\n\n\ndef run(n):\n    from pkg.core import total\n    return total(n) + 0\n\n\ndef test_x():\n    assert run(1) == 11\n"
        ),
        Some(PythonRelationKind::HelperOwnerCall)
    );
    // A test-local import never reaches the helper, which resolves `t` in
    // its own module: here the rival.
    assert_eq!(
        relation(
            "from pkg.other import total as t\n\n\ndef run(n):\n    return t(n) + 0\n\n\ndef test_x():\n    from pkg.core import total as t\n    assert run(1) == 11\n"
        ),
        None
    );
    // And here the owner, whatever the test binds `t` to.
    assert_eq!(
        relation(
            "from pkg.core import total as t\n\n\ndef run(n):\n    return t(n) + 0\n\n\ndef test_x():\n    from pkg.other import total as t\n    assert run(1) == 11\n"
        ),
        Some(PythonRelationKind::HelperOwnerCall)
    );
    Ok(())
}

#[test]
fn given_a_helper_parameter_shadowing_the_module_alias_then_the_test_stays_unrelated()
-> Result<(), String> {
    // Control: the module alias reaches the owner.
    let related = finding_for(
        "import pkg.core as core\n\n\ndef run(n):\n    return core.total(n) + 0\n\n\ndef test_total():\n    assert run(1) == 11\n",
    )?;
    assert_eq!(
        related.class,
        ExposureClass::WeaklyExposed,
        "{:?}",
        related.evidence
    );
    // The parameter `core` is whatever the test passes, not the module.
    let shadowed = finding_for(
        "import pkg.core as core\n\n\ndef run(core, n):\n    return core.total(n) + 0\n\n\ndef test_total():\n    assert run(object(), 1) == 11\n",
    )?;
    assert_eq!(
        shadowed.class,
        ExposureClass::NoStaticPath,
        "{:?}",
        shadowed.evidence
    );
    Ok(())
}

#[test]
fn given_a_helper_parameter_named_like_a_longer_import_then_the_test_is_still_related()
-> Result<(), String> {
    // `n` is the alias of `subtotal`, not of `total`, so the parameter does
    // not rebind the owner.
    let finding = finding_for(
        "from pkg.core import total\nfrom pkg.other import subtotal as n\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert run(1) == 11\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.related_tests.len(), 1);
    Ok(())
}

#[test]
fn given_a_value_helper_test_beside_a_same_module_caller_test_then_both_rows_stay()
-> Result<(), String> {
    let core_py = "def total(n):\n    return n + 10\n\n\ndef wrapper(n):\n    return total(n)\n";
    let owners = extract_owners(Path::new(CORE), core_py);
    let mut tests = extract_tests(
        Path::new("tests/test_wrapper.py"),
        "from pkg.core import wrapper\n\n\ndef test_wrapper():\n    assert wrapper(1) == 11\n",
    );
    tests.extend(extract_tests(
        Path::new(TESTS),
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert run(1) == 11\n",
    ));
    let finding = classify_change(Path::new(CORE), 2, "    return n + 10", &owners, &tests)
        .ok_or_else(|| "expected a finding for the changed owner line".to_string())?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    let mut names: Vec<&str> = finding
        .related_tests
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["test_total", "test_wrapper"],
        "{:?}",
        finding.evidence
    );
    assert_shown_not_graded(&finding);
    Ok(())
}

#[test]
fn given_a_value_helper_test_beside_a_cross_module_caller_test_then_no_gap_is_claimed()
-> Result<(), String> {
    let mut owners = extract_owners(Path::new(CORE), CORE_PY);
    owners.extend(extract_owners(
        Path::new("src/pkg/api.py"),
        "from pkg.core import total\n\n\ndef api(n):\n    return total(n)\n",
    ));
    let mut tests = extract_tests(
        Path::new("tests/test_api.py"),
        "from pkg.api import api\n\n\ndef test_api():\n    assert api(1) == 11\n",
    );
    tests.extend(extract_tests(
        Path::new(TESTS),
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert run(1) == 11\n",
    ));
    let finding = classify_change(Path::new(CORE), 2, "    return n + 10", &owners, &tests)
        .ok_or_else(|| "expected a finding for the changed owner line".to_string())?;
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.evidence
    );
    let mut names: Vec<&str> = finding
        .related_tests
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["test_api", "test_total"], "{:?}", finding.evidence);
    assert_shown_not_graded(&finding);
    Ok(())
}

const CLASS_HEAD: &str = "import unittest\n\nfrom pkg.core import total\n\n\n";

fn class_tests(body: &str) -> String {
    format!("{CLASS_HEAD}{body}")
}

#[test]
fn given_a_helper_method_of_the_test_class_returning_the_owner_call_then_the_test_is_related_reach_only()
-> Result<(), String> {
    for body in [
        // python-slugify's `get_params_from_cli` shape (#18924).
        "class TestTotal(unittest.TestCase):\n    def run_total(self, *argv):\n        value = list(argv)[0]\n        return total(value)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        // A plain pytest class, the result bound first.
        "class TestTotal:\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        result = self.run_total(1)\n        assert result == 11\n",
    ] {
        let tests = class_tests(body);
        let finding = finding_for(&tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
        assert_eq!(finding.related_tests.len(), 1, "{tests}");
        let row = &finding.related_tests[0];
        assert_eq!(row.name, "test_total");
        assert!(row.oracle.is_some(), "a reach-only row shows its assertion");
        assert_shown_not_graded(&finding);
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line == "related_test_relation: helper_owner_call (test_total)"),
            "{:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn given_a_helper_method_that_is_not_established_then_the_test_stays_unrelated()
-> Result<(), String> {
    for body in [
        // Decorated: a staticmethod, a classmethod or any wrapper.
        "class TestTotal(unittest.TestCase):\n    @staticmethod\n    def run_total(n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        // Branches before the return.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        if n > 0:\n            return total(n)\n        return 0\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        // Defined twice in the class body.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def run_total(self, n):\n        return n\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        // A class attribute of the same name rebinds it.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    run_total = None\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        // An instance attribute written in a setup hook shadows the method.
        "class TestTotal(unittest.TestCase):\n    def setUp(self):\n        self.run_total = abs\n\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 1)\n",
        // Written through the class from module level.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 1)\n\n\nTestTotal.run_total = lambda self, n: n\n",
        // Named as a setattr or patch target.
        "class TestTotal(unittest.TestCase):\n    def setUp(self):\n        setattr(self, \"run_total\", abs)\n\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 1)\n",
        "from unittest import mock\n\n\nclass TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    @mock.patch(\"tests.test_core.TestTotal.run_total\")\n    def test_total(self, fake):\n        self.assertEqual(self.run_total(1), 1)\n",
        // The test is defined in another class (a subclass may override).
        "class Base(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n\nclass TestTotal(Base):\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        // A class decorator or a metaclass may rewrite the class.
        "@decorate\nclass TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        "class TestTotal(unittest.TestCase, metaclass=Meta):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        // The class name is bound twice in the module.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n\n\nclass TestTotal(unittest.TestCase):\n    def test_other(self):\n        self.assertTrue(True)\n",
        // The receiver is not `self`, or the helper rebinds `self`.
        "class TestTotal(unittest.TestCase):\n    def run_total(this, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        self = other\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        // The test rebinds `self`.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self = other\n        self.assertEqual(self.run_total(1), 11)\n",
        // Called on another receiver, or only spelled in a string or comment.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(other.self.run_total(1), 11)\n",
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        # self.run_total(1)\n        self.assertEqual(\"self.run_total(1)\", \"x\")\n",
        // A parameter named like the owner is what the helper calls.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, total, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(abs, 1), 1)\n",
        // The helper does not call the owner.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return n + 10\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        // A generator or walrus body.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        x = yield n\n        return total(x)\n\n    def test_total(self):\n        self.assertTrue(self.run_total(1))\n",
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return (f := total)(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        // Other attribute-write spellings: augmented, annotated, tuple
        // target, a single-quoted name and a keyword that names it.
        "class TestTotal(unittest.TestCase):\n    def setUp(self):\n        self.run_total += 1\n\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
        "class TestTotal(unittest.TestCase):\n    def setUp(self):\n        self.run_total: object = abs\n\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 1)\n",
        "class TestTotal(unittest.TestCase):\n    def setUp(self):\n        self.run_total, self.other = abs, abs\n\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 1)\n",
        "class TestTotal(unittest.TestCase):\n    def setUp(self):\n        setattr(self, 'run_total', abs)\n\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 1)\n",
        "from unittest import mock\n\n\nclass TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        with mock.patch.multiple(TestTotal, run_total=abs):\n            self.assertEqual(self.run_total(1), 1)\n",
        // Another class lists the class as a base and may override the helper.
        "class Mixin:\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        assert self.run_total(1) == 11\n\n\nclass TestTotal(Mixin, unittest.TestCase):\n    def run_total(self, n):\n        return n\n",
        // The test rebinds `self` through a tuple target, a loop target or a
        // nested scope's parameter.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self, n = other, 1\n        self.assertEqual(self.run_total(n), 11)\n",
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        for self in others:\n            self.assertEqual(self.run_total(1), 11)\n",
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        check = lambda self: self.run_total(1)\n        assert check(other) == 11\n",
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        def inner(self):\n            return self.run_total(1)\n        assert inner(other) == 11\n",
        // A lambda defers the call.
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return lambda: total(n)\n\n    def test_total(self):\n        self.assertTrue(self.run_total(1))\n",
    ] {
        let tests = class_tests(body);
        let finding = finding_for(&tests)?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{tests}");
        assert!(finding.related_tests.is_empty(), "{tests}");
    }
    Ok(())
}

#[test]
fn given_a_module_test_calling_a_same_named_method_helper_then_only_the_class_test_relates()
-> Result<(), String> {
    let tests = class_tests(
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n\n\ndef test_free(self):\n    assert self.run_total(1) == 11\n",
    );
    let finding = finding_for(&tests)?;
    let names: Vec<&str> = finding
        .related_tests
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    assert_eq!(names, ["test_total"], "{:?}", finding.evidence);
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn given_a_helper_method_calling_a_method_on_self_then_a_method_owner_of_that_name_is_not_related()
-> Result<(), String> {
    let core = "class Calc:\n    def compute(self, n):\n        return n + 10\n";
    let owners = extract_owners(Path::new(CORE), core);
    let finding_with = |tests: &str| {
        classify_change(
            Path::new(CORE),
            3,
            "        return n + 10",
            &owners,
            &extract_tests(Path::new(TESTS), tests),
        )
        .ok_or_else(|| "expected a finding for the changed method line".to_string())
    };
    // The test class's own `compute`, called on `self` inside the helper.
    let own = "import unittest\n\nfrom pkg.core import Calc\n\n\nclass TestCalc(unittest.TestCase):\n    def compute(self, n):\n        return n\n\n    def run_it(self):\n        return self.compute(1)\n\n    def test_it(self):\n        self.assertEqual(self.run_it(), 1)\n";
    let finding = finding_with(own)?;
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("helper_owner_call")),
        "{:?}",
        finding.evidence
    );
    // Control: the helper calls the owner on an instance it builds.
    let built = "import unittest\n\nfrom pkg.core import Calc\n\n\nclass TestCalc(unittest.TestCase):\n    def run_it(self):\n        return Calc().compute(1)\n\n    def test_it(self):\n        self.assertEqual(self.run_it(), 11)\n";
    let finding = finding_with(built)?;
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == "related_test_relation: helper_owner_call (test_it)"),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn given_reads_and_comparisons_of_the_helper_attribute_then_the_helper_still_relates()
-> Result<(), String> {
    // `==` is a comparison, not a write; a keyword-free mention is a read.
    let tests = class_tests(
        "class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        assert self.run_total == self.run_total\n        self.assertEqual(self.run_total(1), 11)\n        self.assertEqual(max(self.run_total(1), 0), 11)\n",
    );
    let finding = finding_for(&tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
    assert_eq!(finding.related_tests.len(), 1, "{tests}");
    Ok(())
}

#[test]
fn given_a_deferred_helper_call_or_an_unconsumed_generator_then_the_test_stays_unrelated()
-> Result<(), String> {
    for tests in [
        // The test only builds a callback around the module helper (#19530).
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    callback = lambda: run(1)\n    assert callback is not None\n".to_string(),
        // The module helper returns a generator nothing here consumes.
        "from pkg.core import total\n\n\ndef run(values):\n    return (total(n) for n in values)\n\n\ndef test_total():\n    assert run([1]) is not None\n".to_string(),
        // The same generator bound to a local first.
        "from pkg.core import total\n\n\ndef run(values):\n    rows = (total(n) for n in values)\n    return rows\n\n\ndef test_total():\n    assert run([1]) is not None\n".to_string(),
        // A lazy builtin around the generator consumes nothing.
        "from pkg.core import total\n\n\ndef run(values):\n    return iter(total(n) for n in values)\n\n\ndef test_total():\n    assert run([1]) is not None\n".to_string(),
        // The callback is one argument among others.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total(queue):\n    queue.submit(1, lambda: run(1))\n    assert queue is not None\n".to_string(),
        // A lambda body on a continuation line.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    callback = (lambda:\n        run(1))\n    assert callback is not None\n".to_string(),
        // `map` is lazy: nothing here consumes it.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    pending = map(lambda n: run(n), [1])\n    assert pending is not None\n".to_string(),
        // An invoking call earlier on the line is not the lambda's callee.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    sorted([1]); callback = lambda: run(1)\n    assert callback is not None\n".to_string(),
        // A doubly grouped generator is still returned unconsumed.
        "from pkg.core import total\n\n\ndef run(values):\n    return ((total(n) for n in values))\n\n\ndef test_total():\n    assert run([1]) is not None\n".to_string(),
        // The class helper, called only inside a callback.
        class_tests("class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        callback = lambda: self.run_total(1)\n        self.assertIsNotNone(callback)\n"),
        // The class helper behind a lazy wrapper nothing consumes.
        class_tests("class TestTotal(unittest.TestCase):\n    def run_total(self, values):\n        return iter(total(n) for n in values)\n\n    def test_total(self):\n        self.assertIsNotNone(self.run_total([1]))\n"),
        // The class helper returns an unconsumed generator.
        class_tests("class TestTotal(unittest.TestCase):\n    def run_total(self, values):\n        return (total(n) for n in values)\n\n    def test_total(self):\n        self.assertIsNotNone(self.run_total([1]))\n"),
    ] {
        let finding = finding_for(&tests)?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{tests}");
        assert!(finding.related_tests.is_empty(), "{tests}");
    }
    Ok(())
}

#[test]
fn given_an_eager_comprehension_or_a_lambda_on_another_line_then_the_helper_still_relates()
-> Result<(), String> {
    for tests in [
        // A generator handed straight to a call is consumed by it.
        "from pkg.core import total\n\n\ndef run(values):\n    return sum(total(n) for n in values)\n\n\ndef test_total():\n    assert run([1]) == 11\n".to_string(),
        // A list comprehension runs its element eagerly.
        "from pkg.core import total\n\n\ndef run(values):\n    return [total(n) for n in values]\n\n\ndef test_total():\n    assert run([1]) == [11]\n".to_string(),
        // A lambda on another line does not defer the call.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    key = lambda n: n\n    assert run(key(1)) == 11\n".to_string(),
        // A lambda whose group closed before the call, or that ended at a comma.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert sorted([1], key=lambda n: n) == [run(1) - 10]\n".to_string(),
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert max(lambda: 0, run(1), key=id) is not None\n".to_string(),
        // A builtin that applies the lambda it is handed.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert sorted([1], key=lambda n: run(n)) == [1]\n".to_string(),
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert list(map(lambda n: run(n), [1])) == [11]\n".to_string(),
        // A lambda called on the spot, and a call in a lambda's default.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert (lambda: run(1))() == 11\n".to_string(),
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    callback = lambda value=run(1): value\n    assert callback() == 11\n".to_string(),
        // `lambda` spelled in a string on the call's line.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    label = \"lambda: \"; assert run(1) == 11\n".to_string(),
        // A lazy wrapper inside an eager consumer.
        "from pkg.core import total\n\n\ndef run(values):\n    return list(iter(total(n) for n in values))\n\n\ndef test_total():\n    assert run([1]) == [11]\n".to_string(),
        // An unconsumed generator beside an eager owner call.
        "from pkg.core import total\n\n\ndef run(n):\n    rows = (x for x in [1])\n    return total(n) + 0\n\n\ndef test_total():\n    assert run(1) == 11\n".to_string(),
        // A generator the test iterates, stars or unpacks runs its element.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    for value in (run(n) for n in [1]):\n        assert value == 11\n".to_string(),
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert [*(run(n) for n in [1])] == [11]\n".to_string(),
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    first, second = (run(n) for n in [1, 1])\n    assert first == second == 11\n".to_string(),
        // A lazy builtin the test iterates, stars or comprehends runs too.
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    for value in map(lambda n: run(n), [1]):\n        assert value == 11\n".to_string(),
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    for _, value in enumerate(run(n) for n in [1]):\n        assert value == 11\n".to_string(),
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert [*map(lambda n: run(n), [1])] == [11]\n".to_string(),
        "from pkg.core import total\n\n\ndef run(n):\n    return total(n) + 0\n\n\ndef test_total():\n    assert [v for v in map(lambda n: run(n), [1])] == [11]\n".to_string(),
        "from pkg.core import total\n\n\ndef run(values):\n    return [v for v in (total(n) for n in values)]\n\n\ndef test_total():\n    assert run([1]) == [11]\n".to_string(),
        // The class helper behind a lazy wrapper an eager call consumes.
        class_tests("class TestTotal(unittest.TestCase):\n    def run_total(self, values):\n        return list(iter(total(n) for n in values))\n\n    def test_total(self):\n        self.assertEqual(self.run_total([1]), [11])\n"),
        // A generator group that is itself a call's argument.
        "from pkg.core import total\n\n\ndef run(values):\n    return list((total(n) for n in values))\n\n\ndef test_total():\n    assert run([1]) == [11]\n".to_string(),
        // `for` spelled inside a string of the helper.
        "from pkg.core import total\n\n\ndef run(n):\n    label = (\"sum for n\")\n    return total(n) + 0\n\n\ndef test_total():\n    assert run(1) == 11\n".to_string(),
        // The class helper with a consumed generator.
        class_tests("class TestTotal(unittest.TestCase):\n    def run_total(self, values):\n        return list(total(n) for n in values)\n\n    def test_total(self):\n        self.assertEqual(self.run_total([1]), [11])\n"),
    ] {
        let finding = finding_for(&tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
        assert_eq!(finding.related_tests.len(), 1, "{tests}");
        assert_shown_not_graded(&finding);
    }
    Ok(())
}

#[test]
fn given_a_helper_call_in_a_lambda_handed_to_a_raises_checker_then_the_test_is_related_ungraded()
-> Result<(), String> {
    for tests in [
        // A `raises` checker invokes the lambda it is handed.
        "import pytest\nfrom pkg.core import total\n\n\ndef run(n):\n    return total(n)\n\n\ndef test_total():\n    pytest.raises(TypeError, lambda: run(None))\n".to_string(),
        class_tests("class TestTotal(unittest.TestCase):\n    def run_total(self, n):\n        return total(n)\n\n    def test_total(self):\n        self.assertRaises(TypeError, lambda: self.run_total(None))\n"),
    ] {
        let finding = finding_for(&tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
        assert_eq!(finding.related_tests.len(), 1, "{tests}");
        let row = &finding.related_tests[0];
        assert_eq!(row.oracle_strength, OracleStrength::Unknown, "{row:?}");
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line == "related_test_relation: helper_owner_call (test_total)"),
            "{:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn given_an_async_test_calling_a_synchronous_helper_method_then_the_test_is_related_reach_only()
-> Result<(), String> {
    let tests = class_tests(
        "class TestTotal(unittest.IsolatedAsyncioTestCase):\n    def run_total(self, n):\n        return total(n)\n\n    async def test_total(self):\n        self.assertEqual(self.run_total(1), 11)\n",
    );
    let finding = finding_for(&tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
    assert_eq!(finding.related_tests.len(), 1, "{tests}");
    assert_shown_not_graded(&finding);
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == "related_test_relation: helper_owner_call (test_total)"),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn given_a_helper_calling_the_method_name_on_a_literal_then_a_method_owner_is_not_related()
-> Result<(), String> {
    let core = "class Cache:\n    def get(self, key):\n        return key\n";
    let owners = extract_owners(Path::new(CORE), core);
    let helper_evidence = |tests: &str| {
        classify_change(
            Path::new(CORE),
            3,
            "        return key",
            &owners,
            &extract_tests(Path::new(TESTS), tests),
        )
        .map(|finding| {
            finding
                .evidence
                .iter()
                .any(|line| line.contains("helper_owner_call"))
        })
        .ok_or_else(|| "expected a finding for the changed method line".to_string())
    };
    for tests in [
        // A dict literal's `get`, in a class helper and in a module helper.
        "import unittest\n\n\nclass TestRead(unittest.TestCase):\n    def read_value(self):\n        return {\"key\": 1}.get(\"key\")\n\n    def test_it(self):\n        self.assertEqual(self.read_value(), 1)\n",
        "def read_value():\n    return {\"key\": 1}.get(\"key\")\n\n\ndef test_it():\n    assert read_value() == 1\n",
        // A grouped literal is still a literal.
        "def read_value():\n    return ({\"key\": 1}).get(\"key\")\n\n\ndef test_it():\n    assert read_value() == 1\n",
        // A string literal as the receiver.
        "def read_value():\n    return \"key\".get(\"key\")\n\n\ndef test_it():\n    assert read_value() == 1\n",
    ] {
        assert!(!helper_evidence(tests)?, "{tests}");
    }
    for tests in [
        // Controls: a built instance, and a name whose value is not known.
        "from pkg.core import Cache\n\n\ndef read_value():\n    return Cache().get(\"key\") or None\n\n\ndef test_it():\n    assert read_value() == \"key\"\n",
        "def read_value(cache):\n    return cache.get(\"key\") or None\n\n\ndef test_it():\n    assert read_value(object()) == \"key\"\n",
    ] {
        assert!(helper_evidence(tests)?, "{tests}");
    }
    Ok(())
}
