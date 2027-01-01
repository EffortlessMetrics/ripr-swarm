#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Project-relative module names (#13675) at the sites that matched only
//! repository-relative paths: a nested project's package initializer that
//! re-exports through an absolute project-relative import (#13737), and the
//! module-constant boundary site (#14035). Established end to end through
//! `analyze_diff` and, for the re-export, the repository scan. The patch-target
//! site is pinned in `literal_patch_tests.rs`.

use super::bounded_read::{
    DEFAULT_PYTHON_MAX_FILE_READ_BYTES, DEFAULT_PYTHON_MAX_WORKSPACE_READ_BYTES,
    PythonDiffWalkLimits,
};
use super::layout_tests::repo_scan_class;
use super::reexport_tests::analyze_one_line;
use super::*;

const PROJECT: &str = "[project]\nname = \"p\"\nversion = \"0\"\n";
const CORE_PY: &str = "def limit(n):\n    return n > 10\n";
const ABSOLUTE_INIT: &str = "from pkg.core import limit\n";
const PKG_TEST: &str = "from pkg import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n    assert limit(11) == True\n";
const OWNER: &str = "svc/a/pkg/core.py";

/// The project `svc/a` whose `pkg/__init__.py` re-exports `limit` with an
/// absolute project-relative import, plus `extra` files.
fn absolute_reexport_files<'a>(
    test_path: &'a str,
    extra: &[(&'a str, &'a str)],
) -> Vec<(&'a str, &'a str)> {
    let mut files = vec![
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/b/pyproject.toml", PROJECT),
        ("svc/a/pkg/__init__.py", ABSOLUTE_INIT),
        (OWNER, CORE_PY),
        (test_path, PKG_TEST),
    ];
    files.extend_from_slice(extra);
    files
}

/// The class line 2 of `owner` gets in diff mode and in a repository scan.
fn both_modes(
    label: &str,
    files: &[(&str, &str)],
    owner: &str,
) -> Result<(ExposureClass, ExposureClass), String> {
    let diff = analyze_one_line(&format!("{label}-diff"), files, owner, 2)?.class;
    let scan = repo_scan_class(&format!("{label}-scan"), files, owner)?;
    Ok((diff, scan))
}

fn expect_exposed(label: &str, files: &[(&str, &str)], owner: &str) -> Result<(), String> {
    match both_modes(label, files, owner)? {
        (ExposureClass::Exposed, ExposureClass::Exposed) => Ok(()),
        other => Err(format!(
            "{label}: expected Exposed in both modes, got {other:?}"
        )),
    }
}

fn expect_not_exposed(label: &str, files: &[(&str, &str)], owner: &str) -> Result<(), String> {
    let (diff, scan) = both_modes(label, files, owner)?;
    if diff == ExposureClass::Exposed || scan == ExposureClass::Exposed {
        return Err(format!(
            "{label}: expected not Exposed, got diff {diff:?}, scan {scan:?}"
        ));
    }
    Ok(())
}

#[test]
fn an_absolute_project_import_in_a_package_init_reexports_in_both_modes() -> Result<(), String> {
    expect_exposed(
        "absolute-init-own",
        &absolute_reexport_files("svc/a/tests/test_core.py", &[]),
        OWNER,
    )?;
    // A sibling project imports the package by the name it is installed under
    // (#22751).
    let sibling = absolute_reexport_files("svc/b/tests/test_core.py", &[]);
    expect_exposed("absolute-init-sibling", &sibling, OWNER)?;
    // Nothing installs a project that has only a pytest configuration, so
    // there the name identifies the package inside its own project only.
    expect_not_exposed(
        "absolute-init-sibling-not-installable",
        &not_installable(sibling),
        OWNER,
    )
}

/// The same files with a `pytest.ini` as the only marker of `svc/a`.
fn not_installable<'a>(files: Vec<(&'a str, &'a str)>) -> Vec<(&'a str, &'a str)> {
    files
        .into_iter()
        .map(|(path, text)| match path {
            "svc/a/pyproject.toml" => ("svc/a/pytest.ini", "[pytest]\n"),
            _ => (path, text),
        })
        .collect()
}

