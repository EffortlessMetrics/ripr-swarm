#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #22302: provable parametrize rows that ripr used to treat as opaque.

use super::super::classify::classify_change_with_context;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::reexports;
use crate::domain::{ExposureClass, Finding};
use crate::output::python_repair_card::python_repair_card;
use std::path::Path;

const OWNER_FILE: &str = "src/lists.py";
const TEST_FILE: &str = "tests/test_lists.py";

const OWNER: &str = "def natural_list(item_list):\n    if len(item_list) == 1:\n        return item_list[0]\n    elif len(item_list) > 5:\n        return \"many\"\n    return \", \".join(item_list)\n";

fn classify(tests: &str) -> Result<Finding, String> {
    let line = OWNER
        .lines()
        .position(|line| line.contains("elif len(item_list) > 5"))
        .map(|index| index + 1)
        .ok_or("owner fixture missing added arm")?;
    let new_line = OWNER
        .lines()
        .nth(line - 1)
        .ok_or("owner fixture missing added arm")?;
    let mut owners = extract_owners(Path::new(OWNER_FILE), OWNER);
    reexports::apply_package_reexports(
        &mut owners,
        |file| (file == Path::new(OWNER_FILE)).then_some(OWNER),
        &|_| None,
        None,
        &[],
    );
    let tests = extract_tests(Path::new(TEST_FILE), tests);
    classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(""),
        &owners,
        &tests,
        Default::default(),
        Some(OWNER),
    )
    .ok_or_else(|| "changed boundary must classify".to_string())
}

fn imports(body: &str) -> String {
    format!("import pytest\n\nfrom src.lists import natural_list\n\n\n{body}")
}

fn discriminators(finding: &Finding) -> Vec<String> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.clone())
        .collect()
}

#[test]
fn dict_keys_parametrize_row_starts_guided_repair_for_length_boundary() -> Result<(), String> {
    let tests = imports(
        "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    ({\"one\": 1, \"two\": 2}.keys(), \"one and two\"),\n    ([\"a\", \"b\", \"c\"], \"a, b and c\"),\n])\ndef test_natural_list(items, expected):\n    assert natural_list(items) == expected\n",
    );
    let finding = classify(&tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        discriminators(&finding)
            .iter()
            .any(|d| d.contains("len(item_list) == 5")),
        "{:?}",
        discriminators(&finding)
    );
    assert!(python_repair_card(&finding).is_some());
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("unresolved inputs")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn generator_parametrize_row_starts_guided_repair() -> Result<(), String> {
    let tests = imports(
        "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    ((x for x in [\"one\", \"two\"]), \"one and two\"),\n    ([\"a\", \"b\", \"c\"], \"a, b and c\"),\n])\ndef test_natural_list(items, expected):\n    assert natural_list(items) == expected\n",
    );
    let finding = classify(&tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(python_repair_card(&finding).is_some());
    Ok(())
}

#[test]
fn starred_parametrize_row_with_dict_keys_starts_guided_repair() -> Result<(), String> {
    let tests = imports(
        "@pytest.mark.parametrize(\"test_args, expected\", [\n    ([[\"a\"]], \"a\"),\n    ([{\"one\": 1, \"two\": 2}.keys()], \"one and two\"),\n    ([[\"a\", \"b\", \"c\"]], \"a, b and c\"),\n])\ndef test_natural_list(test_args, expected):\n    assert natural_list(*test_args) == expected\n",
    );
    let finding = classify(&tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(python_repair_card(&finding).is_some());
    assert!(
        discriminators(&finding)
            .iter()
            .any(|d| d.contains("len(item_list) == 5")),
        "{:?}",
        discriminators(&finding)
    );
    Ok(())
}

#[test]
fn escaped_string_set_parametrize_row_withholds_repair() -> Result<(), String> {
    let tests = imports(
        "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    ({\"a\", \"\\x61\"}, \"a\"),\n    ([\"a\", \"b\", \"c\"], \"a, b and c\"),\n])\ndef test_natural_list(items, expected):\n    assert natural_list(items) == expected\n",
    );
    let finding = classify(&tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(python_repair_card(&finding).is_none());
    assert!(
        finding.missing.iter().any(|line| {
            line.contains("unresolved inputs")
                || line.contains("cannot bind")
                || line.contains("binds a literal argument")
        }),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn filtered_generator_and_opaque_rows_still_withhold_repair() -> Result<(), String> {
    for tests in [
        imports(
            "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    ((x for x in [1, 2, 3] if x > 0), \"x\"),\n])\ndef test_filtered(items, expected):\n    assert natural_list(items) == expected\n",
        ),
        imports(
            "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    (opaque(), \"x\"),\n])\ndef test_call(items, expected):\n    assert natural_list(items) == expected\n",
        ),
        imports(
            "ITEMS = [1, 2]\n\n@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    (ITEMS, \"x\"),\n])\ndef test_name(items, expected):\n    assert natural_list(items) == expected\n",
        ),
        imports(
            "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    ({**{\"a\": 1}}.keys(), \"x\"),\n])\ndef test_unpack(items, expected):\n    assert natural_list(items) == expected\n",
        ),
    ] {
        let finding = classify(&tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
        assert!(python_repair_card(&finding).is_none(), "{tests}");
        assert!(
            finding.missing.iter().any(|line| {
                line.contains("unresolved inputs")
                    || line.contains("cannot bind")
                    || line.contains("binds a literal argument")
                    || line.contains("computed operand")
            }),
            "{:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn row_whose_known_length_places_the_boundary_stays_exposed() -> Result<(), String> {
    let tests = imports(
        "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\", \"b\", \"c\", \"d\", \"e\", \"f\"], \"many\"),\n    ({\"1\": 1, \"2\": 2, \"3\": 3, \"4\": 4, \"5\": 5}.keys(), \"joined\"),\n])\ndef test_natural_list(items, expected):\n    assert natural_list(items) == expected\n",
    );
    let finding = classify(&tests)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    assert!(python_repair_card(&finding).is_none());
    assert!(
        !discriminators(&finding)
            .iter()
            .any(|value| value.contains("len(item_list) == 5")),
        "{:?}",
        discriminators(&finding)
    );
    Ok(())
}
