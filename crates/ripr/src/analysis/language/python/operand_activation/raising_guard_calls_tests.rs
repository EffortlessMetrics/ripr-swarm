#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for `pytest.raises` inputs to operand activation on raising guards (#22358).

use super::super::assertion_selection::PythonAssertionFocus;
use super::super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::probe_shape::{classify_probe_shape, classify_probe_shape_with_old};
use super::super::related_tests::related_test_candidates;
use super::super::workspace::owner_for_changed_line;
use super::super::*;
use super::{
    boundary_raising_guard_witness_rows, edited_operand, python_operand_evidence,
    raising_guard_calls::raising_guard_call_values_for_edit,
};
use std::path::Path;

fn old_guard_line_from_new(new_line: &str) -> Result<String, String> {
    for suffix in [" or strict", " and strict"] {
        if let Some(head) = new_line
            .strip_suffix(':')
            .and_then(|without_colon| without_colon.strip_suffix(suffix))
        {
            return Ok(format!("{head}:"));
        }
    }
    Err(format!("no recognized operand addition in {new_line:?}"))
}

fn classify_mk(owner: &str, body: &str) -> Result<ExposureClass, String> {
    let index = owner
        .lines()
        .position(|line| line.trim_start().starts_with("if ") && line.contains("strict"))
        .ok_or("edited guard line")?;
    let new_line = owner.lines().nth(index).ok_or("line")?;
    let old_line = old_guard_line_from_new(new_line)?;
    let head = "import pytest\nfrom src.m import mk\n\n\n";
    let test = if body.contains("self.") {
        format!("{head}class TestMk:\n    def test_mk(self):\n{body}")
            .replace("\n    ", "\n        ")
            .replace("\n        def test_mk", "\n    def test_mk")
    } else {
        format!("{head}{body}")
    };
    let owners = extract_owners(Path::new("src/m.py"), owner);
    let tests = extract_tests(Path::new("tests/test_mk.py"), &test);
    classify_change_with_context(
        Path::new("src/m.py"),
        index + 1,
        new_line,
        Some(&old_line),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed guard should classify".to_string())
}

const MK_TEMPLATE: &str = "def mk(ttl, strict=False):\n    if ttl < 0 or strict:\n        raise ValueError('bad')\n    return ttl\n";

#[test]
fn repro_raises_rows_are_collected() -> Result<(), String> {
    let owner_src = MK_TEMPLATE;
    let old_line = "    if ttl < 0:";
    let new_line = "    if ttl < 0 or strict:";
    let changed_line = 2usize;
    let owners = extract_owners(Path::new("src/m.py"), owner_src);
    let owner = owners.into_iter().find(|o| o.name == "mk").ok_or("owner")?;
    let test = "import pytest\nfrom src.m import mk\n\n\ndef test_bad():\n    with pytest.raises(ValueError):\n        mk(1, True)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
    let tests = extract_tests(Path::new("tests/test_mk.py"), test);
    let related = related_test_candidates(&owner, &tests);
    let focus = PythonAssertionFocus::for_change(
        classify_probe_shape(new_line).0,
        new_line,
        Some(old_line),
    );
    let edit = edited_operand(old_line, new_line, || true).ok_or("edit")?;
    let rows = raising_guard_call_values_for_edit(
        &owner,
        owner_src,
        changed_line,
        old_line,
        new_line,
        &edit,
        &related,
    )
    .ok_or("values")?;
    assert!(
        !rows.is_empty(),
        "expected mk(1, True) row, count {}",
        rows.len()
    );
    assert!(
        python_operand_evidence(
            old_line,
            new_line,
            &owner,
            Some(owner_src),
            &related,
            &focus,
            Some(changed_line),
        )
        .is_none(),
        "operand should be activated"
    );
    let owners = [owner.clone()];
    let owner =
        owner_for_changed_line(Path::new("src/m.py"), changed_line, &owners).ok_or("owner")?;
    let (family, _) = classify_probe_shape_with_old(new_line, Some(old_line));
    let focus = PythonAssertionFocus::for_change(family, new_line, Some(old_line))
        .with_owner_source(Some(owner_src), changed_line, Some(old_line));
    let rows = raising_guard_call_values_for_edit(
        owner,
        owner_src,
        changed_line,
        old_line,
        new_line,
        &edit,
        &related,
    )
    .ok_or("classify rows")?;
    assert!(
        !rows.is_empty(),
        "classify-style focus should still collect raises rows"
    );
    assert!(
        python_operand_evidence(
            old_line,
            new_line,
            owner,
            Some(owner_src),
            &related,
            &focus,
            Some(changed_line),
        )
        .is_none(),
        "classify-style focus should activate operand"
    );
    Ok(())
}

#[test]
fn mk_harness_operand_evidence_is_none() -> Result<(), String> {
    let body = "def test_bad():\n    with pytest.raises(ValueError):\n        mk(1, True)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
    let head = "import pytest\nfrom src.m import mk\n\n\n";
    let test = format!("{head}{body}");
    let owners = extract_owners(Path::new("src/m.py"), MK_TEMPLATE);
    let owner = owner_for_changed_line(Path::new("src/m.py"), 2, &owners).ok_or("owner")?;
    let tests = extract_tests(Path::new("tests/test_mk.py"), &test);
    let related = related_test_candidates(owner, &tests);
    let new_line = "    if ttl < 0 or strict:";
    let old_line = "    if ttl < 0:";
    let (family, _) = classify_probe_shape_with_old(new_line, Some(old_line));
    let focus = PythonAssertionFocus::for_change(family, new_line, Some(old_line))
        .with_owner_source(Some(MK_TEMPLATE), 2, Some(old_line));
    assert!(
        python_operand_evidence(
            old_line,
            new_line,
            owner,
            Some(MK_TEMPLATE),
            &related,
            &focus,
            Some(2),
        )
        .is_none()
    );
    Ok(())
}

#[test]
fn the_issue_repro_reads_exposed_from_pytest_raises() -> Result<(), String> {
    let body = "def test_bad():\n    with pytest.raises(ValueError):\n        mk(1, True)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
    let head = "import pytest\nfrom src.m import mk\n\n\n";
    let test = format!("{head}{body}");
    let owners = extract_owners(Path::new("src/m.py"), MK_TEMPLATE);
    let tests = extract_tests(Path::new("tests/test_mk.py"), &test);
    let class = classify_change_with_context(
        Path::new("src/m.py"),
        2,
        "    if ttl < 0 or strict:",
        Some("    if ttl < 0:"),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(MK_TEMPLATE),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "classify".to_string())?;
    assert_eq!(class, ExposureClass::Exposed, "{body}");
    assert_eq!(
        classify_mk(MK_TEMPLATE, body)?,
        ExposureClass::Exposed,
        "{body}"
    );
    Ok(())
}

#[test]
fn a_pytest_raises_call_that_raises_at_an_earlier_guard_stays_weak() -> Result<(), String> {
    let owner = "def mk(ttl, strict=False):\n    if ttl < 0:\n        raise TypeError('type')\n    if ttl < 0 or strict:\n        raise ValueError('bad')\n    return ttl\n";
    let body = "def test_bad():\n    with pytest.raises(TypeError):\n        mk(-1, False)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
    assert_eq!(
        classify_mk(owner, body)?,
        ExposureClass::WeaklyExposed,
        "{body}"
    );
    Ok(())
}

#[test]
fn a_wrong_exception_type_does_not_credit_the_added_operand() -> Result<(), String> {
    let body = "def test_bad():\n    with pytest.raises(TypeError):\n        mk(1, True)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
    assert_eq!(
        classify_mk(MK_TEMPLATE, body)?,
        ExposureClass::WeaklyExposed,
        "{body}"
    );
    Ok(())
}

#[test]
fn an_old_guard_that_already_triggers_does_not_credit_strict() -> Result<(), String> {
    let body = "def test_bad():\n    with pytest.raises(ValueError):\n        mk(-1, True)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
    assert_eq!(
        classify_mk(MK_TEMPLATE, body)?,
        ExposureClass::WeaklyExposed,
        "{body}"
    );
    Ok(())
}

#[test]
fn unittest_assertraises_counts_like_pytest_raises() -> Result<(), String> {
    let head = "import unittest\nfrom src.m import mk\n\n\n";
    let test = format!(
        "{head}class TestMk(unittest.TestCase):\n    def test_bad(self):\n        self.assertRaises(ValueError, mk, 1, True)\n\n    def test_ok(self):\n        self.assertEqual(mk(2), 2)\n"
    );
    let index = MK_TEMPLATE
        .lines()
        .position(|line| line.trim_start().starts_with("if ") && line.contains("strict"))
        .ok_or("line")?;
    let new_line = MK_TEMPLATE.lines().nth(index).ok_or("line")?;
    let old_line = old_guard_line_from_new(new_line)?;
    let owners = extract_owners(Path::new("src/m.py"), MK_TEMPLATE);
    let tests = extract_tests(Path::new("tests/test_mk.py"), &test);
    let class = classify_change_with_context(
        Path::new("src/m.py"),
        index + 1,
        new_line,
        Some(&old_line),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(MK_TEMPLATE),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "classify")?;
    assert_eq!(class, ExposureClass::Exposed, "{test}");
    Ok(())
}

#[test]
fn callable_and_unittest_witness_rows_are_nonempty() -> Result<(), String> {
    let index = 2usize;
    let new_line = "    if ttl < 0 or strict:";
    let old_line = "    if ttl < 0:";
    let (family, _) = classify_probe_shape_with_old(new_line, Some(old_line));
    let focus = PythonAssertionFocus::for_change(family, new_line, Some(old_line))
        .with_owner_source(Some(MK_TEMPLATE), index, Some(old_line));
    for (head, bad) in [
        (
            "import pytest\nfrom src.m import mk\n\n\n",
            "def test_bad():\n    pytest.raises(ValueError, mk, 1, True)\n\n\ndef test_ok():\n    assert mk(2) == 2\n",
        ),
        (
            "import unittest\nfrom src.m import mk\n\n\n",
            "class TestMk(unittest.TestCase):\n    def test_bad(self):\n        self.assertRaises(ValueError, mk, 1, True)\n\n    def test_ok(self):\n        self.assertEqual(mk(2), 2)\n",
        ),
    ] {
        let owners = extract_owners(Path::new("src/m.py"), MK_TEMPLATE);
        let owner = owner_for_changed_line(Path::new("src/m.py"), index, &owners).ok_or("owner")?;
        let tests = extract_tests(Path::new("tests/test_mk.py"), &format!("{head}{bad}"));
        let related = related_test_candidates(owner, &tests);
        let witnesses = boundary_raising_guard_witness_rows(
            owner,
            MK_TEMPLATE,
            Some(index),
            old_line,
            new_line,
            &related,
            &focus,
        )
        .ok_or("witness")?;
        assert!(!witnesses.is_empty(), "expected witness rows for:\n{bad}");
    }
    Ok(())
}

#[test]
fn a_callable_form_pytest_raises_counts() -> Result<(), String> {
    let body = "def test_bad():\n    pytest.raises(ValueError, mk, 1, True)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
    assert_eq!(
        classify_mk(MK_TEMPLATE, body)?,
        ExposureClass::Exposed,
        "{body}"
    );
    Ok(())
}

#[test]
fn an_and_chain_added_operand_is_not_credited_without_a_negative_ttl() -> Result<(), String> {
    let owner = "def mk(ttl, strict=False):\n    if ttl < 0 and strict:\n        raise ValueError('bad')\n    return ttl\n";
    let body = "def test_bad():\n    with pytest.raises(ValueError):\n        mk(1, True)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
    assert_eq!(
        classify_mk(owner, body)?,
        ExposureClass::WeaklyExposed,
        "{body}"
    );
    Ok(())
}

#[test]
fn a_value_error_raised_later_does_not_credit_the_guard_operand() -> Result<(), String> {
    let owner = "def mk(ttl, strict=False):\n    if ttl < 0 or strict:\n        raise ValueError('guard')\n    if ttl == 1:\n        raise ValueError('later')\n    return ttl\n";
    let body = "def test_bad():\n    with pytest.raises(ValueError):\n        mk(1, False)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
    assert_eq!(
        classify_mk(owner, body)?,
        ExposureClass::WeaklyExposed,
        "{body}"
    );
    Ok(())
}

#[test]
fn duplicate_guard_headers_credit_only_the_changed_line() -> Result<(), String> {
    let owner_source = "def mk(ttl, strict=False):\n    if ttl < 0 or strict:\n        raise ValueError('first')\n    if ttl < 0 or strict:\n        raise TypeError('second')\n    return ttl\n";
    let new_line = "    if ttl < 0 or strict:";
    let old_line = "    if ttl < 0:";
    let changed_line = 2usize;
    let body = "def test_bad():\n    with pytest.raises(ValueError):\n        mk(1, True)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
    let head = "import pytest\nfrom src.m import mk\n\n\n";
    let test = format!("{head}{body}");
    let owners = extract_owners(Path::new("src/m.py"), owner_source);
    let owner =
        owner_for_changed_line(Path::new("src/m.py"), changed_line, &owners).ok_or("owner")?;
    let tests = extract_tests(Path::new("tests/test_mk.py"), &test);
    let related = related_test_candidates(owner, &tests);
    let (family, _) = classify_probe_shape_with_old(new_line, Some(old_line));
    let focus = PythonAssertionFocus::for_change(family, new_line, Some(old_line))
        .with_owner_source(Some(owner_source), changed_line, Some(old_line));
    let witnesses = boundary_raising_guard_witness_rows(
        owner,
        owner_source,
        Some(changed_line),
        old_line,
        new_line,
        &related,
        &focus,
    )
    .ok_or("witness")?;
    assert!(
        !witnesses.is_empty(),
        "first guard edit should collect mk(1, True)"
    );
    let class = classify_change_with_context(
        Path::new("src/m.py"),
        changed_line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner_source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "classify")?;
    assert_eq!(class, ExposureClass::Exposed, "{body}");
    Ok(())
}
