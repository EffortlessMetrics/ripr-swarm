#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A changed fixed text that one test compares exactly (#21345).
use super::PythonTest;
use super::call_chain_tests::classify;
use super::deleted_lines_tests::analyze_with_test;
use super::distinct_text::{
    DistinctTextUse, FileLiterals, TextEdit, distinct_text_use, stands_beside_cache,
    stands_in_data_file,
};
use super::owners_tests::extract_tests;
use crate::domain::ExposureClass;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const NAMES: &str = "app/names.py";
const TEST: &str = "tests/test_names.py";
const TEXT_LINE: &str = "        return \"is not a valid Python name\"";
const SOURCE: &str = "def _reason(name):\n    if not name.isidentifier():\n        return \"is not a valid Python name\"\n    return None\n\n\ndef make(name):\n    raise ValueError(f\"The name {name!r} {_reason(name)}.\")\n";
const DIRECT: &str = "import pytest\nfrom app.names import make\n\n\ndef test_make():\n    with pytest.raises(ValueError) as raised:\n        make(\"1st\")\n    assert str(raised.value) == \"The name '1st' is not a valid Python name.\"\n";
const ROWS: &str = "import pytest\nfrom app.names import make\n\n\n@pytest.mark.parametrize(\n    (\"name\", \"reason\"),\n    [(\"1st\", \"is not a valid Python name\")],\n)\ndef test_make(name, reason):\n    with pytest.raises(ValueError) as raised:\n        make(name)\n    assert f\"The name {name!r} {reason}.\" == str(raised.value)\n";

fn pinned(files: &[(&str, &str)], new: &str, old: Option<&str>) -> Option<DistinctTextUse> {
    let sources: HashMap<PathBuf, String> = files
        .iter()
        .map(|(path, text)| (PathBuf::from(path), (*text).to_string()))
        .collect();
    let tests: Vec<PythonTest> = files
        .iter()
        .filter(|(path, _)| path.starts_with("tests/"))
        .flat_map(|(path, text)| extract_tests(Path::new(path), text))
        .collect();
    assert!(!tests.is_empty(), "the fixture must hold a test: {files:?}");
    let source = files.iter().find(|(path, _)| *path == NAMES)?.1;
    let line = source.lines().position(|text| text == new)? + 1;
    let removed: Vec<&str> = old.into_iter().collect();
    distinct_text_use(
        &TextEdit {
            file: Path::new(NAMES),
            line,
            new_line: new,
            old_line: old,
            removed_lines: &removed,
        },
        &sources,
        &tests,
        &FileLiterals::default(),
    )
}

fn pinned_by(test: &str) -> Option<DistinctTextUse> {
    pinned(
        &[(NAMES, SOURCE), (TEST, test)],
        TEXT_LINE,
        Some("        return \"cannot be used\""),
    )
}

#[test]
fn a_text_that_stands_only_on_the_changed_line_is_pinned_by_an_exact_comparison() {
    let direct = pinned_by(DIRECT);
    assert_eq!(direct.as_ref().map(|used| used.assertion_line), Some(8));
    let rows = pinned_by(ROWS);
    assert_eq!(rows.as_ref().map(|used| used.assertion_line), Some(12));
    // An added line has no old side to compare.
    let added = pinned(&[(NAMES, SOURCE), (TEST, DIRECT)], TEXT_LINE, None);
    assert!(added.is_some(), "{added:?}");
}

#[test]
fn the_text_the_edit_removes_is_pinned_too() {
    let new = "        return \"cannot be used here\"";
    let source = SOURCE.replace(TEXT_LINE, new);
    let used = pinned(&[(NAMES, &source), (TEST, DIRECT)], new, Some(TEXT_LINE));
    assert!(used.is_some(), "{used:?}");
}

#[test]
fn a_text_the_edit_only_moves_or_respells_is_not_pinned() {
    for old in [
        "    return \"is not a valid Python name\"",
        "        return \"Is not a valid Python name.\"",
        "        return \"is not a valid Python name at all\"",
        "        raise KeyError(\"is not a valid Python name\")",
    ] {
        let used = pinned(&[(NAMES, SOURCE), (TEST, DIRECT)], TEXT_LINE, Some(old));
        assert!(used.is_none(), "{old}: {used:?}");
    }
}

