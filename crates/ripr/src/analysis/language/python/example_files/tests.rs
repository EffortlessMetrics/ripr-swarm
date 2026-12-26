use super::imports::imports;
use super::{ExampleFiles, names_the_folder, packaging_names_the_folder, settings};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Whether `file` is example code in a project of `files`.
fn is_example(files: &[(&str, &str)], file: &str) -> Result<bool, String> {
    is_example_with(files, file, |_| Ok(()))
}

fn is_example_with(
    files: &[(&str, &str)],
    file: &str,
    arrange: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<bool, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-examples-{}",
        crate::testing::unique_temp_suffix()
    ));
    let mut sources: HashMap<PathBuf, String> = HashMap::new();
    for (path, text) in files {
        let target = root.join(path);
        std::fs::create_dir_all(target.parent().unwrap_or(&root))
            .and_then(|()| std::fs::write(&target, text))
            .map_err(|error| error.to_string())?;
        if path.ends_with(".py") {
            sources.insert(PathBuf::from(path), (*text).to_string());
        }
    }
    let arranged = arrange(&root);
    let read = ExampleFiles::new(&root, &sources).is_untested_example(Path::new(file));
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    arranged.map_err(|error| error.to_string())?;
    Ok(read)
}

const APP: (&str, &str) = ("examples/app.py", "def main():\n    return 1\n");
const PROJECT: (&str, &str) = ("pyproject.toml", "[project]\nname = \"demo\"\n");
const TEST: (&str, &str) = (
    "tests/test_core.py",
    "def test_core():\n    \"\"\"Real-world examples.\"\"\"\n    assert core() == 1\n",
);

#[test]
fn an_example_that_no_test_uses_is_example_code() -> Result<(), String> {
    for (files, file) in [
        (vec![APP, PROJECT, TEST], "examples/app.py"),
        (vec![APP, ("setup.py", ""), TEST], "examples/app.py"),
        // Another example, and a file that lists the folder without importing it.
        (
            vec![
                APP,
                ("examples/two.py", "from examples import app\n"),
                ("setup.py", "find_packages(exclude=[\"examples\"])\n"),
            ],
            "examples/app.py",
        ),
        (
            vec![("examples/web/app.py", "x = 1\n"), PROJECT],
            "examples/web/app.py",
        ),
        (
            vec![
                ("libs/a/examples/app.py", "x = 1\n"),
                ("libs/a/setup.cfg", ""),
            ],
            "libs/a/examples/app.py",
        ),
    ] {
        assert!(is_example(&files, file)?, "{files:?}");
    }
    Ok(())
}

