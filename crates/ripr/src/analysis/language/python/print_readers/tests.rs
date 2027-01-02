use super::*;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use std::path::Path;

const TOOL: &str = "from tape import Tape\n\n\ndef check(names):\n    if names:\n        print(\"hello\")\n    return 1\n\n\ndef main(argv):\n    return check(argv)\n\n\ndef report(names):\n    with Tape() as tape:\n        check(names)\n    return tape.text\n";

/// Whether no test of `test_module` reads what `check` prints.
fn unread(test_module: &str) -> Result<bool, String> {
    unread_when(test_module, &[], true)
}

/// The same for a guarded print (`strict`) or one that runs on every call, in
/// a workspace that also holds `helpers`.
fn unread_when(test_module: &str, helpers: &[(&str, &str)], strict: bool) -> Result<bool, String> {
    let owners = extract_owners(Path::new("app/tool.py"), TOOL);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "check")
        .ok_or("expected the check owner")?;
    let mut tests = extract_tests(Path::new("tests/test_tool.py"), test_module);
    let sources: HashMap<PathBuf, String> = helpers
        .iter()
        .chain(&[("app/tool.py", TOOL), ("tests/test_tool.py", test_module)])
        .map(|(file, source)| (PathBuf::from(file), (*source).to_string()))
        .collect();
    if !strict {
        mark_output_reads(&mut tests, &sources, |file| {
            file == Path::new("app/tool.py")
        });
    }
    if tests.is_empty() {
        return Err("the module must hold a test".to_string());
    }
    Ok(no_test_reads_output(TOOL, owner, &[], &tests, strict))
}

#[test]
fn a_test_of_plain_names_reads_no_output() -> Result<(), String> {
    for (case, source) in [
        (
            "a literal call",
            "from app.tool import check\n\n\ndef test_a():\n    assert check([\"ax\"]) == 1\n",
        ),
        (
            "a file in tmp_path",
            "from app.tool import check\n\n\ndef test_a(tmp_path):\n    path = tmp_path / \"a.txt\"\n    path.write_text(\"K\")\n    assert check([str(path)]) == 1\n",
        ),
        (
            "a parametrized call through the module",
            "import pytest\nfrom app import tool\n\n\n@pytest.mark.parametrize(\"names, want\", [([\"ax\"], 1), ([\"b\"], 1)])\ndef test_a(names, want):\n    assert tool.check(names) == want\n",
        ),
        (
            "a quiet caller and a same-file helper",
            "from app.tool import main\n\n\ndef run(names):\n    return main(list(names))\n\n\ndef test_a():\n    assert run((\"ax\",)) == 1\n",
        ),
        (
            "a unittest class",
            "import unittest\nfrom app.tool import check\n\n\nclass T(unittest.TestCase):\n    def test_a(self):\n        self.assertEqual(check([\"ax\"]), 1)\n",
        ),
        (
            "an unrelated capture in another module",
            "from app.other import check\n\n\ndef test_a(capsys):\n    check(1)\n    assert capsys.readouterr().out == \"x\"\n",
        ),
    ] {
        assert!(unread(source)?, "{case}");
    }
    Ok(())
}