#[test]
fn another_string_that_can_supply_the_text_refuses_the_reading() {
    for other in [
        "TEXT = \"is not a valid Python name\"\n",
        "TEXT = \"is not a valid \" \"Python name\"\n",
        "def other(kind):\n    return f\"is not a valid {kind} name\"\n",
        "def other(kind):\n    return \"The name is not a valid %s name\" % kind\n",
        "TEXT = \"The name is not a \" + \"valid Python name\"\n",
        "def other():\n    \"\"\"It is not a valid Python name.\"\"\"\n",
        "TEXT = \"is not a valid\\x20Python name\"\n",
        "TEXT = \"is not a $kind Python name\"\n",
        "TEXT = [\"is\", \"not\", \"a\", \"valid\", \"Python\", \"name\"]\n",
        "TEXT = \"IS NOT A VALID PYTHON NAME\"\n",
        "def is_not_a_valid_python_name():\n    pass\n",
    ] {
        for path in ["app/other.py", "tests/helper.py", "conftest.py"] {
            let used = pinned(
                &[(NAMES, SOURCE), (TEST, DIRECT), (path, other)],
                TEXT_LINE,
                None,
            );
            assert!(used.is_none(), "{path}: {other}: {used:?}");
        }
    }
    // Words the text shares with an unrelated string do not refuse it.
    let unrelated = "NOTE = \"a valid Rust crate\"\n";
    let used = pinned(
        &[(NAMES, SOURCE), (TEST, DIRECT), ("app/other.py", unrelated)],
        TEXT_LINE,
        None,
    );
    assert!(used.is_some(), "{used:?}");
}

#[test]
fn a_test_that_supplies_the_text_itself_pins_nothing() {
    for test in [
        "from app.names import make\n\n\ndef test_make():\n    given = \"is not a valid Python name\"\n    assert make(given) == \"is not a valid Python name\"\n",
        "from app.names import make\n\n\ndef test_make():\n    assert make(\"is\", \"not\", \"a\", \"valid\", \"Python\", \"name\") == \"is not a valid Python name\"\n",
        "from app.names import make\n\n\ndef test_make():\n    assert make(\"is_not_a_valid_Python_name\") == \"is not a valid Python name\"\n",
    ] {
        let used = pinned_by(test);
        assert!(used.is_none(), "{test}: {used:?}");
    }
    for (from, to) in [
        ("make(name)", "make(reason)"),
        ("make(name)", "make(locals())"),
        ("make(name)", "make(f\"{reason}\")"),
        ("(name, reason)", "(name, reason, given)"),
        (
            "(\"1st\", \"is not a valid Python name\")",
            "(\"is not a valid Python name\", \"is not a valid Python name\")",
        ),
        (
            "(\"1st\", \"is not a valid Python name\")",
            "pytest.param(\"1st\", \"is not a valid Python name\", marks=pytest.mark.skip)",
        ),
    ] {
        assert!(ROWS.contains(from), "{from}");
        let test = ROWS.replace(from, to);
        let used = pinned_by(&test);
        assert!(used.is_none(), "{to}: {used:?}");
    }
}

/// One test that makes the call, then runs `check` on the exception.
fn checked(imports: &str, class: Option<&str>, body: &str) -> String {
    let (header, function, indent) = match class {
        Some(class) => (
            format!("{class}\n"),
            "    def test_make(self):\n",
            "        ",
        ),
        None => (String::new(), "def test_make():\n", "    "),
    };
    let lines: String = body
        .lines()
        .map(|line| format!("{indent}{line}\n"))
        .collect();
    format!("{imports}from app.names import make\n\n\n{header}{function}{lines}")
}

const UNITTEST: &str = "class MakeTest(unittest.TestCase):";
const RAISED: &str = "with self.assertRaises(ValueError) as raised:\n    make(\"1st\")\n";

