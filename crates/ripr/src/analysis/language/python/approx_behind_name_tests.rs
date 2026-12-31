#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #17967: explicit `pytest.approx` bands behind a name match inline abstention.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

type Reading = (ExposureClass, Option<crate::domain::StaticLimitKind>);

const GAP: Reading = (ExposureClass::WeaklyExposed, None);
const CREDIT: Reading = (ExposureClass::Exposed, None);

const OWNER: &str = "def f(n):\n    return 3.25 * n\n";

const TEN_TIMES_OWNER: &str = "def f(n):\n    return 10.0 * n\n";

fn classify_edit_with_owner(
    owner_source: &str,
    old_return: &str,
    test_source: &str,
    new_return: &str,
) -> Result<Reading, String> {
    let owner = owner_source.replace(old_return, new_return);
    let finding = classify_change_with_context(
        Path::new("src/score.py"),
        2,
        &format!("    return {new_return}"),
        Some(&format!("    return {old_return}")),
        &extract_owners(Path::new("src/score.py"), &owner),
        &extract_tests(Path::new("tests/test_score.py"), test_source),
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..PythonNoBehaviorContext::default()
        },
        Some(&owner),
    )
    .ok_or_else(|| "the edit should classify".to_string())?;
    Ok((finding.class, finding.static_limit_kind))
}

fn classify_edit(test_source: &str, new_return: &str) -> Result<Reading, String> {
    classify_edit_with_owner(OWNER, "3.25 * n", test_source, new_return)
}

fn test_module(module_lines: &str, body: &str) -> String {
    format!(
        "import pytest\nfrom src.score import f\n{module_lines}\n\n\
         def test_score():\n{body}\n"
    )
}

/// An edit that stays inside `pytest.approx(6.5, abs=1)`.
const IN_BAND_RETURN: &str = "3.26 * n";

/// An edit that leaves the explicit band.
const OUT_BAND_RETURN: &str = "5.0 * n";

#[test]
fn extract_records_module_approx_bands_and_value_helpers() -> Result<(), String> {
    let module_source = test_module(
        "WANT = pytest.approx(6.5, abs=1)\n",
        "    assert f(2) == WANT\n",
    );
    let helper_source = test_module(
        // The second call keeps the helper from being written out (#23136).
        "def near(x):\n    return pytest.approx(x, abs=1)\n\n\nSPARE = near(1)\n",
        "    assert f(2) == near(6.5)\n",
    );
    let module_tests = extract_tests(Path::new("tests/test_score.py"), &module_source);
    let helper_tests = extract_tests(Path::new("tests/test_score.py"), &helper_source);
    let module_test = module_tests
        .first()
        .ok_or_else(|| "expected one module test".to_string())?;
    let helper_test = helper_tests
        .first()
        .ok_or_else(|| "expected one helper test".to_string())?;
    if module_test
        .constant_rebinding
        .module_approx_bands
        .is_empty()
    {
        return Err("module approx band constants should be recorded".to_string());
    }
    if !helper_test
        .value_helpers
        .iter()
        .any(|helper| helper.name == "near")
    {
        return Err("value helper `near` should be recorded".to_string());
    }
    let near = helper_test
        .value_helpers
        .iter()
        .find(|helper| helper.name == "near")
        .ok_or_else(|| "expected near helper".to_string())?;
    if !super::approx_behind_name::value_helper_returns_explicit_approx_band(near, helper_test) {
        return Err(format!(
            "near helper should return an explicit approx band; body={:?}",
            near.body_text
        ));
    }
    Ok(())
}

#[test]
fn inline_explicit_approx_band_abstains_on_an_in_band_edit() -> Result<(), String> {
    let source = test_module("", "    assert f(2) == pytest.approx(6.5, abs=1)\n");
    assert_eq!(classify_edit(&source, IN_BAND_RETURN)?, GAP);
    Ok(())
}

#[test]
fn explicit_approx_band_behind_a_local_matches_inline_abstention() -> Result<(), String> {
    let source = test_module(
        "",
        "    want = pytest.approx(6.5, abs=1)\n    assert f(2) == want\n",
    );
    assert_eq!(classify_edit(&source, IN_BAND_RETURN)?, GAP);
    Ok(())
}

#[test]
fn explicit_approx_band_behind_a_module_constant_matches_inline_abstention() -> Result<(), String> {
    let source = test_module(
        "WANT = pytest.approx(6.5, abs=1)\n",
        "    assert f(2) == WANT\n",
    );
    assert_eq!(classify_edit(&source, IN_BAND_RETURN)?, GAP);
    Ok(())
}

