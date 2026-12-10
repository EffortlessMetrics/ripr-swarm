//! A fixture, hook or setup the test runs under that replaces the owner keeps
//! the `mocked_module` limit, like an inline `monkeypatch.setattr`. Fixtures
//! that do not substitute anything, or that the test cannot reach, keep their
//! credit.

use super::fixtures_tests::workspace;
use super::*;
use std::path::Path;

const CALC: &str = "def price(x):\n    return x * 3\n";
const TEST: &str = "import calc\n\n\ndef test_p():\n    assert calc.price(3) == 6\n";
const PATCHING_BODY: &str = "    monkeypatch.setattr(calc, 'price', lambda x: x * 2)\n";

fn classify_price(files: &[(&str, &str)]) -> Result<Finding, String> {
    let mut all = vec![("calc.py", CALC)];
    all.extend_from_slice(files);
    let (owners, tests) = workspace(&all);
    classify_change(Path::new("calc.py"), 2, "    return x * 3", &owners, &tests)
        .ok_or_else(|| "the changed line must classify".to_string())
}

fn assert_mocked(files: &[(&str, &str)], case: &str) -> Result<(), String> {
    let finding = classify_price(files)?;
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MockedModule),
        "{case}: {:?}",
        finding.evidence
    );
    assert_ne!(finding.class, ExposureClass::Exposed, "{case}");
    Ok(())
}

fn assert_credited(files: &[(&str, &str)], case: &str) -> Result<(), String> {
    let finding = classify_price(files)?;
    assert_eq!(
        finding.static_limit_kind, None,
        "{case}: {:?}",
        finding.evidence
    );
    assert_eq!(finding.class, ExposureClass::Exposed, "{case}");
    Ok(())
}

fn autouse_fixture(body: &str) -> String {
    format!(
        "import calc\nimport pytest\n\n\n@pytest.fixture(autouse=True)\ndef _m(monkeypatch):\n{body}"
    )
}

#[test]
fn a_plain_test_with_no_fixture_keeps_its_credit() -> Result<(), String> {
    assert_credited(&[("tests/test_calc.py", TEST)], "positive control")
}

#[test]
fn an_autouse_conftest_fixture_that_patches_the_owner_keeps_the_limit() -> Result<(), String> {
    assert_mocked(
        &[
            ("tests/conftest.py", &autouse_fixture(PATCHING_BODY)),
            ("tests/test_calc.py", TEST),
        ],
        "autouse monkeypatch in conftest",
    )?;
    // A conftest higher up the directory chain reaches the test too.
    assert_mocked(
        &[
            ("conftest.py", &autouse_fixture(PATCHING_BODY)),
            ("tests/test_calc.py", TEST),
        ],
        "autouse monkeypatch in the root conftest",
    )
}

#[test]
fn an_autouse_fixture_in_the_test_module_keeps_the_limit() -> Result<(), String> {
    let test = format!("{}\n\n{TEST}", autouse_fixture(PATCHING_BODY));
    assert_mocked(&[("tests/test_calc.py", &test)], "autouse in module")
}

#[test]
fn a_requested_fixture_that_patches_keeps_the_limit_even_when_unused_in_the_body()
-> Result<(), String> {
    let test = format!(
        "import calc\nimport pytest\n\n\n@pytest.fixture\ndef pp(monkeypatch):\n{PATCHING_BODY}\n\ndef test_p(pp):\n    assert calc.price(3) == 6\n"
    );
    assert_mocked(&[("tests/test_calc.py", &test)], "requested by name")
}

#[test]
fn mock_library_forms_in_a_fixture_keep_the_limit() -> Result<(), String> {
    let bodies = [
        "def pp(mocker):\n    mocker.patch('calc.price', return_value=6)\n",
        "def pp():\n    with patch('calc.price', return_value=6):\n        yield\n",
        "def pp():\n    patcher = patch.object(calc, 'price', return_value=6)\n    patcher.start()\n    yield\n    patcher.stop()\n",
        "def pp():\n    setattr(calc, 'price', lambda x: x * 2)\n",
        "def pp():\n    calc.price = lambda x: x * 2\n",
    ];
    for body in bodies {
        let test = format!(
            "import calc\nimport pytest\nfrom unittest.mock import patch\n\n\n@pytest.fixture\n{body}\n\ndef test_p(pp):\n    assert calc.price(3) == 6\n"
        );
        assert_mocked(&[("tests/test_calc.py", &test)], body)?;
    }
    Ok(())
}

