//! Public-API cases for a function of a Python test file that nothing can run
//! (#22204).
//!
//! The rule that withholds credit when every call of the changed function
//! evaluates alike needs every call listed. It stood down for any code outside
//! the test functions that names the changed function, a function body that
//! never runs included, so a value-blind test read `exposed`. Each case has a
//! control in which the function does run and keeps credit.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-python-unrun-function-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One hunk between the common head and tail of the two sources.
fn diff(old: &str, new: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &old[head..old.len() - tail];
    let added = &new[head..new.len() - tail];
    let body: String = removed
        .iter()
        .map(|line| format!("-{line}\n"))
        .chain(added.iter().map(|line| format!("+{line}\n")))
        .collect();
    let start = |count: usize| if count == 0 { head } else { head + 1 };
    format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -{},{} +{},{} @@\n{body}",
        start(removed.len()),
        removed.len(),
        start(added.len()),
        added.len()
    )
}

/// The findings for the edit `old` -> `new` of `size.py` under one test body.
fn findings(
    old: &str,
    new: &str,
    test: &str,
    others: &[(&str, &str)],
) -> Result<Vec<Value>, String> {
    let scratch = Scratch::create()?;
    for (name, text) in others {
        scratch.write(name, text)?;
    }
    scratch.write("size.py", new)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write("tests/test_size.py", test)?;
    scratch.write("change.diff", &diff(old, new))?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| "missing findings".to_string())
}

/// The finding on the changed line holding `text`.
fn finding(
    old: &str,
    new: &str,
    text: &str,
    test: &str,
    others: &[(&str, &str)],
) -> Result<Value, String> {
    let line = new
        .lines()
        .position(|line| line.contains(text))
        .map(|at| at + 1)
        .ok_or("the new source must hold the changed line")?;
    findings(old, new, test, others)?
        .into_iter()
        .find(|finding| finding["probe"]["line"].as_u64() == Some(line as u64))
        .ok_or_else(|| format!("no finding on line {line}"))
}

const OLD: &str = "def total(size):\n    return size % 3\n";
const NEW: &str = "def total(size):\n    return size % 4\n";

/// A test whose only call gives the same answer on both versions.
const BLIND: &str = "def test_total():\n    assert total(2) == 2\n";
/// A body whose call tells the versions apart.
const APART: &str = "    assert total(3) == 0\n";

/// The class of the changed line under a whole test module.
fn class_of(module: &str) -> Result<String, String> {
    class_beside(module, &[])
}

/// The same, with other files of the project beside the test module.
fn class_beside(module: &str, others: &[(&str, &str)]) -> Result<String, String> {
    let module = format!("from size import total\n\n\n{module}");
    let finding = finding(OLD, NEW, "size % 4", &module, others)?;
    Ok(finding["classification"].as_str().unwrap_or("").to_string())
}

/// Nothing runs the function, so its body passes no input (#22204).
#[test]
fn a_function_nothing_runs_passes_no_input() -> Result<(), String> {
    for module in [
        // The issue's row: the same blind call again, and one that would
        // tell the versions apart if anything ran it.
        format!("def spare():\n    assert total(2) == 2\n\n\n{BLIND}"),
        format!("def spare():\n{APART}\n\n{BLIND}"),
        // Two of them, and one that is never awaited.
        format!("def spare():\n{APART}\n\ndef other():\n{APART}\n\n{BLIND}"),
        format!("async def spare():\n{APART}\n\n{BLIND}"),
        // Functions that only call each other, in a chain, in a ring, and
        // one that calls itself.
        format!("def one():\n    two()\n\n\ndef two():\n{APART}\n\n{BLIND}"),
        format!("def one():\n    two()\n{APART}\n\ndef two():\n    one()\n\n\n{BLIND}"),
        format!("def one(n=0):\n{APART}    if n:\n        one(n - 1)\n\n\n{BLIND}"),
        // A longer name is not the lookup it ends in, called or not.
        format!("def spare(tmp_dir):\n    is_dir = tmp_dir\n{APART}\n\n{BLIND}"),
        format!("import os\n\n\ndef spare(tmp):\n    os.mkdir(tmp)\n{APART}\n\n{BLIND}"),
    ] {
        let class = class_of(&module)?;
        if class != "weakly_exposed" {
            return Err(format!("nothing runs the function: {class} for {module:?}"));
        }
    }
    Ok(())
}