#[test]
fn anything_that_may_be_tested_or_shipped_keeps_its_findings() -> Result<(), String> {
    for (files, file) in [
        // No packaging file beside the folder.
        (vec![APP, TEST], "examples/app.py"),
        (
            vec![("src/examples/app.py", "x = 1\n"), PROJECT],
            "src/examples/app.py",
        ),
        // A package of that name.
        (
            vec![APP, PROJECT, ("examples/__init__.py", "")],
            "examples/app.py",
        ),
        // A test in the folder, or one that names it.
        (
            vec![APP, PROJECT, ("examples/test_app.py", "import app\n")],
            "examples/app.py",
        ),
        (
            vec![
                APP,
                PROJECT,
                ("tests/test_app.py", "from examples import app\n"),
            ],
            "examples/app.py",
        ),
        (
            vec![APP, PROJECT, ("conftest.py", "run('examples/app.py')\n")],
            "examples/app.py",
        ),
        // Code that is imported is not a demo program.
        (
            vec![APP, PROJECT, ("support.py", "from examples import app\n")],
            "examples/app.py",
        ),
        // The pytest settings put the folder on the import path.
        (
            vec![
                APP,
                TEST,
                (
                    "pyproject.toml",
                    "[tool.pytest.ini_options]\npythonpath = [\"examples\"]\n",
                ),
            ],
            "examples/app.py",
        ),
        (
            vec![APP, PROJECT, TEST, ("pytest.ini", "testpaths = examples\n")],
            "examples/app.py",
        ),
        (
            vec![
                APP,
                PROJECT,
                TEST,
                (
                    "pytest.toml",
                    "[pytest]\npythonpath = [\".\", \"examples\"]\n",
                ),
            ],
            "examples/app.py",
        ),
        (
            vec![
                APP,
                PROJECT,
                TEST,
                (".pytest.toml", "[pytest]\ntestpaths = [\"examples\"]\n"),
            ],
            "examples/app.py",
        ),
        (
            vec![
                APP,
                TEST,
                (
                    "pyproject.toml",
                    "[tool]\npytest.ini_options.pythonpath = [\"examples\"]\n",
                ),
            ],
            "examples/app.py",
        ),
        // The settings of a folder above.
        (
            vec![
                ("libs/a/examples/app.py", "x = 1\n"),
                ("libs/a/setup.py", ""),
                ("tox.ini", "[pytest]\npythonpath = libs/a/examples\n"),
            ],
            "libs/a/examples/app.py",
        ),
        // A doctest is a test.
        (
            vec![
                ("examples/app.py", "\"\"\"\n>>> 1 + 1\n2\n\"\"\"\n"),
                PROJECT,
            ],
            "examples/app.py",
        ),
        // Not in the folder, or not read.
        (vec![("app.py", "x = 1\n"), PROJECT], "app.py"),
        (vec![PROJECT], "examples/app.py"),
    ] {
        assert!(!is_example(&files, file)?, "{files:?}");
    }
    Ok(())
}

#[test]
fn a_test_names_the_folder_only_by_path_module_string_or_command() {
    for text in [
        "ROOT / \"examples\" / \"app.py\"",
        "run('examples/app.py')",
        "run(\"../examples\")",
        "load(\"examples.app\")",
        "load(f\"examples.{name}\")",
        "load(\"examples.\" + name)",
        "load(\"examples.%s\" % name)",
        "glob(\"examples*/app.py\")",
        "run('cd examples && python app.py')",
        "run('PYTHONPATH=examples python -m app')",
        "add(\"--dir=examples\")",
    ] {
        assert!(names_the_folder(text), "{text}");
    }
    for text in [
        "\"\"\"Handles real-world examples.\"\"\"",
        "\"Handles real-world examples.\"",
        "# more examples\n",
        "def test_examples_round_trip():",
        "my_examples = [1]",
        "for case in examples:",
        "check(cases=examples)",
    ] {
        assert!(!names_the_folder(text), "{text}");
    }
}

const PLUGIN: &str = "examples/shop-plugin/src/shop/app.py";

