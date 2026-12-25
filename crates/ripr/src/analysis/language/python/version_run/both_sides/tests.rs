#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A plain test followed on both sides of a one-line edit (#21437, #21441).
//! Every row was compared with real pytest: a credited test fails on one side only.

use crate::analysis::language::python::call_chain_tests::classify;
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

const GUARD: &str =
    "def parse_age(x):\n    if x < <EDIT>:\n        raise ValueError(\"negative\")\n    return x\n";
const COUNTER: &str = "class Counter:\n    def __init__(self, step=1):\n        self.count = 0\n        self.step = step\n\n    def add(self, k):\n        self.count += k if k > <EDIT> else 0\n\n    @property\n    def total(self):\n        return self.count * self.step\n";

fn raises(call: &str) -> String {
    format!("def test_age():\n    with pytest.raises(ValueError):\n        {call}\n")
}

#[test]
fn an_exception_check_on_an_input_the_edit_turns_is_credited() -> Check {
    for (test, wanted) in [
        (raises("parse_age(-1)"), true),
        (raises("parse_age(x=-1)"), true),
        (raises("parse_age(-5)"), false),
        (
            "def test_age():\n    with pytest.raises(ValueError, match=\"neg.tive\"):\n        parse_age(-1)\n".to_string(),
            true,
        ),
        (
            "@pytest.mark.parametrize(\"x\", [-9, -1])\ndef test_age(x):\n    with pytest.raises(ValueError):\n        parse_age(x)\n".to_string(),
            true,
        ),
        (
            "@pytest.mark.parametrize(\"x\", [-9, -2])\ndef test_age(x):\n    with pytest.raises(ValueError):\n        parse_age(x)\n".to_string(),
            false,
        ),
    ] {
        let class = class_of(GUARD, ("0", "-1"), "parse_age", &test, &[])?;
        if (class == ExposureClass::Exposed) != wanted {
            return Err(format!("{class:?} for\n{test}"));
        }
    }
    Ok(())
}

#[test]
fn state_a_method_leaves_in_the_object_is_followed() -> Check {
    for (body, wanted) in [
        ("c = Counter()\n    c.add(1)\n    assert c.count == 1", true),
        (
            "c = Counter(step=3)\n    c.add(1)\n    assert c.total == 3",
            true,
        ),
        (
            "c = Counter()\n    for k in (0, 1):\n        c.add(k)\n    assert c.count == 1",
            true,
        ),
        (
            "c = Counter()\n    c.add(5)\n    assert c.count == 5",
            false,
        ),
        // The object is replaced before it is read.
        (
            "c = Counter()\n    c.add(1)\n    c = Counter()\n    assert c.count == 0",
            false,
        ),
        // A step the interpreter does not read.
        (
            "c = Counter()\n    c.add(1)\n    print(c.count)\n    assert c.count == 1",
            false,
        ),
    ] {
        let test = format!("def test_counter():\n    {body}\n");
        let class = class_of(COUNTER, ("0", "1"), "Counter", &test, &[])?;
        if (class == ExposureClass::Exposed) != wanted {
            return Err(format!("{class:?} for\n{test}"));
        }
    }
    Ok(())
}

#[test]
fn code_that_can_change_what_the_run_reads_refuses_it() -> Check {
    let test = raises("parse_age(-1)");
    for (path, other) in [
        (
            "tests/conftest.py",
            "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef swap():\n    yield\n",
        ),
        (
            "tests/helpers.py",
            "import app.ages\n\napp.ages.parse_age = abs\n",
        ),
        (
            "tests/helpers.py",
            "def look(module, name):\n    return getattr(module, name)\n",
        ),
    ] {
        let class = class_of(GUARD, ("0", "-1"), "parse_age", &test, &[(path, other)])?;
        if class == ExposureClass::Exposed {
            return Err(format!("credited beside\n{other}"));
        }
    }
    let shadowed = GUARD.replace(
        "def parse_age",
        "class ValueError(Exception):\n    pass\n\n\ndef parse_age",
    );
    let class = class_of(&shadowed, ("0", "-1"), "parse_age", &test, &[])?;
    if class == ExposureClass::Exposed {
        return Err("credited a module's own ValueError".to_string());
    }
    for binding in [
        "ValueError = KeyError\n",
        "import builtins\n\nbuiltins.ValueError = KeyError\n",
        "from app.errors import ValueError\n",
    ] {
        let source = format!("{binding}\n\n{GUARD}");
        let class = class_of(&source, ("0", "-1"), "parse_age", &test, &[])?;
        if class == ExposureClass::Exposed {
            return Err(format!("credited after\n{binding}"));
        }
    }
    // `pytest` is another module that the test calls by that name.
    let renamed = "import fake as pytest\nfrom app.ages import parse_age\n\n\n".to_string() + &test;
    let written = GUARD.replace("<EDIT>", "-1");
    let finding = classify(
        &[(FILE, written.as_str()), (TEST, renamed.as_str())],
        FILE,
        2,
        "    if x < 0:",
        "    if x < -1:",
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("credited a check of another `pytest`".to_string());
    }
    // `Counter.count = property(...)` answers for every `self.count`.
    let described =
        format!("{COUNTER}\n\nCounter.count = property(lambda s: 1, lambda s, v: None)\n");
    let test = "def test_counter():\n    c = Counter()\n    c.add(1)\n    assert c.count == 1\n";
    let class = class_of(&described, ("0", "1"), "Counter", test, &[])?;
    if class == ExposureClass::Exposed {
        return Err("credited a field that a property answers for".to_string());
    }
    Ok(())
}
