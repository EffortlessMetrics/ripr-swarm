#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A conftest fixture that returns a fresh literal-built instance of the
//! method owner's class resolves the `unresolved_pytest_fixture` limit
//! (#9619, `py-fixtures-deposit`). Every other fixture shape, and any way the
//! instance can differ from the inlined construction, keeps the limit.

use super::fixtures::{attach_fixture_defs, mark_isolated_fixture_defs, side_effects_of};
use super::fixtures_tests::workspace;
use super::source_facts::extract_source_facts;
use super::source_utils::is_test_file;
use super::*;
use std::collections::BTreeMap;
use std::path::Path;

const SHOP: &str = "class Account:\n    def __init__(self, balance):\n        self.balance = balance\n\n    def deposit(self, amount):\n        self.balance += amount\n\n    def close(self):\n        self.balance = 0\n\n\nclass Ledger:\n    def __init__(self, balance):\n        self.balance = balance\n";

const CONFTEST: &str = "import pytest\n\nfrom shop import Account\n\n\n@pytest.fixture\ndef account():\n    return Account(100)\n";

const TEST: &str = "def test_deposit_through_fixture(account):\n    account.deposit(50)\n    assert account.balance == 150\n";

const INLINED: &str = "from shop import Account\n\n\ndef test_deposit_inline():\n    account = Account(100)\n    account.deposit(50)\n    assert account.balance == 150\n";

fn classify_deposit(files: &[(&str, &str)]) -> Result<Finding, String> {
    let (owners, tests) = workspace(files);
    classify_change(
        Path::new("shop/__init__.py"),
        6,
        "        self.balance = self.balance + amount",
        &owners,
        &tests,
    )
    .ok_or_else(|| "the changed deposit line must classify".to_string())
}

fn with_conftest(conftest: &str) -> Result<Finding, String> {
    with_files(conftest, TEST)
}

fn with_files(conftest: &str, test: &str) -> Result<Finding, String> {
    classify_deposit(&[
        ("shop/__init__.py", SHOP),
        ("tests/conftest.py", conftest),
        ("tests/test_shop.py", test),
    ])
}

fn assert_fixture_limited(finding: &Finding, case: &str) {
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{case}");
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::UnresolvedPytestFixture),
        "{case}"
    );
}

