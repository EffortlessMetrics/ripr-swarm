//! A Python function that tested code leads to has no confident "no test
//! path" (#21456, RIPR-SPEC-0201). Cut down from flatten-dict's reducers and
//! tox's `config` command.
#![cfg(feature = "lang-python")]

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass, check_workspace_with_config};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the finding on the line that reads `NEW`, what it says is
/// missing, and how many tests it relates.
fn finding(files: &[(&str, &str)]) -> Result<(ExposureClass, String, usize), String> {
    let (_, class, missing, related) = findings(files)?
        .into_iter()
        .next()
        .ok_or_else(|| format!("no finding for the changed line of {files:?}"))?;
    Ok((class, missing, related))
}

/// The same with its file, for the first line that reads `NEW` in each file.
type Found = (PathBuf, ExposureClass, String, usize);

fn findings(files: &[(&str, &str)]) -> Result<Vec<Found>, String> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let project = Project(std::env::temp_dir().join(format!(
        "ripr-py-caller-reach-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &project.0;
    let mut diff = String::new();
    for (path, text) in files {
        let file = root.join(path);
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        std::fs::write(&file, text).map_err(|error| format!("write {path}: {error}"))?;
        if let Some((index, line)) = text
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains("NEW"))
        {
            let old = line.replace("NEW", "OLD");
            let at = index + 1;
            diff.push_str(&format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{at} +{at} @@\n-{old}\n+{line}\n"
            ));
        }
    }
    let patch = root.join("change.diff");
    std::fs::write(&patch, diff).map_err(|error| error.to_string())?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(patch),
            ..CheckInput::default()
        },
        &config,
    )?;
    Ok(report
        .findings
        .iter()
        .filter(|finding| finding.probe.expression.contains("NEW"))
        .map(|finding| {
            (
                finding.probe.location.file.clone(),
                finding.class.clone(),
                finding.missing.join(" "),
                finding.related_tests.len(),
            )
        })
        .collect())
}

const REDUCERS: &str = "def dot(left, right):\n    return left + \"NEW\" + right\n";

const CALLED: &str = "class Base:\n    def __call__(self, left, right):\n        return self._join(left, right)\n\n    def _join(self, left, right):\n        return left + \"NEW\" + right\n";

const TABLE: &str = "import reducers\n\nTABLE = {\"dot\": reducers.dot}\n\n\ndef flatten(name):\n    return TABLE[name](\"a\", \"b\")\n";

/// A `flat` fixture that hands `flatten` on.
const FLAT_FIXTURE: &str = "import pytest\n\nfrom core import flatten\n\n\n@pytest.fixture\ndef flat():\n    return flatten\n";

/// Name, files, the test file, and what the message says it uses.
type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str, &'a str);