#[test]
fn a_test_that_may_capture_output_is_a_reader() -> Result<(), String> {
    for (case, source) in [
        (
            "an imported capture class",
            "from tape import Tape\nfrom app.tool import check\n\n\ndef test_a():\n    with Tape() as tape:\n        assert check([1]) == 1\n    assert tape.text == \"hello\\n\"\n",
        ),
        (
            "a capture class the test file defines",
            "from tape import Tape\nfrom app.tool import check\n\n\nclass Said(Tape):\n    pass\n\n\ndef test_a():\n    with Said() as tape:\n        assert check([1]) == 1\n    assert tape.text == \"hello\\n\"\n",
        ),
        (
            "a dataclass of the test file that captures output",
            "from dataclasses import dataclass, field\nfrom tape import Tape\nfrom app.tool import check\n\n\n@dataclass\nclass Said:\n    tape: object = field(default_factory=Tape)\n\n    def of(self, names):\n        self.tape.start()\n        check(names)\n        return self.tape.stop()\n\n\ndef test_a():\n    assert check([1]) == 1\n    assert Said().of([1]) == \"hello\\n\"\n",
        ),
        (
            "a capture object of the test file",
            "from tape import Tape\nfrom app.tool import check\n\nTAPE = Tape()\n\n\ndef test_a():\n    TAPE.start()\n    check([1])\n    assert TAPE.stop() == \"hello\\n\"\n",
        ),
        (
            "a capture class through the owner's module",
            "from app import tool\n\n\ndef test_a():\n    with tool.Tape() as tape:\n        assert tool.check([1]) == 1\n    assert tape.text == \"hello\\n\"\n",
        ),
        (
            "a caller that captures the output",
            "from app.tool import check, report\n\n\ndef test_a():\n    assert check([1]) == 1\n\n\ndef test_b():\n    assert report([1]) == \"hello\\n\"\n",
        ),
        (
            "a second test captures the output",
            "from app.tool import check, main\n\n\ndef test_a():\n    assert check([1]) == 1\n\n\ndef test_b(capsys):\n    main([1])\n    assert capsys.readouterr().out == \"hello\\n\"\n",
        ),
        (
            "a helper captures the output",
            "from tape import Tape\nfrom app.tool import check\n\n\ndef said(names):\n    with Tape() as tape:\n        check(names)\n    return tape.text\n\n\ndef test_a():\n    assert said([1]) == \"hello\\n\"\n",
        ),
        (
            "the module runs as a script",
            "import subprocess\nimport sys\n\n\ndef test_a():\n    assert subprocess.check_output([sys.executable, \"app/tool.py\"]) == b\"hello\\n\"\n",
        ),
        (
            "an autouse fixture",
            "import pytest\nfrom app.tool import check\n\n\n@pytest.fixture(autouse=True)\ndef said(capsys):\n    yield\n    assert capsys.readouterr().out == \"hello\\n\"\n\n\ndef test_a():\n    assert check([1]) == 1\n",
        ),
    ] {
        assert!(!unread(source)?, "{case}");
    }
    Ok(())
}

#[test]
fn an_unknown_name_alone_does_not_read_a_print_that_always_runs() -> Result<(), String> {
    let value = (
        "tests/helpers.py",
        "import contextlib\n\n\ndef value():\n    return [1]\n\n\nclass Conn:\n    def one(self):\n        return 1\n\n\n@contextlib.contextmanager\ndef conn():\n    yield Conn()\n",
    );
    for (case, source) in [
        (
            "an input from a helper file",
            "from app.tool import check\nfrom tests.helpers import value\n\n\ndef test_a():\n    assert check(value()) == 1\n",
        ),
        (
            "an input from setUp",
            "import unittest\nfrom app.tool import check\n\n\nclass T(unittest.TestCase):\n    def setUp(self):\n        self.n = [1]\n\n    def test_a(self):\n        self.assertEqual(check(self.n), 1)\n",
        ),
        (
            "an unlisted standard module",
            "import logging\nfrom app.tool import check\n\n\ndef test_a():\n    logging.disable()\n    assert check([1]) == 1\n",
        ),
        (
            "a class of the test file",
            "from app.tool import check\n\n\nclass Row:\n    names = [1]\n\n\ndef test_a():\n    assert check(Row.names) == 1\n",
        ),
        (
            "a fixture and a caller",
            "import pytest\nfrom app.tool import main\n\n\n@pytest.fixture\ndef names():\n    return [1]\n\n\ndef test_a(names):\n    assert main(names) == 1\n",
        ),
        (
            "a checked context of a helper file that captures nothing",
            "from app.tool import check\nfrom tests.helpers import conn\n\n\ndef test_a():\n    with conn() as db:\n        assert check([db.one()]) == 1\n        assert db.one() == 1\n",
        ),
        (
            "the same through the module",
            "from app.tool import check\nfrom tests import helpers\n\n\ndef test_a():\n    with helpers.conn() as db:\n        assert check([db.one()]) == 1\n        assert db.one() == 1\n",
        ),
        (
            "a checked context of the test file",
            "from app.tool import check\n\n\nclass Conn:\n    def __enter__(self):\n        return self\n\n    def __exit__(self, *rest):\n        pass\n\n    def one(self):\n        return 1\n\n\ndef test_a():\n    with Conn() as db:\n        assert check([db.one()]) == 1\n        assert db.one() == 1\n",
        ),
        (
            "a second test that drops what capsys caught",
            "from app.tool import check, main\n\n\ndef test_a():\n    assert check([1]) == 1\n\n\ndef test_b(capsys):\n    assert main([1]) == 1\n    capsys.readouterr()\n",
        ),
        (
            "a second test that never uses capsys",
            "from app.tool import check, main\n\n\ndef test_a():\n    assert check([1]) == 1\n\n\ndef test_b(capsys):\n    assert main([1]) == 1\n",
        ),
        (
            "an unknown context that only makes the input",
            "from app.tool import check\nfrom db import session\n\n\ndef test_a():\n    with session() as rows:\n        got = check(rows.all())\n    assert got == 1\n",
        ),
        (
            "a checked database connection",
            "import sqlite3\nfrom app.tool import check\n\n\ndef test_a():\n    with sqlite3.connect(\":memory:\") as db:\n        assert check([1]) == 1\n        assert db.execute(\"select 1\").fetchone() == (1,)\n",
        ),
        (
            "a checked thread pool",
            "from concurrent.futures import ThreadPoolExecutor\nfrom app.tool import check\n\n\ndef test_a():\n    with ThreadPoolExecutor() as pool:\n        assert check([1]) == 1\n        assert pool.submit(int, 3).result() == 3\n",
        ),
        (
            "a second test that assigns what capsys caught to `_`",
            "from app.tool import check, main\n\n\ndef test_a():\n    assert check([1]) == 1\n\n\ndef test_b(capsys):\n    assert main([1]) == 1\n    _ = capsys.readouterr()\n",
        ),
        (
            "a second test that turns the capture off",
            "from app.tool import check, main\n\n\ndef test_a():\n    assert check([1]) == 1\n\n\ndef test_b(capsys):\n    with capsys.disabled():\n        assert main([1]) == 1\n",
        ),
    ] {
        assert!(unread_when(source, &[value], false)?, "{case}");
    }
    Ok(())
}

