//! A test the project's default pytest invocation deselects is no evidence
//! (#17966, RIPR-SPEC-0238).
//!
//! `addopts = -m "not slow"`, `-k`, and the `--runslow` conftest recipe keep
//! a test from running. Its exact assertion then says nothing about the
//! changed behavior, so the finding is not `exposed`. A test the expression
//! selects keeps its reading.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

const DIFF: &str = "diff --git a/src/m.py b/src/m.py
--- a/src/m.py
+++ b/src/m.py
@@ -1,2 +1,2 @@
 def price(n):
-    return n * 3
+    return n * 4
";

const CONFIG: &str =
    "[tool.pytest.ini_options]\npythonpath = [\"src\"]\nmarkers = [\"slow\", \"fast\"]\n";
const SLOW: &str = "import pytest\nfrom m import price\n\n\n@pytest.mark.slow\ndef test_p():\n    assert price(2) == 6\n";
const PLAIN: &str = "from m import price\n\n\ndef test_p():\n    assert price(2) == 6\n";
const SLOW_SIBLING: &str = "import pytest\nfrom m import price\n\n\n@pytest.mark.slow\ndef test_other():\n    assert True\n\n\ndef test_p():\n    assert price(2) == 6\n";
const SLOW_CLASS: &str = "import pytest\nfrom m import price\n\n\n@pytest.mark.slow\nclass TestP:\n    def test_p(self):\n        assert price(2) == 6\n";
const SLOW_MODULE: &str = "import pytest\nfrom m import price\n\npytestmark = pytest.mark.slow\n\n\ndef test_p():\n    assert price(2) == 6\n";
const SLOW_BASE: &str = "import pytest\nfrom m import price\n\n\n@pytest.mark.slow\nclass Base:\n    pass\n\n\nclass TestP(Base):\n    def test_p(self):\n        assert price(2) == 6\n";
const IMPORTED_BASE: &str = "from helpers import Base\nfrom m import price\n\n\nclass TestP(Base):\n    def test_p(self):\n        assert price(2) == 6\n";
const PLAIN_BASE: &str = "from m import price\n\n\nclass Base:\n    pass\n\n\nclass TestP(Base, object):\n    def test_p(self):\n        assert price(2) == 6\n";
const RUNSLOW_HOOK: &str = "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--runslow\", action=\"store_true\", default=False)\n\n\ndef pytest_collection_modifyitems(config, items):\n    if config.getoption(\"--runslow\"):\n        return\n    skip_slow = pytest.mark.skip(reason=\"need --runslow option to run\")\n    for item in items:\n        if \"slow\" in item.keywords:\n            item.add_marker(skip_slow)\n";
const SKIP_ALL_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    for item in items:\n        item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const REORDER_HOOK: &str = "def pytest_collection_modifyitems(config, items):\n    items.sort(key=lambda item: item.name)\n";
const AUTO_MARK_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        item.add_marker(pytest.mark.unit)\n";
const DIRECTORY_MARK_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    for item in items:\n        if \"integration\" in str(item.fspath):\n            item.add_marker(pytest.mark.integration)\n        else:\n            item.add_marker(pytest.mark.unit)\n";
const XFAIL_ALL_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        item.add_marker(pytest.mark.xfail(reason=\"flaky\"))\n";
const SLOW_MARK_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        item.add_marker(pytest.mark.slow)\n";
const HOISTED_SKIP_HOOK: &str = "import pytest\n\nOFF = pytest.mark.skip(reason=\"off\")\n\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        item.add_marker(OFF)\n";
const COMPUTED_MARK_HOOK: &str = "import pytest\n\nKIND = \"sk\" + \"ip\"\n\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        item.add_marker(getattr(pytest.mark, KIND)(reason=\"off\"))\n";
const APPLYMARKER_HOOK: &str = "import pytest\n\nOFF = pytest.mark.skip(reason=\"off\")\n\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        item.applymarker(OFF)\n";
const SPACED_CALL_HOOK: &str = "import pytest\n\nOFF = pytest.mark.skip(reason=\"off\")\n\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        item.add_marker (OFF)\n";
const RUN_GUARDED_SKIP_HOOK: &str = "import sys\n\nimport pytest\n\n\ndef pytest_collection_modifyitems(items):\n    if sys.platform != \"plan9\":\n        for item in items:\n            item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const PREFIX_SKIP_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        if \"slow\" in item.keywords or item.name.startswith(\"test_p\"):\n            item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const NAME_TUPLE_SKIP_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        if item.name in (\"test_a\", \"test_b\"):\n            item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const COMMENT_ONLY_HOOK: &str = "# pytest_collection_modifyitems is not used here; see docs.\nimport pytest\n\n\n@pytest.fixture\ndef unit():\n    return 1\n";
const NOT_EQUAL_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    for item in items:\n        if item.name != \"test_a\":\n            item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const NOT_IN_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    for item in items:\n        if item.name not in (\"test_a\",):\n            item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const ELSE_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    for item in items:\n        if item.name == \"test_a\":\n            pass\n        else:\n            item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const CONTINUE_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    for item in items:\n        if item.name == \"test_a\":\n            continue\n        item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const KEEP_LIST_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    items[:] = [i for i in items if i.name in (\"test_a\",)]\n";
const SPACED_KEEP_LIST_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    items [:] = [i for i in items if i.name != \"test_p\"]\n";
const DESELECTED_KEEP_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    keep = [i for i in items if i.name == \"test_a\"]\n    config.hook.pytest_deselected(items=[i for i in items if i not in keep])\n    items[:] = keep\n";
const SECOND_LOOP_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    for item in items:\n        if \"slow\" in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"off\"))\n    for item in items:\n        item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const RUN_WIDE_OR_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    for item in items:\n        if item.name == \"test_a\" or config.getoption(\"verbose\"):\n            item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const REDEFINED_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    items.sort(key=lambda item: item.name)\n\n\ndef pytest_collection_modifyitems(config, items):\n    for item in items:\n        item.add_marker(pytest.mark.skip(reason=\"off\"))\n";
const COPY_REBIND_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    items = items[:]\n    items.sort(key=lambda item: item.name)\n";
const SORTED_SLICE_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    items[:] = sorted(items, key=lambda item: item.name)\n";
const ALIAS_CLEAR_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    keep = items\n    keep[:] = []\n";
const HELPER_PRUNE_HOOK: &str = "def prune(found):\n    found[:] = []\n\n\ndef pytest_collection_modifyitems(config, items):\n    prune(items)\n";
const MATCH_WRITE_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    match config.option.verbose:\n        case _:\n            items[:] = [i for i in items if i.name == \"test_a\"]\n";
const NESTED_DEF_WRITE_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    def drop():\n        items[:] = [i for i in items if i.name == \"test_a\"]\n\n    drop()\n";
const TUPLE_ALIAS_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    keep, _ = items, None\n    keep[:] = [i for i in items if i.name == \"test_a\"]\n";
const OR_ALIAS_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    keep = items or []\n    keep[:] = [i for i in items if i.name == \"test_a\"]\n";
const LOOP_ALIAS_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    for keep in [items]:\n        keep[:] = [i for i in items if i.name == \"test_a\"]\n";
const LAMBDA_SETITEM_HOOK: &str = "import pytest\n\n\ndef pytest_collection_modifyitems(config, items):\n    f = lambda: items.__setitem__(slice(None), [i for i in items if i.name == \"test_a\"])\n    f()\n";
const SESSION_ITEMS_HOOK: &str = "def pytest_collection_modifyitems(session, config):\n    session.items[:] = [i for i in session.items if i.name == \"test_a\"]\n";
const MIXED_PYTESTMARK: &str = "import pytest\nfrom m import price\n\nEXTRA = pytest.mark.slow\npytestmark = [pytest.mark.fast, EXTRA]\n\n\ndef test_p():\n    assert price(2) == 6\n";
const REASSIGNED_PYTESTMARK: &str = "import pytest\nfrom m import price\n\npytestmark = pytest.mark.slow\npytestmark = []\n\n\ndef test_p():\n    assert price(2) == 6\n";
const REBOUND_BASE: &str = "import pytest\nfrom m import price\n\n\n@pytest.mark.slow\nclass Base:\n    pass\n\n\nclass Plain:\n    pass\n\n\nBase = Plain\n\n\nclass TestP(Base):\n    def test_p(self):\n        assert price(2) == 6\n";
const ROW_MARK: &str = "import pytest\nfrom m import price\n\n\n@pytest.mark.parametrize(\"n\", [pytest.param(2, marks=pytest.mark.slow)])\ndef test_p(n):\n    assert price(n) == 6\n";
const NAMED_ROW_MARK: &str = "import pytest\nfrom m import price\n\nROW = pytest.param(2, marks=pytest.mark.slow)\n\n\n@pytest.mark.parametrize(\"n\", [ROW])\ndef test_p(n):\n    assert price(n) == 6\n";
const PLAIN_ROWS: &str = "import pytest\nfrom m import price\n\n\n@pytest.mark.parametrize(\"n\", [2, pytest.param(2, id=\"two\")])\ndef test_p(n):\n    assert price(n) == 6\n";
const LOCAL_DECORATOR: &str = "from m import price\n\n\ndef slow(f):\n    return f\n\n\n@slow\ndef test_p():\n    assert price(2) == 6\n";
const MARKING_DECORATOR: &str = "import pytest\nfrom m import price\n\n\ndef heavy(f):\n    return pytest.mark.slow(f)\n\n\n@heavy\ndef test_p():\n    assert price(2) == 6\n";
const SHADOWED_INERT_DECORATOR: &str = "import pytest\nfrom m import price\n\n\ndef dict(f):\n    return pytest.mark.slow(f)\n\n\n@dict\ndef test_p():\n    assert price(2) == 6\n";
const ALIAS_DECORATOR: &str = "import pytest\nfrom m import price\n\nslow = pytest.mark.slow\n\n\n@slow\ndef test_p():\n    assert price(2) == 6\n";
const FUNCTION_ATTRIBUTE: &str =
    "from m import price\n\n\ndef test_p():\n    assert price(2) == 6\n\n\ntest_p.billing = True\n";
/// 259 tokens, past the reader's bound.
const LONG_CHAIN: &str = "-m 'slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow or slow'";

/// One workspace: the `addopts` value, the test file, and a root conftest.
struct Case {
    label: &'static str,
    addopts: Option<&'static str>,
    test: &'static str,
    conftest: Option<&'static str>,
}

/// Removes the scratch workspace on every exit, a panic included.
struct ScratchDir(PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn classes_for(case: &Case) -> Result<Vec<String>, String> {
    classes_in_package(case, None)
}

/// [`classes_for`], with `package` as the text of `tests/__init__.py`.
fn classes_in_package(case: &Case, package: Option<&str>) -> Result<Vec<String>, String> {
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-py-selection-{}-{}-{}",
        case.label,
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    let _scratch = ScratchDir(root.clone());
    fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir src: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir tests: {error}"))?;
    let config = match case.addopts {
        Some(addopts) => format!("{CONFIG}addopts = \"{addopts}\"\n"),
        None => CONFIG.to_string(),
    };
    let mut files = vec![
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        ("pyproject.toml", config.as_str()),
        ("src/m.py", "def price(n):\n    return n * 4\n"),
        ("tests/test_m.py", case.test),
        ("change.diff", DIFF),
    ];
    if let Some(conftest) = case.conftest {
        files.push(("conftest.py", conftest));
    }
    if let Some(package) = package {
        files.push(("tests/__init__.py", package));
    }
    for (path, text) in files {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    finding_classes(&root)
}

/// The class of every finding, from the JSON report.
fn finding_classes(root: &Path) -> Result<Vec<String>, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let report: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("parse check JSON: {error}\n{stdout}"))?;
    let findings = report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("no findings array:\n{stdout}"))?;
    Ok(findings
        .iter()
        .filter_map(|finding| finding.get("classification"))
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect())
}

const fn case(
    label: &'static str,
    addopts: Option<&'static str>,
    test: &'static str,
    conftest: Option<&'static str>,
) -> Case {
    Case {
        label,
        addopts,
        test,
        conftest,
    }
}

/// In each workspace a plain `pytest` run reports the only related test as
/// deselected or skipped, on the old and on the new `price`.
#[test]
fn a_test_the_default_invocation_deselects_is_not_credited() -> Result<(), String> {
    let cases = [
        case("marker-not-slow", Some("-m 'not slow'"), SLOW, None),
        case("marker-on-class", Some("-m 'not slow'"), SLOW_CLASS, None),
        case("marker-on-module", Some("-m 'not slow'"), SLOW_MODULE, None),
        // pytest applies a base class's marks to the subclass's tests.
        case("marker-on-base", Some("-m 'not slow'"), SLOW_BASE, None),
        // A base from another module may carry the mark.
        case(
            "marker-unread-base",
            Some("-m 'not slow'"),
            IMPORTED_BASE,
            None,
        ),
        case("marker-required", Some("-m fast"), PLAIN, None),
        case("marker-attached", Some("-q -m'not slow'"), SLOW, None),
        case("keyword-not", Some("-k 'not test_p'"), PLAIN, None),
        case("keyword-other", Some("-k other"), PLAIN, None),
        case("runslow-hook", None, SLOW, Some(RUNSLOW_HOOK)),
        case("skip-all-hook", None, PLAIN, Some(SKIP_ALL_HOOK)),
        // A non-strict xfail test that starts failing does not fail the run.
        case("xfail-all-hook", None, PLAIN, Some(XFAIL_ALL_HOOK)),
        // The added mark is bound outside the hook or built at run time.
        case("hoisted-skip-hook", None, PLAIN, Some(HOISTED_SKIP_HOOK)),
        case("computed-mark-hook", None, PLAIN, Some(COMPUTED_MARK_HOOK)),
        case("applymarker-hook", None, PLAIN, Some(APPLYMARKER_HOOK)),
        case("spaced-call-hook", None, PLAIN, Some(SPACED_CALL_HOOK)),
        // A skip gated by a condition about the run, or by an item test this
        // reader does not evaluate, may reach any test.
        case(
            "run-guarded-skip-hook",
            None,
            PLAIN,
            Some(RUN_GUARDED_SKIP_HOOK),
        ),
        case("prefix-skip-hook", None, PLAIN, Some(PREFIX_SKIP_HOOK)),
        // Each hook names `test_a` and acts on every other test, or acts
        // outside its named branch (reviewer kill matrix on #18887).
        case("not-equal-hook", None, PLAIN, Some(NOT_EQUAL_HOOK)),
        case("not-in-hook", None, PLAIN, Some(NOT_IN_HOOK)),
        case("else-hook", None, PLAIN, Some(ELSE_HOOK)),
        case("continue-hook", None, PLAIN, Some(CONTINUE_HOOK)),
        case("keep-list-hook", None, PLAIN, Some(KEEP_LIST_HOOK)),
        case(
            "spaced-keep-list-hook",
            None,
            PLAIN,
            Some(SPACED_KEEP_LIST_HOOK),
        ),
        case(
            "deselected-keep-hook",
            None,
            PLAIN,
            Some(DESELECTED_KEEP_HOOK),
        ),
        case("second-loop-hook", None, PLAIN, Some(SECOND_LOOP_HOOK)),
        case(
            "run-wide-or-hook",
            Some("-v"),
            PLAIN,
            Some(RUN_WIDE_OR_HOOK),
        ),
        // pytest keeps the second definition.
        case("redefined-hook", None, PLAIN, Some(REDEFINED_HOOK)),
        // The list written through another name or by a helper.
        case("alias-clear-hook", None, PLAIN, Some(ALIAS_CLEAR_HOOK)),
        case("helper-prune-hook", None, PLAIN, Some(HELPER_PRUNE_HOOK)),
        // The list written in a scope or through an alias the write walk
        // does not follow (reviewer kill matrix, PR comment 7645652843).
        case("match-write-hook", None, PLAIN, Some(MATCH_WRITE_HOOK)),
        case(
            "nested-def-write-hook",
            None,
            PLAIN,
            Some(NESTED_DEF_WRITE_HOOK),
        ),
        case("tuple-alias-hook", None, PLAIN, Some(TUPLE_ALIAS_HOOK)),
        case("or-alias-hook", None, PLAIN, Some(OR_ALIAS_HOOK)),
        case("loop-alias-hook", None, PLAIN, Some(LOOP_ALIAS_HOOK)),
        case(
            "lambda-setitem-hook",
            None,
            PLAIN,
            Some(LAMBDA_SETITEM_HOOK),
        ),
        case("session-items-hook", None, PLAIN, Some(SESSION_ITEMS_HOOK)),
        // Marks this reader once read wrong (CodeRabbit review on #18887).
        case(
            "mixed-pytestmark",
            Some("-m 'not slow'"),
            MIXED_PYTESTMARK,
            None,
        ),
        case(
            "reassigned-pytestmark",
            Some("-m slow"),
            REASSIGNED_PYTESTMARK,
            None,
        ),
        case("rebound-base", Some("-m slow"), REBOUND_BASE, None),
        case("row-mark", Some("-m 'not slow'"), ROW_MARK, None),
        case(
            "named-row-mark",
            Some("-m 'not slow'"),
            NAMED_ROW_MARK,
            None,
        ),
        case("local-decorator", Some("-m slow"), LOCAL_DECORATOR, None),
        case(
            "marking-decorator",
            Some("-m 'not slow'"),
            MARKING_DECORATOR,
            None,
        ),
        // A local function named like an inert decorator is the file's own.
        case(
            "shadowed-inert-decorator",
            Some("-m 'not slow'"),
            SHADOWED_INERT_DECORATOR,
            None,
        ),
        case(
            "function-attribute",
            Some("-k 'not billing'"),
            FUNCTION_ATTRIBUTE,
            None,
        ),
        // The hook adds the mark `-m` deselects.
        case(
            "hook-mark-deselected",
            Some("-m 'not slow'"),
            PLAIN,
            Some(SLOW_MARK_HOOK),
        ),
    ];
    let mut wrong = Vec::new();
    for case in &cases {
        let classes = classes_for(case)?;
        if classes != ["static_unknown"] {
            wrong.push(format!(
                "{}: the default pytest run does not run the test; \
                 expected one static_unknown finding, got {classes:?}",
                case.label
            ));
        }
    }
    if !wrong.is_empty() {
        return Err(wrong.join("\n"));
    }
    Ok(())
}

/// Controls: the expression or hook leaves the test selected. Each plain
/// `pytest` run passes on the old `price` and stops passing on the new one.
#[test]
fn a_test_the_default_invocation_selects_keeps_its_credit() -> Result<(), String> {
    let cases = [
        case("no-addopts", None, SLOW, None),
        case(
            "marker-not-slow-unmarked",
            Some("-m 'not slow'"),
            PLAIN,
            None,
        ),
        case(
            "marker-on-sibling-only",
            Some("-m 'not slow'"),
            SLOW_SIBLING,
            None,
        ),
        case("marker-selected", Some("-m slow"), SLOW, None),
        case("marker-base-selected", Some("-m slow"), SLOW_BASE, None),
        case(
            "marker-unmarked-base",
            Some("-m 'not slow'"),
            PLAIN_BASE,
            None,
        ),
        case("marker-or", Some("-m 'slow or fast'"), SLOW, None),
        case("keyword-match", Some("-q -k test_p"), PLAIN, None),
        case("keyword-module-name", Some("-k test_m"), PLAIN, None),
        case("runslow-hook-unmarked", None, PLAIN, Some(RUNSLOW_HOOK)),
        case("reorder-hook", None, PLAIN, Some(REORDER_HOOK)),
        // A local copy, or writing back every item in a new order, removes
        // nothing (CodeRabbit review on #18887).
        case("copy-rebind-hook", None, PLAIN, Some(COPY_REBIND_HOOK)),
        case("sorted-slice-hook", None, PLAIN, Some(SORTED_SLICE_HOOK)),
        // A skip that names other tests in a literal tuple leaves this one.
        case(
            "name-tuple-skip-hook",
            None,
            PLAIN,
            Some(NAME_TUPLE_SKIP_HOOK),
        ),
        // A hook that only adds an ordinary mark deselects nothing when no
        // `-m` reads that mark.
        case("auto-mark-hook", None, PLAIN, Some(AUTO_MARK_HOOK)),
        case(
            "directory-mark-hook",
            None,
            PLAIN,
            Some(DIRECTORY_MARK_HOOK),
        ),
        // A later empty `pytestmark` replaces the marked one.
        case(
            "reassigned-pytestmark-unmarked",
            Some("-m 'not slow'"),
            REASSIGNED_PYTESTMARK,
            None,
        ),
        // Literal rows with no row mark leave `-m` reading the function.
        case("plain-rows", Some("-m 'not slow'"), PLAIN_ROWS, None),
        // A module name bound once to a literal mark is that mark.
        case("alias-decorator", Some("-m slow"), ALIAS_DECORATOR, None),
        // A conftest that names the hook only in a comment has no hook.
        case("comment-only-hook", None, PLAIN, Some(COMMENT_ONLY_HOOK)),
    ];
    let mut wrong = Vec::new();
    for case in &cases {
        let classes = classes_for(case)?;
        if classes != ["exposed"] {
            wrong.push(format!(
                "{}: the default pytest run runs the test and its exact assertion \
                 reads the change; expected one exposed finding, got {classes:?}",
                case.label
            ));
        }
    }
    if !wrong.is_empty() {
        return Err(wrong.join("\n"));
    }
    Ok(())
}

/// An expression longer than the reader's bound is left unevaluated, so it
/// withholds credit even where pytest would select the test, and the reader
/// neither evaluates nor drops a deep tree (CodeRabbit review on #18887).
#[test]
fn an_expression_past_the_bound_is_unevaluated() -> Result<(), String> {
    let classes = classes_for(&case("long-chain", Some(LONG_CHAIN), SLOW, None))?;
    if classes != ["static_unknown"] {
        return Err(format!(
            "expected one static_unknown finding, got {classes:?}"
        ));
    }
    Ok(())
}

/// A test inherited from a sibling module (#17852) is collected by the module
/// that subclasses it and written in another. Two files state its marks, so
/// its selection is unevaluated; without an expression it keeps its credit.
#[test]
fn an_inherited_tests_selection_is_unevaluated() -> Result<(), String> {
    let mixin = "from m import price\n\n\nclass Checks:\n    def test_p(self):\n        self.assertEqual(price(2), 6)\n";
    let consumer = "import unittest\n\nfrom . import Checks\n\n\nclass TestPrice(Checks, unittest.TestCase):\n    pass\n";
    for (label, addopts, expected) in [
        ("inherited-plain", None, "exposed"),
        (
            "inherited-deselected",
            Some("-k 'not test_p'"),
            "static_unknown",
        ),
    ] {
        let classes = classes_in_package(&case(label, addopts, consumer, None), Some(mixin))?;
        if classes != [expected] {
            return Err(format!("{label}: expected {expected}, got {classes:?}"));
        }
    }
    Ok(())
}

/// Python calls the hook the module's name ends up with, and only a write to
/// the collected list itself removes a test. `pytest_deselected` only notifies.
#[test]
fn the_effective_hook_and_its_own_list_decide_the_credit() -> Result<(), String> {
    let removes = [
        (
            "notify-then-clear",
            "def pytest_collection_modifyitems(config, items):\n    config.hook.pytest_deselected(items=items)\n    items[:] = []\n",
        ),
        (
            "reverse-then-filter",
            "def pytest_collection_modifyitems(items):\n    items.reverse()\n\n\ndef pytest_collection_modifyitems(items):\n    items[:] = [i for i in items if i.name == 'test_a']\n",
        ),
        (
            "clear-then-rebind",
            "def pytest_collection_modifyitems(items):\n    items[:] = []\n    items = []\n",
        ),
        (
            "rebind-then-session",
            "def pytest_collection_modifyitems(session, items):\n    items = []\n    session.items[:] = []\n",
        ),
        (
            "alias-then-rebind",
            "def pytest_collection_modifyitems(items):\n    keep = items\n    items = []\n    keep[:] = []\n",
        ),
        (
            "later-assignment-clears",
            "def pytest_collection_modifyitems(items):\n    items.reverse()\n\n\ndef drop(items):\n    items[:] = []\n\n\npytest_collection_modifyitems = drop\n",
        ),
        (
            "later-def-in-if",
            "def pytest_collection_modifyitems(items):\n    items.reverse()\n\n\nif True:\n\n    def pytest_collection_modifyitems(items):\n        items[:] = []\n",
        ),
        (
            "assigned-name-rebound",
            "def pytest_collection_modifyitems(items):\n    items.reverse()\n\n\ndef drop(items):\n    items.reverse()\n\n\ndrop = clear\npytest_collection_modifyitems = drop\n",
        ),
    ];
    let keeps = [
        (
            "notify-only",
            "def pytest_collection_modifyitems(config, items):\n    config.hook.pytest_deselected(items=items)\n",
        ),
        (
            "filter-then-reverse",
            "def pytest_collection_modifyitems(items):\n    items[:] = [i for i in items if i.name == 'test_a']\n\n\ndef pytest_collection_modifyitems(items):\n    items.reverse()\n",
        ),
        (
            "filter-then-assignment",
            "def pytest_collection_modifyitems(items):\n    items[:] = [i for i in items if i.name == 'test_a']\n\n\ndef reverse(items):\n    items.reverse()\n\n\npytest_collection_modifyitems = reverse\n",
        ),
        (
            "rebind-then-write",
            "def pytest_collection_modifyitems(items):\n    items = []\n    items[:] = [1]\n",
        ),
        (
            "local-filtered-list",
            "def pytest_collection_modifyitems(items):\n    items = [i for i in items if i.name == 'test_a']\n    items.sort()\n",
        ),
    ];
    let mut wrong = Vec::new();
    for (label, conftest) in removes {
        let classes = classes_for(&case(label, None, PLAIN, Some(conftest)))?;
        if classes.iter().any(|class| class == "exposed") {
            wrong.push(format!("{label}: pytest runs no test, got {classes:?}"));
        }
    }
    for (label, conftest) in keeps {
        let classes = classes_for(&case(label, None, PLAIN, Some(conftest)))?;
        if classes != ["exposed"] {
            wrong.push(format!("{label}: pytest runs the test, got {classes:?}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
