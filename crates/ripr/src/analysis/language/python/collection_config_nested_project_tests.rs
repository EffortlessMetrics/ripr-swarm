#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! End-to-end checks for nested Python projects and pytest `testpaths` (#21908).

use super::bounded_read::PythonDiffWalkLimits;
use super::collection_config_tests::controls_of;
use super::*;
use crate::analysis::AnalysisOptions;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::domain::ExposureClass;
use std::path::{Path, PathBuf};

const ROOT_PYPROJECT: &str = "[project]\nname = \"root\"\nversion = \"0\"\n[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\npythonpath = [\".\"]\n";
const SHOP_PYPROJECT: &str = "[project]\nname = \"shop\"\nversion = \"0\"\n[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\npythonpath = [\".\"]\n";
const SHOP_PYPROJECT_UNIT_ONLY: &str = "[project]\nname = \"shop\"\nversion = \"0\"\n[tool.pytest.ini_options]\ntestpaths = [\"unit\"]\npythonpath = [\".\"]\n";
const SHOP_PYPROJECT_NO_PYTEST: &str = "[project]\nname = \"shop\"\nversion = \"0\"\n";

const SHOP_OWNER: &str = "def price(n):\n    return n * 3\n";
const SHOP_TEST: &str = "from shop import price\n\n\ndef test_price():\n    assert price(2) == 6\n";

fn scratch(label: &str) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-py-nested-collect-{label}-{}-{stamp}",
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

fn analyze_shop_finding(
    label: &str,
    shop_pyproject: &str,
    extra: &[(&str, &str)],
) -> Result<crate::domain::Finding, String> {
    let root = scratch(label)?;
    write(&root, "pyproject.toml", ROOT_PYPROJECT)?;
    write(&root, "examples/shop/pyproject.toml", shop_pyproject)?;
    write(&root, "examples/shop/shop.py", SHOP_OWNER)?;
    write(&root, "examples/shop/tests/test_shop.py", SHOP_TEST)?;
    for (path, text) in extra {
        write(&root, path, text)?;
    }
    let options = AnalysisOptions {
        root: root.clone(),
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
    };
    let changed = [ChangedFile {
        path: PathBuf::from("examples/shop/shop.py"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "    return n * 3".to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            text: "    return n * 2".to_string(),
            new_side_line: 2,
        }],
    }];
    let result = PythonAdapter::analyze_diff_with_limits(
        &options,
        &changed,
        PythonDiffWalkLimits::from_env(),
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.file == Path::new("examples/shop/shop.py"))
        .ok_or_else(|| "expected a finding for examples/shop/shop.py".to_string())
}

fn analyze_shop_from_repo_root(
    label: &str,
    shop_pyproject: &str,
    extra: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    Ok(analyze_shop_finding(label, shop_pyproject, extra)?.class)
}

#[test]
fn nested_shop_testpaths_matches_repo_root_analysis() -> Result<(), String> {
    let class = analyze_shop_from_repo_root("nested-exposed", SHOP_PYPROJECT, &[])?;
    if class != ExposureClass::Exposed {
        return Err(format!("expected exposed, got {class:?}"));
    }
    Ok(())
}

#[test]
fn nested_shop_unit_testpaths_withholds() -> Result<(), String> {
    let class = analyze_shop_from_repo_root("nested-unit", SHOP_PYPROJECT_UNIT_ONLY, &[])?;
    if class != ExposureClass::StaticUnknown {
        return Err(format!("expected static_unknown, got {class:?}"));
    }
    Ok(())
}

#[test]
fn nested_unit_testpaths_limit_names_nested_config_and_root() -> Result<(), String> {
    let finding = analyze_shop_finding("nested-unit-msg", SHOP_PYPROJECT_UNIT_ONLY, &[])?;
    let text = finding.missing.join(" ");
    for needle in [
        "examples/shop/pyproject.toml",
        "ripr check --root examples/shop",
    ] {
        if !text.contains(needle) {
            return Err(format!(
                "missing limit text should name `{needle}`; got: {text}"
            ));
        }
    }
    Ok(())
}

#[test]
fn nested_shop_without_pytest_section_uses_root_testpaths() -> Result<(), String> {
    let class = analyze_shop_from_repo_root("nested-no-pytest", SHOP_PYPROJECT_NO_PYTEST, &[])?;
    if class != ExposureClass::StaticUnknown {
        return Err(format!("expected static_unknown, got {class:?}"));
    }
    Ok(())
}

#[test]
fn nested_pytest_ini_resolves_relative_to_shop() -> Result<(), String> {
    let credited = controls_of(
        "nested-pytest-ini",
        &[
            ("pyproject.toml", ROOT_PYPROJECT),
            (
                "examples/shop/pyproject.toml",
                "[project]\nname = \"shop\"\nversion = \"0\"\n",
            ),
            ("examples/shop/pytest.ini", "[pytest]\ntestpaths = tests\n"),
            ("examples/shop/shop.py", "def price(n):\n    return n * 3\n"),
            ("examples/shop/tests/test_shop.py", SHOP_TEST),
        ],
        "examples/shop/tests/test_shop.py",
    )?;
    if !credited.is_empty() {
        return Err(format!("expected no collection control, got {credited:?}"));
    }
    let withheld = controls_of(
        "nested-pytest-ini-unit",
        &[
            ("pyproject.toml", ROOT_PYPROJECT),
            ("examples/shop/pytest.ini", "[pytest]\ntestpaths = unit\n"),
            ("examples/shop/shop.py", "def price(n):\n    return n * 3\n"),
            ("examples/shop/tests/test_shop.py", SHOP_TEST),
        ],
        "examples/shop/tests/test_shop.py",
    )?;
    if withheld
        .iter()
        .any(|name| name == "pytest.collection(testpaths)")
    {
        return Ok(());
    }
    Err(format!("expected testpaths control, got {withheld:?}"))
}
