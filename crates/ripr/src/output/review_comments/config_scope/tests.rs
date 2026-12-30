use super::*;

#[test]
fn a_scope_configuration_did_not_touch_gets_no_field_and_no_warning() {
    let mut scope = json!({"scope": "diff_scoped_changed_files"});
    let before = scope.clone();
    ReviewConfigScope::default().insert_into(&mut scope);
    assert_eq!(scope, before);
    assert_eq!(config_scope_warnings(&scope), Vec::<String>::new());
    assert_eq!(config_scope_markdown(&scope), Vec::<String>::new());
}

#[test]
fn a_long_list_names_ten_files_and_counts_the_rest() {
    let mut scope = json!({});
    ReviewConfigScope {
        excluded_files: (0..12).map(|n| format!("src/gen/{n}.rs")).collect(),
        gitattributes_excluded_files: Vec::new(),
        changed_config_files: Vec::new(),
    }
    .insert_into(&mut scope);
    assert_eq!(
        scope[CONFIG_EXCLUDED_FILES].as_array().map(Vec::len),
        Some(12)
    );
    assert!(scope.get(CONFIG_CHANGED_FILES).is_none(), "{scope}");
    let warnings = config_scope_warnings(&scope);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("`src/gen/9.rs` and 2 more") && !warnings[0].contains("10.rs"),
        "{warnings:?}"
    );
}

#[test]
fn a_malformed_list_warns_instead_of_reading_as_nothing_hidden() {
    for key in [CONFIG_EXCLUDED_FILES, CONFIG_CHANGED_FILES] {
        for value in [json!("src/a.rs"), json!([7]), json!(null)] {
            let warnings = config_scope_warnings(&json!({ key: value }));
            assert_eq!(warnings.len(), 1, "{key}: {warnings:?}");
            assert!(
                warnings[0].contains(&format!("malformed {key}")),
                "{warnings:?}"
            );
        }
    }
}