#[test]
fn a_check_that_requires_the_text_inside_a_message_pins_it() {
    let raises = |pattern: &str| {
        checked(
            "import re\nimport pytest\n",
            None,
            &format!("with pytest.raises(ValueError, match={pattern}):\n    make(\"1st\")"),
        )
    };
    let case = |check: &str| {
        checked(
            "import unittest\n",
            Some(UNITTEST),
            &format!("{RAISED}{check}"),
        )
    };
    for test in [
        raises("\"is not a valid Python name\""),
        raises("r\"^The name '1st' is not a valid Python name\\.$\""),
        raises("re.escape(\"The name '1st' is not a valid Python name.\")"),
        case("self.assertIn(\"is not a valid Python name\", str(raised.exception))"),
        case(
            "self.assertEqual(str(raised.exception), \"The name '1st' is not a valid Python name.\")",
        ),
        checked(
            "import unittest\n",
            Some(UNITTEST),
            "with self.assertRaisesRegex(ValueError, \"is not a valid Python name\"):\n    make(\"1st\")",
        ),
        checked(
            "import pytest\n",
            None,
            "with pytest.raises(ValueError) as raised:\n    make(\"1st\")\nassert \"is not a valid Python name\" in str(raised.value)",
        ),
    ] {
        assert!(pinned_by(&test).is_some(), "{test}");
    }
}

#[test]
fn a_check_that_can_pass_without_the_text_pins_nothing() {
    let raises = |imports: &str, pattern: &str| {
        checked(
            imports,
            None,
            &format!("with pytest.raises(ValueError, match={pattern}):\n    make(\"1st\")"),
        )
    };
    let pytest = "import pytest\n";
    let case = |imports: &str, class: &str, check: &str| {
        checked(imports, Some(class), &format!("{RAISED}{check}"))
    };
    let member = "self.assertIn(\"is not a valid Python name\", str(raised.exception))";
    for test in [
        raises(pytest, "\"is not a valid Python name|cannot be\""),
        raises(pytest, "\"The name .1st. (is not a valid Python name)?\""),
        raises(pytest, "\"The name (is not a valid Python name)*\""),
        raises(pytest, "\"[is not a valid Python name]\""),
        // Not pytest's own `raises`.
        raises(
            "from tests.fakes import pytest\n",
            "\"is not a valid Python name\"",
        ),
        raises(
            "import pytest\nfrom tests.fakes import quiet\npytest.raises = quiet\n",
            "\"is not a valid Python name\"",
        ),
        // Not the library's own `TestCase`.
        case(
            "from tests.fakes import TestCase\n",
            "class MakeTest(TestCase):",
            member,
        ),
        case(
            "import unittest\n",
            "class MakeTest(unittest.TestCase, Quiet):",
            member,
        ),
        case(
            "import unittest\n",
            UNITTEST,
            "self.assertNotIn(\"is not a valid Python name\", str(raised.exception))",
        ),
        checked(
            pytest,
            None,
            "with pytest.raises(ValueError) as raised:\n    make(\"1st\")\nassert str(raised.value) in \"The name '1st' is not a valid Python name.\"",
        ),
        checked(
            pytest,
            None,
            "with pytest.raises(ValueError) as raised:\n    make(\"1st\")\nassert \"is not a valid Python name\" not in str(raised.value)",
        ),
    ] {
        assert!(pinned_by(&test).is_none(), "{test}");
    }
}

#[test]
fn a_comparison_that_may_not_run_or_may_not_be_exact_pins_nothing() {
    for (from, to) in [
        ("    with pytest", "    return\n    with pytest"),
        (
            "    with pytest",
            "    if make:\n        return\n    with pytest",
        ),
        (
            "    with pytest",
            "    pytest.skip(\"later\")\n    with pytest",
        ),
        ("def test_make", "@pytest.mark.slow\ndef test_make"),
        ("    assert str", "    if raised:\n        assert str"),
        (" == ", " != "),
        ("str(raised.value) == ", "str(raised.value) in "),
        ("str(raised.value)", "ANY"),
        (
            "def test_make",
            "def stop():\n    pytest.skip(\"x\")\n\n\ndef test_make",
        ),
    ] {
        assert!(DIRECT.contains(from), "{from}");
        let test = DIRECT.replacen(from, to, 1);
        let used = pinned_by(&test);
        assert!(used.is_none(), "{to}: {used:?}");
    }
    let hook =
        "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef no():\n    pytest.skip(\"x\")\n";
    let used = pinned(
        &[(NAMES, SOURCE), (TEST, DIRECT), ("conftest.py", hook)],
        TEXT_LINE,
        None,
    );
    assert!(used.is_none(), "{used:?}");
}

