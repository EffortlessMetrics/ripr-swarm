#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::unittest_pytest_route::route_unittest_through_pytest;
use std::path::Path;

struct TempRoot(std::path::PathBuf);
impl TempRoot {
    fn new(tag: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!(
            "ripr-unittest-pytest-route-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).map_err(|error| format!("create temp root: {error}"))?;
        Ok(Self(path))
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {file} parent: {error}"))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {file}: {error}"))
}

const UNITTEST_PLACEMENT: &[&str] = &[
    "suggested_test_file: tests/test_mod.py",
    "suggested_test_name: test_clamp",
    "suggested_test_qualified_name: ClampTest.test_clamp",
    "suggested_verify_command: python -m unittest tests.test_mod.ClampTest.test_clamp",
    "suggested_verify_command_confidence: high",
    "test_verify_command: python -m unittest tests.test_mod.ClampTest.test_clamp (test_clamp)",
];

fn suggested_command(evidence: &[String]) -> Result<&str, String> {
    evidence
        .iter()
        .find_map(|line| line.strip_prefix("suggested_verify_command: "))
        .ok_or_else(|| "missing suggested_verify_command".to_string())
}

#[test]
fn pyproject_pytest_ini_options_rewrites_unittest_to_pytest() -> Result<(), String> {
    let root = TempRoot::new("pyproject")?;
    write(
        root.path(),
        "pyproject.toml",
        "[project]\nname = \"pkg\"\nversion = \"0\"\n\n[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
    )?;
    let mut evidence: Vec<String> = UNITTEST_PLACEMENT
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    route_unittest_through_pytest(root.path(), root.path(), &[], &mut evidence, false);
    assert_eq!(
        suggested_command(&evidence)?,
        "python -m pytest tests/test_mod.py::ClampTest::test_clamp"
    );
    assert!(
        evidence
            .iter()
            .any(|line| line == "suggested_test_node_id: tests/test_mod.py::ClampTest::test_clamp")
    );
    Ok(())
}

#[test]
fn pytest_ini_rewrites_unittest_to_pytest() -> Result<(), String> {
    let root = TempRoot::new("pytest-ini")?;
    write(root.path(), "pytest.ini", "[pytest]\npythonpath = src\n")?;
    let mut evidence: Vec<String> = UNITTEST_PLACEMENT
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    route_unittest_through_pytest(root.path(), root.path(), &[], &mut evidence, false);
    assert_eq!(
        suggested_command(&evidence)?,
        "python -m pytest tests/test_mod.py::ClampTest::test_clamp"
    );
    Ok(())
}

#[test]
fn tox_ini_pytest_section_rewrites_unittest_to_pytest() -> Result<(), String> {
    let root = TempRoot::new("tox")?;
    write(root.path(), "tox.ini", "[pytest]\ntestpaths = tests\n")?;
    let mut evidence: Vec<String> = UNITTEST_PLACEMENT
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    route_unittest_through_pytest(root.path(), root.path(), &[], &mut evidence, false);
    assert_eq!(
        suggested_command(&evidence)?,
        "python -m pytest tests/test_mod.py::ClampTest::test_clamp"
    );
    Ok(())
}

#[test]
fn setup_cfg_tool_pytest_rewrites_unittest_to_pytest() -> Result<(), String> {
    let root = TempRoot::new("setup-cfg")?;
    write(
        root.path(),
        "setup.cfg",
        "[tool:pytest]\ntestpaths = tests\n",
    )?;
    let mut evidence: Vec<String> = UNITTEST_PLACEMENT
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    route_unittest_through_pytest(root.path(), root.path(), &[], &mut evidence, false);
    assert_eq!(
        suggested_command(&evidence)?,
        "python -m pytest tests/test_mod.py::ClampTest::test_clamp"
    );
    Ok(())
}

#[test]
fn packaging_only_pyproject_keeps_unittest() -> Result<(), String> {
    let root = TempRoot::new("packaging")?;
    write(
        root.path(),
        "pyproject.toml",
        "[project]\nname = \"pkg\"\nversion = \"0\"\n",
    )?;
    let mut evidence: Vec<String> = UNITTEST_PLACEMENT
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    route_unittest_through_pytest(root.path(), root.path(), &[], &mut evidence, false);
    assert_eq!(
        suggested_command(&evidence)?,
        "python -m unittest tests.test_mod.ClampTest.test_clamp"
    );
    Ok(())
}

#[test]
fn commented_pytest_section_does_not_rewrite() -> Result<(), String> {
    let root = TempRoot::new("commented")?;
    write(
        root.path(),
        "pyproject.toml",
        "[project]\nname = \"pkg\"\nversion = \"0\"\n# [tool.pytest.ini_options]\n# pythonpath = [\"src\"]\n",
    )?;
    let mut evidence: Vec<String> = UNITTEST_PLACEMENT
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    route_unittest_through_pytest(root.path(), root.path(), &[], &mut evidence, false);
    assert_eq!(
        suggested_command(&evidence)?,
        "python -m unittest tests.test_mod.ClampTest.test_clamp"
    );
    Ok(())
}

#[test]
fn exposed_without_suggested_line_rewrites_per_test_verify() -> Result<(), String> {
    let root = TempRoot::new("exposed")?;
    write(
        root.path(),
        "pyproject.toml",
        "[project]\nname = \"pkg\"\nversion = \"0\"\n\n[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
    )?;
    let mut evidence: Vec<String> = [
        "suggested_test_name: test_clamp",
        "suggested_test_qualified_name: ClampTest.test_clamp",
        "test_verify_command: python -m unittest tests.test_mod.ClampTest.test_clamp (test_clamp)",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    route_unittest_through_pytest(root.path(), root.path(), &[], &mut evidence, false);
    assert!(
        !evidence
            .iter()
            .any(|line| line.starts_with("suggested_verify_command: "))
    );
    assert!(
        evidence.iter().any(|line| {
            line == "test_verify_command: python -m pytest tests/test_mod.py::ClampTest::test_clamp (test_clamp)"
        })
    );
    assert!(
        evidence
            .iter()
            .any(|line| line == "suggested_test_node_id: tests/test_mod.py::ClampTest::test_clamp")
    );
    Ok(())
}

#[test]
fn exposed_without_test_file_derives_path_from_unittest_label() -> Result<(), String> {
    let root = TempRoot::new("exposed-no-file")?;
    write(
        root.path(),
        "pyproject.toml",
        "[project]\nname = \"pkg\"\nversion = \"0\"\n\n[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
    )?;
    let mut evidence: Vec<String> = [
        "test_verify_command: python -m unittest tests.test_mod.ClampTest.test_clamp (test_clamp)",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    route_unittest_through_pytest(root.path(), root.path(), &[], &mut evidence, false);
    assert!(
        evidence.iter().any(|line| {
            line == "test_verify_command: python -m pytest tests/test_mod.py::ClampTest::test_clamp (test_clamp)"
        })
    );
    Ok(())
}

#[test]
fn tox_ini_without_pytest_section_keeps_unittest() -> Result<(), String> {
    let root = TempRoot::new("tox-plain")?;
    write(root.path(), "tox.ini", "[tox]\nenvlist = py\n")?;
    let mut evidence: Vec<String> = UNITTEST_PLACEMENT
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    route_unittest_through_pytest(root.path(), root.path(), &[], &mut evidence, false);
    assert_eq!(
        suggested_command(&evidence)?,
        "python -m unittest tests.test_mod.ClampTest.test_clamp"
    );
    Ok(())
}
