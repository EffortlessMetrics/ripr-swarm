#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Which tests are known to call a module-level stand-in (#21626). Every
//! refused module differs from [`BLIND`], which is read, by one route that
//! can carry the imported function to the test.

use super::super::super::owners_tests::extract_tests;
use std::path::Path;

const HEAD: &str = "import pytest\nimport demo\nfrom demo import fee\n\n\n";
const MOCKED: &str = "import pytest\nfrom unittest.mock import Mock\nimport demo\nfrom demo import fee\n\nfee = Mock()\n\n\n";
const STAND_IN: &str = "def fee(x):\n    return 30\n\n\n";
const BLIND: &str = "def test_a():\n    got = fee(10)\n    assert got == 30\n";

/// Whether `test_a` of the module is known to call the stand-in for `fee`.
fn stands_in(module: &str) -> Result<bool, String> {
    let tests = extract_tests(Path::new("tests/test_demo.py"), module);
    let test = tests
        .iter()
        .find(|test| test.name == "test_a")
        .ok_or_else(|| format!("no `test_a` in {module:?}"))?;
    let names = &test.constant_rebinding.module_stand_ins;
    if names.iter().any(|name| name != "fee") {
        return Err(format!("only `fee` is replaced: {names:?}"));
    }
    Ok(!names.is_empty())
}

fn all_read(expected: bool, modules: &[String]) -> Result<(), String> {
    for module in modules {
        if stands_in(module)? != expected {
            return Err(format!("expected {expected} for:\n{module}"));
        }
    }
    Ok(())
}

#[test]
fn a_closed_test_calls_the_stand_in() -> Result<(), String> {
    let cases = [
        BLIND,
        "def test_a(capsys):\n    print(fee(10))\n    assert capsys.readouterr().out.strip() == '30'\n",
        "def test_a():\n    with pytest.raises(KeyError, match='blank') as err:\n        fee('')\n    assert str(err.value) == 'blank'\n",
        "def test_a():\n    for amount in range(3):\n        assert fee(amount) == 30\n",
        "def test_a():\n    got = fee(10)\n    assert f'{got} due' == '30 due'\n",
        "class TestA:\n    def test_a(self):\n        got = fee(10)\n        assert got == 30\n",
        "@pytest.mark.parametrize('amount, value', [(10, 30), (20, 30)])\ndef test_a(amount, value):\n    got = fee(amount)\n    assert got == value\n",
        "@pytest.mark.slow\nasync def test_a():\n    got = await fee(10)\n    assert got == 30\n",
    ];
    let mut modules: Vec<String> = cases
        .iter()
        .map(|test| format!("{HEAD}{STAND_IN}{test}"))
        .collect();
    // A helper written into its tests no longer runs on its own (#21506).
    let verify =
        "def verify(want):\n    got = fee(1)\n    assert got\n    assert got == want\n\n\n";
    let typed = "def verify(want: demo.Fee):\n    \"\"\"Not the import demo.\"\"\"\n    got = fee(1)\n    assert got\n    assert got == want\n\n\n";
    let outer = "def outer():\n    verify(30)\n\n\n";
    for helped in [
        BLIND.to_string(),
        format!("{typed}def test_a():\n    verify(30)\n"),
        format!("{verify}def test_a():\n    verify(30)\n"),
        format!("{verify}{outer}def test_a():\n    outer()\n"),
    ] {
        modules.push(format!("{MOCKED}{helped}"));
    }
    // Hooks and other tests that only call the stand-in, or a fixture no
    // test here requests, change nothing for `test_a`.
    for other in [
        "def setup_module():\n    fee(1)\n\n\n",
        "@pytest.fixture\ndef amount():\n    return demo.fee(10)\n\n\n",
        "def test_b():\n    assert demo.fee(fee(1)) == 90\n\n\n",
        "\"\"\"Checks demo.\"\"\"\n\n\n",
    ] {
        modules.push(format!("{HEAD}{STAND_IN}{other}{BLIND}"));
    }
    all_read(true, &modules)
}

/// The name of a parameter says nothing about its value.
#[test]
fn a_parameter_is_a_value_from_elsewhere_whatever_its_name() -> Result<(), String> {
    let mut modules = Vec::new();
    for name in ["want", "value", "args", "out", "err", "type", "match"] {
        modules.push(format!(
            "{HEAD}{STAND_IN}@pytest.mark.parametrize('{name}', [demo.fee(10)])\ndef test_a({name}):\n    got = fee(10)\n    assert got == {name}\n"
        ));
        modules.push(format!(
            "{HEAD}{STAND_IN}{name} = demo.fee(10)\n\n\ndef test_a():\n    got = fee(10)\n    assert got == {name}\n"
        ));
    }
    modules.push(format!(
        "{HEAD}{STAND_IN}@pytest.mark.parametrize('args, value', [(10, demo.fee(10))])\ndef test_a(args, value):\n    got = fee(args)\n    assert got == value\n"
    ));
    // `indirect=` hands the row value to a fixture instead.
    modules.push(format!(
        "{HEAD}{STAND_IN}@pytest.fixture\ndef value(request):\n    return demo.fee(request.param)\n\n\n@pytest.mark.parametrize('value', [10], indirect=True)\ndef test_a(value):\n    got = fee(10)\n    assert got == value\n"
    ));
    modules.push(format!(
        "{HEAD}{STAND_IN}@pytest.fixture\ndef capsys():\n    return demo.fee(10)\n\n\ndef test_a(capsys):\n    got = fee(10)\n    assert got == capsys\n"
    ));
    all_read(false, &modules)
}

