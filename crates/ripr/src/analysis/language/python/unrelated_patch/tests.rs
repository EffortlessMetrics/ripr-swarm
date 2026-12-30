#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #9098: a patch of a name the owner cannot reach is not a mocked
//! module; every ambiguous shape keeps the limit.

use super::*;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use std::path::Path;

const OWNER_SOURCE: &str = "def rate_for(region):\n    return 1\n\n\ndef tax_for(amount, region):\n    base = amount * 2\n    return base * rate_for(region)\n";

fn exempt(test_source: &str) -> Result<bool, String> {
    exempt_owner(OWNER_SOURCE, test_source)
}

fn exempt_owner(owner_source: &str, test_source: &str) -> Result<bool, String> {
    exempt_edit(owner_source, test_source, Some(owner_source))
}

fn exempt_edit(
    owner_source: &str,
    test_source: &str,
    old_source: Option<&str>,
) -> Result<bool, String> {
    let owners = extract_owners(Path::new("src/subject.py"), owner_source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "tax_for")
        .ok_or_else(|| "owner extracts".to_string())?;
    let tests = extract_tests(Path::new("tests/test_subject.py"), test_source);
    let test = tests.first().ok_or_else(|| "test extracts".to_string())?;
    Ok(unrelated_literal_patch(
        test,
        owner,
        owner_source,
        old_source,
    ))
}

fn with_patch(statement: &str) -> String {
    format!(
        "import os\nfrom unittest.mock import patch\n\n\ndef test_tax():\n    {statement}\n    assert tax_for(10, \"x\") == 30\n"
    )
}

#[test]
fn a_literal_patch_of_an_unrelated_name_is_exempt() -> Result<(), String> {
    for statement in [
        "with patch(\"os.getcwd\", return_value=\"/tmp\"):\n        pass",
        "with patch(\"os.getcwd\"):\n        pass",
        "patch(\"os.getcwd\", return_value=\"/tmp\").start()",
        "mock.patch(\"os.getcwd\", return_value=\"/tmp\")",
        "monkeypatch.setattr(\"os.getcwd\", lambda: \"/tmp\")",
        "monkeypatch.setattr(os, \"getcwd\", lambda: \"/tmp\")",
        "with patch.object(os, \"getcwd\", return_value=\"/tmp\"):\n        pass",
    ] {
        assert!(exempt(&with_patch(statement))?, "{statement}");
    }
    Ok(())
}

#[test]
fn a_patch_that_can_reach_the_owner_stays_limited() -> Result<(), String> {
    for statement in [
        // The owner itself, its module, its callee and a name its file
        // mentions are all reachable from a patch.
        "with patch(\"src.subject.tax_for\", return_value=1):\n        pass",
        "with patch(\"src.subject.rate_for\", return_value=1):\n        pass",
        "with patch(\"subject.tax_for\", return_value=1):\n        pass",
        "monkeypatch.setattr(\"src.subject.tax_for\", lambda a, r: 1)",
        // Non-literal, concatenated and prefixed targets are unread.
        "with patch(target, return_value=1):\n        pass",
        "with patch(\"os.\" + \"getcwd\", return_value=\"/tmp\"):\n        pass",
        "with patch(f\"os.getcwd\", return_value=\"/tmp\"):\n        pass",
        // Ambiguous mock forms keep the limit whatever they name.
        "with patch.dict(\"os.environ\", {\"A\": \"1\"}):\n        pass",
        "with patch.multiple(\"os\", getcwd=lambda: \"/tmp\"):\n        pass",
        "monkeypatch.setitem(os.environ, \"A\", \"1\")",
        "monkeypatch.delattr(os, \"getcwd\")",
        // One related patch among unrelated ones still limits the test.
        "with patch(\"os.getcwd\", return_value=\"/tmp\"):\n        pass\n    with patch(\"src.subject.rate_for\", return_value=1):\n        pass",
        // A mock site under a spelling the reading does not recognize
        // (an aliased fixture, a patcher from a call result) keeps the
        // limit beside a recognized unrelated patch.
        "with patch(\"os.getcwd\", return_value=\"/tmp\"):\n        pass\n    mp.setattr(\"src.subject.tax_for\", lambda a, r: 1)",
        "with patch(\"os.getcwd\", return_value=\"/tmp\"):\n        pass\n    make_patcher().setattr(\"src.subject.tax_for\", lambda a, r: 1)",
        // An aliased patch callee is not a recognized mock site, but its
        // literal target names the owner, so it keeps the limit beside a
        // recognized unrelated patch.
        "with patch(\"os.getcwd\", return_value=\"/tmp\"):\n        pass\n    with p(\"src.subject.tax_for\", return_value=1):\n        pass",
    ] {
        assert!(!exempt(&with_patch(statement))?, "{statement}");
    }
    Ok(())
}

