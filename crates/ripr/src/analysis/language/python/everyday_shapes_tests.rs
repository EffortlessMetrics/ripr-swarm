#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Everyday test shapes that notice a one-line edit (#21436, #21437, #21439).
//! Every row was compared with real pytest: a credited test fails on one side only.

use super::call_chain_tests::classify;
use crate::domain::ExposureClass;

type Check = Result<(), String>;

const FILE: &str = "app/ages.py";
const TEST: &str = "tests/test_ages.py";

/// The class of the edit `old` -> `new` of the one line of `source` that
/// holds `<EDIT>`, under a test module that imports pytest and `names`.
fn class_of(
    source: &str,
    (old, new): (&str, &str),
    names: &str,
    test: &str,
    others: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    let line = source
        .lines()
        .position(|line| line.contains("<EDIT>"))
        .ok_or("the source marks no edit")?;
    let marked = source.lines().nth(line).unwrap_or_default();
    let written = source.replace("<EDIT>", new);
    let test = format!("import pytest\nfrom app.ages import {names}\n\n\n{test}");
    let mut files = vec![(FILE, written.as_str()), (TEST, test.as_str())];
    files.extend_from_slice(others);
    let finding = classify(
        &files,
        FILE,
        line + 1,
        &marked.replace("<EDIT>", old),
        &marked.replace("<EDIT>", new),
    )?;
    Ok(finding.class)
}

#[test]
fn one_member_written_over_another_needs_one_of_the_two() -> Check {
    let source = "def is_admin(role):\n    return role in (\"admin\", <EDIT>)\n";
    for (role, wanted) in [
        ("root", true),
        ("owner", true),
        ("admin", false),
        ("guest", false),
    ] {
        let test = format!(
            "def test_role():\n    assert is_admin(\"{role}\") is {}\n",
            if role == "guest" { "False" } else { "True" }
        );
        let class = class_of(source, ("\"root\"", "\"owner\""), "is_admin", &test, &[])?;
        if (class == ExposureClass::Exposed) != wanted {
            return Err(format!("{class:?} for {role}"));
        }
    }
    Ok(())
}

#[test]
fn a_table_column_of_true_and_false_is_an_exact_expectation() -> Check {
    // `json` keeps the module out of the interpreter's reach.
    let source = "import json\n\n\ndef is_big(x, **options):\n    return x <EDIT> 100\n";
    for (rows, wanted) in [
        ("(100, False), (150, True)", true),
        ("(50, False), (150, True)", false),
        ("(100, None), (150, True)", false),
    ] {
        let test = format!(
            "@pytest.mark.parametrize(\"x, want\", [{rows}])\ndef test_big(x, want):\n    assert is_big(x) is want\n"
        );
        let class = class_of(source, (">", ">="), "is_big", &test, &[])?;
        if (class == ExposureClass::Exposed) != wanted {
            return Err(format!("{class:?} for {rows}"));
        }
    }
    Ok(())
}

#[test]
fn a_table_of_the_same_name_in_another_module_is_that_modules_own() -> Check {
    let source =
        "PRICES = {\"a\": 1, \"b\": <EDIT>}\n\n\ndef price(k):\n    return PRICES.get(k, 0)\n";
    let test = "def test_price():\n    assert price(\"b\") == 2\n";
    for (other, wanted) in [
        ("PRICES = {\"a\": 9}\n", true),
        ("PRICES = {}\nPRICES[\"b\"] = 2\n", true),
        ("from app.ages import PRICES\n\nPRICES[\"b\"] = 2\n", false),
        (
            "from app.ages import *\n\nPRICES[\"b\"] = 2\nPRICES = {}\n",
            false,
        ),
        (
            "import app.ages\n\nPRICES = {}\napp.ages.PRICES[\"b\"] = 2\n",
            false,
        ),
    ] {
        let class = class_of(
            source,
            ("2", "3"),
            "price",
            test,
            &[("app/other.py", other)],
        )?;
        if (class == ExposureClass::Exposed) != wanted {
            return Err(format!("{class:?} beside\n{other}"));
        }
    }
    Ok(())
}

#[test]
fn a_changed_elif_an_earlier_arm_keeps_the_call_from_is_not_noticed() -> Check {
    let shapes = [
        "    elif x in <EDIT>:\n",
        "    elif x in (\n        1,\n        <EDIT>,\n    ):\n",
        "    elif x == <EDIT>:\n",
    ];
    for (index, elif) in shapes.into_iter().enumerate() {
        let edit = if index == 0 {
            ("(1, 2)", "(1, 3)")
        } else {
            ("2", "3")
        };
        for (arms, wanted) in [
            ("    if x > 1:\n        return \"low\"\n", false),
            (
                "    if x < 0:\n        return \"low\"\n    elif x > 1:\n        return \"low\"\n",
                false,
            ),
            ("    if x > 5:\n        return \"low\"\n", true),
        ] {
            let source =
                format!("def f(x):\n{arms}{elif}        return \"hit\"\n    return \"no\"\n");
            let result = if wanted { "hit" } else { "low" };
            let test = format!("def test_f():\n    assert f(3) == \"{result}\"\n");
            let class = class_of(&source, edit, "f", &test, &[])?;
            if (class == ExposureClass::Exposed) != wanted {
                return Err(format!("{class:?} for\n{source}"));
            }
        }
    }
    Ok(())
}

#[test]
fn a_local_bound_to_a_coroutine_run_holds_the_result() -> Check {
    let source = "async def load(n):\n    return n <EDIT> 1\n";
    let run = "def test_load():\n";
    for (imports, body, wanted) in [
        (
            "import asyncio",
            "got = asyncio.run(load(1))\n    assert got == 0",
            true,
        ),
        (
            "import asyncio",
            "got = asyncio.run(load(1), debug=True)  # loud\n    assert got == 0",
            true,
        ),
        (
            "import asyncio",
            "loop = asyncio.new_event_loop()\n    got = loop.run_until_complete(load(1))\n    assert got == 0",
            true,
        ),
        (
            "from asyncio import run",
            "got = run(load(1))\n    assert got == 0",
            true,
        ),
        (
            "from asyncio import run as go",
            "assert go(load(1)) == 0",
            true,
        ),
        // Any other `run` may drop the coroutine.
        (
            "from app.tools import run",
            "got = run(load(1))\n    assert got == 0",
            false,
        ),
        (
            "import task",
            "got = task.run(load(1))\n    assert got == 0",
            false,
        ),
        (
            "import asyncio",
            "got = asyncio.run(keep(load(1)))\n    assert got == 0",
            false,
        ),
        // The run is one part of the value, or the local is bound again.
        (
            "import asyncio",
            "got = asyncio.run(load(1)) or 0\n    assert got == 0",
            false,
        ),
        (
            "import asyncio",
            "got = asyncio.run(load(1))\n    got = 0\n    assert got == 0",
            false,
        ),
    ] {
        let test = format!("{imports}\n\n\n{run}    {body}\n");
        let class = class_of(source, ("+", "-"), "load", &test, &[])?;
        if (class == ExposureClass::Exposed) != wanted {
            return Err(format!("{class:?} for `{body}` after `{imports}`"));
        }
    }
    Ok(())
}