#[test]
fn a_fixture_reached_through_another_fixture_or_a_mark_keeps_the_limit() -> Result<(), String> {
    let conftest = format!(
        "import calc\nimport pytest\n\n\n@pytest.fixture\ndef stub(monkeypatch):\n{PATCHING_BODY}\n\n@pytest.fixture\ndef world(stub):\n    return 1\n"
    );
    let cases = [
        (
            "transitive request",
            "def test_p(world):\n    assert calc.price(3) == 6\n".to_string(),
        ),
        (
            "usefixtures on the test",
            "@pytest.mark.usefixtures('stub')\ndef test_p():\n    assert calc.price(3) == 6\n"
                .to_string(),
        ),
        (
            "usefixtures on the class",
            "@pytest.mark.usefixtures('stub')\nclass TestCalc:\n    def test_p(self):\n        assert calc.price(3) == 6\n"
                .to_string(),
        ),
        (
            "pytestmark usefixtures",
            "pytestmark = pytest.mark.usefixtures('stub')\n\n\ndef test_p():\n    assert calc.price(3) == 6\n"
                .to_string(),
        ),
        (
            "non-literal usefixtures",
            "NAMES = ('stub',)\n\n\n@pytest.mark.usefixtures(*NAMES)\ndef test_p():\n    assert calc.price(3) == 6\n"
                .to_string(),
        ),
    ];
    for (case, body) in cases {
        let test = format!("import calc\nimport pytest\n\n\n{body}");
        assert_mocked(
            &[
                ("tests/conftest.py", &conftest),
                ("tests/test_calc.py", &test),
            ],
            case,
        )?;
    }
    Ok(())
}

#[test]
fn unittest_setup_and_class_decorators_that_patch_keep_the_limit() -> Result<(), String> {
    let cases = [
        "import unittest\nfrom unittest.mock import patch\nimport calc\n\n\nclass T(unittest.TestCase):\n    def setUp(self):\n        self.patcher = patch('calc.price', return_value=6)\n        self.patcher.start()\n        self.addCleanup(self.patcher.stop)\n\n    def test_p(self):\n        self.assertEqual(calc.price(3), 6)\n",
        "import unittest\nfrom unittest.mock import patch\nimport calc\n\n\n@patch.object(calc, 'price', return_value=6)\nclass T(unittest.TestCase):\n    def test_p(self, _price):\n        self.assertEqual(calc.price(3), 6)\n",
        "import calc\n\n\nclass TestCalc:\n    def setup_method(self):\n        calc.price = lambda x: x * 2\n\n    def test_p(self):\n        assert calc.price(3) == 6\n",
    ];
    for test in cases {
        assert_mocked(&[("tests/test_calc.py", test)], test)?;
    }
    Ok(())
}

#[test]
fn conftest_hooks_and_module_setup_that_patch_keep_the_limit() -> Result<(), String> {
    let hook =
        "import calc\n\n\ndef pytest_runtest_setup(item):\n    calc.price = lambda x: x * 2\n";
    assert_mocked(
        &[("tests/conftest.py", hook), ("tests/test_calc.py", TEST)],
        "pytest_runtest_setup hook",
    )?;
    let module_setup = "import calc\n\n\ndef setup_module(module):\n    calc.price = lambda x: x * 2\n\n\ndef test_p():\n    assert calc.price(3) == 6\n";
    assert_mocked(&[("tests/test_calc.py", module_setup)], "setup_module")?;
    let top_level = "import calc\nfrom unittest.mock import patch\n\npatch('calc.price', return_value=6).start()\n\n\ndef test_p():\n    assert calc.price(3) == 6\n";
    assert_mocked(&[("tests/test_calc.py", top_level)], "top-level start")
}

