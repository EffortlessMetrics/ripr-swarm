#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::super::{OwnerKind, TypeScriptImport, TypeScriptMethodKind, TypeScriptOwner};
use std::path::PathBuf;

fn test_owner(name: &str) -> TypeScriptOwner {
    TypeScriptOwner {
        name: name.to_string(),
        file: PathBuf::from("src/index.ts"),
        start_line: 1,
        end_line: 20,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        class_default_export: false,
        default_object_keys: Vec::new(),
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        rebound_export_slots: Vec::new(),
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    }
}

#[test]
fn a_default_export_owner_matches_any_default_import_local_name() {
    let mut owner = test_owner("mitt");
    owner.exported_as_default = true;
    let import = TypeScriptImport {
        source: "..".to_string(),
        local: "emitter".to_string(),
        imported: Some("default".to_string()),
        namespace: false,
    };
    assert!(super::relative_import_name_matches(&owner, &import));
}

#[test]
fn a_named_export_owner_still_requires_the_imported_symbol() {
    let owner = test_owner("mitt");
    let import = TypeScriptImport {
        source: "./lib".to_string(),
        local: "emitter".to_string(),
        imported: Some("default".to_string()),
        namespace: false,
    };
    assert!(!super::relative_import_name_matches(&owner, &import));
    let import = TypeScriptImport {
        source: "./lib".to_string(),
        local: "mitt".to_string(),
        imported: Some("mitt".to_string()),
        namespace: false,
    };
    assert!(super::relative_import_name_matches(&owner, &import));
}