/// A function that pytest, the file or a hook may run keeps the verdict.
#[test]
fn a_function_something_may_run_keeps_credit() -> Result<(), String> {
    for module in [
        // Called by a test, by module code, through another name, from a
        // nested function, and as a default.
        format!("def check():\n{APART}\n\n{BLIND}\n\ndef test_more():\n    check()\n"),
        format!("def check():\n{APART}\n\ncheck()\n\n\n{BLIND}"),
        format!("def check():\n{APART}\n\nrun = check\n\n\n{BLIND}    run()\n"),
        format!("def check():\n{APART}\n\n{BLIND}    def inner():\n        check()\n    inner()\n"),
        // The end of a chain that a test, a default or a decorator runs.
        format!("def one():\n    two()\n\n\ndef two():\n{APART}\n\n{BLIND}    one()\n"),
        format!("def one():\n    two()\n\n\ndef two():\n{APART}\n\n{BLIND}    two()\n"),
        format!("def two():\n{APART}    return 1\n\n\ndef one(x=two()):\n    pass\n\n\n{BLIND}"),
        format!("def two(f):\n{APART}    return f\n\n\n@two\ndef one():\n    pass\n\n\n{BLIND}"),
        format!(
            "def one():\n    two()\n\n\ndef two():\n{APART}\n\nclass TestMore:\n    def test_more(self):\n        one()\n\n\n{BLIND}"
        ),
        // A doctest example in an unused function's docstring runs under
        // `--doctest-modules`.
        format!("def two():\n    \"\"\"\n    >>> two()\n    \"\"\"\n{APART}\n\n{BLIND}"),
        format!(
            "def one():\n    \"\"\"\n    >>> two()\n    \"\"\"\n\n\ndef two():\n{APART}\n\n{BLIND}"
        ),
        // The same with the example on the docstring's opening line.
        format!("def one():\n    \"\"\">>> two()\"\"\"\n\n\ndef two():\n{APART}\n\n{BLIND}"),
        format!(
            "def one():\n    r\"\"\" >>> two()\n    \"\"\"\n\n\ndef two():\n{APART}\n\n{BLIND}"
        ),
        // The prompt line ends in a backslash, so the name is on the next.
        format!(
            "def one():\n    \"\"\">>> \\\ntwo()\n    \"\"\"\n\n\ndef two():\n{APART}\n\n{BLIND}"
        ),
        // A lookup imported or bound under another name.
        format!(
            "from builtins import vars as myvars\n\n\ndef check():\n{APART}\n\n{BLIND}    myvars()\n"
        ),
        format!("look = vars\n\n\ndef check():\n{APART}\n\n{BLIND}    look()\n"),
        // An imported lookup under a private name.
        format!(
            "from builtins import vars as _vars\n\n\ndef check():\n{APART}\n\n{BLIND}    _vars()\n"
        ),
        // A real lookup after a dot or a bracket.
        format!(
            "import builtins\n\n\ndef check():\n{APART}\n\n{BLIND}    builtins.eval('che' + 'ck()')\n"
        ),
        // Run by its name or its decorator.
        format!("def test_other():\n{APART}\n\n{BLIND}"),
        format!("def setup_module():\n{APART}\n\n{BLIND}"),
        format!("def setup_function(function):\n{APART}\n\n{BLIND}"),
        format!(
            "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef check():\n{APART}\n\n{BLIND}"
        ),
        format!(
            "RUN = []\n\n\ndef keep(f):\n    RUN.append(f)\n    return f\n\n\n@keep\ndef check():\n{APART}\n\n{BLIND}    for f in RUN:\n        f()\n"
        ),
        // Found at run time: the name is in a string, or the file reads its
        // own names.
        format!(
            "import sys\n\n\ndef check():\n{APART}\n\n{BLIND}    getattr(sys.modules[__name__], 'check')()\n"
        ),
        format!("def check():\n{APART}\n\n{BLIND}    globals()['che' + 'ck']()\n"),
        // A method of a test class is not read as dead.
        format!(
            "class TestTotal:\n    def test_other(self):\n    {APART}\n    def test_total(self):\n        assert total(2) == 2\n"
        ),
    ] {
        let class = class_of(&module)?;
        if class == "weakly_exposed" {
            return Err(format!("the function may run: {class} for {module:?}"));
        }
    }
    Ok(())
}

