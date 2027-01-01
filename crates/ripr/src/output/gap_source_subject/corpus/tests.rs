#![cfg(not(ripr_lib_test_skip = "output"))]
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
        "fixtures/c/src/lib.rs",
        "node_modules/p/x.rs",
    ] {
        assert!(
            production_files_subject(&paths(&["src/ok.rs", bad])).is_none(),
            "{bad}"
        );
    }
    // #23446: a walked file below a directory named `target` is a member like
    // any other. The walk judged that directory by position; the path cannot.
    for walked in [
        "my_src/target/mod.rs",
        "src/fixtures/mod.rs",
        "src/a/node_modules/child.rs",
        "my_src/fixtures/mod.rs",
        "crates/target/foo/src/lib.rs",
        "src/target/mod.rs",
    ] {
        assert_eq!(
            production_files_subject(&paths(&["src/ok.rs", walked])),
            Some(serde_json::json!(BTreeSet::from(["src/ok.rs", walked]))),
            "{walked}"
        );
        let corpus = serde_json::json!({"analyzed_production_files": [walked]});
        assert_eq!(
            analyzed_production_files(&corpus),
            Some(BTreeSet::from([walked]))
        );
    }
    let corpus = serde_json::json!({"analyzed_production_files": []});
    assert_eq!(analyzed_production_files(&corpus), Some(BTreeSet::new()));
}

fn admission(
    mismatched: &[&'static str],
    ledger: Option<&str>,
    current: Option<&str>,
) -> CoverageAdmission {
    admission_from(
        mismatched.to_vec(),
        ledger.map(str::to_string),
        current.map(str::to_string),
    )
}

fn assert_refused(decision: CoverageAdmission, classes: &[&str]) {
    let refused = match decision {
        CoverageAdmission::Refused(found) => Some(found),
        CoverageAdmission::Admitted { .. } => None,
    };
    assert_eq!(refused.as_deref(), Some(classes), "expected a refusal");
}

#[test]
fn admission_without_a_mismatch_is_not_in_tree_only() {
    // Whatever the identities say, a matching machine-bound identity is the
    // ordinary route and carries no in-tree-only disclosure.
    for (ledger, current) in [(None, None), (Some("a"), Some("b")), (Some("a"), Some("a"))] {
        assert!(matches!(
            admission(&[], ledger, current),
            CoverageAdmission::Admitted {
                in_tree_only: false
            }
        ));
    }
}

#[test]
fn admission_on_machine_bound_classes_needs_equal_present_identities() {
    for classes in [
        &["workspace_manifests"][..],
        &["workspace_manifests", "toolchain"][..],
    ] {
        assert!(matches!(
            admission(classes, Some("same"), Some("same")),
            CoverageAdmission::Admitted { in_tree_only: true }
        ));
        assert_refused(admission(classes, Some("one"), Some("two")), classes);
    }
}

#[test]
fn admission_refuses_a_toolchain_only_difference() {
    assert_refused(
        admission(&["toolchain"], Some("same"), Some("same")),
        &["toolchain"],
    );
}

#[test]
fn admission_refuses_a_ledger_identity_that_is_empty_or_missing() {
    let empty = serde_json::json!({"corpus": {"portable_workspace_identity": ""}});
    assert_eq!(ledger_portable_identity(&empty), None);
    assert_eq!(ledger_portable_identity(&serde_json::json!({})), None);
    let present = serde_json::json!({"corpus": {"portable_workspace_identity": "abc"}});
    assert_eq!(ledger_portable_identity(&present).as_deref(), Some("abc"));
    for ledger in [ledger_portable_identity(&empty), None] {
        assert_refused(
            admission_from(vec!["workspace_manifests"], ledger, Some("abc".to_string())),
            &["workspace_manifests"],
        );
    }
}

#[test]
fn admission_refuses_when_only_the_gate_side_identity_is_withheld() {
    assert_refused(
        admission(&["workspace_manifests"], Some("abc"), None),
        &["workspace_manifests"],
    );
    assert_refused(
        admission(&["workspace_manifests"], None, None),
        &["workspace_manifests"],
    );
}

#[test]
fn admission_refuses_when_any_other_class_also_differs() {
    for other in [
        "content",
        "membership",
        "config",
        "test_intent",
        "suppressions",
        "cfg_features",
        "lockfile",
        "analyzer_version",
    ] {
        let classes = ["workspace_manifests", "toolchain", other];
        assert_refused(admission(&classes, Some("same"), Some("same")), &classes);
        let classes = ["workspace_manifests", other];
        assert_refused(admission(&classes, Some("same"), Some("same")), &classes);
    }
}