#[test]
fn a_test_module_def_stand_in_assigned_at_top_level_is_not_ambient() -> Result<(), String> {
    // The stand-in is spelled in the test module (RIPR-SPEC-0108 keeps that
    // class); an unspelled value is still ambient.
    let spelled = "import calc\n\n\ndef fake(x):\n    return 0\n\n\ncalc.price = fake\n\n\ndef test_p():\n    assert calc.price(3) == 6\n";
    let finding = classify_price(&[("tests/test_calc.py", spelled)])?;
    assert_ne!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MockedModule),
        "{:?}",
        finding.evidence
    );
    let conftest = "import calc\n\n\ndef fake(x):\n    return 6\n\n\ncalc.price = fake\n";
    assert_mocked(
        &[
            ("tests/conftest.py", conftest),
            ("tests/test_calc.py", TEST),
        ],
        "conftest def stand-in",
    )?;
    let spaced = "import calc\nimport pytest\n\n\n@pytest.fixture(autouse=True)\ndef _m():\n    setattr (calc, 'price', lambda x: 6)\n";
    assert_mocked(
        &[("tests/conftest.py", spaced), ("tests/test_calc.py", TEST)],
        "spaced setattr call",
    )?;
    let unspelled = "import calc\nimport other\n\n\ncalc.price = other.fake\n\n\ndef test_p():\n    assert calc.price(3) == 6\n";
    assert_mocked(&[("tests/test_calc.py", unspelled)], "unspelled stand-in")
}

#[test]
fn fixtures_that_do_not_substitute_or_are_not_reachable_keep_their_credit() -> Result<(), String> {
    let env_only = "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef _env(monkeypatch):\n    monkeypatch.setenv('TZ', 'UTC')\n    monkeypatch.chdir('/')\n";
    assert_credited(
        &[
            ("tests/conftest.py", env_only),
            ("tests/test_calc.py", TEST),
        ],
        "autouse that only sets environment",
    )?;
    let patching_unrequested = format!(
        "import calc\nimport pytest\n\n\n@pytest.fixture\ndef stub(monkeypatch):\n{PATCHING_BODY}"
    );
    assert_credited(
        &[
            ("tests/conftest.py", &patching_unrequested),
            ("tests/test_calc.py", TEST),
        ],
        "patching fixture nobody requests",
    )?;
    assert_credited(
        &[
            ("other/conftest.py", &autouse_fixture(PATCHING_BODY)),
            ("tests/test_calc.py", TEST),
        ],
        "autouse conftest in an unrelated directory",
    )?;
    let other_class = format!(
        "import calc\nimport pytest\n\n\nclass TestOther:\n    @pytest.fixture(autouse=True)\n    def _m(self, monkeypatch):\n    {PATCHING_BODY}\n    def test_other(self):\n        assert True\n\n\nclass TestCalc:\n    def test_p(self):\n        assert calc.price(3) == 6\n"
    );
    assert_credited(
        &[("tests/test_calc.py", &other_class)],
        "class-scoped autouse of a sibling class",
    )?;
    let data = "import pytest\n\n\n@pytest.fixture\ndef rows():\n    return [1, 2, 3]\n";
    let uses_data =
        "import calc\n\n\ndef test_p(rows):\n    assert rows\n    assert calc.price(3) == 6\n";
    assert_credited(
        &[
            ("tests/conftest.py", data),
            ("tests/test_calc.py", uses_data),
        ],
        "data fixture",
    )
}

#[test]
fn a_conftest_pytestmark_usefixtures_reaches_tests_below_it() -> Result<(), String> {
    let conftest = format!(
        "import calc\nimport pytest\n\n\n@pytest.fixture\ndef stub(monkeypatch):\n{PATCHING_BODY}\n\npytestmark = pytest.mark.usefixtures('stub')\n"
    );
    assert_mocked(
        &[
            ("tests/conftest.py", &conftest),
            ("tests/test_calc.py", TEST),
        ],
        "conftest pytestmark usefixtures",
    )
}

#[test]
fn an_unread_chain_conftest_fails_closed() -> Result<(), String> {
    let (_, mut tests) = workspace(&[("calc.py", CALC), ("tests/test_calc.py", TEST)]);
    let scopes = BTreeMap::new();
    super::fixture_substitution::apply_fixture_substitution(&mut tests, &scopes, |_| false);
    assert!(
        tests
            .iter()
            .all(|t| !t.constant_rebinding.fixture_substitution)
    );
    super::fixture_substitution::apply_fixture_substitution(&mut tests, &scopes, |conftest| {
        conftest == Path::new("tests/conftest.py")
    });
    assert!(!tests.is_empty());
    assert!(
        tests
            .iter()
            .all(|t| t.constant_rebinding.fixture_substitution)
    );
    Ok(())
}