#[test]
fn a_function_that_tested_code_leads_to_names_the_test() -> Result<(), String> {
    let cases: &[Case<'_>] = &[
        (
            "a table in another file, read by a tested function",
            &[
                ("flat/__init__.py", "from .core import flatten\n"),
                ("flat/reducers.py", REDUCERS),
                (
                    "flat/core.py",
                    "from .reducers import dot\n\nTABLE = {\"dot\": dot}\n\n\ndef pick(name):\n    return TABLE[name]\n\n\ndef flatten(name):\n    return pick(name)(\"a\", \"b\")\n",
                ),
                (
                    "tests/test_flat.py",
                    "from flat import flatten\n\n\ndef test_flatten():\n    assert flatten(\"dot\") == \"a.b\"\n",
                ),
            ],
            "tests/test_flat.py",
            "flatten",
        ),
        (
            "a table filled by a later statement",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    "import reducers\n\nTABLE = {}\nTABLE.update(dot=reducers.dot)\n\n\ndef flatten(name):\n    return TABLE[name](\"a\", \"b\")\n",
                ),
                (
                    "test_core.py",
                    "import core\n\n\ndef test_flatten():\n    assert core.flatten(\"dot\") == \"a.b\"\n",
                ),
            ],
            "test_core.py",
            "flatten",
        ),
        (
            "a plugin module handed on, run by a fixture",
            &[
                ("app/__init__.py", ""),
                (
                    "app/show.py",
                    "def emit(value):\n    print(value + \"NEW\")\n\n\ndef add_options(parser):\n    parser.add_command(\"show\", emit)\n",
                ),
                (
                    "app/main.py",
                    "from app import show\n\n\ndef load():\n    return [show]\n\n\ndef run(args):\n    for plugin in load():\n        plugin.add_options(args)\n",
                ),
                (
                    "tests/conftest.py",
                    "import pytest\n\nfrom app.main import run\n\n\n@pytest.fixture(name=\"app\")\ndef app_fixture():\n    return run\n",
                ),
                (
                    "tests/test_app.py",
                    "def test_show(app, capsys):\n    app([\"show\"])\n    assert capsys.readouterr().out == \"a.\"\n",
                ),
            ],
            "tests/test_app.py",
            "app",
        ),
        (
            "a module the test only hands on",
            &[
                ("app/__init__.py", ""),
                (
                    "app/show.py",
                    "def emit(value):\n    return value + \"NEW\"\n\n\ndef configure(manager):\n    manager.add(emit)\n",
                ),
                (
                    "tests/test_app.py",
                    "from app import show as plugin\n\n\ndef test_show(manager):\n    manager.register(plugin)\n    assert manager.run(\"a\") == \"a.\"\n",
                ),
            ],
            "tests/test_app.py",
            "app.show",
        ),
        (
            "a function read off the module",
            &[
                ("app/__init__.py", ""),
                (
                    "app/show.py",
                    "def emit(value):\n    return value + \"NEW\"\n\n\nTABLE = {\"emit\": emit}\n",
                ),
                (
                    "tests/test_app.py",
                    "from app import show\n\n\ndef test_show(manager):\n    manager.register(show)\n    assert show.TABLE[\"emit\"](\"a\") == \"a.\"\n",
                ),
            ],
            "tests/test_app.py",
            "TABLE",
        ),
        (
            "a method that `__call__` runs for a subclass",
            &[
                ("reducers.py", CALLED),
                (
                    "core.py",
                    "from reducers import Base\n\n\nclass Dots(Base):\n    sep = \".\"\n\n\ndef flatten(name):\n    reduce = {\"dot\": Dots}[name]\n    return reduce()(\"a\", \"b\")\n",
                ),
                (
                    "test_core.py",
                    "import core\n\n\ndef test_flatten():\n    assert core.flatten(\"dot\") == \"a.b\"\n",
                ),
            ],
            "test_core.py",
            "flatten",
        ),
        (
            "a subclass in the test file runs the changed method",
            &[
                (
                    "demo.py",
                    "class Base:\n    def join(self, left):\n        return self._join(left)\n\n    def _join(self, left):\n        return left + \"NEW\"\n",
                ),
                (
                    "test_demo.py",
                    "import demo\n\n\nclass Dots(demo.Base):\n    pass\n\n\ndef test_join():\n    dots = Dots()\n    assert dots.join(\"a\") == \"a.\"\n",
                ),
            ],
            "test_demo.py",
            "Dots.join",
        ),
        (
            "a helper that a test calls",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "test_core.py",
                    "import core\n\n\ndef run(name):\n    return core.flatten(name)\n\n\ndef test_flatten():\n    assert run(\"dot\") == \"a.b\"\n",
                ),
            ],
            "test_core.py",
            "run",
        ),
        (
            "an import inside the function that uses it",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    "def flatten(name):\n    from reducers import dot\n\n    return {\"dot\": dot}[name](\"a\", \"b\")\n",
                ),
                (
                    "test_core.py",
                    "def test_flatten():\n    import core\n\n    assert core.flatten(\"dot\") == \"a.b\"\n",
                ),
            ],
            "test_core.py",
            "flatten",
        ),
        (
            "a fixture that extends the one it replaces",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                ("tests/conftest.py", FLAT_FIXTURE),
                (
                    "tests/test_core.py",
                    "import pytest\n\n\n@pytest.fixture\ndef flat(flat):\n    return flat\n\n\ndef test_flatten(flat):\n    assert flat(\"dot\") == \"a.b\"\n",
                ),
            ],
            "tests/test_core.py",
            "flat",
        ),
        (
            "a name that setup imports for the whole file",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/test_core.py",
                    "import unittest\n\n\ndef setUpModule():\n    global flatten\n    from core import flatten\n\n\nclass TestFlat(unittest.TestCase):\n    def test_flatten(self):\n        self.assertEqual(flatten(\"dot\"), \"a.b\")\n",
                ),
            ],
            "tests/test_core.py",
            "flatten",
        ),
        (
            "a test inside a version check",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/test_core.py",
                    "import sys\n\nfrom core import flatten\n\nif sys.version_info >= (3, 8):\n\n    def test_flatten():\n        assert flatten(\"dot\") == \"a.b\"\n\n\ndef test_other():\n    assert len(\"a\") == 1\n",
                ),
            ],
            "tests/test_core.py",
            "flatten",
        ),
        (
            "a class fixture that extends a shared one",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                ("tests/conftest.py", FLAT_FIXTURE),
                (
                    "tests/test_core.py",
                    "import pytest\n\n\nclass TestFlat:\n    @pytest.fixture\n    def flat(self, flat):\n        return flat\n\n    def test_flatten(self, flat):\n        assert flat(\"dot\") == \"a.b\"\n",
                ),
            ],
            "tests/test_core.py",
            "flat",
        ),
        (
            "inner scopes that use the name for something else",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/test_core.py",
                    "from core import flatten\n\n\ndef test_flatten():\n    class Fake:\n        def flatten(self):\n            return 1\n\n    assert flatten(\"dot\") == \"a.b\"\n    assert sorted([2, 1], key=lambda flatten: flatten) == [1, 2]\n    assert [flatten for flatten in [1]] == [1]\n",
                ),
            ],
            "tests/test_core.py",
            "flatten",
        ),
        (
            "a fixture that pytest runs for every test",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/conftest.py",
                    "import pytest\n\nfrom core import flatten\n\n\n@pytest.fixture(autouse=True)\ndef prepared():\n    flatten(\"dot\")\n",
                ),
                (
                    "tests/test_core.py",
                    "def test_other():\n    assert len(\"a\") == 1\n",
                ),
            ],
            "tests/test_core.py",
            "prepared",
        ),
        (
            "a fixture that a mark names",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/conftest.py",
                    "import pytest\n\nfrom core import flatten\n\n\n@pytest.fixture\ndef prepared():\n    flatten(\"dot\")\n",
                ),
                (
                    "tests/test_core.py",
                    "import pytest\n\npytestmark = pytest.mark.usefixtures(\"prepared\")\n\n\ndef test_other():\n    assert len(\"a\") == 1\n",
                ),
            ],
            "tests/test_core.py",
            "prepared",
        ),
        (
            "a method of the base class in another file",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/base.py",
                    "import unittest\n\nfrom core import flatten\n\n\nclass Base(unittest.TestCase):\n    def run_it(self):\n        return flatten(\"dot\")\n",
                ),
                (
                    "tests/test_core.py",
                    "from tests.base import Base\n\n\nclass TestFlat(Base):\n    def test_flatten(self):\n        self.assertEqual(self.run_it(), \"a.b\")\n",
                ),
            ],
            "tests/test_core.py",
            "TestFlat.run_it",
        ),
        (
            "the setup of the base class in another file",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/base.py",
                    "import unittest\n\nfrom core import flatten\n\n\nclass Base(unittest.TestCase):\n    def setUp(self):\n        self.flat = flatten(\"dot\")\n",
                ),
                (
                    "tests/test_core.py",
                    "from tests.base import Base\n\n\nclass TestFlat(Base):\n    def test_flatten(self):\n        self.assertEqual(self.flat, \"a.b\")\n",
                ),
            ],
            "tests/test_core.py",
            "TestFlat.setUp",
        ),
        (
            "a setup that extends the one of its base class",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/base.py",
                    "import unittest\n\nfrom core import flatten\n\n\nclass Base(unittest.TestCase):\n    def setUp(self):\n        self.flat = flatten(\"dot\")\n",
                ),
                (
                    "tests/test_core.py",
                    "from tests.base import Base\n\n\nclass TestFlat(Base):\n    def setUp(self):\n        super().setUp()\n\n    def test_flatten(self):\n        self.assertEqual(self.flat, \"a.b\")\n",
                ),
            ],
            "tests/test_core.py",
            "TestFlat.setUp",
        ),
        (
            "a skipped test beside the ones of its base class",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "support.py",
                    "from core import flatten\n\n\nclass Base:\n    def setUp(self):\n        self.flat = flatten(\"dot\")\n\n    def test_base(self):\n        self.assertEqual(self.flat, \"a.b\")\n",
                ),
                (
                    "tests/test_core.py",
                    "import unittest\n\nfrom support import Base\n\n\nclass TestFlat(Base, unittest.TestCase):\n    @unittest.skip(\"later\")\n    def test_extra(self):\n        self.assertEqual(self.flat, \"\")\n\n\ndef test_other():\n    assert len(\"a\") == 1\n",
                ),
            ],
            "tests/test_core.py",
            "TestFlat.setUp",
        ),
    ];
    for (name, files, test, caller) in cases {
        let (class, missing, related) = finding(files)?;
        assert_eq!(class, ExposureClass::StaticUnknown, "{name}: {missing}");
        assert!(
            missing.contains(&format!("`{test}` uses `{caller}`")),
            "{name}: {missing}"
        );
        assert_eq!(related, 0, "{name}");
    }
    Ok(())
}

