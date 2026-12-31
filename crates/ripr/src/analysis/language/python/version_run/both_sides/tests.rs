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
    let mut files = vec![
        ("app/__init__.py", ""),
        (FILE, written.as_str()),
        (TEST, test.as_str()),
    ];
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
            "c = Counter()\n    c.add(1)\n    seen = lambda: c.count\n    assert c.count == 1",
            false,
        ),
        (
            "c = Counter()\n    c.add(1)\n    print(c.count)\n    assert c.count == 1",
            true,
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
            "tests/conftest.py",
            "import app.ages\n\nsetattr(app.ages, \"parse_age\", abs)\n",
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
        &[
            ("app/__init__.py", ""),
            (FILE, written.as_str()),
            (TEST, renamed.as_str()),
        ],
        FILE,
        2,
        "    if x < 0:",
        "    if x < -1:",
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("credited a check of another `pytest`".to_string());
    }
    // Two paths to one file are two modules, each with its own class.
    let twice = "import pytest\nfrom app.ages import EmptyAge\nfrom src.app.ages import parse_age\n\n\ndef test_age():\n    with pytest.raises(EmptyAge):\n        parse_age(-1)\n";
    let source = "class EmptyAge(Exception):\n    pass\n\n\ndef parse_age(x):\n    if x < -1:\n        raise EmptyAge()\n    return x\n";
    let finding = classify(
        &[
            ("src/app/__init__.py", ""),
            ("src/app/ages.py", source),
            (TEST, twice),
        ],
        "src/app/ages.py",
        6,
        "    if x < 0:",
        "    if x < -1:",
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("credited a class of another module object".to_string());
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

const FIRST: &str = "def first_is_low(xs):\n    return xs[0] < <EDIT>\n";
const CHECK: &str = "def check(xs, want):\n    assert first_is_low(xs) == want\n";
const CHECKED: &str = "def test_low():\n    check([0, 9], False)\n";
const METHOD: &str = "class TestLow:\n    def check(self, xs, want):\n        assert first_is_low(xs) == want\n\n    def test_low(self):\n        self.check([0, 9], False)\n";

fn unittest(body: &str) -> String {
    format!(
        "import unittest\n\n\nclass TestLow(unittest.TestCase):\n    def test_low(self):\n        {body}\n"
    )
}

fn low(test: &str, others: &[(&str, &str)]) -> Result<ExposureClass, String> {
    class_of(FIRST, ("0", "1"), "first_is_low", test, others)
}

/// Two helpers and a loop: no rule but this one reads such a test.
const TWO: &str = "def run(xs):\n    return first_is_low(xs)\n\n\ndef check(xs, want=False):\n    got = run(xs)\n    assert got == want\n\n\ndef test_low():\n    for xs in ([5], [0]):\n        check(xs)\n";

#[test]
fn a_check_inside_the_tests_own_helper_is_followed() -> Check {
    for (test, wanted) in [
        (format!("{CHECK}\n\n{CHECKED}"), true),
        (
            format!("{CHECK}\n\n{}", CHECKED.replace("[0, 9]", "[7, 0]")),
            false,
        ),
        (
            format!("{CHECK}\n\n{}", CHECKED.replace("False", "want=False")),
            true,
        ),
        (TWO.to_string(), true),
        (
            format!(
                "{CHECK}\n\n@pytest.mark.parametrize(\"xs, want\", [([7], False), ([0], False)])\ndef test_low(xs, want):\n    print(xs)\n    check(*(xs, want))\n"
            ),
            true,
        ),
        // unittest's own checks.
        (unittest("self.assertEqual(first_is_low([0]), False)"), true),
        (
            unittest("self.assertEqual(first_is_low([7]), False)"),
            false,
        ),
        // It fails after the edit too, but names no value.
        (unittest("self.assertFalse(first_is_low([0]))"), false),
        (unittest("self.assertIs(first_is_low([0]), False)"), true),
        (
            unittest("with self.assertRaises(IndexError):\n            first_is_low([])"),
            false,
        ),
        (METHOD.to_string(), true),
        (METHOD.replace("[0, 9]", "[7, 0]"), false),
    ] {
        let class = low(&test, &[])?;
        if (class == ExposureClass::Exposed) != wanted {
            return Err(format!("{class:?} for\n{test}"));
        }
    }
    Ok(())
}

#[test]
fn a_helper_that_may_run_as_something_else_is_not_followed() -> Check {
    let silent = "def check(xs, want):\n    first_is_low(xs)\n";
    for test in [
        format!("@pytest.fixture\n{CHECK}\n\n{CHECKED}"),
        format!("{CHECK}\n\n{silent}\n\n{CHECKED}"),
        format!("{CHECK}\n\ncheck = print\n\n\n{CHECKED}"),
        format!("{CHECK}\n\nfrom app.other import check\n\n\n{CHECKED}"),
        format!("async {CHECK}\n\n{CHECKED}"),
        // The failure never leaves the helper.
        format!(
            "def check(xs, want):\n    try:\n        assert first_is_low(xs) == want\n    except AssertionError:\n        pass\n\n\n{CHECKED}"
        ),
        format!("{METHOD}\n    check = print\n"),
        format!("{METHOD}\n\nTestLow.check = print\n"),
        METHOD.replace(
            "    def check",
            "    def setup_method(self):\n        self.check = print\n\n    def check",
        ),
        // Another class of that name replaces this one.
        format!("{METHOD}\n\nclass TestLow:\n    def test_other(self):\n        pass\n"),
        format!("{silent}\n\n{}", METHOD.replace("self.check(", "check(")),
        // The class answers `assertEqual` itself.
        unittest("self.assertEqual(first_is_low([0]), False)").replace(
            "    def test_low",
            "    assertEqual = print\n\n    def test_low",
        ),
    ] {
        let class = low(&test, &[])?;
        if class == ExposureClass::Exposed {
            return Err(format!("credited\n{test}"));
        }
    }
    // Another file answers to the module's name.
    for other in [
        (
            "app/ages/__init__.py",
            "def first_is_low(xs):\n    return False\n",
        ),
        (
            "tests/app/ages.py",
            "def first_is_low(xs):\n    return False\n",
        ),
        (
            "app/swap.py",
            "import sys\nimport app.other\n\nsys.modules[\"app.ages\"] = app.other\n",
        ),
        // Another production file writes into the module.
        (
            "app/patch.py",
            "from app import ages\n\ntype.__setattr__(ages, \"first_is_low\", print)\n",
        ),
    ] {
        let class = low(TWO, &[other])?;
        if class == ExposureClass::Exposed {
            return Err(format!("credited beside {}", other.0));
        }
    }
    let patched = (
        "tests/conftest.py",
        "import tests.test_ages as ages\n\nages.check = print\n",
    );
    let class = low(&format!("{CHECK}\n\n{CHECKED}"), &[patched])?;
    if class == ExposureClass::Exposed {
        return Err("credited a helper that conftest.py replaces".to_string());
    }
    Ok(())
}

#[test]
fn a_src_layout_and_reflection_that_only_reads_keep_the_reading() -> Check {
    let written = FIRST.replace("<EDIT>", "1");
    let test = format!("from app.ages import first_is_low\n\n\n{CHECK}\n\n{CHECKED}");
    let finding = classify(
        &[
            ("src/app/__init__.py", "from app.ages import first_is_low\n"),
            ("src/app/ages.py", written.as_str()),
            (
                "src/app/look.py",
                "def look(o, name):\n    return getattr(o, name)\n",
            ),
            (TEST, test.as_str()),
        ],
        "src/app/ages.py",
        2,
        "    return xs[0] < 0",
        "    return xs[0] < 1",
    )?;
    if finding.class != ExposureClass::Exposed {
        return Err(format!("{:?}", finding.class));
    }
    Ok(())
}

#[test]
fn a_check_that_names_no_value_stays_weak() -> Check {
    // `assert is_priority(amount)` is weak by design
    // (`python_broad_boolean_assertion`), though each test fails on one side.
    for (source, edit, check, wanted) in [
        (
            "def f(x):\n    return x > <EDIT>\n",
            ("0", "1"),
            "f(x)",
            false,
        ),
        (
            "def f(x):\n    return x > <EDIT>\n",
            ("0", "1"),
            "not not f(x)",
            false,
        ),
        (
            "def f(x):\n    return x * <EDIT>\n",
            ("2", "0"),
            "f(x)",
            false,
        ),
        (
            "def f(x):\n    return x * <EDIT>\n",
            ("2", "0"),
            "f(x) == 2",
            true,
        ),
        (
            "def f(x):\n    if x > <EDIT>:\n        raise ValueError(\"high\")\n    return True\n",
            ("1", "0"),
            "f(x)",
            false,
        ),
    ] {
        let test = format!("def test_f():\n    x = 1\n    assert {check}\n");
        let class = class_of(source, edit, "f", &test, &[])?;
        if (class == ExposureClass::Exposed) != wanted {
            return Err(format!("{class:?} for {check} on\n{source}"));
        }
    }
    Ok(())
}

#[test]
fn a_function_the_test_reaches_only_through_a_caller_is_followed() -> Check {
    let source =
        "def g(x):\n    return x + <EDIT>\n\n\ndef f(x):\n    y = g(x)\n    return \"a\" * y\n";
    for (check, wanted) in [
        ("f(1) == \"aa\"", true),
        ("f(1) != \"b\"", false),
        ("len(f(1)) > 1", false),
    ] {
        let test = format!("def test_f():\n    assert {check}\n");
        let class = class_of(source, ("1", "2"), "f", &test, &[])?;
        if (class == ExposureClass::Exposed) != wanted {
            return Err(format!("{class:?} for {check}"));
        }
    }
    Ok(())
}

/// `import app.extra.ages` looks for `app/extra/ages.py`, never for a folder
/// spelled `app.extra`, so pytest stops at the import.
#[test]
fn a_folder_no_import_can_name_is_not_followed() -> Check {
    let source =
        "def parse_age(x):\n    if x < -1:\n        raise ValueError(\"negative\")\n    return x\n";
    let test = "import pytest\nfrom app.extra.ages import parse_age\n\n\ndef test_age():\n    with pytest.raises(ValueError):\n        parse_age(-1)\n";
    for (folder, wanted) in [("app/extra", true), ("app.extra", false)] {
        let (file, package) = (format!("{folder}/ages.py"), format!("{folder}/__init__.py"));
        let finding = classify(
            &[
                (package.as_str(), ""),
                (file.as_str(), source),
                (TEST, test),
            ],
            &file,
            2,
            "    if x < 0:",
            "    if x < -1:",
        )?;
        if (finding.class == ExposureClass::Exposed) != wanted {
            return Err(format!("{:?} for {folder}", finding.class));
        }
    }
    Ok(())
}
