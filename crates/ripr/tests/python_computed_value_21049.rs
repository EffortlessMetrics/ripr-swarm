//! #21049: a changed line that reads a value the function computes (`text =
//! value.strip()`, then `len(text) <= 3`) is credited when an assertion
//! states what only one of the two versions returns.
//!
//! `MODULE` stands for the row's module. pytest ran every row on both
//! versions when the table was written: each `CREDITED` test passes on one
//! version and fails on the other. The `KEPT` tests pass on both, fail on
//! both, may not run, or need something the reading leaves out.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

struct Row {
    name: &'static str,
    /// The module, with `@@` for the changed expression.
    module: &'static str,
    old: &'static str,
    new: &'static str,
    test: &'static str,
}

const CREDITED: &[Row] = &[
    Row {
        name: "counted in a loop",
        module: r#"def f(value):
    count = 0
    for letter in value:
        if letter == "a":
            count += 1
    return 1 if @@ else 0
"#,
        old: r#"count > 1"#,
        new: r#"count >= 1"#,
        test: r#"from MODULE import f


def test_case():
    assert f("a") == 0
"#,
    },
    Row {
        name: "trim old",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "trim new",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "abc"
"#,
    },
    Row {
        name: "swapped",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert "short" == f(" abc ")
"#,
    },
    Row {
        name: "suffix",
        module: r#"def f(name, count=1):
    suffix = @@
    return f"{name}{suffix}"
"#,
        old: r#""" if count == 1 else "s""#,
        new: r#""" if count <= 1 else "s""#,
        test: r#"from MODULE import f


def test_case():
    assert f("item", 0) == "items"
"#,
    },
    Row {
        name: "suffix keyword",
        module: r#"def f(name, count=1):
    suffix = @@
    return f"{name}{suffix}"
"#,
        old: r#""" if count == 1 else "s""#,
        new: r#""" if count <= 1 else "s""#,
        test: r#"from MODULE import f


def test_case():
    assert f("item", count=0) == "items"
"#,
    },
    Row {
        name: "flag",
        module: r#"def f(n, limit):
    scaled = n * 2
    over = @@
    return scaled - limit if over else 0
"#,
        old: r#"scaled > limit"#,
        new: r#"scaled >= limit + 2"#,
        test: r#"from MODULE import f


def test_case():
    assert f(3, 5) == 1
"#,
    },
    Row {
        name: "constant",
        module: r#"LIMIT = 3


def f(value):
    head, sep, tail = value.partition(":")
    if @@:
        return head
    return None
"#,
        old: r#"len(tail) > LIMIT"#,
        new: r#"len(tail) >= LIMIT"#,
        test: r#"from MODULE import f


def test_case():
    assert f("a:bcd") is None
"#,
    },
    Row {
        name: "same-file helper",
        module: r#"def clean(value):
    return value.strip().lower()


def f(value):
    text = clean(value)
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" ABC ") == "abc"
"#,
    },
    Row {
        name: "boolean",
        module: r#"def f(value):
    text = value.strip()
    return @@
"#,
        old: r#"len(text) > 3"#,
        new: r#"len(text) >= 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") is False
"#,
    },
    Row {
        name: "through a local",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    value = " abc "
    got = f(value)
    assert got == "short"
"#,
    },
    Row {
        name: "second assert",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" ab ") == "short"
    assert f(" abcd ") == "abcd"
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "rows",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"import pytest
from MODULE import f


@pytest.mark.parametrize("value, want", [(" ab ", "short"), (" abc ", "short")])
def test_case(value, want):
    assert f(value) == want
"#,
    },
    Row {
        name: "table loop",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    for value, want in [(" ab ", "short"), (" abc ", "short")]:
        assert f(value) == want
"#,
    },
    Row {
        name: "unittest",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"import unittest
from MODULE import f


class Case(unittest.TestCase):
    def test_case(self):
        self.assertEqual(f(" abc "), "short")
"#,
    },
    Row {
        name: "module import",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"import MODULE


def test_case():
    assert MODULE.f(" abc ") == "short"
"#,
    },
    Row {
        name: "renamed import",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f as g


def test_case():
    assert g(" abc ") == "short"
"#,
    },
    Row {
        name: "imported in the test",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"def test_case():
    from MODULE import f
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "is None",
        module: r#"LIMIT = 3


def f(value):
    head, sep, tail = value.partition(":")
    if @@:
        return head
    return None
"#,
        old: r#"len(tail) > LIMIT"#,
        new: r#"len(tail) >= LIMIT"#,
        test: r#"from MODULE import f


def test_case():
    result = f("a:bcd")
    assert result is None
"#,
    },
    Row {
        name: "list only read",
        module: r#"LIMITS = [3, 9]
NAMES = ", ".join(str(limit) for limit in LIMITS)


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS[0]"#,
        new: r#"len(text) <= LIMITS[0]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "dict only read",
        module: r#"LIMITS = {"a": 3}


def known(name):
    return name in LIMITS and LIMITS.get(name)


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS["a"]"#,
        new: r#"len(text) <= LIMITS["a"]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
];