#[test]
fn a_value_that_is_not_text_is_not_read_where_a_class_defines_equality() {
    let test = DIRECT.replace("str(raised.value)", "make(\"1st\")");
    let plain = pinned_by(&test);
    assert!(plain.is_some(), "{plain:?}");
    let lenient = "class Any:\n    def __eq__(self, other):\n        return True\n";
    let files = |test: &str| {
        pinned(
            &[(NAMES, SOURCE), (TEST, test), ("app/any.py", lenient)],
            TEXT_LINE,
            None,
        )
    };
    let used = files(&test);
    assert!(used.is_none(), "{used:?}");
    let used = files(DIRECT);
    assert!(used.is_some(), "{used:?}");
    // What a run printed is text; another attribute may be anything.
    for (read, wanted) in [(".out", true), (".stderr", true), (".value", false)] {
        let used = files(&test.replace("make(\"1st\") ==", &format!("make(\"1st\"){read} ==")));
        assert_eq!(used.is_some(), wanted, "{read}: {used:?}");
    }
}

#[test]
fn a_test_file_that_imports_the_package_is_a_test_of_the_project() {
    for (imports, wanted) in [
        ("from app.names import make", true),
        ("import app\nfrom tests.tools import make", true),
        ("from app import make", true),
        ("from tests.tools import make", false),
        ("from .app import make", false),
        ("from application import make", false),
    ] {
        let test = DIRECT.replace("from app.names import make", imports);
        let used = pinned_by(&test);
        assert_eq!(
            used.as_ref().map(|used| used.imports_package),
            Some(wanted),
            "{imports}: {used:?}"
        );
    }
}

#[test]
fn a_short_common_or_interpreter_text_is_not_distinctive() {
    for text in [
        "not valid",
        "pop from empty list",
        "100% of the names",
        "the following arguments are required",
        "cannot open it: Permission denied",
    ] {
        let line = format!("        return \"{text}\"");
        let source = SOURCE.replace(TEXT_LINE, &line);
        let test = DIRECT.replace("is not a valid Python name", text);
        let used = pinned(&[(NAMES, &source), (TEST, &test)], &line, None);
        assert!(used.is_none(), "{text}: {used:?}");
    }
    // Only a line that leaves the function is read.
    let line = "        text = \"is not a valid Python name\"";
    let source = SOURCE.replace(TEXT_LINE, line);
    let used = pinned(&[(NAMES, &source), (TEST, DIRECT)], line, None);
    assert!(used.is_none(), "{used:?}");
}

#[test]
fn a_message_set_right_above_its_raise_is_pinned() {
    let read = |lines: &str, changed: &str| {
        let source = SOURCE.replace(TEXT_LINE, lines);
        pinned(&[(NAMES, &source), (TEST, DIRECT)], changed, None)
    };
    let plain = "        text = \"is not a valid Python name\"";
    for (lines, changed) in [
        (format!("{plain}\n        return text"), plain),
        (format!("{plain}\n\n        raise ValueError(text)"), plain),
        (
            format!("{plain}\n        # The caller adds the name.\n        return text"),
            plain,
        ),
        (
            "        text = (\n            \"is not a valid Python name\"\n            \" at all\"\n        )\n        return text".to_string(),
            "            \"is not a valid Python name\"",
        ),
    ] {
        let used = read(&lines, changed);
        assert!(used.is_some(), "{lines}: {used:?}");
    }
    for after in [
        "return name",
        "log(text)\n        return text",
        "if name:\n            return text",
        "text = name\n        return text",
        "raise ValueError(name.text_of)",
    ] {
        let used = read(&format!("{plain}\n        {after}"), plain);
        assert!(used.is_none(), "{after}: {used:?}");
    }
    // A name set in an inner block may not reach the line below the block.
    let inner = "            text = \"is not a valid Python name\"";
    let used = read(
        &format!("        text = name\n        if name:\n{inner}\n        return text"),
        inner,
    );
    assert!(used.is_none(), "{used:?}");
}

