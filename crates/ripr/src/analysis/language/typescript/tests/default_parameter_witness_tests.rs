//! #17065: value-aware witness for changed default parameters.

use super::*;

#[test]
fn literal_eval_splits_old_and_new_defaults() -> Result<(), String> {
    let file = Path::new("owner.ts");
    let params = vec!["x".to_string(), "n".to_string()];
    let old_defaults = vec![None, Some("3".to_string())];
    let new_defaults = vec![None, Some("4".to_string())];
    let splits = literal_eval::expected_literal_splits_default_versions(
        file,
        "x * n",
        &params,
        &["2".to_string()],
        &old_defaults,
        &new_defaults,
        "8",
    );
    if splits != Some(true) {
        return Err(format!("expected split on 8, got {splits:?}"));
    }
    let same = literal_eval::expected_literal_splits_default_versions(
        file,
        "x * n",
        &params,
        &["0".to_string()],
        &old_defaults,
        &new_defaults,
        "0",
    );
    if same != Some(false) {
        return Err(format!("expected no split on 0, got {same:?}"));
    }
    Ok(())
}

#[test]
fn explicit_undefined_uses_the_parameter_default() -> Result<(), String> {
    let file = Path::new("owner.ts");
    let params = vec!["x".to_string(), "n".to_string()];
    let old_defaults = vec![None, Some("3".to_string())];
    let new_defaults = vec![None, Some("4".to_string())];
    let with_undefined = literal_eval::expected_literal_splits_default_versions(
        file,
        "x * n",
        &params,
        &["2".to_string(), "undefined".to_string()],
        &old_defaults,
        &new_defaults,
        "8",
    );
    if with_undefined != Some(true) {
        return Err(format!(
            "undefined at a defaulted position should use the default initializer: {with_undefined:?}"
        ));
    }
    let omitted = literal_eval::expected_literal_splits_default_versions(
        file,
        "x * n",
        &params,
        &["2".to_string()],
        &old_defaults,
        &new_defaults,
        "8",
    );
    if omitted != Some(true) {
        return Err(format!("omitted default should still split: {omitted:?}"));
    }
    Ok(())
}
