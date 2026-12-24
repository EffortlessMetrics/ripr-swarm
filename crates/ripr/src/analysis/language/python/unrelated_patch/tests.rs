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
    let owners = extract_owners(Path::new("src/subject.py"), owner_source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "tax_for")
        .ok_or_else(|| "owner extracts".to_string())?;
    let tests = extract_tests(Path::new("tests/test_subject.py"), test_source);
    let test = tests.first().ok_or_else(|| "test extracts".to_string())?;
    Ok(unrelated_literal_patch(test, owner, owner_source))
}

fn with_patch(statement: &str) -> String {
    format!(
        "from unittest.mock import patch\n\n\ndef test_tax():\n    {statement}\n    assert tax_for(10, \"x\") == 30\n"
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
    assert!(!unrelated_literal_patch(test, owner, ""));
    Ok(())
}

fn patched(target: &str) -> String {
    with_patch(&format!(
        "with patch(\"{target}\", return_value=0):\n        pass"
    ))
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