#[test]
fn an_unread_owner_stays_limited() -> Result<(), String> {
    let owners = extract_owners(Path::new("src/subject.py"), OWNER_SOURCE);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "tax_for")
        .ok_or_else(|| "owner extracts".to_string())?;
    let tests = extract_tests(
        Path::new("tests/test_subject.py"),
        &with_patch("with patch(\"os.getcwd\", return_value=\"/tmp\"):\n        pass"),
    );
    let test = tests.first().ok_or_else(|| "test extracts".to_string())?;
    assert!(!unrelated_literal_patch(test, owner, "", Some("")));
    Ok(())
}

fn patched(target: &str) -> String {
    with_patch(&format!(
        "with patch(\"{target}\", return_value=0):\n        pass"
    ))
}

/// The owner never reads `src.subject.greet`, but what the test does with the
/// answer may.
#[test]
fn an_answer_a_patch_can_agree_with_stays_limited() -> Result<(), String> {
    let test = |value: &str, body: &str| {
        format!(
            "import pytest\nimport subject\nfrom unittest.mock import patch\n\n\ndef test_tax(self, monkeypatch):\n    monkeypatch.setattr(subject, \"greet\", {value})\n{body}"
        )
    };
    let call = "tax_for(10, \"x\")";
    for (value, body) in [
        // The patch hands the test what the owner answers.
        (call, "    assert 1 == 1\n"),
        ("lambda: tax_for(10, \"x\")", "    assert 1 == 1\n"),
        ("lambda n=tax_for(10, \"x\"): n", "    assert 1 == 1\n"),
        ("fake", "    assert {} == subject.greet()\n"),
        ("fake", "    assert {} == subject.show()\n"),
        ("fake", "    assert {} == expected\n"),
        ("fake", "    assert same({}, 30)\n"),
        ("fake", "    self.check({}, 30)\n"),
        ("fake", "    self.assertEqual({}, subject.greet())\n"),
        ("fake", "    got = {}\n    assert got == subject.show()\n"),
        (
            "fake",
            "    got = other = {}\n    assert other == subject.show()\n",
        ),
        (
            "fake",
            "    subject.kept = {}\n    assert subject.kept == 30\n",
        ),
        (
            "fake",
            "    got = {}\n    got = subject.show()\n    assert got == 30\n",
        ),
        (
            "fake",
            "    with patch(\"src.subject.other\") as seen:\n        assert {} == seen\n",
        ),
        (
            "fake",
            "    got = {}\n    with patch(\"src.subject.other\") as got:\n        assert got == 30\n",
        ),
        // The check may not run, or may be swallowed.
        ("fake", "    if subject.ready():\n        assert {} == 30\n"),
        (
            "fake",
            "    got = {}\n    if subject.ready():\n        assert got == 30\n",
        ),
        (
            "fake",
            "    if subject.ready():\n        return\n    assert {} == 30\n",
        ),
        (
            "fake",
            "    if subject.ready():\n        pytest.skip(\"no\")\n    assert {} == 30\n",
        ),
        // Any of these may skip on the patched name.
        ("fake", "    need()\n    assert {} == 30\n"),
        ("fake", "    subject.greet()\n    assert {} == 30\n"),
        ("fake", "    up = subject.greet()\n    assert {} == 30\n"),
        ("fake", "    got = {}\n    need()\n    assert got == 30\n"),
        (
            "fake",
            "    if subject.on:\n        need()\n    assert {} == 30\n",
        ),
        ("fake", "    list(map(need, [1]))\n    assert {} == 30\n"),
        ("fake", "    sorted([1], key=need)\n    assert {} == 30\n"),
        (
            "fake",
            "    pytest.raises(ValueError, need)\n    assert {} == 30\n",
        ),
        ("fake", "    self.assert_ready()\n    assert {} == 30\n"),
        ("fake", "    import checks\n    assert {} == 30\n"),
        ("fake", "    subject.guard.ready\n    assert {} == 30\n"),
        (
            "fake",
            "    @need\n    def inner():\n        pass\n    assert {} == 30\n",
        ),
        (
            "fake",
            "    with subject.guard:\n        pass\n    assert {} == 30\n",
        ),
        (
            "fake",
            "    with patch(\"src.subject.other\", new=need()):\n        assert {} == 30\n",
        ),
        (
            "fake",
            "    with patch(\"src.subject.Bad\", Exception):\n        with pytest.raises(subject.Bad):\n            {}\n",
        ),
        ("fake", "    assert {} == approx(30)\n"),
        ("fake", "    assert {} == 30, need()\n"),
        ("fake", "    f'{{}:{need()}}'\n    assert {} == 30\n"),
        (
            "fake",
            "    patch(\"src.subject.other\", new_callable=need).start()\n    assert {} == 30\n",
        ),
        (
            "fake",
            "    patch(\"src.subject.other\", None, None, None, None, need).start()\n    assert {} == 30\n",
        ),
        (
            "fake",
            "    patch(\"src.subject.other\", **options).start()\n    assert {} == 30\n",
        ),
        (
            "fake",
            "    with patch.object(self.ready, \"x\", 1):\n        assert {} == 30\n",
        ),
        (
            "fake",
            "    with patch.object(subject.guard.ready, \"x\", 1):\n        assert {} == 30\n",
        ),
        (
            "fake",
            "    with self.assertRaises(self.err):\n        {}\n",
        ),
        (
            "fake",
            "    def repr(v):\n        need()\n        return v\n    repr({})\n    assert {} == 30\n",
        ),
        // Another object's method that shares the owner's name.
        ("fake", "    assert {} + box.tax_for(0) == 30\n"),
        (
            "fake",
            "    assert subject.tax_for(10, \"x\") + box.kept.tax_for(0) == 30\n",
        ),
        (
            "fake",
            "    assert subject.tax_for(10, \"x\") + tax_for(0, \"x\") == 30\n",
        ),
        (
            "fake",
            "    assert subject.tax_for(10, \"x\") + pytest.tax_for(0, \"x\") == 30\n",
        ),
        // The error frame has not decided yet.
        (
            "fake",
            "    with pytest.raises(ValueError):\n        {}\n        need()\n",
        ),
        // Patching an attribute reads it, and a local may answer with code.
        (
            "fake",
            "    patch.object(box, \"ready\", 1).start()\n    assert {} == 30\n",
        ),
        ("fake", "    box.return_value = 1\n    assert {} == 30\n"),
        (
            "fake",
            "    box = Mock()\n    box = other\n    box.return_value = 1\n    assert {} == 30\n",
        ),
        // Names that no longer mean what they say.
        (
            "fake",
            "    pytest = other\n    assert {} == pytest.approx(30)\n",
        ),
        (
            "fake",
            "    got = {}\n    got = other = subject.kept\n    assert got == 30\n",
        ),
        (
            "fake",
            "    str = subject.show\n    assert str({}) == \"30\"\n",
        ),
        (
            "fake",
            "    while subject.ready():\n        assert {} == 30\n",
        ),
        (
            "fake",
            "    try:\n        assert {} == 30\n    except AssertionError:\n        pass\n",
        ),
        (
            "fake",
            "    with subject.quiet():\n        assert {} == 30\n",
        ),
        ("fake", "    assert subject.ready() or {} == 30\n"),
        ("fake", "    assert {} == 30 if subject.ready() else True\n"),
    ] {
        let source = test(value, &body.replace("{}", call));
        assert!(!exempt(&source)?, "{source}");
    }
    for body in [
        "    assert {} == 30, \"no\"\n",
        "    got = {}\n    assert got == 30, f\"{got:>3}\"\n",
        "    patch.object(subject.Rates, \"other\", new=1, create=True).start()\n    assert {} == 30\n",
        "    got = {}\n    assert got == 30 and got > 1\n",
        "    self.assertEqual({}, 30)\n",
        "    assert str({}).strip() == \"30\"\n",
        "    assert {} == pytest.approx(30, abs=1)\n",
        "    with pytest.raises(ValueError):\n        {}\n",
        "    with patch(\"src.subject.other\") as seen:\n        assert {} == 30\n    seen.assert_not_called()\n",
        // What the test does with other names is its own business.
        "    assert {} == 30\n    assert subject.greet() == \"yo\"\n",
        "    assert {} == 30\n    if subject.ready():\n        subject.show()\n",
        "    with pytest.raises(subject.Bad, match=\"no\"):\n        {}\n",
        "    other = Mock()\n    other.return_value = 3\n    def fake_two(n=1):\n        return need()\n    assert {} == 30\n",
        "    assert subject.tax_for(10, \"x\") == 30\n",
        "    assert subject.rates.tax_for(10, \"x\") == 30\n",
        "    with patch(\"src.subject.other\") as seen:\n        seen.return_value = 2\n        assert {} == 30\n",
        "    with pytest.raises(ValueError):\n        {}\n    need()\n",
        "    assert isinstance({}, int)\n    assert {} == 30\n",
        "    patch(\"src.subject.other\", MagicMock(return_value=1)).start()\n    assert {} == 30\n",
    ] {
        let source = test("fake", &body.replace("{}", call));
        assert!(exempt(&source)?, "{source}");
    }
    // What runs before the patch, the patch cannot steer.
    let before = "import subject\n\n\ndef test_tax(monkeypatch):\n    if subject.off():\n        return\n    need()\n    monkeypatch.setattr(subject, \"greet\", fake)\n    assert tax_for(10, \"x\") == 30\n";
    assert!(exempt(before)?);
    let kept = before.replace("need()", "got = tax_for(10, \"x\")");
    assert!(exempt(
        &kept.replace("fake)", "fake)\n    assert got == 30")
    )?);
    assert!(!exempt(&kept.replace("fake)", "got)"))?);
    // `approx` from pytest, and a local that takes its name.
    let approx = "import subject\nfrom pytest import approx\n\n\ndef test_tax(monkeypatch):\n    monkeypatch.setattr(subject, \"greet\", fake)\n    assert tax_for(10, \"x\") == approx(30)\n";
    assert!(exempt(approx)?);
    for local in ["approx = need", "def approx(v): return need()"] {
        assert!(!exempt(
            &approx.replace("fake)", &format!("fake)\n    {local}"))
        )?);
    }
    // A builtin the check itself uses, patched.
    let source = "def test_tax(monkeypatch):\n    monkeypatch.setattr(\"builtins.len\", fake)\n    assert len(tax_for(10, \"x\")) == 2\n";
    assert!(!exempt(source)?);
    Ok(())
}

