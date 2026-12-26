#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::used_otherwise;
use crate::analysis::language::python::owners_tests::extract_tests;
use std::path::Path;

#[test]
fn a_function_handed_on_is_used_otherwise() {
    for source in [
        "from lib import f\nREG = {\"f\": f}\n",
        "from lib import f\n\ndef run(n, fn=f):\n    return fn(n)\n",
        "from lib import f\n\ndef run(ns):\n    return list(map(f, ns))\n",
        "import core\n\ndef run(ns):\n    return list(map(core.f, ns))\n",
        "from lib import f as go\n",
        "from lib import f\n\nclass Box:\n    @property\n    def low(self):\n        return f(0)\n",
        "from lib import f\n\ndef make():\n    def inner(n):\n        return f(n)\n    return inner\n",
        "from lib import f\n\ndef make():\n    return lambda n: f(n)\n",
        "from lib import f\nLOW = f(0)\n",
        "from lib import f\n\nclass Box:\n    def low(self):\n        return f(0)\n",
        "import pkg.core\n\nCALLS = [pkg.core.f]\n",
        "import pkg.core\nLOW = pkg.core.f(0)\n",
        "import pkg.core\n\ndef run(n):\n    return pkg.core.f(n)\n",
        "import core\n\ndef run(n):\n    return getattr(core, \"f\")(n)\n",
        "from core import *\n\ndef run(n):\n    return globals()[\"f\"](n)\n",
        "from lib import f\n\n@f\ndef run():\n    pass\n",
        "from lib import f\n\ndef test_low():\n    assert f(0)\n",
        "def broken(:\n    f\n",
    ] {
        assert!(
            used_otherwise(Path::new("other.py"), source, "f", &[]),
            "{source}"
        );
    }
}

#[test]
fn a_plain_import_or_call_is_followed() {
    for source in [
        "from lib import f\n__all__ = [\"f\"]\n",
        "from lib import f\n\ndef run(n):\n    return f(n - 1)\n",
        "import core\n\ndef run(n):\n    return core.f(n)\n",
        "# f\n\nclass Box:\n    def low(self):\n        return self.f\n",
        "def run(f):\n    return map(f, [1])\n",
    ] {
        assert!(
            !used_otherwise(Path::new("other.py"), source, "f", &[]),
            "{source}"
        );
    }
}

#[test]
fn a_test_file_that_holds_the_function_may_call_it_by_another_name() {
    let import = "import pytest\nfrom lib import f\n\n\n";
    for (source, wanted) in [
        (
            "@pytest.mark.parametrize(\"g\", [f])\ndef test_f(g):\n    assert g(0) == 1\n",
            true,
        ),
        ("G = f\n\n\ndef test_f():\n    assert G(0) == 1\n", true),
        (
            "def test_f():\n    for g in (f,):\n        assert g(0) == 1\n",
            true,
        ),
        ("def test_f():\n    assert vars(lib)[\"f\"](0) == 1\n", true),
        (
            "def test_f():\n    assert import_module(\"lib\").f(0) == 1\n",
            true,
        ),
        ("def test_f():\n    assert f(0) == 1\n", false),
    ] {
        let file = Path::new("tests/test_f.py");
        let source = format!("{import}{source}");
        let tests = extract_tests(file, &source);
        assert_eq!(
            used_otherwise(file, &source, "f", &tests),
            wanted,
            "{source}"
        );
    }
    // Another file's own `f`.
    let own = "def test_g():\n    f = 3\n    assert f == 3\n";
    let file = Path::new("tests/test_g.py");
    assert!(!used_otherwise(file, own, "f", &extract_tests(file, own)));
}

#[test]
fn a_test_nobody_collects_may_run_in_a_subclass() {
    let file = Path::new("tests/test_base.py");
    let source = "from lib import f\n\n\nclass Base:\n    def test_low(self):\n        assert f(0)\n\n\ndef test_f():\n    assert f(1)\n";
    let tests = extract_tests(file, source);
    assert!(used_otherwise(file, source, "f", &tests));
    let collected = source.replace("class Base", "class TestBase");
    let tests = extract_tests(file, &collected);
    assert!(!used_otherwise(file, &collected, "f", &tests));
}

#[test]
fn a_helper_file_without_tests_calls_the_function_for_other_files() {
    let file = Path::new("tests/util.py");
    for (source, wanted) in [
        (
            "from lib import f\n\n\ndef chk(n):\n    return f(n)\n",
            true,
        ),
        ("import lib\n\n\ndef chk(n):\n    return lib.f(n)\n", true),
        (
            "from lib import f\n\n\nclass Base:\n    def chk(self, n):\n        assert f(n)\n",
            true,
        ),
        // The file's own `f`, and a file that only imports the function.
        (
            "def f(n):\n    return n\n\n\ndef chk(n):\n    return f(n)\n",
            false,
        ),
        ("from lib import f\n", false),
    ] {
        assert_eq!(
            used_otherwise(file, source, "f", &extract_tests(file, source)),
            wanted,
            "{source}"
        );
    }
}