#[test]
fn a_function_no_tested_code_names_keeps_no_test_path() -> Result<(), String> {
    let test = (
        "tests/test_core.py",
        "from core import flatten\n\n\ndef test_flatten():\n    assert flatten(\"dot\") == \"a.b\"\n",
    );
    let cases: &[(&str, &[(&str, &str)])] = &[
        (
            "only a function no test uses holds the table",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    "from reducers import dot\n\nTABLE = {\"dot\": dot}\n\n\ndef spare(name):\n    return TABLE[name](\"a\", \"b\")\n\n\ndef flatten(name):\n    return \"a.b\"\n",
                ),
                test,
            ],
        ),
        (
            "the tested file uses a name of its own",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    "def dot(left, right):\n    return left + right\n\n\nTABLE = {\"dot\": dot}\n\n\ndef flatten(name):\n    return TABLE[name](\"a\", \"b\")\n",
                ),
                test,
            ],
        ),
        (
            "a parameter hides the imported name",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    "from reducers import dot\n\n\ndef flatten(dot):\n    return dot\n",
                ),
                test,
            ],
        ),
        (
            "the subclass in use has a method of its own",
            &[
                ("reducers.py", CALLED),
                (
                    "core.py",
                    "from reducers import Base\n\n\nclass Dots(Base):\n    def _join(self, left, right):\n        return \"a.b\"\n\n\ndef flatten(name):\n    return Dots()(\"a\", \"b\")\n",
                ),
                test,
            ],
        ),
        (
            "the test replaces the table",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    "from reducers import dot\n\nTABLE = {\"dot\": dot}\n\n\ndef flatten(name):\n    return TABLE[name](\"a\", \"b\")\n",
                ),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef test_flatten(monkeypatch):\n    monkeypatch.setattr(core, \"TABLE\", {\"dot\": min})\n    assert core.flatten(\"dot\") == \"a\"\n",
                ),
            ],
        ),
        (
            "the test reads the name off something else",
            &[
                (
                    "demo.py",
                    "LIMIT = 3\n\n\ndef _pick(name):\n    return name + \"NEW\"\n\n\ndef get(name):\n    return [_pick][0](name)\n",
                ),
                (
                    "tests/test_demo.py",
                    "import demo\n\n\ndef test_limit():\n    assert {\"k\": 1}.get(\"k\") + demo.LIMIT == 4\n",
                ),
            ],
        ),
        (
            "the test file has a fixture of its own by that name",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                ("tests/conftest.py", FLAT_FIXTURE),
                (
                    "tests/test_core.py",
                    "import pytest\n\n\n@pytest.fixture\ndef flat():\n    return str\n\n\ndef test_flatten(flat):\n    assert flat(\"dot\") == \"dot\"\n",
                ),
            ],
        ),
        (
            "a nearer conftest has a fixture of its own by that name",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                ("tests/conftest.py", FLAT_FIXTURE),
                (
                    "tests/unit/conftest.py",
                    "import pytest\n\n\n@pytest.fixture\ndef flat():\n    return str\n",
                ),
                (
                    "tests/unit/test_core.py",
                    "def test_flatten(flat):\n    assert flat(\"dot\") == \"dot\"\n",
                ),
            ],
        ),
        (
            "the test class has a fixture of its own by that name",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                ("tests/conftest.py", FLAT_FIXTURE),
                (
                    "tests/test_core.py",
                    "import pytest\n\n\nclass TestFlat:\n    @pytest.fixture\n    def flat(self):\n        return str\n\n    def test_flatten(self, flat):\n        assert flat(\"dot\") == \"dot\"\n",
                ),
            ],
        ),
        (
            "parametrize supplies the parameter",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                ("tests/conftest.py", FLAT_FIXTURE),
                (
                    "tests/test_core.py",
                    "import pytest\n\n\n@pytest.mark.parametrize(\"flat\", [str, repr])\ndef test_flatten(flat):\n    assert flat(1) == \"1\"\n",
                ),
            ],
        ),
        (
            "only a helper no test calls uses it",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef run(name):\n    return core.flatten(name)\n\n\ndef test_other():\n    assert len(\"a\") == 1\n",
                ),
            ],
        ),
        (
            "only a skipped test uses it",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/test_core.py",
                    "import pytest\nimport core\n\n\n@pytest.mark.skip\ndef test_flatten():\n    assert core.flatten(\"dot\") == \"a.b\"\n\n\ndef test_other():\n    assert len(\"a\") == 1\n",
                ),
            ],
        ),
        (
            "an import inside another function has the name",
            &[
                ("reducers.py", REDUCERS),
                (
                    "other.py",
                    "def dot(left, right):\n    return left + right\n",
                ),
                (
                    "core.py",
                    "from other import dot\n\nTABLE = {\"dot\": dot}\n\n\ndef spare():\n    from reducers import dot\n\n    return dot\n\n\ndef flatten(name):\n    return TABLE[name](\"a\", \"b\")\n",
                ),
                test,
            ],
        ),
        (
            "a lambda parameter and a caught error hide the imported name",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    "from reducers import dot\n\n\ndef flatten(name):\n    try:\n        return (lambda dot: dot)(name)\n    except ValueError as dot:\n        return str(dot)\n",
                ),
                test,
            ],
        ),
        (
            "the test calls a method of that name on a module",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tool.py",
                    "from core import flatten\n\n\nclass Tool:\n    def run(self):\n        return flatten(\"dot\")\n",
                ),
                (
                    "tests/test_core.py",
                    "import subprocess\n\nfrom tool import Tool\n\n\ndef test_run():\n    assert isinstance(None, Tool) or subprocess.run([\"true\"]).returncode == 0\n",
                ),
            ],
        ),
        (
            "the base class of the test is not asked for the method",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/base.py",
                    "import unittest\n\nfrom core import flatten\n\n\nclass Base(unittest.TestCase):\n    def run_it(self):\n        return flatten(\"dot\")\n",
                ),
                (
                    "tests/test_core.py",
                    "from tests.base import Base\n\n\nclass TestFlat(Base):\n    def test_other(self):\n        self.assertEqual(len(\"a\"), 1)\n",
                ),
            ],
        ),
        (
            "the class that asks for the fixture is skipped",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                ("tests/conftest.py", FLAT_FIXTURE),
                (
                    "tests/test_core.py",
                    "import pytest\n\n\n@pytest.mark.skip\n@pytest.mark.usefixtures(\"flat\")\nclass TestFlat:\n    def test_flatten(self):\n        assert len(\"a\") == 1\n\n\ndef test_other():\n    assert len(\"a\") == 1\n",
                ),
            ],
        ),
        (
            "the caller calls a function of that name in another module",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tool.py",
                    "from core import flatten\n\n\nclass Tool:\n    def run(self):\n        return flatten(\"dot\")\n",
                ),
                ("app/__init__.py", ""),
                ("app/other.py", "def run():\n    return 1\n"),
                (
                    "use.py",
                    "from app import other\nfrom tool import Tool\n\n\ndef make():\n    isinstance(None, Tool)\n    return other.run()\n",
                ),
                (
                    "tests/test_core.py",
                    "import use\n\n\ndef test_make():\n    assert use.make() == 1\n",
                ),
            ],
        ),
        (
            "a setup of its own takes the place of the one of its base class",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tests/base.py",
                    "import unittest\n\nfrom core import flatten\n\n\nclass Base(unittest.TestCase):\n    def setUp(self):\n        self.flat = flatten(\"dot\")\n",
                ),
                (
                    "tests/test_core.py",
                    "from tests.base import Base\n\n\nclass TestFlat(Base):\n    def setUp(self):\n        self.flat = \"a.b\"\n\n    def test_flatten(self):\n        self.assertEqual(self.flat, \"a.b\")\n",
                ),
            ],
        ),
        (
            "the caller calls a function of that name in a module of a module",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "tool.py",
                    "from core import flatten\n\n\nclass Tool:\n    def join(self):\n        return flatten(\"dot\")\n",
                ),
                (
                    "use.py",
                    "import os\n\nfrom tool import Tool\n\n\ndef make():\n    isinstance(None, Tool)\n    return os.path.join(\"a\", \"b\")\n",
                ),
                (
                    "tests/test_core.py",
                    "import use\n\n\ndef test_make():\n    assert use.make() == \"a/b\"\n",
                ),
            ],
        ),
        (
            "a class two steps down has a method of its own",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", TABLE),
                (
                    "bases.py",
                    "from core import flatten\n\n\nclass Base:\n    def _join(self):\n        return flatten(\"dot\")\n\n\nclass Sub(Base):\n    def run(self):\n        return self._join()\n\n\nclass Leaf(Sub):\n    def _join(self):\n        return \"a\"\n",
                ),
                (
                    "tests/test_core.py",
                    "from bases import Leaf\n\n\ndef test_run():\n    assert Leaf().run() == \"a\"\n",
                ),
            ],
        ),
    ];
    for (name, files) in cases {
        let (class, missing, _) = finding(files)?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{name}: {missing}");
        assert!(!missing.contains("leads to it"), "{name}: {missing}");
    }
    Ok(())
}