/// Python evaluates each of these while the test runs.
#[test]
fn a_patch_in_an_unusual_position_stays_limited() -> Result<(), String> {
    let hidden = "monkeypatch.setattr(\"src.subject.rate_for\", lambda region: 0)";
    let shapes = |code: &str| {
        [
            format!("match 1:\n        case 1 if {code} is None:\n            pass"),
            format!("keep = lambda m={code}: m"),
            format!("keep = lambda m=(lambda n={code}: n): m"),
            format!("def keep(m: {code}):\n        return m"),
            format!("async def keep(*, m: {code}):\n        return m"),
            format!("try:\n        pass\n    except {code}:\n        pass"),
        ]
    };
    let beside = |shape: &str| {
        exempt(&with_patch(&format!(
            "monkeypatch.setattr(\"os.getcwd\", lambda: \"/tmp\")\n    {shape}"
        )))
    };
    for shape in shapes(hidden) {
        assert!(!beside(&shape)?, "{shape}");
    }
    // After the check, the same shapes without a patch leave the test alone.
    for shape in shapes("int(1)") {
        let source = with_patch("monkeypatch.setattr(\"os.getcwd\", fake)");
        assert!(exempt(&format!("{source}    {shape}\n"))?, "{shape}");
    }
    Ok(())
}