#[test]
fn a_shown_capture_reads_a_print_that_always_runs() -> Result<(), String> {
    let said = "from app.tool import check\n\n\ndef test_a():\n    assert check([1]) == 1\n\n\n";
    let helper = (
        "tests/helpers.py",
        "import contextlib\nimport io\n\n\nclass Tape:\n    def start(self):\n        self.out = io.StringIO()\n        self.block = contextlib.redirect_stdout(self.out)\n        self.block.__enter__()\n",
    );
    let again = (
        "tests/again.py",
        "import contextlib\n\nfrom tests.helpers import Tape\n\n\n@contextlib.contextmanager\ndef taped():\n    tape = Tape()\n    tape.start()\n    yield tape\n",
    );
    for (case, rest) in [
        (
            "an unknown context whose text is checked",
            "def test_b():\n    from tape import Tape\n    with Tape() as tape:\n        check([1])\n    assert tape.text == \"hello\\n\"\n",
        ),
        (
            "the text is kept in a local first",
            "def test_b():\n    from tape import Tape\n    tape = Tape()\n    with tape:\n        check([1])\n    said = tape.text\n    assert said == \"hello\\n\"\n",
        ),
        (
            "an object of a helper file that captures",
            "from tests.helpers import Tape\n\n\ndef test_b():\n    tape = Tape()\n    tape.start()\n    check([1])\n    assert tape.stop() == \"hello\\n\"\n",
        ),
        (
            "a context of a file that imports the capture",
            "from tests.again import taped\n\n\ndef test_b():\n    with taped() as tape:\n        check([1])\n    assert tape.text == \"hello\\n\"\n",
        ),
        (
            "an installed package whose name speaks of output",
            "def test_b():\n    from testfixtures import OutputCapture\n    with OutputCapture() as caught:\n        check([1])\n    caught.compare(\"hello\")\n    assert caught.captured == \"hello\"\n",
        ),
        (
            "capsys text assigned to `_` and read",
            "def test_b(capsys):\n    from app.tool import main\n    main([1])\n    _ = capsys.readouterr()\n    assert _.out == \"hello\\n\"\n",
        ),
        (
            "capsys text kept in a local",
            "def test_b(capsys):\n    from app.tool import main\n    main([1])\n    said = capsys.readouterr()\n    assert said.out == \"hello\\n\"\n",
        ),
        (
            "capsys handed on",
            "def test_b(capsys):\n    from app.tool import main\n    main([1])\n    expect(capsys, \"hello\\n\")\n",
        ),
        (
            "an object of the test file that captures",
            "import io\nimport sys\n\n\nclass Tape:\n    def start(self):\n        sys.stdout = self.out = io.StringIO()\n\n\ndef test_b():\n    tape = Tape()\n    tape.start()\n    check([1])\n    assert tape.stop() == \"hello\\n\"\n",
        ),
    ] {
        assert!(
            !unread_when(&format!("{said}{rest}"), &[helper, again], false)?,
            "{case}"
        );
    }
    Ok(())
}

