#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests pytest never collects do not credit (#11527): `__test__ = False`,
//! conftest `collect_ignore`, and the pytest options that select files,
//! classes and functions. Anything the pass cannot evaluate withholds credit.

use super::collection_config::{COLLECT_IGNORE, apply_collection_config, config_file_names};
use super::source_facts::extract_source_facts;
use super::test_activation::activation_control;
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
fn controls_of(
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

/// #17845 review: a condition-free `xfail` row runs as an ordinary case under
/// `--runxfail`, so the cases that leave it out are not the input set. A
/// project whose pytest configuration sets (or may set) that option keeps
/// the table unread; without it the row stays out.
#[test]
fn runxfail_in_addopts_keeps_an_xfail_table_unread() -> Result<(), String> {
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
                cases.dropped_expected_failures,
            )
        }))
    };
    let kept: Option<PythonParametrizeCasesView> = Some((vec!["1".to_string()], true));
    assert_eq!(read("xfail-no-config", None)?, kept);
    assert_eq!(
        read(
            "xfail-plain-addopts",
            Some(("pytest.ini", "[pytest]\naddopts = -q\n"))
        )?,
        kept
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
        assert_eq!(read(label, Some((path, text)))?, None, "{label}");
    }
    Ok(())
}

type PythonParametrizeCasesView = (Vec<String>, bool);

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
