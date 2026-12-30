//! #21206: a Python function the change adds and no test calls gets a guided
//! repair that adds its first test.
//!
//! The start is offered only when the named check would close the finding and
//! when nothing in the workspace uses the function. Each refused case below
//! breaks one of those.

#![cfg(feature = "lang-python")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

const OTHER: &str = "def double(n):\n    return n * 2\n";
const TESTS: &str =
    "from shop.core import double\n\n\ndef test_double():\n    assert double(2) == 4\n";
const SHARE: &str = "def share(part, whole):\n    if part >= whole:\n        return \"100%\"\n    return f\"{part * 100 // whole}%\"\n";
const NEW_TEST: &str =
    "from shop.core import share\n\n\ndef test_share():\n    assert share(1, 4) == \"25%\"\n";

/// One repository: `shop/core.py` holds `double`, and the change adds `added`.
struct Case<'a> {
    added: &'a str,
    /// Files both commits hold, or replace a default one.
    both: &'a [(&'a str, &'a str)],
    /// Files the change writes besides `shop/core.py`.
    change: &'a [(&'a str, &'a str)],
}

impl Default for Case<'_> {
    fn default() -> Self {
        Self {
            added: SHARE,
            both: &[],
            change: &[],
        }
    }
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("mkdir {relative}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {relative}: {error}"))
}

