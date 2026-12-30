#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests of a class whose unittest case base another module defines
//! (#21496), established end to end through `analyze_diff` on a wger-shaped
//! workspace: `tests/base.py` defines the project's test base class and
//! `tests/test_total.py` extends it.

use super::reexport_tests::analyze_one_line;
use super::*;

const OWNER: &str = "def total(a, b=1):\n    return a + b\n";
const BASE: &str = "import unittest\n\n\nclass ProjectTestCase(unittest.TestCase):\n    pass\n";
const METHOD: &str = "    def test_total(self):\n        self.assertEqual(total(2, 3), 5)\n";

fn analyze(label: &str, header: &str, files: &[(&str, &str)]) -> Result<Finding, String> {
    let test = format!("from pkg.tasks import total\n{header}\n{METHOD}");
    let mut all = vec![
        ("pkg/__init__.py", ""),
        ("pkg/tasks.py", OWNER),
        ("tests/__init__.py", ""),
        ("tests/test_total.py", test.as_str()),
    ];
    all.extend_from_slice(files);
    analyze_one_line(label, &all, "pkg/tasks.py", 2)
}

fn check_class(
    label: &str,
    header: &str,
    files: &[(&str, &str)],
    class: &ExposureClass,
    related: usize,
) -> Result<(), String> {
    let finding = analyze(label, header, files)?;
    if finding.class != *class || finding.related_tests.len() != related {
        return Err(format!(
            "{label}: expected {class:?} with {related} related test(s), got {:?} with {:?}",
            finding.class, finding.related_tests
        ));
    }
    Ok(())
}

#[test]
fn a_class_that_reaches_a_project_test_case_through_an_import_is_collected() -> Result<(), String> {
    let through = format!("{BASE}\n\nclass SearchTestCase(ProjectTestCase):\n    pass\n");
    let nested = format!(
        "{BASE}\n\nclass Cases:\n    class List(ProjectTestCase):\n        pass\n\n    class Table(List):\n        pass\n"
    );
    let setup = BASE.replace(
        "    pass\n",
        "    def setUp(self):\n        super().setUp()\n        self.user = make_user()\n",
    );
    let base = ("tests/base.py", BASE);
    for (label, header, files) in [
        (
            "case-base-absolute",
            "from tests.base import ProjectTestCase\n\nclass TotalTestCase(ProjectTestCase):",
            vec![base],
        ),
        (
            "case-base-relative-alias",
            "from .base import ProjectTestCase as Base\n\nclass TotalTestCase(Base):",
            vec![base],
        ),
        (
            "case-base-module",
            "from tests import base\n\nclass TotalTestCase(base.ProjectTestCase):",
            vec![base],
        ),
        (
            "case-base-dotted-import",
            "import tests.base\n\nclass TotalTestCase(tests.base.ProjectTestCase):",
            vec![base],
        ),
        (
            "case-base-two-steps",
            "from tests.base import SearchTestCase\n\nclass TotalTestCase(SearchTestCase):",
            vec![("tests/base.py", through.as_str())],
        ),
        (
            "case-base-local-step",
            "from tests.base import ProjectTestCase\n\nclass Shared(ProjectTestCase):\n    size = 1\n\nclass TotalTestCase(Shared):",
            vec![base],
        ),
        (
            "case-base-reexport",
            "from tests.kit import ProjectTestCase\n\nclass TotalTestCase(ProjectTestCase):",
            vec![
                (
                    "tests/kit/__init__.py",
                    "from .cases import ProjectTestCase\n",
                ),
                ("tests/kit/cases.py", BASE),
            ],
        ),
        (
            "case-base-star",
            "from tests.kit import ProjectTestCase\n\nclass TotalTestCase(ProjectTestCase):",
            vec![
                ("tests/kit/__init__.py", "from .cases import *\n"),
                ("tests/kit/cases.py", BASE),
            ],
        ),
        (
            "case-base-nested",
            "from tests.base import Cases\n\nclass TotalTestCase(Cases.Table):",
            vec![("tests/base.py", nested.as_str())],
        ),
        (
            "case-base-setup",
            "from tests.base import ProjectTestCase\n\nclass TotalTestCase(ProjectTestCase):",
            vec![("tests/base.py", setup.as_str())],
        ),
        (
            "case-base-library",
            "from rest_framework.test import APITestCase\n\nclass TotalTestCase(APITestCase):",
            Vec::new(),
        ),
    ] {
        check_class(label, header, &files, &ExposureClass::Exposed, 1)?;
    }
    Ok(())
}