fn assert_setup_skip(files: &[(&str, &str)], case: &str) -> Result<(), String> {
    let finding = classify_price(files)?;
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::DecoratorIndirection),
        "{case}: {:?}",
        finding.evidence
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("skip raised in a fixture or setup hook")),
        "{case}: {:?}",
        finding.evidence
    );
    assert_ne!(finding.class, ExposureClass::Exposed, "{case}");
    Ok(())
}

const SKIP_TEST: &str =
    "import calc\nimport pytest\n\n\ndef test_p(backend):\n    assert calc.price(3) == 6\n";

fn fixture_file(body: &str) -> String {
    format!("import pytest\nimport unittest\n\n\n@pytest.fixture\ndef backend():\n{body}")
}

#[test]
fn a_requested_fixture_that_skips_controls_the_test() -> Result<(), String> {
    for body in [
        "    return pytest.importorskip('no_such_backend')\n",
        "    pytest.importorskip('no_such_backend')\n",
        "    mod = pytest.importorskip('no_such_backend')\n    return mod\n",
        "    pytest.skip('no backend')\n",
        "    raise unittest.SkipTest('no backend')\n",
        "    pytest.skip('no backend')\n    yield 1\n",
        // An earlier compound statement that cannot leave the hook, and a
        // nested definition whose return is not the hook's.
        "    if DEBUG:\n        print('gate')\n    pytest.skip('no backend')\n",
        "    def helper():\n        return 1\n    pytest.skip('no backend')\n",
        // A branch that raises errors the test instead of running it.
        "    for item in ITEMS:\n        if item:\n            raise ValueError(item)\n    pytest.skip('no backend')\n",
    ] {
        assert_setup_skip(
            &[
                ("tests/conftest.py", &fixture_file(body)),
                ("tests/test_calc.py", SKIP_TEST),
            ],
            body,
        )?;
    }
    Ok(())
}

#[test]
fn a_fixture_that_may_not_skip_keeps_the_credit() -> Result<(), String> {
    for body in [
        // Conditional, after the yield, after a return, or of a stdlib module.
        "    if not HAS:\n        pytest.skip('no backend')\n    return 1\n",
        "    yield 1\n    pytest.skip('teardown')\n",
        "    return 1\n    pytest.skip('dead')\n",
        "    return pytest.importorskip('json')\n",
        "    try:\n        import backend\n    except ImportError:\n        pytest.skip('no backend')\n    return 1\n",
        // An earlier branch that yields or returns hands control to the test
        // before the skip (#17964 review).
        "    if HAS:\n        yield 1\n        return\n    pytest.skip('no backend')\n",
        "    if HAS:\n        return 1\n    pytest.skip('no backend')\n",
        "    with ctx():\n        yield 1\n    pytest.skip('teardown')\n",
        "    try:\n        x = yield\n    finally:\n        pass\n    pytest.skip('teardown')\n",
        // A helper named like a skip is not the runner's skip.
        "    helpers.skip('no backend')\n    return 1\n",
    ] {
        assert_credited(
            &[
                ("tests/conftest.py", &fixture_file(body)),
                ("tests/test_calc.py", SKIP_TEST),
            ],
            body,
        )?;
    }
    // A skipping fixture the test does not request.
    assert_credited(
        &[
            (
                "tests/conftest.py",
                &fixture_file("    pytest.skip('no backend')\n"),
            ),
            ("tests/test_calc.py", TEST),
        ],
        "unrequested skipping fixture",
    )
}

