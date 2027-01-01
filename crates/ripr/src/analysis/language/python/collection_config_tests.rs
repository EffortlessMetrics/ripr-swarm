#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests pytest never collects do not credit (#11527): `__test__ = False`,
//! conftest `collect_ignore`, and the pytest options that select files,
//! classes and functions. Anything the pass cannot evaluate withholds credit.

use super::collection_config::{COLLECT_IGNORE, apply_collection_config, config_file_names};
use super::source_facts::extract_source_facts;
use super::test_activation::activation_control;
use super::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const TEST_BODY: &str = "from calc import price\n\n\ndef test_price():\n    assert price(3) == 6\n";

fn scratch(label: &str) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-py-collect-{label}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    Ok(root)
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("create {parent:?}: {err}"))?;
    }
    std::fs::write(&path, text).map_err(|err| format!("write {relative}: {err}"))
}

/// Controls on the only test of `test_file` after the collection pass over a
/// scratch workspace holding `files`.
pub(super) fn controls_of(
    label: &str,
    files: &[(&str, &str)],
    test_file: &str,
) -> Result<Vec<String>, String> {
    let root = scratch(label)?;
    for (path, text) in files {
        write(&root, path, text)?;
    }
    let source = files
        .iter()
        .find(|(path, _)| *path == test_file)
        .map(|(_, text)| *text)
        .ok_or_else(|| format!("{test_file} is not among the files"))?;
    let mut tests = extract_source_facts(Path::new(test_file), source).tests;
    let sources = files
        .iter()
        .map(|(path, text)| (PathBuf::from(path), text.to_string()))
        .collect();
    apply_collection_config(&mut tests, &sources, &root);
    let _ = std::fs::remove_dir_all(&root);
    Ok(tests
        .iter()
        .filter_map(|test| activation_control(test).map(str::to_string))
        .collect())
}

fn assert_withheld(label: &str, files: &[(&str, &str)], reason: &str) -> Result<(), String> {
    let got = controls_of(label, files, "tests/test_calc.py")?;
    if got.iter().any(|name| name == reason) {
        return Ok(());
    }
    Err(format!("{label}: expected `{reason}`, got {got:?}"))
}

fn assert_credited(label: &str, files: &[(&str, &str)]) -> Result<(), String> {
    let got = controls_of(label, files, "tests/test_calc.py")?;
    if got.is_empty() {
        return Ok(());
    }
    Err(format!("{label}: expected no control, got {got:?}"))
}

fn control_names(file: &str, source: &str) -> Vec<String> {
    extract_source_facts(Path::new(file), source)
        .tests
        .iter()
        .filter_map(|test| activation_control(test).map(str::to_string))
        .collect()
}

const SWITCH: &str = "pytest.collection(__test__ = False)";
/// A binding that is not provably `True` or `False`: collection is
/// uncertain, so the control withholds credit without claiming a gap.
const UNRESOLVED_SWITCH: &str = "pytest.collection(__test__ unresolved)";

#[test]
fn class_test_switch_false_withholds_credit() {
    let source = "from calc import price\n\n\nclass TestP:\n    __test__ = False\n\n    def test_p(self):\n        assert price(3) == 6\n";
    assert_eq!(control_names("tests/test_calc.py", source), [SWITCH]);
}

#[test]
fn class_test_switch_true_and_unrelated_class_keep_credit() {
    let source = "from calc import price\n\n\nclass TestP:\n    __test__ = True\n\n    def test_p(self):\n        assert price(3) == 6\n\n\nclass TestQ:\n    def test_q(self):\n        assert price(3) == 6\n";
    assert!(control_names("tests/test_calc.py", source).is_empty());
}

#[test]
fn subclass_inherits_a_false_switch_unless_it_restores_true() {
    let inherits = "from calc import price\n\n\nclass Base:\n    __test__ = False\n\n\nclass TestP(Base):\n    def test_p(self):\n        assert price(3) == 6\n";
    assert_eq!(control_names("tests/test_calc.py", inherits), [SWITCH]);
    let restores = "from calc import price\n\n\nclass Base:\n    __test__ = False\n\n\nclass TestP(Base):\n    __test__ = True\n\n    def test_p(self):\n        assert price(3) == 6\n";
    assert!(control_names("tests/test_calc.py", restores).is_empty());
}

#[test]
fn intermediate_class_test_switch_true_keeps_credit() {
    let source = "from calc import price\n\n\nclass Base:\n    __test__ = False\n\n\nclass TestMid(Base):\n    __test__ = True\n\n\nclass TestSub(TestMid):\n    def test_p(self):\n        assert price(3) == 6\n";
    assert!(control_names("tests/test_calc.py", source).is_empty());
    let disabled_mid = "from calc import price\n\n\nclass Base:\n    __test__ = True\n\n\nclass TestMid(Base):\n    __test__ = False\n\n\nclass TestSub(TestMid):\n    def test_p(self):\n        assert price(3) == 6\n";
    assert_eq!(control_names("tests/test_calc.py", disabled_mid), [SWITCH]);
}

#[test]
fn computed_or_branch_bound_test_switch_withholds_credit() {
    for binding in [
        "__test__ = bool(ENABLED)",
        "if ENABLED:\n        __test__ = True",
    ] {
        let source = format!(
            "from calc import price\n\n\nclass TestP:\n    {binding}\n\n    def test_p(self):\n        assert price(3) == 6\n"
        );
        assert_eq!(
            control_names("tests/test_calc.py", &source),
            [UNRESOLVED_SWITCH],
            "{binding}"
        );
    }
}

#[test]
fn match_arm_destructured_and_bare_annotation_test_switch_bindings() {
    // A `match` arm or a destructuring target may set the switch: withheld.
    for binding in [
        "match 1:\n    case 1:\n        __test__ = False",
        "(__test__, marker) = (False, 1)",
        "[__test__, *rest] = [False, 1]",
    ] {
        let source = format!("{binding}\n\n{TEST_BODY}");
        assert_eq!(
            control_names("tests/test_calc.py", &source),
            [UNRESOLVED_SWITCH],
            "{binding}"
        );
        let class_source = format!(
            "from calc import price\n\n\nclass TestP:\n    {}\n\n    def test_p(self):\n        assert price(3) == 6\n",
            binding.replace('\n', "\n    ")
        );
        assert_eq!(
            control_names("tests/test_calc.py", &class_source),
            [UNRESOLVED_SWITCH],
            "{binding}"
        );
    }
    // A match that never binds the switch, and a bare annotation, create no
    // attribute: the test stays collected.
    for binding in ["match 1:\n    case 1:\n        other = 1", "__test__: bool"] {
        let source = format!("{binding}\n\n{TEST_BODY}");
        assert!(
            control_names("tests/test_calc.py", &source).is_empty(),
            "{binding}"
        );
    }
}

