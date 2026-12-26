//! #20580: a module-level edit in a module a test takes a name from is
//! unresolved, never `no_static_path`; a module no test uses stays that.

use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::analysis::language::python::*;
use crate::domain::ExposureClass;
use std::path::Path;

const SPEC_PY: &str =
    "SEP = ','\nPREFIX = 'v'\nTAG = SEP + PREFIX\n\n\ndef tag(name):\n    return TAG + name\n";

/// The class and evidence of an edit to the `TAG` line of `src/spec.py`.
fn read(
    initializers: &[(&str, &str)],
    test_source: &str,
) -> Result<(ExposureClass, Vec<String>), String> {
    let file = Path::new("src/spec.py");
    let mut owners = extract_owners(file, SPEC_PY);
    for (path, source) in initializers {
        owners.extend(extract_owners(Path::new(path), source));
    }
    let tests = extract_tests(Path::new("tests/test_values.py"), test_source);
    assert!(!tests.is_empty(), "the fixture must collect a test");
    let line = "TAG = SEP + PREFIX";
    classify::classify_change_with_source(file, 3, line, None, &owners, &tests, Some(SPEC_PY))
        .map(|finding| (finding.class, finding.evidence))
        .ok_or_else(|| "expected a finding".to_string())
}

fn assert_unresolved(
    initializers: &[(&str, &str)],
    test_source: &str,
    name: &str,
) -> Result<(), String> {
    let (class, evidence) = read(initializers, test_source)?;
    assert_eq!(class, ExposureClass::StaticUnknown, "{test_source}");
    let expected = format!("uses `{name}` from this module");
    assert!(
        evidence.iter().any(|line| line.contains(&expected)),
        "{expected}: {evidence:#?}"
    );
    Ok(())
}

fn assert_no_path(initializers: &[(&str, &str)], test_source: &str) -> Result<(), String> {
    let (class, evidence) = read(initializers, test_source)?;
    assert_eq!(
        class,
        ExposureClass::NoStaticPath,
        "{test_source}: {evidence:#?}"
    );
    Ok(())
}

const PACKAGE: &[(&str, &str)] = &[("src/__init__.py", "from .spec import TAG, tag\n")];

#[test]
fn a_name_taken_through_the_package_is_unresolved() -> Result<(), String> {
    for (test, name) in [
        (
            "from src import TAG\n\ndef test_value():\n    assert TAG == ',v'\n",
            "TAG",
        ),
        (
            "from src import tag\n\ndef test_value():\n    assert tag('x') == ',vx'\n",
            "tag",
        ),
        (
            "from src import TAG as T\n\ndef test_value():\n    assert T == ',v'\n",
            "TAG",
        ),
        (
            "import src\n\ndef test_value():\n    assert src.TAG == ',v'\n",
            "TAG",
        ),
        (
            "from src import *\n\ndef test_value():\n    assert TAG == ',v'\n",
            "TAG",
        ),
    ] {
        assert_unresolved(PACKAGE, test, name)?;
    }
    let star = [("src/__init__.py", "from .spec import *\n")];
    assert_unresolved(
        &star,
        "from src import TAG\n\ndef test_value():\n    assert TAG == ',v'\n",
        "TAG",
    )
}

#[test]
fn a_name_taken_from_the_module_itself_is_unresolved() -> Result<(), String> {
    for (test, name) in [
        (
            "from src.spec import TAG\n\ndef test_value():\n    assert TAG == ',v'\n",
            "TAG",
        ),
        (
            "from src import spec\n\ndef test_value():\n    assert spec.TAG == ',v'\n",
            "spec",
        ),
    ] {
        assert_unresolved(&[], test, name)?;
    }
    Ok(())
}

#[test]
fn a_second_package_hands_the_name_on() -> Result<(), String> {
    let packages = [
        ("src/__init__.py", "from .spec import TAG as LABEL\n"),
        ("api/__init__.py", "from src import LABEL\n"),
    ];
    assert_unresolved(
        &packages,
        "from api import LABEL\n\ndef test_value():\n    assert LABEL == ',v'\n",
        "LABEL",
    )
}

#[test]
fn a_module_no_test_uses_keeps_no_static_path() -> Result<(), String> {
    for test in [
        // Another module of the package, and the package without the name.
        "from src.other import TAG\n\ndef test_value():\n    assert TAG == ',v'\n",
        "from src import OTHER\n\ndef test_value():\n    assert OTHER == 1\n",
        "import src\n\ndef test_value():\n    assert src.OTHER == 1\n",
        // Imported and never used, or shadowed by a local.
        "from src import TAG\n\ndef test_value():\n    assert 1 + 1 == 2\n",
        "from src import TAG\n\ndef test_value():\n    TAG = 'x'\n    assert TAG == 'x'\n",
        // The test never runs.
        "import pytest\nfrom src import TAG\n\n@pytest.mark.skip\ndef test_value():\n    assert TAG == ',v'\n",
    ] {
        assert_no_path(PACKAGE, test)?;
    }
    let uses = "from src import TAG\n\ndef test_value():\n    assert TAG == ',v'\n";
    // The package does not take the name from this module, or binds it twice.
    assert_no_path(&[("src/__init__.py", "from .other import TAG\n")], uses)?;
    assert_no_path(
        &[(
            "src/__init__.py",
            "from .spec import TAG\nfrom .other import TAG\n",
        )],
        uses,
    )
}
