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