#[test]
fn a_data_file_beside_the_test_or_the_module_that_holds_the_text_refuses_it() -> Result<(), String>
{
    let used = pinned_by(DIRECT).ok_or("the check must pin the text")?;
    let held = "said: is not a valid Python name\n";
    for (path, text, wanted) in [
        ("tests/said.txt", held, true),
        ("tests/data/deep/said.json", held, true),
        ("app/locale/said.po", held, true),
        ("tests/said.txt", "said: something else\n", false),
        ("docs/changes.rst", held, false),
        // A data folder of its own, which only a data format speaks for.
        ("data/said.json", held, true),
        ("data/deep/said.YAML", held, true),
        ("said.txt", held, true),
        ("data/said.json", "said: something else\n", false),
        ("data/said.md", held, false),
        ("docs/said.json", held, false),
        (".cache/said.json", held, false),
        ("app/__pycache__/names.cpython-313.pyc", held, false),
    ] {
        let root = tempfile::tempdir().map_err(|error| error.to_string())?;
        for (path, text) in [(NAMES, SOURCE), (TEST, DIRECT), (path, text)] {
            let path = root.path().join(path);
            let folder = path.parent().ok_or("a file has a folder")?;
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            std::fs::write(&path, text).map_err(|error| error.to_string())?;
        }
        let found = stands_in_data_file(root.path(), Path::new(NAMES), &used);
        assert_eq!(found, wanted, "{path}");
    }
    Ok(())
}

/// #23148: ripr's own cache quotes the changed line. The folder beside a module
/// at the top of the project is the project, with its build folders.
#[test]
fn ripr_s_own_cache_beside_a_top_level_module_is_not_a_data_file() -> Result<(), String> {
    let used = pinned_by(DIRECT).ok_or("the check must pin the text")?;
    let held = "said: is not a valid Python name\n";
    for (path, cache, wanted) in [
        ("target/ripr/cache/python-file-facts/a.json", None, false),
        ("own/python-file-facts/a.json", Some("own"), false),
        ("own/said.json", Some("own"), true),
        ("own/python-file-facts/a.json", None, true),
        ("venv/lib/said.txt", None, false),
        ("names.json", None, true),
        ("locale/en.json", None, true),
        ("said.txt", None, true),
    ] {
        let root = tempfile::tempdir().map_err(|error| error.to_string())?;
        for (path, text) in [("names.py", SOURCE), (TEST, DIRECT), (path, held)] {
            let path = root.path().join(path);
            let folder = path.parent().ok_or("a file has a folder")?;
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            std::fs::write(&path, text).map_err(|error| error.to_string())?;
        }
        let cache = root.path().join(cache.unwrap_or("target/ripr/cache"));
        let found = stands_beside_cache(root.path(), &cache, Path::new("names.py"), &used);
        assert_eq!(found, wanted, "{path} {cache:?}");
    }
    Ok(())
}

/// Other files that repeat the changed line and supply it to no test (#23533):
/// saved reports, the diff itself, coverage's pages, an environment.
#[test]
fn a_report_a_saved_diff_and_coverage_pages_are_not_data_files() -> Result<(), String> {
    let used = pinned_by(DIRECT).ok_or("the check must pin the text")?;
    let held = "said: is not a valid Python name\n";
    let json = "{\"canonical_gap_id\": \"g\", \"line\": \"is not a valid Python name\"}";
    let stored = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/python_distinct_text_compared_exactly/expected/human.txt");
    let mut text_report = std::fs::read_to_string(stored).map_err(|error| error.to_string())?;
    text_report.push_str(held);
    for (files, wanted) in [
        (vec![("report.json", json)], false),
        (vec![("out.txt", text_report.as_str())], false),
        (vec![("change.diff", held)], false),
        (vec![("fix.patch", held)], false),
        (vec![("tests/data/change.diff", held)], true),
        (vec![("htmlcov/names_py.html", held)], false),
        (vec![("env/pyvenv.cfg", ""), ("env/said.json", held)], false),
        (vec![("env/said.json", held)], true),
    ] {
        for module in ["names.py", NAMES] {
            let root = tempfile::tempdir().map_err(|error| error.to_string())?;
            for (path, text) in [(module, SOURCE), (TEST, DIRECT)].iter().chain(&files) {
                let path = root.path().join(path);
                let folder = path.parent().ok_or("a file has a folder")?;
                std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
                std::fs::write(&path, text).map_err(|error| error.to_string())?;
            }
            let cache = root.path().join("target/ripr/cache");
            let found = stands_beside_cache(root.path(), &cache, Path::new(module), &used);
            assert_eq!(found, wanted, "{module} {files:?}");
        }
    }
    Ok(())
}