#[test]
fn skipping_autouse_usefixtures_and_setup_hooks_control_the_test() -> Result<(), String> {
    let autouse = "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef _gate():\n    pytest.skip('no backend')\n";
    assert_setup_skip(
        &[("tests/conftest.py", autouse), ("tests/test_calc.py", TEST)],
        "autouse fixture in conftest",
    )?;
    let marked = "import calc\nimport pytest\n\n\n@pytest.fixture\ndef gate():\n    pytest.skip('no backend')\n\n\n@pytest.mark.usefixtures('gate')\ndef test_p():\n    assert calc.price(3) == 6\n";
    assert_setup_skip(&[("tests/test_calc.py", marked)], "usefixtures mark")?;
    let module_hook = "import calc\nimport pytest\n\n\ndef setup_module(module):\n    pytest.skip('no backend')\n\n\ndef test_p():\n    assert calc.price(3) == 6\n";
    assert_setup_skip(&[("tests/test_calc.py", module_hook)], "setup_module")?;
    let runtest_hook =
        "import pytest\n\n\ndef pytest_runtest_setup(item):\n    pytest.skip('no backend')\n";
    assert_setup_skip(
        &[
            ("tests/conftest.py", runtest_hook),
            ("tests/test_calc.py", TEST),
        ],
        "pytest_runtest_setup",
    )?;
    for hook in [
        "    def setup_method(self, method):\n        pytest.skip('no backend')\n",
        "    def setUp(self):\n        self.skipTest('no backend')\n",
        "    def setUp(self):\n        raise unittest.SkipTest('no backend')\n",
        "    @classmethod\n    def setUpClass(cls):\n        raise unittest.SkipTest('no backend')\n",
    ] {
        let source = format!(
            "import calc\nimport pytest\nimport unittest\n\n\nclass TestP(unittest.TestCase):\n{hook}\n    def test_p(self):\n        assert calc.price(3) == 6\n"
        );
        assert_setup_skip(&[("tests/test_calc.py", &source)], hook)?;
    }
    Ok(())
}

#[test]
fn a_skipping_hook_of_another_class_or_another_pytest_hook_keeps_the_credit() -> Result<(), String>
{
    let other_class = "import calc\nimport pytest\n\n\nclass TestOther:\n    def setup_method(self, method):\n        pytest.skip('no backend')\n\n    def test_o(self):\n        assert 1 == 1\n\n\nclass TestP:\n    def test_p(self):\n        assert calc.price(3) == 6\n";
    assert_credited(&[("tests/test_calc.py", other_class)], "another class")?;
    let other_hook = "import pytest\n\n\ndef pytest_configure(config):\n    pytest.skip('never')\n";
    assert_credited(
        &[
            ("tests/conftest.py", other_hook),
            ("tests/test_calc.py", TEST),
        ],
        "pytest_configure",
    )
}

const SKIPPING_CONFTEST: &str =
    "import pytest\n\n\n@pytest.fixture\ndef backend():\n    pytest.skip('x')\n";

#[test]
fn a_nearer_fixture_of_the_same_name_overrides_a_skipping_one() -> Result<(), String> {
    let module_override = "import calc\nimport pytest\n\n\n@pytest.fixture\ndef backend():\n    return 1\n\n\ndef test_p(backend):\n    assert calc.price(3) == 6\n";
    assert_credited(
        &[
            ("tests/conftest.py", SKIPPING_CONFTEST),
            ("tests/test_calc.py", module_override),
        ],
        "module fixture overrides conftest",
    )?;
    let class_override = "import calc\nimport pytest\n\n\nclass TestP:\n    @pytest.fixture\n    def backend(self):\n        return 1\n\n    def test_p(self, backend):\n        assert calc.price(3) == 6\n";
    assert_credited(
        &[
            ("tests/conftest.py", SKIPPING_CONFTEST),
            ("tests/test_calc.py", class_override),
        ],
        "class fixture overrides conftest",
    )?;
    // A later def of the same name in one file wins over an earlier one.
    let redefined = "import calc\nimport pytest\n\n\n@pytest.fixture\ndef backend():\n    pytest.skip('x')\n\n\n@pytest.fixture\ndef backend():\n    return 1\n\n\ndef test_p(backend):\n    assert calc.price(3) == 6\n";
    assert_credited(&[("tests/test_calc.py", redefined)], "later def wins")?;
    // A nearer conftest overrides a farther one.
    assert_credited(
        &[
            ("conftest.py", SKIPPING_CONFTEST),
            (
                "tests/conftest.py",
                "import pytest\n\n\n@pytest.fixture\ndef backend():\n    return 1\n",
            ),
            ("tests/test_calc.py", SKIP_TEST),
        ],
        "nearer conftest wins",
    )
}

