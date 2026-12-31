#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Unread cross-file reach through test-support helpers and package exports
//! (#22149, #21846).

use super::super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::reexports;
use super::super::source_facts::extract_source_facts;
use super::super::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const CHECK: &str = "def check(a, b):\n    return bool(a or b == 2)\n";

fn classify_edit(
    owner_path: &str,
    owner_source: &str,
    test_files: &[(&str, &str)],
    extra_owners: &[(&str, &str)],
    sources: &HashMap<PathBuf, String>,
) -> Result<ExposureClass, String> {
    let index = owner_source
        .lines()
        .position(|line| line.contains("== 2"))
        .ok_or("edited line missing")?;
    let new_line = owner_source.lines().nth(index).ok_or("line")?;
    let mut owners = extract_owners(Path::new(owner_path), owner_source);
    for (path, source) in extra_owners {
        owners.extend(extract_owners(Path::new(path), source));
    }
    related_tests::apply_project_module_names(&mut owners, sources.keys(), |_| true);
    reexports::apply_package_reexports(
        &mut owners,
        |file| sources.get(file).map(String::as_str),
        &|_| None,
        None,
        &sources.keys().cloned().collect::<Vec<_>>(),
    );
    let tests = test_files
        .iter()
        .flat_map(|(file, source)| extract_tests(Path::new(file), source))
        .collect::<Vec<_>>();
    classify_change_with_context(
        Path::new(owner_path),
        index + 1,
        new_line,
        Some(&new_line.replace("== 2", "")),
        &owners,
        &tests,
        PythonNoBehaviorContext {
            workspace_sources: Some(sources),
            ..PythonNoBehaviorContext::default()
        },
        Some(owner_source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "expected a finding".to_string())
}

#[test]
fn test_support_alias_helper_makes_blind_line_exposed() -> Result<(), String> {
    let helper = "from m import check\n\n\ndef run():\n    f = check\n    return f(0, 5)\n";
    let sources = HashMap::from([
        (PathBuf::from("m.py"), CHECK.to_string()),
        (PathBuf::from("tests/helpers.py"), helper.to_string()),
    ]);
    let class = classify_edit(
        "m.py",
        CHECK,
        &[
            (
                "tests/test_m.py",
                "from m import check\n\n\ndef test_row():\n    assert check(1, 0) is True\n",
            ),
            (
                "tests/test_other.py",
                "from helpers import run\n\n\ndef test_other():\n    assert run() is False\n",
            ),
        ],
        &[("tests/helpers.py", helper)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn test_utils_support_path_is_followed() -> Result<(), String> {
    let helper = "from m import check\n\n\ndef run():\n    return check(0, 5)\n";
    let sources = HashMap::from([
        (PathBuf::from("m.py"), CHECK.to_string()),
        (PathBuf::from("tests/test_utils.py"), helper.to_string()),
    ]);
    let class = classify_edit(
        "m.py",
        CHECK,
        &[
            (
                "tests/test_m.py",
                "from m import check\n\n\ndef test_row():\n    assert check(1, 0) is True\n",
            ),
            (
                "tests/test_other.py",
                "from test_utils import run\n\n\ndef test_other():\n    assert run() is False\n",
            ),
        ],
        &[("tests/test_utils.py", helper)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn unrelated_test_support_file_stays_weak() -> Result<(), String> {
    let sources = HashMap::from([(PathBuf::from("m.py"), CHECK.to_string())]);
    let class = classify_edit(
        "m.py",
        CHECK,
        &[(
            "tests/test_m.py",
            "from m import check\n\n\ndef test_row():\n    assert check(1, 0) is True\n",
        )],
        &[("tests/other_helpers.py", "def noop():\n    return 1\n")],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn package_star_all_exports_submodule() -> Result<(), String> {
    let init = "__all__ = [\"m\"]\n";
    let module = CHECK;
    let sources = HashMap::from([
        (PathBuf::from("pkg/__init__.py"), init.to_string()),
        (PathBuf::from("pkg/m.py"), module.to_string()),
    ]);
    let class = classify_edit(
        "pkg/m.py",
        module,
        &[
            (
                "tests/test_m.py",
                "from pkg.m import check\n\n\ndef test_row():\n    assert check(1, 0) is True\n",
            ),
            (
                "tests/test_other.py",
                "from pkg import *\n\n\ndef test_other():\n    f = m.check\n    assert f(0, 5) is False\n",
            ),
        ],
        &[("pkg/__init__.py", init)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn package_star_without_owner_submodule_stays_weak() -> Result<(), String> {
    let init = "__all__ = [\"other\"]\n";
    let module = CHECK;
    let sources = HashMap::from([
        (PathBuf::from("pkg/__init__.py"), init.to_string()),
        (PathBuf::from("pkg/m.py"), module.to_string()),
    ]);
    let class = classify_edit(
        "pkg/m.py",
        module,
        &[
            (
                "tests/test_m.py",
                "from pkg.m import check\n\n\ndef test_row():\n    assert check(1, 0) is True\n",
            ),
            (
                "tests/test_other.py",
                "from pkg import *\n\n\ndef test_other():\n    assert other == 1\n",
            ),
        ],
        &[("pkg/__init__.py", init)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn package_getattr_import_reaches_owner() -> Result<(), String> {
    let init = "from .m import check\n\n\ndef __getattr__(name):\n    return check(0, 5)\n";
    let sources = HashMap::from([
        (PathBuf::from("pkg/__init__.py"), init.to_string()),
        (PathBuf::from("pkg/m.py"), CHECK.to_string()),
    ]);
    let class = classify_edit(
        "pkg/m.py",
        CHECK,
        &[
            (
                "tests/test_m.py",
                "from pkg.m import check\n\n\ndef test_row():\n    assert check(1, 0) is True\n",
            ),
            (
                "tests/test_other.py",
                "from pkg import lazy\n\n\ndef test_other():\n    assert lazy is False\n",
            ),
        ],
        &[("pkg/__init__.py", init)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn plain_operand_chain_reads_the_same() -> Result<(), String> {
    let plain = CHECK.replace("bool(a or b == 2)", "a or b == 2");
    let helper = "from m import check\n\n\ndef run():\n    f = check\n    return f(0, 5)\n";
    let sources = HashMap::from([
        (PathBuf::from("m.py"), plain.clone()),
        (PathBuf::from("tests/helpers.py"), helper.to_string()),
    ]);
    let class = classify_edit(
        "m.py",
        &plain,
        &[
            (
                "tests/test_m.py",
                "from m import check\n\n\ndef test_row():\n    assert check(1, 0) is True\n",
            ),
            (
                "tests/test_other.py",
                "from helpers import run\n\n\ndef test_other():\n    assert run() is False\n",
            ),
        ],
        &[("tests/helpers.py", helper)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn tests_utils_support_path_is_followed() -> Result<(), String> {
    let helper = "from m import check\n\n\ndef run():\n    return check(0, 5)\n";
    let sources = HashMap::from([
        (PathBuf::from("m.py"), CHECK.to_string()),
        (PathBuf::from("tests/utils.py"), helper.to_string()),
    ]);
    let class = classify_edit(
        "m.py",
        CHECK,
        &[
            (
                "tests/test_m.py",
                "from m import check\n\n\ndef test_row():\n    assert check(1, 0) is True\n",
            ),
            (
                "tests/test_other.py",
                "from utils import run\n\n\ndef test_other():\n    assert run() is False\n",
            ),
        ],
        &[("tests/utils.py", helper)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn weak_unrelated_test_does_not_promote_exposed() -> Result<(), String> {
    let weak_tail = "\n\n\ndef test_weak():\n    assert check(0, 5) is not None\n";
    let sources = HashMap::from([(PathBuf::from("m.py"), CHECK.to_string())]);
    let class = classify_edit(
        "m.py",
        CHECK,
        &[(
            "tests/test_m.py",
            &format!(
                "from m import check\n\n\ndef test_row():\n    assert check(1, 0) == 1\n{weak_tail}"
            ),
        )],
        &[],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn package_getattr_does_not_relate_concrete_helper() -> Result<(), String> {
    let init = "from .m import check\n\n\ndef __getattr__(name):\n    return check(0, 5)\n\n\ndef helper():\n    return 3\n";
    let sources = HashMap::from([
        (PathBuf::from("pkg/__init__.py"), init.to_string()),
        (PathBuf::from("pkg/m.py"), CHECK.to_string()),
    ]);
    let mut owners = extract_owners(Path::new("pkg/m.py"), CHECK);
    owners.extend(extract_owners(Path::new("pkg/__init__.py"), init));
    related_tests::apply_project_module_names(&mut owners, sources.keys(), |_| true);
    let owner = owners
        .iter()
        .find(|row| row.name == "check" && row.file == Path::new("pkg/m.py"))
        .ok_or("owner")?;
    let test = extract_tests(
        Path::new("tests/test_other.py"),
        "from pkg import helper\n\n\ndef test_other():\n    assert helper() == 3\n",
    )
    .into_iter()
    .next()
    .ok_or("test")?;
    let _guard = related_tests::push_classify_relation_scope(Some(&sources), &owners);
    assert!(
        related_tests::related_test_relation(&test, owner).is_none(),
        "concrete package helper must not relate through __getattr__"
    );
    Ok(())
}

#[test]
fn raising_call_set_aside_while_helper_still_exposes() -> Result<(), String> {
    const OWNER: &str = "def check(a, b):\n    if not isinstance(a, int):\n        raise TypeError\n    return bool(a or b == 2)\n";
    let helper = "from m import check\n\n\ndef run():\n    f = check\n    return f(0, 5)\n";
    let sources = HashMap::from([
        (PathBuf::from("m.py"), OWNER.to_string()),
        (PathBuf::from("tests/helpers.py"), helper.to_string()),
    ]);
    let class = classify_edit(
        "m.py",
        OWNER,
        &[
            (
                "tests/test_m.py",
                "import pytest\nfrom m import check\n\n\ndef test_row():\n    with pytest.raises(TypeError):\n        check('a', 5)\n    assert check(1, 0) is True\n",
            ),
            (
                "tests/test_other.py",
                "from helpers import run\n\n\ndef test_other():\n    assert run() is False\n",
            ),
        ],
        &[("tests/helpers.py", helper)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn related_test_relation_lazy_import_does_not_panic() -> Result<(), String> {
    let init = "from .m import check\n\n\ndef __getattr__(name):\n    return check(0, 5)\n";
    let sources = HashMap::from([
        (PathBuf::from("pkg/__init__.py"), init.to_string()),
        (PathBuf::from("pkg/m.py"), CHECK.to_string()),
    ]);
    let mut owners = extract_owners(Path::new("pkg/m.py"), CHECK);
    owners.extend(extract_owners(Path::new("pkg/__init__.py"), init));
    related_tests::apply_project_module_names(&mut owners, sources.keys(), |_| true);
    let owner = owners
        .iter()
        .find(|row| row.name == "check" && row.file == Path::new("pkg/m.py"))
        .ok_or("owner")?;
    let test = extract_tests(
        Path::new("tests/test_other.py"),
        "from pkg import lazy\n\n\ndef test_other():\n    assert lazy is False\n",
    )
    .into_iter()
    .next()
    .ok_or("test")?;
    let _guard = related_tests::push_classify_relation_scope(Some(&sources), &owners);
    assert!(
        related_tests::related_test_relation(&test, owner).is_some(),
        "lazy import through package __getattr__ should relate"
    );
    Ok(())
}

#[test]
fn submodule_receivers_star_import_returns_receiver() -> Result<(), String> {
    let init = "__all__ = [\"m\"]\n";
    let sources = HashMap::from([
        (PathBuf::from("pkg/__init__.py"), init.to_string()),
        (PathBuf::from("pkg/m.py"), CHECK.to_string()),
    ]);
    let owners = extract_owners(Path::new("pkg/m.py"), CHECK);
    let owner = owners
        .iter()
        .find(|row| row.name == "check")
        .ok_or("owner")?;
    let test = extract_tests(
        Path::new("tests/test_other.py"),
        "from pkg import *\n\n\ndef test_other():\n    f = m.check\n    assert f(0, 5) is False\n",
    )
    .into_iter()
    .next()
    .ok_or("test")?;
    let import = test
        .imports
        .iter()
        .find(|import| import.imported == "*")
        .ok_or("star import")?;
    let _guard = related_tests::push_classify_relation_scope(Some(&sources), &owners);
    assert_eq!(
        related_tests::submodule_receivers(import, owner, &test),
        vec!["m".to_string()]
    );
    Ok(())
}

#[test]
fn star_import_submodule_name_shadowed_stays_weak() -> Result<(), String> {
    let init = "__all__ = [\"m\"]\n";
    let module = CHECK;
    let sources = HashMap::from([
        (PathBuf::from("pkg/__init__.py"), init.to_string()),
        (PathBuf::from("pkg/m.py"), module.to_string()),
    ]);
    let class = classify_edit(
        "pkg/m.py",
        module,
        &[
            (
                "tests/test_m.py",
                "from pkg.m import check\n\n\ndef test_row():\n    assert check(1, 0) is True\n",
            ),
            (
                "tests/test_two.py",
                "from pkg import *\nfrom fake import m\n\n\ndef test_two():\n    assert m.check(0, 5) == 5\n",
            ),
        ],
        &[("pkg/__init__.py", init)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn unread_may_reach_owner_pins_test_support_chain() -> Result<(), String> {
    let owner_rows = extract_owners(Path::new("m.py"), CHECK);
    let owner = owner_rows
        .iter()
        .find(|row| row.name == "check")
        .ok_or("owner")?;
    let helper = "from m import check\n\n\ndef run():\n    f = check\n    return f(0, 5)\n";
    let sources = HashMap::from([
        (PathBuf::from("m.py"), CHECK.to_string()),
        (PathBuf::from("tests/helpers.py"), helper.to_string()),
    ]);
    let mut owners = extract_owners(Path::new("m.py"), CHECK);
    owners.extend(extract_source_facts(Path::new("tests/helpers.py"), helper).owners);
    related_tests::apply_project_module_names(&mut owners, sources.keys(), |_| true);
    let tests = extract_tests(
        Path::new("tests/test_other.py"),
        "from helpers import run\n\n\ndef test_other():\n    assert run() is False\n",
    );
    assert!(related_tests::unread_test_may_reach_owner(
        owner,
        &owners,
        &tests,
        |name| matches!(name, "check" | "run" | "helpers" | "m"),
        |_| false,
        Some(&sources),
    ));
    Ok(())
}
