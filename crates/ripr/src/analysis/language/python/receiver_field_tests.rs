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

/// A constructor that stores one less than its argument.
const LOWER: &str = "\n\ndef _init(self, b):\n    self.balance = b - 1\n\n\n";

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
        // Code of the module may change the class under another name.
        account(&format!(
            "{LOWER}for c in (Account,):\n    c.__init__ = _init\n"
        )),
        account(&format!("{LOWER}A = Account\nA.__init__ = _init\n")),
        account(&format!(
            "{LOWER}def patch(c):\n    c.__init__ = _init\n\n\npatch(Account)\n"
        )),
        // The name stands for something else when the test imports it.
        account(
            "\n\nclass Low(Account):\n    def __init__(self, b):\n        super().__init__(b - 1)\n\n\nAccount = Low\n",
        ),
        account("\n\n_A = Account\n\n\ndef Account(b):\n    return _A(b - 1)\n"),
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
        // The receiver comes from a fixture.
        "import pytest\n\n\n@pytest.fixture\ndef acct():\n    return Account(100)\n\n\ndef test_full(acct):\n    assert acct.can_withdraw(100) is True\n",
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

#[test]
fn a_module_that_only_reads_the_class_keeps_the_field() -> Result<(), String> {
    for extra in [
        "\n\ndef opened(n) -> Account:\n    made: Account = Account(n)\n    return made\n",
        "\n\ndef same(o):\n    return isinstance(o, (Account, int))\n",
        "\n\nclass Savings(Account):\n    rate = 2\n",
        "\n\nWITHDRAW = Account.can_withdraw\n",
    ] {
        assert_eq!(
            classify(&account(extra), &format!("{IMPORTS}{ON_INLINE}"))?,
            ExposureClass::Exposed,
            "{extra}"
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

/// The class of `self.x > 3` changed to `self.x > 4` in `body`, for one call
/// of `Gate(4).ok(..)`, and whether the finding shows a value for `self.x`.
fn gate_reading(body: &str, argument: &str) -> Result<(ExposureClass, bool), String> {
    let owner = format!(
        "class Gate:\n    def __init__(self, x):\n        self.x = x\n\n    def ok(self, n):\n{body}"
    );
    let tests = format!(
        "from src.bank import Gate\n\n\ndef test_ok():\n    assert Gate(4).ok({argument}) == 0\n"
    );
    let (index, new_line) = owner
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("self.x > 4"))
        .ok_or("no changed line")?;
    let finding = classify::classify_change_with_context(
        Path::new(OWNER_FILE),
        index + 1,
        new_line,
        Some(&new_line.replace("> 4", "> 3")),
        &extract_owners(Path::new(OWNER_FILE), &owner),
        &extract_tests(Path::new(TEST_FILE), &tests),
        classify::PythonNoBehaviorContext::default(),
        Some(&owner),
    )
    .ok_or_else(|| format!("no finding for {body}"))?;
    let reads_field = finding
        .activation
        .observed_values
        .iter()
        .any(|value| value.value.starts_with("self.x"));
    Ok((finding.class, reads_field))
}

const READS: &str = "        if self.x > 4:\n            return 1\n        return 0\n";

#[test]
fn a_comparison_the_call_may_not_reach_reads_no_field() -> Result<(), String> {
    // Every call below returns 0 on both versions of the bound.
    let guarded = |guard: &str| format!("{guard}{READS}");
    for (body, argument) in [
        // Another operand of the chain decides first.
        ("        if n and self.x > 4:\n            return 1\n        return 0\n".to_string(), "0"),
        ("        if (n and\n                self.x > 4):\n            return 1\n        return 0\n".to_string(), "0"),
        ("        if n and \\\n                self.x > 4:\n            return 1\n        return 0\n".to_string(), "0"),
        // The filter of an empty list never runs.
        ("        return len([v for v in n if self.x > 4])\n".to_string(), "[]"),
        // The method has left by then.
        (guarded("        if n > 1:\n            return 0\n"), "2"),
        (guarded("        if n > 1: return 0\n"), "2"),
        (guarded("        if n > 1:\n            n = 0\n            return 0\n        else:\n            n = 1\n"), "2"),
        (guarded("        for _ in [1]:\n            if n > 1:\n                return 0\n"), "2"),
        (guarded("        try:\n            1 // n\n        except ZeroDivisionError:\n            return 0\n"), "0"),
        (guarded("        k = n\n        if k > 1:\n            return 0\n"), "2"),
        // The arm that holds the line is not taken.
        ("        if n > 1:\n            return 0\n        elif self.x > 4:\n            return 1\n        return 0\n".to_string(), "2"),
        ("        if n > 1: return int(self.x > 4)\n        return 0\n".to_string(), "1"),
        ("        for _ in range(n):\n            if self.x > 4:\n                return 1\n        return 0\n".to_string(), "0"),
        ("        k = n\n        if k > 1:\n            if self.x > 4:\n                return 1\n        return 0\n".to_string(), "1"),
    ] {
        let (class, reads_field) = gate_reading(&body, argument)?;
        assert_ne!(class, ExposureClass::Exposed, "{body}");
        assert!(!reads_field, "{body}");
    }
    Ok(())
}

#[test]
fn a_comparison_the_call_reaches_reads_the_field() -> Result<(), String> {
    for (body, argument) in [
        (READS.to_string(), "0"),
        (format!("        if n > 5:\n            raise ValueError(n)\n{READS}"), "2"),
        ("        if n > 1:\n            if self.x > 4:\n                return 1\n        return 0\n".to_string(), "2"),
        ("        if n > 5:\n            return 7\n        elif self.x > 4:\n            return 1\n        return 0\n".to_string(), "2"),
    ] {
        assert_eq!(
            gate_reading(&body, argument)?,
            (ExposureClass::Exposed, true),
            "{body}"
        );
    }
    Ok(())
}