#[test]
fn an_override_that_cannot_be_shown_to_replace_the_skip_keeps_the_control() -> Result<(), String> {
    // No override: the conftest skip still controls the test.
    assert_setup_skip(
        &[
            ("tests/conftest.py", SKIPPING_CONFTEST),
            ("tests/test_calc.py", SKIP_TEST),
        ],
        "no override",
    )?;
    // The override builds on the fixture it overrides.
    let builds_on = "import calc\nimport pytest\n\n\n@pytest.fixture\ndef backend(backend):\n    return backend\n\n\ndef test_p(backend):\n    assert calc.price(3) == 6\n";
    assert_setup_skip(
        &[
            ("tests/conftest.py", SKIPPING_CONFTEST),
            ("tests/test_calc.py", builds_on),
        ],
        "override requests its own name",
    )?;
    // A renamed def is not shown to be the `backend` fixture.
    let renamed = "import calc\nimport pytest\n\n\n@pytest.fixture(name='other')\ndef backend():\n    return 1\n\n\ndef test_p(backend):\n    assert calc.price(3) == 6\n";
    assert_setup_skip(
        &[
            ("tests/conftest.py", SKIPPING_CONFTEST),
            ("tests/test_calc.py", renamed),
        ],
        "renamed def",
    )?;
    // A class fixture of another class is out of reach.
    let other_class = "import calc\nimport pytest\n\n\nclass TestOther:\n    @pytest.fixture\n    def backend(self):\n        return 1\n\n\nclass TestP:\n    def test_p(self, backend):\n        assert calc.price(3) == 6\n";
    assert_setup_skip(
        &[
            ("tests/conftest.py", SKIPPING_CONFTEST),
            ("tests/test_calc.py", other_class),
        ],
        "other class override",
    )
}

#[test]
fn a_later_non_fixture_binding_of_the_override_name_keeps_the_control() -> Result<(), String> {
    for rebind in [
        "def backend():\n    return 2\n",
        "backend = 2\n",
        "from helpers import backend\n",
        "class backend:\n    pass\n",
        "if True:\n    backend = 2\n",
        "try:\n    from helpers import backend\nexcept ImportError:\n    backend = 2\n",
        "try:\n    pass\nexcept ImportError:\n    backend = 2\n",
        "try:\n    pass\nfinally:\n    backend = 2\n",
        "for backend in [2]:\n    pass\n",
        "import contextlib\nwith contextlib.nullcontext() as backend:\n    pass\n",
        "del backend\n",
        "(backend := 2)\n",
        "if True:\n    def backend():\n        return 2\n",
        "globals()['backend'] = 2\n",
        "from helpers import *\n",
        "while True:\n    backend = 2\n    break\n",
    ] {
        let source = format!(
            "import calc\nimport pytest\n\n\n@pytest.fixture\ndef backend():\n    return 1\n\n\n{rebind}\n\ndef test_p(backend):\n    assert calc.price(3) == 6\n"
        );
        assert_setup_skip(
            &[
                ("tests/conftest.py", SKIPPING_CONFTEST),
                ("tests/test_calc.py", &source),
            ],
            rebind,
        )?;
    }
    // A bare annotation binds nothing.
    let annotation = "import calc\nimport pytest\n\n\n@pytest.fixture\ndef backend():\n    return 1\n\n\nbackend: int\n\n\ndef test_p(backend):\n    assert calc.price(3) == 6\n";
    assert_credited(
        &[
            ("tests/conftest.py", SKIPPING_CONFTEST),
            ("tests/test_calc.py", annotation),
        ],
        "bare annotation",
    )?;
    // A binding before the fixture def does not rebind it.
    let before = "import calc\nimport pytest\n\nbackend = 2\n\n\n@pytest.fixture\ndef backend():\n    return 1\n\n\ndef test_p(backend):\n    assert calc.price(3) == 6\n";
    assert_credited(
        &[
            ("tests/conftest.py", SKIPPING_CONFTEST),
            ("tests/test_calc.py", before),
        ],
        "binding before the fixture",
    )?;
    // A class fixture rebound inside the class.
    let class_rebound = "import calc\nimport pytest\n\n\nclass TestP:\n    @pytest.fixture\n    def backend(self):\n        return 1\n\n    backend = 2\n\n    def test_p(self, backend):\n        assert calc.price(3) == 6\n";
    assert_setup_skip(
        &[
            ("tests/conftest.py", SKIPPING_CONFTEST),
            ("tests/test_calc.py", class_rebound),
        ],
        "class rebinding",
    )
}