/// One run keeps where a search ended without a test. A search that passed a
/// test over, because that test patches a name on the way, proves nothing for
/// the next function.
#[test]
fn a_test_passed_over_for_one_function_is_still_found_for_the_next() -> Result<(), String> {
    let table = "import middle\n\nTABLE = {\"run\": middle.middle}\n\n\ndef top(name):\n    return TABLE[name]()\n";
    let low = "def low():\n    return \"NEW low\"\n";
    let middle = "import low\n\n\ndef middle():\n    return low.low() + \"NEW\"\n";
    let test = |patched: &str| {
        format!(
            "from unittest import mock\n\nfrom table import top\n\n\ndef test_top():\n    with mock.patch(\"{patched}\", lambda: \"\"):\n        assert top(\"run\") == \"NEW\"\n"
        )
    };
    let classes = |patched: &str| -> Result<Vec<(String, ExposureClass)>, String> {
        let test = test(patched);
        let mut found: Vec<_> = findings(&[
            ("low.py", low),
            ("middle.py", middle),
            ("table.py", table),
            ("tests/test_top.py", &test),
        ])?
        .into_iter()
        .map(|(file, class, ..)| (file.display().to_string(), class))
        .collect();
        found.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(found)
    };
    let expected = |low, middle| {
        vec![
            ("low.py".to_string(), low),
            ("middle.py".to_string(), middle),
        ]
    };
    assert_eq!(
        classes("low.low")?,
        expected(ExposureClass::NoStaticPath, ExposureClass::StaticUnknown)
    );
    assert_eq!(
        classes("other.name")?,
        expected(ExposureClass::StaticUnknown, ExposureClass::StaticUnknown)
    );
    Ok(())
}