const KEPT: &[Row] = &[
    Row {
        name: "a later assertion no version passes",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
    assert f("abcd") == "short"
"#,
    },
    Row {
        name: "off boundary",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" ab ") == "short"
"#,
    },
    Row {
        name: "wrong pin",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "other"
"#,
    },
    Row {
        name: "flag agree",
        module: r#"def f(n, limit):
    scaled = n * 2
    over = @@
    return scaled - limit if over else 0
"#,
        old: r#"scaled > limit"#,
        new: r#"scaled >= limit + 2"#,
        test: r#"from MODULE import f


def test_case():
    assert f(5, 3) == 7
"#,
    },
    Row {
        name: "constant away",
        module: r#"LIMIT = 3


def f(value):
    head, sep, tail = value.partition(":")
    if @@:
        return head
    return None
"#,
        old: r#"len(tail) > LIMIT"#,
        new: r#"len(tail) >= LIMIT"#,
        test: r#"from MODULE import f


def test_case():
    assert f("a:bcde") == "a"
"#,
    },
    Row {
        name: "constant patched",
        module: r#"LIMIT = 3


def f(value):
    head, sep, tail = value.partition(":")
    if @@:
        return head
    return None
"#,
        old: r#"len(tail) > LIMIT"#,
        new: r#"len(tail) >= LIMIT"#,
        test: r#"import MODULE
from MODULE import f


def test_case(monkeypatch):
    monkeypatch.setattr(MODULE, "LIMIT", 9)
    assert f("a:bcd") is None
"#,
    },
    Row {
        name: "try",
        module: r#"def f(value):
    try:
        text = value.strip()
    except AttributeError:
        return value
    return "short" if @@ else text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "imported call",
        module: r#"from os.path import basename


def f(value):
    text = basename(value)
    return "short" if @@ else text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f("x/abc") == "short"
"#,
    },
    Row {
        name: "length hides",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert bool(f(" abc ")) is True
"#,
    },
    Row {
        name: "not equal",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") != "other"
"#,
    },
    Row {
        name: "under an if",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    import os
    if os.environ.get("X"):
        assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "after a return",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    import os
    if not os.environ.get("X"):
        return
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "after a call",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"import pytest
from MODULE import f


def test_case():
    pytest.skip("later")
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "skipped",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"import pytest
from MODULE import f


@pytest.mark.skip
def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "expected to fail",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"import pytest
from MODULE import f


@pytest.mark.xfail
def test_case():
    assert f(" abc ") == "short"
    assert f(" abc ") == "other"
"#,
    },
    Row {
        name: "rebound",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    f = lambda value: "short"
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "rows away",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"import pytest
from MODULE import f


@pytest.mark.parametrize("value, want", [(" ab ", "short"), (" abcd ", "abcd")])
def test_case(value, want):
    assert f(value) == want
"#,
    },
    Row {
        name: "unittest away",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"import unittest
from MODULE import f


class Case(unittest.TestCase):
    def test_case(self):
        self.assertEqual(f(" ab "), "short")
"#,
    },
    Row {
        name: "other module",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from other import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "mocked",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from unittest import mock
import MODULE


def test_case():
    with mock.patch("MODULE.f", return_value="short"):
        assert MODULE.f(" abc ") == "short"
"#,
    },
    Row {
        name: "in a raises block",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"import pytest
from MODULE import f


def test_case():
    with pytest.raises(AssertionError):
        assert f(" abc ") == "other"
"#,
    },
    Row {
        name: "rebound by an import",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    from other import f
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "rebound by another module of the name",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    from other.MODULE import f
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "unread argument name",
        module: r#"def f(value):
    text = value.strip()
    if @@:
        return "short"
    return text
"#,
        old: r#"len(text) <= 3"#,
        new: r#"len(text) < 3"#,
        test: r#"from MODULE import f


def test_case():
    import sys
    str = sys.intern
    assert f(str(" abc ")) == "short"
"#,
    },
    Row {
        name: "list item assigned",
        module: r#"LIMITS = [3]
LIMITS[0] = 9


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS[0]"#,
        new: r#"len(text) <= LIMITS[0]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "list inserted into",
        module: r#"LIMITS = [3]
LIMITS.insert(0, 9)


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS[0]"#,
        new: r#"len(text) <= LIMITS[0]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "list changed under another name",
        module: r#"LIMITS = [3]
other = LIMITS
other[0] = 9


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS[0]"#,
        new: r#"len(text) <= LIMITS[0]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "list changed by a function",
        module: r#"LIMITS = [3]


def fill(limits):
    limits[0] = 9


fill(LIMITS)


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS[0]"#,
        new: r#"len(text) <= LIMITS[0]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "list changed in a branch",
        module: r#"LIMITS = [3]
if True:
    LIMITS[0] = 9


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS[0]"#,
        new: r#"len(text) <= LIMITS[0]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "list changed in a loop",
        module: r#"LIMITS = [3]
for at in range(1):
    LIMITS[at] = 9


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS[0]"#,
        new: r#"len(text) <= LIMITS[0]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "list grown and cut",
        module: r#"LIMITS = [3]
LIMITS.append(9)
del LIMITS[0]


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS[0]"#,
        new: r#"len(text) <= LIMITS[0]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "list inside a tuple",
        module: r#"PAIR = ([3],)
PAIR[0][0] = 9


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < PAIR[0][0]"#,
        new: r#"len(text) <= PAIR[0][0]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "dict item assigned",
        module: r#"LIMITS = {"a": 3}
LIMITS["a"] = 9


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS["a"]"#,
        new: r#"len(text) <= LIMITS["a"]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "dict updated",
        module: r#"LIMITS = {"a": 3}
LIMITS.update(a=9)


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS["a"]"#,
        new: r#"len(text) <= LIMITS["a"]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "list changed by the test file",
        module: r#"LIMITS = [3]


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS[0]"#,
        new: r#"len(text) <= LIMITS[0]"#,
        test: r#"import MODULE
from MODULE import f

MODULE.LIMITS[0] = 9


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "list changed by a fixture through its name as text",
        module: r#"LIMITS = [3]


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < LIMITS[0]"#,
        new: r#"len(text) <= LIMITS[0]"#,
        test: r#"import MODULE
import pytest
from MODULE import f


@pytest.fixture(autouse=True)
def _wide():
    getattr(MODULE, "LIMITS")[0] = 9


def test_case():
    assert f(" abc ") == "short"
"#,
    },
    Row {
        name: "list changed by a conftest",
        module: r#"FROM_SETUP = [3]


def f(value):
    text = value.strip()
    if @@:
        return "short"
    return "long"
"#,
        old: r#"len(text) < FROM_SETUP[0]"#,
        new: r#"len(text) <= FROM_SETUP[0]"#,
        test: r#"from MODULE import f


def test_case():
    assert f(" abc ") == "short"
"#,
    },
];