/// A Django project under `src/` imports from that folder.
#[test]
fn a_base_is_found_from_a_folder_above_the_test() -> Result<(), String> {
    let test = format!(
        "from pkg.tasks import total\nfrom pkg.testing import ProjectTestCase\n\nclass TotalTestCase(ProjectTestCase):\n{METHOD}"
    );
    let finding = analyze_one_line(
        "case-base-src",
        &[
            ("src/pkg/__init__.py", ""),
            ("src/pkg/tasks.py", OWNER),
            ("src/pkg/testing.py", BASE),
            ("src/pkg/tests/__init__.py", ""),
            ("src/pkg/tests/test_total.py", &test),
        ],
        "src/pkg/tasks.py",
        2,
    )?;
    if finding.related_tests.len() != 1 {
        return Err(format!(
            "expected the test to relate, got {:?} with {:?}",
            finding.class, finding.related_tests
        ));
    }
    Ok(())
}

#[test]
fn a_base_not_shown_to_be_a_unittest_case_keeps_the_class_uncollected() -> Result<(), String> {
    let twice = format!("{BASE}\n\nclass ProjectTestCase:\n    pass\n");
    let header = "from tests.base import ProjectTestCase\n\nclass TotalTestCase(ProjectTestCase):";
    for (label, header, files) in [
        (
            "case-base-plain",
            header,
            vec![("tests/base.py", "class ProjectTestCase:\n    pass\n")],
        ),
        (
            "case-base-defined-twice",
            header,
            vec![("tests/base.py", twice.as_str())],
        ),
        (
            "case-base-rebound",
            "from tests.base import ProjectTestCase\n\nProjectTestCase = object\n\nclass TotalTestCase(ProjectTestCase):",
            vec![("tests/base.py", BASE)],
        ),
        (
            "case-base-missing",
            "from vendor.kit import ProjectTestCase\n\nclass TotalTestCase(ProjectTestCase):",
            Vec::new(),
        ),
        (
            "case-base-cycle",
            header,
            vec![
                ("tests/base.py", "from tests.other import ProjectTestCase\n"),
                ("tests/other.py", "from tests.base import ProjectTestCase\n"),
            ],
        ),
    ] {
        check_class(label, header, &files, &ExposureClass::NoStaticPath, 0)?;
    }
    Ok(())
}