/// Whether the tests of `test_tool.py` may read what `app/tool.py` prints,
/// in a workspace of `files` with both changed files.
fn file_reads(files: &[(&str, &str)]) -> Result<bool, String> {
    let sources: HashMap<PathBuf, String> = files
        .iter()
        .chain(&[("app/tool.py", TOOL)])
        .map(|(file, source)| (PathBuf::from(file), (*source).to_string()))
        .collect();
    let test_file = Path::new("tests/test_tool.py");
    let source = sources.get(test_file).ok_or("expected the test file")?;
    let mut tests = extract_tests(test_file, source);
    mark_output_reads(&mut tests, &sources, |file| {
        file == Path::new("app/tool.py")
    });
    let test = tests.first().ok_or("expected a test")?;
    Ok(test
        .constant_rebinding
        .reads_output_of
        .contains(&PathBuf::from("app/tool.py")))
}

#[test]
fn a_test_file_that_names_the_module_outside_its_tests_reads_output() -> Result<(), String> {
    let through_helper =
        "from helpers import said\n\n\ndef test_a():\n    assert said([1]) == \"hello\\n\"\n";
    let helper = "from app.tool import check\n\n\ndef said(names):\n    out = io.StringIO()\n    with redirect_stdout(out):\n        check(names)\n    return out.getvalue()\n";
    let main_test = "from app import cli\n\n\ndef test_a(capsys):\n    cli.main([1])\n    assert capsys.readouterr().out == \"hello\\n\"\n";
    for (case, files, reads) in [
        (
            "a command list in a constant",
            vec![(
                "tests/test_tool.py",
                "import subprocess\n\nCMD = [\"python\", \"-m\", \"app.tool\"]\n\n\ndef test_a():\n    assert subprocess.check_output(CMD) == b\"hello\\n\"\n",
            )],
            true,
        ),
        (
            "a fixture returns the module",
            vec![(
                "tests/test_tool.py",
                "import pytest\n\n\n@pytest.fixture\ndef mod():\n    from app import tool\n    return tool\n\n\ndef test_a(mod, capsys):\n    mod.check([1])\n    assert capsys.readouterr().out == \"hello\\n\"\n",
            )],
            true,
        ),
        (
            "an imported helper calls and captures",
            vec![
                ("tests/test_tool.py", through_helper),
                ("tests/helpers.py", helper),
            ],
            true,
        ),
        (
            "another module calls the function",
            vec![
                ("tests/test_tool.py", main_test),
                (
                    "app/cli.py",
                    "from app.tool import check\n\n\ndef main(argv):\n    return check(argv)\n",
                ),
            ],
            true,
        ),
        (
            "the other module never names it",
            vec![
                ("tests/test_tool.py", main_test),
                ("app/cli.py", "def main(argv):\n    print(\"hello\")\n"),
            ],
            false,
        ),
        (
            "the package runs as a program",
            vec![
                (
                    "tests/test_tool.py",
                    "import subprocess\nimport sys\n\n\ndef test_a():\n    assert subprocess.check_output([sys.executable, \"-m\", \"app\"]) == b\"hello\\n\"\n",
                ),
                ("app/__init__.py", ""),
            ],
            true,
        ),
        (
            "runpy runs the package",
            vec![
                (
                    "tests/test_tool.py",
                    "import runpy\n\n\ndef test_a(capsys):\n    runpy.run_module(\"app\", run_name=\"__main__\")\n    assert capsys.readouterr().out == \"hello\\n\"\n",
                ),
                ("app/__main__.py", "from app.start import go\n\ngo()\n"),
            ],
            true,
        ),
        (
            "a script of the workspace runs",
            vec![
                (
                    "tests/test_tool.py",
                    "import subprocess\nimport sys\n\n\ndef test_a():\n    assert subprocess.check_output([sys.executable, \"bin/greet.py\"]) == b\"hello\\n\"\n",
                ),
                ("bin/greet.py", "from app.tool import main\n\nmain([1])\n"),
            ],
            true,
        ),
        (
            "another program runs beside an import of the package",
            vec![
                (
                    "tests/test_tool.py",
                    "import subprocess\nfrom app import other\n\n\ndef test_a():\n    assert subprocess.check_output([\"git\", \"status\"]) == other.WANT\n",
                ),
                ("app/__init__.py", ""),
                ("app/other.py", "WANT = b\"\"\n"),
            ],
            false,
        ),
        (
            "nothing reads output",
            vec![(
                "tests/test_tool.py",
                "from app.tool import check\n\n\ndef test_a():\n    assert check([1]) == 1\n",
            )],
            false,
        ),
    ] {
        assert_eq!(file_reads(&files)?, reads, "{case}");
    }
    Ok(())
}