/// `Result.search` leads to `dot` through a table; `parse` makes a `Result`.
const LOOKUP: &str = "from reducers import dot\n\nTABLE = {\"dot\": dot}\n\n\nclass Result:\n    def search(self, name):\n        return TABLE[name](\"a\", \"b\")\n\n\ndef parse():\n    return Result()\n\n\ndef spare():\n    return Result()\n";

const STEPS: &str = "class Step:\n    def process(self, text):\n        return text + \"NEW\"\n\n\ndef build():\n    return [Step()]\n";

const PIPELINE: &str = "class Pipeline:\n    def __init__(self, steps):\n        self.steps = steps\n\n    def run(self, text):\n        for step in self.steps:\n            text = step.process(text)\n        return text\n\n\ndef idle(step):\n    return step.process(\"\")\n";

/// A test that makes no `Result` and calls `search` on another object.
const OTHER_OBJECT: &str = "import re\n\nimport core\n\n\ndef test_parse():\n    assert core.parse() is None\n    assert re.compile(\"a\").search(\"a\") is not None\n";

/// Every changed function behind the one method gets the same answer, in
/// whatever order they are read.
#[test]
fn given_two_changed_functions_behind_one_method_then_both_cannot_tell() -> Result<(), String> {
    let found = findings(&[
        ("reducers.py", REDUCERS),
        (
            "joins.py",
            "def under(left, right):\n    return left + \"_NEW\" + right\n",
        ),
        (
            "core.py",
            &LOOKUP
                .replace(
                    "from reducers import dot",
                    "from joins import under\nfrom reducers import dot",
                )
                .replace("{\"dot\": dot}", "{\"dot\": dot, \"under\": under}"),
        ),
        (
            "tests/test_core.py",
            "import core\n\n\ndef test_search():\n    assert core.parse().search(\"dot\") == \"ab\"\n",
        ),
    ])?;
    assert_eq!(found.len(), 2, "{found:?}");
    for (file, class, missing, related) in found {
        assert_eq!(class, ExposureClass::StaticUnknown, "{file:?}: {missing}");
        assert!(
            missing.contains("a method named `search`"),
            "{file:?}: {missing}"
        );
        assert_eq!(related, 0, "{file:?}: {missing}");
    }
    Ok(())
}

