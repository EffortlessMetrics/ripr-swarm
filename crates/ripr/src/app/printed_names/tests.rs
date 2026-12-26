#![cfg(not(ripr_lib_test_skip = "app"))]

// The fixture names hold line breaks, which only Unix file systems allow.
#[cfg(unix)]
use super::*;

#[cfg(unix)]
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
    for name in [
        "tests/a\nZZ.rs",
        "\n- ",
        "tests/\n## ",
        "bash\nripr",
        "rows\n- one.rs",
    ] {
        std::fs::write(root.join(name), "").map_err(|error| error.to_string())?;
    }
    // Extensionless names, and an extension name that is only part of a word.
    let rows = "rows\n- one\n## two ```bash\nripr narrows\n- one.rs rows\n- one.rsx".to_string();
    let kept = keep_listed_names_on_one_line(root, rows.clone());
    assert_eq!(kept, rows);
    // A sibling of the root the command runs from.
    let named = "see `tests/a\nZZ.rs` (tests/a\nZZ.rs:2) and a\nZZ.rs, done".to_string();
    assert_eq!(
        keep_listed_names_on_one_line(&root.join("src"), named),
        "see `tests/a\\nZZ.rs` (tests/a\\nZZ.rs:2) and a\\nZZ.rs, done"
    );
    Ok(())
}
