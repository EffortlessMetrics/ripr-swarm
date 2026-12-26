use super::{is_untested_example, names_the_folder, settings_name_the_folder};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Whether `examples/app.py` is example code in a project of `files`.
fn is_example(files: &[(&str, &str)], file: &str) -> Result<bool, String> {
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
    let read = is_untested_example(&root, Path::new(file), &sources);
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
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
fn a_test_names_the_folder_only_by_import_path_module_or_string() {
    for text in [
        "import examples.app\n",
        "    from examples import app\n",
        "import os, examples\n",
        "ROOT / \"examples\" / \"app.py\"",
        "run('examples/app.py')",
        "run(\"../examples\")",
        "load(\"examples.app\")",
        "load(f\"examples.{name}\")",
        "load(\"examples.\" + name)",
        "load(\"examples.%s\" % name)",
        "glob(\"examples*/app.py\")",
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
    ] {
        assert!(!names_the_folder(text), "{text}");
    }
}

#[test]
fn only_pytest_settings_name_the_folder() {
    for (text, whole, expected) in [
        ("[pytest]\npythonpath = src examples\n", true, true),
        (
            "[tool:pytest]\ntestpaths =\n    tests\n    examples\n",
            false,
            true,
        ),
        (
            "[tool.pytest.ini_options]\npythonpath = [\n  \"examples/web\",\n]\n",
            false,
            true,
        ),
        ("[tool.ruff]\nexclude = [\"examples\"]\n", false, false),
        (
            "[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n[tool.mypy]\nexclude = \"examples\"\n",
            false,
            false,
        ),
        ("[pytest]\ntestpaths = tests\n", true, false),
        ("[pytest]\ntestpaths = my_examples\n", true, false),
    ] {
        assert_eq!(settings_name_the_folder(text, whole), expected, "{text}");
    }
}
