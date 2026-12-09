#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

#[test]
fn rust_workspace_path_gap_refuses_aliased_spellings() {
    for aliased in [
        "src/../src/lib.rs",
        "./src/lib.rs",
        "src\\lib.rs",
        "src//lib.rs",
    ] {
        assert!(
            rust_workspace_path_gap(aliased).is_some(),
            "{aliased} must be refused by the shape owner"
        );
    }
    assert_eq!(rust_workspace_path_gap("src/lib.rs"), None);
}

#[test]
fn a_colon_after_the_first_character_is_a_legal_unix_filename_but_drive_forms_are_refused() {
    assert_eq!(rust_workspace_path_gap("weird:name.rs"), None);
    assert_eq!(rust_workspace_path_gap("src/a:b.rs"), None);
    for drive in ["c:x.rs", "a:b.rs", "Z:"] {
        assert_eq!(
            rust_workspace_path_gap(drive),
            Some("the path is absolute or carries a drive prefix"),
            "{drive}"
        );
    }
}

#[test]
fn production_membership_is_sorted_deduplicated_and_fails_closed() {
    let paths = |items: &[&str]| items.iter().map(PathBuf::from).collect::<Vec<_>>();
    let subject =
        production_files_subject(&paths(&["src/z.rs", "crates/a/src/lib.rs", "src/z.rs"]));
    assert_eq!(
        subject,
        Some(serde_json::json!(["crates/a/src/lib.rs", "src/z.rs"]))
    );
    // One unrepresentable path withholds the whole list, never a partial one.
    for bad in [
        "/abs/x.rs",
        "../x.rs",
        "src/x.py",
        "target/gen.rs",
        "fixtures/c/src/lib.rs",
    ] {
        assert!(
            production_files_subject(&paths(&["src/ok.rs", bad])).is_none(),
            "{bad}"
        );
    }
    let corpus = serde_json::json!({"analyzed_production_files": []});
    assert_eq!(analyzed_production_files(&corpus), Some(BTreeSet::new()));
}
