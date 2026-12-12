//! A class whose only unittest case base is a plain project class of that
//! name is not a test class (#17880, RIPR-SPEC-0028). Collection read a base
//! spelled `TestCase` (or `SimpleTestCase`) as unittest's by name alone, so a
//! subclass of a project's plain helper class with that name read as a
//! unittest test class and the changed owner read `exposed`, although
//! neither pytest nor unittest runs a test. Such a class contributes no test;
//! every shape where the base may be a real case base keeps its reading.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

/// Files added to a workspace, as (path, text).
type ExtraFiles<'a> = &'a [(&'a str, &'a str)];

const SOURCE: &str = "def price(n):\n    return n * 4\n";

const DIFF: &str = "diff --git a/src/pricing.py b/src/pricing.py
--- a/src/pricing.py
+++ b/src/pricing.py
@@ -1,2 +1,2 @@
 def price(n):
-    return n * 3
+    return n * 4
";

const PLAIN_SUPPORT: &str = "class TestCase:
    def assertEqual(self, first, second):
        assert first == second


class SimpleTestCase:
    def assertEqual(self, first, second):
        assert first == second
";

const CHECKS: &str = "

class PriceChecks(TestCase):
    def test_price(self):
        self.assertEqual(price(2), 6)
";

fn workspace(
    label: &str,
    test: &str,
    support: Option<&str>,
    extra: &[(&str, &str)],
) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-py-plain-case-base-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir src: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir tests: {error}"))?;
    let mut files = vec![
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        ("src/__init__.py", ""),
        ("tests/__init__.py", ""),
        ("src/pricing.py", SOURCE),
        ("tests/test_pricing.py", test),
        ("change.diff", DIFF),
    ];
    if let Some(support) = support {
        files.push(("tests/support.py", support));
    }
    files.extend_from_slice(extra);
    for (path, text) in files {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    Ok(root)
}

/// The class of every finding, from the JSON report.
fn finding_classes(root: &Path) -> Result<Vec<String>, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let report: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("parse check JSON: {error}\n{stdout}"))?;
    let findings = report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("no findings array:\n{stdout}"))?;
    Ok(findings
        .iter()
        .filter_map(|finding| finding.get("classification"))
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect())
}

fn classes_for(label: &str, test: &str, support: Option<&str>) -> Result<Vec<String>, String> {
    classes_with(label, test, support, &[])
}

fn classes_with(
    label: &str,
    test: &str,
    support: Option<&str>,
    extra: &[(&str, &str)],
) -> Result<Vec<String>, String> {
    let root = workspace(label, test, support, extra)?;
    let classes = finding_classes(&root);
    let _ = fs::remove_dir_all(&root);
    classes
}

