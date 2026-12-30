#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Exact `@property` reads through parametrized construction, module-qualified
//! construction and literal instance fixtures (#21864).

use super::classify::classify_change_with_source;
use super::fixtures_tests::workspace;
use super::owners_tests::{extract_owners, extract_tests};
const PROPERTY_LIMIT: &str = "static_limit decorator_indirection: `property`";
const CREDIT: &str = "strong_oracle_observes_property_read";
use super::*;
use std::path::Path;

const OWNER_PATH: &str = "m.py";
const BOX_HEAD: &str = "class Box:\n    def __init__(self, width):\n        self.width = width\n\n";
const BOX_NEW: &str = "        return max(self.width - 4, 10)";
const BOX_OLD: &str = "        return max(self.width - 4, 5)";
const GENERIC_UNDECORATED: &str = "Test the undecorated function directly";

fn owner_source(new_floor: &str) -> String {
    format!(
        "{BOX_HEAD}    @property\n    def room(self):\n        return max(self.width - 4, {new_floor})\n"
    )
}

fn classify_box(test_src: &str, source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new(OWNER_PATH), source);
    let tests = extract_tests(Path::new("tests/test_m.py"), test_src);
    classify_change_with_source(
        Path::new(OWNER_PATH),
        source
            .lines()
            .position(|line| line == BOX_NEW)
            .map(|i| i + 1)
            .ok_or_else(|| "missing new line".to_string())?,
        BOX_NEW,
        Some(BOX_OLD),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "expected a finding".to_string())
}

fn classify_box_workspace(files: &[(&str, &str)], _test_src: &str) -> Result<Finding, String> {
    let (owners, tests) = workspace(files);
    let source = files
        .iter()
        .find(|(path, _)| *path == OWNER_PATH)
        .map(|(_, text)| *text)
        .ok_or_else(|| "missing owner".to_string())?;
    classify_change_with_source(
        Path::new(OWNER_PATH),
        source
            .lines()
            .position(|line| line == BOX_NEW)
            .map(|i| i + 1)
            .ok_or_else(|| "missing new line".to_string())?,
        BOX_NEW,
        Some(BOX_OLD),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "expected a finding".to_string())
}

fn assert_exposed(finding: &Finding, case: &str) -> Result<(), String> {
    if finding.class != ExposureClass::Exposed
        || finding.evidence.iter().any(|line| line == PROPERTY_LIMIT)
        || !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("related_test_relation: property_read"))
        || finding.alignment_reason.as_deref() != Some(CREDIT)
    {
        return Err(format!(
            "{case}: expected exposed property-read credit: {:?} {:?} {:?}",
            finding.class, finding.evidence, finding.alignment_reason
        ));
    }
    Ok(())
}

#[test]
fn literal_module_import_construction_is_exposed() -> Result<(), String> {
    let source = owner_source("10");
    let test_src = "from m import Box\n\n\ndef test_room():\n    assert Box(12).room == 10\n";
    assert_exposed(&classify_box(test_src, &source)?, "literal from-import")?;
    Ok(())
}

#[test]
fn parametrized_constructor_arguments_are_exposed() -> Result<(), String> {
    let source = owner_source("10");
    let test_src = "import pytest\nfrom m import Box\n\n\n@pytest.mark.parametrize((\"w\", \"want\"), [(12, 10), (40, 36)])\ndef test_room(w, want):\n    assert Box(w).room == want\n";
    assert_exposed(&classify_box(test_src, &source)?, "parametrize")?;
    Ok(())
}

#[test]
fn module_qualified_construction_is_exposed() -> Result<(), String> {
    let source = owner_source("10");
    for (case, test_src) in [
        (
            "import m",
            "import m\n\n\ndef test_room():\n    assert m.Box(12).room == 10\n",
        ),
        (
            "from m import Box as B",
            "from m import Box as B\n\n\ndef test_room():\n    assert B(12).room == 10\n",
        ),
    ] {
        assert_exposed(&classify_box(test_src, &source)?, case)?;
    }
    Ok(())
}