/// A test that asks a document for the text runs no changed line. The search
/// for data files leaves prose out, so the test itself is refused.
#[test]
fn a_test_that_reads_a_file_for_the_text_is_refused() {
    let check = "    assert \"is not a valid Python name\" in text\n";
    let head = "from pathlib import Path\nfrom app.names import make\n\n\n";
    let with_output = format!(
        "{head}def shown():\n    return Path(\"a\").read_text()\n\n\ndef test_make(capsys):\n    make(\"1st\")\n    text = capsys.readouterr().out\n{check}"
    );
    assert!(pinned_by(&with_output).is_some(), "{with_output}");
    for test in [
        format!("{head}def test_make():\n    text = Path(\"README.md\").read_text()\n{check}"),
        format!(
            "{head}def test_make():\n    with open(\"README.md\") as file:\n        text = file.read()\n{check}"
        ),
        format!(
            "{head}text = Path(\"README.md\").read_text()\n\n\ndef test_make():\n    make(\"1st\")\n{check}"
        ),
        format!(
            "{head}def shown():\n    return Path(\"a\").read_bytes().decode()\n\n\ndef test_make():\n    text = shown()\n{check}"
        ),
    ] {
        assert!(pinned_by(&test).is_none(), "{test}");
    }
    let fixture = format!("{head}def test_make(readme):\n    text = readme\n{check}");
    let conftest = "import pytest\nfrom pathlib import Path\n\n\n@pytest.fixture\ndef readme():\n    return Path(\"README.md\").read_text()\n";
    for (conftest, wanted) in [
        (conftest.to_string(), false),
        (
            conftest.replace("Path(\"README.md\").read_text()", "str(4)"),
            true,
        ),
    ] {
        let used = pinned(
            &[
                (NAMES, SOURCE),
                (TEST, &fixture),
                ("tests/conftest.py", &conftest),
            ],
            TEXT_LINE,
            Some("        return \"cannot be used\""),
        );
        assert_eq!(used.is_some(), wanted, "{conftest}");
    }
}

/// A command line test, which calls no changed function by name, and one that
/// replaces another function of the project (tox).
#[test]
fn a_test_of_the_command_line_is_credited_also_beside_a_replaced_name() -> Result<(), String> {
    let work = "class UserError(Exception):\n    pass\n\n\ndef run(args):\n    if not args:\n        msg = \"needs one task name\"\n        raise UserError(msg)\n    return 0\n\n\ndef show(args):\n    return 0\n";
    let cli = "import sys\nfrom app import work\n\nTABLE = {\"run\": work.run, \"show\": work.show}\n\n\ndef main(argv):\n    try:\n        return TABLE[argv[0]](argv[1:])\n    except work.UserError as error:\n        print(error, file=sys.stderr)\n        return 2\n";
    let plain = "from app import cli, work\n\n\ndef test_run(capsys):\n    assert cli.main([\"run\"]) == 2\n    assert \"needs one task name\" in capsys.readouterr().err\n";
    let replaced = plain.replace("(capsys)", "(capsys, monkeypatch)").replace(
        "    assert cli",
        "    monkeypatch.setattr(work, \"show\", print)\n    assert cli",
    );
    for (test, wanted) in [
        (plain.to_string(), true),
        (replaced.clone(), true),
        // The stand-in prints the text itself.
        (
            replaced.replace("print)", "lambda args: print(\"needs one task name\"))"),
            false,
        ),
        (
            replaced.replace("capsys.readouterr().err", "work.show.said"),
            false,
        ),
        // The replaced name is one of the arguments, spelled like the owner.
        (
            replaced.replace("work, \"show\", print", "\"sys.argv\", [\"app\", \"run\"]"),
            true,
        ),
        // A mock told to hold anything.
        (
            replaced.replace(
                "    assert cli",
                "    work.show.err.__contains__.return_value = True\n    assert cli",
            ),
            false,
        ),
    ] {
        let finding = classify(
            &[
                ("app/__init__.py", ""),
                ("app/work.py", work),
                ("app/cli.py", cli),
                ("tests/test_cli.py", &test),
            ],
            "app/work.py",
            7,
            "        msg = \"wants a task\"",
            "        msg = \"needs one task name\"",
        )?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            wanted,
            "{test}: {:?} {:?}",
            finding.class,
            finding.evidence
        );
    }
    Ok(())
}

