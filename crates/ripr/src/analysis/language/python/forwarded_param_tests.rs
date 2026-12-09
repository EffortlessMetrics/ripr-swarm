//! Tests for a forwarded defaulted parameter dropped or nulled (#17976).

use super::forwarded_param::forwarded_param_edit;
use super::owners_tests::{extract_owners, extract_tests};
use super::*;

const SOURCE: &str = "import json\n\n\ndef loads(text, parse_float=float):\n    return json.loads(text, parse_float=parse_float)\n\n\ndef load(fp, parse_float=float):\n    text = fp.read()\n    return loads(text)\n";
const OLD: &str = "    return loads(text, parse_float=parse_float)";
const NEW: &str = "    return loads(text)";
const TEST_OMITS: &str = "import io\nfrom src.lib import load\n\n\ndef test_load():\n    assert load(io.StringIO('{\"a\": 1}')) == {\"a\": 1}\n";
const TEST_BINDS: &str = "import io\nfrom src.lib import load\n\n\ndef test_load():\n    assert load(io.StringIO('{\"a\": 1}')) == {\"a\": 1}\n\n\ndef test_load_parse_float():\n    assert load(io.StringIO('{\"x\": 1.5}'), parse_float=str) == {\"x\": \"1.5\"}\n";

fn class_for(test_source: &str, old: &str, new: &str) -> Result<ExposureClass, String> {
    let source = SOURCE.replace(NEW, new);
    let owners = extract_owners(Path::new("src/lib.py"), &source);
    let tests = extract_tests(Path::new("tests/test_lib.py"), test_source);
    classify_change_with_old(Path::new("src/lib.py"), 10, new, Some(old), &owners, &tests)
        .map(|finding| finding.class)
        .ok_or_else(|| "the change should classify".to_string())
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
fn a_forward_replaced_by_none_reads_weakly_exposed() -> Result<(), String> {
    let new = "    return loads(text, parse_float=None)";
    assert_eq!(
        class_for(TEST_OMITS, OLD, new)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn only_the_forwarding_shape_matches() {
    let owners = extract_owners(Path::new("src/lib.py"), SOURCE);
    let owner = owners.iter().find(|owner| owner.name == "load");
    let Some(owner) = owner else {
        panic!("owner `load` should parse");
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
