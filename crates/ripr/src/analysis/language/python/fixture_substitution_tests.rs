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
            "LIMIT = 0\n\n\ndef limit(text):\n    return text\n\n\nclass Database:\n    def __init__(self):\n        self.open = True\n",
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
        "import sqlite3\n\nsqlite3.connect = None\n\n\ndef close(conn: sqlite3.Connection) -> None:\n    conn.close()\n",
        "def pytest_configure(config):\n    import sqlite3\n\n    real = sqlite3.connect = None\n",
        "import db\n\ndb.LIMIT, x = 1, 2\n",
        "import pytest\nimport smtplib\n\n\n@pytest.fixture(autouse=True)\ndef _no_mail():\n    real = smtplib.SMTP\n    smtplib.SMTP = None\n    yield\n    smtplib.SMTP = real\n",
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

/// A stored attribute can keep the test from running, or feed what it
/// compares with, wherever other code can read it (#21166). So can a second
/// store beside a harmless one.
#[test]
fn a_store_that_other_code_can_read_keeps_the_limit() -> Result<(), String> {
    let plain = KIND_TEST;
    let helper = "from db import want\nfrom utils import kind\n\n\ndef test_kind():\n    assert kind(\"int\") == want()\n";
    let own_helper = "import sqlite3\n\nfrom utils import kind\n\n\ndef want():\n    return sqlite3.connect(\"int\")\n\n\ndef test_kind():\n    assert kind(\"int\") == want()\n";
    let requested = "from utils import kind\n\n\ndef test_kind(mail):\n    assert kind(\"int\") == \"int\"\n    assert kind(\"text\") == \"str\"\n";
    let store = "import sqlite3\n\nsqlite3.connect = None\n";
    for (test, conftest) in [
        // A fixture asks another module whether to skip.
        (
            plain,
            "import db\nimport pytest\n\ndb.READY = False\n\n\n@pytest.fixture(autouse=True)\ndef _need():\n    if not db.ready():\n        pytest.skip(\"no db\")\n".to_string(),
        ),
        (
            plain,
            "import db\nimport pytest\nimport sqlite3\n\nsqlite3.connect = None\n\n\n@pytest.fixture(autouse=True)\ndef _need():\n    db.ready()\n".to_string(),
        ),
        // A fixture and a hook read it themselves.
        (
            plain,
            format!("{store}\n\ndef pytest_runtest_setup(item):\n    sqlite3.connect(\"x\")\n"),
        ),
        (
            plain,
            "import pytest\nimport sqlite3\n\nsqlite3.connect = None\nconnect = sqlite3.connect\n\n\n@pytest.fixture(autouse=True)\ndef _need():\n    connect(\"x\")\n".to_string(),
        ),
        // A lambda default and an `except` type run while the file loads.
        (
            plain,
            format!("{store}def close(conn: sqlite3.connect(\"x\")):\n    pass\n"),
        ),
        (
            plain,
            format!("{store}def run(code: exec):\n    pass\n"),
        ),
        (
            plain,
            format!("{store}cached = lambda conn=sqlite3.connect(\"x\"): conn\n"),
        ),
        (
            plain,
            format!("{store}try:\n    pass\nexcept sqlite3.connect(\"x\"):\n    pass\n"),
        ),
        // Another module may read the store in any way; a helper does.
        (plain, "import db\n\ndb.LIMIT = 1\n".to_string()),
        (helper, store.to_string()),
        (own_helper, store.to_string()),
        // A plugin's fixture may use it.
        (requested, store.to_string()),
        // A second store this read cannot see.
        (
            plain,
            format!("{store}import utils\n\nu = utils\nu.kind = str\n"),
        ),
        (
            plain,
            format!("{store}import utils\n\nvars(utils)[\"kind\"] = str\n"),
        ),
        (
            plain,
            format!("import pytest\n{store}\n\n@pytest.fixture(autouse=True)\ndef _m(request):\n    request.module.kind = str\n"),
        ),
        (
            plain,
            format!("import utils\n{store}\n\ndef put(m):\n    m.kind = str\n\n\nput(utils)\n"),
        ),
    ] {
        let finding = classify_kind(KIND, test, &conftest)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{conftest}\n{test}");
    }
    // The owner's file hands the test a function that uses it.
    let source =
        format!("import sqlite3\n\n\ndef want():\n    return sqlite3.connect(\"x\")\n\n\n{KIND}");
    let finding = classify_kind(&source, KIND_TEST, store)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// A store only the syntax read sees costs no credit unless the owner may
/// reach it (#21166). Pytest notices the edit in each row.
#[test]
fn a_store_in_a_hook_away_from_the_owner_keeps_the_credit() -> Result<(), String> {
    let source = format!("import os\n\n\ndef home():\n    return os.getcwd()\n\n\n{KIND}");
    let hook = |body: &str| {
        format!(
            "def pytest_configure(config):\n    import db, logging, sys, warnings\n\n    {body}\n"
        )
    };
    for conftest in [
        hook("db.LIMIT = 5"),
        hook("db.LIMIT, x = 5, 1"),
        hook("db.Database.close = None"),
        hook("sys.dont_write_bytecode = True"),
        hook("sys.path = [*sys.path, \"src\"]"),
        hook("warnings.showwarning = print"),
        hook("logging.raiseExceptions = False"),
        "def pytest_configure(config):\n    import utils\n\n    utils.home = str\n".to_string(),
        "def pytest_configure(config):\n    import os\n\n    os.getcwd = str\n".to_string(),
    ] {
        let finding = classify_kind(&source, KIND_TEST, &conftest)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{conftest}");
    }
    // The nearest stores that do meet it: a module and a library function it
    // uses, a function of its file it calls, and its own name.
    let uses = |import: &str, call: &str| {
        KIND.replace("def kind", &format!("{import}\n\n\ndef kind"))
            .replace("text.upper()", call)
    };
    for (source, store) in [
        (
            uses("from db import limit", "limit(text)"),
            "import db\n\n    db.LIMIT = 5",
        ),
        (
            uses("import os", "os.fspath(text)"),
            "import os\n\n    os.fspath = str",
        ),
        (
            uses("def norm(text):\n    return text.upper()", "norm(text)"),
            "import utils\n\n    utils.norm = str",
        ),
        (source, "import utils\n\n    utils.kind = str"),
    ] {
        let conftest = format!("def pytest_configure(config):\n    {store}\n");
        let finding = classify_kind(&source, KIND_TEST, &conftest)?;
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::MockedModule),
            "{conftest}"
        );
    }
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
    assert_mocked(&[("tests/test_calc.py", top_level)], "top-level start")?;
    // `import calc.rates` binds `calc`, so the write goes through it too
    // (#21435 review).
    let dotted = "import calc.rates\n\ncalc.price = lambda x: x * 2\n";
    assert_mocked(
        &[("tests/conftest.py", dotted), ("tests/test_calc.py", TEST)],
        "conftest write through a dotted import",
    )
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
        Some(StaticLimitKind::TestActivationUnresolved),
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
    // An `await` hands control to the event loop, not to the test.
    for body in [
        "    await connect()\n    pytest.skip('no backend')\n",
        "    if HAS:\n        await connect()\n    pytest.skip('no backend')\n",
    ] {
        let conftest = format!("import pytest\n\n\n@pytest.fixture\nasync def backend():\n{body}");
        assert_setup_skip(
            &[
                ("tests/conftest.py", &conftest),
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
        // A `yield` anywhere in a statement's own expressions (#18778 review).
        "    x = yield from gen()\n    pytest.skip('teardown')\n",
        "    x: int = yield 1\n    pytest.skip('teardown')\n",
        "    print((yield 1))\n    pytest.skip('teardown')\n",
        "    if (yield 1):\n        pass\n    pytest.skip('teardown')\n",
        "    pytest.skip((yield 1))\n",
        "    if HAS:\n        print((yield 1))\n    pytest.skip('no backend')\n",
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

/// #21610: other ways to write a skip that always runs.
#[test]
fn a_skip_nothing_can_swallow_controls_the_test() -> Result<(), String> {
    for body in [
        "    y: int = pytest.skip('no backend')\n",
        "    (y := pytest.skip('no backend'))\n",
        "    with contextlib.nullcontext():\n        pytest.skip('no backend')\n",
        "    with open(__file__) as text:\n        pytest.skip('no backend')\n",
        "    with contextlib.nullcontext():\n        raise unittest.SkipTest('no backend')\n",
        "    try:\n        pytest.skip('no backend')\n    finally:\n        print('done')\n",
        "    try:\n        connect()\n        pytest.skip('no backend')\n    finally:\n        pass\n",
        // Neither handler catches a skip.
        "    try:\n        pytest.skip('no backend')\n    except (ValueError, OSError):\n        pass\n",
        "    with contextlib.nullcontext():\n        try:\n            pytest.skip('no backend')\n        finally:\n            pass\n",
    ] {
        assert_setup_skip(
            &[
                ("tests/conftest.py", &region_file(body)),
                ("tests/test_calc.py", SKIP_TEST),
            ],
            body,
        )?;
    }
    Ok(())
}

#[test]
fn a_region_that_may_swallow_the_skip_keeps_the_credit() -> Result<(), String> {
    for body in [
        "    with contextlib.suppress(BaseException):\n        pytest.skip('no backend')\n",
        "    with contextlib.nullcontext(), contextlib.suppress(BaseException):\n        pytest.skip('no backend')\n",
        "    with pytest.raises(BaseException):\n        pytest.skip('no backend')\n",
        "    with swallow():\n        pytest.skip('no backend')\n",
        "    with contextlib.nullcontext():\n        yield 1\n        pytest.skip('teardown')\n",
        "    with contextlib.nullcontext():\n        return 1\n        pytest.skip('dead')\n",
        "    with contextlib.nullcontext():\n        if HAS:\n            pytest.skip('no backend')\n",
        "    try:\n        pytest.skip('no backend')\n    except BaseException:\n        pass\n",
        "    try:\n        pytest.skip('no backend')\n    except:\n        pass\n",
        "    try:\n        pytest.skip('no backend')\n    except (ValueError, pytest.skip.Exception):\n        pass\n",
        // `connect` raises into the handler, and the test runs.
        "    try:\n        connect()\n        pytest.skip('no backend')\n    except ValueError:\n        pass\n",
        // The `return` replaces the skip.
        "    try:\n        pytest.skip('no backend')\n    finally:\n        return 1\n",
        "    y = lambda: pytest.skip('no backend')\n",
        // The module may be installed.
        "    with contextlib.nullcontext():\n        pytest.importorskip('json')\n",
        "    y: object = pytest.importorskip('json')\n",
        // Building the reason raises into the handler, and so does a keyword
        // `skip` does not take.
        "    try:\n        pytest.skip(reason())\n    except ValueError:\n        pass\n",
        "    try:\n        pytest.skip('no backend', nope=1)\n    except TypeError:\n        pass\n",
    ] {
        assert_credited(
            &[
                ("tests/conftest.py", &region_file(body)),
                ("tests/test_calc.py", SKIP_TEST),
            ],
            body,
        )?;
    }
    Ok(())
}

/// The file, or the fixture, gives a name the region reads another meaning.
#[test]
fn a_rebound_name_in_a_region_keeps_the_credit() -> Result<(), String> {
    let caught =
        "    try:\n        pytest.skip('no backend')\n    except ValueError:\n        pass\n";
    let opened = "    with open('x'):\n        pytest.skip('no backend')\n";
    for (module, local, body) in [
        ("ValueError = BaseException\n", "", caught),
        ("from errors import ValueError\n", "", caught),
        ("", "    ValueError = BaseException\n", caught),
        (
            "def open(_path):\n    return contextlib.suppress(BaseException)\n",
            "",
            opened,
        ),
        ("from errors import *\n", "", caught),
        // A double stands in for the manager.
        (
            "",
            "    contextlib = doubles\n",
            "    with contextlib.nullcontext():\n        pytest.skip('no backend')\n",
        ),
    ] {
        let file = format!("{module}{}", region_file(&format!("{local}{body}")));
        assert_credited(
            &[
                ("tests/conftest.py", &file),
                ("tests/test_calc.py", SKIP_TEST),
            ],
            &file,
        )?;
    }
    Ok(())
}

fn region_file(body: &str) -> String {
    format!("import contextlib\n{}", fixture_file(body))
}

/// A fixture def named `gate` under `decorator`, with parameters `args`.
fn gate(decorator: &str, args: &str, body: &str) -> String {
    format!("@pytest.fixture{decorator}\ndef gate({args}):\n    {body}\n\n\n")
}

/// `source` as a method of a class body.
fn member(source: &str) -> String {
    source
        .replace("():", "(self):")
        .lines()
        .map(|line| match line {
            "" => "\n".to_string(),
            line => format!("    {line}\n"),
        })
        .collect()
}

const AUTO: &str = "(autouse=True)";
const SKIPS: &str = "pytest.skip('no backend')";
const RUNS: &str = "return None";
const PYTEST: &str = "import pytest\n\n\n";
const TEST_HEAD: &str = "import calc\nimport pytest\n\n\n";
const PLAIN_TEST: &str = "def test_p():\n    assert calc.price(3) == 6\n";
const GATE_TEST: &str = "def test_p(gate):\n    assert calc.price(3) == 6\n";
const CLASS_TEST: &str = "    def test_p(self):\n        assert calc.price(3) == 6\n";

/// The rows of the #18778 review: pytest runs the definition of a fixture
/// nearest to the test, so a skipping conftest fixture it replaces never runs.
#[test]
fn a_skipping_fixture_that_a_nearer_one_replaces_keeps_the_credit() -> Result<(), String> {
    let conftest = format!("{PYTEST}{}", gate(AUTO, "", SKIPS));
    let requested = format!("{PYTEST}{}", gate("", "", SKIPS));
    let renamed = format!("{PYTEST}{}", gate("(name='x', autouse=True)", "", SKIPS));
    for (case, conftest, module) in [
        (
            "autouse in the module",
            &conftest,
            format!("{}{PLAIN_TEST}", gate(AUTO, "", RUNS)),
        ),
        (
            "not autouse in the module",
            &conftest,
            format!("{}{PLAIN_TEST}", gate("", "", RUNS)),
        ),
        (
            "autouse in the class",
            &conftest,
            format!(
                "class TestP:\n{}{CLASS_TEST}",
                member(&gate(AUTO, "", RUNS))
            ),
        ),
        (
            "requested by parameter",
            &requested,
            format!("{}{GATE_TEST}", gate("", "", RUNS)),
        ),
        (
            "requested by usefixtures",
            &requested,
            format!(
                "{}@pytest.mark.usefixtures('gate')\n{PLAIN_TEST}",
                gate("", "", RUNS)
            ),
        ),
        (
            "both registered under another name",
            &renamed,
            format!("{}{PLAIN_TEST}", gate("(name='x', autouse=True)", "", RUNS)),
        ),
        (
            "replaced by a parametrize value",
            &conftest,
            format!("@pytest.mark.parametrize('gate', [1])\n{GATE_TEST}"),
        ),
        (
            "a unittest class",
            &conftest,
            format!(
                "import unittest\n\n\n{}class TestP(unittest.TestCase):\n{CLASS_TEST}",
                gate(AUTO, "", RUNS)
            ),
        ),
    ] {
        assert_credited(
            &[
                ("tests/conftest.py", conftest),
                ("tests/test_calc.py", &format!("{TEST_HEAD}{module}")),
            ],
            case,
        )?;
    }
    let nearer = format!("{PYTEST}{}", gate(AUTO, "", RUNS));
    let inner_request = format!("{TEST_HEAD}{}{PLAIN_TEST}", gate(AUTO, "gate", RUNS));
    for (case, module) in [
        ("replaced by a nearer conftest", TEST),
        // The module's `gate` asks for the nearer conftest's, which stops there.
        (
            "a request that ends at the nearer conftest",
            inner_request.as_str(),
        ),
    ] {
        assert_credited(
            &[
                ("conftest.py", &conftest),
                ("tests/conftest.py", &nearer),
                ("tests/test_calc.py", module),
            ],
            case,
        )?;
    }
    Ok(())
}

#[test]
fn a_skipping_fixture_that_still_runs_beside_an_override_controls_the_test() -> Result<(), String> {
    let conftest = format!("{PYTEST}{}", gate(AUTO, "", SKIPS));
    let quiet = format!("{PYTEST}{}", gate(AUTO, "", RUNS));
    let through = format!(
        "{PYTEST}{}@pytest.fixture\ndef mid(gate):\n    return None\n",
        gate("", "", SKIPS)
    );
    for (case, conftest, module) in [
        // The override is the one that skips.
        (
            "the override skips",
            &quiet,
            format!("{}{PLAIN_TEST}", gate(AUTO, "", SKIPS)),
        ),
        // An override that requests its own name runs the one it replaces.
        (
            "requests what it replaces",
            &conftest,
            format!("{}{PLAIN_TEST}", gate(AUTO, "gate", RUNS)),
        ),
        (
            "requests what it replaces through another fixture",
            &through,
            format!("{}{GATE_TEST}", gate("", "mid", RUNS)),
        ),
        (
            "fetches what it replaces at run time",
            &conftest,
            format!(
                "{}{PLAIN_TEST}",
                gate(AUTO, "request", "request.getfixturevalue('gate')")
            ),
        ),
        // `gate` is no longer a fixture when pytest collects the module.
        (
            "override deleted",
            &conftest,
            format!("{}del gate\n\n\n{PLAIN_TEST}", gate(AUTO, "", RUNS)),
        ),
        (
            "override rebound",
            &conftest,
            format!("{}gate = None\n\n\n{PLAIN_TEST}", gate(AUTO, "", RUNS)),
        ),
        (
            "override rebound by a def",
            &conftest,
            format!(
                "{}def gate():\n    return None\n\n\n{PLAIN_TEST}",
                gate(AUTO, "", RUNS)
            ),
        ),
        (
            "override rebound through global",
            &conftest,
            format!(
                "{}def drop():\n    global gate\n    gate = None\n\n\ndrop()\n\n\n{PLAIN_TEST}",
                gate(AUTO, "", RUNS)
            ),
        ),
        (
            "override wrapped",
            &conftest,
            format!(
                "def undo(f):\n    return None\n\n\n@undo\n{}{PLAIN_TEST}",
                gate(AUTO, "", RUNS)
            ),
        ),
        // Another class's fixture replaces nothing here.
        (
            "override in another class",
            &conftest,
            format!(
                "class TestOther:\n{}{PLAIN_TEST}",
                member(&gate(AUTO, "", RUNS))
            ),
        ),
        (
            "override in a class defined twice",
            &conftest,
            format!(
                "class TestP:\n{}    size = 1\n\n\nclass TestP:\n{CLASS_TEST}",
                member(&gate(AUTO, "", RUNS))
            ),
        ),
        (
            "indirect parametrize",
            &conftest,
            format!("@pytest.mark.parametrize('gate', [1], indirect=True)\n{GATE_TEST}"),
        ),
    ] {
        assert_setup_skip(
            &[
                ("tests/conftest.py", conftest),
                ("tests/test_calc.py", &format!("{TEST_HEAD}{module}")),
            ],
            case,
        )?;
    }
    // The nearer conftest is the one that skips.
    assert_setup_skip(
        &[
            ("conftest.py", &quiet),
            ("tests/conftest.py", &conftest),
            ("tests/test_calc.py", TEST),
        ],
        "the nearer conftest skips",
    )
}

/// The skipping fixture is replaced by one the read has, but a still nearer
/// scope may define the name in a way it does not read: no credit.
#[test]
fn an_unread_nearer_definition_does_not_let_an_override_give_credit() -> Result<(), String> {
    let conftest = format!("{PYTEST}{}", gate(AUTO, "", SKIPS));
    let override_there = format!("{PYTEST}{}", gate(AUTO, "", RUNS));
    let nested = member(&gate(AUTO, "", SKIPS)).replace("(self)", "()");
    for (case, module) in [
        ("import", format!("from h import gate\n\n\n{PLAIN_TEST}")),
        ("star import", format!("from h import *\n\n\n{PLAIN_TEST}")),
        ("under an if", format!("if True:\n{nested}\n{PLAIN_TEST}")),
        (
            "assigned",
            format!("gate = pytest.fixture(autouse=True)(make)\n\n\n{PLAIN_TEST}"),
        ),
        (
            "unknown decorator",
            format!("@fixture_like\ndef gate():\n    {SKIPS}\n\n\n{PLAIN_TEST}"),
        ),
        (
            "base class",
            format!("from h import Base\n\n\nclass TestP(Base):\n{CLASS_TEST}"),
        ),
    ] {
        assert_setup_skip(
            &[
                ("conftest.py", &conftest),
                ("tests/conftest.py", &override_there),
                ("tests/test_calc.py", &format!("{TEST_HEAD}{module}")),
            ],
            case,
        )?;
    }
    Ok(())
}

/// pytest runs `setup_module` only in a test module, `pytest_runtest_setup`
/// only in a conftest, and applies a `pytestmark` only where it is declared.
#[test]
fn a_hook_or_mark_in_a_file_pytest_does_not_read_it_from_keeps_the_credit() -> Result<(), String> {
    let module_hook = format!("{PYTEST}def setup_module():\n    {SKIPS}\n");
    let mark = format!(
        "{PYTEST}{}pytestmark = pytest.mark.usefixtures('gate')\n",
        gate("", "", SKIPS)
    );
    for (case, conftest) in [
        ("setup_module in a conftest", &module_hook),
        ("pytestmark in a conftest", &mark),
    ] {
        assert_credited(
            &[
                ("tests/conftest.py", conftest),
                ("tests/test_calc.py", TEST),
            ],
            case,
        )?;
    }
    let test_hook =
        format!("{TEST_HEAD}def pytest_runtest_setup():\n    {SKIPS}\n\n\n{PLAIN_TEST}");
    assert_credited(
        &[("tests/test_calc.py", &test_hook)],
        "pytest_runtest_setup in a test module",
    )
}

/// The second #18778 review: setup code that spells a skip pytest does not
/// raise before the test, each beside the same shape when it does.
#[test]
fn setup_code_that_only_looks_like_a_skip_keeps_the_credit() -> Result<(), String> {
    let importing = |call: &str| format!("{}{GATE_TEST}", gate("", "", call));
    let hooks = |first: &str, second: &str| {
        format!(
            "def setup_module():\n    {first}\n\n\ndef setup_module():\n    {second}\n\n\n{PLAIN_TEST}"
        )
    };
    let methods = |first: &str, second: &str| {
        format!(
            "class TestP:\n    def setup_method(self):\n        {first}\n\n    def setup_method(self):\n        {second}\n\n{CLASS_TEST}"
        )
    };
    let local = |body: &str| {
        format!(
            "from pytest import skip\n\n\n{}{GATE_TEST}",
            gate(
                "",
                "",
                &format!("def skip(reason):\n        {body}\n    skip('no backend')")
            )
        )
    };
    let guarded = |guard: &str| {
        importing(&format!(
            "match 0:\n        case _ if {guard}:\n            pass\n    {SKIPS}"
        ))
    };
    for (case, runs, skips) in [
        (
            "importorskip with a reason",
            importing("return pytest.importorskip('json', reason='needs JSON')"),
            importing("return pytest.importorskip('no_such', reason='needs it')"),
        ),
        (
            "importorskip of pytest",
            importing("pytest.importorskip('pytest')"),
            importing("pytest.importorskip('json', minversion='99')"),
        ),
        (
            "a module hook defined twice",
            hooks(SKIPS, "pass"),
            hooks("pass", SKIPS),
        ),
        (
            "a class hook defined twice",
            methods(SKIPS, "pass"),
            methods("pass", SKIPS),
        ),
        (
            "a function of the body named skip",
            local("pass"),
            local("pytest.skip(reason)"),
        ),
        (
            "a yield in a case guard",
            guarded("(yield 1)"),
            guarded("ready"),
        ),
    ] {
        assert_credited(
            &[("tests/test_calc.py", &format!("{TEST_HEAD}{runs}"))],
            case,
        )?;
        assert_setup_skip(
            &[("tests/test_calc.py", &format!("{TEST_HEAD}{skips}"))],
            case,
        )?;
    }
    Ok(())
}

/// An override that asks for another fixture runs the nearest definition of
/// that one too, so a replaced definition does not lead back to the skip.
#[test]
fn a_request_in_between_is_read_from_its_nearest_definition() -> Result<(), String> {
    let mid = |args: &str| format!("@pytest.fixture\ndef mid({args}):\n    return None\n\n\n");
    let conftest = format!("{PYTEST}{}{}", gate("", "", SKIPS), mid("gate"));
    let module = |args: &str| {
        format!(
            "{TEST_HEAD}{}{}{GATE_TEST}",
            mid(args),
            gate("", "mid", RUNS)
        )
    };
    assert_credited(
        &[
            ("tests/conftest.py", &conftest),
            ("tests/test_calc.py", &module("")),
        ],
        "the module's mid asks for nothing",
    )?;
    // The module's `mid` asks for the conftest's, which asks for `gate`.
    assert_setup_skip(
        &[
            ("tests/conftest.py", &conftest),
            ("tests/test_calc.py", &module("mid")),
        ],
        "the module's mid asks for the one it replaces",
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
    let consuming = "import calc\nimport pytest\n\n\ndef test_p(backend):\n    assert backend == 42\n    assert calc.price(3) == 6\n";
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

/// Each hook beside each kind of class, as pytest 9 runs it (#21955).
#[test]
fn a_setup_hook_that_nothing_calls_for_the_test_keeps_the_credit() -> Result<(), String> {
    const CLASSES: [(&str, &str); 3] = [
        ("pytest class", "TestP"),
        ("TestCase", "TestP(unittest.TestCase)"),
        ("other base", "TestP(Base)"),
    ];
    for (hook, runs) in [
        ("setup_method", [true, true, true]),
        ("setup_class", [true, true, true]),
        ("setUp", [false, true, true]),
        ("setUpClass", [false, true, true]),
        ("asyncSetUp", [false, false, true]),
        ("setUpTestData", [false, false, true]),
        ("setup", [false, false, false]),
    ] {
        for ((kind, class), runs) in CLASSES.into_iter().zip(runs) {
            let source = format!(
                "import calc\nimport pytest\nimport unittest\nfrom base import Base\n\n\nclass {class}:\n    def {hook}(self):\n        {SKIPS}\n\n    def test_p(self):\n        assert calc.price(3) == 6\n"
            );
            let files = [("tests/test_calc.py", source.as_str())];
            let label = format!("{hook} in a {kind}");
            if runs {
                assert_setup_skip(&files, &label)?;
            } else {
                assert_credited(&files, &label)?;
            }
        }
    }
    let in_class = "class TestP:\n    def test_p(self):\n        assert calc.price(3) == 6\n";
    for (hook, plain, method) in [
        ("setup_module", true, true),
        ("setUpModule", true, true),
        ("setup_function", true, false),
        ("setup", false, false),
        ("asyncSetUpModule", false, false),
    ] {
        for (test, runs) in [(PLAIN_TEST, plain), (in_class, method)] {
            let source = format!("{TEST_HEAD}def {hook}():\n    {SKIPS}\n\n\n{test}");
            let files = [("tests/test_calc.py", source.as_str())];
            let label = format!("{hook} before {test}");
            if runs {
                assert_setup_skip(&files, &label)?;
            } else {
                assert_credited(&files, &label)?;
            }
        }
    }
    Ok(())
}

/// A hook that pytest does not call itself still keeps the test from running
/// when another hook, a fixture, an alias or the test calls it (#21955).
#[test]
fn a_skipping_hook_that_the_file_names_elsewhere_still_controls_the_test() -> Result<(), String> {
    const CHECK: &str = "        assert calc.price(3) == 6\n";
    let own = format!("    def setUp(self):\n        {SKIPS}\n\n");
    let class = |members: &str, body: &str| {
        format!("{TEST_HEAD}class TestP:\n{own}{members}    def test_p(self):\n{body}{CHECK}")
    };
    let module =
        |rest: &str| format!("{TEST_HEAD}def setup():\n    {SKIPS}\n\n\n{rest}{PLAIN_TEST}");
    for (label, source) in [
        (
            "called by setup_method",
            class("    def setup_method(self):\n        self.setUp()\n\n", ""),
        ),
        (
            "aliased in the class",
            class("    setup_method = setUp\n\n", ""),
        ),
        (
            "called by an autouse fixture",
            class(
                "    @pytest.fixture(autouse=True)\n    def prepare(self):\n        self.setUp()\n\n",
                "",
            ),
        ),
        ("called by the test", class("", "        self.setUp()\n")),
        (
            "aliased in the module",
            module("setup_module = setup\n\n\n"),
        ),
        (
            "called by setup_module",
            module("def setup_module():\n    setup()\n\n\n"),
        ),
        (
            "setup_function called in a class",
            format!(
                "{TEST_HEAD}def setup_function():\n    {SKIPS}\n\n\nclass TestP:\n    def setup_method(self):\n        setup_function()\n\n    def test_p(self):\n{CHECK}"
            ),
        ),
        (
            "TestCase bound twice",
            format!(
                "{TEST_HEAD}from unittest import TestCase\nfrom asynctest import TestCase\n\n\nclass TestP(TestCase):\n    async def asyncSetUp(self):\n        {SKIPS}\n\n    def test_p(self):\n{CHECK}"
            ),
        ),
    ] {
        assert_setup_skip(&[("tests/test_calc.py", source.as_str())], label)?;
    }
    // Two classes that each define the hook do not call it.
    let source = format!(
        "{}\n\nclass TestQ:\n    def setUp(self):\n        self.rate = 1\n",
        class("", "")
    );
    assert_credited(&[("tests/test_calc.py", source.as_str())], "defined twice")
}

/// A conftest above the test may call the hook through the request (#21955).
#[test]
fn a_skipping_hook_that_a_conftest_names_still_controls_the_test() -> Result<(), String> {
    let class = format!(
        "{TEST_HEAD}class TestP:\n    def setUp(self):\n        {SKIPS}\n\n    def test_p(self):\n        assert calc.price(3) == 6\n"
    );
    let module = format!("{TEST_HEAD}def setup():\n    {SKIPS}\n\n\n{PLAIN_TEST}");
    let calling = |call: &str| {
        format!("import pytest\n\n\n@pytest.fixture(autouse=True)\ndef go(request):\n    {call}\n")
    };
    let instance = calling("request.instance.setUp()");
    for (label, conftest, source) in [
        ("beside the test", "tests/conftest.py", &class),
        ("at the root", "conftest.py", &class),
    ] {
        assert_setup_skip(
            &[(conftest, &instance), ("tests/test_calc.py", source)],
            label,
        )?;
    }
    assert_setup_skip(
        &[
            ("tests/conftest.py", &calling("request.module.setup()")),
            ("tests/test_calc.py", &module),
        ],
        "module hook",
    )?;
    for (label, path, conftest) in [
        (
            "another hook",
            "tests/conftest.py",
            calling("request.instance.setUpAll()"),
        ),
        (
            "a def of the same name",
            "tests/conftest.py",
            "def setUp():\n    return 1\n".to_string(),
        ),
        (
            "a conftest of another folder",
            "other/conftest.py",
            instance.clone(),
        ),
    ] {
        assert_credited(&[(path, &conftest), ("tests/test_calc.py", &class)], label)?;
    }
    // The conftest names a hook of another class only.
    let other = format!(
        "{TEST_HEAD}class TestQ:\n    def setUp(self):\n        {SKIPS}\n\n\nclass TestP:\n    def test_p(self):\n        assert calc.price(3) == 6\n"
    );
    assert_credited(
        &[
            ("tests/conftest.py", &instance),
            ("tests/test_calc.py", &other),
        ],
        "a hook of another class",
    )
}