/// The modules of one package import each other, so asking about each of them
/// used to read the whole package again (#20592).
#[test]
fn each_file_is_read_once_for_its_imports() -> Result<(), String> {
    const MODULES: usize = 12;
    let modules = |loud: bool| {
        let mut files: Vec<(PathBuf, String)> = (0..MODULES)
            .map(|number| {
                let others: String = (0..MODULES)
                    .map(|other| format!("from pkg.m{other} import f{other}\n"))
                    .collect();
                let body = if loud && number == MODULES - 1 {
                    "    sys.stdout = None\n"
                } else {
                    "    return 1\n"
                };
                (
                    PathBuf::from(format!("pkg/m{number}.py")),
                    format!("{others}\n\ndef f{number}():\n{body}"),
                )
            })
            .collect();
        let imports: String = (0..MODULES)
            .map(|number| format!("from pkg.m{number} import f{number}\n"))
            .collect();
        for number in 0..3 {
            files.push((
                PathBuf::from(format!("tests/test_{number}.py")),
                format!(
                    "{imports}\n\ndef test_a():\n    with f0() as made:\n        assert made\n"
                ),
            ));
        }
        files.push((PathBuf::from("app/tool.py"), TOOL.to_string()));
        files.into_iter().collect::<HashMap<_, _>>()
    };
    let read = |sources: &HashMap<PathBuf, String>| {
        let mut tests: Vec<PythonTest> = (0..3)
            .filter_map(|number| {
                sources.get_key_value(Path::new(&format!("tests/test_{number}.py")))
            })
            .flat_map(|(file, source)| extract_tests(file, source))
            .collect();
        let before = IMPORT_READS.with(std::cell::Cell::get);
        mark_output_reads(&mut tests, sources, |file| file == Path::new("app/tool.py"));
        let reads = IMPORT_READS.with(std::cell::Cell::get) - before;
        let quiet: Vec<usize> = tests
            .iter()
            .map(|test| test.constant_rebinding.quiet_imports.len())
            .collect();
        (reads, quiet)
    };
    let (reads, quiet) = read(&modules(false));
    // Every module and every test file, each once.
    assert_eq!(reads, MODULES + 3);
    assert_eq!(quiet, [MODULES; 3]);
    // Every module reaches the one that takes over the output.
    let (reads, quiet) = read(&modules(true));
    assert!(reads <= MODULES + 3, "{reads} reads");
    assert_eq!(quiet, [0; 3]);
    Ok(())
}

/// A module word such as `utils` names many files, and every import of every
/// test file asked each of them for the names it defines (#20592).
#[test]
fn each_file_is_read_once_for_the_names_it_defines() {
    const PACKAGES: usize = 8;
    let read = |test_files: usize| {
        let mut sources: HashMap<PathBuf, String> = (0..PACKAGES)
            .map(|number| {
                (
                    PathBuf::from(format!("pkg{number}/utils.py")),
                    format!("class Quiet{number}:\n    pass\n\n\nasync def make{number}():\n    return 1\n"),
                )
            })
            .collect();
        sources.insert(PathBuf::from("app/tool.py"), TOOL.to_string());
        let module = "from pkg0.utils import Quiet0, make0\nfrom pkg1.utils import Quiet1, Missing\n\n\ndef test_a():\n    with Quiet0() as made:\n        assert made\n";
        let mut tests = Vec::new();
        for number in 0..test_files {
            let file = PathBuf::from(format!("tests/test_{number}.py"));
            tests.extend(extract_tests(&file, module));
            sources.insert(file, module.to_string());
        }
        let before = DEFINITION_READS.with(std::cell::Cell::get);
        mark_output_reads(&mut tests, &sources, |file| {
            file == Path::new("app/tool.py")
        });
        let reads = DEFINITION_READS.with(std::cell::Cell::get) - before;
        let quiet: Vec<Vec<String>> = tests
            .iter()
            .map(|test| test.constant_rebinding.quiet_imports.to_vec())
            .collect();
        (reads, quiet)
    };
    let (reads, quiet) = read(2);
    // Each of the eight `utils.py` once, whatever asks.
    assert_eq!(reads, PACKAGES);
    let (more_reads, more_quiet) = read(10);
    assert_eq!(more_reads, PACKAGES);
    // `Missing` is defined by no `utils.py`, so it is not a quiet name.
    let names = ["Quiet0", "make0", "Quiet1"].map(String::from);
    assert_eq!(quiet, vec![names.to_vec(); 2]);
    assert_eq!(more_quiet, vec![names.to_vec(); 10]);
}
