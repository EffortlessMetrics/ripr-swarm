//! Tests for a forwarded defaulted parameter dropped or nulled (#17976).

use super::forwarded_param::forwarded_param_edit;
use super::owners_tests::{extract_owners, extract_tests};
use super::*;

const SOURCE: &str = "import json\n\n\ndef loads(text, parse_float=float):\n    return json.loads(text, parse_float=parse_float)\n\n\ndef load(fp, parse_float=float):\n    text = fp.read()\n    return loads(text)\n";
const OLD: &str = "    return loads(text, parse_float=parse_float)";
const NEW: &str = "    return loads(text)";
const TEST_OMITS: &str = "import io\nfrom src.lib import load\n\n\ndef test_load():\n    assert load(io.StringIO('{\"a\": 1}')) == {\"a\": 1}\n";
const TEST_BINDS: &str = "import io\nfrom src.lib import load\n\n\ndef test_load():\n    assert load(io.StringIO('{\"a\": 1}')) == {\"a\": 1}\n\n\ndef test_load_parse_float():\n    assert load(io.StringIO('{\"x\": 1.5}'), parse_float=str) == {\"x\": \"1.5\"}\n";

fn class_with(
    source: &str,
    test_source: &str,
    old: &str,
    new: &str,
) -> Result<ExposureClass, String> {
    let source = source.replace(NEW, new);
    let owners = extract_owners(Path::new("src/lib.py"), &source);
    let tests = extract_tests(Path::new("tests/test_lib.py"), test_source);
    classify_change_with_old(Path::new("src/lib.py"), 10, new, Some(old), &owners, &tests)
        .map(|finding| finding.class)
        .ok_or_else(|| "the change should classify".to_string())
}

fn class_for(test_source: &str, old: &str, new: &str) -> Result<ExposureClass, String> {
    class_with(SOURCE, test_source, old, new)
}

fn test_calling(call: &str) -> String {
    format!(
        "import io\nfrom src.lib import load\n\n\ndef test_load():\n    assert {call} == {{\"a\": 1}}\n"
    )
}

#[test]
fn a_dropped_forward_no_test_binds_reads_weakly_exposed() -> Result<(), String> {
    assert_eq!(
        class_for(TEST_OMITS, OLD, NEW)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_test_passing_the_parameter_keeps_exposed() -> Result<(), String> {
    assert_eq!(class_for(TEST_BINDS, OLD, NEW)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_forward_replaced_by_none_reads_weakly_exposed_when_the_owner_default_is_none()
-> Result<(), String> {
    let source = SOURCE.replace("parse_float=float", "parse_float=None");
    let new = "    return loads(text, parse_float=None)";
    assert_eq!(
        class_with(&source, TEST_OMITS, OLD, new)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_forward_replaced_by_none_is_not_withheld_when_the_owner_default_is_not_none()
-> Result<(), String> {
    // `float` on the old line, `None` on the new one: a test that omits the
    // parameter already sees the difference.
    let new = "    return loads(text, parse_float=None)";
    assert_eq!(class_for(TEST_OMITS, OLD, new)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_positional_bind_keeps_exposed_and_an_omitting_call_does_not() -> Result<(), String> {
    let old = "    return loads(text, parse_float)";
    let binds = test_calling("load(io.StringIO('{\"a\": 1}'), str)");
    assert_eq!(
        class_with(SOURCE, &binds, old, NEW)?,
        ExposureClass::Exposed
    );
    assert_eq!(
        class_with(SOURCE, TEST_OMITS, old, NEW)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_keyword_only_parameter_passed_positionally_is_not_a_bind() -> Result<(), String> {
    let source = SOURCE.replace(
        "def load(fp, parse_float=float)",
        "def load(fp, *, parse_float=float)",
    );
    let positional = test_calling("load(io.StringIO('{\"a\": 1}'), str)");
    assert_eq!(
        class_with(&source, &positional, OLD, NEW)?,
        ExposureClass::WeaklyExposed
    );
    let keyword = test_calling("load(io.StringIO('{\"a\": 1}'), parse_float=str)");
    assert_eq!(
        class_with(&source, &keyword, OLD, NEW)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_kwargs_splat_call_does_not_count_as_a_bind() -> Result<(), String> {
    let splat = test_calling("load(io.StringIO('{\"a\": 1}'), **options)");
    assert_eq!(class_for(&splat, OLD, NEW)?, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_bind_on_another_receivers_same_named_call_does_not_credit_the_owner() -> Result<(), String> {
    let test = "import io\nimport json\nfrom src.lib import load\n\n\ndef test_load():\n    assert load(io.StringIO('{\"a\": 1}')) == {\"a\": 1}\n    assert json.load(io.StringIO('{\"x\": 1.5}'), parse_float=str) == {\"x\": \"1.5\"}\n";
    assert_eq!(class_for(test, OLD, NEW)?, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_bind_on_a_same_named_import_from_elsewhere_does_not_credit_the_owner() -> Result<(), String> {
    // The related test reaches the owner through the module; the bare `load`
    // it calls with `parse_float` is `json.load`.
    let test = "import io\nfrom json import load\nfrom src import lib\n\n\ndef test_load():\n    assert lib.load(io.StringIO('{\"a\": 1}')) == {\"a\": 1}\n    assert load(io.StringIO('{\"x\": 1.5}'), parse_float=str) == {\"x\": \"1.5\"}\n";
    assert_eq!(class_for(test, OLD, NEW)?, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn only_the_forwarding_shape_matches() {
    let owners = extract_owners(Path::new("src/lib.py"), SOURCE);
    let owner = owners.iter().find(|owner| owner.name == "load");
    let Some(owner) = owner else {
        assert!(owners.iter().any(|owner| owner.name == "load"));
        return;
    };
    let names = |old, new| {
        forwarded_param_edit(old, new, owner).map(|params| {
            params
                .into_iter()
                .map(|param| param.name)
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(names(OLD, NEW), Some(vec!["parse_float".to_string()]));
    // A parameter without a default, a different value, a splat, or another
    // change to the call is not this shape.
    assert_eq!(
        names("    return loads(fp, x=fp)", "    return loads(fp)"),
        None
    );
    assert_eq!(names(OLD, "    return loads(text, parse_float=int)"), None);
    assert_eq!(names("    return loads(text, **parse_float)", NEW), None);
    assert_eq!(names(OLD, "    return dumps(text)"), None);
}