/// `except BAD:` reads `BAD` and may call: a patched handler type decides
/// which path answers.
#[test]
fn a_patch_of_an_except_type_stays_limited() -> Result<(), String> {
    let owner = |setup: &str, kind: &str| {
        format!(
            "{setup}def tax_for(amount, region):\n    try:\n        if amount > 10:\n            raise ValueError(\"big\")\n        return 1\n    except {kind}:\n        return 1\n"
        )
    };
    let bad = "def bad():\n    return KeyError\n\n\n";
    for (setup, kind, target) in [
        (bad, "bad()", "src.subject.bad"),
        (bad, "(TypeError, bad())", "src.subject.bad"),
        ("", "KeyError", "src.subject.KeyError"),
        ("", "KeyError", "builtins.KeyError"),
        ("BAD = KeyError\n\n\n", "BAD", "src.subject.BAD"),
        ("from gate import bad\n\n\n", "bad()", "config.rate"),
        ("import gate\n\n\n", "gate.bad()", "config.rate"),
    ] {
        assert!(
            !exempt_owner(&owner(setup, kind), &patched(target))?,
            "{kind}, {target}"
        );
    }
    for (setup, kind) in [("", "KeyError"), (bad, "bad()")] {
        assert!(
            exempt_owner(&owner(setup, kind), &patched("src.subject.greet"))?,
            "{kind}"
        );
    }
    Ok(())
}

