#![cfg(not(ripr_lib_test_skip = "app"))]

use super::*;

#[test]
fn listed_names_cover_siblings_and_leave_own_rows_alone() -> Result<(), String> {
    let scratch = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = scratch.path();
    let init = crate::git::run_git_output_with_deadline(root, &["init", "-q"], None)
        .map_err(|error| error.to_string())?;
    assert!(init.status.success());
    for dir in ["src", "tests"] {
        std::fs::create_dir(root.join(dir)).map_err(|error| error.to_string())?;
    }
    for name in ["tests/a\nZZ.rs", "\n- ", "tests/\n## "] {
        std::fs::write(root.join(name), "").map_err(|error| error.to_string())?;
    }
    let rows = "rows\n- one\n## two".to_string();
    let kept = keep_listed_names_on_one_line(root, rows.clone());
    assert_eq!(kept, rows);
    // A sibling of the root the command runs from.
    let named = "see `tests/a\nZZ.rs` and `tests/\n## `".to_string();
    assert_eq!(
        keep_listed_names_on_one_line(&root.join("src"), named),
        "see `tests/a\\nZZ.rs` and `tests/\\n## `"
    );
    Ok(())
}