#[test]
fn a_literal_instance_fixture_read_is_exposed() -> Result<(), String> {
    let source = owner_source("10");
    let test_src = "import pytest\nfrom m import Box\n\n\n@pytest.fixture\ndef box():\n    return Box(12)\n\n\ndef test_room(box):\n    assert box.room == 10\n";
    assert_exposed(
        &classify_box_workspace(
            &[(OWNER_PATH, &source), ("tests/test_m.py", test_src)],
            test_src,
        )?,
        "literal fixture",
    )?;
    Ok(())
}

#[test]
fn an_unreadable_fixture_receiver_keeps_property_specific_advice() -> Result<(), String> {
    let source = owner_source("10");
    let test_src = "import pytest\n\n\n@pytest.fixture\ndef box():\n    return object()\n\n\ndef test_room(box):\n    assert box.room == 10\n";
    let finding = classify_box_workspace(
        &[(OWNER_PATH, &source), ("tests/test_m.py", test_src)],
        test_src,
    )?;
    let guidance = format!(
        "{} {}",
        finding.evidence.join(" "),
        finding.missing.join(" ")
    );
    if finding.class != ExposureClass::StaticUnknown
        || guidance.contains(GENERIC_UNDECORATED)
        || !guidance.contains("ripr cannot tell which class `box` is")
    {
        return Err(format!(
            "expected static_unknown property advice without generic undecorated step: {guidance}"
        ));
    }
    Ok(())
}

#[test]
fn a_conftest_literal_instance_fixture_without_test_import_is_exposed() -> Result<(), String> {
    let source = owner_source("10");
    let conftest =
        "import pytest\n\nfrom m import Box\n\n\n@pytest.fixture\ndef box():\n    return Box(12)\n";
    let test_src = "def test_room(box):\n    assert box.room == 10\n";
    assert_exposed(
        &classify_box_workspace(
            &[
                (OWNER_PATH, &source),
                ("tests/conftest.py", conftest),
                ("tests/test_m.py", test_src),
            ],
            test_src,
        )?,
        "conftest fixture",
    )?;
    Ok(())
}

#[test]
fn a_reimported_class_alias_does_not_credit_property_reads() -> Result<(), String> {
    let source = owner_source("10");
    let test_src = "from m import Box as B\nfrom other import Box as B\n\n\ndef test_room():\n    assert B(12).room == 10\n";
    let finding = classify_box(test_src, &source)?;
    if finding.class == ExposureClass::Exposed
        && finding.alignment_reason.as_deref() == Some(CREDIT)
    {
        return Err(
            "competing class aliases must not credit property reads through a shared name".into(),
        );
    }
    Ok(())
}

#[test]
fn a_reimported_module_alias_does_not_credit_property_reads() -> Result<(), String> {
    let source = owner_source("10");
    let test_src = "from m import Box\nimport m as impl\nimport other as impl\n\n\ndef test_room():\n    assert impl.Box(12).room == 10\n";
    let finding = classify_box(test_src, &source)?;
    if finding.class == ExposureClass::Exposed
        && finding.alignment_reason.as_deref() == Some(CREDIT)
    {
        return Err(
            "competing `impl` imports must not credit `m.Box.room` through a rebound alias".into(),
        );
    }
    Ok(())
}

#[test]
fn a_non_exact_property_comparison_keeps_the_limit() -> Result<(), String> {
    let source = owner_source("10");
    let test_src = "from m import Box\n\n\ndef test_room():\n    assert Box(12).room\n";
    let finding = classify_box(test_src, &source)?;
    if finding.class != ExposureClass::StaticUnknown
        || !finding.evidence.iter().any(|line| line == PROPERTY_LIMIT)
    {
        return Err(format!(
            "truthiness read must keep decorator limit: {:?}",
            finding.class
        ));
    }
    Ok(())
}