#[test]
fn an_absolute_project_import_that_another_file_also_yields_reexports_nothing() -> Result<(), String>
{
    // A repo-root `pkg/core.py` and a sibling project's `pkg/core.py` are both
    // importable as `pkg.core`; which one the initializer loads depends on
    // `sys.path`, so the name identifies neither.
    for (label, rival) in [
        ("absolute-init-root-rival", "pkg/core.py"),
        ("absolute-init-sibling-rival", "svc/b/pkg/core.py"),
        ("absolute-init-src-rival", "svc/a/src/pkg/core.py"),
    ] {
        expect_not_exposed(
            label,
            &absolute_reexport_files("svc/a/tests/test_core.py", &[(rival, CORE_PY)]),
            OWNER,
        )?;
    }
    Ok(())
}

#[test]
fn an_absolute_import_from_another_project_reexports_an_installable_package() -> Result<(), String>
{
    // `svc/b/pkg2/__init__.py` names `pkg.core`, the name project a's module
    // is installed under (#22752).
    let files = vec![
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/b/pyproject.toml", PROJECT),
        (OWNER, CORE_PY),
        ("svc/b/pkg2/__init__.py", ABSOLUTE_INIT),
        (
            "svc/b/tests/test_core.py",
            "from pkg2 import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n    assert limit(11) == True\n",
        ),
    ];
    expect_exposed("absolute-init-cross-project", &files, OWNER)?;
    expect_not_exposed(
        "absolute-init-cross-project-not-installable",
        &not_installable(files),
        OWNER,
    )
}

#[test]
fn a_project_relative_star_import_of_a_rival_definition_withholds_the_reexport()
-> Result<(), String> {
    // `from pkg.other import *` after `from .core import limit` rebinds
    // `limit` to `pkg/other.py`'s definition. The star source is named by its
    // project-relative name, which must still be recognised as a rival.
    let init = "from .core import limit\nfrom pkg.other import *\n";
    let files = |other: &'static str| {
        vec![
            ("svc/a/pyproject.toml", PROJECT),
            ("svc/a/pkg/__init__.py", init),
            (OWNER, CORE_PY),
            ("svc/a/pkg/other.py", other),
            ("svc/a/tests/test_core.py", PKG_TEST),
        ]
    };
    // Control: a star source without `limit` keeps the relative re-export.
    expect_exposed(
        "star-rival-control",
        &files("def unrelated(n):\n    return n\n"),
        OWNER,
    )?;
    expect_not_exposed(
        "star-rival",
        &files("def limit(n):\n    return n >= 0\n"),
        OWNER,
    )
}

const PRICING_OWNER: &str = "DISCOUNT_THRESHOLD = 10_000\n\n\ndef discounted_total(amount):\n    if amount >= DISCOUNT_THRESHOLD:\n        return amount - amount // 10\n    return amount\n";

fn pricing_test(at_boundary: &str) -> String {
    format!(
        "import pricing\nfrom pricing import discounted_total\n\n\ndef test_below():\n    assert discounted_total(5_000) == 5_000\n\n\ndef test_above():\n    assert discounted_total(20_000) == 18_000\n\n\ndef test_at():\n    assert discounted_total({at_boundary}) == 9_000\n"
    )
}

fn pricing_class(
    label: &str,
    at_boundary: &str,
    extra: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    let test = pricing_test(at_boundary);
    let mut files = vec![
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/a/pricing.py", PRICING_OWNER),
        ("svc/a/tests/test_pricing.py", test.as_str()),
    ];
    files.extend_from_slice(extra);
    Ok(analyze_one_line(label, &files, "svc/a/pricing.py", 5)?.class)
}

