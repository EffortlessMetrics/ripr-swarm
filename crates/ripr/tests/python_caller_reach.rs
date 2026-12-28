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
            diff = format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{at} +{at} @@\n-{old}\n+{line}\n"
            );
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
    let found = report
        .findings
        .iter()
        .find(|finding| finding.probe.expression.contains("NEW"))
        .ok_or_else(|| format!("no finding for the changed line of {files:?}"))?;
    Ok((
        found.class.clone(),
        found.missing.join(" "),
        found.related_tests.len(),
    ))
}

const REDUCERS: &str = "def dot(left, right):\n    return left + \"NEW\" + right\n";

const CALLED: &str = "class Base:\n    def __call__(self, left, right):\n        return self._join(left, right)\n\n    def _join(self, left, right):\n        return left + \"NEW\" + right\n";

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
    ];
    for (name, files) in cases {
        let (class, missing, _) = finding(files)?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{name}: {missing}");
        assert!(!missing.contains("leads to it"), "{name}: {missing}");
    }
    Ok(())
}