/// The test relates, since it does run the changed code, but a base that can
/// keep its assertion from failing the run gives no credit.
#[test]
fn a_project_base_that_may_change_the_run_earns_no_credit() -> Result<(), String> {
    let header = "from tests.base import ProjectTestCase\n\nclass TotalTestCase(ProjectTestCase):";
    for (label, member) in [
        (
            "case-base-assert",
            "    def assertEqual(self, first, second):\n        pass\n",
        ),
        (
            "case-base-run",
            "    def run(self, result=None):\n        pass\n",
        ),
        (
            "case-base-skip",
            "    def setUp(self):\n        self.skipTest(\"no\")\n",
        ),
        (
            "case-base-patch",
            "    def setUp(self):\n        mock.patch(\"pkg.tasks.total\").start()\n",
        ),
        ("case-base-assigned", "    assertEqual = print\n"),
        (
            "case-base-skipped-hook",
            "    @unittest.skip(\"no\")\n    def setUp(self):\n        pass\n",
        ),
        ("case-base-typed", "    assertEqual: object = print\n"),
        ("case-base-skip-mark", "    __unittest_skip__ = True\n"),
        (
            "case-base-pytestmark",
            "    pytestmark = pytest.mark.skip\n",
        ),
        (
            "case-base-pytestmarks",
            "    pytestmark = [pytest.mark.slow, pytest.mark.xfail(reason=\"no\")]\n",
        ),
        ("case-base-uncollected", "    __test__ = False\n"),
        (
            "case-base-fixture-patch",
            "    @pytest.fixture(autouse=True)\n    def quiet(self, monkeypatch):\n        monkeypatch.setattr(\"tests.test_tasks.total\", len)\n",
        ),
        (
            "case-base-fixture-skip",
            "    @pytest.fixture(autouse=True)\n    def quiet(self):\n        pytest.skip(\"no\")\n",
        ),
        (
            "case-base-fixture-other",
            "    @pytest.fixture(autouse=True)\n    def quiet(self, fake_total):\n        yield\n",
        ),
        (
            "case-base-subclass-hook",
            "    def __init_subclass__(cls):\n        cls.assertEqual = print\n",
        ),
        (
            "case-base-stored",
            "    def setUp(self):\n        self.assertEqual = print\n",
        ),
        (
            "case-base-stored-by-key",
            "    def setUp(self):\n        self.__dict__[\"assertEqual\"] = print\n",
        ),
        (
            "case-base-own-equality",
            "    def setUp(self):\n        self.addTypeEqualityFunc(int, print)\n",
        ),
        (
            "case-base-conditional",
            "    if True:\n        def assertEqual(self, first, second):\n            pass\n",
        ),
    ] {
        let base = BASE.replace("    pass\n", member);
        check_class(
            label,
            header,
            &[("tests/base.py", &base)],
            &ExposureClass::StaticUnknown,
            1,
        )?;
    }
    let mixin = "import unittest\n\n\nclass Checks:\n    def assertEqual(self, first, second):\n        pass\n\n\nclass ProjectTestCase(Checks, unittest.TestCase):\n    pass\n";
    check_class(
        "case-base-mixin-assert",
        header,
        &[("tests/base.py", mixin)],
        &ExposureClass::StaticUnknown,
        1,
    )?;
    let class = "class ProjectTestCase(unittest.TestCase):";
    for (label, statement) in [
        (
            "case-base-skipped",
            format!("@unittest.skip(\"no\")\n{class}"),
        ),
        (
            "case-base-decorated",
            format!("from kit import quiet\n\n\n@quiet\n{class}"),
        ),
        (
            "case-base-other-tag",
            format!("from kit import tag\n\n\n@tag(\"slow\")\n{class}"),
        ),
        (
            "case-base-unread-first",
            "from kit import Mixin\n\n\nclass ProjectTestCase(Mixin, unittest.TestCase):"
                .to_string(),
        ),
    ] {
        let base = BASE.replace(class, &statement);
        check_class(
            label,
            header,
            &[("tests/base.py", &base)],
            &ExposureClass::StaticUnknown,
            1,
        )?;
    }
    let mixed = "from tests.base import ProjectTestCase\nfrom kit import Mixin\n\nclass TotalTestCase(Mixin, ProjectTestCase):";
    check_class(
        "case-base-own-unread-first",
        mixed,
        &[("tests/base.py", BASE)],
        &ExposureClass::StaticUnknown,
        1,
    )?;
    for (label, statement) in [
        (
            "case-base-written-later",
            "ProjectTestCase.assertEqual = print",
        ),
        (
            "case-base-library-written",
            "unittest.TestCase.assertEqual = print",
        ),
        (
            "case-base-library-setattr",
            "setattr(unittest.TestCase, \"assertEqual\", print)",
        ),
    ] {
        check_class(
            label,
            header,
            &[("tests/base.py", &format!("{BASE}\n\n{statement}\n"))],
            &ExposureClass::StaticUnknown,
            1,
        )?;
    }
    Ok(())
}

/// Forms next to the refused ones that leave the run alone keep the credit.
#[test]
fn a_project_base_that_leaves_the_run_alone_keeps_the_credit() -> Result<(), String> {
    let header = "from tests.base import ProjectTestCase\n\nclass TotalTestCase(ProjectTestCase):";
    let class = "class ProjectTestCase(unittest.TestCase):";
    for (label, statement) in [
        (
            "case-base-unread-last",
            "from kit import Mixin\n\n\nclass ProjectTestCase(unittest.TestCase, Mixin):",
        ),
        (
            "case-base-settings",
            "from django.test import override_settings\n\n\n@override_settings(DEBUG=True)\nclass ProjectTestCase(unittest.TestCase):",
        ),
        (
            "case-base-marked",
            "class ProjectTestCase(unittest.TestCase):\n    pytestmark = [pytest.mark.django_db, pytest.mark.slow]\n",
        ),
        (
            "case-base-fixture",
            "class ProjectTestCase(unittest.TestCase):\n    @pytest.fixture(autouse=True)\n    def store(self, tmp_path):\n        self.folder = tmp_path\n",
        ),
        (
            "case-base-project-mixin",
            "class Rows:\n    rows: list\n\n    def row(self):\n        return self.rows[0]\n\n\nclass ProjectTestCase(Rows, unittest.TestCase):",
        ),
        (
            "case-base-described",
            "class ProjectTestCase(unittest.TestCase):\n    \"\"\"The base.\"\"\"\n\n    maxDiff = None\n    client: object\n\n    @classmethod\n    def setUpClass(cls):\n        super().setUpClass()\n",
        ),
    ] {
        check_class(
            label,
            header,
            &[("tests/base.py", &BASE.replace(class, statement))],
            &ExposureClass::Exposed,
            1,
        )?;
    }
    Ok(())
}
