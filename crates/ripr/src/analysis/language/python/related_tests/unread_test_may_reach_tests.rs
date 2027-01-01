#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Package `__all__` star import reach for unread tests (#22149).

use super::super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const CHECK: &str = "def check(a, b):\n    return bool(a or b == 2)\n";

fn classify_edit(
    owner_path: &str,
    owner_source: &str,
    test_files: &[(&str, &str)],
    extra_sources: &[(&str, &str)],
    sources: &HashMap<PathBuf, String>,
) -> Result<ExposureClass, String> {
    let index = owner_source
        .lines()
        .position(|line| line.contains("== 2"))
        .ok_or("edited line missing")?;
    let new_line = owner_source.lines().nth(index).ok_or("line")?;
    let mut owners = extract_owners(Path::new(owner_path), owner_source);
    for (path, source) in extra_sources {
        owners.extend(extract_owners(Path::new(path), source));
    }
    related_tests::apply_project_module_names(&mut owners, sources.keys(), |_| true);
    let tests = test_files
        .iter()
        .flat_map(|(file, source)| extract_tests(Path::new(file), source))
        .collect::<Vec<_>>();
    let _scope = related_tests::push_classify_relation_scope(Some(Arc::new(sources.clone())));
    classify_change_with_context(
        Path::new(owner_path),
        index + 1,
        new_line,
        Some(&new_line.replace("== 2", "")),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner_source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "expected a finding".to_string())
}

#[test]
fn package_star_all_exports_submodule_via_direct_call() -> Result<(), String> {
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
                "from pkg import *\n\n\ndef test_other():\n    assert m.check(0, 5) == 5\n",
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
                "from pkg.m import check\n\n\ndef test_row():\n    assert check(1, 0) is not None\n",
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
fn star_import_submodule_attribute_replaced_stays_weak() -> Result<(), String> {
    let init = "__all__ = [\"core\"]\n";
    let module = "def limit(a, b):\n    return bool(a or b == 2)\n";
    let sources = HashMap::from([
        (PathBuf::from("pkg/__init__.py"), init.to_string()),
        (PathBuf::from("pkg/core.py"), module.to_string()),
    ]);
    let class = classify_edit(
        "pkg/core.py",
        module,
        &[
            (
                "tests/test_core.py",
                "from pkg.core import limit\n\n\ndef test_row():\n    assert limit(1, 0) is True\n",
            ),
            (
                "tests/test_star.py",
                "from pkg import *\nimport rv\ncore.limit = rv.V.limit\n\n\ndef test_star():\n    assert core.limit(0, 5) == 5\n",
            ),
        ],
        &[("pkg/__init__.py", init)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn star_import_foreign_package_same_tail_stays_weak() -> Result<(), String> {
    let a_init = "__all__ = [\"core\"]\n";
    let b_init = "__all__ = [\"core\"]\n";
    let module = "def limit(a, b):\n    return bool(a or b == 2)\n";
    let sources = HashMap::from([
        (PathBuf::from("a/v1/__init__.py"), a_init.to_string()),
        (PathBuf::from("a/v1/core.py"), module.to_string()),
        (PathBuf::from("b/v1/__init__.py"), b_init.to_string()),
        (
            PathBuf::from("b/v1/core.py"),
            "def limit():\n    return False\n".to_string(),
        ),
    ]);
    let class = classify_edit(
        "a/v1/core.py",
        module,
        &[(
            "tests/test_limit.py",
            "from b.v1 import *\n\n\ndef test_limit():\n    assert core.limit(10) == True\n",
        )],
        &[("a/v1/__init__.py", a_init), ("b/v1/__init__.py", b_init)],
        &sources,
    )?;
    assert_eq!(class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn star_export_submodule_receivers_returns_receiver() -> Result<(), String> {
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
        "from pkg import *\n\n\ndef test_other():\n    assert m.check(0, 5) == 5\n",
    )
    .into_iter()
    .next()
    .ok_or("test")?;
    let import = test
        .imports
        .iter()
        .find(|import| import.imported == "*")
        .ok_or("star import")?;
    let _guard = related_tests::push_classify_relation_scope(Some(Arc::new(sources)));
    assert_eq!(
        related_tests::star_export_submodule_receivers(import, owner, &test),
        vec!["m".to_string()]
    );
    Ok(())
}