/// A test that reaches the module by its own name uses it: an installed
/// package, a workspace member or a path entry gives it that name.
#[test]
fn an_import_of_the_module_by_its_own_name_is_a_use() -> Result<(), String> {
    let package = "examples/shop-plugin/src/shop/__init__.py";
    for (text, more) in [
        ("from shop.app import price\n", vec![]),
        ("from shop import app\n", vec![]),
        ("import shop.app as a\n", vec![]),
        ("import app\n", vec![]),
        (
            "def test_p(): from shop.app import price; price(1)\n",
            vec![],
        ),
        ("from shop import (\n    # the demo\n    app,\n)\n", vec![]),
        ("import os, \\\n    shop.app\n", vec![]),
        ("price = import_module(\"shop.app\").price\n", vec![]),
        ("app = import_module(f\"shop.{name}\")\n", vec![]),
        // The whole of a package that is imported.
        ("import shop\n", vec![(package, "")]),
        // Through a second example.
        (
            "import other\n",
            vec![("examples/other.py", "from shop.app import price\n")],
        ),
        (
            "import shop.api\n",
            vec![(
                "examples/shop-plugin/src/shop/api.py",
                "from .app import price\n",
            )],
        ),
        // A file that no test holds, but something may run.
        ("", vec![("tool.py", "from shop.app import price\n")]),
        // In the doctest of another example.
        (
            "",
            vec![("examples/use.py", "\"\"\"\n>>> import app\n\"\"\"\n")],
        ),
    ] {
        let mut files = vec![(PLUGIN, "x = 1\n"), PROJECT, ("tests/test_app.py", text)];
        files.extend(more);
        assert!(!is_example(&files, PLUGIN)?, "{files:?}");
    }
    for (text, more) in [
        // The package of another project, and a module beside the test.
        ("from other.app import price\n", vec![]),
        (
            "from .app import price\n",
            vec![("tests/app.py", "price = 1\n")],
        ),
        // A folder without `__init__.py` runs nothing when it is imported.
        ("import shop\n", vec![]),
        // Another example is used, this one is not.
        ("import other\n", vec![("examples/other.py", "import os\n")]),
        ("important = 'app'\n", vec![]),
    ] {
        let mut files = vec![(PLUGIN, "x = 1\n"), PROJECT, ("tests/test_app.py", text)];
        files.extend(more);
        assert!(is_example(&files, PLUGIN)?, "{files:?}");
    }
    Ok(())
}

/// The use may sit anywhere outside the folder, not only in a test.
#[test]
fn a_file_outside_that_imports_or_adds_the_folder_uses_it() -> Result<(), String> {
    for text in [
        "x = 1; from examples import app\n",
        "try: from examples import app\nexcept ImportError: app = None\n",
        "def run(): from examples import app; app.main()\n",
        "from . import (\n    examples,\n)\n",
        "from .examples import app\n",
        "from . \\\n    examples import app\n",
        "sys.path.insert(0, \"examples\")\n",
        "sys.path.insert(0, str(HERE / \"examples\"))\n",
        "os.environ[\"PYTHONPATH\"] = \"examples\"\n",
        "sys.path[:0] = \"tests examples\".split()\n",
        "APPS = [\"examples.app\"]\n",
        "APP = 'examples/app.py'\n",
    ] {
        let files = [APP, PROJECT, TEST, ("runtests.py", text)];
        assert!(!is_example(&files, APP.0)?, "{text}");
    }
    for text in [
        "import sys\nprint(sys.path)\nEXTRA = \"examples\"\n",
        "print(\"important examples\")\n",
        "\"\"\"See examples/app.py.\"\"\"\nLINT = [\"src\", \"examples/\"]\n",
        "# import the module; see examples\n",
    ] {
        let files = [APP, PROJECT, TEST, ("runtests.py", text)];
        assert!(is_example(&files, APP.0)?, "{text}");
    }
    Ok(())
}

/// pytest reads the settings nearest to the tests it is given.
#[test]
fn settings_above_a_test_file_may_name_the_folder() -> Result<(), String> {
    for (settings, test) in [
        (
            (
                "tests/pytest.ini",
                "[pytest]\npythonpath = .. ../examples\n",
            ),
            "tests/unit/test_app.py",
        ),
        (
            (
                "tests/pytest.toml",
                "[pytest]\npythonpath = [\"../examples\"]\n",
            ),
            "tests/test_app.py",
        ),
        (
            (
                "libs/a/pyproject.toml",
                "[tool.pytest.ini_options]\npythonpath = [\"../../examples\"]\n",
            ),
            "libs/a/tests/test_app.py",
        ),
    ] {
        let files = [APP, PROJECT, settings, (test, "")];
        assert!(!is_example(&files, APP.0)?, "{files:?}");
    }
    let files = [
        APP,
        PROJECT,
        TEST,
        ("tests/pytest.ini", "[pytest]\npythonpath = ..\n"),
    ];
    assert!(is_example(&files, APP.0)?);
    Ok(())
}

