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
    classes_beside(case, &[])
}

/// [`classes_for`], with more project files.
fn classes_beside(case: &Case, beside: &[(&str, &str)]) -> Result<Vec<String>, String> {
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
    files.extend_from_slice(beside);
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
        let classes = classes_beside(
            &case(label, addopts, consumer, None),
            &[("tests/__init__.py", mixin)],
        )?;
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

/// The hook of the `--runslow` recipe, with `body` as what it does.
fn hook(body: &str) -> String {
    format!(
        "import os\n\nimport pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--runslow\", action=\"store_true\", default=False)\n\n\ndef pytest_collection_modifyitems(config, items):\n{body}"
    )
}

/// Runs each `(label, addopts, conftest, test, beside)` and compares.
type Row<'a> = (
    &'a str,
    Option<&'static str>,
    Option<String>,
    String,
    &'a [(&'a str, &'a str)],
);

fn require(expected: &str, rows: &[Row<'_>]) -> Result<(), String> {
    let mut wrong = Vec::new();
    for (label, addopts, conftest, test, beside) in rows {
        let mut files = beside.to_vec();
        files.push(("tests/test_m.py", test.as_str()));
        if let Some(conftest) = conftest {
            files.push(("conftest.py", conftest.as_str()));
        }
        let classes = classes_beside(&case("followed", *addopts, PLAIN, None), &files)?;
        if classes != [expected] {
            wrong.push(format!("{label}: expected {expected}, got {classes:?}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

const NOT_SLOW: Option<&str> = Some("-m 'not slow'");
const NOT_SLOW_KEYWORD: Option<&str> = Some("-k 'not slow'");

/// A parametrized test of `price` with `rows`, after `before`.
fn rows_test(before: &str, rows: &str) -> String {
    format!(
        "import pytest\nfrom m import price\n{before}\n\n@pytest.mark.parametrize(\"n\", {rows})\ndef test_p(n):\n    assert price(2) == 6\n"
    )
}

/// A plain test of `price` under `decorator`, after `before`.
fn decorated_test(before: &str, decorator: &str) -> String {
    format!(
        "import pytest\nfrom m import price\n{before}\n\n{decorator}\ndef test_p():\n    assert price(2) == 6\n"
    )
}

/// A test in a class with `base`, after `before`.
fn based_test(before: &str, base: &str) -> String {
    format!(
        "from m import price\n{before}\n\nclass TestP({base}):\n    def test_p(self):\n        assert price(2) == 6\n"
    )
}

/// #18887 review: rows, base classes and decorators that give no sign of the
/// deselected name leave the test selected. pytest runs it in each project.
#[test]
fn a_test_with_no_sign_of_the_name_keeps_its_credit() -> Result<(), String> {
    let wraps = "import functools\n\n\ndef logged(f):\n    @functools.wraps(f)\n    def inner(*args):\n        return f(*args)\n\n    return inner\n";
    let helpers: &[(&str, &str)] = &[(
        "tests/helpers.py",
        "ROWS = [2, 3]\n\n\nclass Base:\n    limit = 6\n",
    )];
    let runslow = || Some(RUNSLOW_HOOK.to_string());
    let mut rows: Vec<Row<'_>> = Vec::new();
    for (label, before, values) in [
        ("rows-name", "\nROWS = [2, 3]\n", "ROWS"),
        ("rows-range", "", "range(2, 4)"),
        ("rows-sum", "", "[(2, 1 + 2)]"),
        (
            "rows-call",
            "from decimal import Decimal\n",
            "[Decimal(\"2\")]",
        ),
        ("rows-dict", "", "[{\"a\": 2}]"),
        ("rows-imported", "from helpers import ROWS\n", "ROWS"),
    ] {
        rows.push((label, NOT_SLOW, None, rows_test(before, values), helpers));
        rows.push((label, None, runslow(), rows_test(before, values), helpers));
    }
    for (label, before, base) in [
        (
            "base-async",
            "import unittest\n",
            "unittest.IsolatedAsyncioTestCase",
        ),
        (
            "base-django",
            "from django.test import SimpleTestCase\n",
            "SimpleTestCase",
        ),
        ("base-imported", "from helpers import Base\n", "Base"),
    ] {
        rows.push((label, NOT_SLOW, None, based_test(before, base), helpers));
        rows.push((
            label,
            NOT_SLOW_KEYWORD,
            None,
            based_test(before, base),
            helpers,
        ));
    }
    for (label, before, decorator) in [
        (
            "skip-if",
            "import unittest\n",
            "@unittest.skipIf(False, \"no\")",
        ),
        ("own-wrapper", wraps, "@logged"),
        (
            "settings",
            "from hypothesis import settings\n",
            "@settings(max_examples=5)",
        ),
        (
            "freeze-time",
            "from freezegun import freeze_time\n",
            "@freeze_time(\"2020-01-01\")",
        ),
    ] {
        rows.push((
            label,
            NOT_SLOW,
            None,
            decorated_test(before, decorator),
            &[],
        ));
        rows.push((
            label,
            None,
            runslow(),
            decorated_test(before, decorator),
            &[],
        ));
    }
    rows.push((
        "keyword-literal-rows",
        NOT_SLOW_KEYWORD,
        None,
        rows_test("", "[(2, 3), (4, 5)]"),
        &[],
    ));
    rows.push((
        "keyword-text-rows",
        NOT_SLOW_KEYWORD,
        None,
        rows_test("", "[\"fast\", None]"),
        &[],
    ));
    require("exposed", &rows)
}

/// The other side: a row, base class or decorator that does carry the name.
/// pytest runs no test in each project.
#[test]
fn a_followed_sign_of_the_name_withholds_credit() -> Result<(), String> {
    let helpers: &[(&str, &str)] = &[(
        "tests/helpers.py",
        "import pytest\n\nROWS = [pytest.param(2, marks=pytest.mark.slow)]\n\n\ndef rows():\n    return ROWS\n\n\n@pytest.mark.slow\nclass Base:\n    pass\n\n\ndef heavy(f):\n    return pytest.mark.slow(f)\n",
    )];
    let marked =
        "\nROW = pytest.param(2, marks=pytest.mark.slow)\n\n\ndef build():\n    return [ROW]\n";
    let mut rows: Vec<Row<'_>> = Vec::new();
    for (label, before, values) in [
        ("rows-imported", "from helpers import ROWS\n", "ROWS"),
        ("rows-imported-call", "from helpers import rows\n", "rows()"),
        ("rows-named", marked, "[ROW]"),
        ("rows-built", marked, "build()"),
        ("rows-comprehension", marked, "[row for row in build()]"),
    ] {
        rows.push((label, NOT_SLOW, None, rows_test(before, values), helpers));
        rows.push((
            label,
            None,
            Some(RUNSLOW_HOOK.to_string()),
            rows_test(before, values),
            helpers,
        ));
    }
    rows.push((
        "base-imported",
        NOT_SLOW,
        None,
        based_test("from helpers import Base\n", "Base"),
        helpers,
    ));
    rows.push((
        "decorator-imported",
        NOT_SLOW,
        None,
        decorated_test("from helpers import heavy\n", "@heavy"),
        helpers,
    ));
    rows.push((
        "row-id-runslow",
        None,
        Some(RUNSLOW_HOOK.to_string()),
        rows_test("", "[\"slow\"]"),
        &[],
    ));
    for (label, values) in [
        ("keyword-row-text", "[\"a slow one\"]"),
        ("keyword-row-id", "[pytest.param(2, id=\"Slow\")]"),
        ("keyword-row-imported", "ROWS"),
    ] {
        let before = if values == "ROWS" {
            "from helpers import ROWS\n"
        } else {
            ""
        };
        rows.push((
            label,
            NOT_SLOW_KEYWORD,
            None,
            rows_test(before, values),
            helpers,
        ));
    }
    require("static_unknown", &rows)
}

const SLOW_SHAPES: [(&str, &str); 9] = [
    (
        "option-around-loop",
        "    if not config.getoption(\"--runslow\"):\n        skip = pytest.mark.skip(reason=\"slow\")\n        for item in items:\n            if \"slow\" in item.keywords:\n                item.add_marker(skip)\n",
    ),
    (
        "environment-around-loop",
        "    if not os.environ.get(\"RIPR_TEST_UNSET\"):\n        for item in items:\n            if item.get_closest_marker(\"slow\"):\n                item.add_marker(pytest.mark.skip(reason=\"ci\"))\n",
    ),
    (
        "marker-is-none",
        "    for item in items:\n        if item.get_closest_marker(\"slow\") is None:\n            continue\n        item.add_marker(pytest.mark.skip(reason=\"slow\"))\n",
    ),
    (
        "marker-is-not-none",
        "    for item in items:\n        if item.get_closest_marker(\"slow\") is not None:\n            item.add_marker(pytest.mark.skip(reason=\"slow\"))\n",
    ),
    (
        "keyword-not-in",
        "    for item in items:\n        if \"slow\" not in item.keywords:\n            continue\n        item.add_marker(pytest.mark.skip(reason=\"slow\"))\n",
    ),
    (
        "split-else",
        "    keep = []\n    drop = []\n    for item in items:\n        if \"slow\" in item.keywords:\n            drop.append(item)\n        else:\n            keep.append(item)\n    if drop:\n        config.hook.pytest_deselected(items=drop)\n        items[:] = keep\n",
    ),
    (
        "split-continue",
        "    if config.getoption(\"--runslow\"):\n        return\n    keep, drop = [], []\n    for item in items:\n        if item.get_closest_marker(\"slow\"):\n            drop.append(item)\n            continue\n        keep.append(item)\n    items[:] = keep\n    config.hook.pytest_deselected(items=drop)\n",
    ),
    (
        "split-negated",
        "    keep = []\n    for item in items:\n        if not item.get_closest_marker(\"slow\"):\n            keep.append(item)\n    items[:] = keep\n",
    ),
    (
        "comprehension",
        "    if config.getoption(\"--runslow\"):\n        return\n    items[:] = [item for item in items if \"slow\" not in item.keywords]\n",
    ),
];

/// #18887 review: each hook drops the tests marked `slow` and no others.
#[test]
fn a_hook_that_singles_out_marked_tests_leaves_the_rest() -> Result<(), String> {
    let rows = |test: &str| -> Vec<Row<'_>> {
        SLOW_SHAPES
            .iter()
            .map(|(label, body)| (*label, None, Some(hook(body)), test.to_string(), &[][..]))
            .collect()
    };
    require("exposed", &rows(PLAIN))?;
    require("static_unknown", &rows(SLOW))
}

/// Each hook looks like one of those and removes or skips the unmarked test.
#[test]
fn a_hook_that_drops_the_other_tests_withholds_credit() -> Result<(), String> {
    let shapes = [
        (
            "marker-is-not-none-continue",
            "    for item in items:\n        if item.get_closest_marker(\"fast\") is not None:\n            continue\n        item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "marker-iterator",
            "    for item in items:\n        if item.iter_markers(\"slow\"):\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "split-inverted",
            "    keep = []\n    for item in items:\n        if \"slow\" in item.keywords:\n            keep.append(item)\n    items[:] = keep\n",
        ),
        (
            "split-ended-early",
            "    keep = []\n    for item in items:\n        if \"slow\" not in item.keywords:\n            break\n        keep.append(item)\n    items[:] = keep\n",
        ),
        (
            "split-run-level",
            "    keep = []\n    for item in items:\n        if config.getoption(\"--runslow\"):\n            keep.append(item)\n    items[:] = keep\n",
        ),
        (
            "split-emptied",
            "    keep = []\n    for item in items:\n        keep.append(item)\n    keep.clear()\n    items[:] = keep\n",
        ),
        (
            "split-loop-skipped",
            "    keep = []\n    if config.getoption(\"--runslow\"):\n        for item in items:\n            keep.append(item)\n    items[:] = keep\n",
        ),
        (
            "split-other-list",
            "    keep = []\n    drop = []\n    for item in items:\n        if \"slow\" in item.keywords:\n            keep.append(item)\n        else:\n            drop.append(item)\n    items[:] = keep\n",
        ),
        (
            "comprehension-inverted",
            "    if config.getoption(\"--runslow\"):\n        return\n    items[:] = [item for item in items if \"slow\" in item.keywords]\n",
        ),
        (
            "or-run-level",
            "    for item in items:\n        if \"slow\" not in item.keywords and config.getoption(\"--runslow\"):\n            continue\n        item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "else-of-marked",
            "    for item in items:\n        if \"slow\" in item.keywords:\n            pass\n        else:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
    ];
    let rows: Vec<Row<'_>> = shapes
        .iter()
        .map(|(label, body)| (*label, None, Some(hook(body)), PLAIN.to_string(), &[][..]))
        .collect();
    require("static_unknown", &rows)
}

type HookRow = (&'static str, Option<&'static str>, &'static str);

/// A plugin that turns the switch on, and a file of arguments that does.
const PLUGIN: &[(&str, &str)] = &[
    (
        "src/plug.py",
        "def pytest_configure(config):\n    config.option.only_slow = True\n",
    ),
    ("opts.txt", "--only-slow\n"),
];

fn hook_rows(rows: &[HookRow], test: &str) -> Vec<Row<'static>> {
    rows.iter()
        .map(|(label, addopts, conftest)| {
            (
                *label,
                *addopts,
                Some((*conftest).to_string()),
                test.to_string(),
                PLUGIN,
            )
        })
        .collect()
}

/// #23303: a switch of the project's own is off in a plain run, so what a hook
/// does under it takes no test out. pytest runs the test in each project.
#[test]
fn a_hook_behind_a_switch_that_is_off_leaves_the_test() -> Result<(), String> {
    let rows: [HookRow; 7] = [
        (
            "two-modes",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "two-modes-other-addopts",
            Some("-q --strict-markers"),
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "early-return",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    if not config.getoption(\"--only-slow\"):\n        return\n    for item in items:\n        if \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "keep-only-marked",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    if config.getoption(\"only_slow\"):\n        items[:] = [item for item in items if \"slow\" in item.keywords]\n",
        ),
        (
            "no-default",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    if config.getoption(\"--only-slow\"):\n        items[:] = [item for item in items if \"slow\" in item.keywords]\n",
        ),
        (
            "plugin-off",
            Some("-p no:randomly"),
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "config-read",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_configure(config):\n    config.addinivalue_line(\"markers\", \"slow: slow\")\n    if not hasattr(config, \"workerinput\"):\n        config.getini(\"markers\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
    ];
    require("exposed", &hook_rows(&rows, PLAIN))?;
    // Without the switch the first two hooks skip the tests marked `slow`.
    require("static_unknown", &hook_rows(&rows[..2], SLOW))
}

/// The other side: the switch is on or may be, or the hook acts without it.
/// pytest runs no test in each project.
#[test]
fn a_hook_that_acts_without_the_switch_withholds_credit() -> Result<(), String> {
    let rows: [HookRow; 26] = [
        (
            "switch-in-addopts",
            Some("--only-slow"),
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "switch-shortened-in-addopts",
            Some("--only-sl"),
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "on-by-default",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=True, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "turns-off",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_false\", default=True, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "undone",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    if not config.getoption(\"--only-slow\"):\n        items[:] = [item for item in items if \"slow\" in item.keywords]\n",
        ),
        (
            "or-other",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    if config.getoption(\"--only-slow\") or True:\n        items[:] = [item for item in items if \"slow\" in item.keywords]\n",
        ),
        (
            "rebound",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    only = True\n    if only:\n        items[:] = [item for item in items if \"slow\" in item.keywords]\n",
        ),
        (
            "set-in-configure",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_configure(config):\n    config.option.only_slow = True\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "set-with-setattr",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_configure(config):\n    setattr(config.option, \"only_slow\", True)\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "later-loop",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n    for item in items:\n        item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "return-in-other-mode",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    if config.getoption(\"--only-slow\"):\n        return\n    items[:] = [item for item in items if \"slow\" in item.keywords]\n",
        ),
        (
            "undeclared",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    if config.getoption(\"--only-fast\", True):\n        items[:] = [item for item in items if \"slow\" in item.keywords]\n",
        ),
        (
            "text-option",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", default=\"all\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    if config.getoption(\"--only-slow\"):\n        items[:] = [item for item in items if \"slow\" in item.keywords]\n",
        ),
        (
            "session-list",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(session, config, items):\n    if config.getoption(\"--only-slow\"):\n        return\n    left = session.items.clear()\n",
        ),
        (
            "plugin-variable",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\npytest_plugins = [\"plug\"]\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "plugin-in-addopts",
            Some("-p plug"),
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "plugin-in-addopts-joined",
            Some("-pplug"),
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "imported-hook",
            None,
            "import pytest\nfrom plug import pytest_configure\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "star-import",
            None,
            "import pytest\nfrom plug import *\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "assigned-hook",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\nimport plug\n\npytest_configure = plug.pytest_configure\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "config-handed-on",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_configure(config):\n    import plug\n\n    plug.pytest_configure(config)\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "config-alias",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_configure(config):\n    import plug\n\n    run = config\n    plug.pytest_configure(run)\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "arguments-file",
            Some("@opts.txt"),
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "getattr-option",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_configure(config):\n    getattr(config, \"option\").only_slow = True\n\n\ndef pytest_collection_modifyitems(config, items):\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "config-rebound",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\ndef pytest_collection_modifyitems(config, items):\n    import types\n    config = types.SimpleNamespace(getoption=lambda name: True)\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
        (
            "config-rebound-global",
            None,
            "import pytest\n\n\ndef pytest_addoption(parser):\n    parser.addoption(\"--only-slow\", action=\"store_true\", default=False, help=\"x\")\n\n\nclass On:\n    def getoption(self, name):\n        return True\n\n\nON = On()\n\n\ndef pytest_collection_modifyitems(config, items):\n    config = ON\n    only = bool(config.getoption(\"--only-slow\"))\n    for item in items:\n        if \"slow\" in item.keywords and not only:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n        elif only and \"slow\" not in item.keywords:\n            item.add_marker(pytest.mark.skip(reason=\"x\"))\n",
        ),
    ];
    require("static_unknown", &hook_rows(&rows, PLAIN))
}

const TYPES: &str = "import typing as t\n\nT = t.TypeVar(\"T\")\n\n\nclass Base(t.Generic[T]):\n    name: str\n\n\nclass _N(Base):\n    pass\n\n\nclass R(_N, Base[int]):\n    def __init__(self, a, clamp=False):\n        self.a = a\n\n\ndef made(a):\n    import pytest\n\n    return pytest.param(a, marks=pytest.mark.slow)\n";

/// #23303: a row that holds an object of a project class, however deep its
/// bases go, carries no mark.
#[test]
fn a_row_with_an_object_of_a_project_class_carries_no_mark() -> Result<(), String> {
    let beside: &[(&str, &str)] = &[
        ("src/types_.py", TYPES),
        (
            "src/pk.py",
            "from types_ import R as R\nfrom types_ import made as made\n",
        ),
    ];
    let row = |label: &'static str, before: &str, rows: &str| -> Row<'_> {
        (label, NOT_SLOW, None, rows_test(before, rows), beside)
    };
    require(
        "exposed",
        &[
            row("module", "import pk\n", "[pk.R(1), pk.R(2, clamp=True)]"),
            row("name", "from pk import R\n", "[R(1)]"),
            row("own-class", "\n\nclass Own:\n    pass\n", "[Own()]"),
        ],
    )?;
    // A function can give back a `pytest.param` with the mark.
    require(
        "static_unknown",
        &[
            row("function", "import pk\n", "[pk.made(2)]"),
            row(
                "argument",
                "import pk\n",
                "[pytest.param(pk.R(1), marks=pytest.mark.slow)]",
            ),
        ],
    )
}

/// #23303: the `monkeypatch` fixture sets attributes while a test runs, long
/// after pytest chose the tests.
#[test]
fn a_monkeypatched_attribute_names_no_test() -> Result<(), String> {
    let patched = format!(
        "{PLAIN}\n\ndef test_other(monkeypatch):\n    monkeypatch.setattr(\"m.price\", len)\n"
    );
    let set = format!(
        "{PLAIN}\n\nclass Box:\n    pass\n\n\ndef test_other():\n    box = Box()\n    setattr(box, \"slow\", True)\n    assert box\n"
    );
    let other = set.replace("slow", "quick");
    let computed = set.replace("\"slow\"", "\"sl\" + \"ow\"");
    let hook = || Some(RUNSLOW_HOOK.to_string());
    require(
        "exposed",
        &[
            ("fixture", None, hook(), patched.clone(), &[]),
            ("fixture-k", NOT_SLOW_KEYWORD, None, patched, &[]),
            ("other-name", None, hook(), other.clone(), &[]),
            ("other-name-k", NOT_SLOW_KEYWORD, None, other, &[]),
        ],
    )?;
    require(
        "static_unknown",
        &[
            ("setattr", None, hook(), set.clone(), &[]),
            ("setattr-k", NOT_SLOW_KEYWORD, None, set, &[]),
            ("computed", None, hook(), computed, &[]),
        ],
    )
}