/// A dunder method keeps the limit that names how Python runs it.
#[test]
fn given_a_changed_dunder_method_then_the_apart_reading_is_not_named() -> Result<(), String> {
    let (class, missing, related) = finding(&[
        (
            "core.py",
            "class Result:\n    def __call__(self):\n        return \"NEW\"\n\n\nclass Outer:\n    def search(self):\n        return Result()\n\n\ndef parse():\n    return Outer()\n",
        ),
        (
            "tests/test_core.py",
            &OTHER_OBJECT.replace("is None", "is not None"),
        ),
    ])?;
    assert_eq!(class, ExposureClass::StaticUnknown, "{missing}");
    assert!(!missing.contains("a method named"), "{missing}");
    assert_eq!(related, 0, "{missing}");
    Ok(())
}

/// Name, files, the test file, what it uses, and where the name is called.
type ApartCase<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str, &'a str, &'a str);

/// A method of an object that one function makes and another uses (#21884):
/// one piece of tested code names the class, another calls the method's name
/// on some object. ripr cannot tell, and relates no test.
#[test]
fn given_a_class_named_in_one_place_and_its_method_called_in_another_then_cannot_tell()
-> Result<(), String> {
    let cases: &[ApartCase<'_>] = &[
        (
            "the test calls a method that leads to the function, on what another function returns",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef test_search():\n    assert core.parse().search(\"dot\") == \"aNEWb\"\n",
                ),
            ],
            "tests/test_core.py",
            "parse",
            "tests/test_core.py",
        ),
        (
            "the test file patches something else",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/test_core.py",
                    "import os\nfrom unittest.mock import patch\n\nimport core\n\n\ndef test_search():\n    with patch.object(os, \"getcwd\", return_value=\"x\"):\n        assert core.parse().search(\"d\") == \"ab\"\n",
                ),
            ],
            "tests/test_core.py",
            "parse",
            "tests/test_core.py",
        ),
        (
            "a loop in tested code calls the method on each step",
            &[
                ("steps.py", STEPS),
                ("pipeline.py", PIPELINE),
                (
                    "tests/test_pipeline.py",
                    "from pipeline import Pipeline\nfrom steps import build\n\n\ndef test_run():\n    assert Pipeline(build()).run(\"a\") == \"aNEW\"\n",
                ),
            ],
            "tests/test_pipeline.py",
            "build",
            "Pipeline.run",
        ),
        (
            "the method the test calls runs another of its class that leads on",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    &LOOKUP.replace("    def search(self, name):\n        return TABLE[name](\"a\", \"b\")", "    def search(self, name):\n        return self._pick(name)(\"a\", \"b\")\n\n    def _pick(self, name):\n        return TABLE[name]"),
                ),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef test_search():\n    assert core.parse().search(\"dot\") == \"aNEWb\"\n",
                ),
            ],
            "tests/test_core.py",
            "parse",
            "tests/test_core.py",
        ),
        (
            "a helper of the test file calls the method",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef found(result):\n    return result.search(\"dot\")\n\n\ndef test_search():\n    assert found(core.parse()) == \"aNEWb\"\n",
                ),
            ],
            "tests/test_core.py",
            "parse",
            "tests/test_core.py",
        ),
    ];
    for (name, files, test, caller, called_in) in cases {
        let (class, missing, related) = finding(files)?;
        assert_eq!(class, ExposureClass::StaticUnknown, "{name}: {missing}");
        assert!(
            missing.contains(&format!(
                "`{test}` uses `{caller}`, whose code leads to class"
            )),
            "{name}: {missing}"
        );
        assert!(
            missing.contains(&format!("`{called_in}` calls a method named")),
            "{name}: {missing}"
        );
        assert_eq!(related, 0, "{name}");
    }
    Ok(())
}