/// #14035 residual 3: `pricing.DISCOUNT_THRESHOLD` read through the owner's
/// project-relative name binds the boundary value, as the literal does.
#[test]
fn a_project_relative_module_constant_binds_the_boundary_value() -> Result<(), String> {
    // Control: the literal boundary value credits the comparison.
    let literal = pricing_class("pricing-literal", "10_000", &[])?;
    if literal != ExposureClass::Exposed {
        return Err(format!(
            "fixture: the literal boundary test gave {literal:?}"
        ));
    }
    let attribute = pricing_class("pricing-attribute", "pricing.DISCOUNT_THRESHOLD", &[])?;
    if attribute != ExposureClass::Exposed {
        return Err(format!(
            "`pricing.DISCOUNT_THRESHOLD` through the project name gave {attribute:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_rival_project_module_constant_does_not_bind_the_boundary_value() -> Result<(), String> {
    // The test imports the owner by its full path, and reads the constant
    // through `pricing`, which a sibling project also yields and the test is
    // not inside the owner's project: the attribute is the rival's.
    let test = "import pricing\nfrom svc.a.pricing import discounted_total\n\n\ndef test_below():\n    assert discounted_total(5_000) == 5_000\n\n\ndef test_above():\n    assert discounted_total(20_000) == 18_000\n\n\ndef test_at():\n    assert discounted_total(pricing.DISCOUNT_THRESHOLD) == 9_000\n";
    let files = [
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/b/pyproject.toml", PROJECT),
        ("svc/a/pricing.py", PRICING_OWNER),
        ("svc/b/pricing.py", PRICING_OWNER),
        ("svc/b/tests/test_pricing.py", test),
    ];
    let class = analyze_one_line("pricing-rival", &files, "svc/a/pricing.py", 5)?.class;
    if class == ExposureClass::Exposed {
        return Err("a sibling project's `pricing` constant credited svc/a's boundary".to_string());
    }
    Ok(())
}

#[test]
fn a_rival_star_source_that_imports_the_name_withholds_the_reexport() -> Result<(), String> {
    // `pkg/other.py` binds `limit` by an import of its own, not a definition,
    // so only its body shows that `from pkg.other import *` replaces `limit`.
    // The relative spelling of both imports takes the same rule.
    for (label, init) in [
        (
            "star-import-rival-absolute",
            "from pkg.core import limit\nfrom pkg.other import *\n",
        ),
        (
            "star-import-rival-relative",
            "from .core import limit\nfrom .other import *\n",
        ),
    ] {
        let files = [
            ("svc/a/pyproject.toml", PROJECT),
            ("svc/a/pkg/__init__.py", init),
            (OWNER, CORE_PY),
            ("svc/a/pkg/other.py", "from .rival import limit\n"),
            ("svc/a/pkg/rival.py", "def limit(n):\n    return n >= 0\n"),
            ("svc/a/tests/test_core.py", PKG_TEST),
        ];
        expect_not_exposed(label, &files, OWNER)?;
    }
    // Control: a star source whose `__all__` leaves `limit` out keeps it.
    let files = [
        ("svc/a/pyproject.toml", PROJECT),
        (
            "svc/a/pkg/__init__.py",
            "from pkg.core import limit\nfrom pkg.other import *\n",
        ),
        (OWNER, CORE_PY),
        (
            "svc/a/pkg/other.py",
            "from .rival import limit\n\n__all__ = [\"other\"]\n\n\ndef other():\n    return 1\n",
        ),
        ("svc/a/pkg/rival.py", "def limit(n):\n    return n >= 0\n"),
        ("svc/a/tests/test_core.py", PKG_TEST),
    ];
    expect_exposed("star-import-rival-all-control", &files, OWNER)
}

#[test]
fn a_plain_module_named_like_the_parent_package_blocks_the_absolute_name() -> Result<(), String> {
    // `svc/a/pkg.py` is what `import pkg` loads, so `pkg.core` does not
    // resolve to `svc/a/pkg/core.py` (no `pkg/__init__.py`).
    let base = [
        ("svc/a/pyproject.toml", PROJECT),
        (OWNER, CORE_PY),
        ("svc/a/api/__init__.py", ABSOLUTE_INIT),
        (
            "svc/a/tests/test_core.py",
            "from api import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n    assert limit(11) == True\n",
        ),
    ];
    // Control: as a namespace package, `pkg.core` is the owner's module.
    expect_exposed("parent-namespace-control", &base, OWNER)?;
    let mut files = base.to_vec();
    files.push(("svc/a/pkg.py", "VALUE = 1\n"));
    expect_not_exposed("parent-plain-module", &files, OWNER)
}

/// A run that refused files without the reach walk's complete discovery
/// cannot show that `pkg.core` is unique, so it follows no absolute name.
#[test]
fn a_capped_diff_run_follows_no_absolute_project_name() -> Result<(), String> {
    // A root route on the changed file refuses reach admission, so the cap
    // keeps the changed file and the two earliest context paths (the
    // initializer and the test) and drops the later rival.
    let owner_source =
        "def limit(n):\n    return n > 10\n\n\n@app.get(\"/\")\ndef root():\n    return 1\n";
    let root = super::reexport_tests::unique_tempdir("absolute-init-capped")?;
    for (path, contents) in [
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/b/pyproject.toml", PROJECT),
        ("svc/a/pkg/__init__.py", ABSOLUTE_INIT),
        (OWNER, owner_source),
        ("svc/a/tests/test_core.py", PKG_TEST),
        ("svc/b/pkg/core.py", CORE_PY),
    ] {
        super::reexport_tests::write_file(&root.join(path), contents)?;
    }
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
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        scip_index_path: None,
        scip_manifest_path: None,
    };
    let changed_files = vec![ChangedFile {
        path: PathBuf::from(OWNER),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    return n > 10".to_string(),
        }],
        removed_lines: Vec::new(),
    }];
    let limits = PythonDiffWalkLimits {
        max_workspace_files: 3,
        max_file_read_bytes: DEFAULT_PYTHON_MAX_FILE_READ_BYTES,
        max_workspace_read_bytes: DEFAULT_PYTHON_MAX_WORKSPACE_READ_BYTES,
    };
    let result = PythonAdapter::analyze_diff_with_limits(&options, &changed_files, limits);
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    if !result
        .limitations
        .iter()
        .any(|limitation| limitation.kind == AnalysisLimitationKind::DiffScopeOversized)
    {
        return Err("fixture: the run was not capped".to_string());
    }
    if result.limitations.iter().any(|limitation| {
        !limitation
            .bounded_detail
            .as_deref()
            .unwrap_or_default()
            .contains("1 discovered .py file(s) were not analyzed")
    }) {
        return Err(format!(
            "fixture: expected exactly the rival refused, got {:?}",
            result
                .limitations
                .iter()
                .map(|limitation| limitation.bounded_detail.clone())
                .collect::<Vec<_>>()
        ));
    }
    let finding = result
        .findings
        .iter()
        .find(|finding| finding.probe.location.line == 2)
        .ok_or("no finding for line 2")?;
    if finding.class == ExposureClass::Exposed {
        return Err("a capped run credited an absolute project-relative re-export".to_string());
    }
    Ok(())
}