#[test]
fn a_member_of_self_is_not_the_local_of_that_name() -> Result<(), String> {
    let modules = ["result", "value", "amount"].map(|name| {
        format!(
            "{HEAD}{STAND_IN}class TestA:\n    {name} = demo.fee(10)\n\n    def test_a(self):\n        {name} = fee(10)\n        assert {name} == self.{name}\n"
        )
    });
    all_read(false, &modules)?;
    // The hook is outside the test, so the test alone cannot show it.
    all_read(
        false,
        &[format!(
            "{HEAD}{STAND_IN}class TestA:\n    def setup_method(self):\n        self.result = demo.fee(10)\n\n    def test_a(self):\n        result = fee(10)\n        assert self.result == result\n"
        )],
    )
}

#[test]
fn an_f_string_reads_what_it_names() -> Result<(), String> {
    all_read(
        false,
        &[
            format!(
                "{HEAD}{STAND_IN}TOTAL = demo.fee(10)\n\n\ndef test_a():\n    got = fee(10)\n    assert f'{{TOTAL}}' == str(got)\n"
            ),
            format!(
                "{HEAD}{STAND_IN}def test_a():\n    got = fee(10)\n    assert f'{{demo.fee(10)}}' == str(got)\n"
            ),
        ],
    )
}

/// Code outside the test that names the stand-in for anything but a call can
/// give it the imported function; so can a call when it keeps state.
#[test]
fn a_stand_in_other_code_can_rewire_is_refused() -> Result<(), String> {
    let hooks = [
        "def setup_module():\n    fee.configure_mock(side_effect=demo.fee)\n\n\n",
        "def setup_function():\n    fee.side_effect = demo.fee\n\n\n",
        "@pytest.fixture(autouse=True)\ndef spy():\n    fee.configure_mock(side_effect=demo.fee)\n\n\n",
        "def wire(target):\n    target.side_effect = demo.fee\n\n\ndef test_first():\n    wire(fee)\n\n\n",
        "def wire():\n    fee.side_effect = demo.fee\n    return 1\n\n\ndef test_first():\n    assert wire()\n\n\n",
        "class TestB:\n    def setup_method(self):\n        self.wire()\n\n    def wire(self):\n        fee.side_effect = demo.fee\n\n\n",
        "class TestB:\n    def setup_method(self):\n        self.wire()\n\n    def wire(self):\n        fee(1).amount = demo.fee(10)\n\n\n",
        // One call of a mock hands back the object the next call does.
        "def test_first():\n    fee(1).amount = demo.fee(10)\n\n\n",
    ];
    let mut modules: Vec<String> = hooks
        .iter()
        .map(|hook| format!("{MOCKED}{hook}{BLIND}"))
        .collect();
    for (stand_in, first) in [
        (
            "class fee:\n    table = {}\n\n    def __new__(cls, x):\n        return cls.table['f'](x)\n\n\n",
            "fee.table.update(f=demo.fee)",
        ),
        (
            "def fee(x, box=[]):\n    box.append(x)\n    return box[0]\n\n\n",
            "fee(demo.fee(10))",
        ),
    ] {
        modules.push(format!(
            "{HEAD}{stand_in}def test_first():\n    {first}\n\n\n{BLIND}"
        ));
    }
    all_read(false, &modules)
}

/// A hook that names production code can check it around every test.
#[test]
fn a_hook_that_reaches_production_code_is_refused() -> Result<(), String> {
    let hooks = [
        "@pytest.fixture(autouse=True)\ndef same():\n    yield\n    assert demo.fee(10) == fee(10)\n\n\n",
        "def teardown_module():\n    assert demo.fee(10) == 30\n\n\n",
        "setup_module = demo.prepare\n\n\n",
        "assert demo.fee(10) == 30\n\n\n",
        "@pytest.fixture\ndef real():\n    demo.fee(10)\n\n\npytestmark = pytest.mark.usefixtures('real')\n\n\n",
    ];
    let modules: Vec<String> = hooks
        .iter()
        .map(|hook| format!("{HEAD}{STAND_IN}{hook}{BLIND}"))
        .collect();
    all_read(false, &modules)
}

/// A decorator or a base class of the test runs code the body never shows.
#[test]
fn a_wrapped_or_inheriting_test_is_refused() -> Result<(), String> {
    all_read(
        false,
        &[
            format!("{HEAD}{STAND_IN}@demo.checked\n{BLIND}"),
            format!(
                "{HEAD}{STAND_IN}class TestA(demo.Base):\n    def test_a(self):\n        got = fee(10)\n        assert got == 30\n"
            ),
        ],
    )
}
