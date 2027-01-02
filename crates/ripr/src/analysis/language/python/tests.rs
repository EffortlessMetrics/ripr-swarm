#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Behavior suite for the Python preview adapter.
//!
//! Moved verbatim from the former inline `mod tests` in `python.rs`.
//! Covers: test-framework detection, `parse_source` acceptance, owner and
//! test harvesting, probe-shape and constructor/return-field
//! discriminators, class/method/free-function identity semantics,
//! changed-sink delta rules, annotation-only and docstring/comment
//! no-behavior suppression, dict/list element and fstring/length
//! invariants, changed-default policy, `weakly_exposed` boundaries,
//! repair-class discriminators, related-test matching, static-limit
//! fail-closed behavior, and end-to-end `analyze_diff` /
//! `analyze_repo` calls.
//!
//! The sibling `python_tests` module holds the separate coverage-pinning
//! suite for previously uncovered adapter branches; the two suites are
//! intentionally not merged.

fn unique_test_root(label: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("ripr-py-fw-{label}-{}-{stamp}", std::process::id()))
}

#[test]
fn detect_python_test_framework_reads_setup_cfg_and_tox_sections() -> Result<(), String> {
    let root = unique_test_root("setup-cfg");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("setup.cfg"), "[tool:pytest]\naddopts = -q\n")
        .map_err(|err| format!("write setup.cfg: {err}"))?;
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Pytest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("tox");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("tox.ini"), "[pytest]\naddopts = -q\n")
        .map_err(|err| format!("write tox.ini: {err}"))?;
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Pytest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_framework_reads_conftest_py() -> Result<(), String> {
    let root = unique_test_root("conftest");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("conftest.py"), "import pytest\n")
        .map_err(|err| format!("write conftest.py: {err}"))?;
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Pytest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_framework_reads_pytest_ini_and_pyproject() -> Result<(), String> {
    let root = unique_test_root("pytest-ini");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pytest.ini"), "[pytest]\n")
        .map_err(|err| format!("write pytest.ini: {err}"))?;
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Pytest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("pyproject");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pyproject.toml"), "[tool.pytest.ini_options]\n")
        .map_err(|err| format!("write pyproject.toml: {err}"))?;
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Pytest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_framework_recognizes_from_unittest_import() -> Result<(), String> {
    let root = unique_test_root("from-unittest");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_pricing.py"),
        "from unittest import TestCase\n\nclass TestPricing(TestCase):\n    pass\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Unittest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_framework_rejects_lookalike_and_commented_imports() -> Result<(), String> {
    // Negative fixtures (#2106 review / #7662): a lookalike identifier and a
    // commented-out import must NOT report unittest or pytest.
    let root = unique_test_root("lookalike");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("test_lookalike.py"), "import unittesting\n")
        .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(super::detect_python_test_framework(&root), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("commented");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("test_commented.py"), "# import unittest\n")
        .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(super::detect_python_test_framework(&root), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("pytest-lookalike");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("test_lookalike.py"), "import pytesting\n")
        .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(super::detect_python_test_framework(&root), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("pytest-commented");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("test_commented.py"), "# import pytest\n")
        .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(super::detect_python_test_framework(&root), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_framework_detects_pytest_from_test_file_import() -> Result<(), String> {
    // #7662: a zero-config pytest repo (bare test_*.py + `import pytest`,
    // no pytest.ini/conftest/section marker) is pytest evidence.
    let root = unique_test_root("pytest-import");
    let tests_dir = root.join("tests");
    std::fs::create_dir_all(&tests_dir).map_err(|err| format!("create tests dir: {err}"))?;
    std::fs::write(
        tests_dir.join("test_module.py"),
        "import pytest\n\n@pytest.mark.parametrize('n', [1])\ndef test_n(n):\n    assert n == 1\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Pytest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_framework_recognizes_from_pytest_import() -> Result<(), String> {
    let root = unique_test_root("from-pytest");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_pricing.py"),
        "from pytest import mark\n\n@mark.parametrize('n', [1])\ndef test_n(n):\n    assert n == 1\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Pytest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_framework_prefers_config_markers_over_unittest_imports() -> Result<(), String>
{
    // Primary-of-set stays pytest (#7662): a pytest.ini repo that also has
    // unittest imports still returns pytest from the singular detector so
    // adapter repo-input does not flip. The full set is #7664.
    let root = unique_test_root("config-first");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pytest.ini"), "[pytest]\n")
        .map_err(|err| format!("write pytest.ini: {err}"))?;
    std::fs::write(
        root.join("test_pricing.py"),
        "import unittest\n\nclass TestPricing(unittest.TestCase):\n    pass\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Pytest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_reports_both_on_mixed_import_evidence() -> Result<(), String> {
    // #7664: zero-config mixed imports must not collapse to a single winner.
    let root = unique_test_root("mixed-imports");
    let tests_dir = root.join("tests");
    std::fs::create_dir_all(&tests_dir).map_err(|err| format!("create tests dir: {err}"))?;
    std::fs::write(
        tests_dir.join("test_pytest_style.py"),
        "import pytest\n\ndef test_multiply():\n    assert 2 * 3 == 6\n",
    )
    .map_err(|err| format!("write pytest file: {err}"))?;
    std::fs::write(
        tests_dir.join("test_unit_style.py"),
        "import unittest\n\nclass TestClamp(unittest.TestCase):\n    def test_clamp_lower(self):\n        self.assertEqual(1, 1)\n",
    )
    .map_err(|err| format!("write unittest file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest, PythonFramework::Unittest]
    );
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Pytest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_reports_both_when_config_and_unittest_coexist()
-> Result<(), String> {
    // #7664: config markers add pytest; they must not skip unittest.
    let root = unique_test_root("mixed-config");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pytest.ini"), "[pytest]\n")
        .map_err(|err| format!("write pytest.ini: {err}"))?;
    std::fs::write(
        root.join("test_pricing.py"),
        "import unittest\n\nclass TestPricing(unittest.TestCase):\n    pass\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest, PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_ignores_unittest_mock_only_imports() -> Result<(), String> {
    // #7664 review: pytest.ini + unittest.mock is not a mixed test surface.
    let root = unique_test_root("mock-only");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pytest.ini"), "[pytest]\n")
        .map_err(|err| format!("write pytest.ini: {err}"))?;
    std::fs::write(
        root.join("test_api.py"),
        "from unittest import mock\n\ndef test_api():\n    assert True\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("mock-and-testcase");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_api.py"),
        "from unittest import mock, TestCase\n\nclass ApiTest(TestCase):\n    pass\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // Parentheses must not turn mock-only into unittest (#7664 review).
    let root = unique_test_root("mock-paren");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pytest.ini"), "[pytest]\n")
        .map_err(|err| format!("write pytest.ini: {err}"))?;
    std::fs::write(
        root.join("test_api.py"),
        "from unittest import (mock)\n\ndef test_api():\n    assert True\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("mock-paren-multiline");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pytest.ini"), "[pytest]\n")
        .map_err(|err| format!("write pytest.ini: {err}"))?;
    std::fs::write(
        root.join("test_api.py"),
        "from unittest import (\n    mock,\n)\n\ndef test_api():\n    assert True\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("mock-paren-comment");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pytest.ini"), "[pytest]\n")
        .map_err(|err| format!("write pytest.ini: {err}"))?;
    std::fs::write(
        root.join("test_api.py"),
        "from unittest import (\n    mock,  # patching\n)\n\ndef test_api():\n    assert True\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("mock-backslash");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pytest.ini"), "[pytest]\n")
        .map_err(|err| format!("write pytest.ini: {err}"))?;
    std::fs::write(
        root.join("test_api.py"),
        "from unittest import \\\n    mock\n\ndef test_api():\n    assert True\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("testcase-backslash");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_api.py"),
        "from unittest import \\\n    TestCase\n\nclass ApiTest(TestCase):\n    pass\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("testcase-paren-multiline");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_api.py"),
        "from unittest import (\n    mock,\n    TestCase,\n)\n\nclass ApiTest(TestCase):\n    pass\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_does_not_complete_a_truncated_import() -> Result<(), String> {
    // Prefix contract (#7664 review): if byte 4096 cuts `import unittest_extra`
    // after `import unittest`, the incomplete line is not framework evidence.
    const PREFIX: usize = 4096;
    const UNITTEST_IMPORT: &str = "import unittest";

    let root = unique_test_root("prefix-truncated-lookalike");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let mut lookalike = "x".repeat(PREFIX - UNITTEST_IMPORT.len() - 1);
    lookalike.push('\n');
    lookalike.push_str("import unittest_extra\n");
    std::fs::write(root.join("test_truncated.py"), lookalike)
        .map_err(|err| format!("write truncated lookalike: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        Vec::<PythonFramework>::new()
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // The genuine import whose trailing newline sits in the extra byte
    // is still complete and must count.
    let root = unique_test_root("prefix-newline-in-lookahead");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let mut newline_in_extra = "x".repeat(PREFIX - UNITTEST_IMPORT.len() - 1);
    newline_in_extra.push('\n');
    newline_in_extra.push_str("import unittest\n");
    std::fs::write(root.join("test_newline_extra.py"), newline_in_extra)
        .map_err(|err| format!("write newline-in-extra: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // A newline-terminated import that ends exactly at the prefix, with
    // more bytes after it, still counts.
    let root = unique_test_root("prefix-complete-at-bound");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let complete = format!("{UNITTEST_IMPORT}\n");
    let mut at_bound = "x".repeat(PREFIX - complete.len() - 1);
    at_bound.push('\n');
    at_bound.push_str(&complete);
    at_bound.push_str("trailing source after the inspection window\n");
    std::fs::write(root.join("test_complete_bound.py"), at_bound)
        .map_err(|err| format!("write complete-at-bound: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_reads_only_the_file_prefix() -> Result<(), String> {
    // Prefix contract (#7664 review): an import after 4096 bytes is ignored,
    // and an import at the start of a larger file still counts.
    let root = unique_test_root("prefix-late");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let mut late = " ".repeat(4096);
    late.push_str("import unittest\n");
    std::fs::write(root.join("test_late.py"), late)
        .map_err(|err| format!("write late file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        Vec::<PythonFramework>::new()
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("prefix-early");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let mut early = String::from("import unittest\n");
    early.push_str(&" ".repeat(8192));
    std::fs::write(root.join("test_early.py"), early)
        .map_err(|err| format!("write early file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_reports_both_when_one_file_imports_both() -> Result<(), String> {
    let root = unique_test_root("same-file-both");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_mixed.py"),
        "import pytest\nimport unittest\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest, PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_admits_django_tests_py_modules() -> Result<(), String> {
    // #7706: `is_test_file` already indexes Django-conventional `tests.py` /
    // `test.py` (#7385); the framework detector must read the same paths on
    // the same terms, including one level into app directories.
    let root = unique_test_root("django-app-tests-py");
    let blog = root.join("blog");
    std::fs::create_dir_all(&blog).map_err(|err| format!("create blog dir: {err}"))?;
    std::fs::write(
        blog.join("tests.py"),
        "import unittest\n\nclass PostTests(unittest.TestCase):\n    pass\n",
    )
    .map_err(|err| format!("write tests.py: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Unittest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // `test.py` at the root on the same terms.
    let root = unique_test_root("django-root-test-py");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test.py"),
        "from unittest import TestCase\n\nclass PricingTests(TestCase):\n    pass\n",
    )
    .map_err(|err| format!("write test.py: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // A Django app directory can carry pytest-style test files too.
    let root = unique_test_root("django-app-pytest");
    let shop = root.join("shop");
    std::fs::create_dir_all(&shop).map_err(|err| format!("create shop dir: {err}"))?;
    std::fs::write(shop.join("test_pricing.py"), "import pytest\n")
        .map_err(|err| format!("write test_pricing.py: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // A `*_test.py` sibling at the root is admitted as well.
    let root = unique_test_root("sibling-test-suffix");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pricing_test.py"), "import pytest\n")
        .map_err(|err| format!("write pricing_test.py: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_rejects_lookalike_imports_in_tests_py() -> Result<(), String> {
    // #7706 negative controls: the Django-conventional names must keep the
    // same token-boundary discipline as the `test_*.py` scan.
    let root = unique_test_root("django-lookalike");
    let blog = root.join("blog");
    std::fs::create_dir_all(&blog).map_err(|err| format!("create blog dir: {err}"))?;
    std::fs::write(blog.join("tests.py"), "import unittesting\n")
        .map_err(|err| format!("write tests.py: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        Vec::<PythonFramework>::new()
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_test_root("django-commented");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("tests.py"), "# import unittest\n")
        .map_err(|err| format!("write tests.py: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        Vec::<PythonFramework>::new()
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_framework_detects_unittest_from_code_evidence() -> Result<(), String> {
    let root = unique_test_root("unittest");
    let tests_dir = root.join("tests");
    std::fs::create_dir_all(&tests_dir).map_err(|err| format!("create tests dir: {err}"))?;
    std::fs::write(
        tests_dir.join("test_pricing.py"),
        "import unittest\n\nclass TestPricing(unittest.TestCase):\n    pass\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_framework(&root),
        Some(PythonFramework::Unittest)
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_framework_is_fail_closed_for_empty_root() -> Result<(), String> {
    let root = unique_test_root("empty");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    assert_eq!(super::detect_python_test_framework(&root), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_scan_is_starvation_free_and_deterministic() -> Result<(), String> {
    // #8706: the per-directory cap must count only admitted `.py` test
    // candidates, not every raw directory entry. 64 non-test entries in a
    // scanned directory must not starve the only test file in it, and the
    // answer must not depend on unspecified `read_dir` enumeration order.
    let root = unique_test_root("starvation-free");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    // Sort-first names so a raw-entry cap in any enumeration that surfaces
    // them ahead of the test file starves the scan on the old code path.
    for index in 0..64 {
        std::fs::write(root.join(format!("a-notes-{index:02}.md")), "notes\n")
            .map_err(|err| format!("write notes: {err}"))?;
    }
    std::fs::write(root.join("test_evidence.py"), "import unittest\n")
        .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // Same starvation shape inside a `tests/` directory.
    let root = unique_test_root("starvation-free-tests-dir");
    let tests_dir = root.join("tests");
    std::fs::create_dir_all(&tests_dir).map_err(|err| format!("create tests dir: {err}"))?;
    for index in 0..64 {
        std::fs::write(tests_dir.join(format!("a-fixture-{index:02}.json")), "{}\n")
            .map_err(|err| format!("write fixture: {err}"))?;
    }
    std::fs::write(tests_dir.join("test_core.py"), "import pytest\n")
        .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_ignores_imports_inside_string_literals() -> Result<(), String> {
    // #8707: `tests.py` / `test.py` modules are admitted by file name alone
    // (#7706), so a helper module whose docstring shows a usage example must
    // not report the example's `import unittest` as framework evidence.
    let root = unique_test_root("docstring-unittest");
    let blog = root.join("blog");
    std::fs::create_dir_all(&blog).map_err(|err| format!("create blog dir: {err}"))?;
    std::fs::write(
        blog.join("tests.py"),
        "\"\"\"Blog helpers.\n\nUsage example:\n    import unittest\n\"\"\"\n",
    )
    .map_err(|err| format!("write tests.py: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        Vec::<PythonFramework>::new()
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // The same discipline for pytest-shaped example text.
    let root = unique_test_root("docstring-pytest");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_example.py"),
        "'''Example:\nimport pytest\n'''\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        Vec::<PythonFramework>::new()
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // Positive control: a real import after the docstring still counts — the
    // scan must resume at code when the string closes.
    let root = unique_test_root("docstring-then-import");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_pricing.py"),
        "\"\"\"Pricing tests.\"\"\"\nimport unittest\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_ignores_comment_and_string_quote_delimiters() -> Result<(), String>
{
    // PR #8901 review (graphite #2 / devin #5): a `"""` or `'''` inside a
    // comment or an ordinary single-line string must not open a phantom
    // triple-quoted string that swallows later real imports — the exact
    // false negative the #8707 string-awareness work exists to prevent.
    let root = unique_test_root("commented-delimiter");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_comment.py"),
        "# use \"\"\" for docstrings\nimport pytest\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // A bare quoted delimiter in a comment alone is not evidence either.
    let root = unique_test_root("commented-delimiter-only");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("test_note.py"), "# \"\"\" example\n")
        .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        Vec::<PythonFramework>::new()
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // A triple-quote-looking literal inside an ordinary single-line string
    // is content, not a delimiter.
    let root = unique_test_root("string-literal-delimiter");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_literal.py"),
        "x = \"'''\"\nimport unittest\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_pins_backslash_continuation_limitation() -> Result<(), String> {
    // PR #8901 review (coderabbit): an ordinary single-line string ending in
    // a backslash continuation is treated as closed at end of line — line
    // continuations are a documented non-goal of this bounded heuristic
    // (RIPR-SPEC-0285), and carrying string state across lines would move
    // the scan toward full tokenization. This test pins the known
    // limitation so an accidental "fix" must update the contract instead of
    // silently widening the parser: the `'''` on the line after a
    // backslash-continued string opens a phantom triple-quoted string, so
    // the real import on the following line is hidden. A file that relies
    // on line continuations inside string literals near evidence markers
    // is adversarial for every bounded scan; the honest answer is the
    // documented gap, not a silent reclassification.
    let root = unique_test_root("backslash-continuation-limitation");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_continuation.py"),
        "x = \"abc \\\n'''\nimport unittest\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        Vec::<PythonFramework>::new(),
        "the backslash-continuation limitation is pinned: the phantom triple string hides the import"
    );
    // Positive control: the identical import counts when the string line
    // does not end in a continuation backslash — the limitation is the
    // continuation, not the parser's ordinary string handling.
    let root = unique_test_root("backslash-continuation-control");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("test_control.py"),
        "x = \"abc\"\nimport unittest\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Unittest],
        "without the continuation backslash the line-1 string closes and the import is code"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_python_test_frameworks_test_named_directories_do_not_starve_the_scan()
-> Result<(), String> {
    // PR #8901 review (devin #6): directories named `test_*.py` pass the
    // name and test-path admission filters but can never yield evidence;
    // counting them toward the per-directory cap starves real test files
    // behind them. Only files count.
    let root = unique_test_root("dir-starvation");
    let tests_dir = root.join("tests");
    std::fs::create_dir_all(&tests_dir).map_err(|err| format!("create tests dir: {err}"))?;
    for index in 0..64 {
        std::fs::create_dir_all(tests_dir.join(format!("test_{index:02}.py")))
            .map_err(|err| format!("create test-named directory: {err}"))?;
    }
    std::fs::write(tests_dir.join("test_z.py"), "import pytest\n")
        .map_err(|err| format!("write test file: {err}"))?;
    assert_eq!(
        super::detect_python_test_frameworks(&root),
        vec![PythonFramework::Pytest]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}
use super::super::super::diff::ChangedLine;
use super::bounded_read::{
    DEFAULT_PYTHON_MAX_FILE_READ_BYTES, DEFAULT_PYTHON_MAX_WORKSPACE_FILES,
    DEFAULT_PYTHON_MAX_WORKSPACE_READ_BYTES,
};
use super::no_behavior::BracketLine;
use super::owners_tests::{extract_owners, extract_tests};
use super::sink_alignment::{
    enclosing_literal_pair, oracle_compares_whole_collection, oracle_contains_value_literal,
    oracle_observes_changed_dict_element, oracle_observes_changed_list_element, owner_global_names,
};
use super::*;
use std::path::{Path, PathBuf};

fn changed(path: &str) -> ChangedFile {
    ChangedFile {
        path: PathBuf::from(path),
        added_lines: Vec::new(),
        removed_lines: Vec::new(),
    }
}

fn missing_discriminator_values(finding: &Finding) -> Vec<&str> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|missing| missing.value.as_str())
        .collect()
}

fn evidence_value<'a>(finding: &'a Finding, prefix: &str) -> Option<&'a str> {
    finding
        .evidence
        .iter()
        .find_map(|entry| entry.strip_prefix(prefix))
}

#[test]
fn accepts_py_paths() {
    let adapter = PythonAdapter;
    assert!(adapter.accepts_path(Path::new("scripts/run.py")));
    assert!(adapter.accepts_path(Path::new("src/lib/util.py")));
    assert!(!adapter.accepts_path(Path::new("src/lib.rs")));
    assert!(!adapter.accepts_path(Path::new("src/index.ts")));
    assert!(!adapter.accepts_path(Path::new("src/index.tsx")));
    assert!(!adapter.accepts_path(Path::new("README.md")));
    assert!(!adapter.accepts_path(Path::new("no-extension")));
}

#[test]
fn parse_source_accepts_simple_python() {
    let ok = parse_module(
        Path::new("src/discount.py"),
        "def discount(amount: int) -> int:\n    return amount\n",
    )
    .is_some();
    assert!(ok, "valid Python should parse without errors");
}

#[test]
fn parse_source_accepts_class_and_decorator() {
    let ok = parse_module(
        Path::new("src/repo.py"),
        "class Repo:\n    @staticmethod\n    def make() -> 'Repo':\n        return Repo()\n",
    )
    .is_some();
    assert!(ok, "decorated class methods should parse");
}

#[test]
fn parse_source_accepts_async_def_and_fstring() {
    let ok = parse_module(
        Path::new("src/http.py"),
        "async def load(url: str) -> str:\n    return f\"{url}!\"\n",
    )
    .is_some();
    assert!(ok, "async def + f-string should parse");
}

#[test]
fn parse_source_rejects_garbage() {
    let ok = parse_module(
        Path::new("src/oops.py"),
        "this is not :: valid +++ python at all",
    )
    .is_some();
    assert!(!ok, "garbage source should produce parse errors");
}

#[test]
fn extract_owners_recognizes_functions_and_methods() {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        r#"
def apply_discount(amount):
    return amount

async def load_total(client):
    return await client.total()

class Policy:
    def apply(self, amount):
        return amount

    @staticmethod
    def normalize(amount):
        return amount

    @classmethod
    def from_config(cls, config):
        return cls()
"#,
    );

    assert_eq!(
        owners
            .iter()
            .map(|owner| owner.qualified_name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "apply_discount",
            "load_total",
            "Policy.apply",
            "Policy.normalize",
            "Policy.from_config",
            "Policy",
            "<module>"
        ]
    );
    assert_eq!(owners[0].owner_kind, Some(OwnerKind::Function));
    assert_eq!(owners[1].decorators, vec!["async_def"]);
    assert_eq!(owners[2].owner_kind, Some(OwnerKind::Method));
    assert_eq!(owners[3].owner_kind, Some(OwnerKind::ClassMethod));
    assert_eq!(owners[4].owner_kind, Some(OwnerKind::ClassMethod));
}

/// #4562, the dateutil `test_tz.py` shape: a `TestCase` subclass reached
/// through a same-file base, and a mixin whose test methods run through a
/// `TestCase` subclass, are collected; an uninherited mixin is not. Mixin
/// members are recorded under each subclass that runs them, the node id the
/// runner accepts, not under the uncollected mixin.
#[test]
fn extract_tests_follows_same_file_unittest_bases_and_mixins() {
    let tests = extract_tests(
        Path::new("tests/test_tz.py"),
        r#"
import unittest

class TzFoldMixin(object):
    def testFoldPositiveUTCOffset(self):
        self.assertEqual(self.gettz("A"), 1)

class GettzTest(unittest.TestCase, TzFoldMixin):
    def testGettz(self):
        self.assertEqual(gettz("A"), 1)

class ZoneInfoGettzTest(GettzTest):
    def testZoneInfoNewInstance(self):
        self.assertIsNot(get_zonefile_instance(), get_zonefile_instance(new_instance=True))

class UnusedMixin(object):
    def test_never_runs(self):
        helper()

class Helper:
    def test_not_a_test_class(self):
        helper()

class CheckMixin:
    def test_shared(self):
        helper()
    def test_overridden(self):
        helper()

class TestFirst(CheckMixin):
    def test_overridden(self):
        pass

class TestWithInit(CheckMixin):
    def __init__(self):
        pass
    def test_never_collected(self):
        helper()

class TestInheritsInit(TestWithInit):
    def test_not_collected_either(self):
        helper()

@dataclass
class TestData:
    def test_dataclass_not_collected(self):
        helper()

class UnitMixin:
    def test_unit_overridden(self):
        helper()
    def test_unit_assigned_away(self):
        helper()

class UnitCase(unittest.TestCase, UnitMixin):
    def test_unit_overridden(self):
        pass
    test_unit_assigned_away = None

class FirstMixin:
    def test_shadow(self):
        helper()

class SecondMixin:
    def test_shadow(self):
        helper()
    def test_second_only(self):
        helper()

class TestShadowed(FirstMixin, SecondMixin):
    pass

class SharedMixin:
    def test_kept_by_one(self):
        helper()

class TestOverrides(SharedMixin):
    def test_kept_by_one(self):
        pass

class TestInherits(SharedMixin):
    pass
"#,
    );
    let collected: Vec<(&str, &str)> = tests
        .iter()
        .map(|test| (test.qualified_name.as_str(), test.framework.as_str()))
        .collect();
    assert_eq!(
        collected,
        vec![
            ("GettzTest.testGettz", "unittest"),
            ("GettzTest.testFoldPositiveUTCOffset", "unittest"),
            ("ZoneInfoGettzTest.testZoneInfoNewInstance", "unittest"),
            ("ZoneInfoGettzTest.testFoldPositiveUTCOffset", "unittest"),
            ("TestFirst.test_overridden", "pytest"),
            ("TestFirst.test_shared", "pytest"),
            ("UnitCase.test_unit_overridden", "unittest"),
            ("TestShadowed.test_shadow", "pytest"),
            ("TestShadowed.test_second_only", "pytest"),
            ("TestOverrides.test_kept_by_one", "pytest"),
            ("TestInherits.test_kept_by_one", "pytest"),
        ]
    );
}

/// Mixin members resolve along Python's C3 order, and only the last
/// definition of a class name counts; a base defined later or twice is
/// unknown, so its members are not collected.
#[test]
fn extract_tests_resolves_mixins_by_c3_order_and_last_definition() {
    let tests = extract_tests(
        Path::new("tests/test_mro.py"),
        r#"
class Base:
    def test_limit(self):
        helper()

class Left(Base):
    pass

class Right(Base):
    def test_limit(self):
        pass

class TestDiamond(Left, Right):
    pass

class Mixin:
    def test_first(self):
        pass

class TestUsesFirstMixin(Mixin):
    pass

class Mixin:
    def test_redefined(self):
        helper()

class TestForward(LaterBase):
    pass

class LaterBase:
    def test_later(self):
        helper()

class TestTwice:
    def __init__(self):
        pass
    def test_hidden_by_init(self):
        helper()

class TestTwice:
    def test_last(self):
        helper()
"#,
    );
    let collected: Vec<&str> = tests
        .iter()
        .map(|test| test.qualified_name.as_str())
        .collect();
    assert_eq!(
        collected,
        vec!["TestDiamond.test_limit", "TestTwice.test_last"]
    );
}

/// #10685: a mark held by a module name (`@cases`) parametrizes the test as
/// much as the spelled decorator, so literal-instance fixture credit, which
/// skips parametrized tests, cannot treat its argname as a fixture. A name
/// bound to anything else, or rebound, does not.
#[test]
fn a_module_name_holding_a_parametrize_mark_parametrizes_the_test() {
    let flags = |source: &str| -> Vec<(String, bool, Vec<String>)> {
        extract_tests(Path::new("tests/test_account.py"), source)
            .into_iter()
            .map(|test| (test.name, test.parametrized, test.direct_parametrized))
            .collect()
    };
    assert_eq!(
        flags(
            "import pytest as pt\n\ncases = pt.mark.parametrize(\"account\", [1])\n\n@cases\ndef test_a(account):\n    pass\n"
        ),
        vec![("test_a".to_string(), true, vec!["account".to_string()])]
    );
    for source in [
        "import pytest\n\ncases = pytest.mark.slow\n\n@cases\ndef test_a(account):\n    pass\n",
        "import pytest\n\ncases = pytest.mark.parametrize(\"account\", [1])\ncases = pytest.mark.slow\n\n@cases\ndef test_a(account):\n    pass\n",
    ] {
        assert_eq!(
            flags(source),
            vec![("test_a".to_string(), false, Vec::new())],
            "{source}"
        );
    }
}

/// #10867: the literal cases come from the same pytest mark the routing read
/// accepts. A spelled mark whose root may be another library's records no
/// rows; pytest's mark reached through an alias does.
#[test]
fn parametrize_cases_follow_the_routing_read_of_the_mark() {
    let cases = |import: &str| -> Vec<Option<usize>> {
        let source = format!(
            "{import}\n\n@{root}.mark.parametrize(\"account\", [1, 2])\ndef test_a(account):\n    pass\n",
            root = if import.contains(" as pt") {
                "pt"
            } else {
                "pytest"
            }
        );
        extract_tests(Path::new("tests/test_account.py"), &source)
            .into_iter()
            .map(|test| test.parametrize.map(|found| found.cases.len()))
            .collect()
    };
    assert_eq!(cases("import pytest"), vec![Some(2)]);
    assert_eq!(cases("import pytest as pt"), vec![Some(2)]);
    for import in ["import mylib as pytest", "import pytest\nimport pytest"] {
        assert_eq!(cases(import), vec![None], "{import}");
    }
}

#[test]
fn extract_tests_recognizes_pytest_parametrize_and_unittest() {
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        r#"
import unittest
import pytest

@pytest.mark.parametrize("amount", [1, 2])
def test_apply_discount(amount):
    apply_discount(amount)

class TestPytestStyle:
    def test_class_style(self, client):
        assert client.get("/discount").status_code == 200

class Helper:
    def test_not_a_pytest_class(self):
        apply_discount(10)

class PriceTests(unittest.TestCase):
    def test_apply_method(self):
        Policy().apply(10)
"#,
    );

    assert_eq!(
        tests
            .iter()
            .map(|test| test.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "test_apply_discount",
            "test_class_style",
            "test_apply_method"
        ]
    );
    assert!(tests[0].parametrized);
    assert_eq!(tests[0].fixtures, vec!["amount".to_string()]);
    assert_eq!(tests[0].qualified_name, "test_apply_discount");
    assert_eq!(tests[0].framework, PythonFramework::Pytest);
    assert_eq!(tests[1].fixtures, vec!["client".to_string()]);
    assert_eq!(tests[1].qualified_name, "TestPytestStyle.test_class_style");
    assert_eq!(tests[1].framework, PythonFramework::Pytest);
    assert_eq!(tests[2].qualified_name, "PriceTests.test_apply_method");
    assert_eq!(tests[2].framework, PythonFramework::Unittest);
    assert!(
        tests
            .iter()
            .all(|test| test.name != "test_not_a_pytest_class")
    );
}

#[test]
fn extract_tests_records_module_import_aliases() {
    let tests = extract_tests(
        Path::new("tests/test_imports.py"),
        r#"
import src.catalog as catalog
from src.tax import apply_fee, apply_tax as taxed

def test_imports():
    assert catalog.calculate_total(10) == 17
    assert taxed(10) == 12
"#,
    );

    assert_eq!(
        tests[0]
            .imports
            .iter()
            .map(|import| (import.imported.as_str(), import.alias.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("src.catalog", "catalog"),
            ("apply_fee", "apply_fee"),
            ("apply_tax", "taxed")
        ]
    );
}

#[test]
fn extract_tests_collects_pytest_assertion_oracles() {
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        r#"
def test_apply_discount_exact():
    assert apply_discount(100, 50) == 90

def test_apply_discount_negative():
    assert apply_discount(10, 50) != 90

def test_apply_discount_smoke():
    assert apply_discount(10, 50)

def test_apply_discount_type():
    assert isinstance(apply_discount(10, 50), int)
"#,
    );

    assert_eq!(tests.len(), 4);
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        tests[1].assertions[0].oracle_kind,
        OracleKind::RelationalCheck
    );
    assert_eq!(tests[1].assertions[0].oracle_strength, OracleStrength::Weak);
    assert_eq!(tests[2].assertions[0].oracle_kind, OracleKind::SmokeOnly);
    assert_eq!(
        tests[2].assertions[0].oracle_strength,
        OracleStrength::Smoke
    );
    assert_eq!(
        tests[3].assertions[0].oracle_kind,
        OracleKind::RelationalCheck
    );
    assert_eq!(tests[3].assertions[0].oracle_strength, OracleStrength::Weak);
}

#[test]
fn extract_tests_collects_pytest_raises_oracle() {
    let tests = extract_tests(
        Path::new("tests/test_validation.py"),
        r#"
import pytest

def test_apply_discount_rejects_negative():
    with pytest.raises(ValueError):
        apply_discount(-1, 50)
"#,
    );

    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::BroadError);
    assert_eq!(tests[0].assertions[0].oracle_strength, OracleStrength::Weak);
}

#[test]
fn extract_tests_collects_unittest_assertion_oracles() {
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        r#"
import unittest

class PriceTests(unittest.TestCase):
    def test_apply_discount_exact(self):
        self.assertEqual(apply_discount(100, 50), 90)

    def test_apply_discount_raises(self):
        with self.assertRaises(ValueError):
            apply_discount(-1, 50)

    def test_apply_discount_boolean(self):
        self.assertTrue(apply_discount(10, 50) >= 0)
"#,
    );

    assert_eq!(tests.len(), 3);
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(tests[1].assertions[0].oracle_kind, OracleKind::BroadError);
    assert_eq!(tests[1].assertions[0].oracle_strength, OracleStrength::Weak);
    assert_eq!(tests[2].assertions[0].oracle_kind, OracleKind::SmokeOnly);
    assert_eq!(
        tests[2].assertions[0].oracle_strength,
        OracleStrength::Smoke
    );
}

#[test]
fn extract_tests_collects_mock_call_oracle() {
    let tests = extract_tests(
        Path::new("tests/test_notifier.py"),
        r#"
def test_notifies_callback():
    callback = Mock()
    send_alert(callback)
    callback.assert_called_once_with("sent")
"#,
    );

    assert_eq!(tests.len(), 1);
    assert_eq!(
        tests[0].assertions[0].oracle_kind,
        OracleKind::MockExpectation
    );
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Medium
    );
}

#[test]
fn classify_probe_shape_recognizes_python_predicate_shapes() {
    let (family, delta) = classify_probe_shape("    if amount >= threshold:");
    assert_eq!(family, ProbeFamily::Predicate);
    assert_eq!(delta, DeltaKind::Control);

    let (family, delta) =
        classify_probe_shape("    label = \"high\" if amount >= threshold else \"normal\"");
    assert_eq!(family, ProbeFamily::Predicate);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn classify_probe_shape_reads_a_returned_comparison_as_its_boundary() -> Result<(), String> {
    // `is_large(500) == True` holds before and after `>=` -> `>`; only the
    // boundary input separates them, so the line is a predicate.
    for line in [
        "    return total > 100",
        "    return attempt_number >= self.max_attempt_number",
    ] {
        assert_eq!(
            classify_probe_shape(line),
            (ProbeFamily::Predicate, DeltaKind::Control),
            "{line}"
        );
    }
    // Equality, computed operands and chained comparisons stay return values.
    for line in [
        "    return total == 100",
        "    return len(items) > 0",
        "    return total + 1 > limit",
        "    return low < total < high",
        "    return total > 100 and ready",
    ] {
        assert_eq!(
            classify_probe_shape(line),
            (ProbeFamily::ReturnValue, DeltaKind::Value),
            "{line}"
        );
    }
    // The one-side exact oracle does not credit it: the finding names the
    // boundary input.
    let finding = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    return total > 100",
        &extract_owners(
            Path::new("src/pricing.py"),
            "def is_large(total):\n    return total > 100\n",
        ),
        &extract_tests(
            Path::new("tests/test_pricing.py"),
            "from src.pricing import is_large\n\n\
                 def test_large():\n    assert is_large(500) == True\n",
        ),
    )
    .ok_or_else(|| "returned comparison should classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(missing_discriminator_values(&finding), vec!["total == 100"]);
    Ok(())
}

#[test]
fn classify_probe_shape_recognizes_python_return_and_error_shapes() {
    let (family, delta) = classify_probe_shape("    return amount - 10");
    assert_eq!(family, ProbeFamily::ReturnValue);
    assert_eq!(delta, DeltaKind::Value);

    let (family, delta) = classify_probe_shape("    raise ValueError(\"bad\")");
    assert_eq!(family, ProbeFamily::ErrorPath);
    assert_eq!(delta, DeltaKind::Control);

    let (family, delta) = classify_probe_shape("    except ValueError:");
    assert_eq!(family, ProbeFamily::ErrorPath);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn classify_probe_shape_recognizes_python_field_and_call_shapes() {
    let (family, delta) = classify_probe_shape("    self.status = \"paid\"");
    assert_eq!(family, ProbeFamily::FieldConstruction);
    assert_eq!(delta, DeltaKind::Value);

    let (family, delta) = classify_probe_shape("    return User(active=True)");
    assert_eq!(family, ProbeFamily::FieldConstruction);
    assert_eq!(delta, DeltaKind::Value);

    let (family, delta) = classify_probe_shape("    notifier(\"receipt.sent\", order_id)");
    assert_eq!(family, ProbeFamily::SideEffect);
    assert_eq!(delta, DeltaKind::Effect);

    let (family, delta) = classify_probe_shape("    callback = MagicMock(name=\"receipt\")");
    assert_eq!(family, ProbeFamily::SideEffect);
    assert_eq!(delta, DeltaKind::Effect);
}

// #15357: a changed entry of a multi-line `return {` literal names an exact
// read of its key; the shape is closed.
#[test]
fn multiline_return_dict_entry_names_an_exact_key_read() -> Result<(), String> {
    let source = "def default_headers():\n    return {\n        \"User-Agent\": USER_AGENT,\n        \"Accept-Encoding\": \"gzip, deflate, br\",\n        \"Extra\": {\n            \"inner\": 1,\n        },\n        \"Call\": make(),\n    }\n";
    let owners = extract_owners(Path::new("src/h.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "default_headers")
        .ok_or_else(|| "owner must be extracted".to_string())?;
    let line_text = |line: usize| source.lines().nth(line - 1).unwrap_or_default();
    let value = |line: usize, span: Option<(usize, usize)>, src: Option<&str>| {
        super::discriminators::python_multiline_return_dict_entry_discriminator(
            line,
            line_text(line),
            span,
            src,
            owner,
            None,
        )
        .map(|fact| fact.value)
    };
    let span = Some((2, 9));
    assert_eq!(
        value(4, span, Some(source)).as_deref(),
        Some("result[\"Accept-Encoding\"] == \"gzip, deflate, br\"")
    );
    // A non-literal value names the placeholder, never the computation.
    assert_eq!(
        value(8, span, Some(source)).as_deref(),
        Some("result[\"Call\"] == <expected value>")
    );
    // Inside a nested literal, on the opening or closing line, or without a
    // bracket span or source: no key read is named.
    assert_eq!(value(6, span, Some(source)), None);
    assert_eq!(value(2, span, Some(source)), None);
    assert_eq!(value(9, span, Some(source)), None);
    assert_eq!(value(4, None, Some(source)), None);
    assert_eq!(value(4, span, None), None);
    // A statement that is not a bare `return {` (a keyword argument dict, a
    // plain assignment) keeps the generic path.
    let assigned = source.replace("    return {", "    headers = {");
    assert_eq!(value(4, span, Some(&assigned)), None);
    let called = source.replace("    return {", "    return dict(a={");
    assert_eq!(value(4, span, Some(&called)), None);
    // A closing line that combines or indexes the literal returns another
    // value, so the entry is not what the caller reads for its key.
    for suffix in ["} | overrides", "}[\"Accept-Encoding\"]", "}.copy()"] {
        let combined = source.replace("\n    }\n", &format!("\n    {suffix}\n"));
        assert_ne!(combined, source, "the closing line must be replaced");
        assert_eq!(value(4, span, Some(&combined)), None, "{suffix}");
    }
    Ok(())
}

// #15357: the entry shape is closed against comprehensions, later overrides,
// comments, shared lines, escaped keys and set literals.
#[test]
fn multiline_return_dict_entry_refuses_what_it_cannot_prove() -> Result<(), String> {
    let check = |body: &str, changed: usize| -> Result<Option<String>, String> {
        let source = format!("def f(items):\n    return {{\n{body}    }}\n");
        let owners = extract_owners(Path::new("src/h.py"), &source);
        let owner = owners
            .iter()
            .find(|owner| owner.name == "f")
            .ok_or_else(|| "owner must be extracted".to_string())?;
        let line = changed + 2;
        let total = source.lines().count();
        Ok(
            super::discriminators::python_multiline_return_dict_entry_discriminator(
                line,
                source.lines().nth(line - 1).unwrap_or_default(),
                Some((2, total)),
                Some(&source),
                owner,
                None,
            )
            .map(|fact| fact.value),
        )
    };
    // Control: the same shape with a plain literal body names the read.
    assert_eq!(
        check("        \"k\": 1,\n        \"j\": 2,\n", 1)?.as_deref(),
        Some("result[\"k\"] == 1")
    );
    // A comprehension body: later `for`/`async for`/`if`, or one on the line.
    assert_eq!(
        check("        \"k\": v\n        for v in items\n", 1)?,
        None
    );
    assert_eq!(
        check("        \"k\": v\n        async for v in items\n", 1)?,
        None
    );
    assert_eq!(
        check(
            "        \"k\": v\n        for v in items\n        if v\n",
            1
        )?,
        None
    );
    assert_eq!(check("        \"k\": v for v in items\n", 1)?, None);
    // A later spread or duplicate key overrides the entry.
    assert_eq!(check("        \"k\": 1,\n        **extra,\n", 1)?, None);
    assert_eq!(check("        \"k\": 1,\n        \"k\": 2,\n", 1)?, None);
    assert_eq!(check("        \"k\": 1,\n        'k': 2,\n", 1)?, None);
    // A trailing comment, two entries on one line, an escaped-quote key.
    assert_eq!(check("        \"k\": 1,  # note\n", 1)?, None);
    assert_eq!(check("        \"k\": 1, \"j\": 2,\n", 1)?, None);
    assert_eq!(check("        \"k\\\"q\": 1,\n", 1)?, None);
    // A set literal with quoted elements has no key to read.
    assert_eq!(check("        \"a\",\n        \"b\",\n", 1)?, None);
    // A value that continues on the next line (implicit string concatenation,
    // a `+` continuation) is only partly spelled on the changed line.
    assert_eq!(
        check("        \"m\": \"hello\"\n        \" world\",\n", 1)?,
        None
    );
    assert_eq!(check("        \"m\": 1\n        + 2,\n", 1)?, None);
    // The last entry may omit its trailing comma: the closing brace follows.
    assert_eq!(
        check("        \"j\": 2,\n        \"m\": \"hello\"\n", 2)?.as_deref(),
        Some("result[\"m\"] == \"hello\"")
    );
    // A later dynamic key (a parameter may equal `k`), an escaped spelling of
    // the same key, or a later comment line can override or hide an override.
    assert_eq!(check("        \"k\": 1,\n        items: 2,\n", 1)?, None);
    assert_eq!(
        check("        \"k\": 1,\n        \"\\x6b\": 2,\n", 1)?,
        None
    );
    assert_eq!(check("        \"k\": 1,\n        # \"k\": 2,\n", 1)?, None);
    // A later line with several entries is read whole, and a line that closes
    // a nested value may not start another entry.
    assert_eq!(
        check("        \"k\": 1,\n        \"j\": 2, \"k\": 5,\n", 1)?,
        None
    );
    assert_eq!(
        check("        \"k\": 1,\n        \"j\": 2, **over,\n", 1)?,
        None
    );
    assert_eq!(
        check(
            "        \"k\": 1,\n        \"n\": {\n            \"x\": 1}, \"k\": 5,\n",
            1
        )?,
        None
    );
    assert_eq!(
        check("        \"k\": 1,\n        \"j\": 2, \"m\": 3,\n", 1)?.as_deref(),
        Some("result[\"k\"] == 1")
    );
    // Later nested values are skipped; only their entry keys are read.
    assert_eq!(
        check(
            "        \"k\": 1,\n        \"n\": {\n            \"k\": 2,\n        },\n",
            1
        )?
        .as_deref(),
        Some("result[\"k\"] == 1")
    );
    Ok(())
}

// #13630: the field-value missing check localizes a `return {...}` change
// against the paired old line; without one the unlocalized pick stands.
#[test]
fn return_dict_missing_check_localizes_changed_entry_from_old_line() -> Result<(), String> {
    let source = "class Item:\n    def to_dict(self):\n        return {\"sku\": self.sku, \"qty\": self.quantity}\n";
    let owners = extract_owners(Path::new("src/fx/core.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.name.ends_with("to_dict"))
        .ok_or_else(|| "to_dict owner must be extracted".to_string())?;
    let new = "        return {\"sku\": self.sku, \"qty\": self.quantity}";
    let values = |old: Option<&str>| -> Vec<String> {
        super::discriminators::python_missing_discriminators(
            &ProbeFamily::FieldConstruction,
            3,
            new,
            old,
            owner,
            None,
        )
        .into_iter()
        .map(|missing| missing.value)
        .collect()
    };
    // Renamed key: the new key, not the unchanged first entry.
    assert_eq!(
        values(Some(
            "        return {\"sku\": self.sku, \"quantity\": self.quantity}"
        )),
        vec!["qty == <expected value>"]
    );
    // Re-valued single entry.
    assert_eq!(
        values(Some(
            "        return {\"sku\": self.sku, \"qty\": self.count}"
        )),
        vec!["qty == <expected value>"]
    );
    // Several entries changed: the whole dict, no single key.
    assert_eq!(
        values(Some(
            "        return {\"id\": self.sku, \"quantity\": self.quantity}"
        )),
        vec!["return value == <expected value>"]
    );
    // No paired old line, an old line that is not a dict, or an old line
    // whose entries are unchanged (reorder): the unlocalized pick stands.
    for old in [
        None,
        Some("        return self.legacy_dict()"),
        Some("        return {\"qty\": self.quantity, \"sku\": self.sku}"),
    ] {
        assert_eq!(values(old), vec!["sku == <expected value>"], "{old:?}");
    }
    Ok(())
}

#[test]
fn return_dict_field_parts_prefer_literal_changed_value_candidates() {
    assert_eq!(
        python_return_dict_field_parts("return {\"name\": name, \"status\": \"active\"}"),
        Some(("status".to_string(), "\"active\"".to_string()))
    );
    assert_eq!(
        python_return_dict_field_discriminator("return {\"name\": name, \"status\": \"active\"}")
            .as_deref(),
        Some("status == \"active\"")
    );
    assert_eq!(
        python_return_dict_field_parts("return {\"label\": \"ready, set\", \"status\": status}"),
        Some(("label".to_string(), "\"ready, set\"".to_string()))
    );
    assert_eq!(
        python_return_dict_field_parts("return {\"status\": status}"),
        Some(("status".to_string(), "status".to_string()))
    );
}

#[test]
fn return_dict_field_parts_handle_nested_segments_and_literal_kinds() {
    assert_eq!(
        top_level_python_segments(
            "\"payload\": {\"status\": \"active, pending\"}, \"note\": \"a,b\""
        ),
        vec![
            "\"payload\": {\"status\": \"active, pending\"}",
            "\"note\": \"a,b\""
        ]
    );
    assert_eq!(
        top_level_python_segments("\"label\": \"ready\\\"set\", \"status\": status"),
        vec!["\"label\": \"ready\\\"set\"", "\"status\": status"]
    );
    assert_eq!(
        python_dict_field_segment_parts("\"url\": \"https://example.test/a:b\""),
        Some(("url", "\"https://example.test/a:b\""))
    );
    assert_eq!(python_dict_field_segment_parts("\"status\""), None);
    assert!(is_literal_python_model_field_value("True"));
    assert!(is_literal_python_model_field_value("-1.5"));
    assert!(!is_literal_python_model_field_value("status"));
    assert_eq!(
        python_return_dict_field_parts(
            "return {\"status\": status, invalid_segment, \"count\": total}"
        ),
        Some(("status".to_string(), "status".to_string()))
    );
    assert_eq!(
        python_return_dict_field_parts("return {\"payload\": make_payload(a, b)}"),
        Some(("payload".to_string(), "make_payload(a, b)".to_string()))
    );
    assert_eq!(python_return_dict_field_parts("return {}"), None);
}

#[test]
fn constructor_keyword_field_parts_accept_simple_model_field_values() {
    assert_eq!(
        python_return_constructor_field_parts("return User(active=True)"),
        Some(("User".to_string(), "active".to_string(), "True".to_string()))
    );
    assert_eq!(
        python_return_constructor_field_parts("return models.User(name=\"Ada\")"),
        Some((
            "models.User".to_string(),
            "name".to_string(),
            "\"Ada\"".to_string()
        ))
    );
    assert_eq!(
        python_return_constructor_field_parts("return _User(score=-1.5)"),
        Some(("_User".to_string(), "score".to_string(), "-1.5".to_string()))
    );
    assert_eq!(
        python_return_constructor_field_parts("return User(plan=default_plan)"),
        Some((
            "User".to_string(),
            "plan".to_string(),
            "default_plan".to_string()
        ))
    );
    assert_eq!(
        python_return_constructor_field_parts("return User(label=\"a=b\")"),
        Some((
            "User".to_string(),
            "label".to_string(),
            "\"a=b\"".to_string()
        ))
    );
}

#[test]
fn constructor_keyword_field_parts_fail_closed_for_ambiguous_shapes() {
    assert_eq!(
        python_return_constructor_field_parts("return build_user(active=True)"),
        None
    );
    assert_eq!(
        python_return_constructor_field_parts("return User(\"Ada\")"),
        None
    );
    assert_eq!(
        python_return_constructor_field_parts("return User(profile.active=True)"),
        None
    );
    assert_eq!(
        python_return_constructor_field_parts("return User(active=build_active())"),
        None
    );
    assert_eq!(
        python_return_constructor_field_parts(
            "return User(config={\"active\": True}, active=True)"
        ),
        None
    );
    assert_eq!(
        python_return_constructor_field_parts("value = User(active=True)"),
        None
    );
}

#[test]
fn first_python_keyword_argument_skips_positional_and_nested_arguments() {
    assert_eq!(
        first_python_keyword_argument("factory(a=b), active=True"),
        Some(("active", "True"))
    );
    assert_eq!(
        first_python_keyword_argument("name=\"Ada, Lovelace\", active=True"),
        Some(("name", "\"Ada, Lovelace\""))
    );
    assert_eq!(
        first_python_keyword_argument("metadata={\"a\": \"b,c\"}, active=True"),
        Some(("metadata", "{\"a\": \"b,c\"}"))
    );
    assert_eq!(first_python_keyword_argument("factory(a=b), user"), None);
}

#[test]
fn classify_change_uses_constructor_keyword_field_discriminator() -> Result<(), String> {
    let source = r#"
from dataclasses import dataclass

@dataclass
class User:
    active: bool

def build_user():
    return User(active=True)
"#;
    let owners = extract_owners(Path::new("src/users.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_users.py"),
        r#"
from src.users import build_user

def test_build_user_smoke():
    user = build_user()
    assert user
"#,
    );

    let Some(finding) = classify_change(
        Path::new("src/users.py"),
        9,
        "    return User(active=True)",
        &owners,
        &tests,
    ) else {
        return Err("changed constructor return inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.probe.family, ProbeFamily::FieldConstruction);
    assert_eq!(
        finding
            .activation
            .missing_discriminators
            .first()
            .map(|missing| missing.value.as_str()),
        Some("result.active == True")
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry == "missing_discriminator: result.active == True")
    );
    Ok(())
}

#[test]
fn constructor_keyword_field_helpers_stay_bounded_and_fail_closed() {
    assert_eq!(
        python_return_constructor_field_discriminator("return User(active=True)").as_deref(),
        Some("result.active == True")
    );
    assert_eq!(
        python_return_constructor_field_discriminator("return models.User(score=-1.5)").as_deref(),
        Some("result.score == -1.5")
    );
    assert_eq!(
        split_python_constructor_call("User(active=True)"),
        Some(("User", "active=True"))
    );
    assert_eq!(split_python_constructor_call("User()"), None);
    assert_eq!(split_python_constructor_call("(User(active=True))"), None);
    assert!(is_python_constructor_callee("models.User"));
    assert!(is_python_constructor_callee("_PrivateUser"));
    assert!(!is_python_constructor_callee("make_user"));
    assert_eq!(
        first_python_keyword_argument("ignored, active=True"),
        Some(("active", "True"))
    );
    assert_eq!(
        first_python_keyword_argument("label=\"a,b=c\", active=False"),
        Some(("label", "\"a,b=c\""))
    );
    assert_eq!(
        first_python_keyword_argument("meta={\"threshold\": \"a=b,c\"}"),
        Some(("meta", "{\"threshold\": \"a=b,c\"}"))
    );
    assert_eq!(python_keyword_argument_parts("not keyword"), None);
    assert_eq!(top_level_equals("metadata={\"a\": \"b=c\"}"), Some(8));
    assert_eq!(top_level_equals("metadata"), None);
    assert!(is_simple_python_model_field_value("\"active\""));
    assert!(is_simple_python_model_field_value("True"));
    assert!(is_simple_python_model_field_value("None"));
    assert!(is_simple_python_model_field_value("-1.25"));
    assert!(is_simple_python_model_field_value(".5"));
    assert!(!is_simple_python_model_field_value("."));
    assert!(!is_simple_python_model_field_value("-"));
    assert!(!is_simple_python_model_field_value("1.2.3"));
    assert!(!is_simple_python_model_field_value("make_value()"));
    assert_eq!(
        python_return_constructor_field_discriminator("return make_user(active=True)"),
        None
    );
    assert_eq!(
        python_return_constructor_field_discriminator("return User(active=make_value())"),
        None
    );
    assert_eq!(
        python_assignment_constructor_field_parts(
            "response = Response(status_code=422, detail=\"coupon expired\")"
        ),
        Some((
            "response".to_string(),
            "Response".to_string(),
            "status_code".to_string(),
            "422".to_string()
        ))
    );
    assert_eq!(
        python_assignment_constructor_field_parts("response.body = Response(status_code=422)"),
        None
    );
    assert_eq!(
        python_assignment_constructor_field_parts("response = make_response(status_code=422)"),
        None
    );
    assert_eq!(
        python_assignment_constructor_field_parts("response = Response(detail=message())"),
        None
    );
    assert_eq!(
        python_route_response_field_discriminator("status_code", "422").as_deref(),
        Some("response.status_code == 422")
    );
    assert_eq!(
        python_route_response_field_discriminator("detail", "\"coupon expired\"").as_deref(),
        Some("response.json()[\"detail\"] == \"coupon expired\"")
    );
    assert_eq!(
        python_route_response_field_discriminator("headers", "expected_headers").as_deref(),
        Some("response.headers == expected_headers")
    );
}

#[test]
fn construct_result_is_called_distinguishes_inline_from_bound() {
    // open-paren index of the first `(` in each fixture string (always present).
    let at = |s: &str| s.find('(').unwrap_or(0);
    // Inline construct-call `C(...)(...)`: the constructed instance is called.
    let inline = "Renderer()(None, event)";
    assert!(construct_result_is_called(inline, at(inline)));
    let inline_args = "Renderer(sort=True)(event)";
    assert!(construct_result_is_called(inline_args, at(inline_args)));
    // Bound local `x = C(...)` then a separate `x(...)`: NOT an inline call —
    // the constructor's `)` is followed by a newline, not `(`. Keeps the
    // local-callable case uncertain (consistent with #1221).
    let bound = "stop = stop_after_attempt(3)\n    stop(3)";
    assert!(!construct_result_is_called(bound, at(bound)));
    // Plain construction with no following call.
    let plain = "r = Renderer()";
    assert!(!construct_result_is_called(plain, at(plain)));
}

fn call_owner(owners: &[PythonOwner]) -> Result<&PythonOwner, String> {
    owners
        .iter()
        .find(|owner| owner.name == "__call__")
        .ok_or_else(|| "fixture defines a __call__ owner".to_string())
}

const STOP_SOURCE: &str = "class stop_after_attempt:\n    def __init__(self, max_attempt_number):\n        self.max_attempt_number = max_attempt_number\n\n    def __call__(self, attempt_number):\n        return attempt_number >= self.max_attempt_number\n";

#[test]
fn local_binding_relation_links_direct_and_surfaces_smoke_oracle() -> Result<(), String> {
    // The tenacity false-actionable shape: `stop = stop_after_attempt(3)`
    // bound once and called via `stop(3)` under a broad-boolean smoke oracle.
    let owners = extract_owners(Path::new("src/stop.py"), STOP_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_stop.py"),
        "import unittest\n\nfrom src.stop import stop_after_attempt\n\n\nclass StopTest(unittest.TestCase):\n    def test_stop_after_attempt(self):\n        stop = stop_after_attempt(3)\n        self.assertTrue(stop(3))\n",
    );
    let owner = call_owner(&owners)?;
    assert_eq!(
        related_test_relation(&tests[0], owner),
        Some(PythonRelationKind::LocalBinding),
        "single bound local called as `stop(3)` should link directly via local_binding"
    );

    let Some(finding) = classify_change(
        Path::new("src/stop.py"),
        6,
        "        return attempt_number >= self.max_attempt_number",
        &owners,
        &tests,
    ) else {
        return Err("changed return inside __call__ should classify".to_string());
    };
    // Must STAY weakly_exposed — a smoke oracle never credits `exposed`.
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Smoke,
        "the assertTrue(stop(3)) smoke oracle must be surfaced, not dropped to unknown"
    );
    Ok(())
}

#[test]
fn local_binding_does_not_fire_for_inline_construct_call() -> Result<(), String> {
    // Inline `C()(...)` is ConstructCall territory, not a bound local.
    let owners = extract_owners(Path::new("src/stop.py"), STOP_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_stop.py"),
        "from src.stop import stop_after_attempt\n\n\ndef test_inline():\n    assert stop_after_attempt(3)(3)\n",
    );
    let owner = call_owner(&owners)?;
    assert_eq!(
        related_test_relation(&tests[0], owner),
        Some(PythonRelationKind::ConstructCall),
        "inline construct-call must stay ConstructCall, not LocalBinding"
    );
    Ok(())
}

#[test]
fn local_binding_does_not_fire_for_reassigned_binding() -> Result<(), String> {
    // A rebound local is ambiguous: which construction is called is unclear.
    let owners = extract_owners(Path::new("src/stop.py"), STOP_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_stop.py"),
        "from src.stop import stop_after_attempt\n\n\ndef test_reassigned():\n    stop = stop_after_attempt(3)\n    stop = stop_after_attempt(4)\n    assert stop(3)\n",
    );
    let owner = call_owner(&owners)?;
    assert!(
        !local_binding_calls_owner(&tests[0], owner),
        "two constructions / reassigned binding must not link via local_binding"
    );
    Ok(())
}

#[test]
fn local_binding_does_not_fire_for_wrapper_keyword_argument() -> Result<(), String> {
    // `Retrying(stop=stop_after_attempt(3))` binds a wrapper, not the class —
    // the assignment target is `retrying`, not `stop_after_attempt(...)`.
    let owners = extract_owners(Path::new("src/stop.py"), STOP_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_stop.py"),
        "from src.stop import stop_after_attempt\nimport tenacity\n\n\ndef test_wrapper():\n    retrying = tenacity.Retrying(stop=stop_after_attempt(3))\n    assert retrying(lambda: None)\n",
    );
    let owner = call_owner(&owners)?;
    assert!(
        !local_binding_calls_owner(&tests[0], owner),
        "a keyword-argument construction inside a wrapper must not link via local_binding"
    );
    Ok(())
}

#[test]
fn local_binding_requires_importing_the_owner_class() -> Result<(), String> {
    // Guard B: a same-named local without importing the class must not link.
    let owners = extract_owners(Path::new("src/stop.py"), STOP_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_stop.py"),
        "def test_no_import():\n    stop = stop_after_attempt(3)\n    assert stop(3)\n",
    );
    let owner = call_owner(&owners)?;
    assert!(
        !local_binding_calls_owner(&tests[0], owner),
        "without importing the owner class, local_binding must not fire (Guard B)"
    );
    Ok(())
}

#[test]
fn binding_target_extracts_only_direct_identifier_assignment() {
    // Direct `local = Class(` extracts the bare identifier.
    let direct = "    stop = stop_after_attempt(3)\n";
    let idx = direct.find("stop_after_attempt(").unwrap_or(0);
    assert_eq!(
        binding_target_for_construction(direct, idx).as_deref(),
        Some("stop")
    );
    // Keyword argument is not an assignment target.
    let kwarg = "    retrying = Retrying(stop=stop_after_attempt(3))\n";
    let kidx = kwarg.find("stop_after_attempt(").unwrap_or(0);
    assert_eq!(binding_target_for_construction(kwarg, kidx), None);
    // Attribute target `self.x = Class(` is not a bare local.
    let attr = "    self.stop = stop_after_attempt(3)\n";
    let aidx = attr.find("stop_after_attempt(").unwrap_or(0);
    assert_eq!(binding_target_for_construction(attr, aidx), None);
}

#[test]
fn oracle_text_observes_token_requires_identifier_boundary() {
    // Whole-word matches still observe (preserves genuine sink alignment).
    assert!(oracle_text_observes_token(
        "assert raises(ValueError, match='Invalid key: x')",
        "key"
    ));
    assert!(oracle_text_observes_token("assert stop(3)", "stop"));
    assert!(oracle_text_observes_token(
        "assert x.max_buffer_size == 2",
        "max_buffer_size"
    ));
    // Substring co-occurrence must NOT observe: the confirmed false-exposed
    // vector — `buffer` (a changed-sink token) inside an unrelated
    // `buffered_stream` oracle from a different class.
    assert!(!oracle_text_observes_token(
        "assert buffered_stream.receive_exactly(10) == b\"x\"",
        "buffer"
    ));
    assert!(!oracle_text_observes_token("assert client.send()", "len"));
    assert!(!oracle_text_observes_token("assert keys() == []", "key"));
    assert!(!oracle_text_observes_token("anything", ""));
}

#[test]
fn classify_change_returns_exposed_when_related_test_has_strong_oracle() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    if amount >= 100:\n        return amount - 10\n    return amount\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "from src.pricing import apply_discount\n\n\ndef test_apply_discount():\n    assert apply_discount(100) == 90\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    if amount >= 100:",
        &owners,
        &tests,
    ) else {
        return Err("changed line inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(
        (finding.confidence - 0.6).abs() < 0.0001,
        "exposed Python preview confidence should be 0.6"
    );
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding
            .evidence
            .iter()
            .all(|entry| !entry.starts_with("missing_discriminator:"))
    );
    Ok(())
}

const SHOP_FEE_SOURCE: &str = "def fee(amount):\n    if amount < 0:\n        raise ValueError('negative')\n    return amount * 3\n";
const SHOP_FEE_NEW_LINE: &str = "    return amount * 3";
const SHOP_FEE_OLD_LINE: &str = "    return amount * 2";

fn classify_shop_fee(test_source: &str) -> Result<crate::domain::Finding, String> {
    let owners = extract_owners(Path::new("src/shop.py"), SHOP_FEE_SOURCE);
    let tests = extract_tests(Path::new("tests/test_shop.py"), test_source);
    classify_change_with_old(
        Path::new("src/shop.py"),
        4,
        SHOP_FEE_NEW_LINE,
        Some(SHOP_FEE_OLD_LINE),
        &owners,
        &tests,
    )
    .ok_or_else(|| "changed shop.fee return should classify".to_string())
}

fn assert_shop_fee_exposed(finding: &crate::domain::Finding) {
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    assert!(
        matches!(
            finding.oracle_alignment.as_deref(),
            Some("direct" | "alias")
        ),
        "unshadowed owner call must keep observation credit, got {:?}",
        finding.oracle_alignment
    );
}

fn assert_shop_fee_withholds_stand_in_credit(finding: &crate::domain::Finding, case: &str) {
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "{case}: a locally rebound owner call must not be exposed"
    );
    assert!(
        !matches!(
            finding.oracle_alignment.as_deref(),
            Some("direct" | "alias" | "changed_sink_token")
        ),
        "{case}: stand-in assertion must not observe the production return, got class={:?} alignment={:?} kind={:?} strength={:?}",
        finding.class,
        finding.oracle_alignment,
        finding.related_tests.first().map(|test| &test.oracle_kind),
        finding
            .related_tests
            .first()
            .map(|test| &test.oracle_strength)
    );
}

#[test]
fn locally_rebound_owner_call_does_not_credit_exposed_exact_value() -> Result<(), String> {
    // #8247: a test that imports the owner then rebinds that name to a
    // stand-in (Mock, aliased Mock, lambda, local def) asserts a fixed
    // payload. Native execution passes either production return; the
    // assertion never observes `fee`.
    let mock = classify_shop_fee(
        "from unittest.mock import Mock\nfrom src.shop import fee\n\n\ndef test_fee():\n    fee = Mock(return_value=30)\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&mock, "Mock");

    let aliased_mock = classify_shop_fee(
        "from unittest.mock import Mock\nfrom src.shop import fee as price\n\n\ndef test_fee():\n    price = Mock(return_value=30)\n    assert price(10) == 30\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&aliased_mock, "aliased Mock");

    let lambda = classify_shop_fee(
        "from src.shop import fee\n\n\ndef test_fee():\n    fee = lambda amount: 30\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&lambda, "lambda");

    let local_def = classify_shop_fee(
        "from src.shop import fee\n\n\ndef test_fee():\n    def fee(amount):\n        return 30\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&local_def, "local def");

    let bare_shadow = classify_shop_fee(
        "from src.shop import fee as price\n\n\ndef test_fee():\n    def fee(amount):\n        return 30\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&bare_shadow, "bare local def beside aliased import");

    // Unshadowed control: the same assertion on the imported owner must
    // keep exposed / exact_value / strong.
    let control = classify_shop_fee(
        "from src.shop import fee\n\n\ndef test_fee():\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_exposed(&control);
    Ok(())
}

#[test]
fn independent_nested_call_credits_only_the_owner_the_test_calls_by_name() -> Result<(), String> {
    // #9814: `fee(tax(10)) == tax(10)` pins the outer `fee`. The resolved
    // assertion reaches the finding's row, alignment and class together.
    let credited = classify_shop_fee(
        "from src.shop import fee\nfrom src.other import tax\n\n\ndef test_fee():\n    assert fee(tax(10)) == tax(10)\n",
    )?;
    assert_shop_fee_exposed(&credited);

    // Same spelling, different function: `fee` comes from another module.
    let foreign = classify_shop_fee(
        "from src.other import fee\nfrom src.other import tax\n\n\ndef test_fee():\n    assert fee(tax(10)) == tax(10)\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&foreign, "fee imported from another module");

    // Local and module-level rebinding of the outer callee.
    let rebound = classify_shop_fee(
        "from src.shop import fee\nfrom src.other import tax\n\n\ndef test_fee():\n    fee = lambda amount: amount\n    assert fee(tax(10)) == tax(10)\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&rebound, "local rebinding");

    // An import alias spells the callee differently, so the exact reading
    // (keyed on the bare spelling) is not applied: the demotion stays.
    let aliased = classify_shop_fee(
        "from src.shop import fee as charge\nfrom src.other import tax\n\n\ndef test_fee():\n    assert charge(tax(10)) == tax(10)\n",
    )?;
    assert_ne!(aliased.class, ExposureClass::Exposed);

    // A method named like the owner is a different owner.
    let method = classify_shop_fee(
        "from src.shop import fee\nfrom src.other import tax\n\n\ndef test_fee(shop):\n    assert shop.fee(tax(10)) == tax(10)\n",
    )?;
    assert_ne!(method.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn nested_helper_local_shadow_keeps_outer_owner_credit() -> Result<(), String> {
    // Binding `fee` only inside an uncalled helper does not shadow the
    // test's own assertion, which still calls the imported owner.
    let finding = classify_shop_fee(
        "from src.shop import fee\n\n\ndef test_fee():\n    def helper():\n        fee = lambda amount: 30\n        return fee(10)\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_exposed(&finding);
    Ok(())
}

#[test]
fn walrus_match_and_module_level_replacements_withhold_owner_credit() -> Result<(), String> {
    // #8247 residuals: each form rebinds `fee` before the assertion reads it.
    let walrus = classify_shop_fee(
        "from src.shop import fee\n\n\ndef test_fee():\n    if (fee := (lambda amount: 30)):\n        assert fee(10) == 30\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&walrus, "walrus target");

    let capture = classify_shop_fee(
        "from src.shop import fee\n\n\ndef test_fee():\n    match (lambda amount: 30):\n        case fee:\n            pass\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&capture, "match capture");

    let nested_capture = classify_shop_fee(
        "from src.shop import fee\n\n\ndef test_fee():\n    match [lambda amount: 30]:\n        case [fee]:\n            pass\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&nested_capture, "match sequence capture");

    let reassigned = classify_shop_fee(
        "from src.shop import fee\n\nfee = lambda amount: 30\n\n\ndef test_fee():\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&reassigned, "module-level reassignment");

    let redefined = classify_shop_fee(
        "from src.shop import fee\n\n\ndef fee(amount):\n    return 30\n\n\ndef test_fee():\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_withholds_stand_in_credit(&redefined, "module-level def");

    // Controls: a match that captures another name, a walrus on another
    // name, and an unrelated module-level binding keep the owner credit.
    let other_capture = classify_shop_fee(
        "from src.shop import fee\n\n\ndef test_fee():\n    match 1:\n        case other:\n            pass\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_exposed(&other_capture);
    let other_walrus = classify_shop_fee(
        "from src.shop import fee\n\nrate = 3\n\n\ndef test_fee():\n    if (feed := 1):\n        assert fee(10) == 30\n",
    )?;
    assert_shop_fee_exposed(&other_walrus);
    Ok(())
}

#[test]
fn assertion_on_a_receiver_not_bound_to_the_owner_class_is_not_owner_identity() -> Result<(), String>
{
    // #8247: the test body binds `TokenValidator` elsewhere, but the asserted
    // `.validate(` runs on an unrelated class.
    let owners = extract_owners(Path::new("src/auth.py"), AUTH_SOURCE);
    let classify = |source: &str| -> Result<crate::domain::Finding, String> {
        let tests = extract_tests(Path::new("tests/test_auth.py"), source);
        classify_change(
            Path::new("src/auth.py"),
            6,
            AUTH_CHANGED_LINE,
            &owners,
            &tests,
        )
        .ok_or_else(|| "changed return inside validate should classify".to_string())
    };
    for (label, source) in [
        (
            "local receiver",
            "from src.auth import TokenValidator\nfrom src.billing import PaymentProcessor\n\n\ndef test_validate():\n    validator = TokenValidator([\"a\"])\n    validator.validate(\"a\")\n    proc = PaymentProcessor()\n    assert proc.validate(\"a\") == True\n",
        ),
        (
            "inline receiver",
            "from src.auth import TokenValidator\nfrom src.billing import PaymentProcessor\n\n\ndef test_validate():\n    TokenValidator([\"a\"]).validate(\"a\")\n    assert PaymentProcessor().validate(\"a\") == True\n",
        ),
        (
            // #19180: an attribute read without a call is judged the same way.
            "attribute of another class",
            "from src.auth import TokenValidator\n\n\nclass Flags:\n    validate = True\n\n\ndef test_validate():\n    validator = TokenValidator([\"a\"])\n    validator.validate(\"a\")\n    assert Flags.validate == True\n",
        ),
        (
            "attribute of another instance",
            "from types import SimpleNamespace\nfrom src.auth import TokenValidator\n\n\ndef test_validate():\n    validator = TokenValidator([\"a\"])\n    validator.validate(\"a\")\n    flags = SimpleNamespace(validate=True)\n    assert flags.validate == True\n",
        ),
        (
            // An uncalled bound method object beside a foreign call observes
            // nothing of the owner's result (review of #19195).
            "uncalled bound method beside a foreign call",
            "from src.auth import TokenValidator\nfrom src.billing import PaymentProcessor\n\n\ndef test_validate():\n    validator = TokenValidator([\"a\"])\n    validator.validate(\"a\")\n    assert [PaymentProcessor().validate(\"a\"), validator.validate][0] == True\n",
        ),
    ] {
        let finding = classify(source)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: an unbound asserted receiver must not credit exposed"
        );
    }
    // Controls: the bound receiver asserted beside a foreign one, and the
    // bound receiver alone, keep exposed credit.
    for source in [
        "from src.auth import TokenValidator\nfrom src.billing import PaymentProcessor\n\n\ndef test_validate():\n    validator = TokenValidator([\"a\"])\n    proc = PaymentProcessor()\n    assert proc.validate(\"a\") == True\n    assert validator.validate(\"a\") == True\n",
        "from src.auth import TokenValidator\n\n\ndef test_validate():\n    assert TokenValidator([\"a\"]).validate(\"a\") == True\n",
        // #19180: a longer attribute name on a foreign object is not the
        // method name, so the bound call beside it still decides.
        "from types import SimpleNamespace\nfrom src.auth import TokenValidator\n\n\ndef test_validate():\n    validator = TokenValidator([\"a\"])\n    flags = SimpleNamespace(validated=True)\n    assert flags.validated == validator.validate(\"a\")\n",
    ] {
        assert_eq!(classify(source)?.class, ExposureClass::Exposed);
    }
    Ok(())
}

#[test]
fn genuine_alias_local_import_and_unrelated_helper_keep_owner_credit() -> Result<(), String> {
    let aliased = classify_shop_fee(
        "from src.shop import fee as price\n\n\ndef test_fee():\n    assert price(10) == 30\n",
    )?;
    assert_shop_fee_exposed(&aliased);

    let local_import = classify_shop_fee(
        "def test_fee():\n    from src.shop import fee\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_exposed(&local_import);

    let unrelated = classify_shop_fee(
        "from src.shop import fee\n\n\ndef test_fee():\n    def helper(amount):\n        return 30\n    assert fee(10) == 30\n",
    )?;
    assert_shop_fee_exposed(&unrelated);
    Ok(())
}

fn classify_shop_fee_across(test_files: &[(&str, &str)]) -> Result<crate::domain::Finding, String> {
    let owners = extract_owners(Path::new("src/shop.py"), SHOP_FEE_SOURCE);
    let tests: Vec<_> = test_files
        .iter()
        .flat_map(|(path, source)| extract_tests(Path::new(path), source))
        .collect();
    classify_change_with_old(
        Path::new("src/shop.py"),
        4,
        SHOP_FEE_NEW_LINE,
        Some(SHOP_FEE_OLD_LINE),
        &owners,
        &tests,
    )
    .ok_or_else(|| "changed shop.fee return should classify".to_string())
}

#[test]
fn another_tests_owner_alias_does_not_credit_a_different_function() -> Result<(), String> {
    // #8247: `quote` is `src.fixed.fixed` in the asserting test; an unrelated,
    // uncalling test that imports the owner as `quote` must not make that
    // assertion observe `fee`.
    const ASSERTING: (&str, &str) = (
        "tests/test_shop.py",
        "from src.shop import fee as real_fee\nfrom src.fixed import fixed as quote\n\n\ndef test_fee_return():\n    real_fee(10)\n    assert quote(10) == 30\n",
    );
    const DONOR: (&str, &str) = (
        "tests/test_catalog.py",
        "def test_catalog_binding():\n    from src.shop import fee as quote\n    assert 1 == 1\n",
    );
    let borrowed = classify_shop_fee_across(&[ASSERTING, DONOR])?;
    assert_shop_fee_withholds_stand_in_credit(&borrowed, "alias borrowed from another test");

    // The donor changes nothing when its alias is renamed.
    let renamed_donor = (
        DONOR.0,
        "def test_catalog_binding():\n    from src.shop import fee as donor_fee\n    assert 1 == 1\n",
    );
    let control = classify_shop_fee_across(&[ASSERTING, renamed_donor])?;
    assert_shop_fee_withholds_stand_in_credit(&control, "renamed donor control");

    // Positive: the asserting test's own alias still observes the owner.
    let own = classify_shop_fee_across(&[
        (
            "tests/test_shop.py",
            "from src.shop import fee as quote\n\n\ndef test_fee_return():\n    assert quote(10) == 30\n",
        ),
        DONOR,
    ])?;
    assert_shop_fee_exposed(&own);
    Ok(())
}

const AUTH_SOURCE: &str = "class TokenValidator:\n    def __init__(self, valid):\n        self._valid = valid\n\n    def validate(self, token):\n        return token.strip() in self._valid\n";
const AUTH_CHANGED_LINE: &str = "        return token.strip() in self._valid";

#[test]
fn method_name_without_class_identity_stays_orthogonal() -> Result<(), String> {
    // False-`exposed` guard: the only related test exercises a DIFFERENT
    // class's same-named method (`PaymentProcessor.validate`) and never
    // imports the owner's class. The bare method-name token `validate` must
    // not credit `direct` alignment without owner-class identity.
    let owners = extract_owners(Path::new("src/auth.py"), AUTH_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_billing.py"),
        "from src.billing import PaymentProcessor\n\n\ndef test_billing_validate():\n    proc = PaymentProcessor()\n    assert proc.validate(\"card1234 \") == True\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/auth.py"),
        6,
        AUTH_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside validate should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a same-named method on an unrelated class must not credit exposed"
    );
    assert_eq!(finding.oracle_alignment.as_deref(), Some("orthogonal"));
    Ok(())
}

#[test]
fn method_name_with_class_import_identity_credits_exposed() -> Result<(), String> {
    // Identity preserved: the test imports and constructs the owner's class,
    // then observes its method under an exact-value oracle. The bare
    // method-name match is legitimate here, so `direct`/`exposed` stands.
    let owners = extract_owners(Path::new("src/auth.py"), AUTH_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_auth.py"),
        "from src.auth import TokenValidator\n\n\ndef test_auth_validate():\n    validator = TokenValidator([\"card1234\"])\n    assert validator.validate(\"card1234\") == True\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/auth.py"),
        6,
        AUTH_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside validate should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a test that imports and exercises the owner class keeps exposed credit"
    );
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn method_name_dead_import_does_not_credit_exposed() -> Result<(), String> {
    // Bypass guard: a DEAD import of the owner class (never used in the test
    // body) is not identity evidence. The test exercises a different class's
    // same-named method, so it must stay conservative.
    let owners = extract_owners(Path::new("src/auth.py"), AUTH_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_billing.py"),
        "from src.billing import PaymentProcessor\nfrom src.auth import TokenValidator\n\n\ndef test_billing_validate():\n    proc = PaymentProcessor()\n    assert proc.validate(\"card1234 \") == True\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/auth.py"),
        6,
        AUTH_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside validate should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a dead import of the owner class must not credit exposed"
    );
    assert_ne!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn method_owner_free_function_alias_does_not_credit_exposed() -> Result<(), String> {
    // Bypass guard: a same-named FREE function aliased from an unrelated
    // module must not credit `exposed`/`alias` for a method owner. The test
    // never imports or exercises the owner's class.
    let owners = extract_owners(Path::new("src/auth.py"), AUTH_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_helpers.py"),
        "from src.helpers import validate as run_check\n\n\ndef test_helpers_run_check():\n    assert run_check(\"data\") == True\n",
    );
    if let Some(finding) = classify_change(
        Path::new("src/auth.py"),
        6,
        AUTH_CHANGED_LINE,
        &owners,
        &tests,
    ) {
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "a same-named free-function alias must not credit exposed for a method owner"
        );
        assert_ne!(finding.oracle_alignment.as_deref(), Some("alias"));
    }
    Ok(())
}

#[test]
fn method_name_class_constructed_but_method_on_other_receiver_does_not_credit_exposed()
-> Result<(), String> {
    // Receiver-identity guard (the residual leak the #1253 class-import gate
    // left open): the owner class is imported AND constructed in real code, but
    // the strong oracle's `.validate(` runs on an UNRELATED receiver. Class
    // identity is present; receiver identity is not, so it must stay
    // conservative.
    let owners = extract_owners(Path::new("src/auth.py"), AUTH_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_billing.py"),
        "from src.auth import TokenValidator\nfrom src.billing import PaymentProcessor\n\n\ndef test_billing_validate():\n    reference = TokenValidator([\"card1234\"])\n    proc = PaymentProcessor()\n    assert proc.validate(\"card1234 \") == True\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/auth.py"),
        6,
        AUTH_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside validate should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "constructing the owner class is not enough; the asserted method ran on a different receiver"
    );
    assert_ne!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn method_name_inline_construct_call_credits_exposed() -> Result<(), String> {
    // Positive control: an inline `OwnerClass(...).method(...)` binds the
    // receiver to the owner class, and a strong exact-value oracle observes it.
    let owners = extract_owners(Path::new("src/auth.py"), AUTH_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_auth.py"),
        "from src.auth import TokenValidator\n\n\ndef test_auth_inline():\n    assert TokenValidator([\"card1234\"]).validate(\"card1234\") == True\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/auth.py"),
        6,
        AUTH_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside validate should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "inline construct-call binds the receiver to the owner class"
    );
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn method_name_classmethod_direct_call_credits_exposed() -> Result<(), String> {
    // Positive control: a classmethod called directly on the owner class
    // (`OwnerClass.method(...)`) is receiver-bound by construction.
    let source = "class TokenRegistry:\n    @classmethod\n    def lookup(cls, token):\n        return token.strip()\n";
    let owners = extract_owners(Path::new("src/registry.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_registry.py"),
        "from src.registry import TokenRegistry\n\n\ndef test_registry_lookup():\n    assert TokenRegistry.lookup(\"abc \") == \"abc\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/registry.py"),
        4,
        "        return token.strip()",
        &owners,
        &tests,
    ) else {
        return Err("changed return inside lookup should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a classmethod called on the owner class is receiver-bound"
    );
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

const SESSION_SOURCE: &str =
    "class Session:\n    def refresh(self):\n        self.status = \"active\"\n";
const SESSION_CHANGED_LINE: &str = "        self.status = \"active\"";

#[test]
fn attribute_sink_different_receiver_and_value_does_not_credit_exposed() -> Result<(), String> {
    // Cluster A guard: a changed attribute write `self.status = "active"` must
    // not credit `changed_sink_token` when the strong oracle observes a
    // DIFFERENT receiver's same-named attribute with a different value
    // (`conn.status == "closed"`) — pure attribute-name token coincidence.
    let owners = extract_owners(Path::new("src/session.py"), SESSION_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_session.py"),
        "from src.session import Session\n\n\ndef test_refresh(conn):\n    Session().refresh()\n    assert conn.status == \"closed\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/session.py"),
        3,
        SESSION_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed attribute write should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a different receiver AND different value must not credit exposed"
    );
    assert_ne!(
        finding.oracle_alignment.as_deref(),
        Some("changed_sink_token")
    );
    Ok(())
}

#[test]
fn attribute_sink_value_and_attr_observed_credits_exposed() -> Result<(), String> {
    // Positive control: observing the assigned VALUE together with the
    // attribute name (`assert s.status == "active"`) is change-specific
    // evidence, so the changed-sink token credit stands.
    let owners = extract_owners(Path::new("src/session.py"), SESSION_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_session.py"),
        "from src.session import Session\n\n\ndef test_refresh_status():\n    s = Session()\n    s.refresh()\n    assert s.status == \"active\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/session.py"),
        3,
        SESSION_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed attribute write should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "observing the assigned value and the attribute name keeps exposed"
    );
    assert_eq!(
        finding.oracle_alignment.as_deref(),
        Some("changed_sink_token")
    );
    Ok(())
}

#[test]
fn attribute_sink_common_value_without_attr_does_not_credit_exposed() -> Result<(), String> {
    // Common-literal guard: the assigned value "active" is ubiquitous;
    // observing it on a DIFFERENT attribute (`widget.state == "active"`) must
    // not credit, because the changed attribute name `status` is not
    // co-observed.
    let owners = extract_owners(Path::new("src/session.py"), SESSION_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_session.py"),
        "from src.session import Session\n\n\ndef test_refresh_widget(widget):\n    Session().refresh()\n    assert widget.state == \"active\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/session.py"),
        3,
        SESSION_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed attribute write should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a common assigned value on a different attribute must not credit exposed"
    );
    assert_ne!(
        finding.oracle_alignment.as_deref(),
        Some("changed_sink_token")
    );
    Ok(())
}

const HANDLER_SOURCE: &str = "def normalize(payload):\n    return payload.strip()\n";
const HANDLER_CHANGED_LINE: &str = "    return payload.strip()";

#[test]
fn free_function_imported_from_other_module_does_not_credit_exposed() -> Result<(), String> {
    // Cluster B guard: the changed free function is src.handler.normalize, but
    // the only related test imports a same-named normalize from src.checker.
    // The bare function-name token is not identity-bearing across modules.
    let owners = extract_owners(Path::new("src/handler.py"), HANDLER_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_checker.py"),
        "from src.checker import normalize\n\n\ndef test_checker_normalize():\n    assert normalize(\" ok \") == \"ok\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/handler.py"),
        2,
        HANDLER_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside normalize should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a same-named free function imported from a different module is not identity-bearing"
    );
    Ok(())
}

#[test]
fn free_function_imported_from_owner_module_credits_exposed() -> Result<(), String> {
    // Positive control: same-module import + a strong exact-value oracle.
    let owners = extract_owners(Path::new("src/handler.py"), HANDLER_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_handler.py"),
        "from src.handler import normalize\n\n\ndef test_handler_normalize():\n    assert normalize(\" ok \") == \"ok\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/handler.py"),
        2,
        HANDLER_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside normalize should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "importing the function from the owner's module is identity-bearing"
    );
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn free_function_relative_import_from_owner_module_credits_exposed() -> Result<(), String> {
    // Common package-local Python tests often use explicit relative imports.
    // Resolve the importing file's package before checking free-function
    // module identity so `from .handler import normalize` is not treated as
    // unrelated bare-name token coincidence.
    let owners = extract_owners(Path::new("src/handler.py"), HANDLER_SOURCE);
    let tests = extract_tests(
        Path::new("src/test_handler.py"),
        "from .handler import normalize\n\n\ndef test_handler_normalize_relative():\n    assert normalize(\" ok \") == \"ok\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/handler.py"),
        2,
        HANDLER_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside normalize should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a resolved relative import from the owner's module is identity-bearing"
    );
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn free_function_relative_import_from_sibling_module_stays_fail_closed() -> Result<(), String> {
    // Boundary: `from .other import normalize` resolves to `src.other`, not
    // the owner's `src.handler` module — identity must NOT be credited from
    // the bare-name token coincidence.
    let owners = extract_owners(Path::new("src/handler.py"), HANDLER_SOURCE);
    let tests = extract_tests(
        Path::new("src/test_handler.py"),
        "from .other import normalize\n\n\ndef test_handler_normalize_sibling():\n    assert normalize(\" ok \") == \"ok\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/handler.py"),
        2,
        HANDLER_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside normalize should classify".to_string());
    };
    if finding.class == ExposureClass::Exposed {
        return Err(format!(
            "a relative import from a different module was wrongly credited: {:?}",
            finding.class
        ));
    }
    Ok(())
}

#[test]
fn relative_import_escaping_the_package_fails_closed() -> Result<(), String> {
    // `from ...handler import normalize` from a shallow file traverses above
    // the package root: the resolver must fail closed to an empty module
    // rather than fabricate an identity.
    let owners = extract_owners(Path::new("src/handler.py"), HANDLER_SOURCE);
    let tests = extract_tests(
        Path::new("src/test_handler.py"),
        "from ...handler import normalize\n\n\ndef test_handler_normalize_overtraverse():\n    assert normalize(\" ok \") == \"ok\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/handler.py"),
        2,
        HANDLER_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside normalize should classify".to_string());
    };
    if finding.class == ExposureClass::Exposed {
        return Err(format!(
            "an over-traversing relative import was wrongly credited: {:?}",
            finding.class
        ));
    }
    Ok(())
}

#[test]
fn relative_import_of_same_stem_helper_in_sibling_package_stays_fail_closed() -> Result<(), String>
{
    // The P1 review case: `src/tests/test_handler.py` importing
    // `from .handler import normalize` resolves to `src.tests.handler` — a
    // DIFFERENT module with the same stem as the owner's `src.handler`.
    // Stem-only matching would wrongly credit identity here.
    let owners = extract_owners(Path::new("src/handler.py"), HANDLER_SOURCE);
    let tests = extract_tests(
        Path::new("src/tests/test_handler.py"),
        "from .handler import normalize\n\n\ndef test_handler_same_stem_helper():\n    assert normalize(\" ok \") == \"ok\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/handler.py"),
        2,
        HANDLER_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside normalize should classify".to_string());
    };
    if finding.class == ExposureClass::Exposed {
        return Err(format!(
            "a same-stem helper in a sibling package was wrongly credited: {:?}",
            finding.class
        ));
    }
    Ok(())
}

#[test]
fn vendored_same_stem_module_does_not_match_owner_identity() -> Result<(), String> {
    // `from src.vendor.handler import normalize` names a same-stem module in
    // a different package — full-path identity must reject it.
    let owners = extract_owners(Path::new("src/handler.py"), HANDLER_SOURCE);
    let tests = extract_tests(
        Path::new("src/tests/test_handler.py"),
        "from src.vendor.handler import normalize\n\n\ndef test_handler_vendored():\n    assert normalize(\" ok \") == \"ok\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/handler.py"),
        2,
        HANDLER_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside normalize should classify".to_string());
    };
    if finding.class == ExposureClass::Exposed {
        return Err(format!(
            "a vendored same-stem module was wrongly credited: {:?}",
            finding.class
        ));
    }
    Ok(())
}

#[test]
fn free_function_aliased_import_from_owner_module_credits_exposed() -> Result<(), String> {
    // Positive control: aliased same-module import (`as norm`) keeps identity.
    let owners = extract_owners(Path::new("src/handler.py"), HANDLER_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_handler.py"),
        "from src.handler import normalize as norm\n\n\ndef test_handler_normalize_alias():\n    assert norm(\" ok \") == \"ok\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/handler.py"),
        2,
        HANDLER_CHANGED_LINE,
        &owners,
        &tests,
    ) else {
        return Err("changed return inside normalize should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an aliased same-module import is identity-bearing"
    );
    assert_eq!(finding.oracle_alignment.as_deref(), Some("alias"));
    Ok(())
}

#[test]
fn free_function_changed_value_token_from_other_module_does_not_credit_exposed()
-> Result<(), String> {
    // Sibling-branch guard (#1249 lesson): even when a wrong-module test's
    // strong oracle observes the changed VALUE token ("ok"), the
    // changed_sink_token path must require free-function module identity too —
    // not just the direct/alias paths.
    let source = "def classify(payload):\n    return payload.strip() == \"ok\"\n";
    let owners = extract_owners(Path::new("src/handler.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_checker.py"),
        "from src.checker import classify\n\n\ndef test_checker_classify():\n    assert classify(\"ok\") == \"ok\"\n",
    );
    let Some(finding) = classify_change(
        Path::new("src/handler.py"),
        2,
        "    return payload.strip() == \"ok\"",
        &owners,
        &tests,
    ) else {
        return Err("changed return inside classify should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a changed-value token observed by a different-module test is not identity-bearing"
    );
    assert_ne!(
        finding.oracle_alignment.as_deref(),
        Some("changed_sink_token")
    );
    Ok(())
}

const SRC_LAYOUT_DISCOUNTS_SOURCE: &str =
    "def bulk_discount(quantity):\n    if quantity > 100:\n        return 0.15\n    return 0.0\n";
const SRC_LAYOUT_DISCOUNTS_CHANGED_LINE: &str = "    if quantity > 100:";

/// Classifies the `bulk_discount` boundary change for an owner at `owner_file`
/// against one strong exact-value test that imports it via `import_line` and
/// calls `bulk_discount(call_value)`, asserting that call's real outcome under
/// the unchanged `quantity > 100` source as `expected`. RIPR-SPEC-0028: the
/// caller decides whether that input sits on the changed `quantity == 100`
/// boundary — the only input where the old and new predicates disagree.
fn classify_src_layout_bulk_discount(
    owner_file: &str,
    import_line: &str,
    call_value: u64,
    expected: &str,
) -> Result<crate::domain::Finding, String> {
    let owners = extract_owners(Path::new(owner_file), SRC_LAYOUT_DISCOUNTS_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_discounts.py"),
        &format!(
            "{import_line}\n\n\ndef test_bulk_discount_threshold():\n    assert bulk_discount({call_value}) == {expected}\n"
        ),
    );
    assert_eq!(
        tests.len(),
        1,
        "fixture must parse exactly one pytest test for {import_line}"
    );
    classify_change(
        Path::new(owner_file),
        2,
        SRC_LAYOUT_DISCOUNTS_CHANGED_LINE,
        &owners,
        &tests,
    )
    .ok_or_else(|| format!("changed predicate in {owner_file} should classify"))
}

#[test]
fn src_layout_owner_imported_by_package_name_credits_exposed() -> Result<(), String> {
    // PyPA src layout: the owner lives at `src/pricing/discounts.py`, but the
    // import root is `src/`, so tests write `from pricing.discounts import ...`.
    // That is a real import of the owner's module and must carry free-function
    // module identity (before the fix it was `weakly_exposed` /
    // `strong_oracle_observes_different_sink`).
    //
    // The oracle call sits on the changed `quantity == 100` boundary (100 is
    // the input where `>` and `>=` disagree, RIPR-SPEC-0028), so the strong
    // exact-value oracle pins the changed predicate instead of only reaching it.
    let finding = classify_src_layout_bulk_discount(
        "src/pricing/discounts.py",
        "from pricing.discounts import bulk_discount",
        100,
        "0.0",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a src-layout package import of the owner module is identity-bearing"
    );
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn src_layout_owner_imported_with_src_prefix_still_credits_exposed() -> Result<(), String> {
    // Keep the repository-relative form: projects that put the repository root
    // on `sys.path` really do write `from src.pricing.discounts import ...`.
    // Boundary-pinned oracle call as above (RIPR-SPEC-0028).
    let finding = classify_src_layout_bulk_discount(
        "src/pricing/discounts.py",
        "from src.pricing.discounts import bulk_discount",
        100,
        "0.0",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn nested_src_layout_owner_imported_by_package_name_credits_exposed() -> Result<(), String> {
    // Monorepo src layout: `packages/billing/src/pricing/discounts.py` is
    // imported as `pricing.discounts` when `packages/billing/src` is the root.
    // Boundary-pinned oracle call as above (RIPR-SPEC-0028).
    let finding = classify_src_layout_bulk_discount(
        "packages/billing/src/pricing/discounts.py",
        "from pricing.discounts import bulk_discount",
        100,
        "0.0",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn src_layout_owner_called_off_boundary_does_not_credit_exposed() -> Result<(), String> {
    // RIPR-SPEC-0028 boundary rule, and the control for the tests above: reach
    // plus a strong oracle is not `exposed` unless the oracle observes the
    // changed sink. `quantity > 100` only changes behavior at
    // `quantity == 100`, and a call at 101 takes the same branch before and
    // after the change, so the direct src-layout import still carries module
    // identity but the finding fails closed to `weakly_exposed` and names the
    // missing boundary instead of crediting an oracle that cannot see it.
    let finding = classify_src_layout_bulk_discount(
        "src/pricing/discounts.py",
        "from pricing.discounts import bulk_discount",
        101,
        "0.15",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "a strong oracle that never calls the changed predicate boundary does not discriminate it"
    );
    assert_eq!(
        finding.oracle_alignment.as_deref(),
        Some("direct"),
        "the off-boundary downgrade must not be misread as a lost import identity"
    );
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|missing| missing.value == "quantity == 100"),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

#[test]
fn src_layout_same_named_function_from_other_module_does_not_credit_exposed() -> Result<(), String>
{
    // Discriminating negatives: stripping the `src` import root must not turn
    // a same-named function from a DIFFERENT module, or a bare stem/suffix of
    // the owner module path, into module identity. Only an exact module-path
    // match counts.
    for import_line in [
        "from pricing.other import bulk_discount",
        "from src.pricing.other import bulk_discount",
        "from discounts import bulk_discount",
        "from other.pricing.discounts import bulk_discount",
    ] {
        let finding = classify_src_layout_bulk_discount(
            "src/pricing/discounts.py",
            import_line,
            101,
            "0.15",
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "`{import_line}` is not the owner module and must not credit exposed"
        );
        assert_eq!(
            finding.alignment_reason.as_deref(),
            Some("strong_oracle_observes_different_sink"),
            "`{import_line}` must stay on the fail-closed orthogonal branch"
        );
    }
    Ok(())
}

#[test]
fn src_directory_below_repo_root_is_not_stripped_for_non_src_owner() -> Result<(), String> {
    // Only a directory literally named `src` is an import root. An owner at
    // `app/pricing/discounts.py` imported as `pricing.discounts` stays
    // unmatched (its module is `app.pricing.discounts`), so the fix does not
    // widen identity to arbitrary path suffixes.
    let finding = classify_src_layout_bulk_discount(
        "app/pricing/discounts.py",
        "from pricing.discounts import bulk_discount",
        101,
        "0.15",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_eq!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_different_sink")
    );
    Ok(())
}

#[test]
fn changed_sink_token_requires_delta_not_unchanged_operand() -> Result<(), String> {
    // #1276: the delta is `max` (the wrap); the oracle observes the UNCHANGED
    // operand `_balance` and never invokes the changed `balance` property, so it
    // does not discriminate the change. Must not credit changed_sink_token.
    let source = "class Account:\n    def __init__(self, balance):\n        self._balance = balance\n\n    @property\n    def balance(self):\n        return max(0, self._balance)\n";
    let owners = extract_owners(Path::new("src/account.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_account.py"),
        "from src.account import Account\n\n\ndef test_account_init():\n    account = Account(100)\n    assert account._balance == 100\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/account.py"),
        7,
        "        return max(0, self._balance)",
        Some("        return self._balance"),
        &owners,
        &tests,
    ) else {
        return Err("changed property body should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "an unchanged operand observed by the test is not the behavior delta"
    );
    assert_ne!(
        finding.oracle_alignment.as_deref(),
        Some("changed_sink_token")
    );
    Ok(())
}

#[test]
fn changed_sink_token_credits_when_oracle_observes_the_delta_value() -> Result<(), String> {
    // Positive control: the changed VALUE "paid" IS the delta, and the oracle
    // observes it on the same owner instance — the credit stands.
    let source = "class Invoice:\n    def __init__(self):\n        self.status = \"open\"\n\n    def settle(self):\n        self.status = \"paid\"\n";
    let owners = extract_owners(Path::new("src/invoice.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_invoice.py"),
        "from src.invoice import Invoice\n\n\ndef test_settle():\n    inv = Invoice()\n    inv.settle()\n    assert inv.status == \"paid\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/invoice.py"),
        6,
        "        self.status = \"paid\"",
        Some("        self.status = \"settled\""),
        &owners,
        &tests,
    ) else {
        return Err("changed field write should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "observing the changed value (the delta) credits exposed"
    );
    assert_eq!(
        finding.oracle_alignment.as_deref(),
        Some("changed_sink_token")
    );
    Ok(())
}

#[test]
fn empty_delta_operator_change_does_not_credit_unchanged_input_operand() -> Result<(), String> {
    // #1278: `+` -> `-` is an operator change with an EMPTY token delta. The only
    // strong oracle observes the UNCHANGED input parameter `count`, not the
    // changed return value, so the test does not discriminate the change. The
    // #1277 empty-delta fallback must NOT credit a value-family change on an
    // input operand.
    let source = "def next_value(count):\n    return count - 1\n";
    let owners = extract_owners(Path::new("src/counter.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_counter.py"),
        "from src.counter import next_value\n\n\ndef test_next():\n    count = 5\n    result = next_value(count)\n    assert count == 5\n    assert result > 0\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/counter.py"),
        2,
        "    return count - 1",
        Some("    return count + 1"),
        &owners,
        &tests,
    ) else {
        return Err("changed return body should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "an operator change observed only via an unchanged input operand is not exposed"
    );
    assert_ne!(
        finding.oracle_alignment.as_deref(),
        Some("changed_sink_token")
    );
    Ok(())
}

#[test]
fn empty_delta_predicate_change_does_not_credit_a_parameter_named_token() -> Result<(), String> {
    // #17434 (tomli `TOMLDecodeError.__init__`): `if pos >= len(doc):` ->
    // `if pos >= len(doc) and doc:` has an empty token delta, so the
    // control-flow fallback reads every line token. `doc` is an owner
    // parameter: the test's local `doc` and the pass-through field `e.doc`
    // (`self.doc = doc`) match it without observing which branch ran.
    let source = "class DecodeError(ValueError):\n    def __init__(self, msg, doc, pos):\n        if pos >= len(doc) and doc:\n            where = \"end of document\"\n        else:\n            where = f\"column {pos + 1}\"\n        ValueError.__init__(self, f\"{msg} (at {where})\")\n        self.doc = doc\n        self.pos = pos\n";
    let owners = extract_owners(Path::new("src/err.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_err.py"),
        "from src.err import DecodeError\n\n\ndef test_fields():\n    doc = \"v=1\"\n    e = DecodeError(\"bad\", doc, 1)\n    assert e.doc == doc\n    assert str(e) == \"bad (at column 2)\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/err.py"),
        3,
        "        if pos >= len(doc) and doc:",
        Some("        if pos >= len(doc):"),
        &owners,
        &tests,
    ) else {
        return Err("changed predicate should classify".to_string());
    };
    assert_ne!(
        finding.oracle_alignment.as_deref(),
        Some("changed_sink_token"),
        "a parameter name is an input operand, not the changed branch"
    );
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn empty_delta_operator_change_stays_exposed_when_oracle_observes_owner_output()
-> Result<(), String> {
    // #1278 inverse control: the same operator change IS exposed when a strong
    // oracle observes the owner's OUTPUT by calling it (the `direct` path), not
    // via an input operand. This proves operator-change discrimination is
    // preserved when the test actually exercises the changed value.
    let source = "def next_value(count):\n    return count - 1\n";
    let owners = extract_owners(Path::new("src/counter.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_counter.py"),
        "from src.counter import next_value\n\n\ndef test_next():\n    assert next_value(5) == 4\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/counter.py"),
        2,
        "    return count - 1",
        Some("    return count + 1"),
        &owners,
        &tests,
    ) else {
        return Err("changed return body should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "observing the owner's output (the call result) discriminates the operator change"
    );
    Ok(())
}

#[test]
fn empty_delta_predicate_change_still_credits_outcome_oracle() -> Result<(), String> {
    // #1278 preserve: a CONTROL-flow operator change (`<=` -> `<`) keeps the
    // empty-delta fallback — an outcome oracle (`pytest.raises`) discriminates the
    // changed branch, mirroring `python_cross_file_construct_call`.
    let source = "class Formatter:\n    def __call__(self, event):\n        for key in event:\n            if any(c < \" \" for c in key):\n                raise ValueError(f'Invalid key: \"{key}\"')\n        return \",\".join(event)\n";
    let owners = extract_owners(Path::new("src/formatter.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_render.py"),
        "import pytest\n\nfrom src.formatter import Formatter\n\n\ndef test_rejects_space_in_key():\n    with pytest.raises(ValueError, match='Invalid key'):\n        Formatter()({\"bad key\": \"value\"})\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/formatter.py"),
        4,
        "            if any(c < \" \" for c in key):",
        Some("            if any(c <= \" \" for c in key):"),
        &owners,
        &tests,
    ) else {
        return Err("changed predicate should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a control-flow operator change observed by an outcome oracle stays exposed"
    );
    // RIPR-SPEC-0028 boundary rule: the construct-call passes a dict, not a
    // literal owner argument, so the boundary gate cannot see the activating
    // input and keeps the oracle verdict with a named limitation.
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.starts_with("boundary_activation_unresolved: ")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn local_assignment_operator_change_does_not_credit_input_operand() -> Result<(), String> {
    // #1288: `total = base + bonus` -> `base - bonus` is a plain LOCAL ASSIGNMENT
    // with an empty token delta. `classify_probe_shape` defaults it to Control, so
    // the #1278 gate (keyed on delta_kind == Control) wrongly kept the operand
    // fallback and credited the UNCHANGED input `base`. The precise control-flow
    // line check must withhold the fallback for a non-control assignment.
    let source = "def compute(base, bonus):\n    total = base - bonus\n    return total\n";
    let owners = extract_owners(Path::new("src/calc.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_calc.py"),
        "from src.calc import compute\n\n\ndef test_base_unchanged():\n    base = 10\n    compute(base, 3)\n    assert base == 10\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/calc.py"),
        2,
        "    total = base - bonus",
        Some("    total = base + bonus"),
        &owners,
        &tests,
    ) else {
        return Err("changed local assignment should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a local-assignment operator change observed only via an unchanged input operand is not exposed"
    );
    assert_ne!(
        finding.oracle_alignment.as_deref(),
        Some("changed_sink_token")
    );
    Ok(())
}

#[test]
fn augmented_assignment_operator_change_does_not_credit_input_operand() -> Result<(), String> {
    // #1288: augmented assignment `acc += step` -> `acc -= step` likewise defaults
    // to Control in classify_probe_shape; the precise control-flow check must
    // withhold the operand fallback for the unchanged input `step`.
    let source = "def accumulate(values, step):\n    acc = 0\n    for value in values:\n        acc -= step\n    return acc\n";
    let owners = extract_owners(Path::new("src/agg.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_agg.py"),
        "from src.agg import accumulate\n\n\ndef test_step_unchanged():\n    step = 2\n    accumulate([1, 2, 3], step)\n    assert step == 2\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/agg.py"),
        4,
        "        acc -= step",
        Some("        acc += step"),
        &owners,
        &tests,
    ) else {
        return Err("changed augmented assignment should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "an augmented-assignment operator change observed only via an unchanged input is not exposed"
    );
    Ok(())
}

#[test]
fn annotation_only_def_change_emits_no_probe() -> Result<(), String> {
    // #1289: changing only a parameter annotation (`int` -> `str`) has no runtime
    // behavior; Python does not enforce annotations. No probe must be emitted.
    let source = "def discount(amount: str) -> int:\n    return amount\n";
    let owners = extract_owners(Path::new("src/pricing.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "from src.pricing import discount\n\n\ndef test_discount_passthrough():\n    assert discount(100) == 100\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/pricing.py"),
        1,
        "def discount(amount: str) -> int:",
        Some("def discount(amount: int) -> int:"),
        &owners,
        &tests,
    );
    assert!(
        finding.is_none(),
        "an annotation-only def change carries no behavior delta and must emit no probe"
    );
    Ok(())
}

#[test]
fn return_annotation_only_change_emits_no_probe() -> Result<(), String> {
    // #1289: a return-annotation-only change is likewise a no-op.
    let source = "def parse(text):\n    return int(text)\n";
    let owners = extract_owners(Path::new("src/p.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_p.py"),
        "from src.p import parse\n\n\ndef test_parse():\n    assert parse(\"4\") == 4\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/p.py"),
        1,
        "def parse(text) -> str:",
        Some("def parse(text) -> int:"),
        &owners,
        &tests,
    );
    assert!(
        finding.is_none(),
        "a return-annotation-only change must emit no probe"
    );
    Ok(())
}

#[test]
fn default_value_change_in_def_still_classifies() -> Result<(), String> {
    // #1289 safety: a DEFAULT-VALUE change on a def header is behavioral and must
    // NOT be mistaken for an annotation-only change. The skeleton captures default
    // value source text, so this differs and is still analyzed.
    let source = "def page(size=20):\n    return size\n";
    let owners = extract_owners(Path::new("src/page.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_page.py"),
        "from src.page import page\n\n\ndef test_page_default():\n    assert page() == 20\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/page.py"),
        1,
        "def page(size=20):",
        Some("def page(size=10):"),
        &owners,
        &tests,
    );
    assert!(
        finding.is_some(),
        "a default-value change is behavioral and must still classify (not suppressed as annotation-only)"
    );
    Ok(())
}

#[test]
fn annotation_only_detection_is_conservative() {
    // Annotation-only (suppress):
    assert!(is_annotation_only_def_change(
        "def f(x: int):",
        "def f(x: str):"
    ));
    assert!(is_annotation_only_def_change(
        "def f(x) -> int:",
        "def f(x) -> str:"
    ));
    assert!(is_annotation_only_def_change(
        "    def m(self, a: int, b: Dict[str, int]) -> None:",
        "    def m(self, a: str, b: Dict[str, str]) -> None:"
    ));
    // NOT annotation-only (must still analyze):
    assert!(!is_annotation_only_def_change("def f(x=1):", "def f(x=2):")); // default value
    assert!(!is_annotation_only_def_change("def f(a):", "def f(b):")); // param rename
    assert!(!is_annotation_only_def_change("def f(a):", "def f(a, b):")); // added param
    assert!(!is_annotation_only_def_change(
        "def f(x):",
        "async def f(x):"
    )); // async-ness
    assert!(!is_annotation_only_def_change("def f(x):", "def f(x):")); // identical
    assert!(!is_annotation_only_def_change(
        "    return x + 1",
        "    return x - 1"
    )); // not a def
    // #11888 object-base-only class header (suppress):
    assert!(is_annotation_only_def_change(
        "class Box(object):",
        "class Box:"
    ));
    assert!(is_annotation_only_def_change("class Box():", "class Box:"));
    assert!(is_annotation_only_def_change(
        "class Box:",
        "class Box(object):"
    ));
    // NOT object-base-only (must still analyze):
    assert!(!is_annotation_only_def_change(
        "class Box(object, Mixin):",
        "class Box:"
    ));
    assert!(!is_annotation_only_def_change(
        "class Box(Base):",
        "class Box:"
    ));
    assert!(!is_annotation_only_def_change(
        "class Box(object, metaclass=M):",
        "class Box:"
    ));
    assert!(!is_annotation_only_def_change(
        "class Box(object):",
        "class Crate:"
    ));
    assert!(!is_annotation_only_def_change(
        "class Box(\n    object):",
        "class Box:"
    ));
}

#[test]
fn object_base_only_class_header_change_emits_no_probe() -> Result<(), String> {
    // #11888: pyupgrade-style `class Box(object):` -> `class Box:` is behavior-preserving.
    let source = concat!(
        "class Box(object):\n",
        "    def __init__(self, value):\n",
        "        self.value = value\n\n",
        "    def double(self):\n",
        "        return self.value * 2\n"
    );
    let owners = extract_owners(Path::new("src/box.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_box.py"),
        "from src.box import Box\n\n\ndef test_double():\n    assert Box(2).double() == 4\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/box.py"),
        1,
        "class Box:",
        Some("class Box(object):"),
        &owners,
        &tests,
    );
    assert!(
        finding.is_none(),
        "removing the legacy object base from a class header must emit no probe"
    );
    Ok(())
}

#[test]
fn bare_var_annotation_only_change_at_module_scope_emits_no_probe() -> Result<(), String> {
    // #1289: a module-scope annotated variable whose ONLY change is the
    // annotation (`int` -> `str`, value unchanged) has no runtime behavior —
    // Python does not enforce annotations at module scope. No probe.
    let source = "CACHE_TTL: str = 30\n\n\ndef get_ttl():\n    return CACHE_TTL\n";
    let owners = extract_owners(Path::new("src/config.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_config.py"),
        "from src.config import get_ttl\n\n\ndef test_ttl():\n    assert get_ttl() == 30\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/config.py"),
        1,
        "CACHE_TTL: str = 30",
        Some("CACHE_TTL: int = 30"),
        &owners,
        &tests,
    );
    assert!(
        finding.is_none(),
        "a module-scope annotation-only var change carries no behavior delta and must emit no probe"
    );
    Ok(())
}

#[test]
fn bare_var_annotation_only_change_no_value_emits_no_probe() -> Result<(), String> {
    // #1289: a pure annotation with no value (`x: int` -> `x: str`) is also a
    // no-op at module scope when only the annotation differs.
    let source = "LABEL: str\n\n\ndef get_label():\n    return LABEL\n";
    let owners = extract_owners(Path::new("src/config.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_config.py"),
        "from src.config import get_label\n\n\ndef test_label():\n    assert get_label() == \"x\"\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/config.py"),
        1,
        "LABEL: str",
        Some("LABEL: int"),
        &owners,
        &tests,
    );
    assert!(
        finding.is_none(),
        "a pure annotation change (no value) at module scope must emit no probe"
    );
    Ok(())
}

#[test]
fn bare_var_value_change_still_classifies() -> Result<(), String> {
    // #1289 safety: a VALUE change on an annotated variable is behavioral
    // and must NOT be suppressed. The skeleton captures the value source, so
    // `= 5` vs `= 6` differs and the line is still analyzed.
    let source = "LIMIT: int = 6\n\n\ndef get_limit():\n    return LIMIT\n";
    let owners = extract_owners(Path::new("src/config.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_config.py"),
        "from src.config import get_limit\n\n\ndef test_limit():\n    assert get_limit() == 6\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/config.py"),
        1,
        "LIMIT: int = 6",
        Some("LIMIT: int = 5"),
        &owners,
        &tests,
    );
    assert!(
        finding.is_some(),
        "a value change is behavioral and must still classify (not suppressed as annotation-only)"
    );
    Ok(())
}

#[test]
fn bare_var_annotation_change_in_class_body_still_classifies() -> Result<(), String> {
    // #1289 safety: an annotation-only change INSIDE a class body is NOT
    // suppressed — `@dataclass`/Pydantic make class-body annotations
    // runtime-meaningful, and base-class tracking does not exist yet. The
    // guard is module-scope only; fail closed for class bodies.
    let source =
        "class Config:\n    ttl: str = 30\n\n    def get(self):\n        return self.ttl\n";
    let owners = extract_owners(Path::new("src/config.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_config.py"),
        "from src.config import Config\n\n\ndef test_ttl():\n    assert Config().get() == 30\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/config.py"),
        2,
        "    ttl: str = 30",
        Some("    ttl: int = 30"),
        &owners,
        &tests,
    );
    assert!(
        finding.is_some(),
        "a class-body annotation-only change must still classify (fail closed for class bodies)"
    );
    Ok(())
}

/// #23256: Python never evaluates or stores the annotation of a name in a
/// function body, so an edit to it alone is no behavior. A value edit on the
/// same line, an attribute target, a second statement on the line, an
/// annotation that binds a name or yields, and a class written inside the
/// function keep their findings.
#[test]
fn local_annotation_only_change_in_a_function_emits_no_probe() -> Result<(), String> {
    let tests = extract_tests(
        Path::new("tests/test_mod.py"),
        "from src.mod import f\n\n\ndef test_f():\n    assert f(1) == 1\n",
    );
    let run = |source: &str, line: usize, new: &str, old: &str| {
        let owners = extract_owners(Path::new("src/mod.py"), source);
        classify_change_with_source(
            Path::new("src/mod.py"),
            line,
            new,
            Some(old),
            &owners,
            &tests,
            Some(source),
        )
    };
    let local = "def f(n):\n    env: str | None = None\n    if env is None:\n        env = n\n    return env\n";
    if run(
        local,
        2,
        "    env: str | None = None",
        "    env: int | None = None",
    )
    .is_some()
    {
        return Err("a local's annotation alone must emit no probe".to_string());
    }
    // Nothing applies an operator in a local's annotation (#21137, the
    // packaging `Pylock.select` instance).
    if run(
        local,
        2,
        "    env: str & None = None",
        "    env: str | None = None",
    )
    .is_some()
    {
        return Err("an operator in a local's annotation must emit no probe".to_string());
    }
    if run(
        local,
        2,
        "    env: -str | None = None",
        "    env: str | None = None",
    )
    .is_some()
    {
        return Err("a unary operator in a local's annotation must emit no probe".to_string());
    }
    if run(
        local,
        2,
        "    env: str & (kind := None) = None",
        "    env: str | None = None",
    )
    .is_none()
    {
        return Err("a walrus under an operator must still classify".to_string());
    }
    let bare = "def f(n):\n    if n:\n        env: str\n    env = n\n    return env\n";
    if run(bare, 3, "        env: str", "        env: int").is_some() {
        return Err("a bare local annotation under an `if` must emit no probe".to_string());
    }
    if run(
        local,
        2,
        "    env: str | None = None",
        "    env: str | None = 0",
    )
    .is_none()
    {
        return Err("a value edit on an annotated local must still classify".to_string());
    }
    let nested = "def f(n):\n    class Row:\n        env: str = n\n\n    return Row.env\n";
    if run(nested, 3, "        env: str = n", "        env: int = n").is_none() {
        return Err("a class body inside a function must still classify".to_string());
    }
    // There the operator runs when the class body does.
    let nested_op =
        "def f(n):\n    class Row:\n        env: str & None = n\n\n    return Row.env\n";
    if run(
        nested_op,
        3,
        "        env: str & None = n",
        "        env: str | None = n",
    )
    .is_none()
    {
        return Err("an operator in a class inside a function must still classify".to_string());
    }
    let attribute = "def f(n):\n    f.env: str = n\n    return f.env\n";
    if run(attribute, 2, "    f.env: str = n", "    f.env: int = n").is_none() {
        return Err("an attribute target must still classify".to_string());
    }
    // The statement after the `;` changed too.
    let second = "def f(n):\n    env: str = n; other = 0\n    return other\n";
    if run(
        second,
        2,
        "    env: str = n; other = 0",
        "    env: int = n; other = n",
    )
    .is_none()
    {
        return Err("a changed second statement on the line must still classify".to_string());
    }
    // A walrus makes `kind` a local of `f`; a `yield` makes `f` a generator.
    let binds = "def f(n):\n    seen = kind\n    env: (kind := str) = n\n    return env\n";
    if run(binds, 3, "    env: (kind := str) = n", "    env: kind = n").is_none() {
        return Err("an annotation that binds a name must still classify".to_string());
    }
    let yields = "def f(n):\n    env: (yield) = n\n    return n\n";
    if run(yields, 2, "    env: (yield) = n", "    env: int = n").is_none() {
        return Err("an annotation that yields must still classify".to_string());
    }
    let plain = "def f(n):\n    env: int = n\n    return n\n";
    if run(plain, 2, "    env: int = n", "    env: (yield) = n").is_none() {
        return Err("an annotation that stops yielding must still classify".to_string());
    }
    // A header written over several lines is still the function's header.
    let long_header = "def f(\n    n,\n):\n    env: str = n\n    return env\n";
    if run(long_header, 4, "    env: str = n", "    env: int = n").is_some() {
        return Err("a local under a multi-line header must emit no probe".to_string());
    }
    // Text of a string that reads like a `def` is not the scope of the line.
    let template = "class Row:\n    TEMPLATE = \"\"\"\ndef main():\n    pass\n\"\"\"\n    env: str = 1\n\n\ndef f(n):\n    return n\n";
    if run(template, 6, "    env: str = 1", "    env: int = 1").is_none() {
        return Err(
            "a class field below a string that spells `def` must still classify".to_string(),
        );
    }
    // A line continued with a backslash is part of a longer statement: here
    // the changed name is the value the lambda returns.
    let continued = "def f(n):\n    pick = lambda \\\n    env: str\n    return pick(n)\n";
    if run(continued, 3, "    env: str", "    env: int").is_none() {
        return Err("a lambda body on a continued line must still classify".to_string());
    }
    Ok(())
}

#[test]
fn non_annotation_assignment_still_classifies() -> Result<(), String> {
    // #1289 safety: a plain assignment (`x = 5`, no annotation) is not an
    // annotated variable and must classify normally.
    let source = "COUNT = 6\n\n\ndef get_count():\n    return COUNT\n";
    let owners = extract_owners(Path::new("src/config.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_config.py"),
        "from src.config import get_count\n\n\ndef test_count():\n    assert get_count() == 6\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/config.py"),
        1,
        "COUNT = 6",
        Some("COUNT = 5"),
        &owners,
        &tests,
    );
    assert!(
        finding.is_some(),
        "a plain assignment (no annotation) must still classify"
    );
    Ok(())
}

#[test]
fn is_annotation_only_var_change_is_conservative() {
    // Annotation-only (suppress):
    assert!(is_annotation_only_var_change("x: int = 5", "x: str = 5")); // value identical
    assert!(is_annotation_only_var_change("x: int", "x: str")); // no value either side
    assert!(is_annotation_only_var_change(
        "MAX: List[int] = []",
        "MAX: List[str] = []"
    )); // subscripted annotation, value identical
    // NOT annotation-only (must still analyze):
    assert!(!is_annotation_only_var_change("x: int = 5", "x: int = 6")); // value changed
    // `&` between types raises where the annotation is evaluated.
    assert!(!is_annotation_only_var_change(
        "x: int | None = 5",
        "x: int & None = 5"
    ));
    assert!(!is_annotation_only_var_change("x: int", "x: int = 5")); // value added
    assert!(!is_annotation_only_var_change("x: int = 5", "x: int")); // value removed
    assert!(!is_annotation_only_var_change("a: int = 5", "b: int = 5")); // target rename
    assert!(!is_annotation_only_var_change("x: int = 5", "x: int = 5")); // identical
    assert!(!is_annotation_only_var_change("x = 5", "x = 6")); // not an annotation
    assert!(!is_annotation_only_var_change(
        "    return x + 1",
        "    return x - 1"
    )); // not an assignment at all
}

#[test]
fn dict_changed_element_sibling_key_oracle_not_exposed() -> Result<(), String> {
    // #1290: the changed key is `port`, but the only strong oracle observes the
    // unchanged SIBLING key `host`, so it does not discriminate the change.
    let source = "def build_config():\n    return {\"host\": \"localhost\", \"port\": 9090}\n";
    let owners = extract_owners(Path::new("src/conf.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_conf.py"),
        "from src.conf import build_config\n\n\ndef test_host():\n    assert build_config()[\"host\"] == \"localhost\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/conf.py"),
        2,
        "    return {\"host\": \"localhost\", \"port\": 9090}",
        Some("    return {\"host\": \"localhost\", \"port\": 8080}"),
        &owners,
        &tests,
    ) else {
        return Err("changed dict literal should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "an oracle observing a sibling dict key does not discriminate the changed key"
    );
    Ok(())
}

#[test]
fn dict_changed_element_observed_value_stays_exposed() -> Result<(), String> {
    // #1290 preserve: the oracle observes the CHANGED key's new value, so it
    // genuinely discriminates the change.
    let source = "def build_config():\n    return {\"host\": \"localhost\", \"port\": 9090}\n";
    let owners = extract_owners(Path::new("src/conf.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_conf.py"),
        "from src.conf import build_config\n\n\ndef test_port():\n    assert build_config()[\"port\"] == 9090\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/conf.py"),
        2,
        "    return {\"host\": \"localhost\", \"port\": 9090}",
        Some("    return {\"host\": \"localhost\", \"port\": 8080}"),
        &owners,
        &tests,
    ) else {
        return Err("changed dict literal should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "observing the changed key's value discriminates the change"
    );
    Ok(())
}

#[test]
fn list_changed_element_sibling_index_oracle_not_exposed() -> Result<(), String> {
    // #1290: index 1 changed (`search` -> `browse`), but the only strong oracle
    // observes the unchanged SIBLING index 0, so it does not discriminate.
    let source = "def route_order():\n    return [\"index\", \"browse\", \"detail\"]\n";
    let owners = extract_owners(Path::new("src/routes.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_routes.py"),
        "from src.routes import route_order\n\n\ndef test_first():\n    assert route_order()[0] == \"index\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/routes.py"),
        2,
        "    return [\"index\", \"browse\", \"detail\"]",
        Some("    return [\"index\", \"search\", \"detail\"]"),
        &owners,
        &tests,
    ) else {
        return Err("changed list literal should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "an oracle observing a sibling list index does not discriminate the changed index"
    );
    Ok(())
}

#[test]
fn list_changed_element_observed_index_stays_exposed() -> Result<(), String> {
    // #1290 preserve: observing the changed index credits.
    let source = "def route_order():\n    return [\"index\", \"browse\", \"detail\"]\n";
    let owners = extract_owners(Path::new("src/routes.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_routes.py"),
        "from src.routes import route_order\n\n\ndef test_second():\n    assert route_order()[1] == \"browse\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/routes.py"),
        2,
        "    return [\"index\", \"browse\", \"detail\"]",
        Some("    return [\"index\", \"search\", \"detail\"]"),
        &owners,
        &tests,
    ) else {
        return Err("changed list literal should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "observing the changed index discriminates the change"
    );
    Ok(())
}

#[test]
fn fstring_return_is_not_treated_as_dict_literal() -> Result<(), String> {
    // #1290 follow-up regression guard: an f-string `f"{value:.3f}"` contains `{`
    // and `}` but is NOT a dict literal — it must not be gated by the dict-element
    // check. A genuine f-string discriminator stays exposed.
    assert!(parse_dict_literal_fields("    return f\"{value:.3f}\"").is_none());
    assert!(
        dict_changed_keys_and_values(
            Some("    return f\"{value:.2f}\""),
            "    return f\"{value:.3f}\""
        )
        .is_none()
    );
    let source = "def render_price(value):\n    return f\"{value:.3f}\"\n";
    let owners = extract_owners(Path::new("src/price.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_price.py"),
        "from src.price import render_price\n\n\ndef test_render_price_uses_three_decimals():\n    assert render_price(3.14159) == \"3.142\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/price.py"),
        2,
        "    return f\"{value:.3f}\"",
        Some("    return f\"{value:.2f}\""),
        &owners,
        &tests,
    ) else {
        return Err("changed f-string should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a genuine f-string discriminator must not be downgraded by the dict-element gate"
    );
    Ok(())
}

#[test]
fn fstring_length_invariant_change_via_len_aggregate_not_exposed() -> Result<(), String> {
    // #1290 1b: `f"OK:{code}"` -> `f"NO:{code}"` changes only equal-length literal
    // text (interpolation unchanged), so output length is invariant. The only
    // strong oracle is `len(...)`, which cannot discriminate it.
    let source = "def status_label(code):\n    return f\"NO:{code}\"\n";
    let owners = extract_owners(Path::new("src/status.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_status.py"),
        "from src.status import status_label\n\n\ndef test_len():\n    assert len(status_label(7)) == 4\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/status.py"),
        2,
        "    return f\"NO:{code}\"",
        Some("    return f\"OK:{code}\""),
        &owners,
        &tests,
    ) else {
        return Err("changed f-string should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a length-invariant f-string change observed only via len() is not discriminated"
    );
    Ok(())
}

#[test]
fn fstring_length_invariant_change_with_string_oracle_stays_exposed() -> Result<(), String> {
    // #1290 1b preserve: the same length-invariant change observed by an exact
    // string comparison IS discriminated.
    let source = "def status_label(code):\n    return f\"NO:{code}\"\n";
    let owners = extract_owners(Path::new("src/status.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_status.py"),
        "from src.status import status_label\n\n\ndef test_exact():\n    assert status_label(7) == \"NO:7\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/status.py"),
        2,
        "    return f\"NO:{code}\"",
        Some("    return f\"OK:{code}\""),
        &owners,
        &tests,
    ) else {
        return Err("changed f-string should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an exact string oracle observes the changed f-string output"
    );
    Ok(())
}

#[test]
fn error_path_change_with_value_oracle_not_exposed() -> Result<(), String> {
    // #1290 Class C: a `raise` type change on an untaken branch, observed only by a
    // normal-path value oracle (the test never triggers the raise), is not
    // discriminated.
    let source = "def parse(text):\n    if not text:\n        raise KeyError(\"empty\")\n    return int(text)\n";
    let owners = extract_owners(Path::new("src/parseint.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_parseint.py"),
        "from src.parseint import parse\n\n\ndef test_parse_ok():\n    assert parse(\"42\") == 42\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/parseint.py"),
        3,
        "        raise KeyError(\"empty\")",
        Some("        raise ValueError(\"empty\")"),
        &owners,
        &tests,
    ) else {
        return Err("changed raise should classify".to_string());
    };
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a raise change observed only by a normal-path value oracle is not discriminated"
    );
    Ok(())
}

#[test]
fn error_path_change_with_exception_oracle_stays_exposed() -> Result<(), String> {
    // #1290 Class C preserve: the same raise change IS exposed when the test
    // observes the raised exception via pytest.raises.
    let source = "def parse(text):\n    if not text:\n        raise KeyError(\"empty\")\n    return int(text)\n";
    let owners = extract_owners(Path::new("src/parseint.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_parseint.py"),
        "import pytest\n\nfrom src.parseint import parse\n\n\ndef test_parse_empty():\n    with pytest.raises(KeyError, match=\"empty\"):\n        parse(\"\")\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/parseint.py"),
        3,
        "        raise KeyError(\"empty\")",
        Some("        raise ValueError(\"empty\")"),
        &owners,
        &tests,
    ) else {
        return Err("changed raise should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an exception oracle observes the changed raise"
    );
    Ok(())
}

#[test]
fn changed_default_explicit_kwarg_override_not_exposed() -> Result<(), String> {
    // #1289 trap 45: the `verbose` default changes (False -> True), but the only
    // strong oracle calls `render("Sam", verbose=False)`, explicitly overriding
    // the parameter. The changed default is never exercised, so the test passes
    // identically before and after — not discriminated.
    let source =
        "def render(name, verbose=True):\n    return f\"[debug] {name}\" if verbose else name\n";
    let owners = extract_owners(Path::new("src/render.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_render.py"),
        "from src.render import render\n\n\ndef test_render_explicit_verbose_false():\n    assert render(\"Sam\", verbose=False) == \"Sam\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/render.py"),
        1,
        "def render(name, verbose=True):",
        Some("def render(name, verbose=False):"),
        &owners,
        &tests,
    ) else {
        return Err("a default-value change should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "an explicit kwarg override does not exercise the changed default"
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|entry| entry.contains("without `verbose`")),
        "the downgrade must name the parameter to test by omission"
    );
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value == "call `render` without `verbose`"),
        "the structured missing discriminator must carry the omission guidance"
    );
    Ok(())
}

#[test]
fn changed_default_explicit_positional_override_not_exposed() -> Result<(), String> {
    // #1289 trap 45: a positional argument at `verbose`'s index (1) overrides the
    // changed default just as a kwarg would.
    let source =
        "def render(name, verbose=True):\n    return f\"[debug] {name}\" if verbose else name\n";
    let owners = extract_owners(Path::new("src/render.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_render.py"),
        "from src.render import render\n\n\ndef test_render_positional_false():\n    assert render(\"Sam\", False) == \"Sam\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/render.py"),
        1,
        "def render(name, verbose=True):",
        Some("def render(name, verbose=False):"),
        &owners,
        &tests,
    ) else {
        return Err("a default-value change should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "an explicit positional override does not exercise the changed default"
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|entry| entry.contains("without `verbose`")),
        "the downgrade must name the parameter to test by omission"
    );
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value == "call `render` without `verbose`"),
        "the structured missing discriminator must carry the omission guidance"
    );
    Ok(())
}

#[test]
fn changed_default_used_by_omission_stays_exposed() -> Result<(), String> {
    // #1289 trap 45 preserve: when the call OMITS the parameter, the changed
    // default IS exercised, and a strong oracle observing the output discriminates
    // it. Must stay exposed.
    let source =
        "def render(name, verbose=True):\n    return f\"[debug] {name}\" if verbose else name\n";
    let owners = extract_owners(Path::new("src/render.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_render.py"),
        "from src.render import render\n\n\ndef test_render_default_verbose():\n    assert render(\"Sam\") == \"[debug] Sam\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/render.py"),
        1,
        "def render(name, verbose=True):",
        Some("def render(name, verbose=False):"),
        &owners,
        &tests,
    ) else {
        return Err("a default-value change should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "omitting the parameter exercises the changed default under a strong oracle"
    );
    Ok(())
}

#[test]
fn changed_default_value_params_detects_pure_value_change_only() -> Result<(), String> {
    // Pure default-value change -> the changed parameter is reported.
    let Some(changed) = changed_default_value_params(
        "def render(name, verbose=False):",
        "def render(name, verbose=True):",
    ) else {
        return Err("a value-to-value default change is a pure default-value change".to_string());
    };
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].name, "verbose");
    assert_eq!(changed[0].index, 1);
    assert!(changed[0].positionally_bindable);
    // No default change at all -> None.
    assert!(changed_default_value_params("def f(x=1):", "def f(x=1):").is_none());
    // Added default (requiredness change) -> None, fail open.
    assert!(changed_default_value_params("def f(x):", "def f(x=1):").is_none());
    // Removed default -> None, fail open.
    assert!(changed_default_value_params("def f(x=1):", "def f(x):").is_none());
    // Param rename alongside a default change -> None (not a pure value change).
    assert!(changed_default_value_params("def f(a=1):", "def f(b=2):").is_none());
    // Added parameter -> None.
    assert!(changed_default_value_params("def f(x=1):", "def f(x=1, y=2):").is_none());
    // Not a def header -> None.
    assert!(changed_default_value_params("    return x + 1", "    return x - 1").is_none());
    Ok(())
}

#[test]
fn analyze_call_args_classifies_positional_and_keyword() -> Result<(), String> {
    let Some(shape) = analyze_call_args("\"Sam\", verbose=False") else {
        return Err("positional + kwarg call is tractable".to_string());
    };
    assert_eq!(shape.positional_count, 1);
    assert_eq!(shape.keywords, vec!["verbose".to_string()]);
    // Comparison operators are not keyword bindings.
    let Some(cmp) = analyze_call_args("x == 1, y") else {
        return Err("comparison-operand call is tractable".to_string());
    };
    assert_eq!(cmp.positional_count, 2);
    assert!(cmp.keywords.is_empty());
    // Nested calls and brackets stay one positional argument each.
    let Some(nested) = analyze_call_args("g(a, b), [1, 2], k=3") else {
        return Err("nested-argument call is tractable".to_string());
    };
    assert_eq!(nested.positional_count, 2);
    assert_eq!(nested.keywords, vec!["k".to_string()]);
    // *args / **kwargs unpacking is undecidable -> None (fail open).
    assert!(analyze_call_args("*args").is_none());
    assert!(analyze_call_args("a, **kwargs").is_none());
    // An inline `# comment` in the arglist makes binding ambiguous -> None
    // (fail open, never a false-clean from a comment-parsed `)` or text).
    assert!(analyze_call_args("a  # note with ) paren").is_none());
    Ok(())
}

#[test]
fn free_function_call_arglists_matches_only_direct_calls() {
    let body =
        "render(\"Sam\")\nobj.render(\"X\")\nrenderer(\"Y\")\nrender(\"Z\", verbose=False)\n";
    let calls = free_function_call_arglists(body, "render");
    // `obj.render(...)` (method access) and `renderer(...)` (longer name) excluded.
    assert_eq!(calls, vec!["\"Sam\"", "\"Z\", verbose=False"]);
}

#[test]
fn free_function_call_arglists_skips_comment_and_string_mentions() {
    // A `# comment` or string literal that mentions the owner name must not be
    // read as a live call: a comment with `)` would otherwise break paren
    // matching and a string mention would invent a call that does not run.
    let body = "render(\"Sam\")\n# see also render(other)\nx = \"render(unparsed)\"\n";
    let calls = free_function_call_arglists(body, "render");
    // Only the first, real call is captured.
    assert_eq!(calls, vec!["\"Sam\""]);
}

#[test]
fn fstring_format_spec_change_is_not_length_invariant() {
    // #1290 1b: a format-spec change alters an interpolation, so it is NOT
    // length-invariant — a `len` oracle could discriminate it, and it must not be
    // gated. (Trap 58 / 53 preservation.)
    assert!(!fstring_change_is_length_invariant(
        "    return f\"{value:.2f}\"",
        "    return f\"{value:.3f}\""
    ));
    // Equal-length literal-only change IS length-invariant.
    assert!(fstring_change_is_length_invariant(
        "    return f\"OK:{code}\"",
        "    return f\"NO:{code}\""
    ));
    // A literal change that alters length is NOT invariant (len can discriminate).
    assert!(!fstring_change_is_length_invariant(
        "    return f\"{x}\"",
        "    return f\"{x}!\""
    ));
    // Non-f-string lines are never invariant.
    assert!(!fstring_change_is_length_invariant(
        "    return x + 1",
        "    return x - 1"
    ));
    // Fail open on unsupported shapes (escaped / nested braces) -> no template.
    assert_eq!(fstring_template("    return f\"{{OK}}:{code}\""), None);
    assert_eq!(fstring_template("    return f\"{value:{width}}\""), None);
    assert!(!fstring_change_is_length_invariant(
        "    return f\"{{OK}}:{code}\"",
        "    return f\"{{NO}}:{code}\""
    ));
}

#[test]
fn oracle_pure_len_aggregate_detection() {
    // Pure length-only observation:
    assert!(oracle_is_pure_len_aggregate(
        "len(status_label(7)) == 4",
        "NO:"
    ));
    // Also observes the output exactly -> NOT pure aggregate (keeps credit):
    assert!(!oracle_is_pure_len_aggregate(
        "len(status_label(7)) == 4 and status_label(7) == \"NO:7\"",
        "NO:"
    ));
    // Contains the changed literal -> NOT pure aggregate:
    assert!(!oracle_is_pure_len_aggregate(
        "status_label(7).startswith(\"NO:\")",
        "NO:"
    ));
    // No len at all -> not a len aggregate:
    assert!(!oracle_is_pure_len_aggregate(
        "status_label(7) == \"NO:7\"",
        "NO:"
    ));
}

#[test]
fn fstring_len_plus_exact_oracle_stays_exposed() -> Result<(), String> {
    // #1290 1b hardening: when the test observes BOTH len() AND the exact output
    // (in separate assertions), the exact-value assertion is the strong oracle and
    // must keep the credit — the len-aggregate gate must not downgrade it. (A single
    // `assert a and b` is `smoke_only`/weak for an unrelated reason, so the
    // discriminating form uses separate assertions.)
    let source = "def status_label(code):\n    return f\"NO:{code}\"\n";
    let owners = extract_owners(Path::new("src/status.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_status.py"),
        "from src.status import status_label\n\n\ndef test_both():\n    assert len(status_label(7)) == 4\n    assert status_label(7) == \"NO:7\"\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/status.py"),
        2,
        "    return f\"NO:{code}\"",
        Some("    return f\"OK:{code}\""),
        &owners,
        &tests,
    ) else {
        return Err("changed f-string should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an oracle that also observes the exact output is not a pure len aggregate"
    );
    Ok(())
}

#[test]
fn dict_changed_element_whole_comparison_stays_exposed() -> Result<(), String> {
    // #1290 preserve: a whole-collection comparison observes every element,
    // including the changed one.
    let source = "def build_config():\n    return {\"host\": \"localhost\", \"port\": 9090}\n";
    let owners = extract_owners(Path::new("src/conf.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_conf.py"),
        "from src.conf import build_config\n\n\ndef test_cfg():\n    assert build_config() == {\"host\": \"localhost\", \"port\": 9090}\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/conf.py"),
        2,
        "    return {\"host\": \"localhost\", \"port\": 9090}",
        Some("    return {\"host\": \"localhost\", \"port\": 8080}"),
        &owners,
        &tests,
    ) else {
        return Err("changed dict literal should classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a whole-collection comparison observes the changed element"
    );
    Ok(())
}

#[test]
fn noop_docstring_only_change_emits_no_probe() -> Result<(), String> {
    // #1279: a docstring-only change has no behavior delta. Even though the
    // strong `== 80` oracle observes the owner's output, there is nothing for
    // the test to discriminate, so no behavior probe must be emitted.
    let source = "def discount(price):\n    \"\"\"Apply the standard discount to a price.\"\"\"\n    return price * 0.8\n";
    let owners = extract_owners(Path::new("src/pricing.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "from src.pricing import discount\n\n\ndef test_discount():\n    assert discount(100) == 80\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/pricing.py"),
        2,
        "    \"\"\"Apply the standard discount to a price.\"\"\"",
        Some("    \"Apply a discount.\""),
        &owners,
        &tests,
    );
    assert!(
        finding.is_none(),
        "a docstring-only change carries no behavior delta and must emit no probe"
    );
    Ok(())
}

#[test]
fn noop_comment_only_change_emits_no_probe() -> Result<(), String> {
    // #1279: a comment-only change is likewise a no-op.
    let source =
        "def discount(price):\n    # apply the standard discount\n    return price * 0.8\n";
    let owners = extract_owners(Path::new("src/pricing.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "from src.pricing import discount\n\n\ndef test_discount():\n    assert discount(100) == 80\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/pricing.py"),
        2,
        "    # apply the standard discount",
        Some("    # apply a discount"),
        &owners,
        &tests,
    );
    assert!(
        finding.is_none(),
        "a comment-only change carries no behavior delta and must emit no probe"
    );
    Ok(())
}

#[test]
fn real_body_change_in_same_function_still_classifies() -> Result<(), String> {
    // #1279 inverse control: the no-op guard must not suppress a genuine body
    // change. The same `discount` owner with a real return-value edit still
    // classifies `exposed` under the strong output oracle.
    let source = "def discount(price):\n    return price * 0.8\n";
    let owners = extract_owners(Path::new("src/pricing.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "from src.pricing import discount\n\n\ndef test_discount():\n    assert discount(100) == 80\n",
    );
    let Some(finding) = classify_change_with_old(
        Path::new("src/pricing.py"),
        2,
        "    return price * 0.8",
        Some("    return price * 0.9"),
        &owners,
        &tests,
    ) else {
        return Err("a real body change must still classify".to_string());
    };
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a real return-value change observed by a strong oracle stays exposed"
    );
    Ok(())
}

#[test]
fn bracket_continuation_ranges_cover_lines_that_start_inside_a_bracket() -> Result<(), String> {
    // #13875: lines 3-5 start inside `BadPayload(`; the brackets inside the
    // string and the comment on line 7 are not brackets.
    let source = concat!(
        "def f(e):\n",
        "    raise BadPayload(\n",
        "        \"Could not load (the payload\"\n",
        "        \" because\",\n",
        "    ) from e\n",
        "    x = [1, 2]\n",
        "    # (not a bracket\n",
        "    return x\n",
    );
    let facts = super::no_behavior::BracketEvidence::read(Some(source), None);
    for line in 1..=8 {
        let expected = (3..=5).contains(&line);
        assert_eq!(facts.new_line_in(line), expected);
        assert_eq!(facts.line(line, None).span, expected.then_some((2, 5)));
    }
    let malformed = super::no_behavior::BracketEvidence::read(Some("x = (\n"), None);
    assert!(malformed.new_line_in(1));
    assert!(malformed.line(1, None).span.is_none());
    Ok(())
}

#[test]
fn explicit_join_ranges_use_token_gaps_and_keep_indentation_boundaries() {
    let source = concat!(
        "def f(ok):\n",             // 1
        "    if ok:\n",             // 2
        "        return \"\"\"a\n", // 3
        "inside\n",                 // 4: inside the first token
        "b\"\"\" \\\n",             // 5
        " \"c\" \\\n",              // 6: arbitrary continuation indentation
        "            \"d\"\n",      // 7
        "    \"standalone\"\n",     // 8: real dedent and logical newline
    );
    for text in [source.to_owned(), source.replace('\n', "\r\n")] {
        let evidence = super::no_behavior::BracketEvidence::read(Some(&text), Some(&text));
        for line in 1..=8 {
            let expected = (6..=7).contains(&line);
            assert_eq!(evidence.new_line_in(line), expected, "{line}");
            assert_eq!(evidence.old_line_in(line), expected, "{line}");
            assert_eq!(evidence.line(line, None).span, expected.then_some((3, 7)));
        }
    }
    let string_receiver = "\"a\" \\\n  \"b\" \\\n  .format_map(values)\n";
    let evidence = super::no_behavior::BracketEvidence::read(Some(string_receiver), None);
    assert_eq!(evidence.line(2, None).span, Some((1, 3)));
    // A space after the backslash is a lexer error. Keep existing fallback.
    let bad = "x = \"a\" \\ \n    \"b\"\n";
    let evidence = super::no_behavior::BracketEvidence::read(Some(bad), None);
    assert!(evidence.new_line_in(2));
    assert_eq!(evidence.line(2, None).span, None);
    assert!(!evidence.old_line_in(2));
}

#[test]
fn a_bare_string_inside_brackets_is_behavior_but_comments_stay_no_ops() {
    use super::no_behavior::is_python_no_behavior_line_at;
    assert!(!is_python_no_behavior_line_at(
        "        \"Could not load\"",
        true
    ));
    assert!(is_python_no_behavior_line_at(
        "        \"Could not load\"",
        false
    ));
    assert!(is_python_no_behavior_line_at("        # a comment", true));
    assert!(is_python_no_behavior_line_at("   ", true));
}

#[test]
fn a_changed_message_string_on_a_continuation_line_gets_a_probe() -> Result<(), String> {
    // #13875 (mutmut on itsdangerous 672971d6, serializer.py:266): the first
    // part of an implicitly concatenated message argument changed. It is an
    // argument, not a docstring, so it must not be dropped as a no-op.
    let source = concat!(
        "def load(payload):\n",
        "    raise BadPayload(\n",
        "        \"Could not load the payload\"\n",
        "        \" because of an error.\",\n",
        "    )\n",
    );
    let file = Path::new("src/serializer.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(
        Path::new("tests/test_serializer.py"),
        "from src.serializer import load\n\n\ndef test_load():\n    load(b\"x\")\n",
    );
    let context = |in_brackets: bool| PythonNoBehaviorContext {
        brackets: BracketLine {
            new_in: in_brackets,
            old_in: in_brackets,
            span: in_brackets.then_some((2, 5)),
            ..BracketLine::default()
        },
        ..PythonNoBehaviorContext::default()
    };
    let new = "        \"XXCould not load the payloadXX\"";
    let old = Some("        \"Could not load the payload\"");
    let inside = classify_change_with_context(
        file,
        3,
        new,
        old,
        &owners,
        &tests,
        context(true),
        Some(source),
    );
    assert!(
        inside.is_some(),
        "a changed argument string must carry a probe"
    );
    // Control: the same text as a standalone string statement stays a no-op.
    let outside = classify_change_with_context(
        file,
        3,
        new,
        old,
        &owners,
        &tests,
        context(false),
        Some(source),
    );
    assert!(
        outside.is_none(),
        "a standalone string statement is still a no-op"
    );
    Ok(())
}

#[test]
fn an_unlexable_file_keeps_a_changed_bare_string_quiet() {
    // #13875 fallback: an unlexable new file counts every line as inside
    // brackets with no statement span, and an unlexable old file does the
    // same for the old line. With nothing to shape it by, a string-to-string
    // edit keeps the earlier no-op reading on both sides.
    let source = "def f():\n    \"Sum the items.\"\n    return 1\n";
    let file = Path::new("src/m.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(
        Path::new("tests/test_m.py"),
        "from src.m import f\n\n\ndef test_f():\n    assert f() == 1\n",
    );
    let context = PythonNoBehaviorContext {
        brackets: BracketLine {
            new_in: true,
            old_in: true,
            span: None,
            ..BracketLine::default()
        },
        ..PythonNoBehaviorContext::default()
    };
    let finding = classify_change_with_context(
        file,
        2,
        "    \"Sum all items.\"",
        Some("    \"Sum the items.\""),
        &owners,
        &tests,
        context,
        Some(source),
    );
    assert!(finding.is_none(), "{finding:?}");
    // Control: the old line was real code, so the edit keeps its probe.
    let from_code = classify_change_with_context(
        file,
        2,
        "    \"Sum all items.\"",
        Some("    total = 2"),
        &owners,
        &tests,
        context,
        Some(source),
    );
    assert!(
        from_code.is_some(),
        "replacing code with a string is behavior"
    );
}

#[test]
fn a_bracketed_raise_message_is_not_credited_to_a_return_assertion() -> Result<(), String> {
    // #13875: the message takes the raise's error-path family, so the
    // related assertions are selected for an error path and a strong return
    // assertion behind a guard the activation gate cannot resolve does not
    // observe it.
    let source = concat!(
        "def f(item):\n",
        "    if item.is_bad():\n",
        "        raise ValueError(\n",
        "            \"bad item\"\n",
        "        )\n",
        "    return 1\n",
    );
    let file = Path::new("src/m.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(
        Path::new("tests/test_m.py"),
        "from src.m import f\nfrom tests.helpers import make_item\n\n\ndef test_f():\n    assert f(make_item()) == 1\n",
    );
    let context = PythonNoBehaviorContext {
        brackets: BracketLine {
            new_in: true,
            old_in: true,
            span: Some((3, 5)),
            ..BracketLine::default()
        },
        ..PythonNoBehaviorContext::default()
    };
    let finding = classify_change_with_context(
        file,
        4,
        "            \"XXbad itemXX\"",
        Some("            \"bad item\""),
        &owners,
        &tests,
        context,
        Some(source),
    )
    .ok_or_else(|| "a changed message argument must carry a probe".to_string())?;
    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath, "{finding:?}");
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// Classify the changed continuation line of a multi-line `raise` (#15246)
/// against `test_source`. `raise_lines` is the whole `raise` statement
/// (opening line first); `changed` is `(new, old)` for its 2nd line.
fn classify_raise_continuation(
    raise_lines: [&str; 3],
    changed: (&str, &str),
    test_source: &str,
) -> Result<Finding, String> {
    let source = format!(
        "def check(name, n):\n    if n < 0:\n{}\n{}\n{}\n    return name\n",
        raise_lines[0], raise_lines[1], raise_lines[2]
    );
    let file = Path::new("pkg/__init__.py");
    let owners = extract_owners(file, &source);
    let tests = extract_tests(Path::new("tests/test_check.py"), test_source);
    let context = PythonNoBehaviorContext {
        brackets: BracketLine {
            new_in: true,
            old_in: true,
            span: Some((3, 5)),
            ..BracketLine::default()
        },
        ..PythonNoBehaviorContext::default()
    };
    classify_change_with_context(
        file,
        4,
        changed.0,
        Some(changed.1),
        &owners,
        &tests,
        context,
        Some(&source),
    )
    .ok_or_else(|| "a changed raise argument must carry a probe".to_string())
}

const RAISE_OPEN: &str = "        raise ValueError(";
const RAISE_CLOSE: &str = "        )";
const SUCCESS_ONLY_TEST: &str =
    "from pkg import check\n\n\ndef test_check():\n    assert check(\"a\", 2) == \"a\"\n";

#[test]
fn an_f_string_raise_argument_on_a_continuation_line_is_an_error_path_not_exposed()
-> Result<(), String> {
    // #15246: a changed f-string message on its own line of a multi-line
    // raise was classified alone (predicate) and a success-only exact test
    // was credited `exposed`. It takes the raise's error-path family.
    let finding = classify_raise_continuation(
        [
            RAISE_OPEN,
            "            f\"Bad thing: {name!r}\"",
            RAISE_CLOSE,
        ],
        (
            "            f\"Bad thing: {name!r}\"",
            "            f\"Invalid thing: {name!r}\"",
        ),
        SUCCESS_ONLY_TEST,
    )?;
    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath, "{finding:?}");
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn an_f_string_raise_argument_stays_weak_under_a_bare_pytest_raises() -> Result<(), String> {
    let finding = classify_raise_continuation(
        [
            RAISE_OPEN,
            "            f\"Bad thing: {name!r}\"",
            RAISE_CLOSE,
        ],
        (
            "            f\"Bad thing: {name!r}\"",
            "            f\"Invalid thing: {name!r}\"",
        ),
        "import pytest\n\nfrom pkg import check\n\n\ndef test_check():\n    assert check(\"a\", 2) == \"a\"\n\n\ndef test_rejects():\n    with pytest.raises(ValueError):\n        check(\"a\", -1)\n",
    )?;
    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath, "{finding:?}");
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn an_f_string_raise_argument_matches_the_one_line_verdict_under_a_match_pin() -> Result<(), String>
{
    // The multi-line shape must agree with the one-line shape of the same
    // edit under a `match=` that the old text fails and the new text passes.
    let test_source = "import pytest\n\nfrom pkg import check\n\n\ndef test_check():\n    assert check(\"a\", 2) == \"a\"\n\n\ndef test_rejects():\n    with pytest.raises(ValueError, match=\"Bad thing\"):\n        check(\"a\", -1)\n";
    let multi = classify_raise_continuation(
        [
            RAISE_OPEN,
            "            f\"Bad thing: {name!r}\"",
            RAISE_CLOSE,
        ],
        (
            "            f\"Bad thing: {name!r}\"",
            "            f\"Invalid thing: {name!r}\"",
        ),
        test_source,
    )?;
    let one_line_source = "def check(name, n):\n    if n < 0:\n        raise ValueError(f\"Bad thing: {name!r}\")\n    return name\n";
    let file = Path::new("pkg/__init__.py");
    let owners = extract_owners(file, one_line_source);
    let tests = extract_tests(Path::new("tests/test_check.py"), test_source);
    let one = classify_change_with_context(
        file,
        3,
        "        raise ValueError(f\"Bad thing: {name!r}\")",
        Some("        raise ValueError(f\"Invalid thing: {name!r}\")"),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(one_line_source),
    )
    .ok_or_else(|| "the one-line raise must carry a probe".to_string())?;
    assert_eq!(multi.class, one.class, "{multi:?} vs {one:?}");
    assert_eq!(multi.probe.family, one.probe.family);
    Ok(())
}

#[test]
fn a_non_literal_percent_raise_argument_on_a_continuation_line_is_not_exposed() -> Result<(), String>
{
    let finding = classify_raise_continuation(
        [
            RAISE_OPEN,
            "            \"Bad thing: %r\" % name",
            RAISE_CLOSE,
        ],
        (
            "            \"Bad thing: %r\" % name",
            "            \"Invalid thing: %r\" % name",
        ),
        SUCCESS_ONLY_TEST,
    )?;
    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath, "{finding:?}");
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_non_raise_continuation_argument_keeps_its_own_shape() -> Result<(), String> {
    // The #15246 widening is `raise` only: a continuation line of another
    // statement is still classified alone.
    let source = concat!(
        "def check(name, n):\n",
        "    return make(\n",
        "        f\"Bad {name}\"\n",
        "    )\n",
    );
    let file = Path::new("pkg/__init__.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_check.py"), SUCCESS_ONLY_TEST);
    let context = PythonNoBehaviorContext {
        brackets: BracketLine {
            new_in: true,
            old_in: true,
            span: Some((2, 4)),
            ..BracketLine::default()
        },
        ..PythonNoBehaviorContext::default()
    };
    let finding = classify_change_with_context(
        file,
        3,
        "        f\"Bad {name}\"",
        Some("        f\"Good {name}\""),
        &owners,
        &tests,
        context,
        Some(source),
    )
    .ok_or_else(|| "a changed argument must carry a probe".to_string())?;
    // Classified alone, as before the widening: a raise-wide reading would
    // give the joined `return make(...)` its returned-value shape instead.
    assert_eq!(finding.probe.family, ProbeFamily::Predicate, "{finding:?}");
    Ok(())
}

#[test]
fn a_raise_argument_replaced_by_a_comment_is_an_error_path_not_exposed() -> Result<(), String> {
    // #15246 re-review: commenting out the message argument of a multi-line
    // raise reached the shape reader with a comment-only line and was
    // classified alone (predicate), so a success-only exact test read it
    // `exposed`. A pure comment edit is a no-op upstream; this one had code
    // on the old side, so it is the raise's error path.
    let finding = classify_raise_continuation(
        [
            RAISE_OPEN,
            "            # f\"Bad thing: {name!r}\"",
            RAISE_CLOSE,
        ],
        (
            "            # f\"Bad thing: {name!r}\"",
            "            f\"Bad thing: {name!r}\"",
        ),
        SUCCESS_ONLY_TEST,
    )?;
    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath, "{finding:?}");
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn an_f_string_raise_argument_that_closes_the_call_is_an_error_path_not_exposed()
-> Result<(), String> {
    // #15246 review: `f"msg {x}")` does not lex on its own (an unmatched
    // `)`), which returned before the raise widening, so the line still fell
    // to the predicate default and read `exposed`. The span comes from the
    // production bracket lexer, not a hand-set one.
    let source = concat!(
        "def check(name, n):\n",
        "    if n < 0:\n",
        "        raise ValueError(\n",
        "            f\"Bad thing: {name!r}\")\n",
        "    return name\n",
    );
    let evidence = super::no_behavior::BracketEvidence::read(Some(source), Some(source));
    let brackets = evidence.line(4, Some(4));
    assert_eq!(brackets.span, Some((3, 4)));
    let file = Path::new("pkg/__init__.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_check.py"), SUCCESS_ONLY_TEST);
    let context = PythonNoBehaviorContext {
        brackets,
        ..PythonNoBehaviorContext::default()
    };
    let finding = classify_change_with_context(
        file,
        4,
        "            f\"Bad thing: {name!r}\")",
        Some("            f\"Invalid thing: {name!r}\")"),
        &owners,
        &tests,
        context,
        Some(source),
    )
    .ok_or_else(|| "a changed raise argument must carry a probe".to_string())?;
    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath, "{finding:?}");
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_changed_message_argument_with_a_trailing_comma_is_an_error_path() -> Result<(), String> {
    // #13875: `"msg",` inside `raise E(` is the same bare string argument as
    // `"msg"`, so it takes the raise statement's shape. Before, it was read as
    // a predicate and reported `exposed` by a test that never raises.
    let source = concat!(
        "def check(n):\n",
        "    if n < 0:\n",
        "        raise ValueError(\n",
        "            \"negative\",\n",
        "        )\n",
        "    return n\n",
    );
    let file = Path::new("pkg/__init__.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(
        Path::new("tests/test_check.py"),
        "from pkg import check\n\n\ndef test_check():\n    assert check(2) == 2\n",
    );
    let context = PythonNoBehaviorContext {
        brackets: BracketLine {
            new_in: true,
            old_in: true,
            span: Some((3, 5)),
            ..BracketLine::default()
        },
        ..PythonNoBehaviorContext::default()
    };
    let finding = classify_change_with_context(
        file,
        4,
        "            \"XXnegativeXX\",",
        Some("            \"negative\","),
        &owners,
        &tests,
        context,
        Some(source),
    )
    .ok_or_else(|| "a changed message argument must carry a probe".to_string())?;
    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath, "{finding:?}");
    Ok(())
}

#[test]
fn a_changed_message_argument_with_a_trailing_comment_is_an_error_path() -> Result<(), String> {
    // #13875 review: a trailing `# comment` after `"msg",` must not hide the
    // bare string argument, or the line falls back to a predicate shape and a
    // test that never raises is credited with exposing the message. A `#`
    // inside the string itself stays part of the string.
    let source = concat!(
        "def check(n):\n",
        "    if n < 0:\n",
        "        raise ValueError(\n",
        "            \"negative #1\",  # must be positive\n",
        "        )\n",
        "    return n\n",
    );
    let file = Path::new("pkg/__init__.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(
        Path::new("tests/test_check.py"),
        "from pkg import check\n\n\ndef test_check():\n    assert check(2) == 2\n",
    );
    let context = PythonNoBehaviorContext {
        brackets: BracketLine {
            new_in: true,
            old_in: true,
            span: Some((3, 5)),
            ..BracketLine::default()
        },
        ..PythonNoBehaviorContext::default()
    };
    let finding = classify_change_with_context(
        file,
        4,
        "            \"XXnegative #1XX\",  # must be positive",
        Some("            \"negative #1\",  # must be positive"),
        &owners,
        &tests,
        context,
        Some(source),
    )
    .ok_or_else(|| "a changed message argument must carry a probe".to_string())?;
    assert_eq!(finding.probe.family, ProbeFamily::ErrorPath, "{finding:?}");
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn no_behavior_line_detection_is_conservative() {
    // No-op shapes:
    assert!(is_python_no_behavior_line("    \"\"\"A docstring.\"\"\""));
    assert!(is_python_no_behavior_line("'''triple single'''"));
    assert!(is_python_no_behavior_line("    \"single line string\""));
    assert!(is_python_no_behavior_line("    # a comment"));
    assert!(is_python_no_behavior_line("   "));
    assert!(is_python_no_behavior_line("r\"raw docstring\""));
    assert!(is_python_no_behavior_line("b\"bytes literal\""));
    // Behavioral shapes must NOT be treated as no-ops:
    assert!(!is_python_no_behavior_line("    return \"x\""));
    assert!(!is_python_no_behavior_line("    result = \"x\""));
    assert!(!is_python_no_behavior_line("    raise ValueError(\"x\")"));
    assert!(!is_python_no_behavior_line("    f\"{compute()}\""));
    assert!(!is_python_no_behavior_line("    rf\"{compute()}\""));
    assert!(!is_python_no_behavior_line("    \"a\" + str(x)"));
    assert!(!is_python_no_behavior_line("    return price * 0.8"));
}

#[test]
fn classify_change_exposed_boundary_does_not_emit_missing_discriminator() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/discount.py"),
        "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_discount.py"),
        "from src.discount import apply_discount\n\ndef test_apply_discount_boundary():\n    assert apply_discount(100, 100) == 90\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/discount.py"),
        2,
        "    if amount >= threshold:",
        &owners,
        &tests,
    ) else {
        return Err("changed predicate inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding
            .evidence
            .iter()
            .all(|entry| !entry.starts_with("missing_discriminator:"))
    );
    Ok(())
}

#[test]
fn classify_change_returns_weakly_exposed_when_related_test_exists() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "def test_apply_discount():\n    result = apply_discount(100, 50)\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    if amount >= threshold:",
        &owners,
        &tests,
    ) else {
        return Err("changed line inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.language, Some(DomainLanguageId::Python));
    assert_eq!(finding.language_status, Some(LanguageStatus::Preview));
    assert_eq!(finding.owner_kind, Some(OwnerKind::Function));
    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    assert_eq!(finding.ripr.infect.state, StageState::Yes);
    assert_eq!(finding.ripr.propagate.state, StageState::Weak);
    assert_eq!(finding.ripr.reveal.observe.state, StageState::Weak);
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Weak);
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(finding.flow_sinks.len(), 1);
    assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::Unknown);
    assert_eq!(finding.activation.missing_discriminators.len(), 1);
    assert_eq!(
        finding.activation.missing_discriminators[0].value,
        "amount == threshold"
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry == "missing_discriminator: amount == threshold")
    );
    assert!(finding.canonical_gap.is_some());
    assert!(finding.recommended_next_step.is_some());
    Ok(())
}

#[test]
fn classify_exception_match_assertion_as_exposed() -> Result<(), String> {
    let finding = classify_change(
        Path::new("src/validation.py"),
        3,
        "        raise ValueError(\"positive required\")",
        &extract_owners(
            Path::new("src/validation.py"),
            "def require_positive(value):\n    if value <= 0:\n        raise ValueError(\"positive required\")\n    return value\n",
        ),
        &extract_tests(
            Path::new("tests/test_validation.py"),
            "import pytest\nfrom src.validation import require_positive\n\n\
                 def test_rejects_zero_value():\n    with pytest.raises(ValueError, match=\"positive required\"):\n        require_positive(0)\n",
        ),
    )
    .ok_or_else(|| "exception-path change should classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(missing_discriminator_values(&finding).is_empty());
    assert_eq!(
        finding.related_tests[0].oracle_kind,
        OracleKind::ExactErrorVariant
    );
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    Ok(())
}

#[test]
fn classify_field_assertion_as_exposed() -> Result<(), String> {
    let finding = classify_change(
        Path::new("src/invoice.py"),
        2,
        "    return {\"status\": \"paid\", \"id\": invoice_id}",
        &extract_owners(
            Path::new("src/invoice.py"),
            "def invoice_payload(invoice_id):\n    return {\"status\": \"paid\", \"id\": invoice_id}\n",
        ),
        &extract_tests(
            Path::new("tests/test_invoice.py"),
            "from src.invoice import invoice_payload\n\n\
                 def test_invoice_payload_status():\n    payload = invoice_payload(\"inv-123\")\n    assert payload[\"status\"] == \"paid\"\n",
        ),
    )
    .ok_or_else(|| "field-value change should classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(missing_discriminator_values(&finding).is_empty());
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    Ok(())
}

fn classify_area_edit(assertion: &str) -> Result<(ExposureClass, Option<StaticLimitKind>), String> {
    let finding = classify_change(
        Path::new("src/geometry.py"),
        2,
        "    return 3.1416 * radius * radius",
        &extract_owners(
            Path::new("src/geometry.py"),
            "def circle_area(radius):\n    return 3.1416 * radius * radius\n",
        ),
        &extract_tests(
            Path::new("tests/test_geometry.py"),
            &format!(
                "import pytest\nfrom src.geometry import circle_area\n\n\
                 def test_circle_area():\n    {assertion}\n"
            ),
        ),
    )
    .ok_or_else(|| "numeric edit should classify".to_string())?;
    Ok((finding.class, finding.static_limit_kind))
}

#[test]
fn approx_with_an_explicit_band_abstains_for_a_numeric_edit() -> Result<(), String> {
    // RIPR-SPEC-0238 rule 12 for `approx`: the band may admit the old value.
    for assertion in [
        "assert circle_area(2) == pytest.approx(12.566, rel=1e-3)",
        "assert circle_area(2) == pytest.approx(12.566, abs=0.01)",
        "assert circle_area(2) == pytest.approx(12.566, 1e-3)",
        "assert circle_area(2) == pytest.approx(12.566, **band)",
        "assert circle_area(2) == pytest.approx(*values)",
        "assert circle_area(2) == pytest.approx(**values)",
    ] {
        assert_eq!(
            classify_area_edit(assertion)?,
            (
                ExposureClass::StaticUnknown,
                Some(StaticLimitKind::UnsupportedSyntax)
            ),
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn approx_at_its_default_tolerance_and_exact_equality_keep_crediting() -> Result<(), String> {
    for assertion in [
        "assert circle_area(2) == pytest.approx(12.5664)",
        "assert circle_area(2) == pytest.approx(12.5664, rel=None)",
        "assert circle_area(2) == pytest.approx(12.5664, nan_ok=True)",
        "assert circle_area(2) == 12.5664",
    ] {
        assert_eq!(
            classify_area_edit(assertion)?,
            (ExposureClass::Exposed, None),
            "{assertion}"
        );
    }
    Ok(())
}

/// Classify the edit `old_return` -> `new_return` of `circle_area` under a
/// one-line test, with the old line so an explicit `approx` band can be read.
fn classify_band_edit(
    owner_source: &str,
    old_return: &str,
    new_return: &str,
    assertion: &str,
) -> Result<(ExposureClass, Option<StaticLimitKind>), String> {
    let finding = classify_change_with_old(
        Path::new("src/geometry.py"),
        owner_source.lines().count(),
        &format!("    return {new_return}"),
        Some(&format!("    return {old_return}")),
        &extract_owners(Path::new("src/geometry.py"), owner_source),
        &extract_tests(
            Path::new("tests/test_geometry.py"),
            &format!(
                "import pytest\nfrom src.geometry import circle_area\n\n\
                 def test_circle_area():\n    {assertion}\n"
            ),
        ),
    )
    .ok_or_else(|| "numeric edit should classify".to_string())?;
    Ok((finding.class, finding.static_limit_kind))
}

const AREA_OWNER: &str = "def circle_area(radius):\n    return 3.14159 * radius * radius\n";

#[test]
fn approx_band_the_edit_leaves_is_credited_and_one_it_stays_inside_is_a_gap() -> Result<(), String>
{
    // RIPR-SPEC-0238 rule 21: the band is evaluated for a one-statement
    // arithmetic owner under a literal-argument call.
    let band = "assert circle_area(2) == pytest.approx(12.566, rel=1e-3)";
    assert_eq!(
        classify_band_edit(
            AREA_OWNER,
            "3.14159 * radius * radius",
            "3.2 * radius * radius",
            band
        )?,
        (ExposureClass::Exposed, None)
    );
    assert_eq!(
        classify_band_edit(
            AREA_OWNER,
            "3.14159 * radius * radius",
            "3.1416 * radius * radius",
            band
        )?,
        (ExposureClass::WeaklyExposed, None)
    );
    // `abs=` alone, the swapped operand order and a parenthesized layout read the same.
    for assertion in [
        "assert circle_area(2) == pytest.approx(12.566, abs=0.05)",
        "assert pytest.approx(12.566, abs=0.05) == circle_area(2)",
        "assert (circle_area(2) == pytest.approx(12.566, abs=0.05))",
        "assert circle_area(radius=2) == pytest.approx(12.566, abs=0.05)",
    ] {
        assert_eq!(
            classify_band_edit(
                AREA_OWNER,
                "3.14159 * radius * radius",
                "3.1416 * radius * radius",
                assertion
            )?,
            (ExposureClass::WeaklyExposed, None),
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn approx_band_outside_the_bounded_shape_keeps_abstaining() -> Result<(), String> {
    let unread = (
        ExposureClass::StaticUnknown,
        Some(StaticLimitKind::UnsupportedSyntax),
    );
    // The old value was already outside the band, a non-literal argument, an
    // operator the evaluation does not model and a value on the band edge are
    // not decided. (A positional band is read since #13723,
    // `approx_band_tests.rs`.)
    for (old, new, assertion) in [
        (
            "3.0 * radius * radius",
            "3.2 * radius * radius",
            "assert circle_area(2) == pytest.approx(12.566, rel=1e-3)",
        ),
        (
            "3.14159 * radius * radius",
            "3.2 * radius * radius",
            "assert circle_area(n) == pytest.approx(12.566, rel=1e-3)",
        ),
        (
            "3.14159 * radius ** 2",
            "3.2 * radius ** 2",
            "assert circle_area(2) == pytest.approx(12.566, rel=1e-3)",
        ),
        (
            "3.14159 * radius * radius",
            "3.14159 * radius * radius + 0.00964",
            "assert circle_area(2) == pytest.approx(12.566, abs=0.01)",
        ),
    ] {
        assert_eq!(
            classify_band_edit(
                &AREA_OWNER.replace("3.14159 * radius * radius", old),
                old,
                new,
                assertion
            )?,
            unread,
            "{old} -> {new} under {assertion}"
        );
    }
    // An integer beyond what `f64` holds exactly, a nested call as the asserted
    // operand and `rel=None` with no `abs` (no band at all) are not decided.
    for (new, assertion) in [
        (
            "9007199254740993 * radius",
            "assert circle_area(2) == pytest.approx(18014398509481986, rel=1e-3)",
        ),
        (
            "3.2 * radius * radius",
            "assert circle_area(abs(2)) == pytest.approx(12.566, rel=1e-3)",
        ),
    ] {
        assert_eq!(
            classify_band_edit(
                &AREA_OWNER.replace("3.14159 * radius * radius", "9007199254740992 * radius"),
                "9007199254740992 * radius",
                new,
                assertion
            )?,
            unread,
            "{new} under {assertion}"
        );
    }
    // A longer body or a method receiver is not the bounded shape either.
    assert_eq!(
        classify_band_edit(
            "def circle_area(radius):\n    radius = abs(radius)\n    return 3.14159 * radius * radius\n",
            "3.14159 * radius * radius",
            "3.1416 * radius * radius",
            "assert circle_area(2) == pytest.approx(12.566, rel=1e-3)"
        )?,
        unread
    );
    Ok(())
}

fn classify_log_edit(assertion: &str) -> Result<(ExposureClass, Option<StaticLimitKind>), String> {
    classify_log_edit_message("balance low: %s", assertion)
}

fn classify_log_edit_message(
    message: &str,
    assertion: &str,
) -> Result<(ExposureClass, Option<StaticLimitKind>), String> {
    let finding = classify_change(
        Path::new("src/audit.py"),
        4,
        &format!("        log.warning(\"{message}\", balance)"),
        &extract_owners(
            Path::new("src/audit.py"),
            "import logging\nlog = logging.getLogger(\"audit\")\n\n\
             def check_balance(balance):\n    if balance < 10:\n        log.warning(\"balance low: %s\", balance)\n        return False\n    return True\n",
        ),
        &extract_tests(
            Path::new("tests/test_audit.py"),
            &format!(
                "from src.audit import check_balance\n\n\
                 def test_low_balance(caplog):\n    assert check_balance(5) is False\n    {assertion}\n"
            ),
        ),
    )
    .ok_or_else(|| "log edit should classify".to_string())?;
    Ok((finding.class, finding.static_limit_kind))
}

const AUDIT_OWNER: &str = "import logging\nlog = logging.getLogger(\"audit\")\n\n\
     def check_balance(balance):\n    if balance < 10:\n        log.warning(\"low balance: %s\", balance)\n        return False\n    return True\n";

/// Classify the edit of the `log.warning` line of [`AUDIT_OWNER`] (or a
/// variant of it) under `test_body`, with the old line and the owner source so
/// the logged text can be evaluated.
fn classify_log_text_edit(
    owner_source: &str,
    new_call: &str,
    test_body: &str,
) -> Result<(ExposureClass, Option<StaticLimitKind>), String> {
    classify_log_text_edit_from(
        owner_source,
        "log.warning(\"low balance: %s\", balance)",
        new_call,
        test_body,
    )
}

fn classify_log_text_edit_from(
    owner_source: &str,
    old_call: &str,
    new_call: &str,
    test_body: &str,
) -> Result<(ExposureClass, Option<StaticLimitKind>), String> {
    let finding = classify_change_with_source(
        Path::new("src/audit.py"),
        6,
        &format!("        {new_call}"),
        Some(&format!("        {old_call}")),
        &extract_owners(Path::new("src/audit.py"), owner_source),
        &extract_tests(
            Path::new("tests/test_audit.py"),
            &format!("import logging\nfrom src.audit import check_balance\n\n{test_body}"),
        ),
        Some(owner_source),
    )
    .ok_or_else(|| "log edit should classify".to_string())?;
    Ok((finding.class, finding.static_limit_kind))
}

// #11889: a conjunction with a false comparison is false past an unreadable
// conjunct, so `condition_holds` now answers `Some(false)` to this reader; it
// must still never turn the edit into an `exposed` credit.
#[test]
fn caplog_text_reads_a_conjunction_guard_past_an_unreadable_conjunct() -> Result<(), String> {
    let owner = "import logging\nlog = logging.getLogger(\"audit\")\n\n\
         def check_balance(balance, verbose):\n    if verbose and balance < 10:\n        log.warning(\"low balance: %s\", balance)\n        return False\n    return True\n";
    let test = |argument: u32| {
        format!(
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance({argument}, True) is False\n    assert \"low balance: {argument}\" in caplog.text\n"
        )
    };
    let undecided =
        classify_log_text_edit(owner, "log.info(\"low balance: %s\", balance)", &test(5))?;
    let excluded =
        classify_log_text_edit(owner, "log.info(\"low balance: %s\", balance)", &test(50))?;
    // Neither reading credits the edit: the entering row stays undecided and
    // the excluded row records nothing, so no `exposed` is invented.
    assert_ne!(undecided.0, ExposureClass::Exposed, "{undecided:?}");
    assert_ne!(excluded.0, ExposureClass::Exposed, "{excluded:?}");
    Ok(())
}

const PINNED_TEST: &str = "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    assert \"low balance: 5\" in caplog.text\n";

#[test]
fn caplog_text_the_edit_removes_is_credited_and_one_it_keeps_is_a_gap() -> Result<(), String> {
    // RIPR-SPEC-0238 rule 22: the formatted message and the pinned capture
    // level decide whether the asserted text is still logged.
    for new_call in [
        "log.warning(\"balance low: %s\", balance)",
        "log.info(\"low balance: %s\", balance)",
        "log.warning(\"low balance: %d units\", balance + 1)",
    ] {
        let expected = if new_call.contains("balance + 1") {
            // An argument this evaluation cannot read keeps the abstention.
            (
                ExposureClass::StaticUnknown,
                Some(StaticLimitKind::UnsupportedSyntax),
            )
        } else {
            (ExposureClass::Exposed, None)
        };
        assert_eq!(
            classify_log_text_edit(AUDIT_OWNER, new_call, PINNED_TEST)?,
            expected,
            "{new_call}"
        );
    }
    // The text survives: the edit changes only what follows it.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            "log.warning(\"low balance: %s (retry)\", balance)",
            PINNED_TEST
        )?,
        (ExposureClass::WeaklyExposed, None)
    );
    // `set_level` before the call pins the level the same way.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            "log.info(\"low balance: %s\", balance)",
            "def test_low_balance(caplog):\n    caplog.set_level(logging.WARNING)\n    assert check_balance(5) is False\n    assert \"low balance: 5\" in caplog.text\n"
        )?,
        (ExposureClass::Exposed, None)
    );
    Ok(())
}

#[test]
fn a_caplog_that_is_not_the_builtin_fixture_keeps_abstaining() -> Result<(), String> {
    // #9546: a test that does not request `caplog`, or whose module or
    // conftest redefines the fixture, reads some other object.
    let removed = "log.warning(\"balance low: %s\", balance)";
    let classify = |mut tests: Vec<PythonTest>| {
        if let Some(test) = tests.first_mut() {
            test.fixture_defs.push(PythonFixtureDef {
                name: "caplog".to_string(),
                binding: "caplog".to_string(),
                file: PathBuf::from("tests/conftest.py"),
                body_text: "def caplog():\n    return Recorder()\n".to_string(),
                imports: Vec::new(),
                literal_construction: None,
                inert_tool: None,
                literal_params: None,
                isolated: false,
                test_module_writes_late: false,
                isolated_on_request: false,
                scope_imports: Vec::new(),
                client_fixture_chain: Vec::new(),
                extra_decorators: false,
                autouse: false,
                client_patch_possible: false,
            });
        }
        tests
    };
    let build = || {
        extract_tests(
            Path::new("tests/test_audit.py"),
            &format!("import logging\nfrom src.audit import check_balance\n\n{PINNED_TEST}"),
        )
    };
    let finding = |tests: &[PythonTest]| {
        classify_change_with_source(
            Path::new("src/audit.py"),
            6,
            &format!("        {removed}"),
            Some("        log.warning(\"low balance: %s\", balance)"),
            &extract_owners(Path::new("src/audit.py"), AUDIT_OWNER),
            tests,
            Some(AUDIT_OWNER),
        )
        .map(|finding| (finding.class, finding.static_limit_kind))
    };
    // Positive control: the builtin fixture is credited.
    assert_eq!(finding(&build()), Some((ExposureClass::Exposed, None)));
    // A redefined fixture abstains.
    assert_eq!(
        finding(&classify(build())),
        Some((
            ExposureClass::StaticUnknown,
            Some(StaticLimitKind::UnsupportedSyntax)
        ))
    );
    // A test that never requests `caplog` abstains.
    let mut tests = build();
    if let Some(test) = tests.first_mut() {
        test.fixtures.clear();
    }
    assert_eq!(
        finding(&tests),
        Some((
            ExposureClass::StaticUnknown,
            Some(StaticLimitKind::UnsupportedSyntax)
        ))
    );
    Ok(())
}

#[test]
fn caplog_text_outside_the_bounded_shape_keeps_abstaining() -> Result<(), String> {
    let unread = (
        ExposureClass::StaticUnknown,
        Some(StaticLimitKind::UnsupportedSyntax),
    );
    let removed = "log.warning(\"balance low: %s\", balance)";
    // No pinned capture level: the ini level and the default are not read.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            "def test_low_balance(caplog):\n    assert check_balance(5) is False\n    assert \"low balance: 5\" in caplog.text\n"
        )?,
        unread
    );
    // Another call in the test may log the same text.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n        notify(5)\n    assert \"low balance: 5\" in caplog.text\n"
        )?,
        unread
    );
    // A single word could also be read from the record header.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    assert \"low\" in caplog.text\n"
        )?,
        unread
    );
    // `exception` appends the traceback, which can still hold the asserted text.
    assert_eq!(
        classify_log_text_edit(
            &AUDIT_OWNER.replace("log.warning", "log.exception"),
            "log.exception(\"balance low: %s\", balance)",
            &PINNED_TEST.replace("logging.WARNING", "logging.ERROR")
        )?,
        unread
    );
    // A rebound `caplog` makes the pin and the asserted text different objects.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    caplog = frozen\n    assert \"low balance: 5\" in caplog.text\n"
        )?,
        unread
    );
    // A detached `logging.Logger` does not propagate to the root capture handler.
    assert_eq!(
        classify_log_text_edit(
            &AUDIT_OWNER.replace("logging.getLogger(", "logging.Logger("),
            removed,
            PINNED_TEST
        )?,
        unread
    );
    // A receiver that is not a module-level logger binding is not recognized.
    assert_eq!(
        classify_log_text_edit(
            &AUDIT_OWNER.replace("log = logging.getLogger(\"audit\")", "log = make_sink()"),
            removed,
            PINNED_TEST
        )?,
        unread
    );
    // An `or` can pass on the other literal when the edited one disappears.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        check_balance(5)\n    assert \"low balance: 5\" in caplog.text or \"balance low: 5\" in caplog.text\n"
        )?,
        unread
    );
    // The call sits outside the `with` block that pins the level.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        pass\n    assert check_balance(5) is False\n    assert \"low balance: 5\" in caplog.text\n"
        )?,
        unread
    );
    // A module that configures its logger can change what is captured.
    assert_eq!(
        classify_log_text_edit(
            &AUDIT_OWNER.replace("\n\ndef", "\nlog.setLevel(logging.ERROR)\n\ndef"),
            removed,
            PINNED_TEST
        )?,
        unread
    );
    // An `else` arm, a loop or a non-literal argument are not read.
    assert_eq!(
        classify_log_text_edit(
            &AUDIT_OWNER.replace(
                "    if balance < 10:",
                "    for _ in range(1):\n      if balance < 10:"
            ),
            removed,
            PINNED_TEST
        )
        .map(|result| result.0),
        Ok(ExposureClass::StaticUnknown)
    );
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            "log.warning(\"balance low: %s\", balance, exc_info=True)",
            PINNED_TEST
        )?,
        unread
    );
    Ok(())
}

#[test]
fn caplog_membership_on_the_changed_message_abstains() -> Result<(), String> {
    assert_eq!(
        classify_log_edit("assert \"low balance: 5\" in caplog.text")?,
        (
            ExposureClass::StaticUnknown,
            Some(StaticLimitKind::UnsupportedSyntax)
        )
    );
    Ok(())
}

#[test]
fn caplog_membership_is_read_from_the_parsed_expression_not_the_layout() -> Result<(), String> {
    // Spacing, parentheses, line breaks and implicit literal concatenation
    // all spell the same membership check (RIPR-SPEC-0238 rule 22).
    for assertion in [
        "assert  \"low balance: 5\"   in   caplog.text",
        "assert (\"low balance: 5\" in caplog.text)",
        "assert (\n        \"low balance: 5\"\n        in caplog.text\n    )",
        "assert \"low \" \"balance: 5\" in caplog.text",
        "assert \"low balance: 5\" in caplog.text, \"log was not written\"",
        "assert check_balance(5) is False and \"low balance: 5\" in caplog.text",
    ] {
        assert_eq!(
            classify_log_edit(assertion)?,
            (
                ExposureClass::StaticUnknown,
                Some(StaticLimitKind::UnsupportedSyntax)
            ),
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn caplog_membership_layouts_about_unrelated_text_keep_their_verdict() -> Result<(), String> {
    for assertion in [
        "assert (\n        \"payment accepted\"\n        in caplog.text\n    )",
        "assert  \"payment accepted\"   in   caplog.text",
        "assert \"low balance: 5\" in other.text",
    ] {
        let (class, limit) = classify_log_edit(assertion)?;
        assert_ne!(class, ExposureClass::StaticUnknown, "{assertion}");
        assert_eq!(limit, None, "{assertion}");
    }
    Ok(())
}

#[test]
fn caplog_membership_about_unrelated_text_keeps_its_verdict() -> Result<(), String> {
    let (class, limit) = classify_log_edit("assert \"payment accepted\" in caplog.text")?;
    assert_ne!(class, ExposureClass::StaticUnknown);
    assert_eq!(limit, None);
    Ok(())
}

#[test]
fn caplog_membership_ignores_the_assertion_scaffolding_words() -> Result<(), String> {
    // "text" and "assert" appear in every `assert .. in caplog.text` line; only
    // the checked literal may supply an overlapping word.
    let (class, limit) = classify_log_edit_message(
        "assert text: %s",
        "assert \"payment accepted\" in caplog.text",
    )?;
    assert_ne!(class, ExposureClass::StaticUnknown);
    assert_eq!(limit, None);
    Ok(())
}

#[test]
fn classify_output_assertion_as_exposed() -> Result<(), String> {
    let finding = classify_change(
        Path::new("src/notifications.py"),
        5,
        "    logger.warning(\"coupon expired\")",
        &extract_owners(
            Path::new("src/notifications.py"),
            "import logging\n\nlogger = logging.getLogger(__name__)\n\ndef warn_coupon():\n    logger.warning(\"coupon expired\")\n",
        ),
        &extract_tests(
            Path::new("tests/test_notifications.py"),
            "from src.notifications import warn_coupon\n\n\
                 def test_warn_coupon_exact_output(caplog):\n    warn_coupon()\n    assert caplog.text == \"coupon expired\"\n",
        ),
    )
    .ok_or_else(|| "output/log change should classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(missing_discriminator_values(&finding).is_empty());
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    Ok(())
}

#[test]
fn classify_click_output_change_as_repairable_cli_gap() -> Result<(), String> {
    let finding = classify_change(
        Path::new("src/commands.py"),
        5,
        "    click.echo(\"shipment queued\")",
        &extract_owners(
            Path::new("src/commands.py"),
            "import click\n\n@click.command()\ndef ship():\n    click.echo(\"shipment queued\")\n",
        ),
        &extract_tests(
            Path::new("tests/test_commands.py"),
            "from src.commands import ship\n\n\
                 def test_ship_smoke(capsys):\n    ship()\n    captured = capsys.readouterr()\n    assert captured.out\n",
        ),
    )
    .ok_or_else(|| "click output change should classify".to_string())?;

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.static_limit_kind, None);
    assert_eq!(
        missing_discriminator_values(&finding),
        vec!["output contains \"shipment queued\""]
    );
    assert_eq!(
        evidence_value(&finding, "suggested_verify_command: "),
        Some("python -m pytest tests/test_commands.py::test_ship_smoke")
    );
    Ok(())
}

#[test]
fn classify_change_emits_first_python_repair_class_discriminators() -> Result<(), String> {
    let return_finding = classify_change(
        Path::new("src/priority.py"),
        2,
        // A returned comparison is a predicate boundary; a computed return
        // keeps this case on the return-value repair class.
        "    return amount + 100",
        &extract_owners(
            Path::new("src/priority.py"),
            "def is_priority(amount):\n    return amount + 100\n",
        ),
        &extract_tests(
            Path::new("tests/test_priority.py"),
            "from src.priority import is_priority\n\n\
                 def test_priority_amount():\n    assert is_priority(150)\n",
        ),
    )
    .ok_or_else(|| "return-value change should classify".to_string())?;
    assert_eq!(return_finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_discriminator_values(&return_finding),
        vec!["return value == <expected value>"]
    );
    assert!(
        return_finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("return-value assertion"))
    );

    let exception_finding = classify_change(
        Path::new("src/validation.py"),
        3,
        "        raise ValueError(\"positive required\")",
        &extract_owners(
            Path::new("src/validation.py"),
            "def require_positive(value):\n    if value <= 0:\n        raise ValueError(\"positive required\")\n    return value\n",
        ),
        &extract_tests(
            Path::new("tests/test_validation.py"),
            "import pytest\nfrom src.validation import require_positive\n\n\
                 def test_rejects_zero_value():\n    with pytest.raises(ValueError):\n        require_positive(0)\n",
        ),
    )
    .ok_or_else(|| "exception-path change should classify".to_string())?;
    assert_eq!(exception_finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_discriminator_values(&exception_finding),
        vec!["raises ValueError matching \"positive required\""]
    );
    assert!(
        exception_finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("exception assertion"))
    );

    let field_finding = classify_change(
        Path::new("src/invoice.py"),
        3,
        "        self.status = \"paid\"",
        &extract_owners(
            Path::new("src/invoice.py"),
            "class Invoice:\n    def mark_paid(self):\n        self.status = \"paid\"\n",
        ),
        &extract_tests(
            Path::new("tests/test_invoice.py"),
            "from src.invoice import Invoice\n\n\
                 def test_mark_paid_smoke():\n    invoice = Invoice()\n    invoice.mark_paid()\n    assert invoice\n",
        ),
    )
    .ok_or_else(|| "field-value change should classify".to_string())?;
    assert_eq!(field_finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_discriminator_values(&field_finding),
        vec!["self.status == \"paid\""]
    );
    assert!(
        field_finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("field/object assertion"))
    );

    let output_finding = classify_change(
        Path::new("src/notifications.py"),
        5,
        "    logger.warning(\"coupon expired\")",
        &extract_owners(
            Path::new("src/notifications.py"),
            "import logging\n\nlogger = logging.getLogger(__name__)\n\ndef warn_coupon():\n    logger.warning(\"coupon expired\")\n",
        ),
        &extract_tests(
            Path::new("tests/test_notifications.py"),
            "from src.notifications import warn_coupon\n\n\
                 def test_warn_coupon_smoke(caplog):\n    warn_coupon()\n    assert caplog.text\n",
        ),
    )
    .ok_or_else(|| "output/log change should classify".to_string())?;
    assert_eq!(output_finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_discriminator_values(&output_finding),
        vec!["log contains \"coupon expired\""]
    );
    assert!(
        output_finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("output/log/call-effect assertion"))
    );

    Ok(())
}

/// #4216 row 6 (Py#7): the missing discriminator must never restate the changed
/// production expression as its own oracle. `assert result == sum(...) + 1`
/// passes for every mutant of that expression, so a computed return or
/// assignment names a `<expected value>` placeholder; only an independent
/// literal stays concrete. Gating (class, presence of the fact) is unchanged.
#[test]
fn classify_change_never_restates_changed_expression_as_discriminator() -> Result<(), String> {
    let cart_source = "class Cart:\n    def __init__(self, items):\n        self.items = items\n\n    def total_quantity(self):\n        return sum(i.quantity for i in self.items) + 1\n";
    let cart_tests = "from app.cart import Cart\n\n\
        def test_total_quantity():\n    cart = Cart([])\n    assert cart.total_quantity() > 0\n";
    let computed_return = classify_change(
        Path::new("app/cart.py"),
        6,
        "        return sum(i.quantity for i in self.items) + 1",
        &extract_owners(Path::new("app/cart.py"), cart_source),
        &extract_tests(Path::new("tests/test_cart.py"), cart_tests),
    )
    .ok_or_else(|| "computed return change should classify".to_string())?;
    assert_eq!(computed_return.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_discriminator_values(&computed_return),
        vec!["return value == <expected value>"]
    );
    let next_step = computed_return
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "computed return should keep a next step".to_string())?;
    assert!(
        !next_step.contains("sum(i.quantity"),
        "next step must not restate the changed expression: {next_step}"
    );

    let literal_return = classify_change(
        Path::new("app/cart.py"),
        6,
        "        return 42",
        &extract_owners(
            Path::new("app/cart.py"),
            "class Cart:\n    def __init__(self, items):\n        self.items = items\n\n    def total_quantity(self):\n        return 42\n",
        ),
        &extract_tests(Path::new("tests/test_cart.py"), cart_tests),
    )
    .ok_or_else(|| "literal return change should classify".to_string())?;
    assert_eq!(
        missing_discriminator_values(&literal_return),
        vec!["return value == 42"]
    );

    let computed_field = classify_change(
        Path::new("app/cart.py"),
        6,
        "        self.total = sum(i.quantity for i in self.items) + 1",
        &extract_owners(
            Path::new("app/cart.py"),
            "class Cart:\n    def __init__(self, items):\n        self.items = items\n\n    def total_quantity(self):\n        self.total = sum(i.quantity for i in self.items) + 1\n",
        ),
        &extract_tests(
            Path::new("tests/test_cart.py"),
            "from app.cart import Cart\n\n\
                def test_total_quantity():\n    cart = Cart([])\n    cart.total_quantity()\n    assert cart\n",
        ),
    )
    .ok_or_else(|| "computed field change should classify".to_string())?;
    assert_eq!(computed_field.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_discriminator_values(&computed_field),
        vec!["self.total == <expected value>"]
    );

    // A string-delimited compound expression starts and ends with a quote but
    // is not a literal; a `+` inside the quotes still is one.
    for (changed, expected) in [
        (
            "        return \"Hello, \" + name + \"!\"",
            vec!["return value == <expected value>"],
        ),
        (
            "        self.label = \"a\" + suffix + \"b\"",
            vec!["self.label == <expected value>"],
        ),
        ("        return \"a+b\"", vec!["return value == \"a+b\""]),
        // One triple-quoted literal is a literal; a compound of two is not,
        // and adjacent-string concatenation stays non-literal.
        (
            r#"        return """abc""""#,
            vec![r#"return value == """abc""""#],
        ),
        (
            "        return '''abc'''",
            vec!["return value == '''abc'''"],
        ),
        (
            r#"        return """a""" + name + """b""""#,
            vec!["return value == <expected value>"],
        ),
        (
            "        return \"a\" \"b\"",
            vec!["return value == <expected value>"],
        ),
        // A constructor keyword bound to a bare name echoes that name.
        (
            "        return Order(total=name)",
            vec!["result.total == <expected value>"],
        ),
        ("        return Order(total=5)", vec!["result.total == 5"]),
    ] {
        let finding = classify_one_cart_line(changed)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{changed}");
        assert_eq!(
            missing_discriminator_values(&finding),
            expected,
            "{changed}"
        );
    }
    // A conditional expression classifies as a predicate with no comparison
    // to read, so it names no discriminator rather than restating a branch.
    let conditional = classify_one_cart_line("        return \"yes\" if flag else \"no\"")?;
    assert_eq!(conditional.probe.family, ProbeFamily::Predicate);
    assert!(missing_discriminator_values(&conditional).is_empty());
    Ok(())
}

fn classify_one_cart_line(changed: &str) -> Result<Finding, String> {
    let source = format!(
        "class Cart:\n    def __init__(self, items):\n        self.items = items\n\n    def total_quantity(self, name, suffix, flag):\n{changed}\n"
    );
    classify_change(
        Path::new("app/cart.py"),
        6,
        changed,
        &extract_owners(Path::new("app/cart.py"), &source),
        &extract_tests(
            Path::new("tests/test_cart.py"),
            "from app.cart import Cart\n\n\
                def test_total_quantity():\n    cart = Cart([])\n    assert cart.total_quantity(\"x\", \"y\", True)\n",
        ),
    )
    .ok_or_else(|| format!("`{changed}` should classify"))
}

#[test]
fn classify_change_emits_python_repair_placement_and_verify_command() -> Result<(), String> {
    let pytest_finding = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    if amount >= threshold:",
        &extract_owners(
            Path::new("src/pricing.py"),
            "def calculate_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
        ),
        &extract_tests(
            Path::new("tests/test_pricing.py"),
            "from src.pricing import calculate_discount\n\n\
                 def test_calculate_discount_smoke():\n    result = calculate_discount(150, 100)\n    assert result\n",
        ),
    )
    .ok_or_else(|| "pytest boundary change should classify".to_string())?;
    assert_eq!(pytest_finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        evidence_value(&pytest_finding, "suggested_repair_action: "),
        Some("strengthen_existing_test")
    );
    assert_eq!(
        evidence_value(&pytest_finding, "suggested_test_file: "),
        Some("tests/test_pricing.py")
    );
    assert_eq!(
        evidence_value(&pytest_finding, "suggested_test_name: "),
        Some("test_calculate_discount_smoke")
    );
    assert_eq!(
        evidence_value(&pytest_finding, "suggested_test_node_id: "),
        Some("tests/test_pricing.py::test_calculate_discount_smoke")
    );
    assert_eq!(
        evidence_value(&pytest_finding, "suggested_verify_command: "),
        Some("python -m pytest tests/test_pricing.py::test_calculate_discount_smoke")
    );
    assert_eq!(
        evidence_value(&pytest_finding, "suggested_verify_command_confidence: "),
        Some("high")
    );

    let unittest_finding = classify_change(
        Path::new("src/validation.py"),
        3,
        "        raise ValueError(\"positive required\")",
        &extract_owners(
            Path::new("src/validation.py"),
            "def require_positive(value):\n    if value <= 0:\n        raise ValueError(\"positive required\")\n    return value\n",
        ),
        &extract_tests(
            Path::new("tests/test_validation.py"),
            "import unittest\nfrom src.validation import require_positive\n\n\
                 class TestValidation(unittest.TestCase):\n    def test_rejects_zero_value(self):\n        with self.assertRaises(ValueError):\n            require_positive(0)\n",
        ),
    )
    .ok_or_else(|| "unittest exception change should classify".to_string())?;
    assert_eq!(unittest_finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        evidence_value(&unittest_finding, "suggested_repair_action: "),
        Some("strengthen_existing_test")
    );
    assert_eq!(
        evidence_value(&unittest_finding, "suggested_test_file: "),
        Some("tests/test_validation.py")
    );
    assert_eq!(
        evidence_value(&unittest_finding, "suggested_test_name: "),
        Some("test_rejects_zero_value")
    );
    assert_eq!(
        evidence_value(&unittest_finding, "suggested_test_node_id: "),
        None
    );
    assert_eq!(
        evidence_value(&unittest_finding, "suggested_verify_command: "),
        Some("python -m unittest tests.test_validation.TestValidation.test_rejects_zero_value")
    );
    assert_eq!(
        evidence_value(&unittest_finding, "suggested_verify_command_confidence: "),
        Some("high")
    );

    Ok(())
}

#[test]
fn classify_change_suppresses_repair_guidance_for_non_actionable_python_cases() -> Result<(), String>
{
    let exposed = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    if amount >= threshold:",
        &extract_owners(
            Path::new("src/pricing.py"),
            "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
        ),
        &extract_tests(
            Path::new("tests/test_pricing.py"),
            "from src.pricing import apply_discount\n\n\
                 def test_apply_discount_boundary():\n    assert apply_discount(100, 100) == 90\n",
        ),
    )
    .ok_or_else(|| "strong predicate change should classify".to_string())?;
    assert_eq!(exposed.class, ExposureClass::Exposed);
    assert!(exposed.activation.missing_discriminators.is_empty());
    assert!(
        exposed
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("observed under a strong oracle"))
    );

    let static_unknown = classify_change(
        Path::new("src/service.py"),
        2,
        "    return getattr(client, name)()",
        &extract_owners(
            Path::new("src/service.py"),
            "def call_named(client, name):\n    return getattr(client, name)()\n",
        ),
        &extract_tests(
            Path::new("tests/test_service.py"),
            "from src.service import call_named\n\n\
                 def test_call_named_dispatches():\n    assert call_named(client, \"total\") == 10\n",
        ),
    )
    .ok_or_else(|| "dynamic dispatch change should classify".to_string())?;
    assert_eq!(static_unknown.class, ExposureClass::StaticUnknown);
    assert!(static_unknown.activation.missing_discriminators.is_empty());
    assert!(static_unknown.recommended_next_step.is_none());

    let no_static_path = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    return amount - 10",
        &extract_owners(
            Path::new("src/pricing.py"),
            "def apply_discount(amount):\n    return amount - 10\n",
        ),
        &extract_tests(
            Path::new("tests/test_other.py"),
            "def test_other():\n    other_behavior()\n",
        ),
    )
    .ok_or_else(|| "unrelated return change should classify".to_string())?;
    assert_eq!(no_static_path.class, ExposureClass::NoStaticPath);
    assert!(no_static_path.activation.missing_discriminators.is_empty());
    // #10708: the directly resolvable owner with no static link now carries
    // the honest generic add-test / native-verifier / refresh route.
    assert!(
        no_static_path
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("no statically linked test calls `apply_discount(`"))
    );

    Ok(())
}

#[test]
fn classify_change_populates_language_qualified_owner_ids() -> Result<(), String> {
    let function_owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let function = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    return amount - 10",
        &function_owners,
        &[],
    )
    .ok_or_else(|| "function changed line should classify".to_string())?;
    assert_eq!(
        function.probe.owner.as_ref().map(ToString::to_string),
        Some("python:src/pricing.py::apply_discount".to_string())
    );

    let method_owners = extract_owners(
        Path::new("src/cart.py"),
        "class Cart:\n    def apply_discount(self, amount):\n        return amount - 10\n",
    );
    let method = classify_change(
        Path::new("src/cart.py"),
        3,
        "        return amount - 10",
        &method_owners,
        &[],
    )
    .ok_or_else(|| "method changed line should classify".to_string())?;
    assert_eq!(
        method.probe.owner.as_ref().map(ToString::to_string),
        Some("python:src/cart.py::Cart.apply_discount".to_string())
    );

    let class_owners = extract_owners(
        Path::new("src/models.py"),
        "class Invoice:\n    status = \"pending\"\n\n    def mark_paid(self):\n        return \"paid\"\n",
    );
    let class_body = classify_change(
        Path::new("src/models.py"),
        2,
        "    status = \"pending\"",
        &class_owners,
        &[],
    )
    .ok_or_else(|| "class body changed line should classify".to_string())?;
    assert_eq!(
        class_body.probe.owner.as_ref().map(ToString::to_string),
        Some("python:src/models.py::Invoice".to_string())
    );
    assert_eq!(class_body.owner_kind, None);
    assert!(
        class_body
            .evidence
            .iter()
            .any(|entry| entry == "owner_kind: class")
    );

    let module_owners = extract_owners(
        Path::new("src/settings.py"),
        "DISCOUNT_THRESHOLD = 100\n\ndef threshold():\n    return DISCOUNT_THRESHOLD\n",
    );
    let module = classify_change(
        Path::new("src/settings.py"),
        1,
        "DISCOUNT_THRESHOLD = 100",
        &module_owners,
        &[],
    )
    .ok_or_else(|| "module changed line should classify".to_string())?;
    assert_eq!(
        module.probe.owner.as_ref().map(ToString::to_string),
        Some("python:src/settings.py::<module>".to_string())
    );
    assert_eq!(module.owner_kind, Some(OwnerKind::ModuleFunction));
    Ok(())
}

#[test]
fn python_owner_id_is_stable_when_owner_line_moves() -> Result<(), String> {
    let before = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let after = extract_owners(
        Path::new("src/pricing.py"),
        "\n\n\ndef apply_discount(amount):\n    return amount - 10\n",
    );
    let before_finding = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    return amount - 10",
        &before,
        &[],
    )
    .ok_or_else(|| "before owner should classify".to_string())?;
    let after_finding = classify_change(
        Path::new("src/pricing.py"),
        5,
        "    return amount - 10",
        &after,
        &[],
    )
    .ok_or_else(|| "after owner should classify".to_string())?;

    assert_eq!(before_finding.probe.owner, after_finding.probe.owner);
    // With content-addressed ids, moving the owner to a different line
    // (without changing the expression) must NOT change the probe id.
    assert_eq!(
        before_finding.probe.id, after_finding.probe.id,
        "content-addressed id must be stable across line movement"
    );
    Ok(())
}

#[test]
fn find_related_tests_matches_import_alias_call() {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_alias_pricing.py"),
        "from src.pricing import apply_discount as discount\n\ndef test_discount_alias():\n    assert discount(100) == 90\n",
    );

    let related = find_related_tests(&owners[0], &tests, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].name, "test_discount_alias");
    assert_eq!(related[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(related[0].oracle_strength, OracleStrength::Strong);
}

/// #10750: a large test set is scanned on the rayon workers. The candidates
/// and their order must equal the sequential scan's, including the
/// alternation of related and unrelated tests in the input.
#[test]
fn related_test_candidates_parallel_scan_matches_sequential_order() {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let mut source = "from src.pricing import apply_discount\n\n".to_string();
    for index in 0..700 {
        if index % 3 == 0 {
            source.push_str(&format!(
                "def test_other_{index}():\n    assert other({index}) == {index}\n\n"
            ));
        } else if index % 3 == 1 {
            source.push_str(&format!(
                "def test_discount_{index}():\n    assert apply_discount({index}) == {}\n\n",
                index - 10
            ));
        } else {
            source.push_str(&format!(
                "def test_discount_weak_{index}():\n    assert apply_discount({index})\n\n"
            ));
        }
    }
    let tests = extract_tests(Path::new("tests/test_pricing.py"), &source);
    assert_eq!(tests.len(), 700, "every generated test is extracted");

    let related = related_test_candidates(&owners[0], &tests);

    let sequential: Vec<_> = tests
        .iter()
        .filter_map(|test| related_test_relation(test, &owners[0]).map(|relation| (test, relation)))
        .collect();
    assert_eq!(sequential.len(), related.len());
    assert!(
        related
            .iter()
            .all(|candidate| sequential.iter().any(|(test, relation)| {
                std::ptr::eq(*test, candidate.test) && *relation == candidate.relation
            })),
        "every candidate keeps its sequentially computed relation kind"
    );
    let strong_first = related
        .iter()
        .position(|candidate| candidate.test.name.starts_with("test_discount_weak_"));
    assert_eq!(
        related.len(),
        466,
        "two of every three tests call the owner"
    );
    assert_eq!(
        strong_first,
        Some(233),
        "every strong exact-value test ranks before every weak truthiness test"
    );
    let names: Vec<&str> = related.iter().map(|c| c.test.name.as_str()).collect();
    let mut strong: Vec<&str> = sequential
        .iter()
        .map(|(test, _)| test.name.as_str())
        .filter(|name| !name.starts_with("test_discount_weak_"))
        .collect();
    strong.sort_unstable();
    let mut weak: Vec<&str> = sequential
        .iter()
        .map(|(test, _)| test.name.as_str())
        .filter(|name| name.starts_with("test_discount_weak_"))
        .collect();
    weak.sort_unstable();
    let expected: Vec<&str> = strong.into_iter().chain(weak).collect();
    assert_eq!(names, expected, "parallel order equals the sequential sort");
}

#[test]
fn related_test_matching_ignores_object_method_calls_for_free_functions() {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_order_methods.py"),
        "def test_order_discount_method():\n    assert order.apply_discount(100) == 90\n",
    );

    let related = related_test_candidates(&owners[0], &tests);

    assert!(related.is_empty());
}

#[test]
fn related_test_matching_accepts_module_alias_attribute_calls() {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_module_alias_pricing.py"),
        "import src.pricing as pricing\n\ndef test_discount_module_alias():\n    assert pricing.apply_discount(100) == 90\n",
    );

    let related = related_test_candidates(&owners[0], &tests);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].relation, PythonRelationKind::ImportAliasCall);
}

#[test]
fn related_test_matching_keeps_method_owner_object_calls() {
    let owners = extract_owners(
        Path::new("src/cart.py"),
        "class Cart:\n    def apply_discount(self, amount):\n        return amount - 10\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_cart.py"),
        "def test_cart_discount_method():\n    assert cart.apply_discount(100) == 90\n",
    );

    let related = related_test_candidates(&owners[0], &tests);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].relation, PythonRelationKind::SyntacticCall);
}

#[test]
fn classify_change_uses_import_alias_call_as_strong_relation() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/tax.py"),
        "def apply_tax(amount):\n    return amount + 2\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_checkout_tax.py"),
        "from src.tax import apply_tax as taxed\n\ndef test_checkout_tax_alias_import():\n    assert taxed(10) == 12\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/tax.py"),
        2,
        "    return amount + 2",
        &owners,
        &tests,
    ) else {
        return Err("changed line inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(finding.evidence.iter().any(|entry| entry
        == "related_test_relation: import_alias_call (test_checkout_tax_alias_import)"));
    Ok(())
}

#[test]
fn classify_change_uses_same_stem_test_as_weak_proximity() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "def test_boundary_documented_elsewhere():\n    handler = apply_discount\n    assert 90 == 90\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    return amount - 10",
        &owners,
        &tests,
    ) else {
        return Err("changed line inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::Unknown);
    assert!(
        finding.evidence.iter().any(|entry| entry
            == "related_test_relation: same_stem (test_boundary_documented_elsewhere)")
    );
    Ok(())
}

#[test]
fn patched_heuristic_relation_stays_a_direct_call_gap() -> Result<(), String> {
    let file = Path::new("shop.py");
    let owner = "def fee(n):\n    return n * 2\n\ndef other():\n    return 30\n";
    let owners = extract_owners(file, owner);
    for (assertion, class, relation) in [
        (
            "reference = fee\n    assert target() == 30",
            ExposureClass::WeaklyExposed,
            "same_stem",
        ),
        (
            "assert fee(10) == 30",
            ExposureClass::StaticUnknown,
            "syntactic_call",
        ),
    ] {
        let tests = extract_tests(
            Path::new("tests/test_shop.py"),
            &format!(
                "from unittest.mock import patch\nfrom shop import fee\n\n@patch('shop.other', return_value=30)\ndef test_fee(target):\n    {assertion}\n"
            ),
        );
        let finding = super::classify::classify_change_with_source(
            file,
            2,
            "    return n * 2",
            Some("    return n * 3"),
            &owners,
            &tests,
            Some(owner),
        )
        .ok_or("expected a finding for fee")?;
        assert_eq!(finding.class, class, "{finding:?}");
        assert!(
            finding
                .evidence
                .iter()
                .any(|s| s == &format!("related_test_relation: {relation} (test_fee)"))
        );
        assert_eq!(
            finding
                .evidence
                .iter()
                .any(|s| s.starts_with("static_limit mocked_module")),
            relation == "syntactic_call"
        );
    }
    Ok(())
}

#[test]
fn same_stem_relation_accepts_suffix_and_orders_after_direct_calls() {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let mut tests = extract_tests(
        Path::new("tests/pricing_test.py"),
        "def test_same_stem_only():\n    handler = apply_discount\n    assert 90 == 90\n",
    );
    tests.extend(extract_tests(
        Path::new("tests/test_checkout.py"),
        "def test_direct_call():\n    assert apply_discount(100) == 90\n",
    ));

    let related = related_test_candidates(&owners[0], &tests);

    assert_eq!(normalize_test_stem("pricing_test"), "pricing");
    assert_eq!(related.len(), 2);
    assert_eq!(related[0].relation, PythonRelationKind::SyntacticCall);
    assert_eq!(related[1].relation, PythonRelationKind::SameStem);
}

#[test]
fn static_limit_detection_covers_python_preview_limit_kinds() {
    let imported_owner = extract_owners(
        Path::new("src/service.py"),
        "from external.client import remote_total\n\ndef total():\n    return remote_total()\n",
    )
    .remove(0);
    let decorated_owner = extract_owners(
        Path::new("src/service.py"),
        "@retry(times=3)\ndef total():\n    return 1\n",
    )
    .remove(0);
    let plain_owner =
        extract_owners(Path::new("src/service.py"), "def total():\n    return 1\n").remove(0);
    let tests = extract_tests(
        Path::new("tests/test_service.py"),
        "from unittest.mock import patch\nfrom src.service import total\n\n@patch(\"src.service.remote_total\")\ndef test_total(mock_remote):\n    assert total() == 1\n",
    );
    let candidates = related_test_candidates(&plain_owner, &tests);
    let monkeypatch_tests = extract_tests(
        Path::new("tests/test_service.py"),
        "from src.service import total\n\ndef test_total(monkeypatch):\n    monkeypatch.setattr(\"src.service.remote_total\", lambda: 1)\n    assert total() == 1\n",
    );
    let monkeypatch_candidates = related_test_candidates(&plain_owner, &monkeypatch_tests);
    let property_based_tests = extract_tests(
        Path::new("tests/test_service.py"),
        "from hypothesis import given, strategies as st\nfrom src.service import total\n\n@given(st.integers())\ndef test_total_property_based(value):\n    assert total(value) >= 0\n",
    );
    let property_based_candidates = related_test_candidates(&plain_owner, &property_based_tests);
    let property_based_with_exact_tests = {
        let mut tests = property_based_tests.clone();
        tests.extend(extract_tests(
            Path::new("tests/test_service_exact.py"),
            "from src.service import total\n\ndef test_total_exact():\n    assert total(1) == 1\n",
        ));
        tests
    };
    let property_based_with_exact_candidates =
        related_test_candidates(&plain_owner, &property_based_with_exact_tests);
    let unresolved_fixture_tests = extract_tests(
        Path::new("tests/test_service.py"),
        "from src.service import total\n\ndef test_total_fixture_case(case):\n    assert total(case.value) == case.expected\n",
    );
    let unresolved_fixture_candidates =
        related_test_candidates(&plain_owner, &unresolved_fixture_tests);
    let unresolved_fixture_with_exact_tests = {
        let mut tests = unresolved_fixture_tests.clone();
        tests.extend(extract_tests(
            Path::new("tests/test_service_exact.py"),
            "from src.service import total\n\ndef test_total_exact():\n    assert total(1) == 1\n",
        ));
        tests
    };
    let unresolved_fixture_with_exact_candidates =
        related_test_candidates(&plain_owner, &unresolved_fixture_with_exact_tests);
    let parametrized_tests = extract_tests(
        Path::new("tests/test_service.py"),
        "import pytest\nfrom src.service import total\n\n@pytest.mark.parametrize(\"value, expected\", [(1, 1)])\ndef test_total_parametrized(value, expected):\n    assert total(value) == expected\n",
    );
    let parametrized_candidates = related_test_candidates(&plain_owner, &parametrized_tests);
    let property_based_with_same_test_exact_tests = extract_tests(
        Path::new("tests/test_service.py"),
        "from hypothesis import given, strategies as st\nfrom src.service import total\n\n@given(st.integers())\ndef test_total_property_based(value):\n    assert total(1) == 1\n",
    );
    let property_based_with_same_test_exact_candidates =
        related_test_candidates(&plain_owner, &property_based_with_same_test_exact_tests);
    let opaque_helper_tests = extract_tests(
        Path::new("tests/test_service.py"),
        "from src.service import total\n\ndef test_total_custom_helper():\n    result = total()\n    assert_total_result(result)\n",
    );
    let opaque_helper_candidates = related_test_candidates(&plain_owner, &opaque_helper_tests);
    let opaque_helper_with_exact_tests = extract_tests(
        Path::new("tests/test_service.py"),
        "from src.service import total\n\ndef test_total_custom_helper_and_exact():\n    result = total()\n    assert_total_result(result)\n    assert result == 1\n",
    );
    let opaque_helper_with_exact_candidates =
        related_test_candidates(&plain_owner, &opaque_helper_with_exact_tests);

    assert_eq!(
        static_limit_for_change("    return getattr(client, name)()", &plain_owner, &[])
            .map(|limit| limit.kind),
        Some(StaticLimitKind::DynamicDispatch)
    );
    assert_eq!(
        static_limit_for_change("    return type(\"Dynamic\", (), {})", &plain_owner, &[])
            .map(|limit| limit.kind),
        Some(StaticLimitKind::Metaprogramming)
    );
    // A one-argument `type(x)` reads a class and creates none (#18824).
    assert_eq!(
        static_limit_for_change(
            "    raise TypeError(f'text must be str, not {type(text).__name__}')",
            &plain_owner,
            &[]
        )
        .map(|limit| limit.kind),
        None
    );
    assert_eq!(
        static_limit_for_change("    return 1", &decorated_owner, &[]).map(|limit| limit.kind),
        Some(StaticLimitKind::DecoratorIndirection)
    );
    assert_eq!(
        static_limit_for_change("    return total()", &plain_owner, &candidates)
            .map(|limit| limit.kind),
        Some(StaticLimitKind::MockedModule)
    );
    assert_eq!(
        static_limit_for_change("    return total()", &plain_owner, &monkeypatch_candidates)
            .map(|limit| limit.kind),
        Some(StaticLimitKind::MockedModule)
    );
    assert_eq!(
        static_limit_for_change("    return 1", &plain_owner, &property_based_candidates)
            .map(|limit| limit.kind),
        Some(StaticLimitKind::PropertyBasedTest)
    );
    assert_eq!(
        static_limit_for_change(
            "    return 1",
            &plain_owner,
            &property_based_with_exact_candidates
        )
        .map(|limit| limit.kind),
        Some(StaticLimitKind::PropertyBasedTest)
    );
    assert_eq!(
        static_limit_for_change(
            "    return 1",
            &plain_owner,
            &property_based_with_same_test_exact_candidates
        )
        .map(|limit| limit.kind),
        None
    );
    assert_eq!(
        static_limit_for_change("    return 1", &plain_owner, &unresolved_fixture_candidates)
            .map(|limit| limit.kind),
        Some(StaticLimitKind::UnresolvedPytestFixture)
    );
    assert_eq!(
        static_limit_for_change(
            "    return 1",
            &plain_owner,
            &unresolved_fixture_with_exact_candidates
        )
        .map(|limit| limit.kind),
        None
    );
    assert_eq!(
        static_limit_for_change("    return 1", &plain_owner, &parametrized_candidates)
            .map(|limit| limit.kind),
        None
    );
    assert_eq!(
        static_limit_for_change("    return 1", &plain_owner, &opaque_helper_candidates)
            .map(|limit| limit.kind),
        Some(StaticLimitKind::OpaqueCustomAssertionHelper)
    );
    assert_eq!(
        static_limit_for_change(
            "    return 1",
            &plain_owner,
            &opaque_helper_with_exact_candidates
        )
        .map(|limit| limit.kind),
        None
    );
    assert_eq!(
        static_limit_for_change("    return remote_total()", &imported_owner, &[])
            .map(|limit| limit.kind),
        Some(StaticLimitKind::MissingImportGraph)
    );
    assert_eq!(
        static_limit_for_change("    return lambda value: value + 1", &plain_owner, &[])
            .map(|limit| limit.kind),
        Some(StaticLimitKind::UnsupportedSyntax)
    );
    let mock_owner = extract_owners(
        Path::new("src/callbacks.py"),
        "from unittest.mock import MagicMock\n\ndef recording_callback():\n    callback = MagicMock(name=\"receipt\")\n    return callback\n",
    )
    .remove(0);
    assert_eq!(
        static_limit_for_change(
            "    callback = MagicMock(name=\"receipt.sent\")",
            &mock_owner,
            &[]
        )
        .map(|limit| limit.kind),
        None
    );
}

#[test]
fn classify_change_static_limit_fails_closed_even_with_strong_oracle() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/service.py"),
        "def call_named(client, name):\n    return getattr(client, name)()\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_service.py"),
        "from src.service import call_named\n\ndef test_call_named_dispatches():\n    assert call_named(client, \"total\") == 10\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/service.py"),
        2,
        "    return getattr(client, name)()",
        &owners,
        &tests,
    ) else {
        return Err("changed line inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::DynamicDispatch)
    );
    assert_eq!(
        finding.stop_reasons,
        vec![StopReason::DynamicDispatchUnresolved]
    );
    assert!(finding.recommended_next_step.is_none());
    assert!(finding.canonical_gap.is_none());
    assert_eq!(finding.ripr.infect.state, StageState::Unknown);
    assert_eq!(finding.ripr.propagate.state, StageState::Unknown);
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Unknown);
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry.starts_with("static_limit dynamic_dispatch:"))
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|entry| entry.contains("Static limit `dynamic_dispatch`"))
    );
    Ok(())
}

#[test]
fn classify_change_property_based_test_fails_closed() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "from hypothesis import given, strategies as st\nfrom src.pricing import apply_discount\n\n@given(st.integers(min_value=0), st.integers(min_value=0))\ndef test_apply_discount_property(amount, threshold):\n    assert apply_discount(amount, threshold) <= amount\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    if amount >= threshold:",
        &owners,
        &tests,
    ) else {
        return Err("changed predicate inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PropertyBasedTest)
    );
    assert_eq!(finding.stop_reasons, vec![StopReason::StaticProbeUnknown]);
    assert!(finding.canonical_gap.is_none());
    assert!(finding.recommended_next_step.is_none());
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Unknown);
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry.starts_with("static_limit property_based_test:"))
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|entry| entry.contains("Static limit `property_based_test`"))
    );
    Ok(())
}

#[test]
fn classify_change_unresolved_pytest_fixture_fails_closed() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "from src.pricing import apply_discount\n\ndef test_apply_discount_fixture_case(discount_case):\n    assert apply_discount(discount_case.amount, discount_case.threshold) == discount_case.expected\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    if amount >= threshold:",
        &owners,
        &tests,
    ) else {
        return Err("changed predicate inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::UnresolvedPytestFixture)
    );
    assert_eq!(finding.stop_reasons, vec![StopReason::StaticProbeUnknown]);
    assert!(finding.canonical_gap.is_none());
    assert!(finding.recommended_next_step.is_none());
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Unknown);
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry.starts_with("static_limit unresolved_pytest_fixture:"))
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|entry| entry.contains("Static limit `unresolved_pytest_fixture`"))
    );
    // The blocker is named so the reader knows which fixture to open (#10979).
    assert!(
        finding.evidence.iter().any(|entry| entry
            == "unresolved_fixtures: discount_case (test_apply_discount_fixture_case)"),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

/// Classify the changed predicate against a parametrized pytest test whose
/// module text is `module_text` (#10979).
fn classify_parametrized_module(module_text: &str) -> Result<Finding, String> {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
    );
    let tests = extract_tests(Path::new("tests/test_pricing.py"), module_text);
    assert_eq!(
        tests.len(),
        1,
        "fixture must parse exactly one test: {tests:?}"
    );
    assert_eq!(
        tests[0].direct_parametrized,
        vec!["amount".to_string(), "expected".to_string()],
        "fixture must read both parametrize argnames"
    );
    classify_change(
        Path::new("src/pricing.py"),
        2,
        "    if amount >= threshold:",
        &owners,
        &tests,
    )
    .ok_or_else(|| "changed predicate inside owner should classify".to_string())
}

const PARAMETRIZED_TEST: &str = "@pytest.mark.parametrize((\"amount\", \"expected\"), [(5, 5), (50, 40)])\ndef test_apply_discount(amount, expected):\n    assert apply_discount(amount, 10) == expected\n";

#[test]
fn classify_change_parametrize_argnames_survive_prose_that_names_dynamic_writers()
-> Result<(), String> {
    // Words such as `vars` and `reload` in a docstring or a comment write
    // nothing (#10979): the parametrize argnames are still values pytest
    // passes to the test, not fixtures.
    let module_text = format!(
        "import pytest\nfrom src.pricing import apply_discount\n\n# Flask --reload/--no-reload and setattr are only prose here.\n{PARAMETRIZED_TEST}\ndef helper_other():\n    \"\"\"Env vars are plain strings; globals() and exec are not called.\"\"\"\n    assert apply_discount(5, 10) == 5\n"
    );
    let finding = classify_parametrized_module(&module_text)?;
    assert_ne!(
        finding.static_limit_kind,
        Some(StaticLimitKind::UnresolvedPytestFixture),
        "{:?}",
        finding.evidence
    );
    assert_ne!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn classify_change_parametrize_argnames_stay_unsettled_when_code_writes_the_namespace()
-> Result<(), String> {
    // The discriminating negative: the same module with a real dynamic
    // writer in code, an f-string expression, or `sys.modules` keeps the
    // fail-closed fixture limit.
    for writer in [
        "vars()\n",
        "globals()[\"pytest\"] = object()\n",
        "label = f\"{globals()}\"\n",
        "import sys\nsys . modules[\"pytest\"] = object()\n",
        "setattr(object(), \"x\", 1)\n",
        "eval(\"globals().update(x=1)\")\n",
        "import pydoc\npydoc.locate(\"importlib.reload\")(object())\n",
        "getattr(object(), \"__setattr__\")(\"x\", 1)\n",
    ] {
        let module_text = format!(
            "import pytest\nfrom src.pricing import apply_discount\n\n{writer}\n{PARAMETRIZED_TEST}"
        );
        let finding = classify_parametrized_module(&module_text)?;
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::UnresolvedPytestFixture),
            "writer {writer:?} must keep the limit: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn classify_change_names_unsettled_indirect_values_apart_from_known_fixtures() -> Result<(), String>
{
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
    );
    // `indirect=` is a call ripr cannot read: `amount` is a parametrize value
    // that may or may not pass through a fixture, while `rate` is a plain
    // fixture the test takes (#10979).
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "import pytest\nfrom src.pricing import apply_discount\n\n@pytest.mark.parametrize(\"amount\", [5], indirect=flag())\ndef test_apply_discount(amount, rate):\n    assert apply_discount(amount, rate) == 5\n",
    );
    let finding = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    if amount >= threshold:",
        &owners,
        &tests,
    )
    .ok_or_else(|| "changed predicate inside owner should classify".to_string())?;
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::UnresolvedPytestFixture)
    );
    for expected in [
        "unresolved_fixtures: rate (test_apply_discount)",
        "unsettled_indirect_params: amount (test_apply_discount)",
    ] {
        assert!(
            finding.evidence.iter().any(|entry| entry == expected),
            "{expected} missing from {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn classify_change_opaque_custom_assertion_helper_fails_closed() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "from src.pricing import apply_discount\n\ndef assert_discounted(result):\n    assert result < 100\n\ndef test_apply_discount_custom_helper():\n    result = apply_discount(100, 50)\n    assert_discounted(result)\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    if amount >= threshold:",
        &owners,
        &tests,
    ) else {
        return Err("changed predicate inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::OpaqueCustomAssertionHelper)
    );
    assert_eq!(finding.stop_reasons, vec![StopReason::StaticProbeUnknown]);
    assert!(finding.canonical_gap.is_none());
    assert!(finding.recommended_next_step.is_none());
    assert!(finding.activation.missing_discriminators.is_empty());
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Unknown);
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry.starts_with("static_limit opaque_custom_assertion_helper:"))
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|entry| entry.contains("Static limit `opaque_custom_assertion_helper`"))
    );
    Ok(())
}

#[test]
fn classify_change_static_limit_omits_activation_discriminators() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/service.py"),
        "def has_named_value(client, name, threshold):\n    if getattr(client, name) >= threshold:\n        return True\n    return False\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_service.py"),
        "from src.service import has_named_value\n\ndef test_has_named_value():\n    assert has_named_value(client, \"total\", 10) is True\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/service.py"),
        2,
        "    if getattr(client, name) >= threshold:",
        &owners,
        &tests,
    ) else {
        return Err("changed predicate inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::DynamicDispatch)
    );
    assert!(finding.flow_sinks.is_empty());
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding
            .evidence
            .iter()
            .all(|entry| !entry.starts_with("missing_discriminator:"))
    );
    Ok(())
}

#[test]
fn classify_change_returns_no_static_path_without_related_test() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_other.py"),
        "def test_other():\n    other_behavior()\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    return amount - 10",
        &owners,
        &tests,
    ) else {
        return Err("changed line inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.owner_kind, Some(OwnerKind::Function));
    assert!(finding.related_tests.is_empty());
    assert_eq!(finding.ripr.reach.state, StageState::No);
    assert_eq!(finding.ripr.infect.state, StageState::Yes);
    assert_eq!(finding.ripr.propagate.state, StageState::Yes);
    // #10708: the directly resolvable owner with no static link gains honest
    // generic guidance — the ordered add-test / native-verifier / refresh
    // route — while classification, confidence, and related-test evidence
    // stay put.
    assert!(
        (finding.confidence - 0.4).abs() < f32::EPSILON,
        "no-static-path confidence stays 0.4; got {}",
        finding.confidence
    );
    assert!(finding.static_limit_kind.is_none());
    assert!(finding.related_tests.is_empty());
    let step = finding
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "owner with no static link must carry guidance".to_string())?;
    for expected in [
        "no statically linked test calls `apply_discount(`",
        "check the existing tests for a call ripr does not trace, and if none runs it, add a test that calls the changed owner",
        "an exact return-value assertion",
        "run the project's native Python test command",
        "rerun `ripr check`",
    ] {
        assert!(
            step.contains(expected),
            "next step must contain {expected:?}; got: {step}"
        );
    }
    for forbidden in [
        "python -m pytest",
        "pytest",
        "unittest",
        "tests/test_",
        "test_pricing",
    ] {
        assert!(
            !step.contains(forbidden),
            "no invented exact file/command may appear; found {forbidden:?} in: {step}"
        );
    }
    assert!(
        !step.contains("no test "),
        "must not claim universal test absence; got: {step}"
    );
    Ok(())
}

#[test]
fn classify_change_ignores_unrelated_text_mentions() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_docs.py"),
        "def test_docs_mentions_owner():\n    assert \"apply_discount(\" in \"apply_discount(\"\n",
    );

    let Some(finding) = classify_change(
        Path::new("src/pricing.py"),
        2,
        "    return amount - 10",
        &owners,
        &tests,
    ) else {
        return Err("changed line inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    // #10708 negative: a text-only mention is not a related test, reach,
    // oracle, or repair credit — but the owner with no static link keeps the
    // same honest generic guidance as the no-link case, not silence.
    assert_eq!(finding.ripr.reach.state, StageState::No);
    assert!(finding.static_limit_kind.is_none());
    let step = finding
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "text-only mention must not silence guidance".to_string())?;
    assert!(
        step.contains("no statically linked test calls `apply_discount(`"),
        "guidance must keep the statically-linked wording; got: {step}"
    );
    assert!(
        step.contains("add a test that calls the changed owner"),
        "guidance must keep the ordered add-test route; got: {step}"
    );
    Ok(())
}

#[test]
fn transitive_reach_witness_silences_with_no_link_guidance() -> Result<(), String> {
    // TABLE_SOURCE in transitive_reach.rs: _get_padding_width reachable via
    // render; the test constructs Table but never calls the changed method.
    // #10708 requires the stale direct-call advice to not survive the
    // witness: class, evidence, and readiness stay, guidance goes silent.
    let source = "class Table:\n    def __init__(self):\n        self.columns = [1, 2]\n\n    def __rich_console__(self, console, options):\n        return self._calculate_column_widths()\n\n    def _calculate_column_widths(self):\n        return self._get_padding_width(0)\n\n    def _get_padding_width(self, column_index):\n        if column_index == len(self.columns) - 1:\n            return 0\n        return 1\n";
    let changed = "        if column_index == len(self.columns) - 1:";
    let line = source
        .lines()
        .position(|line| line == changed)
        .ok_or_else(|| "fixture source must contain the changed line".to_string())?
        + 1;
    let mut owners = extract_owners(Path::new("src/table.py"), source);
    super::related_tests::apply_class_facts(&mut owners);
    let tests = extract_tests(
        Path::new("tests/test_table.py"),
        "from src.table import Table\n\ndef test_print_table():\n    table = Table()\n    assert table is not None\n",
    );
    let Some(finding) = classify_change(Path::new("src/table.py"), line, changed, &owners, &tests)
    else {
        return Err("changed line inside owner should classify".to_string());
    };
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    assert!(finding.recommended_next_step.is_none());
    assert!(
        finding
            .missing
            .iter()
            .all(|line| !line.contains("ripr found no Python test that references")),
        "witnessed limitation must not claim no tests were found: {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn typer_sibling_helper_keeps_guidance_but_registered_command_stays_silent() -> Result<(), String> {
    // #10708 Devin thread 1 (executable-confirmed): a Typer app elsewhere in
    // the module must not silence an unrelated plain helper; a function the
    // decorator registers as a command stays silent.
    let source = "import typer\n\napp = typer.Typer()\n\ndef calculate_total(x):\n    return x + 2\n\n@app.command()\ndef serve(port):\n    return port\n";
    let owners = extract_owners(Path::new("src/billing.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_other.py"),
        "def test_other():\n    assert True\n",
    );
    let helper_changed = "    return x + 2";
    let helper_line = source
        .lines()
        .position(|line| line == helper_changed)
        .ok_or_else(|| "fixture source must contain the helper line".to_string())?
        + 1;
    let Some(helper) = classify_change(
        Path::new("src/billing.py"),
        helper_line,
        helper_changed,
        &owners,
        &tests,
    ) else {
        return Err("helper change should classify".to_string());
    };
    assert_eq!(helper.class, ExposureClass::NoStaticPath);
    assert!(helper.related_tests.is_empty());
    assert!(helper.static_limit_kind.is_none());
    let step = helper
        .recommended_next_step
        .as_deref()
        .ok_or_else(|| "plain helper beside a Typer app must carry guidance".to_string())?;
    assert!(
        step.contains("no statically linked test calls `calculate_total(`"),
        "guidance must name the helper; got: {step}"
    );
    let command_changed = "    return port";
    let command_line = source
        .lines()
        .position(|line| line == command_changed)
        .ok_or_else(|| "fixture source must contain the command line".to_string())?
        + 1;
    let Some(command) = classify_change(
        Path::new("src/billing.py"),
        command_line,
        command_changed,
        &owners,
        &tests,
    ) else {
        return Err("command change should classify".to_string());
    };
    assert_eq!(command.class, ExposureClass::NoStaticPath);
    assert!(command.recommended_next_step.is_none());
    Ok(())
}

#[test]
fn analyze_diff_returns_zero_findings_and_counts_accepted_files() -> Result<(), String> {
    let root = unique_test_root("accepted-changed-files");
    for path in ["scripts/run.py", "src/util.py"] {
        let file = root.join(path);
        let parent = file.parent().ok_or("fixture file must have a parent")?;
        std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
        std::fs::write(&file, "# Readable non-behavioral source\n")
            .map_err(|err| format!("write source: {err}"))?;
    }
    let adapter = PythonAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![
        changed("scripts/run.py"),
        changed("src/lib.rs"),
        changed("docs/README.md"),
        changed("src/util.py"),
        changed("src/index.ts"),
    ];
    let result = adapter.analyze_diff(&options, &policy, &changed_files)?;
    assert!(result.findings.is_empty());
    assert_eq!(result.changed_files, 2);
    assert!(result.limitations.is_empty());
    std::fs::remove_dir_all(root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// Generous injected bounds: every ordinary fixture workspace fits without
/// tripping a cap, so these tests exercise disclosure only when a bound is
/// deliberately tightened.
fn generous_walk_limits() -> PythonDiffWalkLimits {
    PythonDiffWalkLimits {
        max_workspace_files: DEFAULT_PYTHON_MAX_WORKSPACE_FILES,
        max_file_read_bytes: DEFAULT_PYTHON_MAX_FILE_READ_BYTES,
        max_workspace_read_bytes: DEFAULT_PYTHON_MAX_WORKSPACE_READ_BYTES,
    }
}

/// Past the cap, a refused file that names what the diff changes keeps the
/// run partial (#10785): `b.py` calls the changed `a`, and the changed file
/// takes the only slot.
#[test]
fn analyze_diff_discloses_workspace_file_count_cap() -> Result<(), String> {
    let root = unique_test_root("diff-walk-count-cap");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(&root.join("a.py"), "def a():\n    return 1\n")?;
    write_repo_file(
        &root.join("b.py"),
        "from a import a\n\n\ndef b():\n    return a()\n",
    )?;
    let options = repo_options(&root);
    let limits = PythonDiffWalkLimits {
        max_workspace_files: 1,
        ..generous_walk_limits()
    };
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("a.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "    return 1".to_string(),
            new_side_line: 2,
        }],
        removed_lines: Vec::new(),
    }];
    let result = PythonAdapter::analyze_diff_with_limits(&options, &changed_files, limits)?;
    assert_eq!(
        result.limitations.len(),
        1,
        "exactly the count-cap disclosure is expected, got {:?}",
        result
            .limitations
            .iter()
            .map(|limitation| limitation.bounded_detail.clone())
            .collect::<Vec<_>>()
    );
    let limitation = &result.limitations[0];
    assert_eq!(limitation.kind, AnalysisLimitationKind::DiffScopeOversized);
    assert_eq!(limitation.affected_items, Some(1));
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("1 of the 1 discovered .py file(s) that may reach the diff"),
        "refused reaching count missing from detail: {detail}"
    );
    assert!(
        detail.contains("RIPR_PYTHON_MAX_WORKSPACE_FILES"),
        "control knob missing from detail: {detail}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn analyze_diff_discloses_per_file_read_cap() -> Result<(), String> {
    let root = unique_test_root("diff-file-read-cap");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(&root.join("small.py"), "def small():\n    return 1\n")?;
    write_repo_file(&root.join("big.py"), &format!("X = {}\n", "1".repeat(200)))?;
    let options = repo_options(&root);
    let limits = PythonDiffWalkLimits {
        max_file_read_bytes: 100,
        ..generous_walk_limits()
    };
    let result = PythonAdapter::analyze_diff_with_limits(&options, &[], limits)?;
    assert_eq!(
        result.limitations.len(),
        1,
        "exactly the per-file cap disclosure is expected, got {:?}",
        result
            .limitations
            .iter()
            .map(|limitation| limitation.bounded_detail.clone())
            .collect::<Vec<_>>()
    );
    let limitation = &result.limitations[0];
    assert_eq!(
        limitation.kind,
        AnalysisLimitationKind::LanguageScopeUnsupported
    );
    assert_eq!(limitation.path.as_deref(), Some("big.py"));
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("file_read_capped"),
        "distinguishable reason missing from detail: {detail}"
    );
    assert!(
        detail.contains("RIPR_PYTHON_MAX_FILE_READ_BYTES"),
        "control knob missing from detail: {detail}"
    );
    // The under-limit file is analyzed normally: no skipped files.
    assert_eq!(result.skipped_files, 0);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #6824: a syntax error in a changed file must surface as a named typed
/// `producer_failure` on the PR-local diff path — the same shape the Rust
/// twin emits for its unparseable files — never as a silent, limitations-
/// empty candidate zero. Before the fix the typed
/// `source_fact_parse_error` row reached repo mode only and was dropped
/// here.
#[test]
fn changed_file_syntax_error_is_a_named_producer_failure_not_a_zero() -> Result<(), String> {
    let root = unique_test_root("diff-syntax-error");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    // The changed file is present but unparseable: the normal mid-edit
    // state for a coding agent (`>` mutation plus an appended broken def).
    write_repo_file(
        &root.join("pricing.py"),
        "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 1\n\ndef broken(:\n",
    )?;
    write_repo_file(&root.join("helper.py"), "def helper():\n    return 1\n")?;
    // An unchanged sibling with a syntax error stays out of the diff-scoped
    // limitation set (the read-failure disclosure model): its context loss
    // matches the Rust twin's unchanged-file behavior.
    write_repo_file(&root.join("unchanged_broken.py"), "def broken(:\n")?;
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("pricing.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "    if amount >= threshold:".to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            text: "    if amount > threshold:".to_string(),
            new_side_line: 2,
        }],
    }];
    let result = PythonAdapter::analyze_diff_with_limits(
        &repo_options(&root),
        &changed_files,
        generous_walk_limits(),
    )?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    let [limitation] = result.limitations.as_slice() else {
        return Err(format!(
            "exactly one producer failure expected, got {}: {:?}",
            result.limitations.len(),
            result.limitations
        ));
    };
    assert_eq!(limitation.kind, AnalysisLimitationKind::ProducerFailure);
    assert_eq!(limitation.producer_stage, AnalysisStage::LanguageAdapter);
    assert_eq!(limitation.path.as_deref(), Some("pricing.py"));
    assert_eq!(limitation.affected_items, Some(1));
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("pricing.py") && detail.contains("syntax error"),
        "detail must name the unparseable file: {detail}"
    );
    assert_eq!(
        limitation.recovery.kind,
        AnalysisRecoveryKind::InspectFailure
    );
    assert!(
        limitation
            .recovery
            .detail
            .contains("Fix the file so it parses as Python"),
        "recovery must name the fix-then-rerun action: {:?}",
        limitation.recovery.detail
    );
    // The healthy sibling file is still analyzed normally.
    assert_eq!(result.changed_files, 1);
    Ok(())
}

/// #22410: deleting the blank line at the end of a file is a common formatter
/// edit. It must not withhold the file's findings, while a diff that does not
/// match the source still does.
#[test]
fn a_deleted_blank_line_at_the_end_keeps_the_findings_of_the_file() -> Result<(), String> {
    let line = |number: usize, text: &str| ChangedLine {
        line: number,
        text: text.to_string(),
        new_side_line: number,
    };
    let body = "def add_one(amount):\n    return amount + 1\n";
    let edit = (
        line(2, "    return amount + 1"),
        line(2, "    return amount"),
    );
    for (name, added, removed, findings, withheld) in [
        (
            "edit",
            vec![edit.0.clone()],
            vec![edit.1.clone(), line(3, "")],
            1,
            false,
        ),
        ("blank only", vec![], vec![line(3, "")], 0, false),
        (
            "two blanks",
            vec![edit.0.clone()],
            vec![edit.1.clone(), line(3, ""), line(4, "")],
            1,
            false,
        ),
        (
            "text that is not in the file",
            vec![line(2, "    return amount + 2")],
            vec![edit.1.clone()],
            0,
            true,
        ),
    ] {
        let root = unique_test_root("diff-deleted-last-blank");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        write_repo_file(&root.join("pricing.py"), body)?;
        let changed_files = vec![ChangedFile {
            path: PathBuf::from("pricing.py"),
            added_lines: added,
            removed_lines: removed,
        }];
        let result = PythonAdapter::analyze_diff_with_limits(
            &repo_options(&root),
            &changed_files,
            generous_walk_limits(),
        )?;
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        assert_eq!(result.findings.len(), findings, "{name}");
        assert_eq!(!result.limitations.is_empty(), withheld, "{name}");
    }
    Ok(())
}

/// Analyze a one-line diff in a module whose `except` line is `except_line`
/// and return its single producer-failure limitation.
fn except_clause_parse_limitation(
    root_name: &str,
    except_line: &str,
) -> Result<AnalysisLimitation, String> {
    let root = unique_test_root(root_name);
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(
        &root.join("pricing.py"),
        &format!(
            "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 1\n\n\ndef parse(value):\n    try:\n        return int(value)\n{except_line}\n        return None\n"
        ),
    )?;
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("pricing.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "    if amount >= threshold:".to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            text: "    if amount > threshold:".to_string(),
            new_side_line: 2,
        }],
    }];
    let result = PythonAdapter::analyze_diff_with_limits(
        &repo_options(&root),
        &changed_files,
        generous_walk_limits(),
    )?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    let [limitation] = result.limitations.as_slice() else {
        return Err(format!(
            "exactly one producer failure expected, got {:?}",
            result.limitations
        ));
    };
    assert_eq!(limitation.kind, AnalysisLimitationKind::ProducerFailure);
    Ok(limitation.clone())
}

/// #17648: valid Python 3.14 `except A, B:` (PEP 758) is not a syntax error
/// the user should fix: the limitation names the unsupported form instead.
#[test]
fn pep758_except_clause_names_the_unsupported_form() -> Result<(), String> {
    let limitation =
        except_clause_parse_limitation("diff-pep758-except", "    except ValueError, TypeError:")?;
    assert_eq!(
        limitation.recovery.detail,
        crate::analysis_outcome::PYTHON_PEP758_EXCEPT_RECOVERY
    );
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(detail.contains("PEP 758"), "{detail}");
    Ok(())
}

/// #17710 review: `except A,, B:` is a syntax error on every Python version,
/// so it keeps the ordinary parse-failure recovery, not PEP 758 guidance.
#[test]
fn malformed_except_list_keeps_the_parse_failure_recovery() -> Result<(), String> {
    let limitation = except_clause_parse_limitation(
        "diff-pep758-except-malformed",
        "    except ValueError,, TypeError:",
    )?;
    assert_eq!(
        limitation.recovery.detail,
        crate::analysis_outcome::PYTHON_PARSE_FAILURE_RECOVERY
    );
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(!detail.contains("PEP 758"), "{detail}");
    Ok(())
}

#[test]
fn pep758_except_clause_shapes() {
    for line in [
        "    except ValueError, TypeError:",
        "except* ValueError, TypeError:",
        "    except (ValueError), TypeError:  # c",
        "    except errors.A, errors.B, errors.C: pass",
        "    except errors.A[1:2], errors.B: pass",
    ] {
        assert!(super::pep758_except_clause(line), "{line}");
    }
    for line in [
        "    except (ValueError, TypeError):",
        "    except ValueError:",
        "    except ValueError, TypeError as error:",
        "    except:",
        "    exception_types = A, B",
        "    excepted, other = 1, 2",
        "    except f(a, b):",
        // #17710 review: the parenthesized rewrite must parse too.
        "    except ValueError,, KeyError:",
        "    except ValueError, KeyError KeyError:",
        "    except ValueError, def:",
        "    except ValueError, (KeyError:",
        "    except ValueError), KeyError:",
    ] {
        assert!(!super::pep758_except_clause(line), "{line}");
    }
    let source = "try:\n    pass\nexcept KeyError, OSError:\n    pass\n";
    let comma = source.find(',').unwrap_or_default();
    assert!(super::pep758_except_at_error(
        source,
        &format!("parse_error: invalid syntax. Got unexpected token ',' at byte offset {comma}")
    ));
    assert!(!super::pep758_except_at_error(
        source,
        "parse_error: invalid syntax at byte offset 0"
    ));
    assert!(!super::pep758_except_at_error(
        source,
        "parse_error: no offset"
    ));
}

/// #7386: a changed file under a built-in excluded directory (`build/`) is
/// dropped from diff analysis unless its exact repository-relative path is
/// declared in `[languages.python] handwritten_files`; the declaration
/// admits it past the excluded-directory conventions and it is counted.
#[test]
fn declared_handwritten_file_under_build_dir_is_analyzed() -> Result<(), String> {
    let root = unique_test_root("diff-handwritten-build-dir");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(
        &root.join("build/lib/pipeline.py"),
        "def normalize(value):
    return value.strip().lower()
",
    )?;
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("build/lib/pipeline.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "    return value.strip().lower()".to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            text: "    return value.lower()".to_string(),
            new_side_line: 2,
        }],
    }];

    let undeclared = PythonAdapter::analyze_diff_with_handwritten(
        &repo_options(&root),
        &changed_files,
        generous_walk_limits(),
        &crate::config::PythonLanguageConfig::default(),
    )?;
    if undeclared.changed_files != 0 {
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        return Err(format!(
            "excluded-dir file must stay dropped without a declaration, got {} changed file(s)",
            undeclared.changed_files
        ));
    }

    let declared = PythonAdapter::analyze_diff_with_handwritten(
        &repo_options(&root),
        &changed_files,
        generous_walk_limits(),
        &crate::config::PythonLanguageConfig {
            handwritten_files: vec!["build/lib/pipeline.py".to_string()],
            ..crate::config::PythonLanguageConfig::default()
        },
    )?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    if declared.changed_files != 1 {
        return Err(format!(
            "declared hand-written file must be counted, got {} changed file(s)",
            declared.changed_files
        ));
    }
    Ok(())
}

/// #10461: a changed file that sorts past the workspace cap is still read and
/// classified; the cap refuses only unchanged context, and says so.
#[test]
fn analyze_diff_keeps_a_late_sorting_changed_file_past_the_cap() -> Result<(), String> {
    let root = unique_test_root("diff-walk-cap-keeps-changed");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(
        &root.join("a.py"),
        "from zz_changed import price\n\n\ndef a():\n    return price(1)\n",
    )?;
    write_repo_file(&root.join("b.py"), "def b():\n    return 2\n")?;
    write_repo_file(
        &root.join("zz_changed.py"),
        "def price(amount):\n    return amount + 1\n",
    )?;
    let options = repo_options(&root);
    let limits = PythonDiffWalkLimits {
        max_workspace_files: 1,
        ..generous_walk_limits()
    };
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("zz_changed.py"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    return amount + 1".to_string(),
        }],
        removed_lines: Vec::new(),
    }];
    let result = PythonAdapter::analyze_diff_with_limits(&options, &changed_files, limits)?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    assert!(
        result
            .findings
            .iter()
            .any(|finding| finding.probe.location.file == Path::new("zz_changed.py")),
        "the changed file past the cap must still be classified, got {:?}",
        result.findings
    );
    let [limitation] = result.limitations.as_slice() else {
        return Err(format!(
            "exactly the count-cap disclosure is expected, got {:?}",
            result.limitations
        ));
    };
    assert_eq!(limitation.kind, AnalysisLimitationKind::DiffScopeOversized);
    assert_eq!(
        limitation.affected_items,
        Some(1),
        "the changed file takes the only slot, so `a.py`, which calls `price`, is refused; \
         `b.py` names nothing the diff changes and is not counted"
    );
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("changed .py files are kept past this cap"),
        "disclosure must say changed files were kept: {detail}"
    );
    Ok(())
}

/// #10785: past the cap, the files that name the changed owner and the helper
/// module their test imports are admitted first. When every refused file
/// names nothing the diff changes, the run is complete and its findings equal
/// the uncapped run's, related tests and helper-backed oracle included.
#[test]
fn analyze_diff_over_cap_matches_uncapped_when_no_refused_file_can_reach() -> Result<(), String> {
    let root = unique_test_root("diff-walk-cap-reach-differential");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(
        &root.join("pricing.py"),
        "def discount(amount):\n    if amount > 100:\n        return amount - 10\n    return amount\n",
    )?;
    write_repo_file(
        &root.join("tests/test_pricing.py"),
        "from pricing import discount\nfrom tests.helpers import assert_price\n\n\ndef test_discount_applies():\n    assert discount(150) == 140\n\n\ndef test_no_discount_at_boundary():\n    assert_price(discount(100), 100)\n",
    )?;
    write_repo_file(
        &root.join("tests/helpers.py"),
        "def assert_price(actual, expected):\n    assert actual == expected\n",
    )?;
    // Unrelated modules that sort ahead of `tests/`: the earliest-path cap
    // used to keep these and refuse the test.
    for index in 0..30 {
        write_repo_file(
            &root.join(format!("filler/m{index:02}.py")),
            &format!("def f{index}(value):\n    return value + {index}\n"),
        )?;
    }
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("pricing.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "    if amount > 100:".to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            text: "    if amount >= 100:".to_string(),
            new_side_line: 2,
        }],
    }];
    let options = repo_options(&root);
    let capped = PythonAdapter::analyze_diff_with_limits(
        &options,
        &changed_files,
        PythonDiffWalkLimits {
            max_workspace_files: 3,
            ..generous_walk_limits()
        },
    )?;
    let uncapped =
        PythonAdapter::analyze_diff_with_limits(&options, &changed_files, generous_walk_limits())?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    assert!(
        uncapped.limitations.is_empty(),
        "the uncapped reference must be complete: {:?}",
        uncapped.limitations
    );
    let related: Vec<usize> = uncapped
        .findings
        .iter()
        .map(|finding| finding.related_tests.len())
        .collect();
    assert!(
        related.contains(&2),
        "fixture must relate both tests in the uncapped run, got {related:?}"
    );
    assert!(
        capped.limitations.is_empty(),
        "only files that name nothing the diff changes were refused, so the run is complete: {:?}",
        capped
            .limitations
            .iter()
            .map(|limitation| limitation.bounded_detail.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(capped.findings, uncapped.findings);
    Ok(())
}

/// #10785: a test that reaches the changed owner only through a `conftest.py`
/// fixture names neither the owner nor its module, yet the adapter relates it
/// (`fixture_owner_call`). The reach scan follows the fixture, so the capped
/// run keeps the test and matches the uncapped run.
#[test]
fn analyze_diff_over_cap_keeps_a_test_reaching_the_owner_through_a_fixture() -> Result<(), String> {
    let root = unique_test_root("diff-walk-cap-reach-fixture");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(
        &root.join("orders.py"),
        "def make_order(count):\n    if count > 2:\n        return count * 3\n    return count\n",
    )?;
    write_repo_file(
        &root.join("tests/conftest.py"),
        "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture\ndef order():\n    return make_order(3)\n",
    )?;
    write_repo_file(
        &root.join("tests/test_totals.py"),
        "def test_total(order):\n    assert order == 9\n",
    )?;
    for index in 0..10 {
        write_repo_file(
            &root.join(format!("filler/m{index:02}.py")),
            &format!("def f{index}(value):\n    return value + {index}\n"),
        )?;
    }
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("orders.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "    if count > 2:".to_string(),
            new_side_line: 2,
        }],
        removed_lines: Vec::new(),
    }];
    let options = repo_options(&root);
    let capped = PythonAdapter::analyze_diff_with_limits(
        &options,
        &changed_files,
        PythonDiffWalkLimits {
            max_workspace_files: 3,
            ..generous_walk_limits()
        },
    )?;
    let uncapped =
        PythonAdapter::analyze_diff_with_limits(&options, &changed_files, generous_walk_limits())?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    let related: Vec<usize> = uncapped
        .findings
        .iter()
        .map(|finding| finding.related_tests.len())
        .collect();
    assert!(
        related.iter().any(|count| *count > 0),
        "fixture must relate the test in the uncapped run, got {related:?}"
    );
    assert!(
        capped.limitations.is_empty(),
        "only unrelated files were refused: {:?}",
        capped.limitations
    );
    assert_eq!(capped.findings, uncapped.findings);
    Ok(())
}

/// #10785: the fixture relation the analysis supports holds when the
/// conftest spells the decorator or the owner through an import alias, so
/// reach admission must keep the test that only takes the fixture.
fn assert_capped_fixture_test_matches_uncapped(label: &str, conftest: &str) -> Result<(), String> {
    let root = unique_test_root(label);
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(
        &root.join("orders.py"),
        "def make_order(count):\n    if count > 2:\n        return count * 3\n    return count\n",
    )?;
    write_repo_file(&root.join("tests/conftest.py"), conftest)?;
    write_repo_file(
        &root.join("tests/test_totals.py"),
        "def test_total(order):\n    assert order == 9\n",
    )?;
    for index in 0..10 {
        write_repo_file(
            &root.join(format!("filler/m{index:02}.py")),
            &format!("def f{index}(value):\n    return value + {index}\n"),
        )?;
    }
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("orders.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "    if count > 2:".to_string(),
            new_side_line: 2,
        }],
        removed_lines: Vec::new(),
    }];
    let options = repo_options(&root);
    let capped = PythonAdapter::analyze_diff_with_limits(
        &options,
        &changed_files,
        PythonDiffWalkLimits {
            max_workspace_files: 3,
            ..generous_walk_limits()
        },
    )?;
    let uncapped =
        PythonAdapter::analyze_diff_with_limits(&options, &changed_files, generous_walk_limits())?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    let related: Vec<usize> = uncapped
        .findings
        .iter()
        .map(|finding| finding.related_tests.len())
        .collect();
    assert!(
        related.iter().any(|count| *count > 0),
        "{label}: the fixture must relate the test in the uncapped run, got {related:?}"
    );
    assert!(
        capped.limitations.is_empty(),
        "{label}: only unrelated files were refused: {:?}",
        capped.limitations
    );
    assert_eq!(capped.findings, uncapped.findings, "{label}");
    // Equal findings could still both miss the route under test; the capped
    // run must relate the fixture-only test itself.
    assert!(
        capped
            .findings
            .iter()
            .flat_map(|finding| &finding.related_tests)
            .any(|test| test.name.ends_with("test_total")
                && test.file.ends_with("tests/test_totals.py")),
        "{label}: the capped run must relate test_total"
    );
    Ok(())
}

#[test]
fn analyze_diff_over_cap_keeps_a_test_through_an_aliased_fixture_decorator() -> Result<(), String> {
    assert_capped_fixture_test_matches_uncapped(
        "diff-walk-cap-reach-fixture-decorator-alias",
        "from pytest import fixture as fx\n\nfrom orders import make_order\n\n\n@fx\ndef order():\n    return make_order(3)\n",
    )
}

#[test]
fn analyze_diff_over_cap_keeps_a_test_through_a_fixture_calling_an_import_alias()
-> Result<(), String> {
    assert_capped_fixture_test_matches_uncapped(
        "diff-walk-cap-reach-fixture-import-alias",
        "import pytest\n\nfrom orders import make_order as build\n\n\n@pytest.fixture\ndef order():\n    return build(3)\n",
    )
}

/// #10785: Python accepts any whitespace, parentheses and `;` in an import,
/// so the alias routes above must hold for every spelling, not only a
/// single space.
#[test]
fn analyze_diff_over_cap_keeps_fixture_alias_tests_for_every_import_spelling() -> Result<(), String>
{
    for (label, conftest) in [
        (
            "diff-walk-cap-reach-fixture-decorator-alias-tab",
            "from pytest\timport fixture as fx\n\nfrom orders import make_order\n\n\n@fx\ndef order():\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-decorator-alias-parens",
            "from pytest import(fixture as fx)\n\nfrom orders import make_order\n\n\n@fx\ndef order():\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-decorator-alias-comment",
            "from pytest import (\n    # decorator\n    fixture as fx,\n)\n\nfrom orders import make_order\n\n\n@fx\ndef order():\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-import-alias-comment",
            "import pytest\n\nfrom orders import (  # owners (see #1)\n    make_order as build,  # alias\n)\n\n\n@pytest.fixture\ndef order():\n    return build(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-decorator-alias-after-pass",
            "pass; from pytest import fixture as fx\n\nfrom orders import make_order\n\n\n@fx\ndef order():\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-decorator-alias-after-hash-string",
            "import os; '#'; from pytest import fixture as fx\n\nfrom orders import make_order\n\n\n@fx\ndef order():\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-decorator-alias-crlf-continuation",
            "from pytest import \\\r\n    fixture as fx\r\n\r\nfrom orders import make_order\r\n\r\n\r\n@fx\r\ndef order():\r\n    return make_order(3)\r\n",
        ),
        (
            "diff-walk-cap-reach-fixture-import-alias-crlf-continuation",
            "import pytest\r\n\r\nfrom orders import \\\r\n    make_order as build\r\n\r\n\r\n@pytest.fixture\r\ndef order():\r\n    return build(3)\r\n",
        ),
        (
            "diff-walk-cap-reach-fixture-import-alias-tab",
            "import pytest\n\nfrom orders\timport make_order\tas\tbuild\n\n\n@pytest.fixture\ndef order():\n    return build(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-import-alias-semicolon",
            "import pytest; from orders import make_order as build\n\n\n@pytest.fixture\ndef order():\n    return build(3)\n",
        ),
    ] {
        assert_capped_fixture_test_matches_uncapped(label, conftest)?;
    }
    Ok(())
}

/// #10785: a fixture's body ends at its logical header and body, not at the
/// first column-0 physical line, so a header split over lines (Black's
/// `def order(\n):`), an `async def`, a header comment or string holding a
/// bracket, a bracketed decorator, or a column-0 docstring line must not
/// drop the fixture's owner call before the cap.
#[test]
fn analyze_diff_over_cap_keeps_fixture_tests_for_every_header_shape() -> Result<(), String> {
    for (label, conftest) in [
        (
            "diff-walk-cap-reach-fixture-header-multiline",
            "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture\ndef order(\n):\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-header-async",
            "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture\nasync def order(\nrequest,\n):\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-header-comment",
            "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture\ndef order(  # )\nrequest,  # )\n):\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-header-string",
            "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture\ndef order(label=\")\",\nrequest=None):\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-header-decorator-arguments",
            "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture(\nscope=\"module\",\n)\ndef order(\n):\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-body-column-zero-docstring",
            "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture\ndef order():\n    \"\"\"Build an order.\n\nColumn zero.\n    \"\"\"\n    return make_order(3)\n",
        ),
        (
            "diff-walk-cap-reach-fixture-header-backslash",
            "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture\ndef order() \\\n:\n    return make_order(3)\n",
        ),
    ] {
        assert_capped_fixture_test_matches_uncapped(label, conftest)?;
    }
    Ok(())
}

/// #10785: routes by which a test relates to a changed owner without naming
/// it in its own body (a star import, a module alias, a conftest fixture in a
/// parent directory, a fixture taken by a test-class method, a fixture over a
/// module attribute, a fixture defined in the test module itself). Under a
/// cap that only fits the changed file and the files on the route, each run
/// must stay complete and match the uncapped findings.
#[test]
fn analyze_diff_over_cap_keeps_every_supported_relation_route() -> Result<(), String> {
    let fixture = "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture\ndef order():\n    return make_order(3)\n";
    // (label, files beside orders.py, cap)
    type Route<'a> = (&'a str, &'a [(&'a str, &'a str)], usize);
    let routes: &[Route] = &[
        (
            "star-import",
            &[
                ("helpers.py", "from orders import *\n"),
                (
                    "tests/test_a.py",
                    "from helpers import *\n\n\ndef test_a():\n    assert make_order(3) == 9\n",
                ),
            ],
            3,
        ),
        (
            "module-alias",
            &[(
                "tests/test_a.py",
                "import orders as o\n\n\ndef test_a():\n    assert o.make_order(3) == 9\n",
            )],
            2,
        ),
        (
            "parent-conftest",
            &[
                ("conftest.py", fixture),
                (
                    "tests/unit/deep/test_a.py",
                    "def test_a(order):\n    assert order == 9\n",
                ),
            ],
            3,
        ),
        (
            "test-class-fixture",
            &[
                ("tests/conftest.py", fixture),
                (
                    "tests/test_a.py",
                    "class TestA:\n    def test_a(self, order):\n        assert order == 9\n",
                ),
            ],
            3,
        ),
        (
            "module-attribute-fixture",
            &[
                (
                    "tests/conftest.py",
                    "import pytest\nimport orders\n\n\n@pytest.fixture\ndef order():\n    yield orders.make_order(3)\n",
                ),
                (
                    "tests/test_a.py",
                    "def test_a(order):\n    assert order == 9\n",
                ),
            ],
            3,
        ),
        (
            "fixture-in-test-module",
            &[(
                "tests/test_a.py",
                "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture\ndef order():\n    return make_order(3)\n\n\ndef test_a(order):\n    assert order == 9\n",
            )],
            2,
        ),
    ];
    for (label, files, cap) in routes {
        let root = unique_test_root(&format!("diff-walk-cap-route-{label}"));
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        write_repo_file(
            &root.join("orders.py"),
            "def make_order(count):\n    if count > 2:\n        return count * 3\n    return count\n",
        )?;
        for (path, text) in *files {
            write_repo_file(&root.join(path), text)?;
        }
        for index in 0..10 {
            write_repo_file(
                &root.join(format!("filler/m{index:02}.py")),
                &format!("def f{index}(value):\n    return value + {index}\n"),
            )?;
        }
        let changed_files = vec![ChangedFile {
            path: PathBuf::from("orders.py"),
            added_lines: vec![ChangedLine {
                line: 2,
                text: "    if count > 2:".to_string(),
                new_side_line: 2,
            }],
            removed_lines: Vec::new(),
        }];
        let options = repo_options(&root);
        let capped = PythonAdapter::analyze_diff_with_limits(
            &options,
            &changed_files,
            PythonDiffWalkLimits {
                max_workspace_files: *cap,
                ..generous_walk_limits()
            },
        )?;
        let uncapped = PythonAdapter::analyze_diff_with_limits(
            &options,
            &changed_files,
            generous_walk_limits(),
        )?;
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        assert!(
            uncapped
                .findings
                .iter()
                .any(|finding| !finding.related_tests.is_empty()),
            "{label}: the route must relate the test in the uncapped run"
        );
        assert!(
            capped.limitations.is_empty(),
            "{label}: only unrelated files were refused: {:?}",
            capped.limitations
        );
        assert_eq!(capped.findings, uncapped.findings, "{label}");
        assert!(
            capped
                .findings
                .iter()
                .flat_map(|finding| &finding.related_tests)
                .any(|test| test.name.ends_with("test_a") && test.file.ends_with("test_a.py")),
            "{label}: the capped run must relate test_a through this route"
        );
    }
    Ok(())
}

/// #10785 negative control: the same workspace with a cap too small for the
/// reaching set (the changed file plus one slot) refuses the helper module
/// the test imports, so the run stays partial and names one refused file.
#[test]
fn analyze_diff_over_cap_stays_partial_when_a_reaching_file_is_refused() -> Result<(), String> {
    let root = unique_test_root("diff-walk-cap-reach-refused");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(
        &root.join("pricing.py"),
        "def discount(amount):\n    if amount > 100:\n        return amount - 10\n    return amount\n",
    )?;
    write_repo_file(
        &root.join("tests/test_pricing.py"),
        "from pricing import discount\nfrom tests.helpers import assert_price\n\n\ndef test_no_discount_at_boundary():\n    assert_price(discount(100), 100)\n",
    )?;
    write_repo_file(
        &root.join("tests/helpers.py"),
        "def assert_price(actual, expected):\n    assert actual == expected\n",
    )?;
    write_repo_file(
        &root.join("filler/m.py"),
        "def f(value):\n    return value\n",
    )?;
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("pricing.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "    if amount > 100:".to_string(),
            new_side_line: 2,
        }],
        removed_lines: Vec::new(),
    }];
    let result = PythonAdapter::analyze_diff_with_limits(
        &repo_options(&root),
        &changed_files,
        PythonDiffWalkLimits {
            max_workspace_files: 2,
            ..generous_walk_limits()
        },
    )?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    let [limitation] = result.limitations.as_slice() else {
        return Err(format!(
            "exactly the count-cap disclosure is expected, got {:?}",
            result.limitations
        ));
    };
    assert_eq!(limitation.kind, AnalysisLimitationKind::DiffScopeOversized);
    assert_eq!(limitation.affected_items, Some(1));
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("1 of the 2 discovered .py file(s) that may reach the diff")
            && detail.contains("1 that name nothing it changes were skipped"),
        "detail must split reaching and unrelated refusals: {detail}"
    );
    Ok(())
}

/// Control for #6824: a nesting-budget refusal keeps its single typed
/// `language_scope_unsupported` promotion and must not gain a second
/// `producer_failure` row from the same failed parse.
#[test]
fn budget_refusal_does_not_duplicate_a_producer_failure() -> Result<(), String> {
    let root = unique_test_root("diff-budget-no-duplicate");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let mut deep = String::from("value = ");
    deep.push_str(&"(".repeat(20_000));
    deep.push('1');
    deep.push_str(&")".repeat(20_000));
    deep.push('\n');
    write_repo_file(&root.join("deep.py"), &deep)?;
    let options = repo_options(&root);
    let result = PythonAdapter::analyze_diff_with_limits(&options, &[], generous_walk_limits())?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    let [limitation] = result.limitations.as_slice() else {
        return Err(format!(
            "exactly one budget limitation expected, got {}: {:?}",
            result.limitations.len(),
            result.limitations
        ));
    };
    assert_eq!(
        limitation.kind,
        AnalysisLimitationKind::LanguageScopeUnsupported
    );
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("parse_budget"),
        "budget refusal must keep its own shape: {detail}"
    );
    Ok(())
}

/// #5022: when the read caps refuse more files than the disclosure sample
/// cap, the limitation count stays bounded (a stable-sorted sample plus one
/// summary entry) while the summary preserves the true refused count —
/// not one limitation per refused file.
#[test]
fn analyze_diff_bounds_read_limit_disclosure_and_preserves_refused_total() -> Result<(), String> {
    let root = unique_test_root("diff-bounded-read-sample");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let sample_cap = crate::analysis::language::read_limit_disclosure::MAX_READ_LIMIT_SAMPLE_PATHS;
    let total = sample_cap + 4;
    for index in 0..total {
        write_repo_file(
            &root.join(format!("pkg_{index:02}.py")),
            &format!("VALUE = {}\n", "1".repeat(200)),
        )?;
    }
    let options = repo_options(&root);
    let limits = PythonDiffWalkLimits {
        max_file_read_bytes: 100,
        ..generous_walk_limits()
    };
    let result = PythonAdapter::analyze_diff_with_limits(&options, &[], limits)?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let sample = result
        .limitations
        .iter()
        .filter(|limitation| {
            limitation.path.is_some()
                && matches!(
                    &limitation.recovery.kind,
                    AnalysisRecoveryKind::IncreaseConfiguredLimit
                )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        sample.len(),
        sample_cap,
        "per-file disclosure is bounded to the sample, got {:?}",
        result
            .limitations
            .iter()
            .map(|limitation| limitation.bounded_detail.clone())
            .collect::<Vec<_>>()
    );
    assert!(
        sample.windows(2).all(|pair| pair[0].path <= pair[1].path),
        "sample paths must be sorted so repeated runs are byte-stable"
    );
    assert!(
        sample.iter().all(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("file_read_capped"))
        }),
        "sample entries keep the distinguishable refusal reason"
    );
    let summary = result
        .limitations
        .iter()
        .find(|limitation| {
            limitation.path.is_none()
                && limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.starts_with("python_read_limit_sampled:"))
        })
        .ok_or_else(|| {
            format!(
                "expected one folded summary limitation, got {:?}",
                result
                    .limitations
                    .iter()
                    .map(|limitation| limitation.bounded_detail.clone())
                    .collect::<Vec<_>>()
            )
        })?;
    let refused_total =
        u64::try_from(total).map_err(|err| format!("refused count overflows u64: {err}"))?;
    assert_eq!(
        summary.affected_items,
        Some(refused_total),
        "summary must carry the true refused count"
    );
    let detail = summary.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("not materialized in output"),
        "summary must state why the full per-file list is absent: {detail}"
    );
    assert!(
        summary
            .recovery
            .detail
            .contains("RIPR_PYTHON_MAX_FILE_READ_BYTES"),
        "the recovery must name the env knob, got {}",
        summary.recovery.detail
    );
    Ok(())
}

#[test]
fn analyze_diff_discloses_unreadable_changed_file() -> Result<(), String> {
    let root = unique_test_root("diff-unreadable-changed");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(&root.join("good.py"), "def good():\n    return 1\n")?;
    std::fs::write(root.join("bad.py"), [0xff, 0xfe, 0xfd, 0xfc])
        .map_err(|err| format!("write invalid UTF-8 file: {err}"))?;
    let options = repo_options(&root);
    let changed_files = vec![changed("bad.py")];
    let result =
        PythonAdapter::analyze_diff_with_limits(&options, &changed_files, generous_walk_limits())?;
    assert_eq!(
        result.limitations.len(),
        1,
        "exactly the read-failure disclosure is expected, got {:?}",
        result
            .limitations
            .iter()
            .map(|limitation| limitation.bounded_detail.clone())
            .collect::<Vec<_>>()
    );
    let limitation = &result.limitations[0];
    assert_eq!(
        limitation.kind,
        AnalysisLimitationKind::LanguageScopeUnsupported
    );
    assert_eq!(limitation.path.as_deref(), Some("bad.py"));
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("read failed:"),
        "read-failure reason missing from detail: {detail}"
    );
    // The unreadable file also counts as a skipped file (the #4099 model).
    assert_eq!(result.skipped_files, 1);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn analyze_diff_names_declared_encoding_on_changed_source_and_unchanged_test() -> Result<(), String>
{
    let root = unique_test_root("diff-source-encoding");
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let app = "def price(n):\n    return n * 3\n";
    let test = "from app import price\n\ndef test_price():\n    assert price(2) == 4\n";
    for (file, source, line) in [("test_app.py", test, 2), ("app.py", app, 4)] {
        let mut change = changed("app.py");
        change.added_lines.push(ChangedLine {
            line,
            new_side_line: line,
            text: "    return n * 3".into(),
        });
        change.removed_lines.push(ChangedLine {
            line,
            new_side_line: line,
            text: "    return n * 2".into(),
        });
        write_repo_file(&root.join("app.py"), app)?;
        write_repo_file(&root.join("test_app.py"), test)?;
        let mut encoded = b"# -*- coding: latin-1 -*-\n# caf\xe9\n".to_vec();
        encoded.extend_from_slice(source.as_bytes());
        std::fs::write(root.join(file), encoded).map_err(|err| err.to_string())?;
        let result = PythonAdapter::analyze_diff_with_limits(
            &repo_options(&root),
            std::slice::from_ref(&change),
            generous_walk_limits(),
        )?;
        let limitation = result
            .limitations
            .iter()
            .find(|row| row.path.as_deref() == Some(file))
            .ok_or_else(|| {
                format!(
                    "missing encoding limitation on {file}: {:?}",
                    result.limitations
                )
            })?;
        assert_eq!(
            limitation.kind,
            AnalysisLimitationKind::LanguageScopeUnsupported
        );
        assert_eq!(limitation.affected_items, Some(1));
        assert!(
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("declares encoding 'latin-1'"))
        );
        assert!(
            limitation
                .recovery
                .detail
                .contains("re-encode them as UTF-8")
        );
        assert!(!limitation.recovery.detail.contains("permissions"));
        assert_eq!(result.skipped_files, 1);
    }
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
    Ok(())
}

#[test]
fn analyze_diff_small_workspace_is_unaffected_by_default_bounds() -> Result<(), String> {
    let root = unique_test_root("diff-small-workspace");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(&root.join("app.py"), "def run():\n    return 2\n")?;
    write_repo_file(
        &root.join("test_app.py"),
        "from app import run\n\n\ndef test_run():\n    assert run() == 1\n",
    )?;
    let options = repo_options(&root);
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("app.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "    return 2".to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            text: "    return 1".to_string(),
            new_side_line: 2,
        }],
    }];
    let result =
        PythonAdapter::analyze_diff_with_limits(&options, &changed_files, generous_walk_limits())?;
    assert!(
        result.limitations.is_empty(),
        "small workspace must produce no walk limitations: {:?}",
        result
            .limitations
            .iter()
            .map(|limitation| limitation.bounded_detail.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(result.skipped_files, 0);
    assert_eq!(result.changed_files, 1);
    assert_eq!(
        result.findings.len(),
        1,
        "the changed return line must still classify against the bounded walk"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// Shared helpers for the repo-mode adapter tests (#3554 PR C): a tiny
/// isolated workspace, explicit working-set limits (#2109), and a digest
/// for the byte-determinism proof.
fn unique_repo_test_root(label: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let count = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "ripr-py-repo-adapter-{label}-{}-{count}",
        std::process::id()
    ))
}

fn write_repo_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
    }
    std::fs::write(path, contents).map_err(|err| format!("write {}: {err}", path.display()))
}

fn repo_options(root: &Path) -> AnalysisOptions {
    AnalysisOptions {
        root: root.to_path_buf(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Deep,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    }
}

fn repo_working_set_limit(limit: usize) -> repo::RepoWorkingSetLimit {
    repo::RepoWorkingSetLimit {
        limit,
        source: repo::RepoWorkingSetCapSource::Default,
    }
}

#[test]
fn bare_bool_credit_requires_a_proven_bool_target_in_both_modes() -> Result<(), String> {
    let test = "from rules import is_adult\n\ndef test_boundary():\n    assert is_adult(18)\n    assert not is_adult(17)\n";
    let rebound = "from rules import is_adult\n\nis_adult = lambda age: age >= 18\n\ndef test_boundary():\n    assert is_adult(18)\n    assert not is_adult(17)\n";
    for (label, expression, test_source, kind, strength) in [
        (
            "bool",
            "age >= 18",
            test,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        ),
        (
            "truthy",
            "age if age >= 18 else 0",
            test,
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
        ),
        (
            "rebound",
            "age >= 18",
            rebound,
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
        ),
    ] {
        let root = unique_repo_test_root(label);
        let line = format!("    return {expression}");
        write_repo_file(
            &root.join("rules.py"),
            &format!("def is_adult(age):\n{line}\n"),
        )?;
        write_repo_file(&root.join("tests/test_rules.py"), test_source)?;
        let changed = ChangedFile {
            path: PathBuf::from("rules.py"),
            added_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: line,
            }],
            removed_lines: Vec::new(),
        };
        let options = repo_options(&root);
        let policy = OraclePolicy::default();
        let diff = PythonAdapter.analyze_diff(&options, &policy, &[changed])?;
        let repo = PythonAdapter.analyze_repo(&options, &policy)?;
        assert_eq!(diff.changed_files, 1);
        assert_eq!(repo.production_files, 1);
        assert!(repo.partial_reason.is_none());
        let mut runs = vec![
            ("diff", diff.findings, &kind, &strength),
            ("repo", repo.findings, &kind, &strength),
        ];
        if kind == OracleKind::ExactValue {
            write_repo_file(&root.join("unreadable.py"), "def broken(:\n")?;
            let partial = PythonAdapter.analyze_repo(&options, &policy)?;
            assert!(
                partial
                    .partial_reason
                    .as_deref()
                    .is_some_and(|reason| reason.contains("failed to read or parse"))
            );
            runs.push((
                "partial repo",
                partial.findings,
                &OracleKind::SmokeOnly,
                &OracleStrength::Smoke,
            ));
        }
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
        for (mode, findings, expected_kind, expected_strength) in runs {
            let finding = findings
                .iter()
                .find(|finding| {
                    finding.probe.location.file == Path::new("rules.py")
                        && finding.probe.location.line == 2
                })
                .ok_or_else(|| format!("{label}/{mode}: missing rules.py:2"))?;
            let [related] = finding.related_tests.as_slice() else {
                return Err(format!(
                    "{label}/{mode}: expected one related test: {finding:?}"
                ));
            };
            assert_eq!(related.file, Path::new("tests/test_rules.py"));
            assert_eq!(related.name, "test_boundary");
            assert_eq!(
                (&related.oracle_kind, &related.oracle_strength),
                (expected_kind, expected_strength),
                "{label}/{mode}"
            );
            let expected_class = if *expected_strength == OracleStrength::Strong {
                ExposureClass::Exposed
            } else {
                ExposureClass::WeaklyExposed
            };
            assert_eq!(finding.class, expected_class, "{label}/{mode}");
        }
    }
    Ok(())
}

#[test]
fn library_equality_uses_the_same_evidence_in_diff_and_repo() -> Result<(), String> {
    for (label, imports, call, exact) in [
        (
            "numpy",
            "import numpy as np",
            "np.testing.assert_array_equal(parse(1), [2])",
            true,
        ),
        (
            "assertpy",
            "from assertpy import assert_that",
            "assert_that(parse(1)).is_equal_to([2])",
            true,
        ),
        (
            "lookalike",
            "from helpers import assert_that",
            "assert_that(parse(1)).is_equal_to([2])",
            false,
        ),
        (
            "rebound",
            "import numpy as np\nfrom helpers import mock_numpy as np",
            "np.testing.assert_array_equal(parse(1), [2])",
            false,
        ),
        (
            "numpy-derived",
            "import numpy as np",
            "np.testing.assert_array_equal(parse(1), parse(1))",
            false,
        ),
        (
            "assertpy-derived",
            "from assertpy import assert_that",
            "assert_that(parse(1)).is_equal_to(parse(1))",
            false,
        ),
    ] {
        let root = unique_repo_test_root(label);
        let line = "    return [value + 1]";
        write_repo_file(
            &root.join("arrays.py"),
            &format!("def parse(value):\n{line}\n"),
        )?;
        write_repo_file(
            &root.join("tests/test_arrays.py"),
            &format!("{imports}\nfrom arrays import parse\n\ndef test_parse():\n    {call}\n"),
        )?;
        let change = ChangedFile {
            path: PathBuf::from("arrays.py"),
            added_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: line.to_owned(),
            }],
            removed_lines: Vec::new(),
        };
        let options = repo_options(&root);
        let policy = OraclePolicy::default();
        let diff = PythonAdapter.analyze_diff(&options, &policy, &[change])?;
        let repo = PythonAdapter.analyze_repo(&options, &policy)?;
        assert!(repo.partial_reason.is_none(), "{label}");
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
        let mut observations = Vec::new();
        for (mode, findings) in [("diff", diff.findings), ("repo", repo.findings)] {
            let finding = findings
                .into_iter()
                .find(|f| {
                    f.probe.location.file == Path::new("arrays.py") && f.probe.location.line == 2
                })
                .ok_or_else(|| format!("{label}/{mode}: missing arrays.py:2"))?;
            let [test] = finding.related_tests.as_slice() else {
                return Err(format!("{label}/{mode}: expected one related test"));
            };
            assert_eq!(test.name, "test_parse");
            assert_eq!(test.file, Path::new("tests/test_arrays.py"));
            assert_eq!(
                test.oracle_strength == OracleStrength::Strong,
                exact,
                "{label}/{mode}"
            );
            assert_eq!(
                finding.class == ExposureClass::Exposed,
                exact,
                "{label}/{mode}"
            );
            observations.push((
                test.oracle_kind.clone(),
                test.oracle_strength.clone(),
                finding.class,
            ));
        }
        assert_eq!(observations[0], observations[1], "{label}");
    }
    Ok(())
}

#[test]
fn library_helper_requires_the_workspace_import_to_reach_the_external_library() -> Result<(), String>
{
    let root = unique_repo_test_root("library-helper-import-location");
    let source = "import numpy as np\nfrom arrays import parse\n\ndef test_parse():\n    np.testing.assert_array_equal(parse(1), [2])\n";
    let file = Path::new("tests/test_arrays.py");
    write_repo_file(&root.join(file), source)?;
    let line = "    return [value + 1]";
    write_repo_file(
        &root.join("arrays.py"),
        &format!("def parse(value):\n{line}\n"),
    )?;
    let change = ChangedFile {
        path: PathBuf::from("arrays.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            new_side_line: 2,
            text: line.to_owned(),
        }],
        removed_lines: Vec::new(),
    };
    let options = repo_options(&root);
    let policy = OraclePolicy::default();
    let stored = serde_json::to_vec(&source_facts::extract_workspace_source_facts(file, source))
        .map_err(|err| err.to_string())?;
    let observe = |exact: bool| -> Result<(), String> {
        // Reuse the same serialized per-file proof while changing only the workspace.
        let mut facts: source_facts::PythonSourceFacts =
            serde_json::from_slice(&stored).map_err(|err| err.to_string())?;
        assert_eq!(
            facts.tests[0].assertions[0]
                .known_equality_helper
                .as_ref()
                .and_then(|h| h.established),
            Some(true)
        );
        known_equality_helpers::credit_known_equality_helpers(
            &mut facts.tests,
            |_| Some(source),
            known_equality_helpers::workspace_libraries(&root),
        );
        assert_eq!(
            facts.tests[0].assertions[0].oracle_strength == OracleStrength::Strong,
            exact
        );
        let diff = PythonAdapter.analyze_diff(&options, &policy, std::slice::from_ref(&change))?;
        let repo = PythonAdapter.analyze_repo(&options, &policy)?;
        for (mode, findings) in [("diff", diff.findings), ("repo", repo.findings)] {
            let finding = findings
                .iter()
                .find(|f| {
                    f.probe.location.file == Path::new("arrays.py") && f.probe.location.line == 2
                })
                .ok_or_else(|| format!("{mode}: missing return"))?;
            let test = finding
                .related_tests
                .iter()
                .find(|t| t.file == file && t.name == "test_parse")
                .ok_or_else(|| format!("{mode}: missing helper test"))?;
            assert_eq!(
                test.oracle_strength == OracleStrength::Strong,
                exact,
                "{mode}"
            );
        }
        Ok(())
    };
    write_repo_file(&root.join("extras/example/numpy.py"), "testing = None\n")?;
    observe(true)?;
    write_repo_file(&root.join("tests/numpy.py"), "testing = None\n")?;
    observe(false)?;
    // Once tests is a regular package, pytest prepends its parent instead.
    write_repo_file(&root.join("tests/__init__.py"), "")?;
    observe(true)?;
    write_repo_file(&root.join("vendor/numpy/__init__.py"), "testing = None\n")?;
    write_repo_file(
        &root.join("pyproject.toml"),
        "[tool.pytest.ini_options]\npythonpath = [\"vendor\"]\n",
    )?;
    observe(false)?;
    std::fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    Ok(())
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The empty scaffold is gone (#3554 PR C): repo mode over a supported flat
/// layout returns non-zero native Python evidence through the public
/// adapter surface — diff-mode finding shapes, native Python identity, and
/// input-authority counts.
#[test]
fn analyze_repo_returns_bounded_native_evidence() -> Result<(), String> {
    let root = unique_repo_test_root("native-evidence");
    write_repo_file(&root.join("app.py"), "def run():\n    return 1\n")?;
    write_repo_file(
        &root.join("test_app.py"),
        "from app import run\n\n\ndef test_run():\n    assert run() == 1\n",
    )?;
    let adapter = PythonAdapter;
    let result = adapter.analyze_repo(&repo_options(&root), &OraclePolicy::default())?;

    assert!(
        !result.findings.is_empty(),
        "repo mode must return non-zero evidence for a supported workspace"
    );
    assert_eq!(result.production_files, 1);
    assert_eq!(result.skipped_files, 0);
    assert!(
        result.harness_projections.is_empty(),
        "no harness registrations exist in repo mode"
    );
    assert_eq!(
        result.partial_reason, None,
        "a fully analyzed working set is not a partial run"
    );
    for finding in &result.findings {
        assert_eq!(
            finding.language,
            Some(crate::domain::LanguageId::Python),
            "native Python identity is retained"
        );
        assert_eq!(
            finding.language_status,
            Some(crate::domain::LanguageStatus::Preview),
            "repo-mode Python findings stay preview-tier"
        );
        let gap = finding
            .canonical_gap
            .as_ref()
            .ok_or("canonical gap expected for an unlimited behavior item")?;
        assert!(
            gap.id.starts_with("gap:python:app.py:"),
            "canonical gap keeps native Python identity: {}",
            gap.id
        );
        assert_eq!(gap.language, "python");
        assert_eq!(
            finding.probe.location.file,
            PathBuf::from("app.py"),
            "finding locations name the analyzed workspace-relative file"
        );
    }
    // The discriminated owner carries the exact-value oracle evidence.
    let run = result
        .findings
        .iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::run"))
        })
        .ok_or("expected a finding for the `run` owner")?;
    assert!(
        matches!(run.class, crate::domain::ExposureClass::Exposed),
        "a strong exact-value oracle that observes the changed owner is the exposed shape, got {:?}",
        run.class
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// Repeated `analyze_repo` runs over identical input produce identical
/// findings (byte- and digest-identical), and the result counts reflect the
/// selected working set (#3554 PR C determinism/currentness proof). There
/// is no cache in the Python producer, so determinism holds by
/// construction; the digest pins it against accidental nondeterminism.
#[test]
fn analyze_repo_is_deterministic_and_candidate_current() -> Result<(), String> {
    let root = unique_repo_test_root("determinism");
    write_repo_file(&root.join("app.py"), "def run():\n    return 1\n")?;
    write_repo_file(
        &root.join("test_app.py"),
        "from app import run\n\n\ndef test_run():\n    assert run() == 1\n",
    )?;
    // A vendor file is excluded by role and must show up in skipped_files.
    write_repo_file(&root.join("vendor/dep.py"), "VALUE = 2\n")?;

    let first = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(800))?;
    let second = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(800))?;

    assert_eq!(first.findings, second.findings);
    let first_digest = fnv1a64(format!("{:?}", first.findings).as_bytes());
    let second_digest = fnv1a64(format!("{:?}", second.findings).as_bytes());
    assert_eq!(first_digest, second_digest);
    assert!(!first.findings.is_empty());
    // Input identity: counts come from the selected working-set authority.
    assert_eq!(first.production_files, 1);
    assert_eq!(first.skipped_files, 1, "the vendor file is role-excluded");
    // Currentness: repo mode seeds probes from the live tree (#3280).
    assert!(
        first
            .findings
            .iter()
            .all(|finding| finding.source_currentness
                == crate::domain::SourceCurrentness::CandidateCurrent)
    );
    assert_eq!(first.partial_reason, None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// Test and helper files contribute evidence but never seed production
/// findings — pinned at the `analyze_repo` level (#3554 claim boundary).
#[test]
fn analyze_repo_test_files_never_seed_production_findings() -> Result<(), String> {
    let root = unique_repo_test_root("no-seed");
    write_repo_file(&root.join("app.py"), "def app_value():\n    return 1\n")?;
    write_repo_file(
        &root.join("test_helper.py"),
        "def seeded():\n    return 42\n\n\ndef test_real():\n    assert True\n",
    )?;
    write_repo_file(&root.join("conftest.py"), "def helper():\n    return 7\n")?;
    let result = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(800))?;

    assert_eq!(result.production_files, 1);
    assert!(
        !result.findings.is_empty(),
        "the production file still yields evidence"
    );
    for finding in &result.findings {
        assert_eq!(
            finding.probe.location.file,
            PathBuf::from("app.py"),
            "a production-looking def in a test/helper file must never seed a finding, got {}",
            finding.probe.location.file.display()
        );
    }
    assert_eq!(result.partial_reason, None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// A run capped by the working-set limit (#2109) keeps its computed
/// findings and discloses the cap through `partial_reason`, which the
/// pipeline maps onto the shared partial-run channel.
#[test]
fn analyze_repo_discloses_a_capped_run_as_partial() -> Result<(), String> {
    let root = unique_repo_test_root("capped");
    write_repo_file(&root.join("alpha.py"), "def one():\n    return 1\n")?;
    write_repo_file(&root.join("zeta.py"), "def two():\n    return 2\n")?;
    let result = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(1))?;

    assert_eq!(result.production_files, 1, "the cap selected one file");
    assert_eq!(result.skipped_files, 1, "the capped file is counted");
    let reason = result
        .partial_reason
        .ok_or("a capped run must disclose a partial reason")?;
    assert!(reason.contains("capped"), "{reason}");
    assert!(
        reason.contains("RIPR_MAX_REPO_INDEX_FILES"),
        "the recovery route is retained: {reason}"
    );
    // Findings cover only the selected file.
    for finding in &result.findings {
        assert_eq!(
            finding.probe.location.file,
            PathBuf::from("alpha.py"),
            "findings beyond the cap must not exist"
        );
    }
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// A parse failure is disclosed as a partial run — the analyzed files keep
/// their findings and the denominator stays explicit (#3554).
#[test]
fn analyze_repo_discloses_parse_failures_as_partial() -> Result<(), String> {
    let root = unique_repo_test_root("parse-failure");
    write_repo_file(&root.join("good.py"), "def good():\n    return 1\n")?;
    write_repo_file(&root.join("broken.py"), "def broken(:\n    pass\n")?;
    let result = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(800))?;

    assert_eq!(result.production_files, 2);
    let reason = result
        .partial_reason
        .ok_or("a parse-failure run must disclose a partial reason")?;
    assert!(reason.contains("partial"), "{reason}");
    assert!(reason.contains("failed to read or parse"), "{reason}");
    assert!(
        result
            .findings
            .iter()
            .all(|finding| finding.probe.location.file == Path::new("good.py")),
        "the failed file produced no findings"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// A workspace with no Python production source is an honest zero — not a
/// partial run and not a fabricated limitation (#3554).
#[test]
fn analyze_repo_returns_an_honest_zero_for_a_tests_only_workspace() -> Result<(), String> {
    let root = unique_repo_test_root("tests-only");
    write_repo_file(
        &root.join("test_only.py"),
        "def test_only():\n    assert True\n",
    )?;
    let result = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(800))?;

    assert!(result.findings.is_empty());
    assert_eq!(result.production_files, 0);
    assert_eq!(result.partial_reason, None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

// ── A test is related to an owner only when it references the owner ────────
//
// Flat layout: `pricing.py` at the repository root with
// `tests/test_pricing.py`. The same stem used to relate every test in the file
// to the new `loyalty_price`, which no test references (RIPR-SPEC-0028).

const FLAT_PRICING_SOURCE: &str = "DISCOUNT_THRESHOLD = 10000


def discounted_total(amount):
    if amount >= DISCOUNT_THRESHOLD:
        return amount * 9 // 10
    return amount


def loyalty_price(amount, years):
    if years >= 5:
        return amount * 95 // 100
    return amount
";

const FLAT_SIBLING_ONLY_TESTS: &str = "from pricing import discounted_total


def test_no_discount_below_threshold():
    assert discounted_total(5000) == 5000


def test_discounts_far_above_threshold():
    assert discounted_total(20000) == 18000
";

fn flat_pricing_owners() -> Vec<PythonOwner> {
    extract_owners(Path::new("pricing.py"), FLAT_PRICING_SOURCE)
}

fn flat_owner<'a>(owners: &'a [PythonOwner], name: &str) -> Result<&'a PythonOwner, String> {
    owners
        .iter()
        .find(|owner| owner.qualified_name == name)
        .ok_or_else(|| format!("fixture must parse owner `{name}`"))
}

fn classify_flat_loyalty_line(tests: &[PythonTest]) -> Result<Finding, String> {
    let owners = flat_pricing_owners();
    classify_change(
        Path::new("pricing.py"),
        11,
        "    if years >= 5:",
        &owners,
        tests,
    )
    .ok_or_else(|| "expected a loyalty_price finding".to_string())
}

fn candidate_relations(owner: &PythonOwner, tests: &[PythonTest]) -> Vec<(String, &'static str)> {
    related_test_candidates(owner, tests)
        .iter()
        .map(|candidate| (candidate.test.name.clone(), candidate.relation.as_str()))
        .collect()
}

#[test]
fn flat_layout_same_stem_tests_that_only_call_a_sibling_owner_are_not_related() -> Result<(), String>
{
    let owners = flat_pricing_owners();
    let loyalty = flat_owner(&owners, "loyalty_price")?;
    assert_eq!(loyalty.start_line, 10, "fixture must place loyalty_price");
    let tests = extract_tests(Path::new("tests/test_pricing.py"), FLAT_SIBLING_ONLY_TESTS);
    assert_eq!(tests.len(), 2, "fixture must parse both sibling tests");
    assert!(
        tests
            .iter()
            .all(|test| test.body_text.contains("discounted_total(")
                && same_stem_related(test, loyalty)),
        "both parsed tests must call the sibling owner from a same-stem file"
    );

    let finding = classify_flat_loyalty_line(&tests)?;

    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.ripr.reach.state, StageState::No);
    assert!(finding.related_tests.is_empty());
    assert_eq!(
        finding.ripr.reach.summary,
        "0 related Python test(s) found for owner `loyalty_price`"
    );
    assert!(
        finding.missing.iter().any(|line| line
            == "ripr found no Python test that references `loyalty_price(`; a test may still run it through a caller, class or fixture ripr does not trace. Check the existing tests before adding a pytest or unittest test that calls the changed owner."),
        "no_static_path must name the missing owner reference: {:?}",
        finding.missing
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("related_test_relation:")),
        "no heuristic relation may be disclosed: {:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn flat_layout_same_stem_tests_still_relate_the_sibling_owner_they_call() -> Result<(), String> {
    let owners = flat_pricing_owners();
    let tests = extract_tests(Path::new("tests/test_pricing.py"), FLAT_SIBLING_ONLY_TESTS);
    assert_eq!(
        candidate_relations(flat_owner(&owners, "discounted_total")?, &tests),
        vec![
            (
                "test_discounts_far_above_threshold".to_string(),
                "syntactic_call"
            ),
            (
                "test_no_discount_below_threshold".to_string(),
                "syntactic_call"
            ),
        ]
    );
    let finding = classify_change(
        Path::new("pricing.py"),
        5,
        "    if amount >= DISCOUNT_THRESHOLD:",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a discounted_total finding".to_string())?;
    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    assert_eq!(finding.related_tests.len(), 2);
    Ok(())
}

#[test]
fn flat_layout_test_that_calls_the_owner_is_related_and_sibling_only_tests_are_not()
-> Result<(), String> {
    let source = format!(
        "{}\n\ndef test_loyal_customers_get_five_percent_off():\n    assert loyalty_price(1000, 5) == 950\n",
        FLAT_SIBLING_ONLY_TESTS.replace(
            "from pricing import discounted_total",
            "from pricing import discounted_total, loyalty_price"
        )
    );
    let tests = extract_tests(Path::new("tests/test_pricing.py"), &source);
    assert_eq!(tests.len(), 3);

    let finding = classify_flat_loyalty_line(&tests)?;

    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    let names: Vec<&str> = finding
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    assert_eq!(names, vec!["test_loyal_customers_get_five_percent_off"]);
    Ok(())
}

#[test]
fn non_call_owner_references_keep_a_weak_same_stem_link() -> Result<(), String> {
    let owners = flat_pricing_owners();
    let loyalty = flat_owner(&owners, "loyalty_price")?;
    let cases = [
        (
            "bare name",
            "from pricing import loyalty_price\n\n\ndef test_prices_every_tier():\n    handler = loyalty_price\n    assert handler is not None\n",
        ),
        (
            "renamed import local",
            "from pricing import loyalty_price as lp\n\n\ndef test_prices_every_tier():\n    assert callable(lp)\n",
        ),
        (
            "module member",
            "import pricing\n\n\ndef test_prices_every_tier():\n    assert callable(pricing.loyalty_price)\n",
        ),
        (
            "aliased module member",
            "import pricing as p\n\n\ndef test_prices_every_tier():\n    handler = p.loyalty_price\n    assert handler is not None\n",
        ),
    ];
    for (label, source) in cases {
        let tests = extract_tests(Path::new("tests/test_pricing.py"), source);
        assert_eq!(tests.len(), 1, "{label}: fixture must parse one test");
        assert_eq!(
            candidate_relations(loyalty, &tests),
            vec![("test_prices_every_tier".to_string(), "same_stem")],
            "{label}: a non-call reference keeps the heuristic link"
        );
        let finding = classify_flat_loyalty_line(&tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert_eq!(finding.ripr.reach.state, StageState::Weak, "{label}");
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line == "related_test_relation: same_stem (test_prices_every_tier)"),
            "{label}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn owner_names_in_titles_fixtures_comments_strings_and_foreign_members_are_not_references()
-> Result<(), String> {
    let owners = flat_pricing_owners();
    let loyalty = flat_owner(&owners, "loyalty_price")?;
    let source = r#"import billing as b
import pricing
from billing import loyalty_price as other_lp
from pricing import discounted_total


def test_loyalty_price_is_documented(loyalty_price_config):
    # loyalty_price(1000, 5) is covered elsewhere
    label = "loyalty_price"
    note = """
    loyalty_price
    """
    order = make_order(loyalty_price=5)
    total = order.loyalty_price
    foreign = b.loyalty_price
    renamed = other_lp
    assert discounted_total(5000) == 5000  # loyalty_price


def test_loyalty_price_shadowed_by_local():
    loyalty_price = 3
    assert loyalty_price == 3


def test_loyalty_price_shadowed_by_fixture(loyalty_price):
    assert loyalty_price == 3
"#;
    let tests = extract_tests(Path::new("tests/test_pricing.py"), source);
    assert_eq!(tests.len(), 3, "fixture must parse all three tests");
    assert!(
        tests.iter().all(|test| same_stem_related(test, loyalty)
            && normalize_similarity_key(&test.name).contains("loyalty_price")),
        "every parsed test must satisfy the stem and title heuristics"
    );
    assert!(
        tests[0]
            .fixtures
            .iter()
            .any(|fixture| fixture == "loyalty_price_config"),
        "the first test must carry the owner-named fixture"
    );

    assert_eq!(
        candidate_relations(loyalty, &tests),
        Vec::<(String, &'static str)>::new(),
        "titles, fixture names, comments, strings, docstrings, keyword arguments, \
         foreign members, foreign renamed imports and shadowing locals are not references"
    );
    Ok(())
}

#[test]
fn walrus_loop_and_as_targets_shadow_the_owner_name() -> Result<(), String> {
    // A local bound by `:=`, `for ... in` or `as` shadows the owner, so a bare
    // use of that name is not an owner reference (RIPR-SPEC-0028).
    let owners = flat_pricing_owners();
    let loyalty = flat_owner(&owners, "loyalty_price")?;
    let source = r#"from pricing import discounted_total


def test_loyalty_price_walrus():
    if (loyalty_price := discounted_total(5000)) > 0:
        assert loyalty_price == 5000


def test_loyalty_price_loop():
    for loyalty_price in [5000, 20000]:
        assert discounted_total(loyalty_price) > 0


def test_loyalty_price_context(tmp_path):
    with open(tmp_path / "x", "w") as loyalty_price:
        assert loyalty_price is not None
"#;
    let tests = extract_tests(Path::new("tests/test_pricing.py"), source);
    assert_eq!(tests.len(), 3, "fixture must parse all three tests");
    assert!(
        tests.iter().all(|test| same_stem_related(test, loyalty)),
        "every parsed test must satisfy the stem heuristic"
    );
    assert_eq!(
        candidate_relations(loyalty, &tests),
        Vec::<(String, &'static str)>::new(),
        "walrus, loop and `as` targets shadow the owner name"
    );

    // Control: the same bare use without a shadowing binding is a reference.
    let control = extract_tests(
        Path::new("tests/test_pricing.py"),
        "from pricing import loyalty_price\n\n\ndef test_handler():\n    handler = loyalty_price\n    assert callable(handler)\n",
    );
    assert_eq!(control.len(), 1);
    assert_eq!(
        candidate_relations(loyalty, &control),
        vec![("test_handler".to_string(), "same_stem")]
    );
    Ok(())
}

#[test]
fn method_owners_need_an_attribute_reference_and_dunders_a_class_reference() -> Result<(), String> {
    let account_source = "class Account:\n    def __init__(self, balance):\n        self._balance = balance\n\n    @property\n    def balance(self):\n        return max(0, self._balance)\n\n    def close(self):\n        return 0\n";
    let owners = extract_owners(Path::new("src/account.py"), account_source);
    let init = flat_owner(&owners, "Account.__init__")?;
    let balance = flat_owner(&owners, "Account.balance")?;
    let close = flat_owner(&owners, "Account.close")?;
    let tests = extract_tests(
        Path::new("tests/test_account.py"),
        "from src.account import Account\n\n\ndef test_account_init():\n    account = Account(100)\n    assert account._balance == 100\n\n\ndef test_balance_property():\n    value = Account(1).balance\n    assert value >= 0\n",
    );
    assert_eq!(tests.len(), 2);

    assert_eq!(
        candidate_relations(balance, &tests),
        vec![("test_balance_property".to_string(), "property_read")],
        "`._balance` is not `.balance`; only the property read relates, as a property read (#15490)"
    );
    // The read is compared relationally, never with a literal, so the
    // property keeps its limit and takes no credit (#15490).
    let finding = classify_change_with_source(
        Path::new("src/account.py"),
        7,
        "        return max(0, self._balance)",
        Some("        return max(1, self._balance)"),
        &owners,
        &tests,
        Some(account_source),
    )
    .ok_or("the balance change must yield a finding")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == "static_limit decorator_indirection: `property`"),
        "{:?}",
        finding.evidence
    );
    assert_ne!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_property_read")
    );
    assert_eq!(
        candidate_relations(close, &tests),
        Vec::<(String, &'static str)>::new(),
        "no test references `.close`"
    );
    assert_eq!(
        candidate_relations(init, &tests).len(),
        2,
        "constructing `Account` invokes `__init__` implicitly"
    );
    Ok(())
}

#[test]
fn dunder_owner_relates_by_owner_class_not_by_shared_dunder_name() -> Result<(), String> {
    // packaging 55cbf1b: `LowerBound.__init__` was related to tests that define
    // their own helper class with `def __init__` (and `super().__init__`),
    // while the tests that construct `LowerBound(None, True)` were missed.
    let owners = extract_owners(
        Path::new("src/packaging/_ranges.py"),
        "class LowerBound:\n    def __init__(self, version, inclusive):\n        if version is None:\n            inclusive = False\n        self.inclusive = inclusive\n\n    def __eq__(self, other):\n        return self.inclusive == other.inclusive\n",
    );
    let init = flat_owner(&owners, "LowerBound.__init__")?;
    let eq = flat_owner(&owners, "LowerBound.__eq__")?;
    let tests = extract_tests(
        Path::new("tests/test_ranges.py"),
        "from packaging._ranges import LowerBound\n\n\ndef test_lower_spellings_are_one_bound():\n    bound = LowerBound(None, True)\n    assert bound.inclusive is False\n\n\ndef test_helper_class_defines_its_own_init():\n    class LibcVersion:\n        def __init__(self, value):\n            self.value = value\n\n    class Child(LibcVersion):\n        def __init__(self):\n            super().__init__(1)\n\n    assert Child().value == 1\n",
    );
    assert_eq!(tests.len(), 2, "fixture must parse both tests");
    assert_eq!(
        candidate_relations(init, &tests),
        vec![(
            "test_lower_spellings_are_one_bound".to_string(),
            "constructor_call"
        )],
        "constructing the owner class calls `__init__`; a test-local `__init__` does not"
    );
    assert_eq!(
        candidate_relations(eq, &tests),
        vec![(
            "test_lower_spellings_are_one_bound".to_string(),
            "dunder_protocol"
        )],
        "other dunders run through syntax on an instance the test built: related, but uncertain"
    );

    // A class reached through a module alias and a renamed import both count.
    let aliased = extract_tests(
        Path::new("tests/test_bounds.py"),
        "import packaging._ranges as r\nfrom packaging._ranges import LowerBound as LB\n\n\ndef test_module_member():\n    assert r.LowerBound(None, True).inclusive is False\n\n\ndef test_renamed():\n    assert LB(None, True).inclusive is False\n",
    );
    assert_eq!(aliased.len(), 2);
    assert_eq!(
        candidate_relations(init, &aliased),
        vec![
            ("test_module_member".to_string(), "constructor_call"),
            ("test_renamed".to_string(), "constructor_call"),
        ]
    );
    Ok(())
}

#[test]
fn dunder_owner_needs_its_class_imported_from_the_owner_package() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pkg/cache.py"),
        "class Cache:\n    def __init__(self, n):\n        self.n = n\n",
    );
    let init = flat_owner(&owners, "Cache.__init__")?;
    // A same-named class from another module, or a bare name with no import,
    // is not the owner's class.
    let foreign = extract_tests(
        Path::new("tests/test_other.py"),
        "from other.cache import Cache\n\n\ndef test_other_cache():\n    assert Cache(3).n == 3\n",
    );
    let unimported = extract_tests(
        Path::new("tests/test_bare.py"),
        "def test_bare_cache():\n    assert Cache(3).n == 3\n",
    );
    assert_eq!((foreign.len(), unimported.len()), (1, 1));
    assert!(candidate_relations(init, &foreign).is_empty());
    assert!(candidate_relations(init, &unimported).is_empty());
    // The owner's package re-exports its submodules' classes.
    let package = extract_tests(
        Path::new("tests/test_pkg.py"),
        "import pkg\nfrom pkg import Cache\n\n\ndef test_package_import():\n    assert Cache(3).n == 3\n\n\ndef test_package_member():\n    assert pkg.Cache(3).n == 3\n",
    );
    assert_eq!(package.len(), 2);
    assert_eq!(
        candidate_relations(init, &package),
        vec![
            ("test_package_import".to_string(), "constructor_call"),
            ("test_package_member".to_string(), "constructor_call"),
        ]
    );
    // `pk` is not a package above `pkg.cache`.
    let prefix = extract_tests(
        Path::new("tests/test_prefix.py"),
        "from pk import Cache\n\n\ndef test_prefix():\n    assert Cache(3).n == 3\n",
    );
    assert_eq!(prefix.len(), 1);
    assert!(candidate_relations(init, &prefix).is_empty());
    // A `cache` module from another package, and the bare `src` layout root.
    let other_module = extract_tests(
        Path::new("tests/test_other_module.py"),
        "import other.cache\nimport other.cache as oc\nfrom other import cache\nfrom src import Cache\n\n\ndef test_from_other():\n    assert cache.Cache(3).n == 3\n\n\ndef test_dotted_other():\n    assert other.cache.Cache(3).n == 3\n\n\ndef test_aliased_other():\n    assert oc.Cache(3).n == 3\n\n\ndef test_src_root():\n    assert Cache(3).n == 3\n",
    );
    assert_eq!(other_module.len(), 4);
    assert!(candidate_relations(init, &other_module).is_empty());
    // A star import from the owner module binds the class by name.
    let star = extract_tests(
        Path::new("tests/test_star.py"),
        "from pkg.cache import *\n\n\ndef test_star():\n    assert Cache(3).n == 3\n",
    );
    assert_eq!(star.len(), 1);
    assert_eq!(
        candidate_relations(init, &star),
        vec![("test_star".to_string(), "constructor_call")]
    );
    // A trailing part of the owner's module path names another module: the
    // standard library's `collections`, or `util` below `src/pkg`.
    let shadow_owners = extract_owners(
        Path::new("src/mylib/collections.py"),
        "class OrderedDict:\n    def __init__(self, n):\n        self.n = n + 1\n",
    );
    let shadow_init = flat_owner(&shadow_owners, "OrderedDict.__init__")?;
    let stdlib_tests = extract_tests(
        Path::new("tests/test_stdlib.py"),
        "import collections\nfrom collections import OrderedDict\n\n\ndef test_from_stdlib():\n    assert OrderedDict(a=1)[\"a\"] == 1\n\n\ndef test_stdlib_member():\n    assert collections.OrderedDict(a=1)[\"a\"] == 1\n",
    );
    assert_eq!(stdlib_tests.len(), 2);
    assert!(candidate_relations(shadow_init, &stdlib_tests).is_empty());
    let nested_owners = extract_owners(
        Path::new("src/pkg/util/cache.py"),
        "class Cache:\n    def __init__(self, n):\n        self.n = n\n",
    );
    let nested_init = flat_owner(&nested_owners, "Cache.__init__")?;
    let middle_tests = extract_tests(
        Path::new("tests/test_middle.py"),
        "import util\nfrom util import Cache\n\n\ndef test_from_util():\n    assert Cache(3).n == 3\n\n\ndef test_util_member():\n    assert util.Cache(3).n == 3\n",
    );
    assert_eq!(middle_tests.len(), 2);
    assert!(candidate_relations(nested_init, &middle_tests).is_empty());
    Ok(())
}

#[test]
fn unbound_dunder_owner_is_a_dynamic_dispatch_limit_not_no_static_path() -> Result<(), String> {
    // cachetools 39b31bc: `Cache.__setitem__` is exercised by `cache[key] = v`
    // on `self.Cache(...)` from a unittest mixin; the suite kills the mutants
    // while ripr said `no_static_path`.
    let owner_file = Path::new("src/cachetools/__init__.py");
    let owner_source =
        "class Cache:\n    def __setitem__(self, key, value):\n        self.data[key] = value\n";
    let owners = extract_owners(owner_file, owner_source);
    let setitem = flat_owner(&owners, "Cache.__setitem__")?;
    let mixin_tests = extract_tests(
        Path::new("tests/test_cache.py"),
        "import cachetools\n\n\nclass TestCache:\n    Cache = cachetools.Cache\n\n    def test_insert(self):\n        cache = self.Cache(maxsize=2)\n        cache[1] = 1\n        assert cache[1] == 1\n",
    );
    assert_eq!(mixin_tests.len(), 1, "fixture must parse the mixin test");
    assert!(candidate_relations(setitem, &mixin_tests).is_empty());
    let finding = classify_change(
        owner_file,
        3,
        "        self.data[key] = value",
        &owners,
        &mixin_tests,
    )
    .ok_or("the changed line must produce a finding")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("dynamic_dispatch") && line.contains("Cache.__setitem__")),
        "the limit must name the dunder owner: {:?}",
        finding.missing
    );

    // Control: no test imports the class or its module, so the owner is
    // genuinely unreached and keeps `no_static_path`.
    let unrelated_tests = extract_tests(
        Path::new("tests/test_other.py"),
        "import json\n\n\ndef test_dumps():\n    assert json.dumps(1) == \"1\"\n",
    );
    assert_eq!(unrelated_tests.len(), 1);
    let finding = classify_change(
        owner_file,
        3,
        "        self.data[key] = value",
        &owners,
        &unrelated_tests,
    )
    .ok_or("the changed line must produce a finding")?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);

    // An import this adapter does not read (inside `try:`) still names the
    // class: an unknown, not an actionable `no_static_path`.
    let guarded_tests = extract_tests(
        Path::new("tests/test_guarded.py"),
        "try:\n    from cachetools import Cache\nexcept ImportError:\n    Cache = None\n\n\ndef test_insert():\n    cache = Cache(maxsize=2)\n    cache[1] = 1\n    assert cache[1] == 1\n",
    );
    assert_eq!(
        guarded_tests.len(),
        1,
        "fixture must parse the guarded test"
    );
    let finding = classify_change(
        owner_file,
        3,
        "        self.data[key] = value",
        &owners,
        &guarded_tests,
    )
    .ok_or("the changed line must produce a finding")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn unbound_dunder_reach_stage_is_unknown_while_ordinary_untested_owner_stays_no()
-> Result<(), String> {
    // #15339: the dynamic_dispatch limit says ripr "does not claim that no
    // test reaches the owner"; the reach stage must not claim it either.
    let owner_file = Path::new("src/cachetools/__init__.py");
    let owner_source = "class FIFOCache:\n    def __setitem__(self, key, value):\n        self.data[key] = value\n\n\ndef plain_helper(x):\n    return x + 1\n";
    let owners = extract_owners(owner_file, owner_source);
    let tests = extract_tests(
        Path::new("tests/test_fifo.py"),
        "import cachetools\n\n\nclass TestFifo:\n    Cache = cachetools.FIFOCache\n\n    def test_insert(self):\n        cache = self.Cache(maxsize=2)\n        cache[1] = 1\n        assert cache[1] == 1\n",
    );
    assert_eq!(tests.len(), 1, "fixture must parse the test");
    let finding = classify_change(
        owner_file,
        3,
        "        self.data[key] = value",
        &owners,
        &tests,
    )
    .ok_or("dunder edit must produce a finding")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding
            .missing
            .iter()
            .any(|l| l.contains("dynamic_dispatch")),
        "limit must be present: {:?}",
        finding.missing
    );
    let reach = &finding.ripr.reach;
    assert_eq!(reach.state, StageState::Unknown, "{}", reach.summary);
    assert!(!reach.summary.contains("0 related"), "{}", reach.summary);
    // The limit abstains; the summary must not assert that a test reaches the owner.
    assert!(
        reach.summary.contains("may be reached"),
        "{}",
        reach.summary
    );
    assert!(!reach.summary.contains(" is reached"), "{}", reach.summary);

    // Negative control: an ordinary unexercised function keeps `reach no`.
    let finding = classify_change(owner_file, 7, "    return x + 1", &owners, &tests)
        .ok_or("plain edit must produce a finding")?;
    assert_eq!(finding.ripr.reach.state, StageState::No);
    assert!(finding.ripr.reach.summary.contains("0 related"));
    Ok(())
}

#[test]
fn structural_lines_of_a_multi_line_def_header_carry_no_behavior() {
    use super::no_behavior::{is_structural_def_header_line, is_structural_def_header_text};
    // cachetools c0fdf6a reflowed `TLRUCache.__setitem__`'s signature.
    let source = "class TLRUCache:\n    def __setitem__(\n        self,\n        key,\n        value: int | None,\n        cache_setitem=Cache.__setitem__,\n        *,\n        **kwargs,\n    ) -> None:\n        self.data[key] = value\n";
    let structural = |line| is_structural_def_header_line(source, 2, line);
    for line in [2, 3, 4, 5, 7, 8, 9] {
        assert!(structural(line), "line {line} only shapes the header");
    }
    assert!(!structural(6), "a parameter default is behavior");
    assert!(!structural(10), "the body is behavior");

    // Outside a multi-line header the same text is not structural: a
    // one-line header, or a `)` closing a call in a body.
    let body_paren =
        "def f(value):\n    total = compute(\n        value,\n    )\n    return total\n";
    assert!(!is_structural_def_header_line(body_paren, 1, 3));
    assert!(!is_structural_def_header_line(body_paren, 1, 4));

    // Annotations that call code, and trailing comments, fail closed.
    assert!(!is_structural_def_header_text("    value: make_type(),"));
    assert!(!is_structural_def_header_text("    value,  # was key"));
    assert!(!is_structural_def_header_text("    ) -> build():"));

    // A header closed by `):  # note` still ends there: the call's argument
    // lines in the body are not header lines.
    let commented = "def pick(\n    a,\n    b,\n):  # note\n    return combine(\n        b,\n        a,\n    )\n";
    assert!(is_structural_def_header_line(commented, 1, 2));
    assert!(is_structural_def_header_line(commented, 1, 3));
    for line in [6, 7, 8] {
        assert!(
            !is_structural_def_header_line(commented, 1, line),
            "line {line} is in the body"
        );
    }
    // A one-line header with a trailing comment is not a multi-line header.
    let one_line = "def pick(a, b):  # note\n    return combine(\n        b,\n    )\n";
    assert!(!is_structural_def_header_line(one_line, 1, 3));
    assert!(!is_structural_def_header_line(one_line, 1, 4));
}

#[test]
fn diff_mode_emits_no_probe_for_structural_def_header_lines() -> Result<(), String> {
    let file = Path::new("src/cache.py");
    let source = "class Cache:\n    def __setitem__(\n        self,\n        key,\n        value,\n    ):\n        self.data[key] = value\n";
    let owners = extract_owners(file, source);
    let context = |line| PythonNoBehaviorContext {
        structural_def_header_line: super::no_behavior::is_structural_def_header_line(
            source, 2, line,
        ),
        ..PythonNoBehaviorContext::default()
    };
    let classify = |line: usize, text: &str, old: Option<&str>| {
        classify_change_with_context(file, line, text, old, &owners, &[], context(line), None)
    };
    assert!(classify(3, "        self,", None).is_none());
    assert!(classify(6, "    ):", None).is_none());
    // `key=None,` -> `key,` removes a default: behavior, keeps its probe.
    assert!(classify(4, "        key,", Some("        key=None,")).is_some());
    // The body line keeps its probe.
    assert!(classify(7, "        self.data[key] = value", None).is_some());
    Ok(())
}

/// #20545: an annotation-only edit of one line of a multi-line header is
/// read as the one-line header is (#1289), on the text alone; where the line
/// sits is a separate question.
#[test]
fn multi_line_header_annotation_only_line_change_is_read_from_the_skeleton() {
    use super::no_behavior::is_annotation_only_header_line_change as annotation_only;
    for (old, new) in [
        ("    value: float | str,", "    value: float + str,"),
        ("    value: float | str,", "    value: float | int,"),
        ("    value: float | str", "    value: Sequence[float]"),
        (
            "    floor: float | None = None,",
            "    floor: float + None = None,",
        ),
        (
            "    value: Any, *, now: dt.datetime | None = None, precise: bool = False",
            "    value: Any, *, now: dt.datetime + None = None, precise: bool = False",
        ),
        ("    *args: int,", "    *args: str,"),
        (") -> str | None:", ") -> str + None:"),
        ("):", ") -> str:"),
    ] {
        assert!(annotation_only(old, new), "{old:?} -> {new:?}");
    }
    for (old, new) in [
        // The same line is no change.
        ("    value: float | str,", "    value: float | str,"),
        // A default value is runtime behavior.
        (
            "    floor: float | None = None,",
            "    floor: float | None = 0,",
        ),
        (
            "    floor: float | None = None,",
            "    floor: float | None,",
        ),
        // A renamed, added or reordered parameter changes how calls bind.
        ("    value: float,", "    amount: float,"),
        ("    value: float,", "    value: float, extra: int,"),
        ("    a: int, b: int,", "    b: int, a: int,"),
        // A marker move changes which arguments are keyword-only.
        ("    a: int, *, b: int,", "    a: int, b: int, *,"),
        ("    *args: int,", "    **args: int,"),
        // A comment may hide the rest of the line.
        ("    value: float,", "    value: int,  # noqa"),
        // A closing line is not a parameter line.
        (") -> str:", "    value: str,"),
        // A body or default-expression line does not parse as parameters.
        ("    return value + 1", "    return value - 1"),
        ("        1 + 2,", "        1 - 2,"),
    ] {
        assert!(!annotation_only(old, new), "{old:?} -> {new:?}");
    }
}

/// #20545: only a line directly in the parameter list counts. A dict default
/// spanning lines holds `key: value,` lines that parse like an annotated
/// parameter, and their edit is a changed default.
#[test]
fn multi_line_header_direct_parameter_lines_exclude_nested_default_lines() {
    use super::no_behavior::line_is_direct_header_parameter as direct;
    let source = "def build(\n    value: float | str,\n    table={\n        key: low,\n    },\n    kind: Sequence[\n        int\n    ] = (),\n) -> str:\n    return str(value)\n";
    // `value: ...,`, `table={`, `kind: Sequence[` and the closing line.
    for line in [2, 3, 6, 9] {
        assert!(direct(source, 1, line), "line {line}");
    }
    // The `def` line itself, the dict entry and its close, the subscript
    // lines and the body.
    for line in [1, 4, 7] {
        assert!(!direct(source, 1, line), "line {line}");
    }
    assert!(!direct(source, 0, 2));
    let quoted = "def build(\n    text=\"\"\"\n    value: int,\n    \"\"\",\n    value: int = 0,\n):\n    return text\n";
    assert!(!direct(quoted, 1, 3), "a line of a triple-quoted default");
}

#[test]
fn diff_mode_emits_no_probe_for_annotation_only_header_lines() -> Result<(), String> {
    let file = Path::new("src/sz.py");
    let source = "def naturalsize(\n    value: float + str,\n    binary: bool = False,\n) -> str:\n    return str(value)\n";
    let owners = extract_owners(file, source);
    let classify = |line: usize, text: &str, old: &str, annotation_only: bool| {
        let context = PythonNoBehaviorContext {
            annotation_only_def_header_line: annotation_only,
            ..PythonNoBehaviorContext::default()
        };
        classify_change_with_context(file, line, text, Some(old), &owners, &[], context, None)
    };
    assert!(
        classify(
            2,
            "    value: float + str,",
            "    value: float | str,",
            true
        )
        .is_none()
    );
    // Without the established reading the line keeps its probe.
    assert!(
        classify(
            2,
            "    value: float + str,",
            "    value: float | str,",
            false
        )
        .is_some()
    );
    Ok(())
}

#[test]
fn a_def_or_class_header_is_not_a_call_of_that_name() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def loyalty_price(total):\n    return total - 10\n",
    );
    let loyalty = flat_owner(&owners, "loyalty_price")?;
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "def test_local_stub():\n    def loyalty_price(total):\n        return total\n\n    assert loyalty_price is not None\n\n\ndef test_async_local_stub():\n    async def loyalty_price(total):\n        return total\n\n    assert loyalty_price is not None\n\n\ndef test_local_class():\n    class loyalty_price(dict):\n        pass\n\n    assert loyalty_price is not None\n",
    );
    assert_eq!(tests.len(), 3, "fixture must parse all three tests");
    assert!(
        tests
            .iter()
            .all(|test| !body_calls_owner(&test.body_text, loyalty)),
        "`def loyalty_price(` / `class loyalty_price(` define a local; they do not call the owner"
    );
    let control = extract_tests(
        Path::new("tests/test_pricing.py"),
        "from pricing import loyalty_price\n\n\ndef test_call():\n    assert loyalty_price(20) == 10\n",
    );
    assert_eq!(control.len(), 1);
    assert!(body_calls_owner(&control[0].body_text, loyalty));
    Ok(())
}

#[test]
fn module_owner_needs_a_local_imported_from_the_owner_module() -> Result<(), String> {
    let owners = extract_owners(Path::new("src/constants.py"), "BASE_DISCOUNT = 12\n");
    let module = flat_owner(&owners, "<module>")?;
    let tests = extract_tests(
        Path::new("tests/test_constants.py"),
        "from src.constants import BASE_DISCOUNT\n\n\ndef test_base_discount():\n    assert BASE_DISCOUNT == 12\n\n\ndef test_unrelated_arithmetic():\n    assert 1 + 1 == 2\n",
    );
    assert_eq!(tests.len(), 2);
    assert_eq!(
        candidate_relations(module, &tests),
        vec![("test_base_discount".to_string(), "same_stem")]
    );
    Ok(())
}

#[test]
fn header_param_line_defaults_reads_defaults_on_one_header_line() {
    let names = super::no_behavior::header_param_line_defaults;
    assert_eq!(
        names("        alias_is_default=None,"),
        Some(vec!["alias_is_default".to_string()])
    );
    assert_eq!(
        names("    key: str = \"k\", *, strict=False,"),
        Some(vec!["key".to_string(), "strict".to_string()])
    );
    assert_eq!(
        names("    limit=10) -> int:"),
        Some(vec!["limit".to_string()])
    );
    assert_eq!(names("def f(a, b=1,"), Some(vec!["b".to_string()]));
    assert_eq!(
        names("    options=dict(a=1),"),
        Some(vec!["options".to_string()])
    );
    // No default, a comment, or text that is not a parameter list.
    assert_eq!(names("        self,"), None);
    assert_eq!(names("    x=1,  # was 2"), None);
    assert_eq!(names("    return f(x=1)"), None);
    assert_eq!(names("    ):"), None);
}

/// #15292: the multi-line header span skips string literals, so brackets and
/// `#` inside defaults never move the header end into the body, and a shape
/// the scan cannot follow gives no span.
#[test]
fn multi_line_def_header_span_skips_string_literals() {
    let span = super::no_behavior::multi_line_def_header_span;
    let body = "    return sep\n";
    let empty = format!("def f(\n    sep=\"\",\n    end='',\n):\n{body}");
    assert_eq!(span(&empty, 1), Some((1, 4)));
    let prefixed = format!("def f(\n    sep=r\"(\",\n    tag=b'#[',\n) -> int:  # note\n{body}");
    assert_eq!(span(&prefixed, 1), Some((1, 4)));
    let triple = format!("def f(\n    doc=\"\"\"a (\n    b: \"\"\",\n):\n{body}");
    assert_eq!(span(&triple, 1), Some((1, 4)));
    // A one-quote string left open at the end of a line is not followed.
    let open = format!("def f(\n    sep=\"(\\\n\",\n):\n{body}");
    assert_eq!(span(&open, 1), None);
}

/// Classifies `line` of a multi-line header with the diff producer's flag.
fn classify_multi_line_header_line(
    file: &Path,
    source: &str,
    def_line: usize,
    line: usize,
    tests: &[PythonTest],
) -> Result<Finding, String> {
    let owners = extract_owners(file, source);
    let text = source
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("fixture has no line {line}"))?;
    let span = super::no_behavior::multi_line_def_header_span(source, def_line);
    if !span.is_some_and(|(start, end)| (start..=end).contains(&line)) {
        return Err(format!(
            "line {line} must sit inside the header span {span:?}"
        ));
    }
    let context = PythonNoBehaviorContext {
        multi_line_def_header_line: true,
        ..PythonNoBehaviorContext::default()
    };
    classify_change_with_context(file, line, text, None, &owners, tests, context, None)
        .ok_or_else(|| format!("line {line} should classify"))
}

#[test]
fn multi_line_header_default_bound_by_every_call_is_not_exposed() -> Result<(), String> {
    // attrs 862696a shape: a new `name=default,` line inside a multi-line
    // header. The one-line guard never read it, so a strong test that always
    // passes the parameter credited `exposed` for a default it never reaches.
    let file = Path::new("src/render.py");
    let source = "def render(\n    name,\n    verbose=True,\n):\n    return f\"[debug] {name}\" if verbose else name\n";
    let tests = extract_tests(
        Path::new("tests/test_render.py"),
        "from src.render import render\n\n\ndef test_render_quiet():\n    assert render(\"Sam\", verbose=False) == \"Sam\"\n",
    );
    assert_eq!(tests.len(), 1);
    let finding = classify_multi_line_header_line(file, source, 1, 3, &tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value == "call `render` without `verbose`"),
        "the downgrade names the parameter to omit: {:?}",
        finding.activation.missing_discriminators
    );

    // A positional argument at the declared position binds it too.
    let positional = extract_tests(
        Path::new("tests/test_render.py"),
        "from src.render import render\n\n\ndef test_render_quiet():\n    assert render(\"Sam\", False) == \"Sam\"\n",
    );
    let finding = classify_multi_line_header_line(file, source, 1, 3, &positional)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);

    let omitting = extract_tests(
        Path::new("tests/test_render.py"),
        "from src.render import render\n\n\ndef test_render_default():\n    assert render(\"Sam\") == \"[debug] Sam\"\n",
    );
    let finding = classify_multi_line_header_line(file, source, 1, 3, &omitting)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a call that omits `verbose` reaches the default"
    );
    Ok(())
}

#[test]
fn constructor_default_fails_open_because_constructions_hide_behind_subclasses()
-> Result<(), String> {
    // Every visible `Widget(...)` passes `label`, but `Small(size=3)` builds
    // a subclass through the same `__init__` and reaches the default. The
    // scanner cannot see such constructions (subclasses, `cls(...)`
    // factories), so a constructor never downgrades on binding evidence.
    let file = Path::new("src/widget.py");
    let source = "class Widget:\n    def __init__(\n        self,\n        size,\n        label=None,\n    ):\n        self.label = label or str(size)\n";
    let tests = extract_tests(
        Path::new("tests/test_widget.py"),
        "from src.widget import Widget\n\n\nclass Small(Widget):\n    pass\n\n\ndef test_label():\n    assert Widget(size=1, label=\"x\").label == \"x\"\n    assert Small(size=3).label == \"3\"\n",
    );
    assert_eq!(tests.len(), 1);
    let finding = classify_multi_line_header_line(file, source, 2, 5, &tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn multi_line_header_default_reads_only_declared_parameters() -> Result<(), String> {
    // `total=3,` sits inside the default call of `retry`; it is not a
    // parameter of `request`, so a call binding `total=` (into `**kwargs`)
    // says nothing about `retry`'s default.
    let file = Path::new("src/client.py");
    let source = "def request(\n    url,\n    retry=dict(\n        total=3,\n    ),\n    **kwargs,\n):\n    return (url, retry, kwargs)\n";
    let tests = extract_tests(
        Path::new("tests/test_client.py"),
        "from src.client import request\n\n\ndef test_request():\n    assert request(\"u\", total=1) == (\"u\", {\"total\": 3}, {\"total\": 1})\n",
    );
    assert_eq!(tests.len(), 1);
    let finding = classify_multi_line_header_line(file, source, 1, 4, &tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn positional_only_default_is_not_bound_by_a_keyword() -> Result<(), String> {
    // `f(a=5)` against `def f(a=1, /, **kw)` puts `a` in `kw`; the default
    // of the positional-only `a` still runs.
    let file = Path::new("src/pos.py");
    let source = "def f(\n    a=1, /,\n    **kw,\n):\n    return (a, kw)\n";
    let tests = extract_tests(
        Path::new("tests/test_pos.py"),
        "from src.pos import f\n\n\ndef test_f():\n    assert f(a=5) == (1, {\"a\": 5})\n",
    );
    assert_eq!(tests.len(), 1);
    let finding = classify_multi_line_header_line(file, source, 1, 2, &tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed);

    // The one-line guard follows the same rule.
    let owners = extract_owners(file, "def f(a=2, /, **kw):\n    return (a, kw)\n");
    let finding = classify_change_with_old(
        file,
        1,
        "def f(a=2, /, **kw):",
        Some("def f(a=1, /, **kw):"),
        &owners,
        &tests,
    )
    .ok_or("a default-value change should classify")?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn diff_mode_reads_a_default_added_inside_a_multi_line_header() -> Result<(), String> {
    let root = unique_test_root("diff-multi-line-default");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_repo_file(
        &root.join("render.py"),
        "def render(\n    name,\n    verbose=True,\n):\n    return f\"[debug] {name}\" if verbose else name\n",
    )?;
    write_repo_file(
        &root.join("test_render.py"),
        "from render import render\n\n\ndef test_render_quiet():\n    assert render(\"Sam\", verbose=False) == \"Sam\"\n",
    )?;
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("render.py"),
        added_lines: vec![ChangedLine {
            line: 3,
            text: "    verbose=True,".to_string(),
            new_side_line: 3,
        }],
        removed_lines: Vec::new(),
    }];
    let result = PythonAdapter::analyze_diff_with_limits(
        &repo_options(&root),
        &changed_files,
        generous_walk_limits(),
    )?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    let [finding] = result.findings.as_slice() else {
        return Err(format!(
            "expected one finding, got {}",
            result.findings.len()
        ));
    };
    assert_eq!(finding.probe.location.line, 3);
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        missing_discriminator_values(finding).contains(&"call `render` without `verbose`"),
        "{:?}",
        missing_discriminator_values(finding)
    );
    Ok(())
}

#[test]
fn nested_class_dunder_relates_through_its_outer_class() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pkg/shapes.py"),
        "class Outer:\n    class Inner:\n        def __init__(self, size):\n            self.size = size\n\n\nclass Inner:\n    def __init__(self, size):\n        self.size = -size\n",
    );
    let nested = owners
        .iter()
        .find(|owner| owner.name == "__init__" && owner.start_line == 3)
        .ok_or("nested __init__ owner")?;
    assert_eq!(
        nested.qualified_name, "Inner.__init__",
        "qualified name is unchanged"
    );
    assert_eq!(nested.class_path, "Outer.Inner");
    let tests = extract_tests(
        Path::new("tests/test_shapes.py"),
        "from pkg.shapes import Outer\nfrom pkg import shapes\n\n\ndef test_outer_member():\n    assert Outer.Inner(3).size == 3\n\n\ndef test_module_member():\n    assert shapes.Outer.Inner(4).size == 4\n\n\ndef test_top_level_inner():\n    from pkg.shapes import Inner\n    assert Inner(5).size == -5\n",
    );
    assert_eq!(tests.len(), 3);
    assert_eq!(
        candidate_relations(nested, &tests),
        vec![
            ("test_module_member".to_string(), "constructor_call"),
            ("test_outer_member".to_string(), "constructor_call"),
        ],
        "only constructions through `Outer` reach the nested class"
    );
    Ok(())
}

#[test]
fn private_descriptor_dunder_reached_through_its_package_is_a_limit() -> Result<(), String> {
    // cachetools 57d2e48: `_DescriptorBase.__get__` runs whenever a test
    // reads a `@cachedmethod` attribute. No test names the private base, but
    // the suite imports `cachedmethod` from the package, and it detected the
    // mutant of the changed line while ripr said `no_static_path`.
    let owner_file = Path::new("src/cachetools/_cachedmethod.py");
    let owner_source = "class _DescriptorBase:\n    def __get__(self, obj, objtype=None):\n        if obj is None:\n            return self\n        return self.bind(obj)\n";
    let owners = extract_owners(owner_file, owner_source);
    let get = flat_owner(&owners, "_DescriptorBase.__get__")?;
    let classify = |tests: &[PythonTest]| {
        classify_change(owner_file, 3, "        if obj is None:", &owners, tests)
            .ok_or("the changed line must produce a finding")
    };
    let package_tests = extract_tests(
        Path::new("tests/test_cachedmethod.py"),
        "from cachetools import cachedmethod\n\n\nclass Cached:\n    @cachedmethod(lambda self: {})\n    def get(self, value):\n        return value\n\n\ndef test_get():\n    assert Cached().get(1) == 1\n",
    );
    assert_eq!(package_tests.len(), 1);
    assert!(candidate_relations(get, &package_tests).is_empty());
    let finding = classify(&package_tests)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("dynamic_dispatch") && line.contains("its package")),
        "{:?}",
        finding.missing
    );

    // A sibling package that only shares a trailing name is not the owner's.
    let other_package = extract_tests(
        Path::new("tests/test_other.py"),
        "from othertools.cachetools import cachedmethod\n\n\ndef test_get():\n    assert cachedmethod is not None\n",
    );
    assert_eq!(other_package.len(), 1);
    assert_eq!(classify(&other_package)?.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn a_root_lib_directory_is_an_import_root() -> Result<(), String> {
    let paths = |file: &str| super::related_tests::owner_module_paths(Path::new(file));
    assert_eq!(
        paths("lib/pkg/cache.py"),
        vec!["lib.pkg.cache", "pkg.cache"]
    );
    // A nested `lib` is a package of its own, not a layout root.
    assert_eq!(paths("pkg/lib/util.py"), vec!["pkg.lib.util"]);
    // `lib.py` at the root is a module named `lib`.
    assert_eq!(paths("lib.py"), vec!["lib"]);

    let owners = extract_owners(
        Path::new("lib/pkg/cache.py"),
        "class Cache:\n    def __init__(self, size):\n        self.size = size\n",
    );
    let init = flat_owner(&owners, "Cache.__init__")?;
    let tests = extract_tests(
        Path::new("tests/test_cache.py"),
        "from pkg.cache import Cache\n\n\ndef test_size():\n    assert Cache(2).size == 2\n",
    );
    assert_eq!(
        candidate_relations(init, &tests),
        vec![("test_size".to_string(), "constructor_call")]
    );
    Ok(())
}

#[test]
fn empty_sink_tokens_do_not_credit_a_discarded_short_function_result() -> Result<(), String> {
    let file = Path::new("src/constants.py");
    let owners = extract_owners(file, "y = 2\n\n\ndef f():\n    return 1\n");
    let owner = flat_owner(&owners, "f")?;
    let tests = extract_tests(
        Path::new("tests/test_constants.py"),
        "from src.constants import f, y\n\n\ndef test_constants():\n    f()\n    assert y == 2\n",
    );
    assert_eq!(
        tests.len(),
        1,
        "the genuine strong assertion must be parsed"
    );
    assert_eq!(
        candidate_relations(owner, &tests),
        vec![("test_constants".to_string(), "syntactic_call")]
    );
    let finding = classify_change_with_old(
        file,
        5,
        "    return 1",
        Some("    return 0"),
        &owners,
        &tests,
    )
    .ok_or_else(|| "the changed one-letter function must yield a finding".to_string())?;
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        finding.related_tests[0].oracle.as_deref(),
        Some("assert y == 2")
    );
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.oracle_alignment.as_deref(), Some("orthogonal"));
    assert_eq!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_different_sink")
    );
    Ok(())
}

#[test]
fn empty_sink_tokens_preserve_a_short_function_output_assertion() -> Result<(), String> {
    let file = Path::new("src/constants.py");
    let owners = extract_owners(file, "y = 2\n\n\ndef f():\n    return 1\n");
    let tests = extract_tests(
        Path::new("tests/test_constants.py"),
        "from src.constants import f, y\n\n\ndef test_constants():\n    assert f() == 1\n",
    );
    assert_eq!(tests.len(), 1);
    let finding = classify_change_with_old(
        file,
        5,
        "    return 1",
        Some("    return 0"),
        &owners,
        &tests,
    )
    .ok_or_else(|| "the observed one-letter function must yield a finding".to_string())?;
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    assert_eq!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_owner_call_through_module")
    );
    Ok(())
}

#[test]
fn empty_sink_tokens_do_not_credit_module_comparison_text() -> Result<(), String> {
    // Python parses `<module>(1)` here as a chained comparison, not a Call.
    // Preserve the existing lexical relation as a negative input: this test
    // repairs sink credit, without expanding the relation-scanner contract.
    let file = Path::new("src/constants.py");
    let owners = extract_owners(file, "x = 1\ny = 2\n");
    let owner = flat_owner(&owners, "<module>")?;
    let tests = extract_tests(
        Path::new("tests/test_constants.py"),
        "from src.constants import y as module\n\n\ndef test_constants():\n    assert 0 <module>(1)\n    assert module == 2\n",
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(
        candidate_relations(owner, &tests),
        vec![("test_constants".to_string(), "syntactic_call")]
    );
    let finding = classify_change_with_old(file, 1, "x = 1", Some("x = 0"), &owners, &tests)
        .ok_or_else(|| "the changed module assignment must yield a finding".to_string())?;
    assert_eq!(
        finding.probe.owner.as_ref().map(ToString::to_string),
        Some("python:src/constants.py::<module>".to_string())
    );
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    assert_eq!(
        finding.related_tests[0].oracle.as_deref(),
        Some("assert module == 2")
    );
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.oracle_alignment.as_deref(), Some("orthogonal"));
    assert_eq!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_different_sink")
    );
    Ok(())
}

#[test]
fn empty_sink_tokens_keep_ordinary_module_imports_conservative() -> Result<(), String> {
    let file = Path::new("src/constants.py");
    let owners = extract_owners(file, "x = 1\ny = 2\n");
    let owner = flat_owner(&owners, "<module>")?;
    for oracle in ["assert y == 2", "assert x == 1"] {
        let tests = extract_tests(
            Path::new("tests/test_constants.py"),
            &format!("from src.constants import x, y\n\n\ndef test_constants():\n    {oracle}\n"),
        );
        assert_eq!(tests.len(), 1);
        assert_eq!(
            candidate_relations(owner, &tests),
            vec![("test_constants".to_string(), "same_stem")]
        );
        let finding = classify_change_with_old(file, 1, "x = 1", Some("x = 0"), &owners, &tests)
            .ok_or_else(|| "ordinary module imports must retain the changed finding".to_string())?;
        assert_eq!(finding.related_tests.len(), 1);
        assert_eq!(
            finding.related_tests[0].oracle_strength,
            OracleStrength::Unknown
        );
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert_eq!(finding.oracle_alignment.as_deref(), Some("unknown"));
        assert_eq!(
            finding.alignment_reason.as_deref(),
            Some("no_strong_oracle")
        );
    }
    Ok(())
}

/// Classify the `if not dims:` guard of a generator owner against `test_src`.
fn classify_generator_guard(test_src: &str) -> Result<crate::domain::Finding, String> {
    let file = Path::new("src/gen.py");
    let owners = extract_owners(
        file,
        "def interleave_evenly(dims):\n    if not dims:\n        return\n    yield dims[0]\n",
    );
    let tests = extract_tests(Path::new("tests/test_gen.py"), test_src);
    assert_eq!(tests.len(), 1, "the fixture must parse exactly one test");
    classify_change_with_old(
        file,
        2,
        "    if not dims:",
        Some("    if dims:"),
        &owners,
        &tests,
    )
    .ok_or_else(|| "the generator guard change must yield a finding".to_string())
}

#[test]
fn materializer_around_module_owner_call_is_transparent_to_sink_alignment() -> Result<(), String> {
    let finding = classify_generator_guard(
        "import src.gen as mi\n\n\ndef test_empty():\n    assert list(mi.interleave_evenly([])) == []\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn materializer_around_owner_call_local_is_transparent_to_sink_alignment() -> Result<(), String> {
    let finding = classify_generator_guard(
        "from src.gen import interleave_evenly\n\n\ndef test_empty():\n    actual = list(interleave_evenly([]))\n    assert actual == []\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    Ok(())
}

#[test]
fn opaque_wrapper_around_owner_call_stays_unaligned() -> Result<(), String> {
    for test_src in [
        "import src.gen as mi\n\n\ndef test_empty():\n    assert always_true(list(mi.interleave_evenly([]))) == True\n",
        "import src.gen as mi\n\n\ndef test_empty():\n    assert list(always_true(mi.interleave_evenly([]))) == []\n",
        "from src.gen import interleave_evenly\n\n\ndef test_empty():\n    actual = always_true(interleave_evenly([]))\n    assert actual == True\n",
        "from src.gen import interleave_evenly\n\n\ndef test_empty():\n    actual = list(interleave_evenly([]), 1)\n    assert actual == []\n",
        "import src.gen as mi\n\n\ndef test_empty():\n    assert list(mi.interleave_evenly([]), 1) == []\n",
        "import src.gen as mi\n\n\ndef test_empty():\n    assert sorted(mi.interleave_evenly([]), key=str) == []\n",
    ] {
        let finding = classify_generator_guard(test_src)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{test_src}");
        assert_eq!(
            finding.oracle_alignment.as_deref(),
            Some("orthogonal"),
            "{test_src}"
        );
    }
    Ok(())
}

#[test]
fn every_materializing_wrapper_is_transparent_to_sink_alignment() -> Result<(), String> {
    for wrapper in ["list", "tuple", "set", "frozenset", "sorted"] {
        for test_src in [
            format!(
                "import src.gen as mi\n\n\ndef test_empty():\n    assert {wrapper}(mi.interleave_evenly([])) == []\n"
            ),
            format!(
                "from src.gen import interleave_evenly\n\n\ndef test_empty():\n    actual = {wrapper}(interleave_evenly([]))\n    assert actual == []\n"
            ),
        ] {
            let finding = classify_generator_guard(&test_src)?;
            assert_eq!(finding.class, ExposureClass::Exposed, "{test_src}");
            assert_eq!(
                finding.oracle_alignment.as_deref(),
                Some("direct"),
                "{test_src}"
            );
        }
    }
    Ok(())
}

const REVERSED_OWNER: &str = "class numeric_range:\n    def __init__(self, stop):\n        self.stop = stop\n\n    def __reversed__(self):\n        if not self.stop:\n            return iter(())\n        return iter(range(self.stop - 1, -1, -1))\n\n    def __len__(self):\n        return self.stop\n";

type ReversedGuard = (crate::domain::Finding, Vec<(String, &'static str)>);

/// Classify the `if not self.stop:` guard of `numeric_range.__reversed__`.
fn classify_reversed_guard(test_src: &str) -> Result<ReversedGuard, String> {
    let file = Path::new("src/nr.py");
    let owners = extract_owners(file, REVERSED_OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "__reversed__")
        .ok_or_else(|| "the __reversed__ owner must be extracted".to_string())?;
    let tests = extract_tests(Path::new("tests/test_nr.py"), test_src);
    assert_eq!(tests.len(), 1, "the fixture must parse exactly one test");
    let relations = candidate_relations(owner, &tests);
    let finding = classify_change_with_old(
        file,
        6,
        "        if not self.stop:",
        Some("        if self.stop:"),
        &owners,
        &tests,
    )
    .ok_or_else(|| "the reversed guard change must yield a finding".to_string())?;
    Ok((finding, relations))
}

#[test]
fn builtin_protocol_entry_credits_the_dunder_owner() -> Result<(), String> {
    for test_src in [
        "import src.nr as mi\n\n\ndef test_empty_reversed():\n    assert list(reversed(mi.numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_empty_reversed():\n    assert list(reversed(numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_empty_reversed():\n    r = numeric_range(0)\n    assert list(reversed(r)) == []\n",
        "import unittest\nfrom src.nr import numeric_range\n\n\nclass T(unittest.TestCase):\n    def test_empty_reversed(self):\n        r = numeric_range(0)\n        self.assertEqual(list(reversed(r)), [])\n",
    ] {
        let (finding, relations) = classify_reversed_guard(test_src)?;
        assert_eq!(
            relations,
            vec![("test_empty_reversed".to_string(), "protocol_entry_call")],
            "{test_src}"
        );
        assert_eq!(finding.class, ExposureClass::Exposed, "{test_src}");
        assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
        assert_eq!(
            finding.alignment_reason.as_deref(),
            Some("strong_oracle_observes_owner_protocol_entry")
        );
    }
    Ok(())
}

#[test]
fn protocol_entry_receiver_read_in_bracketed_call_arguments_is_still_credited() -> Result<(), String>
{
    for test_src in [
        // A bracketed RHS or subscript target reads the bound receiver.
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    other = (0, (r))\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    values = {}\n    (x, values[(r)]) = 1, 0\n    assert list(reversed(r)) == []\n",
        "import unittest\nfrom src.nr import numeric_range\n\n\nclass T(unittest.TestCase):\n    def test_reads(self):\n        r = numeric_range(0)\n        self.assertEqual(len(r), 0)\n        self.assertEqual(list(reversed(r)), [])\n",
        "import unittest\nfrom src.nr import numeric_range\n\n\nclass T(unittest.TestCase):\n    def test_reads(self):\n        r = numeric_range(0)\n        self.assertEqual(len( r ), 0)\n        self.assertEqual(list(reversed(r)), [])\n",
        "import unittest\nfrom src.nr import numeric_range\n\n\nclass T(unittest.TestCase):\n    def test_reads(self):\n        r = numeric_range(0)\n        self.assertEqual(max((r), 0), 0)\n        self.assertEqual(list(reversed(r)), [])\n",
        // A membership test is not a binding, however many brackets wrap the name.
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    items = [r]\n    assert ((r)) in items\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    items = [r]\n    for x in items:\n        assert ((r)) in items\n    assert list(reversed(r)) == []\n",
        // A dict-value or annotation colon is not a compound-statement header.
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if {\"\"\" \" } \" \"\"\": (r), \"b\": 2}: pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if {''' \" } \" ''': (r), \"b\": 2}: pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if {\"\"\" \" } \" \"\"\": [r], \"b\": 2}: pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if {\"a\\\" }\": (r), \"b\": 2}: pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if {\"#\": (r), \"b\": 2}: pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if \")\" in {\"k\": (r), \"b\": 2}:\n        pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if \"]\" in {\"k\": (r), \"b\": 2}:\n        pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if \"}\" in {\"k\": [r], \"b\": 2}:\n        pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if {\")\": (r), \"b\": 2}:\n        pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if {\"(\": (r), \"b\": 2}:\n        pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    if {\"]\": [r], \"b\": 2}:\n        pass\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    d = {\"k\": (r), \"b\": 2}\n    e = {\"k\": [r], 1: 2}\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(0)\n    items = [r]\n    for x in items: assert ((r)) in items\n    assert list(reversed(r)) == []\n",
    ] {
        let (finding, relations) = classify_reversed_guard(test_src)?;
        assert_eq!(
            relations,
            vec![("test_reads".to_string(), "protocol_entry_call")],
            "{test_src}"
        );
        assert_eq!(finding.class, ExposureClass::Exposed, "{test_src}");
    }
    Ok(())
}

#[test]
fn protocol_entry_quoted_for_membership_reads_keep_receiver_credit() -> Result<(), String> {
    for literal in [
        "'word'",
        "'for'",
        r#""for""#,
        "r'for'",
        "u'for'",
        "b'for'",
        "f'for'",
        "'''for'''",
        r#""""for""""#,
        "rf'''for'''",
        "\"\"\"prefix\nfor\"\"\"",
        "r'''prefix\nfor'''",
        // The extra quote makes the receiver visible to the line-local mask;
        // only full-prefix masking can identify `for` as literal text here.
        "\"\"\"prefix\nfor\" \"\"\"",
        "r'''prefix\nfor' '''",
        "\"\"\"é prefix\nfor for\" \"\"\"",
        "'é for for'",
        "'foré'",
    ] {
        let test_src = format!(
            "from src.nr import numeric_range\n\n\ndef test_reads():\n    r = numeric_range(1)\n    assert {literal} and ((r)) in [r]\n    assert list(reversed(r)) == [0]\n"
        );
        let (finding, relations) = classify_reversed_guard(&test_src)?;
        assert_eq!(
            relations,
            vec![("test_reads".to_string(), "protocol_entry_call")],
            "{test_src}"
        );
        assert_eq!(finding.class, ExposureClass::Exposed, "{test_src}");
        assert_eq!(finding.oracle_alignment.as_deref(), Some("direct"));
    }
    Ok(())
}

#[test]
fn protocol_entry_real_for_targets_still_withhold_receiver_credit() -> Result<(), String> {
    for (target, items) in [
        ("(r)", "[[1]]"),
        ("((r))", "[[1]]"),
        ("(( r ))", "[[1]]"),
        ("[r]", "[[[1]]]"),
        ("(\n        (r)\n    )", "[[1]]"),
        ("[\n        r\n    ]", "[[[1]]]"),
    ] {
        let test_src = format!(
            "from src.nr import numeric_range\n\n\ndef test_rebound():\n    r = numeric_range(0)\n    note = 'for'\n    for {target} in {items}:\n        pass\n    assert list(reversed(r)) == [1]\n"
        );
        let (finding, relations) = classify_reversed_guard(&test_src)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{test_src}");
        assert!(
            relations
                .iter()
                .all(|(_, kind)| *kind != "protocol_entry_call"),
            "{test_src}: {relations:?}"
        );
    }
    Ok(())
}

#[test]
fn protocol_entry_unterminated_literals_do_not_invent_receiver_credit() -> Result<(), String> {
    for delimiter in ["\"\"\"", "'''", "r\"\"\"", "rf'''"] {
        let source = format!(
            "from src.nr import numeric_range\n\ndef test_unterminated():\n    r = numeric_range(1)\n    note = {delimiter}prefix\nfor ((r)) in [[1]]:\n    assert list(reversed(r)) == [0]\n"
        );
        for needle in ["for ((r))", "r)) in", "reversed(r)"] {
            let at = source
                .find(needle)
                .ok_or_else(|| format!("missing {needle}"))?;
            assert!(super::related_tests::python_text_hides_code(&source, at));
        }
        let facts =
            super::source_facts::extract_source_facts(Path::new("tests/test_nr.py"), &source);
        assert!(super::source_facts::source_facts_syntax_parse_error(&facts).is_some());
        assert!(
            facts.tests.is_empty(),
            "malformed source must retain no test facts"
        );
        let file = Path::new("src/nr.py");
        let owners = extract_owners(file, REVERSED_OWNER);
        let owner = owners
            .iter()
            .find(|owner| owner.name == "__reversed__")
            .ok_or_else(|| "missing __reversed__ owner".to_string())?;
        assert!(candidate_relations(owner, &facts.tests).is_empty());
        let finding = classify_change_with_old(
            file,
            6,
            "        if not self.stop:",
            Some("        if self.stop:"),
            &owners,
            &facts.tests,
        )
        .ok_or_else(|| "missing reversed guard finding".to_string())?;
        assert_ne!(finding.class, ExposureClass::Exposed);
    }
    Ok(())
}

#[test]
fn protocol_entry_stays_uncredited_without_a_bound_owner_receiver() -> Result<(), String> {
    for test_src in [
        // Review controls: unbracketed/chained outer targets and inline suites.
        "from src.nr import numeric_range\n\n\ndef test_unbracketed_outer():\n    r = numeric_range(0)\n    x, (y, (r)) = 1, (2, [1])\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_chained_outer():\n    r = numeric_range(0)\n    x = (y, (r)) = 2, [1]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_inline_loop():\n    r = numeric_range(0)\n    for (x, (r)) in [(2, [1])]: pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_inline_with():\n    r = numeric_range(0)\n    with manager() as (x, (r)): pass\n    assert list(reversed(r)) == [1]\n",
        // Non-adjacent bracket targets replace the constructed receiver (#9531).
        "from src.nr import numeric_range\n\n\ndef test_nonadjacent_tuple():\n    r = numeric_range(0)\n    (x, (r)) = 2, [1]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_nonadjacent_list():\n    r = numeric_range(0)\n    [a, [r]] = [2, [[1]]]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_nonadjacent_loop():\n    r = numeric_range(0)\n    for (x, (r)) in [(2, [1])]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_nonadjacent_with():\n    r = numeric_range(0)\n    with manager() as (x, (r)):\n        pass\n    assert list(reversed(r)) == [1]\n",
        // Async headers reach the same fallback arms; a dropped arm or a parse
        // failure leaves the receiver credited and fails this loop.
        "from src.nr import numeric_range\n\n\ndef test_async_inline_loop():\n    r = numeric_range(0)\n    async for (x, (r)) in [(2, [1])]: pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_async_inline_with():\n    r = numeric_range(0)\n    async with manager() as (x, (r)): pass\n    assert list(reversed(r)) == [1]\n",
        // Another dunder's entry point does not reach `__reversed__`.
        "from src.nr import numeric_range\n\n\ndef test_len():\n    assert len(numeric_range(0)) == 0\n",
        // An unrelated receiver.
        "from src.nr import numeric_range\n\n\ndef test_other():\n    assert list(reversed([1, 2])) == [2, 1]\n    numeric_range(0)\n",
        // The receiver is rebound before the entry.
        "from src.nr import numeric_range\n\n\ndef test_rebound():\n    r = numeric_range(0)\n    r = [1]\n    assert list(reversed(r)) == [1]\n",
        // The class is not imported from the owner's module.
        "def test_unimported():\n    assert list(reversed(numeric_range(0))) == []\n",
        // Extra, keyword, starred and trailing-comma arguments are not the sole-argument entry.
        "from src.nr import numeric_range\n\n\ndef test_extra():\n    assert list(reversed(numeric_range(0), 1)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_kw():\n    assert list(reversed(seq=numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_star():\n    assert list(reversed(*numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_comma():\n    assert list(reversed(numeric_range(0),)) == []\n",
        // Attribute-chained or suffixed names are not the builtin.
        "from src.nr import numeric_range\n\n\ndef test_attr():\n    assert list(helpers.reversed(numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_suffix():\n    assert list(my_reversed(numeric_range(0))) == []\n",
        // The receiver is rebound by a loop target or a `with ... as` target.
        "from src.nr import numeric_range\n\n\ndef test_loop():\n    r = numeric_range(0)\n    for r in [[1]]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_with():\n    r = numeric_range(0)\n    with open_it() as r :\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_walrus():\n    r = numeric_range(0)\n    (r := [1])\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_augmented():\n    r = numeric_range(0)\n    r += [1]\n    assert list(reversed(r)) == [1]\n",
        // The receiver is rebound through a tuple target, an annotation or a loop tuple.
        "from src.nr import numeric_range\n\n\ndef test_tuple_target():\n    r = numeric_range(0)\n    x, r = 1, [1]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_annotated():\n    r = numeric_range(0)\n    r: list = [1]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_loop_tuple():\n    r = numeric_range(0)\n    for i, r in enumerate([[1]]):\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_with_tuple():\n    r = numeric_range(0)\n    with a as (b, r):\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_def_local():\n    r = numeric_range(0)\n    def r():\n        return [1]\n    assert list(reversed(r)) == [1]\n",
        // The construction is only part of the bound value.
        "from src.nr import numeric_range\n\n\ndef test_chained():\n    r = numeric_range(0).as_list()\n    assert list(reversed(r)) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_or():\n    r = numeric_range(0) or [1]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_conditional():\n    r = numeric_range(0) if c else [1]\n    assert list(reversed(r)) == [1]\n",
        // The entry name is replaced at module level.
        "from src.nr import numeric_range\n\n\ndef reversed(x):\n    return iter([])\n\n\ndef test_module_def_entry():\n    assert list(reversed(numeric_range(0))) == []\n",
        "from src.nr import numeric_range\nimport helpers\n\nreversed = helpers.my_reversed\n\n\ndef test_module_assign_entry():\n    assert list(reversed(numeric_range(0))) == []\n",
        "from helpers import *\nfrom src.nr import numeric_range\n\n\ndef test_star_entry():\n    assert list(reversed(numeric_range(0))) == []\n",
        // The entry name is replaced by an import or a local definition.
        "from helpers import reversed\nfrom src.nr import numeric_range\n\n\ndef test_imported_entry():\n    assert list(reversed(numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_local_entry():\n    def reversed(x):\n        return x\n    assert list(reversed(numeric_range(0))) == []\n",
        // The class is a same-named class from another module.
        "from other import numeric_range\n\n\ndef test_foreign():\n    assert list(reversed(numeric_range(0))) == []\n",
        "from other import numeric_range as Foreign\n\n\ndef test_foreign_alias():\n    assert list(reversed(Foreign(0))) == []\n",
        // The entry sits in a comment (also a trailing one) or a string.
        "from src.nr import numeric_range\n\n\ndef test_trailing_comment():\n    x = 1  # reversed(numeric_range(0))\n    assert x\n",
        "from src.nr import numeric_range\n\n\ndef test_comment():\n    # reversed(numeric_range(0))\n    assert True\n",
        // Chained and single-element rebinding of the receiver.
        "from src.nr import numeric_range\n\n\ndef test_chained_assign():\n    r = numeric_range(0)\n    x = r = [1]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_list_target():\n    r = numeric_range(0)\n    [r] = [[1]]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_paren_target():\n    r = numeric_range(0)\n    (r) = [1]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_for_paren():\n    r = numeric_range(0)\n    for (r) in [[1]]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_with_list():\n    r = numeric_range(0)\n    with a as [r]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        // Non-first loop targets, one-line suites and brackets split across lines.
        "from src.nr import numeric_range\n\n\ndef test_for_second_paren():\n    r = numeric_range(0)\n    for x, (r) in [(1, [1])]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_for_second_list():\n    r = numeric_range(0)\n    for _, [r] in [(1, [1])]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_for_paren_pair():\n    r = numeric_range(0)\n    for (x), (r) in [(1, [1])]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_for_spaced_enumerate():\n    r = numeric_range(0)\n    for i, ( r ) in enumerate([[1]]):\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_one_line_suite():\n    r = numeric_range(0)\n    if c: (r), x = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_semicolon():\n    r = numeric_range(0)\n    pass; (r), x = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_split_brackets():\n    r = numeric_range(0)\n    (\n        r\n    ) = [1]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_split_nested():\n    r = numeric_range(0)\n    ((\n        r\n    ), x) = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_quoted_closer_header():\n    r = numeric_range(0)\n    if \")\": ( r), x = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_quoted_opener_header():\n    r = numeric_range(0)\n    if \"(\": ( r), x = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_triple_quoted_header():\n    r = numeric_range(0)\n    if \"\"\" } \"\"\": ( r), x = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_escaped_quote_header():\n    r = numeric_range(0)\n    if \"\\\" (\": ( r), x = [1], 2\n    assert list(reversed(r)) == [1]\n",
        // Test-local shadowing of the entry or a wrapper by a tuple or annotated binding.
        "from src.nr import numeric_range\n\n\ndef test_tuple_entry():\n    a, reversed = 1, f\n    assert list(reversed(numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_annotated_wrapper():\n    list: Callable = f\n    assert list(reversed(numeric_range(0))) == []\n",
        // An unasserted entry does not relate the test to the dunder.
        "from src.nr import numeric_range\n\n\ndef test_unasserted_entry():\n    x = list(reversed(numeric_range(3)))\n    assert numeric_range(3).stop == 3\n",
        // The owner class name itself is replaced.
        "from src.nr import numeric_range\nnumeric_range = Fake\n\n\ndef test_module_class():\n    assert list(reversed(numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_tuple_class():\n    numeric_range, y = Fake, 1\n    assert list(reversed(numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_annotated_class():\n    numeric_range: type = Fake\n    assert list(reversed(numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_walrus_class():\n    (numeric_range := Fake)\n    assert list(reversed(numeric_range(0))) == []\n",
        // A bracketed single element followed by a comma rebinds the receiver.
        "from src.nr import numeric_range\n\n\ndef test_paren_comma():\n    r = numeric_range(0)\n    (r), x = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_list_comma():\n    r = numeric_range(0)\n    [r], x = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_for_paren_comma():\n    r = numeric_range(0)\n    for (r), x in [([1], 2)]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        // Spaced and nested bracketed targets also rebind the receiver (#9178).
        "from src.nr import numeric_range\n\n\ndef test_spaced_paren_comma():\n    r = numeric_range(0)\n    ( r), x = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_spaced_list_comma():\n    r = numeric_range(0)\n    [ r ], x = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_nested_paren_tuple():\n    r = numeric_range(0)\n    ((r), x) = [1], 2\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_nested_list_tuple():\n    r = numeric_range(0)\n    [[r], x] = [[1], 2]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_nested_double_paren():\n    r = numeric_range(0)\n    ((r)) = [1]\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_for_nested_paren_tuple():\n    r = numeric_range(0)\n    for ((r), x) in [(([1]), 2)]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_for_spaced_paren_comma():\n    r = numeric_range(0)\n    for ( r), x in [([1], 2)]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_for_double_paren():\n    r = numeric_range(0)\n    for (( r )) in [[1]]:\n        pass\n    assert list(reversed(r)) == [1]\n",
        "from src.nr import numeric_range\n\n\ndef test_string():\n    assert \"reversed(numeric_range(0))\"\n",
    ] {
        let (finding, relations) = classify_reversed_guard(test_src)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{test_src}");
        assert!(
            relations
                .iter()
                .all(|(_, kind)| *kind != "protocol_entry_call"),
            "{test_src}: {relations:?}"
        );
    }
    Ok(())
}

#[test]
fn protocol_entry_outside_the_assertion_or_under_an_unordered_wrapper_is_not_credited()
-> Result<(), String> {
    for test_src in [
        // The entry is bound outside the assertion.
        "from src.nr import numeric_range\n\n\ndef test_outside():\n    x = reversed(numeric_range(0))\n    assert always_true(x)\n",
        // Ordering-erasing wrappers hide what `__reversed__` determines.
        "from src.nr import numeric_range\n\n\ndef test_sorted():\n    assert sorted(reversed(numeric_range(0))) == []\n",
        "from src.nr import numeric_range\n\n\ndef test_set():\n    assert set(reversed(numeric_range(0))) == set()\n",
        "from src.nr import numeric_range\n\n\ndef test_frozenset():\n    assert frozenset(reversed(numeric_range(0))) == frozenset()\n",
        // A replaced wrapper is not the order-preserving builtin.
        "from src.nr import numeric_range\n\n\ndef list(x):\n    return []\n\n\ndef test_module_def_wrapper():\n    assert list(reversed(numeric_range(0))) == []\n",
        "from src.nr import numeric_range\nimport helpers\n\nlist = helpers.my_list\n\n\ndef test_module_assign_wrapper():\n    assert list(reversed(numeric_range(0))) == []\n",
        "from helpers import *\nfrom src.nr import numeric_range\n\n\ndef test_star_wrapper():\n    assert list(reversed(numeric_range(0))) == []\n",
        "from helpers import list\nfrom src.nr import numeric_range\n\n\ndef test_imported_wrapper():\n    assert list(reversed(numeric_range(0))) == []\n",
    ] {
        let (finding, _) = classify_reversed_guard(test_src)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{test_src}");
        assert_ne!(
            finding.oracle_alignment.as_deref(),
            Some("direct"),
            "{test_src}"
        );
    }
    let (finding, _) = classify_reversed_guard(
        "from src.nr import numeric_range\n\n\ndef test_tuple():\n    assert tuple(reversed(numeric_range(0))) == ()\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn protocol_entry_inside_an_opaque_wrapper_stays_uncertain_and_uncredited() -> Result<(), String> {
    let (finding, relations) = classify_reversed_guard(
        "from src.nr import numeric_range\n\n\ndef test_wrapped():\n    assert always_true(reversed(numeric_range(0))) == True\n",
    )?;
    assert_eq!(
        relations,
        vec![("test_wrapped".to_string(), "dunder_protocol")],
        "an entry that is not an asserted operand does not relate as protocol_entry_call"
    );
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_ne!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_owner_protocol_entry"),
        "the wrapper loses the entry, so no protocol-entry credit reason"
    );
    Ok(())
}

#[test]
fn protocol_entry_nested_in_a_multi_argument_call_is_not_credited() -> Result<(), String> {
    let (finding, _) = classify_reversed_guard(
        "from src.nr import numeric_range\n\n\ndef test_nested():\n    assert list(reversed(max(numeric_range(0), numeric_range(0)))) == []\n",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// Classifies a changed `x > 5` predicate of `price(x, k)` against one pytest
/// test whose body is `body`, importing `price` from its package.
fn classify_price_boundary_with_test_body(body: &str) -> Result<crate::domain::Finding, String> {
    classify_price_boundary_with_test_body_and_origins(body).map(|(finding, _)| finding)
}

fn classify_price_boundary_with_test_body_and_origins(
    body: &str,
) -> Result<(crate::domain::Finding, crate::value_origins::ValueOrigins), String> {
    let owner_file = "src/pkg/mod.py";
    let owners = extract_owners(
        Path::new(owner_file),
        "def price(x, k):\n    if x > 5:\n        return 1\n    return 0\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_mod.py"),
        &format!("from pkg.mod import price\n\n\ndef test_price():\n{body}\n"),
    );
    assert_eq!(tests.len(), 1, "fixture must parse exactly one pytest test");
    let mut origins = crate::value_origins::ValueOrigins::default();
    let finding = classify::classify_change_with_value_origins(
        Path::new(owner_file),
        2,
        "    if x > 5:",
        None,
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        None,
        &mut origins,
        None,
    )
    .ok_or_else(|| "changed predicate should classify".to_string())?;
    Ok((finding, origins))
}

/// #8389: identical calls in distinct files retain both source locations,
/// independently of the order in which related tests are discovered.
#[test]
fn boundary_value_facts_preserve_identical_calls_from_two_files() -> Result<(), String> {
    let owner_file = "src/pkg/mod.py";
    let owners = extract_owners(
        Path::new(owner_file),
        "def price(x, k):\n    if x > 5:\n        return 1\n    return 0\n",
    );
    let source =
        "from pkg.mod import price\n\n\ndef test_price():\n    assert price(5, 2) == 0\n\n";
    let observed = |files: &[&str]| -> Result<
        (
            Vec<crate::domain::ValueFact>,
            Vec<Option<std::path::PathBuf>>,
        ),
        String,
    > {
        let tests = files
            .iter()
            .flat_map(|file| extract_tests(Path::new(file), source))
            .collect::<Vec<_>>();
        assert_eq!(tests.len(), files.len(), "one pytest test per file");
        let mut origins = crate::value_origins::ValueOrigins::default();
        let finding = classify::classify_change_with_value_origins(
            Path::new(owner_file),
            2,
            "    if x > 5:",
            None,
            &owners,
            &tests,
            PythonNoBehaviorContext::default(),
            None,
            &mut origins,
            None,
        )
        .ok_or_else(|| "changed predicate should classify".to_string())?;
        let files = origins
            .files(&finding)
            .ok_or_else(|| "classifier must retain exact value origins".to_string())?
            .to_vec();
        Ok((finding.activation.observed_values, files))
    };
    let (single, single_files) = observed(&["tests/test_a.py"])?;
    assert!(!single.is_empty());
    assert_eq!(
        single_files,
        vec![Some(std::path::PathBuf::from("tests/test_a.py")); single.len()]
    );
    let expected = single
        .iter()
        .flat_map(|fact| [fact.clone(), fact.clone()])
        .collect::<Vec<_>>();
    let expected_files = single
        .iter()
        .flat_map(|_| {
            [
                Some(std::path::PathBuf::from("tests/test_a.py")),
                Some(std::path::PathBuf::from("tests/test_b.py")),
            ]
        })
        .collect::<Vec<_>>();
    for order in [
        ["tests/test_a.py", "tests/test_b.py"],
        ["tests/test_b.py", "tests/test_a.py"],
    ] {
        let (both, files) = observed(&order)?;
        assert_eq!(both.len(), 2 * single.len(), "{both:?}");
        assert_eq!(both, expected);
        assert_eq!(files, expected_files);
    }
    Ok(())
}

#[test]
fn boundary_call_row_keeps_an_ordinary_assert_line_whole() -> Result<(), String> {
    let line = "    assert price(5, 2) == 0";
    let (finding, origins) = classify_price_boundary_with_test_body_and_origins(line)?;
    assert!(
        finding
            .activation
            .observed_values
            .iter()
            .any(|fact| fact.text == line.trim()),
        "an ordinary line is shown whole: {:?}",
        finding.activation.observed_values
    );
    // #8389: the boundary value facts name the test file they were read from.
    let files = origins
        .files(&finding)
        .ok_or_else(|| "classifier must retain exact value origins".to_string())?;
    assert_eq!(files.len(), finding.activation.observed_values.len());
    assert!(
        !files.is_empty()
            && files
                .iter()
                .all(|file| file.as_deref() == Some(Path::new("tests/test_mod.py"))),
        "{files:?}"
    );
    Ok(())
}

#[test]
fn every_protocol_entry_relates_only_its_own_dunder() -> Result<(), String> {
    let src = "class Box:\n    def __init__(self, n):\n        self.n = n\n".to_string()
        + &related_tests::PROTOCOL_ENTRIES
            .iter()
            .map(|(_, dunder)| format!("\n    def {dunder}(self):\n        return self.n\n"))
            .collect::<String>();
    let file = Path::new("src/box.py");
    let owners = extract_owners(file, &src);
    for (builtin, dunder) in related_tests::PROTOCOL_ENTRIES {
        let test_src = format!(
            "from src.box import Box\n\n\ndef test_entry():\n    assert {builtin}(Box(0))\n"
        );
        let tests = extract_tests(Path::new("tests/test_box.py"), &test_src);
        assert_eq!(tests.len(), 1, "{test_src}");
        for owner in owners.iter().filter(|owner| owner.name.starts_with("__")) {
            let relations = candidate_relations(owner, &tests);
            let entry = relations
                .iter()
                .any(|(_, kind)| *kind == "protocol_entry_call");
            assert_eq!(entry, owner.name == dunder, "{builtin} vs {}", owner.name);
        }
    }
    Ok(())
}

#[test]
fn boundary_call_rows_of_one_long_assert_chain_stay_linear() -> Result<(), String> {
    // A single `assert price(0,2)==1 and price(1,2)==1 and ...` line holds one
    // owner call per term. Each call is a boundary row and each row's text is
    // cloned into the value facts of its bindings, so keeping the whole physical
    // line made the evidence O(calls x line length): ~1 GB at 4000 terms. The
    // structural bound is per fact, so the total scales with the term count.
    const TERMS: usize = 1500;
    let chain = (0..TERMS)
        .map(|index| format!("price({index},2)==1"))
        .collect::<Vec<_>>()
        .join(" and ");
    let finding = classify_price_boundary_with_test_body(&format!("    assert {chain}"))?;
    assert!(
        finding.activation.observed_values.len() >= TERMS,
        "fixture must bind a row per term, got {}",
        finding.activation.observed_values.len()
    );
    let longest = finding
        .activation
        .observed_values
        .iter()
        .map(|fact| fact.text.len())
        .max()
        .unwrap_or(0);
    assert!(
        longest <= 400, // 246-byte excerpt plus the bounded provenance suffix
        "a fact's text must not carry the whole {}-byte line, longest was {longest}",
        chain.len()
    );
    // The window still names the call it is evidence for.
    assert!(
        finding
            .activation
            .observed_values
            .iter()
            .any(|fact| fact.text.contains("price(700,2)==1")),
        "the window keeps the call it evidences"
    );
    Ok(())
}

#[test]
fn boundary_call_row_window_counts_whitespace_before_the_paren() -> Result<(), String> {
    // `price   (5, ...)`: the call extent runs from the name through the gap to
    // the closing parenthesis. A length that ignored the gap would shrink the
    // lead too little and cut the closing parenthesis out of the excerpt.
    let gap = " ".repeat(30);
    let argument = "x".repeat(170);
    let lead = "price(0,2)==1 and ".repeat(10);
    let line = format!("    assert {lead}price{gap}(5,'{argument}')==1");
    let call = format!("price{gap}(5,'{argument}')");
    assert!(line.len() > 240, "fixture line must be cut: {}", line.len());
    assert!(
        (181..=240).contains(&call.len()),
        "fixture call length {}",
        call.len()
    );
    let finding = classify_price_boundary_with_test_body(&line)?;
    assert!(
        finding
            .activation
            .observed_values
            .iter()
            .any(|fact| fact.text.contains(&call)),
        "the excerpt keeps the whole call including the gap"
    );
    Ok(())
}

#[test]
fn boundary_call_row_window_keeps_a_call_that_fits_whole() -> Result<(), String> {
    // A 181-240 byte call on a cut line must keep its closing parenthesis, or
    // the value facts would name bindings the excerpt does not show.
    let argument = "x".repeat(200);
    let lead = "price(0,2)==1 and ".repeat(10);
    let line = format!("    assert {lead}price(5,'{argument}')==1");
    assert!(line.len() > 240, "fixture line must be cut: {}", line.len());
    let finding = classify_price_boundary_with_test_body(&line)?;
    let call = format!("price(5,'{argument}')");
    assert!(
        (181..=240).contains(&call.len()),
        "fixture call length {}",
        call.len()
    );
    assert!(
        finding
            .activation
            .observed_values
            .iter()
            .any(|fact| fact.text.contains(&call)),
        "the excerpt keeps the whole call"
    );
    Ok(())
}

/// Classifies the `visible >= limit` -> `visible > limit` change (line 3 of
/// `owner_source`) against a strong exact-value test whose body is
/// `test_body`, with the owner source threaded in so the length-local
/// derivation can read the owner body (#11103).
fn classify_len_local_boundary(
    owner_source: &str,
    test_body: &str,
) -> Result<crate::domain::Finding, String> {
    let owners = extract_owners(Path::new("src/tw.py"), owner_source);
    let tests = extract_tests(
        Path::new("tests/test_tw.py"),
        &format!("from src.tw import truncate\n\n\ndef test_truncate():\n{test_body}\n"),
    );
    assert_eq!(tests.len(), 1, "fixture must parse exactly one pytest test");
    let changed = owner_source
        .lines()
        .position(|line| line.trim() == "if visible > limit:")
        .ok_or_else(|| "fixture owner must carry the changed predicate".to_string())?;
    classify_change_with_source(
        Path::new("src/tw.py"),
        changed + 1,
        owner_source.lines().nth(changed).unwrap_or_default(),
        Some("    if visible >= limit:"),
        &owners,
        &tests,
        Some(owner_source),
    )
    .ok_or_else(|| "len-local boundary change should classify".to_string())
}

const LEN_LOCAL_OWNER: &str = "def truncate(s, limit):\n    visible = len(s)\n    if visible > limit:\n        return s[:limit]\n    return s\n";

fn missing_boundary_discriminators(finding: &crate::domain::Finding) -> Vec<String> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|missing| missing.value.clone())
        .collect()
}

/// #17857: a changed default on a signature line with a return annotation has
/// no comparison, so no `True == None` boundary is asked for; a guard that
/// really compares keeps its equality discriminator.
#[test]
fn a_signature_default_with_a_return_arrow_names_no_boundary_equality() -> Result<(), String> {
    let tests = extract_tests(
        Path::new("tests/test_lock.py"),
        "from kwlib import Lock\n\n\ndef test_default_lock_yields():\n    lock = Lock()\n    assert lock.yields is True\n",
    );
    for signature in [
        "    def __init__(self, *, fast: bool = True) -> None:",
        "    def __init__(self, fast: bool = True) -> None:",
        "    async def __init__(self, *, fast: int = 3) -> None:",
    ] {
        let source = format!("class Lock:\n{signature}\n        self.yields = not fast\n");
        let owners = extract_owners(Path::new("src/kwlib/__init__.py"), &source);
        let finding = classify_change(
            Path::new("src/kwlib/__init__.py"),
            2,
            signature,
            &owners,
            &tests,
        )
        .ok_or_else(|| format!("signature default change should classify: {signature}"))?;
        assert_eq!(
            missing_boundary_discriminators(&finding),
            Vec::<String>::new(),
            "{signature}"
        );
        assert!(
            finding
                .evidence
                .iter()
                .all(|line| !line.contains("== None")),
            "{signature}: {:?}",
            finding.evidence
        );
    }
    let guard = "def cap(n, limit):\n    if n > limit:\n        return limit\n    return n\n";
    let owners = extract_owners(Path::new("src/kwlib/__init__.py"), guard);
    let tests = extract_tests(
        Path::new("tests/test_cap.py"),
        "from kwlib import cap\n\n\ndef test_cap():\n    assert cap(9, 5) == 5\n",
    );
    let finding = classify_change(
        Path::new("src/kwlib/__init__.py"),
        2,
        "    if n > limit:",
        &owners,
        &tests,
    )
    .ok_or_else(|| "guard change should classify".to_string())?;
    assert_eq!(
        missing_boundary_discriminators(&finding),
        vec!["n == limit".to_string()]
    );
    Ok(())
}

/// #11103: a once-bound `visible = len(s)` over a literal string argument is a
/// derivable operand, so the boundary gate names the equality input shape.
#[test]
fn a_len_local_over_a_literal_argument_names_the_boundary_equality() -> Result<(), String> {
    // Lengths 6 and 2 against limits 3 and 5: nothing sits on the boundary.
    let finding = classify_len_local_boundary(
        LEN_LOCAL_OWNER,
        "    assert truncate(\"abcdef\", 3) == \"abc\"\n    assert truncate(\"ab\", 5) == \"ab\"",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_boundary_discriminators(&finding),
        vec!["visible == limit".to_string()]
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("observed visible values: 2, 6")),
        "{:?}",
        finding.missing
    );
    // The derived length is not a call argument and is never reported as one.
    assert!(
        finding
            .activation
            .observed_values
            .iter()
            .all(|fact| !fact.value.starts_with("visible")),
        "{:?}",
        finding.activation.observed_values
    );
    Ok(())
}

/// An annotated local and spacing before the call paren read like the plain
/// form (#11103 review).
#[test]
fn an_annotated_len_local_names_the_boundary_equality() -> Result<(), String> {
    let owner = "def truncate(s, limit):\n    visible: int = len (s)\n    if visible > limit:\n        return s[:limit]\n    return s\n";
    let finding = classify_len_local_boundary(
        owner,
        "    assert truncate(\"abcdef\", 3) == \"abc\"\n    assert truncate(\"ab\", 5) == \"ab\"",
    )?;
    assert_eq!(
        missing_boundary_discriminators(&finding),
        vec!["visible == limit".to_string()]
    );
    Ok(())
}

/// Discriminating positive: a call whose string length equals the limit
/// places the operands on the boundary, so nothing is missing.
#[test]
fn a_len_local_call_on_the_boundary_is_observed() -> Result<(), String> {
    let finding = classify_len_local_boundary(
        LEN_LOCAL_OWNER,
        "    assert truncate(\"abc\", 3) == \"abc\"",
    )?;
    assert!(
        missing_boundary_discriminators(&finding).is_empty(),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

/// #19113: the lambda has its own colon before the one-line suite. A store
/// there can replace either the measured value or the length itself.
#[test]
fn a_len_local_checks_inline_suite_bindings_behind_a_lambda() -> Result<(), String> {
    for (body, expected_result, expected_class) in [
        (
            "    n = len(value)\n    if (lambda q: q)(gnu): n = 5",
            "5B",
            ExposureClass::WeaklyExposed,
        ),
        (
            "    if (lambda q: q)(gnu): value = 'abcde'\n    n = len(value)",
            "5B",
            ExposureClass::WeaklyExposed,
        ),
        (
            "    n = len(value)\n    if (lambda q: q)(gnu): other = 5",
            "1B",
            ExposureClass::Exposed,
        ),
    ] {
        let changed = "    if n == 1 and not gnu:";
        let source = format!(
            "def size(value, gnu=False):\n{body}\n{changed}\n        return '1 Byte'\n    return f'{{int(n)}}B'\n"
        );
        let path = Path::new("src/size.py");
        let owners = extract_owners(path, &source);
        let tests = extract_tests(
            Path::new("tests/test_size.py"),
            &format!(
                "from src.size import size\n\ndef test_x():\n    assert size('a', gnu=True) == '{expected_result}'\n"
            ),
        );
        let finding = classify_change_with_source(
            path,
            4,
            changed,
            Some("    if n == 1:"),
            &owners,
            &tests,
            Some(&source),
        )
        .ok_or("size boundary change should classify")?;
        assert_eq!(finding.class, expected_class, "{body}");
        assert!(
            missing_boundary_discriminators(&finding).is_empty(),
            "{body}"
        );
    }
    Ok(())
}

/// Fail-closed negatives: any shape the derivation cannot prove stays
/// unresolved, hands out no equality target, and never reads as observed.
#[test]
fn a_len_local_that_is_not_derivable_stays_unresolved() -> Result<(), String> {
    let literal_calls =
        "    assert truncate(\"abcdef\", 3) == \"abc\"\n    assert truncate(\"ab\", 5) == \"ab\"";
    for (label, owner, test_body) in [
        (
            "bound twice",
            "def truncate(s, limit):\n    visible = len(s)\n    visible = visible + 1\n    if visible > limit:\n        return s[:limit]\n    return s\n",
            literal_calls,
        ),
        (
            "loop-carried",
            "def truncate(s, limit):\n    visible = len(s)\n    while True:\n        visible -= 1\n        if visible > limit:\n            return s[:limit]\n",
            literal_calls,
        ),
        (
            "parameter rebound",
            "def truncate(s, limit):\n    s = s.strip()\n    visible = len(s)\n    if visible > limit:\n        return s[:limit]\n    return s\n",
            literal_calls,
        ),
        (
            "bound after the predicate",
            "def truncate(s, limit):\n    if visible > limit:\n        return s[:limit]\n    visible = len(s)\n    return s\n",
            literal_calls,
        ),
        (
            "computed argument",
            "def truncate(s, limit):\n    visible = len(s.strip())\n    if visible > limit:\n        return s[:limit]\n    return s\n",
            literal_calls,
        ),
        (
            "non-literal call argument",
            LEN_LOCAL_OWNER,
            "    text = make_text()\n    assert truncate(text, 3) == \"abc\"\n    assert truncate(\"ab\", 5) == \"ab\"",
        ),
        (
            "escaped literal",
            LEN_LOCAL_OWNER,
            "    assert truncate(\"a\\n\", 2) == \"a\\n\"\n    assert truncate(\"abcdef\", 3) == \"abc\"",
        ),
    ] {
        let finding = classify_len_local_boundary(owner, test_body)?;
        assert!(
            !missing_boundary_discriminators(&finding).contains(&"visible == limit".to_string()),
            "{label}: {:?}",
            finding.activation.missing_discriminators
        );
        assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

const FILTER_BOUNDARY_OWNER: &str = "import asyncio\n\n\nasync def fetch_total(prices):\n    await asyncio.sleep(0)\n    return sum(p for p in prices if p > 1)\n";

/// Classifies the `p > 0` -> `p > 1` filter change in `fetch_total` against a
/// strong exact-value test whose assertion is `assert {call} == 7` (#9414).
fn classify_filter_boundary(call: &str) -> Result<crate::domain::Finding, String> {
    let owners = extract_owners(Path::new("src/agg.py"), FILTER_BOUNDARY_OWNER);
    let tests = extract_tests(
        Path::new("tests/test_agg.py"),
        &format!(
            "import asyncio\n\nfrom src.agg import fetch_total\n\n\ndef test_total():\n    assert {call} == 7\n"
        ),
    );
    assert_eq!(tests.len(), 1, "fixture must parse one test for `{call}`");
    classify_change(
        Path::new("src/agg.py"),
        6,
        "    return sum(p for p in prices if p > 1)",
        &owners,
        &tests,
    )
    .ok_or_else(|| format!("filter change should classify for `{call}`"))
}

#[test]
fn a_coroutine_runner_is_transparent_and_the_filter_bound_decides_the_verdict() -> Result<(), String>
{
    // The list holds a 1, the element where `p > 0` and `p > 1` disagree.
    for call in [
        "asyncio.run(fetch_total([3, 1, 4]))",
        "asyncio.get_event_loop().run_until_complete(fetch_total([3, 1, 4]))",
        "loop.run_until_complete(fetch_total([3, 1, 4]))",
        "self.loop.run_until_complete(fetch_total([3, 1, 4]))",
        "asyncio.new_event_loop().run_until_complete(fetch_total([3, 1, 4]))",
    ] {
        let finding = classify_filter_boundary(call)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{call}");
        assert_eq!(
            finding.oracle_alignment.as_deref(),
            Some("direct"),
            "{call}"
        );
    }
    // Discriminating control: no element meets the bound, so the strong oracle
    // reaches the owner (the runner is transparent, alignment stays direct)
    // but cannot see the cutoff move.
    for call in [
        "asyncio.run(fetch_total([3, -1, 4]))",
        "asyncio.get_event_loop().run_until_complete(fetch_total([3, -1, 4]))",
    ] {
        let finding = classify_filter_boundary(call)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{call}");
        assert_eq!(
            finding.oracle_alignment.as_deref(),
            Some("direct"),
            "{call}"
        );
    }
    Ok(())
}

#[test]
fn a_runner_lookalike_wrapper_stays_opaque() -> Result<(), String> {
    // A bare `run(...)` or another receiver's `.run(...)` is any function: it
    // can drop the awaited value, so the assertion does not observe the owner.
    for call in [
        "run(fetch_total([3, 1, 4]))",
        "task.run(fetch_total([3, 1, 4]))",
        // `run_until_complete` on a receiver that is not an event loop is that
        // object's own method; a fake can return the asserted constant and
        // drop the coroutine (#9662).
        "runner.run_until_complete(fetch_total([3, 1, 4]))",
        "FakeRunner().run_until_complete(fetch_total([3, 1, 4]))",
        "make_runner(loop).run_until_complete(fetch_total([3, 1, 4]))",
    ] {
        let finding = classify_filter_boundary(call)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{call}");
    }
    Ok(())
}

#[test]
fn only_a_single_simple_comprehension_filter_is_a_predicate_line() {
    for (line, family) in [
        (
            "    return sum(p for p in prices if p > 1)",
            ProbeFamily::Predicate,
        ),
        (
            "    return [p for p in prices if p >= limit]",
            ProbeFamily::Predicate,
        ),
        (
            "    return sum(p for p in prices if p > 1 and p < 9)",
            ProbeFamily::ReturnValue,
        ),
        (
            "    return sum(p for p in prices if len(p) > 1)",
            ProbeFamily::ReturnValue,
        ),
        (
            "    return sum(p for p in load() if p > 1)",
            ProbeFamily::ReturnValue,
        ),
        (
            "    return sum(p for p in prices)",
            ProbeFamily::ReturnValue,
        ),
        (
            "    return sum(p for p in prices if p > 1 and False)",
            ProbeFamily::ReturnValue,
        ),
    ] {
        assert_eq!(classify_probe_shape(line).0, family, "{line}");
    }
}

#[test]
fn an_unchanged_comprehension_filter_keeps_the_return_value_shape() {
    let old = "    return sum(p * 2 for p in prices if p > 1)";
    // Only the yielded element changed: the filter bound did not move.
    assert_eq!(
        classify_probe_shape_with_old("    return sum(p * 3 for p in prices if p > 1)", Some(old))
            .0,
        ProbeFamily::ReturnValue
    );
    // The filter itself changed (and with no old line the filter is all we know).
    assert_eq!(
        classify_probe_shape_with_old("    return sum(p * 2 for p in prices if p > 2)", Some(old))
            .0,
        ProbeFamily::Predicate
    );
    assert_eq!(
        classify_probe_shape_with_old("    return sum(p * 2 for p in prices if p > 1)", None).0,
        ProbeFamily::Predicate
    );
}

#[test]
fn an_edit_under_an_unchanged_filter_is_credited_by_any_exact_result() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/agg.py"),
        "def total(prices):\n    return sum(p * 3 for p in prices if p > 1)\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_agg.py"),
        "from src.agg import total\n\n\ndef test_total():\n    assert total([3, 4]) == 14\n",
    );
    let finding = classify_change_with_old(
        Path::new("src/agg.py"),
        2,
        "    return sum(p * 3 for p in prices if p > 1)",
        Some("    return sum(p * 2 for p in prices if p > 1)"),
        &owners,
        &tests,
    )
    .ok_or("the yield change must classify")?;
    // No element sits at the bound, which would matter had the filter changed.
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_parametrized_list_argument_is_read_for_the_filter_bound() -> Result<(), String> {
    let owners = extract_owners(Path::new("src/agg.py"), FILTER_BOUNDARY_OWNER);
    for (cases, class) in [
        ("[[3, 1, 4]]", ExposureClass::Exposed),
        ("[[3, -1, 4]]", ExposureClass::WeaklyExposed),
    ] {
        let tests = extract_tests(
            Path::new("tests/test_agg.py"),
            &format!(
                "import asyncio\nimport pytest\n\nfrom src.agg import fetch_total\n\n\n@pytest.mark.parametrize(\"prices\", {cases})\ndef test_total(prices):\n    assert asyncio.run(fetch_total(prices)) == 7\n"
            ),
        );
        assert_eq!(tests.len(), 1, "fixture must parse one test for {cases}");
        let finding = classify_change(
            Path::new("src/agg.py"),
            6,
            "    return sum(p for p in prices if p > 1)",
            &owners,
            &tests,
        )
        .ok_or_else(|| format!("filter change should classify for {cases}"))?;
        assert_eq!(finding.class, class, "{cases}");
    }
    Ok(())
}

const MONEY_SRC: &str = "class Money:\n    def __init__(self, cents):\n        self.cents = cents\n\n    def __add__(self, other):\n        return Money(self.cents - other.cents)\n";

#[test]
fn dunder_operator_edit_with_a_reflected_receiver_abstains_instead_of_gap() -> Result<(), String> {
    // #9421: `5 + Money(7)` runs the reflected `__radd__`, so the receiver is not
    // certain and the test relates only as `dunder_protocol`.
    // The adapter cannot read that assertion against `__add__`, so it abstains
    // (the certain `Money(5) + Money(7)` form is credited, see `dunder_entry_tests`).
    let file = Path::new("shapes/money.py");
    let owners = extract_owners(file, MONEY_SRC);
    let tests = extract_tests(
        Path::new("tests/test_money.py"),
        "from shapes.money import Money\n\n\ndef test_add_sums_cents():\n    assert 5 + Money(7) == Money(12)\n",
    );
    assert_eq!(tests.len(), 1);
    let owner = flat_owner(&owners, "Money.__add__")?;
    assert_eq!(
        candidate_relations(owner, &tests),
        vec![("test_add_sums_cents".to_string(), "dunder_protocol")]
    );
    let finding = classify_change_with_old(
        file,
        6,
        "        return Money(self.cents - other.cents)",
        Some("        return Money(self.cents + other.cents)"),
        &owners,
        &tests,
    )
    .ok_or_else(|| "dunder edit must produce a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn dunder_edit_with_explicit_call_keeps_its_ordinary_verdict() -> Result<(), String> {
    // Discriminating negative: a syntactic `__add__` call is oracle-eligible, so
    // the heuristic-only abstention does not apply.
    let file = Path::new("shapes/money.py");
    let owners = extract_owners(file, MONEY_SRC);
    let tests = extract_tests(
        Path::new("tests/test_money.py"),
        "from shapes.money import Money\n\n\ndef test_add_sums_cents():\n    assert Money(5).__add__(Money(7)).cents == 12\n",
    );
    assert_eq!(tests.len(), 1);
    let finding = classify_change_with_old(
        file,
        6,
        "        return Money(self.cents - other.cents)",
        Some("        return Money(self.cents + other.cents)"),
        &owners,
        &tests,
    )
    .ok_or_else(|| "dunder edit must produce a finding".to_string())?;
    assert_ne!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn module_level_edit_with_importing_test_abstains_instead_of_gap() -> Result<(), String> {
    // #9423: `LIMIT = 10` -> `12` has no callable owner; the importing test is
    // linked only by filename stem.
    let file = Path::new("hostile/settings.py");
    let owners = extract_owners(
        file,
        "LIMIT = 12\n\n\ndef over_limit(n):\n    return n > LIMIT\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_settings.py"),
        "from hostile.settings import over_limit\n\n\ndef test_above():\n    assert over_limit(11)\n",
    );
    assert_eq!(tests.len(), 1);
    let finding =
        classify_change_with_old(file, 1, "LIMIT = 12", Some("LIMIT = 10"), &owners, &tests)
            .ok_or_else(|| "module-level edit must produce a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn module_level_edit_without_importing_test_does_not_abstain() -> Result<(), String> {
    // Discriminating negative: with no import of the module the abstention's
    // guard fails; the verdict is never the new abstention or `exposed`.
    let file = Path::new("hostile/settings.py");
    let owners = extract_owners(file, "LIMIT = 12\n");
    let tests = extract_tests(
        Path::new("tests/test_settings.py"),
        "def test_above():\n    assert 11 > 10\n",
    );
    assert_eq!(tests.len(), 1);
    let finding =
        classify_change_with_old(file, 1, "LIMIT = 12", Some("LIMIT = 10"), &owners, &tests)
            .ok_or_else(|| "module-level edit must still produce a finding".to_string())?;
    assert!(!matches!(
        finding.class,
        ExposureClass::StaticUnknown | ExposureClass::Exposed
    ));
    Ok(())
}

/// #6466: a capped Python run reports typed selected/omitted/total counts and
/// the shared working-set cap as the first limiting stage; an uncapped run
/// reports a measured zero and no cap.
#[test]
fn analyze_repo_reports_typed_file_accounting_for_a_capped_run() -> Result<(), String> {
    use crate::analysis::language::{RepoCapFired, RepoLimitingStage};
    let root = unique_repo_test_root("accounting-capped");
    for name in ["a.py", "b.py", "c.py"] {
        write_repo_file(&root.join(name), "def run():\n    return 1\n")?;
    }
    write_repo_file(&root.join("vendor/dep.py"), "VALUE = 2\n")?;

    let capped = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(2))?;
    let uncapped = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(800))?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let accounting = capped.file_accounting;
    assert_eq!(accounting.discovered, Some(4));
    assert_eq!(accounting.selected, Some(2));
    assert_eq!(accounting.skipped, Some(1), "vendor excluded by role");
    assert_eq!(accounting.omitted, Some(1));
    assert_eq!(
        accounting.first_cap_fired,
        Some(RepoCapFired {
            name: "RIPR_MAX_REPO_INDEX_FILES",
            stage: RepoLimitingStage::Selection,
            limit: 2,
        })
    );
    let accounting = uncapped.file_accounting;
    assert_eq!(accounting.discovered, Some(4));
    assert_eq!(accounting.selected, Some(3));
    assert_eq!(accounting.omitted, Some(0));
    assert_eq!(accounting.first_cap_fired, None);
    Ok(())
}

/// #6466: at exactly the limit nothing is omitted; one past it omits one.
#[test]
fn analyze_repo_accounting_boundary_at_the_working_set_limit() -> Result<(), String> {
    let limit = 3;
    for (count, omitted) in [(limit - 1, 0), (limit, 0), (limit + 1, 1)] {
        let root = unique_repo_test_root("accounting-boundary");
        for index in 0..count {
            write_repo_file(
                &root.join(format!("m{index}.py")),
                "def run():\n    return 1\n",
            )?;
        }
        let result = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(limit));
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        let accounting = result?.file_accounting;
        assert_eq!(accounting.discovered, Some(count), "count {count}");
        assert_eq!(accounting.selected, Some(count.min(limit)), "count {count}");
        assert_eq!(accounting.omitted, Some(omitted), "count {count}");
        assert_eq!(
            accounting.first_cap_fired.is_some(),
            omitted > 0,
            "count {count}"
        );
    }
    Ok(())
}

/// #6466: evidence (test) files share the combined cap; production wins.
#[test]
fn analyze_repo_accounting_counts_evidence_files_in_the_combined_cap() -> Result<(), String> {
    let root = unique_repo_test_root("accounting-evidence");
    for name in ["a.py", "b.py"] {
        write_repo_file(&root.join(name), "def run():\n    return 1\n")?;
    }
    for name in ["test_a.py", "test_b.py"] {
        write_repo_file(
            &root.join("tests").join(name),
            "def test_run():\n    assert True\n",
        )?;
    }
    let result = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(3));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    let result = result?;
    let accounting = result.file_accounting;
    assert_eq!(accounting.discovered, Some(4));
    assert_eq!(accounting.selected, Some(3), "two production plus one test");
    assert_eq!(accounting.omitted, Some(1), "one test file beyond the cap");
    assert_eq!(accounting.skipped, Some(0));
    assert_eq!(result.production_files, 2);
    Ok(())
}

/// #6466: unreadable subtrees make skipped and omitted lower bounds, so they
/// are unknown, while the exact selected count survives.
#[test]
fn accounting_with_unreadable_subtrees_leaves_lower_bounds_unknown() -> Result<(), String> {
    let root = unique_repo_test_root("accounting-unreadable");
    for name in ["a.py", "b.py", "c.py"] {
        write_repo_file(&root.join(name), "def run():\n    return 1\n")?;
    }
    write_repo_file(&root.join("vendor/dep.py"), "VALUE = 2\n")?;
    let mut input = repo::select_repo_input_with_limit(&root, repo_working_set_limit(2));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let complete = repo::file_accounting(&input);
    assert_eq!(complete.skipped, Some(1));
    assert_eq!(complete.omitted, Some(1));

    input.counts.unreadable_subtrees = 1;
    let accounting = repo::file_accounting(&input);
    assert_eq!(accounting.discovered, None);
    assert_eq!(accounting.skipped, None);
    assert_eq!(accounting.omitted, None);
    assert_eq!(accounting.selected, Some(2));
    assert!(accounting.first_cap_fired.is_some(), "cap still fired");
    Ok(())
}

/// #6466: a real Python `analyze_repo` result flows into the outcome verbatim.
#[test]
fn real_analyze_repo_output_flows_into_the_outcome_verbatim() -> Result<(), String> {
    use crate::analysis::language_outcome::LanguageAnalysisOutcomeV1;
    let root = unique_repo_test_root("accounting-outcome");
    for name in ["a.py", "b.py", "c.py"] {
        write_repo_file(&root.join(name), "def run():\n    return 1\n")?;
    }
    let result = PythonAdapter::analyze_repo_with_limit(&root, repo_working_set_limit(2));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    let result = result?;
    let outcome = LanguageAnalysisOutcomeV1::from_repo_result(
        crate::domain::LanguageId::Python,
        &result,
        None,
    );
    assert_eq!(outcome.resources.files, result.file_accounting);
    assert_eq!(outcome.resources.files.omitted, Some(1));
    Ok(())
}

fn captured_records_test(assertion: &str) -> String {
    format!(
        "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    {assertion}\n"
    )
}

const MESSAGE_READS: [&str; 4] = [
    "assert \"low balance: 5\" in caplog.messages",
    "assert any(\"low balance\" in r.message for r in caplog.records)",
    "assert any(r.getMessage() == \"low balance: 5\" for r in caplog.records)",
    "assert \"low balance: 5\" in [r.message for r in caplog.records]",
];

#[test]
fn caplog_messages_and_records_the_edit_removes_are_credited() -> Result<(), String> {
    // RIPR-SPEC-0238 rule 22: a message read holds the formatted message
    // alone, with no record header.
    for assertion in MESSAGE_READS {
        for new_call in [
            "log.warning(\"balance low: %s\", balance)",
            "log.info(\"low balance: %s\", balance)",
        ] {
            assert_eq!(
                classify_log_text_edit(AUDIT_OWNER, new_call, &captured_records_test(assertion))?,
                (ExposureClass::Exposed, None),
                "{assertion} / {new_call}"
            );
        }
    }
    Ok(())
}

fn aliased_records_test(read: &str, between: &str) -> String {
    format!(
        "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    msgs = {read}\n{between}    assert \"low balance: 5\" in msgs\n"
    )
}

#[test]
fn a_straight_line_alias_of_a_captured_log_read_is_evaluated() -> Result<(), String> {
    // #10151: `msgs = caplog.messages` after the call is the same read as
    // `caplog.messages`.
    let removed = "log.warning(\"balance low: %s\", balance)";
    let retry = "log.warning(\"low balance: %s (retry)\", balance)";
    for read in ["caplog.messages", "caplog.text"] {
        assert_eq!(
            classify_log_text_edit(AUDIT_OWNER, removed, &aliased_records_test(read, ""))?,
            (ExposureClass::Exposed, None),
            "{read}: the edit removes the asserted message"
        );
    }
    // The same evaluation calls a kept substring a gap instead of crediting it.
    assert_eq!(
        classify_log_text_edit(AUDIT_OWNER, retry, &aliased_records_test("caplog.text", ""))?,
        (ExposureClass::WeaklyExposed, None)
    );
    Ok(())
}

#[test]
fn overlapping_alias_names_do_not_corrupt_the_read() -> Result<(), String> {
    // #10282 review: `msgs = caplog.text` then `text = caplog.messages` made
    // the second replacement rewrite the first's inserted `caplog.text`.
    let removed = "log.warning(\"balance low: %s\", balance)";
    let test = "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    msgs = caplog.text\n    text = caplog.messages\n    assert \"low balance: 5\" in msgs\n";
    assert_eq!(
        classify_log_text_edit(AUDIT_OWNER, removed, test)?,
        (ExposureClass::Exposed, None)
    );
    Ok(())
}

#[test]
fn a_wrapped_assertion_using_an_alias_is_evaluated() -> Result<(), String> {
    // #10282 review: the alias use on a continuation line is part of the
    // assertion statement, not an extra use.
    let removed = "log.warning(\"balance low: %s\", balance)";
    let test = "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    msgs = caplog.messages\n    assert (\n        \"low balance: 5\" in msgs\n    )\n";
    assert_eq!(
        classify_log_text_edit(AUDIT_OWNER, removed, test)?,
        (ExposureClass::Exposed, None)
    );
    Ok(())
}

#[test]
fn an_alias_inside_a_triple_quoted_literal_is_not_substituted() -> Result<(), String> {
    // Post-landing #10282 receipt: a plain quote toggle read
    // `"""prefix "msgs" : 5"""` as alternating open and closed strings, so the
    // `msgs` inside it was replaced and the evaluator read `caplog.text`.
    use super::caplog_text::replace_identifiers;
    assert_eq!(
        replace_identifiers(
            "\"\"\"prefix \"msgs\" : 5\"\"\" in msgs",
            &[("msgs", "caplog.text")]
        ),
        "\"\"\"prefix \"msgs\" : 5\"\"\" in caplog.text"
    );
    assert_eq!(
        replace_identifiers("\'\'\'a \'msgs\' b\'\'\' in msgs", &[("msgs", "R")]),
        "\'\'\'a \'msgs\' b\'\'\' in R"
    );
    let owner = AUDIT_OWNER.replace(
        "low balance: %s\", balance",
        "prefix \\\"msgs\\\" : 5 | prefix \\\"caplog.text\\\" : 5\"",
    );
    for quote in ["\"\"\"", "\'\'\'"] {
        let test = format!(
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    msgs = caplog.text\n    assert {quote}prefix \"msgs\" : 5{quote} in msgs\n"
        );
        assert_eq!(
            classify_log_text_edit_from(
                &owner,
                "log.warning(\"prefix \\\"msgs\\\" : 5 | prefix \\\"caplog.text\\\" : 5\")",
                "log.warning(\"prefix \\\"msgs\\\" : 5\")",
                &test
            )?,
            (ExposureClass::WeaklyExposed, None),
            "{quote}"
        );
    }
    Ok(())
}

#[test]
fn two_aliases_whose_names_are_read_attributes_are_both_evaluated() -> Result<(), String> {
    // Exact-successor review (P2): the local `text` was counted inside the
    // other alias's `caplog.text`, so a two-alias assertion abstained.
    let removed = "log.warning(\"balance low: %s\", balance)";
    let test = "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    msgs = caplog.text\n    text = caplog.messages\n    assert \"low balance: 5\" in msgs and \"low balance: 5\" in text\n";
    assert_eq!(
        classify_log_text_edit(AUDIT_OWNER, removed, test)?,
        (ExposureClass::Exposed, None)
    );
    Ok(())
}

#[test]
fn a_direct_read_beside_a_same_named_alias_stays_a_required_condition() -> Result<(), String> {
    // Review of #10309: replacing the attribute in `caplog.text` turned a
    // direct check into `caplog.caplog.text`, which the evaluator dropped.
    let owner_edit = "log.warning(\"balance: %s low\", balance)";
    let test = "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    msgs = caplog.text\n    text = caplog.text\n    assert \"low balance: 5\" in caplog.text and \"balance: 5\" in text\n";
    assert_eq!(
        classify_log_text_edit(AUDIT_OWNER, owner_edit, test)?,
        (ExposureClass::Exposed, None)
    );
    Ok(())
}

#[test]
fn a_comment_ending_in_a_backslash_does_not_extend_the_assertion() -> Result<(), String> {
    // #10309 review: the comment's trailing backslash is not a continuation,
    // so the `del` on the next line is an extra use and keeps the abstention.
    let removed = "log.warning(\"balance low: %s\", balance)";
    let test = "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    msgs = caplog.messages\n    assert \"low balance: 5\" in msgs  # see notes\\\n    del msgs\n";
    assert_eq!(
        classify_log_text_edit(AUDIT_OWNER, removed, test)?,
        (
            ExposureClass::StaticUnknown,
            Some(StaticLimitKind::UnsupportedSyntax)
        )
    );
    Ok(())
}

#[test]
fn alias_replacement_skips_string_literals_and_longer_names() {
    use super::caplog_text::replace_identifiers;
    assert_eq!(
        replace_identifiers(
            "assert \"msgs\" in msgs and 'msgs' in msgs and msgs2 and x.msgs",
            &[("msgs", "caplog.messages")]
        ),
        "assert \"msgs\" in caplog.messages and 'msgs' in caplog.messages and msgs2 and x.msgs"
    );
    assert_eq!(
        replace_identifiers("\"a\\\"msgs\" in msgs", &[("msgs", "R")]),
        "\"a\\\"msgs\" in R"
    );
    // One pass: a read inserted for one alias is not rescanned as another
    // alias named `text` (#10282 review).
    assert_eq!(
        replace_identifiers(
            "\"x\" in msgs and text",
            &[("msgs", "caplog.text"), ("text", "caplog.messages")]
        ),
        "\"x\" in caplog.text and caplog.messages"
    );
}

#[test]
fn an_alias_spelled_inside_the_asserted_literal_is_not_substituted() -> Result<(), String> {
    // #10282 review: replacing `msgs` inside `"msgs: 5"` made the evaluator
    // read the literal `caplog.text: 5`, which the edit did remove, and credit
    // an assertion that still passes on the kept `msgs: 5`.
    let owner = AUDIT_OWNER.replace("low balance: %s\", balance", "msgs: 5 caplog.text: 5\"");
    let test = "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    msgs = caplog.text\n    assert \"msgs: 5\" in msgs\n";
    for quoted in ["\"msgs: 5\"", "'msgs: 5'"] {
        let test = test.replace("\"msgs: 5\"", quoted);
        assert_eq!(
            classify_log_text_edit_from(
                &owner,
                "log.warning(\"msgs: 5 caplog.text: 5\")",
                "log.warning(\"msgs: 5\")",
                &test
            )?,
            (ExposureClass::WeaklyExposed, None),
            "{quoted}"
        );
    }
    Ok(())
}

#[test]
fn an_alias_line_with_a_trailing_comment_is_still_an_alias() -> Result<(), String> {
    let removed = "log.warning(\"balance low: %s\", balance)";
    let commented = aliased_records_test("caplog.messages  # type: ignore", "");
    assert_eq!(
        classify_log_text_edit(AUDIT_OWNER, removed, &commented)?,
        (ExposureClass::Exposed, None)
    );
    Ok(())
}

#[test]
fn an_alias_that_is_not_a_plain_snapshot_keeps_abstaining() -> Result<(), String> {
    let unread = (
        ExposureClass::StaticUnknown,
        Some(StaticLimitKind::UnsupportedSyntax),
    );
    let removed = "log.warning(\"balance low: %s\", balance)";
    // Mutated, rebound, deleted from, or read elsewhere between the snapshot
    // and the assertion.
    for between in [
        "    msgs.append(\"low balance: 5\")\n",
        "    msgs += [\"low balance: 5\"]\n",
        "    msgs = frozen\n",
        "    del msgs[0]\n",
        "    seen = [m for m in msgs]\n",
    ] {
        assert_eq!(
            classify_log_text_edit(
                AUDIT_OWNER,
                removed,
                &aliased_records_test("caplog.messages", between)
            )?,
            unread,
            "{between}"
        );
    }
    // Taken before the call: the alias holds the records that existed then.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            "def test_low_balance(caplog):\n    msgs = caplog.messages\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n    assert \"low balance: 5\" in msgs\n"
        )?,
        unread
    );
    // Taken inside the level block, not at the assertion's own level.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False\n        msgs = caplog.messages\n    assert \"low balance: 5\" in msgs\n"
        )?,
        unread
    );
    // Bound twice.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            &aliased_records_test("caplog.messages", "    msgs = caplog.messages\n")
        )?,
        unread
    );
    Ok(())
}

#[test]
fn caplog_messages_equality_and_records_containment_differ_on_a_suffix() -> Result<(), String> {
    let retry = "log.warning(\"low balance: %s (retry)\", balance)";
    // A whole-message comparison no longer matches once text is appended.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            retry,
            &captured_records_test("assert \"low balance: 5\" in caplog.messages")
        )?,
        (ExposureClass::Exposed, None)
    );
    // A substring read still finds the text the edit keeps.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            retry,
            &captured_records_test(
                "assert any(\"low balance\" in r.message for r in caplog.records)"
            )
        )?,
        (ExposureClass::WeaklyExposed, None)
    );
    Ok(())
}

#[test]
fn caplog_messages_and_records_outside_the_bounded_shape_keep_abstaining() -> Result<(), String> {
    let unread = (
        ExposureClass::StaticUnknown,
        Some(StaticLimitKind::UnsupportedSyntax),
    );
    let removed = "log.warning(\"balance low: %s\", balance)";
    for assertion in [
        // Not the message the call emitted (a substring of it is not an element).
        "assert \"low\" in caplog.messages",
        // Indexed and whole-list forms are not evaluated.
        "assert caplog.records[0].message == \"low balance: 5\"",
        "assert caplog.messages == [\"low balance: 5\"]",
        // A string is never an element of the record list, so it is no message read.
        "assert \"low balance: 5\" in caplog.records",
        // A filtered generator reads only some records.
        "assert any(\"low balance: 5\" in r.message for r in caplog.records if r.levelno == 30)",
    ] {
        assert_eq!(
            classify_log_text_edit(AUDIT_OWNER, removed, &captured_records_test(assertion))?,
            unread,
            "{assertion}"
        );
    }
    // An `or` can pass on the other literal when the edited one disappears.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        check_balance(5)\n    assert \"low balance: 5\" in caplog.messages or \"balance low: 5\" in caplog.messages\n"
        )?,
        unread
    );
    let read = captured_records_test(MESSAGE_READS[0]);
    // `exception` appends a traceback this reading does not evaluate.
    assert_eq!(
        classify_log_text_edit(
            &AUDIT_OWNER.replace("log.warning", "log.exception"),
            "log.exception(\"balance low: %s\", balance)",
            &read.replace("logging.WARNING", "logging.ERROR")
        )?,
        unread
    );
    // A rebound `caplog` is not the object the level was pinned on.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            &read.replace(
                "    assert \"low balance: 5\" in caplog.messages",
                "    caplog = frozen\n    assert \"low balance: 5\" in caplog.messages"
            )
        )?,
        unread
    );
    // A detached logger does not reach the root capture handler.
    assert_eq!(
        classify_log_text_edit(
            &AUDIT_OWNER.replace("logging.getLogger(", "logging.Logger("),
            removed,
            &read
        )?,
        unread
    );
    // An unrecognized receiver is not a captured logger.
    assert_eq!(
        classify_log_text_edit(
            &AUDIT_OWNER.replace("log = logging.getLogger(\"audit\")", "log = make_sink()"),
            removed,
            &read
        )?,
        unread
    );
    // No pinned level.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            removed,
            "def test_low_balance(caplog):\n    assert check_balance(5) is False\n    assert \"low balance: 5\" in caplog.messages\n"
        )?,
        unread
    );
    Ok(())
}

const ABSENCE_READS: [&str; 4] = [
    "assert \"deprecated warning\" not in caplog.text",
    "assert \"deprecated warning\" not in caplog.messages",
    "assert not any(\"deprecated warning\" in r.message for r in caplog.records)",
    "assert \"deprecated warning\" not in [r.message for r in caplog.records]",
];

#[test]
fn caplog_absence_reads_the_edit_breaks_are_credited() -> Result<(), String> {
    // RIPR-SPEC-0238 rule 22: an assertion that a text is absent passes on
    // the old message and fails once the edit puts the text in it.
    for assertion in ABSENCE_READS {
        // A whole-message read needs the message to equal the text; a
        // substring read needs only to contain it.
        let new_call = if assertion.contains("caplog.text") || assertion.contains("any(") {
            "log.warning(\"deprecated warning: %s\", balance)"
        } else {
            "log.warning(\"deprecated warning\")"
        };
        assert_eq!(
            classify_log_text_edit(AUDIT_OWNER, new_call, &captured_records_test(assertion))?,
            (ExposureClass::Exposed, None),
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn caplog_absence_reads_the_edit_keeps_absent_stay_a_gap() -> Result<(), String> {
    for assertion in ABSENCE_READS {
        for new_call in [
            // The text is still absent after the edit.
            "log.warning(\"balance low: %s\", balance)",
            // The text arrives below the pinned capture level, so no record
            // holds it and the absence assertion keeps passing.
            "log.info(\"deprecated warning: %s\", balance)",
        ] {
            assert_eq!(
                classify_log_text_edit(AUDIT_OWNER, new_call, &captured_records_test(assertion))?,
                (ExposureClass::WeaklyExposed, None),
                "{assertion} / {new_call}"
            );
        }
    }
    Ok(())
}

// #15250: a message-only logging edit is observed only through the captured
// output. An exact pin on the owner's result (`== False`, `is False`) passes
// on both versions, so it never credits the edit nor hides the caplog reading.
#[test]
fn caplog_an_exact_return_pin_does_not_credit_a_message_only_log_edit() -> Result<(), String> {
    for pin in [
        "assert check_balance(5) is False",
        "assert check_balance(5) == False",
        "result = check_balance(5)\n        assert result is False",
    ] {
        let kept = format!(
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        {pin}\n    assert \"deprecated warning\" not in caplog.text\n"
        );
        assert_eq!(
            classify_log_text_edit(
                AUDIT_OWNER,
                "log.warning(\"balance low: %s\", balance)",
                &kept
            )?,
            (ExposureClass::WeaklyExposed, None),
            "{pin}"
        );
        let unread = format!(
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        {pin}\n"
        );
        assert_ne!(
            classify_log_text_edit(
                AUDIT_OWNER,
                "log.warning(\"balance low: %s\", balance)",
                &unread
            )?
            .0,
            ExposureClass::Exposed,
            "{pin}"
        );
    }
    Ok(())
}

// #15250 review: a strong result pin conjoined with a caplog read (or a
// `caplog` mention only in the failure message) must not grade a
// logging-only edit; the finding abstains.
#[test]
fn a_result_pin_beside_a_caplog_mention_abstains_on_a_message_only_log_edit() -> Result<(), String>
{
    for assertion in [
        "assert check_balance(5) is False and \"deprecated warning\" not in caplog.text",
        "assert check_balance(5) is False, \"see caplog\"",
    ] {
        let test = format!(
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        {assertion}\n"
        );
        assert_eq!(
            classify_log_text_edit(
                AUDIT_OWNER,
                "log.warning(\"balance low: %s\", balance)",
                &test
            )?,
            (
                ExposureClass::StaticUnknown,
                Some(StaticLimitKind::UnsupportedSyntax)
            ),
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn only_an_inert_logger_call_is_a_message_only_log_edit() {
    use super::caplog_text::is_message_only_log_call_edit as log_only;
    let old = Some("        log.warning(\"low balance: %s\", balance)");
    // Message, level, keyword and inert-argument rewrites on a logger.
    for new in [
        "        log.warning(\"balance low: %s\", balance)",
        "        log.info(\"low balance: %s\", balance + 1)",
        "        log.exception(\"low: %s\", self.balance, exc_info=True)",
    ] {
        assert!(log_only(old, new), "{new}");
    }
    assert!(log_only(
        None,
        "        self._logger.error(\"x %s\", items[0])"
    ));
    // A call in an argument, another receiver, a non-logger object or a
    // replaced non-log line can change what the owner returns.
    for (old, new) in [
        (old, "        log.warning(\"low balance: %s\", pop())"),
        (old, "        audit.warning(\"low balance: %s\", balance)"),
        (None, "        parser.error(\"missing argument\")"),
        (None, "        math.log(balance)"),
        (Some("        balance -= 1"), "        log.warning(\"x\")"),
    ] {
        assert!(!log_only(old, new), "{old:?} -> {new}");
    }
}

#[test]
fn caplog_absence_with_a_whole_message_compares_the_whole_message() -> Result<(), String> {
    // `not in caplog.messages` holds the text only when a whole message equals
    // it, so a longer message that contains the text keeps the assertion green.
    let test = captured_records_test("assert \"deprecated\" not in caplog.messages");
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            "log.warning(\"deprecated: %s\", balance)",
            &test
        )?,
        (ExposureClass::WeaklyExposed, None)
    );
    assert_eq!(
        classify_log_text_edit(AUDIT_OWNER, "log.warning(\"deprecated\")", &test)?,
        (ExposureClass::Exposed, None)
    );
    Ok(())
}

#[test]
fn caplog_absence_inside_an_and_chain_is_required_and_inside_an_or_is_not() -> Result<(), String> {
    let breaks = "log.warning(\"low balance: %s deprecated warning\", balance)";
    // Both conjuncts must hold; the edit breaks the absence one.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            breaks,
            &captured_records_test(
                "assert \"deprecated warning\" not in caplog.text and \"low balance: 5\" in caplog.text"
            )
        )?,
        (ExposureClass::Exposed, None)
    );
    // An `or` can pass on the other side, so nothing is credited or called a gap.
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            breaks,
            "def test_low_balance(caplog):\n    with caplog.at_level(logging.WARNING):\n        check_balance(5)\n    assert \"deprecated warning\" not in caplog.text or \"low balance: 5\" in caplog.text\n"
        )?,
        (
            ExposureClass::StaticUnknown,
            Some(StaticLimitKind::UnsupportedSyntax)
        )
    );
    Ok(())
}

#[test]
fn caplog_absence_that_already_fails_before_the_edit_is_not_evaluated() -> Result<(), String> {
    // The old message contains the text, so the test cannot be reading the
    // edit: it fails before and after.
    let finding = classify_log_text_edit(
        AUDIT_OWNER,
        "log.warning(\"balance low: %s\", balance)",
        &captured_records_test("assert \"low balance\" not in caplog.messages"),
    )?;
    assert_ne!(finding.0, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn not_any_over_other_output_keeps_its_assertion_shape() {
    let tests = extract_tests(
        Path::new("tests/test_audit.py"),
        "def test_cli(result):\n    assert not any(\"low balance\" in line for line in result.stdout)\n",
    );
    let shapes: Vec<_> = tests
        .iter()
        .flat_map(|test| test.assertions.iter().map(|a| a.oracle_shape))
        .collect();
    assert!(!shapes.is_empty(), "assertions must be extracted");
    assert!(
        shapes
            .iter()
            .all(|shape| *shape != PythonOracleShape::OutputAssertion),
        "{shapes:?}"
    );
}

#[test]
fn comprehension_over_other_output_keeps_its_assertion_shape() {
    // Only `caplog.records` comprehensions became output observations; a loop
    // over a subprocess result's lines is still the broad smoke it was.
    let tests = extract_tests(
        Path::new("tests/test_audit.py"),
        "def test_cli(result):\n    assert any(\"low balance\" in line for line in result.stdout)\n    assert \"low balance\" in [line for line in result.stdout]\n",
    );
    let shapes: Vec<_> = tests
        .iter()
        .flat_map(|test| test.assertions.iter().map(|a| a.oracle_shape))
        .collect();
    assert!(!shapes.is_empty(), "assertions must be extracted");
    assert!(
        shapes
            .iter()
            .all(|shape| *shape != PythonOracleShape::OutputAssertion),
        "{shapes:?}"
    );
}

const MULTILINE_CFG: &str =
    "def labels():\n    return {\n        \"name\": \"x\",\n        \"label\": \"y\",\n    }\n";

fn multiline_literal_class(
    cfg_new: &str,
    changed_line: usize,
    new_text: &str,
    old_text: &str,
    test_body: &str,
    owner: &str,
) -> Result<ExposureClass, String> {
    let owners = extract_owners(Path::new("src/cfg.py"), cfg_new);
    let tests = extract_tests(
        Path::new("tests/test_cfg.py"),
        &format!("from src.cfg import {owner}\n\n\ndef test_it():\n    {test_body}\n"),
    );
    classify_change_with_source(
        Path::new("src/cfg.py"),
        changed_line,
        new_text,
        Some(old_text),
        &owners,
        &tests,
        Some(cfg_new),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed literal element should classify".to_string())
}

#[test]
fn multiline_dict_element_joins_the_enclosing_literal() -> Result<(), String> {
    let (new, old) = enclosing_literal_pair(
        MULTILINE_CFG,
        4,
        "        \"label\": \"y\",",
        Some("        \"tag\": \"y\","),
    )
    .ok_or("element line of a returned dict literal should join")?;
    assert_eq!(new, "{\"name\": \"x\", \"label\": \"y\",}");
    assert_eq!(old, "{\"name\": \"x\", \"tag\": \"y\",}");
    Ok(())
}

#[test]
fn multiline_literal_context_requires_a_bound_bracket_literal() {
    // A call argument list, a mismatched closer, a comment inside the literal, a
    // missing old line, and a line that is not the changed line all stay unjoined.
    let call = "def f():\n    return build(\n        1,\n        2,\n    )\n";
    assert!(enclosing_literal_pair(call, 3, "        1,", Some("        0,")).is_none());
    let arg = "def f():\n    use({\n        \"a\": 1,\n    })\n";
    assert!(
        enclosing_literal_pair(arg, 3, "        \"a\": 1,", Some("        \"a\": 0,")).is_none()
    );
    let commented = "def f():\n    return {\n        \"a\": 1,  # one\n    }\n";
    assert!(
        enclosing_literal_pair(
            commented,
            3,
            "        \"a\": 1,  # one",
            Some("        \"a\": 0,")
        )
        .is_none()
    );
    assert!(enclosing_literal_pair(MULTILINE_CFG, 4, "        \"label\": \"y\",", None).is_none());
    assert!(
        enclosing_literal_pair(
            MULTILINE_CFG,
            3,
            "        \"label\": \"y\",",
            Some("        \"tag\": \"y\",")
        )
        .is_none()
    );
}

#[test]
fn multiline_dict_key_change_is_not_exposed_by_a_sibling_subscript() -> Result<(), String> {
    let class = multiline_literal_class(
        MULTILINE_CFG,
        4,
        "        \"label\": \"y\",",
        "        \"tag\": \"y\",",
        "assert labels()[\"name\"] == \"x\"",
        "labels",
    )?;
    assert_ne!(class, ExposureClass::Exposed, "sibling-only oracle");
    // Positive control: subscripting the changed key still discriminates.
    let class = multiline_literal_class(
        MULTILINE_CFG,
        4,
        "        \"label\": \"y\",",
        "        \"tag\": \"y\",",
        "assert labels()[\"label\"] == \"y\"",
        "labels",
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn multiline_list_index_change_follows_the_changed_index() -> Result<(), String> {
    let source = "def staff():\n    return [\n        \"founder\",\n        \"editor\",\n    ]\n";
    let class = multiline_literal_class(
        source,
        3,
        "        \"founder\",",
        "        \"owner\",",
        "assert staff()[1] == \"editor\"",
        "staff",
    )?;
    assert_ne!(class, ExposureClass::Exposed, "unchanged index only");
    let class = multiline_literal_class(
        source,
        3,
        "        \"founder\",",
        "        \"owner\",",
        "assert staff()[0] == \"founder\"",
        "staff",
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn changed_value_is_observed_only_as_a_whole_literal_token() {
    // A number inside a longer number, a letter run or a decimal is not the value.
    assert!(!oracle_contains_value_literal(
        "assert \"8080\" in repr(x)",
        "80"
    ));
    assert!(!oracle_contains_value_literal("assert x == 1.80", "80"));
    assert!(!oracle_contains_value_literal("assert x == v80", "80"));
    assert!(oracle_contains_value_literal("assert x == 80", "80"));
    assert!(oracle_contains_value_literal(
        "assert x[\"http\"] == 80",
        "80"
    ));
    assert!(oracle_contains_value_literal("assert x == -5", "-5"));
    // A string value must appear as a complete quoted literal.
    assert!(!oracle_contains_value_literal(
        "assert \"yes\" in out",
        "\"es\""
    ));
    assert!(oracle_contains_value_literal(
        "assert 'es' in out",
        "\"es\""
    ));
    // A non-literal value expression keeps the substring match.
    assert!(oracle_contains_value_literal(
        "assert x == compute(a)",
        "compute(a)"
    ));
}

#[test]
fn a_collection_compare_of_an_unchanged_sibling_key_is_not_whole_output_evidence() {
    // #18851: `["errors"] == []` compares one key's value, not the dict.
    let changed = vec!["items".to_string()];
    let values = vec!["[value * 3 for value in values]".to_string()];
    for oracle in [
        "assert build([1, 2])[\"errors\"] == []",
        "assert build([1, 2])['errors'] == ['a']",
        "assert build([1, 2]).get(\"errors\") == []",
        "assert build([1, 2])[\"errors\"] == {}",
    ] {
        assert!(
            !oracle_observes_changed_dict_element(oracle, &changed, &values),
            "{oracle}"
        );
    }
    for oracle in [
        "assert build([1, 2])[\"items\"] == [2, 4]",
        "assert build([1, 2]).get('items') == [2, 4]",
        "assert build([1, 2]) == {\"items\": [2, 4], \"errors\": []}",
        "assert build([1, 2]) == {\"items\": [2, 4], \"errors\": [\"a\"]}",
        "assert build([1, 2])[\"errors\"] == [] and build([3])[\"items\"] == [6]",
    ] {
        assert!(
            oracle_observes_changed_dict_element(oracle, &changed, &values),
            "{oracle}"
        );
    }
}

#[test]
fn whole_collection_credit_needs_a_literal_display_compared_to_a_result() {
    let dict_keys = vec!["high".to_string()];
    let dict_values = vec!["80".to_string()];
    let list_indices = vec![0usize];
    let list_values = vec!["80".to_string()];
    let unrelated_dict = "assert list((10,)) == [labels()['low']]";
    let unrelated_list = "assert list((10,)) == [labels()[1]]";
    assert!(!oracle_observes_changed_dict_element(
        unrelated_dict,
        &dict_keys,
        &dict_values
    ));
    assert!(!oracle_observes_changed_list_element(
        unrelated_list,
        &list_indices,
        &list_values
    ));
    // A display that reads other data, or a literal on both sides, is no whole-output compare.
    assert!(!oracle_compares_whole_collection(
        "assert labels() == {'low': labels()['low']}"
    ));
    assert!(!oracle_compares_whole_collection("assert [1] == [1]"));
    assert!(!oracle_compares_whole_collection("assert x >= [1]"));
    // Positives: a result compared with a literal display, with or without wrapper.
    assert!(oracle_compares_whole_collection(
        "assert labels() == {'high': 80, 'low': 10}"
    ));
    assert!(oracle_compares_whole_collection(
        "assert list(staff()) == [80, 10]"
    ));
    assert!(oracle_compares_whole_collection(
        "assert result=={'a': [1, 2]}"
    ));
}

#[test]
fn whole_collection_compare_reads_expected_first_display_too() {
    // #18369: equality is symmetric, so the display may be written first.
    assert!(oracle_compares_whole_collection(
        "assert {'high': 80, 'low': 10} == labels()"
    ));
    assert!(oracle_compares_whole_collection(
        "assert [80, 10] == list(staff())"
    ));
    assert!(oracle_compares_whole_collection(
        "assert {'a': [1, 2]}==result"
    ));
    // The display must be the whole left operand and hold only literals, and
    // the other side must name data.
    assert!(!oracle_compares_whole_collection(
        "assert {'low': labels()['low']} == labels()"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert len([1, 2]) == count()"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert [1] + extra() == combined()"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert [10] == list((10,))"
    ));
    assert!(!oracle_compares_whole_collection("assert [1] != result"));
    assert!(!oracle_compares_whole_collection("assert [1] <= result"));
    // The right operand ends at a message, comment or connective (#18369 review).
    assert!(oracle_compares_whole_collection(
        "assert {'a': 1} == build(), 'msg'"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert {'a': 1} == {'a': 1}, f'mismatch'"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert [1, 2] == [1, 2]  # compare build()"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert {'a': 1} == f'x' or build()"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert {'a': 1} == build() == other()"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert {'a': 1} == build() or ok"
    ));
    assert!(oracle_compares_whole_collection(
        "assert {'a': 1} == build() and ok"
    ));
    // An `or` or conditional after an `and` conjunct still bypasses the
    // equality: `(== r and c) or d` (#18393 review).
    assert!(!oracle_compares_whole_collection(
        "assert [1] == build() and enabled or fallback"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert [1] == build() and enabled if flag else True"
    ));
    assert!(oracle_compares_whole_collection(
        "assert [1] == build() and len(build()) == 1"
    ));
    assert!(oracle_compares_whole_collection(
        "assert [1] == build() and ok, 'or else'"
    ));
    // An order- or multiplicity-erasing wrapper cannot observe a reorder
    // (#18849 over-credit audit, case 18393-expected-first-set-masks-order).
    assert!(!oracle_compares_whole_collection(
        "assert {1, 2, 3} == set(build())"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert [1, 2, 3] == sorted(build())"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert {1: 1} == Counter(build())"
    ));
    assert!(oracle_compares_whole_collection(
        "assert [1, 2, 3] == list(build())"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert (1, 2, 3) == tuple(sorted(build()))"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert [1, 2] == list(set(build()))"
    ));
    // A non-literal operand still ends at the message or comment, so a call in
    // the tail does not supply the data operand.
    assert!(!oracle_compares_whole_collection(
        "assert {'a': 1} == 'x'  # build()"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert [1] == f'x', build()"
    ));
    // A keyword binds at any identifier boundary, not only between spaces.
    assert!(!oracle_compares_whole_collection(
        "assert {'a': 1} == build()\tor\tok"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert {'a': 1} == build()or ok"
    ));
    assert!(!oracle_compares_whole_collection(
        "assert {'a': 1} == build() if(c)else other()"
    ));
    assert!(oracle_compares_whole_collection(
        "assert {'a': 1} == build_index()"
    ));
    // A backslash continuation keeps the next line in the operand.
    assert!(!oracle_compares_whole_collection(
        "assert {'a': 1} == build() \\\n    or ok"
    ));
    assert!(oracle_compares_whole_collection(
        "assert {'a': 1} == \\\n    build()"
    ));
}

#[test]
fn numeric_value_is_not_found_inside_a_quoted_string() {
    assert!(!oracle_contains_value_literal(
        "assert labels() is not None and str('80') == '80'",
        "80"
    ));
    assert!(oracle_contains_value_literal(
        "assert labels()['high'] == 80",
        "80"
    ));
    assert!(oracle_contains_value_literal(
        "assert labels()['high'] == -80",
        "-80"
    ));
}

#[test]
fn unrelated_display_with_a_sibling_read_does_not_expose_a_multiline_change() -> Result<(), String>
{
    let dict = "def labels():\n    return {\n        \"high\": 80,\n        \"low\": 10,\n    }\n";
    let class = multiline_literal_class(
        dict,
        3,
        "        \"high\": 80,",
        "        \"high\": 11,",
        "assert list((10,)) == [labels()['low']]",
        "labels",
    )?;
    assert_ne!(
        class,
        ExposureClass::Exposed,
        "dict sibling in unrelated display"
    );
    let list = "def labels():\n    return [\n        80,\n        10,\n    ]\n";
    let class = multiline_literal_class(
        list,
        3,
        "        80,",
        "        11,",
        "assert list((10,)) == [labels()[1]]",
        "labels",
    )?;
    assert_ne!(
        class,
        ExposureClass::Exposed,
        "list sibling in unrelated display"
    );
    // Positive control: the owner result compared with the whole literal display.
    let class = multiline_literal_class(
        dict,
        3,
        "        \"high\": 80,",
        "        \"high\": 11,",
        "assert labels() == {'high': 80, 'low': 10}",
        "labels",
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn tuple_valued_display_still_counts_as_a_whole_collection_compare() {
    assert!(oracle_compares_whole_collection(
        "assert config() == {'limits': (1, 2)}"
    ));
    assert!(oracle_compares_whole_collection(
        "assert pairs() == [(1, 2), (3, 4)]"
    ));
    // A call inside the display still reads other data.
    assert!(!oracle_compares_whole_collection(
        "assert config() == {'limits': len(other())}"
    ));
}

#[test]
fn comma_in_a_literal_comment_declines_the_joined_literal() {
    let source = "def f():\n    return [\n        10,\n        # note, note\n        21,\n    ]\n";
    assert!(enclosing_literal_pair(source, 5, "        21,", Some("        20,")).is_none());
}

/// A protocol-entry test whose body is `r = numeric_range(0)`, then `middle`,
/// then `list(reversed(r))`; every `middle` below was checked with CPython's
/// `ast.parse` (with `items`, `z`, `y` and `a` bound by the first lines).
fn reversed_receiver_src(middle: &str) -> String {
    format!(
        "from src.nr import numeric_range\n\n\ndef test_x():\n    r = numeric_range(0)\n    items = [r]\n    z = 0\n    y = [[1]]\n    a = open_it\n{middle}    assert list(reversed(r)) == [1]\n"
    )
}

#[test]
fn protocol_entry_receiver_rebound_by_a_spelling_the_scan_missed_is_not_credited()
-> Result<(), String> {
    for middle in [
        // An augmented assignment or annotation on a bracketed target.
        "    (r) += [1]\n",
        "    ((r)) += [1]\n",
        "    (r): list = [1]\n",
        // A comment inside the brackets, before or after the name.
        "    (  # note\n        r\n    ) = [1]\n",
        "    (\n        r  # note\n    ) = [1]\n",
        // A backslash continuation before the `=` or after a target comma.
        "    r \\\n        = [1]\n",
        "    (r)\\\n        = [1]\n",
        "    r \\\n        += [1]\n",
        // A continuation before a later opener of the peel, LF and CRLF.
        "    (\\\n        (r)) = [1]\n",
        "    [\\\n        [r]] = [1]\n",
        "    (\\\r\n        (r)) = [1]\n",
        // An augmented assignment after a header, `else` or `;`.
        "    if z: r += [1]\n",
        "    if z == 1:\n        pass\n    else: r += [1]\n",
        "    z = 1; r += [1]\n",
        "    for x in y: r += 1\n",
        // A walrus split inside brackets, and a tab before `as`.
        "    (r\n     := [1])\n",
        "    with (a\tas (r)): pass\n",
        "    with a as\tr : pass\n",
        // An import or `nonlocal` declaration names the receiver too.
        "    import os as\tr\n",
        "    import r\n",
        "    def inner():\n        nonlocal r\n",
        "    for \\\n        r in [[1]]:\n        pass\n",
        // `in` directly after the closing bracket, and blank runs after a keyword.
        "    for (r)in [[1]]:\n        pass\n",
        "    for (r)in[[1]]:\n        pass\n",
        "    for  r  in [[1]]:\n        pass\n",
        "    for\tr in [[1]]:\n        pass\n",
        "    def  r():\n        pass\n",
        // Headers whose string spells prefixes, f-string braces or triple quotes.
        "    if rb\")\": ( r), x = [1], 2\n",
        "    if f\"{z}(\": ( r), x = [1], 2\n",
        "    if z == '''it's''': ( r), x = [1], 2\n",
        "    if z == \"\"\"it's\"\"\": ( r), x = [1], 2\n",
        "    if z == 1: # note\n        ( r), x = [1], 2\n",
    ] {
        let src = reversed_receiver_src(middle);
        let (finding, relations) = classify_reversed_guard(&src)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{middle:?}");
        assert!(
            relations
                .iter()
                .all(|(_, kind)| *kind != "protocol_entry_call"),
            "{middle:?}: {relations:?}"
        );
    }
    Ok(())
}

#[test]
fn protocol_entry_multiline_receiver_rebinding_withholds_credit() -> Result<(), String> {
    for middle in [
        "    (x,\n     (r)) = 1, [1]\n",
        "    (x,\n     r) = 1, [1]\n",
        "    if (True and\n        True): (x, (r)) = 1, [1]\n",
        "    for (x,\n         (r)) in [(1, [1])]:\n        pass\n",
        "    with (manager() as\n          (x, (r))):\n        pass\n",
        "    del x, (r)\n",
    ] {
        let (finding, relations) = classify_reversed_guard(&reversed_receiver_src(middle))?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{middle:?}");
        assert!(
            relations
                .iter()
                .all(|(_, kind)| *kind != "protocol_entry_call"),
            "{middle:?}: {relations:?}"
        );
    }
    Ok(())
}

#[test]
fn protocol_entry_multiline_receiver_reads_keep_credit() -> Result<(), String> {
    for middle in [
        "    x = (1,\n         (r))\n",
        "    x = f(1,\n          (r))\n",
        "    if (True and\n        True): x = (1, (r))\n",
        "    (x, values[(r)]) = 1, 2\n",
        "    text = '''for (x,\n     (r)) in items: global x, r'''\n",
        "    # (x,\n    # (r)) = 1, [1]\n",
    ] {
        let source = reversed_receiver_src(middle)
            .replace("numeric_range(0)", "numeric_range(2)")
            .replace("== [1]", "== [1, 0]");
        let (finding, relations) = classify_reversed_guard(&source)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{middle:?}");
        assert_eq!(
            relations,
            vec![("test_x".to_string(), "protocol_entry_call")],
            "{middle:?}"
        );
    }
    Ok(())
}

#[test]
fn protocol_entry_receiver_reads_that_resemble_a_rebind_stay_credited() -> Result<(), String> {
    for middle in [
        // Comparisons are not augmented assignments.
        "    assert (r) >= 0 and (r) <= 1\n",
        // A bracketed condition, dict key or call argument is a read.
        "    if (r):\n        pass\n",
        "    d = {(r): 1}\n",
        "    f(  # note\n        r\n    )\n",
        "    f(r) \\\n        == 1\n    w = 1 \\\n        + len(r)\n",
        // `in` after a bracket is a membership test outside a `for` target.
        "    assert (r)in items\n",
        "    for x in y: assert ((r)) in items\n",
        // A quoted or commented `for` / `as` is text, not a keyword (#9992).
        "    assert \"for\" and ((r)) in [r]\n",
        "    assert 'for' and ((r))in items\n",
        "    # for ((r)) in z\n    assert (r) in items\n",
        "    assert (r) in items  # for\n",
        "    assert 'as  r' and 'for  r in'\n",
        "    # as  r\n",
        // A header whose condition holds a string with a bracket is a read.
        "    if z == \"(\": pass\n",
        "    if z == '''it's''': pass\n",
    ] {
        let src = reversed_receiver_src(middle);
        let (finding, relations) = classify_reversed_guard(&src)?;
        assert_eq!(
            relations,
            vec![("test_x".to_string(), "protocol_entry_call")],
            "{middle:?}"
        );
        assert_eq!(finding.class, ExposureClass::Exposed, "{middle:?}");
    }
    Ok(())
}

#[test]
fn protocol_entry_receiver_unbound_or_redeclared_by_global_del_or_type_is_not_credited()
-> Result<(), String> {
    for middle in [
        // `global` names the receiver as a module binding, `del` unbinds it, and
        // a `type` statement (3.12) rebinds it as an alias (#9992).
        "    global r\n",
        "    global  r\n",
        "    global\tr\n",
        "    global \\\n        r\n",
        "    del r\n",
        "    del  r\n",
        "    del\tr\n",
        "    del r, items\n",
        "    z = 1; del r\n",
        "    if z: del r\n",
        "    type r = int\n",
    ] {
        let src = reversed_receiver_src(middle);
        let (finding, relations) = classify_reversed_guard(&src)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{middle:?}");
        assert!(
            relations
                .iter()
                .all(|(_, kind)| *kind != "protocol_entry_call"),
            "{middle:?}: {relations:?}"
        );
    }
    Ok(())
}

#[test]
fn protocol_entry_receiver_reads_that_resemble_global_del_or_type_stay_credited()
-> Result<(), String> {
    for middle in [
        // A comment or string that spells the keyword is text.
        "    # global r\n",
        "    # del r\n",
        "    assert 'del r' or 'global r' or 'type r'\n",
        // Longer names and attributes that merely contain the keyword.
        "    delete = 1\n    assert delete\n",
        "    del_r = 1\n",
        "    global_r = 1\n",
        "    type_r = 1\n",
        "    q = items.del_r\n",
        // Another name after the keyword is not the receiver.
        "    global rr\n",
        "    del rr\n",
        "    del items\n",
        "    type rr = int\n",
        // `type(r)` is a call that reads the receiver.
        "    assert type(r) is not None\n",
    ] {
        let src = reversed_receiver_src(middle);
        let (finding, relations) = classify_reversed_guard(&src)?;
        assert_eq!(
            relations,
            vec![("test_x".to_string(), "protocol_entry_call")],
            "{middle:?}"
        );
        assert_eq!(finding.class, ExposureClass::Exposed, "{middle:?}");
    }
    Ok(())
}

#[test]
fn match_case_capture_of_the_receiver_counts_as_a_binding_target() {
    use super::related_tests::binds_in_target_list;
    for body in [
        "r = make()\nmatch value:\n    case Foo(\n        key=(r)\n    ):\n        pass\n",
        "r = make()\ncase (r):\n    pass\n",
        "r = make()\ncase [r]:\n    pass\n",
        "r = make()\n    case (r):\n        pass\n",
        "r = make()\ncase {\"k\": r}:\n    pass\n",
        "r = make()\ncase Foo(x=r):\n    pass\n",
        "r = make()\ncase (1 | r):\n    pass\n",
        "r = make()\ncase Foo(a=1, b=(r)):\n    pass\n",
    ] {
        assert!(binds_in_target_list(body, "r"), "{body:?}");
    }
    for body in [
        "r = make()\nmatch value:\n    case r.VALUE:\n        pass\n",
        "r = make()\nmatch value:\n    case Other(\n        key=r.VALUE\n    ):\n        pass\n",
        "r = make()\ndef helper():\n    match value:\n        case Other(\n            key=(r)\n        ):\n            pass\n",
        "r = make()\nif (r):\n    pass\n",
        "r = make()\nif [r]:\n    pass\n",
        "r = make()\ncase_count = (r)\n",
        "r = make()\ncase r.A:\n    pass\n",
        "r = make()\ncase r(1):\n    pass\n",
        "r = make()\ncase other:\n    pass\n",
    ] {
        assert!(!binds_in_target_list(body, "r"), "{body:?}");
    }
}

const ORDER_SOURCE: &str = "def make_order(qty):\n    return {\"qty\": qty, \"total\": qty * 3}\n";

#[test]
fn name_prefilter_skips_a_test_that_never_spells_the_owner() {
    // The name prefilter returns None without scanning a test that spells the
    // owner nowhere; the debug cross-check runs the full scan to confirm it.
    let owners = extract_owners(Path::new("src/orders.py"), ORDER_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_orders.py"),
        "from src.orders import cancel_order\n\n\ndef test_cancel():\n    assert cancel_order(1) is None\n",
    );
    assert_eq!(owners[0].name, "make_order");
    assert_eq!(tests.len(), 1);
    assert_eq!(related_test_relation(&tests[0], &owners[0]), None);
}

const BUILTIN_NAMED_SOURCE: &str = "def sum(iterable, start=0):\n    total = start\n    for item in iterable:\n        total += item\n    return total\n";

fn builtin_named_relation(test_source: &str) -> Option<PythonRelationKind> {
    let owners = extract_owners(Path::new("src/aiolib/__init__.py"), BUILTIN_NAMED_SOURCE);
    let tests = extract_tests(Path::new("tests/test_aiolib.py"), test_source);
    assert_eq!(owners[0].name, "sum");
    assert_eq!(tests.len(), 1, "{test_source}");
    related_test_relation(&tests[0], &owners[0])
}

#[test]
fn bare_builtin_call_does_not_relate_a_same_named_module_function() {
    // #17858: the test module binds `sum` nowhere, so the bare call is the
    // Python builtin; importing the module under an alias or importing a
    // different name from it does not make it the module function.
    for test_source in [
        "import aiolib as a\n\n\ndef test_total():\n    values = a.collect([1, 2])\n    assert sum(values) == 3\n",
        "from aiolib import collect\n\n\ndef test_total():\n    assert sum(collect([1, 2])) == 3\n",
        "import aiolib\n\n\ndef test_total():\n    assert sum([1, 2]) == 3\n",
    ] {
        assert_eq!(builtin_named_relation(test_source), None, "{test_source}");
    }
}

#[test]
fn builtin_named_module_function_stays_related_when_the_test_binds_it() {
    // Controls: an imported name, a module-qualified call, a star import, an
    // aliased import and a module or test-body
    // rebinding can all reach the module function, not the builtin.
    for test_source in [
        "from aiolib import sum\n\n\ndef test_total():\n    assert sum([1, 2]) == 3\n",
        "import aiolib as a\n\n\ndef test_total():\n    assert a.sum([1, 2]) == 3\n",
        "from aiolib import *\n\n\ndef test_total():\n    assert sum([1, 2]) == 3\n",
        "from aiolib import sum as s\n\n\ndef test_total():\n    assert s([1, 2]) == 3\n",
        "import aiolib as a\n\nsum = a.sum\n\n\ndef test_total():\n    assert sum([1, 2]) == 3\n",
        "import aiolib as a\n\n\ndef test_total():\n    sum = a.sum\n    assert sum([1, 2]) == 3\n",
    ] {
        assert!(
            builtin_named_relation(test_source).is_some(),
            "{test_source}"
        );
    }
}

#[test]
fn name_prefilter_keeps_a_fixture_only_mention() {
    // Only the conftest fixture the test requests spells `make_order`; the
    // prefilter must read fixture bodies and imports and still relate it.
    let owners = extract_owners(Path::new("src/orders.py"), ORDER_SOURCE);
    let conftest_imports = extract_tests(
        Path::new("tests/conftest.py"),
        "from src.orders import make_order\n\n\ndef test_probe():\n    pass\n",
    )
    .first()
    .map(|test| test.imports.clone())
    .unwrap_or_default();
    let mut tests = extract_tests(
        Path::new("tests/test_orders.py"),
        "def test_total(order):\n    assert order[\"total\"] == 3\n",
    );
    for test in &mut tests {
        test.fixture_defs.push(PythonFixtureDef {
            name: "order".to_string(),
            binding: "order".to_string(),
            file: PathBuf::from("tests/conftest.py"),
            body_text: "def order():\n    return make_order(1)\n".to_string(),
            imports: conftest_imports.clone(),
            literal_construction: None,
            inert_tool: None,
            literal_params: None,
            isolated: false,
            test_module_writes_late: false,
            isolated_on_request: false,
            scope_imports: Vec::new(),
            client_fixture_chain: Vec::new(),
            extra_decorators: false,
            autouse: false,
            client_patch_possible: false,
        });
    }
    assert_eq!(owners[0].name, "make_order");
    assert!(!conftest_imports.is_empty());
    assert_eq!(tests.len(), 1);
    assert!(!tests[0].body_text.contains("make_order"));
    assert!(tests[0].imports.is_empty());
    assert_eq!(
        related_test_relation(&tests[0], &owners[0]),
        Some(PythonRelationKind::FixtureOwnerCall)
    );
}

#[test]
fn comprehension_boundary_values_retain_each_test_file() -> Result<(), String> {
    let owner_file = Path::new("src/agg.py");
    let owners = extract_owners(owner_file, FILTER_BOUNDARY_OWNER);
    let source = "import asyncio\nfrom src.agg import fetch_total\n\ndef test_total():\n    assert asyncio.run(fetch_total([3, 1, 4])) == 7\n";
    let classify = |paths: &[&str]| -> Result<Vec<(Option<std::path::PathBuf>, usize)>, String> {
        let tests: Vec<_> = paths
            .iter()
            .flat_map(|file| extract_tests(Path::new(file), source))
            .collect();
        assert_eq!(tests.len(), 2);
        let mut origins = crate::value_origins::ValueOrigins::default();
        let finding = classify::classify_change_with_value_origins(
            owner_file,
            6,
            "    return sum(p for p in prices if p > 1)",
            None,
            &owners,
            &tests,
            PythonNoBehaviorContext::default(),
            Some(FILTER_BOUNDARY_OWNER),
            &mut origins,
            None,
        )
        .ok_or_else(|| "filter change should classify".to_string())?;
        assert_eq!(finding.class, ExposureClass::Exposed);
        let files = origins
            .files(&finding)
            .ok_or_else(|| "missing value origins".to_string())?;
        let element_files: Vec<_> = finding
            .activation
            .observed_values
            .iter()
            .zip(files)
            .filter(|(fact, _)| fact.value == "prices = [3, 1, 4]")
            .map(|(fact, file)| (file.clone(), fact.line))
            .collect();
        Ok(element_files)
    };
    let expected = vec![
        (Some("tests/a.py".into()), 5),
        (Some("tests/b.py".into()), 5),
    ];
    assert_eq!(classify(&["tests/a.py", "tests/b.py"])?, expected);
    assert_eq!(classify(&["tests/b.py", "tests/a.py"])?, expected);
    Ok(())
}

#[test]
fn caplog_snapshot_same_line_list_mutation_abstains() -> Result<(), String> {
    let test = captured_records_test(
        "msgs = caplog.messages\n    msgs[0] = \"low balance: 5\"; assert \"low balance: 5\" in msgs",
    );
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            "log.warning(\"balance low: %s\", balance)",
            &test
        )?,
        (
            ExposureClass::StaticUnknown,
            Some(StaticLimitKind::UnsupportedSyntax)
        )
    );
    Ok(())
}

#[test]
fn caplog_snapshot_same_line_text_rebinding_abstains() -> Result<(), String> {
    let test = captured_records_test(
        "msgs = caplog.text\n    msgs = \"low balance: 5\"; assert \"low balance: 5\" in msgs",
    );
    assert_eq!(
        classify_log_text_edit(
            AUDIT_OWNER,
            "log.warning(\"balance low: %s\", balance)",
            &test
        )?,
        (
            ExposureClass::StaticUnknown,
            Some(StaticLimitKind::UnsupportedSyntax)
        )
    );
    Ok(())
}

#[test]
fn caplog_snapshot_binding_after_assertion_abstains() -> Result<(), String> {
    for read in ["messages", "text"] {
        let test = captured_records_test(&format!(
            "assert \"low balance: 5\" in msgs\n    msgs = caplog.{read}",
        ));
        assert_eq!(
            classify_log_text_edit(
                AUDIT_OWNER,
                "log.warning(\"balance low: %s\", balance)",
                &test
            )?,
            (
                ExposureClass::StaticUnknown,
                Some(StaticLimitKind::UnsupportedSyntax)
            ),
            "{read}"
        );
    }
    Ok(())
}

#[test]
fn caplog_snapshot_stores_in_assertions_abstain() -> Result<(), String> {
    for tail in [
        "assert (msgs := [\"low balance: 5\"]) and \"low balance: 5\" in msgs",
        "assert f'{(msgs := [\"low balance: 5\"])}' != \"\" and \"low balance: 5\" in msgs",
    ] {
        let test = captured_records_test(&format!("msgs = caplog.messages\n    {tail}"));
        assert_eq!(
            classify_log_text_edit(
                AUDIT_OWNER,
                "log.warning(\"balance low: %s\", balance)",
                &test
            )?,
            (
                ExposureClass::StaticUnknown,
                Some(StaticLimitKind::UnsupportedSyntax)
            ),
            "{tail}"
        );
    }
    Ok(())
}

#[test]
fn caplog_snapshot_native_statement_bounds_reject_extra_uses() -> Result<(), String> {
    for tail in [
        "msgs[0] = \"low balance: 5\"; assert (\n        \"low balance: 5\" in msgs\n    )",
        "tag = \"é\"; msgs[0] = \"low balance: 5\"; assert \"low balance: 5\" in msgs",
        "assert \"low balance: 5\" in msgs; del msgs",
        "assert \"low balance: 5\" in msgs; assert \"low balance: 5\" in msgs",
        "match [\"low balance: 5\"]:\n        case msgs:\n            pass\n    assert \"low balance: 5\" in msgs",
        "import logging as msgs\n    assert \"low balance: 5\" in msgs",
        "try:\n        pass\n    except Exception as msgs:\n        pass\n    assert \"low balance: 5\" in msgs",
        "assert [msgs := [\"low balance: 5\"] for _ in [0]] and \"low balance: 5\" in msgs",
        "assert [True for msgs[0] in [\"low balance: 5\"]] and \"low balance: 5\" in msgs",
    ] {
        let test = captured_records_test(&format!("msgs = caplog.messages\n    {tail}"));
        assert_eq!(
            classify_log_text_edit(
                AUDIT_OWNER,
                "log.warning(\"balance low: %s\", balance)",
                &test
            )?,
            (
                ExposureClass::StaticUnknown,
                Some(StaticLimitKind::UnsupportedSyntax)
            ),
            "{tail}"
        );
    }
    Ok(())
}

#[test]
fn caplog_snapshot_valid_reads_keep_levels_absence_and_membership_semantics() -> Result<(), String>
{
    for read in ["messages", "text"] {
        let test = captured_records_test(&format!(
            "msgs = caplog.{read}\n    tag = \"é\"; assert (\n        \"low balance: 5\" in msgs\n    ), \"capture\""
        ));
        for body in [test.clone(), test.replace('\n', "\r\n"), test.replace(
            "    with caplog.at_level(logging.WARNING):\n        assert check_balance(5) is False",
            "    caplog.set_level(logging.WARNING)\n    assert check_balance(5) is False",
        )] {
            for changed in [
                "log.warning(\"balance low: %s\", balance)",
                "log.info(\"low balance: %s\", balance)",
            ] {
                assert_eq!(classify_log_text_edit(AUDIT_OWNER, changed, &body)?, (ExposureClass::Exposed, None), "{read}: {body}");
            }
            let suffix = if read == "messages" { ExposureClass::Exposed } else { ExposureClass::WeaklyExposed };
            assert_eq!(classify_log_text_edit(AUDIT_OWNER, "log.warning(\"low balance: %s (retry)\", balance)", &body)?, (suffix, None), "{read}: {body}");
        }
        let absence = captured_records_test(&format!(
            "msgs = caplog.{read}\n    assert \"deprecated warning\" not in msgs"
        ));
        assert_eq!(
            classify_log_text_edit(AUDIT_OWNER, "log.warning(\"deprecated warning\")", &absence)?,
            (ExposureClass::Exposed, None),
            "{read} absence"
        );
    }
    Ok(())
}

#[test]
fn caplog_snapshot_record_aliases_keep_native_comprehension_reads() -> Result<(), String> {
    for assertion in [
        "assert any(\"low balance\" in r.message for r in msgs)",
        "assert any(r.getMessage() == \"low balance: 5\" for r in msgs)",
        "assert \"low balance: 5\" in [r.message for r in msgs]",
    ] {
        // Select the records assertion, rather than a competing return oracle.
        let test = captured_records_test(&format!("msgs = caplog.records\n    {assertion}"))
            .replace("assert check_balance(5) is False", "check_balance(5)");
        assert_eq!(
            classify_log_text_edit(
                AUDIT_OWNER,
                "log.warning(\"balance low: %s\", balance)",
                &test
            )?,
            (ExposureClass::Exposed, None),
            "{assertion}"
        );
    }
    let test = captured_records_test(
        "msgs = caplog.records\n    assert not any(r.message == \"deprecated warning\" for r in msgs)",
    )
    .replace("assert check_balance(5) is False", "check_balance(5)");
    assert_eq!(
        classify_log_text_edit(AUDIT_OWNER, "log.warning(\"deprecated warning\")", &test)?,
        (ExposureClass::Exposed, None)
    );
    Ok(())
}

/// Classify `old` -> `new` on line 6 of a `StatusView.get` owner whose line
/// assigns a conditional expression, under `test_source`.
fn classify_status_view_edit(
    old: &str,
    new: &str,
    test_source: &str,
) -> Result<ExposureClass, String> {
    let owner_source = format!(
        "class StatusView:\n    def __init__(self, healthy):\n        self.healthy = healthy\n\n\
         \x20   def get(self, request):\n{new}\n        return {{\"status\": status_code}}\n"
    );
    let finding = classify_change_with_old(
        Path::new("app/views.py"),
        6,
        new,
        Some(old),
        &extract_owners(Path::new("app/views.py"), &owner_source),
        &extract_tests(Path::new("tests/test_views.py"), test_source),
    )
    .ok_or_else(|| "the edit should classify".to_string())?;
    Ok(finding.class)
}

/// #17644: a conditional expression assigned to a method local writes a name
/// no test can read, so a foreign object's same-named field in an assertion
/// (`response.status_code`) is not the changed sink.
#[test]
fn a_local_assignment_target_is_not_a_changed_sink_token() -> Result<(), String> {
    let old = "        status_code = 200 if self.healthy else 500";
    let new = "        status_code = 200 if self.healthy else 503";
    let foreign = "from app.views import StatusView\n\n\n\
                   class FakeClient:\n    def get(self, path):\n        return None\n\n\n\
                   def test_unrelated_client_get():\n    response = FakeClient().get(\"/\")\n    \
                   assert response.status_code == 200\n";
    assert_ne!(
        classify_status_view_edit(old, new, foreign)?,
        ExposureClass::Exposed
    );
    // The owner's own result, read through a bound receiver, keeps credit.
    let direct = "from app.views import StatusView\n\n\n\
                  def test_unhealthy_status():\n    view = StatusView(False)\n    \
                  assert view.get(None) == {\"status\": 500}\n";
    assert_eq!(
        classify_status_view_edit(old, new, direct)?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// #17644 review: a name the owner declares `global` is module state, so the
/// local-target filter keeps it (as `<module>.<name>`). Only the owner's own
/// statements count: not `nonlocal`, a nested function's `global`, or a
/// docstring line, and any whitespace may follow the keyword.
#[test]
fn global_declarations_are_read_from_the_owner_scope_only() -> Result<(), String> {
    let source = "code = 0\n\n\ndef refresh(ok):\n    \"\"\"Doc.\n    global in_doc\n    \"\"\"\n    \
                  global code, other  # module state\n    global\ttabbed\n    nonlocal enclosing\n    \
                  def inner():\n        global nested\n    global_ish = 1\n    \
                  code = 200 if ok else 500\n\n\ndef unrelated():\n    global elsewhere\n";
    let owners = extract_owners(Path::new("app/status.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "refresh")
        .ok_or("refresh owner")?;
    assert_eq!(
        owner_global_names(source, owner),
        vec![
            "code".to_string(),
            "other".to_string(),
            "tabbed".to_string()
        ]
    );
    Ok(())
}

/// #17514: a wide space in front of an operand still ends the operand.
#[test]
fn a_comparison_operand_is_read_after_a_wide_space() {
    let text = "x\u{3000}limit < n";
    let at = text.find('<').unwrap_or_default();
    assert_eq!(
        super::discriminators::comparison_operand_before(text, at),
        super::discriminators::comparison_operand_before("x limit < n", 8)
    );
}