fn repository(case: &Case<'_>) -> Result<(TempRoot, PathBuf), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-21206-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempRoot(dir.clone());
    let root = dir.join("repo");
    write(
        &root,
        "pyproject.toml",
        "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n",
    )?;
    write(&root, "shop/__init__.py", "")?;
    write(&root, "shop/core.py", OTHER)?;
    write(&root, "tests/test_core.py", TESTS)?;
    for (file, text) in case.both {
        write(&root, file, text)?;
    }
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    for (key, value) in [
        ("core.autocrlf", "false"),
        ("commit.gpgsign", "false"),
        ("user.name", "fixture"),
        ("user.email", "fixture@example.invalid"),
    ] {
        fixture_git_ok(&root, &["config", key, value])?;
    }
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(&root, "shop/core.py", &format!("{OTHER}\n\n{}", case.added))?;
    for (file, text) in case.change {
        write(&root, file, text)?;
    }
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "edit"])?;
    Ok((guard, root))
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn combined(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

fn findings(root: &Path) -> Result<Vec<serde_json::Value>, String> {
    let json = ripr(
        root,
        &[
            "check", "--root", ".", "--base", "HEAD~1", "--format", "json",
        ],
    )?;
    let report: serde_json::Value = serde_json::from_slice(&json.stdout)
        .map_err(|error| format!("check JSON: {error}\n{}", combined(&json)))?;
    match report["findings"].as_array() {
        Some(findings) if !findings.is_empty() => Ok(findings.clone()),
        _ => Err(format!("no findings:\n{report:#}")),
    }
}

fn adds_a_test(finding: &serde_json::Value) -> bool {
    finding["python_repair_card"]["repair_action"] == "add_new_test"
}

fn start(root: &Path, finding: &serde_json::Value) -> Result<Output, String> {
    let gap = finding["canonical_gap_id"]
        .as_str()
        .ok_or_else(|| format!("finding has no gap id:\n{finding:#}"))?;
    ripr(
        root,
        &[
            "agent", "repair", "--gap-id", gap, "--base", "HEAD~1", "--root", ".", "--phase",
            "before",
        ],
    )
}

/// One start is offered, on the last line of the function, and following it
/// closes the finding.
fn closes(label: &str, case: &Case<'_>, test: &str) -> Result<(), String> {
    let (_guard, root) = repository(case)?;
    let all = findings(&root)?;
    let starts: Vec<_> = all.iter().filter(|finding| adds_a_test(finding)).collect();
    let [finding] = starts.as_slice() else {
        return Err(format!("{label}: {} starts:\n{all:#?}", starts.len()));
    };
    let card = &finding["python_repair_card"];
    for (name, found, wanted) in [
        ("class", &finding["classification"], "no_static_path"),
        (
            "test file",
            &card["suggested_location"]["test_file"],
            "tests/test_core.py",
        ),
        (
            "neighbour",
            &card["suggested_location"]["test_name"],
            "test_double",
        ),
        // The new test has no node yet, so the command runs its file.
        (
            "command",
            &card["verify"]["command"],
            "python -m pytest tests/test_core.py",
        ),
        (
            "evidence",
            &card["current_test_evidence"],
            "no test calls the new `share`",
        ),
    ] {
        if found.as_str() != Some(wanted) {
            return Err(format!(
                "{label}: {name} is {found}, not `{wanted}`:\n{finding:#}"
            ));
        }
    }
    let line = OTHER.lines().count() + 2 + case.added.trim_end().lines().count();
    // A test of another function is no evidence for this one.
    if finding["related_tests"]
        .as_array()
        .is_none_or(|tests| !tests.is_empty())
        || finding["probe"]["line"].as_u64() != u64::try_from(line).ok()
    {
        return Err(format!("{label}: wrong finding:\n{finding:#}"));
    }
    let human = combined(&ripr(&root, &["check", "--root", ".", "--base", "HEAD~1"])?);
    if !human.contains("ripr agent repair --gap-id")
        || !human.contains("Add a new test beside: test_double")
    {
        return Err(format!("{label}: check prints no start:\n{human}"));
    }
    let before = start(&root, finding)?;
    let asks = "  add one new test beside `test_double` in tests/test_core.py; leave production code and existing tests unchanged";
    if !before.status.success() || !combined(&before).contains(asks) {
        return Err(format!("{label}: before phase:\n{}", combined(&before)));
    }
    write(&root, "tests/test_core.py", &format!("{TESTS}\n\n{test}"))?;
    fixture_git_ok(&root, &["commit", "-q", "-am", "new test"])?;
    let after = ripr(&root, &["continue", "--root", "."])?;
    if !after.status.success() || !combined(&after).contains("closed: no_static_path -> exposed") {
        return Err(format!("{label}: not closed:\n{}", combined(&after)));
    }
    Ok(())
}

/// The change is found, and no surface starts a repair for it.
fn refuses(label: &str, case: &Case<'_>) -> Result<(), String> {
    let (_guard, root) = repository(case)?;
    let all = findings(&root)?;
    if all.iter().any(adds_a_test) {
        return Err(format!("{label}: a repair is offered:\n{all:#?}"));
    }
    let human = combined(&ripr(&root, &["check", "--root", ".", "--base", "HEAD~1"])?);
    if human.contains("ripr agent repair --gap-id") {
        return Err(format!("{label}: check prints a start:\n{human}"));
    }
    for finding in &all {
        if finding["canonical_gap_id"].is_string() && start(&root, finding)?.status.success() {
            return Err(format!("{label}: the before phase starts:\n{finding:#}"));
        }
    }
    Ok(())
}

#[test]
fn a_new_function_closes_with_its_first_test() -> Result<(), String> {
    closes("two returns", &Case::default(), NEW_TEST)?;
    closes(
        "a local and a docstring",
        &Case {
            added: "def share(part, whole):\n    \"\"\"Return a percentage.\"\"\"\n    text = str(part * 100 // whole)\n    return text + \"%\"\n",
            ..Case::default()
        },
        NEW_TEST,
    )
}

/// As in humanize and most packages: the package exports the new function.
#[test]
fn a_new_function_the_package_exports_closes() -> Result<(), String> {
    closes(
        "exported under its own name",
        &Case {
            change: &[(
                "shop/__init__.py",
                "from shop.core import double, share\n\n__all__ = [\n    \"double\",\n    \"share\",\n]\n",
            )],
            ..Case::default()
        },
        "import shop\n\n\ndef test_share():\n    assert shop.share(1, 4) == \"25%\"\n",
    )
}

/// What ripr writes under `target/ripr` names every changed function, and a
/// changelog does too.
#[test]
fn reports_and_prose_are_no_use_of_the_function() -> Result<(), String> {
    closes(
        "named in a report and a changelog",
        &Case {
            change: &[
                ("target/ripr/reports/old.json", "{\"owner\": \"share\"}\n"),
                ("CHANGELOG.md", "- Add `share`.\n"),
            ],
            ..Case::default()
        },
        NEW_TEST,
    )
}

/// The new test stops at an earlier `return`, so the line it was asked to
/// check stays open.
#[test]
fn a_test_of_an_earlier_return_does_not_close() -> Result<(), String> {
    let closed = closes(
        "another return",
        &Case::default(),
        &NEW_TEST.replace("share(1, 4) == \"25%\"", "share(4, 4) == \"100%\""),
    );
    match closed {
        Err(error) if error.contains("another return: not closed") => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

#[test]
fn no_start_when_something_may_already_call_it() -> Result<(), String> {
    let cases: &[(&str, &[(&str, &str)])] = &[
        (
            "another function calls it",
            &[(
                "shop/report.py",
                "from shop.core import share\n\n\ndef row(n):\n    return share(n, 10)\n",
            )],
        ),
        (
            "a test names it in a comment",
            &[(
                "tests/test_more.py",
                "# share is tested in the browser\ndef test_more():\n    assert True\n",
            )],
        ),
        (
            "a test names it in a text",
            &[(
                "tests/test_more.py",
                "def test_more(client):\n    assert client.call(\"share\", 1, 4) == \"25%\"\n",
            )],
        ),
        (
            "a test looks functions up by a computed name",
            &[(
                "tests/test_more.py",
                "import shop.core\n\n\ndef test_all():\n    for name in [\"sh\" + \"are\"]:\n        assert getattr(shop.core, name)(1, 4) == \"25%\"\n",
            )],
        ),
        (
            "a test lists the module's members",
            &[(
                "tests/test_more.py",
                "import inspect\n\nimport shop.core\n\n\ndef test_all():\n    assert inspect.getmembers(shop.core)\n",
            )],
        ),
        (
            "a test hands the module over",
            &[(
                "tests/test_more.py",
                "from shop import core\nfrom tools import run_all\n\n\ndef test_all():\n    assert run_all(core)\n",
            )],
        ),
        (
            "the package exports it under another name",
            &[
                (
                    "shop/__init__.py",
                    "from shop.core import share as portion\n",
                ),
                (
                    "tests/test_more.py",
                    "import shop\n\n\ndef test_portion():\n    assert shop.portion(1, 4) == \"25%\"\n",
                ),
            ],
        ),
        (
            "a table holds it",
            &[(
                "shop/table.py",
                "from shop.core import share\n\nFUNCTIONS = {\"s\": share}\n",
            )],
        ),
        (
            "another module has one of the same name",
            &[("shop/other.py", "def share(a, b):\n    return a\n")],
        ),
        (
            "a console script",
            &[(
                "setup.cfg",
                "[options.entry_points]\nconsole_scripts =\n    portion = shop.core:share\n",
            )],
        ),
        (
            "a template",
            &[("shop/templates/row.html", "{{ share(1, 4) }}\n")],
        ),
        (
            "an example in the documentation",
            &[("docs/usage.rst", ">>> share(1, 4)\n'25%'\n")],
        ),
        (
            "a code block in the documentation",
            &[(
                "README.md",
                "```python\nassert share(1, 4) == \"25%\"\n```\n",
            )],
        ),
        (
            "a directive in the documentation",
            &[(
                "docs/usage.rst",
                ".. testcode::\n\n    print(share(1, 4))\n",
            )],
        ),
        (
            "a tilde code block in the documentation",
            &[(
                "README.md",
                "~~~python\nassert share(1, 4) == \"25%\"\n~~~\n",
            )],
        ),
        (
            "an example in the docstring of a module",
            &[(
                "shop/__init__.py",
                "\"\"\"Shop.\n\n.. code-block:: python\n\n    assert share(1, 4) == \"25%\"\n\"\"\"\n",
            )],
        ),
        (
            "an example in the docstring of a class",
            &[(
                "shop/cart.py",
                "class Cart:\n    \"\"\"A cart.\n\n    ```python\n    share(1, 4)\n    ```\n    \"\"\"\n",
            )],
        ),
        (
            "a test runs a text after a line break",
            &[(
                "tests/test_more.py",
                "import subprocess\nimport sys\n\n\ndef test_more():\n    code = \"from shop.core import *\\nshare(1, 4)\"\n    assert subprocess.run([sys.executable, \"-c\", code]).returncode == 0\n",
            )],
        ),
        (
            "a test runs bytes after a line break",
            &[(
                "tests/test_more.py",
                "import subprocess\nimport sys\n\n\ndef test_more():\n    code = b\"from shop.core import *\\nshare(1, 4)\"\n    assert subprocess.run([sys.executable, \"-\"], input=code).returncode == 0\n",
            )],
        ),
        (
            "a table of cases holds code after a line break",
            &[(
                "tests/cases.json",
                "[\"from shop.core import *\\nshare(1, 4)\"]\n",
            )],
        ),
        (
            "a script is run by its path",
            &[(
                "tests/test_more.py",
                "import runpy\n\n\ndef test_more():\n    assert runpy.run_path(\"shop/core.py\")\n",
            )],
        ),
        (
            "a test reads its cases from a text file",
            &[("tests/cases.txt", "share 1 4\n")],
        ),
        (
            "a test looks it up by an escaped name",
            &[(
                "tests/test_more.py",
                "import shop.core\n\n\ndef test_more():\n    assert getattr(shop.core, \"\\x73hare\")(1, 4) == \"25%\"\n",
            )],
        ),
        (
            "a table of local names",
            &[(
                "shop/__init__.py",
                "from shop.core import *\n\nTABLE = dict(locals())\n",
            )],
        ),
        (
            "a table of the loaded modules",
            &[(
                "tests/test_more.py",
                "import sys\n\nimport shop.core\n\n\ndef test_all():\n    assert sys.modules[\"shop.core\"]\n",
            )],
        ),
        (
            "a lookup by its path",
            &[(
                "tests/test_more.py",
                "from pydoc import locate\n\n\ndef test_all():\n    assert locate(\"shop.core.\" + \"sh\" + \"are\")(1, 4) == \"25%\"\n",
            )],
        ),
        (
            "pytest collects functions of other names",
            &[("pytest.ini", "[pytest]\npython_functions = share*\n")],
        ),
    ];
    for (label, change) in cases {
        refuses(
            label,
            &Case {
                change,
                ..Case::default()
            },
        )?;
    }
    Ok(())
}

#[test]
fn no_start_for_a_function_the_named_check_may_not_close() -> Result<(), String> {
    for (label, added) in [
        ("decorated", format!("import functools\n\n\n@functools.cache\n{SHARE}")),
        ("a route", format!("from flask import Flask\n\napp = Flask(__name__)\n\n\n@app.get(\"/share\")\n{SHARE}")),
        ("a generator", "def share(part, whole):\n    yield part\n    return whole\n".to_string()),
        ("a coroutine", "async def share(part, whole):\n    return part / whole\n".to_string()),
        ("a method", "class Shop:\n    def share(self, part, whole):\n        return part / whole\n".to_string()),
        ("its own example", "def share(part, whole):\n    \"\"\"Share.\n\n    >>> share(1, 4)\n    0.25\n    \"\"\"\n    return part / whole\n".to_string()),
        ("bound again", format!("{SHARE}\n\nshare = double\n")),
        ("a return no call gets to", "def share(part, whole):\n    if part:\n        return 1\n    else:\n        return 2\n    return whole\n".to_string()),
        ("a call that never returns", "import sys\n\n\ndef share(part, whole):\n    sys.exit(part)\n    return whole\n".to_string()),
        ("a match that takes every value", "def share(part, whole):\n    match part:\n        case 0:\n            return 1\n        case _:\n            return 2\n    return whole\n".to_string()),
        ("a match on more than a name", "def share(part, whole):\n    match (part, whole):\n        case (0, _):\n            return 0\n    return part / whole\n".to_string()),
        ("a match with a condition", "def share(part, whole):\n    match part:\n        case x if x > 5:\n            return 0\n    return part / whole\n".to_string()),
        ("a loop that returns at once", "def share(part, whole):\n    for _ in (0,):\n        return part\n    return whole\n".to_string()),
        ("a match on a local", "def share(part, whole):\n    rest = part % 3\n    match rest:\n        case 0:\n            return 0\n    return part / whole\n".to_string()),
        ("a match that leaves under a constant", "def share(part, whole):\n    rest = part % 3\n    match rest:\n        case 0:\n            if True:\n                return 0\n    return part / whole\n".to_string()),
        ("two early returns of one value", "def share(part, whole):\n    if part is None:\n        return None\n    if whole is None:\n        return None\n    return part / whole\n".to_string()),
        ("the last value is returned before", "def share(part, whole):\n    if part > whole:\n        return whole\n    return whole\n".to_string()),
        ("an assertion that always fails", "def share(part, whole):\n    assert False, part\n    return whole\n".to_string()),
        ("a condition that always holds", "def share(part, whole):\n    if True:\n        return part\n    return whole\n".to_string()),
        ("an example in a code block", "def share(part, whole):\n    \"\"\"Share.\n\n    ```python\n    assert share(1, 4) == 0.25\n    ```\n    \"\"\"\n    return part / whole\n".to_string()),
        ("no value", "def share(part, whole):\n    print(part, whole)\n    return None\n".to_string()),
        ("ends in a branch", "def share(part, whole):\n    if part:\n        return 1\n    else:\n        return 2\n".to_string()),
        ("nothing to pass", "def share():\n    return 42\n".to_string()),
        ("calls itself", "def share(part, whole):\n    if part > whole:\n        return share(whole, whole)\n    return part / whole\n".to_string()),
    ] {
        refuses(
            label,
            &Case {
                added: &added,
                ..Case::default()
            },
        )?;
    }
    Ok(())
}

/// Tests may still reach the function under its old place.
#[test]
fn no_start_for_a_function_that_is_not_new() -> Result<(), String> {
    refuses(
        "moved from another module",
        &Case {
            both: &[("shop/old.py", SHARE)],
            change: &[("shop/old.py", "")],
            ..Case::default()
        },
    )?;
    let changed = SHARE.replace("part * 100", "part * 1000");
    refuses(
        "only its last line changed",
        &Case {
            added: &changed,
            both: &[("shop/core.py", &format!("{OTHER}\n\n{SHARE}"))],
            ..Case::default()
        },
    )
}

/// Without a test of the module there is no example of how it is imported.
#[test]
fn no_start_without_a_test_to_put_it_beside() -> Result<(), String> {
    for (label, tests) in [
        (
            "no test of the module",
            "def test_nothing():\n    assert 1 + 1 == 2\n",
        ),
        (
            "a unittest class",
            "import unittest\n\nfrom shop.core import double\n\n\nclass TestDouble(unittest.TestCase):\n    def test_double(self):\n        self.assertEqual(double(2), 4)\n",
        ),
        (
            "another module's function of that name",
            "from other.core2 import double\n\n\ndef test_double():\n    assert double(2) == 4\n",
        ),
        (
            "another package's module of that name",
            "from vendor.core import double\n\n\ndef test_double():\n    assert double(2) == 4\n",
        ),
        (
            "a copy beside the tests",
            "from .helpers import double\n\n\ndef test_double():\n    assert double(2) == 4\n",
        ),
        (
            "two tests of one name",
            "from shop.core import double\n\n\ndef test_double():\n    assert double(2) == 4\n\n\ndef test_double():\n    assert double(3) == 6\n",
        ),
    ] {
        refuses(
            label,
            &Case {
                both: &[("tests/test_core.py", tests)],
                ..Case::default()
            },
        )?;
    }
    Ok(())
}

/// What a link outside the checkout says is not known.
#[cfg(unix)]
#[test]
fn no_start_when_test_data_is_a_link_out_of_the_repository() -> Result<(), String> {
    let (_guard, root) = repository(&Case::default())?;
    write(&root, "../cases.txt", "share 1 4\n")?;
    std::os::unix::fs::symlink("../../cases.txt", root.join("tests/cases.txt"))
        .map_err(|error| format!("link: {error}"))?;
    let all = findings(&root)?;
    if all.iter().any(adds_a_test) {
        return Err(format!("a repair is offered:\n{all:#?}"));
    }
    Ok(())
}

/// Code that builds the name from its start (`cmd_` and a word) calls it
/// without a mention.
#[test]
fn no_start_when_the_start_of_the_name_stands_alone() -> Result<(), String> {
    let added = SHARE.replace("share", "cmd_share");
    let lookup = "import shop.core\n\n\ndef test_all():\n    assert shop.core.run(f\"cmd_{'share'}\", 1, 4) == \"25%\"\n";
    refuses(
        "a name built from its start",
        &Case {
            added: &added,
            change: &[("tests/test_more.py", lookup)],
            ..Case::default()
        },
    )
}

#[test]
fn no_start_when_a_command_line_spells_the_name_with_a_dash() -> Result<(), String> {
    let added = SHARE.replace("share", "pct_of");
    refuses(
        "python -m fire",
        &Case {
            added: &added,
            change: &[(
                "tests/test_more.py",
                "import subprocess\nimport sys\n\n\ndef test_more():\n    command = [sys.executable, \"-m\", \"fire\", \"shop.core\", \"pct-of\", \"1\", \"4\"]\n    assert subprocess.run(command).returncode == 0\n",
            )],
            ..Case::default()
        },
    )
}

/// A test that replaces a module looks nothing up.
#[test]
fn a_replaced_module_is_no_lookup() -> Result<(), String> {
    closes(
        "a mocked module",
        &Case {
            both: &[(
                "tests/test_yaml.py",
                "import sys\nfrom unittest import mock\n\n\ndef test_yaml():\n    with mock.patch.dict(sys.modules, {\"yaml\": None}):\n        assert True\n",
            )],
            ..Case::default()
        },
        NEW_TEST,
    )
}

/// The report that `ripr check --format json` printed may be saved anywhere.
#[test]
fn a_saved_report_is_no_use_of_the_function() -> Result<(), String> {
    closes(
        "a saved report",
        &Case {
            change: &[(
                "check.json",
                "{\"canonical_gap_id\": \"gap:py:shop/core.py:share\", \"owner\": \"share\"}\n",
            )],
            ..Case::default()
        },
        NEW_TEST,
    )
}

/// Tests beside the analysis root are not read, so they may call the function.
#[test]
fn no_start_when_the_root_is_not_the_top_of_the_repository() -> Result<(), String> {
    let stock = "def triple(n):\n    return n * 3\n";
    let grown = format!("{stock}\n\ndef half(n):\n    return n / 2\n");
    let (_guard, root) = repository(&Case {
        added: "",
        both: &[
            ("sub/depot/__init__.py", ""),
            ("sub/depot/stock.py", stock),
            (
                "sub/tests/test_stock.py",
                "from depot.stock import triple\n\n\ndef test_triple():\n    assert triple(2) == 6\n",
            ),
        ],
        change: &[("sub/depot/stock.py", &grown)],
    })?;
    for (analyzed, starts) in [(".", 1), ("sub", 0)] {
        let output = ripr(
            &root,
            &[
                "check", "--root", analyzed, "--base", "HEAD~1", "--format", "json",
            ],
        )?;
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("check JSON: {error}\n{}", combined(&output)))?;
        let found = report["findings"].as_array().map_or(0, |findings| {
            findings
                .iter()
                .filter(|finding| adds_a_test(finding))
                .count()
        });
        if found != starts || !report.to_string().contains("half") {
            return Err(format!("root {analyzed}: {found} starts:\n{report:#}"));
        }
    }
    Ok(())
}

/// No surface says that a related test exists, or asks to change the one beside
/// the new test.
#[test]
fn other_surfaces_ask_for_a_new_test() -> Result<(), String> {
    let (_guard, root) = repository(&Case::default())?;
    let github = combined(&ripr(
        &root,
        &[
            "check", "--root", ".", "--base", "HEAD~1", "--format", "github",
        ],
    )?);
    if !github.contains("add a new test beside `test_double`")
        || github.contains("add or strengthen `test_double`")
    {
        return Err(format!("github:\n{github}"));
    }
    let chain = combined(&ripr(
        &root,
        &["first-pr", "--root", ".", "--base", "HEAD~1", "--run-chain"],
    )?);
    let packet = std::fs::read_to_string(root.join("target/ripr/reports/start-here.md"))
        .map_err(|error| format!("start-here.md: {error}\n{chain}"))?;
    let text = format!("{chain}\n{packet}");
    if !text.contains("nothing in the workspace calls it") || text.contains("elated Python test") {
        return Err(format!("first-pr:\n{text}"));
    }
    Ok(())
}
