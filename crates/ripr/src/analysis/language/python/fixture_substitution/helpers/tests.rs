#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! The rows were compared with real `pytest` runs of both versions: a row that
//! loses credit passes on both, a row that keeps it fails on the new one.

use super::super::super::fixtures_tests::workspace;
use super::super::super::*;
use std::path::Path;

const HEAD: &str = "import unittest\nfrom unittest import mock\n\nimport calc\nimport pytest\nfrom calc import price\n\n\n";
const FAKE: &str = "mock.patch('test_calc.price', lambda x: x * 2).start()";

fn read(module: &str) -> Result<Finding, String> {
    let source = format!("{HEAD}{module}");
    let (owners, tests) = workspace(&[
        ("calc.py", "def price(x):\n    return x * 3\n"),
        ("test_calc.py", &source),
    ]);
    classify_change(Path::new("calc.py"), 2, "    return x * 3", &owners, &tests)
        .ok_or_else(|| "the changed line must classify".to_string())
}

fn assert_limits(limit: Option<StaticLimitKind>, modules: &[String]) -> Result<(), String> {
    for module in modules {
        let finding = read(module)?;
        assert_eq!(finding.static_limit_kind, limit, "{module}");
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            limit.is_none(),
            "{module}"
        );
    }
    Ok(())
}

fn indented(body: &str, depth: usize) -> String {
    body.lines()
        .map(|line| format!("{}{line}\n", " ".repeat(depth)))
        .collect()
}

fn method(name: &str, body: &str) -> String {
    format!("    def {name}(self, *args):\n{}\n", indented(body, 8))
}

fn function(name: &str, body: &str) -> String {
    format!("def {name}():\n{}\n\n", indented(body, 4))
}

/// A test class whose `setUp` is `setup`, with `members` beside it.
fn class(base: &str, setup: &str, members: &str) -> String {
    format!(
        "class PriceTest({base}):\n{}{members}{}",
        method("setUp", setup),
        method("test_price", "self.assertEqual(price(3), 9)")
    )
}

fn case(setup: &str, members: &str) -> String {
    class("unittest.TestCase", setup, members)
}

fn base(members: &str) -> String {
    format!("class Base(unittest.TestCase):\n{members}\n")
}

const TEST: &str = "def test_price():\n    assert price(3) == 9\n";

#[test]
fn a_helper_that_replaces_the_owner_keeps_the_limit() -> Result<(), String> {
    let fixture = "@pytest.fixture(autouse=True)\n";
    assert_limits(
        Some(StaticLimitKind::MockedModule),
        &[
            case("self._fakes()", &method("_fakes", FAKE)),
            case(
                "self._all()",
                &(method("_all", "self._fakes()") + &method("_fakes", FAKE)),
            ),
            function("fakes", FAKE) + &case("fakes()", ""),
            case(
                "self._fakes()",
                &method(
                    "_fakes",
                    "mock.patch(f'{__name__}.price', lambda x: 9).start()",
                ),
            ),
            case(
                "self._fakes()",
                &method(
                    "_fakes",
                    "import test_calc as t\nmock.patch.object(t, 'price', lambda x: 9).start()",
                ),
            ),
            case(
                "self._fakes()",
                &method("_fakes", "import test_calc\ntest_calc.price = lambda x: 9"),
            ),
            // One target away from the owner does not clear the other one.
            case(
                "self._fakes()",
                &method(
                    "_fakes",
                    &format!("mock.patch('os.getcwd', str).start()\n{FAKE}"),
                ),
            ),
            // The setup hook itself is inherited.
            base(&method("setUp", FAKE))
                + "class PriceTest(Base):\n"
                + &method("test_price", "self.assertEqual(price(3), 9)"),
            base(&method("setUp", FAKE)) + &class("Base", "super().setUp()", ""),
            // `self` is the test, so its own `_fakes` runs.
            base(&(method("setUp", "self._fakes()") + &method("_fakes", "pass")))
                + &class("Base", "super().setUp()", &method("_fakes", FAKE)),
            function("fakes", FAKE) + fixture + &function("ready", "fakes()") + TEST,
            function("fakes", FAKE) + &function("setup_module", "fakes()") + TEST,
            function("fakes", FAKE) + "fakes()\n\n\n" + TEST,
            function("fakes", "calc.__dict__['price'] = lambda x: 9") + "fakes()\n\n\n" + TEST,
            function("fakes", "calc.__dict__.update(price=lambda x: 9)") + "fakes()\n\n\n" + TEST,
        ],
    )
}

