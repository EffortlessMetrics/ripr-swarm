//! #23303: what a default pytest run skips, on the setups of urllib3 and click.
//!
//! `pytest` ran every row on both versions: each credited row fails on the
//! removed line, and in the others the test is skipped or deselected.
//!
//! Static evidence only: no row here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn with(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-default-off-option-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        for (file, text) in files {
            let file = scratch.0.join(file);
            let folder = file.parent().unwrap_or(Path::new("."));
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            std::fs::write(&file, text).map_err(|error| error.to_string())?;
        }
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PLAIN: &str = "from m import price\n\n\ndef test_p():\n    assert price(2) == 6\n";
const MARKED: &str = "import pytest\nfrom m import price\n\n\n@pytest.mark.integration\ndef test_p():\n    assert price(2) == 6\n";
const OPTION: &str =
    "parser.addoption(\"--integration\", action=\"store_true\", default=False, help=\"run them\")";
/// urllib3: the option swaps which tests run.
const SWAP: &str = "    chosen = bool(config.getoption(\"--integration\"))
    skip_marked = pytest.mark.skip(reason=\"needs --integration\")
    skip_plain = pytest.mark.skip(reason=\"only integration\")
    for item in items:
        if \"integration\" in item.keywords and not chosen:
            item.add_marker(skip_marked)
        elif chosen and \"integration\" not in item.keywords:
            item.add_marker(skip_plain)
";
const ONLY: &str = "    if config.getoption(\"integration\"):
        for item in items:
            if \"integration\" not in item.keywords:
                item.add_marker(pytest.mark.skip(reason=\"off\"))
";
const RETURNS: &str = "    if not config.getoption(\"--integration\"):
        return
    for item in items:
        if \"integration\" not in item.keywords:
            item.add_marker(pytest.mark.skip(reason=\"off\"))
";

fn conftest(option: &str, hook: &str, more: &str) -> String {
    format!(
        "import pytest\n\n\ndef pytest_addoption(parser):\n    {option}\n\n\n{more}def pytest_collection_modifyitems(config, items):\n{hook}"
    )
}

/// The class of the changed return of `price`, which `test` checks, under
/// `addopts` and beside the project's `conftest`.
fn class_of(addopts: &str, test: &str, conftest: &str) -> Result<String, String> {
    let scratch = Scratch::with(&[
        (
            "pyproject.toml",
            &format!(
                "[tool.pytest.ini_options]\npythonpath = [\"src\", \".\"]\nmarkers = [\"integration\"]\naddopts = \"{addopts}\"\n"
            ),
        ),
        ("src/m.py", "def price(n):\n    return n * 4\n"),
        (
            "pk/__init__.py",
            "from .types import R as R, New as New, Meta as Meta, Deco as Deco, make as make\n",
        ),
        ("pk/types.py", TYPES),
        ("tests/test_m.py", test),
        ("conftest.py", conftest),
        (
            "change.diff",
            "diff --git a/src/m.py b/src/m.py\n--- a/src/m.py\n+++ b/src/m.py\n@@ -1,2 +1,2 @@\n def price(n):\n-    return n * 3\n+    return n * 4\n",
        ),
    ])?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    match json["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => finding["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "the finding has no class".to_string()),
        _ => Err(format!("expected one finding: {}", json["findings"])),
    }
}

/// One row: its name, `addopts`, the test and the conftest.
type Row<'a> = (&'a str, &'a str, &'a str, String);

fn require(exposed: bool, rows: &[Row<'_>]) -> Result<(), String> {
    for (name, addopts, test, conftest) in rows {
        let class = class_of(addopts, test, conftest)?;
        if (class == "exposed") != exposed {
            return Err(format!("{name}: {class}"));
        }
    }
    Ok(())
}

#[test]
fn a_test_that_an_option_left_off_would_skip_is_credited() -> Result<(), String> {
    require(
        true,
        &[
            ("swap", "", PLAIN, conftest(OPTION, SWAP, "")),
            ("only", "", PLAIN, conftest(OPTION, ONLY, "")),
            ("returns", "", PLAIN, conftest(OPTION, RETURNS, "")),
        ],
    )
}

#[test]
fn a_test_the_default_run_skips_is_not_credited() -> Result<(), String> {
    let on = OPTION.replace("default=False", "default=True");
    let configured = "def pytest_configure(config):\n    config.option.integration = True\n\n\n";
    let rebound = SWAP.replace("    skip_marked =", "    chosen = True\n    skip_marked =");
    let inverted = ONLY.replace("if config", "if not config");
    require(
        false,
        &[
            ("marked", "", MARKED, conftest(OPTION, SWAP, "")),
            (
                "addopts, swap",
                "--integration",
                PLAIN,
                conftest(OPTION, SWAP, ""),
            ),
            (
                "addopts, only",
                "--integration",
                PLAIN,
                conftest(OPTION, ONLY, ""),
            ),
            (
                "addopts, returns",
                "--integration",
                PLAIN,
                conftest(OPTION, RETURNS, ""),
            ),
            ("on by default", "", PLAIN, conftest(&on, SWAP, "")),
            (
                "set in a hook",
                "",
                PLAIN,
                conftest(OPTION, SWAP, configured),
            ),
            (
                "name bound again",
                "",
                PLAIN,
                conftest(OPTION, &rebound, ""),
            ),
            ("inverted", "", PLAIN, conftest(OPTION, &inverted, "")),
        ],
    )
}

/// Bases one above the other, as click's `IntRange` has them, and calls that
/// give a `pytest.param` although they look like a class.
const TYPES: &str = "import typing as t

T = t.TypeVar(\"T\")


class Base(t.Generic[T]):
    name: str


class Named(Base):
    pass


class Range(Named):
    pass


class R(Range, Base[int]):
    def __init__(self, a, clamp=False):
        self.a = a


def make(a):
    import pytest

    return pytest.param(a, marks=pytest.mark.integration)


class New(R):
    def __new__(cls, a):
        return make(a)


class Kind(type):
    def __call__(cls, a):
        return make(a)


class Meta(metaclass=Kind):
    pass


def swap(cls):
    return make


@swap
class Deco:
    pass
";

fn rows(rows: &str) -> String {
    format!(
        "import pk\nimport pytest\nfrom m import price\n\n\n@pytest.mark.parametrize(\"a\", [{rows}])\ndef test_p(a):\n    assert price(2) == 6\n"
    )
}

#[test]
fn a_row_that_builds_a_project_object_carries_no_mark() -> Result<(), String> {
    let without = "-m 'not integration'";
    let objects = rows("pk.R(1), pk.R(2, clamp=True)");
    let inner = rows("pytest.param(pk.R(2), id='x')");
    require(
        true,
        &[
            ("objects", without, &objects, String::new()),
            ("in a param", without, &inner, String::new()),
        ],
    )?;
    let marked = rows("pytest.param(pk.R(1), marks=pytest.mark.integration)");
    let (new, meta) = (rows("pk.New(1)"), rows("pk.Meta(1)"));
    let (deco, make) = (rows("pk.Deco(1)"), rows("pk.make(1)"));
    require(
        false,
        &[
            ("marked row", without, &marked, String::new()),
            ("__new__", without, &new, String::new()),
            ("metaclass", without, &meta, String::new()),
            ("decorator", without, &deco, String::new()),
            ("function", without, &make, String::new()),
        ],
    )
}
