#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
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

const KIND: &str = "def kind(text):\n    text = text.upper().strip()\n    if \"INT\" in text:\n        return \"int\"\n    return \"str\"\n";
const KIND_TEST: &str = "from utils import kind\n\n\ndef test_kind():\n    assert kind(\"int\") == \"int\"\n    assert kind(\"text\") == \"str\"\n";

/// The `if` of `kind` was `"INX" in text`.
fn classify_kind(source: &str, test: &str, conftest: &str) -> Result<Finding, String> {
    let (owners, tests) = workspace(&[
        ("utils.py", source),
        (
            "db.py",
            "class Database:\n    def __init__(self):\n        self.open = True\n",
        ),
        ("tests/conftest.py", conftest),
        ("tests/test_utils.py", test),
    ]);
    let new = "    if \"INT\" in text:";
    let line = source
        .lines()
        .position(|line| line == new)
        .ok_or_else(|| "the changed line is in the source".to_string())?;
    classify::classify_change_with_source(
        Path::new("utils.py"),
        line + 1,
        new,
        Some("    if \"INX\" in text:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "the changed line must classify".to_string())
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

/// The body's patch cannot reach the owner, and the fixture replaces it: the
/// readings that clear a harmless body patch do not cover the fixture
/// (#20841).
#[test]
fn a_harmless_body_patch_does_not_clear_a_substituting_fixture() -> Result<(), String> {
    let conftest = autouse_fixture(PATCHING_BODY);
    let test = "from unittest.mock import patch\n\nimport calc\n\n\ndef test_p():\n    with patch(\"os.getcwd\", return_value=\"/x\"):\n        assert calc.price(3) == 6\n";
    let read = |files: &[(&str, &str)]| {
        let mut all = vec![("calc.py", CALC)];
        all.extend_from_slice(files);
        let (owners, tests) = workspace(&all);
        classify::classify_change_with_source(
            Path::new("calc.py"),
            2,
            "    return x * 3",
            Some("    return x * 2"),
            &owners,
            &tests,
            Some(CALC),
        )
        .ok_or_else(|| "the changed line must classify".to_string())
    };
    let replaced = read(&[
        ("tests/conftest.py", &conftest),
        ("tests/test_calc.py", test),
    ])?;
    assert_eq!(
        replaced.static_limit_kind,
        Some(StaticLimitKind::MockedModule)
    );
    assert_ne!(replaced.class, ExposureClass::Exposed);
    // Without the fixture the same patch keeps its credit (#9098).
    let plain = read(&[("tests/test_calc.py", test)])?;
    assert_eq!(plain.static_limit_kind, None, "{:?}", plain.evidence);
    assert_eq!(plain.class, ExposureClass::Exposed);
    Ok(())
}

/// `conftest.py` replaces an attribute that `kind` and its test cannot reach
/// (#20401). Each row was run with pytest before and after the edit: the
/// credited rows notice it.
#[test]
fn an_attribute_store_the_owner_cannot_reach_keeps_its_credit() -> Result<(), String> {
    for conftest in [
        "import sqlite3\n\n\ndef pytest_configure(config):\n    real = sqlite3.connect\n\n    def logging(*args, **kwargs):\n        return real(*args, **kwargs)\n\n    sqlite3.connect = logging\n",
        "import sqlite3\n\nsqlite3.connect = None\n",
        "def pytest_configure(config):\n    import sqlite3\n\n    real = sqlite3.connect = None\n",
        "import db\n\ndb.LIMIT, x = 1, 2\n",
        "import pytest\nfrom db import Database\n\n\n@pytest.fixture(autouse=True)\ndef _track():\n    real = Database.__init__\n    Database.__init__ = lambda self: real(self)\n    yield\n    Database.__init__ = real\n",
    ] {
        let finding = classify_kind(KIND, KIND_TEST, conftest)?;
        assert_eq!(finding.static_limit_kind, None, "{conftest}");
        assert_eq!(finding.class, ExposureClass::Exposed, "{conftest}");
    }
    Ok(())
}

#[test]
fn an_attribute_store_the_owner_may_reach_keeps_the_limit() -> Result<(), String> {
    let helper = "def norm(text):\n    return text.upper()\n\n\ndef kind(text):\n    text = norm(text)\n    if \"INT\" in text:\n        return \"int\"\n    return \"str\"\n";
    let imported = "import sqlite3\n\n\ndef kind(text):\n    sqlite3.connect(text)\n    if \"INT\" in text:\n        return \"int\"\n    return \"str\"\n";
    for (source, conftest) in [
        // The owner, a function it calls, and a builtin it calls.
        (KIND, "import utils\n\nutils.kind = lambda text: \"int\"\n"),
        (
            helper,
            "import utils\n\nutils.norm = lambda text: \"INT\"\n",
        ),
        (KIND, "import utils\n\nutils.len = lambda text: 0\n"),
        // The owner under another name.
        (
            KIND,
            "from utils import kind as k\n\nk.__code__ = (lambda text: \"int\").__code__\n",
        ),
        // The module the test imports.
        (KIND, "import pkg\n\npkg.utils = None\n"),
        // The owner leaves its file.
        (imported, "import sqlite3\n\nsqlite3.connect = print\n"),
        // The store in another form (#21099).
        (
            KIND,
            "def pytest_configure(config):\n    import utils\n\n    utils.kind = str\n",
        ),
        (
            KIND,
            "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef _stand_in():\n    from pkg import calc\n    import utils as u\n\n    calc.x = 1\n    u.kind = str\n    yield\n",
        ),
        (KIND, "import utils\n\nutils.kind, x = str, 1\n"),
        (KIND, "import utils\n\n[x, *utils.kind] = 1, str\n"),
        (KIND, "import utils\n\nx = utils.kind = str\n"),
        (KIND, "import utils\n\nutils.kind: object = str\n"),
        (
            KIND,
            "try:\n    import utils\n\n    utils.kind = str\nexcept ImportError:\n    pass\n",
        ),
        (KIND, "import utils\n\nfor utils.kind in [str]:\n    pass\n"),
        (
            KIND,
            "import contextlib\nimport sqlite3\nimport utils\n\nsqlite3.connect = None\nwith contextlib.nullcontext(str) as utils.kind:\n    pass\n",
        ),
        (
            KIND,
            "import sqlite3\nimport utils\n\nsqlite3.connect = None\nfor x, utils.kind in [(1, str)]:\n    pass\n",
        ),
        // What imports, runs or reports the test.
        (KIND, "import sys\n\nsys.meta_path = []\n"),
        (KIND, "import builtins\n\nbuiltins.__import__ = None\n"),
        (
            KIND,
            "import pytest\n\npytest.Function.runtest = lambda self: None\n",
        ),
        (
            KIND,
            "from unittest.case import _Outcome\n\n_Outcome.testPartExecutor = None\n",
        ),
        (
            KIND,
            "import importlib.machinery\n\nimportlib.machinery.SourceFileLoader.get_code = None\n",
        ),
        (KIND, "import pluggy\n\npluggy.HookCaller = None\n"),
        (KIND, "import requests\n\nrequests.get = None\n"),
        (KIND, "import utils\n\nutils.__class__ = type(utils)\n"),
        (KIND, "import db\n\ndb.sys.meta_path = []\n"),
        (KIND, "from db import sys\n\nsys.meta_path = []\n"),
        (KIND, "import db\n\ndb.pytest_pyfunc_call = bool\n"),
        (KIND, "from db import Database\n\nDatabase.runtest = bool\n"),
        (
            KIND,
            "import sqlite3\nimport sys as sqlite3\n\nsqlite3.meta_path = []\n",
        ),
        // Another substitution beside the store.
        (
            KIND,
            "import sqlite3\nimport utils\n\nsqlite3.connect = None\nsetattr(utils, \"kind\", None)\n",
        ),
    ] {
        let finding = classify_kind(source, KIND_TEST, conftest)?;
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::MockedModule),
            "{conftest}"
        );
        assert_ne!(finding.class, ExposureClass::Exposed, "{conftest}");
    }
    // The class that runs the test inherits from the class the store changes.
    let in_class = "from db import Database\nfrom utils import kind\n\n\nclass TestKind(Database):\n    def test_kind(self):\n        assert kind(\"int\") == \"int\"\n        assert kind(\"text\") == \"str\"\n";
    let finding = classify_kind(
        KIND,
        in_class,
        "from db import Database\n\nDatabase._callTestMethod = print\n",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    // What the test itself uses to compare.
    let compares = "import sqlite3\n\nfrom utils import kind\n\n\ndef test_kind():\n    assert kind(\"int\") == sqlite3.threadsafety\n";
    let finding = classify_kind(
        KIND,
        compares,
        "import sqlite3\n\nsqlite3.threadsafety = \"int\"\n",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn the_limit_names_the_conftest_line_that_stores() -> Result<(), String> {
    let finding = classify_kind(
        KIND,
        KIND_TEST,
        "import utils\n\n\ndef pytest_configure(config):\n    utils.kind = str\n",
    )?;
    let missing = finding.missing.join("\n");
    assert!(
        missing.contains("`tests/conftest.py:5` replaces `utils.kind`"),
        "{missing}"
    );
    Ok(())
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
