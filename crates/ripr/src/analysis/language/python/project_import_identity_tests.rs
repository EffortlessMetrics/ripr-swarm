//! Project-relative module names (#13675) at the sites that matched only
//! repository-relative paths: a nested project's package initializer that
//! re-exports through an absolute project-relative import (#13737), and the
//! module-constant boundary site (#14035). Established end to end through
//! `analyze_diff` and, for the re-export, the repository scan. The patch-target
//! site is pinned in `literal_patch_tests.rs`.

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
    // The package's project-relative name still only identifies it inside its
    // own project.
    expect_not_exposed(
        "absolute-init-sibling",
        &absolute_reexport_files("svc/b/tests/test_core.py", &[]),
        OWNER,
    )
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
fn an_absolute_project_import_from_another_project_reexports_nothing() -> Result<(), String> {
    // `svc/b/pkg2/__init__.py` names `pkg.core`, a module of project a: that
    // only resolves when project a is on `sys.path` too, which is not modeled.
    let files = [
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/b/pyproject.toml", PROJECT),
        (OWNER, CORE_PY),
        ("svc/b/pkg2/__init__.py", ABSOLUTE_INIT),
        (
            "svc/b/tests/test_core.py",
            "from pkg2 import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n    assert limit(11) == True\n",
        ),
    ];
    expect_not_exposed("absolute-init-cross-project", &files, OWNER)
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