/// Native pytest and `unittest discover` run no test for any of these.
#[test]
fn a_subclass_of_a_plain_class_named_like_a_case_base_is_not_a_test_class() -> Result<(), String> {
    let same_file = format!(
        "from src.pricing import price\n\n\nclass TestCase:\n    def assertEqual(self, first, second):\n        assert first == second\n{CHECKS}"
    );
    let imported =
        format!("from src.pricing import price\nfrom tests.support import TestCase\n{CHECKS}");
    let relative =
        format!("from src.pricing import price\nfrom .support import TestCase\n{CHECKS}");
    let django_name = "from src.pricing import price\nfrom tests.support import SimpleTestCase\n\n\nclass PriceChecks(SimpleTestCase):\n    def test_price(self):\n        self.assertEqual(price(2), 6)\n";
    let through_local_base = "from src.pricing import price\nfrom tests.support import TestCase\n\n\nclass Shared(TestCase):\n    pass\n\n\nclass PriceChecks(Shared):\n    def test_price(self):\n        self.assertEqual(price(2), 6)\n";
    let cases = [
        ("same-file", same_file.as_str(), None),
        ("imported", imported.as_str(), Some(PLAIN_SUPPORT)),
        ("relative-import", relative.as_str(), Some(PLAIN_SUPPORT)),
        ("django-name", django_name, Some(PLAIN_SUPPORT)),
        (
            "through-local-base",
            through_local_base,
            Some(PLAIN_SUPPORT),
        ),
    ];
    for (label, test, support) in cases {
        let classes = classes_for(label, test, support)?;
        if classes != ["no_static_path"] {
            return Err(format!(
                "{label}: no runner collects the class, so no test reaches the change; \
                 expected one no_static_path finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// Controls: the base is, or may be, a real case base, or pytest collects
/// the class by its name. Each native run passes on the old `price` and
/// stops passing on the new one.
#[test]
fn a_base_that_may_be_a_real_case_base_keeps_the_test_class() -> Result<(), String> {
    let imported =
        format!("from src.pricing import price\nfrom tests.support import TestCase\n{CHECKS}");
    let stdlib =
        format!("from unittest import TestCase\n\nfrom src.pricing import price\n{CHECKS}");
    let same_file_real = format!(
        "import unittest\n\nfrom src.pricing import price\n\n\nclass TestCase(unittest.TestCase):\n    pass\n{CHECKS}"
    );
    let test_named = "from src.pricing import price\nfrom tests.support import TestCase\n\n\nclass TestPrice(TestCase):\n    def test_price(self):\n        self.assertEqual(price(2), 6)\n";
    let plain_and_real = "import unittest\n\nfrom src.pricing import price\nfrom tests.support import TestCase\n\n\nclass PriceChecks(TestCase, unittest.TestCase):\n    def test_price(self):\n        self.assertEqual(price(2), 6)\n";
    let real_support = "import unittest\n\n\nclass TestCase(unittest.TestCase):\n    pass\n";
    let reexport_support = "from unittest import TestCase\n";
    let decorated_support = "import unittest\n\n\ndef as_case(cls):\n    return type(cls.__name__, (unittest.TestCase,), dict(cls.__dict__))\n\n\n@as_case\nclass TestCase:\n    pass\n";
    let cases = [
        (
            "project-unittest-base",
            imported.as_str(),
            Some(real_support),
        ),
        ("re-exported", imported.as_str(), Some(reexport_support)),
        ("decorated", imported.as_str(), Some(decorated_support)),
        ("stdlib", stdlib.as_str(), None),
        ("same-file-real", same_file_real.as_str(), None),
        ("test-named", test_named, Some(PLAIN_SUPPORT)),
        (
            "plain-and-real",
            plain_and_real,
            Some("class TestCase:\n    pass\n"),
        ),
    ];
    for (label, test, support) in cases {
        let classes = classes_for(label, test, support)?;
        if classes != ["exposed"] {
            return Err(format!(
                "{label}: the class is collected and its exact assertion reads the change; \
                 expected one exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// Controls from review of the first version of the pass: pytest runs the
/// class's test another way, so the class keeps its reading. Each native
/// pytest run passes on the old `price` and stops passing on the new one.
#[test]
fn a_plain_base_class_that_something_else_can_collect_keeps_its_tests() -> Result<(), String> {
    let imported =
        format!("from src.pricing import price\nfrom tests.support import TestCase\n{CHECKS}");
    let subclass = format!("{imported}\n\nclass TestPrices(PriceChecks):\n    pass\n");
    let alias = format!("{imported}\n\nTestPriceChecks = PriceChecks\n");
    let caller = format!("{imported}\n\ndef test_all():\n    PriceChecks().test_price()\n");
    let renamed_real_base = "from unittest import TestCase as BaseCase\n\nfrom src.pricing import price\n\n\nclass TestCase(BaseCase):\n    pass\n\n\nclass PriceChecks(TestCase):\n    def test_price(self):\n        self.assertEqual(price(2), 6)\n";
    let real_behind_local_base = "import unittest\n\n\nclass Base(unittest.TestCase):\n    pass\n\n\nclass TestCase(Base):\n    pass\n";
    let other_file: &[(&str, &str)] = &[(
        "tests/test_more.py",
        "from tests.test_pricing import PriceChecks\n\n\nclass TestMore(PriceChecks):\n    pass\n",
    )];
    let decorated_class = "import unittest\n\nfrom src.pricing import price\nfrom tests.support import TestCase\n\n\ndef as_case(cls):\n    return type(cls.__name__, (unittest.TestCase,), dict(cls.__dict__))\n\n\n@as_case\nclass PriceChecks(TestCase):\n    def test_price(self):\n        self.assertEqual(price(2), 6)\n";
    let subclasses_loop = format!(
        "{imported}\n\ndef test_all():\n    for case in TestCase.__subclasses__():\n        case().test_price()\n"
    );
    let cases: [(&str, &str, Option<&str>, ExtraFiles<'_>); 12] = [
        (
            "subclasses-loop",
            subclasses_loop.as_str(),
            Some(PLAIN_SUPPORT),
            &[],
        ),
        ("decorated-class", decorated_class, Some(PLAIN_SUPPORT), &[]),
        ("test-subclass", subclass.as_str(), Some(PLAIN_SUPPORT), &[]),
        ("test-alias", alias.as_str(), Some(PLAIN_SUPPORT), &[]),
        (
            "test-function-caller",
            caller.as_str(),
            Some(PLAIN_SUPPORT),
            &[],
        ),
        ("renamed-real-base", renamed_real_base, None, &[]),
        (
            "real-behind-local-base",
            imported.as_str(),
            Some(real_behind_local_base),
            &[],
        ),
        (
            "subclass-in-another-file",
            imported.as_str(),
            Some(PLAIN_SUPPORT),
            other_file,
        ),
        (
            "pytest-ini-python-classes",
            imported.as_str(),
            Some(PLAIN_SUPPORT),
            &[("pytest.ini", "[pytest]\npython_classes = *Checks\n")],
        ),
        (
            "pyproject-python-classes",
            imported.as_str(),
            Some(PLAIN_SUPPORT),
            &[(
                "pyproject.toml",
                "[tool.pytest.ini_options]\npython_classes = [\"*Checks\", \"Test*\"]\n",
            )],
        ),
        (
            "tox-ini-python-classes",
            imported.as_str(),
            Some(PLAIN_SUPPORT),
            &[("tox.ini", "[pytest]\npython_classes = *Checks\n")],
        ),
        (
            "setup-cfg-python-classes",
            imported.as_str(),
            Some(PLAIN_SUPPORT),
            &[("setup.cfg", "[tool:pytest]\npython_classes = *Checks\n")],
        ),
    ];
    for (label, test, support, extra) in cases {
        let classes = classes_with(label, test, support, extra)?;
        if !classes.iter().any(|class| class == "exposed")
            || classes.iter().any(|class| class == "no_static_path")
        {
            return Err(format!(
                "{label}: pytest runs the test and its exact assertion reads the change; \
                 expected an exposed finding and no no_static_path, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// A pytest configuration that sets no collection option, and a comment
/// that names the class, change nothing: no runner collects the class.
#[test]
fn an_unrelated_config_or_comment_does_not_keep_the_class() -> Result<(), String> {
    let imported =
        format!("from src.pricing import price\nfrom tests.support import TestCase\n{CHECKS}");
    let commented = format!("{imported}\n# PriceChecks holds shared checks\n");
    let through_plain_chain = "class Base:\n    def assertEqual(self, first, second):\n        assert first == second\n\n\nclass TestCase(Base):\n    pass\n";
    let cases: [(&str, &str, &str, ExtraFiles<'_>); 3] = [
        (
            "unrelated-pytest-ini",
            imported.as_str(),
            PLAIN_SUPPORT,
            &[("pytest.ini", "[pytest]\naddopts = -q\n")],
        ),
        ("comment-mention", commented.as_str(), PLAIN_SUPPORT, &[]),
        (
            "plain-chain-in-support",
            imported.as_str(),
            through_plain_chain,
            &[],
        ),
    ];
    for (label, test, support, extra) in cases {
        let classes = classes_with(label, test, Some(support), extra)?;
        if classes != ["no_static_path"] {
            return Err(format!(
                "{label}: no runner collects the class; \
                 expected one no_static_path finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}
