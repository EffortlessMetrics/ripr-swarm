#![cfg(not(ripr_lib_test_skip = "app"))]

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

/// The step is bounded by the text and the listing, not by their product.
#[test]
fn many_deep_names_are_read_in_bounded_time() {
    let directories = "d/".repeat(900);
    let listing: String = (0..1000)
        .map(|index| format!("{directories}q{index}\nx.rs\0"))
        .collect();
    let mut report = String::new();
    for row in 0..2000 {
        report.push_str(&format!("  - row {row} of the report q{row}\n"));
    }
    report.push_str("last `q999\nx.rs` and d/q7\nx.rs\n");

    let started = std::time::Instant::now();
    let mut sites = NameSites::in_text(&report);
    note_listed_names(&mut sites, listing.as_bytes(), || false);
    let kept = sites.kept_on_one_line();
    let elapsed = started.elapsed();

    assert!(
        kept.ends_with("last `q999\\nx.rs` and d/q7\\nx.rs\n"),
        "{kept}"
    );
    assert_eq!(kept.lines().count(), 2001);
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "took {elapsed:?}"
    );
}

#[test]
fn names_after_the_deadline_are_left_as_composed() {
    let report = "a `p\nx.rs`\n";
    let mut sites = NameSites::in_text(report);
    note_listed_names(&mut sites, b"p\nx.rs\0", || true);
    assert_eq!(sites.kept_on_one_line(), report);
}
