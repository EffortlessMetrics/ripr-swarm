#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::super::fixtures_tests::workspace;
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

fn classify(after: &str, test: &str, conftest: &str) -> Result<Finding, String> {
    classify_with_module_suffix(after, test, conftest, "")
}

fn classify_with_module_suffix(
    after: &str,
    test: &str,
    conftest: &str,
    suffix: &str,
) -> Result<Finding, String> {
    let production = format!("import os\n\ndef config():\n    {after}\n{suffix}");
    let before = after.replace("'new'", "'old'");
    let test = format!("from src.config import config\n\n{test}\n");
    let (owners, tests) = workspace(&[
        ("src/config.py", &production),
        ("tests/test_config.py", &test),
        ("tests/conftest.py", conftest),
    ]);
    classify_change_with_context(
        Path::new("src/config.py"),
        4,
        after,
        Some(&before),
        &owners,
        &tests,
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..Default::default()
        },
        Some(&production),
    )
    .ok_or_else(|| "expected a changed return finding".to_owned())
}

#[test]
fn environment_only_monkeypatch_accepts_only_parameter_and_environment_calls() {
    let accepted = "def test_a(monkeypatch):\n    monkeypatch.setenv('K', 'v')\n\ndef test_b(tmp_path, monkeypatch):\n    monkeypatch.delenv('K', raising=False)\n";
    assert!(super::environment_only_monkeypatch(accepted));
    for refused in [
        "def test_a(monkeypatch):\n    monkeypatch.setattr('m.f', None)\n",
        "def test_a(monkeypatch: object):\n    monkeypatch.setenv('K', 'v')\n",
        "def test_a(monkeypatch):\n    helper(monkeypatch)\n",
        "def test_a(monkeypatch):\n    mp = monkeypatch\n    mp.setenv('K', 'v')\n",
        "def monkeypatch():\n    return None\n",
        "def test_a(monkeypatch):\n    monkeypatch.setenv('K', vars())\n",
        "import sys\ndef test_a(monkeypatch):\n    monkeypatch.setenv('K', str(sys.modules))\n",
        "def test_a():\n    return None\n",
    ] {
        assert!(!super::environment_only_monkeypatch(refused), "{refused}");
    }
}

#[test]
fn environment_default_requires_a_plain_fixture_registry() {
    let path = Path::new("tests/conftest.py");
    for registration in [
        "@pytest.fixture(name\t= 'monkeypatch')",
        "@pytest.fixture(**{'name': 'monkeypatch'})",
        "@anything",
    ] {
        let source = format!("import pytest\n{registration}\ndef other():\n    return None\n");
        assert!(!super::plain_fixture_scope(path, &source), "{registration}");
    }
    assert!(super::plain_fixture_scope(
        path,
        "import pytest\n@pytest.fixture(autouse=True)\ndef clean():\n    yield\n"
    ));
}

#[test]
fn environment_default_refuses_an_owner_or_fixture_rewritten_at_import() -> Result<(), String> {
    let test = "def test_config(monkeypatch):\n    monkeypatch.delenv('APP_KEY', raising=False)\n    assert config() == 'old'";
    for suffix in [
        "def replacement():\n    return 'old'\nconfig.__code__ = replacement.__code__\n",
        "from pytest import MonkeyPatch\nMonkeyPatch.delenv = lambda *args, **kw: None\n",
    ] {
        let finding = classify_with_module_suffix(
            "return os.environ.get('APP_KEY', 'new')",
            test,
            "",
            suffix,
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed);
        assert!(
            !finding
                .evidence
                .iter()
                .any(|e| e.starts_with("environment_default:"))
        );
    }
    Ok(())
}

#[test]
fn environment_default_distinguishes_absence_and_masks_a_supplied_key() -> Result<(), String> {
    for (expression, prefix) in [
        ("return os.environ.get('APP_KEY', 'new')", ""),
        (
            "return f\"hello {os.environ.get('APP_KEY', 'new')}\"",
            "hello ",
        ),
    ] {
        let row = |setup, value| {
            format!(
                "def test_config(monkeypatch):\n    {setup}\n    assert config() == '{prefix}{value}'"
            )
        };
        let absent = classify(
            expression,
            &row("monkeypatch.delenv('APP_KEY', raising=False)", "old"),
            "",
        )?;
        assert_eq!(
            absent.class,
            ExposureClass::Exposed,
            "{:?}",
            absent.evidence
        );
        let supplied = classify(
            expression,
            &row("monkeypatch.setenv('APP_KEY', 'real')", "real"),
            "",
        )?;
        assert_eq!(
            supplied.class,
            ExposureClass::WeaklyExposed,
            "{:?}",
            supplied.evidence
        );
        assert!(
            supplied
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.value == "environment key `APP_KEY` absent")
        );
    }
    Ok(())
}

#[test]
fn environment_default_keeps_unresolved_keys_fixtures_and_oracles_limited() -> Result<(), String> {
    let change = "return os.environ.get('APP_KEY', 'new')";
    let delete = "monkeypatch.delenv('APP_KEY', raising=False)";
    let test = |param, setup, assertion| {
        format!("def test_config({param}):\n    {setup}\n    {assertion}")
    };
    for (param, setup, assertion, conftest) in [
        (
            "monkeypatch",
            "monkeypatch.setenv('OTHER', 'real')",
            "assert config() == 'old'",
            "",
        ),
        (
            "monkeypatch",
            "monkeypatch.delenv('APP_KEY')",
            "assert config() == 'old'",
            "",
        ),
        (
            "monkeypatch",
            "monkeypatch.setenv('APP_KEY', 'real')",
            "assert config() == 'other'",
            "",
        ),
        ("monkeypatch", delete, "assert config() == 'unrelated'", ""),
        ("monkeypatch", delete, "assert config()", ""),
        ("monkeypatch", delete, "assert config()() == 'old'", ""),
        (
            "monkeypatch",
            "monkeypatch.setenv()('APP_KEY', 'real')",
            "assert config() == 'real'",
            "",
        ),
        (
            "monkeypatch",
            "monkeypatch.setenv('APP_KEY', '\\x00')",
            "assert config() == '\\x00'",
            "",
        ),
        (
            "monkeypatch",
            delete,
            "assert config() == 'old'",
            "import pytest\n@pytest.fixture(name='monkeypatch')\ndef replacement():\n    return object()\n",
        ),
        ("monkeypatch=None", delete, "assert config() == 'old'", ""),
    ] {
        let finding = classify(change, &test(param, setup, assertion), conftest)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{setup}: {assertion}"
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.starts_with("environment_default:")),
            "{:?}",
            finding.evidence
        );
    }
    Ok(())
}
