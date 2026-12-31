#![cfg(not(ripr_lib_test_skip = "analysis::language::first_test_pytest_hints"))]
use super::pytest_config_suggests_unindexed_tests;

#[cfg(feature = "lang-python")]
#[test]
fn default_pyproject_does_not_suggest_unindexed_tests() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    std::fs::write(
        dir.path().join("pyproject.toml"),
        "[project]\nname = \"x\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|err| err.to_string())?;
    assert!(!pytest_config_suggests_unindexed_tests(dir.path()));
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn custom_python_functions_keep_ordinary_wording_signal() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    std::fs::write(
        dir.path().join("pytest.ini"),
        "[pytest]\npython_functions = check_*\n",
    )
    .map_err(|err| err.to_string())?;
    assert!(pytest_config_suggests_unindexed_tests(dir.path()));
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn doctest_modules_addopts_keep_ordinary_wording_signal() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    std::fs::write(
        dir.path().join("pyproject.toml"),
        "[tool.pytest.ini_options]\naddopts = \"--doctest-modules\"\n",
    )
    .map_err(|err| err.to_string())?;
    assert!(pytest_config_suggests_unindexed_tests(dir.path()));
    Ok(())
}

#[cfg(feature = "lang-python")]
#[cfg(feature = "lang-python")]
#[test]
fn ini_continuation_lines_keep_ordinary_wording_signal() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    std::fs::write(
        dir.path().join("pytest.ini"),
        "[pytest]\npython_files =\n    check_*.py\naddopts =\n    --doctest-modules\n",
    )
    .map_err(|err| err.to_string())?;
    assert!(pytest_config_suggests_unindexed_tests(dir.path()));
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn later_pytest_section_still_counts() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    std::fs::write(
        dir.path().join("pyproject.toml"),
        "[tool.pytest]\naddopts = \"-q\"\n[tool.pytest.ini_options]\npython_functions = check_*\n",
    )
    .map_err(|err| err.to_string())?;
    assert!(pytest_config_suggests_unindexed_tests(dir.path()));
    Ok(())
}