#[test]
fn the_inlined_construction_is_exposed() -> Result<(), String> {
    let finding = classify_deposit(&[("shop/__init__.py", SHOP), ("tests/test_shop.py", INLINED)])?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// #14141 review, the test-side twin of the fixture reader: pytest's fixture
/// argument reader skips a positional-only parameter of a test as it does for
/// a fixture. A test declared `def test_deposit_through_fixture(account, /)`
/// never has the fixture injected, so the fixture resolves no limit there.
#[test]
fn a_positional_only_test_parameter_is_not_a_fixture_request() -> Result<(), String> {
    let positional_only = TEST.replace(
        "test_deposit_through_fixture(account)",
        "test_deposit_through_fixture(account, /)",
    );
    assert_fixture_limited(
        &with_files(CONFTEST, &positional_only)?,
        "a positional-only test parameter",
    );
    // Control: a keyword-only parameter is injected like an ordinary one.
    let keyword_only = TEST.replace(
        "test_deposit_through_fixture(account)",
        "test_deposit_through_fixture(*, account)",
    );
    let finding = with_files(CONFTEST, &keyword_only)?;
    assert_eq!(finding.static_limit_kind, None, "{finding:?}");
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_literal_owner_instance_fixture_reads_like_the_inlined_construction() -> Result<(), String> {
    let finding = with_conftest(CONFTEST)?;
    assert_eq!(finding.static_limit_kind, None);
    assert_eq!(finding.class, ExposureClass::Exposed);
    // A docstring, `@pytest.fixture()` and literal keywords keep the shape.
    let variant = CONFTEST
        .replace("@pytest.fixture\n", "@pytest.fixture()\n")
        .replace(
            "    return Account(100)",
            "    \"\"\"A fresh account.\"\"\"\n    return Account(balance=100)",
        );
    assert_eq!(with_conftest(&variant)?.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_display_of_literals_is_a_literal_fixture_argument() -> Result<(), String> {
    // `Cart([3, 4])` builds an equal fresh value on every call, like the
    // inlined construction: a display names no variable and calls nothing.
    for argument in [
        "[100]",
        "(100, 50)",
        "[]",
        "{\"start\": 100}",
        "{1, 2}",
        "[(1, \"a\"), [-2]]",
        "balance=[100]",
    ] {
        let conftest = CONFTEST.replace("Account(100)", &format!("Account({argument})"));
        let finding = with_conftest(&conftest)?;
        assert_eq!(finding.static_limit_kind, None, "{argument}");
        assert_eq!(finding.class, ExposureClass::Exposed, "{argument}");
    }
    Ok(())
}

#[test]
fn a_display_that_names_or_calls_something_keeps_the_limit() -> Result<(), String> {
    for argument in [
        "[START]",
        "[100, START]",
        "(START,)",
        "{\"start\": START}",
        "{START: 100}",
        "[*BASE]",
        "{**BASE}",
        "[n for n in (100,)]",
        "list((100,))",
        "[[START]]",
        "[make()]",
        "balance=[START]",
    ] {
        let conftest = CONFTEST.replace("Account(100)", &format!("Account({argument})"));
        assert_fixture_limited(&with_conftest(&conftest)?, argument);
    }
    Ok(())
}

#[test]
fn a_same_module_literal_fixture_is_resolved_too() -> Result<(), String> {
    let test = format!(
        "import pytest\n\nfrom shop import Account\n\n\n@pytest.fixture\ndef account():\n    return Account(100)\n\n\n{TEST}"
    );
    let finding = classify_deposit(&[("shop/__init__.py", SHOP), ("tests/test_shop.py", &test)])?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn fixture_shapes_other_than_a_bare_literal_construction_keep_the_limit() -> Result<(), String> {
    let cases = [
        (
            "yield",
            CONFTEST.replace("    return Account(100)", "    yield Account(100)"),
        ),
        (
            "extra statements",
            CONFTEST.replace(
                "    return Account(100)",
                "    account = Account(100)\n    account.deposit(1)\n    return account",
            ),
        ),
        (
            "fixture parameter",
            CONFTEST.replace("def account():", "def account(request):"),
        ),
        (
            "module scope",
            CONFTEST.replace("@pytest.fixture\n", "@pytest.fixture(scope=\"module\")\n"),
        ),
        (
            "params",
            CONFTEST.replace("@pytest.fixture\n", "@pytest.fixture(params=[1, 2])\n"),
        ),
        (
            "second decorator",
            CONFTEST.replace("@pytest.fixture\n", "@pytest.fixture\n@functools.cache\n"),
        ),
        (
            "async",
            CONFTEST.replace("def account():", "async def account():"),
        ),
        (
            "non-literal argument",
            CONFTEST.replace("    return Account(100)", "    return Account(START)"),
        ),
        (
            "starred argument",
            CONFTEST.replace("    return Account(100)", "    return Account(*[100])"),
        ),
        (
            "different class",
            CONFTEST
                .replace("from shop import Account", "from shop import Ledger")
                .replace("Account(100)", "Ledger(100)"),
        ),
        (
            "class from another module",
            CONFTEST.replace("from shop import Account", "from bank import Account"),
        ),
        (
            "renamed import",
            CONFTEST
                .replace(
                    "from shop import Account",
                    "from shop import Account as Acct",
                )
                .replace("Account(100)", "Acct(100)"),
        ),
        (
            "class rebound after the import",
            CONFTEST.replace(
                "from shop import Account\n",
                "from shop import Account\n\n\nclass Account:\n    pass\n",
            ),
        ),
        (
            "fixture name rebound",
            format!("{CONFTEST}\n\naccount = None\n"),
        ),
        (
            "star import",
            CONFTEST.replace("import pytest\n", "import pytest\nfrom helpers import *\n"),
        ),
        (
            "pytest_plugins",
            format!("pytest_plugins = [\"bank_plugin\"]\n{CONFTEST}"),
        ),
    ];
    for (case, conftest) in cases {
        assert_fixture_limited(&with_conftest(&conftest)?, case);
    }
    Ok(())
}

#[test]
fn another_fixture_or_hook_that_names_the_fixture_keeps_the_limit() -> Result<(), String> {
    let cases = [
        (
            "autouse fixture that deposits",
            format!(
                "{CONFTEST}\n\n@pytest.fixture(autouse=True)\ndef primed(account):\n    account.deposit(1)\n"
            ),
        ),
        (
            "renamed fixture that deposits",
            format!(
                "{CONFTEST}\n\n@pytest.fixture(name=\"primed\", autouse=True)\ndef _primed(account):\n    account.deposit(1)\n"
            ),
        ),
        (
            "getfixturevalue by string",
            format!(
                "{CONFTEST}\n\n@pytest.fixture(autouse=True)\ndef primed(request):\n    request.getfixturevalue(\"account\").deposit(1)\n"
            ),
        ),
        (
            "hook that reaches the funcarg",
            format!(
                "{CONFTEST}\n\ndef pytest_runtest_call(item):\n    item.funcargs[\"account\"].deposit(1)\n"
            ),
        ),
    ];
    for (case, conftest) in cases {
        assert_fixture_limited(&with_conftest(&conftest)?, case);
    }
    // The same interference from a conftest further up the chain.
    let upper = "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef primed(account):\n    account.deposit(1)\n";
    let finding = classify_deposit(&[
        ("shop/__init__.py", SHOP),
        ("conftest.py", upper),
        ("tests/conftest.py", CONFTEST),
        ("tests/test_shop.py", TEST),
    ])?;
    assert_fixture_limited(&finding, "upper conftest autouse fixture");
    Ok(())
}

#[test]
fn a_test_that_does_not_read_the_fixture_as_built_keeps_the_limit() -> Result<(), String> {
    let cases = [
        (
            "test rebinds the parameter",
            TEST.replace(
                "    account.deposit(50)",
                "    account = make_account()\n    account.deposit(50)",
            ),
        ),
        (
            "test module binds the name",
            format!("from helpers import account\n\n\n{TEST}"),
        ),
        (
            "defaulted parameter",
            TEST.replace("(account):", "(account=Account(0)):"),
        ),
        (
            "class-level test",
            "class TestShop:\n    def test_deposit_through_fixture(self, account):\n        account.deposit(50)\n        assert account.balance == 150\n".to_string(),
        ),
    ];
    for (case, test) in cases {
        assert_fixture_limited(&with_files(CONFTEST, &test)?, case);
    }
    Ok(())
}

fn assert_all_limited(cases: &[(&str, String, String)]) -> Result<(), String> {
    for (case, conftest, test) in cases {
        assert_fixture_limited(&with_files(conftest, test)?, case);
    }
    Ok(())
}

#[test]
fn a_nearer_binding_of_the_fixture_name_keeps_the_limit() -> Result<(), String> {
    // pytest takes the nearest definition; an import, an assignment or a
    // renamed `name="account"` def that `resolve` does not record still wins.
    let nearer = |unit_conftest: &str| {
        classify_deposit(&[
            ("shop/__init__.py", SHOP),
            ("tests/conftest.py", CONFTEST),
            ("tests/unit/conftest.py", unit_conftest),
            ("tests/unit/test_shop.py", TEST),
        ])
    };
    for (case, unit_conftest) in [
        ("nearer conftest import", "from helpers.fx import account\n"),
        (
            "nearer conftest assignment",
            "import helpers\n\naccount = helpers.stub_fixture\n",
        ),
        (
            "nearer renamed override",
            "import pytest\n\n\n@pytest.fixture(name=\"account\")\ndef _stub():\n    return StubAccount()\n",
        ),
    ] {
        assert_fixture_limited(&nearer(unit_conftest)?, case);
    }
    // The control: an unrelated nearer conftest leaves the fixture resolved.
    let control =
        nearer("import pytest\n\n\n@pytest.fixture\ndef ledger_name():\n    return \"main\"\n")?;
    assert_eq!(control.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_override_or_parametrize_in_the_test_module_keeps_the_limit() -> Result<(), String> {
    assert_all_limited(&[
        (
            "renamed override in the test module",
            CONFTEST.to_string(),
            format!(
                "import pytest\n\n\n@pytest.fixture(name=\"account\")\ndef _stub():\n    return StubAccount()\n\n\n{TEST}"
            ),
        ),
        (
            "renamed override later in the same conftest",
            format!(
                "{CONFTEST}\n\n@pytest.fixture(name=\"account\")\ndef _stub():\n    return StubAccount()\n"
            ),
            TEST.to_string(),
        ),
        (
            "module pytestmark parametrize",
            CONFTEST.to_string(),
            format!(
                "import pytest\n\npytestmark = pytest.mark.parametrize(\"account\", [None])\n\n\n{TEST}"
            ),
        ),
        (
            "imported fixture in the test module",
            CONFTEST.to_string(),
            format!("from helpers import primed\n\n\n{TEST}"),
        ),
        (
            "star import in the test module",
            CONFTEST.to_string(),
            format!("from helpers import *\n\n\n{TEST}"),
        ),
        (
            "custom decorator on the test",
            CONFTEST.to_string(),
            format!("from helpers import swap\n\n\n@swap\n{TEST}"),
        ),
    ])
}

#[test]
fn a_fixture_or_hook_that_reaches_every_value_keeps_the_limit() -> Result<(), String> {
    let cases = [
        (
            "hook over every funcarg",
            "def pytest_runtest_call(item):\n    for value in item.funcargs.values():\n        value.deposit(1)\n",
        ),
        (
            "fixture setup hook",
            "def pytest_fixture_setup(fixturedef, request):\n    return None\n",
        ),
        (
            "autouse fixture over every requested name",
            "@pytest.fixture(autouse=True)\ndef primed(request):\n    for name in request.fixturenames:\n        request.getfixturevalue(name)\n",
        ),
        (
            "global rebinding of the class",
            "def configure():\n    global Account\n    Account = object\n",
        ),
        (
            "imported autouse fixture",
            "from helpers.autouse import primed\n",
        ),
    ];
    for (case, extra) in cases {
        assert_fixture_limited(&with_conftest(&format!("{CONFTEST}\n\n{extra}"))?, case);
    }
    // The same from a conftest further up the chain, and from an upper
    // conftest that only declares plugins or star-imports.
    for (case, upper) in [
        ("upper hook", "def pytest_runtest_call(item):\n    pass\n"),
        (
            "upper pytest_plugins",
            "pytest_plugins = [\"bank_plugin\"]\n",
        ),
        ("upper star import", "from helpers import *\n"),
    ] {
        let finding = classify_deposit(&[
            ("shop/__init__.py", SHOP),
            ("conftest.py", upper),
            ("tests/conftest.py", CONFTEST),
            ("tests/test_shop.py", TEST),
        ])?;
        assert_fixture_limited(&finding, case);
    }
    Ok(())
}

#[test]
fn the_alias_guard_refuses_a_same_named_class_from_another_module() -> Result<(), String> {
    // `Account` here is `bank.Account`; the owner's class is bound as `A`.
    let conftest = CONFTEST.replace(
        "from shop import Account\n",
        "from shop import Account as A\nfrom bank import Account\n",
    );
    assert_fixture_limited(&with_conftest(&conftest)?, "aliased owner class");
    Ok(())
}

#[test]
fn a_partly_parsed_or_unread_conftest_keeps_the_limit() -> Result<(), String> {
    let broken = format!("{CONFTEST}\n\ndef broken(:\n");
    assert_fixture_limited(&with_conftest(&broken)?, "partly parsed conftest");

    // An upper conftest that exists but was never read.
    let files = [
        ("shop/__init__.py", SHOP),
        ("tests/conftest.py", CONFTEST),
        ("tests/test_shop.py", TEST),
    ];
    let mut owners = Vec::new();
    let mut tests = Vec::new();
    let mut defs: BTreeMap<PathBuf, Vec<PythonFixtureDef>> = BTreeMap::new();
    let mut side = BTreeMap::new();
    for (path, source) in files {
        let facts = extract_source_facts(Path::new(path), source);
        if !facts.fixtures.is_empty() {
            defs.insert(PathBuf::from(path), facts.fixtures.clone());
        }
        side.insert(PathBuf::from(path), side_effects_of(&facts));
        if is_test_file(Path::new(path)) {
            tests.extend(facts.tests);
        } else {
            owners.extend(facts.owners);
        }
    }
    attach_fixture_defs(&mut tests, &defs);
    mark_isolated_fixture_defs(
        &mut tests,
        &defs,
        &side,
        |conftest| conftest == Path::new("conftest.py"),
        |file| {
            files
                .iter()
                .find_map(|(path, source)| (Path::new(path) == file).then_some(*source))
        },
    );
    let finding = classify_change(
        Path::new("shop/__init__.py"),
        6,
        "        self.balance = self.balance + amount",
        &owners,
        &tests,
    )
    .ok_or_else(|| "the changed deposit line must classify".to_string())?;
    assert_fixture_limited(&finding, "unread upper conftest");
    Ok(())
}

#[test]
fn the_fixture_reads_like_the_inlined_construction_for_other_assertions() -> Result<(), String> {
    // Receiver identity: whatever the inlined form concludes for an
    // assertion on another receiver, or a call of another method, the
    // fixture form concludes too.
    let bodies = [
        "    account.deposit(50)\n    other = Account(0)\n    assert other.balance == 150\n",
        "    account.close()\n    assert account.balance == 0\n",
        "    account.deposit(50)\n    assert account.balance > 0\n",
    ];
    for body in bodies {
        let inline = classify_deposit(&[
            ("shop/__init__.py", SHOP),
            (
                "tests/test_shop.py",
                &format!(
                    "from shop import Account\n\n\ndef test_d():\n    account = Account(100)\n{body}"
                ),
            ),
        ])?;
        let fixture = with_files(
            CONFTEST,
            &format!("from shop import Account\n\n\ndef test_d(account):\n{body}"),
        )?;
        assert_eq!(fixture.class, inline.class, "{body}");
    }
    Ok(())
}

#[test]
fn a_conftest_fixture_built_from_nested_calls_stays_limited_with_non_circular_advice()
-> Result<(), String> {
    // The defined-in-conftest shape of #13628: the fixture exists and is
    // found, but its value is built through another call, so it stays unread.
    let nested = CONFTEST.replace("    return Account(100)", "    return Account(Money(100))");
    let finding = with_conftest(&nested)?;
    assert_fixture_limited(&finding, "nested construction");
    let advice = StaticLimitKind::UnresolvedPytestFixture.next_step();
    assert!(
        !advice.starts_with("Define the fixture"),
        "the fixture is already defined: {advice}"
    );
    assert!(advice.contains("inline"), "{advice}");
    Ok(())
}

/// Whether a fixture builds the owner is settled before the test is parsed:
/// on a large suite nearly every fixture builds something else, and the parse
/// ran for each of them and each changed method (#11613).
#[test]
fn a_fixture_that_builds_no_owner_instance_does_not_parse_the_test() -> Result<(), String> {
    let parses = |conftest: &str, expected: bool| -> Result<usize, String> {
        let (owners, tests) = workspace(&[
            ("shop/__init__.py", SHOP),
            ("tests/conftest.py", conftest),
            ("tests/test_shop.py", TEST),
        ]);
        let owner = owners
            .iter()
            .find(|owner| owner.qualified_name == "Account.deposit")
            .ok_or("the shop declares Account.deposit")?;
        let test = tests.first().ok_or("the workspace holds one test")?;
        let before = super::fixtures::TEST_SIGNATURE_PARSES.with(std::cell::Cell::get);
        assert_eq!(
            super::fixtures::literal_owner_instance_fixture(test, owner, "account"),
            expected
        );
        Ok(super::fixtures::TEST_SIGNATURE_PARSES.with(std::cell::Cell::get) - before)
    };
    assert_eq!(parses(CONFTEST, true)?, 1);
    let other = CONFTEST.replace("Account(100)", "object()");
    assert_eq!(parses(&other, false)?, 0);
    Ok(())
}

const PRIMED: &str =
    "\n\n@pytest.fixture\ndef primed(account):\n    account.deposit(1)\n    return account\n";

/// #23798: an on-request fixture that spells the literal fixture changes the
/// instance only for a test that asks for it.
#[test]
fn a_fixture_the_test_does_not_request_leaves_the_literal_fixture_read() -> Result<(), String> {
    let conftest = format!("{CONFTEST}{PRIMED}");
    let finding = with_conftest(&conftest)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    let cases = [
        (
            "requested beside it",
            conftest.clone(),
            TEST.replace("(account):", "(account, primed):"),
        ),
        (
            "usefixtures mark",
            conftest.clone(),
            format!("import pytest\n\n\n@pytest.mark.usefixtures(\"primed\")\n{TEST}"),
        ),
        (
            "module pytestmark",
            conftest.clone(),
            format!(
                "import pytest\n\npytestmark = pytest.mark.usefixtures(\"primed\")\n\n\n{TEST}"
            ),
        ),
        (
            "getfixturevalue",
            conftest.clone(),
            TEST.replace("(account):", "(account, request):").replace(
                "    account.deposit(50)",
                "    request.getfixturevalue(\"primed\")\n    account.deposit(50)",
            ),
        ),
        (
            "a third fixture asks for it",
            format!("{conftest}\n\n@pytest.fixture\ndef third(primed):\n    return 1\n"),
            TEST.to_string(),
        ),
        (
            "renamed fixture",
            format!(
                "{CONFTEST}\n\n@pytest.fixture(name=\"primed\")\ndef _primed(account):\n    account.deposit(1)\n"
            ),
            TEST.to_string(),
        ),
        (
            "speller named like a pytest fixture",
            format!(
                "{CONFTEST}\n\n@pytest.fixture\ndef tmp_path_factory(account, tmp_path_factory):\n    account.deposit(1)\n    return tmp_path_factory\n"
            ),
            TEST.to_string(),
        ),
        (
            "a plain helper asks by a computed name",
            format!(
                "{conftest}\n\ndef load(request):\n    request.getfixturevalue(\"pri\" + \"med\")\n\n\n@pytest.fixture(autouse=True)\ndef _setup(request):\n    load(request)\n"
            ),
            TEST.to_string(),
        ),
        (
            "hook that names it",
            format!(
                "{conftest}\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        item.fixturenames.insert(0, \"primed\")\n"
            ),
            TEST.to_string(),
        ),
    ];
    assert_all_limited(&cases)
}

/// #23798: a writer in a test body that undoes itself runs after the module's
/// fixtures were collected and leaves nothing for a later test.
#[test]
fn writers_that_run_in_a_test_body_and_undo_themselves_leave_the_fixture_read() -> Result<(), String>
{
    let late = format!(
        "import shop\n\n\ndef test_patched(monkeypatch):\n    monkeypatch.setattr(shop, \"RATE\", 2)\n    assert \"RATE\" in shop.__dict__\n\n\n{TEST}"
    );
    assert_eq!(with_files(CONFTEST, &late)?.class, ExposureClass::Exposed);
    let cases = [
        (
            "helper called while the module loads",
            format!(
                "import shop\n\n\ndef prime():\n    setattr(shop, \"RATE\", 2)\n\n\nprime()\n\n\n{TEST}"
            ),
        ),
        (
            "plain setattr in a test",
            format!(
                "import shop\n\n\ndef test_patched():\n    setattr(shop, \"RATE\", 2)\n\n\n{TEST}"
            ),
        ),
        (
            "dict update in a test",
            format!(
                "import shop\n\n\ndef test_patched():\n    shop.__dict__.update(RATE=2)\n\n\n{TEST}"
            ),
        ),
        (
            "monkeypatch that is no parameter",
            format!(
                "import shop\nfrom helpers import monkeypatch\n\n\ndef test_patched():\n    monkeypatch.setattr(shop, \"RATE\", 2)\n\n\n{TEST}"
            ),
        ),
        (
            "monkeypatch rebound",
            format!(
                "import shop\n\n\ndef test_patched(monkeypatch):\n    monkeypatch = shop\n    monkeypatch.setattr(shop, \"RATE\", 2)\n\n\n{TEST}"
            ),
        ),
        (
            "class body writer",
            format!("import shop\n\n\nclass Setup:\n    setattr(shop, \"RATE\", 2)\n\n\n{TEST}"),
        ),
    ];
    for (case, test) in cases {
        assert_fixture_limited(&with_files(CONFTEST, &test)?, case);
    }
    Ok(())
}

/// #23798: message text behind the wider fixture reading is held at
/// `weakly_exposed`; a value edit on the same statement keeps its reading.
#[test]
fn message_text_behind_the_wider_fixture_reading_stays_weakly_exposed() -> Result<(), String> {
    let shop = "class Account:\n    def __init__(self, balance):\n        self.balance = balance\n\n    def deposit(self, amount):\n        assert isinstance(amount, int), \"amount must be a number\"\n        self.balance += amount\n        return self.balance\n";
    let test =
        "def test_deposit_through_fixture(account):\n    assert account.deposit(50) == 150\n";
    let classify = |conftest: &str, old: &str| {
        let (owners, tests) = workspace(&[
            ("shop/__init__.py", shop),
            ("tests/conftest.py", conftest),
            ("tests/test_shop.py", test),
        ]);
        classify_change_with_source(
            Path::new("shop/__init__.py"),
            6,
            "        assert isinstance(amount, int), \"amount must be a number\"",
            Some(old),
            &owners,
            &tests,
            Some(shop),
        )
        .ok_or_else(|| "the changed assert line must classify".to_string())
    };
    let wider = format!("{CONFTEST}{PRIMED}");
    let text = "        assert isinstance(amount, int), \"amount must be a numbe\"";
    let finding = classify(&wider, text)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|missing| missing.contains("only changes the text of this `assert` message")),
        "{:?}",
        finding.missing
    );
    // The fixture main already read is not held for the same edit.
    assert!(
        !classify(CONFTEST, text)?
            .missing
            .iter()
            .any(|missing| missing.contains("only changes the text"))
    );
    // An edit of the condition is no message text.
    let condition = "        assert isinstance(amount, float), \"amount must be a number\"";
    assert!(
        !classify(&wider, condition)?
            .missing
            .iter()
            .any(|missing| missing.contains("only changes the text"))
    );
    Ok(())
}

/// #23798: the message hold leaves the credit a test earns without the wider
/// fixture reading. The finding is read once more with the wider-reading
/// tests set aside; `exposed` there stands the hold down.
#[test]
fn the_message_hold_keeps_credit_earned_without_the_wider_reading() -> Result<(), String> {
    let shop = "class Account:\n    def __init__(self, balance):\n        self.balance = balance\n\n    def deposit(self, amount):\n        if amount < 0:\n            raise ValueError(\"amount is below zero\")\n        self.balance += amount\n        return self.balance\n";
    let through_fixture =
        "def test_deposit_through_fixture(account):\n    assert account.deposit(50) == 150\n";
    let own = format!(
        "import pytest\n\nfrom shop import Account\n\nMESSAGE = \"is negative\"\n\n\ndef test_negative_amount():\n    with pytest.raises(ValueError, match=MESSAGE):\n        Account(1).deposit(-1)\n\n\n{through_fixture}"
    );
    let conftest = format!("{CONFTEST}{PRIMED}");
    let classify = |test: &str| {
        let (owners, tests) = workspace(&[
            ("shop/__init__.py", shop),
            ("tests/conftest.py", &conftest),
            ("tests/test_shop.py", test),
        ]);
        classify_change_with_source(
            Path::new("shop/__init__.py"),
            7,
            "            raise ValueError(\"amount is below zero\")",
            Some("            raise ValueError(\"amount is negative\")"),
            &owners,
            &tests,
            Some(shop),
        )
        .ok_or_else(|| "the changed raise line must classify".to_string())
    };
    assert_eq!(
        classify(through_fixture)?.class,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(classify(&own)?.class, ExposureClass::Exposed);
    Ok(())
}
