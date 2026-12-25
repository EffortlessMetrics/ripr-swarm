#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::fails_without;
use crate::analysis::language::python::owners_tests::extract_tests;
use std::path::Path;

/// Whether the one test of `source` fails without `name`.
fn needs(source: &str, name: &str) -> Result<bool, String> {
    match extract_tests(Path::new("test_app.py"), source).as_slice() {
        [test] => Ok(fails_without(test, name)),
        other => Err(format!("{} tests in {source}", other.len())),
    }
}

#[test]
fn a_test_with_no_way_around_the_name_needs_it() -> Result<(), String> {
    for source in [
        "import app\ndef test_f():\n    assert app.f(3) == 6\n",
        "from app import f\ndef test_f():\n    assert f(3) == 6\n",
        "from app import f as g\ndef test_f():\n    value = g(3)\n    assert value == 6\n",
        "from app import *\ndef test_f():\n    assert f(3) == 6\n",
        "def test_f():\n    from app import f\n    assert f(3) == 6\n",
        "import app, pytest\ndef test_f():\n    with pytest.raises(ValueError, match='no'):\n        app.f(3)\n",
        "import app, unittest\nclass T(unittest.TestCase):\n    def test_f(self):\n        with self.assertRaises(ValueError):\n            app.f(3)\n",
    ] {
        assert!(needs(source, "f")?, "{source}");
    }
    Ok(())
}

#[test]
fn a_test_that_may_step_past_the_name_does_not_need_it() -> Result<(), String> {
    for source in [
        "import app\ndef test_f():\n    if hasattr(app, 'f'):\n        assert app.f(3) == 6\n",
        "import app\ndef test_f():\n    if not hasattr(app, 'f'):\n        return\n    assert app.f(3) == 6\n",
        "import app\ndef test_f():\n    try:\n        assert app.f(3) == 6\n    except AttributeError:\n        pass\n",
        "import app, contextlib\ndef test_f():\n    with contextlib.suppress(AttributeError):\n        assert app.f(3) == 6\n",
        "import app, pytest\ndef test_f():\n    with pytest.raises(AttributeError):\n        app.f(3)\n",
        "import app, pytest\ndef test_f():\n    with pytest.raises((ValueError, NameError)):\n        app.f(3)\n",
        "import app\ndef test_f():\n    assert not hasattr(app, 'f') or app.f(3) == 6\n",
        "import app\ndef test_f():\n    assert (app.f(3) if hasattr(app, 'f') else 6) == 6\n",
        "import app\ndef test_f():\n    assert [g(3) for g in [app.f] if g] == [6]\n",
        "import app\ndef test_f():\n    f = getattr(app, 'f', double)\n    assert f(3) == 6\n",
        "from app import f\ndef test_f(f):\n    assert f(3) == 6\n",
        "import app\ndef test_f():\n    skip_unless_windows()\n    assert app.f(3) == 6\n",
        "import app\ndef test_f():\n    assert app.g(3) == 6\n",
        "from app import f\ndef test_f():\n    for value in values():\n        assert f(value) == 6\n",
    ] {
        assert!(!needs(source, "f")?, "{source}");
    }
    Ok(())
}

#[test]
fn a_built_in_stands_in_for_a_missing_definition() -> Result<(), String> {
    let source = "from app import *\ndef test_f():\n    assert abs(3) == 3\n";
    assert!(!needs(source, "abs")?);
    Ok(())
}