#[test]
fn addopts_ignore_missing_its_value_is_not_evaluated() -> Result<(), String> {
    let got = controls_of(
        "ignore-missing-value",
        &[
            ("pytest.ini", "[pytest]\naddopts = --ignore -q\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "tests/test_calc.py",
    )?;
    if got.is_empty() {
        return Err("`--ignore -q` must withhold credit, got no control".to_string());
    }
    Ok(())
}

#[test]
fn module_test_switch_false_withholds_credit() {
    let source = format!("__test__ = False\n\n{TEST_BODY}");
    assert_eq!(control_names("tests/test_calc.py", &source), [SWITCH]);
    let enabled = format!("__test__ = True\n\n{TEST_BODY}");
    assert!(control_names("tests/test_calc.py", &enabled).is_empty());
}

#[test]
fn conftest_collect_ignore_withholds_credit_for_ignored_files_only() -> Result<(), String> {
    let ignored = [
        ("tests/conftest.py", "collect_ignore = ['test_calc.py']\n"),
        ("tests/test_calc.py", TEST_BODY),
    ];
    assert_withheld("ignore-file", &ignored, "pytest.collection(collect_ignore)")?;
    let other = [
        ("tests/conftest.py", "collect_ignore = ['test_other.py']\n"),
        ("tests/test_calc.py", TEST_BODY),
    ];
    assert_credited("ignore-other", &other)?;
    let directory = [
        ("tests/conftest.py", "collect_ignore = ['unit']\n"),
        ("tests/unit/test_calc.py", TEST_BODY),
    ];
    let got = controls_of("ignore-dir", &directory, "tests/unit/test_calc.py")?;
    assert_eq!(got, ["pytest.collection(collect_ignore)"]);
    Ok(())
}

#[test]
fn conftest_collect_ignore_glob_and_mutations_are_read() -> Result<(), String> {
    for (label, conftest) in [
        ("glob", "collect_ignore_glob = ['test_c*.py']\n"),
        (
            "append",
            "collect_ignore = []\ncollect_ignore.append('test_calc.py')\n",
        ),
        (
            "augment",
            "collect_ignore = ['a.py']\ncollect_ignore += ['test_calc.py']\n",
        ),
        (
            "extend",
            "collect_ignore = []\ncollect_ignore.extend(['test_calc.py'])\n",
        ),
    ] {
        assert_withheld(
            label,
            &[
                ("tests/conftest.py", conftest),
                ("tests/test_calc.py", TEST_BODY),
            ],
            "pytest.collection(collect_ignore)",
        )?;
    }
    assert_credited(
        "glob-miss",
        &[
            (
                "tests/conftest.py",
                "collect_ignore_glob = ['legacy_*.py']\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )
}

#[test]
fn conftest_ignore_outside_the_test_directory_does_not_apply() -> Result<(), String> {
    assert_credited(
        "sibling-conftest",
        &[
            ("other/conftest.py", "collect_ignore = ['test_calc.py']\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )
}

/// The version marker hook of boltons' `tests/conftest.py`.
const VERSION_MARKER_HOOK: &str = "import re\nimport sys\n\n_VERSION_MARKER = re.compile(r'_py(?P<major_version>\\d)(?P<minor_version>\\d)?')\n\n\ndef pytest_ignore_collect(collection_path, config):\n    \"\"\"Ignore tests for another version.\"\"\"\n    filename = collection_path.name\n    modulename = filename.split('.', 1)[0]\n\n    match = _VERSION_MARKER.search(modulename)\n    if not match:\n        return False\n\n    major_version = match.group('major_version')\n    return sys.version_info[0] != int(major_version)\n";

#[test]
fn an_ignore_hook_leaves_files_it_does_not_name() -> Result<(), String> {
    let hook = |body: &str| format!("def pytest_ignore_collect(collection_path, config):\n{body}");
    let suffix = hook("    return str(collection_path).endswith('_py99.py')\n");
    let guarded = hook("    if collection_path.name in SKIPPED:\n        return True\n");
    let guarded = format!("SKIPPED = ('test_old.py', 'legacy')\n\n\n{guarded}");
    let option = hook(
        "    if not config.getoption('--slow') and 'slow' in collection_path.name:\n        return True\n    return None\n",
    );
    let legacy = "def pytest_ignore_collect(path):\n    return path.basename.startswith('bench_') or path.ext == '.txt'\n";
    for (label, conftest, skipped) in [
        ("marker", VERSION_MARKER_HOOK, "tests/test_calc_py2.py"),
        ("suffix", suffix.as_str(), "tests/test_calc_py99.py"),
        ("names", guarded.as_str(), "tests/test_old.py"),
        (
            "names-directory",
            guarded.as_str(),
            "tests/legacy/test_calc.py",
        ),
        ("option", option.as_str(), "tests/test_slow_calc.py"),
        ("legacy", legacy, "tests/bench_x/test_calc.py"),
    ] {
        assert_credited(
            label,
            &[
                ("tests/conftest.py", conftest),
                ("tests/test_calc.py", TEST_BODY),
            ],
        )?;
        let got = controls_of(
            label,
            &[("tests/conftest.py", conftest), (skipped, TEST_BODY)],
            skipped,
        )?;
        assert_eq!(
            got,
            ["pytest.collection(pytest_ignore_collect hook)"],
            "{label}: {skipped}"
        );
    }
    Ok(())
}

#[test]
fn an_ignore_hook_that_is_not_read_withholds_credit() -> Result<(), String> {
    let hook = |body: &str| format!("def pytest_ignore_collect(collection_path, config):\n{body}");
    let suffix = "    return str(collection_path).endswith(OLD)\n";
    for (label, conftest) in [
        ("always", hook("    return True\n")),
        (
            "conditional",
            "if SLOW:\n    def pytest_ignore_collect(collection_path):\n        return True\n"
                .to_string(),
        ),
        ("option", hook("    return config.getoption('--fast')\n")),
        // Lists are not compared item by item: this one skips the file.
        (
            "two lists",
            hook("    return collection_path.name.split('_') == ['test', 'calc.py']\n"),
        ),
        (
            "negated",
            hook("    return collection_path.name != 'x.py'\n"),
        ),
        (
            "platform",
            hook("    import sys\n    return sys.platform.startswith('win')\n"),
        ),
        ("helper", hook("    return skipped(collection_path.name)\n")),
        (
            "whole-path",
            hook("    return 'old' in str(collection_path)\n"),
        ),
        (
            "directory-suffix",
            hook("    return str(collection_path).endswith('tests/x.py')\n"),
        ),
        (
            "contents",
            hook("    return 'x' in collection_path.read_text()\n"),
        ),
        (
            "any-of",
            hook("    return any(collection_path.match(name) for name in ('test_calc*', 'x'))\n"),
        ),
        ("unknown-name", hook(suffix)),
        (
            "rebound",
            format!("OLD = '_x.py'\nOLD = '.py'\n\n\n{}", hook(suffix)),
        ),
        (
            "imported-over",
            format!("OLD = '_x.py'\nfrom names import OLD\n\n\n{}", hook(suffix)),
        ),
        (
            "loop-target",
            format!(
                "OLD = '_x.py'\nfor OLD in ('.py',):\n    pass\n\n\n{}",
                hook(suffix)
            ),
        ),
        (
            "namespace-write",
            format!(
                "OLD = '_x.py'\nglobals()['OL' + 'D'] = '.py'\n\n\n{}",
                hook(suffix)
            ),
        ),
        (
            "other-re",
            format!(
                "import regex as re\nOLD = re.compile('_x')\n\n\n{}",
                hook("    return bool(OLD.search(collection_path.name))\n")
            ),
        ),
        (
            "extended",
            format!(
                "OLD = ['x.py']\nOLD.append('test_calc.py')\n\n\n{}",
                hook("    return collection_path.name in OLD\n")
            ),
        ),
        (
            "parameter",
            format!(
                "OLD = '_x.py'\n\n\ndef pytest_ignore_collect(collection_path, OLD='.py'):\n{suffix}"
            ),
        ),
        (
            "global",
            format!(
                "OLD = '_x.py'\n\n\ndef pytest_configure(config):\n    global OLD\n    OLD = '.py'\n\n\n{}",
                hook(suffix)
            ),
        ),
        (
            "own-str",
            format!(
                "OLD = '_x.py'\n\n\ndef str(path):\n    return OLD\n\n\n{}",
                hook(suffix)
            ),
        ),
        (
            "optional-literal",
            format!(
                "import re\nOLD = re.compile('_?x')\n\n\n{}",
                hook("    return bool(OLD.search(collection_path.name))\n")
            ),
        ),
        (
            "alternative",
            format!(
                "import re\nOLD = re.compile('_x|calc')\n\n\n{}",
                hook("    return bool(OLD.search(collection_path.name))\n")
            ),
        ),
    ] {
        assert_withheld(
            label,
            &[
                ("tests/conftest.py", conftest.as_str()),
                ("tests/test_calc.py", TEST_BODY),
            ],
            "pytest.collection(pytest_ignore_collect hook)",
        )?;
    }
    Ok(())
}

#[test]
fn unevaluable_conftest_collection_forms_withhold_credit() -> Result<(), String> {
    for (label, conftest) in [
        ("computed", "collect_ignore = [name for name in NAMES]\n"),
        (
            "conditional-computed",
            "if SLOW:\n    collect_ignore = [name for name in NAMES]\n",
        ),
        (
            "conditional-decorated-hook",
            "import sys\nimport pytest\n\nif sys.platform == 'linux':\n    @pytest.hookimpl(specname='pytest_ignore_collect')\n    def platform_skip(collection_path, config):\n        return True\n",
        ),
        (
            "decorated-hook",
            "import pytest\n\n\n@pytest.hookimpl(specname='pytest_ignore_collect')\ndef platform_skip(collection_path, config):\n    return True\n",
        ),
        (
            "hook-beside-named-plugin",
            "pytest_plugins = ['plug']\n\n\ndef pytest_ignore_collect(collection_path):\n    return False\n",
        ),
        ("name-in-guard", "if collect_ignore:\n    pass\n"),
        (
            "branch-remove",
            "collect_ignore = ['x.py']\nif SLOW:\n    collect_ignore.remove('x.py')\n",
        ),
        ("branch-del", "if SLOW:\n    del collect_ignore[:]\n"),
        (
            "nested-computed",
            "if SLOW:\n    if FAST:\n        collect_ignore = [name for name in NAMES]\n",
        ),
        ("class-set", "collect_ignore_glob = ['[a-z]*.py']\n"),
        ("parent", "collect_ignore = ['../x.py']\n"),
        (
            "hook-assigned",
            "from hooks import skip\n\npytest_ignore_collect = skip\n",
        ),
        ("unparsable", "collect_ignore = [\n"),
    ] {
        assert_withheld(
            label,
            &[
                ("tests/conftest.py", conftest),
                ("tests/test_calc.py", TEST_BODY),
            ],
            "pytest.collection(unevaluated conftest)",
        )?;
    }
    Ok(())
}

/// The docopt-ng conftest shape (#20293): a custom collector for a non-Python
/// test file type.
const COLLECT_FILE_HOOK: &str = "import pytest\n\n\ndef pytest_collect_file(file_path, parent):\n    if file_path.suffix == '.docopt':\n        return CaseFile.from_parent(path=file_path, parent=parent)\n\n\nclass CaseFile(pytest.File):\n    def collect(self):\n        return []\n";

/// A plain `pytest_collect_file` only adds collectors: pytest still collects
/// the test module, so the test keeps its credit (#20293).
#[test]
fn plain_collect_file_hook_keeps_credit() -> Result<(), String> {
    for (label, conftest) in [
        ("plain", COLLECT_FILE_HOOK.to_string()),
        (
            "guarded",
            "import sys\n\nif sys.version_info >= (3, 9):\n    def pytest_collect_file(file_path, parent):\n        return None\n".to_string(),
        ),
        (
            "beside-a-literal-ignore-of-another-file",
            format!("collect_ignore = ['test_other.py']\n{COLLECT_FILE_HOOK}"),
        ),
    ] {
        assert_credited(
            label,
            &[
                ("tests/conftest.py", conftest.as_str()),
                ("tests/test_calc.py", TEST_BODY),
            ],
        )?;
    }
    Ok(())
}

/// Every other form of the hook can change what pytest collects, or is not
/// read, and still withholds credit: a wrapper sees and may replace the
/// combined result, and a body may touch another collection switch.
#[test]
fn other_collect_file_hook_forms_withhold_credit() -> Result<(), String> {
    for (label, conftest) in [
        (
            "wrapper",
            "import pytest\n\n\n@pytest.hookimpl(wrapper=True)\ndef pytest_collect_file(file_path, parent):\n    result = yield\n    return None\n",
        ),
        (
            "old-style-wrapper",
            "import pytest\n\n\n@pytest.hookimpl(hookwrapper=True)\ndef pytest_collect_file(file_path, parent):\n    outcome = yield\n    outcome.force_result(None)\n",
        ),
        (
            "specname",
            "import pytest\n\n\n@pytest.hookimpl(specname='pytest_collect_file')\ndef extra(file_path, parent):\n    return None\n",
        ),
        ("assigned", "pytest_collect_file = make_hook()\n"),
        (
            "body-names-another-switch",
            "collect_ignore = []\n\n\ndef pytest_collect_file(file_path, parent):\n    collect_ignore.append(file_path.name)\n",
        ),
        (
            "body-registers-another-hook",
            "def pytest_collect_file(file_path, parent):\n    parent.config.pluginmanager.register(Plugin(), 'pytest_collect_file')\n",
        ),
        (
            "class-held",
            "class Plugin:\n    def pytest_collect_file(self, file_path, parent):\n        return None\n",
        ),
        (
            "async",
            "async def pytest_collect_file(file_path, parent):\n    return None\n",
        ),
        ("name-in-guard", "if pytest_collect_file:\n    pass\n"),
    ] {
        assert_withheld(
            label,
            &[
                ("tests/conftest.py", conftest),
                ("tests/test_calc.py", TEST_BODY),
            ],
            "pytest.collection(unevaluated conftest)",
        )?;
    }
    Ok(())
}

const GUARDED_IGNORE: &str = "import sys\n\ncollect_ignore = []\nif sys.version_info < (3, 14):\n    collect_ignore.extend([\"test_other.py\"])\nelse:\n    collect_ignore_glob = [\"legacy_*.py\"]\n";

/// A guarded `collect_ignore` withholds only the paths either branch could
/// ignore (#15631): a test elsewhere in the directory keeps credit.
#[test]
fn guarded_collect_ignore_withholds_only_the_paths_it_could_ignore() -> Result<(), String> {
    let files = [
        ("tests/conftest.py", GUARDED_IGNORE),
        ("tests/test_calc.py", TEST_BODY),
        ("tests/test_other.py", TEST_BODY),
        ("tests/legacy_calc.py", TEST_BODY),
    ];
    assert_credited("guarded-other-file", &files)?;
    for ignored in ["tests/test_other.py", "tests/legacy_calc.py"] {
        let got = controls_of("guarded-ignored", &files, ignored)?;
        if !got
            .iter()
            .any(|name| name == "pytest.collection(collect_ignore)")
        {
            return Err(format!("{ignored}: expected collect_ignore, got {got:?}"));
        }
    }
    Ok(())
}

/// Every branch of an `elif` chain adds to the union, and a branch that
/// resets the list does not drop entries another path keeps; a later
/// top-level assignment runs on every path and replaces them (#15631).
#[test]
fn guarded_collect_ignore_keeps_the_union_across_branches() -> Result<(), String> {
    let chain = "collect_ignore = ['test_other.py']\nif SLOW:\n    collect_ignore.append('test_a.py')\nelif NIGHTLY:\n    collect_ignore.append('test_b.py')\nelse:\n    collect_ignore = []\n";
    let files = [
        ("tests/conftest.py", chain),
        ("tests/test_calc.py", TEST_BODY),
        ("tests/test_other.py", TEST_BODY),
        ("tests/test_a.py", TEST_BODY),
        ("tests/test_b.py", TEST_BODY),
    ];
    assert_credited("chain-other-file", &files)?;
    for ignored in ["tests/test_other.py", "tests/test_a.py", "tests/test_b.py"] {
        let got = controls_of("chain-ignored", &files, ignored)?;
        if !got.iter().any(|name| name == COLLECT_IGNORE) {
            return Err(format!("{ignored}: expected collect_ignore, got {got:?}"));
        }
    }
    let replaced = "if SLOW:\n    collect_ignore = ['test_other.py']\ncollect_ignore = []\n";
    let files = [
        ("tests/conftest.py", replaced),
        ("tests/test_other.py", TEST_BODY),
    ];
    let got = controls_of("top-level-replace", &files, "tests/test_other.py")?;
    if !got.is_empty() {
        return Err(format!(
            "top-level-replace: expected no control, got {got:?}"
        ));
    }
    Ok(())
}

#[test]
fn conftest_without_collection_names_keeps_credit() -> Result<(), String> {
    assert_credited(
        "plain-conftest",
        &[
            (
                "tests/conftest.py",
                "import pytest\n\n\n@pytest.fixture\ndef rate():\n    return 2\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )
}

#[test]
fn python_files_option_withholds_credit_for_unmatched_file_names() -> Result<(), String> {
    assert_withheld(
        "python-files-ini",
        &[
            ("pytest.ini", "[pytest]\npython_files = check_*.py\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(python_files)",
    )?;
    assert_credited(
        "python-files-match",
        &[
            (
                "pytest.ini",
                "[pytest]\npython_files = check_*.py test_*.py\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )?;
    assert_withheld(
        "python-files-pyproject",
        &[
            (
                "pyproject.toml",
                "[tool.pytest.ini_options]\npython_files = [\"check_*.py\"]\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(python_files)",
    )?;
    assert_withheld(
        "python-files-setup-cfg",
        &[
            (
                "setup.cfg",
                "[tool:pytest]\npython_files =\n    check_*.py\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(python_files)",
    )?;
    assert_withheld(
        "python-files-tox",
        &[
            (
                "tox.ini",
                "[tox]\nenvlist = py\n\n[pytest]\npython_files = check_*.py\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(python_files)",
    )
}

/// `[tool.pytest.ini_options]` alone is one section: a module it names is
/// collected, as it is with the same option in `pytest.ini` (#22812).
#[test]
fn a_module_named_by_pyproject_python_files_keeps_credit() -> Result<(), String> {
    let named = "tests/calc_tests.py";
    let option = "python_files = [\"tests.py\", \"*_tests.py\"]\n";
    let controls = |label: &str, config: &str| {
        controls_of(
            label,
            &[("pyproject.toml", config), (named, TEST_BODY)],
            named,
        )
    };
    let one = format!("[tool.black]\nline-length = 88\n\n[tool.pytest.ini_options]\n{option}");
    assert!(controls("pyproject-names", &one)?.is_empty());
    let native = format!("[tool.pytest]\n{option}");
    assert!(controls("pyproject-native", &native)?.is_empty());

    // A second section with options of its own leaves the default names, and
    // so does a section that does not set the option.
    let both = format!("[tool.pytest]\nminversion = \"9\"\n\n{one}");
    for (label, config) in [
        ("pyproject-both", both.as_str()),
        (
            "pyproject-unset",
            "[tool.pytest.ini_options]\nminversion = \"8\"\n",
        ),
        ("pyproject-none", "[tool.black]\nline-length = 88\n"),
    ] {
        assert_eq!(
            controls(label, config)?,
            ["pytest.collection(module name)"],
            "{label}"
        );
    }
    let other = one.replace("*_tests.py", "check_*.py");
    assert_eq!(
        controls("pyproject-other", &other)?,
        ["pytest.collection(python_files)"]
    );
    Ok(())
}

#[test]
fn testpaths_and_ignore_options_withhold_credit() -> Result<(), String> {
    assert_withheld(
        "testpaths",
        &[
            ("pytest.ini", "[pytest]\ntestpaths = other\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(testpaths)",
    )?;
    assert_credited(
        "testpaths-match",
        &[
            ("pytest.ini", "[pytest]\ntestpaths = other tests\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )?;
    assert_withheld(
        "ignore",
        &[
            ("pytest.ini", "[pytest]\naddopts = -q --ignore=tests\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(--ignore)",
    )?;
    assert_withheld(
        "ignore-separate",
        &[
            (
                "pytest.ini",
                "[pytest]\naddopts = --ignore tests/test_calc.py\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(--ignore)",
    )?;
    assert_withheld(
        "ignore-glob",
        &[
            (
                "pytest.ini",
                "[pytest]\naddopts = --ignore-glob=*/test_c*.py\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(--ignore)",
    )?;
    assert_withheld(
        "norecursedirs",
        &[
            ("pytest.ini", "[pytest]\nnorecursedirs = tests\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(norecursedirs)",
    )?;
    for (label, addopts) in [
        ("junitxml", "--junitxml reports/junit.xml"),
        ("html", "--html x.html"),
        ("log-file", "--log-file logs/a.log"),
        ("basetemp", "--basetemp .tmp/x"),
    ] {
        assert_credited(
            label,
            &[
                ("pytest.ini", &format!("[pytest]\naddopts = {addopts}\n")),
                ("tests/test_calc.py", TEST_BODY),
            ],
        )?;
    }
    assert_credited(
        "benign-options",
        &[
            (
                "pytest.ini",
                "[pytest]\naddopts = -ra -q --strict-markers -W error::UserWarning\nminversion = 7\ntestpaths = tests\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )
}

/// Every row but the made-up options was run with pytest: the credited rows run the test, the
/// withheld rows leave it out or stop with a usage error (#20399).
#[test]
fn a_path_in_addopts_is_a_collection_root() -> Result<(), String> {
    let files = |addopts: &str| {
        [
            ("pytest.ini", format!("[pytest]\naddopts = {addopts}\n")),
            ("tests/test_calc.py", TEST_BODY.to_string()),
            (
                "other/test_other.py",
                "def test_o():\n    pass\n".to_string(),
            ),
        ]
    };
    for addopts in [
        "tests/",
        "tests",
        "./tests",
        ".",
        "tests/test_calc.py",
        "other tests",
        "--strict-markers --maxfail 1 tests/",
        "--maxfail=1 --no-header tests",
        "-ra -q -m \"not slow\" tests",
        "-xvs tests/",
        "--cov other tests",
        "--cov other",
        "--tb short",
        "--pdb --setup-show tests",
        // A selection that names another file only.
        "-k \"not smoke/test_smoke.py\"",
        "-k \"not test_smoke.py\" tests",
        "-m \"not a/b\"",
        "-k test_price",
        "-q \"\"",
        // The value of an option this pass does not know.
        "--plugin-option value",
    ] {
        let files = files(addopts);
        let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (*n, t.as_str())).collect();
        assert_credited(&addopts.replace('/', "-"), &files)?;
    }
    for (addopts, control) in [
        ("other", "pytest.collection(addopts path)"),
        ("-q other/", "pytest.collection(addopts path)"),
        ("--maxfail 1 other", "pytest.collection(addopts path)"),
        ("--pdb other", "pytest.collection(addopts path)"),
        ("--noconftest other", "pytest.collection(addopts path)"),
        ("other/test_other.py", "pytest.collection(addopts path)"),
        // No test runs, or the word is a package name.
        (
            "--collect-only tests",
            "pytest.collection(unevaluated config)",
        ),
        ("--setup-only", "pytest.collection(unevaluated config)"),
        ("--pyargs tests", "pytest.collection(unevaluated config)"),
        ("tests missing", "pytest.collection(unevaluated config)"),
        (
            "tests/test_calc.py::test_other",
            "pytest.collection(unevaluated config)",
        ),
        // Which option owns the path is not known.
        (
            "--plugin-option tests/",
            "pytest.collection(unevaluated config)",
        ),
        ("-Z tests/", "pytest.collection(unevaluated config)"),
        ("--reuse-db other", "pytest.collection(unevaluated config)"),
        // A selection that drops the test.
        ("-k test_ok", "pytest.collection(-k)"),
        (
            "-k \"smoke/test_smoke.py or test_x\"",
            "pytest.collection(-k)",
        ),
        ("-k smoke/test_smoke.py", "pytest.collection(-k)"),
        ("-ksmoke/test_smoke.py", "pytest.collection(-k)"),
        ("-qk smoke/x tests", "pytest.collection(-k)"),
        ("-m a/b", "pytest.collection(-m)"),
        ("-k \"not calc.py\"", "pytest.collection(-k)"),
        ("-k \"not a/b and test_x\"", "pytest.collection(-k)"),
    ] {
        let files = files(addopts);
        let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (*n, t.as_str())).collect();
        assert_withheld(&addopts.replace('/', "-"), &files, control)?;
    }
    // A path in `addopts` replaces `testpaths`, whichever way they differ.
    assert_credited(
        "over-testpaths",
        &[
            (
                "pytest.ini",
                "[pytest]\ntestpaths = other\naddopts = tests\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )?;
    assert_withheld(
        "under-testpaths",
        &[
            (
                "pytest.ini",
                "[pytest]\ntestpaths = tests\naddopts = other\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
            ("other/test_other.py", "def test_o():\n    pass\n"),
        ],
        "pytest.collection(addopts path)",
    )
}

#[test]
fn norecursedirs_trailing_slash_names_the_directory() -> Result<(), String> {
    let ini = "[pytest]\nnorecursedirs = .git build .env/ env/ .pyenv/ .tmp/ .eggs/ venv/\n";
    // The python-semver spelling no longer disables the whole configuration.
    assert_credited(
        "semver-spelling",
        &[("pytest.ini", ini), ("tests/test_calc.py", TEST_BODY)],
    )?;
    // Conservative reading, not a claim about pytest: `env/` is read as the
    // basename pattern `env`, so a test under `env/` is withheld.
    let got = controls_of(
        "env-slash",
        &[
            ("pytest.ini", "[pytest]\nnorecursedirs = env/\n"),
            ("env/test_calc.py", TEST_BODY),
        ],
        "env/test_calc.py",
    )?;
    if got != ["pytest.collection(norecursedirs)"] {
        return Err(format!("env/ should exclude env/test_calc.py: {got:?}"));
    }
    // A different directory is not excluded.
    assert_credited(
        "other-dir",
        &[
            ("pytest.ini", "[pytest]\nnorecursedirs = env/\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )?;
    // Any other separator-bearing entry stays unevaluated.
    for (label, entry) in [
        ("nested", "a/b/"),
        ("slash-only", "/"),
        ("double", "env//"),
        ("leading", "/env/"),
        ("glob-star", "tests/*_cases"),
        ("glob-question", "tests/mypy_test_case?"),
        ("glob-class", "tests/[a]"),
        ("dot-segment", "tests/./mypy_test_cases"),
        ("parent-segment", "tests/../mypy_test_cases"),
    ] {
        assert_withheld(
            label,
            &[
                (
                    "pytest.ini",
                    &format!("[pytest]\nnorecursedirs = {entry}\n"),
                ),
                ("tests/test_calc.py", TEST_BODY),
            ],
            "pytest.collection(unevaluated config)",
        )?;
    }
    Ok(())
}

#[test]
fn norecursedirs_plain_interior_slash_path_is_evaluated() -> Result<(), String> {
    let ini = "[pytest]\nnorecursedirs = .git docs tests/mypy_test_cases\n";
    // Tests outside the named directory keep their credit.
    assert_credited(
        "outside",
        &[("pytest.ini", ini), ("tests/test_calc.py", TEST_BODY)],
    )?;
    // A sibling whose name merely starts like the entry is not excluded.
    let sibling = "tests/mypy_test_cases_extra/test_calc.py";
    let got = controls_of(
        "sibling-prefix",
        &[("pytest.ini", ini), (sibling, TEST_BODY)],
        sibling,
    )?;
    if !got.is_empty() {
        return Err(format!("{sibling} should keep credit: {got:?}"));
    }
    // Tests inside it, at any depth, are excluded by norecursedirs.
    for file in [
        "tests/mypy_test_cases/test_calc.py",
        "tests/mypy_test_cases/deep/test_calc.py",
        // pytest's `*/tests/mypy_test_cases` also matches below a prefix.
        "pkg/tests/mypy_test_cases/test_calc.py",
    ] {
        let got = controls_of("inside", &[("pytest.ini", ini), (file, TEST_BODY)], file)?;
        if got != ["pytest.collection(norecursedirs)"] {
            return Err(format!("{file} should be excluded: {got:?}"));
        }
    }
    // A config below the entry's first segment: pytest's `*/tests/mypy_test_cases`
    // still matches the absolute path, so the config-relative tail
    // `mypy_test_cases` is excluded too.
    let nested = "tests/mypy_test_cases/test_calc.py";
    let got = controls_of(
        "config-below-entry",
        &[
            (
                "tests/pytest.ini",
                "[pytest]\nnorecursedirs = tests/mypy_test_cases\n",
            ),
            (nested, TEST_BODY),
        ],
        nested,
    )?;
    if got != ["pytest.collection(norecursedirs)"] {
        return Err(format!(
            "{nested} under tests/pytest.ini should be excluded: {got:?}"
        ));
    }
    // The pyproject spelling from marshmallow.
    assert_credited(
        "pyproject",
        &[
            (
                "pyproject.toml",
                "[tool.pytest.ini_options]\nnorecursedirs = [\"tests/mypy_test_cases\"]\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )
}

#[test]
fn environment_default_rejects_an_explicitly_configured_pytest_plugin() -> Result<(), String> {
    let root = scratch("environment-default-plugin")?;
    let path = Path::new("tests/test_calc.py");
    let test = "from calc import config\n\ndef test_cfg(monkeypatch):\n    monkeypatch.delenv('KEY', raising=False)\n    assert config() == 'before'\n";
    write(
        &root,
        "pytest.ini",
        "[pytest]\naddopts = -p custom_fixtures\n",
    )?;
    let mut tests = extract_source_facts(path, test).tests;
    let [candidate] = tests.as_mut_slice() else {
        return Err("expected one pytest test".to_owned());
    };
    candidate.constant_rebinding.builtin_monkeypatch = true;
    apply_collection_config(&mut tests, &HashMap::new(), &root);
    assert!(!tests[0].constant_rebinding.builtin_monkeypatch);
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn python_classes_and_functions_options_apply_to_pytest_tests() -> Result<(), String> {
    let class_test = "from calc import price\n\n\nclass TestP:\n    def test_p(self):\n        assert price(3) == 6\n";
    let got = controls_of(
        "python-classes",
        &[
            ("pytest.ini", "[pytest]\npython_classes = Check\n"),
            ("tests/test_calc.py", class_test),
        ],
        "tests/test_calc.py",
    )?;
    assert_eq!(got, ["pytest.collection(python_classes)"]);
    assert_withheld(
        "python-functions",
        &[
            ("pytest.ini", "[pytest]\npython_functions = check_*\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(python_functions)",
    )?;
    assert_credited(
        "python-functions-prefix",
        &[
            ("pytest.ini", "[pytest]\npython_functions = test_ check_\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )?;
    let unittest_case = "import unittest\nfrom calc import price\n\n\nclass PriceCase(unittest.TestCase):\n    def test_price(self):\n        self.assertEqual(price(3), 6)\n";
    let got = controls_of(
        "unittest-exempt",
        &[
            (
                "pytest.ini",
                "[pytest]\npython_classes = Check\npython_functions = check\n",
            ),
            ("tests/test_calc.py", unittest_case),
        ],
        "tests/test_calc.py",
    )?;
    assert!(got.is_empty(), "unittest classes ignore python_*: {got:?}");
    Ok(())
}

#[test]
fn unevaluable_pytest_configuration_withholds_credit() -> Result<(), String> {
    for (label, file, text) in [
        (
            "char-class",
            "pytest.ini",
            "[pytest]\npython_files = [tc]est_*.py\n",
        ),
        ("empty", "pytest.ini", "[pytest]\npython_files =\n"),
        ("quote", "pytest.ini", "[pytest]\ntestpaths = \"tests\n"),
        (
            "override",
            "pytest.ini",
            "[pytest]\naddopts = -o python_files=x\n",
        ),
        (
            "rootdir",
            "pytest.ini",
            "[pytest]\naddopts = --rootdir=sub\n",
        ),
        (
            "positional",
            "pytest.ini",
            "[pytest]\naddopts = tests/unit\n",
        ),
        ("bad-header", "pytest.ini", "[pytest\npython_files = x\n"),
        ("bad-toml", "pyproject.toml", "[tool.pytest.ini_options\n"),
        (
            "toml-type",
            "pyproject.toml",
            "[tool.pytest.ini_options]\ntestpaths = 3\n",
        ),
    ] {
        assert_withheld(
            label,
            &[(file, text), ("tests/test_calc.py", TEST_BODY)],
            "pytest.collection(unevaluated config)",
        )?;
    }
    Ok(())
}

/// An indented `[` line belongs to the value above it, in every section, and
/// a header may carry a comment. The first text is a usual bumpversion entry.
#[test]
fn an_indented_bracket_line_is_no_section_header() -> Result<(), String> {
    let changelog = "[bumpversion:file:CHANGELOG.md]\nreplace = Unreleased\n\t---\n\t[{new_version}] - {now:%%Y-%%m-%%d}\n";
    let excluding = "python_files = check_*.py\n";
    for (label, text) in [
        ("changelog", changelog.to_string()),
        (
            "commented-header",
            "[flake8] ; style\nmax-line-length = 89\n".to_string(),
        ),
        (
            "quoted-header",
            format!("[metadata]\ndescription = see\n  [tool:pytest]\n  {excluding}"),
        ),
    ] {
        assert_credited(
            label,
            &[("setup.cfg", &text), ("tests/test_calc.py", TEST_BODY)],
        )?;
    }
    for (label, text) in [
        (
            "after-changelog",
            format!("{changelog}\n[tool:pytest]\n{excluding}"),
        ),
        ("commented", format!("[tool:pytest]  # tests\n{excluding}")),
    ] {
        assert_withheld(
            label,
            &[("setup.cfg", &text), ("tests/test_calc.py", TEST_BODY)],
            "pytest.collection(python_files)",
        )?;
    }
    Ok(())
}

#[test]
fn irrelevant_configuration_keeps_credit() -> Result<(), String> {
    assert_credited(
        "no-pytest-section",
        &[
            ("tox.ini", "[tox]\nenvlist = py\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )?;
    assert_credited(
        "pyproject-other-tool",
        &[
            ("pyproject.toml", "[tool.black]\nline-length = 88\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )?;
    assert_credited("no-config", &[("tests/test_calc.py", TEST_BODY)])
}

#[test]
fn nested_package_configuration_applies_below_its_directory() -> Result<(), String> {
    let files = [
        ("pkg/pytest.ini", "[pytest]\npython_files = check_*.py\n"),
        ("pkg/tests/test_calc.py", TEST_BODY),
    ];
    let got = controls_of("nested", &files, "pkg/tests/test_calc.py")?;
    assert_eq!(got, ["pytest.collection(python_files)"]);
    Ok(())
}

/// pytest selects one inifile per directory; a lower-precedence file must not
/// withhold credit for a test the selected file would collect (#12138).
#[test]
fn empty_pytest_ini_beats_setup_cfg_python_files() -> Result<(), String> {
    assert_credited(
        "empty-ini-over-setup-cfg",
        &[
            ("pytest.ini", ""),
            ("setup.cfg", "[tool:pytest]\npython_files = x_*.py\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )
}

#[test]
fn pyproject_without_pytest_table_defers_to_tox_ini() -> Result<(), String> {
    assert_withheld(
        "pyproject-no-table-tox-wins",
        &[
            ("pyproject.toml", "[tool.black]\nline-length = 88\n"),
            (
                "tox.ini",
                "[tox]\nenvlist = py\n\n[pytest]\npython_files = check_*.py\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(python_files)",
    )
}

#[test]
fn pyproject_with_pytest_table_beats_tox_ini() -> Result<(), String> {
    assert_credited(
        "pyproject-table-over-tox",
        &[
            (
                "pyproject.toml",
                "[tool.pytest.ini_options]\npython_files = [\"test_*.py\"]\n",
            ),
            (
                "tox.ini",
                "[tox]\nenvlist = py\n\n[pytest]\npython_files = x_*.py\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )?;
    assert_credited(
        "native-toml-table-over-tox",
        &[
            (
                "pyproject.toml",
                "[tool.pytest]\npython_files = [\"test_*.py\"]\n",
            ),
            ("tox.ini", "[pytest]\npython_files = x_*.py\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )
}

#[test]
fn unreadable_higher_precedence_inifile_fails_closed() -> Result<(), String> {
    let root = scratch("unreadable-ini")?;
    write(
        &root,
        "setup.cfg",
        "[tool:pytest]\npython_files = test_*.py\n",
    )?;
    write(&root, "tests/test_calc.py", TEST_BODY)?;
    // Larger than `MAX_CONFIG_BYTES` (1 MiB): the reader treats it as
    // unreadable without parsing, so a matching `setup.cfg` must not credit.
    let oversized = root.join("pytest.ini");
    let file = std::fs::File::create(&oversized)
        .map_err(|err| format!("create oversized pytest.ini: {err}"))?;
    file.set_len((1 << 20) + 1)
        .map_err(|err| format!("truncate oversized pytest.ini: {err}"))?;
    drop(file);
    let mut tests = extract_source_facts(Path::new("tests/test_calc.py"), TEST_BODY).tests;
    apply_collection_config(&mut tests, &HashMap::new(), &root);
    let _ = std::fs::remove_dir_all(&root);
    let got: Vec<String> = tests
        .iter()
        .filter_map(|test| activation_control(test).map(str::to_string))
        .collect();
    if got
        .iter()
        .any(|name| name == "pytest.collection(unevaluated config)")
    {
        Ok(())
    } else {
        Err(format!("unreadable pytest.ini must withhold, got {got:?}"))
    }
}

#[test]
fn setup_cfg_without_tool_pytest_section_is_not_a_match() -> Result<(), String> {
    assert_credited(
        "setup-cfg-metadata-only",
        &[
            (
                "setup.cfg",
                "[metadata]\nname = demo\npython_files = x_*.py\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )
}

#[test]
fn single_inifile_collection_rules_are_unchanged() -> Result<(), String> {
    assert_withheld(
        "solo-pytest-ini",
        &[
            ("pytest.ini", "[pytest]\npython_files = check_*.py\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(python_files)",
    )?;
    assert_withheld(
        "solo-setup-cfg",
        &[
            ("setup.cfg", "[tool:pytest]\npython_files = check_*.py\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(python_files)",
    )?;
    assert_credited(
        "solo-matching-ini",
        &[
            ("pytest.ini", "[pytest]\npython_files = test_*.py\n"),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )
}

#[test]
fn collection_item_filter_reaches_siblings_and_preserves_other_basenames() -> Result<(), String> {
    let files = [
        (
            "suite/nested/conftest.py",
            "def pytest_collection_modifyitems(config, items):\n    items[:] = [i for i in items if i.path.name != 'test_slow.py']\n",
        ),
        ("suite/other/test_slow.py", TEST_BODY),
        ("suite/other/test_fast.py", TEST_BODY),
    ];
    assert_eq!(
        controls_of("filtered-sibling", &files, files[1].0)?,
        [super::collection_item_filter::CONTROL]
    );
    assert!(controls_of("retained-sibling", &files, files[2].0)?.is_empty());
    Ok(())
}

const SLOW_FILTER: &str = "def pytest_collection_modifyitems(items):\n    items[:] = [i for i in items if 'slow' not in i.keywords]\n";
const NAME_FILTER: &str = "def pytest_collection_modifyitems(items):\n    items[:] = [i for i in items if i.path.name != 'test_calc.py']\n";

/// Markers a test module may import, under several shapes.
const MARKS: &str = "import pytest\nfrom types import SimpleNamespace\n\
    light = pytest.mark.light\nheavy = pytest.mark.slow\nfilter = heavy\n\
    BAG = SimpleNamespace(heavy=heavy)\nTABLE = {'heavy': heavy}\n\n\n\
    class Marks:\n    light = pytest.mark.light\n    heavy = pytest.mark.slow\n\n\n\
    def wrap(test):\n    return heavy(test)\n";

/// #18521 review: the filter names its keyword, so only a test the project
/// gives a sign for can be removed.
#[test]
fn collection_item_keyword_filter_withholds_only_tests_that_may_carry_it() -> Result<(), String> {
    let marked = |before: &str, decorator: &str| {
        TEST_BODY
            .replacen("def test", &format!("{decorator}def test"), 1)
            .replacen("", before, 1)
    };
    let after = |line: &str| format!("import pytest\n{TEST_BODY}\n\n{line}\n");
    for (name, body) in [
        ("mark", marked("import pytest\n", "@pytest.mark.slow\n")),
        (
            "mark-call",
            marked("import pytest\n", "@pytest.mark.slow(reason='x')\n"),
        ),
        (
            "mark-import",
            marked("from pytest import mark as m\n", "@m.slow\n"),
        ),
        (
            "mark-alias",
            marked("import pytest\nheavy = pytest.mark.slow\n", "@heavy\n"),
        ),
        (
            "mark-getattr",
            marked("import pytest\n", "@getattr(pytest.mark, 'slow')\n"),
        ),
        (
            "mark-project-module",
            marked("from tests import marks\n", "@marks.heavy\n"),
        ),
        (
            "mark-project",
            marked("from tests.marks import heavy\n", "@heavy\n"),
        ),
        (
            "mark-project-class",
            marked("from tests.marks import Marks\n", "@Marks.heavy\n"),
        ),
        (
            "mark-project-dict",
            marked("from tests.marks import TABLE\n", "@TABLE['heavy']\n"),
        ),
        (
            "mark-project-object",
            marked("from tests.marks import BAG\n", "@BAG.heavy\n"),
        ),
        (
            "mark-project-function",
            marked("from tests.marks import wrap\n", "@wrap\n"),
        ),
        (
            "mark-star",
            marked("from tests.marks import *\n", "@heavy\n"),
        ),
        (
            "mark-star-unbound",
            marked("from tests.marks import *\n", "@absent\n"),
        ),
        (
            "mark-star-builtin-name",
            marked("from tests.marks import *\n", "@filter\n"),
        ),
        (
            "pytestmark-star",
            marked("from tests.package_mark import *\n", ""),
        ),
        ("mark-called", after("pytest.mark.slow(test_price)")),
        (
            "mark-rebound",
            after("test_price = pytest.mark.slow(test_price)"),
        ),
        (
            "mark-loop",
            after("for test in [test_price]:\n    pytest.mark.slow(test)"),
        ),
        (
            "mark-stored",
            after("test_price.pytestmark = [pytest.mark.slow]"),
        ),
        (
            "row-id",
            marked(
                "import pytest\n",
                "@pytest.mark.parametrize('n', [1], ids=['slow'])\n",
            ),
        ),
        (
            "row-value",
            marked(
                "import pytest\n",
                "@pytest.mark.parametrize('n', ['slow'])\n",
            ),
        ),
        (
            "fixture-value",
            marked(
                "import pytest\n@pytest.fixture(params=['slow'])\ndef n(request):\n    return request.param\n",
                "",
            ),
        ),
        (
            "mark-row",
            marked(
                "import pytest\n",
                "@pytest.mark.parametrize('n', [1, pytest.param(2, marks=pytest.mark.slow)])\n",
            ),
        ),
        (
            "pytestmark",
            marked(
                "import pytest\npytestmark = [pytest.mark.db, pytest.mark.slow]\n",
                "",
            ),
        ),
    ] {
        let files = [
            ("tests/conftest.py", SLOW_FILTER),
            ("tests/marks.py", MARKS),
            (
                "tests/package_mark.py",
                "import pytest\npytestmark = pytest.mark.slow\n",
            ),
            ("tests/test_calc.py", body.as_str()),
        ];
        assert_withheld(name, &files, super::collection_item_filter::CONTROL)?;
    }
    for (name, body) in [
        ("unmarked", TEST_BODY.to_owned()),
        (
            "other-mark",
            marked("import pytest\n", "@pytest.mark.fast\n"),
        ),
        (
            "other-pytestmark",
            marked("import pytest\npytestmark = pytest.mark.db\n", ""),
        ),
        (
            "other-row",
            marked(
                "import pytest\n",
                "@pytest.mark.parametrize('n', [1, pytest.param(2, marks=pytest.mark.db)])\n",
            ),
        ),
        (
            "outside-decorator",
            marked(
                "from freezegun import freeze_time\n",
                "@freeze_time('2020-01-01')\n",
            ),
        ),
        (
            "project-decorator",
            marked("from tests.marks import light\n", "@light\n"),
        ),
        (
            "star-other-mark",
            marked("from tests.marks import *\n", "@light\n"),
        ),
        (
            "star-builtin-base",
            "from calc import price\nfrom tests.marks import *\n\n\nclass TestPrice(object):\n    def test_price(self):\n        assert price(3) == 6\n".to_owned(),
        ),
        (
            "star-builtin-decorator",
            "from calc import price\nfrom tests.marks import *\n\n\nclass TestPrice:\n    @staticmethod\n    def test_price():\n        assert price(3) == 6\n".to_owned(),
        ),
        (
            "star-builtin-statement",
            format!("from tests.marks import *\n\nprint('x')\n{TEST_BODY}"),
        ),
        ("other-mark-called", after("pytest.mark.fast(test_price)")),
        (
            "other-class-member",
            marked("from tests.marks import Marks\n", "@Marks.light\n"),
        ),
        (
            "other-row-id",
            marked(
                "import pytest\n",
                "@pytest.mark.parametrize('slow', [1], ids=['fast'])\n",
            ),
        ),
        (
            "marked-neighbour",
            format!("import pytest\n{TEST_BODY}\n@pytest.mark.slow\ndef other():\n    pass\n"),
        ),
    ] {
        let files = [
            ("tests/conftest.py", SLOW_FILTER),
            ("tests/marks.py", MARKS),
            ("tests/test_calc.py", body.as_str()),
        ];
        assert_credited(name, &files)?;
    }
    Ok(())
}

/// A folder of the keyword's name, and a conftest or project plugin that can
/// add the keyword, are signs too.
#[test]
fn collection_item_keyword_filter_reads_paths_and_added_markers() -> Result<(), String> {
    let slow_dir = [
        ("conftest.py", SLOW_FILTER),
        ("tests/slow/test_calc.py", TEST_BODY),
        ("tests/fast/test_calc.py", TEST_BODY),
    ];
    assert_eq!(
        controls_of("keyword-folder", &slow_dir, slow_dir[1].0)?,
        [super::collection_item_filter::CONTROL]
    );
    assert!(controls_of("other-folder", &slow_dir, slow_dir[2].0)?.is_empty());
    let added = |argument: &str| {
        format!(
            "import pytest\nskip = pytest.mark.skip(reason='x')\n\ndef pytest_itemcollected(item):\n    item.add_marker({argument})\n"
        )
    };
    for (argument, withheld) in [
        ("pytest.mark.slow", true),
        ("'slow'", true),
        ("choose(item)", true),
        ("pytest.mark.fast", false),
        ("'fast'", false),
        ("skip", false),
    ] {
        let source = added(argument);
        let files = [
            ("tests/conftest.py", SLOW_FILTER),
            ("conftest.py", source.as_str()),
            ("tests/test_calc.py", TEST_BODY),
        ];
        let plugin = [
            ("tests/conftest.py", SLOW_FILTER),
            ("conftest.py", "pytest_plugins = ['tests.plugin']\n"),
            ("tests/plugin.py", source.as_str()),
            ("tests/test_calc.py", TEST_BODY),
        ];
        if withheld {
            assert_withheld(argument, &files, super::collection_item_filter::CONTROL)?;
            assert_withheld(argument, &plugin, super::collection_item_filter::CONTROL)?;
        } else {
            assert_credited(argument, &files)?;
            assert_credited(argument, &plugin)?;
        }
    }
    Ok(())
}

/// #22134: a conftest or plugin with an open bracket, as while someone types,
/// may add the keyword. The check never ended on it.
#[test]
fn a_module_with_an_open_bracket_may_add_the_keyword() -> Result<(), String> {
    let mark = "import pytest\n\ndef mark(item):\n    item.add_marker(pytest.mark.fast";
    let named = "pytest_plugins = ['tests.plugin']\n";
    let (open, closed) = (format!("{mark}\n"), format!("{mark})\n"));
    let (open_names, no_marks) = (named.replace(']', ""), "X = 1\n");
    for (name, conftest, plugin, withheld) in [
        ("open-conftest", open.as_str(), no_marks, true),
        ("closed-conftest", closed.as_str(), no_marks, false),
        ("open-plugin", named, open.as_str(), true),
        ("closed-plugin", named, closed.as_str(), false),
        ("open-plugin-list", open_names.as_str(), no_marks, true),
        ("closed-plugin-list", named, no_marks, false),
    ] {
        let files = [
            ("tests/conftest.py", SLOW_FILTER),
            ("conftest.py", conftest),
            ("tests/plugin.py", plugin),
            ("tests/test_calc.py", TEST_BODY),
        ];
        if withheld {
            assert_withheld(name, &files, super::collection_item_filter::CONTROL)?;
        } else {
            assert_credited(name, &files)?;
        }
    }
    Ok(())
}

/// #18521 review: a mark on the class, a base class or the class body reaches
/// its methods, and no others.
#[test]
fn collection_item_keyword_filter_reads_class_marks() -> Result<(), String> {
    let source = "import pytest\nimport unittest\n\n@pytest.mark.slow\nclass TestMarked:\n    def test_a(self):\n        assert add(1, 2) == 3\n\nclass TestInherits(TestMarked):\n    def test_b(self):\n        assert add(1, 2) == 3\n\nclass TestBody:\n    pytestmark = pytest.mark.slow\n    def test_c(self):\n        assert add(1, 2) == 3\n\nclass TestPlain(unittest.TestCase):\n    def test_d(self):\n        self.assertEqual(add(1, 2), 3)\n";
    let carriers = |keyword: &str| -> Result<Vec<bool>, String> {
        let root = scratch("class-marks")?;
        write(&root, "tests/test_calc.py", source)?;
        let read = super::collection_item_keywords::Carriers::read(
            &root,
            Path::new("tests/test_calc.py"),
            keyword,
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok([
            "TestMarked.test_a",
            "TestInherits.test_b",
            "TestBody.test_c",
            "TestPlain.test_d",
        ]
        .iter()
        .map(|name| read.contains(name))
        .collect())
    };
    assert_eq!(carriers("slow")?, [true, true, true, false]);
    assert_eq!(carriers("TestPlain")?, [false, false, false, true]);
    assert_eq!(carriers("fast")?, [false; 4]);
    Ok(())
}

/// #18521 review: a session loads only the conftests its configuration lets
/// it reach.
#[test]
fn collection_item_filter_stays_in_its_own_session() -> Result<(), String> {
    let testpaths = "[pytest]\ntestpaths = tests\n";
    for (name, config, conftest) in [
        ("outside-testpaths", testpaths, "examples/conftest.py"),
        (
            "not-recursed",
            "[pytest]\nnorecursedirs = vendor\n",
            "vendor/conftest.py",
        ),
        ("other-project", "[pytest]\n", "svc/tests/conftest.py"),
    ] {
        let files = [
            ("pytest.ini", config),
            ("svc/pytest.ini", "[pytest]\n"),
            (conftest, NAME_FILTER),
            ("tests/test_calc.py", TEST_BODY),
        ];
        assert_credited(name, &files)?;
    }
    for (name, config, conftest) in [
        ("inside-testpaths", testpaths, "tests/unit/conftest.py"),
        (
            "above-testpaths",
            "[pytest]\ntestpaths = tests/unit tests\n",
            "tests/conftest.py",
        ),
        ("whole-root", "[pytest]\n", "examples/conftest.py"),
        ("no-config", "[other]\n", "examples/conftest.py"),
    ] {
        let files = [
            ("pytest.ini", config),
            (conftest, NAME_FILTER),
            ("tests/test_calc.py", TEST_BODY),
        ];
        assert_withheld(name, &files, super::collection_item_filter::CONTROL)?;
    }
    Ok(())
}

#[test]
fn collection_item_reorders_notifications_and_rebound_hooks_keep_credit() -> Result<(), String> {
    let hook = "def pytest_collection_modifyitems(items):\n    items[:] = [i for i in items if 'slow' not in i.keywords]\n";
    for (name, source) in [
        ("reverse", "def pytest_collection_modifyitems(items):\n    items.reverse()\n".to_owned()),
        ("sort", "def pytest_collection_modifyitems(items):\n    items[:] = sorted(items, key=lambda i: i.name)\n".to_owned()),
        ("notification", "def pytest_collection_modifyitems(config, items):\n    config.hook.pytest_deselected(items=items)\n".to_owned()),
        ("later-function", format!("{hook}\ndef pytest_collection_modifyitems(items):\n    items.reverse()\n")),
        ("later-assignment", format!("{hook}\ndef reverse(items):\n    items.reverse()\npytest_collection_modifyitems = reverse\n")),
        ("other-function", hook.replace("pytest_collection_modifyitems", "helper")),
        ("rebound-items", hook.replace("    items[:]", "    items = []\n    items[:]")),
        ("local-list", hook.replace("items[:] =", "items =")),
    ] {
        // Marked, so a filter read from any of these would withhold it.
        let test = format!("import pytest\npytestmark = pytest.mark.slow\n{TEST_BODY}");
        let files = [("tests/conftest.py", source.as_str()), ("tests/test_calc.py", test.as_str())];
        assert_credited(name, &files)?;
    }
    Ok(())
}

/// #17845 review: a condition-free `xfail` row runs as an ordinary case under
/// `--runxfail`, so the cases that leave it out may not be every input. A
/// project whose pytest configuration sets (or may set) that option marks the
/// table; the rows that run are read either way (#21977).
#[test]
fn runxfail_in_addopts_marks_an_xfail_table_as_open() -> Result<(), String> {
    let test_file = "tests/test_calc.py";
    let source = "import pytest\nfrom calc import price\n\n\n@pytest.mark.parametrize(\"n\", [1, pytest.param(70, marks=pytest.mark.xfail)])\ndef test_price(n):\n    assert price(n) == 2 * n\n";
    let read = |label: &str,
                config: Option<(&str, &str)>|
     -> Result<Option<PythonParametrizeCasesView>, String> {
        let root = scratch(label)?;
        write(&root, test_file, source)?;
        if let Some((path, text)) = config {
            write(&root, path, text)?;
        }
        let mut tests = extract_source_facts(Path::new(test_file), source).tests;
        apply_collection_config(&mut tests, &HashMap::new(), &root);
        let _ = std::fs::remove_dir_all(&root);
        let [test] = tests.as_slice() else {
            return Err(format!("{label}: expected one test, got {}", tests.len()));
        };
        Ok(test.parametrize.as_ref().map(|cases| {
            (
                cases
                    .cases
                    .iter()
                    .filter_map(|case| case.get("n").cloned())
                    .collect(),
                cases.may_have_more,
            )
        }))
    };
    let table = |open: bool| Some((vec!["1".to_string()], open));
    assert_eq!(read("xfail-no-config", None)?, table(false));
    assert_eq!(
        read(
            "xfail-plain-addopts",
            Some(("pytest.ini", "[pytest]\naddopts = -q\n"))
        )?,
        table(false)
    );
    for (label, path, text) in [
        (
            "xfail-runxfail-ini",
            "pytest.ini",
            "[pytest]\naddopts = -q --runxfail\n",
        ),
        (
            "xfail-runxfail-pyproject",
            "pyproject.toml",
            "[tool.pytest.ini_options]\naddopts = \"--runxfail\"\n",
        ),
        (
            "xfail-runxfail-tests-dir",
            "tests/pytest.ini",
            "[pytest]\naddopts = --runxfail\n",
        ),
        // `-o` may rewrite `addopts`: not read whole, so treated as possible.
        (
            "xfail-override",
            "pytest.ini",
            "[pytest]\naddopts = -o xfail_strict=true\n",
        ),
    ] {
        assert_eq!(read(label, Some((path, text)))?, table(true), "{label}");
    }
    Ok(())
}

/// #20843: a `SyntaxWarning` fails the run only when the configuration turns
/// warnings into errors, or is not read whole.
#[test]
fn a_configuration_that_may_fail_on_warnings_is_recorded_on_the_test() -> Result<(), String> {
    let test_file = "tests/test_calc.py";
    for (label, path, text, expected) in [
        ("warn-none", "pytest.ini", "[pytest]\naddopts = -q\n", false),
        (
            "warn-ignore",
            "pytest.ini",
            "[pytest]\nfilterwarnings =\n    ignore::DeprecationWarning\n",
            false,
        ),
        (
            "warn-ini",
            "pytest.ini",
            "[pytest]\nfilterwarnings =\n    error\n    ignore::DeprecationWarning\n",
            true,
        ),
        (
            "warn-toml",
            "pyproject.toml",
            "[tool.pytest.ini_options]\nfilterwarnings = [\"error\", \"ignore:x:UserWarning\"]\n",
            true,
        ),
        (
            "warn-addopts",
            "pytest.ini",
            "[pytest]\naddopts = -W error\n",
            true,
        ),
        (
            "warn-addopts-and-ini",
            "pytest.ini",
            "[pytest]\naddopts = -W error\nfilterwarnings =\n    ignore::DeprecationWarning\n",
            true,
        ),
        (
            "warn-override",
            "pytest.ini",
            "[pytest]\naddopts = -o filterwarnings=error\n",
            true,
        ),
    ] {
        let root = scratch(label)?;
        write(&root, test_file, TEST_BODY)?;
        write(&root, path, text)?;
        let mut tests = extract_source_facts(Path::new(test_file), TEST_BODY).tests;
        apply_collection_config(&mut tests, &HashMap::new(), &root);
        let _ = std::fs::remove_dir_all(&root);
        assert!(!tests.is_empty(), "{label}");
        assert!(
            tests.iter().all(|test| test.warning_may_fail == expected),
            "{label}"
        );
    }
    Ok(())
}

/// The finding for `return n * 3` (was `n * 2`) in `scale`, which `price`
/// calls, with the names of its related tests.
fn scale_reading(
    label: &str,
    test_files: &[(&str, &str)],
) -> Result<(ExposureClass, Vec<String>), String> {
    let source = "def price(n):\n    return scale(n)\n\n\ndef scale(n):\n    return n * 3\n";
    let mut files = vec![("calc.py", source)];
    files.extend_from_slice(test_files);
    let (owners, mut tests) = super::fixtures_tests::workspace(&files);
    let sources = files
        .iter()
        .map(|(path, text)| (PathBuf::from(path), text.to_string()))
        .collect();
    let root = scratch(label)?;
    apply_collection_config(&mut tests, &sources, &root);
    let _ = std::fs::remove_dir_all(&root);
    let finding = super::classify::classify_change_with_source(
        Path::new("calc.py"),
        6,
        "    return n * 3",
        Some("    return n * 2"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| format!("{label}: no finding"))?;
    let related = finding
        .related_tests
        .iter()
        .map(|test| test.name.clone())
        .collect();
    Ok((finding.class, related))
}

/// #20646: a file no runner collects adds neither a related test nor its
/// limit beside a collected test, and keeps both when it is alone.
#[test]
fn an_uncollected_file_says_nothing_beside_a_collected_test() -> Result<(), String> {
    let direct = "from calc import scale\n\n\ndef test_scale():\n    assert scale(3) == 6\n";
    let typing = ("tests/check_typing.py", direct);
    let through_caller = ("tests/test_calc.py", TEST_BODY);
    // Reached through its caller only, so whether the test sees it is open.
    let alone = scale_reading("collected-alone", &[through_caller])?;
    assert_eq!(
        alone,
        (ExposureClass::StaticUnknown, vec!["test_price".to_string()])
    );
    assert_eq!(
        scale_reading("beside", &[typing, through_caller])?,
        alone,
        "the uncollected file changes nothing"
    );
    assert_eq!(
        scale_reading("uncollected-alone", &[typing])?,
        (ExposureClass::StaticUnknown, vec!["test_scale".to_string()])
    );
    // Reached through the caller only, from both files.
    assert_eq!(
        scale_reading(
            "both-through-caller",
            &[
                (
                    "tests/check_calc.py",
                    &TEST_BODY.replace("test_price", "test_types")
                ),
                through_caller
            ]
        )?,
        alone
    );
    // A direct collected test is credited as before.
    let collected = ("tests/test_scale.py", direct);
    assert_eq!(
        scale_reading("direct", &[typing, collected])?.0,
        ExposureClass::Exposed
    );
    Ok(())
}

type PythonParametrizeCasesView = (Vec<String>, bool);

#[test]
fn conftest_runxfail_only_marks_affected_tables() -> Result<(), String> {
    let root = scratch("xfail-hook")?;
    let source = "import pytest\n\n@pytest.mark.parametrize('n', [1, pytest.param(70, marks=pytest.mark.xfail)])\ndef test_price(n):\n    assert n > 0\n";
    let sets = "def pytest_configure(config):\n    config.option.runxfail = True\n";
    let result = (|| {
        for (hook, path, mark, open) in [
            (sets, "project/test_price.py", "xfail", true),
            (sets, "project/tests/test_price.py", "xfail", true),
            (sets, "other/test_price.py", "xfail", false),
            (sets, "project/test_skip.py", "skip", false),
            (
                "def pytest_load_initial_conftests(args):\n    args.append('--runxfail')\n",
                "project/test_price.py",
                "xfail",
                true,
            ),
            (
                "def pytest_configure(config):\n    setattr(config.option, 'runxfail', True)\n",
                "project/test_price.py",
                "xfail",
                true,
            ),
            // A comment, a docstring and a read change nothing (#21977).
            (
                "# CI also runs this suite with --runxfail\n",
                "project/test_price.py",
                "xfail",
                false,
            ),
            (
                "\"\"\"CI also runs this suite with --runxfail.\"\"\"\n",
                "project/test_price.py",
                "xfail",
                false,
            ),
            (
                "def strict(request):\n    config = request.config\n    return config.option.runxfail or config.getoption('runxfail')\n",
                "project/test_price.py",
                "xfail",
                false,
            ),
        ] {
            write(&root, "project/conftest.py", hook)?;
            let text = source.replace("pytest.mark.xfail", &format!("pytest.mark.{mark}"));
            let mut tests = extract_source_facts(Path::new(path), &text).tests;
            apply_collection_config(&mut tests, &HashMap::new(), &root);
            let [test] = tests.as_slice() else {
                return Err(format!("{path}: expected one test"));
            };
            let table = test.parametrize.as_ref();
            let rows = table.map(|table| table.cases.len());
            assert_eq!(rows, Some(1), "{hook}{path}");
            assert_eq!(
                table.map(|table| table.may_have_more),
                Some(open),
                "{hook}{path}"
            );
            assert!(activation_control(test).is_none(), "{path}");
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// The table's rows decide the verdict whatever the conftest says about
/// `--runxfail` (#21977): a row that reaches the edit earns the credit, and
/// without one the finding stays weak. It names the missing input only when no
/// expected-failure row may hold it.
#[test]
fn runxfail_never_turns_a_table_that_misses_the_edit_into_credit() -> Result<(), String> {
    let source = "def price(q):\n    if q > 3:\n        return 2\n    return 0\n";
    let owners = extract_source_facts(Path::new("calc.py"), source).owners;
    let read = |hook: &str, rows: &str| -> Result<(ExposureClass, bool), String> {
        let root = scratch("xfail-verdict")?;
        let file = "tests/test_calc.py";
        let text = format!(
            "import pytest\nfrom calc import price\n\n\n@pytest.mark.parametrize('q', [{rows}, pytest.param(7, marks=pytest.mark.xfail)])\ndef test_price(q):\n    assert price(q) == 0\n"
        );
        write(&root, "tests/conftest.py", hook)?;
        let mut tests = extract_source_facts(Path::new(file), &text).tests;
        apply_collection_config(&mut tests, &HashMap::new(), &root);
        let _ = std::fs::remove_dir_all(&root);
        let finding = classify_change_with_source(
            Path::new("calc.py"),
            2,
            "    if q > 3:",
            Some("    if q >= 3:"),
            &owners,
            &tests,
            Some(source),
        )
        .ok_or("a changed guard should classify")?;
        Ok((
            finding.class,
            !finding.activation.missing_discriminators.is_empty(),
        ))
    };
    let sets = "def pytest_configure(config):\n    config.option.runxfail = True\n";
    for hook in ["", "# CI also runs this suite with --runxfail\n", sets] {
        let (class, names_input) = read(hook, "1, 2")?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{hook}");
        assert_eq!(names_input, hook != sets, "{hook}");
        assert_eq!(read(hook, "1, 3")?.0, ExposureClass::Exposed, "{hook}");
    }
    Ok(())
}

/// The editor server refreshes on exactly the files this pass reads: a name
/// added here without the watcher list would leave the editor stale after an
/// edit to it, and an extra watcher name would refresh for nothing.
#[test]
fn editor_watcher_names_every_pytest_config_file_this_pass_reads() {
    assert_eq!(
        config_file_names(),
        crate::config::PYTEST_CONFIG_FILE_NAMES.to_vec()
    );
}

#[test]
fn an_annotated_collect_ignore_is_read_like_a_plain_one() -> Result<(), String> {
    // #21212 (tox `tests/conftest.py`): an annotated binding and a guarded
    // append that names another file leave this test collected.
    assert_credited(
        "annotated-other",
        &[
            (
                "tests/conftest.py",
                "import sys\nfrom typing import Final\n\ncollect_ignore: Final[list[str]] = []\nif sys.implementation.name == 'pypy':\n    collect_ignore.append('util/test_spinner.py')\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
    )?;
    // The same binding naming this file withholds it.
    assert_withheld(
        "annotated-this",
        &[
            (
                "tests/conftest.py",
                "collect_ignore: list[str] = ['test_calc.py']\n",
            ),
            ("tests/test_calc.py", TEST_BODY),
        ],
        "pytest.collection(collect_ignore)",
    )?;
    // An annotation with no value, or a value it cannot read, stays unevaluated.
    for (label, conftest) in [
        ("bare", "collect_ignore: list[str]\n"),
        ("computed", "collect_ignore: list[str] = make_list()\n"),
    ] {
        assert_withheld(
            label,
            &[
                ("tests/conftest.py", conftest),
                ("tests/test_calc.py", TEST_BODY),
            ],
            "pytest.collection(unevaluated conftest)",
        )?;
    }
    Ok(())
}

/// #21908: nested projects resolve `testpaths` from their own pytest config.
#[test]
fn nested_project_testpaths_do_not_inherit_repository_root() -> Result<(), String> {
    let root_config = "[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n";
    let shop_config = "[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\npythonpath = [\".\"]\n";
    let shop_test = "from shop import price\n\n\ndef test_price():\n    assert price(2) == 6\n";
    let shop_owner = "def price(n):\n    return n * 3\n";
    let credited = controls_of(
        "nested-shop",
        &[
            ("pyproject.toml", root_config),
            ("examples/shop/pyproject.toml", shop_config),
            ("examples/shop/shop.py", shop_owner),
            ("examples/shop/tests/test_shop.py", shop_test),
        ],
        "examples/shop/tests/test_shop.py",
    )?;
    if !credited.is_empty() {
        return Err(format!("nested shop test should collect, got {credited:?}"));
    }
    let withheld = controls_of(
        "nested-shop-unit",
        &[
            ("pyproject.toml", root_config),
            (
                "examples/shop/pyproject.toml",
                "[tool.pytest.ini_options]\ntestpaths = [\"unit\"]\n",
            ),
            ("examples/shop/shop.py", shop_owner),
            ("examples/shop/tests/test_shop.py", shop_test),
        ],
        "examples/shop/tests/test_shop.py",
    )?;
    if withheld
        .iter()
        .any(|name| name == "pytest.collection(testpaths)")
    {
        return Ok(());
    }
    Err(format!("expected testpaths withholding, got {withheld:?}"))
}

#[test]
fn blank_nested_pytest_ini_blocks_parent_testpaths() -> Result<(), String> {
    let shop_test = "from shop import price\n\n\ndef test_price():\n    assert price(2) == 6\n";
    let shop_owner = "def price(n):\n    return n * 3\n";
    let credited = controls_of(
        "blank-nested-ini",
        &[
            (
                "pyproject.toml",
                "[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n",
            ),
            ("examples/shop/pytest.ini", "[pytest]\n"),
            ("examples/shop/shop.py", shop_owner),
            ("examples/shop/tests/test_shop.py", shop_test),
        ],
        "examples/shop/tests/test_shop.py",
    )?;
    if credited.is_empty() {
        return Ok(());
    }
    Err(format!(
        "blank nested pytest.ini should stop root testpaths, got {credited:?}"
    ))
}