#[test]
fn explicit_approx_band_behind_a_parametrize_row_matches_inline_abstention() -> Result<(), String> {
    let source = "import pytest\nfrom src.score import f\n\n\
         @pytest.mark.parametrize(\"n, want\", [(2, pytest.approx(6.5, abs=1))])\n\
         def test_score(n, want):\n    assert f(n) == want\n";
    assert_eq!(classify_edit(source, IN_BAND_RETURN)?, GAP);
    Ok(())
}

#[test]
fn distinct_parametrize_approx_bands_keep_the_exact_reading() -> Result<(), String> {
    const EDIT: &str = "10.25 * n";
    for rows in [
        "[pytest.approx(20, abs=5), pytest.approx(20, abs=0.1)]",
        "[pytest.approx(20, abs=0.1), pytest.approx(20, abs=5)]",
    ] {
        let source = format!(
            "import pytest\nfrom src.score import f\n\n\
             @pytest.mark.parametrize(\"want\", {rows})\n\
             def test_score(want):\n    assert f(2) == want\n"
        );
        assert_eq!(
            classify_edit_with_owner(TEN_TIMES_OWNER, "10.0 * n", &source, EDIT)?,
            CREDIT,
            "{rows}"
        );
    }
    Ok(())
}

#[test]
fn explicit_approx_band_behind_a_one_line_helper_matches_inline_abstention() -> Result<(), String> {
    for module_lines in [
        "def near(x):\n    return pytest.approx(x, abs=1)\n",
        "from pytest import approx\n\ndef near(x):\n    return approx(x, abs=1)\n",
    ] {
        let source = test_module(module_lines, "    assert f(2) == near(6.5)\n");
        assert_eq!(
            classify_edit(&source, IN_BAND_RETURN)?,
            GAP,
            "{module_lines}"
        );
    }
    Ok(())
}

#[test]
fn explicit_approx_band_behind_an_import_alias_matches_inline_abstention() -> Result<(), String> {
    for (module_lines, body) in [
        (
            "from pytest import approx as near\n",
            "    assert f(2) == near(6.5, abs=1)\n",
        ),
        (
            "import pytest as pt\n",
            "    assert f(2) == pt.approx(6.5, abs=1)\n",
        ),
    ] {
        let source = test_module(module_lines, body);
        assert_eq!(
            classify_edit(&source, IN_BAND_RETURN)?,
            GAP,
            "{module_lines}"
        );
    }
    Ok(())
}

#[test]
fn literal_assertions_stay_exposed() -> Result<(), String> {
    assert_eq!(
        classify_edit(
            &test_module("", "    assert f(2) == 6.0\n"),
            OUT_BAND_RETURN
        )?,
        CREDIT
    );
    Ok(())
}

#[test]
fn literal_locals_stay_exposed() -> Result<(), String> {
    let source = test_module("", "    want = 6.0\n    assert f(2) == want\n");
    assert_eq!(classify_edit(&source, OUT_BAND_RETURN)?, CREDIT);
    Ok(())
}

#[test]
fn a_project_helper_that_is_not_approx_stays_exposed() -> Result<(), String> {
    let source = test_module(
        "def near(x):\n    return x\n",
        "    assert f(2) == near(6.5)\n",
    );
    assert_eq!(classify_edit(&source, OUT_BAND_RETURN)?, CREDIT);
    Ok(())
}

#[test]
fn a_rebound_band_name_keeps_the_exact_reading() -> Result<(), String> {
    let source = test_module(
        "WANT = pytest.approx(6.5, abs=1)\nWANT = 6.0\n",
        "    assert f(2) == WANT\n",
    );
    assert_eq!(classify_edit(&source, OUT_BAND_RETURN)?, CREDIT);
    Ok(())
}

#[test]
fn a_shadowed_local_band_name_keeps_the_exact_reading() -> Result<(), String> {
    let source = test_module(
        "",
        "    want = pytest.approx(6.5, abs=1)\n    want = 6.0\n    assert f(2) == want\n",
    );
    assert_eq!(classify_edit(&source, OUT_BAND_RETURN)?, CREDIT);
    Ok(())
}

#[test]
fn a_shadowed_approx_value_helper_keeps_the_exact_reading() -> Result<(), String> {
    let source = test_module(
        "def near(x):\n    return pytest.approx(x, abs=1)\n",
        "    near = lambda x: x\n    assert f(2) == near(6.5)\n",
    );
    assert_eq!(classify_edit(&source, OUT_BAND_RETURN)?, CREDIT);
    Ok(())
}