const PRICING_CLASS: &str = "LIMIT = 10_000\n\n\nclass Pricing:\n    def discount(self, amount):\n        if amount >= LIMIT:\n            return amount - amount // 10\n        return amount\n";

fn class_export_class(label: &str, at_boundary: &str) -> Result<ExposureClass, String> {
    let test = format!(
        "import pkg\nfrom pkg import Pricing\n\n\ndef test_below():\n    assert Pricing().discount(5_000) == 5_000\n\n\ndef test_above():\n    assert Pricing().discount(20_000) == 18_000\n\n\ndef test_at():\n    assert Pricing().discount({at_boundary}) == 9_000\n"
    );
    let files = [
        ("svc/a/pyproject.toml", PROJECT),
        (
            "svc/a/pkg/__init__.py",
            "from .core import Pricing\n\nLIMIT = 20_000\n",
        ),
        ("svc/a/pkg/core.py", PRICING_CLASS),
        ("svc/a/tests/test_pricing.py", test.as_str()),
    ];
    Ok(analyze_one_line(label, &files, "svc/a/pkg/core.py", 6)?.class)
}

/// A package that only re-exports the owner's class (#15967) is not the
/// module defining the boundary constant: `pkg.LIMIT` reads the
/// initializer's own `LIMIT`, so it binds no boundary value.
#[test]
fn a_class_export_package_constant_does_not_bind_the_boundary_value() -> Result<(), String> {
    let literal = class_export_class("class-export-literal", "10_000")?;
    if literal != ExposureClass::Exposed {
        return Err(format!(
            "fixture: the literal boundary test gave {literal:?}"
        ));
    }
    let attribute = class_export_class("class-export-attribute", "pkg.LIMIT")?;
    if attribute == ExposureClass::Exposed {
        return Err(
            "`pkg.LIMIT` of a class-export package bound the defining module's constant"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn an_unparsable_rival_star_source_withholds_the_reexport() -> Result<(), String> {
    // `pkg/other.py` fails to parse, so no owner records what it binds; the
    // star import of it may still replace `limit`, in both modes.
    let files = [
        ("svc/a/pyproject.toml", PROJECT),
        (
            "svc/a/pkg/__init__.py",
            "from .core import limit\nfrom .other import *\n",
        ),
        (OWNER, CORE_PY),
        ("svc/a/pkg/other.py", "def limit(n:\n    return n >= 0\n"),
        ("svc/a/tests/test_core.py", PKG_TEST),
    ];
    expect_not_exposed("star-unparsable-rival", &files, OWNER)
}