/// An added `raise X(` with its text on the next line is one finding with the
/// verdict of the text (marshmallow). Another argument is not the text's, so
/// its rows stay apart.
#[test]
fn an_added_raise_over_several_lines_is_one_finding_with_its_text() -> Result<(), String> {
    let source = "def named(value):\n    if not callable(value):\n        raise ValueError(\n            \"hook must be something callable\"\n        )\n    return value\n";
    let test = "import pytest\nfrom src.cart import named\n\n\ndef test_named():\n    with pytest.raises(ValueError) as caught:\n        named(\"a\")\n    assert \"hook must be something callable\" in str(caught.value)\n";
    let findings = analyze_with_test("wrapped-text", source, test, &[3, 4, 5], Vec::new())?;
    let seen: Vec<_> = findings
        .iter()
        .map(|finding| (finding.probe.location.line, finding.class.clone()))
        .collect();
    assert_eq!(seen, [(3, ExposureClass::Exposed)], "{findings:?}");
    assert!(
        findings[0].probe.expression.contains("something callable"),
        "{:?}",
        findings[0].probe
    );

    let second = source.replace(
        "callable\"\n        )",
        "callable\",\n            value,\n        )",
    );
    let findings = analyze_with_test(
        "wrapped-text-argument",
        &second,
        test,
        &[3, 4, 5, 6],
        Vec::new(),
    )?;
    assert!(
        findings
            .iter()
            .any(|finding| finding.probe.location.line == 5
                && finding.probe.expression.contains("value,")),
        "the second argument keeps its own finding: {findings:?}"
    );
    Ok(())
}

/// Reading the comparison of a class tells no mock what to answer (attrs).
#[test]
fn a_class_whose_comparison_a_test_reads_does_not_refuse_the_reading() -> Result<(), String> {
    let source = "def named(value):\n    if not callable(value):\n        raise ValueError(\"hook must be something callable\")\n    return value\n";
    let test = "from unittest import mock\nimport pytest\nfrom src.cart import named\n\n\ndef test_named():\n    with pytest.raises(ValueError, match=\"hook must be something callable\"):\n        named(\"a\")\n\n\ndef test_other():\n    assert named.__eq__.__name__ == '__eq__'\n";
    let exposed = |label: &str, test: &str| -> Result<bool, String> {
        Ok(analyze_with_test(label, source, test, &[3], Vec::new())?
            .iter()
            .any(|finding| {
                finding
                    .evidence
                    .iter()
                    .any(|line| line.starts_with("distinct_text: "))
            }))
    };
    let plain = test.replace(" == '__eq__'", "");
    assert!(exposed("reads-comparison", &plain)?);
    for told in [
        "    named.__eq__.return_value = True\n",
        "    named.__eq__.side_effect = len\n",
        "    named.__contains__ = len\n",
        "    setattr(named, \"__contains__\", len)\n",
    ] {
        assert!(!exposed("told", &format!("{plain}{told}"))?, "{told}");
    }
    Ok(())
}