/// #20109 review: `patch("config.rate")` changes `surcharge`, which the owner
/// calls from another file. The owner's own file never names `config`.
#[test]
fn an_owner_that_leaves_its_file_stays_limited() -> Result<(), String> {
    for (target, imports, value) in [
        (
            "config.rate",
            "from helpers import surcharge\n",
            "surcharge(amount)",
        ),
        (
            "config.rate",
            "import helpers\n",
            "helpers.surcharge(amount)",
        ),
        ("time.time", "from helpers import late\n", "late(amount)"),
        (
            "config.READY",
            "from gate import ready\n",
            "1 if ready() else 0",
        ),
        ("os.getenv", "from gate import ready\n", "int(ready())"),
        ("config.rate", "from helpers import *\n", "len(amount)"),
        (
            "config.rate",
            "from helpers import surcharge\n",
            "list(map(surcharge, amount))",
        ),
        (
            "config.rate",
            "from helpers import LIMIT\n",
            "amount + LIMIT",
        ),
        ("config.rate", "", "amount.total()"),
        ("config.rate", "", "amount.total"),
        ("config.rate", "", "region(amount)"),
    ] {
        let source = format!("{imports}\n\ndef tax_for(amount, region):\n    return {value}\n");
        assert!(!exempt_owner(&source, &patched(target))?, "{value}");
    }
    Ok(())
}

/// The same limit through a second function of the owner's file, a module
/// variable, a decorator, and a builtin's name the file binds again.
#[test]
fn an_owner_that_leaves_its_file_indirectly_stays_limited() -> Result<(), String> {
    for source in [
        "from helpers import surcharge\n\n\ndef rate_for(region):\n    return surcharge(region)\n\n\ndef tax_for(amount, region):\n    return amount * rate_for(region)\n",
        "from helpers import surcharge\n\nTABLE = [surcharge]\n\n\ndef tax_for(amount, region):\n    return max(amount, TABLE[0])\n",
        "from helpers import cached\n\n\n@cached\ndef tax_for(amount, region):\n    return amount * 2\n",
        "from helpers import surcharge\n\nmax = surcharge\n\n\ndef tax_for(amount, region):\n    return max(amount, 2)\n",
        "from helpers import surcharge as max\n\n\ndef tax_for(amount, region):\n    return max(amount, 2)\n",
        "def rate_for(region):\n    return 1\n\n\nfrom helpers import rate_for\n\n\ndef tax_for(amount, region):\n    return amount * rate_for(region)\n",
        "def tax_for(amount, region):\n    from helpers import surcharge\n\n    return amount\n",
        "def tax_for(amount, region):\n    with region:\n        return amount * 2\n",
        "class Rates:\n    def tax_for(self, amount, region):\n        return amount * 2\n",
    ] {
        assert!(!exempt_owner(source, &patched("config.rate"))?, "{source}");
    }
    Ok(())
}

#[test]
fn an_owner_that_stays_in_its_file_is_exempt() -> Result<(), String> {
    for source in [
        "import json\n\nSTEPS = (1, 2)\n\n\ndef rate_for(region):\n    return max(len(region), STEPS[0])\n\n\ndef tax_for(amount, region):\n    if amount < 0:\n        raise ValueError(f\"bad {amount}\")\n    total = 0\n    for step in range(amount):\n        total += step * rate_for(region)\n    return total\n\n\ndef dump(value):\n    return json.dumps(value)\n",
        "def tax_for(amount, region):\n    return amount if amount < 2 else tax_for(amount - 1, region)\n",
        "def tax_for(amount, region):\n    return sum(int(x) for x in region) + amount\n",
    ] {
        assert!(exempt_owner(source, &patched("config.rate"))?, "{source}");
    }
    Ok(())
}