#[test]
fn given_a_class_or_its_method_name_that_no_tested_code_uses_then_no_test_path()
-> Result<(), String> {
    let cases: &[(&str, &[(&str, &str)])] = &[
        (
            "the class is made, the method's name is called nowhere",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef test_parse():\n    assert core.parse() is not None\n",
                ),
            ],
        ),
        (
            "only a function no test uses makes the class",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    &LOOKUP.replace(
                        "def parse():\n    return Result()",
                        "def parse():\n    return None",
                    ),
                ),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef test_search():\n    assert core.parse().search(\"dot\") == \"aNEWb\"\n",
                ),
            ],
        ),
        (
            "another test file calls the name",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef test_parse():\n    assert core.parse() is not None\n",
                ),
                (
                    "tests/test_other.py",
                    "import re\n\n\ndef test_search():\n    assert re.compile(\"a\").search(\"a\") is not None\n",
                ),
            ],
        ),
        (
            "only a function no test uses calls the name",
            &[
                ("steps.py", STEPS),
                ("pipeline.py", PIPELINE),
                (
                    "tests/test_pipeline.py",
                    "from pipeline import Pipeline\nfrom steps import build\n\n\ndef test_build():\n    assert len(build()) == 1\n    assert Pipeline([]).steps == []\n",
                ),
            ],
        ),
        (
            "the name is read off a module",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/test_core.py",
                    "import re\n\nimport core\n\n\ndef test_parse():\n    assert core.parse() is not None\n    assert re.search(\"a\", \"a\") is not None\n",
                ),
            ],
        ),
        (
            "tested code calls the name on `self` only",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    &LOOKUP.replace("def parse():\n    return Result()", "class Other:\n    def search(self, name):\n        return name\n\n    def run(self):\n        return self.search(\"dot\")\n\n\ndef parse():\n    return Result() and Other().run()"),
                ),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef test_parse():\n    assert core.parse() == \"dot\"\n",
                ),
            ],
        ),
        (
            "the class tested code makes replaces the method that leads on",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    &LOOKUP.replace("    def search(self, name):\n        return TABLE[name](\"a\", \"b\")", "    def search(self, name):\n        return self._pick(name)(\"a\", \"b\")\n\n    def _pick(self, name):\n        return TABLE[name]").replace("def parse():\n    return Result()", "class Fixed(Result):\n    def _pick(self, name):\n        return str.__add__\n\n\ndef parse():\n    return Fixed()"),
                ),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef test_search():\n    assert core.parse().search(\"dot\") == \"ab\"\n",
                ),
            ],
        ),
        (
            "the test patches a function between the method and the change",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    &LOOKUP.replace("TABLE[name](\"a\", \"b\")", "mid(name)").replace(
                        "def parse():",
                        "def mid(name):\n    return TABLE[name](\"a\", \"b\")\n\n\ndef parse():",
                    ),
                ),
                (
                    "tests/test_core.py",
                    "from unittest.mock import patch\n\nimport core\n\n\ndef test_search():\n    with patch(\"core.mid\", return_value=\"x\"):\n        assert core.parse().search(\"dot\") == \"x\"\n",
                ),
            ],
        ),
        (
            "the test patches the method",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef test_search(monkeypatch):\n    monkeypatch.setattr(core.Result, \"search\", lambda self, name: \"x\")\n    assert core.parse().search(\"dot\") == \"x\"\n",
                ),
            ],
        ),
        (
            "a conftest above the test patches the method",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/conftest.py",
                    "import pytest\n\nimport core\n\n\n@pytest.fixture(autouse=True)\ndef fixed(monkeypatch):\n    monkeypatch.setattr(core.Result, \"search\", lambda self, name: \"x\")\n",
                ),
                (
                    "tests/test_core.py",
                    "import core\n\n\ndef test_search():\n    assert core.parse().search(\"d\") == \"x\"\n",
                ),
            ],
        ),
        (
            "the test patches the table the method reads",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/test_core.py",
                    "from unittest.mock import patch\n\nimport core\n\n\ndef test_search():\n    with patch.dict(core.TABLE, {\"dot\": lambda left, right: \"x\"}):\n        assert core.parse().search(\"dot\") == \"x\"\n",
                ),
            ],
        ),
        (
            "tested code names the class only as what it returns",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    &LOOKUP.replace(
                        "def parse():\n    return Result()",
                        "def parse(found=None) -> Result:\n    return found",
                    ),
                ),
                ("tests/test_core.py", OTHER_OBJECT),
            ],
        ),
        (
            "tested code names the class only to check a type",
            &[
                ("reducers.py", REDUCERS),
                (
                    "core.py",
                    &LOOKUP.replace(
                        "def parse():\n    return Result()",
                        "def parse(found=None):\n    return found if isinstance(found, Result) else None",
                    ),
                ),
                ("tests/test_core.py", OTHER_OBJECT),
            ],
        ),
        (
            "the method's name is only read as an attribute, never called",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/test_core.py",
                    "from types import SimpleNamespace\n\nimport core\n\n\ndef test_parse():\n    args = SimpleNamespace(search=\"q\")\n    assert core.parse() is not None\n    assert args.search == \"q\"\n",
                ),
            ],
        ),
        (
            "a test that never runs calls the name",
            &[
                ("reducers.py", REDUCERS),
                ("core.py", LOOKUP),
                (
                    "tests/test_core.py",
                    "import pytest\n\nimport core\n\n\ndef test_parse():\n    assert core.parse() is not None\n\n\n@pytest.mark.skip\ndef test_search():\n    assert core.parse().search(\"dot\") == \"aNEWb\"\n",
                ),
            ],
        ),
    ];
    for (name, files) in cases {
        let (class, missing, _) = finding(files)?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{name}: {missing}");
        assert!(!missing.contains("leads to"), "{name}: {missing}");
    }
    Ok(())
}

/// `Step.process` looks a method up by a name it works out at run time.
const LOOKUP_STEPS: &str = "class Step:\n    def process(self, text):\n        return getattr(self, \"_on_\" + type(text).__name__)(text)\n\n    def _on_str(self, text):\n        return self._mark(text)\n\n    def _mark(self, text):\n        return text + \"NEW\"\n\n\ndef build():\n    return [Step()]\n";
const RUN_TEST: &str = "from pipeline import Pipeline\nfrom steps import build\n\n\ndef test_run():\n    assert Pipeline(build()).run(\"a\") == \"aNEW\"\n";