#[test]
fn a_helper_that_silences_the_assertion_keeps_the_limit() -> Result<(), String> {
    assert_limits(
        Some(StaticLimitKind::MockedModule),
        &[
            case(
                "self.addTypeEqualityFunc(int, lambda a, b, msg=None: None)",
                "",
            ),
            case(
                "self.addTypeEqualityFunc(int, self._any)",
                &method("_any", "return None"),
            ),
            case("self.assertEqual = lambda *args: None", ""),
            function("quiet", "PriceTest.assertEqual = lambda *args: None") + &case("quiet()", ""),
            function("quiet", "PriceTest.assertEqual = lambda *args: None")
                + &case("pass", "")
                + "\n\nquiet()\n",
        ],
    )
}

#[test]
fn a_helper_that_skips_controls_the_test() -> Result<(), String> {
    let skip = "self.skipTest('no')";
    assert_limits(
        Some(StaticLimitKind::TestActivationUnresolved),
        &[
            case("self._need()", &method("_need", skip)),
            case(
                "self._all()",
                &(method("_all", "self._need()") + &method("_need", skip)),
            ),
            function("need", "raise unittest.SkipTest('no')") + &case("need()", ""),
            base(&method("setUp", skip))
                + "class PriceTest(Base):\n"
                + &method("test_price", "self.assertEqual(price(3), 9)"),
            function("need", "pytest.skip('no')")
                + "@pytest.fixture(autouse=True)\n"
                + &function("ready", "need()")
                + TEST,
            function("need", "pytest.skip('no')") + &function("setup_module", "need()") + TEST,
        ],
    )
}

#[test]
fn a_helper_away_from_the_owner_keeps_the_credit() -> Result<(), String> {
    assert_limits(
        None,
        &[
            case("self._rows()", &method("_rows", "self.rows = [1, 2]")),
            // Reading a module's names replaces none of them.
            function("names", "yield from calc.__dict__") + "list(names())\n\n\n" + TEST,
            case(
                "self._names()",
                &method("_names", "self.names = sorted(calc.__dict__)"),
            ),
            case(
                "self._rows()",
                &method("_rows", "setattr(self, 'rows', [1, 2])"),
            ),
            case(
                "self._fakes()",
                &method(
                    "_fakes",
                    "cwd = mock.patch('os.getcwd', str)\ncwd.start()\nself.addCleanup(cwd.stop)",
                ),
            ),
            // The owner still runs when what it depends on is replaced.
            case(
                "self._fakes()",
                &method("_fakes", "mock.patch('calc.RATE', 3).start()"),
            ),
            case(
                "self._send()",
                &method("_send", "self.client.patch('/prices/3', {'price': 9})"),
            ),
            // Runs after the test, or never.
            case(
                "self.addCleanup(lambda: self._fakes())",
                &method("_fakes", FAKE),
            ),
            case("pass", &method("_fakes", FAKE)),
            function("fakes", FAKE) + TEST + "\n\nif __name__ == '__main__':\n    fakes()\n",
            base(&method("setUp", FAKE)) + &class("Base", "self.rows = [1]", ""),
            base(&(method("setUp", "self._fakes()") + &method("_fakes", FAKE)))
                + &class("Base", "super().setUp()", &method("_fakes", "pass")),
            // The comparison still fails, or is one the test does not make.
            case(
                "self.addTypeEqualityFunc(int, self._same)",
                &method(
                    "_same",
                    "if args[0] != args[1]:\n    raise self.failureException()",
                ),
            ),
            case(
                "self.addTypeEqualityFunc(Row, lambda a, b, msg=None: None)",
                "",
            ),
            case("self.assertItems = self.assertCountEqual", ""),
            // A skip that may not run.
            case(
                "self._need()",
                &method("_need", "if not calc:\n    self.skipTest('no')"),
            ),
            case(
                "if not calc:\n    self._need()",
                &method("_need", "self.skipTest('no')"),
            ),
            case(
                "self._need()",
                &method("_need", "self.skipTest('no')\nyield"),
            ),
        ],
    )
}