/// #20109 review: a builtin or an operator runs the code a value brings along,
/// so the test's arguments and the defaults must be literals.
#[test]
fn a_value_that_can_carry_code_stays_limited() -> Result<(), String> {
    let call = |arguments: &str| {
        format!(
            "import helpers\nfrom subject import tax_for\n\ndef test_tax():\n    with patch(\"config.rate\", return_value=0):\n        assert tax_for({arguments}) == 0\n"
        )
    };
    let map = "def tax_for(amount, region):\n    return sum(map(region, [amount]))\n";
    for (source, arguments) in [
        (map, "10, helpers.surcharge"),
        (map, "10, region=helpers.surcharge"),
        (map, "10, *helpers.ARGS"),
        (map, "10, **helpers.KEYS"),
        (map, "10, [helpers.surcharge]"),
        (map, "10, make()"),
        (
            "import helpers\n\n\ndef tax_for(amount, region=helpers.surcharge):\n    return sum(map(region, [amount]))\n",
            "10",
        ),
        (
            "import helpers\n\n\ndef tax_for(amount, *, region=helpers.surcharge):\n    return sum(map(region, [amount]))\n",
            "10",
        ),
        (
            "import helpers\n\n\ndef local(x, f=helpers.surcharge):\n    return sum(map(f, [x]))\n\n\ndef tax_for(amount, region):\n    return local(amount)\n",
            "10, 1",
        ),
    ] {
        assert!(
            !exempt_owner(source, &call(arguments))?,
            "{source}{arguments}"
        );
    }
    let source = "def tax_for(amount, region=(1, -2)):\n    return amount * len(region)\n";
    for arguments in ["10", "-1.5, [1, \"a\"]", "10, region={\"a\": (None, True)}"] {
        assert!(exempt_owner(source, &call(arguments))?, "{arguments}");
    }
    // The owner must be called, by its name and nothing else.
    for body in [
        "quote(10)",
        "list(map(tax_for, [helpers.TAB]))",
        "tax_for(10) + tax_for(helpers.TAB)",
    ] {
        let test = call("10").replace("tax_for(10) ==", &format!("{body} =="));
        assert!(!exempt_owner(source, &test)?, "{body}");
    }
    Ok(())
}

/// A module variable counts only when one top-level assignment sets it to an
/// immutable literal and nothing else can bind it.
#[test]
fn a_module_variable_that_can_carry_code_stays_limited() -> Result<(), String> {
    let source = |binding: &str| {
        format!(
            "import helpers\n{binding}\n\ndef tax_for(amount, region):\n    return sum(map(TAB, [amount]))\n"
        )
    };
    let test = patched("config.rate");
    for binding in [
        "TAB = helpers.surcharge\n",
        "if True:\n    TAB = helpers.surcharge\n",
        "try:\n    TAB = helpers.surcharge\nexcept AttributeError:\n    TAB = None\n",
        "for TAB in [helpers.surcharge]:\n    pass\n",
        "(TAB := helpers.surcharge)\n",
        "TAB, U = helpers.surcharge, 1\n",
        "TAB = None\n\ndef setup():\n    global TAB\n    TAB = helpers.surcharge\n",
        "TAB = []\nTAB.append(helpers.surcharge)\n",
        "TAB = None\nglobals()[\"TAB\"] = helpers.surcharge\n",
        "TAB = None\nTAB = helpers.surcharge\n",
        "TAB = None\nimport helpers as TAB\n",
        "TAB = None\nmatch helpers.surcharge:\n    case TAB:\n        pass\n",
        "class TAB(int):\n    pass\n",
    ] {
        assert!(!exempt_owner(&source(binding), &test)?, "{binding}");
    }
    for binding in ["TAB = None\n", "TAB = (1, \"a\", -2)\n", "TAB: int = 5\n"] {
        assert!(exempt_owner(&source(binding), &test)?, "{binding}");
        let assigned = test.replace("    with", "    subject.TAB = helpers.surcharge\n    with");
        assert_ne!(assigned, test);
        assert!(!exempt_owner(&source(binding), &assigned)?, "{binding}");
    }
    Ok(())
}