#[test]
fn a_later_setup_hook_of_the_same_name_replaces_a_skipping_one() -> Result<(), String> {
    let redefined = "import calc\nimport pytest\n\n\ndef setup_module(module):\n    pytest.skip('x')\n\n\ndef setup_module(module):\n    pass\n\n\ndef test_p():\n    assert calc.price(3) == 6\n";
    assert_credited(&[("tests/test_calc.py", redefined)], "later setup_module")?;
    let reversed = "import calc\nimport pytest\n\n\ndef setup_module(module):\n    pass\n\n\ndef setup_module(module):\n    pytest.skip('x')\n\n\ndef test_p():\n    assert calc.price(3) == 6\n";
    assert_setup_skip(&[("tests/test_calc.py", reversed)], "skip is last")?;
    // A different hook name does not override.
    let other = "import calc\nimport pytest\n\n\ndef setup_module(module):\n    pytest.skip('x')\n\n\ndef setup_function(function):\n    pass\n\n\ndef test_p():\n    assert calc.price(3) == 6\n";
    assert_setup_skip(&[("tests/test_calc.py", other)], "other hook name")
}

#[test]
fn an_xfail_raised_by_a_fixture_or_hook_controls_the_test() -> Result<(), String> {
    for body in [
        "    pytest.xfail('x')\n",
        "    pytest.xfail('x')\n    return 1\n",
        "    return pytest.xfail('x')\n",
    ] {
        assert_setup_skip(
            &[
                ("tests/conftest.py", &fixture_file(body)),
                ("tests/test_calc.py", SKIP_TEST),
            ],
            body,
        )?;
    }
    let aliased = "import pytest as pt\n\n\n@pt.fixture\ndef backend():\n    pt.xfail('x')\n";
    assert_setup_skip(
        &[
            ("tests/conftest.py", aliased),
            ("tests/test_calc.py", SKIP_TEST),
        ],
        "aliased pytest",
    )?;
    let imported =
        "from pytest import xfail, fixture\n\n\n@fixture\ndef backend():\n    xfail('x')\n";
    assert_setup_skip(
        &[
            ("tests/conftest.py", imported),
            ("tests/test_calc.py", SKIP_TEST),
        ],
        "imported xfail",
    )?;
    // Not requested, or conditional, or a helper named xfail.
    assert_credited(
        &[
            (
                "tests/conftest.py",
                &fixture_file("    pytest.xfail('x')\n"),
            ),
            ("tests/test_calc.py", TEST),
        ],
        "unrequested xfail fixture",
    )?;
    assert_credited(
        &[
            (
                "tests/conftest.py",
                &fixture_file("    if not HAS:\n        pytest.xfail('x')\n    return 1\n"),
            ),
            ("tests/test_calc.py", SKIP_TEST),
        ],
        "conditional xfail",
    )?;
    assert_credited(
        &[
            (
                "tests/conftest.py",
                &fixture_file("    helpers.xfail('x')\n    return 1\n"),
            ),
            ("tests/test_calc.py", SKIP_TEST),
        ],
        "helper xfail",
    )?;
    // #18338 review: a generator fixture hands `42` to the asserting test at
    // its first suspension; an xfail after it runs only at teardown, so the
    // test body ran and keeps its credit.
    let consuming =
        "import calc\nimport pytest\n\n\ndef test_p(backend):\n    assert backend == 42\n    assert calc.price(3) == 6\n";
    for body in [
        "    result = yield from [42]\n    pytest.xfail('teardown')\n",
        "    result: int = yield 42\n    pytest.xfail('teardown')\n",
        "    total = 0\n    total += yield 42\n    pytest.xfail('teardown')\n",
        "    yield from [42]\n    pytest.xfail('teardown')\n",
    ] {
        assert_credited(
            &[
                ("tests/conftest.py", &fixture_file(body)),
                ("tests/test_calc.py", consuming),
            ],
            body,
        )?;
    }
    Ok(())
}
