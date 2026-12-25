#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::Skips;
use std::path::Path;

fn read(source: &str) -> Skips {
    Skips::of(Path::new("test_app.py"), source)
}

#[test]
fn a_name_that_can_end_a_test_is_found_anywhere_in_the_file() {
    for source in [
        "def setup_module():\n    pytest.skip('x')\n",
        "class T(unittest.TestCase):\n    def setUp(self):\n        self.skipTest('x')\n",
        "def need():\n    raise SkipTest('x')\n",
        "def need():\n    pytest.importorskip('win32api')\n",
        "def need():\n    support.requires('gui')\n",
        "from pytest import skip as stop\n",
        "pytest_plugins = ['tools']\n",
        "@pytest.mark.parametrize('x', [pytest.param(1, marks=pytest.mark.skipif(OLD))])\ndef test_f(x):\n    pass\n",
        "win = pytest.mark.skipif(OLD)\ndef pytest_collection_modifyitems(items):\n    items[0].add_marker(win)\n",
        "def broken(:\n",
    ] {
        assert!(read(source).anywhere, "{source}");
    }
}

#[test]
fn a_skip_mark_is_left_to_the_activation_reader() {
    for source in [
        "import pytest\ndef test_f():\n    assert f(3) == 6\n",
        "from pytest import skip\n",
        "@pytest.mark.skipif(OLD, reason='x')\ndef test_f():\n    pass\n",
        "@unittest.skipUnless(OLD, 'x')\nclass T(unittest.TestCase):\n    pass\n",
        "pytestmark = pytest.mark.skipif(OLD, reason='x')\n",
        "pytestmark = [pytest.mark.slow, pytest.mark.skipif(OLD, reason='x')]\n",
        "win = pytest.mark.skipif(OLD, reason='x')\n@win\ndef test_f():\n    pass\n",
    ] {
        let skips = read(source);
        assert!(!skips.anywhere, "{source}");
        assert!(skips.wrapped.is_empty(), "{source}");
    }
}

#[test]
fn a_decorator_that_is_not_a_mark_may_run_the_test_in_its_own_way() {
    let skips = read(
        "@lenient\ndef test_f():\n    pass\n\n@pytest.mark.slow\ndef test_g():\n    pass\n\n@tools.on_windows()\nclass TestH():\n    pass\n",
    );
    assert_eq!(
        skips.wrapped.iter().map(String::as_str).collect::<Vec<_>>(),
        ["TestH", "test_f"]
    );
}