/// A setting or another file that may run the function keeps the verdict.
#[test]
fn a_function_run_from_outside_the_file_keeps_credit() -> Result<(), String> {
    let module = format!("def check_total():\n{APART}\n\n{BLIND}");
    for others in [
        // pytest collects it under a `python_functions` setting.
        [(
            "pytest.ini",
            "[pytest]\npython_functions = test_* check_*\n",
        )],
        [(
            "pyproject.toml",
            "[tool.pytest.ini_options]\npython_functions = [\"test_*\", \"check_*\"]\n",
        )],
        [(
            "setup.cfg",
            "[tool:pytest]\npython_functions = test check\n",
        )],
        [("tox.ini", "[pytest]\npython_functions = test *_total\n")],
        // Another file runs it, with or without a test of its own.
        [(
            "tests/test_zz.py",
            "from tests.test_size import check_total as test_again\n",
        )],
        [(
            "tests/test_zz.py",
            "from tests.test_size import check_total\n\ntest_again = check_total\n",
        )],
        [(
            "tests/test_zz.py",
            "from tests.test_size import check_total\n\n\nclass TestAgain:\n    test_again = staticmethod(check_total)\n",
        )],
        [(
            "tests/test_zz.py",
            "from tests.test_size import check_total\n\ncheck_total()\n",
        )],
        [(
            "tests/test_zz.py",
            "import importlib\n\n\ndef test_other():\n    importlib.import_module('tests.test_size').check_total()\n",
        )],
        // A file that reaches test modules without naming this one.
        [(
            "tests/test_zz.py",
            "def test_other(request):\n    for item in request.session.items:\n        if item.name == 'test_total':\n            item.module.check_total()\n",
        )],
        [(
            "plug.py",
            "def pytest_collection_modifyitems(items):\n    for item in items:\n        item.module.check_total()\n",
        )],
        [(
            "tests/test_zz.py",
            "import runpy\nfrom pathlib import Path\n\n\ndef test_other():\n    for path in Path(__file__).parent.glob('test_s*.py'):\n        runpy.run_path(str(path))['check_total']()\n",
        )],
    ] {
        let class = class_beside(&module, &others)?;
        if class == "weakly_exposed" {
            return Err(format!("the function may run: {class} beside {others:?}"));
        }
    }
    // The file finds the function through its own globals.
    let own = format!("{module}    test_total.__globals__['check_' + 'total']()\n");
    let class = class_of(&own)?;
    if class == "weakly_exposed" {
        return Err(format!(
            "the file runs the function by a built name: {class}"
        ));
    }
    // A helper whose calls the tests hold keeps the reading it had before:
    // only the function that nothing runs is read again.
    let helper = "def verify(size, want):\n    assert total(size) == want\n\n\ndef test_total():\n    verify(2, 2)\n";
    for others in [
        [(
            "pytest.ini",
            "[pytest]\npython_functions = test_* check_*\n",
        )],
        [("notes.py", "SEE = 'test_size'\n")],
    ] {
        let class = class_beside(helper, &others)?;
        if class != "weakly_exposed" {
            return Err(format!(
                "the helper is read in its test: {class} beside {others:?}"
            ));
        }
    }
    // The same file without any of them is the case the rule reads.
    let class = class_of(&module)?;
    if class != "weakly_exposed" {
        return Err(format!("nothing runs the function: {class}"));
    }
    Ok(())
}
