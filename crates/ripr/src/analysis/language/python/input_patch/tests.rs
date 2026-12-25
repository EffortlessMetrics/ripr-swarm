#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #20583: a fixture or test that only replaces a process input keeps its
//! own reading; everything that can substitute code keeps `mocked_module`.

use crate::analysis::language::python::fixtures_tests::workspace;
use crate::analysis::language::python::*;
use std::path::Path;

const CALC: &str = "import sys\n\n\ndef price(x):\n    return x * 3\n\n\ndef main(x=None):\n    x = int(sys.argv[1]) if x is None else x\n    return x * 3\n";
const TEST: &str = "import calc\n\n\ndef test_p():\n    assert calc.price(3) == 9\n\n\ndef test_m():\n    assert calc.main(3) == 9\n";

/// The finding for `line` of `calc`, now `text`, with the file's source.
fn read(calc: &str, line: usize, text: &str, files: &[(&str, &str)]) -> Result<Finding, String> {
    let mut all = vec![("calc.py", calc)];
    all.extend_from_slice(files);
    let (owners, tests) = workspace(&all);
    let path = Path::new("calc.py");
    classify::classify_change_with_source(path, line, text, None, &owners, &tests, Some(calc))
        .ok_or_else(|| "the changed line must classify".to_string())
}

fn finding(line: usize, files: &[(&str, &str)]) -> Result<Finding, String> {
    read(CALC, line, "    return x * 3", files)
}

fn conftest(body: &str) -> String {
    format!(
        "import sys\nfrom unittest import mock\n\nimport calc\nimport pytest\n\n\n@pytest.fixture\ndef argv():\n    return [\"prog\"]\n\n\n@pytest.fixture(autouse=True)\ndef pinned(argv, monkeypatch):\n{body}"
    )
}

fn limit(line: usize, body: &str) -> Result<Option<StaticLimitKind>, String> {
    let conftest = conftest(body);
    let finding = finding(
        line,
        &[
            ("tests/conftest.py", &conftest),
            ("tests/test_calc.py", TEST),
        ],
    )?;
    if finding.static_limit_kind.is_none() {
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
    } else {
        assert_ne!(finding.class, ExposureClass::Exposed, "{body}");
    }
    Ok(finding.static_limit_kind)
}

#[test]
fn a_fixture_that_pins_an_input_keeps_the_tests_credit() -> Result<(), String> {
    for body in [
        "    with mock.patch(\"sys.argv\", new=argv):\n        yield\n",
        "    with mock.patch(\"sys.argv\", [\"prog\", *argv]):\n        yield\n",
        "    monkeypatch.setattr(\"sys.argv\", argv)\n",
        "    monkeypatch.setattr(sys, \"argv\", argv)\n",
        "    with mock.patch.object(sys, \"platform\", \"win32\"):\n        yield\n",
        "    with mock.patch(\"os.environ\", new={\"HOME\": \"/x\"}):\n        yield\n",
    ] {
        assert_eq!(limit(5, body)?, None, "{body}");
    }
    Ok(())
}

#[test]
fn an_owner_that_reads_the_patched_input_keeps_the_limit() -> Result<(), String> {
    let argv = "    with mock.patch(\"sys.argv\", new=argv):\n        yield\n";
    assert_eq!(limit(10, argv)?, Some(StaticLimitKind::MockedModule));
    let platform = "    monkeypatch.setattr(sys, \"platform\", \"win32\")\n";
    assert_eq!(limit(10, platform)?, None);
    Ok(())
}

#[test]
fn any_other_substitution_keeps_the_limit() -> Result<(), String> {
    for body in [
        // Code of the workspace, alone and beside an input.
        "    with mock.patch(\"calc.price\", new=argv):\n        yield\n",
        "    monkeypatch.setattr(\"sys.argv\", argv)\n    monkeypatch.setattr(calc, \"price\", argv)\n",
        "    monkeypatch.setattr(sys, \"argv\", argv)\n    calc.price = argv\n",
        // Standard-library code and import machinery.
        "    monkeypatch.setattr(\"time.time\", argv)\n",
        "    monkeypatch.setattr(sys, \"modules\", {})\n",
        "    monkeypatch.setattr(sys, \"path\", argv)\n",
        // A value that runs code, a target or shape the read does not know.
        "    with mock.patch(\"sys.argv\", new=argv.copy()):\n        yield\n",
        "    with mock.patch(\"sys\" + \".argv\", new=argv):\n        yield\n",
        "    with mock.patch(\"sys.argv\", autospec=True):\n        yield\n",
        "    with mock.patch(\"sys.argv\"):\n        yield\n",
        "    with mock.patch(\"calc.sys.argv\", new=argv):\n        yield\n",
        "    with mock.patch.dict(\"os.environ\", {\"A\": \"b\"}):\n        yield\n",
        "    sys = calc\n    monkeypatch.setattr(sys, \"price\", argv)\n",
    ] {
        assert_eq!(
            limit(5, body)?,
            Some(StaticLimitKind::MockedModule),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_test_body_that_pins_an_input_keeps_its_credit() -> Result<(), String> {
    let test = |target: &str, new: &str| {
        format!(
            "from unittest.mock import patch\n\nimport calc\n\n\ndef test_p():\n    with patch(\"{target}\", {new}):\n        assert calc.price(3) == 9\n"
        )
    };
    let input = finding(
        5,
        &[("tests/test_calc.py", &test("sys.argv", "[\"prog\"]"))],
    )?;
    assert_eq!(input.static_limit_kind, None);
    assert_eq!(input.class, ExposureClass::Exposed);
    let owner = finding(5, &[("tests/test_calc.py", &test("calc.price", "int"))])?;
    assert_ne!(owner.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn the_limit_names_the_fixture_that_patches() -> Result<(), String> {
    let conftest = conftest("    monkeypatch.setattr(calc, \"price\", argv)\n");
    let finding = finding(
        5,
        &[
            ("tests/conftest.py", &conftest),
            ("tests/test_calc.py", TEST),
        ],
    )?;
    let named = "fixture `pinned` in `tests/conftest.py`, which related test `test_p` runs under";
    assert!(
        finding.missing.iter().any(|text| text.contains(named)),
        "{:?}",
        finding.missing
    );
    Ok(())
}