fn write(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|err| format!("{}: {err}", path.display()))
}

/// The findings of one run over every row; row `N` is module `case_N`.
fn check(rows: &[Row]) -> Result<Vec<Value>, String> {
    let dir = tempfile::tempdir().map_err(|err| format!("temp dir: {err}"))?;
    let root = dir.path();
    write(root, "ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
    write(
        root,
        "pyproject.toml",
        "[project]\nname = \"probe\"\nversion = \"0\"\n[tool.pytest.ini_options]\npythonpath = [\".\"]\n",
    )?;
    write(root, "other.py", "def f(value):\n    return \"short\"\n")?;
    let mut diff = String::new();
    for (index, row) in rows.iter().enumerate() {
        let module = format!("case_{index}");
        let at = row
            .module
            .lines()
            .position(|line| line.contains("@@"))
            .ok_or_else(|| format!("{} changes no line", row.name))?;
        let line = row.module.lines().nth(at).ok_or("the line is there")?;
        let number = at + 1;
        diff.push_str(&format!(
            "diff --git a/{module}.py b/{module}.py\n--- a/{module}.py\n+++ b/{module}.py\n@@ -{number} +{number} @@\n-{}\n+{}\n",
            line.replace("@@", row.old),
            line.replace("@@", row.new),
        ));
        write(
            root,
            &format!("{module}.py"),
            &row.module.replace("@@", row.new),
        )?;
        write(
            root,
            &format!("tests/test_{module}.py"),
            &row.test.replace("MODULE", &module),
        )?;
        if row.module.contains("FROM_SETUP") {
            write(
                root,
                "conftest.py",
                &format!("import {module}\n\n{module}.FROM_SETUP[0] = 9\n"),
            )?;
        }
    }
    write(root, "change.diff", &diff)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|err| format!("run ripr: {err}"))?;
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("{err}: {}", String::from_utf8_lossy(&output.stderr)))?;
    Ok(report
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("the report has findings")?
        .clone())
}

/// The rows whose findings are not all credited, or not all uncredited.
fn misread(rows: &[Row], credited: bool) -> Result<Vec<String>, String> {
    let findings = check(rows)?;
    Ok(rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            let file = format!("case_{index}.py");
            let classes: Vec<&str> = findings
                .iter()
                .filter(|finding| {
                    finding.pointer("/probe/file").and_then(Value::as_str) == Some(file.as_str())
                })
                .filter_map(|finding| finding.get("classification")?.as_str())
                .collect();
            let as_wanted = !classes.is_empty()
                && classes
                    .iter()
                    .all(|class| (*class == "exposed") == credited);
            (!as_wanted).then(|| format!("{}: {classes:?}", row.name))
        })
        .collect())
}

#[test]
fn an_assertion_that_states_one_versions_value_is_credited() -> Result<(), String> {
    assert_eq!(misread(CREDITED, true)?, Vec::<String>::new());
    Ok(())
}

#[test]
fn an_assertion_that_does_not_is_left_alone() -> Result<(), String> {
    assert_eq!(misread(KEPT, false)?, Vec::<String>::new());
    Ok(())
}
