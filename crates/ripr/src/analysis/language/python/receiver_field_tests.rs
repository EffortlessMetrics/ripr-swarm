#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A field the constructor stores, read by a method through `self` (#21435).
//!
//! `Account(100).can_withdraw(100)` sits on the boundary of
//! `self.balance >= amount`; `Account(100).can_withdraw(50)` does not. Each
//! shape the reader cannot vouch for keeps the earlier reading.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/bank.py";
const TEST_FILE: &str = "tests/test_bank.py";
const OLD: &str = "        return self.balance >= amount";
const IMPORTS: &str = "from src.bank import Account\n\n\n";

fn account(extra: &str) -> String {
    format!(
        "class Account:\n    def __init__(self, balance):\n        self.balance = balance\n\n    def can_withdraw(self, amount):\n        return self.balance > amount\n{extra}"
    )
}

fn classify(owner: &str, tests: &str) -> Result<ExposureClass, String> {
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(Path::new(TEST_FILE), tests);
    let new_line = owner.lines().nth(5).ok_or("owner has no line 6")?;
    classify::classify_change_with_context(
        Path::new(OWNER_FILE),
        6,
        new_line,
        Some(OLD),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

const ON_INLINE: &str = "def test_full():\n    assert Account(100).can_withdraw(100) is True\n";
const ON_LOCAL: &str =
    "def test_full():\n    acct = Account(100)\n    assert acct.can_withdraw(100) is True\n";
const OFF_INLINE: &str = "def test_half():\n    assert Account(100).can_withdraw(50) is True\n";

#[test]
fn a_constructor_argument_places_the_field_at_the_boundary() -> Result<(), String> {
    let owner = account("");
    for tests in [ON_INLINE, ON_LOCAL] {
        assert_eq!(
            classify(&owner, &format!("{IMPORTS}{tests}"))?,
            ExposureClass::Exposed,
            "{tests}"
        );
    }
    assert_eq!(
        classify(&owner, &format!("{IMPORTS}{OFF_INLINE}"))?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_field_the_constructor_may_not_decide_is_not_read() -> Result<(), String> {
    // Each owner or test below may leave `self.balance` at another value
    // when the method runs, so the on-boundary call is not credited.
    let deposit = "\n    def deposit(self, n):\n        self.balance += n\n";
    let escapes = "\n    def audit(self):\n        record(self)\n";
    let owners = [
        account(deposit),
        account(escapes),
        account("\n    balance = 0\n"),
        account("\n    def reset(self):\n        setattr(self, \"balance\", 0)\n"),
        account("").replace(
            "        self.balance = balance\n",
            "        self.balance = balance * 2\n",
        ),
        // The class is changed after its block (#21435 review).
        account(
            "\n\n_orig = Account.__init__\n\n\ndef _init(self, balance):\n    _orig(self, balance + 1)\n\n\nAccount.__init__ = _init\n",
        ),
        account(
            "\n\ndef _get(self):\n    return self._b + 1\n\n\ndef _set(self, v):\n    self._b = v\n\n\nAccount.balance = property(_get, _set)\n",
        ),
        account("\n\ndef close():\n    del Account.can_withdraw\n"),
    ];
    for owner in &owners {
        assert_ne!(
            classify(owner, &format!("{IMPORTS}{ON_INLINE}"))?,
            ExposureClass::Exposed,
            "{owner}"
        );
    }
    let owner = account("");
    let tests = [
        // The test writes the field, or hands the object on.
        "def test_full():\n    acct = Account(100)\n    acct.balance = 7\n    assert acct.can_withdraw(100) is True\n",
        "def test_full():\n    acct = Account(100)\n    touch(acct)\n    assert acct.can_withdraw(100) is True\n",
        // Two builds: which one the call runs on is not read.
        "def test_full():\n    other = Account(5)\n    assert Account(100).can_withdraw(100) is True\n",
        // The local is bound twice.
        "def test_full():\n    acct = Account(100)\n    acct = make()\n    assert acct.can_withdraw(100) is True\n",
    ];
    for tests in tests {
        assert_ne!(
            classify(&owner, &format!("{IMPORTS}{tests}"))?,
            ExposureClass::Exposed,
            "{tests}"
        );
    }
    Ok(())
}

const FIXTURE: &str =
    "import pytest\n\n\n@pytest.fixture\ndef acct():\n    return Account(100)\n\n\n";

#[test]
fn a_literal_built_fixture_places_the_field_at_the_boundary() -> Result<(), String> {
    let owner = account("");
    let on = "def test_full(acct):\n    assert acct.can_withdraw(100) is True\n";
    let off = "def test_half(acct):\n    assert acct.can_withdraw(50) is True\n";
    assert_eq!(
        classify(&owner, &format!("{IMPORTS}{FIXTURE}{on}"))?,
        ExposureClass::Exposed
    );
    assert_eq!(
        classify(&owner, &format!("{IMPORTS}{FIXTURE}{off}"))?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_fixture_receiver_the_test_may_change_is_not_read() -> Result<(), String> {
    let owner = account("");
    let fixtures_and_tests = [
        // The test writes the field, hands the object on, or reads it
        // another way.
        format!(
            "{FIXTURE}def test_full(acct):\n    acct.balance = 7\n    assert acct.can_withdraw(100) is True\n"
        ),
        format!(
            "{FIXTURE}def test_full(acct):\n    touch(acct)\n    assert acct.can_withdraw(100) is True\n"
        ),
        // The test rebinds the parameter.
        format!(
            "{FIXTURE}def test_full(acct):\n    acct = make()\n    assert acct.can_withdraw(100) is True\n"
        ),
        // The fixture is shared by more tests than one (module scope), or
        // builds from a value the reader does not see.
        "import pytest\n\n\n@pytest.fixture(scope=\"module\")\ndef acct():\n    return Account(100)\n\n\ndef test_full(acct):\n    assert acct.can_withdraw(100) is True\n".to_string(),
        "import pytest\n\n\n@pytest.fixture\ndef acct():\n    return Account(START)\n\n\ndef test_full(acct):\n    assert acct.can_withdraw(100) is True\n".to_string(),
        // The fixture changes the object before handing it on.
        "import pytest\n\n\n@pytest.fixture\ndef acct():\n    a = Account(100)\n    a.balance = 5\n    return a\n\n\ndef test_full(acct):\n    assert acct.can_withdraw(100) is True\n".to_string(),
    ];
    for tests in &fixtures_and_tests {
        assert_ne!(
            classify(&owner, &format!("{IMPORTS}{tests}"))?,
            ExposureClass::Exposed,
            "{tests}"
        );
    }
    Ok(())
}

#[test]
fn a_same_named_class_of_another_module_lends_no_field() -> Result<(), String> {
    let tests = "from src.other import Account\n\n\ndef test_full():\n    assert Account(100).can_withdraw(100) is True\n";
    assert_ne!(classify(&account(""), tests)?, ExposureClass::Exposed);
    Ok(())
}