/// A runner can be told to collect any file name.
#[test]
fn a_test_function_in_the_folder_keeps_the_findings() -> Result<(), String> {
    let check = ("examples/check_app.py", "def test_app():\n    pass\n");
    assert!(!is_example(&[APP, PROJECT, check], APP.0)?);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_link_into_the_folder_keeps_the_findings() -> Result<(), String> {
    use std::os::unix::fs::symlink;
    let files = [APP, PROJECT, TEST, ("shop/__init__.py", "")];
    for (target, link, expected) in [
        ("../examples", "shop/demo", false),
        ("../examples/app.py", "shop/app.py", false),
        ("../tests", "shop/checks", true),
        ("app.py", "examples/latest.py", true),
    ] {
        let read = is_example_with(&files, APP.0, |root| symlink(target, root.join(link)))?;
        assert_eq!(read, expected, "{link} -> {target}");
    }
    Ok(())
}

#[test]
fn one_reading_answers_for_every_file_of_a_folder() {
    let sources: HashMap<PathBuf, String> = [
        ("examples/one.py", "x = 1\n"),
        ("examples/two.py", "x = 1\n"),
        ("tests/test_core.py", "import two\n"),
    ]
    .into_iter()
    .map(|(path, text)| (PathBuf::from(path), text.to_string()))
    .collect();
    let root = Path::new("a-root-that-does-not-exist");
    let mut examples = ExampleFiles::new(root, &sources);
    // No packaging file: the workspace text is not read at all.
    assert!(!examples.is_untested_example(Path::new("examples/one.py")));
    assert!(examples.texts.is_empty());
    assert_eq!(examples.folders.len(), 1);
    assert!(!examples.is_untested_example(Path::new("examples/two.py")));
    assert_eq!(examples.folders.len(), 1);
}

#[test]
fn an_import_is_read_at_any_place_in_a_line() {
    for (text, expected) in [
        ("import a.b, c as d # e\n", vec!["a.b", "c"]),
        (
            "from a import b as c, d; import e\n",
            vec!["a.b", "a.d", "e"],
        ),
        ("from a.b import *\n", vec!["a.b"]),
        ("from .a import b\n", vec!["a.b"]),
        ("from . a import(b)\n", vec!["a.b"]),
        ("from.a import b\n", vec!["a.b"]),
        ("from a \\\n  import \\\n  b, \\\n  c\n", vec!["a.b", "a.c"]),
        (
            "from a import (  # x, y\r\n  b,\r\n  c)\r\n",
            vec!["a.b", "a.c"],
        ),
        ("run('from a import b')\n", vec!["a.b"]),
        ("raise E from error\nimport a\n", vec!["a"]),
        ("importlib.reload(a)\nre_import = 1\n", vec![]),
        ("import_module(name)\n", vec![]),
        (
            "import_module('a.b')\n__import__(\"c\")\n",
            vec!["a.b", "c"],
        ),
    ] {
        let names: Vec<String> = imports(Path::new("tests/x.py"), text)
            .iter()
            .map(|import| import.name.join("."))
            .collect();
        assert_eq!(names, expected, "{text}");
    }
}

#[test]
fn a_setup_script_names_the_folder_only_where_it_ships_it() {
    for text in [
        "setup(package_dir={\"\": \"examples\"}, py_modules=[\"app\"])\n",
        "setup(packages=find_packages(\"examples\", exclude=[\"tests\"]))\n",
        "setup(packages=find_packages(exclude=[\"tests\"]), package_dir={\"\": \"examples\"})\n",
        "setup(entry_points={\"console_scripts\": [\"run=examples.app:main\"]})\n",
    ] {
        assert!(packaging_names_the_folder(text), "{text}");
    }
    for text in [
        "setup(packages=find_packages(exclude=[\"tests\", \"examples\"]))\n",
        "setup(extras_require={\"examples\": [\"flask\"]}, description=\"With examples.\")\n",
    ] {
        assert!(!packaging_names_the_folder(text), "{text}");
    }
}

#[test]
fn a_setting_that_may_run_the_folder_names_it() {
    for (name, text) in [
        ("pytest.ini", "[pytest]\npythonpath = src examples\n"),
        (
            "setup.cfg",
            "[tool:pytest]\ntestpaths =\n    tests\n    examples\n",
        ),
        ("setup.cfg", "[options]\npackage_dir =\n    = examples\n"),
        ("tox.ini", "[testenv]\nsetenv = PYTHONPATH=examples\n"),
        (
            "pyproject.toml",
            "[tool.pytest.ini_options]\npythonpath = [\n  \"examples/web\",\n]\n",
        ),
        (
            "pyproject.toml",
            "  [tool.pytest.ini_options]\n  pythonpath = [\"examples\"]\n",
        ),
        (
            "pyproject.toml",
            "[tool]\npytest = { ini_options = { pythonpath = [\"examples\"] } }\n",
        ),
        (
            "pyproject.toml",
            "\u{feff}[ tool . pytest ]\r\npythonpath = [\"examples\"]\r\n",
        ),
        (
            "pyproject.toml",
            "[tool.uv.workspace]\nmembers = [\"examples/*\"]\n",
        ),
        (
            "pyproject.toml",
            "[tool.setuptools.package-dir]\n\"\" = \"examples\"\n",
        ),
        (
            "pyproject.toml",
            "[tool.setuptools.packages.find]\nwhere = [\"examples\"]\n",
        ),
        (
            "pyproject.toml",
            "[tool.poetry]\npackages = [{ include = \"app.py\", from = \"examples\" }]\n",
        ),
        (
            "pyproject.toml",
            "[tool.hatch.build.targets.wheel.sources]\n\"examples\" = \"shop\"\n",
        ),
        (
            "pyproject.toml",
            "[project.scripts]\nprice = \"examples.app:price\"\n",
        ),
        ("pytest.ini", "[pytest]\naddopts = --doctest-glob=*.md\n"),
        // Not TOML that this reader knows.
        ("pyproject.toml", "[tool.pytest]\npythonpath = examples\n"),
    ] {
        assert!(settings::name_the_folder(name, text), "{name}: {text}");
    }
    for (name, text) in [
        ("pytest.ini", "[pytest]\ntestpaths = tests\n"),
        ("pytest.ini", "[pytest]\ntestpaths = my_examples\n"),
        ("pytest.ini", "[pytest]\n# not the examples\n"),
        ("pytest.ini", "[pytest]\nnorecursedirs = examples\n"),
        (
            "tox.ini",
            "[testenv]\ndeps = pytest-examples\n[flake8]\nexclude =\n    docs\n    examples\n",
        ),
        (
            "setup.cfg",
            "[metadata]\ndescription = With examples\n[options.packages.find]\nexclude =\n    examples\n[options.extras_require]\nexamples = flask\n",
        ),
        ("pyproject.toml", "[tool.ruff]\nexclude = [\"examples\"]\n"),
        (
            "pyproject.toml",
            "[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n[tool.mypy]\nfiles = \"examples\"\n",
        ),
        (
            "pyproject.toml",
            "[project]\ndescription = \"With examples\"\ndependencies = [\"pytest-examples\"]\n[project.optional-dependencies]\nexamples = [\"flask\"]\nall = [\"demo[examples]\"]\n",
        ),
        (
            "pyproject.toml",
            "[dependency-groups]\ntest = [\"pytest-examples\"]\n[tool.poetry.group.test.dependencies]\npytest-examples = \"^0.1\"\n",
        ),
        (
            "pyproject.toml",
            "[tool.setuptools.packages.find]\nexclude = [\"examples*\"]\n",
        ),
    ] {
        assert!(!settings::name_the_folder(name, text), "{name}: {text}");
    }
}