/// A method its class runs through `getattr(self, name)` with a name worked
/// out at run time (#23809), and what that method calls: where the method that
/// looks the name up cannot be told apart from tested, neither can they.
#[test]
fn given_a_method_run_through_a_lookup_by_name_then_cannot_tell() -> Result<(), String> {
    let lookup = "return getattr(self, \"_on_\" + type(text).__name__)(text)";
    let kept = LOOKUP_STEPS.replace(
        lookup,
        "run = getattr(self, \"_on_\" + type(text).__name__)\n        return run(text)",
    );
    let kept_with_a_type = LOOKUP_STEPS.replace(
        lookup,
        "run: object = getattr(self, \"_on_\" + type(text).__name__)\n        return run(text)",
    );
    let on_class = LOOKUP_STEPS.replace(
        &format!("    def process(self, text):\n        {lookup}"),
        "    @classmethod\n    def process(cls, text):\n        return getattr(cls, \"_on_\" + type(text).__name__)(cls(), text)",
    );
    // `__getattr__` and the like run without a call that names them.
    let in_dunder = LOOKUP_STEPS.replace(
        &format!("    def process(self, text):\n        {lookup}\n"),
        &format!("    def process(self, text):\n        return self.missing\n\n    def __getattr__(self, text):\n        {lookup}\n"),
    );
    let empty_slot =
        LOOKUP_STEPS.replace("\"_on_\" + type(text).__name__", "\"_on_str\" + text[:0]");
    let two_slots = LOOKUP_STEPS.replace(
        "\"_on_\" + type(text).__name__",
        "\"_%s_%s\" % (\"on\", type(text).__name__)",
    );
    let cases: &[(&str, &str, bool)] = &[
        ("the name is worked out at run time", LOOKUP_STEPS, true),
        ("the method is kept under a name first", &kept, true),
        (
            "the method is kept under a name with a type first",
            &kept_with_a_type,
            true,
        ),
        ("the lookup is on `cls`", &on_class, true),
        ("nothing stands in the slot", &empty_slot, true),
        ("the name has two slots", &two_slots, true),
        ("the lookup is in a method Python calls", &in_dunder, true),
    ];
    for (name, steps, said) in cases {
        let (class, missing, related) = finding(&[
            ("steps.py", steps),
            ("pipeline.py", PIPELINE),
            ("tests/test_pipeline.py", RUN_TEST),
        ])?;
        assert_eq!(class, ExposureClass::StaticUnknown, "{name}: {missing}");
        assert_eq!(related, 0, "{name}");
        assert!(
            missing.contains("tests/test_pipeline.py"),
            "{name}: {missing}"
        );
        // The finding says the lookup is why, where it is.
        assert_eq!(
            missing.contains("`getattr(self, name)` call with a name worked out at run time"),
            *said,
            "{name}: {missing}"
        );
    }
    Ok(())
}

/// The lookup reads an attribute of the object, so it says nothing where it
/// is on another object, in another class, names another method, or sits in a
/// method no tested code leads to.
#[test]
fn given_a_lookup_that_does_not_lead_to_the_method_then_no_test_path() -> Result<(), String> {
    let lookup = "getattr(self, \"_on_\" + type(text).__name__)(text)";
    let other_object = LOOKUP_STEPS.replace(
        lookup,
        "getattr(text, \"_on_\" + type(text).__name__)(text)",
    );
    let other_name = LOOKUP_STEPS.replace(lookup, "getattr(self, \"_off_str\")(text)");
    let other_class = LOOKUP_STEPS.replace(
        &format!("    def process(self, text):\n        return {lookup}\n"),
        &format!("    def process(self, text):\n        return text\n\n\nclass Other:\n    def process(self, text):\n        return {lookup}\n\n\nclass Late:\n"),
    ).replace("return [Step()]", "return [Late(), Other()]");
    let other_start = LOOKUP_STEPS.replace("\"_on_\" +", "\"_off_\" +");
    // What the lookup gives is handed on or kept, never called: a plain read
    // of a data attribute by name.
    let not_called = LOOKUP_STEPS.replace(lookup, "getattr(self, \"_on_\" + type(text).__name__)");
    let kept_not_called = LOOKUP_STEPS.replace(
        &format!("return {lookup}"),
        "kept: object = getattr(self, \"_on_\" + type(text).__name__)\n        return kept",
    );
    let unused_method = LOOKUP_STEPS.replace(
        "    def process(self, text):",
        "    def process(self, text):\n        return text\n\n    def spare(self, text):",
    );
    let cases: &[(&str, &str, &str)] = &[
        ("the lookup is on another object", &other_object, RUN_TEST),
        ("the lookup names another method", &other_name, RUN_TEST),
        ("the lookup is in another class", &other_class, RUN_TEST),
        ("what the lookup gives is not called", &not_called, RUN_TEST),
        (
            "what the lookup gives is kept under a typed name and not called",
            &kept_not_called,
            RUN_TEST,
        ),
        (
            "the name starts another way than the method's",
            &other_start,
            RUN_TEST,
        ),
        (
            "the lookup is in a method nothing calls",
            &unused_method,
            RUN_TEST,
        ),
        (
            "no test runs the pipeline",
            LOOKUP_STEPS,
            "from steps import build\n\n\ndef test_build():\n    assert build() is not None\n",
        ),
    ];
    for (name, steps, test) in cases {
        let (class, missing, _) = finding(&[
            ("steps.py", steps),
            ("pipeline.py", PIPELINE),
            ("tests/test_pipeline.py", test),
        ])?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{name}: {missing}");
    }
    Ok(())
}