const DEMO: &str = "import os\n\nLIMIT = 10\n\n\ndef greet():\n    return os.name\n\n\ndef suffix(value):\n    return \"th\"\n\n\ndef tax_for(amount, region):\n    if not 0 <= amount <= LIMIT:\n        return str(amount).strip()\n    return str(amount) + suffix(amount)\n";

fn demo_test(statement: &str) -> String {
    format!(
        "from src import subject\nfrom unittest.mock import patch\n\n\ndef test_tax(monkeypatch):\n    {statement}\n    assert subject.tax_for(1, 2) == \"1th\"\n"
    )
}

/// #21999: a patch of another function of the owner's module replaces nothing
/// the owner runs, in every recognized spelling.
#[test]
fn a_patch_of_another_function_of_the_module_is_exempt() -> Result<(), String> {
    for statement in [
        "monkeypatch.setattr(subject, \"greet\", lambda: \"yo\")",
        "monkeypatch.setattr(\"src.subject.greet\", lambda: \"yo\")",
        "monkeypatch.setattr(subject, \"added\", 1, raising=False)",
        "patch(\"src.subject.greet\", return_value=\"yo\").start()",
        "with patch(\"src.subject.greet\"):\n        pass",
        "with patch.object(subject, \"greet\", return_value=\"yo\"):\n        pass",
        "mocker.patch(\"src.subject.greet\")",
        "mocker.patch.object(subject, \"greet\")",
        // The file imports `os`, but only `greet` reads it.
        "monkeypatch.setattr(\"src.subject.os.name\", \"nt\")",
    ] {
        assert!(exempt_owner(DEMO, &demo_test(statement))?, "{statement}");
    }
    Ok(())
}

/// #21999: a patch of the owner, of anything the owner runs, or of the way the
/// test finds the owner keeps the limit, in every spelling.
#[test]
fn a_patch_of_what_the_owner_runs_stays_limited() -> Result<(), String> {
    let mut statements: Vec<String> = Vec::new();
    // The owner, its callee, its constant and a builtin it calls.
    for name in ["tax_for", "suffix", "LIMIT", "str"] {
        statements.extend([
            format!("monkeypatch.setattr(subject, \"{name}\", fake)"),
            format!("monkeypatch.setattr(subject, \"{name}\", fake, raising=False)"),
            format!("monkeypatch.setattr(\"src.subject.{name}\", fake)"),
            format!("monkeypatch.setattr(target=subject, name=\"{name}\", value=fake)"),
            format!("patch(\"src.subject.{name}\", fake).start()"),
            format!("with patch(\"src.subject.{name}\"):\n        pass"),
            format!("with patch(\"src.subject.{name}\", new=fake):\n        pass"),
            format!("with patch.object(subject, \"{name}\", fake):\n        pass"),
            format!("with patch.multiple(subject, {name}=fake):\n        pass"),
            format!("with patch.dict(subject.__dict__, {{\"{name}\": fake}}):\n        pass"),
            format!("mocker.patch(\"src.subject.{name}\", fake)"),
            format!("mocker.patch.object(subject, \"{name}\", fake)"),
            format!("monkeypatch.setitem(subject.__dict__, \"{name}\", fake)"),
            format!("monkeypatch.delattr(subject, \"{name}\")"),
            format!("with monkeypatch.context() as inner:\n        inner.setattr(subject, \"{name}\", fake)"),
            // Beside a patch that alone would be exempt.
            format!(
                "monkeypatch.setattr(subject, \"greet\", fake)\n    monkeypatch.setattr(subject, \"{name}\", fake)"
            ),
            format!(
                "monkeypatch.setattr(subject, \"greet\", fake)\n    setattr(subject, \"{name}\", fake)"
            ),
            format!(
                "monkeypatch.setattr(subject, \"greet\", fake)\n    with p(\"src.subject.{name}\", fake):\n        pass"
            ),
        ]);
    }
    statements.extend(
        [
            // The function object, by name and through a local alias.
            "monkeypatch.setattr(subject.tax_for, \"__code__\", fake.__code__)",
            "monkeypatch.setattr(\"src.subject.tax_for.__defaults__\", (1,))",
            "f = subject.tax_for\n    monkeypatch.setattr(f, \"__code__\", fake.__code__)",
            // The module the test finds the owner in.
            "monkeypatch.setattr(\"src.subject\", fake)",
            "monkeypatch.setattr(src, \"subject\", fake)",
            // Which function is replaced is not written down.
            "monkeypatch.setattr(subject, name, fake)",
            "monkeypatch.setattr(subject, \"gre\" + \"et\", fake)",
            "monkeypatch.setattr(f\"src.subject.greet\", fake)",
        ]
        .map(str::to_owned),
    );
    for statement in statements {
        assert!(!exempt_owner(DEMO, &demo_test(&statement))?, "{statement}");
    }
    Ok(())
}

