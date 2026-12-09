#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::rust"))]
use super::{
    REPO_INDEX_FILE_LIMIT, REPO_INDEX_FILE_LIMIT_ENV, enforce_repo_index_file_limit,
    repo_index_file_limit_from_env,
};

/// RA2 ownership pin: repo scope guard errors stay owned by `repo.rs`.
#[test]
fn repo_scope_guard_error_prefix_is_stable() -> Result<(), String> {
    let err = match enforce_repo_index_file_limit(801, 800) {
        Ok(()) => return Err("expected guard failure".to_string()),
        Err(error) => error,
    };
    assert!(
        err.starts_with("repo_scope_oversized:"),
        "unexpected guard error: {err}"
    );
    assert!(
        err.contains(REPO_INDEX_FILE_LIMIT_ENV),
        "guard must name the env override: {err}"
    );
    Ok(())
}

#[test]
fn repo_index_file_limit_env_parsing() -> Result<(), String> {
    assert_eq!(REPO_INDEX_FILE_LIMIT, 1200);
    let unset = repo_index_file_limit_from_env(Err(std::env::VarError::NotPresent))
        .map_err(|error| error.to_string())?;
    assert_eq!(
        unset, REPO_INDEX_FILE_LIMIT,
        "default must be the {REPO_INDEX_FILE_LIMIT_ENV} guard"
    );
    let raised = repo_index_file_limit_from_env(Ok("5000".to_string()))
        .map_err(|error| error.to_string())?;
    assert_eq!(raised, 5000);
    for bad in ["", "  ", "lots", "1.5", "0", "-5"] {
        if repo_index_file_limit_from_env(Ok(bad.to_string())).is_ok() {
            return Err(format!("invalid override {bad:?} must fail closed"));
        }
    }
    Ok(())
}

#[test]
fn enforce_repo_index_file_limit_is_fail_closed_exactly_over_the_guard() -> Result<(), String> {
    enforce_repo_index_file_limit(800, 800).map_err(|error| error.to_string())?;
    let err = match enforce_repo_index_file_limit(801, 800) {
        Err(err) => err,
        Ok(()) => return Err("one over the limit must fail".to_string()),
    };
    for needle in [
        "repo_scope_oversized",
        "801 indexed Rust files",
        "RIPR_MAX_REPO_INDEX_FILES",
        "--base/--diff",
    ] {
        assert!(err.contains(needle), "error missing `{needle}`: {err}");
    }
    Ok(())
}