/// The owner reached through a local, a fixture or an import of a replaced
/// attribute is not followed.
#[test]
fn an_owner_found_through_a_replaced_name_stays_limited() -> Result<(), String> {
    for test in [
        "import pkg\n\n\ndef test_tax(monkeypatch):\n    monkeypatch.setattr(pkg, \"api\", fake)\n    assert pkg.api.tax_for(1, 2) == \"1th\"\n",
        "import pkg\n\n\ndef test_tax(monkeypatch):\n    monkeypatch.setattr(pkg, \"api\", fake)\n    api = pkg.other\n    assert api.tax_for(1, 2) == \"1th\"\n",
        "import pkg\n\n\ndef test_tax(monkeypatch):\n    monkeypatch.setattr(pkg, \"api\", fake)\n    from pkg import api as m\n    assert m.tax_for(1, 2) == \"1th\"\n",
        "import pkg\n\n\ndef test_tax(monkeypatch, module):\n    monkeypatch.setattr(pkg, \"api\", fake)\n    assert module.tax_for(1, 2) == \"1th\"\n",
    ] {
        assert!(!exempt_owner(DEMO, test)?, "{test}");
    }
    Ok(())
}

/// A method of a built-in value runs no other file's code; a method of
/// anything else may.
#[test]
fn a_method_outside_the_built_in_values_stays_limited() -> Result<(), String> {
    for (value, expected) in [
        ("str(amount).strip().split(\",\")", true),
        ("\"-\".join(sorted([str(amount)], key=str.lower))", true),
        ("str(amount).total()", false),
        ("\"{0}\".format(amount)", false),
        ("greet.__globals__[\"greet\"]()", false),
        ("os.name.strip()", false),
    ] {
        let source = DEMO.replace("str(amount).strip()", value);
        assert!(source.contains(value), "{value}");
        let test = demo_test("monkeypatch.setattr(subject, \"greet\", lambda: 1)");
        assert_eq!(exempt_owner(&source, &test)?, expected, "{value}");
    }
    Ok(())
}

/// The version before the edit may have run what the patch replaces: then the
/// patch can make both versions answer alike. An old version that is not known
/// is refused; a function the edit adds had none.
#[test]
fn a_patch_of_what_the_old_version_ran_stays_limited() -> Result<(), String> {
    let test = demo_test("monkeypatch.setattr(subject, \"greet\", lambda: \"th\")");
    assert!(exempt_edit(DEMO, &test, Some(DEMO))?);
    assert!(exempt_edit(DEMO, &test, Some(""))?);
    assert!(!exempt_edit(DEMO, &test, None)?);
    assert!(!exempt_edit(DEMO, &test, Some("def tax_for(:\n"))?);
    let returned = "        return str(amount).strip()";
    assert!(DEMO.contains(returned));
    for (old, expected) in [
        ("        return \"greet\" + str(amount)", true),
        ("        return suffix(amount)", true),
        ("        return greet()", false),
        ("        return f\"{greet()}\"", false),
        // The call sat on a line of its own that the edit deleted.
        ("        text = greet()\n        return text", false),
        ("        return os.name", false),
        ("        return helper(amount)", false),
    ] {
        let old_source = DEMO.replace(returned, old);
        assert_eq!(
            exempt_edit(DEMO, &test, Some(&old_source))?,
            expected,
            "{old}"
        );
    }
    // The patched function was called by one the owner runs.
    let through = DEMO.replace("    return \"th\"", "    return greet()");
    assert_ne!(through, DEMO);
    assert!(!exempt_edit(DEMO, &test, Some(&through))?);
    Ok(())
}
